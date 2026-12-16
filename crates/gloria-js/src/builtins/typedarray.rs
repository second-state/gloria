//! `%TypedArray%`, the concrete typed array constructors, and the behaviour of typed arrays as exotic objects.
//!
//! The object operations in `ops.rs` call the functions in the first section of this file.
//! Each function returns `None` when the key is not a numeric key. Then the ordinary operation continues.

use std::cmp::Ordering;

use super::arg;
use super::arraybuffer::*;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::numconv;
use crate::ops::{Prop, PropDesc};
use crate::value::*;

// ---- The exotic object behaviour ----

impl Vm {
    pub fn is_typed_array(&self, o: ObjId) -> bool {
        matches!(self.heap.obj(o).kind, ObjectKind::TypedArray(_))
    }
}

/// CanonicalNumericIndexString for a string that is not an array index.
fn canonical_numeric(s: &[u16]) -> bool {
    let Some(&c) = s.first() else { return false };
    if !((b'0' as u16..=b'9' as u16).contains(&c) || c == b'-' as u16 || c == b'I' as u16 || c == b'N' as u16) {
        return false;
    }
    if s == [b'-' as u16, b'0' as u16] {
        return true;
    }
    numconv::number_to_string(numconv::string_to_number(s)).encode_utf16().eq(s.iter().copied())
}

/// Classify a key. `None`: not a numeric key. `Some(None)`: a numeric key that is never a valid index.
/// `Some(Some(i))`: an integer index.
fn numeric_key(vm: &Vm, key: PropKey) -> Option<Option<usize>> {
    match key {
        PropKey::Index(i) => Some(Some(i as usize)),
        // An integer that is not an array index is larger than the largest buffer. Thus it is never valid.
        PropKey::Atom(a) => canonical_numeric(vm.heap.atom_data(a)).then_some(None),
        PropKey::Symbol(_) => None,
    }
}

/// Read element `i`. `None` if `i` is not a valid index now.
pub fn read(heap: &mut Heap, d: &ViewData, i: usize) -> Option<Value> {
    if !valid(heap, d, i) {
        return None;
    }
    let (p, size) = (d.offset + i * d.ty.size(), d.ty.size());
    let mut bytes = [0u8; 8];
    buf(heap, d.buffer).read(p, &mut bytes[..size]);
    Some(from_raw(heap, d.ty, &bytes))
}

/// IsValidIntegerIndex.
fn valid(heap: &Heap, d: &ViewData, i: usize) -> bool {
    view_length(heap, d).is_some_and(|len| i < len)
}

/// Write the bytes of an element at `i`. Do nothing if `i` is not a valid index now.
pub fn write(heap: &mut Heap, d: &ViewData, i: usize, raw: [u8; 8]) -> bool {
    if !valid(heap, d, i) || is_immutable(heap, d.buffer) {
        return false;
    }
    let (p, size) = (d.offset + i * d.ty.size(), d.ty.size());
    buf_mut(heap, d.buffer).write(p, &raw[..size]);
    true
}

/// Write a value that already has the content type of the view.
fn write_value(heap: &mut Heap, d: &ViewData, i: usize, v: Value) -> bool {
    let raw = raw_of(heap, d.ty, v);
    write(heap, d, i, raw)
}

const MIXED: &str = "Cannot mix BigInt and other types, use explicit conversions";

fn view(vm: &Vm, o: ObjId) -> ViewData {
    typed_array(&vm.heap, o).expect("the caller checked that the object is a typed array")
}

/// TypedArraySetElement: convert the value first, then write if the index is valid.
fn set_element(vm: &mut Vm, d: &ViewData, i: Option<usize>, value: Value) -> JsResult<()> {
    let raw = to_raw(vm, d.ty, value)?;
    if let Some(i) = i {
        write(&mut vm.heap, d, i, raw);
    }
    Ok(())
}

pub fn get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Option<Prop>> {
    let i = numeric_key(vm, key)?;
    let d = view(vm, o);
    // An element on an immutable buffer is not writable and not configurable.
    let flags = if is_immutable(&vm.heap, d.buffer) { ENUMERABLE } else { WEC };
    Some(i.and_then(|i| read(&mut vm.heap, &d, i)).map(|value| Prop::Data { value, flags }))
}

/// Whether a numeric key is a valid index now. `None`: not a numeric key.
fn has_own(vm: &Vm, o: ObjId, key: PropKey) -> Option<bool> {
    let i = numeric_key(vm, key)?;
    let d = view(vm, o);
    Some(i.is_some_and(|i| valid(&vm.heap, &d, i)))
}

pub fn get(vm: &mut Vm, o: ObjId, key: PropKey, _receiver: Value) -> JsResult<Option<Value>> {
    Ok(get_own(vm, o, key).map(|p| match p {
        Some(Prop::Data { value, .. }) => value,
        _ => Value::UNDEFINED,
    }))
}

