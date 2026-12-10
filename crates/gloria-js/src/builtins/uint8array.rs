//! The base64 and hex methods of Uint8Array: `fromBase64`, `fromHex`, `toBase64`, `toHex`, `setFromBase64`, `setFromHex`.

use super::arg;
use super::arraybuffer::*;
use super::typedarray::create_with_len;
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The result of a decode: the number of code units read, the bytes, and the message of a SyntaxError if the input is not correct.
type Decoded = (usize, Vec<u8>, Option<&'static str>);

#[derive(Clone, Copy, PartialEq)]
enum LastChunk {
    Loose,
    Strict,
    StopBeforePartial,
}

/// ValidateUint8Array.
fn this_uint8(vm: &mut Vm, this: Value) -> JsResult<ViewData> {
    match this.as_obj().and_then(|o| typed_array(&vm.heap, o)) {
        Some(d) if d.ty == ElemType::Uint8 => Ok(d),
        _ => vm.type_err("The receiver is not a Uint8Array"),
    }
}

fn string_arg(vm: &mut Vm, v: Value) -> JsResult<std::rc::Rc<[u16]>> {
    match v.as_str() {
        Some(s) => Ok(vm.heap.str_data(s).clone()),
        None => vm.type_err("The argument must be a string"),
    }
}

/// GetOptionsObject.
fn options(vm: &mut Vm, v: Value) -> JsResult<Option<ObjId>> {
    if v.is_undefined() {
        return Ok(None);
    }
    match v.as_obj() {
        Some(o) => Ok(Some(o)),
        None => vm.type_err("The options must be an object"),
    }
}

/// Read a string option. The value must be one of `allowed`. The result is the index in `allowed`. `undefined` gives 0.
fn string_option(vm: &mut Vm, opts: Option<ObjId>, name: &str, allowed: &[&str]) -> JsResult<usize> {
    let Some(o) = opts else { return Ok(0) };
    let k = vm.key(name);
    let v = vm.get(o, k, Value::obj(o))?;
    if v.is_undefined() {
        return Ok(0);
    }
    if let Some(s) = v.as_str() {
        let s = vm.heap.str_to_rust(s);
        if let Some(i) = allowed.iter().position(|a| *a == s) {
            return Ok(i);
        }
    }
    vm.type_err(&format!("Invalid value for the option '{name}'"))
}

/// The options `alphabet` and `lastChunkHandling`. The first result is true for the URL alphabet.
fn decode_options(vm: &mut Vm, v: Value) -> JsResult<(bool, LastChunk)> {
    let opts = options(vm, v)?;
    let url = string_option(vm, opts, "alphabet", &["base64", "base64url"])? == 1;
    let last = match string_option(vm, opts, "lastChunkHandling", &["loose", "strict", "stop-before-partial"])? {
        0 => LastChunk::Loose,
        1 => LastChunk::Strict,
        _ => LastChunk::StopBeforePartial,
    };
    Ok((url, last))
}

/// The bytes of the array now. A view that is out of bounds throws a TypeError.
fn bytes_of(vm: &mut Vm, d: &ViewData) -> JsResult<Vec<u8>> {
    match view_length(&vm.heap, d) {
        Some(len) => {
            let mut bytes = vec![0; len];
            buf(&vm.heap, d.buffer).read(d.offset, &mut bytes);
            Ok(bytes)
        }
        None => vm.type_err("The typed array is detached or out of bounds"),
    }
}

fn new_uint8(vm: &mut Vm, bytes: &[u8]) -> JsResult<Value> {
    let proto = vm.realm.intrinsics[ElemType::Uint8.proto_name()];
    let o = create_with_len(vm, ElemType::Uint8, proto, bytes.len() as f64)?;
    let d = typed_array(&vm.heap, o).expect("the object is a new typed array");
    buf_mut(&mut vm.heap, d.buffer).data.copy_from_slice(bytes);
    Ok(Value::obj(o))
}

/// Create a Uint8Array on a new immutable ArrayBuffer that holds the bytes.
/// This is the default export of a bytes module.
pub fn new_immutable_uint8(vm: &mut Vm, bytes: &[u8]) -> JsResult<Value> {
    let v = new_uint8(vm, bytes)?;
    let d = typed_array(&vm.heap, v.as_obj().expect("the value is a new typed array")).expect("the object is a new typed array");
    buf_mut(&mut vm.heap, d.buffer).immutable = true;
    Ok(v)
}

/// Write the bytes, throw the error if there is one, and return `{ read, written }`.
fn finish_set(vm: &mut Vm, d: &ViewData, result: Decoded) -> JsResult<Value> {
    let (read, bytes, error) = result;
    let p = d.offset;
    buf_mut(&mut vm.heap, d.buffer).write(p, &bytes);
    if let Some(msg) = error {
        return vm.throw(ErrorType::Syntax, msg);
    }
    let o = vm.new_object();
    vm.data(o, "read", Value::num(read as f64), WEC);
    vm.data(o, "written", Value::num(bytes.len() as f64), WEC);
    Ok(Value::obj(o))
}

// ---- Base64 ----

fn is_space(c: u16) -> bool {
    matches!(c, 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

fn skip_space(s: &[u16], mut i: usize) -> usize {
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    i
}

/// DecodeBase64Chunk. `chunk` has 2, 3, or 4 values of 6 bits. `None` if extra bits are set and `strict` is true.
fn decode_chunk(chunk: &[u8], strict: bool) -> Option<Vec<u8>> {
    let mut n = 0u32;
    for i in 0..4 {
        n = (n << 6) | *chunk.get(i).unwrap_or(&0) as u32;
    }
    let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
    let keep = chunk.len() - 1;
    if strict && bytes[keep..].iter().any(|b| *b != 0) {
        return None;
    }
    Some(bytes[..keep].to_vec())
}

/// FromBase64.
fn from_base64(s: &[u16], url: bool, last: LastChunk, max: usize) -> Decoded {
    let mut bytes = Vec::new();
    if max == 0 {
        return (0, bytes, None);
    }
    let (mut read, mut index) = (0, 0);
    let mut chunk: Vec<u8> = Vec::new();
    let bad = "The base64 string is not correct";
    loop {
        index = skip_space(s, index);
        if index == s.len() {
            if !chunk.is_empty() {
                match last {
                    LastChunk::StopBeforePartial => return (read, bytes, None),
                    LastChunk::Loose if chunk.len() > 1 => bytes.extend(decode_chunk(&chunk, false).unwrap_or_default()),
                    _ => return (read, bytes, Some(bad)),
                }
            }
            return (s.len(), bytes, None);
        }
        let mut c = s[index];
        index += 1;
        if c == b'=' as u16 {
            if chunk.len() < 2 {
                return (read, bytes, Some(bad));
            }
            index = skip_space(s, index);
            if chunk.len() == 2 {
                if index == s.len() {
                    if last == LastChunk::StopBeforePartial {
                        return (read, bytes, None);
                    }
                    return (read, bytes, Some(bad));
                }
                if s[index] == b'=' as u16 {
                    index = skip_space(s, index + 1);
                }
            }
            if index < s.len() {
                return (read, bytes, Some(bad));
            }
            let Some(b) = decode_chunk(&chunk, last == LastChunk::Strict) else { return (read, bytes, Some(bad)) };
            bytes.extend(b);
            return (s.len(), bytes, None);
        }
        if url {
            if c == b'+' as u16 || c == b'/' as u16 {
                return (read, bytes, Some(bad));
            }
            if c == b'-' as u16 {
                c = b'+' as u16;
            } else if c == b'_' as u16 {
                c = b'/' as u16;
            }
        }
        let Some(v) = STANDARD.iter().position(|a| *a as u16 == c) else { return (read, bytes, Some(bad)) };
        let remaining = max - bytes.len();
        if (remaining == 1 && chunk.len() == 2) || (remaining == 2 && chunk.len() == 3) {
            return (read, bytes, None);
        }
        chunk.push(v as u8);
        if chunk.len() == 4 {
            bytes.extend(decode_chunk(&chunk, false).unwrap_or_default());
            chunk.clear();
            read = index;
            if bytes.len() == max {
                return (read, bytes, None);
            }
        }
    }
}

fn to_base64(bytes: &[u8], url: bool, omit_padding: bool) -> String {
    let table = if url { URL } else { STANDARD };
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(table[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else if !omit_padding {
                out.push('=');
            }
        }
    }
    out
}

// ---- Hex ----

fn hex_digit(c: u16) -> Option<u8> {
    char::from_u32(c as u32).and_then(|c| c.to_digit(16)).map(|d| d as u8)
}

/// FromHex.
fn from_hex(s: &[u16], max: usize) -> Decoded {
    let mut bytes = Vec::new();
    let mut read = 0;
    if !s.len().is_multiple_of(2) {
        return (read, bytes, Some("The hex string must have an even length"));
    }
    while read < s.len() && bytes.len() < max {
        let (Some(a), Some(b)) = (hex_digit(s[read]), hex_digit(s[read + 1])) else {
            return (read, bytes, Some("The hex string has a character that is not a hex digit"));
        };
        read += 2;
        bytes.push(a << 4 | b);
    }
    (read, bytes, None)
}

// ---- The functions ----

fn u8_from_base64(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = string_arg(vm, arg(args, 0))?;
    let (url, last) = decode_options(vm, arg(args, 1))?;
    vm.tick((s.len() / 8) as u64)?;
    let (_, bytes, error) = from_base64(&s, url, last, usize::MAX);
    if let Some(msg) = error {
        return vm.throw(ErrorType::Syntax, msg);
    }
    new_uint8(vm, &bytes)
}

fn u8_from_hex(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = string_arg(vm, arg(args, 0))?;
    vm.tick((s.len() / 8) as u64)?;
    let (_, bytes, error) = from_hex(&s, usize::MAX);
    if let Some(msg) = error {
        return vm.throw(ErrorType::Syntax, msg);
    }
    new_uint8(vm, &bytes)
}

fn u8_set_from_base64(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_uint8(vm, this)?;
    check_mutable(vm, d.buffer)?;
    let s = string_arg(vm, arg(args, 0))?;
    let (url, last) = decode_options(vm, arg(args, 1))?;
    let Some(len) = view_length(&vm.heap, &d) else { return vm.type_err("The typed array is detached or out of bounds") };
    vm.tick((s.len() / 8) as u64)?;
    let result = from_base64(&s, url, last, len);
    finish_set(vm, &d, result)
}

fn u8_set_from_hex(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_uint8(vm, this)?;
    check_mutable(vm, d.buffer)?;
    let s = string_arg(vm, arg(args, 0))?;
    let Some(len) = view_length(&vm.heap, &d) else { return vm.type_err("The typed array is detached or out of bounds") };
    vm.tick((s.len() / 8) as u64)?;
    let result = from_hex(&s, len);
    finish_set(vm, &d, result)
}

fn u8_to_base64(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_uint8(vm, this)?;
    let opts = options(vm, arg(args, 0))?;
    let url = string_option(vm, opts, "alphabet", &["base64", "base64url"])? == 1;
    let omit_padding = match opts {
        Some(o) => {
            let k = vm.key("omitPadding");
            let v = vm.get(o, k, Value::obj(o))?;
            vm.to_boolean(v)
        }
        None => false,
    };
    let bytes = bytes_of(vm, &d)?;
    vm.tick((bytes.len() / 8) as u64)?;
    Ok(vm.str(&to_base64(&bytes, url, omit_padding)))
}

fn u8_to_hex(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_uint8(vm, this)?;
    let bytes = bytes_of(vm, &d)?;
    vm.tick((bytes.len() / 8) as u64)?;
    let s: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(vm.str(&s))
}

pub fn install(vm: &mut Vm) {
    let ctor = vm.realm.intrinsics[ElemType::Uint8.name()];
    let proto = vm.realm.intrinsics[ElemType::Uint8.proto_name()];
    vm.method(ctor, "fromBase64", 1, u8_from_base64);
    vm.method(ctor, "fromHex", 1, u8_from_hex);
    vm.method(proto, "setFromBase64", 1, u8_set_from_base64);
    vm.method(proto, "setFromHex", 1, u8_set_from_hex);
    vm.method(proto, "toBase64", 0, u8_to_base64);
    vm.method(proto, "toHex", 0, u8_to_hex);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16s(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn base64_round_trip() {
        for input in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0xfb, 0xff, 0xfe]] {
            for url in [false, true] {
                let text = to_base64(input, url, false);
                let (read, bytes, error) = from_base64(&u16s(&text), url, LastChunk::Strict, usize::MAX);
                assert_eq!((read, bytes.as_slice(), error), (text.len(), input, None));
            }
        }
        assert_eq!(to_base64(b"fo", false, true), "Zm8");
    }

    #[test]
    fn base64_partial_chunk_and_limit() {
        assert_eq!(from_base64(&u16s("Zm9vYg"), false, LastChunk::StopBeforePartial, usize::MAX), (4, b"foo".to_vec(), None));
        assert_eq!(from_base64(&u16s("Zm9vYg"), false, LastChunk::Loose, usize::MAX), (6, b"foob".to_vec(), None));
        assert!(from_base64(&u16s("Zm9vYg"), false, LastChunk::Strict, usize::MAX).2.is_some());
        assert_eq!(from_base64(&u16s("Zm9vYmFy"), false, LastChunk::Loose, 4), (4, b"foo".to_vec(), None));
    }

    #[test]
    fn hex_stops_at_bad_digit() {
        assert_eq!(from_hex(&u16s("0aff"), usize::MAX), (4, vec![0x0a, 0xff], None));
        let (read, bytes, error) = from_hex(&u16s("0azz"), usize::MAX);
        assert_eq!((read, bytes, error.is_some()), (2, vec![0x0a], true));
    }
}
