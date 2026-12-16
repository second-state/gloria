//! Map, Set, WeakMap, WeakSet, WeakRef, FinalizationRegistry, and the Map and Set iterators.
//!
//! Map, Set, WeakMap, and WeakSet use one table type, `MapData`. A Set stores `undefined` as the value.
//!
//! Known debts:
//! - `FinalizationRegistry.prototype.cleanupSome` (a proposal) is not installed.
//! - A constructor does not get its fallback prototype from the realm of `new.target`.

use std::hash::{BuildHasher, Hasher};

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

// ---- The table ----

struct Entry {
    /// `Value::EMPTY` after the entry is deleted.
    key: Value,
    value: Value,
    hash: u64,
    /// The insertion number. It increases along `entries`. An iterator uses it to find its position after a compaction.
    seq: u64,
}

/// A hash table that keeps the insertion order.
///
/// `entries` holds the entries in insertion order. A deleted entry stays as a tombstone until the next compaction.
/// Thus an iteration can continue after a deletion. `buckets` is an open-addressing index into `entries`.
pub struct MapData {
    entries: Vec<Entry>,
    /// 0 is a free bucket. `n + 1` refers to `entries[n]`. The length is a power of two.
    buckets: Vec<u32>,
    live: usize,
    /// Increases when the positions in `entries` change (compaction or clear).
    epoch: u32,
    next_seq: u64,
    /// A random number for each table. A web page cannot predict which keys collide.
    seed: u64,
}

/// The position of an iteration in a `MapData`.
#[derive(Clone, Copy, Default)]
pub struct Cursor {
    pos: usize,
    epoch: u32,
    /// The lowest insertion number that the iteration has not visited.
    seq: u64,
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The key that the table stores: -0 becomes +0. All other values stay the same.
fn norm(v: Value) -> Value {
    if v.as_num() == Some(0.0) {
        Value::ZERO
    } else {
        v
    }
}

impl Default for MapData {
    fn default() -> Self {
        Self::new()
    }
}

impl MapData {
    pub fn new() -> MapData {
        let seed = std::collections::hash_map::RandomState::new().build_hasher().finish();
        MapData { entries: Vec::new(), buckets: vec![0; 8], live: 0, epoch: 0, next_seq: 0, seed }
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// The bytes of the entries and of the index.
    pub fn bytes(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<Entry>() + self.buckets.capacity() * 4
    }

    /// The live entries, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (Value, Value)> + '_ {
        self.entries.iter().filter(|e| !e.key.is_empty()).map(|e| (e.key, e.value))
    }

    /// The hash agrees with SameValueZero for a key from `norm`.
    /// A number has only one bit pattern. A string or a BigInt is hashed by its content. An object or a symbol is hashed by its index.
    fn hash(&self, heap: &Heap, key: Value) -> u64 {
        let h = match (key.as_str(), key.as_big()) {
            (Some(s), _) => heap.str_data(s).iter().fold(0xCBF2_9CE4_8422_2325, |h: u64, c| (h ^ *c as u64).wrapping_mul(0x0100_0000_01B3)),
            // The low bits and the size are sufficient: `find` compares the full content.
            (_, Some(b)) => heap.bigint(b).to_u64_wrapping() ^ ((heap.bigint(b).len() as u64) << 48) ^ 0xB161_0000_0000_0000,
            _ => key.bits(),
        };
        mix(h ^ self.seed)
    }

    /// Find `key`, which must come from `norm`. Return its hash and the index of its entry.
    fn find(&self, heap: &Heap, key: Value) -> (u64, Option<usize>) {
        let h = self.hash(heap, key);
        let mask = self.buckets.len() - 1;
        let mut b = h as usize & mask;
        loop {
            let n = self.buckets[b];
            if n == 0 {
                return (h, None);
            }
            let e = &self.entries[n as usize - 1];
            if e.hash == h && (e.key == key || same_string(heap, e.key, key) || same_bigint(heap, e.key, key)) {
                return (h, Some(n as usize - 1));
            }
            b = (b + 1) & mask;
        }
    }

    pub fn has(&self, heap: &Heap, key: Value) -> bool {
        self.find(heap, norm(key)).1.is_some()
    }

    pub fn get(&self, heap: &Heap, key: Value) -> Option<Value> {
        self.find(heap, norm(key)).1.map(|i| self.entries[i].value)
    }

    /// Set the value of `key`. Add an entry at the end if `key` is not there.
    pub fn insert(&mut self, heap: &Heap, key: Value, value: Value) {
        let key = norm(key);
        let (h, i) = self.find(heap, key);
        self.put(h, i, key, value);
    }

    /// The second half of `insert`. `hash` and `found` come from `find`.
    fn put(&mut self, hash: u64, found: Option<usize>, key: Value, value: Value) {
        if let Some(i) = found {
            self.entries[i].value = value;
            return;
        }
        if (self.entries.len() + 1) * 4 > self.buckets.len() * 3 {
            self.rebuild();
        }
        self.entries.push(Entry { key, value, hash, seq: self.next_seq });
        self.next_seq += 1;
        self.live += 1;
        self.link(self.entries.len() - 1);
    }

    pub fn remove(&mut self, heap: &Heap, key: Value) -> bool {
        let (_, i) = self.find(heap, norm(key));
        if let Some(i) = i {
            self.remove_at(i);
        }
        i.is_some()
    }