pub fn has(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<Option<bool>> {
    Ok(has_own(vm, o, key))
}

pub fn set(vm: &mut Vm, o: ObjId, key: PropKey, value: Value, receiver: Value) -> JsResult<Option<bool>> {
    let Some(i) = numeric_key(vm, key) else { return Ok(None) };
    let d = view(vm, o);
    if is_immutable(&vm.heap, d.buffer) {
        return Ok(Some(false));
    }
    if receiver == Value::obj(o) {
        set_element(vm, &d, i, value)?;
        return Ok(Some(true));
    }
    if !i.is_some_and(|i| valid(&vm.heap, &d, i)) {
        return Ok(Some(true));
    }
    Ok(None)
}

pub fn define_own(vm: &mut Vm, o: ObjId, key: PropKey, desc: &PropDesc) -> JsResult<Option<bool>> {
    let Some(i) = numeric_key(vm, key) else { return Ok(None) };
    let d = view(vm, o);
    if !i.is_some_and(|i| valid(&vm.heap, &d, i)) {
        return Ok(Some(false));
    }
    if is_immutable(&vm.heap, d.buffer) {
        // Only a description that agrees with the element as it is now succeeds. It has no effect.
        let same = match (desc.value, i.and_then(|i| read(&mut vm.heap, &d, i))) {
            (Some(v), Some(cur)) => vm.same_value(v, cur),
            (Some(_), None) => false,
            (None, _) => true,
        };
        let ok = same && desc.configurable != Some(true) && desc.enumerable != Some(false) && !desc.is_accessor() && desc.writable != Some(true);
        return Ok(Some(ok));
    }
    if desc.configurable == Some(false) || desc.enumerable == Some(false) || desc.is_accessor() || desc.writable == Some(false) {
        return Ok(Some(false));
    }
    if let Some(v) = desc.value {
        set_element(vm, &d, i, v)?;
    }
    Ok(Some(true))
}

pub fn delete(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<Option<bool>> {
    Ok(has_own(vm, o, key).map(|h| !h))
}

pub fn own_keys(vm: &mut Vm, o: ObjId) -> Vec<PropKey> {
    let d = view(vm, o);
    let len = view_length(&vm.heap, &d).unwrap_or(0);
    let mut out: Vec<PropKey> = (0..len as u32).map(PropKey::Index).collect();
    let keys = vm.heap.shape_keys(vm.heap.obj(o).shape);
    out.extend(keys.iter().filter(|(k, _)| matches!(k, PropKey::Atom(_))).map(|(k, _)| *k));
    out.extend(keys.iter().filter(|(k, _)| matches!(k, PropKey::Symbol(_))).map(|(k, _)| *k));
    out
}

/// `[[PreventExtensions]]` fails for a typed array whose length can change (IsTypedArrayFixedLength is false).
/// The elements of such an array come and go. Thus the object cannot become "not extensible".
pub fn can_prevent_extensions(vm: &Vm, o: ObjId) -> bool {
    let Some(d) = typed_array(&vm.heap, o) else { return true };
    let b = buf(&vm.heap, d.buffer);
    d.length.is_some() && (b.max_len.is_none() || b.shared)
}

/// The length that an array iterator uses, if `o` is a typed array. A view that is out of bounds throws a TypeError.
pub fn iter_len(vm: &mut Vm, o: ObjId) -> Option<JsResult<f64>> {
    let d = typed_array(&vm.heap, o)?;
    Some(match view_length(&vm.heap, &d) {
        Some(l) => Ok(l as f64),
        None => vm.type_err("The typed array is detached or out of bounds"),
    })
}

// ---- Helpers ----

/// ValidateTypedArray. The result has the object, its view data, and its length now.
pub fn validate(vm: &mut Vm, v: Value) -> JsResult<(ObjId, ViewData, usize)> {
    let Some((o, d)) = v.as_obj().and_then(|o| typed_array(&vm.heap, o).map(|d| (o, d))) else {
        return vm.type_err("The value is not a typed array");
    };
    match view_length(&vm.heap, &d) {
        Some(len) => Ok((o, d, len)),
        None => vm.type_err("The typed array is detached or out of bounds"),
    }
}

/// ValidateTypedArray for a method that writes. An immutable buffer throws a TypeError.
fn validate_write(vm: &mut Vm, v: Value) -> JsResult<(ObjId, ViewData, usize)> {
    let r = validate(vm, v)?;
    check_mutable(vm, r.1.buffer)?;
    Ok(r)
}

/// `this` must be a typed array. It can be out of bounds.
fn this_view(vm: &mut Vm, this: Value) -> JsResult<(ObjId, ViewData)> {
    match this.as_obj().and_then(|o| typed_array(&vm.heap, o).map(|d| (o, d))) {
        Some(r) => Ok(r),
        None => vm.type_err("The receiver is not a typed array"),
    }
}

fn elem(vm: &mut Vm, d: &ViewData, i: usize) -> Value {
    read(&mut vm.heap, d, i).unwrap_or(Value::UNDEFINED)
}

fn callback(vm: &mut Vm, v: Value) -> JsResult<Value> {
    if !vm.is_callable(v) {
        let what = vm.describe(v);
        return vm.type_err(&format!("{what} is not a function"));
    }
    Ok(v)
}

/// Relative index: a negative number counts from the end. The result is then clamped between 0 and `len`.
fn rel_index(vm: &mut Vm, v: Value, len: f64, default: f64) -> JsResult<f64> {
    if v.is_undefined() {
        return Ok(default);
    }
    let r = vm.to_integer(v)?;
    Ok(if r < 0.0 { (len + r).max(0.0) } else { r.min(len) })
}

fn make(vm: &mut Vm, proto: ObjId, d: ViewData) -> ObjId {
    vm.heap.alloc_object(Value::obj(proto), ObjectKind::TypedArray(d))
}

/// Create a typed array with a new buffer of `len` elements.
pub(super) fn create_with_len(vm: &mut Vm, ty: ElemType, proto: ObjId, len: f64) -> JsResult<ObjId> {
    let buffer = new_plain_buffer(vm, len * ty.size() as f64)?;
    Ok(make(vm, proto, ViewData { buffer, ty, offset: 0, length: Some(len as usize) }))
}

/// TypedArrayCreateSameType.
fn create_same_type(vm: &mut Vm, ty: ElemType, len: usize) -> JsResult<(ObjId, ViewData)> {
    let proto = vm.realm.intrinsics[ty.proto_name()];
    let o = create_with_len(vm, ty, proto, len as f64)?;
    Ok((o, view(vm, o)))
}

/// TypedArrayCreateFromCtor.
/// The caller writes elements into the result, unless the arguments start with a buffer (`subarray`).
fn create_from_ctor(vm: &mut Vm, ctor: Value, args: &[Value]) -> JsResult<(ObjId, ViewData)> {
    let new = vm.construct(ctor, args, ctor)?;
    let (o, d, len) = validate(vm, new)?;
    if args.len() == 1 {
        check_mutable(vm, d.buffer)?;
    }
    if let [n] = args {
        if n.as_num().is_some_and(|n| (len as f64) < n) {
            return vm.type_err("The new typed array is too short");
        }
    }
    Ok((o, d))
}

/// TypedArraySpeciesCreate.
fn species_create(vm: &mut Vm, o: ObjId, ty: ElemType, args: &[Value]) -> JsResult<(ObjId, ViewData)> {
    let default = Value::obj(vm.realm.intrinsics[ty.name()]);
    let ctor = vm.species_constructor(o, default)?;
    let (new, d) = create_from_ctor(vm, ctor, args)?;
    if d.ty.is_bigint() != ty.is_bigint() {
        return vm.type_err(MIXED);
    }
    Ok((new, d))
}

/// IteratorToList with a method that the caller already read.
fn iter_to_list(vm: &mut Vm, src: Value, method: Value) -> JsResult<Vec<Value>> {
    let it = vm.call(method, src, &[])?;
    let Some(o) = it.as_obj() else { return vm.type_err("Result of the Symbol.iterator method is not an object") };
    let next = vm.get(o, PropKey::Atom(vm.names.next), it)?;
    let mut out = Vec::new();
    loop {
        vm.tick(4)?;
        match vm.iter_step(it, next)? {
            Some(v) => out.push(v),
            None => return Ok(out),
        }
    }
}

/// GetMethod(v, @@iterator).
fn iterator_method(vm: &mut Vm, v: Value) -> JsResult<Option<Value>> {
    let m = vm.get_v(v, PropKey::Symbol(vm.realm.sym_iterator))?;
    if m.is_nullish() {
        return Ok(None);
    }
    Ok(Some(callback(vm, m)?))
}

fn length_of_array_like(vm: &mut Vm, o: ObjId) -> JsResult<f64> {
    let l = vm.get(o, PropKey::Atom(vm.names.length), Value::obj(o))?;
    vm.to_length(l)
}

// ---- Constructors ----

fn abstract_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.type_err("Abstract class TypedArray not directly constructable")
}

/// InitializeTypedArrayFromArrayBuffer.
fn from_buffer(vm: &mut Vm, ty: ElemType, proto: ObjId, buffer: ObjId, byte_offset: Value, length: Value) -> JsResult<ObjId> {
    let size = ty.size() as f64;
    let offset = vm.to_index(byte_offset)?;
    if offset % size != 0.0 {
        return vm.range_err("The start offset of a typed array must be a multiple of the element size");
    }
    let new_length = if length.is_undefined() { None } else { Some(vm.to_index(length)?) };
    let b = buf(&vm.heap, buffer);
    if b.detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let (total, fixed) = (b.len() as f64, b.max_len.is_none());
    let length = match new_length {
        None if !fixed => {
            if offset > total {
                return vm.range_err("The start offset is outside the bounds of the buffer");
            }
            None
        }
        None => {
            if total % size != 0.0 || offset > total {
                return vm.range_err("The byte length of the buffer does not fit the typed array");
            }
            Some(((total - offset) / size) as usize)
        }
        Some(l) => {
            if offset + l * size > total {
                return vm.range_err("The typed array is outside the bounds of the buffer");
            }
            Some(l as usize)
        }
    };
    Ok(make(vm, proto, ViewData { buffer, ty, offset: offset as usize, length }))
}

/// Copy the elements of the typed array `src` into the start of `dst`. Both are in bounds, and `dst` has sufficient length.
fn copy_elements(vm: &mut Vm, dst: &ViewData, dst_start: usize, src: &ViewData, len: usize) {
    if src.ty == dst.ty {
        let size = src.ty.size();
        let mut bytes = vec![0; len * size];
        buf(&vm.heap, src.buffer).read(src.offset, &mut bytes);
        buf_mut(&mut vm.heap, dst.buffer).write(dst.offset + dst_start * size, &bytes);
    } else {
        // The caller checked that the two views have the same content type. Thus no conversion can throw.
        let values: Vec<Value> = (0..len).map(|i| elem(vm, src, i)).collect();
        for (i, v) in values.into_iter().enumerate() {
            write_value(&mut vm.heap, dst, dst_start + i, v);
        }
    }
}

fn ctor<const T: usize>(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let ty = ElemType::ALL[T];
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err(&format!("Constructor {} requires 'new'", ty.name()));
    }
    let default = vm.realm.intrinsics[ty.proto_name()];
    let first = arg(args, 0);
    let Some(src) = first.as_obj() else {
        let len = vm.to_index(first)?;
        let proto = vm.proto_from_ctor(nt, default)?;
        let bytes = len * ty.size() as f64;
        if bytes <= super::arraybuffer::MAX_BYTES {
            vm.make_room(bytes as usize, &[Value::obj(proto), nt]);
        }
        return Ok(Value::obj(create_with_len(vm, ty, proto, len)?));
    };
    let proto = vm.proto_from_ctor(nt, default)?;
    if let Some(sd) = typed_array(&vm.heap, src) {
        let Some(len) = view_length(&vm.heap, &sd) else { return vm.type_err("The source typed array is detached or out of bounds") };
        let o = create_with_len(vm, ty, proto, len as f64)?;
        if sd.ty.is_bigint() != ty.is_bigint() {
            return vm.type_err(MIXED);
        }
        let d = view(vm, o);
        copy_elements(vm, &d, 0, &sd, len);
        return Ok(Value::obj(o));
    }
    if buffer_of(&vm.heap, first).is_some() {
        return Ok(Value::obj(from_buffer(vm, ty, proto, src, arg(args, 1), arg(args, 2))?));
    }
    if let Some(method) = iterator_method(vm, first)? {
        let values = iter_to_list(vm, first, method)?;
        let o = create_with_len(vm, ty, proto, values.len() as f64)?;
        let d = view(vm, o);
        for (i, v) in values.into_iter().enumerate() {
            set_element(vm, &d, Some(i), v)?;
        }
        return Ok(Value::obj(o));
    }
    let len = length_of_array_like(vm, src)?;
    let o = create_with_len(vm, ty, proto, len)?;
    let d = view(vm, o);
    for i in 0..len as usize {
        vm.tick(4)?;
        let v = vm.get(src, PropKey::Index(i as u32), first)?;
        set_element(vm, &d, Some(i), v)?;
    }
    Ok(Value::obj(o))
}

