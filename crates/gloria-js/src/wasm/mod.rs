//! WebAssembly: the decoder, the validator, the compiler to the internal code, and the interpreter.
//!
//! `builtins/webassembly.rs` has the JavaScript API. See docs/js-engine-design.md, section 5c.
//!
//! The bytes of a linear memory are the bytes of the ArrayBuffer that `WebAssembly.Memory.buffer` gives. Each
//! reference in a table, in a global variable, in an exception, or on the stack is a value that the collector of the
//! engine sees. Thus a different back end can replace `interp.rs` if it keeps these two rules: `interp::call` is the one
//! entry.

pub mod code;
pub mod compile;
pub mod interp;
pub mod module;
pub mod reader;
pub mod simd;
pub mod types;

use std::sync::Arc;

use crate::heap::{Heap, ObjectKind, Tracer};
use crate::value::{ObjId, Value};
use module::Module;
use types::*;

/// The state of an object of the WebAssembly API.
pub enum WasmObject {
    Module(Arc<Module>),
    /// `None` while the interpreter has the state.
    Instance(Option<Box<Instance>>),
    Memory(Memory),
    Table(Table),
    Global(Global),
    Tag(Tag),
    Exception(Exception),
}

/// The bits of a null reference, for each reference type.
pub const NULL: u64 = 0;

/// The bit that each reference to a function has.
const FUNC: u64 = 1 << 52;
/// The bits for the index of the function.
const FUNC_BITS: u32 = 20;
/// The largest number of functions and imported functions together.
pub const MAX_ALL_FUNCS: usize = 1 << FUNC_BITS;

/// The bits of the reference to the function `index` of an instance. The function is not an import from another
/// instance: one function has one reference.
pub fn func_ref(instance: ObjId, index: u32) -> u64 {
    FUNC | (instance.0 as u64) << FUNC_BITS | index as u64
}

/// The instance and the index of the function. `None` for the null reference.
#[inline]
pub fn func_parts(bits: u64) -> Option<(ObjId, u32)> {
    (bits & FUNC != 0).then_some((ObjId((bits >> FUNC_BITS) as u32), bits as u32 & (MAX_ALL_FUNCS as u32 - 1)))
}

/// A function that an instance imports.
#[derive(Clone, Copy)]
pub enum FuncImport {
    /// A function of an instance. The index is not the index of an import from another instance.
    Wasm(ObjId, u32),
    Host(Value),
}

pub struct Instance {
    pub module: Arc<Module>,
    /// The module object: the heap counts the bytes of the module there.
    pub module_object: ObjId,
    pub exports: Value,
    pub imports: Box<[FuncImport]>,
    pub tables: Box<[ObjId]>,
    pub memories: Box<[ObjId]>,
    /// The global variables that have an object.
    pub cells: Box<[ObjId]>,
    pub tags: Box<[ObjId]>,
    /// The values of the other global variables.
    pub globals: Box<[u64]>,
    /// The function objects that the instance gave to a script. A function has one object.
    pub funcs: std::collections::HashMap<u32, ObjId>,
    /// The segments that `data.drop` and `elem.drop` removed, and the active ones.
    pub dropped_data: Box<[bool]>,
    pub dropped_elems: Box<[bool]>,
}

impl Instance {
    fn bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Instance>()
            + self.imports.len() * size_of::<FuncImport>()
            + (self.tables.len() + self.memories.len() + self.cells.len() + self.tags.len()) * 4
            + self.globals.len() * 8
            + self.funcs.capacity() * 12
            + self.dropped_data.len()
            + self.dropped_elems.len()
    }
}

pub struct Memory {
    /// The ArrayBuffer that holds the bytes.
    pub buffer: ObjId,
    /// The maximum number of pages.
    pub max: Option<u32>,
}

pub struct Table {
    pub ty: ValType,
    pub elems: Vec<u64>,
    pub max: Option<u32>,
}

pub struct Global {
    pub ty: GlobalType,
    /// The value. A vector needs both numbers.
    pub bits: [u64; 2],
}

pub struct Tag {
    pub params: Box<[ValType]>,
    /// The tag takes each JavaScript value that is not a `WebAssembly.Exception`.
    pub js: bool,
}

pub struct Exception {
    pub tag: ObjId,
    pub types: Box<[ValType]>,
    /// The slots of the values.
    pub values: Box<[u64]>,
    pub stack: Value,
}

impl WasmObject {
    /// The bytes of the blocks that the object owns. The ArrayBuffer counts the bytes of a memory.
    pub fn bytes(&self) -> usize {
        match self {
            WasmObject::Module(m) => m.heap_bytes(),
            WasmObject::Instance(i) => i.as_ref().map_or(0, |i| i.bytes()),
            WasmObject::Table(t) => t.elems.capacity() * 8,
            WasmObject::Tag(t) => t.params.len(),
            WasmObject::Exception(e) => e.types.len() + e.values.len() * 8,
            WasmObject::Memory(_) | WasmObject::Global(_) => 0,
        }
    }

