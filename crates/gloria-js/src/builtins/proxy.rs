//! Proxy exotic objects. See section 10.5 of the specification.
//!
//! A proxy object has no own properties in its shape. Each object operation in `ops.rs` sends a proxy to a function in this file.
//! The operations that cannot fail for an ordinary object (`get_own_prop`, `own_keys`, the prototype, the extensible flag)
//! have a second form here that can fail: `get_own_property`, `own_property_keys`, `get_prototype_of`, `set_prototype_of`,
//! `is_extensible`, `prevent_extensions`. Code that works on an arbitrary object must use the second form.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::ops::{Prop, PropDesc};
use crate::value::*;

impl Vm {
    #[inline]
    pub fn is_proxy(&self, o: ObjId) -> bool {
        matches!(self.heap.obj(o).kind, ObjectKind::Proxy { .. })
    }

    /// The specification [[GetOwnProperty]].
    pub fn get_own_property(&mut self, o: ObjId, key: PropKey) -> JsResult<Option<Prop>> {
        if self.is_proxy(o) {
            return get_own_property(self, o, key);
        }
        self.check_own(o, key)?;
        Ok(self.get_own_prop(o, key))
    }

    /// The specification [[OwnPropertyKeys]].
    pub fn own_property_keys(&mut self, o: ObjId) -> JsResult<Vec<PropKey>> {
        if self.is_proxy(o) {
            return own_keys(self, o);
        }
        if let ObjectKind::Namespace { deferred: Some(m), .. } = self.heap.obj(o).kind {
            crate::module::evaluate_deferred(self, m as usize)?;
        }
        Ok(self.own_keys(o))
    }

    /// The specification [[GetPrototypeOf]].
    pub fn get_prototype_of(&mut self, o: ObjId) -> JsResult<Value> {
        if self.is_proxy(o) {
            return get_prototype_of(self, o);
        }
        Ok(self.heap.proto_of(o))
    }

    /// The specification [[SetPrototypeOf]]. Returns whether it succeeded.
    pub fn set_prototype_of(&mut self, o: ObjId, proto: Value) -> JsResult<bool> {
        if self.is_proxy(o) {
            return set_prototype_of(self, o, proto);
        }
        Ok(super::set_prototype(self, o, proto))
    }

    /// The specification [[IsExtensible]].
    pub fn is_extensible(&mut self, o: ObjId) -> JsResult<bool> {
        if self.is_proxy(o) {
            return is_extensible(self, o);
        }
        Ok(self.heap.obj(o).extensible)
    }

    /// The specification [[PreventExtensions]]. Returns whether it succeeded.
    pub fn prevent_extensions(&mut self, o: ObjId) -> JsResult<bool> {
        if self.is_proxy(o) {
            return prevent_extensions(self, o);
        }
        if !super::typedarray::can_prevent_extensions(self, o) {
            return Ok(false);
        }
        self.heap.obj_mut(o).extensible = false;
        Ok(true)
    }
}

/// The state of one proxy operation: the target, the handler, and the trap (`None` when the handler does not have it).
struct Op {
    target: ObjId,
    handler: Value,
    trap: Option<Value>,
}

/// Start a proxy operation. A revoked proxy throws a TypeError.
fn start(vm: &mut Vm, o: ObjId, name: &str) -> JsResult<Op> {
    let (target, handler) = match &vm.heap.obj(o).kind {
        ObjectKind::Proxy { target, handler, .. } => (*target, *handler),
        _ => unreachable!(),
    };
    let (Some(target), Some(h)) = (target.as_obj(), handler.as_obj()) else {
        return vm.type_err(&format!("Cannot perform '{name}' on a proxy that has been revoked"));
    };
    let k = vm.key(name);
    let trap = vm.get(h, k, handler)?;
    if trap.is_nullish() {
        return Ok(Op { target, handler, trap: None });
    }
    if !vm.is_callable(trap) {
        return vm.type_err(&format!("Proxy handler's {name} trap is not a function"));
    }
    Ok(Op { target, handler, trap: Some(trap) })
}

/// Run `f` one native level deeper. A chain of proxies recurses in Rust without a JavaScript call.
/// Thus each proxy operation counts as one native level, and a deep chain throws a RangeError.
fn guarded<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> JsResult<T>) -> JsResult<T> {
    if vm.too_deep() {
        return vm.range_err("Maximum call stack size exceeded");
    }
    vm.native_depth += 1;
    // A script can make a proxy for a guarded object: a change that goes through a proxy does not go to a
    // kept copy (`Heap::through`).
    let through = std::mem::replace(&mut vm.heap.through, false);
    let r = f(vm);
    vm.heap.through = through;
    vm.native_depth -= 1;
    r
}