fn species_get(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

fn ta_from(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (source, mapfn, this_arg) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !vm.is_constructor(this) {
        return vm.type_err("TypedArray.from: the receiver is not a constructor");
    }
    if !mapfn.is_undefined() {
        callback(vm, mapfn)?;
    }
    let map = |vm: &mut Vm, v: Value, i: usize| -> JsResult<Value> {
        if mapfn.is_undefined() {
            Ok(v)
        } else {
            vm.call(mapfn, this_arg, &[v, Value::num(i as f64)])
        }
    };
    if let Some(method) = iterator_method(vm, source)? {
        let values = iter_to_list(vm, source, method)?;
        let (o, d) = create_from_ctor(vm, this, &[Value::num(values.len() as f64)])?;
        for (i, v) in values.into_iter().enumerate() {
            let v = map(vm, v, i)?;
            set_element(vm, &d, Some(i), v)?;
        }
        return Ok(Value::obj(o));
    }
    let src = vm.to_object(source)?;
    let len = length_of_array_like(vm, src)?;
    let (o, d) = create_from_ctor(vm, this, &[Value::num(len)])?;
    let mut i = 0usize;
    while (i as f64) < len {
        vm.tick(4)?;
        let k = vm.key_from_f64(i as f64);
        let v = vm.get(src, k, Value::obj(src))?;
        let v = map(vm, v, i)?;
        set_element(vm, &d, Some(i), v)?;
        i += 1;
    }
    Ok(Value::obj(o))
}

fn ta_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.is_constructor(this) {
        return vm.type_err("TypedArray.of: the receiver is not a constructor");
    }
    let (o, d) = create_from_ctor(vm, this, &[Value::num(args.len() as f64)])?;
    for (i, v) in args.iter().enumerate() {
        set_element(vm, &d, Some(i), *v)?;
    }
    Ok(Value::obj(o))
}