    pub(crate) fn trace(&self, t: &mut Tracer) {
        match self {
            WasmObject::Module(_) | WasmObject::Tag(_) => {}
            WasmObject::Instance(i) => {
                let Some(i) = i else { return };
                t.mark(Value::obj(i.module_object));
                t.mark(i.exports);
                for f in &i.imports {
                    t.mark(match f {
                        FuncImport::Wasm(o, _) => Value::obj(*o),
                        FuncImport::Host(v) => *v,
                    });
                }
                for o in i.tables.iter().chain(&i.memories).chain(&i.cells).chain(&i.tags).chain(i.funcs.values()) {
                    t.mark(Value::obj(*o));
                }
                for g in &i.module.globals {
                    if g.cell.is_none() {
                        trace_bits(g.ty.ty, i.globals.get(g.slot as usize).copied().unwrap_or(NULL), t);
                    }
                }
            }
            WasmObject::Memory(m) => t.mark(Value::obj(m.buffer)),
            WasmObject::Table(table) => table.trace(0..table.elems.len(), t),
            WasmObject::Global(g) => trace_bits(g.ty.ty, g.bits[0], t),
            WasmObject::Exception(e) => {
                t.mark(Value::obj(e.tag));
                t.mark(e.stack);
                let mut at = 0;
                for ty in &e.types {
                    trace_bits(*ty, e.values.get(at).copied().unwrap_or(NULL), t);
                    at += ty.slots() as usize;
                }
            }
        }
    }
}

impl Table {
    /// Trace a part of the elements: a large table must not make a work list of the same size.
    pub(crate) fn trace(&self, part: std::ops::Range<usize>, t: &mut Tracer) {
        let mut last = NULL;
        for e in &self.elems[part] {
            // Nearly all functions of a table are from one instance.
            let e = if self.ty == ValType::FuncRef { *e >> FUNC_BITS << FUNC_BITS } else { *e };
            if e != last {
                trace_bits(self.ty, e, t);
                last = e;
            }
        }
    }
}

/// The value that the collector must follow for a slot of the type `ty`.
fn trace_bits(ty: ValType, bits: u64, t: &mut Tracer) {
    if bits != NULL && ty.is_ref() {
        match func_parts(bits).filter(|_| ty == ValType::FuncRef) {
            Some((o, _)) => t.mark(Value::obj(o)),
            None => t.mark(Value::from_bits(bits)),
        }
    }
}

/// The stack of the interpreter. All calls of an engine use it. It is separate from the registers of JavaScript,
/// because a slot has no type: the collector takes each slot that looks like a reference as a reference.
#[derive(Default)]
pub struct Stack {
    /// The slots. The size does not change while code runs: see `interp::SLOTS`.
    pub slots: Vec<u64>,
    /// The first free slot.
    pub top: usize,
    pub frames: Vec<interp::Frame>,
}

impl Stack {
    pub fn bytes(&self) -> usize {
        self.slots.capacity() * 8 + self.frames.capacity() * std::mem::size_of::<interp::Frame>()
    }

    /// Add the values that the slots can refer to. A number can look like a reference to an object: then the object
    /// stays alive too long, and nothing else occurs.
    pub(crate) fn trace(&self, heap: &Heap, roots: &mut Vec<Value>) {
        roots.extend(self.frames.iter().map(|f| Value::obj(f.instance)));
        for bits in &self.slots[..self.top.min(self.slots.len())] {
            let v = Value::from_bits(*bits);
            if v.is_heap() {
                if heap.is_item(v) {
                    roots.push(v);
                }
            } else if *bits >> 52 == 1 {
                if let Some((o, _)) = func_parts(*bits) {
                    if heap.is_item(Value::obj(o)) {
                        roots.push(Value::obj(o));
                    }
                }
            }
        }
    }
}

// ---- The state of the objects ----

pub fn wasm_object(heap: &Heap, v: Value) -> Option<&WasmObject> {
    match &heap.obj(v.as_obj()?).kind {
        ObjectKind::Wasm(w) => Some(w),
        _ => None,
    }
}

macro_rules! accessors {
    ($($get:ident $(/ $get_mut:ident)?, $kind:ident, $ty:ty;)*) => {$(
        /// The state of an object whose kind the caller knows.
        pub fn $get(heap: &Heap, o: ObjId) -> &$ty {
            match &heap.obj(o).kind {
                ObjectKind::Wasm(w) => match &**w {
                    WasmObject::$kind(x) => x,
                    _ => panic!("the kind of a WebAssembly object"),
                },
                _ => panic!("the kind of a WebAssembly object"),
            }
        }
        $(pub fn $get_mut(heap: &mut Heap, o: ObjId) -> &mut $ty {
            match &mut heap.obj_mut(o).kind {
                ObjectKind::Wasm(w) => match &mut **w {
                    WasmObject::$kind(x) => x,
                    _ => panic!("the kind of a WebAssembly object"),
                },
                _ => panic!("the kind of a WebAssembly object"),
            }
        })?
    )*};
}

accessors! {
    memory / memory_mut, Memory, Memory;
    table / table_mut, Table, Table;
    global / global_mut, Global, Global;
    tag, Tag, Tag;
    exception, Exception, Exception;
    instance_slot / instance_slot_mut, Instance, Option<Box<Instance>>;
}

pub fn instance(heap: &Heap, o: ObjId) -> &Instance {
    instance_slot(heap, o).as_ref().expect("the state of the instance")
}

pub fn instance_mut(heap: &mut Heap, o: ObjId) -> &mut Instance {
    instance_slot_mut(heap, o).as_mut().expect("the state of the instance")
}
