//! Inline caches for property access by name. See docs/js-engine-design.md, section 3.
//!
//! Each instruction that reads or writes a property by name has one cache cell. The cells of a function are in
//! `FunctionProto::caches`. The instruction holds the index of its cell. A cell has `IC_WAYS` entries, thus one
//! instruction can be fast for `IC_WAYS` shapes. The array does not move while the function lives, thus the
//! baseline JIT can put the address of a cell into the machine code.
//!
//! An entry records the shape of the object where the lookup starts. What makes an entry valid:
//!
//! - A shape that is not a dictionary shape never changes. It gives the keys, the slots, the attributes, and
//!   the prototype. An entry for an own property of such a shape is valid while the shape lives: it records
//!   `Heap::shape_era`. A full collection that frees a shape starts a new era, because a new shape can get the id.
//! - All other entries depend on more than that shape: a property on the prototype chain, a property of a
//!   dictionary shape, a property of the global object, a new property (no setter on the chain).
//!   Such an entry records `Heap::epoch`. It is valid only while the heap is in that epoch.
//!   The heap starts a new epoch when a change can make one of these entries wrong:
//!   a prototype gets a property, loses a property, or gets other attributes for a property;
//!   an object that is a prototype, or whose dictionary shape is in a cache, gets a different prototype;
//!   a property of a dictionary shape that is in a cache is removed or gets other attributes;
//!   a script declares a global `let`, `const`, or class; the GC runs (an entry holds the id of a prototype).
//! - The shape does not tell the kind of the object. A proxy, a typed array, and a module namespace object
//!   do not use the shape for all names. Thus a hit also checks the kind of the receiver, and the lookup that
//!   fills an entry stops at such an object on the chain.
//! - `length` (arrays, String objects), and `caller` and `arguments` (sloppy functions) are not in the shape.
//!   A cache never holds these names.
//!
//! The GC does not trace a cache. An entry holds a shape id and, with an epoch, an object id. The GC starts a new
//! epoch, thus it makes all entries with an object id invalid. A collection that frees a shape starts a new era,
//! thus it makes all other entries invalid. An epoch is less than `IC_ERA`, and an era after the first is not.

use std::cell::Cell;

use crate::heap::{Atom, Heap, ObjectKind, PropKey, ShapeId, ACCESSOR, DICT_MIN, IC_EPOCH_END, MARK_GUARD, MARK_KEPT, MARK_PROTO, WEC, WRITABLE};
use crate::interp::{JsResult, Vm};
use crate::value::{ObjId, Value};

/// The number of entries in one cache cell.
pub const IC_WAYS: usize = 4;
/// The cell index of an instruction that has no cache cell.
pub const NO_IC: u16 = u16::MAX;
const NONE: u32 = u32::MAX;
/// The longest prototype chain that a cache entry can cross.
const MAX_HOPS: usize = 32;

/// One entry of a cache cell. 16 bytes.
#[derive(Clone, Copy, Debug)]
pub struct IcEntry {
    /// The shape of the object where the lookup starts. `NONE` for an empty entry.
    shape: u32,
    /// The slot of the property in the object that has it.
    slot: u32,
    /// For a read: the id of the prototype that has the property, or `NONE` for an own property.
    /// For a write: the new shape of the object if the write adds the property, or `NONE`.
    aux: u32,
    /// The entry is valid only while `Heap::epoch` or `Heap::shape_era` has this value.
    epoch: u32,
}

impl IcEntry {
    pub const EMPTY: IcEntry = IcEntry { shape: NONE, slot: 0, aux: NONE, epoch: 0 };

    /// The entry has no shape.
    pub(crate) fn is_empty(&self) -> bool {
        self.shape == NONE
    }
}

/// Make the cache cells of a function with `sites` instructions that have a cell.
pub fn new_caches(sites: usize) -> Box<[Cell<IcEntry>]> {
    vec![Cell::new(IcEntry::EMPTY); sites * IC_WAYS].into_boxed_slice()
}

/// The object kinds that do not use the shape for all property names.
#[inline(always)]
fn is_exotic(kind: &ObjectKind) -> bool {
    match kind {
        ObjectKind::Proxy { .. } | ObjectKind::TypedArray(_) | ObjectKind::Namespace { .. } => true,
        // A host object with hooks calculates properties (`element.style.width`): a cache entry for its shape
        // would read or write an ordinary property and not call the hook.
        ObjectKind::Host(h) => h.hooks().is_some(),
        _ => false,
    }
}

