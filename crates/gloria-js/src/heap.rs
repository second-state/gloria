//! Heap: the areas for objects, strings, and boxes; the shape table; the intern table for property names; the symbol table; GC.
//! See docs/js-engine-design.md, sections 2 and 3.

use std::any::Any;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::builtins::arraybuffer::{BufferData, ViewData};
use crate::builtins::collections::{CollIter, FinRegData, MapData};
use crate::builtins::disposable::DisposableData;
use crate::builtins::iterator::IterHelperData;
use crate::bytecode::FunctionProto;
use crate::dict::Dict;
use crate::bigint::BigInt;
use crate::value::{BigId, CellId, ObjId, StrId, SymId, Value};

/// An interned property name. One string has only one `Atom`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Atom(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ShapeId(pub u32);

/// The key of a property. A string that can be an array index (`"0"` to `"4294967294"`) is always an `Index`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PropKey {
    Atom(Atom),
    Index(u32),
    Symbol(SymId),
}

pub const WRITABLE: u8 = 1;
pub const ENUMERABLE: u8 = 2;
pub const CONFIGURABLE: u8 = 4;
pub const ACCESSOR: u8 = 8;
pub const WEC: u8 = WRITABLE | ENUMERABLE | CONFIGURABLE;
/// The attributes for built-in methods: writable, configurable, not enumerable.
pub const WC: u8 = WRITABLE | CONFIGURABLE;

/// A fast hash function for the integer keys of the engine: property keys and prototype values.
/// The hash function of the standard library resists attacks, but it costs more than a property lookup.
/// The keys here are numbers that the engine gives (atoms, symbols) or array indexes. The multiplication moves
/// the input bits up, and `finish` moves the high bits down to the bits that select a bucket.
#[derive(Default, Clone, Copy)]
pub struct FastHasher(u64);

impl FastHasher {
    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.add(*b as u64);
        }
    }
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }
    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.add(v as u64);
    }
    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
}

/// A hash map with `FastHasher`.
pub type FastMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<FastHasher>>;

/// See `Tracer::long`.
const LONG_PART: usize = 4096;

/// The number of slots in one block of an area, as a shift.
const CHUNK_SHIFT: usize = 10;
const CHUNK: usize = 1 << CHUNK_SHIFT;

/// One block of slots.
type Chunk<T> = Box<[Option<T>; CHUNK]>;

/// One area: the slots for one kind of item, with mark bits and a free list. A reference is the index of a
/// slot. The slots are in blocks of `CHUNK` slots. An item does not move. A full collection frees a block
/// that got no item after the collection before it, thus the memory of an area becomes small again after
/// many items died, also when some items with a high index stay. A block that the script fills again after
/// each collection keeps its memory.
pub struct Arena<T> {
    /// The blocks. `None` is a block without items: its slots are free, and the block has no memory.
    chunks: Vec<Option<Chunk<T>>>,
    /// The number of blocks that have memory.
    held: usize,
    /// One byte for each slot of `chunks`.
    marks: Vec<u8>,
    /// The number of slots that were in use at some time: each index below it is an item or is in `free`.
    len: usize,
    free: Vec<u32>,
    /// The items that were allocated after the last full collection, in the order of allocation.
    /// A `GcMark` is a length of this list. See `Heap::collect_young`.
    young: Vec<u32>,
    /// The largest value that `len` had.
    peak: usize,
}

/// An item is live: the mark phase reached it.
const MARKED: u8 = 1;
/// A collection of the young items can free this item.
const CANDIDATE: u8 = 2;
/// The slot has an item.
const USED: u8 = 4;

impl<T> Arena<T> {
    fn new() -> Self {
        Arena { chunks: Vec::new(), held: 0, marks: Vec::new(), len: 0, free: Vec::new(), young: Vec::new(), peak: 0 }
    }
    /// The bytes of one slot: the item and its mark.
    const SLOT: usize = std::mem::size_of::<Option<T>>() + 1;
    /// The bytes of the blocks that have memory. The lists of the free slots and of the young items are not
    /// in the count.
    fn slot_bytes(&self) -> usize {
        self.held * CHUNK * Self::SLOT
    }
    /// Give memory to the block of the slot `i`, and put `item` into the slot.
    #[cold]
    #[inline(never)]
    fn alloc_in_new_chunk(&mut self, i: usize, item: T) {
        let c = i >> CHUNK_SHIFT;
        if c == self.chunks.len() {
            self.chunks.push(None);
            self.marks.resize((c + 1) * CHUNK, 0);
        }
        let mut slots: Vec<Option<T>> = Vec::with_capacity(CHUNK);
        slots.resize_with(CHUNK, || None);
        let chunk: Chunk<T> = match slots.into_boxed_slice().try_into() {
            Ok(chunk) => chunk,
            Err(_) => unreachable!("the vector has CHUNK items"),
        };
        let chunk = self.chunks[c].insert(chunk);
        chunk[i & (CHUNK - 1)] = Some(item);
        self.held += 1;
    }
    fn alloc(&mut self, item: T) -> u32 {
        let i = match self.free.pop() {
            Some(i) => i as usize,
            None => {
                self.len += 1;
                self.len - 1
            }
        };
        match self.chunks.get_mut(i >> CHUNK_SHIFT) {
            Some(Some(chunk)) => chunk[i & (CHUNK - 1)] = Some(item),
            _ => self.alloc_in_new_chunk(i, item),
        }
        self.marks[i] = USED;
        self.young.push(i as u32);
        i as u32
    }
    /// Call `f` for each item.
    fn for_each_mut(&mut self, mut f: impl FnMut(&mut T)) {
        for i in 0..self.len {
            if self.marks[i] & USED != 0 {
                f(self.get_mut(i as u32));
            }
        }
    }
    #[inline]
    fn slot(&self, i: u32) -> Option<&T> {
        self.chunks.get(i as usize >> CHUNK_SHIFT)?.as_ref()?[i as usize & (CHUNK - 1)].as_ref()
    }
    #[inline]
    fn get(&self, i: u32) -> &T {
        self.slot(i).expect("reference to a collected slot")
    }
    #[inline]
    fn get_mut(&mut self, i: u32) -> &mut T {
        let chunk = self.chunks.get_mut(i as usize >> CHUNK_SHIFT).and_then(Option::as_mut);
        chunk.and_then(|c| c[i as usize & (CHUNK - 1)].as_mut()).expect("reference to a collected slot")
    }
    /// Mark. Return whether it was not marked before (and the slot is live).
    #[inline]
    fn mark(&mut self, i: u32) -> bool {
        match self.marks.get_mut(i as usize) {
            Some(m) if *m & (MARKED | USED) == USED => {
                *m |= MARKED;
                true
            }
            _ => false,
        }
    }
    #[inline]
    fn is_marked(&self, i: u32) -> bool {
        self.marks[i as usize] & MARKED != 0
    }
    /// Start a collection. With `from`, only the items of `young[from..]` are candidates: the collection must
    /// keep each other live item. If `keep` is true, the item refers to nothing: mark it, and call `f` for it.
    /// If `keep` is false, the mark phase gets the other items in parts from `next_old`.
    /// Without `from`, all items are candidates.
    fn begin(&mut self, from: Option<usize>, keep: bool, mut f: impl FnMut(u32, &T)) {
        let Some(from) = from else {
            self.young.clear();
            return;
        };
        for i in &self.young[from..] {
            self.marks[*i as usize] |= CANDIDATE;
        }
        if !keep {
            return;
        }
        for (c, chunk) in self.chunks.iter().enumerate() {
            let Some(chunk) = chunk else { continue };
            let marks = &mut self.marks[c << CHUNK_SHIFT..(c + 1) << CHUNK_SHIFT];
            for (k, item) in chunk.iter().enumerate() {
                if marks[k] == USED {
                    if let Some(item) = item {
                        f(((c << CHUNK_SHIFT) + k) as u32, item);
                        marks[k] |= MARKED;
                    }
                }
            }
        }
    }
    /// A collection of the young items: put the next items that are not candidates and that the mark phase
    /// did not reach into `out`. Each of them is a root. `at` is the position in the area. The function looks
    /// at `LONG_PART` slots: the work list of the mark phase stays small. Return false at the end of the area.
    fn next_old(&self, at: &mut usize, out: &mut Vec<Value>, value: fn(u32) -> Value) -> bool {
        let end = (*at + LONG_PART).min(self.len);
        out.extend((*at..end).filter(|i| self.marks[*i] == USED).map(|i| value(i as u32)));
        *at = end;
        end < self.len
    }
    /// Free the items that the mark phase did not reach. `dead` gets each freed item.
    /// A full collection (`from` is `None`) also frees each block that had no item before the collection
    /// (see `Arena`), and it puts the free list in order: the next allocation uses the lowest free slot. Thus
    /// the items go to the low blocks, and the high blocks become empty.
    fn sweep(&mut self, from: Option<usize>, mut dead: impl FnMut(&T)) -> usize {
        if let Some(from) = from {
            // A freed item leaves the list. Thus an index is in the list one time at most.
            let marks = &self.marks;
            let mut at = 0;
            self.young.retain(|i| {
                at += 1;
                at <= from || marks[*i as usize] & MARKED != 0
            });
        }
        let full = from.is_none();
        let mut freed = 0;
        for (c, slot) in self.chunks.iter_mut().enumerate() {
            let Some(chunk) = slot else { continue };
            let marks = &mut self.marks[c << CHUNK_SHIFT..(c + 1) << CHUNK_SHIFT];
            let mut used = false;
            for (k, item) in chunk.iter_mut().enumerate() {
                if marks[k] & MARKED != 0 {
                    marks[k] = USED;
                    used = true;
                } else if marks[k] & USED != 0 {
                    marks[k] = 0;
                    if let Some(item) = item {
                        dead(item);
                    }
                    *item = None;
                    if !full {
                        self.free.push(((c << CHUNK_SHIFT) + k) as u32);
                    }
                    freed += 1;
                    used = true;
                }
            }
            if full && !used {
                *slot = None;
                self.held -= 1;
            }
        }
        if !full {
            return freed;
        }
        self.peak = self.peak.max(self.len);
        // The empty blocks at the end go away.
        while matches!(self.chunks.last(), Some(None)) {
            self.chunks.pop();
        }
        self.len = self.len.min(self.chunks.len() << CHUNK_SHIFT);
        self.marks.truncate(self.chunks.len() << CHUNK_SHIFT);
        // The free list, from the highest slot to the lowest: `pop` gives the lowest.
        self.free.clear();
        for i in (0..self.len).rev() {
            if self.marks[i] & USED == 0 {
                self.free.push(i as u32);
            }
        }
        // The two lists get items again at once. Make them small only after they were very large: a block
        // that the system allocator gets and frees in each cycle costs more memory than it saves.
        if self.free.capacity() > self.free.len() * 4 + (1 << 18) {
            self.free.shrink_to(self.free.len() * 2 + 1024);
        }
        if self.young.capacity() > 1 << 20 {
            self.young.shrink_to(1 << 16);
        }
        if self.marks.capacity() > self.marks.len() * 2 + 4096 {
            self.marks.shrink_to_fit();
            self.chunks.shrink_to_fit();
        }
        freed
    }
    /// Free each block that has no item now. Return whether a block went away.
    fn release_empty(&mut self) -> bool {
        let before = self.held;
        for (c, slot) in self.chunks.iter_mut().enumerate() {
            if slot.is_some() && self.marks[c << CHUNK_SHIFT..(c + 1) << CHUNK_SHIFT].iter().all(|m| *m & USED == 0) {
                *slot = None;
                self.held -= 1;
            }
        }
        self.held != before
    }
    pub fn live(&self) -> usize {
        self.len - self.free.len()
    }
    /// The largest number of slots that the area used. It is not less than the largest number of live items.
    pub fn capacity(&self) -> usize {
        self.peak.max(self.len)
    }
}

/// A point in the order of allocation. The heap gives it (`Heap::gc_mark`). A collection with a mark frees only
/// items that were allocated after the mark.
#[derive(Clone, Copy, Debug)]
pub struct GcMark {
    objects: usize,
    strings: usize,
    cells: usize,
    bigints: usize,
    symbols: usize,
    /// The value of `Heap::allocated` at the mark.
    allocated: usize,
}

/// The bytes of memory for one unit of `Heap::allocated`, as a shift.
const UNIT_SHIFT: usize = 7;
/// The string length limit of the language, in code units.
pub const MAX_STR_LEN: usize = 1 << 29;
/// With a heap limit, one string holds at most this part of the limit.
const STR_PART: usize = 8;
/// With a heap limit, a collection is due after an allocated amount of one half of the free part of the
/// limit. The amount is not less than one half of this part of the limit, and not less than one half of
/// `RESERVE_MAX` bytes: a heap that is almost full does not collect after each small allocation.
const RESERVE_PART: usize = 16;
const RESERVE_MAX: usize = 2 << 20;
/// The estimate for one entry of a hash table of the standard library with a key and a value of 8 bytes each.
const TABLE_ENTRY: usize = 24;
/// Without a heap limit, a block of this size or more makes a collection due earlier (`Heap::charge`).
const LARGE_BLOCK: usize = 1024;
/// The estimate for the block header of the system allocator.
const BLOCK: usize = 16;

const ASCII_BUF: usize = 40;

/// The code units of a short ASCII string, in a buffer of the caller. The built-ins look up their property
/// names with a Rust string many times: this needs no allocation.
fn ascii_units<'a>(s: &str, buf: &'a mut [u16; ASCII_BUF]) -> Option<&'a [u16]> {
    if s.len() > ASCII_BUF || !s.is_ascii() {
        return None;
    }
    for (d, b) in buf.iter_mut().zip(s.bytes()) {
        *d = b as u16;
    }
    Some(&buf[..s.len()])
}

pub struct JsString {
    /// The code units. Not set while the string is a rope.
    data: std::cell::OnceCell<Rc<[u16]>>,
    /// A rope: the string is the two strings one after the other. `Heap::concat_str` makes a rope, thus a loop
    /// that adds to the end of a string does not copy the string in each step. `Heap::str_data` makes the code
    /// units at the first use and then clears this field.
    rope: std::cell::Cell<Option<(StrId, StrId)>>,
    /// The number of code units.
    len: usize,
    /// After this string is used as a property key, store its key here.
    pub key: Option<PropKey>,
}

pub struct SymbolData {
    pub description: Option<Rc<[u16]>>,
}

/// The data that the host puts in the heap. See "Host object interface" in section 2 of the design.
pub trait HostObject: Any {
    /// GC calls this when it marks. Report each value that this object references to `tracer`.
    fn trace(&self, tracer: &mut Tracer);
    /// The exotic behavior of the object. The default is none: an ordinary object with host data.
    fn hooks(&self) -> Option<&'static crate::host::HostHooks> {
        None
    }
    /// The function of a call of the object, if the object has the `[[IsHTMLDDA]]` slot (`document.all`). The `this` value
    /// of the call is the object. `Vm::new_html_dda` makes such an object.
    fn html_dda(&self) -> Option<crate::NativeFn> {
        None
    }
    /// The bytes of memory that the object holds outside of the heap of the engine: its own size and the
    /// blocks that it owns. The engine adds them to the bytes of the heap (`Vm::heap_bytes`) when it makes the
    /// object and in each collection. An estimate is sufficient, but it must not be much less than the truth:
    /// the heap limit can only stop what the count shows. The default is 0.
    fn heap_size(&self) -> usize {
        0
    }
}

