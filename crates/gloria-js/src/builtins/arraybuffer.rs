//! ArrayBuffer and SharedArrayBuffer. Also the element types and the byte conversions that TypedArray, DataView, and Atomics use.
//!
//! An immutable ArrayBuffer (`transferToImmutable`, `sliceToImmutable`) is a buffer with a flag. Each operation that
//! writes bytes checks the flag first.
//!
//! Known debt:

use std::rc::Rc;
use std::sync::Arc;

use super::arg;
use super::shared::{lock, SharedBlock};
use crate::bigint::BigInt;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// The largest buffer that the engine allocates. A larger request throws a RangeError.
pub const MAX_BYTES: f64 = (1u64 << 30) as f64;

/// The data of an ArrayBuffer or a SharedArrayBuffer.
pub struct BufferData {
    /// The bytes of an ArrayBuffer. The buffer object owns them. It is empty for a SharedArrayBuffer.
    pub data: Vec<u8>,
    /// The maximum length of a resizable or growable buffer. `None` for a buffer of fixed length.
    pub max_len: Option<usize>,
    pub detached: bool,
    pub shared: bool,
    /// The bytes of an immutable buffer never change. The buffer cannot be detached or resized.
    pub immutable: bool,
    /// The bytes are the memory of a `WebAssembly.Memory`: only a change of the size of the memory detaches the buffer.
    pub wasm: bool,
    /// The bytes of a SharedArrayBuffer. Other engines can hold the same block. It is `Some` only when `shared` is true.
    pub block: Option<Arc<SharedBlock>>,
}

/// Code that can get a SharedArrayBuffer must use these functions and not `data`.
impl BufferData {
    /// The bytes of memory that the buffer holds. Each engine that has a SharedArrayBuffer counts its block.
    pub fn bytes(&self) -> usize {
        match &self.block {
            Some(b) => lock(&b.bytes).capacity(),
            None => self.data.capacity(),
        }
    }

    /// The length in bytes now.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        match &self.block {
            Some(b) => lock(&b.bytes).len(),
            None => self.data.len(),
        }
    }

    /// Copy `out.len()` bytes from position `p`. The caller checked the bounds.
    pub fn read(&self, p: usize, out: &mut [u8]) {
        match &self.block {
            Some(b) => out.copy_from_slice(&lock(&b.bytes)[p..p + out.len()]),
            None => out.copy_from_slice(&self.data[p..p + out.len()]),
        }
    }

    /// Copy `src` to position `p`. The caller checked the bounds.
    pub fn write(&mut self, p: usize, src: &[u8]) {
        self.with_bytes(|data| data[p..p + src.len()].copy_from_slice(src))
    }

    /// Call `f` with all bytes. For a SharedArrayBuffer, no other engine can read or write the bytes during the call.
    /// Thus `f` must be short, and it must not use a second buffer.
    pub fn with_bytes<R>(&mut self, f: impl FnOnce(&mut [u8]) -> R) -> R {
        match &self.block {
            Some(b) => f(&mut lock(&b.bytes)),
            None => f(&mut self.data),
        }
    }
}

/// A view on a buffer: a TypedArray or a DataView. A DataView uses `Uint8` as its type, thus its length is in bytes.
#[derive(Clone, Copy)]
pub struct ViewData {
    pub buffer: ObjId,
    pub ty: ElemType,
    /// The offset in bytes from the start of the buffer.
    pub offset: usize,
    /// The length in elements. `None` means that the view tracks the length of the buffer.
    pub length: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ElemType {
    Int8,
    Uint8,
    Uint8C,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float16,
    Float32,
    Float64,
    BigInt64,
    BigUint64,
}

impl ElemType {
    pub const ALL: [ElemType; 12] = [
        ElemType::Int8,
        ElemType::Uint8,
        ElemType::Uint8C,
        ElemType::Int16,
        ElemType::Uint16,
        ElemType::Int32,
        ElemType::Uint32,
        ElemType::Float16,
        ElemType::Float32,
        ElemType::Float64,
        ElemType::BigInt64,
        ElemType::BigUint64,
    ];

    pub fn size(self) -> usize {
        match self {
            ElemType::Int8 | ElemType::Uint8 | ElemType::Uint8C => 1,
            ElemType::Int16 | ElemType::Uint16 | ElemType::Float16 => 2,
            ElemType::Int32 | ElemType::Uint32 | ElemType::Float32 => 4,
            ElemType::Float64 | ElemType::BigInt64 | ElemType::BigUint64 => 8,
        }
    }

