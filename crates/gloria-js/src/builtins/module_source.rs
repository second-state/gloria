//! %AbstractModuleSource% and module source objects (the source phase imports proposal).
//!
//! `import source x from "m"` gives the module source object of the module. A JavaScript module has none.
//! Only a module that the host compiled has one. See `ModuleData::HostSource`.
//! %AbstractModuleSource% is not a property of the global object.

use super::*;

/// %AbstractModuleSource%. The first call creates it.
pub(crate) fn constructor(vm: &mut Vm) -> ObjId {
    if let Some(c) = vm.realm.intrinsics.get("AbstractModuleSource") {
        return *c;
    }
    let proto = vm.new_object();
    let c = vm.make_native("AbstractModuleSource", 0, abstract_module_source, true);
    vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
    let getter = Value::obj(vm.make_native("get [Symbol.toStringTag]", 0, get_to_string_tag, false));
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE | ACCESSOR, getter, Value::UNDEFINED);
    vm.realm.intrinsics.insert("AbstractModuleSource", c);
    vm.realm.intrinsics.insert("AbstractModuleSourcePrototype", proto);
    c
}

/// A module source object. `class_name` is its [[ModuleSourceClassName]].
pub(crate) fn new_source_object(vm: &mut Vm, class_name: &str) -> ObjId {
    constructor(vm);
    let proto = vm.realm.intrinsics["AbstractModuleSourcePrototype"];
    vm.heap.alloc_object(Value::obj(proto), ObjectKind::ModuleSource(class_name.into()))
}

fn abstract_module_source(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.type_err("AbstractModuleSource is not a constructor that a program can call")
}

fn get_to_string_tag(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let name = match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::ModuleSource(name)) => name.to_string(),
        _ => return Ok(Value::UNDEFINED),
    };
    Ok(vm.str(&name))
}
