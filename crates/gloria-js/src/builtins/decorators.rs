//! The application of decorators to a class and to its elements (TC39 proposal-decorators, the spec text of
//! ecma262 pull request 2417), and decorator metadata (proposal-decorator-metadata).
//!
//! The compiler defines the elements as for a class without decorators. Then `apply` calls the decorators, puts
//! the replacements in the place of the original values, and gives the initializers to the class:
//! - the extra initializers of the instance methods go into the list of the marker 7 of the field list;
//! - the initializers and the extra initializers of a field or an accessor go into its slot (see `slot_parts`);
//! - the extra initializers of the static methods and of the class are the result.
//!
//! The order is the order of ClassDefinitionEvaluation: the static methods, getters, setters, and accessors, then
//! the same of the instance, then the static fields, then the instance fields, then the class. Each element in
//! source order, and its decorators from the last to the first.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::ops::{Prop, PropDesc};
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

/// The kind of an entry of the field list: the slot of the next field (an array: the initializers and the extra
/// initializers that `apply` gives).
pub const FIELD_SLOT: i32 = 6;
/// The kind of an entry of the field list: the extra initializers of the instance methods.
pub const METHOD_INITIALIZERS: i32 = 7;

/// Add `v` to the end of the array `arr`.
fn push(vm: &mut Vm, arr: Value, v: Value) {
    let Some(a) = arr.as_obj() else { return };
    let room = vm.heap.room();
    if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(a).kind {
        let grown = d.push(v, room);
        d.length = d.elems.len() as u32;
        if grown != 0 {
            vm.heap.charge(grown);
        }
    }
}

/// Call each function of the array `list` with `this`, in order.
pub fn run_initializers(vm: &mut Vm, list: Value, this: Value) -> JsResult<()> {
    for f in vm.array_elems(list) {
        vm.call(f, this, &[])?;
    }
    Ok(())
}

/// The initializers and the extra initializers of the slot of a field or an accessor.
fn slot_parts(vm: &Vm, slot: Value) -> (Value, Value) {
    let parts = vm.array_elems(slot);
    (parts.first().copied().unwrap_or(Value::UNDEFINED), parts.get(1).copied().unwrap_or(Value::UNDEFINED))
}

/// Give the initial value of a field to the initializers of its decorators, from the first decorator to the last.
pub fn field_value(vm: &mut Vm, slot: Value, this: Value, mut v: Value) -> JsResult<Value> {
    let (inits, _) = slot_parts(vm, slot);
    for f in vm.array_elems(inits) {
        v = vm.call(f, this, &[v])?;
    }
    Ok(v)
}

/// Run the extra initializers of a field after the field is defined.
pub fn field_done(vm: &mut Vm, slot: Value, this: Value) -> JsResult<()> {
    let (_, extras) = slot_parts(vm, slot);
    run_initializers(vm, extras, this)
}

// ---- The context object ----

/// The data of the functions of `context.access`: the key (a property key as a value, or a private name) and
/// "the key is a private name".
fn access_data(vm: &mut Vm) -> (Value, bool) {
    let d = vm.callee_data();
    (d[0], d[1].as_bool() == Some(true))
}

fn access_object(vm: &mut Vm, obj: Value) -> JsResult<ObjId> {
    match obj.as_obj() {
        Some(o) => Ok(o),
        None => vm.type_err("The object of a decorator access function must be an object"),
    }
}

fn access_get(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (key, private) = access_data(vm);
    let obj = arg(args, 0);
    let o = access_object(vm, obj)?;
    if private {
        return vm.get_private(obj, key);
    }
    let k = vm.to_key(key)?;
    vm.get(o, k, obj)
}

fn access_set(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (key, private) = access_data(vm);
    let obj = arg(args, 0);
    let o = access_object(vm, obj)?;
    let v = arg(args, 1);
    if private {
        vm.set_private(obj, key, v)?;
    } else {
        let k = vm.to_key(key)?;
        if !vm.set(o, k, v, obj)? {
            return vm.type_err("Cannot assign to the property of a decorated element");
        }
    }
    Ok(Value::UNDEFINED)
}

fn access_has(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (key, private) = access_data(vm);
    let obj = arg(args, 0);
    let o = access_object(vm, obj)?;
    if private {
        return Ok(Value::bool(vm.private_find(obj, key).is_some()));
    }
    let k = vm.to_key(key)?;
    Ok(Value::bool(vm.has_property(o, k)?))
}

