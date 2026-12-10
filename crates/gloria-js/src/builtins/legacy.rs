//! Old built-ins that web pages still use, and newer additions to `Error`:
//! `Object.prototype.__defineGetter__`, `__defineSetter__`, `__lookupGetter__`, `__lookupSetter__` (Annex B),
//! `Error.isError`, and the `stack` accessor of `Error.prototype`.
//!
//! Known debt: the engine records no stack trace. The `stack` getter gives an empty string for each error object.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::ops::{Prop, PropDesc};
use crate::value::*;

/// `__defineGetter__` and `__defineSetter__`.
fn define_accessor(vm: &mut Vm, this: Value, args: &[Value], setter: bool) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let f = arg(args, 1);
    if !vm.is_callable(f) {
        return vm.type_err(if setter { "The setter is not a function" } else { "The getter is not a function" });
    }
    let mut desc = PropDesc { enumerable: Some(true), configurable: Some(true), ..Default::default() };
    if setter {
        desc.set = Some(f);
    } else {
        desc.get = Some(f);
    }
    let key = vm.to_key(arg(args, 0))?;
    vm.define_or_throw(o, key, &desc)?;
    Ok(Value::UNDEFINED)
}

fn define_getter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    define_accessor(vm, this, args, false)
}

fn define_setter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    define_accessor(vm, this, args, true)
}

/// `__lookupGetter__` and `__lookupSetter__`: find the property on the prototype chain.
fn lookup_accessor(vm: &mut Vm, this: Value, args: &[Value], setter: bool) -> JsResult<Value> {
    let mut o = vm.to_object(this)?;
    let key = vm.to_key(arg(args, 0))?;
    loop {
        vm.tick(1)?;
        match vm.get_own_property(o, key)? {
            Some(Prop::Accessor { get, set, .. }) => return Ok(if setter { set } else { get }),
            Some(Prop::Data { .. }) => return Ok(Value::UNDEFINED),
            None => match vm.get_prototype_of(o)?.as_obj() {
                Some(p) => o = p,
                None => return Ok(Value::UNDEFINED),
            },
        }
    }
}

fn lookup_getter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    lookup_accessor(vm, this, args, false)
}

fn lookup_setter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    lookup_accessor(vm, this, args, true)
}

fn error_is_error(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_obj().is_some_and(|o| matches!(vm.heap.obj(o).kind, ObjectKind::Error))))
}

fn error_stack_get(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("The receiver of the stack getter is not an object") };
    if !matches!(vm.heap.obj(o).kind, ObjectKind::Error) {
        return Ok(Value::UNDEFINED);
    }
    Ok(vm.str(""))
}

/// The setter makes an own data property on the receiver. It never changes `Error.prototype`.
fn error_stack_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("The receiver of the stack setter is not an object") };
    if !arg(args, 0).is_string() {
        return vm.type_err("The stack of an error must be a string");
    }
    if o == vm.realm.error_protos[0] {
        return vm.type_err("Cannot set the stack of Error.prototype");
    }
    let key = vm.key("stack");
    if vm.get_own_property(o, key)?.is_none() {
        vm.define_data(o, key, args[0], WEC)?;
    } else {
        vm.put(this, key, args[0], true)?;
    }
    Ok(Value::UNDEFINED)
}

/// `error` is the `Error` constructor.
pub fn install(vm: &mut Vm, error: ObjId) {
    let object_proto = vm.realm.object_proto;
    vm.method(object_proto, "__defineGetter__", 2, define_getter);
    vm.method(object_proto, "__defineSetter__", 2, define_setter);
    vm.method(object_proto, "__lookupGetter__", 1, lookup_getter);
    vm.method(object_proto, "__lookupSetter__", 1, lookup_setter);

    vm.method(error, "isError", 1, error_is_error);
    let get = Value::obj(vm.make_native("get stack", 0, error_stack_get, false));
    let set = Value::obj(vm.make_native("set stack", 1, error_stack_set, false));
    let key = vm.key("stack");
    vm.heap.add_prop(vm.realm.error_protos[0], key, CONFIGURABLE | ACCESSOR, get, set);
}