/// A write to an object with these marks must not go through a cache: code that is not trusted changes a
/// guarded object for the first time, or trusted code changes an object that has a kept copy.
#[inline(always)]
fn guarded_write(marks: u8, trusted: bool) -> bool {
    marks & (MARK_GUARD | MARK_KEPT) != 0 && (marks & MARK_GUARD != 0 || trusted)
}

/// A write of a named property to an object with these marks does not go through a cache, for all code. The
/// test does not read the mode of the code, thus the hit in the fast loop of the interpreter stays small.
/// Code that is not trusted writes an object with a kept copy on the slow path too; such objects are few
/// (docs/js-engine-design.md, section 2c).
#[inline(always)]
fn guarded_or_kept(marks: u8) -> bool {
    marks & (MARK_GUARD | MARK_KEPT) != 0
}

/// Put an entry into the cell. The newest entry is first. The oldest entry drops out.
fn store(cell: &[Cell<IcEntry>], e: IcEntry) {
    let mut prev = e;
    for c in cell {
        let old = c.replace(prev);
        if old.shape == NONE || old.shape == e.shape {
            return;
        }
        prev = old;
    }
}

/// The hits. They need only the heap, thus the fast loop of the interpreter can call them while it holds the registers.
impl Heap {
    /// Read a property through the cache cell `ic`. The lookup starts at the object `id`.
    #[inline(always)]
    pub(crate) fn ic_get(&self, caches: &[Cell<IcEntry>], ic: u16, id: ObjId) -> Option<Value> {
        let base = ic as usize * IC_WAYS;
        let cell = caches.get(base..base + IC_WAYS)?;
        let ob = self.obj(id);
        for c in cell {
            let e = c.get();
            if e.shape == ob.shape.0 {
                if (e.epoch != self.shape_era && e.epoch != self.epoch) || is_exotic(&ob.kind) {
                    return None;
                }
                let holder = if e.aux == NONE { ob } else { self.obj(ObjId(e.aux)) };
                return Some(holder.slots[e.slot as usize]);
            }
        }
        None
    }

    /// Write a property through the cache cell `ic`. Return false if the cache has no valid entry.
    #[inline(always)]
    pub(crate) fn ic_set(&mut self, caches: &[Cell<IcEntry>], ic: u16, id: ObjId, v: Value) -> bool {
        let base = ic as usize * IC_WAYS;
        let Some(cell) = caches.get(base..base + IC_WAYS) else { return false };
        let (epoch, era) = (self.epoch, self.shape_era);
        let ob = self.obj_mut(id);
        for c in cell {
            let e = c.get();
            if e.shape == ob.shape.0 {
                if (e.epoch != era && e.epoch != epoch) || is_exotic(&ob.kind) || guarded_or_kept(ob.marks) {
                    return false;
                }
                if e.aux == NONE {
                    ob.slots[e.slot as usize] = v;
                    return true;
                }
                // The write adds the property. A new property of a prototype must start a new epoch: use the slow path.
                if !ob.extensible || ob.marks & MARK_PROTO != 0 {
                    return false;
                }
                ob.shape = ShapeId(e.aux);
                let before = ob.slots.capacity();
                ob.slots.push(v);
                let grown = ob.slots.capacity() - before;
                if grown != 0 {
                    self.charge(grown * 8);
                }
                return true;
            }
        }
        false
    }

    /// Read a property of the global object through the cache cell `ic`.
    #[inline(always)]
    pub(crate) fn ic_get_global(&self, caches: &[Cell<IcEntry>], ic: u16, global: ObjId) -> Option<Value> {
        let e = caches.get(ic as usize * IC_WAYS)?.get();
        let g = self.obj(global);
        (e.shape == g.shape.0 && e.epoch == self.epoch).then(|| if e.aux == NONE { g.slots[e.slot as usize] } else { self.obj(ObjId(e.aux)).slots[e.slot as usize] })
    }

