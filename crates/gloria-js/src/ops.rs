//! Property operations, type conversions, and operators. They follow the abstract operations in chapters 7 and 10 of the specification.

use std::rc::Rc;

use crate::ast::BinaryOp;
use crate::builtins::proxy;
use crate::builtins::typedarray;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::numconv;
use crate::value::*;

/// The current state of an own property.
#[derive(Clone, Copy, Debug)]
pub enum Prop {
    Data { value: Value, flags: u8 },
    Accessor { get: Value, set: Value, flags: u8 },
}

impl Prop {
    pub fn flags(&self) -> u8 {
        match self {
            Prop::Data { flags, .. } | Prop::Accessor { flags, .. } => *flags,
        }
    }
}

/// Property descriptor: each field can be absent.
#[derive(Default, Clone, Copy, Debug)]
pub struct PropDesc {
    pub value: Option<Value>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl PropDesc {
    pub fn data(value: Value, flags: u8) -> PropDesc {
        PropDesc {
            value: Some(value),
            writable: Some(flags & WRITABLE != 0),
            enumerable: Some(flags & ENUMERABLE != 0),
            configurable: Some(flags & CONFIGURABLE != 0),
            ..Default::default()
        }
    }
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
}

/// The largest number of holes allowed between the contiguous elements of an array and its end. A farther index goes to sparse storage.
const MAX_GAP: usize = 1024;

impl Vm {
    // ---- Own properties ----

    pub fn get_own_prop(&mut self, o: ObjId, key: PropKey) -> Option<Prop> {
        if self.is_typed_array(o) { if let Some(r) = typedarray::get_own(self, o, key) { return r; } }
        let obj = self.heap.obj(o);
        match &obj.kind {
            ObjectKind::Array(a) => match key {
                PropKey::Index(i) => {
                    if let Some(v) = a.elems.get(i as usize) {
                        if !v.is_empty() {
                            return Some(Prop::Data { value: *v, flags: WEC });
                        }
                    }
                }
                PropKey::Atom(n) if n == self.names.length => {
                    return Some(Prop::Data { value: Value::num(a.length as f64), flags: if a.length_writable { WRITABLE } else { 0 } });
                }
                _ => {}
            },
            ObjectKind::String(s) => match key {
                PropKey::Index(i) => {
                    let d = self.heap.str_data(*s);
                    if (i as usize) < d.len() {
                        let c = d[i as usize];
                        let v = self.heap.str_from_u16(&[c]);
                        return Some(Prop::Data { value: v, flags: ENUMERABLE });
                    }
                }
                PropKey::Atom(n) if n == self.names.length => {
                    let len = self.heap.str_len(*s);
                    return Some(Prop::Data { value: Value::int(len as i32), flags: 0 });
                }
                _ => {}
            },
            // A binding that is not initialized gives the "empty" value. `check_own` and `get` report it.
            ObjectKind::Namespace { exports, .. } if !matches!(key, PropKey::Symbol(_)) => {
                let (_, c) = exports.iter().find(|(k, _)| *k == key)?;
                return Some(Prop::Data { value: self.heap.cell(*c), flags: WRITABLE | ENUMERABLE });
            }
            ObjectKind::MappedArguments(_) => {
                if let Some(c) = self.mapped_cell(o, key) {
                    if let Some((_, flags)) = self.heap.shape_lookup(obj.shape, key) {
                        return Some(Prop::Data { value: self.heap.cell(c), flags });
                    }
                }
            }
            _ => {}
        }
        // Trusted code reads the kept copy of a guarded object (docs/js-engine-design.md, section 2c).
        let obj = self.heap.obj(self.heap.view(o));
        let Some((slot, flags)) = self.heap.shape_lookup(obj.shape, key) else { return self.unshaped_own_prop(o, key) };
        Some(if flags & ACCESSOR != 0 {
            Prop::Accessor { get: obj.slots[slot as usize], set: obj.slots[slot as usize + 1], flags }
        } else {
            Prop::Data { value: obj.slots[slot as usize], flags }
        })
    }

    /// The part of [[GetOwnProperty]] of a module namespace object that can throw:
    /// the evaluation of a deferred module, then a ReferenceError if the binding is not initialized.
    pub fn check_own(&mut self, o: ObjId, key: PropKey) -> JsResult<()> {
        if !self.namespace_key(o, key)? {
            return Ok(());
        }
        if let ObjectKind::Namespace { exports, .. } = &self.heap.obj(o).kind {
            if let Some((_, c)) = exports.iter().find(|(k, _)| *k == key) {
                if self.heap.cell(*c).is_empty() {
                    let k = self.key_display(key);
                    return self.throw(crate::interp::ErrorType::Reference, &format!("Cannot access '{k}' before initialization"));
                }
            }
        }
        Ok(())
    }

    /// The first steps of an internal method of a module namespace object that gets a property key.
    /// The result is `false` if the object is not a namespace object or the key is "symbol-like":
    /// the caller then uses the ordinary method. A symbol is symbol-like. The key `then` of a deferred
    /// namespace object is symbol-like too.
    /// For all other keys, a deferred namespace object evaluates its module here (GetModuleExportsList).
    fn namespace_key(&mut self, o: ObjId, key: PropKey) -> JsResult<bool> {
        let ObjectKind::Namespace { deferred, .. } = &self.heap.obj(o).kind else { return Ok(false) };
        if matches!(key, PropKey::Symbol(_)) {
            return Ok(false);
        }
        if let Some(m) = *deferred {
            if key == PropKey::Atom(self.heap.atom("then")) {
                return Ok(false);
            }
            crate::module::evaluate_deferred(self, m as usize)?;
        }
        Ok(true)
    }

    /// The box of the parameter that the element `key` of a mapped arguments object shares its value with.
    fn mapped_cell(&self, o: ObjId, key: PropKey) -> Option<CellId> {
        match (&self.heap.obj(o).kind, key) {
            (ObjectKind::MappedArguments(map), PropKey::Index(i)) => map.get(i as usize).copied().flatten(),
            _ => None,
        }
    }

    /// Disconnect the element `key` of a mapped arguments object from its parameter.
    fn unmap_arg(&mut self, o: ObjId, key: PropKey) {
        if let (ObjectKind::MappedArguments(map), PropKey::Index(i)) = (&mut self.heap.obj_mut(o).kind, key) {
            if let Some(m) = map.get_mut(i as usize) {
                *m = None;
            }
        }
    }

