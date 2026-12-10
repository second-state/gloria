//! Heap: the areas for objects, strings, and boxes; the shape table; the intern table for property names; the symbol table; GC.
//! See docs/js-engine-design.md, sections 2 and 3.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use crate::builtins::arraybuffer::{BufferData, ViewData};
use crate::builtins::collections::{CollIter, FinRegData, MapData};
use crate::builtins::disposable::DisposableData;
use crate::builtins::iterator::IterHelperData;
use crate::bytecode::FunctionProto;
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

/// One area: an array of one kind of item, with mark bits and a free list.
pub struct Arena<T> {
    items: Vec<Option<T>>,
    marks: Vec<bool>,
    free: Vec<u32>,
}

impl<T> Arena<T> {
    fn new() -> Self {
        Arena { items: Vec::new(), marks: Vec::new(), free: Vec::new() }
    }
    fn alloc(&mut self, item: T) -> u32 {
        if let Some(i) = self.free.pop() {
            self.items[i as usize] = Some(item);
            i
        } else {
            self.items.push(Some(item));
            self.marks.push(false);
            (self.items.len() - 1) as u32
        }
    }
    #[inline]
    fn get(&self, i: u32) -> &T {
        self.items[i as usize].as_ref().expect("reference to a collected slot")
    }
    #[inline]
    fn get_mut(&mut self, i: u32) -> &mut T {
        self.items[i as usize].as_mut().expect("reference to a collected slot")
    }
    /// Mark. Return whether it was not marked before (and the slot is live).
    fn mark(&mut self, i: u32) -> bool {
        let i = i as usize;
        if i >= self.items.len() || self.marks[i] || self.items[i].is_none() {
            return false;
        }
        self.marks[i] = true;
        true
    }
    fn sweep(&mut self) -> usize {
        let mut freed = 0;
        for i in 0..self.items.len() {
            if self.marks[i] {
                self.marks[i] = false;
            } else if self.items[i].is_some() {
                self.items[i] = None;
                self.free.push(i as u32);
                freed += 1;
            }
        }
        freed
    }
    pub fn live(&self) -> usize {
        self.items.len() - self.free.len()
    }
}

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
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// The work list for marking.
pub struct Tracer {
    pub(crate) work: Vec<Value>,
    /// The WeakMap and WeakSet objects that the mark phase found. Their entries are ephemerons.
    pub(crate) weak: Vec<ObjId>,
}