    /// The name of the constructor. It is also the key of the constructor in `Realm::intrinsics`.
    pub fn name(self) -> &'static str {
        match self {
            ElemType::Int8 => "Int8Array",
            ElemType::Uint8 => "Uint8Array",
            ElemType::Uint8C => "Uint8ClampedArray",
            ElemType::Int16 => "Int16Array",
            ElemType::Uint16 => "Uint16Array",
            ElemType::Int32 => "Int32Array",
            ElemType::Uint32 => "Uint32Array",
            ElemType::Float16 => "Float16Array",
            ElemType::Float32 => "Float32Array",
            ElemType::Float64 => "Float64Array",
            ElemType::BigInt64 => "BigInt64Array",
            ElemType::BigUint64 => "BigUint64Array",
        }
    }

    /// The key of the prototype in `Realm::intrinsics`.
    pub fn proto_name(self) -> &'static str {
        match self {
            ElemType::Int8 => "Int8ArrayPrototype",
            ElemType::Uint8 => "Uint8ArrayPrototype",
            ElemType::Uint8C => "Uint8ClampedArrayPrototype",
            ElemType::Int16 => "Int16ArrayPrototype",
            ElemType::Uint16 => "Uint16ArrayPrototype",
            ElemType::Int32 => "Int32ArrayPrototype",
            ElemType::Uint32 => "Uint32ArrayPrototype",
            ElemType::Float16 => "Float16ArrayPrototype",
            ElemType::Float32 => "Float32ArrayPrototype",
            ElemType::Float64 => "Float64ArrayPrototype",
            ElemType::BigInt64 => "BigInt64ArrayPrototype",
            ElemType::BigUint64 => "BigUint64ArrayPrototype",
        }
    }

    pub fn is_bigint(self) -> bool {
        matches!(self, ElemType::BigInt64 | ElemType::BigUint64)
    }
}

// ---- Conversions between numbers and bytes ----

/// Convert a number to binary16 with one rounding step (round to nearest, ties to even).
pub fn f64_to_f16_bits(x: f64) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 48) & 0x8000) as u16;
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let mant = bits & 0x000f_ffff_ffff_ffff;
    if exp == 0x7ff {
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 1023;
    if e > 15 {
        return sign | 0x7c00;
    }
    let round = |m: u64, rest: u64, half: u64| -> u16 {
        let up = rest > half || (rest == half && m & 1 == 1);
        m as u16 + up as u16
    };
    if e >= -14 {
        // A carry from the mantissa goes into the exponent. This gives the correct result, also for infinity.
        let m = (((e + 15) as u64) << 10) | (mant >> 42);
        return sign | round(m, mant & ((1 << 42) - 1), 1 << 41);
    }
    if e < -25 {
        return sign;
    }
    let full = (1u64 << 52) | mant;
    let shift = (42 + (-14 - e)) as u32;
    sign | round(full >> shift, full & ((1u64 << shift) - 1), 1u64 << (shift - 1))
}

pub fn f16_bits_to_f64(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = (h >> 10) & 0x1f;
    let mant = (h & 0x3ff) as f64;
    match exp {
        0 => sign * mant * 2f64.powi(-24),
        31 => {
            if mant == 0.0 {
                sign * f64::INFINITY
            } else {
                f64::NAN
            }
        }
        _ => sign * (1.0 + mant / 1024.0) * 2f64.powi(exp as i32 - 15),
    }
}

/// NumericToRawBytes, little-endian. The first `ty.size()` bytes of the result are the element.
pub fn encode(ty: ElemType, n: f64) -> [u8; 8] {
    let mut out = [0u8; 8];
    let i = crate::numconv::to_int32(n);
    match ty {
        ElemType::Int8 | ElemType::Uint8 => out[0] = i as u8,
        ElemType::Uint8C => {
            out[0] = if n.is_nan() { 0 } else { n.clamp(0.0, 255.0).round_ties_even() as u8 };
        }
        ElemType::Int16 | ElemType::Uint16 => out[..2].copy_from_slice(&(i as u16).to_le_bytes()),
        ElemType::Int32 | ElemType::Uint32 => out[..4].copy_from_slice(&i.to_le_bytes()),
        ElemType::Float16 => out[..2].copy_from_slice(&f64_to_f16_bits(n).to_le_bytes()),
        ElemType::Float32 => out[..4].copy_from_slice(&(n as f32).to_le_bytes()),
        ElemType::Float64 => out = n.to_le_bytes(),
        // `to_raw` converts the elements of these types. A number is never their value.
        ElemType::BigInt64 | ElemType::BigUint64 => {}
    }
    out
}