    /// A plain function in sloppy mode has `caller` and `arguments` as own properties.
    /// They hide the accessors of `Function.prototype`, which throw. Old scripts read these properties.
    /// `arguments` is `undefined`. `caller` is the function that called the newest active call of the function
    /// (see `sloppy_caller`).
    /// The properties are not in the shape, thus a function pays nothing for them.
    /// Known debt: the list of own keys does not have them.
    fn sloppy_function_prop(&self, o: ObjId, key: PropKey) -> Option<Prop> {
        let (ObjectKind::Closure(c), PropKey::Atom(a)) = (&self.heap.obj(o).kind, key) else { return None };
        if c.proto.strict || !c.proto.is_ctor || c.proto.is_class_ctor {
            return None;
        }
        if a == self.names.caller {
            return Some(Prop::Data { value: self.sloppy_caller(o), flags: 0 });
        }
        (a == self.names.arguments).then_some(Prop::Data { value: Value::UNDEFINED, flags: 0 })
    }

    /// The value of `caller` of the sloppy function `o`: the function of the frame below the newest frame of `o`.
    /// It is `null` if `o` is not active, if a script or a module made the call, if the caller is strict
    /// (ECMA-262, section 17.1, does not permit a strict function as the value), or if the caller is a function
    /// of another realm (a function must not get an object of a realm that called it through a boundary).
    /// A native function has no frame: for a call through `apply`, the value is the function that called `apply`.
    fn sloppy_caller(&self, o: ObjId) -> Value {
        let Some(i) = self.frames.iter().rposition(|f| f.func == Some(o)) else { return Value::NULL };
        let Some(caller) = i.checked_sub(1).and_then(|below| self.frames[below].func) else { return Value::NULL };
        let ob = self.heap.obj(caller);
        match &ob.kind {
            ObjectKind::Closure(c) if !c.proto.strict && ob.realm == self.heap.obj(o).realm => Value::obj(caller),
            _ => Value::NULL,
        }
    }

    /// An own property that is not in the shape: a property that a host object calculates, or a property of
    /// a sloppy function. Only a lookup that finds nothing in the shape comes here.
    fn unshaped_own_prop(&mut self, o: ObjId, key: PropKey) -> Option<Prop> {
        if self.is_host(o) {
            return self.host_get_own(o, key);
        }
        self.sloppy_function_prop(o, key)
    }

    /// Where an own property is stored: in the contiguous part of the array, or in the shape.
    fn is_dense(&self, o: ObjId, key: PropKey) -> bool {
        if let (ObjectKind::Array(a), PropKey::Index(i)) = (&self.heap.obj(o).kind, key) {
            return a.elems.get(i as usize).is_some_and(|v| !v.is_empty());
        }
        false
    }

    /// The specification [[DefineOwnProperty]]. Returns whether it succeeded.
    pub fn define_own(&mut self, o: ObjId, key: PropKey, desc: &PropDesc) -> JsResult<bool> {
        if self.is_proxy(o) { return proxy::define_own(self, o, key, desc); }
        if self.is_typed_array(o) { if let Some(r) = typedarray::define_own(self, o, key, desc)? { return Ok(r); } }
        match &self.heap.obj(o).kind {
            ObjectKind::Array(a) => {
                if key == PropKey::Atom(self.names.length) {
                    return self.array_set_length(o, desc);
                }
                if let PropKey::Index(i) = key {
                    let (len, writable) = (a.length, a.length_writable);
                    if i >= len && !writable {
                        return Ok(false);
                    }
                    if !self.ordinary_define(o, key, desc) {
                        return Ok(false);
                    }
                    if i >= len {
                        if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                            a.length = i + 1;
                        }
                    }
                    return Ok(true);
                }
            }
            ObjectKind::Namespace { .. } => {
                if self.namespace_key(o, key)? {
                    self.check_own(o, key)?;
                    let Some(Prop::Data { value, .. }) = self.get_own_prop(o, key) else { return Ok(false) };
                    if desc.configurable == Some(true) || desc.enumerable == Some(false) || desc.is_accessor() || desc.writable == Some(false) {
                        return Ok(false);
                    }
                    return Ok(desc.value.is_none_or(|v| self.same_value(v, value)));
                }
            }
            ObjectKind::MappedArguments(_) => {
                if let Some(c) = self.mapped_cell(o, key) {
                    let mut d = *desc;
                    if d.is_data() && d.value.is_none() && d.writable == Some(false) {
                        d.value = Some(self.heap.cell(c));
                    }
                    if !self.ordinary_define(o, key, &d) {
                        return Ok(false);
                    }
                    if desc.is_accessor() {
                        self.unmap_arg(o, key);
                    } else {
                        if let Some(v) = desc.value {
                            self.heap.set_cell(c, v);
                        }
                        if desc.writable == Some(false) {
                            self.unmap_arg(o, key);
                        }
                    }
                    return Ok(true);
                }
            }
            ObjectKind::String(_) | ObjectKind::Closure(_) => {
                if let Some(cur) = self.get_own_prop(o, key) {
                    if self.heap.lookup(o, key).is_none() {
                        // The properties that the object has by itself and that are not in the shape:
                        // the indexes and the length of a string, `caller` and `arguments` of a sloppy function.
                        // Accept only a descriptor that changes nothing.
                        let ok = self.compatible(&cur, desc);
                        // `caller` is not writable and not configurable, and its value changes with the calls.
                        // A definition that succeeds puts the property into the shape: from then on the value
                        // is constant, as the invariants of the internal methods need.
                        if let (true, PropKey::Atom(a), Prop::Data { value, flags }) = (ok, key, cur) {
                            if a == self.names.caller {
                                self.heap.add_prop(o, key, flags, value, Value::UNDEFINED);
                            }
                        }
                        return Ok(ok);
                    }
                }
            }
            ObjectKind::Host(_) => {
                // A property that the host calculates (an item of a collection, a named property) is not in the
                // shape, so the ordinary steps cannot change it. As Web IDL says for a legacy platform object, a
                // data descriptor with a value goes to the setter of the host, and another descriptor fails.
                if self.heap.lookup(o, key).is_none() && self.host_get_own(o, key).is_some() {
                    return match desc.value {
                        Some(v) if !desc.is_accessor() => Ok(self.host_set(o, key, v)? == Some(true)),
                        _ => Ok(false),
                    };
                }
            }
            _ => {}
        }
        Ok(self.ordinary_define(o, key, desc))
    }

