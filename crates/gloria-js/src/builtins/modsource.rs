//! %AbstractModuleSource% (the source phase imports proposal).
//! It is not a property of the global object. The test host gives it as `$262.AbstractModuleSource`.
//!
//! Known debt: the engine has no module source objects. Thus the `Symbol.toStringTag` getter always returns `undefined`.

use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

fn ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.type_err("AbstractModuleSource is not a constructor that a program can call")
}

fn to_string_tag(_vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::UNDEFINED)
}

/// Add `AbstractModuleSource` to the `$262` object of the test host.
pub fn install_test_host(vm: &mut Vm, host: ObjId) {
    let proto = vm.new_object();
    let c = vm.make_ctor("AbstractModuleSource", 0, ctor, proto);
    let get = Value::obj(vm.make_native("get [Symbol.toStringTag]", 0, to_string_tag, false));
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE | ACCESSOR, get, Value::UNDEFINED);
    vm.data(host, "AbstractModuleSource", Value::obj(c), WC);
}