// ---- Getters ----

fn get_buffer(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d) = this_view(vm, this)?;
    Ok(Value::obj(d.buffer))
}

fn get_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d) = this_view(vm, this)?;
    Ok(Value::num((view_length(&vm.heap, &d).unwrap_or(0) * d.ty.size()) as f64))
}

fn get_byte_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d) = this_view(vm, this)?;
    Ok(Value::num(view_length(&vm.heap, &d).map_or(0, |_| d.offset) as f64))
}

fn get_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d) = this_view(vm, this)?;
    Ok(Value::num(view_length(&vm.heap, &d).unwrap_or(0) as f64))
}

fn get_to_string_tag(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(match this.as_obj().and_then(|o| typed_array(&vm.heap, o)) {
        Some(d) => vm.str(d.ty.name()),
        None => Value::UNDEFINED,
    })
}

// ---- Methods that read ----

fn ta_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let r = vm.to_integer(arg(args, 0))?;
    let k = if r >= 0.0 { r } else { len as f64 + r };
    if k < 0.0 || k >= len as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(elem(vm, &d, k as usize))
}

#[derive(Clone, Copy, PartialEq)]
enum Each {
    Visit,
    Some,
    Every,
}

fn each(vm: &mut Vm, this: Value, args: &[Value], mode: Each) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let f = callback(vm, arg(args, 0))?;
    for k in 0..len {
        vm.tick(2)?;
        let v = elem(vm, &d, k);
        let r = vm.call(f, arg(args, 1), &[v, Value::num(k as f64), this])?;
        let r = vm.to_boolean(r);
        match mode {
            Each::Some if r => return Ok(Value::TRUE),
            Each::Every if !r => return Ok(Value::FALSE),
            _ => {}
        }
    }
    Ok(match mode {
        Each::Visit => Value::UNDEFINED,
        Each::Some => Value::FALSE,
        Each::Every => Value::TRUE,
    })
}

