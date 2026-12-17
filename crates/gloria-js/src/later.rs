//! Functions that the engine makes at the first read (docs/js-engine-design.md, section 3, "Later functions").
//!
//! A realm has thousands of built-in functions and of functions of the bindings, and a page reads few of them. The
//! slot of such a property holds a later value: a source and an index. The first read makes the function and writes
//! it into the slot. No code can see the difference: each read of a slot goes through `Vm::own_slots`, or through a
//! cache entry that the engine made after such a read.
//!
//! Only the slots of an object with a dictionary shape hold later values. Such a shape belongs to one object, so a
//! cache entry for a shape that objects share never finds one.

use std::rc::Rc;

use crate::bytecode::{FunctionProto, Reg};
use crate::dict::UniqueList;
use crate::heap::{Heap, NativeFn, ObjectKind, PropKey, ACCESSOR, CONFIGURABLE, ENUMERABLE, MARK_GUARD, MARK_KEPT, WRITABLE};
use crate::interp::Vm;
use crate::value::{CellId, ObjId, Value, LATER_MAX};

/// The source of the native functions without captured values: `Heap::later_natives`.
const NATIVE: u32 = u32::MAX;

/// The value of `LaterNative::length` for a function that gives the object of the property (`Vm::later_object`).
const OBJECT: u32 = u32::MAX;

/// What a function is for its property. It decides the name of the function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    Method,
    Getter,
    Setter,
}

impl Role {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Role::Method => "",
            Role::Getter => "get ",
            Role::Setter => "set ",
        }
    }
}

/// A native function that all realms make in the same way. The property that holds it gives its name.
#[derive(Clone, Copy)]
pub(crate) struct LaterNative {
    func: NativeFn,
    length: u32,
}

impl PartialEq for LaterNative {
    fn eq(&self, o: &LaterNative) -> bool {
        self.func as usize == o.func as usize && self.length == o.length
    }
}

pub(crate) type LaterNatives = UniqueList<LaterNative>;

/// The data of the object that is the source of later functions.
pub enum LaterSource {
    /// The methods of the classes and of the object literals that a call of a function makes. The index is the
    /// place of the code in the function.
    Code {
        proto: Rc<FunctionProto>,
        upvalues: Rc<[CellId]>,
        /// The boxes of the variables of the call that the methods use, in the order of the registers.
        locals: Vec<(Reg, CellId)>,
    },
    /// Accessors with one native getter and one native setter. The data of a function (`Vm::callee_data`) is
    /// `data`, the key of the property, and the place of the property in the list. The index is two times the
    /// place, plus 1 for the setter.
    Keyed { get: NativeFn, set: NativeFn, data: Value },
}

impl LaterSource {
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<LaterSource>()
            + match self {
                LaterSource::Code { locals, .. } => locals.capacity() * std::mem::size_of::<(Reg, CellId)>(),
                LaterSource::Keyed { .. } => 0,
            }
    }

    pub(crate) fn trace(&self, work: &mut Vec<Value>) {
        match self {
            LaterSource::Code { upvalues, locals, .. } => work.extend(upvalues.iter().chain(locals.iter().map(|(_, c)| c)).map(|c| Value::cell(*c))),
            LaterSource::Keyed { data, .. } => work.push(*data),
        }
    }
}

/// The later functions of `Instr::LaterClosure` that the running code can make: the sources of the last calls.
/// `None` after `Vm::guard_realm`.
#[derive(Default)]
pub(crate) struct LaterCalls(Vec<ObjId>);

/// A file of bindings has few functions that make classes, one in another.
const CALLS: usize = 4;