/// RawBytesToNumeric, little-endian. `b` has at least `ty.size()` bytes.
pub fn decode(ty: ElemType, b: &[u8]) -> f64 {
    match ty {
        ElemType::Int8 => b[0] as i8 as f64,
        ElemType::Uint8 | ElemType::Uint8C => b[0] as f64,
        ElemType::Int16 => i16::from_le_bytes([b[0], b[1]]) as f64,
        ElemType::Uint16 => u16::from_le_bytes([b[0], b[1]]) as f64,
        ElemType::Int32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        ElemType::Uint32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        ElemType::Float16 => f16_bits_to_f64(u16::from_le_bytes([b[0], b[1]])),
        ElemType::Float32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        ElemType::Float64 => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        ElemType::BigInt64 | ElemType::BigUint64 => 0.0,
    }
}

/// Convert a value to the bytes of an element: ToBigInt for a BigInt type, ToNumber for the other types.
pub fn to_raw(vm: &mut Vm, ty: ElemType, v: Value) -> JsResult<[u8; 8]> {
    if ty.is_bigint() {
        let b = vm.to_bigint(v)?;
        return Ok(vm.big(b).to_u64_wrapping().to_le_bytes());
    }
    Ok(encode(ty, vm.to_number(v)?))
}

/// The bytes of a value that already has the content type of `ty`: a BigInt for a BigInt type, a number for the other types.
pub fn raw_of(heap: &Heap, ty: ElemType, v: Value) -> [u8; 8] {
    match v.as_big() {
        Some(b) if ty.is_bigint() => heap.bigint(b).to_u64_wrapping().to_le_bytes(),
        _ => encode(ty, v.as_num().unwrap_or(f64::NAN)),
    }
}

/// RawBytesToNumeric, little-endian. `b` has at least `ty.size()` bytes. The result is a BigInt for a BigInt type.
pub fn from_raw(heap: &mut Heap, ty: ElemType, b: &[u8]) -> Value {
    let wide = |b: &[u8]| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    match ty {
        ElemType::BigInt64 => heap.alloc_bigint(Rc::new(BigInt::from_i64(wide(b) as i64))),
        ElemType::BigUint64 => heap.alloc_bigint(Rc::new(BigInt::from_u64(wide(b)))),
        _ => Value::num(decode(ty, b)),
    }
}

// ---- Access to the data of a buffer ----

/// The buffer object in `v`, if `v` is an ArrayBuffer or a SharedArrayBuffer.
pub fn buffer_of(heap: &Heap, v: Value) -> Option<ObjId> {
    v.as_obj().filter(|o| matches!(heap.obj(*o).kind, ObjectKind::ArrayBuffer(_)))
}

pub fn buf(heap: &Heap, o: ObjId) -> &BufferData {
    match &heap.obj(o).kind {
        ObjectKind::ArrayBuffer(d) => d,
        _ => unreachable!("the caller checked the kind of the object"),
    }
}

pub fn buf_mut(heap: &mut Heap, o: ObjId) -> &mut BufferData {
    match &mut heap.obj_mut(o).kind {
        ObjectKind::ArrayBuffer(d) => d,
        _ => unreachable!("the caller checked the kind of the object"),
    }
}

/// The view data in `o`, if `o` is a TypedArray.
pub fn typed_array(heap: &Heap, o: ObjId) -> Option<ViewData> {
    match &heap.obj(o).kind {
        ObjectKind::TypedArray(d) => Some(*d),
        _ => None,
    }
}

/// The length of a view in elements now. `None` if the buffer is detached or the view is out of bounds.
pub fn view_length(heap: &Heap, d: &ViewData) -> Option<usize> {
    let b = buf(heap, d.buffer);
    if b.detached {
        return None;
    }
    let total = b.len();
    match d.length {
        Some(l) => (d.offset + l * d.ty.size() <= total).then_some(l),
        None => (d.offset <= total).then(|| (total - d.offset) / d.ty.size()),
    }
}