    fn remove_at(&mut self, i: usize) {
        // The bucket continues to refer to the tombstone. A lookup goes past it, because no key is equal to `EMPTY`.
        self.entries[i].key = Value::EMPTY;
        self.entries[i].value = Value::UNDEFINED;
        self.live -= 1;
        if self.entries.len() > 32 && self.live * 4 < self.entries.len() {
            self.rebuild();
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.buckets = vec![0; 8];
        self.live = 0;
        self.epoch += 1;
    }

    fn link(&mut self, i: usize) {
        let mask = self.buckets.len() - 1;
        let mut b = self.entries[i].hash as usize & mask;
        while self.buckets[b] != 0 {
            b = (b + 1) & mask;
        }
        self.buckets[b] = i as u32 + 1;
    }

    /// Remove the tombstones and make an index with sufficient space for one more entry.
    fn rebuild(&mut self) {
        if self.live != self.entries.len() {
            self.entries.retain(|e| !e.key.is_empty());
            self.epoch += 1;
        }
        self.buckets = vec![0; ((self.live + 1) * 2).next_power_of_two().max(8)];
        for i in 0..self.entries.len() {
            self.link(i);
        }
    }

    /// Return the next live entry at or after the cursor, and move the cursor past it.
    /// An entry that is added during the iteration is visited. An entry that is deleted before its turn is not.
    pub fn next(&self, c: &mut Cursor) -> Option<(Value, Value)> {
        if c.epoch != self.epoch {
            c.pos = self.entries.partition_point(|e| e.seq < c.seq);
            c.epoch = self.epoch;
        }
        while let Some(e) = self.entries.get(c.pos) {
            c.pos += 1;
            if !e.key.is_empty() {
                c.seq = e.seq + 1;
                return Some((e.key, e.value));
            }
        }
        c.seq = self.next_seq;
        None
    }

    /// A copy that contains only the live entries.
    fn copy(&self) -> MapData {
        let mut d = MapData { entries: Vec::with_capacity(self.live), buckets: Vec::new(), live: self.live, epoch: 0, next_seq: self.live as u64, seed: self.seed };
        for (i, e) in self.entries.iter().filter(|e| !e.key.is_empty()).enumerate() {
            d.entries.push(Entry { key: e.key, value: e.value, hash: e.hash, seq: i as u64 });
        }
        d.rebuild();
        d
    }

    /// The GC calls this for a WeakMap or a WeakSet. Delete each entry for which `live(key)` is false.
    pub fn retain_keys(&mut self, live: impl Fn(Value) -> bool) {
        let before = self.live;
        for e in &mut self.entries {
            if !e.key.is_empty() && !live(e.key) {
                e.key = Value::EMPTY;
                e.value = Value::UNDEFINED;
                self.live -= 1;
            }
        }
        if self.live != before {
            self.rebuild();
        }
    }
}

fn same_string(heap: &Heap, a: Value, b: Value) -> bool {
    match (a.as_str(), b.as_str()) {
        (Some(x), Some(y)) => heap.str_data(x) == heap.str_data(y),
        _ => false,
    }
}

fn same_bigint(heap: &Heap, a: Value, b: Value) -> bool {
    match (a.as_big(), b.as_big()) {
        (Some(x), Some(y)) => heap.bigint(x) == heap.bigint(y),
        _ => false,
    }
}

/// The state of a Map iterator or a Set iterator.
#[derive(Clone, Copy)]
pub struct CollIter {
    /// The Map or the Set. `undefined` after the iterator finishes.
    pub target: Value,
    cursor: Cursor,
    /// What `next` returns: 0 the key, 1 the value, 2 `[key, value]`, 3 `[key, key]`.
    kind: u8,
}

/// The state of a FinalizationRegistry.
pub struct FinRegData {
    callback: Value,
    /// (target, held value, unregister token). The token is `Value::EMPTY` if there is none.
    /// The GC does not trace the target and the token.
    cells: Vec<(Value, Value, Value)>,
    /// The held values of the targets that the GC collected. The cleanup job calls the callback with each.
    cleanup: std::collections::VecDeque<Value>,
    /// A cleanup job for this registry is in the job queue.
    job_queued: bool,
}

impl FinRegData {
    /// The bytes of the lists.
    pub fn bytes(&self) -> usize {
        self.cells.capacity() * 24 + self.cleanup.capacity() * 8
    }
    pub fn trace(&self, t: &mut Tracer) {
        t.mark(self.callback);
        for (_, held, _) in &self.cells {
            t.mark(*held);
        }
        for held in &self.cleanup {
            t.mark(*held);
        }
    }

    /// The GC calls this after the mark phase. Move the held value of each cell whose target is not live to the
    /// cleanup list. Return true if the registry needs a cleanup job.
    pub fn sweep(&mut self, live: impl Fn(Value) -> bool) -> bool {
        let cleanup = &mut self.cleanup;
        self.cells.retain_mut(|(target, held, token)| {
            if !live(*target) {
                cleanup.push_back(*held);
                return false;
            }
            // No script can give a dead token to `unregister`.
            if !token.is_empty() && !live(*token) {
                *token = Value::EMPTY;
            }
            true
        });
        if self.cleanup.is_empty() || self.job_queued {
            return false;
        }
        self.job_queued = true;
        true
    }
}

/// The cleanup job of a FinalizationRegistry (CleanupFinalizationRegistry): call the callback with each held value
/// of a collected target. An error of a callback has no receiver. The job ignores it and continues.
pub fn run_cleanup_job(vm: &mut Vm, registry: ObjId) {
    loop {
        let ObjectKind::FinalizationRegistry(r) = &mut vm.heap.obj_mut(registry).kind else { return };
        let callback = r.callback;
        let Some(held) = r.cleanup.pop_front() else {
            r.job_queued = false;
            return;
        };
        let _ = vm.call(callback, Value::UNDEFINED, &[held]);
        if vm.fatal.is_some() {
            return;
        }
    }
}

// ---- Access to the table of an object ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Map,
    Set,
    WeakMap,
    WeakSet,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Map => "Map",
            Kind::Set => "Set",
            Kind::WeakMap => "WeakMap",
            Kind::WeakSet => "WeakSet",
        }
    }
    fn proto_name(self) -> &'static str {
        match self {
            Kind::Map => "MapPrototype",
            Kind::Set => "SetPrototype",
            Kind::WeakMap => "WeakMapPrototype",
            Kind::WeakSet => "WeakSetPrototype",
        }
    }
}