    /// A non-configurable property: is the descriptor compatible with the current state?
    pub(crate) fn compatible(&self, cur: &Prop, desc: &PropDesc) -> bool {
        let flags = cur.flags();
        if flags & CONFIGURABLE == 0 {
            if desc.configurable == Some(true) {
                return false;
            }
            if let Some(e) = desc.enumerable {
                if e != (flags & ENUMERABLE != 0) {
                    return false;
                }
            }
            if !desc.is_accessor() && !desc.is_data() {
                return true;
            }
            match cur {
                Prop::Data { value, flags } => {
                    if desc.is_accessor() {
                        return false;
                    }
                    if flags & WRITABLE == 0 {
                        if desc.writable == Some(true) {
                            return false;
                        }
                        if let Some(v) = desc.value {
                            if !self.same_value(v, *value) {
                                return false;
                            }
                        }
                    }
                }
                Prop::Accessor { get, set, .. } => {
                    if desc.is_data() {
                        return false;
                    }
                    if desc.get.is_some_and(|g| g != *get) || desc.set.is_some_and(|s| s != *set) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn ordinary_define(&mut self, o: ObjId, key: PropKey, desc: &PropDesc) -> bool {
        let flag = |b: Option<bool>, f: u8| if b == Some(true) { f } else { 0 };
        let Some(cur) = self.get_own_prop(o, key) else {
            if !self.heap.obj(o).extensible {
                return false;
            }
            let ec = flag(desc.enumerable, ENUMERABLE) | flag(desc.configurable, CONFIGURABLE);
            if desc.is_accessor() {
                self.heap.add_prop(o, key, ec | ACCESSOR, desc.get.unwrap_or(Value::UNDEFINED), desc.set.unwrap_or(Value::UNDEFINED));
            } else {
                let flags = ec | flag(desc.writable, WRITABLE);
                self.add_data(o, key, desc.value.unwrap_or(Value::UNDEFINED), flags);
            }
            return true;
        };
        if !self.compatible(&cur, desc) {
            return false;
        }
        let old = cur.flags();
        let pick = |b: Option<bool>, f: u8| match b {
            Some(true) => f,
            Some(false) => 0,
            None => old & f,
        };
        let ec = pick(desc.enumerable, ENUMERABLE) | pick(desc.configurable, CONFIGURABLE);
        let (flags, v1, v2) = match cur {
            Prop::Data { value, .. } if !desc.is_accessor() => (ec | pick(desc.writable, WRITABLE), desc.value.unwrap_or(value), Value::UNDEFINED),
            Prop::Accessor { get, set, .. } if !desc.is_data() => (ec | ACCESSOR, desc.get.unwrap_or(get), desc.set.unwrap_or(set)),
            Prop::Data { .. } => (ec | ACCESSOR, desc.get.unwrap_or(Value::UNDEFINED), desc.set.unwrap_or(Value::UNDEFINED)),
            Prop::Accessor { .. } => (ec | flag(desc.writable, WRITABLE), desc.value.unwrap_or(Value::UNDEFINED), Value::UNDEFINED),
        };
        if self.is_dense(o, key) {
            let PropKey::Index(i) = key else { unreachable!() };
            if flags == WEC {
                if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                    a.elems[i as usize] = v1;
                }
            } else {
                if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                    a.elems[i as usize] = Value::EMPTY;
                }
                self.heap.add_prop(o, key, flags, v1, v2);
            }
        } else {
            self.heap.change_prop(o, key, flags, v1, v2);
        }
        true
    }

    /// Add a data property that is known not to exist. An array index goes into the contiguous part when possible.
    fn add_data(&mut self, o: ObjId, key: PropKey, value: Value, flags: u8) {
        if let (PropKey::Index(i), true) = (key, flags == WEC) {
            let room = self.heap.room();
            if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                let i = i as usize;
                if i < a.elems.len() {
                    a.elems[i] = value;
                    return;
                }
                if i - a.elems.len() <= MAX_GAP {
                    let grown = crate::heap::grow_vec_to(&mut a.elems, i + 1, room);
                    a.elems.resize(i, Value::EMPTY);
                    a.elems.push(value);
                    self.heap.charge(grown);
                    return;
                }
            }
        }
        self.heap.add_prop(o, key, flags, value, Value::UNDEFINED);
    }

    /// Define a data property (the CreateDataProperty kind). Throws a TypeError on failure.
    pub fn define_data(&mut self, o: ObjId, key: PropKey, value: Value, flags: u8) -> JsResult<()> {
        // Fast path: a new property on an ordinary object.
        let obj = self.heap.obj(o);
        if matches!(obj.kind, ObjectKind::Ordinary) && obj.extensible && self.heap.shape_lookup(obj.shape, key).is_none() {
            self.heap.add_prop(o, key, flags, value, Value::UNDEFINED);
            return Ok(());
        }
        // Fast path: an element in the contiguous part of an array, or a new element at its end.
        if let (ObjectKind::Array(a), PropKey::Index(i), WEC) = (&obj.kind, key, flags) {
            let (i, n) = (i as usize, a.elems.len());
            let at_end = i == n && a.length as usize == n && a.length_writable && obj.extensible && !self.heap.shape(obj.shape).has_index;
            if at_end || a.elems.get(i).is_some_and(|v| !v.is_empty()) {
                let room = self.heap.room();
                if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                    if at_end {
                        let grown = a.push(value, room);
                        a.length += 1;
                        if grown != 0 {
                            self.heap.charge(grown);
                        }
                    } else {
                        a.elems[i] = value;
                    }
                }
                return Ok(());
            }
        }
        if !self.define_own(o, key, &PropDesc::data(value, flags))? {
            return self.type_err("Cannot define property");
        }
        Ok(())
    }