fn configurable(p: &Prop) -> bool {
    p.flags() & CONFIGURABLE != 0
}

pub(crate) fn get_prototype_of(vm: &mut Vm, o: ObjId) -> JsResult<Value> {
    guarded(vm, |vm| {
        let op = start(vm, o, "getPrototypeOf")?;
        let Some(trap) = op.trap else { return vm.get_prototype_of(op.target) };
        let p = vm.call(trap, op.handler, &[Value::obj(op.target)])?;
        if !p.is_object() && !p.is_null() {
            return vm.type_err("'getPrototypeOf' on proxy: trap returned neither object nor null");
        }
        if vm.is_extensible(op.target)? {
            return Ok(p);
        }
        let tp = vm.get_prototype_of(op.target)?;
        if p != tp {
            return vm.type_err("'getPrototypeOf' on proxy: proxy target is non-extensible but the trap did not return its actual prototype");
        }
        Ok(p)
    })
}

pub(crate) fn set_prototype_of(vm: &mut Vm, o: ObjId, proto: Value) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "setPrototypeOf")?;
        let Some(trap) = op.trap else { return vm.set_prototype_of(op.target, proto) };
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), proto])?;
        if !vm.to_boolean(r) {
            return Ok(false);
        }
        if vm.is_extensible(op.target)? {
            return Ok(true);
        }
        let tp = vm.get_prototype_of(op.target)?;
        if proto != tp {
            return vm.type_err("'setPrototypeOf' on proxy: trap returned truish for setting a new prototype on the non-extensible proxy target");
        }
        Ok(true)
    })
}

pub(crate) fn is_extensible(vm: &mut Vm, o: ObjId) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "isExtensible")?;
        let Some(trap) = op.trap else { return vm.is_extensible(op.target) };
        let r = vm.call(trap, op.handler, &[Value::obj(op.target)])?;
        let b = vm.to_boolean(r);
        if b != vm.is_extensible(op.target)? {
            return vm.type_err("'isExtensible' on proxy: trap result does not reflect extensibility of proxy target");
        }
        Ok(b)
    })
}

pub(crate) fn prevent_extensions(vm: &mut Vm, o: ObjId) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "preventExtensions")?;
        let Some(trap) = op.trap else { return vm.prevent_extensions(op.target) };
        let r = vm.call(trap, op.handler, &[Value::obj(op.target)])?;
        let b = vm.to_boolean(r);
        if b && vm.is_extensible(op.target)? {
            return vm.type_err("'preventExtensions' on proxy: trap returned truish but the proxy target is extensible");
        }
        Ok(b)
    })
}

pub(crate) fn get_own_property(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<Option<Prop>> {
    guarded(vm, |vm| {
        let op = start(vm, o, "getOwnPropertyDescriptor")?;
        let Some(trap) = op.trap else { return vm.get_own_property(op.target, key) };
        let kv = vm.heap.key_to_value(key);
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), kv])?;
        if !r.is_object() && !r.is_undefined() {
            return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap returned neither object nor undefined");
        }
        let td = vm.get_own_property(op.target, key)?;
        if r.is_undefined() {
            let Some(td) = td else { return Ok(None) };
            if !configurable(&td) {
                return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap returned undefined for a property that is non-configurable in the proxy target");
            }
            if !vm.is_extensible(op.target)? {
                return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap returned undefined for a property that exists in the non-extensible proxy target");
            }
            return Ok(None);
        }
        let ext = vm.is_extensible(op.target)?;
        let d = vm.to_prop_desc(r)?;
        // CompletePropertyDescriptor.
        let bit = |b: Option<bool>, f: u8| if b == Some(true) { f } else { 0 };
        let ec = bit(d.enumerable, ENUMERABLE) | bit(d.configurable, CONFIGURABLE);
        let result = if d.is_accessor() {
            Prop::Accessor { get: d.get.unwrap_or(Value::UNDEFINED), set: d.set.unwrap_or(Value::UNDEFINED), flags: ec | ACCESSOR }
        } else {
            Prop::Data { value: d.value.unwrap_or(Value::UNDEFINED), flags: ec | bit(d.writable, WRITABLE) }
        };
        let full = match result {
            Prop::Data { value, flags } => PropDesc::data(value, flags),
            Prop::Accessor { get, set, flags } => {
                PropDesc { get: Some(get), set: Some(set), enumerable: Some(flags & ENUMERABLE != 0), configurable: Some(flags & CONFIGURABLE != 0), ..Default::default() }
            }
        };
        let valid = match &td {
            Some(cur) => vm.compatible(cur, &full),
            None => ext,
        };
        if !valid {
            return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap returned a descriptor that is incompatible with the property in the proxy target");
        }
        if !configurable(&result) {
            match &td {
                Some(cur) if !configurable(cur) => {
                    if let (Prop::Data { flags: rf, .. }, Prop::Data { flags: tf, .. }) = (&result, cur) {
                        if rf & WRITABLE == 0 && tf & WRITABLE != 0 {
                            return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap reported a non-configurable and non-writable property that is writable in the proxy target");
                        }
                    }
                }
                _ => {
                    return vm.type_err("'getOwnPropertyDescriptor' on proxy: trap reported non-configurability for a property that is configurable or absent in the proxy target");
                }
            }
        }
        Ok(Some(result))
    })
}