fn kind_of(heap: &Heap, o: ObjId) -> Option<Kind> {
    match &heap.obj(o).kind {
        ObjectKind::Map(_) => Some(Kind::Map),
        ObjectKind::Set(_) => Some(Kind::Set),
        ObjectKind::WeakMap(_) => Some(Kind::WeakMap),
        ObjectKind::WeakSet(_) => Some(Kind::WeakSet),
        _ => None,
    }
}

fn data(heap: &Heap, o: ObjId) -> &MapData {
    match &heap.obj(o).kind {
        ObjectKind::Map(d) | ObjectKind::Set(d) | ObjectKind::WeakMap(d) | ObjectKind::WeakSet(d) => d,
        _ => unreachable!("the caller checked the kind of the object"),
    }
}

fn data_mut(heap: &mut Heap, o: ObjId) -> &mut MapData {
    match &mut heap.obj_mut(o).kind {
        ObjectKind::Map(d) | ObjectKind::Set(d) | ObjectKind::WeakMap(d) | ObjectKind::WeakSet(d) => d,
        _ => unreachable!("the caller checked the kind of the object"),
    }
}

/// `MapData::insert` for a table that is in the heap.
fn set_entry(vm: &mut Vm, o: ObjId, key: Value, value: Value) {
    let key = norm(key);
    let (h, i) = data(&vm.heap, o).find(&vm.heap, key);
    let room = vm.heap.room();
    let d = data_mut(&mut vm.heap, o);
    let before = d.bytes();
    if i.is_none() && d.entries.len() == d.entries.capacity() {
        crate::heap::grow_vec(&mut d.entries, room);
    }
    d.put(h, i, key, value);
    let grown = d.bytes().saturating_sub(before);
    if grown != 0 {
        vm.heap.charge(grown);
    }
}

/// `MapData::remove` for a table that is in the heap.
fn remove_entry(vm: &mut Vm, o: ObjId, key: Value) -> bool {
    let (_, i) = data(&vm.heap, o).find(&vm.heap, norm(key));
    if let Some(i) = i {
        data_mut(&mut vm.heap, o).remove_at(i);
    }
    i.is_some()
}

/// Check that `this` has the internal slot of `kind`.
fn this_of(vm: &mut Vm, this: Value, kind: Kind, method: &str) -> JsResult<ObjId> {
    if let Some(o) = this.as_obj() {
        if kind_of(&vm.heap, o) == Some(kind) {
            return Ok(o);
        }
    }
    vm.type_err(&format!("{}.prototype.{method} called on incompatible receiver", kind.name()))
}

fn callback(vm: &mut Vm, v: Value) -> JsResult<Value> {
    if !vm.is_callable(v) {
        let what = vm.describe(v);
        return vm.type_err(&format!("{what} is not a function"));
    }
    Ok(v)
}

/// CanBeHeldWeakly: an object, or a symbol that is not in the registry of `Symbol.for`.
fn can_be_held_weakly(vm: &Vm, v: Value) -> bool {
    match v.as_sym() {
        Some(s) => !vm.heap.symbol_registry.values().any(|r| *r == s),
        None => v.is_object(),
    }
}

/// Close the iterator after `err`. Return `err`. An engine error (not a JavaScript error) does not close the iterator.
fn close_after_error(vm: &mut Vm, it: Value, err: Value) -> Value {
    if vm.fatal.is_none() {
        let _ = vm.iter_close(it);
    }
    err
}

// ---- Constructors ----

fn construct(vm: &mut Vm, args: &[Value], kind: Kind) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err(&format!("Constructor {} requires 'new'", kind.name()));
    }
    let d = Box::new(MapData::new());
    let (pairs, adder_name, ok) = match kind {
        Kind::Map => (true, "set", ObjectKind::Map(d)),
        Kind::Set => (false, "add", ObjectKind::Set(d)),
        Kind::WeakMap => (true, "set", ObjectKind::WeakMap(d)),
        Kind::WeakSet => (false, "add", ObjectKind::WeakSet(d)),
    };
    let proto = vm.realm.intrinsics[kind.proto_name()];
    let o = vm.create_from_ctor(nt, proto, ok)?;
    let this = Value::obj(o);
    let iterable = arg(args, 0);
    if iterable.is_nullish() {
        return Ok(this);
    }
    let k = vm.key(adder_name);
    let adder = vm.get(o, k, this)?;
    if !vm.is_callable(adder) {
        return vm.type_err(&format!("'{}.prototype.{adder_name}' is not a function", kind.name()));
    }
    let (it, next) = vm.get_iterator(iterable)?;
    loop {
        vm.tick(4)?;
        let Some(item) = vm.iter_step(it, next)? else { return Ok(this) };
        if let Err(e) = add_item(vm, this, adder, item, pairs) {
            return Err(close_after_error(vm, it, e));
        }
    }
}