/// CreateDecoratorAccessObject.
fn access(vm: &mut Vm, kind: i32, key: Value, private: bool) -> Value {
    let o = vm.new_object();
    let data = vec![key, Value::bool(private)];
    let add = |vm: &mut Vm, name: &str, f: Value| {
        let k = vm.key(name);
        vm.heap.add_prop(o, k, WEC, f, Value::UNDEFINED);
    };
    if matches!(kind, FIELD | METHOD | ACCESSOR | GETTER) {
        let f = vm.make_native_closure("", 1, access_get, data.clone());
        add(vm, "get", f);
    }
    if matches!(kind, FIELD | ACCESSOR | SETTER) {
        let f = vm.make_native_closure("", 2, access_set, data.clone());
        add(vm, "set", f);
    }
    let f = vm.make_native_closure("has", 1, access_has, data);
    add(vm, "has", f);
    Value::obj(o)
}

/// `context.addInitializer`. Its data: the list of the initializers, and "the decorator returned".
fn add_initializer(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if d[1].as_bool() == Some(true) {
        return vm.type_err("Cannot add an initializer after the decorator returned");
    }
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return vm.type_err("An initializer must be a function");
    }
    push(vm, d[0], f);
    Ok(Value::UNDEFINED)
}

/// CreateDecoratorContextObject. The order of the properties is the order of the spec. `name` is the value of
/// `context.name`, and `key` is the key of the element. Return the object and its function `addInitializer`.
fn context(vm: &mut Vm, flags: i32, name: Value, key: Value, initializers: Value, metadata: Value) -> (Value, ObjId) {
    let kind = flags & 7;
    let o = vm.new_object();
    let data = |vm: &mut Vm, k: &str, v: Value| {
        let k = vm.key(k);
        vm.heap.add_prop(o, k, WEC, v, Value::UNDEFINED);
    };
    let kind_str = ["method", "getter", "setter", "field", "accessor", "class"][kind as usize];
    let kind_str = vm.str(kind_str);
    data(vm, "kind", kind_str);
    if kind != CLASS {
        let a = access(vm, kind, key, flags & PRIVATE != 0);
        data(vm, "access", a);
        data(vm, "static", Value::bool(flags & STATIC != 0));
        data(vm, "private", Value::bool(flags & PRIVATE != 0));
    }
    data(vm, "name", name);
    let add = vm.make_native_closure("addInitializer", 1, add_initializer, vec![initializers, Value::FALSE]);
    data(vm, "addInitializer", add);
    data(vm, "metadata", metadata);
    (Value::obj(o), add.as_obj().unwrap())
}

/// Set decorationState.[[Finished]] of a context object.
fn finish(vm: &mut Vm, add: ObjId) {
    if let ObjectKind::NativeClosure { data, .. } = &mut vm.heap.obj_mut(add).kind {
        data[1] = Value::TRUE;
    }
}

// ---- The application ----

/// A function of a decorator, or `undefined`. Throw a TypeError for another value.
fn function_or_undefined(vm: &mut Vm, v: Value, what: &str) -> JsResult<Option<Value>> {
    if v.is_undefined() {
        Ok(None)
    } else if vm.is_callable(v) {
        Ok(Some(v))
    } else {
        vm.type_err(&format!("{what} must be a function or undefined"))
    }
}

/// The values of one decorated element while its decorators run.
struct Element {
    flags: i32,
    /// The key: a property key as a value, or a private name.
    key: Value,
    /// The value of `context.name`.
    name: Value,
    /// The method, or the getter of a getter or an accessor.
    get: Value,
    /// The setter of a setter or an accessor.
    set: Value,
    /// The initializers of the decorators of a field or an accessor, in the order in which they run.
    initializers: Vec<Value>,
}