/// The work list for marking.
pub struct Tracer {
    pub(crate) work: Vec<Value>,
    /// The work list of the account that the mark phase does not examine now (`Heap::guest_realms`).
    parked: Vec<Value>,
    /// The arrays with many elements, and the index of the next element that goes into the work list. The
    /// work list gets `LONG_PART` elements in one step. Thus an array with millions of elements does not make
    /// a work list of the same size: a collection must not need much memory when the heap is full.
    long: Vec<(ObjId, usize)>,
    /// The WeakMap and WeakSet objects that the mark phase found. Their entries are ephemerons.
    pub(crate) weak: Vec<ObjId>,
    /// The WeakRef and FinalizationRegistry objects that the mark phase found.
    pub(crate) weak_refs: Vec<ObjId>,
    /// For each shape: the mark phase examined its keys.
    shapes_seen: Vec<bool>,
    /// For each realm id: the mark phase found an object of that realm, or a ShadowRealm object for it.
    realms_seen: Vec<bool>,
    /// The realms that the mark phase found and whose own roots are not in the work list yet.
    new_realms: Vec<u16>,
}

impl Tracer {
    pub fn mark(&mut self, v: Value) {
        self.work.push(v);
    }

    #[inline]
    fn see_realm(&mut self, id: u16) {
        let i = id as usize;
        if i >= self.realms_seen.len() {
            self.realms_seen.resize(i + 1, false);
        }
        if !self.realms_seen[i] {
            self.realms_seen[i] = true;
            self.new_realms.push(id);
        }
    }
}

pub type NativeFn = fn(&mut crate::interp::Vm, Value, &[Value]) -> Result<Value, Value>;

pub struct Closure {
    pub proto: Rc<FunctionProto>,
    pub upvalues: Rc<[CellId]>,
    /// The `[[HomeObject]]` of a method. Used for `super.x`.
    pub home: Value,
    /// The constructor of a class: the initializer function of the fields (`undefined` if there is none).
    pub fields: Value,
}

pub struct ArrayData {
    /// Elements stored in sequence. A hole is `Value::EMPTY`.
    pub elems: Vec<Value>,
    /// `length`. When the array is sparse, it is larger than `elems.len()`.
    pub length: u32,
    pub length_writable: bool,
}

/// Make space for one more item in a vector that is full. A vector grows to twice its size. If a large
/// vector does not fit below the heap limit after that step (`room` is the free part of the limit), it grows
/// by one sixteenth: the count passes the limit by a small step, and the next safepoint ends the task.
/// Return the bytes by which the block grew.
#[cold]
#[inline(never)]
pub(crate) fn grow_vec<T>(v: &mut Vec<T>, room: usize) -> usize {
    let size = std::mem::size_of::<T>();
    let before = v.capacity();
    if before * size >= 1 << 16 && before * size > room {
        v.reserve_exact((before / 16).max(16));
    } else {
        v.reserve(1);
    }
    (v.capacity() - before) * size
}

/// Make space in a vector for `len` items. The rule is the rule of `grow_vec`. Return the bytes by which the
/// block grew.
pub(crate) fn grow_vec_to<T>(v: &mut Vec<T>, len: usize, room: usize) -> usize {
    let size = std::mem::size_of::<T>();
    let before = v.capacity();
    if len <= before {
        return 0;
    }
    if len * size >= 1 << 16 && len.max(before * 2).saturating_sub(before) * size > room {
        v.reserve_exact(len + len / 16 - v.len());
    } else {
        v.reserve(len - v.len());
    }
    (v.capacity() - before) * size
}

impl ArrayData {
    /// Add an element at the end of `elems`. `room` is `Heap::room`. Return the bytes by which the block of
    /// the elements grew: the caller gives them to `Heap::charge`.
    #[inline]
    pub fn push(&mut self, v: Value, room: usize) -> usize {
        let grown = if self.elems.len() == self.elems.capacity() { grow_vec(&mut self.elems, room) } else { 0 };
        self.elems.push(v);
        grown
    }
}

/// The state of for-in: the list of keys and the index of the current key.
pub struct ForInState {
    pub object: Value,
    pub keys: Vec<PropKey>,
    pub pos: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenStatus {
    /// The first step has not run yet.
    Start,
    /// Stopped at a `yield`.
    Yielded,
    Running,
    Done,
}

/// A saved frame: when a generator is stopped, its registers are stored here.
pub struct SavedFrame {
    pub proto: Rc<FunctionProto>,
    pub func: Option<ObjId>,
    pub upvalues: Rc<[CellId]>,
    pub pc: usize,
    pub this: Value,
    pub new_target: Value,
    pub args: Vec<Value>,
    pub regs: Vec<Value>,
    /// The exception handlers that are still open in this frame: (where to jump, which register gets the exception).
    pub handlers: Vec<(u32, u16)>,
    /// When stopped at a `yield`, the register that gets the resumed value.
    pub resume_dst: Option<u16>,
}

pub struct GenState {
    pub status: GenStatus,
    pub frame: Option<Box<SavedFrame>>,
    /// The last value that was yielded is already a result object (`yield*`).
    /// The kind of the last yield: 0 yield, 1 yield of a result object, 2 await.
    pub yield_kind: u8,
    /// The promise of the call, if this is the frame of an async function.
    pub promise: Option<ObjId>,
}

#[derive(Clone, Copy)]
pub struct PromiseReaction {
    /// The capability of the derived promise: (promise, resolve, reject). `None` for `await`.
    pub cap: Option<(Value, Value, Value)>,
    pub is_reject: bool,
    /// `undefined` means "pass the value on".
    pub handler: Value,
}

pub struct AsyncGenData {
    /// The hidden generator object that holds the suspended frame.
    pub inner: ObjId,
    /// 0 suspended at start, 1 suspended at a yield, 2 executing, 3 awaiting a return, 4 completed.
    pub state: u8,
    /// The requests: (mode, value, promise capability).
    pub queue: std::collections::VecDeque<(i32, Value, (Value, Value, Value))>,
}

pub struct PromiseData {
    /// 0 is pending, 1 is fulfilled, 2 is rejected.
    pub state: u8,
    pub result: Value,
    pub fulfill: Vec<PromiseReaction>,
    pub reject: Vec<PromiseReaction>,
    pub handled: bool,
}

impl PromiseReaction {
    pub fn trace(&self, out: &mut Vec<Value>) {
        if let Some((p, a, b)) = self.cap {
            out.extend([p, a, b]);
        }
        out.push(self.handler);
    }
}

pub enum ObjectKind {
    Generator(Box<GenState>),
    Ordinary,
    Array(ArrayData),
    Closure(Closure),
    Native { func: NativeFn, ctor: bool },
    /// A native function with captured values. The function reads them through `Vm::callee_data`.
    NativeClosure { func: NativeFn, data: Vec<Value> },
    /// The source of functions that the engine makes at the first read (`later.rs`). No code can reach it.
    Later(Box<crate::later::LaterSource>),
    Promise(Box<PromiseData>),
    AsyncGenerator(Box<AsyncGenData>),
    /// An async iterator that wraps a sync iterator: the iterator and its next method.
    AsyncFromSyncIter { iter: Value, next: Value },
    Bound { target: Value, this: Value, args: Vec<Value> },
    /// An Error object, with the calls that were active when the engine made it.
    Error(Option<Box<crate::bytecode::ErrorData>>),
    Boolean(bool),
    Number(f64),
    /// A Date object: the time value in milliseconds since the epoch, or NaN.
    Date(f64),
    String(StrId),
    Symbol(SymId),
    /// A BigInt wrapper object.
    BigInt(BigId),
    Arguments,
    /// The arguments object of a sloppy function with simple parameters. Item `i` is the box of the parameter
    /// that element `i` shares its value with, or `None` when the element is not connected.
    MappedArguments(Vec<Option<CellId>>),
    ForIn(Box<ForInState>),
    /// Array iterator: the array, the current index, the kind (0 keys, 1 values, 2 keys and values).
    ArrayIter { target: Value, index: u32, kind: u8 },
    /// String iterator: the string, the index of the current code unit.
    StringIter { target: Value, index: u32 },
    Host(Box<dyn HostObject>),
    Map(Box<MapData>),
    Set(Box<MapData>),
    /// The GC holds the keys weakly. See `Heap::collect`.
    WeakMap(Box<MapData>),
    WeakSet(Box<MapData>),
    MapIter(CollIter),
    SetIter(CollIter),
    /// The GC does not trace the target. It sets the target to `undefined` when it collects the target.
    WeakRef(Value),
    /// The GC holds the targets and the unregister tokens weakly. See `Heap::collect`.
    FinalizationRegistry(Box<FinRegData>),
    /// A proxy. After revocation, `target` and `handler` are `null`. `callable` and `ctor` are the state of the target at creation.
    Proxy { target: Value, handler: Value, callable: bool, ctor: bool },
    /// An iterator helper, or the object that `Iterator.from` makes.
    IterHelper(Box<IterHelperData>),
    /// A DisposableStack or an AsyncDisposableStack.
    DisposableStack(Box<DisposableData>),
    /// An ArrayBuffer or a SharedArrayBuffer. The object owns the bytes.
    ArrayBuffer(Box<BufferData>),
    /// A typed array. It holds the buffer object.
    TypedArray(ViewData),
    DataView(ViewData),
    /// A RegExp object. It holds no heap values.
    RegExp(Box<crate::builtins::regexp::RegExpData>),
    /// %RegExpStringIterator%: the RegExp object, the string, and the flags of the iteration.
    RegExpStringIter { regexp: Value, string: Value, global: bool, unicode: bool, done: bool },
    /// A module namespace object: the export names in code unit order, and the box of each binding.
    /// `deferred` is the index of the module record if this is a deferred namespace object (`import defer`).
    /// The exports of a deferred namespace object do not include `then`.
    Namespace { exports: Vec<(PropKey, CellId)>, deferred: Option<u32> },
    /// A module source object (`import source`). It holds the class name that `Symbol.toStringTag` gives.
    ModuleSource(Box<str>),
    /// A Temporal object. It holds no heap values.
    Temporal(Box<crate::builtins::temporal::TemporalData>),
    /// An object with the `[[IsHTMLDDA]]` slot (Annex B.3.6), such as `document.all`. `typeof` gives "undefined",
    /// ToBoolean gives false, and the object is loosely equal to `null` and `undefined`. A call returns `null`.
    HtmlDda,
    /// A ShadowRealm object: the id of its realm.
    ShadowRealm(u16),
    /// The object that `JSON.rawJSON` makes. Its `rawJSON` property holds the text.
    RawJson,
    /// An object of ECMA-402: `Intl.Locale`, a service object, or a helper object of a service.
    Intl(Box<crate::builtins::intl::IntlObject>),
    /// An object of the WebAssembly API.
    Wasm(Box<crate::wasm::WasmObject>),
}

/// A private element of an object (`#x`). The key is the private name of one class evaluation.
#[derive(Clone, Copy)]
pub enum PrivateElement {
    Field(Value),
    Method(Value),
    Accessor(Value, Value),
}

/// The object is, or was, the prototype of an object. A change of its properties can make an inline cache
/// wrong, thus such a change starts a new epoch (`Heap::epoch`).
pub const MARK_PROTO: u8 = 1;
/// The object is a guarded object that has no kept copy: no code that is not trusted changed it.
/// See docs/js-engine-design.md, section 2c.
pub const MARK_GUARD: u8 = 2;
/// The object is a guarded object that has a kept copy (`Heap::kept`).
pub const MARK_KEPT: u8 = 4;
/// The object is the error of a trap of WebAssembly. No handler of a module catches it, also if it went through a
/// function of a script.
pub const MARK_TRAP: u8 = 8;

pub struct Object {
    pub shape: ShapeId,
    pub slots: Vec<Value>,
    pub extensible: bool,
    /// The realm that was current when the object was made. For a function, it is the realm of the function.
    /// The field uses bytes that were padding before.
    pub realm: u16,
    /// `MARK_PROTO`, `MARK_GUARD`, `MARK_KEPT`, and `MARK_TRAP`. The field uses a byte that was padding before.
    pub marks: u8,
    pub kind: ObjectKind,
    /// Private elements. They are not properties: no shape, no prototype chain, no proxy trap.
    pub private: PrivateList,
}

/// The private elements of an object. Most objects have none: the list is one pointer then.
#[derive(Default)]
#[allow(clippy::box_collection)]
pub struct PrivateList(Option<Box<Vec<(SymId, PrivateElement)>>>);

impl std::ops::Deref for PrivateList {
    type Target = [(SymId, PrivateElement)];
    #[inline]
    fn deref(&self) -> &[(SymId, PrivateElement)] {
        self.0.as_ref().map_or(&[], |l| &l[..])
    }
}

impl std::ops::DerefMut for PrivateList {
    #[inline]
    fn deref_mut(&mut self) -> &mut [(SymId, PrivateElement)] {
        self.0.as_mut().map_or(&mut [], |l| &mut l[..])
    }
}

impl PrivateList {
    pub(crate) fn push(&mut self, e: (SymId, PrivateElement)) {
        self.0.get_or_insert_default().push(e);
    }

    /// The bytes of the list in the count of the heap.
    pub(crate) fn bytes(&self) -> usize {
        self.0.as_ref().map_or(0, |l| std::mem::size_of::<Vec<(SymId, PrivateElement)>>() + l.capacity() * std::mem::size_of::<(SymId, PrivateElement)>())
    }
}

/// The shapes that a shape gets with one more property. Most shapes have one: it needs no table.
#[derive(Default)]
enum Transitions {
    #[default]
    None,
    One((PropKey, u8), ShapeId),
    Many(Box<FastMap<(PropKey, u8), ShapeId>>),
}

impl Transitions {
    fn get(&self, k: (PropKey, u8)) -> Option<ShapeId> {
        match self {
            Transitions::One(key, id) if *key == k => Some(*id),
            Transitions::Many(m) => m.get(&k).copied(),
            _ => None,
        }
    }

    fn insert(&mut self, k: (PropKey, u8), id: ShapeId) {
        match self {
            Transitions::None => *self = Transitions::One(k, id),
            Transitions::One(key, old) => *self = Transitions::Many(Box::new([(*key, *old), (k, id)].into_iter().collect())),
            Transitions::Many(m) => {
                m.insert(k, id);
            }
        }
    }