/// FromPropertyDescriptor: an object that has only the fields that are present.
fn desc_object(vm: &mut Vm, d: &PropDesc) -> Value {
    let o = vm.new_object();
    let flag = |b: Option<bool>| b.map(Value::bool);
    for (name, v) in [("value", d.value), ("writable", flag(d.writable)), ("get", d.get), ("set", d.set), ("enumerable", flag(d.enumerable)), ("configurable", flag(d.configurable))] {
        if let Some(v) = v {
            vm.data(o, name, v, WEC);
        }
    }
    Value::obj(o)
}

pub(crate) fn define_own(vm: &mut Vm, o: ObjId, key: PropKey, desc: &PropDesc) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "defineProperty")?;
        let Some(trap) = op.trap else { return vm.define_own(op.target, key, desc) };
        let kv = vm.heap.key_to_value(key);
        let dv = desc_object(vm, desc);
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), kv, dv])?;
        if !vm.to_boolean(r) {
            return Ok(false);
        }
        let td = vm.get_own_property(op.target, key)?;
        let ext = vm.is_extensible(op.target)?;
        let setting_nc = desc.configurable == Some(false);
        match td {
            None => {
                if !ext {
                    return vm.type_err("'defineProperty' on proxy: trap returned truish for adding a property to the non-extensible proxy target");
                }
                if setting_nc {
                    return vm.type_err("'defineProperty' on proxy: trap returned truish for defining a non-configurable property that does not exist in the proxy target");
                }
            }
            Some(cur) => {
                if !vm.compatible(&cur, desc) {
                    return vm.type_err("'defineProperty' on proxy: trap returned truish for a descriptor that is incompatible with the property in the proxy target");
                }
                if setting_nc && configurable(&cur) {
                    return vm.type_err("'defineProperty' on proxy: trap returned truish for defining a non-configurable property that is configurable in the proxy target");
                }
                if let Prop::Data { flags, .. } = cur {
                    if flags & (CONFIGURABLE | WRITABLE) == WRITABLE && desc.writable == Some(false) {
                        return vm.type_err("'defineProperty' on proxy: trap returned truish for defining a non-writable property that is non-configurable and writable in the proxy target");
                    }
                }
            }
        }
        Ok(true)
    })
}

pub(crate) fn has(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "has")?;
        let Some(trap) = op.trap else { return vm.has_property(op.target, key) };
        let kv = vm.heap.key_to_value(key);
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), kv])?;
        let b = vm.to_boolean(r);
        if !b {
            if let Some(td) = vm.get_own_property(op.target, key)? {
                if !configurable(&td) {
                    return vm.type_err("'has' on proxy: trap returned falsish for a property that is non-configurable in the proxy target");
                }
                if !vm.is_extensible(op.target)? {
                    return vm.type_err("'has' on proxy: trap returned falsish for a property that exists in the non-extensible proxy target");
                }
            }
        }
        Ok(b)
    })
}