/// ApplyDecoratorsToElementDefinition. `decorators` has pairs: the decorator, and its `this`.
fn decorate_element(vm: &mut Vm, e: &mut Element, decorators: &[Value], extra: Value, metadata: Value) -> JsResult<()> {
    let kind = e.flags & 7;
    for pair in decorators.chunks(2).rev() {
        let (ctx, add) = context(vm, e.flags, e.name, e.key, extra, metadata);
        let value = match kind {
            FIELD => Value::UNDEFINED,
            ACCESSOR => {
                let o = vm.new_object();
                for (k, v) in [("get", e.get), ("set", e.set)] {
                    let k = vm.key(k);
                    vm.heap.add_prop(o, k, WEC, v, Value::UNDEFINED);
                }
                Value::obj(o)
            }
            SETTER => e.set,
            _ => e.get,
        };
        let r = vm.call(pair[0], pair[1], &[value, ctx])?;
        finish(vm, add);
        match kind {
            FIELD => {
                if let Some(f) = function_or_undefined(vm, r, "The result of a field decorator")? {
                    e.initializers.insert(0, f);
                }
            }
            ACCESSOR => {
                let Some(o) = r.as_obj() else {
                    if r.is_undefined() {
                        continue;
                    }
                    return vm.type_err("The result of an accessor decorator must be an object or undefined");
                };
                for (name, what) in [("get", "accessor.get"), ("set", "accessor.set"), ("init", "accessor.init")] {
                    let k = vm.key(name);
                    let v = vm.get(o, k, r)?;
                    if let Some(f) = function_or_undefined(vm, v, what)? {
                        match name {
                            "get" => e.get = f,
                            "set" => e.set = f,
                            _ => e.initializers.insert(0, f),
                        }
                    }
                }
            }
            _ => {
                if let Some(f) = function_or_undefined(vm, r, "The result of a method decorator")? {
                    if kind == SETTER {
                        e.set = f;
                    } else {
                        e.get = f;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Put the replacement `new` of the function `old` of a public element on `target`. A later element with the same
/// key can have replaced `old` already: then the property stays.
fn replace_public(vm: &mut Vm, target: ObjId, key: PropKey, old: Value, new: Value) -> JsResult<()> {
    if old == new {
        return Ok(());
    }
    let desc = match vm.get_own_prop(target, key) {
        Some(Prop::Data { value, .. }) if value == old => PropDesc { value: Some(new), ..Default::default() },
        Some(Prop::Accessor { get, .. }) if get == old => PropDesc { get: Some(new), ..Default::default() },
        Some(Prop::Accessor { set, .. }) if set == old => PropDesc { set: Some(new), ..Default::default() },
        _ => return Ok(()),
    };
    vm.define_own(target, key, &desc)?;
    Ok(())
}

/// Put the replacement `new` of the function `old` of a private element of the class `class` (static) or of its
/// field list (instance).
fn replace_private(vm: &mut Vm, class: ObjId, is_static: bool, key: Value, old: Value, new: Value) {
    if old == new {
        return;
    }
    if is_static {
        if let Some((o, i)) = vm.private_find(Value::obj(class), key) {
            match &mut vm.heap.obj_mut(o).private[i].1 {
                PrivateElement::Method(v) if *v == old => *v = new,
                PrivateElement::Accessor(g, _) if *g == old => *g = new,
                PrivateElement::Accessor(_, s) if *s == old => *s = new,
                _ => {}
            }
        }
        return;
    }
    let Some(list) = field_list(vm, class).as_obj() else { return };
    if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(list).kind {
        // The entries of private methods are triples: the kind (2, 3, or 4), the private name, the function.
        let entry = d.elems.as_chunks::<3>().0.iter().position(|t| matches!(t[0].as_int(), Some(2..=4)) && t[1] == key && t[2] == old);
        if let Some(i) = entry {
            d.elems[i * 3 + 2] = new;
        }
    }
}

/// The field list of a class constructor.
fn field_list(vm: &Vm, class: ObjId) -> Value {
    match &vm.heap.obj(class).kind {
        ObjectKind::Closure(c) => c.fields,
        _ => Value::UNDEFINED,
    }
}

/// The metadata object of a class. `derived` is true when the class has `extends`.
fn metadata_object(vm: &mut Vm, class: ObjId, derived: bool) -> JsResult<Value> {
    let parent = if derived {
        // The prototype of the class is the parent class (%Function.prototype% for `extends null`).
        let parent = vm.heap.proto_of(class);
        match parent.as_obj() {
            Some(p) => vm.get(p, PropKey::Symbol(vm.realm.sym_metadata), parent)?,
            None => Value::UNDEFINED,
        }
    } else {
        Value::NULL
    };
    let proto = if parent.is_object() {
        parent
    } else if parent.is_nullish() {
        Value::NULL
    } else {
        return vm.type_err("The Symbol.metadata property of the parent class must be an object or null");
    };
    Ok(Value::obj(vm.heap.alloc_object(proto, ObjectKind::Ordinary)))
}

/// Apply the decorators of a class definition. Return the extra initializers of the static methods, the extra
/// initializers of the class, and the class that the class decorators give.
///
/// `elements` is an array with one record for each decorated element, in source order. A record is an array: the
/// decorators and their `this` values in pairs, then the flags, the key, two values, and the slot. The key is the
/// property key, or the private name. The values are the function of a method, a getter, or a setter, or the
/// getter and the setter of an accessor. The slot is an array for a field or an accessor (`slot_parts`).
/// `class_decorators` is `undefined`, or an array: the decorators of the class and their `this` values in pairs,
/// then the name of the class. `derived` is true when the class has `extends`.
pub fn apply(vm: &mut Vm, elements: Value, class: Value, class_decorators: Value, derived: bool) -> JsResult<(Value, Value, Value)> {
    let c = class.as_obj().expect("the compiler gives a class");
    let metadata = metadata_object(vm, c, derived)?;
    let proto_key = PropKey::Atom(vm.names.prototype);
    let proto = vm.get(c, proto_key, class)?.as_obj().expect("a class has a prototype");
    // The list of the marker 7 of the field list. The compiler makes it when an instance method has decorators.
    let fields = vm.array_elems(field_list(vm, c));
    let method_list = fields.as_chunks::<3>().0.iter().find(|t| t[0].as_int() == Some(METHOD_INITIALIZERS)).map(|t| t[1]);
    let instance_inits = method_list.unwrap_or_else(|| Value::obj(vm.new_array(Vec::new())));
    let static_inits = Value::obj(vm.new_array(Vec::new()));

    let records: Vec<Vec<Value>> = vm.array_elems(elements).into_iter().map(|r| vm.array_elems(r)).collect();
    // The order: static elements that are not fields, the same of the instance, static fields, instance fields.
    for (want_field, want_static) in [(false, true), (false, false), (true, true), (true, false)] {
        for r in &records {
            let n = r.len() - 5;
            let flags = r[n].as_int().unwrap_or(0);
            let kind = flags & 7;
            let is_static = flags & STATIC != 0;
            if (kind == FIELD) != want_field || is_static != want_static {
                continue;
            }
            let private = flags & PRIVATE != 0;
            // The name of a private element is the description of its private name, and the name of a public
            // element is its property key.
            let (key, name) = if private {
                let d = vm.private_name(r[n + 1]);
                (r[n + 1], vm.str(&d))
            } else {
                let k = vm.to_key(r[n + 1])?;
                let k = vm.heap.key_to_value(k);
                (k, k)
            };
            let (get, set) = match kind {
                SETTER => (Value::UNDEFINED, r[n + 2]),
                ACCESSOR => (r[n + 2], r[n + 3]),
                _ => (r[n + 2], Value::UNDEFINED),
            };
            let mut e = Element { flags, key, name, get, set, initializers: Vec::new() };
            let extra = match kind {
                FIELD | ACCESSOR => Value::obj(vm.new_array(Vec::new())),
                _ if is_static => static_inits,
                _ => instance_inits,
            };
            decorate_element(vm, &mut e, &r[..n], extra, metadata)?;
            if matches!(kind, FIELD | ACCESSOR) {
                let inits = Value::obj(vm.new_array(e.initializers));
                push(vm, r[n + 4], inits);
                push(vm, r[n + 4], extra);
            }
            for (old, new) in [(get, e.get), (set, e.set)] {
                if private {
                    replace_private(vm, c, is_static, key, old, new);
                } else {
                    let target = if is_static { c } else { proto };
                    let k = vm.to_key(key)?;
                    replace_public(vm, target, k, old, new)?;
                }
            }
        }
    }

    // ApplyDecoratorsToClassDefinition.
    let class_inits = Value::obj(vm.new_array(Vec::new()));
    let mut class = class;
    let list = vm.array_elems(class_decorators);
    if let Some((name, decorators)) = list.split_last() {
        for pair in decorators.chunks(2).rev() {
            let (ctx, add) = context(vm, CLASS, *name, *name, class_inits, metadata);
            let r = vm.call(pair[0], pair[1], &[class, ctx])?;
            finish(vm, add);
            if let Some(f) = function_or_undefined(vm, r, "The result of a class decorator")? {
                class = f;
            }
        }
    }
    let target = class.as_obj().expect("a class decorator gives a function");
    let desc = PropDesc { value: Some(metadata), writable: Some(true), enumerable: Some(false), configurable: Some(true), ..Default::default() };
    if !vm.define_own(target, PropKey::Symbol(vm.realm.sym_metadata), &desc)? {
        return vm.type_err("Cannot define Symbol.metadata on the class");
    }
    Ok((static_inits, class_inits, class))
}