fn ta_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Visit)
}
fn ta_some(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Some)
}
fn ta_every(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Every)
}

/// The four `find` methods: search from the front or from the back, and return the value or the index.
fn find(vm: &mut Vm, this: Value, args: &[Value], from_end: bool, want_index: bool) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let f = callback(vm, arg(args, 0))?;
    for n in 0..len {
        vm.tick(2)?;
        let k = if from_end { len - 1 - n } else { n };
        let v = elem(vm, &d, k);
        let r = vm.call(f, arg(args, 1), &[v, Value::num(k as f64), this])?;
        if vm.to_boolean(r) {
            return Ok(if want_index { Value::num(k as f64) } else { v });
        }
    }
    Ok(if want_index { Value::int(-1) } else { Value::UNDEFINED })
}

fn ta_find(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, false, false)
}
fn ta_find_index(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, false, true)
}
fn ta_find_last(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, true, false)
}
fn ta_find_last_index(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, true, true)
}

fn reduce(vm: &mut Vm, this: Value, args: &[Value], right: bool) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let f = callback(vm, arg(args, 0))?;
    let mut n = 0;
    let at = |n: usize| if right { len - 1 - n } else { n };
    let mut acc = if args.len() > 1 {
        args[1]
    } else {
        if len == 0 {
            return vm.type_err("Reduce of empty array with no initial value");
        }
        n = 1;
        elem(vm, &d, at(0))
    };
    while n < len {
        vm.tick(2)?;
        let k = at(n);
        let v = elem(vm, &d, k);
        acc = vm.call(f, Value::UNDEFINED, &[acc, v, Value::num(k as f64), this])?;
        n += 1;
    }
    Ok(acc)
}

fn ta_reduce(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    reduce(vm, this, args, false)
}
fn ta_reduce_right(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    reduce(vm, this, args, true)
}

fn ta_includes(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    if len == 0 {
        return Ok(Value::FALSE);
    }
    let n = vm.to_integer(arg(args, 1))?;
    let mut k = if n >= 0.0 { n } else { (len as f64 + n).max(0.0) };
    while k < len as f64 {
        vm.tick(1)?;
        let v = elem(vm, &d, k as usize);
        if vm.same_value_zero(v, arg(args, 0)) {
            return Ok(Value::TRUE);
        }
        k += 1.0;
    }
    Ok(Value::FALSE)
}

fn ta_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    if len == 0 {
        return Ok(Value::int(-1));
    }
    let n = vm.to_integer(arg(args, 1))?;
    let mut k = if n >= 0.0 { n } else { (len as f64 + n).max(0.0) };
    while k < len as f64 {
        vm.tick(1)?;
        if let Some(v) = read(&mut vm.heap, &d, k as usize) {
            if vm.strict_equals(v, arg(args, 0)) {
                return Ok(Value::num(k));
            }
        }
        k += 1.0;
    }
    Ok(Value::int(-1))
}

fn ta_last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    if len == 0 {
        return Ok(Value::int(-1));
    }
    let len = len as f64;
    let n = if args.len() > 1 { vm.to_integer(args[1])? } else { len - 1.0 };
    let mut k = if n >= 0.0 { n.min(len - 1.0) } else { len + n };
    while k >= 0.0 {
        vm.tick(1)?;
        if let Some(v) = read(&mut vm.heap, &d, k as usize) {
            if vm.strict_equals(v, arg(args, 0)) {
                return Ok(Value::num(k));
            }
        }
        k -= 1.0;
    }
    Ok(Value::int(-1))
}

fn ta_join(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let sep: Vec<u16> = if arg(args, 0).is_undefined() { vec![b',' as u16] } else { vm.to_u16(arg(args, 0))?.to_vec() };
    let mut out: Vec<u16> = Vec::new();
    for k in 0..len {
        vm.tick(2 + (sep.len() / 16) as u64)?;
        if k > 0 {
            out.extend_from_slice(&sep);
        }
        if let Some(v) = read(&mut vm.heap, &d, k) {
            out.extend_from_slice(&vm.to_u16(v)?);
        }
        vm.check_str_len(out.len())?;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn ta_to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let key = vm.key("toLocaleString");
    let mut out: Vec<u16> = Vec::new();
    for k in 0..len {
        vm.tick(4)?;
        if k > 0 {
            out.push(b',' as u16);
        }
        if let Some(v) = read(&mut vm.heap, &d, k) {
            let f = vm.get_v(v, key)?;
            let s = vm.call(f, v, &[arg(args, 0), arg(args, 1)])?;
            out.extend_from_slice(&vm.to_u16(s)?);
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn make_iter(vm: &mut Vm, this: Value, kind: u8) -> JsResult<Value> {
    validate(vm, this)?;
    let it = vm.heap.alloc_object(Value::obj(vm.realm.array_iter_proto), ObjectKind::ArrayIter { target: this, index: 0, kind });
    Ok(Value::obj(it))
}

fn ta_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, 0)
}
fn ta_values(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, 1)
}
fn ta_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, 2)
}

// ---- Methods that write ----