fn add_item(vm: &mut Vm, this: Value, adder: Value, item: Value, pairs: bool) -> JsResult<()> {
    if !pairs {
        vm.call(adder, this, &[item])?;
        return Ok(());
    }
    let Some(io) = item.as_obj() else { return vm.type_err("Iterator value is not an entry object") };
    let k = vm.get(io, PropKey::Index(0), item)?;
    let v = vm.get(io, PropKey::Index(1), item)?;
    vm.call(adder, this, &[k, v])?;
    Ok(())
}

fn map_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, Kind::Map)
}

fn set_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, Kind::Set)
}

fn weak_map_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, Kind::WeakMap)
}

fn weak_set_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    construct(vm, args, Kind::WeakSet)
}

fn species_get(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

// ---- Methods that Map, Set, WeakMap, and WeakSet share ----

fn coll_get(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "get")?;
    Ok(data(&vm.heap, o).get(&vm.heap, arg(args, 0)).unwrap_or(Value::UNDEFINED))
}

fn coll_has(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "has")?;
    Ok(Value::bool(data(&vm.heap, o).has(&vm.heap, arg(args, 0))))
}

fn coll_delete(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "delete")?;
    Ok(Value::bool(remove_entry(vm, o, arg(args, 0))))
}

/// `set` (for a map) and `add` (for a set). A weak collection accepts only a key that can be held weakly.
fn coll_set(vm: &mut Vm, this: Value, key: Value, value: Value, kind: Kind, method: &str) -> JsResult<Value> {
    let o = this_of(vm, this, kind, method)?;
    if matches!(kind, Kind::WeakMap | Kind::WeakSet) && !can_be_held_weakly(vm, key) {
        return vm.type_err(&format!("Invalid value used in {}", kind.name()));
    }
    set_entry(vm, o, key, value);
    Ok(this)
}

fn coll_clear(vm: &mut Vm, this: Value, kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "clear")?;
    data_mut(&mut vm.heap, o).clear();
    Ok(Value::UNDEFINED)
}

fn coll_size(vm: &mut Vm, this: Value, kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "size")?;
    Ok(Value::num(data(&vm.heap, o).len() as f64))
}

fn coll_for_each(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "forEach")?;
    let f = callback(vm, arg(args, 0))?;
    let this_arg = arg(args, 1);
    let mut c = Cursor::default();
    while let Some((k, v)) = data(&vm.heap, o).next(&mut c) {
        vm.tick(4)?;
        let v = if kind == Kind::Set { k } else { v };
        vm.call(f, this_arg, &[v, k, this])?;
    }
    Ok(Value::UNDEFINED)
}

fn coll_get_or_insert(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "getOrInsert")?;
    let (key, value) = (arg(args, 0), arg(args, 1));
    if kind == Kind::WeakMap && !can_be_held_weakly(vm, key) {
        return vm.type_err("Invalid value used as weak map key");
    }
    if let Some(v) = data(&vm.heap, o).get(&vm.heap, key) {
        return Ok(v);
    }
    set_entry(vm, o, key, value);
    Ok(value)
}

fn coll_get_or_insert_computed(vm: &mut Vm, this: Value, args: &[Value], kind: Kind) -> JsResult<Value> {
    let o = this_of(vm, this, kind, "getOrInsertComputed")?;
    let f = callback(vm, arg(args, 1))?;
    let key = norm(arg(args, 0));
    if kind == Kind::WeakMap && !can_be_held_weakly(vm, key) {
        return vm.type_err("Invalid value used as weak map key");
    }
    if let Some(v) = data(&vm.heap, o).get(&vm.heap, key) {
        return Ok(v);
    }
    let value = vm.call(f, Value::UNDEFINED, &[key])?;
    // The callback can add the key. Then the new value replaces the value of the callback.
    set_entry(vm, o, key, value);
    Ok(value)
}

// ---- Map ----

fn map_get(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get(vm, this, args, Kind::Map)
}
fn map_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_set(vm, this, arg(args, 0), arg(args, 1), Kind::Map, "set")
}
fn map_has(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_has(vm, this, args, Kind::Map)
}
fn map_delete(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_delete(vm, this, args, Kind::Map)
}
fn map_clear(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    coll_clear(vm, this, Kind::Map)
}
fn map_size(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    coll_size(vm, this, Kind::Map)
}
fn map_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_for_each(vm, this, args, Kind::Map)
}
fn map_get_or_insert(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get_or_insert(vm, this, args, Kind::Map)
}
fn map_get_or_insert_computed(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get_or_insert_computed(vm, this, args, Kind::Map)
}
fn map_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, Kind::Map, 0, "keys")
}
fn map_values(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, Kind::Map, 1, "values")
}
fn map_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, Kind::Map, 2, "entries")
}

/// Map.groupBy.
fn map_group_by(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (items, f) = (arg(args, 0), arg(args, 1));
    if items.is_nullish() {
        return vm.type_err("Map.groupBy called on null or undefined");
    }
    let f = callback(vm, f)?;
    let mut groups = MapData::new();
    let (it, next) = vm.get_iterator(items)?;
    let mut i = 0.0;
    loop {
        vm.tick(4)?;
        let Some(v) = vm.iter_step(it, next)? else { break };
        let key = match vm.call(f, Value::UNDEFINED, &[v, Value::num(i)]) {
            Ok(k) => k,
            Err(e) => return Err(close_after_error(vm, it, e)),
        };
        let group = match groups.get(&vm.heap, key) {
            Some(g) => g,
            None => {
                let g = Value::obj(vm.new_array(Vec::new()));
                groups.insert(&vm.heap, key, g);
                g
            }
        };
        let room = vm.heap.room();
        if let Some(ObjectKind::Array(a)) = group.as_obj().map(|g| &mut vm.heap.obj_mut(g).kind) {
            let grown = a.push(v, room);
            a.length = a.elems.len() as u32;
            vm.heap.charge(grown);
        }
        i += 1.0;
    }
    let proto = vm.realm.intrinsics["MapPrototype"];
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Map(Box::new(groups)))))
}