    fn remove(&mut self, k: (PropKey, u8)) {
        match self {
            Transitions::One(key, _) if *key == k => *self = Transitions::None,
            Transitions::Many(m) => {
                m.remove(&k);
                if m.is_empty() {
                    *self = Transitions::None;
                }
            }
            _ => {}
        }
    }
}

pub struct Shape {
    pub parent: Option<ShapeId>,
    pub proto: Value,
    pub key: PropKey,
    pub flags: u8,
    /// The first slot of this property. An accessor uses two slots: the getter and the setter.
    pub slot: u32,
    /// The total number of slots that objects of this shape use.
    pub slot_count: u32,
    /// The number of properties.
    pub len: u32,
    transitions: Transitions,
    /// The lookup table of the properties (see `TABLE_STEP`).
    table: Option<Box<FastMap<PropKey, (u32, u8)>>>,
    pub dict: Option<Box<Dict>>,
    /// An inline cache holds this dictionary shape. A property that is removed or changed starts a new epoch.
    pub(crate) ic_cached: bool,
    /// A property with an index key is, or was, in the shape. The fast path that adds an element to an array uses it.
    pub(crate) has_index: bool,
}

impl Shape {
    /// The value in the place of a shape that a collection freed.
    fn free() -> Shape {
        Shape { parent: None, proto: Value::NULL, key: PropKey::Index(0), flags: 0, slot: 0, slot_count: 0, len: 0, transitions: Transitions::None, table: None, dict: None, ic_cached: false, has_index: false }
    }
}

/// The bytes of a shape in the count: the shape, and its lookup table. The entry in the table of the transitions
/// of its parent is in the count of the shape if the parent had a transition before (`SHAPE_ENTRY`). The dictionary of a dictionary shape counts for its object.
fn shape_bytes(s: &Shape) -> usize {
    std::mem::size_of::<Shape>() + s.table.as_ref().map_or(0, |t| t.capacity() * TABLE_ENTRY)
}

/// The bytes of the name of a script in the count: the text, the counters of the `Rc`, and the entry of
/// `Heap::script_names`.
fn name_bytes(n: &str) -> usize {
    n.len() + 16 + 24
}

/// Each shape whose number of properties is a multiple of this number has a lookup table. A lookup in another shape
/// reads its last properties one by one, then the table of the nearest parent that has one. A table in each shape
/// needed eight times the memory: the prototype objects of a realm have many properties, and each step of their
/// construction is a shape.
const TABLE_STEP: u32 = 8;
pub(crate) const DICT_MIN: u32 = 64;
/// The smallest length of a rope. A shorter result of a concatenation is a copy.
const ROPE_MIN: usize = 24;
/// The last value of `Heap::epoch`. See `Heap::new_epoch`. The values from `IC_ERA` up are the values of
/// `Heap::shape_era`, so that a cache entry cannot take an era for an epoch.
pub const IC_EPOCH_END: u32 = IC_ERA - 1;
/// The bit of the values of `Heap::shape_era` after the first collection that freed a shape.
pub const IC_ERA: u32 = 1 << 31;

/// A bit of `Heap::shape_info`: the bytes of the shape count for the guest account.
const SHAPE_GUEST: u8 = 1;
/// A bit of `Heap::shape_info`: the id of the shape is in `Heap::free_shapes`.
const SHAPE_FREE: u8 = 2;
/// A bit of `Heap::shape_info`: the shape is not the first transition of its parent, and the count has
/// `ENTRY_BYTES` for its entry in the table (`Transitions::Many`).
const SHAPE_ENTRY: u8 = 4;
const ENTRY_BYTES: usize = 2 * TABLE_ENTRY;

/// The guest account of a heap. Each realm is a realm of the host account or of the guest account
/// (`Heap::set_realm_guest`), and the realms of the guest account together hold at most `part` bytes.
/// The heap has no owner for each item. It knows the bytes of the guest account in two ways:
/// - Each full collection calculates them. An object has its realm. A string, a BigInt, a symbol, and a cell
///   belong to the account of the object that the mark phase found them from.
/// - Between two full collections, each byte that `Heap::bytes` grows by while a guest realm is current
///   is a byte of the guest account.
#[derive(Default)]
struct Guest {
    /// The limit of the guest account in bytes. `usize::MAX` means no limit.
    part: usize,
    /// For each realm id: the realm is a guest realm.
    realms: Vec<bool>,
    /// The current realm is a guest realm.
    current: bool,
    /// The bytes of the guest account when `Heap::bytes` was `at`.
    bytes: usize,
    /// See `bytes`. While the guest account is current, the bytes above this value are bytes of the guest.
    at: usize,
    /// The value of `Heap::allocated` when the guest account became current. A collection of the young
    /// items with a younger mark frees only items of the guest account.
    from: usize,
    /// The bytes that a guest realm made and that only a full collection can free: shapes (a full collection
    /// frees the shapes that no live object uses), the names of scripts (`Heap::script_name`), interned
    /// property names, and registered symbols (no collection frees them).
    fixed: usize,
    /// The part of `Heap::code_bytes` that a guest realm compiled.
    code: Rc<Cell<usize>>,
    /// The value of `Heap::grace` for the account that is not current.
    other_grace: usize,
    /// The largest value of the bytes of the guest account that `Heap::guest_bytes_peak` or a collection saw.
    peak: Cell<usize>,
    /// The guest account did not change since the last full collection: `bytes` is exact.
    exact: bool,
    /// Above this count, the host does a full collection before the next call (`Heap::guest_stale`).
    goal: usize,
}

pub struct Heap {
    pub objects: Arena<Object>,
    pub strings: Arena<JsString>,
    pub cells: Arena<Value>,
    /// The BigInt values. A value does not change after it is allocated.
    pub bigints: Arena<Rc<BigInt>>,
    pub shapes: Vec<Shape>,
    /// The dictionary shapes whose object the GC freed. `make_dict` uses them again.
    free_dicts: Vec<ShapeId>,
    /// The ids of the shapes that a full collection freed (`sweep_shapes`). `push_shape` uses them again.
    free_shapes: Vec<ShapeId>,
    /// For each shape: the bits `SHAPE_GUEST`, `SHAPE_FREE`, and `SHAPE_ENTRY`.
    shape_info: Vec<u8>,
    /// The names of the scripts (`Heap::script_name`), with `true` if the guest account made the name.
    script_names: HashMap<Rc<str>, bool>,
    /// The era of the shape ids: a cache entry that depends only on the shape of the receiver records it
    /// (`ic.rs`). A collection that frees a shape starts a new era, because `push_shape` can give its id to a
    /// shape with other properties. It is 0 until the first such collection, then `IC_ERA` and more.
    /// After the era `u32::MAX`, no collection frees a shape.
    pub shape_era: u32,
    roots_by_proto: FastMap<u64, ShapeId>,
    /// The native functions that the realms make at the first read.
    pub(crate) later_natives: crate::later::LaterNatives,
    atoms: HashMap<Rc<[u16]>, Atom>,
    atom_strs: Vec<StrId>,
    pub symbols: Arena<SymbolData>,
    pub symbol_registry: HashMap<Rc<[u16]>, SymId>,
    /// The amount that was allocated and that no collection examined. A heap item counts as 1 or 2, and
    /// 128 bytes of memory count as 1. It is in a `Cell`, because the code units of a rope are made behind `&self`.
    pub allocated: Cell<usize>,
    /// The bytes that the heap holds: an estimate that is exact for the large blocks. Each collection calculates
    /// it again from the live items. Between two collections, each allocation and each growth adds to it.
    /// See docs/js-engine-design.md, section 2b.
    bytes: Cell<usize>,
    /// The bytes below 1 unit that `charge` did not add to `allocated` yet.
    bytes_part: Cell<usize>,
    /// The part of `bytes` that the mark phase does not count: the shapes (a full collection frees the shapes
    /// that no live object uses), the names of scripts, and the interned property names (no collection frees
    /// them).
    fixed_bytes: usize,
    /// The part of `bytes` that is not in the heap areas: the register stack of the VM, and the memory that a
    /// host reports with `Vm::set_external_bytes`.
    pub(crate) extra_bytes: usize,
    /// The largest value of `bytes` that a collection or a query saw.
    peak_bytes: Cell<usize>,
    /// The heap limit in bytes. `usize::MAX` means no limit.
    pub(crate) limit: usize,
    /// See `start_grace`.
    grace: usize,
    /// The limit that the host set (`set_limit`). `limit` is less while the guest account is current.
    host_limit: usize,
    /// The accounts of the heap (docs/js-engine-design.md, section 2b, "The guest part").
    guest: Guest,
    /// The bytes of the code that lives: the functions that the compiler made, and the source text of each
    /// compilation (`bytecode::CodeCounters`).
    pub(crate) code_bytes: Rc<Cell<usize>>,
    /// With a heap limit: the value of `bytes` at which a collection is due (`tune`). `usize::MAX` without.
    soft: Cell<usize>,
    /// The largest number of code units of a string: `MAX_STR_LEN`, or less with a heap limit.
    pub(crate) max_str_len: usize,
    /// The value of `gc_threshold` without a heap limit (the stress mode changes it).
    base_threshold: usize,
    /// The part of `allocated` that the next collection of an interpreter safepoint cannot examine: the amount
    /// at the innermost mark of the VM. It is 0 if no native function runs.
    pub gc_base: usize,
    pub gc_threshold: usize,
    pub gc_count: usize,
    /// The FinalizationRegistry objects that got a held value for their cleanup callback in the last collections.
    /// The VM takes them and queues a job for each.
    pub finalize_ready: Vec<ObjId>,
    /// The name of the script or module that the compiler compiles now. `import()` and `import.meta` record it.
    /// It is not an interned name: a host names each script with the URL of its document, and no collection
    /// frees an interned name. `Heap::script_name` makes it.
    pub referrer: Rc<str>,
    /// Where the source text that the compiler compiles now is in its file: the lines before it, the UTF-16
    /// code units before it in its first line, and whether it is the text of an `eval`.
    pub origin: (u32, u32, bool),
    /// The current realm. Each new object records it. `Vm::switch_realm` changes it.
    pub realm_id: u16,
    /// An object with the `[[IsHTMLDDA]]` slot exists. `ToBoolean`, `typeof`, and `==` look at the object kind only then.
    pub has_html_dda: bool,
    /// The epoch of the inline caches. A cache entry that depends on more than the shape of the receiver records
    /// the epoch and is valid only in this epoch. See `ic.rs`. The value `IC_EPOCH_END` means "never valid".
    pub epoch: u32,
    /// The innermost function that the interpreter runs is trusted code. `Vm::sync_trust` keeps it current.
    pub trusted: bool,
    /// A change of a guarded object goes to the object and to its kept copy: an instruction of trusted code
    /// makes the change. It is false while a native function or a proxy operation runs, also when trusted code
    /// called it: a script can give trusted code a native function (a bound function, a built-in function as
    /// a getter or a callback) with a target that the script selected.
    pub through: bool,
    /// The compiler makes trusted code now. Only `Vm::eval_trusted_script` sets it, for the time of one compilation.
    pub compile_trusted: bool,
    /// The kept copy of each guarded object that code that is not trusted changed: the properties and the
    /// prototype before the first such change. An entry for a dead object stays; nothing reads it.
    kept: FastMap<u32, ObjId>,
    /// The strings of one ASCII character. They are the strings of atoms, thus the GC does not collect them.
    char_strs: Vec<Value>,
}

/// The bytes of a heap by part (`Vm::heap_parts`). `docs/performance.md` has the table for a document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapParts {
    /// The source text of the compilations.
    pub source: usize,
    /// The instructions.
    pub code: usize,
    /// The cells of the inline caches.
    pub caches: usize,
    /// The numbers, the regular expressions, the lists of inner functions and of upvalues.
    pub constants: usize,
    /// The position tables.
    pub positions: usize,
    /// The `FunctionProto` records.
    pub functions: usize,
    /// The number of compiled functions.
    pub function_count: usize,
    /// The functions of `function_count` that have no code, because no code called them (`FunctionProto::later`).
    pub waiting_count: usize,
    /// The slots of the function objects, their property values, and their lists of variables.
    pub function_objects: usize,
    /// The slots of the other objects, their property values, and the memory of their kinds.
    pub other_objects: usize,
    /// The tables of the dictionary shapes.
    pub dictionaries: usize,
    /// The shapes, with their lookup tables.
    pub shapes: usize,
    /// The slots and the text of the strings, and the slots of the symbols, of the BigInts, and of the boxes.
    pub strings_and_cells: usize,
    /// The table of the interned names.
    pub names: usize,
    /// The slots of the blocks that have no item, and the other memory.
    pub rest: usize,
    /// The count of the heap (`Heap::bytes`): the sum of the parts.
    pub total: usize,
}

/// A collection becomes due after this allocated amount. An object counts as 2, a box counts as 1.
pub const GC_THRESHOLD: usize = 200_000;

/// A collection becomes due after an allocated amount of this part of the bytes of the heap, if that is more
/// than `GC_THRESHOLD`: the garbage between two collections is at most one half of the heap.
const GROWTH_PART: usize = 2;

/// The stress mode collects at its interval while the heap holds at most this number of bytes. In a larger heap, the
/// amount between two collections grows by this part of the other bytes. A collection reads each live item: without
/// this rule, the time of a script that makes 100000 live objects grows with the square of that number.
const STRESS_BYTES: usize = 8 << 20;
const STRESS_PART: usize = 64;

/// The stress mode of the GC, for tests: the environment variable `GLORIA_GC_STRESS=N` makes a collection due
/// after each allocated amount of N. With `N = 1`, each safepoint that follows an allocation collects, while the
/// heap is not larger than `STRESS_BYTES`. `Engine::set_gc_stress` does the same for one engine.
fn stress_interval() -> Option<usize> {
    static N: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("GLORIA_GC_STRESS").ok()?.parse().ok().filter(|n| *n > 0))
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

/// The table entry and the list item of an interned property name.
const ATOM_BYTES: usize = 48;

fn symbol_bytes(description: &Option<Rc<[u16]>>) -> usize {
    description.as_ref().map_or(0, |d| BLOCK + d.len() * 2)
}

fn bigint_bytes(b: &Rc<BigInt>) -> usize {
    2 * BLOCK + std::mem::size_of::<BigInt>() + b.len() * 4
}

fn string_bytes(s: &JsString) -> usize {
    s.data.get().map_or(0, |d| BLOCK + d.len() * 2)
}

/// The bytes that a saved frame holds.
fn frame_bytes(f: &SavedFrame) -> usize {
    BLOCK + std::mem::size_of::<SavedFrame>() + (f.regs.capacity() + f.args.capacity()) * 8 + f.handlers.capacity() * 8 + f.upvalues.len() * 4
}