fn ta_copy_within(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate_write(vm, this)?;
    let lenf = len as f64;
    let to = rel_index(vm, arg(args, 0), lenf, 0.0)?;
    let from = rel_index(vm, arg(args, 1), lenf, 0.0)?;
    let fin = rel_index(vm, arg(args, 2), lenf, lenf)?;
    let count = (fin - from).min(lenf - to);
    if count > 0.0 {
        let Some(len) = view_length(&vm.heap, &d) else { return vm.type_err("The typed array is detached or out of bounds") };
        let size = d.ty.size();
        let limit = d.offset + len * size;
        vm.tick(count as u64 * size as u64)?;
        let (mut to, mut from, mut n) = (d.offset + to as usize * size, d.offset + from as usize * size, count as usize * size);
        let back = from < to && to < from + n;
        if back {
            from += n - 1;
            to += n - 1;
        }
        buf_mut(&mut vm.heap, d.buffer).with_bytes(|data| {
            while n > 0 {
                if from < limit && to < limit {
                    data[to] = data[from];
                }
                if back {
                    // The loop stops before the indexes go below zero, because `n` counts the bytes.
                    from = from.wrapping_sub(1);
                    to = to.wrapping_sub(1);
                } else {
                    from += 1;
                    to += 1;
                }
                n -= 1;
            }
        });
    }
    Ok(this)
}

fn ta_fill(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate_write(vm, this)?;
    let value = to_raw(vm, d.ty, arg(args, 0))?;
    let lenf = len as f64;
    let start = rel_index(vm, arg(args, 1), lenf, 0.0)?;
    let end = rel_index(vm, arg(args, 2), lenf, lenf)?;
    let Some(len) = view_length(&vm.heap, &d) else { return vm.type_err("The typed array is detached or out of bounds") };
    let end = (end as usize).min(len);
    vm.tick((end.saturating_sub(start as usize) / 8) as u64)?;
    for k in start as usize..end {
        write(&mut vm.heap, &d, k, value);
    }
    Ok(this)
}

fn ta_filter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (o, d, len) = validate(vm, this)?;
    let f = callback(vm, arg(args, 0))?;
    let mut kept = Vec::new();
    for k in 0..len {
        vm.tick(2)?;
        let v = elem(vm, &d, k);
        let r = vm.call(f, arg(args, 1), &[v, Value::num(k as f64), this])?;
        if vm.to_boolean(r) {
            kept.push(v);
        }
    }
    let (a, ad) = species_create(vm, o, d.ty, &[Value::num(kept.len() as f64)])?;
    for (i, v) in kept.into_iter().enumerate() {
        set_element(vm, &ad, Some(i), v)?;
    }
    Ok(Value::obj(a))
}

fn ta_map(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (o, d, len) = validate(vm, this)?;
    let f = callback(vm, arg(args, 0))?;
    let (a, ad) = species_create(vm, o, d.ty, &[Value::num(len as f64)])?;
    for k in 0..len {
        vm.tick(2)?;
        let v = elem(vm, &d, k);
        let r = vm.call(f, arg(args, 1), &[v, Value::num(k as f64), this])?;
        set_element(vm, &ad, Some(k), r)?;
    }
    Ok(Value::obj(a))
}

fn ta_reverse(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate_write(vm, this)?;
    let size = d.ty.size();
    buf_mut(&mut vm.heap, d.buffer).with_bytes(|data| {
        let data = &mut data[d.offset..d.offset + len * size];
        for i in 0..len / 2 {
            let j = len - 1 - i;
            for b in 0..size {
                data.swap(i * size + b, j * size + b);
            }
        }
    });
    Ok(this)
}

fn ta_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d) = this_view(vm, this)?;
    check_mutable(vm, d.buffer)?;
    let offset = vm.to_integer(arg(args, 1))?;
    if offset < 0.0 {
        return vm.range_err("The offset is out of bounds");
    }
    let source = arg(args, 0);
    let oob = "The typed array is detached or out of bounds";
    if let Some(sd) = source.as_obj().and_then(|o| typed_array(&vm.heap, o)) {
        let Some(target_len) = view_length(&vm.heap, &d) else { return vm.type_err(oob) };
        let Some(src_len) = view_length(&vm.heap, &sd) else { return vm.type_err(oob) };
        if sd.ty.is_bigint() != d.ty.is_bigint() {
            return vm.type_err(MIXED);
        }
        if src_len as f64 + offset > target_len as f64 {
            return vm.range_err("The offset is out of bounds");
        }
        copy_elements(vm, &d, offset as usize, &sd, src_len);
        return Ok(Value::UNDEFINED);
    }
    let Some(target_len) = view_length(&vm.heap, &d) else { return vm.type_err(oob) };
    let src = vm.to_object(source)?;
    let src_len = length_of_array_like(vm, src)?;
    if src_len + offset > target_len as f64 {
        return vm.range_err("The offset is out of bounds");
    }
    let offset = offset as usize;
    for k in 0..src_len as usize {
        vm.tick(4)?;
        let v = vm.get(src, PropKey::Index(k as u32), Value::obj(src))?;
        set_element(vm, &d, Some(offset + k), v)?;
    }
    Ok(Value::UNDEFINED)
}