// ---- Set ----

fn set_add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_set(vm, this, arg(args, 0), Value::UNDEFINED, Kind::Set, "add")
}
fn set_has(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_has(vm, this, args, Kind::Set)
}
fn set_delete(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_delete(vm, this, args, Kind::Set)
}
fn set_clear(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    coll_clear(vm, this, Kind::Set)
}
fn set_size(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    coll_size(vm, this, Kind::Set)
}
fn set_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_for_each(vm, this, args, Kind::Set)
}
fn set_values(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, Kind::Set, 0, "values")
}
fn set_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_iter(vm, this, Kind::Set, 3, "entries")
}

/// A Set Record: how a set method sees its argument.
struct SetRecord {
    obj: Value,
    size: f64,
    has: Value,
    keys: Value,
}

/// GetSetRecord.
fn get_set_record(vm: &mut Vm, v: Value) -> JsResult<SetRecord> {
    let Some(o) = v.as_obj() else { return vm.type_err("The argument of a set method must be an object") };
    let k = vm.key("size");
    let raw = vm.get(o, k, v)?;
    let n = vm.to_number(raw)?;
    if n.is_nan() {
        return vm.type_err("The 'size' property of the argument is not a number");
    }
    let size = n.trunc();
    if size < 0.0 {
        return vm.range_err("The 'size' property of the argument is negative");
    }
    let k = vm.key("has");
    let has = vm.get(o, k, v)?;
    if !vm.is_callable(has) {
        return vm.type_err("The 'has' property of the argument is not a function");
    }
    let k = vm.key("keys");
    let keys = vm.get(o, k, v)?;
    if !vm.is_callable(keys) {
        return vm.type_err("The 'keys' property of the argument is not a function");
    }
    Ok(SetRecord { obj: v, size, has, keys })
}

/// GetIteratorFromMethod with the `keys` method of the record. Return the iterator and its `next` method.
fn keys_iter(vm: &mut Vm, rec: &SetRecord) -> JsResult<(Value, Value)> {
    let it = vm.call(rec.keys, rec.obj, &[])?;
    let Some(o) = it.as_obj() else { return vm.type_err("The result of the 'keys' method is not an object") };
    let next = vm.get(o, PropKey::Atom(vm.names.next), it)?;
    Ok((it, next))
}

fn other_has(vm: &mut Vm, rec: &SetRecord, v: Value) -> JsResult<bool> {
    let r = vm.call(rec.has, rec.obj, &[v])?;
    Ok(vm.to_boolean(r))
}

fn new_set(vm: &mut Vm, d: MapData) -> Value {
    let proto = vm.realm.intrinsics["SetPrototype"];
    Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Set(Box::new(d))))
}

fn set_union(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "union")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    let (it, next) = keys_iter(vm, &rec)?;
    let mut res = data(&vm.heap, o).copy();
    while let Some(v) = vm.iter_step(it, next)? {
        vm.tick(4)?;
        if !res.has(&vm.heap, v) {
            res.insert(&vm.heap, v, Value::UNDEFINED);
        }
    }
    Ok(new_set(vm, res))
}

fn set_intersection(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "intersection")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    let mut res = MapData::new();
    if data(&vm.heap, o).len() as f64 <= rec.size {
        let mut c = Cursor::default();
        while let Some((e, _)) = data(&vm.heap, o).next(&mut c) {
            vm.tick(4)?;
            if other_has(vm, &rec, e)? {
                res.insert(&vm.heap, e, Value::UNDEFINED);
            }
        }
    } else {
        let (it, next) = keys_iter(vm, &rec)?;
        while let Some(v) = vm.iter_step(it, next)? {
            vm.tick(4)?;
            if data(&vm.heap, o).has(&vm.heap, v) {
                res.insert(&vm.heap, v, Value::UNDEFINED);
            }
        }
    }
    Ok(new_set(vm, res))
}

fn set_difference(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "difference")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    let mut res = data(&vm.heap, o).copy();
    if data(&vm.heap, o).len() as f64 <= rec.size {
        let mut c = Cursor::default();
        while let Some((e, _)) = data(&vm.heap, o).next(&mut c) {
            vm.tick(4)?;
            if other_has(vm, &rec, e)? {
                res.remove(&vm.heap, e);
            }
        }
    } else {
        let (it, next) = keys_iter(vm, &rec)?;
        while let Some(v) = vm.iter_step(it, next)? {
            vm.tick(4)?;
            res.remove(&vm.heap, v);
        }
    }
    Ok(new_set(vm, res))
}

fn set_symmetric_difference(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "symmetricDifference")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    let (it, next) = keys_iter(vm, &rec)?;
    let mut res = data(&vm.heap, o).copy();
    while let Some(v) = vm.iter_step(it, next)? {
        vm.tick(4)?;
        if data(&vm.heap, o).has(&vm.heap, v) {
            res.remove(&vm.heap, v);
        } else if !res.has(&vm.heap, v) {
            res.insert(&vm.heap, v, Value::UNDEFINED);
        }
    }
    Ok(new_set(vm, res))
}