/// The bytes that an object of this kind holds outside of its slot in the object area, without the bytes
/// that it shares with other objects (the code of a function).
pub(crate) fn kind_bytes(kind: &ObjectKind) -> usize {
    use std::mem::size_of;
    match kind {
        ObjectKind::Array(a) => a.elems.capacity() * 8,
        ObjectKind::Closure(c) => BLOCK + c.upvalues.len() * 4,
        ObjectKind::Generator(g) => BLOCK + size_of::<GenState>() + g.frame.as_ref().map_or(0, |f| frame_bytes(f)),
        ObjectKind::NativeClosure { data, .. } => data.capacity() * 8,
        ObjectKind::Later(l) => BLOCK + l.bytes(),
        ObjectKind::Promise(p) => BLOCK + size_of::<PromiseData>() + (p.fulfill.capacity() + p.reject.capacity()) * size_of::<PromiseReaction>(),
        ObjectKind::AsyncGenerator(a) => BLOCK + size_of::<AsyncGenData>() + a.queue.capacity() * size_of::<(i32, Value, (Value, Value, Value))>(),
        ObjectKind::Bound { args, .. } => args.capacity() * 8,
        ObjectKind::Error(e) => e.as_ref().map_or(0, |e| BLOCK + size_of::<crate::bytecode::ErrorData>() + e.frames.len() * size_of::<crate::bytecode::TraceFrame>()),
        ObjectKind::MappedArguments(map) => map.capacity() * size_of::<Option<CellId>>(),
        ObjectKind::ForIn(st) => BLOCK + size_of::<ForInState>() + st.keys.capacity() * size_of::<PropKey>(),
        ObjectKind::Host(h) => BLOCK + h.heap_size(),
        ObjectKind::Map(m) | ObjectKind::Set(m) | ObjectKind::WeakMap(m) | ObjectKind::WeakSet(m) => BLOCK + size_of::<MapData>() + m.bytes(),
        ObjectKind::FinalizationRegistry(r) => BLOCK + size_of::<FinRegData>() + r.bytes(),
        ObjectKind::IterHelper(d) => BLOCK + size_of::<IterHelperData>() + d.bytes(),
        ObjectKind::DisposableStack(d) => BLOCK + size_of::<DisposableData>() + d.bytes(),
        ObjectKind::ArrayBuffer(b) => BLOCK + size_of::<BufferData>() + b.bytes(),
        ObjectKind::RegExp(r) => BLOCK + size_of::<crate::builtins::regexp::RegExpData>() + r.bytes(),
        ObjectKind::Namespace { exports, .. } => exports.capacity() * size_of::<(PropKey, CellId)>(),
        ObjectKind::ModuleSource(s) => s.len(),
        ObjectKind::Temporal(_) => BLOCK + size_of::<crate::builtins::temporal::TemporalData>(),
        ObjectKind::Intl(i) => BLOCK + size_of::<crate::builtins::intl::IntlObject>() + i.values.capacity() * 8 + i.data.bytes(),
        ObjectKind::Wasm(w) => BLOCK + size_of::<crate::wasm::WasmObject>() + w.bytes(),
        ObjectKind::Ordinary
        | ObjectKind::Native { .. }
        | ObjectKind::AsyncFromSyncIter { .. }
        | ObjectKind::Boolean(_)
        | ObjectKind::Number(_)
        | ObjectKind::Date(_)
        | ObjectKind::String(_)
        | ObjectKind::Symbol(_)
        | ObjectKind::BigInt(_)
        | ObjectKind::Arguments
        | ObjectKind::ArrayIter { .. }
        | ObjectKind::StringIter { .. }
        | ObjectKind::MapIter(_)
        | ObjectKind::SetIter(_)
        | ObjectKind::WeakRef(_)
        | ObjectKind::Proxy { .. }
        | ObjectKind::TypedArray(_)
        | ObjectKind::DataView(_)
        | ObjectKind::RegExpStringIter { .. }
        | ObjectKind::HtmlDda
        | ObjectKind::ShadowRealm(_)
        | ObjectKind::RawJson => 0,
    }
}

impl Heap {
    // ---- The count of the memory ----

    /// A new heap item: `units` for the count that makes a collection due, the bytes of its slot, and the
    /// bytes of the blocks that it owns. The units pay for the slot.
    #[inline]
    fn count(&self, units: usize, slot: usize, payload: usize) {
        self.allocated.set(self.allocated.get() + units);
        self.bytes.set(self.bytes.get() + slot);
        if payload != 0 {
            self.charge(payload);
        }
    }

    /// The heap holds `n` more bytes: a new block, or a block that became larger. A collection becomes due
    /// after an amount of bytes, also when the number of new items is small.
    ///
    /// Only a large block adds to the amount: the units of the items pay for the small blocks, as before the
    /// heap had a count of its bytes. With a limit, a collection is also due when the count passes `soft`,
    /// because a collection must be due before the bytes can reach the limit. Thus the rate of the
    /// collections with a limit is the rate without a limit while the heap is not near the limit.
    #[inline]
    pub fn charge(&self, n: usize) {
        let bytes = self.bytes.get() + n;
        self.bytes.set(bytes);
        if n >= LARGE_BLOCK {
            let part = self.bytes_part.get() + n;
            self.allocated.set(self.allocated.get() + (part >> UNIT_SHIFT));
            self.bytes_part.set(part & ((1 << UNIT_SHIFT) - 1));
        }
        if bytes > self.soft.get() {
            self.make_due();
        }
    }

    /// Make a collection due at the next safepoint.
    #[cold]
    pub(crate) fn make_due(&self) {
        // One time for each collection: `tune` sets `soft` again.
        self.soft.set(usize::MAX);
        self.allocated.set(self.allocated.get() + self.gc_threshold + 1);
    }

    /// The same for bytes that no collection frees.
    pub(crate) fn charge_fixed(&mut self, n: usize) {
        self.fixed_bytes += n;
        self.note_guest_fixed(n);
        self.charge(n);
    }

    /// `n` bytes that stay until the heap goes away belong to the account that is current.
    #[inline]
    pub(crate) fn note_guest_fixed(&mut self, n: usize) {
        if self.guest.current {
            self.guest.fixed += n;
        }
    }

    // ---- The guest account ----

    /// Set the limit of the guest account in bytes. 0 means no limit. The limit has an effect only with a
    /// heap limit (`set_limit`).
    pub fn set_guest_part(&mut self, bytes: usize) {
        self.guest.part = if bytes == 0 { usize::MAX } else { bytes };
        self.set_guest_goal();
        self.apply_limit();
        self.tune();
    }

    /// Put a realm into the guest account, or into the host account. Do this before the realm has objects:
    /// a full collection counts each object for the account that its realm has at that time.
    pub fn set_realm_guest(&mut self, realm: u16, guest: bool) {
        let i = realm as usize;
        if i >= self.guest.realms.len() {
            if !guest {
                return;
            }
            self.guest.realms.resize(i + 1, false);
        }
        self.guest.realms[i] = guest;
        if realm == self.realm_id {
            self.enter_account(guest);
        }
    }

    /// The realm is a guest realm.
    #[inline]
    pub fn realm_is_guest(&self, realm: u16) -> bool {
        self.guest.realms.get(realm as usize).copied().unwrap_or(false)
    }

    /// The account of the realm `realm` becomes the current account. The VM calls this when the current
    /// realm changes.
    #[inline]
    pub(crate) fn enter_realm_account(&mut self, realm: u16) {
        let guest = self.realm_is_guest(realm);
        if guest != self.guest.current {
            self.enter_account(guest);
        }
    }

    /// Make the guest account or the host account current. Return the account that was current.
    pub(crate) fn enter_account(&mut self, guest: bool) -> bool {
        let was = self.guest.current;
        if was != guest {
            // The bytes that the heap grew by belong to the account that was current.
            if was && self.bytes.get() != self.guest.at {
                self.guest.exact = false;
            }
            self.guest.bytes = self.guest_bytes();
            self.guest.at = self.bytes.get();
            self.guest.from = self.allocated.get();
            self.guest.current = guest;
            std::mem::swap(&mut self.grace, &mut self.guest.other_grace);
            if self.host_limit != usize::MAX {
                self.apply_limit();
                self.tune();
            }
        }
        was
    }

    /// The bytes that the guest account can get before it holds its limit and the largest extra part
    /// (`start_grace`). Without a limit, the number is very large. The host uses it for memory that it puts
    /// into the heap outside of a task (`Vm::note_host_bytes`).
    pub fn guest_room(&self) -> usize {
        if self.host_limit == usize::MAX || self.guest.part == usize::MAX {
            return usize::MAX;
        }
        (self.guest.part + self.guest.part / 4).saturating_sub(self.guest_bytes())
    }

    /// The bytes that the guest account can get before a new task of a guest realm does not start: its limit,
    /// the largest extra part, and the reserve of its part. A task ends at a safepoint after the allocation
    /// that went above the limit, so the live values of a guest can be some bytes above `guest_room`. The
    /// reserve lets such a guest start one more task: a task that drops its values (`s31` of
    /// `frames_review.rs`). A task that allocates ends at its next safepoint, so the guest account grows by
    /// at most the reserve and one allocation in this way.
    pub fn guest_task_room(&self) -> usize {
        if self.host_limit == usize::MAX || self.guest.part == usize::MAX {
            return usize::MAX;
        }
        let reserve = (self.guest.part / RESERVE_PART).min(RESERVE_MAX);
        (self.guest.part + self.guest.part / 4 + reserve).saturating_sub(self.guest_bytes())
    }

    /// The bytes that the guest account holds now. The number is exact after a full collection. Between two
    /// collections it also has the garbage of the guest realms.
    pub fn guest_bytes(&self) -> usize {
        let more = if self.guest.current { self.bytes.get().saturating_sub(self.guest.at) } else { 0 };
        self.guest.bytes + more
    }

    /// The count of the guest account is the count of the last full collection: the guest account did not
    /// change after it.
    pub(crate) fn guest_exact(&self) -> bool {
        self.guest.exact && !(self.guest.current && self.bytes.get() != self.guest.at)
    }

    /// A full collection calculated the count of the guest account: the next one is due when the count grew by one
    /// half of the part that is free now, but not for less than one half of the reserve (see `tune`).
    fn set_guest_goal(&mut self) {
        let free = self.guest.part.saturating_sub(self.guest.bytes);
        let reserve = (self.guest.part / RESERVE_PART).min(RESERVE_MAX);
        self.guest.goal = self.guest.bytes.saturating_add((free / 2).max(reserve / 2));
    }

    /// The count of the guest account grew so much that its garbage can end a call of a guest realm. A collection
    /// of the young items frees the garbage, but it cannot always take the bytes from the count.
    pub(crate) fn guest_stale(&self) -> bool {
        self.host_limit != usize::MAX && self.guest.part != usize::MAX && self.guest_bytes() > self.guest.goal && !self.guest_exact()
    }

    /// The largest value of `guest_bytes` that a collection or this function saw.
    pub fn guest_bytes_peak(&self) -> usize {
        self.guest.peak.set(self.guest.peak.get().max(self.guest_bytes()));
        self.guest.peak.get()
    }

    /// Set `limit` for the account that is current. For the guest account, the limit is the number of bytes
    /// of the heap at which the guest account holds its part.
    fn apply_limit(&mut self) {
        self.limit = self.host_limit;
        let guest = self.guest.current && self.host_limit != usize::MAX && self.guest.part != usize::MAX;
        // One string holds a part of the limit of its account.
        let most = if guest { self.host_limit.min(self.guest.part) } else { self.host_limit };
        self.max_str_len = if most == usize::MAX { MAX_STR_LEN } else { (most / STR_PART / 2).min(MAX_STR_LEN) };
        if guest {
            // The guest account can hold more than its part (the extra part of `start_grace`): then the
            // limit is below the bytes of the heap.
            self.limit = self.host_limit.min(self.bytes.get().saturating_add(self.guest.part).saturating_sub(self.guest_bytes()));
        }
    }

    /// The bytes that the heap holds now (see `bytes`).
    #[inline]
    pub fn bytes(&self) -> usize {
        self.bytes.get()
    }