fn ta_slice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (o, d, len) = validate(vm, this)?;
    let lenf = len as f64;
    let start = rel_index(vm, arg(args, 0), lenf, 0.0)? as usize;
    let fin = rel_index(vm, arg(args, 1), lenf, lenf)? as usize;
    let count = fin.saturating_sub(start);
    let (a, ad) = species_create(vm, o, d.ty, &[Value::num(count as f64)])?;
    if count == 0 {
        return Ok(Value::obj(a));
    }
    let Some(len) = view_length(&vm.heap, &d) else { return vm.type_err("The typed array is detached or out of bounds") };
    let fin = fin.min(len);
    let count = fin.saturating_sub(start);
    if ad.ty == d.ty {
        // The specification copies one byte at a time, and the two views can be on the same bytes: on one buffer,
        // or on two SharedArrayBuffer objects of one block.
        let size = d.ty.size();
        let (from, to) = (d.offset + start * size, ad.offset);
        let room = |buffer: ObjId, at: usize| buf(&vm.heap, buffer).len().saturating_sub(at);
        let bytes = (count * size).min(room(d.buffer, from)).min(room(ad.buffer, to));
        if d.buffer == ad.buffer {
            vm.tick(bytes as u64)?;
            buf_mut(&mut vm.heap, d.buffer).with_bytes(|data| (0..bytes).for_each(|i| data[to + i] = data[from + i]));
        } else {
            let mut part = [0; 4096];
            let step = if buf(&vm.heap, d.buffer).shared && buf(&vm.heap, ad.buffer).shared { 1 } else { part.len() };
            vm.tick((if step == 1 { bytes } else { bytes / 8 }) as u64)?;
            for done in (0..bytes).step_by(step) {
                let n = step.min(bytes - done);
                buf(&vm.heap, d.buffer).read(from + done, &mut part[..n]);
                buf_mut(&mut vm.heap, ad.buffer).write(to + done, &part[..n]);
            }
        }
    } else {
        vm.tick(count as u64 * 2)?;
        for (n, k) in (start..fin).enumerate() {
            let v = elem(vm, &d, k);
            set_element(vm, &ad, Some(n), v)?;
        }
    }
    Ok(Value::obj(a))
}

fn compare(vm: &mut Vm, cmp: Value, a: Value, b: Value) -> JsResult<Ordering> {
    if !cmp.is_undefined() {
        let r = vm.call(cmp, Value::UNDEFINED, &[a, b])?;
        let n = vm.to_number(r)?;
        return Ok(if n < 0.0 {
            Ordering::Less
        } else if n > 0.0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        });
    }
    if a.is_bigint() && b.is_bigint() {
        return Ok(vm.big(a).cmp(&vm.big(b)));
    }
    let (x, y) = (a.as_num().unwrap_or(f64::NAN), b.as_num().unwrap_or(f64::NAN));
    Ok(match (x.is_nan(), y.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        // The total order puts -0 before +0, as the specification requires.
        (false, false) => x.total_cmp(&y),
    })
}