impl Vm {
    /// ToIndex. The result is an integer from 0 to 2^53 - 1.
    pub fn to_index(&mut self, v: Value) -> JsResult<f64> {
        if v.is_undefined() {
            return Ok(0.0);
        }
        let n = self.to_integer(v)?;
        if !(0.0..=9007199254740991.0).contains(&n) {
            return self.range_err("Invalid index");
        }
        Ok(n)
    }

    /// GetPrototypeFromConstructor. When `new_target.prototype` is not an object, the result is `default`.
    pub fn proto_from_ctor(&mut self, new_target: Value, default: ObjId) -> JsResult<ObjId> {
        if let Some(nt) = new_target.as_obj() {
            let p = self.get(nt, PropKey::Atom(self.names.prototype), new_target)?;
            if let Some(p) = p.as_obj() {
                return Ok(p);
            }
            if matches!(self.heap.obj(nt).kind, ObjectKind::Proxy { handler, .. } if handler.is_null()) {
                return self.type_err("The proxy is revoked");
            }
            return self.default_proto_for(new_target, default);
        }
        Ok(default)
    }
}

/// Create the buffer object. A length that is too large throws a RangeError.
pub fn alloc_buffer(vm: &mut Vm, proto: ObjId, len: f64, max: Option<f64>, shared: bool) -> JsResult<ObjId> {
    if len > MAX_BYTES || max.is_some_and(|m| m > MAX_BYTES) {
        return vm.range_err("Array buffer allocation failed");
    }
    let len = len as usize;
    // `alloc_object` counts the bytes. A buffer that can grow counts its bytes of now.
    vm.heap_room(len, "Array buffer allocation failed")?;
    let (data, block) = if shared { (Vec::new(), Some(SharedBlock::new(vec![0; len]))) } else { (vec![0; len], None) };
    let d = BufferData { data, max_len: max.map(|m| m as usize), detached: false, shared, block, immutable: false, wasm: false };
    Ok(vm.heap.alloc_object(Value::obj(proto), ObjectKind::ArrayBuffer(Box::new(d))))
}

/// A new ArrayBuffer of fixed length with the default prototype. It owns the bytes.
pub fn buffer_from(vm: &mut Vm, data: Vec<u8>) -> JsResult<ObjId> {
    if data.len() as f64 > MAX_BYTES {
        return vm.range_err("Array buffer allocation failed");
    }
    vm.heap_room(data.len(), "Array buffer allocation failed")?;
    let proto = vm.realm.intrinsics["ArrayBufferPrototype"];
    let d = BufferData { data, max_len: None, detached: false, shared: false, block: None, immutable: false, wasm: false };
    Ok(vm.heap.alloc_object(Value::obj(proto), ObjectKind::ArrayBuffer(Box::new(d))))
}

/// A new ArrayBuffer of fixed length with the default prototype.
pub fn new_plain_buffer(vm: &mut Vm, len: f64) -> JsResult<ObjId> {
    let proto = vm.realm.intrinsics["ArrayBufferPrototype"];
    alloc_buffer(vm, proto, len, None, false)
}

/// A new SharedArrayBuffer object for a block that a second engine holds also.
pub fn new_shared_buffer(vm: &mut Vm, block: Arc<SharedBlock>, max_len: Option<usize>) -> ObjId {
    let proto = vm.realm.intrinsics["SharedArrayBufferPrototype"];
    let d = BufferData { data: Vec::new(), max_len, detached: false, shared: true, block: Some(block), immutable: false, wasm: false };
    vm.heap.alloc_object(Value::obj(proto), ObjectKind::ArrayBuffer(Box::new(d)))
}

/// Whether the buffer of a view is immutable.
pub fn is_immutable(heap: &Heap, buffer: ObjId) -> bool {
    buf(heap, buffer).immutable
}

/// Throw a TypeError if the buffer is immutable. An operation that writes bytes calls this before it reads its arguments.
pub fn check_mutable(vm: &mut Vm, buffer: ObjId) -> JsResult<()> {
    if is_immutable(&vm.heap, buffer) {
        return vm.type_err("The ArrayBuffer is immutable");
    }
    Ok(())
}