fn set_is_subset_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "isSubsetOf")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    if data(&vm.heap, o).len() as f64 > rec.size {
        return Ok(Value::FALSE);
    }
    let mut c = Cursor::default();
    while let Some((e, _)) = data(&vm.heap, o).next(&mut c) {
        vm.tick(4)?;
        if !other_has(vm, &rec, e)? {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}

fn set_is_superset_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "isSupersetOf")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    if (data(&vm.heap, o).len() as f64) < rec.size {
        return Ok(Value::FALSE);
    }
    let (it, next) = keys_iter(vm, &rec)?;
    while let Some(v) = vm.iter_step(it, next)? {
        vm.tick(4)?;
        if !data(&vm.heap, o).has(&vm.heap, v) {
            vm.iter_close(it)?;
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}

fn set_is_disjoint_from(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_of(vm, this, Kind::Set, "isDisjointFrom")?;
    let rec = get_set_record(vm, arg(args, 0))?;
    if data(&vm.heap, o).len() as f64 <= rec.size {
        let mut c = Cursor::default();
        while let Some((e, _)) = data(&vm.heap, o).next(&mut c) {
            vm.tick(4)?;
            if other_has(vm, &rec, e)? {
                return Ok(Value::FALSE);
            }
        }
    } else {
        let (it, next) = keys_iter(vm, &rec)?;
        while let Some(v) = vm.iter_step(it, next)? {
            vm.tick(4)?;
            if data(&vm.heap, o).has(&vm.heap, v) {
                vm.iter_close(it)?;
                return Ok(Value::FALSE);
            }
        }
    }
    Ok(Value::TRUE)
}

// ---- Map iterator and Set iterator ----

fn make_iter(vm: &mut Vm, this: Value, kind: Kind, what: u8, method: &str) -> JsResult<Value> {
    this_of(vm, this, kind, method)?;
    let state = CollIter { target: this, cursor: Cursor::default(), kind: what };
    let (proto, ok) = match kind {
        Kind::Map => ("MapIteratorPrototype", ObjectKind::MapIter(state)),
        _ => ("SetIteratorPrototype", ObjectKind::SetIter(state)),
    };
    let proto = vm.realm.intrinsics[proto];
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ok)))
}

fn iter_next(vm: &mut Vm, this: Value, is_map: bool) -> JsResult<Value> {
    let state = match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::MapIter(s)) if is_map => *s,
        Some(ObjectKind::SetIter(s)) if !is_map => *s,
        _ => {
            let name = if is_map { "Map" } else { "Set" };
            return vm.type_err(&format!("{name} Iterator.prototype.next called on incompatible receiver"));
        }
    };
    let Some(target) = state.target.as_obj() else { return Ok(vm.iter_result(Value::UNDEFINED, true)) };
    let mut next = state;
    let entry = data(&vm.heap, target).next(&mut next.cursor);
    if entry.is_none() {
        // The iterator stays finished, also if entries are added later.
        next.target = Value::UNDEFINED;
    }
    if let Some(ObjectKind::MapIter(s) | ObjectKind::SetIter(s)) = this.as_obj().map(|o| &mut vm.heap.obj_mut(o).kind) {
        *s = next;
    }
    let Some((k, v)) = entry else { return Ok(vm.iter_result(Value::UNDEFINED, true)) };
    let value = match state.kind {
        0 => k,
        1 => v,
        2 => Value::obj(vm.new_array(vec![k, v])),
        _ => Value::obj(vm.new_array(vec![k, k])),
    };
    Ok(vm.iter_result(value, false))
}

fn map_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    iter_next(vm, this, true)
}

fn set_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    iter_next(vm, this, false)
}

// ---- WeakMap and WeakSet ----

fn weak_map_get(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get(vm, this, args, Kind::WeakMap)
}
fn weak_map_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_set(vm, this, arg(args, 0), arg(args, 1), Kind::WeakMap, "set")
}
fn weak_map_has(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_has(vm, this, args, Kind::WeakMap)
}
fn weak_map_delete(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_delete(vm, this, args, Kind::WeakMap)
}
fn weak_map_get_or_insert(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get_or_insert(vm, this, args, Kind::WeakMap)
}
fn weak_map_get_or_insert_computed(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_get_or_insert_computed(vm, this, args, Kind::WeakMap)
}
fn weak_set_add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_set(vm, this, arg(args, 0), Value::UNDEFINED, Kind::WeakSet, "add")
}
fn weak_set_has(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_has(vm, this, args, Kind::WeakSet)
}
fn weak_set_delete(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    coll_delete(vm, this, args, Kind::WeakSet)
}

// ---- WeakRef ----

fn weak_ref_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor WeakRef requires 'new'");
    }
    let target = arg(args, 0);
    if !can_be_held_weakly(vm, target) {
        return vm.type_err("WeakRef: the target must be an object or a symbol that is not registered");
    }
    let proto = vm.realm.intrinsics["WeakRefPrototype"];
    let r = vm.create_from_ctor(nt, proto, ObjectKind::WeakRef(target))?;
    vm.keep_during_job(target);
    Ok(Value::obj(r))
}

fn weak_ref_deref(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::WeakRef(v)) => {
            let v = *v;
            // A target that a script saw stays until the current job ends.
            vm.keep_during_job(v);
            Ok(v)
        }
        _ => vm.type_err("WeakRef.prototype.deref called on incompatible receiver"),
    }
}

// ---- FinalizationRegistry ----

