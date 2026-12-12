//! The native functions of `compression.js`: the state of a `CompressionStream` and of a `DecompressionStream`.
//!
//! The state is a host object that only `compression.js` holds. The work of each call counts as steps of the
//! task, and the memory of the states of one page has a limit (`MAX_CODEC_BYTES`).

use super::{arg, core, string, R};
use crate::deflate::{Compressor, Decompressor, Format, Pull};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::cell::Cell;
use std::rc::Rc;

/// The memory that the states of the streams of one page can hold.
pub const MAX_CODEC_BYTES: usize = 64 * 1024 * 1024;
/// The memory of one compressor: its buffer, its hash chains, and the symbols of one block.
const COMPRESSOR_BYTES: usize = 600 * 1024;
/// The memory of one decompressor: the window, the output of one call, and the tables of the codes.
const DECOMPRESSOR_BYTES: usize = 200 * 1024;
/// One call of the decompressor gives at most this number of bytes (and one match more), and it reads at most
/// this number of bytes.
const PART: usize = 65536;
/// The compressor does one step of the task for each byte. The decompressor does one step for this number of
/// bytes of its input and of its output.
const DECOMPRESS_BYTES_PER_STEP: usize = 4;

enum Kind {
    Compress(Box<Compressor>),
    Decompress(Box<Decompressor>),
    /// The stream ended, or it failed.
    Closed,
}

struct Codec {
    kind: Kind,
    /// The memory of the states of the page, and the part of this state.
    held: Rc<Cell<usize>>,
    /// The memory of the states of the foreign documents, if a foreign document made this state
    /// (`crate::frames::foreign_document`). The foreign documents hold at most one half of the limit.
    foreign: Option<Rc<Cell<usize>>>,
    cost: usize,
    /// The bytes of the input that the decompressor did not read. They are a part of `cost`.
    input: usize,
}

impl Codec {
    fn close(&mut self) {
        self.kind = Kind::Closed;
        self.held.set(self.held.get().saturating_sub(self.cost));
        if let Some(f) = &self.foreign {
            f.set(f.get().saturating_sub(self.cost));
        }
        self.cost = 0;
        self.input = 0;
    }

    /// Counts the input that the decompressor holds now.
    fn count_input(&mut self) {
        let Kind::Decompress(d) = &self.kind else { return };
        let now = d.unread();
        self.held.set((self.held.get() + now).saturating_sub(self.input));
        if let Some(f) = &self.foreign {
            f.set((f.get() + now).saturating_sub(self.input));
        }
        self.cost = (self.cost + now).saturating_sub(self.input);
        self.input = now;
    }
}

impl Drop for Codec {
    fn drop(&mut self) {
        self.close();
    }
}

impl HostObject for Codec {
    fn trace(&self, _: &mut Tracer) {}
}

fn format(name: &str) -> Option<Format> {
    match name {
        "deflate" => Some(Format::Zlib),
        "deflate-raw" => Some(Format::Raw),
        "gzip" => Some(Format::Gzip),
        _ => None,
    }
}

/// `$.codec(compress, format)`: the state of a new stream, or `null` for a format that is not known.
/// A RangeError: the states of the page hold too much memory.
fn codec(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let compress = vm.to_boolean(arg(args, 0));
    let name = string(vm, arg(args, 1))?;
    let Some(format) = format(&name) else { return Ok(Value::NULL) };
    let is_foreign = super::worker::foreign(vm);
    let (held, foreign_held) = core(vm).map(|c| (c.codec_held.clone(), c.codec_foreign.clone())).unwrap_or_default();
    let cost = if compress { COMPRESSOR_BYTES } else { DECOMPRESSOR_BYTES };
    // The states of streams that no script holds are garbage. Ask for a collection each time the states grow
    // into the next eighth of the limit, and when the limit stops a new state.
    let (before, after) = (held.get(), held.get() + cost);
    if after > MAX_CODEC_BYTES || before / (MAX_CODEC_BYTES / 8) != after / (MAX_CODEC_BYTES / 8) {
        vm.request_gc();
    }
    // A frame of another origin must not take the memory that the page needs: the foreign documents hold at
    // most one half.
    let foreign_full = is_foreign && foreign_held.get() + cost > MAX_CODEC_BYTES / 2;
    if foreign_full {
        vm.request_gc();
    }
    if after > MAX_CODEC_BYTES || foreign_full {
        return vm.range_err("Too many compression streams are open");
    }
    held.set(held.get() + cost);
    let foreign = is_foreign.then_some(foreign_held);
    if let Some(f) = &foreign {
        f.set(f.get() + cost);
    }
    let kind = if compress { Kind::Compress(Box::new(Compressor::new(format))) } else { Kind::Decompress(Box::new(Decompressor::new(format))) };
    let proto = vm.realm.object_proto;
    Ok(Value::obj(vm.new_host_object(proto, Box::new(Codec { kind, held, foreign, cost, input: 0 }))))
}