    /// The largest value that `bytes` had at a collection or at a call of this function.
    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes.set(self.peak_bytes.get().max(self.bytes.get()));
        self.peak_bytes.get()
    }

    /// Start a new measurement of the largest value.
    pub fn reset_peak_bytes(&self) {
        self.peak_bytes.set(self.bytes.get());
    }

    /// The heap limit in bytes, or `None`.
    pub fn limit(&self) -> Option<usize> {
        (self.host_limit != usize::MAX).then_some(self.host_limit)
    }

    /// Set the heap limit. 0 means no limit.
    pub fn set_limit(&mut self, bytes: usize) {
        self.host_limit = if bytes == 0 { usize::MAX } else { bytes };
        self.apply_limit();
        self.gc_threshold = self.base_threshold;
        self.tune();
    }

    /// The stress mode: a collection is due after an allocated amount of `threshold + 1`.
    pub fn set_base_threshold(&mut self, threshold: usize) {
        self.base_threshold = threshold;
        self.gc_threshold = threshold;
        self.tune();
    }

    /// See `RESERVE_PART`.
    fn reserve(&self) -> usize {
        (self.limit / RESERVE_PART).min(RESERVE_MAX)
    }

    /// The heap holds more than the limit, and more than the extra part that the heap has after a task ended
    /// at the limit (`start_grace`).
    #[inline]
    pub fn over_limit(&self) -> bool {
        self.bytes.get() > self.limit.saturating_add(self.grace)
    }

    /// A task ended because the heap holds more than the limit. The next task must drop the memory, and it
    /// needs some memory to do that (a call, an event object). Thus the heap gets an extra part: the bytes
    /// above the limit now, and the reserve; one quarter of the limit at most. The extra part ends when a
    /// collection leaves the reserve free below the limit. An allocation that throws a RangeError does not use it.
    pub(crate) fn start_grace(&mut self) {
        if self.limit != usize::MAX {
            // The extra part of the guest account is a part of its own limit: the guest must not get the
            // memory of the host account in this way.
            let most = if self.guest.current && self.guest.part != usize::MAX { self.guest.part / 4 } else { self.limit / 4 };
            self.grace = self.grace.max((self.bytes.get().saturating_sub(self.limit) + self.reserve()).min(most));
        }
    }

    /// Free the blocks of the areas that have no item. A collection keeps such a block for one more cycle,
    /// because a script that allocates at a constant rate fills it again. Call this after a collection that
    /// left the heap above its limit, and when the host wants the smallest heap.
    pub fn release_empty_blocks(&mut self) {
        let before = self.slot_bytes();
        let any = self.objects.release_empty() | self.strings.release_empty() | self.cells.release_empty() | self.bigints.release_empty() | self.symbols.release_empty();
        if any {
            let freed = before - self.slot_bytes();
            self.bytes.set(self.bytes.get() - freed);
            // The heap does not know which account filled the blocks: the guest account keeps its count
            // until the next full collection.
            self.guest.at = self.guest.at.saturating_sub(freed);
            self.apply_limit();
            self.tune();
        }
    }

    fn slot_bytes(&self) -> usize {
        self.objects.slot_bytes() + self.strings.slot_bytes() + self.cells.slot_bytes() + self.bigints.slot_bytes() + self.symbols.slot_bytes()
    }

    /// The bytes that are free below the limit. Without a limit, the number is very large.
    #[inline]
    pub fn room(&self) -> usize {
        self.limit.saturating_sub(self.bytes.get())
    }

    /// `n` more bytes do not fit below the limit.
    #[inline]
    pub fn no_room(&self, n: usize) -> bool {
        self.bytes.get().saturating_add(n) > self.limit
    }

    /// Set the threshold of the next collection. With a heap limit, a collection is due before the garbage
    /// can fill one half of the free part, but not more often than each half of the reserve.
    fn tune(&mut self) {
        if self.grace != 0 && self.bytes.get() <= self.limit - self.reserve() {
            self.grace = 0;
        }
        self.soft.set(usize::MAX);
        // A collection marks all live items, so its time grows with the heap. The amount that makes the next
        // collection due grows with the heap too: the time of the collector for each allocated byte does not
        // grow with the heap. The stress mode and a test that sets a smaller threshold have their own amount.
        let amount = if self.base_threshold == GC_THRESHOLD {
            GC_THRESHOLD.max((self.bytes.get() / GROWTH_PART) >> UNIT_SHIFT)
        } else {
            self.base_threshold + ((self.bytes.get().saturating_sub(STRESS_BYTES) / STRESS_PART) >> UNIT_SHIFT)
        };
        if self.base_threshold != GC_THRESHOLD || self.gc_threshold >= GC_THRESHOLD {
            self.gc_threshold = amount;
        }
        if self.limit != usize::MAX {
            let free = self.limit.saturating_sub(self.bytes.get());
            let part = (free / 2).max(self.reserve() / 2);
            self.soft.set(self.bytes.get() + part);
            // The slot of a new item is not in the count before the next collection. An item is 1 or 2 units.
            self.gc_threshold = amount.min(part >> UNIT_SHIFT);
        }
    }

    pub fn new() -> Heap {
        let mut heap = Heap {
            objects: Arena::new(),
            strings: Arena::new(),
            cells: Arena::new(),
            bigints: Arena::new(),
            shapes: Vec::new(),
            free_dicts: Vec::new(),
            free_shapes: Vec::new(),
            shape_info: Vec::new(),
            script_names: HashMap::new(),
            shape_era: 0,
            later_natives: Default::default(),
            roots_by_proto: FastMap::default(),
            atoms: HashMap::new(),
            atom_strs: Vec::new(),
            symbols: Arena::new(),
            symbol_registry: HashMap::new(),
            allocated: Cell::new(0),
            bytes: Cell::new(0),
            grace: 0,
            host_limit: usize::MAX,
            guest: Guest { part: usize::MAX, ..Guest::default() },
            code_bytes: Rc::new(Cell::new(0)),
            soft: Cell::new(usize::MAX),
            bytes_part: Cell::new(0),
            fixed_bytes: 0,
            extra_bytes: 0,
            peak_bytes: Cell::new(0),
            limit: usize::MAX,
            max_str_len: MAX_STR_LEN,
            base_threshold: stress_interval().map_or(GC_THRESHOLD, |n| n - 1),
            gc_base: 0,
            gc_threshold: stress_interval().map_or(GC_THRESHOLD, |n| n - 1),
            gc_count: 0,
            finalize_ready: Vec::new(),
            referrer: Rc::from(""),
            origin: (0, 0, false),
            realm_id: 0,
            has_html_dda: false,
            epoch: 1,
            trusted: false,
            through: false,
            compile_trusted: false,
            kept: FastMap::default(),
            char_strs: Vec::new(),
        };
        // The name of many functions.
        heap.atom("");
        for c in 0..128 {
            let a = heap.atom_u16(&[c]);
            heap.char_strs.push(heap.atom_value(a));
        }
        heap
    }

    // ---- Strings and property names ----

    pub fn alloc_str(&mut self, data: Rc<[u16]>) -> StrId {
        let len = data.len();
        self.count(1, Arena::<JsString>::SLOT + BLOCK, len * 2);
        StrId(self.strings.alloc(JsString { data: data.into(), rope: Default::default(), len, key: None }))
    }
    /// The string `a` followed by the string `b`. The result of two long strings is a rope.
    pub fn concat_str(&mut self, a: StrId, b: StrId) -> StrId {
        let (la, lb) = (self.str_len(a), self.str_len(b));
        if la + lb < ROPE_MIN {
            // The iterator knows its length, thus `collect` allocates one time.
            let data: Rc<[u16]> = self.str_data(a).iter().chain(self.str_data(b).iter()).copied().collect();
            return self.alloc_str(data);
        }
        self.count(1, Arena::<JsString>::SLOT, 0);
        StrId(self.strings.alloc(JsString { data: Default::default(), rope: std::cell::Cell::new(Some((a, b))), len: la + lb, key: None }))
    }
    /// The number of code units of a string. It does not make the code units of a rope.
    #[inline]
    pub fn str_len(&self, id: StrId) -> usize {
        self.strings.get(id.0).len
    }
    /// Make the code units of a rope. The loop uses a list, not recursion: a rope can be very deep.
    #[inline(never)]
    fn flatten(&self, s: &JsString) -> Rc<[u16]> {
        let mut out: Vec<u16> = Vec::with_capacity(s.len);
        let mut todo: Vec<StrId> = Vec::new();
        if let Some((l, r)) = s.rope.get() {
            todo.push(r);
            todo.push(l);
        }
        while let Some(id) = todo.pop() {
            let part = self.strings.get(id.0);
            if let Some(d) = part.data.get() {
                out.extend_from_slice(d);
            } else if let Some((l, r)) = part.rope.get() {
                todo.push(r);
                todo.push(l);
            }
        }
        s.rope.set(None);
        // The string holds its code units from now on. The next safepoint sees the amount.
        self.charge(BLOCK + out.len() * 2);
        Rc::from(out)
    }
    pub fn str_from(&mut self, s: &str) -> Value {
        // For ASCII, the iterator knows its length, thus `collect` allocates one time.
        let data: Rc<[u16]> = if s.is_ascii() { s.bytes().map(u16::from).collect() } else { s.encode_utf16().collect() };
        Value::str(self.alloc_str(data))
    }
    pub fn str_from_u16(&mut self, s: &[u16]) -> Value {
        if let [c] = s {
            if let Some(v) = self.char_strs.get(*c as usize) {
                return *v;
            }
        }
        Value::str(self.alloc_str(Rc::from(s)))
    }
    /// The string of the one code unit at the index `i` of a string. `None` if the string has no such index.
    pub(crate) fn str_index(&mut self, s: StrId, i: usize) -> Option<Value> {
        let c = *self.str_data(s).get(i)?;
        Some(self.str_from_u16(&[c]))
    }
    #[inline]
    pub fn str_data(&self, id: StrId) -> &Rc<[u16]> {
        let s = self.strings.get(id.0);
        match s.data.get() {
            Some(d) => d,
            None => s.data.get_or_init(|| self.flatten(s)),
        }
    }
    pub fn str_to_rust(&self, id: StrId) -> String {
        String::from_utf16_lossy(self.str_data(id))
    }

    pub fn atom_u16(&mut self, s: &[u16]) -> Atom {
        if let Some(a) = self.atoms.get(s) {
            return *a;
        }
        let data: Rc<[u16]> = Rc::from(s);
        let a = Atom(self.atom_strs.len() as u32);
        // A string that is an array index has an index key, also when the string is interned (the literal `'1'` in `o['1']`).
        let key = array_index(s).map_or(PropKey::Atom(a), PropKey::Index);
        let sid = StrId(self.strings.alloc(JsString { data: data.clone().into(), rope: Default::default(), len: s.len(), key: Some(key) }));
        // The string is in the string area, and each collection counts it there. The table entry stays.
        self.bytes.set(self.bytes.get() + Arena::<JsString>::SLOT + BLOCK + s.len() * 2);
        // No collection frees the string of an interned name: it counts for the account that made it.
        self.note_guest_fixed(Arena::<JsString>::SLOT + BLOCK + s.len() * 2);
        self.charge_fixed(ATOM_BYTES);
        self.atom_strs.push(sid);
        self.atoms.insert(data, a);
        a
    }
    /// The origin of the source text that the compiler compiles now (see `referrer` and `origin`). The text and
    /// the functions count for the account that is current.
    pub(crate) fn new_origin(&self, source: crate::bytecode::SourceText, later: crate::bytecode::Later, regexps: &[u32]) -> Rc<crate::bytecode::Origin> {
        self.origin_with(source, self.referrer.clone(), self.origin, later, regexps)
    }
    /// `new_origin` with the name of the script and the place of the text in its file.
    pub(crate) fn origin_with(&self, source: crate::bytecode::SourceText, referrer: Rc<str>, at: (u32, u32, bool), later: crate::bytecode::Later, regexps: &[u32]) -> Rc<crate::bytecode::Origin> {
        self.charge(source.heap_bytes());
        let counters = crate::bytecode::CodeCounters { all: self.code_bytes.clone(), guest: self.guest.current.then(|| self.guest.code.clone()) };
        let mut origin = crate::bytecode::Origin::new(source, referrer, at, counters);
        origin.later = later;
        if matches!(later, crate::bytecode::Later::Script | crate::bytecode::Later::Module) {
            let bytes = std::mem::size_of_val(regexps);
            origin.regexps = regexps.into();
            origin.count(bytes);
            self.charge(bytes);
        }
        Rc::new(origin)
    }
    pub fn atom(&mut self, s: &str) -> Atom {
        let mut buf = [0u16; ASCII_BUF];
        if let Some(v) = ascii_units(s, &mut buf) {
            return self.atom_u16(v);
        }
        let v: Vec<u16> = s.encode_utf16().collect();
        self.atom_u16(&v)
    }
    /// The string `s`: the string of the interned name if there is one, else a new string. The functions of each
    /// realm have the same names. A script can select the name of a function, so this does not intern it.
    pub(crate) fn name_value(&mut self, s: &str) -> Value {
        let mut buf = [0u16; ASCII_BUF];
        match ascii_units(s, &mut buf).and_then(|units| self.atoms.get(units)) {
            Some(a) => self.atom_value(*a),
            None => self.str_from(s),
        }
    }
    /// The string value for a property name. It stays alive and is not collected.
    #[inline]
    pub fn atom_value(&self, a: Atom) -> Value {
        Value::str(self.atom_strs[a.0 as usize])
    }
    pub fn atom_data(&self, a: Atom) -> &Rc<[u16]> {
        self.str_data(self.atom_strs[a.0 as usize])
    }
    pub fn atom_to_rust(&self, a: Atom) -> String {
        String::from_utf16_lossy(self.atom_data(a))
    }

    /// Convert a string to a property key.
    pub fn key_from_u16(&mut self, s: &[u16]) -> PropKey {
        if let Some(i) = array_index(s) {
            return PropKey::Index(i);
        }
        PropKey::Atom(self.atom_u16(s))
    }
    pub fn key_from_str(&mut self, s: &str) -> PropKey {
        let mut buf = [0u16; ASCII_BUF];
        if let Some(v) = ascii_units(s, &mut buf) {
            return self.key_from_u16(v);
        }
        let v: Vec<u16> = s.encode_utf16().collect();
        self.key_from_u16(&v)
    }
    pub fn key_from_strid(&mut self, id: StrId) -> PropKey {
        if let Some(k) = self.strings.get(id.0).key {
            return k;
        }
        let data = self.str_data(id).clone();
        let k = self.key_from_u16(&data);
        self.strings.get_mut(id.0).key = Some(k);
        k
    }
    /// Convert a key back to a value: a string or a symbol.
    pub fn key_to_value(&mut self, k: PropKey) -> Value {
        match k {
            PropKey::Atom(a) => self.atom_value(a),
            PropKey::Index(i) => self.str_from(&i.to_string()),
            PropKey::Symbol(s) => Value::sym(s),
        }
    }

    pub fn new_symbol(&mut self, description: Option<Rc<[u16]>>) -> SymId {
        self.count(1, Arena::<SymbolData>::SLOT, symbol_bytes(&description));
        SymId(self.symbols.alloc(SymbolData { description }))
    }
    #[inline]
    pub fn symbol(&self, s: SymId) -> &SymbolData {
        self.symbols.get(s.0)
    }

    // ---- BigInts ----

    pub fn alloc_bigint(&mut self, b: Rc<BigInt>) -> Value {
        self.count(1, Arena::<Rc<BigInt>>::SLOT, bigint_bytes(&b));
        Value::big(BigId(self.bigints.alloc(b)))
    }
    #[inline]
    pub fn bigint(&self, id: BigId) -> &Rc<BigInt> {
        self.bigints.get(id.0)
    }

    // ---- Boxes ----

    pub fn alloc_cell(&mut self, v: Value) -> CellId {
        self.allocated.set(self.allocated.get() + 1);
        self.bytes.set(self.bytes.get() + Arena::<Value>::SLOT);
        CellId(self.cells.alloc(v))
    }
    #[inline]
    pub fn cell(&self, id: CellId) -> Value {
        *self.cells.get(id.0)
    }
    #[inline]
    pub fn set_cell(&mut self, id: CellId, v: Value) {
        *self.cells.get_mut(id.0) = v;
    }

    // ---- Shapes ----

    /// The empty shape with `proto` as its prototype.
    pub fn root_shape(&mut self, proto: Value) -> ShapeId {
        if let Some(o) = proto.as_obj() {
            let p = self.objects.get_mut(o.0);
            p.marks |= MARK_PROTO;
        }
        if let Some(s) = self.roots_by_proto.get(&proto.bits()) {
            return *s;
        }
        let id = self.push_shape(Shape {
            parent: None,
            proto,
            key: PropKey::Index(0),
            flags: 0,
            slot: 0,
            slot_count: 0,
            len: 0,
            transitions: Transitions::None,
            table: None,
            dict: None,
            ic_cached: false,
            has_index: false,
        });
        self.roots_by_proto.insert(proto.bits(), id);
        id
    }

    fn push_shape(&mut self, s: Shape) -> ShapeId {
        // A shape stays until a full collection finds no live object that uses it (`sweep_shapes`). The
        // dictionary of a dictionary shape belongs to its object.
        self.charge_fixed(shape_bytes(&s));
        let info = if self.guest.current { SHAPE_GUEST } else { 0 };
        match self.free_shapes.pop() {
            Some(id) => {
                self.shapes[id.0 as usize] = s;
                self.shape_info[id.0 as usize] = info;
                id
            }
            None => {
                self.shapes.push(s);
                self.shape_info.push(info);
                ShapeId((self.shapes.len() - 1) as u32)
            }
        }
    }

    /// The name of a script (`FunctionProto::referrer`, the file of `ErrorData::site`). A host names each
    /// script with the URL of its document, and a script controls that URL. Thus all scripts with one name
    /// share one string, and the count has its bytes until a full collection finds no code and no error that
    /// keeps it (`sweep_script_names`).
    pub fn script_name(&mut self, name: &str) -> Rc<str> {
        if let Some((n, _)) = self.script_names.get_key_value(name) {
            return n.clone();
        }
        let n: Rc<str> = Rc::from(name);
        self.charge_fixed(name_bytes(&n));
        self.script_names.insert(n.clone(), self.guest.current);
        n
    }

    /// In a full collection, after the sweep of the objects: free the names of the scripts that only the
    /// table keeps.
    fn sweep_script_names(&mut self) {
        let (mut host, mut guest) = (0, 0);
        self.script_names.retain(|n, is_guest| {
            if Rc::strong_count(n) > 1 {
                return true;
            }
            *if *is_guest { &mut guest } else { &mut host } += name_bytes(n);
            false
        });
        self.fixed_bytes -= host + guest;
        self.guest.fixed -= guest;
    }

    /// After the mark phase of a full collection: free each shape that no live object uses. `seen` has the
    /// shapes of the live objects and the shapes on their parent chains (`trace_object`). A shape that only a
    /// transition of a live shape or `roots_by_proto` holds goes away from there. Its bytes go away from the
    /// account that made it. A cache entry can hold the id (`ic.rs`): a new era makes each such entry invalid.
    fn sweep_shapes(&mut self, seen: &[bool]) {
        if self.shape_era == u32::MAX {
            return;
        }
        // Each dictionary shape of `free_dicts` belongs to a dead object: the loop below frees it.
        self.free_dicts.clear();
        let mut freed = false;
        for i in 0..seen.len() {
            if seen[i] || self.shape_info[i] & SHAPE_FREE != 0 {
                continue;
            }
            let id = ShapeId(i as u32);
            let s = std::mem::replace(&mut self.shapes[i], Shape::free());
            let bytes = shape_bytes(&s) + if self.shape_info[i] & SHAPE_ENTRY != 0 { ENTRY_BYTES } else { 0 };
            self.fixed_bytes -= bytes;
            if self.shape_info[i] & SHAPE_GUEST != 0 {
                self.guest.fixed -= bytes;
            }
            self.shape_info[i] = SHAPE_FREE;
            self.free_shapes.push(id);
            if s.dict.is_some() {
                continue;
            }
            freed = true;
            match s.parent {
                Some(p) if seen[p.0 as usize] => {
                    self.shapes[p.0 as usize].transitions.remove((s.key, s.flags));
                }
                Some(_) => {}
                None => {
                    if self.roots_by_proto.get(&s.proto.bits()) == Some(&id) {
                        self.roots_by_proto.remove(&s.proto.bits());
                    }
                }
            }
        }
        if freed {
            self.shape_era = if self.shape_era == 0 { IC_ERA } else { self.shape_era + 1 };
        }
    }

    #[inline]
    pub fn shape(&self, id: ShapeId) -> &Shape {
        &self.shapes[id.0 as usize]
    }

    /// Find a key in a shape. Return (slot index, attributes).
    pub fn shape_lookup(&self, id: ShapeId, key: PropKey) -> Option<(u32, u8)> {
        let mut s = self.shape(id);
        if let Some(d) = &s.dict {
            return d.get(key);
        }
        loop {
            if let Some(t) = &s.table {
                return t.get(&key).copied();
            }
            if s.len == 0 {
                return None;
            }
            if s.key == key {
                return Some((s.slot, s.flags));
            }
            s = self.shape(s.parent.unwrap());
        }
    }

    /// The keys in a shape, in the order they were added.
    pub fn shape_keys(&self, id: ShapeId) -> Vec<(PropKey, u8)> {
        let mut s = self.shape(id);
        if let Some(d) = &s.dict {
            return d.iter().collect();
        }
        let mut out = Vec::with_capacity(s.len as usize);
        while s.len > 0 {
            out.push((s.key, s.flags));
            s = self.shape(s.parent.unwrap());
        }
        out.reverse();
        out
    }

    /// Start a new epoch of the inline caches: all entries that recorded the old epoch are not valid now.
    /// After the last epoch, no entry that records an epoch is valid again. The engine stays correct.
    #[inline]
    pub fn new_epoch(&mut self) {
        if self.epoch != IC_EPOCH_END {
            self.epoch += 1;
        }
    }

    pub(crate) fn shape_add(&mut self, id: ShapeId, key: PropKey, flags: u8) -> ShapeId {
        if let Some(n) = self.shape(id).transitions.get((key, flags)) {
            return n;
        }
        let parent = self.shape(id);
        let slot = parent.slot_count;
        let len = parent.len + 1;
        let width = if flags & ACCESSOR != 0 { 2 } else { 1 };
        let table = len.is_multiple_of(TABLE_STEP).then(|| {
            let mut t = FastMap::with_capacity_and_hasher(len as usize, Default::default());
            t.insert(key, (slot, flags));
            let mut s = parent;
            while s.len > 0 {
                if let Some(old) = &s.table {
                    t.extend(old.iter());
                    break;
                }
                t.insert(s.key, (s.slot, s.flags));
                s = self.shape(s.parent.unwrap());
            }
            Box::new(t)
        });
        let proto = parent.proto;
        let has_index = parent.has_index || matches!(key, PropKey::Index(_));
        let new = self.push_shape(Shape {
            parent: Some(id),
            proto,
            key,
            flags,
            slot,
            slot_count: slot + width,
            len,
            transitions: Transitions::None,
            table,
            dict: None,
            ic_cached: false,
            has_index,
        });
        if !matches!(self.shape(id).transitions, Transitions::None) {
            self.charge_fixed(ENTRY_BYTES);
            self.shape_info[new.0 as usize] |= SHAPE_ENTRY;
        }
        self.shapes[id.0 as usize].transitions.insert((key, flags), new);
        new
    }

    /// Change the object to a dictionary shape that only it owns. Do nothing if it already has one.
    pub(crate) fn make_dict(&mut self, o: ObjId) {
        let sid = self.objects.get(o.0).shape;
        if self.shape(sid).dict.is_some() {
            return;
        }
        let mut s = self.shape(sid);
        let mut entries = Vec::with_capacity(s.len as usize);
        let (proto, slot_count, len, has_index) = (s.proto, s.slot_count, s.len, s.has_index);
        while s.len > 0 {
            entries.push((s.key, s.slot, s.flags));
            s = self.shape(s.parent.unwrap());
        }
        let dict = Dict::from_entries(entries.into_iter().rev());
        self.charge(dict.bytes());
        let shape = Shape {
            parent: None,
            proto,
            key: PropKey::Index(0),
            flags: 0,
            slot: 0,
            slot_count,
            len,
            transitions: Transitions::None,
            table: None,
            dict: Some(Box::new(dict)),
            ic_cached: false,
            has_index,
        };
        // The id of a dictionary shape whose object is dead is free: only that object and the inline caches
        // had it, and each collection makes the cache entries for dictionary shapes invalid (a new epoch).
        let new = match self.free_dicts.pop() {
            Some(id) => {
                self.shapes[id.0 as usize] = shape;
                id
            }
            None => self.push_shape(shape),
        };
        self.objects.get_mut(o.0).shape = new;
    }

    // ---- Objects ----

    pub fn alloc_object(&mut self, proto: Value, kind: ObjectKind) -> ObjId {
        let shape = self.root_shape(proto);
        let payload = match &kind {
            ObjectKind::Ordinary | ObjectKind::Closure(_) | ObjectKind::Native { .. } => 0,
            kind => kind_bytes(kind),
        };
        self.count(2, Arena::<Object>::SLOT, payload);
        ObjId(self.objects.alloc(Object { shape, slots: Vec::new(), extensible: true, realm: self.realm_id, marks: 0, kind, private: PrivateList::default() }))
    }
    /// A new function object with space for `props` property values. A function has few properties at its start,
    /// and a block that grows has space for four.
    pub(crate) fn alloc_function(&mut self, proto: Value, kind: ObjectKind, props: usize) -> ObjId {
        let f = self.alloc_object(proto, kind);
        let slots = &mut self.obj_mut(f).slots;
        slots.reserve_exact(props);
        let bytes = slots.capacity() * 8;
        self.charge(bytes);
        f
    }
    #[inline]
    pub fn obj(&self, o: ObjId) -> &Object {
        self.objects.get(o.0)
    }
    /// The object in the slot of `o`, or `None` if a collection freed it. The slot can have another object now.
    pub(crate) fn live_obj(&self, o: ObjId) -> Option<&Object> {
        self.objects.slot(o.0)
    }
    #[inline]
    pub fn obj_mut(&mut self, o: ObjId) -> &mut Object {
        self.objects.get_mut(o.0)
    }
    #[inline]
    /// `a[i] = v` where the array `o` has no element `i`: add the element, if this is all that [[Set]] does.
    /// That is: the index is in or at the end of the contiguous part, the array can get the element, and no
    /// object on the prototype chain can have a property with an index key. Return false if nothing was done.
    pub(crate) fn array_add_elem(&mut self, o: ObjId, i: u32, v: Value) -> bool {
        let ob = self.obj(o);
        let ObjectKind::Array(a) = &ob.kind else { return false };
        let (i, n) = (i as usize, a.elems.len());
        let free = if i < n { a.elems[i].is_empty() } else { i == n && a.length as usize == n && a.length_writable };
        let shape = self.shape(ob.shape);
        if !free || !ob.extensible || shape.has_index {
            return false;
        }
        let mut proto = shape.proto;
        while let Some(p) = proto.as_obj() {
            let po = self.obj(p);
            let shape = self.shape(po.shape);
            let plain = match &po.kind {
                ObjectKind::Ordinary => true,
                ObjectKind::Array(pa) => pa.elems.is_empty(),
                _ => false,
            };
            if !plain || shape.has_index {
                return false;
            }
            proto = shape.proto;
        }
        let room = self.room();
        let ObjectKind::Array(a) = &mut self.obj_mut(o).kind else { return false };
        if i < n {
            a.elems[i] = v;
        } else {
            let grown = a.push(v, room);
            a.length += 1;
            if grown != 0 {
                self.charge(grown);
            }
        }
        true
    }
    pub fn proto_of(&self, o: ObjId) -> Value {
        self.shape(self.obj(self.view(o)).shape).proto
    }

    // ---- Guarded objects (docs/js-engine-design.md, section 2c) ----

    /// The object that has the properties and the prototype of `o` for the code that runs now: the kept copy
    /// for trusted code, if `o` has one, and `o` itself for all other code.
    #[inline(always)]
    pub fn view(&self, o: ObjId) -> ObjId {
        if self.trusted {
            self.trusted_view(o)
        } else {
            o
        }
    }

    #[inline(never)]
    fn trusted_view(&self, o: ObjId) -> ObjId {
        if self.obj(o).marks & MARK_KEPT != 0 {
            self.kept[&o.0]
        } else {
            o
        }
    }

    /// The kept copy of a guarded object that a script changed.
    pub(crate) fn kept_copy(&self, o: ObjId) -> Option<ObjId> {
        if self.obj(o).marks & MARK_KEPT != 0 {
            return Some(self.kept[&o.0]);
        }
        None
    }

    /// Each mutator of the properties or of the prototype of an object calls this before the change.
    /// Code that is not trusted, or a native function, changes a guarded object for the first time: make the
    /// kept copy.
    #[inline]
    pub fn before_change(&mut self, o: ObjId) {
        if self.obj(o).marks & MARK_GUARD != 0 && !self.through {
            self.keep(o);
        }
    }

    #[inline(never)]
    fn keep(&mut self, o: ObjId) {
        let (sid, slots) = {
            let obj = self.obj(o);
            (obj.shape, obj.slots.clone())
        };
        // A dictionary shape belongs to one object and changes in place: the copy gets its own.
        let shape = self.shape(sid);
        let (proto, slot_count, len, has_index) = (shape.proto, shape.slot_count, shape.len, shape.has_index);
        let dict = shape.dict.clone();
        let copy_sid = match dict {
            Some(dict) => {
                self.charge(dict.bytes());
                let copy = Shape { parent: None, proto, key: PropKey::Index(0), flags: 0, slot: 0, slot_count, len, transitions: Transitions::None, table: None, dict: Some(dict), ic_cached: false, has_index };
                match self.free_dicts.pop() {
                    Some(id) => {
                        self.shapes[id.0 as usize] = copy;
                        id
                    }
                    None => self.push_shape(copy),
                }
            }
            None => sid,
        };
        let copy = self.alloc_object(Value::NULL, ObjectKind::Ordinary);
        self.charge(slots.capacity() * 8);
        let c = self.obj_mut(copy);
        c.shape = copy_sid;
        c.slots = slots;
        // An inline cache of trusted code can hold the copy as the object that has a property.
        c.marks = MARK_PROTO;
        let obj = self.obj_mut(o);
        obj.marks = (obj.marks & !MARK_GUARD) | MARK_KEPT;
        self.kept.insert(o.0, copy);
        // The object gets a shape of its own, and the caches that found a property in the object are not valid.
        self.make_dict(o);
        self.new_epoch();
    }

    /// An instruction of trusted code changes a property of an object that has a kept copy: the copy gets the
    /// same change. `to` is the new attributes and values, or `None` if the code removes the property.
    fn change_kept(&mut self, o: ObjId, key: PropKey, to: Option<(u8, Value, Value)>) {
        if !self.through || self.obj(o).marks & MARK_KEPT == 0 {
            return;
        }
        let copy = self.kept[&o.0];
        match (to, self.lookup(copy, key)) {
            (Some((flags, value, value2)), Some(_)) => self.change_prop(copy, key, flags, value, value2),
            (Some((flags, value, value2)), None) => self.add_prop(copy, key, flags, value, value2),
            (None, Some(_)) => self.remove_prop(copy, key),
            (None, None) => {}
        }
    }

    /// Write the value of the own data property in `slot` of an object that can be a guarded object.
    pub(crate) fn set_slot(&mut self, o: ObjId, key: PropKey, slot: u32, value: Value) {
        if self.obj(o).marks & (MARK_GUARD | MARK_KEPT) != 0 {
            let flags = self.lookup(o, key).map_or(WEC, |(_, flags)| flags);
            return self.change_prop(o, key, flags, value, Value::UNDEFINED);
        }
        self.obj_mut(o).slots[slot as usize] = value;
    }

    /// Make each object of the current realm a guarded object. The host calls this one time, after it made
    /// the objects of its bindings and before the first script that is not trusted. Most of these objects do not
    /// change again: the space that their lists have for more properties goes back.
    pub fn guard_realm(&mut self) {
        let realm = self.realm_id;
        let shapes = &mut self.shapes;
        let mut freed = 0;
        self.objects.for_each_mut(|obj| {
            if obj.realm == realm && obj.marks & MARK_KEPT == 0 {
                obj.marks |= MARK_GUARD;
                let before = obj.slots.capacity();
                obj.slots.shrink_to_fit();
                freed += (before - obj.slots.capacity()) * 8;
                if let Some(d) = &mut shapes[obj.shape.0 as usize].dict {
                    let before = d.bytes();
                    d.shrink();
                    freed += before - d.bytes();
                }
            }
        });
        self.bytes.set(self.bytes.get() - freed);
    }
    pub fn set_proto(&mut self, o: ObjId, proto: Value) {
        if self.shape(self.obj(o).shape).proto == proto {
            return;
        }
        self.before_change(o);
        self.ic_changed(o);
        if let Some(p) = proto.as_obj() {
            self.obj_mut(p).marks |= MARK_PROTO;
        }
        self.make_dict(o);
        let sid = self.obj(o).shape;
        self.shapes[sid.0 as usize].proto = proto;
    }

    /// `{ __proto__: proto, ... }`: set the prototype of the new object of an object literal. If the literal has
    /// no property before `__proto__`, the object gets the root shape of `proto`. No code saw the object yet, so
    /// no cache can depend on it. `set_proto` makes a dictionary shape, and each read of the object then misses the
    /// caches.
    pub(crate) fn set_literal_proto(&mut self, o: ObjId, proto: Value) {
        let shape = self.shape(self.obj(o).shape);
        if shape.len == 0 && shape.dict.is_none() && self.obj(o).marks == 0 {
            let root = self.root_shape(proto);
            self.obj_mut(o).shape = root;
        } else {
            self.set_proto(o, proto);
        }
    }

    /// The object `o` gets a change that an inline cache cannot see in the shape id: its prototype changes, or a
    /// property is removed or gets other attributes. Start a new epoch if a cache entry can depend on the object:
    /// the object is a prototype, or a cache holds its dictionary shape. If the object has a shape that is not
    /// a dictionary shape, the change gives it a new shape, thus the entries for the old shape do not match.
    fn ic_changed(&mut self, o: ObjId) {
        let obj = self.obj(o);
        if obj.marks & MARK_PROTO != 0 || self.shape(obj.shape).ic_cached {
            self.new_epoch();
        }
    }

    /// Find an own property in the shape (do not look at the array elements).
    #[inline]
    pub fn lookup(&self, o: ObjId, key: PropKey) -> Option<(u32, u8)> {
        self.shape_lookup(self.obj(o).shape, key)
    }

    /// Add a property that is not in the shape yet. For an accessor, `value` is the getter and `value2` is the setter.
    pub fn add_prop(&mut self, o: ObjId, key: PropKey, flags: u8, value: Value, value2: Value) {
        // A new property of a prototype can hide a property that a cache found farther on the chain.
        if self.obj(o).marks != 0 {
            self.before_change(o);
            if self.obj(o).marks & MARK_KEPT != 0 {
                // Trusted code decides with the kept copy, and the object itself can have the property.
                if self.lookup(o, key).is_some() {
                    return self.change_prop(o, key, flags, value, value2);
                }
                self.change_kept(o, key, Some((flags, value, value2)));
            }
            if self.obj(o).marks & MARK_PROTO != 0 {
                self.new_epoch();
            }
        }
        let sid = self.obj(o).shape;
        let shape = self.shape(sid);
        if shape.dict.is_none() && shape.len >= DICT_MIN {
            self.make_dict(o);
        }
        let sid = self.obj(o).shape;
        if self.shape(sid).dict.is_some() {
            let s = &mut self.shapes[sid.0 as usize];
            let slot = s.slot_count;
            s.slot_count += if flags & ACCESSOR != 0 { 2 } else { 1 };
            s.len += 1;
            s.has_index |= matches!(key, PropKey::Index(_));
            let d = s.dict.as_mut().unwrap();
            let before = d.bytes();
            d.insert(key, slot, flags);
            let grown = d.bytes().saturating_sub(before);
            if grown != 0 {
                self.charge(grown);
            }
        } else {
            let new = self.shape_add(sid, key, flags);
            self.obj_mut(o).shape = new;
        }
        let obj = self.objects.get_mut(o.0);
        let before = obj.slots.capacity();
        if obj.slots.len() == before {
            grow_vec(&mut obj.slots, self.limit.saturating_sub(self.bytes.get()));
        }
        obj.slots.push(value);
        if flags & ACCESSOR != 0 {
            if obj.slots.len() == obj.slots.capacity() {
                grow_vec(&mut obj.slots, self.limit.saturating_sub(self.bytes.get()));
            }
            obj.slots.push(value2);
        }
        let grown = (obj.slots.capacity() - before) * 8;
        if grown != 0 {
            self.charge(grown);
        }
    }

    /// Delete a property from the shape.
    pub fn remove_prop(&mut self, o: ObjId, key: PropKey) {
        if self.obj(o).marks & (MARK_GUARD | MARK_KEPT) != 0 {
            self.before_change(o);
            self.change_kept(o, key, None);
        }
        self.ic_changed(o);
        self.make_dict(o);
        let sid = self.obj(o).shape;
        let s = &mut self.shapes[sid.0 as usize];
        let d = s.dict.as_mut().unwrap();
        if let Some((slot, flags)) = d.remove(key) {
            s.len -= 1;
            let obj = self.obj_mut(o);
            obj.slots[slot as usize] = Value::UNDEFINED;
            if flags & ACCESSOR != 0 {
                obj.slots[slot as usize + 1] = Value::UNDEFINED;
            }
        }
    }

    /// Change the attributes and value of an existing property. Also use it to change between data and accessor.
    pub fn change_prop(&mut self, o: ObjId, key: PropKey, flags: u8, value: Value, value2: Value) {
        if self.obj(o).marks & (MARK_GUARD | MARK_KEPT) != 0 {
            self.before_change(o);
            if self.obj(o).marks & MARK_KEPT != 0 {
                if self.lookup(o, key).is_none() {
                    return self.add_prop(o, key, flags, value, value2);
                }
                self.change_kept(o, key, Some((flags, value, value2)));
            }
        }
        let (slot, old) = self.lookup(o, key).expect("change a property that does not exist");
        if old == flags {
            let obj = self.obj_mut(o);
            obj.slots[slot as usize] = value;
            if flags & ACCESSOR != 0 {
                obj.slots[slot as usize + 1] = value2;
            }
            return;
        }
        self.ic_changed(o);
        self.make_dict(o);
        let sid = self.obj(o).shape;
        let was_accessor = old & ACCESSOR != 0;
        let is_accessor = flags & ACCESSOR != 0;
        let s = &mut self.shapes[sid.0 as usize];
        let slot = if is_accessor && !was_accessor {
            // Data to accessor: it needs two slots, so move it to the end.
            let n = s.slot_count;
            s.slot_count += 2;
            n
        } else {
            slot
        };
        s.dict.as_mut().unwrap().insert(key, slot, flags);
        let obj = self.obj_mut(o);
        if obj.slots.len() < slot as usize + 2 && is_accessor {
            obj.slots.resize(slot as usize + 2, Value::UNDEFINED);
        }
        obj.slots[slot as usize] = value;
        if is_accessor {
            obj.slots[slot as usize + 1] = value2;
        }
    }

    // ---- GC ----

    /// Mark and sweep. `roots` are the roots that the caller collected. Return the number of items collected.
    pub fn collect(&mut self, roots: Vec<Value>) -> usize {
        self.collect_from(roots, None, &[], &mut |_, _| {}).0
    }

    /// The same, for a heap with realms that can go away. The roots do not contain the built-in objects of a
    /// realm that is not in use. When the mark phase finds the first object of a realm, it calls `realm_roots`
    /// with the id of the realm, and the function adds the roots of that realm.
    /// `in_use` has the realms that are live without an object: the mark phase asks for their roots too.
    /// The second result says, for each realm id, if the mark phase found the realm.
    pub fn collect_realms(&mut self, roots: Vec<Value>, in_use: &[u16], realm_roots: &mut dyn FnMut(u16, &mut Vec<Value>)) -> (usize, Vec<bool>) {
        self.collect_from(roots, None, in_use, realm_roots)
    }

    /// The current point in the order of allocation.
    pub fn gc_mark(&self) -> GcMark {
        GcMark { objects: self.objects.young.len(), strings: self.strings.young.len(), cells: self.cells.young.len(), bigints: self.bigints.young.len(), symbols: self.symbols.young.len(), allocated: self.allocated.get() }
    }

    /// A collection is due: the amount that it can examine is more than the threshold.
    #[inline]
    pub fn gc_due(&self) -> bool {
        self.allocated.get() - self.gc_base > self.gc_threshold
    }

    /// The same for a collection with `mark`.
    pub fn gc_due_after(&self, mark: GcMark) -> bool {
        self.allocated.get() - mark.allocated > self.gc_threshold
    }

    /// The VM sets the innermost mark of the interpreter runs.
    pub fn set_gc_base(&mut self, mark: Option<GcMark>) {
        self.gc_base = mark.map_or(0, |m| m.allocated);
    }

    /// Mark and sweep, but free only items that were allocated after `mark`. All older items stay, also when no
    /// root refers to them: Rust code that started before the mark can hold them in local variables.
    pub fn collect_young(&mut self, roots: Vec<Value>, mark: GcMark) -> usize {
        self.collect_from(roots, Some(mark), &[], &mut |_, _| {}).0
    }

    fn collect_from(&mut self, roots: Vec<Value>, mark: Option<GcMark>, in_use: &[u16], realm_roots: &mut dyn FnMut(u16, &mut Vec<Value>)) -> (usize, Vec<bool>) {
        self.peak_bytes.set(self.peak_bytes.get().max(self.bytes.get()));
        let mut tracer = Tracer { work: roots, parked: Vec::new(), long: Vec::new(), weak: Vec::new(), weak_refs: Vec::new(), shapes_seen: vec![false; self.shapes.len()], realms_seen: Vec::new(), new_realms: Vec::new() };
        for id in in_use {
            tracer.see_realm(*id);
        }
        // The bytes of the blocks that the live items own. The mark phase adds each live item one time.
        let mut live_bytes = 0usize;
        // A full collection of a heap with guest realms examines the two accounts one after the other:
        // `guest` is true while the work list has the values of the guest account. `live_bytes` and `slots`
        // count for the account of the work list, and `other_live` and `other_slots` keep the numbers of
        // the other account.
        // An object goes to the work list of the account of its realm. Each other value stays in the work
        // list of the object that refers to it. The roots start in the host account.
        let accounts = mark.is_none() && self.guest.realms.contains(&true);
        let (mut guest, mut other_live, mut slots, mut other_slots) = (false, 0usize, 0usize, 0usize);
        let before = self.bytes.get();
        self.objects.begin(mark.map(|m| m.objects), false, |_, _| {});
        self.cells.begin(mark.map(|m| m.cells), false, |_, _| {});
        // The positions of `Arena::next_old` in the objects and in the cells. A full collection has no old item.
        let (mut old_objects, mut old_cells) = if mark.is_some() { (0, 0) } else { (usize::MAX, usize::MAX) };
        self.strings.begin(mark.map(|m| m.strings), true, |_, s| live_bytes += string_bytes(s));
        self.bigints.begin(mark.map(|m| m.bigints), true, |_, b| live_bytes += bigint_bytes(b));
        self.symbols.begin(mark.map(|m| m.symbols), true, |_, s| live_bytes += symbol_bytes(&s.description));
        for sid in &self.atom_strs {
            if self.strings.mark(sid.0) {
                live_bytes += string_bytes(self.strings.get(sid.0));
            }
        }
        // A registered symbol stays: `Symbol.for` must give the same symbol again.
        for s in self.symbol_registry.values() {
            if self.symbols.mark(s.0) {
                live_bytes += symbol_bytes(&self.symbols.get(s.0).description);
            }
        }
        loop {
            while let Some(v) = tracer.work.pop() {
                if let Some(o) = v.as_obj() {
                    if accounts && !self.objects.is_marked(o.0) && self.objects.slot(o.0).is_some_and(|ob| self.realm_is_guest(ob.realm) != guest) {
                        tracer.parked.push(v);
                    } else if self.objects.mark(o.0) {
                        live_bytes += self.trace_object(o, &mut tracer);
                        slots += Arena::<Object>::SLOT;
                    }
                } else if let Some(s) = v.as_str() {
                    // A rope refers to its two parts.
                    if self.strings.mark(s.0) {
                        let st = self.strings.get(s.0);
                        live_bytes += string_bytes(st);
                        slots += Arena::<JsString>::SLOT;
                        if let Some((l, r)) = st.rope.get() {
                            tracer.work.extend([Value::str(l), Value::str(r)]);
                        }
                    }
                } else if let Some(b) = v.as_big() {
                    if self.bigints.mark(b.0) {
                        live_bytes += bigint_bytes(self.bigints.get(b.0));
                        slots += Arena::<Rc<BigInt>>::SLOT;
                    }
                } else if let Some(c) = v.as_cell() {
                    if self.cells.mark(c.0) {
                        tracer.work.push(*self.cells.get(c.0));
                        slots += Arena::<Value>::SLOT;
                    }
                } else if let Some(o) = v.later_source() {
                    tracer.work.push(Value::obj(o));
                } else if let Some(s) = v.as_sym() {
                    if self.symbols.mark(s.0) {
                        live_bytes += symbol_bytes(&self.symbols.get(s.0).description);
                        slots += Arena::<SymbolData>::SLOT;
                    }
                }
            }
            // A collection of the young items: an older item is a root. The mark phase traces it, because it
            // can refer to a young item.
            if old_objects != usize::MAX {
                if !self.objects.next_old(&mut old_objects, &mut tracer.work, |i| Value::obj(ObjId(i))) {
                    old_objects = usize::MAX;
                }
                continue;
            }
            if old_cells != usize::MAX {
                if !self.cells.next_old(&mut old_cells, &mut tracer.work, |i| Value::cell(CellId(i))) {
                    old_cells = usize::MAX;
                }
                continue;
            }
            // The next part of a long array. The array is an object of the account that the loop examines
            // now: the other account gets its turn only when this list is empty.
            if let Some((o, at)) = tracer.long.pop() {
                if let ObjectKind::Array(a) = &self.obj(o).kind {
                    let end = (at + LONG_PART).min(a.elems.len());
                    tracer.work.extend(a.elems[at..end].iter().filter(|v| v.is_heap()));
                    if end < a.elems.len() {
                        tracer.long.push((o, end));
                    }
                }
                if let Some(crate::wasm::WasmObject::Table(table)) = crate::wasm::wasm_object(self, Value::obj(o)) {
                    let end = (at + LONG_PART).min(table.elems.len());
                    table.trace(at..end, &mut tracer);
                    if end < table.elems.len() {
                        tracer.long.push((o, end));
                    }
                }
                continue;
            }
            // Ephemerons: the value of a weak entry is live only if its key is live.
            // A value that becomes live can make more keys live. Thus repeat until nothing changes.
            // The value goes to the work list of the account of the WeakMap.
            for o in &tracer.weak {
                let ob = self.obj(*o);
                if let ObjectKind::WeakMap(m) | ObjectKind::WeakSet(m) = &ob.kind {
                    let list = if accounts && self.realm_is_guest(ob.realm) != guest { &mut tracer.parked } else { &mut tracer.work };
                    for (k, v) in m.iter() {
                        if self.is_marked(k) && !self.is_marked(v) {
                            list.push(v);
                        }
                    }
                }
            }
            // An object of a realm makes the built-in objects and the declarations of that realm live.
            for id in std::mem::take(&mut tracer.new_realms) {
                let list = if accounts && self.realm_is_guest(id) != guest { &mut tracer.parked } else { &mut tracer.work };
                realm_roots(id, list);
            }
            if !tracer.work.is_empty() {
                continue;
            }
            if tracer.parked.is_empty() {
                break;
            }
            // The turn of the other account.
            std::mem::swap(&mut tracer.work, &mut tracer.parked);
            std::mem::swap(&mut live_bytes, &mut other_live);
            std::mem::swap(&mut slots, &mut other_slots);
            guest = !guest;
        }
        let guest_live = match (accounts, guest) {
            (false, _) => 0,
            (true, true) => live_bytes + slots,
            (true, false) => other_live + other_slots,
        };
        live_bytes += other_live;
        // Remove the weak entries whose key is not live.
        let Heap { objects, strings, bigints, symbols, finalize_ready, .. } = self;
        let Arena { chunks, marks, .. } = objects;
        let live = |v: Value| {
            if let Some(o) = v.as_obj() {
                marks[o.0 as usize] & MARKED != 0
            } else if let Some(s) = v.as_sym() {
                symbols.is_marked(s.0)
            } else if let Some(s) = v.as_str() {
                strings.is_marked(s.0)
            } else if let Some(b) = v.as_big() {
                bigints.is_marked(b.0)
            } else {
                true
            }
        };
        fn object(chunks: &mut [Option<Chunk<Object>>], o: ObjId) -> Option<&mut Object> {
            chunks.get_mut(o.0 as usize >> CHUNK_SHIFT).and_then(Option::as_mut).and_then(|c| c[o.0 as usize & (CHUNK - 1)].as_mut())
        }
        for o in &tracer.weak {
            if let Some(Object { kind: ObjectKind::WeakMap(m) | ObjectKind::WeakSet(m), .. }) = object(chunks, *o) {
                m.retain_keys(live);
            }
        }
        // Clear each WeakRef whose target is not live. Move the held values of the dead targets of each
        // FinalizationRegistry to its cleanup list. The two steps use the same marks. Thus a script cannot
        // see a target through one of them after the other lost it.
        for o in &tracer.weak_refs {
            match object(chunks, *o).map(|ob| &mut ob.kind) {
                Some(ObjectKind::WeakRef(target)) => {
                    if !live(*target) {
                        *target = Value::UNDEFINED;
                    }
                }
                Some(ObjectKind::FinalizationRegistry(r)) => {
                    if r.sweep(live) {
                        finalize_ready.push(*o);
                    }
                }
                _ => {}
            }
        }
        // An inline cache holds the id of the prototype that has the property. The sweep can free that object.
        self.new_epoch();
        // A dictionary shape belongs to one object. Its dictionary goes away with the object, and
        // `make_dict` uses the shape again.
        let (shapes, free_dicts) = (&mut self.shapes, &mut self.free_dicts);
        let freed = self.objects.sweep(mark.map(|m| m.objects), |o| {
            if let Some(d) = &mut shapes[o.shape.0 as usize].dict {
                **d = Dict::default();
                free_dicts.push(o.shape);
            }
        }) + self.strings.sweep(mark.map(|m| m.strings), |_| {})
            + self.cells.sweep(mark.map(|m| m.cells), |_| {})
            + self.bigints.sweep(mark.map(|m| m.bigints), |_| {})
            + self.symbols.sweep(mark.map(|m| m.symbols), |_| {});
        if mark.is_none() {
            self.sweep_shapes(&tracer.shapes_seen);
            self.sweep_script_names();
        }
        // The collection did not examine the items that are older than the mark. They stay in the count.
        self.allocated.set(mark.map_or(0, |m| m.allocated));
        self.bytes.set(live_bytes + self.slot_bytes() + self.fixed_bytes + self.extra_bytes + self.code_bytes.get());
        self.bytes_part.set(0);
        let after = self.bytes.get();
        match mark {
            // A full collection: the count of the guest account is exact again.
            None => {
                self.guest.peak.set(self.guest.peak.get().max(self.guest_bytes()));
                self.guest.bytes = guest_live + self.guest.fixed + self.guest.code.get();
                self.guest.at = after;
                self.guest.from = 0;
                self.guest.exact = true;
                self.set_guest_goal();
            }
            // The collection freed only items that the guest account made after it became current: the
            // count of the guest account becomes smaller with `bytes`.
            Some(m) if self.guest.current && m.allocated >= self.guest.from => {
                self.guest.at = self.guest.at.min(after);
                self.guest.exact = false;
            }
            // The collection can have freed items of the other account: the guest account keeps its count.
            Some(_) => {
                self.guest.bytes += if self.guest.current { before.saturating_sub(self.guest.at) } else { 0 };
                self.guest.at = after;
                self.guest.from = usize::MAX;
                self.guest.exact &= !self.guest.current;
            }
        }
        self.apply_limit();
        self.tune();
        self.gc_count += 1;
        (freed, tracer.realms_seen)
    }

    /// The bytes of the heap by part (`Vm::heap_parts`). `held` is the code that no function object needs to hold.
    pub(crate) fn parts(&self, held: &[Rc<crate::bytecode::FunctionProto>]) -> HeapParts {
        use crate::bytecode::FunctionProto;
        use std::mem::size_of;
        let mut p = HeapParts { total: self.bytes.get(), ..HeapParts::default() };
        let mut work: Vec<Rc<FunctionProto>> = held.to_vec();
        for i in 0..self.objects.len as u32 {
            let Some(o) = self.objects.slot(i) else { continue };
            let bytes = Arena::<Object>::SLOT + o.slots.capacity() * 8 + o.private.bytes() + kind_bytes(&o.kind);
            match &o.kind {
                ObjectKind::Closure(c) => {
                    work.push(c.proto.clone());
                    p.function_objects += bytes;
                }
                ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. } | ObjectKind::Bound { .. } | ObjectKind::Later(_) => p.function_objects += bytes,
                _ => p.other_objects += bytes,
            }
            p.dictionaries += self.shape(o.shape).dict.as_ref().map_or(0, |d| d.bytes());
        }
        let (mut seen, mut sources) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        while let Some(f) = work.pop() {
            if !seen.insert(f.id) {
                continue;
            }
            if sources.insert(Rc::as_ptr(&f.origin)) {
                p.source += f.origin.source.heap_bytes();
            }
            let (code, caches) = (std::mem::size_of_val(&f.code[..]), f.caches.len() * size_of::<crate::ic::IcEntry>());
            p.code += code;
            p.caches += caches;
            p.positions += f.positions.len();
            p.functions += size_of::<FunctionProto>();
            p.constants += f.bytes - code - caches - f.positions.len() - size_of::<FunctionProto>();
            p.function_count += 1;
            work.extend(f.protos.iter().cloned());
            work.extend(f.later.iter().filter_map(|l| l.code()).cloned());
            p.waiting_count += f.later.as_ref().is_some_and(|l| l.code().is_none()) as usize;
        }
        for (s, info) in self.shapes.iter().zip(&self.shape_info) {
            if info & SHAPE_FREE == 0 {
                p.shapes += shape_bytes(s) + if info & SHAPE_ENTRY != 0 { ENTRY_BYTES } else { 0 };
            }
        }
        for i in 0..self.strings.len as u32 {
            p.strings_and_cells += self.strings.slot(i).map_or(0, |s| Arena::<JsString>::SLOT + string_bytes(s));
        }
        p.strings_and_cells += self.cells.live() * Arena::<Value>::SLOT + self.symbols.live() * Arena::<SymbolData>::SLOT + self.bigints.live() * Arena::<Rc<BigInt>>::SLOT;
        p.names = self.atom_strs.len() * ATOM_BYTES;
        let sum = p.source + p.code + p.caches + p.constants + p.positions + p.functions + p.function_objects + p.other_objects + p.dictionaries + p.shapes + p.strings_and_cells + p.names;
        p.rest = p.total.saturating_sub(sum);
        p
    }

    /// Whether the mark phase reached this value. A value that is not in the heap is always live.
    fn is_marked(&self, v: Value) -> bool {
        if let Some(o) = v.as_obj() {
            self.objects.is_marked(o.0)
        } else if let Some(s) = v.as_str() {
            self.strings.is_marked(s.0)
        } else if let Some(b) = v.as_big() {
            self.bigints.is_marked(b.0)
        } else if let Some(s) = v.as_sym() {
            self.symbols.is_marked(s.0)
        } else {
            true
        }
    }

    /// Whether `v` refers to an item that is there. A number that looks like a reference can refer to a free slot.
    pub(crate) fn is_item(&self, v: Value) -> bool {
        if let Some(o) = v.as_obj().or(v.later_source()) {
            self.objects.slot(o.0).is_some()
        } else if let Some(s) = v.as_str() {
            self.strings.slot(s.0).is_some()
        } else if let Some(b) = v.as_big() {
            self.bigints.slot(b.0).is_some()
        } else if let Some(s) = v.as_sym() {
            self.symbols.slot(s.0).is_some()
        } else {
            v.as_cell().is_some_and(|c| self.cells.slot(c.0).is_some())
        }
    }

    /// Add the values that the object refers to to the work list. Return the bytes of the blocks that it owns.
    fn trace_object(&self, o: ObjId, t: &mut Tracer) -> usize {
        let obj = self.obj(o);
        let shape = self.shape(obj.shape);
        let mut bytes = obj.slots.capacity() * 8 + obj.private.bytes() + kind_bytes(&obj.kind);
        if let Some(d) = &shape.dict {
            bytes += d.bytes();
        }
        // A function needs the state of its realm when a script calls it. All objects keep their realm, so that
        // the rule is simple: a realm lives as long as one of its objects.
        t.see_realm(obj.realm);
        if let ObjectKind::ShadowRealm(id) = &obj.kind {
            t.see_realm(*id);
        }
        t.work.push(shape.proto);
        if obj.marks & MARK_KEPT != 0 {
            t.work.push(Value::obj(self.kept[&o.0]));
        }
        t.work.extend(obj.slots.iter().filter(|v| v.is_heap()));
        // The symbols that are property keys. All objects of one shape have the same keys. Thus one look at
        // each shape is sufficient.
        let mut sid = obj.shape;
        while !t.shapes_seen[sid.0 as usize] {
            t.shapes_seen[sid.0 as usize] = true;
            let shape = self.shape(sid);
            if let Some(d) = &shape.dict {
                t.work.extend(d.iter().filter_map(|(k, _)| if let PropKey::Symbol(s) = k { Some(Value::sym(s)) } else { None }));
                break;
            }
            if shape.len == 0 {
                break;
            }
            if let PropKey::Symbol(s) = shape.key {
                t.work.push(Value::sym(s));
            }
            sid = shape.parent.unwrap();
        }
        for (name, e) in obj.private.iter() {
            t.work.push(Value::sym(*name));
            match e {
                PrivateElement::Field(v) | PrivateElement::Method(v) => t.work.push(*v),
                PrivateElement::Accessor(g, s) => t.work.extend([*g, *s]),
            }
        }
        match &obj.kind {
            // An array of numbers can be large. The work list gets only the values that are in the heap.
            // The elements of a long array go into the work list in parts (`Tracer::long`).
            ObjectKind::Array(a) if a.elems.len() > LONG_PART => t.long.push((o, 0)),
            ObjectKind::Array(a) => t.work.extend(a.elems.iter().filter(|v| v.is_heap())),
            ObjectKind::Closure(c) => {
                for cell in c.upvalues.iter() {
                    t.work.push(Value::cell(*cell));
                }
                t.work.push(c.home);
                t.work.push(c.fields);
            }
            ObjectKind::Bound { target, this, args } => {
                t.work.push(*target);
                t.work.push(*this);
                t.work.extend_from_slice(args);
            }
            ObjectKind::String(s) => t.work.push(Value::str(*s)),
            ObjectKind::BigInt(b) => t.work.push(Value::big(*b)),
            ObjectKind::Symbol(s) => t.work.push(Value::sym(*s)),
            ObjectKind::ForIn(st) => t.work.push(st.object),
            ObjectKind::ArrayIter { target, .. } | ObjectKind::StringIter { target, .. } => t.work.push(*target),
            ObjectKind::Generator(g) => {
                if let Some(p) = g.promise {
                    t.work.push(Value::obj(p));
                }
                if let Some(f) = &g.frame {
                    t.work.extend_from_slice(&f.regs);
                    t.work.extend_from_slice(&f.args);
                    t.work.push(f.this);
                    t.work.push(f.new_target);
                    if let Some(o) = f.func {
                        t.work.push(Value::obj(o));
                    }
                    for c in f.upvalues.iter() {
                        t.work.push(Value::cell(*c));
                    }
                }
            }
            ObjectKind::NativeClosure { data, .. } => t.work.extend_from_slice(data),
            ObjectKind::Later(l) => l.trace(&mut t.work),
            ObjectKind::AsyncGenerator(a) => {
                t.work.push(Value::obj(a.inner));
                for (_, v, (p, r, j)) in a.queue.iter() {
                    t.work.extend([*v, *p, *r, *j]);
                }
            }
            ObjectKind::AsyncFromSyncIter { iter, next } => t.work.extend([*iter, *next]),
            ObjectKind::Promise(p) => {
                t.work.push(p.result);
                for r in p.fulfill.iter().chain(p.reject.iter()) {
                    r.trace(&mut t.work);
                }
            }
            ObjectKind::Host(h) => h.trace(t),
            ObjectKind::MappedArguments(map) => t.work.extend(map.iter().flatten().map(|c| Value::cell(*c))),
            ObjectKind::Map(m) | ObjectKind::Set(m) => {
                for (k, v) in m.iter() {
                    t.work.push(k);
                    t.work.push(v);
                }
            }
            ObjectKind::WeakMap(_) | ObjectKind::WeakSet(_) => t.weak.push(o),
            ObjectKind::MapIter(i) | ObjectKind::SetIter(i) => t.work.push(i.target),
            ObjectKind::WeakRef(_) => t.weak_refs.push(o),
            ObjectKind::FinalizationRegistry(r) => {
                r.trace(t);
                t.weak_refs.push(o);
            }
            ObjectKind::Proxy { target, handler, .. } => t.work.extend([*target, *handler]),
            ObjectKind::IterHelper(d) => d.trace(&mut t.work),
            ObjectKind::DisposableStack(d) => d.trace(&mut t.work),
            ObjectKind::TypedArray(d) | ObjectKind::DataView(d) => t.work.push(Value::obj(d.buffer)),
            ObjectKind::RegExpStringIter { regexp, string, .. } => t.work.extend([*regexp, *string]),
            ObjectKind::RegExp(_) | ObjectKind::Temporal(_) | ObjectKind::RawJson => {}
            ObjectKind::Intl(i) => t.work.extend_from_slice(&i.values),
            ObjectKind::Wasm(w) => match &**w {
                crate::wasm::WasmObject::Table(table) if table.elems.len() > LONG_PART => t.long.push((o, 0)),
                w => w.trace(t),
            },
            ObjectKind::Namespace { exports, .. } => {
                for (_, c) in exports {
                    t.work.push(Value::cell(*c));
                }
            }
            ObjectKind::Ordinary
            | ObjectKind::HtmlDda
            | ObjectKind::ShadowRealm(_)
            | ObjectKind::Native { .. }
            | ObjectKind::Error(_)
            | ObjectKind::Boolean(_)
            | ObjectKind::Number(_)
            | ObjectKind::Date(_)
            | ObjectKind::ArrayBuffer(_)
            | ObjectKind::ModuleSource(_)
            | ObjectKind::Arguments => {}
        }
        bytes
    }
}