fn fin_reg_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor FinalizationRegistry requires 'new'");
    }
    let callback = callback(vm, arg(args, 0))?;
    let proto = vm.realm.intrinsics["FinalizationRegistryPrototype"];
    let kind = ObjectKind::FinalizationRegistry(Box::new(FinRegData { callback, cells: Vec::new(), cleanup: Default::default(), job_queued: false }));
    Ok(Value::obj(vm.create_from_ctor(nt, proto, kind)?))
}

fn this_fin_reg(vm: &mut Vm, this: Value, method: &str) -> JsResult<ObjId> {
    match this.as_obj() {
        Some(o) if matches!(vm.heap.obj(o).kind, ObjectKind::FinalizationRegistry(_)) => Ok(o),
        _ => vm.type_err(&format!("FinalizationRegistry.prototype.{method} called on incompatible receiver")),
    }
}

fn fin_reg_register(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_fin_reg(vm, this, "register")?;
    let (target, held, mut token) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !can_be_held_weakly(vm, target) {
        return vm.type_err("FinalizationRegistry.prototype.register: invalid target");
    }
    if vm.same_value(target, held) {
        return vm.type_err("FinalizationRegistry.prototype.register: the target and the held value must not be the same");
    }
    if !can_be_held_weakly(vm, token) {
        if !token.is_undefined() {
            return vm.type_err("FinalizationRegistry.prototype.register: invalid unregister token");
        }
        token = Value::EMPTY;
    }
    let room = vm.heap.room();
    let mut grown = 0;
    if let ObjectKind::FinalizationRegistry(r) = &mut vm.heap.obj_mut(o).kind {
        if r.cells.len() == r.cells.capacity() {
            grown = crate::heap::grow_vec(&mut r.cells, room);
        }
        r.cells.push((target, held, token));
    }
    vm.heap.charge(grown);
    Ok(Value::UNDEFINED)
}