    fn array_set_length(&mut self, o: ObjId, desc: &PropDesc) -> JsResult<bool> {
        let mut new_len = None;
        if let Some(v) = desc.value {
            let n = self.to_number(v)?;
            let u = numconv::to_uint32(n);
            // The specification converts twice. The side effects of the second conversion must also happen.
            let n2 = self.to_number(v)?;
            if u as f64 != n2 {
                return self.range_err("Invalid array length");
            }
            new_len = Some(u);
        }
        let (old_len, writable) = match &self.heap.obj(o).kind {
            ObjectKind::Array(a) => (a.length, a.length_writable),
            _ => unreachable!(),
        };
        if desc.configurable == Some(true) || desc.enumerable == Some(true) || desc.is_accessor() {
            return Ok(false);
        }
        if !writable && desc.writable == Some(true) {
            return Ok(false);
        }
        let mut ok = true;
        if let Some(n) = new_len {
            if n != old_len {
                if !writable {
                    return Ok(false);
                }
                let mut final_len = n;
                if n < old_len {
                    // First delete the sparse indices and the indices that have attributes, from largest to smallest. An index that cannot be deleted stops the process.
                    let mut sparse: Vec<u32> = self
                        .heap
                        .shape_keys(self.heap.obj(o).shape)
                        .into_iter()
                        .filter_map(|(k, _)| match k {
                            PropKey::Index(i) if i >= n => Some(i),
                            _ => None,
                        })
                        .collect();
                    sparse.sort_unstable_by(|a, b| b.cmp(a));
                    for i in sparse {
                        let (_, flags) = self.heap.lookup(o, PropKey::Index(i)).unwrap();
                        if flags & CONFIGURABLE == 0 {
                            final_len = i + 1;
                            ok = false;
                            break;
                        }
                        self.heap.remove_prop(o, PropKey::Index(i));
                    }
                }
                if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                    if (final_len as usize) < a.elems.len() {
                        a.elems.truncate(final_len as usize);
                    }
                    a.length = final_len;
                }
            }
        }
        if desc.writable == Some(false) {
            if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                a.length_writable = false;
            }
        }
        Ok(ok)
    }

    // ---- Read, write, delete, query ----

    pub fn get(&mut self, o: ObjId, key: PropKey, receiver: Value) -> JsResult<Value> {
        let mut cur = o;
        let mut hops = 0u32;
        loop {
            if self.is_proxy(cur) { return proxy::get(self, cur, key, receiver); }
            if self.is_typed_array(cur) { if let Some(r) = typedarray::get(self, cur, key, receiver)? { return Ok(r); } }
            self.namespace_key(cur, key)?;
            let own = if hops > 0 && self.hidden_element(cur, key) { None } else { self.get_own_prop(cur, key) };
            match own {
                Some(Prop::Data { value, .. }) => {
                    if value.is_empty() {
                        self.check_own(cur, key)?;
                    }
                    return Ok(value);
                }
                Some(Prop::Accessor { get, .. }) => {
                    if get.is_undefined() {
                        return Ok(Value::UNDEFINED);
                    }
                    return self.call(get, receiver, &[]);
                }
                None => match self.heap.proto_of(cur).as_obj() {
                    Some(p) => cur = p,
                    None => return Ok(Value::UNDEFINED),
                },
            }
            hops += 1;
            if hops & 1023 == 0 {
                self.tick(1024)?;
            }
        }
    }

    /// Trusted code reads an element through the prototype chain, and `cur` is a guarded array on the chain
    /// (`Array.prototype`). The elements of an array are not in its kept copy, thus trusted code gets none.
    #[inline]
    fn hidden_element(&self, cur: ObjId, key: PropKey) -> bool {
        self.heap.trusted && matches!(key, PropKey::Index(_)) && {
            let obj = self.heap.obj(cur);
            obj.marks & (MARK_GUARD | MARK_KEPT) != 0 && matches!(obj.kind, ObjectKind::Array(_))
        }
    }

    /// The prototype of a primitive value. `undefined` and `null` have none.
    fn proto_for_primitive(&self, v: Value) -> Option<ObjId> {
        if v.is_string() {
            Some(self.realm.string_proto)
        } else if v.is_number() {
            Some(self.realm.number_proto)
        } else if v.is_bool() {
            Some(self.realm.boolean_proto)
        } else if v.is_symbol() {
            Some(self.realm.symbol_proto)
        } else if v.is_bigint() {
            self.realm.intrinsics.get("BigIntPrototype").copied()
        } else {
            None
        }
    }

    /// Read a property from any value.
    pub fn get_v(&mut self, v: Value, key: PropKey) -> JsResult<Value> {
        if let Some(o) = v.as_obj() {
            return self.get(o, key, v);
        }
        if let Some(s) = v.as_str() {
            match key {
                PropKey::Atom(n) if n == self.names.length => return Ok(Value::int(self.heap.str_len(s) as i32)),
                PropKey::Index(i) => {
                    let d = self.heap.str_data(s);
                    if (i as usize) < d.len() {
                        let c = d[i as usize];
                        return Ok(self.heap.str_from_u16(&[c]));
                    }
                }
                _ => {}
            }
        }
        match self.proto_for_primitive(v) {
            Some(p) => self.get(p, key, v),
            None => {
                let k = self.key_display(key);
                let what = if v.is_null() { "null" } else { "undefined" };
                self.type_err(&format!("Cannot read properties of {what} (reading '{k}')"))
            }
        }
    }

    pub fn key_display(&mut self, key: PropKey) -> String {
        match key {
            PropKey::Atom(a) => self.heap.atom_to_rust(a),
            PropKey::Index(i) => i.to_string(),
            PropKey::Symbol(_) => "Symbol()".into(),
        }
    }

    /// The specification [[Set]]. Returns whether it succeeded.
    pub fn set(&mut self, o: ObjId, key: PropKey, value: Value, receiver: Value) -> JsResult<bool> {
        let mut cur = o;
        let mut found_on = None;
        let mut first = true;
        loop {
            if self.is_proxy(cur) { return proxy::set(self, cur, key, value, receiver); }
            if self.is_typed_array(cur) { if let Some(r) = typedarray::set(self, cur, key, value, receiver)? { return Ok(r); } }
            if self.is_host(cur) { if let Some(r) = self.host_set(cur, key, value)? { return Ok(r); } }
            if matches!(self.heap.obj(cur).kind, ObjectKind::Namespace { .. }) {
                return Ok(false);
            }
            let own = if !first && self.hidden_element(cur, key) { None } else { self.get_own_prop(cur, key) };
            first = false;
            match own {
                Some(Prop::Data { flags, .. }) => {
                    if flags & WRITABLE == 0 {
                        return Ok(false);
                    }
                    found_on = Some(cur);
                    break;
                }
                Some(Prop::Accessor { set, .. }) => {
                    if set.is_undefined() {
                        return Ok(false);
                    }
                    self.call(set, receiver, &[value])?;
                    return Ok(true);
                }
                None => match self.heap.proto_of(cur).as_obj() {
                    Some(p) => cur = p,
                    None => break,
                },
            }
        }
        let Some(r) = receiver.as_obj() else { return Ok(false) };
        if found_on == Some(r) {
            // A writable data property of the receiver itself: write it directly.
            if self.is_dense(r, key) {
                let PropKey::Index(i) = key else { unreachable!() };
                if let ObjectKind::Array(a) = &mut self.heap.obj_mut(r).kind {
                    a.elems[i as usize] = value;
                }
                return Ok(true);
            }
            if let Some(c) = self.mapped_cell(r, key) {
                self.heap.set_cell(c, value);
            }
            if let Some((slot, _)) = self.heap.lookup(r, key) {
                self.heap.set_slot(r, key, slot, value);
                return Ok(true);
            }
            // Array length and similar properties.
            return self.define_own(r, key, &PropDesc { value: Some(value), ..Default::default() });
        }
        match self.get_own_property(r, key)? {
            Some(Prop::Accessor { .. }) => Ok(false),
            Some(Prop::Data { flags, .. }) => {
                if flags & WRITABLE == 0 {
                    return Ok(false);
                }
                self.define_own(r, key, &PropDesc { value: Some(value), ..Default::default() })
            }
            None => self.define_own(r, key, &PropDesc::data(value, WEC)),
        }
    }

    /// Assign `target[key] = value`. In strict mode, a failed write throws a TypeError.
    pub fn put(&mut self, target: Value, key: PropKey, value: Value, strict: bool) -> JsResult<()> {
        let ok = if let Some(o) = target.as_obj() {
            // Fast path: an own writable data property.
            let obj = self.heap.obj(o);
            if obj.marks & (MARK_GUARD | MARK_KEPT) == 0 && !matches!(obj.kind, ObjectKind::Array(_) | ObjectKind::String(_) | ObjectKind::MappedArguments(_)) {
                if let Some((slot, flags)) = self.heap.shape_lookup(obj.shape, key) {
                    if flags & (ACCESSOR | WRITABLE) == WRITABLE {
                        self.heap.obj_mut(o).slots[slot as usize] = value;
                        return Ok(());
                    }
                }
            }
            self.set(o, key, value, target)?
        } else {
            match self.proto_for_primitive(target) {
                Some(p) => {
                    // Primitive value: only a setter on the prototype chain has an effect.
                    if target.is_string() {
                        let s = target.as_str().unwrap();
                        let own = match key {
                            PropKey::Index(i) => (i as usize) < self.heap.str_len(s),
                            PropKey::Atom(n) => n == self.names.length,
                            _ => false,
                        };
                        if own {
                            if strict {
                                return self.type_err("Cannot assign to read only property of string");
                            }
                            return Ok(());
                        }
                    }
                    self.set(p, key, value, target)?
                }
                None => {
                    let k = self.key_display(key);
                    let what = if target.is_null() { "null" } else { "undefined" };
                    return self.type_err(&format!("Cannot set properties of {what} (setting '{k}')"));
                }
            }
        };
        if !ok && strict {
            let k = self.key_display(key);
            return self.type_err(&format!("Cannot assign to read only property '{k}'"));
        }
        Ok(())
    }

    pub fn delete(&mut self, o: ObjId, key: PropKey) -> JsResult<bool> {
        if self.is_proxy(o) { return proxy::delete(self, o, key); }
        if self.is_typed_array(o) { if let Some(r) = typedarray::delete(self, o, key)? { return Ok(r); } }
        if self.is_host(o) { if let Some(r) = self.host_delete(o, key)? { return Ok(r); } }
        self.namespace_key(o, key)?;
        let Some(cur) = self.get_own_prop(o, key) else { return Ok(true) };
        if cur.flags() & CONFIGURABLE == 0 {
            return Ok(false);
        }
        if self.is_dense(o, key) {
            let PropKey::Index(i) = key else { unreachable!() };
            if let ObjectKind::Array(a) = &mut self.heap.obj_mut(o).kind {
                a.elems[i as usize] = Value::EMPTY;
            }
        } else {
            self.heap.remove_prop(o, key);
            self.unmap_arg(o, key);
        }
        Ok(true)
    }

    pub fn delete_v(&mut self, v: Value, key: PropKey, strict: bool) -> JsResult<bool> {
        let o = self.to_object(v)?;
        let ok = self.delete(o, key)?;
        if !ok && strict {
            let k = self.key_display(key);
            return self.type_err(&format!("Cannot delete property '{k}'"));
        }
        Ok(ok)
    }

    pub fn has_own(&mut self, o: ObjId, key: PropKey) -> bool {
        self.get_own_prop(o, key).is_some()
    }

    pub fn has_property(&mut self, o: ObjId, key: PropKey) -> JsResult<bool> {
        let mut cur = o;
        loop {
            if self.is_proxy(cur) { return proxy::has(self, cur, key); }
            if self.is_typed_array(cur) { if let Some(r) = typedarray::has(self, cur, key)? { return Ok(r); } }
            self.namespace_key(cur, key)?;
            if !(cur != o && self.hidden_element(cur, key)) && self.has_own(cur, key) {
                return Ok(true);
            }
            match self.heap.proto_of(cur).as_obj() {
                Some(p) => cur = p,
                None => return Ok(false),
            }
        }
    }

    /// Own keys: the indices from smallest to largest, then the strings (in insertion order), then the symbols.
    pub fn own_keys(&mut self, o: ObjId) -> Vec<PropKey> {
        if self.is_typed_array(o) { return typedarray::own_keys(self, o); }
        if self.is_host(o) {
            let mut out = self.host_own_keys(o);
            out.extend(self.ordinary_own_keys(o));
            return out;
        }
        self.ordinary_own_keys(o)
    }

    fn ordinary_own_keys(&mut self, o: ObjId) -> Vec<PropKey> {
        let obj = self.heap.obj(o);
        let mut idx: Vec<u32> = Vec::new();
        let mut strs: Vec<PropKey> = Vec::new();
        let mut syms: Vec<PropKey> = Vec::new();
        if let ObjectKind::Namespace { exports, .. } = &obj.kind {
            let mut out: Vec<PropKey> = exports.iter().map(|(k, _)| *k).collect();
            out.extend(self.heap.shape_keys(obj.shape).into_iter().map(|(k, _)| k));
            return out;
        }
        match &obj.kind {
            ObjectKind::Array(a) => {
                idx.extend(a.elems.iter().enumerate().filter(|(_, v)| !v.is_empty()).map(|(i, _)| i as u32));
                strs.push(PropKey::Atom(self.names.length));
            }
            ObjectKind::String(s) => {
                idx.extend(0..self.heap.str_data(*s).len() as u32);
                strs.push(PropKey::Atom(self.names.length));
            }
            _ => {}
        }
        let dense = idx.len();
        for (k, _) in self.heap.shape_keys(self.heap.obj(self.heap.view(o)).shape) {
            match k {
                PropKey::Index(i) => idx.push(i),
                PropKey::Atom(_) => strs.push(k),
                PropKey::Symbol(_) => syms.push(k),
            }
        }
        if idx.len() > dense {
            idx.sort_unstable();
        }
        let mut out: Vec<PropKey> = idx.into_iter().map(PropKey::Index).collect();
        out.extend(strs);
        out.extend(syms);
        out
    }

    // ---- Type conversions ----

    pub fn to_boolean(&self, v: Value) -> bool {
        if let Some(b) = v.as_bool() {
            return b;
        }
        if let Some(i) = v.as_int() {
            return i != 0;
        }
        if let Some(n) = v.as_num() {
            return !(n == 0.0 || n.is_nan());
        }
        if let Some(s) = v.as_str() {
            return self.heap.str_len(s) != 0;
        }
        if let Some(b) = v.as_big() {
            return !self.heap.bigint(b).is_zero();
        }
        if self.heap.has_html_dda && self.is_html_dda(v) {
            return false;
        }
        !v.is_nullish() && !v.is_empty()
    }

    /// Does the value have the `[[IsHTMLDDA]]` slot?
    pub fn is_html_dda(&self, v: Value) -> bool {
        self.heap.has_html_dda && v.as_obj().is_some_and(|o| matches!(self.heap.obj(o).kind, ObjectKind::HtmlDda))
    }

    pub fn to_primitive(&mut self, v: Value, hint: &str) -> JsResult<Value> {
        let Some(o) = v.as_obj() else { return Ok(v) };
        let exotic = self.get(o, PropKey::Symbol(self.realm.sym_to_primitive), v)?;
        if !exotic.is_nullish() {
            if !self.is_callable(exotic) {
                return self.type_err("Symbol.toPrimitive is not a function");
            }
            let h = self.heap.str_from(hint);
            let r = self.call(exotic, v, &[h])?;
            if r.is_object() {
                return self.type_err("Cannot convert object to primitive value");
            }
            return Ok(r);
        }
        let order = if hint == "string" { [self.names.to_string, self.names.value_of] } else { [self.names.value_of, self.names.to_string] };
        for name in order {
            let m = self.get(o, PropKey::Atom(name), v)?;
            if self.is_callable(m) {
                let r = self.call(m, v, &[])?;
                if !r.is_object() {
                    return Ok(r);
                }
            }
        }
        self.type_err("Cannot convert object to primitive value")
    }

    pub fn to_number(&mut self, v: Value) -> JsResult<f64> {
        if let Some(n) = v.as_num() {
            return Ok(n);
        }
        if let Some(b) = v.as_bool() {
            return Ok(if b { 1.0 } else { 0.0 });
        }
        if v.is_undefined() {
            return Ok(f64::NAN);
        }
        if v.is_null() {
            return Ok(0.0);
        }
        if let Some(s) = v.as_str() {
            return Ok(numconv::string_to_number(self.heap.str_data(s)));
        }
        if v.is_symbol() {
            return self.type_err("Cannot convert a Symbol value to a number");
        }
        if v.is_bigint() {
            return self.type_err("Cannot convert a BigInt value to a number");
        }
        let p = self.to_primitive(v, "number")?;
        self.to_number(p)
    }

    pub fn to_int32(&mut self, v: Value) -> JsResult<i32> {
        if let Some(i) = v.as_int() {
            return Ok(i);
        }
        Ok(numconv::to_int32(self.to_number(v)?))
    }
    pub fn to_uint32(&mut self, v: Value) -> JsResult<u32> {
        if let Some(i) = v.as_int() {
            return Ok(i as u32);
        }
        Ok(numconv::to_uint32(self.to_number(v)?))
    }
    /// ToIntegerOrInfinity.
    pub fn to_integer(&mut self, v: Value) -> JsResult<f64> {
        let n = self.to_number(v)?;
        Ok(if n.is_nan() { 0.0 } else { n.trunc() + 0.0 })
    }
    pub fn to_length(&mut self, v: Value) -> JsResult<f64> {
        let n = self.to_integer(v)?;
        Ok(n.clamp(0.0, 9007199254740991.0))
    }

    /// ToString. The result is a string value.
    pub fn to_str(&mut self, v: Value) -> JsResult<Value> {
        if v.is_string() {
            return Ok(v);
        }
        if let Some(i) = v.as_int() {
            // Write the digits from the end of a buffer on the stack.
            let mut buf = [0u16; 11];
            let mut at = buf.len();
            let mut n = i.unsigned_abs();
            loop {
                at -= 1;
                buf[at] = b'0' as u16 + (n % 10) as u16;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            if i < 0 {
                at -= 1;
                buf[at] = b'-' as u16;
            }
            return Ok(self.heap.str_from_u16(&buf[at..]));
        }
        if let Some(n) = v.as_num() {
            return Ok(self.heap.str_from(&numconv::number_to_string(n)));
        }
        if let Some(b) = v.as_bool() {
            return Ok(self.heap.str_from(if b { "true" } else { "false" }));
        }
        if v.is_undefined() {
            return Ok(self.heap.str_from("undefined"));
        }
        if v.is_null() {
            return Ok(self.heap.str_from("null"));
        }
        if v.is_symbol() {
            return self.type_err("Cannot convert a Symbol value to a string");
        }
        if let Some(b) = v.as_big() {
            let s = self.heap.bigint(b).to_string_radix(10);
            return Ok(self.heap.str_from(&s));
        }
        let p = self.to_primitive(v, "string")?;
        self.to_str(p)
    }

    /// ToString. Return the UTF-16 content.
    pub fn to_u16(&mut self, v: Value) -> JsResult<Rc<[u16]>> {
        let s = self.to_str(v)?;
        Ok(self.heap.str_data(s.as_str().unwrap()).clone())
    }
    pub fn to_rust_string(&mut self, v: Value) -> JsResult<String> {
        Ok(String::from_utf16_lossy(&self.to_u16(v)?))
    }

    pub fn to_key(&mut self, v: Value) -> JsResult<PropKey> {
        if let Some(i) = v.as_int() {
            if i >= 0 {
                return Ok(PropKey::Index(i as u32));
            }
        }
        if let Some(s) = v.as_str() {
            return Ok(self.heap.key_from_strid(s));
        }
        if let Some(s) = v.as_sym() {
            return Ok(PropKey::Symbol(s));
        }
        let p = self.to_primitive(v, "string")?;
        if let Some(s) = p.as_sym() {
            return Ok(PropKey::Symbol(s));
        }
        let s = self.to_str(p)?;
        Ok(self.heap.key_from_strid(s.as_str().unwrap()))
    }

    pub fn to_object(&mut self, v: Value) -> JsResult<ObjId> {
        if let Some(o) = v.as_obj() {
            return Ok(o);
        }
        let (proto, kind) = if let Some(s) = v.as_str() {
            (self.realm.string_proto, ObjectKind::String(s))
        } else if let Some(n) = v.as_num() {
            (self.realm.number_proto, ObjectKind::Number(n))
        } else if let Some(b) = v.as_bool() {
            (self.realm.boolean_proto, ObjectKind::Boolean(b))
        } else if let Some(s) = v.as_sym() {
            (self.realm.symbol_proto, ObjectKind::Symbol(s))
        } else if let Some(b) = v.as_big() {
            (self.realm.intrinsics["BigIntPrototype"], ObjectKind::BigInt(b))
        } else {
            return self.type_err("Cannot convert undefined or null to object");
        };
        Ok(self.heap.alloc_object(Value::obj(proto), kind))
    }

    pub fn typeof_value(&mut self, v: Value) -> Value {
        let s = if v.is_undefined() || v.is_empty() || self.is_html_dda(v) {
            "undefined"
        } else if v.is_null() {
            "object"
        } else if v.is_bool() {
            "boolean"
        } else if v.is_number() {
            "number"
        } else if v.is_string() {
            "string"
        } else if v.is_symbol() {
            "symbol"
        } else if v.is_bigint() {
            "bigint"
        } else if self.is_html_dda(v) {
            "undefined"
        } else if self.is_callable(v) {
            "function"
        } else {
            "object"
        };
        let a = self.heap.atom(s);
        self.heap.atom_value(a)
    }

    // ---- Equality ----

    fn str_eq(&self, a: StrId, b: StrId) -> bool {
        a == b || self.heap.str_data(a) == self.heap.str_data(b)
    }

    pub fn strict_equals(&self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return x == y;
        }
        if let (Some(x), Some(y)) = (a.as_str(), b.as_str()) {
            return self.str_eq(x, y);
        }
        a == b || self.bigint_same(a, b)
    }

    pub fn same_value(&self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_str(), b.as_str()) {
            return self.str_eq(x, y);
        }
        // One number has only one bit pattern. NaN also has only one. The bit patterns of +0 and -0 are different.
        a == b || self.bigint_same(a, b)
    }

    pub fn same_value_zero(&self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return x == y || (x.is_nan() && y.is_nan());
        }
        self.same_value(a, b)
    }

    pub fn loose_equals(&mut self, a: Value, b: Value) -> JsResult<bool> {
        if (a.is_number() && b.is_number()) || (a.is_string() && b.is_string()) || (a.is_object() && b.is_object()) {
            return Ok(self.strict_equals(a, b));
        }
        if a.is_nullish() && b.is_nullish() {
            return Ok(true);
        }
        if a.is_nullish() || b.is_nullish() {
            return Ok(self.is_html_dda(a) || self.is_html_dda(b));
        }
        if a.is_bigint() || b.is_bigint() {
            return self.bigint_loose_equals(a, b);
        }
        if a.is_number() && b.is_string() {
            let n = self.to_number(b)?;
            return Ok(a.as_num().unwrap() == n);
        }
        if a.is_string() && b.is_number() {
            let n = self.to_number(a)?;
            return Ok(n == b.as_num().unwrap());
        }
        if a.is_bool() {
            let n = Value::num(self.to_number(a)?);
            return self.loose_equals(n, b);
        }
        if b.is_bool() {
            let n = Value::num(self.to_number(b)?);
            return self.loose_equals(a, n);
        }
        if a.is_object() && !b.is_object() {
            let p = self.to_primitive(a, "default")?;
            return self.loose_equals(p, b);
        }
        if b.is_object() && !a.is_object() {
            let p = self.to_primitive(b, "default")?;
            return self.loose_equals(a, p);
        }
        Ok(self.strict_equals(a, b))
    }

    // ---- Operators ----

    pub fn concat(&mut self, a: Value, b: Value) -> JsResult<Value> {
        let (sa, sb) = (a.as_str().unwrap(), b.as_str().unwrap());
        let (x, y) = (self.heap.str_len(sa), self.heap.str_len(sb));
        if x == 0 {
            return Ok(b);
        }
        if y == 0 {
            return Ok(a);
        }
        if x + y >= 4096 && x + y <= self.heap.max_str_len {
            self.make_room((x + y) * 2, &[a, b]);
        }
        self.check_str_len(x + y)?;
        Ok(Value::str(self.heap.concat_str(sa, sb)))
    }

    /// The abstract less-than comparison. `None` means "undefined" (a NaN is present).
    fn less_than(&mut self, a: Value, b: Value, left_first: bool) -> JsResult<Option<bool>> {
        let (pa, pb) = if left_first {
            let pa = self.to_primitive(a, "number")?;
            (pa, self.to_primitive(b, "number")?)
        } else {
            let pb = self.to_primitive(b, "number")?;
            (self.to_primitive(a, "number")?, pb)
        };
        if let (Some(x), Some(y)) = (pa.as_str(), pb.as_str()) {
            return Ok(Some(self.heap.str_data(x)[..] < self.heap.str_data(y)[..]));
        }
        if pa.is_bigint() || pb.is_bigint() {
            return self.bigint_less_than(pa, pb);
        }
        let x = self.to_number(pa)?;
        let y = self.to_number(pb)?;
        if x.is_nan() || y.is_nan() {
            return Ok(None);
        }
        Ok(Some(x < y))
    }

    pub fn instance_of(&mut self, v: Value, target: Value) -> JsResult<bool> {
        let Some(t) = target.as_obj() else { return self.type_err("Right-hand side of 'instanceof' is not an object") };
        let method = self.get(t, PropKey::Symbol(self.realm.sym_has_instance), target)?;
        if !method.is_nullish() {
            if !self.is_callable(method) {
                return self.type_err("Symbol.hasInstance is not a function");
            }
            let r = self.call(method, target, &[v])?;
            return Ok(self.to_boolean(r));
        }
        if !self.is_callable(target) {
            return self.type_err("Right-hand side of 'instanceof' is not callable");
        }
        self.ordinary_has_instance(target, v)
    }

    pub fn ordinary_has_instance(&mut self, c: Value, v: Value) -> JsResult<bool> {
        if !self.is_callable(c) {
            return Ok(false);
        }
        let co = c.as_obj().unwrap();
        if let ObjectKind::Bound { target, .. } = &self.heap.obj(co).kind {
            let t = *target;
            return self.instance_of(v, t);
        }
        let Some(mut o) = v.as_obj() else { return Ok(false) };
        let p = self.get(co, PropKey::Atom(self.names.prototype), c)?;
        let Some(p) = p.as_obj() else { return self.type_err("Function has non-object prototype in instanceof check") };
        loop {
            self.tick(1)?;
            match self.get_prototype_of(o)?.as_obj() {
                None => return Ok(false),
                Some(x) if x == p => return Ok(true),
                Some(x) => o = x,
            }
        }
    }

    pub fn binary(&mut self, op: BinaryOp, a: Value, b: Value) -> JsResult<Value> {
        use BinaryOp::*;
        Ok(match op {
            Add => {
                if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
                    return Ok(Value::num(x + y));
                }
                let pa = self.to_primitive(a, "default")?;
                let pb = self.to_primitive(b, "default")?;
                if pa.is_string() || pb.is_string() {
                    let sa = self.to_str(pa)?;
                    let sb = self.to_str(pb)?;
                    return self.concat(sa, sb);
                }
                if pa.is_bigint() || pb.is_bigint() {
                    let (na, nb) = (self.to_numeric(pa)?, self.to_numeric(pb)?);
                    return self.bigint_binary(op, na, nb);
                }
                let x = self.to_number(pa)?;
                let y = self.to_number(pb)?;
                Value::num(x + y)
            }
            Sub | Mul | Div | Mod | Exp => {
                let (x, y) = match (a.as_num(), b.as_num()) {
                    (Some(x), Some(y)) => (x, y),
                    _ => {
                        let (na, nb) = (self.to_numeric(a)?, self.to_numeric(b)?);
                        match (na.as_num(), nb.as_num()) {
                            (Some(x), Some(y)) => (x, y),
                            _ => return self.bigint_binary(op, na, nb),
                        }
                    }
                };
                Value::num(match op {
                    Sub => x - y,
                    Mul => x * y,
                    Div => x / y,
                    Mod => js_rem(x, y),
                    _ => js_pow(x, y),
                })
            }
            Shl | Shr | UShr | BitAnd | BitOr | BitXor => {
                let (x, y) = match (a.as_int(), b.as_int()) {
                    (Some(x), Some(y)) => (x, y),
                    _ => {
                        let (na, nb) = (self.to_numeric(a)?, self.to_numeric(b)?);
                        match (na.as_num(), nb.as_num()) {
                            (Some(x), Some(y)) => (numconv::to_int32(x), numconv::to_int32(y)),
                            _ => return self.bigint_binary(op, na, nb),
                        }
                    }
                };
                match op {
                    Shl => Value::int(x.wrapping_shl(y as u32 & 31)),
                    Shr => Value::int(x >> (y as u32 & 31)),
                    UShr => Value::num(((x as u32) >> (y as u32 & 31)) as f64),
                    BitAnd => Value::int(x & y),
                    BitOr => Value::int(x | y),
                    _ => Value::int(x ^ y),
                }
            }
            Eq => Value::bool(self.loose_equals(a, b)?),
            Ne => Value::bool(!self.loose_equals(a, b)?),
            StrictEq => Value::bool(self.strict_equals(a, b)),
            StrictNe => Value::bool(!self.strict_equals(a, b)),
            Lt => Value::bool(self.less_than(a, b, true)? == Some(true)),
            Gt => Value::bool(self.less_than(b, a, false)? == Some(true)),
            Le => Value::bool(self.less_than(b, a, false)? == Some(false)),
            Ge => Value::bool(self.less_than(a, b, true)? == Some(false)),
            In => {
                let Some(o) = b.as_obj() else { return self.type_err("Cannot use 'in' operator to search for a key in a non-object") };
                let k = self.to_key(a)?;
                Value::bool(self.has_property(o, k)?)
            }
            Instanceof => Value::bool(self.instance_of(a, b)?),
        })
    }
}