/// DetachArrayBuffer.
pub fn detach(vm: &mut Vm, o: ObjId) {
    let b = buf_mut(&mut vm.heap, o);
    b.data = Vec::new();
    b.detached = true;
}

/// The buffer for the new bytes of a `WebAssembly.Memory`. A buffer of fixed length is detached, and a new one gets the
/// bytes. A resizable buffer stays. The caller counted the bytes.
pub(crate) fn move_wasm_buffer(vm: &mut Vm, old: ObjId, data: Vec<u8>) -> ObjId {
    if buf(&vm.heap, old).max_len.is_some() {
        buf_mut(&mut vm.heap, old).data = data;
        return old;
    }
    detach(vm, old);
    new_wasm_buffer(vm, data, None)
}

/// A buffer for the bytes of a `WebAssembly.Memory`. The caller counted the bytes.
pub(crate) fn new_wasm_buffer(vm: &mut Vm, data: Vec<u8>, max_len: Option<usize>) -> ObjId {
    let proto = vm.realm.intrinsics["ArrayBufferPrototype"];
    let d = BufferData { data: Vec::new(), max_len, detached: false, shared: false, block: None, immutable: false, wasm: true };
    let o = vm.heap.alloc_object(Value::obj(proto), ObjectKind::ArrayBuffer(Box::new(d)));
    buf_mut(&mut vm.heap, o).data = data;
    o
}

/// HostResizeArrayBuffer of the WebAssembly JavaScript interface.
fn resize_wasm_buffer(vm: &mut Vm, o: ObjId, len: usize) -> JsResult<Value> {
    let old = buf(&vm.heap, o).data.len();
    if len < old || !len.is_multiple_of(crate::wasm::types::PAGE) {
        return vm.range_err("The length of the memory of a WebAssembly.Memory can only grow by whole pages");
    }
    match crate::wasm::interp::grow_bytes(vm, o, len) {
        Some(data) => buf_mut(&mut vm.heap, o).data = data,
        None => return vm.range_err("Array buffer allocation failed"),
    }
    Ok(Value::UNDEFINED)
}

/// The implementation of `$262.detachArrayBuffer`.
pub fn host_detach(vm: &mut Vm, v: Value) -> JsResult<Value> {
    match buffer_of(&vm.heap, v) {
        Some(o) if !buf(&vm.heap, o).shared && !buf(&vm.heap, o).immutable && !buf(&vm.heap, o).wasm => {
            detach(vm, o);
            Ok(Value::NULL)
        }
        _ => vm.type_err("detachArrayBuffer requires an ArrayBuffer"),
    }
}

// ---- Constructors ----

fn names(shared: bool) -> (&'static str, &'static str) {
    if shared {
        ("SharedArrayBuffer", "SharedArrayBufferPrototype")
    } else {
        ("ArrayBuffer", "ArrayBufferPrototype")
    }
}

/// Check that `this` is a buffer of the correct kind.
fn this_buffer(vm: &mut Vm, this: Value, shared: bool, method: &str) -> JsResult<ObjId> {
    if let Some(o) = buffer_of(&vm.heap, this) {
        if buf(&vm.heap, o).shared == shared {
            return Ok(o);
        }
    }
    vm.type_err(&format!("{}.prototype.{method} called on incompatible receiver", names(shared).0))
}

fn construct(vm: &mut Vm, args: &[Value], shared: bool) -> JsResult<Value> {
    let nt = vm.new_target;
    let (name, proto_name) = names(shared);
    if nt.is_undefined() {
        return vm.type_err(&format!("Constructor {name} requires 'new'"));
    }
    let len = vm.to_index(arg(args, 0))?;
    let mut max = None;
    if let Some(opts) = arg(args, 1).as_obj() {
        let k = vm.key("maxByteLength");
        let m = vm.get(opts, k, arg(args, 1))?;
        if !m.is_undefined() {
            max = Some(vm.to_index(m)?);
        }
    }
    if max.is_some_and(|m| len > m) {
        return vm.range_err("The length is larger than maxByteLength");
    }
    let default = vm.realm.intrinsics[proto_name];
    let proto = vm.proto_from_ctor(nt, default)?;
    if len <= MAX_BYTES {
        vm.make_room(len as usize, &[Value::obj(proto), nt]);
    }
    Ok(Value::obj(alloc_buffer(vm, proto, len, max, shared)?))
}