pub(crate) fn get(vm: &mut Vm, o: ObjId, key: PropKey, receiver: Value) -> JsResult<Value> {
    guarded(vm, |vm| {
        let op = start(vm, o, "get")?;
        let Some(trap) = op.trap else { return vm.get(op.target, key, receiver) };
        let kv = vm.heap.key_to_value(key);
        let v = vm.call(trap, op.handler, &[Value::obj(op.target), kv, receiver])?;
        match vm.get_own_property(op.target, key)? {
            Some(Prop::Data { value, flags }) if flags & (CONFIGURABLE | WRITABLE) == 0 && !vm.same_value(v, value) => {
                vm.type_err("'get' on proxy: the property is read-only and non-configurable in the proxy target but the trap did not return its actual value")
            }
            Some(Prop::Accessor { get, flags, .. }) if flags & CONFIGURABLE == 0 && get.is_undefined() && !v.is_undefined() => {
                vm.type_err("'get' on proxy: the property is a non-configurable accessor without a getter in the proxy target but the trap did not return undefined")
            }
            _ => Ok(v),
        }
    })
}

pub(crate) fn set(vm: &mut Vm, o: ObjId, key: PropKey, value: Value, receiver: Value) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "set")?;
        let Some(trap) = op.trap else { return vm.set(op.target, key, value, receiver) };
        let kv = vm.heap.key_to_value(key);
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), kv, value, receiver])?;
        if !vm.to_boolean(r) {
            return Ok(false);
        }
        match vm.get_own_property(op.target, key)? {
            Some(Prop::Data { value: tv, flags }) if flags & (CONFIGURABLE | WRITABLE) == 0 && !vm.same_value(value, tv) => {
                vm.type_err("'set' on proxy: trap returned truish for a property that is read-only and non-configurable in the proxy target with a different value")
            }
            Some(Prop::Accessor { set, flags, .. }) if flags & CONFIGURABLE == 0 && set.is_undefined() => {
                vm.type_err("'set' on proxy: trap returned truish for a property that is a non-configurable accessor without a setter in the proxy target")
            }
            _ => Ok(true),
        }
    })
}

pub(crate) fn delete(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<bool> {
    guarded(vm, |vm| {
        let op = start(vm, o, "deleteProperty")?;
        let Some(trap) = op.trap else { return vm.delete(op.target, key) };
        let kv = vm.heap.key_to_value(key);
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), kv])?;
        if !vm.to_boolean(r) {
            return Ok(false);
        }
        let Some(td) = vm.get_own_property(op.target, key)? else { return Ok(true) };
        if !configurable(&td) {
            return vm.type_err("'deleteProperty' on proxy: trap returned truish for a property that is non-configurable in the proxy target");
        }
        if !vm.is_extensible(op.target)? {
            return vm.type_err("'deleteProperty' on proxy: trap returned truish for a property of the non-extensible proxy target");
        }
        Ok(true)
    })
}

pub(crate) fn own_keys(vm: &mut Vm, o: ObjId) -> JsResult<Vec<PropKey>> {
    guarded(vm, |vm| {
        let op = start(vm, o, "ownKeys")?;
        let Some(trap) = op.trap else { return vm.own_property_keys(op.target) };
        let arr = vm.call(trap, op.handler, &[Value::obj(op.target)])?;
        // CreateListFromArrayLike. Only strings and symbols are permitted.
        let Some(ao) = arr.as_obj() else { return vm.type_err("'ownKeys' on proxy: trap result is not an object") };
        let len = vm.get(ao, PropKey::Atom(vm.names.length), arr)?;
        let len = vm.to_length(len)?;
        let mut keys: Vec<PropKey> = Vec::new();
        let mut i = 0.0;
        while i < len {
            vm.tick(4)?;
            let k = vm.key_from_f64(i);
            let v = vm.get(ao, k, arr)?;
            if !v.is_string() && !v.is_symbol() {
                return vm.type_err("'ownKeys' on proxy: trap result contains a value that is neither a string nor a symbol");
            }
            let k = vm.to_key(v)?;
            if keys.contains(&k) {
                return vm.type_err("'ownKeys' on proxy: trap returned duplicate entries");
            }
            keys.push(k);
            i += 1.0;
        }
        let ext = vm.is_extensible(op.target)?;
        let target_keys = vm.own_property_keys(op.target)?;
        let (mut conf, mut nonconf) = (Vec::new(), Vec::new());
        for k in target_keys {
            match vm.get_own_property(op.target, k)? {
                Some(p) if !configurable(&p) => nonconf.push(k),
                _ => conf.push(k),
            }
        }
        if ext && nonconf.is_empty() {
            return Ok(keys);
        }
        let mut unchecked = keys.clone();
        for k in nonconf {
            match unchecked.iter().position(|u| *u == k) {
                Some(i) => unchecked.swap_remove(i),
                None => return vm.type_err("'ownKeys' on proxy: trap result does not include a non-configurable key of the proxy target"),
            };
        }
        if ext {
            return Ok(keys);
        }
        for k in conf {
            match unchecked.iter().position(|u| *u == k) {
                Some(i) => unchecked.swap_remove(i),
                None => return vm.type_err("'ownKeys' on proxy: trap result does not include a key of the non-extensible proxy target"),
            };
        }
        if !unchecked.is_empty() {
            return vm.type_err("'ownKeys' on proxy: trap returned extra keys but the proxy target is non-extensible");
        }
        Ok(keys)
    })
}