/// A binary operator on two numbers. `None` if a side is not a number or the operator is not for numbers.
/// The function needs no heap, thus the fast loop of the interpreter can call it.
#[inline(always)]
pub(crate) fn num_binary(op: BinaryOp, a: Value, b: Value) -> Option<Value> {
    use BinaryOp::*;
    if let (Some(i), Some(j)) = (a.as_int(), b.as_int()) {
        return Some(match op {
            Add => match i.checked_add(j) {
                Some(r) => Value::int(r),
                None => Value::num(i as f64 + j as f64),
            },
            Sub => match i.checked_sub(j) {
                Some(r) => Value::int(r),
                None => Value::num(i as f64 - j as f64),
            },
            Mul => match i.checked_mul(j) {
                Some(r) if r != 0 || (i >= 0 && j >= 0) => Value::int(r),
                _ => Value::num(i as f64 * j as f64),
            },
            Div => Value::num(i as f64 / j as f64),
            Mod if i >= 0 && j > 0 => Value::int(i % j),
            Mod => Value::num(js_rem(i as f64, j as f64)),
            Exp => Value::num(js_pow(i as f64, j as f64)),
            Shl => Value::int(i.wrapping_shl(j as u32 & 31)),
            Shr => Value::int(i >> (j as u32 & 31)),
            UShr => Value::num(((i as u32) >> (j as u32 & 31)) as f64),
            BitAnd => Value::int(i & j),
            BitOr => Value::int(i | j),
            BitXor => Value::int(i ^ j),
            Eq | StrictEq => Value::bool(i == j),
            Ne | StrictNe => Value::bool(i != j),
            Lt => Value::bool(i < j),
            Le => Value::bool(i <= j),
            Gt => Value::bool(i > j),
            Ge => Value::bool(i >= j),
            In | Instanceof => return None,
        });
    }
    let (x, y) = (a.as_num()?, b.as_num()?);
    Some(match op {
        Add => Value::num(x + y),
        Sub => Value::num(x - y),
        Mul => Value::num(x * y),
        Div => Value::num(x / y),
        Mod => Value::num(js_rem(x, y)),
        Exp => Value::num(js_pow(x, y)),
        Shl => Value::int(numconv::to_int32(x).wrapping_shl(numconv::to_int32(y) as u32 & 31)),
        Shr => Value::int(numconv::to_int32(x) >> (numconv::to_int32(y) as u32 & 31)),
        UShr => Value::num(((numconv::to_int32(x) as u32) >> (numconv::to_int32(y) as u32 & 31)) as f64),
        BitAnd => Value::int(numconv::to_int32(x) & numconv::to_int32(y)),
        BitOr => Value::int(numconv::to_int32(x) | numconv::to_int32(y)),
        BitXor => Value::int(numconv::to_int32(x) ^ numconv::to_int32(y)),
        Eq | StrictEq => Value::bool(x == y),
        Ne | StrictNe => Value::bool(x != y),
        Lt => Value::bool(x < y),
        Le => Value::bool(x <= y),
        Gt => Value::bool(x > y),
        Ge => Value::bool(x >= y),
        In | Instanceof => return None,
    })
}