fn array_buffer_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, false)
}

fn shared_array_buffer_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, true)
}

fn array_buffer_is_view(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let is = arg(args, 0).as_obj().is_some_and(|o| matches!(vm.heap.obj(o).kind, ObjectKind::TypedArray(_) | ObjectKind::DataView(_)));
    Ok(Value::bool(is))
}

fn species_get(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

// ---- Getters ----

fn ab_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "byteLength")?;
    Ok(Value::num(buf(&vm.heap, o).data.len() as f64))
}

fn ab_max_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "maxByteLength")?;
    let b = buf(&vm.heap, o);
    let n = if b.detached { 0 } else { b.max_len.unwrap_or(b.data.len()) };
    Ok(Value::num(n as f64))
}

fn ab_resizable(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "resizable")?;
    Ok(Value::bool(buf(&vm.heap, o).max_len.is_some()))
}

fn ab_detached(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "detached")?;
    Ok(Value::bool(buf(&vm.heap, o).detached))
}

fn ab_immutable(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "immutable")?;
    Ok(Value::bool(buf(&vm.heap, o).immutable))
}

fn sab_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, true, "byteLength")?;
    Ok(Value::num(buf(&vm.heap, o).len() as f64))
}

fn sab_max_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, true, "maxByteLength")?;
    let b = buf(&vm.heap, o);
    Ok(Value::num(b.max_len.unwrap_or(b.len()) as f64))
}

fn sab_growable(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, true, "growable")?;
    Ok(Value::bool(buf(&vm.heap, o).max_len.is_some()))
}

// ---- Methods ----

fn slice(vm: &mut Vm, this: Value, args: &[Value], shared: bool) -> JsResult<Value> {
    let o = this_buffer(vm, this, shared, "slice")?;
    if buf(&vm.heap, o).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let len = buf(&vm.heap, o).len() as f64;
    let rel = |vm: &mut Vm, v: Value, default: f64| -> JsResult<f64> {
        if v.is_undefined() {
            return Ok(default);
        }
        let r = vm.to_integer(v)?;
        Ok(if r < 0.0 { (len + r).max(0.0) } else { r.min(len) })
    };
    let first = rel(vm, arg(args, 0), 0.0)?;
    let fin = rel(vm, arg(args, 1), len)?;
    let new_len = (fin - first).max(0.0);
    let default = Value::obj(vm.realm.intrinsics[names(shared).0]);
    let ctor = vm.species_constructor(o, default)?;
    let new = vm.construct(ctor, &[Value::num(new_len)], ctor)?;
    let n = match buffer_of(&vm.heap, new) {
        Some(n) if buf(&vm.heap, n).shared == shared => n,
        _ => return vm.type_err("The species constructor did not return a buffer of the correct kind"),
    };
    if buf(&vm.heap, n).detached {
        return vm.type_err("The new ArrayBuffer is detached");
    }
    check_mutable(vm, n)?;
    if n == o {
        return vm.type_err("The species constructor returned the same buffer");
    }
    if (buf(&vm.heap, n).len() as f64) < new_len {
        return vm.type_err("The new buffer is too small");
    }
    if buf(&vm.heap, o).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let (first, new_len) = (first as usize, new_len as usize);
    let cur = buf(&vm.heap, o).len();
    if first < cur {
        let count = new_len.min(cur - first);
        vm.tick((count / 8) as u64)?;
        let mut bytes = vec![0; count];
        buf(&vm.heap, o).read(first, &mut bytes);
        buf_mut(&mut vm.heap, n).write(0, &bytes);
    }
    Ok(new)
}

fn ab_slice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    slice(vm, this, args, false)
}

fn sab_slice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    slice(vm, this, args, true)
}

fn ab_resize(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "resize")?;
    let Some(max) = buf(&vm.heap, o).max_len else { return vm.type_err("The ArrayBuffer is not resizable") };
    let new_len = vm.to_index(arg(args, 0))?;
    if buf(&vm.heap, o).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    if new_len > max as f64 {
        return vm.range_err("The new length is larger than maxByteLength");
    }
    let new_len = new_len as usize;
    if buf(&vm.heap, o).wasm {
        return resize_wasm_buffer(vm, o, new_len);
    }
    let old = buf(&vm.heap, o).data.capacity();
    if new_len > old {
        vm.heap_room(new_len - old, "Array buffer allocation failed")?;
    }
    let data = &mut buf_mut(&mut vm.heap, o).data;
    data.resize(new_len, 0);
    let grown = data.capacity() - old;
    vm.heap.charge(grown);
    Ok(Value::UNDEFINED)
}