impl LaterCalls {
    pub(crate) fn trace(&self, roots: &mut Vec<Value>) {
        roots.extend(self.0.iter().map(|o| Value::obj(*o)));
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

impl Heap {
    /// Add a property whose value can be a later value, or change it. The object is an ordinary object or a
    /// function object. For an accessor, `None` keeps the function that the property has.
    fn put_later(&mut self, o: ObjId, key: PropKey, flags: u8, value: Option<Value>, value2: Option<Value>) {
        self.make_dict(o);
        match self.lookup(o, key) {
            None => self.add_prop(o, key, flags, value.unwrap_or(Value::UNDEFINED), value2.unwrap_or(Value::UNDEFINED)),
            Some((slot, old)) => {
                let both = old & flags & ACCESSOR != 0;
                let kept = |i: u32| if both { self.obj(o).slots[(slot + i) as usize] } else { Value::UNDEFINED };
                let (value, value2) = (value.unwrap_or_else(|| kept(0)), value2.unwrap_or_else(|| kept(1)));
                self.change_prop(o, key, flags, value, value2);
            }
        }
    }
}

impl Vm {
    /// The later value of a native function.
    fn later_native(&mut self, func: NativeFn, length: u32) -> Value {
        let before = self.heap.later_natives.bytes();
        let i = self.heap.later_natives.place(LaterNative { func, length }, |n| n.func as usize + n.length as usize);
        assert!(i < LATER_MAX, "too many native functions");
        let grown = self.heap.later_natives.bytes() - before;
        if grown != 0 {
            self.heap.charge_fixed(grown);
        }
        Value::later(NATIVE, i)
    }

    /// Define a method with a native function. The engine makes the function at the first read.
    pub fn method_key(&mut self, obj: ObjId, key: PropKey, length: u32, func: NativeFn, flags: u8) {
        let f = self.later_native(func, length);
        self.heap.put_later(obj, key, flags, Some(f), None);
    }

    /// Define a data property whose value is an object that `make` gives at the first read, in the realm of `obj`.
    /// `make` gives each object that it makes the mark of a guarded object, if the realm is guarded.
    pub(crate) fn later_object(&mut self, obj: ObjId, key: PropKey, make: NativeFn, flags: u8) {
        let v = self.later_native(make, OBJECT);
        self.heap.put_later(obj, key, flags, Some(v), None);
    }

    /// Define an accessor with native functions. The engine makes the functions at the first read.
    pub fn accessor_key(&mut self, obj: ObjId, key: PropKey, get: NativeFn, set: Option<NativeFn>, flags: u8) {
        let g = self.later_native(get, 0);
        let s = set.map_or(Value::UNDEFINED, |f| self.later_native(f, 1));
        self.heap.put_later(obj, key, flags | ACCESSOR, Some(g), Some(s));
    }

    /// Define accessors with the same functions. The data of a function (`Vm::callee_data`) is `data`, the name of
    /// the property, and its place in `names`. A property with `false` is read-only.
    pub fn keyed_accessors(&mut self, obj: ObjId, names: &[(PropKey, bool)], get: NativeFn, set: NativeFn, data: Value) {
        let source = LaterSource::Keyed { get, set, data };
        let source = self.heap.alloc_object(Value::NULL, ObjectKind::Later(Box::new(source)));
        for (i, (key, writable)) in names.iter().enumerate() {
            let s = if *writable { Value::later(source.0, i * 2 + 1) } else { Value::UNDEFINED };
            self.heap.put_later(obj, *key, ENUMERABLE | CONFIGURABLE | ACCESSOR, Some(Value::later(source.0, i * 2)), Some(s));
        }
    }

    /// `Instr::LaterClosure`: the later value of the function `index` of `proto`, which the running call makes.
    /// `local` gives the box in a register of the call.
    pub(crate) fn later_closure(&mut self, proto: &Rc<FunctionProto>, upvalues: &Rc<[CellId]>, index: usize, base: usize) -> Option<Value> {
        if !self.realm.later_members || index >= LATER_MAX {
            return None;
        }
        let wanted = proto.protos[index].clone();
        let locals = wanted.upvals.iter().filter(|d| d.from_local).map(|d| (d.index, self.stack[base + d.index as usize].as_cell().expect("variable needed by the closure is not in a box")));
        let fits = |heap: &Heap, o: ObjId| match &heap.obj(o).kind {
            ObjectKind::Later(l) => match &**l {
                // Two calls of one function have other boxes in the same registers.
                LaterSource::Code { proto: p, upvalues: u, locals: have } => {
                    Rc::ptr_eq(p, proto) && Rc::ptr_eq(u, upvalues) && locals.clone().all(|(reg, cell)| have.binary_search_by_key(&reg, |l| l.0).map_or(true, |i| have[i].1 == cell))
                }
                _ => false,
            },
            _ => false,
        };
        let place = self.later_calls.0.iter().rposition(|o| fits(&self.heap, *o));
        let new: Vec<(Reg, CellId)> = locals.collect();
        let source = match place {
            Some(i) => self.later_calls.0[i],
            None => {
                let source = LaterSource::Code { proto: proto.clone(), upvalues: upvalues.clone(), locals: Vec::new() };
                let o = self.heap.alloc_object(Value::NULL, ObjectKind::Later(Box::new(source)));
                if self.later_calls.0.len() == CALLS {
                    self.later_calls.0.remove(0);
                }
                self.later_calls.0.push(o);
                o
            }
        };
        let mut grown = 0;
        if let ObjectKind::Later(l) = &mut self.heap.obj_mut(source).kind {
            if let LaterSource::Code { locals, .. } = &mut **l {
                let before = locals.capacity();
                for (reg, cell) in new {
                    if let Err(i) = locals.binary_search_by_key(&reg, |l| l.0) {
                        locals.insert(i, (reg, cell));
                    }
                }
                grown = (locals.capacity() - before) * std::mem::size_of::<(Reg, CellId)>();
            }
        }
        if grown != 0 {
            self.heap.charge(grown);
        }
        Some(Value::later(source.0, index))
    }

    /// Define the member `key` of a class or of an object literal with the later value `f`.
    #[cold]
    #[inline(never)]
    pub(crate) fn define_later(&mut self, o: ObjId, key: PropKey, f: Value, role: Role, flags: u8) {
        match role {
            Role::Method => self.heap.put_later(o, key, flags, Some(f), None),
            Role::Getter => self.heap.put_later(o, key, flags | ACCESSOR, Some(f), None),
            Role::Setter => self.heap.put_later(o, key, flags | ACCESSOR, None, Some(f)),
        }
    }

    /// Give the accessors `names` of `obj` this setter. The data of its function is as for `keyed_accessors`.
    pub fn keyed_setters(&mut self, obj: ObjId, names: &[PropKey], set: NativeFn, data: Value) {
        let source = LaterSource::Keyed { get: set, set, data };
        let source = self.heap.alloc_object(Value::NULL, ObjectKind::Later(Box::new(source)));
        for (i, key) in names.iter().enumerate() {
            self.heap.put_later(obj, *key, ENUMERABLE | CONFIGURABLE | ACCESSOR, None, Some(Value::later(source.0, i * 2 + 1)));
        }
    }

    /// Copy the properties of `from`, an object that only the bindings have, to `to`. The functions that are not
    /// made stay later values, so each of the two objects makes its own: use `from` for nothing else. The
    /// properties with a name are enumerable, and the others are not (Web IDL).
    pub fn move_members(&mut self, to: ObjId, from: ObjId) {
        for (key, flags) in self.heap.shape_keys(self.heap.obj(from).shape) {
            let flags = if matches!(key, PropKey::Symbol(_)) { flags & !ENUMERABLE } else { flags | ENUMERABLE };
            self.move_member(to, from, key, flags);
        }
    }

    /// The same for one property, with new attributes. Return false if `from` does not have it.
    pub fn move_member(&mut self, to: ObjId, from: ObjId, key: PropKey, flags: u8) -> bool {
        let Some((slot, old)) = self.heap.lookup(from, key) else { return false };
        let at = |i: u32| self.heap.obj(from).slots[(slot + i) as usize];
        let second = (old & ACCESSOR != 0).then(|| at(1));
        let flags = if second.is_some() { flags & !WRITABLE | ACCESSOR } else { flags & !ACCESSOR };
        self.heap.put_later(to, key, flags, Some(at(0)), second);
        true
    }

    /// The values in the slot of the property `key` that a lookup for `o` found in `holder`: `o` itself, or its
    /// kept copy. The engine makes the functions that are later values.
    #[inline(always)]
    pub(crate) fn own_slots(&mut self, o: ObjId, holder: ObjId, key: PropKey, slot: u32, flags: u8) -> (Value, Value) {
        let slots = &self.heap.obj(holder).slots;
        let first = slots[slot as usize];
        let second = if flags & ACCESSOR != 0 { slots[slot as usize + 1] } else { Value::UNDEFINED };
        if first.is_later() || second.is_later() {
            let role = if flags & ACCESSOR != 0 { Role::Getter } else { Role::Method };
            return (self.made(o, key, first, role), self.made(o, key, second, Role::Setter));
        }
        (first, second)
    }

    /// The function for the value of a slot of `o`. The slots of the object and of its kept copy get the function.
    #[cold]
    #[inline(never)]
    fn made(&mut self, o: ObjId, key: PropKey, later: Value, role: Role) -> Value {
        let Some((source, index)) = later.as_later() else { return later };
        let realm = self.heap.obj(o).realm;
        if source == NATIVE {
            let LaterNative { func, length } = *self.heap.later_natives.get(index);
            if length == OBJECT {
                return self.made_object(o, key, later, func);
            }
        }
        // The function belongs to the realm of the object. The host must not see a change of the current realm.
        let from = self.heap.realm_id;
        self.heap.realm_id = realm;
        self.heap.enter_realm_account(realm);
        let name = self.function_name(key, role.prefix());
        let f = Value::obj(self.make_later(o, key, name, source, index));
        self.heap.realm_id = from;
        self.heap.enter_realm_account(from);
        let kept = self.heap.kept_copy(o);
        for holder in [Some(o), kept].into_iter().flatten() {
            let Some((slot, flags)) = self.heap.lookup(holder, key) else { continue };
            let n = if flags & ACCESSOR != 0 { 2 } else { 1 };
            for v in &mut self.heap.obj_mut(holder).slots[slot as usize..slot as usize + n] {
                if *v == later {
                    *v = f;
                }
            }
        }
        if self.heap.obj(o).marks & (MARK_GUARD | MARK_KEPT) != 0 {
            let f = f.as_obj().expect("a function");
            self.heap.obj_mut(f).marks |= MARK_GUARD;
            // The iterators of a generator read their methods through its object `prototype`.
            if let Some((slot, _)) = self.heap.lookup(f, PropKey::Atom(self.names.prototype)) {
                let proto = self.heap.obj(f).slots[slot as usize].as_obj().expect("the prototype of a generator");
                self.heap.obj_mut(proto).marks |= MARK_GUARD;
            }
        }
        f
    }

    /// The object for the value of a slot of `o` (`Vm::later_object`).
    fn made_object(&mut self, o: ObjId, key: PropKey, later: Value, make: NativeFn) -> Value {
        // The host must not see a change of the current realm.
        let hooks = self.realm_hooks.take();
        let realm = self.heap.obj(o).realm;
        let v = self.in_realm(realm, |vm| make(vm, Value::UNDEFINED, &[]));
        self.realm_hooks = hooks;
        let v = v.unwrap_or(Value::UNDEFINED);
        let kept = self.heap.kept_copy(o);
        for holder in [Some(o), kept].into_iter().flatten() {
            let Some((slot, _)) = self.heap.lookup(holder, key) else { continue };
            let place = &mut self.heap.obj_mut(holder).slots[slot as usize];
            if *place == later {
                *place = v;
            }
        }
        v
    }

    fn make_later(&mut self, o: ObjId, key: PropKey, name: Value, source: u32, index: usize) -> ObjId {
        let realm = self.heap.realm_id;
        if source == NATIVE {
            let LaterNative { func, length } = *self.heap.later_natives.get(index);
            return self.make_function(realm, ObjectKind::Native { func, ctor: false }, length, name);
        }
        let ObjectKind::Later(l) = &self.heap.obj(ObjId(source)).kind else { unreachable!("the source of a later function") };
        match &**l {
            LaterSource::Keyed { get, set, data } => {
                let is_set = index % 2 == 1;
                let (func, data) = (if is_set { *set } else { *get }, *data);
                let data = vec![data, self.heap.key_to_value(key), Value::int(index as i32 / 2)];
                self.make_function(realm, ObjectKind::NativeClosure { func, data }, is_set as u32, name)
            }
            LaterSource::Code { proto, upvalues, locals } => {
                let p = proto.protos[index].clone();
                let local = |reg: Reg| locals[locals.binary_search_by_key(&reg, |l| l.0).expect("a variable of the call")].1;
                let cells = p.upvals.iter().map(|d| if d.from_local { local(d.index) } else { upvalues[d.index as usize] }).collect();
                self.make_closure_in(realm, p, cells, Value::obj(o), name)
            }
        }
    }
}

/// The attributes of a member of a class of trusted code: the interfaces of the bindings are classes, and a member
/// of an interface is enumerable if its key is a string (Web IDL).
pub(crate) fn class_flags(flags: u8, key: PropKey, trusted: bool) -> u8 {
    if trusted && !matches!(key, PropKey::Symbol(_)) {
        flags | ENUMERABLE
    } else {
        flags
    }
}