/// Stable merge sort. The compare function can throw, so this code does not use the standard library sort.
fn merge_sort(vm: &mut Vm, cmp: Value, v: Vec<Value>) -> JsResult<Vec<Value>> {
    if v.len() <= 1 {
        return Ok(v);
    }
    vm.tick(v.len() as u64)?;
    let mid = v.len() / 2;
    let left = merge_sort(vm, cmp, v[..mid].to_vec())?;
    let right = merge_sort(vm, cmp, v[mid..].to_vec())?;
    let mut out = Vec::with_capacity(v.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if compare(vm, cmp, right[j], left[i])? == Ordering::Less {
            out.push(right[j]);
            j += 1;
        } else {
            out.push(left[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&left[i..]);
    out.extend_from_slice(&right[j..]);
    Ok(out)
}

fn sorted_values(vm: &mut Vm, d: &ViewData, len: usize, cmp: Value) -> JsResult<Vec<Value>> {
    let values: Vec<Value> = (0..len).map(|k| elem(vm, d, k)).collect();
    merge_sort(vm, cmp, values)
}

fn check_comparefn(vm: &mut Vm, cmp: Value) -> JsResult<()> {
    if !cmp.is_undefined() && !vm.is_callable(cmp) {
        return vm.type_err("The comparison function must be either a function or undefined");
    }
    Ok(())
}

fn ta_sort(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    check_comparefn(vm, arg(args, 0))?;
    let (_, d, len) = validate_write(vm, this)?;
    let sorted = sorted_values(vm, &d, len, arg(args, 0))?;
    for (i, v) in sorted.into_iter().enumerate() {
        write_value(&mut vm.heap, &d, i, v);
    }
    Ok(this)
}

fn ta_subarray(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (o, d) = this_view(vm, this)?;
    let src_len = view_length(&vm.heap, &d).unwrap_or(0) as f64;
    let begin = rel_index(vm, arg(args, 0), src_len, 0.0)?;
    let begin_offset = Value::num(d.offset as f64 + begin * d.ty.size() as f64);
    let buffer = Value::obj(d.buffer);
    let (a, _) = if d.length.is_none() && arg(args, 1).is_undefined() {
        species_create(vm, o, d.ty, &[buffer, begin_offset])?
    } else {
        let end = rel_index(vm, arg(args, 1), src_len, src_len)?;
        species_create(vm, o, d.ty, &[buffer, begin_offset, Value::num((end - begin).max(0.0))])?
    };
    Ok(Value::obj(a))
}

// ---- Methods that copy ----

fn ta_to_reversed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let (a, ad) = create_same_type(vm, d.ty, len)?;
    copy_elements(vm, &ad, 0, &d, len);
    ta_reverse(vm, Value::obj(a), &[])
}

fn ta_to_sorted(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    check_comparefn(vm, arg(args, 0))?;
    let (_, d, len) = validate(vm, this)?;
    let (a, ad) = create_same_type(vm, d.ty, len)?;
    let sorted = sorted_values(vm, &d, len, arg(args, 0))?;
    for (i, v) in sorted.into_iter().enumerate() {
        write_value(&mut vm.heap, &ad, i, v);
    }
    Ok(Value::obj(a))
}

fn ta_with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, d, len) = validate(vm, this)?;
    let r = vm.to_integer(arg(args, 0))?;
    let index = if r >= 0.0 { r } else { len as f64 + r };
    let value = to_raw(vm, d.ty, arg(args, 1))?;
    if index < 0.0 || view_length(&vm.heap, &d).is_none_or(|l| index >= l as f64) {
        return vm.range_err("Invalid typed array index");
    }
    let (a, ad) = create_same_type(vm, d.ty, len)?;
    for k in 0..len {
        // An element that is out of bounds now reads as `undefined`. Its conversion throws for a BigInt type.
        let raw = if k as f64 == index {
            value
        } else {
            let v = elem(vm, &d, k);
            to_raw(vm, d.ty, v)?
        };
        write(&mut vm.heap, &ad, k, raw);
    }
    Ok(Value::obj(a))
}

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let (object_proto, array_proto) = (vm.realm.object_proto, vm.realm.array_proto);
    let (sym_iterator, sym_tag, sym_species) = (vm.realm.sym_iterator, vm.realm.sym_to_string_tag, vm.realm.sym_species);

    // %TypedArray% is not a property of the global object.
    let proto = vm.heap.alloc_object(Value::obj(object_proto), ObjectKind::Ordinary);
    let base = vm.make_native("TypedArray", 0, abstract_ctor, true);
    vm.heap.add_prop(base, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), WC, Value::obj(base), Value::UNDEFINED);
    vm.realm.intrinsics.insert("TypedArray", base);
    vm.realm.intrinsics.insert("TypedArrayPrototype", proto);
    vm.method(base, "from", 1, ta_from);
    vm.method(base, "of", 0, ta_of);
    let f = Value::obj(vm.make_native("get [Symbol.species]", 0, species_get, false));
    vm.heap.add_prop(base, PropKey::Symbol(sym_species), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);

    vm.getter(proto, "buffer", get_buffer);
    vm.getter(proto, "byteLength", get_byte_length);
    vm.getter(proto, "byteOffset", get_byte_offset);
    vm.getter(proto, "length", get_length);
    let f = Value::obj(vm.make_native("get [Symbol.toStringTag]", 0, get_to_string_tag, false));
    vm.heap.add_prop(proto, PropKey::Symbol(sym_tag), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);
    for (name, len, f) in [
        ("at", 1, ta_at as NativeFn),
        ("copyWithin", 2, ta_copy_within),
        ("entries", 0, ta_entries),
        ("every", 1, ta_every),
        ("fill", 1, ta_fill),
        ("filter", 1, ta_filter),
        ("find", 1, ta_find),
        ("findIndex", 1, ta_find_index),
        ("findLast", 1, ta_find_last),
        ("findLastIndex", 1, ta_find_last_index),
        ("forEach", 1, ta_for_each),
        ("includes", 1, ta_includes),
        ("indexOf", 1, ta_index_of),
        ("join", 1, ta_join),
        ("keys", 0, ta_keys),
        ("lastIndexOf", 1, ta_last_index_of),
        ("map", 1, ta_map),
        ("reduce", 1, ta_reduce),
        ("reduceRight", 1, ta_reduce_right),
        ("reverse", 0, ta_reverse),
        ("set", 1, ta_set),
        ("slice", 2, ta_slice),
        ("some", 1, ta_some),
        ("sort", 1, ta_sort),
        ("subarray", 2, ta_subarray),
        ("toLocaleString", 0, ta_to_locale_string),
        ("toReversed", 0, ta_to_reversed),
        ("toSorted", 1, ta_to_sorted),
        ("with", 2, ta_with),
    ] {
        vm.method(proto, name, len, f);
    }
    let values = vm.method_now(proto, "values", 0, ta_values);
    vm.heap.add_prop(proto, PropKey::Symbol(sym_iterator), WC, values, Value::UNDEFINED);
    // `toString` is the same function object as `Array.prototype.toString`.
    let k = vm.key("toString");
    if let Ok(f) = vm.get(array_proto, k, Value::obj(array_proto)) {
        vm.heap.add_prop(proto, k, WC, f, Value::UNDEFINED);
    }

    let ctors: [NativeFn; 12] =
        [ctor::<0>, ctor::<1>, ctor::<2>, ctor::<3>, ctor::<4>, ctor::<5>, ctor::<6>, ctor::<7>, ctor::<8>, ctor::<9>, ctor::<10>, ctor::<11>];
    for (ty, func) in ElemType::ALL.into_iter().zip(ctors) {
        let p = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Ordinary);
        let c = vm.make_native(ty.name(), 3, func, true);
        vm.heap.set_proto(c, Value::obj(base));
        vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(p), Value::UNDEFINED);
        vm.heap.add_prop(p, PropKey::Atom(vm.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
        let size = Value::int(ty.size() as i32);
        vm.data(c, "BYTES_PER_ELEMENT", size, 0);
        vm.data(p, "BYTES_PER_ELEMENT", size, 0);
        vm.data(g, ty.name(), Value::obj(c), WC);
        vm.realm.intrinsics.insert(ty.name(), c);
        vm.realm.intrinsics.insert(ty.proto_name(), p);
    }
}