/// A binary operator that needs no heap: two numbers, or `===` and `!==` of two values that are the same value
/// or that have different types. `None` for all other operands.
#[inline(always)]
pub(crate) fn simple_binary(op: BinaryOp, a: Value, b: Value) -> Option<Value> {
    if let Some(v) = num_binary(op, a, b) {
        return Some(v);
    }
    if !matches!(op, BinaryOp::StrictEq | BinaryOp::StrictNe) || a.is_number() || b.is_number() {
        return None;
    }
    // Two strings and two BigInts with different ids can have the same content.
    if a != b && ((a.is_string() && b.is_string()) || (a.as_big().is_some() && b.as_big().is_some())) {
        return None;
    }
    Some(Value::bool((a == b) == (op == BinaryOp::StrictEq)))
}

pub fn js_rem(x: f64, y: f64) -> f64 {
    if y.is_infinite() && x.is_finite() {
        return x;
    }
    let r = x % y;
    if r == 0.0 && x.is_sign_negative() {
        return -0.0;
    }
    r
}

pub fn js_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() {
        return f64::NAN;
    }
    if y == 0.0 {
        return 1.0;
    }
    if (x == 1.0 || x == -1.0) && y.is_infinite() {
        return f64::NAN;
    }
    x.powf(y)
}