fn sab_grow(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, true, "grow")?;
    let Some(max) = buf(&vm.heap, o).max_len else { return vm.type_err("The SharedArrayBuffer is not growable") };
    let new_len = vm.to_index(arg(args, 0))?;
    if new_len > max as f64 {
        return vm.range_err("Invalid length for SharedArrayBuffer.prototype.grow");
    }
    // A second agent can grow the buffer at the same time. Thus the comparison and the change are one critical section.
    let block = buf(&vm.heap, o).block.clone().expect("a SharedArrayBuffer has a block");
    let mut bytes = lock(&block.bytes);
    if new_len < bytes.len() as f64 {
        drop(bytes);
        return vm.range_err("Invalid length for SharedArrayBuffer.prototype.grow");
    }
    let more = new_len as usize - bytes.len();
    if vm.heap.no_room(more) {
        drop(bytes);
        return vm.range_err("Array buffer allocation failed");
    }
    bytes.resize(new_len as usize, 0);
    vm.heap.charge(more);
    Ok(Value::UNDEFINED)
}

/// ArrayBufferCopyAndDetach.
fn transfer(vm: &mut Vm, this: Value, args: &[Value], preserve: bool, method: &str) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, method)?;
    let new_len = if arg(args, 0).is_undefined() { buf(&vm.heap, o).data.len() as f64 } else { vm.to_index(arg(args, 0))? };
    let b = buf(&vm.heap, o);
    if b.detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    if b.immutable {
        return vm.type_err("The ArrayBuffer is immutable");
    }
    if b.wasm {
        return vm.type_err("The ArrayBuffer is the memory of a WebAssembly.Memory");
    }
    let max = if preserve { b.max_len.map(|m| m as f64) } else { None };
    if max.is_some_and(|m| new_len > m) {
        return vm.range_err("The new length is larger than maxByteLength");
    }
    if new_len > MAX_BYTES {
        return vm.range_err("Array buffer allocation failed");
    }
    let old = buf(&vm.heap, o).data.capacity();
    if new_len as usize > old {
        vm.heap_room(new_len as usize - old, "Array buffer allocation failed")?;
    }
    let mut data = std::mem::take(&mut buf_mut(&mut vm.heap, o).data);
    data.resize(new_len as usize, 0);
    // The buffer became smaller: give the memory back.
    data.shrink_to_fit();
    vm.heap.charge(data.capacity().saturating_sub(old));
    detach(vm, o);
    let n = new_plain_buffer(vm, 0.0)?;
    let nb = buf_mut(&mut vm.heap, n);
    nb.data = data;
    nb.max_len = max.map(|m| m as usize);
    Ok(Value::obj(n))
}

fn ab_transfer(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    transfer(vm, this, args, true, "transfer")
}

fn ab_transfer_to_fixed_length(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    transfer(vm, this, args, false, "transferToFixedLength")
}

fn ab_transfer_to_immutable(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let new = transfer(vm, this, args, false, "transferToImmutable")?;
    if let Some(n) = new.as_obj() {
        buf_mut(&mut vm.heap, n).immutable = true;
    }
    Ok(new)
}

fn ab_slice_to_immutable(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_buffer(vm, this, false, "sliceToImmutable")?;
    if buf(&vm.heap, o).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let len = buf(&vm.heap, o).data.len() as f64;
    let rel = |vm: &mut Vm, v: Value, default: f64| -> JsResult<f64> {
        if v.is_undefined() {
            return Ok(default);
        }
        let r = vm.to_integer(v)?;
        Ok(if r < 0.0 { (len + r).max(0.0) } else { r.min(len) })
    };
    let first = rel(vm, arg(args, 0), 0.0)?;
    let fin = rel(vm, arg(args, 1), len)?;
    // The conversion of an argument can detach or resize the buffer.
    if buf(&vm.heap, o).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    if (buf(&vm.heap, o).data.len() as f64) < fin {
        return vm.range_err("The ArrayBuffer is now smaller than the end of the slice");
    }
    let (first, fin) = (first as usize, fin.max(first) as usize);
    vm.tick(((fin - first) / 8) as u64)?;
    let n = new_plain_buffer(vm, (fin - first) as f64)?;
    let bytes = buf(&vm.heap, o).data[first..fin].to_vec();
    let nb = buf_mut(&mut vm.heap, n);
    nb.write(0, &bytes);
    nb.immutable = true;
    Ok(Value::obj(n))
}

