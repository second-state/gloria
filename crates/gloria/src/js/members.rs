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

/// `$.mix(interface, members, unforgeable)`: move the members of an object literal to the interface. A script cannot
/// change an unforgeable member.
fn mix(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (to, from) = (object(vm, arg(args, 0))?, object(vm, arg(args, 1))?);
    vm.move_members(to, from);
    if vm.to_boolean(arg(args, 2)) {
        for key in vm.own_property_keys(from)? {
            vm.move_member(to, from, key, if matches!(key, PropKey::Symbol(_)) { 0 } else { ENUMERABLE });
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.copy(interface, other, names)`: the same members for one more interface. Each interface makes its own functions.
fn copy_names(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (to, from) = (object(vm, arg(args, 0))?, object(vm, arg(args, 1))?);
    for key in keys(vm, arg(args, 2))? {
        vm.move_member(to, from, key, ENUMERABLE | gloria_js::heap::CONFIGURABLE);
    }
    Ok(Value::UNDEFINED)
}

/// `$.constants(interface, prefix, names)`: the constants 0, 1, and so on. `names` has the last part of each name.
fn constants(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let class = object(vm, arg(args, 0))?;
    let key = vm.key("prototype");
    let proto = vm.get(class, key, arg(args, 0))?;
    let proto = object(vm, proto)?;
    let (prefix, names) = (super::string(vm, arg(args, 1))?, super::string(vm, arg(args, 2))?);
    for (i, name) in names.split_ascii_whitespace().enumerate() {
        for o in [class, proto] {
            vm.data(o, &format!("{prefix}{name}"), Value::int(i as i32), ENUMERABLE);
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.move(interface, other, names)`: move members from one interface to another one.
fn move_names(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (to, from) = (object(vm, arg(args, 0))?, object(vm, arg(args, 1))?);
    for key in keys(vm, arg(args, 2))? {
        vm.move_member(to, from, key, ENUMERABLE | gloria_js::heap::CONFIGURABLE);
        vm.delete(from, key)?;
    }
    Ok(Value::UNDEFINED)
}

/// `$.replaceable(members)`: move the getters of an object literal to the global object. An assignment puts a data
/// property in the place of the accessor (Web IDL, `[Replaceable]`).
fn replaceable(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (global, from) = (vm.realm.global, object(vm, arg(args, 0))?);
    vm.move_members(global, from);
    let names = vm.own_property_keys(from)?;
    vm.keyed_setters(global, &names, replace, Value::obj(global));
    Ok(Value::UNDEFINED)
}

/// Give the getters `names` of the global object the setter of `$.replaceable`.
pub(super) fn make_replaceable(vm: &mut Vm, names: &[&str]) {
    let global = vm.realm.global;
    let names: Vec<PropKey> = names.iter().map(|n| vm.key(n)).collect();
    vm.keyed_setters(global, &names, replace, Value::obj(global));
}

fn replace(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let data = vm.callee_data();
    let (global, key) = (object(vm, data[0])?, vm.to_key(data[1])?);
    vm.define_data(global, key, arg(args, 0), gloria_js::heap::WEC)?;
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
    vm.method(internal, "replaceable", 1, replaceable);
    vm.method(internal, "move", 3, move_names);
    vm.method(internal, "copy", 3, copy_names);
    vm.method(internal, "constants", 3, constants);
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