pub(crate) fn call(vm: &mut Vm, o: ObjId, this: Value, args: &[Value]) -> JsResult<Value> {
    guarded(vm, |vm| {
        let op = start(vm, o, "apply")?;
        let Some(trap) = op.trap else { return vm.call(Value::obj(op.target), this, args) };
        let arr = Value::obj(vm.new_array(args.to_vec()));
        vm.call(trap, op.handler, &[Value::obj(op.target), this, arr])
    })
}

pub(crate) fn construct(vm: &mut Vm, o: ObjId, args: &[Value], new_target: Value) -> JsResult<Value> {
    guarded(vm, |vm| {
        let op = start(vm, o, "construct")?;
        let Some(trap) = op.trap else { return vm.construct(Value::obj(op.target), args, new_target) };
        let arr = Value::obj(vm.new_array(args.to_vec()));
        let r = vm.call(trap, op.handler, &[Value::obj(op.target), arr, new_target])?;
        if !r.is_object() {
            return vm.type_err("'construct' on proxy: trap returned a value that is not an object");
        }
        Ok(r)
    })
}

/// IsArray for a proxy: the answer of its target. A revoked proxy throws a TypeError.
pub(crate) fn is_array(vm: &mut Vm, mut o: ObjId) -> JsResult<bool> {
    loop {
        match &vm.heap.obj(o).kind {
            ObjectKind::Proxy { target, .. } => match target.as_obj() {
                Some(t) => o = t,
                None => return vm.type_err("Cannot perform 'IsArray' on a proxy that has been revoked"),
            },
            ObjectKind::Array(_) => return Ok(true),
            _ => return Ok(false),
        }
        vm.tick(1)?;
    }
}

/// The built-in tag of a proxy for `Object.prototype.toString`.
pub(crate) fn builtin_tag(vm: &mut Vm, o: ObjId) -> JsResult<&'static str> {
    Ok(if is_array(vm, o)? {
        "Array"
    } else if vm.is_callable(Value::obj(o)) {
        "Function"
    } else {
        "Object"
    })
}

// ---- The Proxy constructor ----

fn create(vm: &mut Vm, target: Value, handler: Value) -> JsResult<Value> {
    if !target.is_object() || !handler.is_object() {
        return vm.type_err("Cannot create proxy with a non-object as target or handler");
    }
    let (callable, ctor) = (vm.is_callable(target), vm.is_constructor(target));
    Ok(Value::obj(vm.heap.alloc_object(Value::NULL, ObjectKind::Proxy { target, handler, callable, ctor })))
}

fn proxy_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if vm.new_target.is_undefined() {
        return vm.type_err("Constructor Proxy requires 'new'");
    }
    create(vm, arg(args, 0), arg(args, 1))
}

fn proxy_revoke(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(f) = vm.callee.as_obj() else { return Ok(Value::UNDEFINED) };
    let p = match &mut vm.heap.obj_mut(f).kind {
        ObjectKind::NativeClosure { data, .. } => std::mem::replace(&mut data[0], Value::NULL),
        _ => Value::NULL,
    };
    if let Some(p) = p.as_obj() {
        if let ObjectKind::Proxy { target, handler, .. } = &mut vm.heap.obj_mut(p).kind {
            *target = Value::NULL;
            *handler = Value::NULL;
        }
    }
    Ok(Value::UNDEFINED)
}

fn proxy_revocable(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let p = create(vm, arg(args, 0), arg(args, 1))?;
    let revoke = vm.make_native_closure("", 0, proxy_revoke, vec![p]);
    let o = vm.new_object();
    vm.data(o, "proxy", p, WEC);
    vm.data(o, "revoke", revoke, WEC);
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm) {
    let c = vm.make_native("Proxy", 2, proxy_ctor, true);
    vm.method(c, "revocable", 2, proxy_revocable);
    let g = vm.realm.global;
    vm.data(g, "Proxy", Value::obj(c), WC);
}