pub fn install(vm: &mut Vm) {
    let object_proto = vm.realm.object_proto;
    let (sym_tag, sym_species) = (vm.realm.sym_to_string_tag, vm.realm.sym_species);
    let base = |vm: &mut Vm, shared: bool, ctor: NativeFn| -> (ObjId, ObjId) {
        let (name, proto_name) = names(shared);
        let proto = vm.heap.alloc_object(Value::obj(object_proto), ObjectKind::Ordinary);
        let c = vm.make_ctor(name, 1, ctor, proto);
        vm.realm.intrinsics.insert(proto_name, proto);
        vm.realm.intrinsics.insert(name, c);
        let f = Value::obj(vm.make_native("get [Symbol.species]", 0, species_get, false));
        vm.heap.add_prop(c, PropKey::Symbol(sym_species), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);
        let tag = vm.str(name);
        vm.heap.add_prop(proto, PropKey::Symbol(sym_tag), CONFIGURABLE, tag, Value::UNDEFINED);
        (c, proto)
    };

    let (c, proto) = base(vm, false, array_buffer_ctor);
    vm.method(c, "isView", 1, array_buffer_is_view);
    vm.getter(proto, "byteLength", ab_byte_length);
    vm.getter(proto, "maxByteLength", ab_max_byte_length);
    vm.getter(proto, "resizable", ab_resizable);
    vm.getter(proto, "detached", ab_detached);
    vm.method(proto, "slice", 2, ab_slice);
    vm.method(proto, "resize", 1, ab_resize);
    vm.method(proto, "transfer", 0, ab_transfer);
    vm.method(proto, "transferToFixedLength", 0, ab_transfer_to_fixed_length);
    vm.getter(proto, "immutable", ab_immutable);
    vm.method(proto, "transferToImmutable", 0, ab_transfer_to_immutable);
    vm.method(proto, "sliceToImmutable", 2, ab_slice_to_immutable);

    let (_, proto) = base(vm, true, shared_array_buffer_ctor);
    vm.getter(proto, "byteLength", sab_byte_length);
    vm.getter(proto, "maxByteLength", sab_max_byte_length);
    vm.getter(proto, "growable", sab_growable);
    vm.method(proto, "slice", 2, sab_slice);
    vm.method(proto, "grow", 1, sab_grow);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float16_round_trip_and_rounding() {
        for h in [0u16, 1, 0x3ff, 0x400, 0x3c00, 0x7bff, 0x7c00, 0x8000, 0xfbff, 0xfc00] {
            assert_eq!(f64_to_f16_bits(f16_bits_to_f64(h)), h);
        }
        assert_eq!(f64_to_f16_bits(65520.0), 0x7c00);
        assert_eq!(f64_to_f16_bits(65519.99), 0x7bff);
        // A tie goes to the even mantissa.
        assert_eq!(f64_to_f16_bits(2f64.powi(-25)), 0);
        assert_eq!(f64_to_f16_bits(2f64.powi(-25) * 1.5), 1);
        assert_eq!(f64_to_f16_bits(1.0 + 2f64.powi(-11)), 0x3c00);
        assert_eq!(f64_to_f16_bits(1.0 + 3.0 * 2f64.powi(-11)), 0x3c02);
        assert!(f16_bits_to_f64(f64_to_f16_bits(f64::NAN)).is_nan());
    }

    #[test]
    fn integer_conversions_wrap_or_clamp() {
        assert_eq!(decode(ElemType::Int8, &encode(ElemType::Int8, 200.0)), -56.0);
        assert_eq!(decode(ElemType::Uint8C, &encode(ElemType::Uint8C, 300.0)), 255.0);
        assert_eq!(decode(ElemType::Uint8C, &encode(ElemType::Uint8C, 2.5)), 2.0);
        assert_eq!(decode(ElemType::Uint32, &encode(ElemType::Uint32, -1.0)), 4294967295.0);
    }
}
