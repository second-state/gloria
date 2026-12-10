//! The application of decorators to a class and to its elements.
//!
//! Done: the engine calls each decorator with the value and a context object, in the order of the proposal.
//! The context object has the properties `kind`, `name`, `static`, and `private`.
//!
//! Not done: the properties `access` and `addInitializer` of the context object, and a decorator that
//! returns a replacement. Each of them stops the script with "not implemented". It never gives a wrong result.

use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// The kinds of a decorated element. The compiler puts the kind in the low three bits of the flags of a record.
const METHOD: i32 = 0;
const GETTER: i32 = 1;
const SETTER: i32 = 2;
const FIELD: i32 = 3;
const ACCESSOR: i32 = 4;
const CLASS: i32 = 5;
/// The flag bits of a record.
pub const STATIC: i32 = 8;
pub const PRIVATE: i32 = 16;

fn context_access(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.unsupported("decorators: the property access of the context object")
}

fn context_add_initializer(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.unsupported("decorators: the property addInitializer of the context object")
}

/// CreateDecoratorContextObject. The order of the properties is the order of the proposal.
fn context(vm: &mut Vm, flags: i32, name: Value) -> Value {
    let kind = flags & 7;
    let o = vm.new_object();
    let data = |vm: &mut Vm, key: &str, v: Value| {
        let k = vm.key(key);
        vm.heap.add_prop(o, k, WEC, v, Value::UNDEFINED);
    };
    let kind_str = ["method", "getter", "setter", "field", "accessor", "class"][kind as usize];
    let kind_str = vm.str(kind_str);
    data(vm, "kind", kind_str);
    if kind != CLASS {
        vm.getter(o, "access", context_access);
        data(vm, "static", Value::bool(flags & STATIC != 0));
        data(vm, "private", Value::bool(flags & PRIVATE != 0));
    }
    data(vm, "name", name);
    vm.getter(o, "addInitializer", context_add_initializer);
    Value::obj(o)
}

/// Call the decorators of one element or of the class, the last one first.
fn call_decorators(vm: &mut Vm, decorators: &[Value], flags: i32, name: Value, value: Value) -> JsResult<()> {
    let kind = flags & 7;
    for d in decorators.iter().rev() {
        let ctx = context(vm, flags, name);
        let r = vm.call(*d, Value::UNDEFINED, &[value, ctx])?;
        if r.is_undefined() {
            continue;
        }
        if kind == ACCESSOR && !r.is_object() {
            return vm.type_err("The decorator of an accessor must return an object or undefined");
        }
        if kind != ACCESSOR && !vm.is_callable(r) {
            return vm.type_err("A decorator must return a function or undefined");
        }
        return vm.unsupported("decorators: a decorator that returns a replacement");
    }
    Ok(())
}

/// Apply the decorators of a class definition.
///
/// `elements` is an array with one record for each decorated element, in source order. A record is an array:
/// the decorators, then the flags, the name, and two values. The values are the function of a method, a getter,
/// or a setter, or the getter and the setter of an accessor.
/// `class_decorators` is `undefined`, or an array: the decorators of the class, then the name of the class.
pub fn apply(vm: &mut Vm, elements: Value, class: Value, class_decorators: Value) -> JsResult<()> {
    let records: Vec<Vec<Value>> = vm.array_elems(elements).into_iter().map(|r| vm.array_elems(r)).collect();
    // The order: static elements that are not fields, the same of the instance, static fields, instance fields.
    for (want_field, want_static) in [(false, true), (false, false), (true, true), (true, false)] {
        for r in &records {
            let n = r.len() - 4;
            let flags = r[n].as_int().unwrap_or(0);
            let kind = flags & 7;
            if (kind == FIELD) != want_field || (flags & STATIC != 0) != want_static {
                continue;
            }
            // The name of a public element is its property key.
            let name = if flags & PRIVATE != 0 {
                r[n + 1]
            } else {
                let key = vm.to_key(r[n + 1])?;
                vm.heap.key_to_value(key)
            };
            let value = match kind {
                FIELD => Value::UNDEFINED,
                ACCESSOR => {
                    let o = vm.new_object();
                    for (key, v) in [("get", r[n + 2]), ("set", r[n + 3])] {
                        let k = vm.key(key);
                        vm.heap.add_prop(o, k, WEC, v, Value::UNDEFINED);
                    }
                    Value::obj(o)
                }
                METHOD | GETTER | SETTER => r[n + 2],
                _ => unreachable!("the compiler makes only these kinds"),
            };
            call_decorators(vm, &r[..n], flags, name, value)?;
        }
    }
    let list = vm.array_elems(class_decorators);
    if let Some((name, decorators)) = list.split_last() {
        call_decorators(vm, decorators, CLASS, *name, class)?;
    }
    Ok(())
}