    /// Write a property of the global object through the cache cell `ic`. Return false if the cache has no valid entry.
    #[inline(always)]
    pub(crate) fn ic_set_global(&mut self, caches: &[Cell<IcEntry>], ic: u16, global: ObjId, v: Value) -> bool {
        let Some(c) = caches.get(ic as usize * IC_WAYS) else { return false };
        let e = c.get();
        let epoch = self.epoch;
        let trusted = self.trusted;
        let g = self.obj_mut(global);
        if e.shape == g.shape.0 && e.epoch == epoch && !guarded_write(g.marks, trusted) {
            g.slots[e.slot as usize] = v;
            return true;
        }
        false
    }
}

impl Vm {
    /// The epoch for a new entry that must record one. `None` after the last epoch.
    fn ic_epoch(&self) -> Option<u32> {
        (self.heap.epoch != IC_EPOCH_END).then_some(self.heap.epoch)
    }

    /// `GetNamed` when the cache has no entry for the object. Read the property and fill the cache.
    #[inline(never)]
    pub(crate) fn get_named_miss(&mut self, caches: &[Cell<IcEntry>], ic: u16, v: Value, name: Atom) -> JsResult<Value> {
        let start = match v.as_obj() {
            Some(o) => Some(o),
            // The lookup for a primitive value starts at the prototype object of its type.
            None => {
                let p = if v.is_string() {
                    Some(self.realm.string_proto)
                } else if v.is_number() {
                    Some(self.realm.number_proto)
                } else if v.is_bool() {
                    Some(self.realm.boolean_proto)
                } else {
                    None
                };
                if let Some(p) = p {
                    if let Some(r) = self.heap.ic_get(caches, ic, p) {
                        return Ok(r);
                    }
                }
                p
            }
        };
        let base = ic as usize * IC_WAYS;
        if let (Some(start), Some(cell)) = (start, caches.get(base..base + IC_WAYS)) {
            if let Some((e, value)) = self.ic_find_data(start, name) {
                store(cell, e);
                return Ok(value);
            }
        }
        self.get_v(v, PropKey::Atom(name))
    }

    /// Find the data property `name` for a lookup that starts at `start`, if a cache entry can describe it.
    fn ic_find_data(&mut self, start: ObjId, name: Atom) -> Option<(IcEntry, Value)> {
        if name == self.names.length || name == self.names.caller || name == self.names.arguments {
            return None;
        }
        let key = PropKey::Atom(name);
        let shape = self.heap.obj(start).shape;
        let start_is_dict = self.heap.shape(shape).dict.is_some();
        let mut cur = start;
        for hop in 0..MAX_HOPS {
            if is_exotic(&self.heap.obj(cur).kind) {
                return None;
            }
            // Trusted code reads the kept copy of a guarded object. The entry records the copy as the
            // object that has the property.
            let seen = self.heap.view(cur);
            let ob = self.heap.obj(seen);
            if let Some((slot, flags)) = self.heap.shape_lookup(ob.shape, key) {
                if flags & ACCESSOR != 0 {
                    return None;
                }
                let (value, _) = self.own_slots(cur, seen, key, slot, flags);
                let e = if seen != cur {
                    self.heap.shapes[shape.0 as usize].ic_cached |= hop == 0;
                    IcEntry { shape: shape.0, slot, aux: seen.0, epoch: self.ic_epoch()? }
                } else if hop == 0 && !start_is_dict {
                    IcEntry { shape: shape.0, slot, aux: NONE, epoch: self.heap.shape_era }
                } else if hop == 0 {
                    self.heap.shapes[shape.0 as usize].ic_cached = true;
                    IcEntry { shape: shape.0, slot, aux: NONE, epoch: self.ic_epoch()? }
                } else {
                    IcEntry { shape: shape.0, slot, aux: cur.0, epoch: self.ic_epoch()? }
                };
                return Some((e, value));
            }
            // A dictionary shape can get the property later and keep its id. Do not look past it.
            if start_is_dict {
                return None;
            }
            cur = self.heap.shape(ob.shape).proto.as_obj()?;
            // `Heap::add_prop` starts a new epoch only for an object with this flag.
            self.heap.obj_mut(cur).marks |= MARK_PROTO;
        }
        None
    }