fn state(vm: &mut Vm, v: Value) -> JsResult<&mut Codec> {
    if vm.host_data::<Codec>(v).is_none() {
        return vm.type_err("Illegal invocation");
    }
    Ok(vm.host_data_mut::<Codec>(v).expect("the value is a state"))
}

fn buffer(vm: &mut Vm, bytes: &[u8]) -> R {
    vm.new_array_buffer(bytes).map(Value::obj)
}

/// `$.compress(state, buffer)`: the bytes of the stream that are complete after this part of the data.
fn compress(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let data = vm.array_buffer_bytes(arg(args, 1)).unwrap_or_default();
    vm.tick(data.len() as u64 + 1)?;
    let mut out = Vec::new();
    match &mut state(vm, arg(args, 0))?.kind {
        Kind::Compress(c) => c.write(&data, &mut out),
        _ => return vm.type_err("The stream is closed"),
    }
    buffer(vm, &out)
}

/// `$.compressEnd(state)`: the last bytes of the stream.
fn compress_end(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    // The compressor holds at most its buffer.
    vm.tick(8 * 32768)?;
    let mut out = Vec::new();
    let s = state(vm, arg(args, 0))?;
    match &mut s.kind {
        Kind::Compress(c) => c.finish(&mut out),
        _ => return vm.type_err("The stream is closed"),
    }
    s.close();
    buffer(vm, &out)
}

/// `$.decompressPush(state, buffer)`: gives the next part of the compressed data.
fn decompress_push(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let data = vm.array_buffer_bytes(arg(args, 1)).unwrap_or_default();
    vm.tick((data.len() / 64) as u64 + 1)?;
    let s = state(vm, arg(args, 0))?;
    // The input that waits is memory of the page: it counts in the limit of the states.
    if s.held.get() + data.len() > MAX_CODEC_BYTES || s.foreign.as_ref().is_some_and(|f| f.get() + data.len() > MAX_CODEC_BYTES / 2) {
        s.close();
        return vm.range_err("The compression streams hold too much data that no script read");
    }
    match &mut s.kind {
        Kind::Decompress(d) => d.push(&data),
        _ => return vm.type_err("The stream is closed"),
    }
    s.count_input();
    Ok(Value::UNDEFINED)
}

/// `$.decompressPull(state)`: the next part of the data, or `null` if the decompressor needs more input.
/// A part can be empty. A TypeError: the compressed data is not valid.
fn decompress_pull(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mut out = Vec::new();
    let s = state(vm, arg(args, 0))?;
    let Kind::Decompress(d) = &mut s.kind else { return vm.type_err("The stream is closed") };
    let before = d.unread();
    let result = d.pull(&mut out, PART, PART);
    let work = out.len() + (before - d.unread());
    if result.is_err() {
        s.close();
    }
    s.count_input();
    vm.tick((work / DECOMPRESS_BYTES_PER_STEP) as u64 + 1)?;
    match result {
        Ok(Pull::Input) if out.is_empty() => Ok(Value::NULL),
        Ok(_) => buffer(vm, &out),
        Err(e) => vm.type_err(&format!("The compressed data is not valid: {e}")),
    }
}

/// `$.decompressEnd(state)`: the end of the compressed data. A TypeError: the stream is not complete.
fn decompress_end(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let s = state(vm, arg(args, 0))?;
    let Kind::Decompress(d) = &mut s.kind else { return vm.type_err("The stream is closed") };
    let result = d.finish();
    s.close();
    match result {
        Ok(()) => Ok(Value::UNDEFINED),
        Err(e) => vm.type_err(&format!("The compressed data is not valid: {e}")),
    }
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] =
        &[("codec", 2, codec), ("compress", 2, compress), ("compressEnd", 1, compress_end), ("decompressPush", 2, decompress_push), ("decompressPull", 1, decompress_pull), ("decompressEnd", 1, decompress_end)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
