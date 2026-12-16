//! The functions of the bindings that put members into an interface. The engine makes each function of a member
//! at the first read, so a document does not pay for the members that its scripts do not use
//! (docs/js-engine-design.md, section 3, "Later functions").

use super::{arg, events, R};
use gloria_js::heap::{PropKey, ENUMERABLE};
use gloria_js::{JsResult, ObjId, Value, Vm};

fn object(vm: &mut Vm, v: Value) -> JsResult<ObjId> {
    match v.as_obj() {
        Some(o) => Ok(o),
        None => vm.type_err("The argument is not an object"),
    }
}

/// The names in an array of the bindings as keys.
fn keys(vm: &mut Vm, list: Value) -> JsResult<Vec<PropKey>> {
    let list = object(vm, list)?;
    vm.array_elems(Value::obj(list)).iter().map(|v| vm.to_key(*v)).collect()
}

/// `$.mix(interface, members)`: move the members of an object literal to the interface.
fn mix(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (to, from) = (object(vm, arg(args, 0))?, object(vm, arg(args, 1))?);
    vm.move_members(to, from);
    Ok(Value::UNDEFINED)
}

/// `$.handlers(target, names, forward)`: define the event handler IDL attributes `names` (`onclick`). `forward` is
/// the object that has the handlers in the place of `this`.
fn handlers(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let target = object(vm, arg(args, 0))?;
    let names: Vec<_> = keys(vm, arg(args, 1))?.into_iter().map(|k| (k, true)).collect();
    vm.keyed_accessors(target, &names, handler_get, handler_set, arg(args, 2));
    Ok(Value::UNDEFINED)
}

/// The object that has the handler, and the type of the event.
fn handler_of(vm: &mut Vm, this: Value) -> JsResult<(Value, String)> {
    let data = vm.callee_data();
    let target = if data[0].is_undefined() { this } else { data[0] };
    let name = vm.to_rust_string(data[1])?;
    Ok((target, events::handler_type(&name)))
}

fn handler_get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let (target, kind) = handler_of(vm, this)?;
    events::handler_of(vm, target, &kind)
}

fn handler_set(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let (target, kind) = handler_of(vm, this)?;
    events::set_handler_of(vm, target, &kind, arg(args, 0))
}

/// `$.handler(target, type)` and `$.setHandler(target, type, value)`: for an attribute that does more than that.
fn handler(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let kind = vm.to_rust_string(arg(args, 1))?;
    events::handler_of(vm, arg(args, 0), &kind)
}

fn set_handler(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let kind = vm.to_rust_string(arg(args, 1))?;
    events::set_handler_of(vm, arg(args, 0), &kind, arg(args, 2))
}

/// `$.fields(interface, names, state)`: define read-only members. `state(object)` is a function of the bindings
/// that gives the object of the bindings with the values, and it throws for an object of another interface.
fn fields(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let target = object(vm, arg(args, 0))?;
    let names: Vec<_> = keys(vm, arg(args, 1))?.into_iter().map(|k| (k, false)).collect();
    vm.keyed_accessors(target, &names, field_get, field_get, arg(args, 2));
    Ok(Value::UNDEFINED)
}

fn field_get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let data = vm.callee_data();
    let state = vm.call(data[0], Value::UNDEFINED, &[this])?;
    let (o, key) = (object(vm, state)?, vm.to_key(data[1])?);
    vm.get(o, key, state)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "mix", 2, mix);
    vm.method(internal, "handlers", 3, handlers);
    vm.method(internal, "handler", 2, handler);
    vm.method(internal, "setHandler", 3, set_handler);
    vm.method(internal, "fields", 3, fields);
}

/// Put the internal functions `names` of `from` into `to`.
pub(crate) fn select(vm: &mut Vm, to: ObjId, from: ObjId, names: &[&str]) {
    for name in names {
        let key = vm.key(name);
        let found = vm.move_member(to, from, key, ENUMERABLE | gloria_js::heap::WRITABLE | gloria_js::heap::CONFIGURABLE);
        debug_assert!(found, "the internal function {name} exists");
    }
}