/// The "array index" in the specification: the canonical decimal form of 0 to 2^32-2.
pub fn array_index(s: &[u16]) -> Option<u32> {
    if s.is_empty() || s.len() > 10 {
        return None;
    }
    if s[0] == b'0' as u16 {
        return if s.len() == 1 { Some(0) } else { None };
    }
    let mut n: u64 = 0;
    for &c in s {
        if !(b'0' as u16..=b'9' as u16).contains(&c) {
            return None;
        }
        n = n * 10 + (c - b'0' as u16) as u64;
    }
    if n < u32::MAX as u64 {
        Some(n as u32)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_order_gives_same_shape() {
        let mut h = Heap::new();
        let (a, b) = (h.atom("a"), h.atom("b"));
        let o1 = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        let o2 = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        for o in [o1, o2] {
            h.add_prop(o, PropKey::Atom(a), WEC, Value::int(1), Value::UNDEFINED);
            h.add_prop(o, PropKey::Atom(b), WEC, Value::int(2), Value::UNDEFINED);
        }
        assert_eq!(h.obj(o1).shape, h.obj(o2).shape);
        assert_eq!(h.lookup(o1, PropKey::Atom(b)), Some((1, WEC)));
        h.remove_prop(o1, PropKey::Atom(a));
        assert_ne!(h.obj(o1).shape, h.obj(o2).shape);
        assert_eq!(h.lookup(o1, PropKey::Atom(a)), None);
        assert_eq!(h.lookup(o1, PropKey::Atom(b)), Some((1, WEC)));
    }

    #[test]
    fn properties_are_found_when_many() {
        let mut h = Heap::new();
        let o = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        for i in 0..200 {
            let k = PropKey::Atom(h.atom(&format!("p{i}")));
            h.add_prop(o, k, WEC, Value::int(i), Value::UNDEFINED);
        }
        for i in 0..200 {
            let k = PropKey::Atom(h.atom(&format!("p{i}")));
            let (slot, _) = h.lookup(o, k).unwrap();
            assert_eq!(h.obj(o).slots[slot as usize], Value::int(i));
        }
        assert_eq!(h.shape_keys(h.obj(o).shape).len(), 200);
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn the_realm_field_does_not_grow_the_object() {
        assert_eq!(std::mem::size_of::<Object>(), std::mem::size_of::<ObjectKind>() + 40);
    }

    #[test]
    fn collects_unreachable_cycle() {
        let mut h = Heap::new();
        let k = PropKey::Atom(h.atom("other"));
        let a = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        let b = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        h.add_prop(a, k, WEC, Value::obj(b), Value::UNDEFINED);
        h.add_prop(b, k, WEC, Value::obj(a), Value::UNDEFINED);
        let keep = h.alloc_object(Value::NULL, ObjectKind::Ordinary);
        let freed = h.collect(vec![Value::obj(keep)]);
        assert_eq!(freed, 2);
        assert_eq!(h.objects.live(), 1);
    }

    #[test]
    fn array_index_form() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(array_index(&u("0")), Some(0));
        assert_eq!(array_index(&u("42")), Some(42));
        assert_eq!(array_index(&u("01")), None);
        assert_eq!(array_index(&u("4294967294")), Some(4294967294));
        assert_eq!(array_index(&u("4294967295")), None);
        assert_eq!(array_index(&u("-1")), None);
    }
}