fn fin_reg_unregister(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = this_fin_reg(vm, this, "unregister")?;
    let token = arg(args, 0);
    if !can_be_held_weakly(vm, token) {
        return vm.type_err("FinalizationRegistry.prototype.unregister: invalid unregister token");
    }
    let mut removed = false;
    if let ObjectKind::FinalizationRegistry(r) = &mut vm.heap.obj_mut(o).kind {
        let before = r.cells.len();
        r.cells.retain(|c| c.2 != token);
        removed = r.cells.len() != before;
    }
    Ok(Value::bool(removed))
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let op = Value::obj(vm.realm.object_proto);
    let ip = Value::obj(vm.realm.iterator_proto);
    let (sym_iterator, sym_tag, sym_species) = (vm.realm.sym_iterator, vm.realm.sym_to_string_tag, vm.realm.sym_species);
    let proto = |vm: &mut Vm, parent: Value, name: &'static str, tag: &str| -> ObjId {
        let p = vm.heap.alloc_object(parent, ObjectKind::Ordinary);
        vm.realm.intrinsics.insert(name, p);
        let tag = vm.str(tag);
        vm.heap.add_prop(p, PropKey::Symbol(sym_tag), CONFIGURABLE, tag, Value::UNDEFINED);
        p
    };
    let map_proto = proto(vm, op, "MapPrototype", "Map");
    let set_proto = proto(vm, op, "SetPrototype", "Set");
    let weak_map_proto = proto(vm, op, "WeakMapPrototype", "WeakMap");
    let weak_set_proto = proto(vm, op, "WeakSetPrototype", "WeakSet");
    let weak_ref_proto = proto(vm, op, "WeakRefPrototype", "WeakRef");
    let fin_reg_proto = proto(vm, op, "FinalizationRegistryPrototype", "FinalizationRegistry");
    let map_iter_proto = proto(vm, ip, "MapIteratorPrototype", "Map Iterator");
    let set_iter_proto = proto(vm, ip, "SetIteratorPrototype", "Set Iterator");
    let species = |vm: &mut Vm, ctor: ObjId| {
        let f = Value::obj(vm.make_native("get [Symbol.species]", 0, species_get, false));
        vm.heap.add_prop(ctor, PropKey::Symbol(sym_species), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);
    };

    // Map.
    let ctor = vm.make_ctor("Map", 0, map_ctor, map_proto);
    species(vm, ctor);
    vm.method(ctor, "groupBy", 2, map_group_by);
    let methods: [(&str, u32, NativeFn); 10] = [
        ("get", 1, map_get),
        ("set", 2, map_set),
        ("has", 1, map_has),
        ("delete", 1, map_delete),
        ("clear", 0, map_clear),
        ("forEach", 1, map_for_each),
        ("getOrInsert", 2, map_get_or_insert),
        ("getOrInsertComputed", 2, map_get_or_insert_computed),
        ("keys", 0, map_keys),
        ("values", 0, map_values),
    ];
    for (name, len, f) in methods {
        vm.method(map_proto, name, len, f);
    }
    vm.getter(map_proto, "size", map_size);
    let entries = vm.method_now(map_proto, "entries", 0, map_entries);
    vm.heap.add_prop(map_proto, PropKey::Symbol(sym_iterator), WC, entries, Value::UNDEFINED);

    // Set.
    let ctor = vm.make_ctor("Set", 0, set_ctor, set_proto);
    species(vm, ctor);
    let methods: [(&str, u32, NativeFn); 13] = [
        ("add", 1, set_add),
        ("has", 1, set_has),
        ("delete", 1, set_delete),
        ("clear", 0, set_clear),
        ("forEach", 1, set_for_each),
        ("entries", 0, set_entries),
        ("union", 1, set_union),
        ("intersection", 1, set_intersection),
        ("difference", 1, set_difference),
        ("symmetricDifference", 1, set_symmetric_difference),
        ("isSubsetOf", 1, set_is_subset_of),
        ("isSupersetOf", 1, set_is_superset_of),
        ("isDisjointFrom", 1, set_is_disjoint_from),
    ];
    for (name, len, f) in methods {
        vm.method(set_proto, name, len, f);
    }
    vm.getter(set_proto, "size", set_size);
    // `keys` and `[Symbol.iterator]` are the same function object as `values`.
    let values = vm.method_now(set_proto, "values", 0, set_values);
    vm.data(set_proto, "keys", values, WC);
    vm.heap.add_prop(set_proto, PropKey::Symbol(sym_iterator), WC, values, Value::UNDEFINED);

    // The iterators.
    vm.method(map_iter_proto, "next", 0, map_iter_next);
    vm.method(set_iter_proto, "next", 0, set_iter_next);

    // WeakMap and WeakSet.
    vm.make_ctor("WeakMap", 0, weak_map_ctor, weak_map_proto);
    let methods: [(&str, u32, NativeFn); 6] = [
        ("get", 1, weak_map_get),
        ("set", 2, weak_map_set),
        ("has", 1, weak_map_has),
        ("delete", 1, weak_map_delete),
        ("getOrInsert", 2, weak_map_get_or_insert),
        ("getOrInsertComputed", 2, weak_map_get_or_insert_computed),
    ];
    for (name, len, f) in methods {
        vm.method(weak_map_proto, name, len, f);
    }
    vm.make_ctor("WeakSet", 0, weak_set_ctor, weak_set_proto);
    vm.method(weak_set_proto, "add", 1, weak_set_add);
    vm.method(weak_set_proto, "has", 1, weak_set_has);
    vm.method(weak_set_proto, "delete", 1, weak_set_delete);

    // WeakRef and FinalizationRegistry.
    vm.make_ctor("WeakRef", 1, weak_ref_ctor, weak_ref_proto);
    vm.method(weak_ref_proto, "deref", 0, weak_ref_deref);
    vm.make_ctor("FinalizationRegistry", 1, fin_reg_ctor, fin_reg_proto);
    vm.method(fin_reg_proto, "register", 2, fin_reg_register);
    vm.method(fin_reg_proto, "unregister", 1, fin_reg_unregister);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(d: &MapData) -> Vec<i32> {
        d.iter().map(|(k, _)| k.as_int().unwrap()).collect()
    }

    #[test]
    fn keeps_insertion_order_and_same_value_zero() {
        let mut h = Heap::new();
        let mut d = MapData::new();
        for i in [3, 1, 2] {
            d.insert(&h, Value::int(i), Value::int(i * 10));
        }
        d.insert(&h, Value::int(1), Value::int(11));
        assert_eq!(keys(&d), [3, 1, 2]);
        assert_eq!(d.get(&h, Value::int(1)), Some(Value::int(11)));
        d.insert(&h, Value::num(-0.0), Value::TRUE);
        assert_eq!(d.get(&h, Value::ZERO), Some(Value::TRUE));
        d.insert(&h, Value::NAN, Value::TRUE);
        assert!(d.has(&h, Value::num(f64::NAN)));
        let (a, b) = (h.str_from("key"), h.str_from("key"));
        d.insert(&h, a, Value::int(7));
        assert_eq!(d.get(&h, b), Some(Value::int(7)));
        assert_eq!(d.len(), 6);
    }

    #[test]
    fn many_entries_with_deletes() {
        let h = Heap::new();
        let mut d = MapData::new();
        for i in 0..1000 {
            d.insert(&h, Value::int(i), Value::int(i));
        }
        for i in (0..1000).filter(|i| i % 3 != 0) {
            assert!(d.remove(&h, Value::int(i)));
        }
        assert_eq!(d.len(), 334);
        for i in 0..1000 {
            assert_eq!(d.has(&h, Value::int(i)), i % 3 == 0);
        }
        assert_eq!(keys(&d), (0..1000).filter(|i| i % 3 == 0).collect::<Vec<_>>());
    }

    #[test]
    fn cursor_continues_after_compaction_and_clear() {
        let h = Heap::new();
        let mut d = MapData::new();
        for i in 0..100 {
            d.insert(&h, Value::int(i), Value::UNDEFINED);
        }
        let mut c = Cursor::default();
        for i in 0..50 {
            assert_eq!(d.next(&mut c).unwrap().0, Value::int(i));
        }
        // These deletions cause a compaction.
        for i in 0..90 {
            d.remove(&h, Value::int(i));
        }
        assert_eq!(d.next(&mut c).unwrap().0, Value::int(90));
        d.clear();
        d.insert(&h, Value::int(500), Value::UNDEFINED);
        assert_eq!(d.next(&mut c).unwrap().0, Value::int(500));
        assert!(d.next(&mut c).is_none());
        d.insert(&h, Value::int(501), Value::UNDEFINED);
        assert_eq!(d.next(&mut c).unwrap().0, Value::int(501));
    }

    #[test]
    fn weak_map_entry_goes_when_its_key_goes() {
        let mut vm = Vm::new();
        vm.eval_source("var wm = new WeakMap(); var keep = {}; wm.set(keep, {}); (function () { var k = {}; wm.set(k, k); })();", false).unwrap();
        vm.gc();
        let k = vm.key("wm");
        let wm = vm.get(vm.realm.global, k, Value::UNDEFINED).unwrap().as_obj().unwrap();
        assert_eq!(data(&vm.heap, wm).len(), 1);
    }
}
