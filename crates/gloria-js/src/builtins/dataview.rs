//! DataView.
//!
//! Known debt: the engine has no BigInt. `getBigInt64`, `getBigUint64`, `setBigInt64`, and `setBigUint64` report "not implemented".

use super::arg;
use super::arraybuffer::*;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

fn this_view(vm: &mut Vm, this: Value, method: &str) -> JsResult<ViewData> {
    match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::DataView(d)) => Ok(*d),
        _ => vm.type_err(&format!("DataView.prototype.{method} called on incompatible receiver")),
    }
}

fn out_of_bounds<T>(vm: &mut Vm) -> JsResult<T> {
    vm.type_err("The DataView is detached or out of bounds")
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor DataView requires 'new'");
    }
    let Some(buffer) = buffer_of(&vm.heap, arg(args, 0)) else { return vm.type_err("The first argument of DataView must be an ArrayBuffer") };
    let offset = vm.to_index(arg(args, 1))?;
    if buf(&vm.heap, buffer).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let total = buf(&vm.heap, buffer).data.len() as f64;
    if offset > total {
        return vm.range_err("The start offset is outside the bounds of the buffer");
    }
    let fixed = buf(&vm.heap, buffer).max_len.is_none();
    let length = if arg(args, 2).is_undefined() {
        fixed.then_some(total - offset)
    } else {
        let l = vm.to_index(arg(args, 2))?;
        if offset + l > total {
            return vm.range_err("The DataView is outside the bounds of the buffer");
        }
        Some(l)
    };
    let default = vm.realm.intrinsics["DataViewPrototype"];
    let proto = vm.proto_from_ctor(nt, default)?;
    // The read of the prototype can run code. Thus check the buffer again.
    if buf(&vm.heap, buffer).detached {
        return vm.type_err("The ArrayBuffer is detached");
    }
    let total = buf(&vm.heap, buffer).data.len() as f64;
    if offset > total || (!arg(args, 2).is_undefined() && length.is_some_and(|l| offset + l > total)) {
        return vm.range_err("The DataView is outside the bounds of the buffer");
    }
    let d = ViewData { buffer, ty: ElemType::Uint8, offset: offset as usize, length: length.map(|l| l as usize) };
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::DataView(d))))
}

fn get_buffer(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::obj(this_view(vm, this, "buffer")?.buffer))
}

fn get_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_view(vm, this, "byteLength")?;
    match view_length(&vm.heap, &d) {
        Some(l) => Ok(Value::num(l as f64)),
        None => out_of_bounds(vm),
    }
}

fn get_byte_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_view(vm, this, "byteOffset")?;
    match view_length(&vm.heap, &d) {
        Some(_) => Ok(Value::num(d.offset as f64)),
        None => out_of_bounds(vm),
    }
}

/// The position in the buffer of an element of type `ty` at `index` in the view.
fn position(vm: &mut Vm, d: &ViewData, index: f64, ty: ElemType) -> JsResult<usize> {
    let Some(size) = view_length(&vm.heap, d) else { return out_of_bounds(vm) };
    if index + ty.size() as f64 > size as f64 {
        return vm.range_err("The offset is outside the bounds of the DataView");
    }
    Ok(d.offset + index as usize)
}

/// GetViewValue. `T` is an index into `ElemType::ALL`.
fn get_value<const T: usize>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ty = ElemType::ALL[T];
    let d = this_view(vm, this, "get")?;
    let index = vm.to_index(arg(args, 0))?;
    let little = vm.to_boolean(arg(args, 1));
    let p = position(vm, &d, index, ty)?;
    if ty.is_bigint() {
        return vm.unsupported("DataView with BigInt");
    }
    let mut bytes = [0u8; 8];
    let size = ty.size();
    bytes[..size].copy_from_slice(&buf(&vm.heap, d.buffer).data[p..p + size]);
    if !little {
        bytes[..size].reverse();
    }
    Ok(Value::num(decode(ty, &bytes)))
}

/// SetViewValue. `T` is an index into `ElemType::ALL`.
fn set_value<const T: usize>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ty = ElemType::ALL[T];
    let d = this_view(vm, this, "set")?;
    let index = vm.to_index(arg(args, 0))?;
    if ty.is_bigint() {
        return vm.unsupported("DataView with BigInt");
    }
    let n = vm.to_number(arg(args, 1))?;
    let little = vm.to_boolean(arg(args, 2));
    let p = position(vm, &d, index, ty)?;
    let mut bytes = encode(ty, n);
    let size = ty.size();
    if !little {
        bytes[..size].reverse();
    }
    buf_mut(&mut vm.heap, d.buffer).data[p..p + size].copy_from_slice(&bytes[..size]);
    Ok(Value::UNDEFINED)
}

pub fn install(vm: &mut Vm) {
    let proto = vm.heap.alloc_object(Value::obj(vm.realm.object_proto), ObjectKind::Ordinary);
    vm.make_ctor("DataView", 1, ctor, proto);
    vm.realm.intrinsics.insert("DataViewPrototype", proto);
    let tag = vm.str("DataView");
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.getter(proto, "buffer", get_buffer);
    vm.getter(proto, "byteLength", get_byte_length);
    vm.getter(proto, "byteOffset", get_byte_offset);
    let methods: [(&str, NativeFn, NativeFn); 11] = [
        ("Int8", get_value::<0>, set_value::<0>),
        ("Uint8", get_value::<1>, set_value::<1>),
        ("Int16", get_value::<3>, set_value::<3>),
        ("Uint16", get_value::<4>, set_value::<4>),
        ("Int32", get_value::<5>, set_value::<5>),
        ("Uint32", get_value::<6>, set_value::<6>),
        ("Float16", get_value::<7>, set_value::<7>),
        ("Float32", get_value::<8>, set_value::<8>),
        ("Float64", get_value::<9>, set_value::<9>),
        ("BigInt64", get_value::<10>, set_value::<10>),
        ("BigUint64", get_value::<11>, set_value::<11>),
    ];
    for (name, get, set) in methods {
        vm.method(proto, &format!("get{name}"), 1, get);
        vm.method(proto, &format!("set{name}"), 2, set);
    }
}