    /// `SetNamed` when the cache has no entry for the object. Write the property and fill the cache.
    #[inline(never)]
    pub(crate) fn set_named_miss(&mut self, caches: &[Cell<IcEntry>], ic: u16, target: Value, name: Atom, v: Value, strict: bool) -> JsResult<()> {
        let base = ic as usize * IC_WAYS;
        if let (Some(o), Some(cell)) = (target.as_obj(), caches.get(base..base + IC_WAYS)) {
            if let Some(e) = self.ic_find_set(o, name) {
                store(cell, e);
                if self.heap.ic_set(caches, ic, o, v) {
                    return Ok(());
                }
            }
        }
        self.put(target, PropKey::Atom(name), v, strict)
    }

    /// Find how a write of the property `name` of the object `o` changes the object, if a cache entry can describe it:
    /// the write stores into an own writable data property, or it adds a new data property.
    fn ic_find_set(&mut self, o: ObjId, name: Atom) -> Option<IcEntry> {
        if name == self.names.length || name == self.names.caller || name == self.names.arguments {
            return None;
        }
        let key = PropKey::Atom(name);
        let ob = self.heap.obj(o);
        if is_exotic(&ob.kind) || guarded_or_kept(ob.marks) {
            return None;
        }
        let shape = ob.shape;
        let sh = self.heap.shape(shape);
        let is_dict = sh.dict.is_some();
        if let Some((slot, flags)) = self.heap.shape_lookup(shape, key) {
            if flags & (ACCESSOR | WRITABLE) != WRITABLE {
                return None;
            }
            if !is_dict {
                return Some(IcEntry { shape: shape.0, slot, aux: NONE, epoch: self.heap.shape_era });
            }
            let epoch = self.ic_epoch()?;
            self.heap.shapes[shape.0 as usize].ic_cached = true;
            return Some(IcEntry { shape: shape.0, slot, aux: NONE, epoch });
        }
        // A new property. `Heap::add_prop` changes a large shape to a dictionary shape: do not cache that step.
        if is_dict || !ob.extensible || ob.marks & MARK_PROTO != 0 || sh.len >= DICT_MIN {
            return None;
        }
        let slot = sh.slot_count;
        // The chain must have no setter, no property that is not writable, and no object that handles the write itself.
        let mut cur = sh.proto;
        for _ in 0..MAX_HOPS {
            let Some(p) = cur.as_obj() else {
                let epoch = self.ic_epoch()?;
                let new = self.heap.shape_add(shape, key, WEC);
                return Some(IcEntry { shape: shape.0, slot, aux: new.0, epoch });
            };
            if is_exotic(&self.heap.obj(p).kind) {
                return None;
            }
            let pob = self.heap.obj(self.heap.view(p));
            match self.heap.shape_lookup(pob.shape, key) {
                Some((_, flags)) if flags & (ACCESSOR | WRITABLE) != WRITABLE => return None,
                // A writable data property on the chain: the write adds an own property to the receiver.
                Some(_) => cur = Value::NULL,
                None => cur = self.heap.shape(pob.shape).proto,
            }
            self.heap.obj_mut(p).marks |= MARK_PROTO;
        }
        None
    }

    /// After a slow read or write of the global `name`: fill the cache if `name` is an own data property of the
    /// global object and no global declaration hides it. With `for_write`, the property must be writable.
    pub(crate) fn ic_fill_global(&mut self, caches: &[Cell<IcEntry>], ic: u16, name: Atom, for_write: bool) {
        let Some(c) = caches.get(ic as usize * IC_WAYS) else { return };
        // Trusted code does not see the global declarations, and it reads the kept copy of the global object.
        if !self.heap.trusted && self.global_lex.contains_key(&name) {
            return;
        }
        let g = self.realm.global;
        let seen = self.heap.view(g);
        let shape = self.heap.obj(g).shape;
        let Some((slot, flags)) = self.heap.shape_lookup(self.heap.obj(seen).shape, PropKey::Atom(name)) else { return };
        if flags & ACCESSOR != 0 || (for_write && flags & WRITABLE == 0) || is_exotic(&self.heap.obj(g).kind) {
            return;
        }
        if for_write && guarded_write(self.heap.obj(g).marks, self.heap.trusted) {
            return;
        }
        let Some(epoch) = self.ic_epoch() else { return };
        self.own_slots(g, seen, PropKey::Atom(name), slot, flags);
        self.heap.shapes[shape.0 as usize].ic_cached = true;
        c.set(IcEntry { shape: shape.0, slot, aux: if seen == g { NONE } else { seen.0 }, epoch });
    }
}