impl Tracer {
    pub fn mark(&mut self, v: Value) {
        self.work.push(v);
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
    Promise(Box<PromiseData>),
    AsyncGenerator(Box<AsyncGenData>),
    /// An async iterator that wraps a sync iterator: the iterator and its next method.
    AsyncFromSyncIter { iter: Value, next: Value },
    Bound { target: Value, this: Value, args: Vec<Value> },
    Error,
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
    /// Known debt: the reference is strong. The target is never collected before the WeakRef.
    WeakRef(Value),
    /// Known debt: the references are strong. The cleanup callback never runs.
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
}

/// A private element of an object (`#x`). The key is the private name of one class evaluation.
#[derive(Clone, Copy)]
pub enum PrivateElement {
    Field(Value),
    Method(Value),
    Accessor(Value, Value),
}

pub struct Object {
    pub shape: ShapeId,
    pub slots: Vec<Value>,
    pub extensible: bool,
    /// The realm that was current when the object was made. For a function, it is the realm of the function.
    /// The field uses bytes that were padding before.
    pub realm: u16,
    /// The object is, or was, the prototype of an object. A change of its properties can make an inline cache
    /// wrong, thus such a change starts a new epoch (`Heap::epoch`). The field uses a byte that was padding before.
    pub is_proto: bool,
    pub kind: ObjectKind,
    /// Private elements. They are not properties: no shape, no prototype chain, no proxy trap.
    pub private: Vec<(SymId, PrivateElement)>,
}

/// Dictionary shape: only one object owns it. It can change in place.
pub struct Dict {
    pub table: FastMap<PropKey, (u32, u8)>,
    pub order: Vec<PropKey>,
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
    transitions: FastMap<(PropKey, u8), ShapeId>,
    /// The lookup table that is built when there are more than 8 properties.
    table: Option<FastMap<PropKey, (u32, u8)>>,
    pub dict: Option<Box<Dict>>,
    /// An inline cache holds this dictionary shape. A property that is removed or changed starts a new epoch.
    pub(crate) ic_cached: bool,
    /// A property with an index key is, or was, in the shape. The fast path that adds an element to an array uses it.
    pub(crate) has_index: bool,
}

const TABLE_MIN: u32 = 8;
pub(crate) const DICT_MIN: u32 = 64;
/// The smallest length of a rope. A shorter result of a concatenation is a copy.
const ROPE_MIN: usize = 24;
/// The last value of `Heap::epoch`. See `Heap::new_epoch`.
pub const IC_EPOCH_END: u32 = u32::MAX;

pub struct Heap {
    pub objects: Arena<Object>,
    pub strings: Arena<JsString>,
    pub cells: Arena<Value>,
    /// The BigInt values. A value does not change after it is allocated.
    pub bigints: Arena<Rc<BigInt>>,
    pub shapes: Vec<Shape>,
    roots_by_proto: FastMap<u64, ShapeId>,
    atoms: HashMap<Rc<[u16]>, Atom>,
    atom_strs: Vec<StrId>,
    pub symbols: Vec<SymbolData>,
    pub symbol_registry: HashMap<Rc<[u16]>, SymId>,
    /// The number of items allocated since the last collection.
    pub allocated: usize,
    pub gc_threshold: usize,
    pub gc_count: usize,
    /// The name of the script or module that the compiler compiles now. `import()` and `import.meta` record it.
    pub referrer: Atom,
    /// The current realm. Each new object records it. `Vm::switch_realm` changes it.
    pub realm_id: u16,
    /// An object with the `[[IsHTMLDDA]]` slot exists. `ToBoolean`, `typeof`, and `==` look at the object kind only then.
    pub has_html_dda: bool,
    /// The epoch of the inline caches. A cache entry that depends on more than the shape of the receiver records
    /// the epoch and is valid only in this epoch. See `ic.rs`. The value `IC_EPOCH_END` means "never valid".
    pub epoch: u32,
    /// The strings of one ASCII character. They are the strings of atoms, thus the GC does not collect them.
    char_strs: Vec<Value>,
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

impl Heap {
    pub fn new() -> Heap {
        let mut heap = Heap {
            objects: Arena::new(),
            strings: Arena::new(),
            cells: Arena::new(),
            bigints: Arena::new(),
            shapes: Vec::new(),
            roots_by_proto: FastMap::default(),
            atoms: HashMap::new(),
            atom_strs: Vec::new(),
            symbols: Vec::new(),
            symbol_registry: HashMap::new(),
            allocated: 0,
            gc_threshold: 200_000,
            gc_count: 0,
            referrer: Atom(0),
            realm_id: 0,
            has_html_dda: false,
            epoch: 1,
            char_strs: Vec::new(),
        };
        heap.referrer = heap.atom("");
        for c in 0..128 {
            let a = heap.atom_u16(&[c]);
            heap.char_strs.push(heap.atom_value(a));
        }
        heap
    }

    // ---- Strings and property names ----

    pub fn alloc_str(&mut self, data: Rc<[u16]>) -> StrId {
        self.allocated += 1 + data.len() / 64;
        let len = data.len();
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
        self.allocated += 1;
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
        self.atom_strs.push(sid);
        self.atoms.insert(data, a);
        a
    }
    pub fn atom(&mut self, s: &str) -> Atom {
        let mut buf = [0u16; ASCII_BUF];
        if let Some(v) = ascii_units(s, &mut buf) {
            return self.atom_u16(v);
        }
        let v: Vec<u16> = s.encode_utf16().collect();
        self.atom_u16(&v)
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
        self.symbols.push(SymbolData { description });
        SymId((self.symbols.len() - 1) as u32)
    }

    // ---- BigInts ----

    pub fn alloc_bigint(&mut self, b: Rc<BigInt>) -> Value {
        self.allocated += 1 + b.len() / 16;
        Value::big(BigId(self.bigints.alloc(b)))
    }
    #[inline]
    pub fn bigint(&self, id: BigId) -> &Rc<BigInt> {
        self.bigints.get(id.0)
    }

    // ---- Boxes ----

    pub fn alloc_cell(&mut self, v: Value) -> CellId {
        self.allocated += 1;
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
            if !p.is_proto {
                p.is_proto = true;
            }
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
            transitions: FastMap::default(),
            table: None,
            dict: None,
            ic_cached: false,
            has_index: false,
        });
        self.roots_by_proto.insert(proto.bits(), id);
        id
    }

    fn push_shape(&mut self, s: Shape) -> ShapeId {
        self.shapes.push(s);
        ShapeId((self.shapes.len() - 1) as u32)
    }

    #[inline]
    pub fn shape(&self, id: ShapeId) -> &Shape {
        &self.shapes[id.0 as usize]
    }

    /// Find a key in a shape. Return (slot index, attributes).
    pub fn shape_lookup(&self, id: ShapeId, key: PropKey) -> Option<(u32, u8)> {
        let mut s = self.shape(id);
        if let Some(d) = &s.dict {
            return d.table.get(&key).copied();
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
            return d.order.iter().map(|k| (*k, d.table[k].1)).collect();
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
        if let Some(n) = self.shape(id).transitions.get(&(key, flags)) {
            return *n;
        }
        let parent = self.shape(id);
        let slot = parent.slot_count;
        let len = parent.len + 1;
        let width = if flags & ACCESSOR != 0 { 2 } else { 1 };
        let table = if len >= TABLE_MIN {
            let mut t = match &parent.table {
                Some(t) => t.clone(),
                None => {
                    let mut t = FastMap::default();
                    let mut s = parent;
                    while s.len > 0 {
                        t.insert(s.key, (s.slot, s.flags));
                        s = self.shape(s.parent.unwrap());
                    }
                    t
                }
            };
            t.insert(key, (slot, flags));
            Some(t)
        } else {
            None
        };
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
            transitions: FastMap::default(),
            table,
            dict: None,
            ic_cached: false,
            has_index,
        });
        self.shapes[id.0 as usize].transitions.insert((key, flags), new);
        new
    }

    /// Change the object to a dictionary shape that only it owns. Do nothing if it already has one.
    fn make_dict(&mut self, o: ObjId) {
        let sid = self.objects.get(o.0).shape;
        if self.shape(sid).dict.is_some() {
            return;
        }
        let mut table = FastMap::default();
        let mut order = Vec::new();
        let mut s = self.shape(sid);
        let (proto, slot_count, len, has_index) = (s.proto, s.slot_count, s.len, s.has_index);
        while s.len > 0 {
            table.insert(s.key, (s.slot, s.flags));
            order.push(s.key);
            s = self.shape(s.parent.unwrap());
        }
        order.reverse();
        let new = self.push_shape(Shape {
            parent: None,
            proto,
            key: PropKey::Index(0),
            flags: 0,
            slot: 0,
            slot_count,
            len,
            transitions: FastMap::default(),
            table: None,
            dict: Some(Box::new(Dict { table, order })),
            ic_cached: false,
            has_index,
        });
        self.objects.get_mut(o.0).shape = new;
    }

    // ---- Objects ----

    pub fn alloc_object(&mut self, proto: Value, kind: ObjectKind) -> ObjId {
        let shape = self.root_shape(proto);
        self.allocated += 2;
        ObjId(self.objects.alloc(Object { shape, slots: Vec::new(), extensible: true, realm: self.realm_id, is_proto: false, kind, private: Vec::new() }))
    }
    #[inline]
    pub fn obj(&self, o: ObjId) -> &Object {
        self.objects.get(o.0)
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
        let ObjectKind::Array(a) = &mut self.obj_mut(o).kind else { return false };
        if i < n {
            a.elems[i] = v;
        } else {
            a.elems.push(v);
            a.length += 1;
        }
        true
    }
    pub fn proto_of(&self, o: ObjId) -> Value {
        self.shape(self.obj(o).shape).proto
    }
    pub fn set_proto(&mut self, o: ObjId, proto: Value) {
        if self.proto_of(o) == proto {
            return;
        }
        self.ic_changed(o);
        if let Some(p) = proto.as_obj() {
            self.obj_mut(p).is_proto = true;
        }
        self.make_dict(o);
        let sid = self.obj(o).shape;
        self.shapes[sid.0 as usize].proto = proto;
    }

    /// The object `o` gets a change that an inline cache cannot see in the shape id: its prototype changes, or a
    /// property is removed or gets other attributes. Start a new epoch if a cache entry can depend on the object:
    /// the object is a prototype, or a cache holds its dictionary shape. If the object has a shape that is not
    /// a dictionary shape, the change gives it a new shape, thus the entries for the old shape do not match.
    fn ic_changed(&mut self, o: ObjId) {
        let obj = self.obj(o);
        if obj.is_proto || self.shape(obj.shape).ic_cached {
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
        if self.obj(o).is_proto {
            self.new_epoch();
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
            d.table.insert(key, (slot, flags));
            d.order.push(key);
        } else {
            let new = self.shape_add(sid, key, flags);
            self.obj_mut(o).shape = new;
        }
        let obj = self.obj_mut(o);
        obj.slots.push(value);
        if flags & ACCESSOR != 0 {
            obj.slots.push(value2);
        }
    }

    /// Delete a property from the shape.
    pub fn remove_prop(&mut self, o: ObjId, key: PropKey) {
        self.ic_changed(o);
        self.make_dict(o);
        let sid = self.obj(o).shape;
        let s = &mut self.shapes[sid.0 as usize];
        let d = s.dict.as_mut().unwrap();
        if let Some((slot, flags)) = d.table.remove(&key) {
            d.order.retain(|k| *k != key);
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
        s.dict.as_mut().unwrap().table.insert(key, (slot, flags));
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
        let mut tracer = Tracer { work: roots, weak: Vec::new() };
        for sid in &self.atom_strs {
            self.strings.mark(sid.0);
        }
        loop {
            while let Some(v) = tracer.work.pop() {
                if let Some(o) = v.as_obj() {
                    if self.objects.mark(o.0) {
                        self.trace_object(o, &mut tracer);
                    }
                } else if let Some(s) = v.as_str() {
                    // A rope refers to its two parts.
                    if self.strings.mark(s.0) {
                        if let Some((l, r)) = self.strings.get(s.0).rope.get() {
                            tracer.work.extend([Value::str(l), Value::str(r)]);
                        }
                    }
                } else if let Some(b) = v.as_big() {
                    self.bigints.mark(b.0);
                } else if let Some(c) = v.as_cell() {
                    if self.cells.mark(c.0) {
                        tracer.work.push(*self.cells.get(c.0));
                    }
                }
            }
            // Ephemerons: the value of a weak entry is live only if its key is live.
            // A value that becomes live can make more keys live. Thus repeat until nothing changes.
            for o in &tracer.weak {
                if let ObjectKind::WeakMap(m) | ObjectKind::WeakSet(m) = &self.obj(*o).kind {
                    for (k, v) in m.iter() {
                        if self.is_marked(k) && !self.is_marked(v) {
                            tracer.work.push(v);
                        }
                    }
                }
            }
            if tracer.work.is_empty() {
                break;
            }
        }
        // Remove the weak entries whose key is not live.
        let Arena { items, marks, .. } = &mut self.objects;
        for o in &tracer.weak {
            if let Some(Object { kind: ObjectKind::WeakMap(m) | ObjectKind::WeakSet(m), .. }) = &mut items[o.0 as usize] {
                m.retain_keys(|k| k.as_obj().is_none_or(|k| marks[k.0 as usize]));
            }
        }
        // An inline cache holds the id of the prototype that has the property. The sweep can free that object.
        self.new_epoch();
        let freed = self.objects.sweep() + self.strings.sweep() + self.cells.sweep() + self.bigints.sweep();
        self.allocated = 0;
        self.gc_count += 1;
        freed
    }

    /// Whether the mark phase reached this value. A value that is not in the heap is always live. Symbols are not collected.
    fn is_marked(&self, v: Value) -> bool {
        if let Some(o) = v.as_obj() {
            self.objects.marks[o.0 as usize]
        } else if let Some(s) = v.as_str() {
            self.strings.marks[s.0 as usize]
        } else if let Some(b) = v.as_big() {
            self.bigints.marks[b.0 as usize]
        } else {
            true
        }
    }

    fn trace_object(&self, o: ObjId, t: &mut Tracer) {
        let obj = self.obj(o);
        t.work.push(self.shape(obj.shape).proto);
        t.work.extend_from_slice(&obj.slots);
        for (_, e) in &obj.private {
            match e {
                PrivateElement::Field(v) | PrivateElement::Method(v) => t.work.push(*v),
                PrivateElement::Accessor(g, s) => t.work.extend([*g, *s]),
            }
        }
        match &obj.kind {
            ObjectKind::Array(a) => t.work.extend_from_slice(&a.elems),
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
            ObjectKind::ForIn(st) => t.work.push(st.object),
            ObjectKind::ArrayIter { target, .. } | ObjectKind::StringIter { target, .. } => t.work.push(*target),
            ObjectKind::Generator(g) => {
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
            ObjectKind::WeakRef(v) => t.work.push(*v),
            ObjectKind::FinalizationRegistry(r) => r.trace(t),
            ObjectKind::Proxy { target, handler, .. } => t.work.extend([*target, *handler]),
            ObjectKind::IterHelper(d) => d.trace(&mut t.work),
            ObjectKind::DisposableStack(d) => d.trace(&mut t.work),
            ObjectKind::TypedArray(d) | ObjectKind::DataView(d) => t.work.push(Value::obj(d.buffer)),
            ObjectKind::RegExpStringIter { regexp, string, .. } => t.work.extend([*regexp, *string]),
            ObjectKind::RegExp(_) | ObjectKind::Temporal(_) | ObjectKind::RawJson => {}
            ObjectKind::Intl(i) => t.work.extend_from_slice(&i.values),
            ObjectKind::Namespace { exports, .. } => {
                for (_, c) in exports {
                    t.work.push(Value::cell(*c));
                }
            }
            ObjectKind::Ordinary
            | ObjectKind::HtmlDda
            | ObjectKind::ShadowRealm(_)
            | ObjectKind::Native { .. }
            | ObjectKind::Error
            | ObjectKind::Boolean(_)
            | ObjectKind::Number(_)
            | ObjectKind::Date(_)
            | ObjectKind::Symbol(_)
            | ObjectKind::ArrayBuffer(_)
            | ObjectKind::ModuleSource(_)
            | ObjectKind::Arguments => {}
        }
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
        assert_eq!(std::mem::size_of::<Object>(), std::mem::size_of::<ObjectKind>() + 56);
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
