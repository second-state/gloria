//! A module: the decoder of the sections, and the data that all instances of the module share.
//!
//! `Module::parse` reads and validates a full module, the body of each function included. Thus no instruction of a
//! module runs before the validation is complete. The compiler makes the internal code of a function at its first
//! call (`Module::code`).

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::code::FuncCode;
use super::compile;
use super::reader::*;
use super::types::*;
use super::MAX_ALL_FUNCS;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExternType {
    /// The index of the type.
    Func(u32),
    Table(TableType),
    Memory(Limits),
    Global(GlobalType),
    /// The index of the type.
    Tag(u32),
}

impl ExternType {
    /// The name of the kind in the JavaScript API.
    pub fn kind(&self) -> &'static str {
        match self {
            ExternType::Func(_) => "function",
            ExternType::Table(_) => "table",
            ExternType::Memory(_) => "memory",
            ExternType::Global(_) => "global",
            ExternType::Tag(_) => "tag",
        }
    }
}

pub struct Import {
    pub module: Box<str>,
    pub name: Box<str>,
    pub ty: ExternType,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportKind {
    Func,
    Table,
    Memory,
    Global,
    Tag,
}

pub struct Export {
    pub name: Box<str>,
    pub kind: ExportKind,
    pub index: u32,
}

/// One instruction of a constant expression.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConstOp {
    /// A number: the bits of the slot.
    Num(u64),
    V128(u128),
    /// `ref.null`.
    Null,
    Func(u32),
    Global(u32),
    Add32,
    Sub32,
    Mul32,
    Add64,
    Sub64,
    Mul64,
}

/// A constant expression. Nearly all of them have one instruction.
pub enum ConstExpr {
    One(ConstOp),
    Many(Box<[ConstOp]>),
}

impl ConstExpr {
    pub fn ops(&self) -> &[ConstOp] {
        match self {
            ConstExpr::One(op) => std::slice::from_ref(op),
            ConstExpr::Many(ops) => ops,
        }
    }
}

pub enum Mode {
    /// The index of the table or of the memory, and the offset.
    Active(u32, ConstExpr),
    Passive,
    Declared,
}

pub enum ElemItems {
    Funcs(Box<[u32]>),
    Exprs(Box<[ConstExpr]>),
}

impl ElemItems {
    pub fn len(&self) -> usize {
        match self {
            ElemItems::Funcs(f) => f.len(),
            ElemItems::Exprs(e) => e.len(),
        }
    }
}

pub struct Elem {
    pub ty: ValType,
    pub mode: Mode,
    pub items: ElemItems,
}

pub struct Data {
    pub mode: Mode,
    /// The place of the bytes in the module.
    pub bytes: Range<usize>,
}

pub struct Table {
    pub ty: TableType,
    pub init: Option<ConstExpr>,
}

pub struct Global {
    pub ty: GlobalType,
    /// The slot in the global variables of an instance.
    pub slot: u32,
    /// The index of the object that holds the value, if a script or a different instance can see a change of it:
    /// the global is mutable, and the module imports or exports it.
    pub cell: Option<u32>,
    /// `None` for an import.
    pub init: Option<ConstExpr>,
}

/// A function of the module that is not an import.
pub struct Func {
    pub body: Range<u32>,
    code: OnceLock<Box<FuncCode>>,
}

/// A validated module. Nothing in it changes, but the functions get their code at the first call. Thus the
/// instances of all realms and of all heaps can share it.
pub struct Module {
    pub bytes: Box<[u8]>,
    pub types: Vec<FuncType>,
    /// For each type: the first type that is equal to it. Two functions have the same type if these numbers are equal.
    pub canon: Vec<u32>,
    pub imports: Vec<Import>,
    /// The type index of each function. The imports come first, as in each index space.
    pub funcs: Vec<u32>,
    pub bodies: Vec<Func>,
    pub tables: Vec<Table>,
    pub memories: Vec<Limits>,
    pub globals: Vec<Global>,
    /// The number of slots and the number of cells of the globals.
    pub global_slots: u32,
    pub global_cells: u32,
    /// The type index of each tag.
    pub tags: Vec<u32>,
    pub exports: Vec<Export>,
    pub start: Option<u32>,
    pub elems: Vec<Elem>,
    pub data: Vec<Data>,
    data_count: Option<u32>,
    pub customs: Vec<(Box<str>, Range<usize>)>,
    /// For each function: an instruction `ref.func` can name it.
    pub declared: Vec<bool>,
    pub imported_funcs: u32,
    pub imported_tables: u32,
    pub imported_memories: u32,
    pub imported_globals: u32,
    pub imported_tags: u32,
    /// The bytes of memory of the module without the code.
    base_bytes: usize,
    /// The bytes of the code of the functions that a call compiled.
    code_bytes: AtomicUsize,
}

/// The decoder counts the memory that it uses and stops above a limit: a module of a page is not trusted, and a
/// small item in the bytes can need much more memory in the tables.
struct Room {
    used: usize,
    most: usize,
}

impl Room {
    fn add(&mut self, r: &Reader, bytes: usize) -> WasmResult<()> {
        self.used += bytes;
        if self.used > self.most {
            return r.err("out of memory: the module is too large");
        }
        Ok(())
    }
}

const SECTION_NAMES: [&str; 14] = ["Custom", "Type", "Import", "Function", "Table", "Memory", "Global", "Export", "Start", "Element", "Code", "Data", "DataCount", "Tag"];

/// The place of a section in the order of the sections: the tags are after the memories, and the number of the data
/// segments is after the element segments.
fn order(id: u8) -> u8 {
    const ORDER: [u8; 14] = [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 12, 13, 11, 6];
    ORDER[id as usize]
}

impl Module {
    /// Decode and validate a module. `most` is the number of bytes that the module can use.
    /// `work` gets the work of the validator for the types of blocks, in addition to the work for each byte.
    pub fn parse(bytes: Box<[u8]>, most: usize, work: &mut u64) -> WasmResult<Module> {
        let mut m = Module {
            bytes: Box::default(),
            types: Vec::new(),
            canon: Vec::new(),
            imports: Vec::new(),
            funcs: Vec::new(),
            bodies: Vec::new(),
            tables: Vec::new(),
            memories: Vec::new(),
            globals: Vec::new(),
            global_slots: 0,
            global_cells: 0,
            tags: Vec::new(),
            exports: Vec::new(),
            start: None,
            elems: Vec::new(),
            data: Vec::new(),
            data_count: None,
            customs: Vec::new(),
            declared: Vec::new(),
            imported_funcs: 0,
            imported_tables: 0,
            imported_memories: 0,
            imported_globals: 0,
            imported_tags: 0,
            base_bytes: 0,
            code_bytes: AtomicUsize::new(0),
        };
        let mut room = Room { used: bytes.len() + std::mem::size_of::<Module>(), most };
        m.decode(&bytes, &mut room)?;
        // A global whose changes more than one instance or a script can see is in an object. The objects have the
        // order of the globals: an instance makes them in that order.
        let mut seen = vec![false; m.globals.len()];
        seen[..m.imported_globals as usize].fill(true);
        for e in m.exports.iter().filter(|e| e.kind == ExportKind::Global) {
            seen[e.index as usize] = true;
        }
        for (g, seen) in m.globals.iter_mut().zip(seen) {
            if seen && g.ty.mutable {
                g.cell = Some(m.global_cells);
                m.global_cells += 1;
            }
        }
        let mut scratch = compile::Scratch::default();
        for i in 0..m.bodies.len() {
            let r = compile::validate(&m, &bytes, i, &mut scratch);
            *work = scratch.work;
            r?;
        }
        m.bytes = bytes;
        m.base_bytes = room.used;
        Ok(m)
    }

    /// The bytes of memory that the module holds now.
    pub fn heap_bytes(&self) -> usize {
        self.base_bytes + self.code_bytes.load(Ordering::Relaxed)
    }

    /// The type of the function `i`. The validation checked each index.
    pub fn func_type(&self, i: u32) -> &FuncType {
        &self.types[self.funcs[i as usize] as usize]
    }

    /// The code of the function `i` of `bodies`, if a call compiled it.
    #[inline(always)]
    pub fn code(&self, i: usize) -> Option<&FuncCode> {
        self.bodies[i].code.get().map(|c| &**c)
    }

    /// Compile the function `i` of `bodies`. Return the bytes of the new code.
    pub fn compile(&self, i: usize) -> WasmResult<usize> {
        let code = compile::compile(self, &self.bytes, i)?;
        let bytes = code.bytes();
        if self.bodies[i].code.set(Box::new(code)).is_err() {
            return Ok(0);
        }
        self.code_bytes.fetch_add(bytes, Ordering::Relaxed);
        Ok(bytes)
    }

    fn decode(&mut self, bytes: &[u8], room: &mut Room) -> WasmResult<()> {
        let mut r = Reader::new(bytes);
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        for (at, name, want) in [(0, "magic word", [0x00, 0x61, 0x73, 0x6d]), (4, "version", [0x01, 0x00, 0x00, 0x00])] {
            let have = &bytes[at.min(bytes.len())..(at + 4).min(bytes.len())];
            if have != want {
                return r.err(format!("expected {name} {}, found {}", hex(&want), hex(have)));
            }
            r.pos += 4;
        }
        let mut last = 0;
        let mut bodies = 0;
        while !r.is_empty() {
            let id = r.u8()?;
            let size = r.u32()? as usize;
            if size > r.remaining() {
                return r.err(format!("section (code {id}) extends past end of the module (length {size}, remaining bytes {})", r.remaining()));
            }
            let mut s = Reader::part(bytes, r.pos, r.pos + size);
            r.pos += size;
            if id == 0 {
                let name = s.name()?;
                room.add(&s, name.len() + std::mem::size_of::<(Box<str>, Range<usize>)>())?;
                self.customs.push((name, s.pos..s.end));
                continue;
            }
            if id as usize >= SECTION_NAMES.len() {
                return s.err(format!("unknown section code #0x{id:02x}"));
            }
            let name = SECTION_NAMES[id as usize];
            if order(id) <= last {
                return s.err(format!("unexpected section <{name}>"));
            }
            last = order(id);
            match id {
                1 => self.type_section(&mut s, room)?,
                2 => self.import_section(&mut s, room)?,
                3 => {
                    let n = s.count(MAX_FUNCS, "functions")?;
                    for _ in 0..n {
                        room.add(&s, std::mem::size_of::<Func>() + 5)?;
                        let t = self.type_index(&mut s)?;
                        self.funcs.push(t);
                    }
                    if self.funcs.len() > MAX_ALL_FUNCS {
                        return s.err(format!("the functions and the imported functions are more than the limit of {MAX_ALL_FUNCS}"));
                    }
                    bodies = n;
                }
                4 => {
                    for _ in 0..s.count(MAX_TABLES, "tables")? {
                        self.table(&mut s, room)?;
                    }
                }
                5 => {
                    for _ in 0..s.count(MAX_MEMORIES, "memories")? {
                        let l = s.memory_type()?;
                        self.memories.push(l);
                    }
                    self.check_memories(&s)?;
                }
                6 => {
                    for _ in 0..s.count(MAX_GLOBALS, "globals")? {
                        room.add(&s, std::mem::size_of::<Global>())?;
                        let ty = s.global_type()?;
                        let init = self.const_expr(&mut s, ty.ty, room)?;
                        self.add_global(ty, Some(init));
                    }
                }
                7 => self.export_section(&mut s, room)?,
                8 => {
                    let f = self.func_index(&mut s)?;
                    let t = self.func_type(f);
                    if !t.params.is_empty() || !t.results.is_empty() {
                        return s.err("invalid start function: non-zero parameter or return count");
                    }
                    self.start = Some(f);
                }
                9 => self.element_section(&mut s, room)?,
                10 => {
                    let n = s.count(MAX_FUNCS, "function body")?;
                    if n != bodies {
                        return s.err(format!("function body count {n} mismatch ({bodies} expected)"));
                    }
                    for _ in 0..n {
                        let size = s.count(MAX_BODY, "function body byte")?;
                        if size as usize > s.remaining() {
                            return s.err(format!("expected {size} bytes for a function body, but only {} bytes remain", s.remaining()));
                        }
                        self.bodies.push(Func { body: s.pos as u32..(s.pos as u32 + size), code: OnceLock::new() });
                        s.pos += size as usize;
                    }
                }
                11 => self.data_section(&mut s, room)?,
                12 => self.data_count = Some(s.count(MAX_DATA, "data segments")?),
                _ => {
                    for _ in 0..s.count(MAX_TAGS, "tags")? {
                        room.add(&s, 4)?;
                        let t = self.tag_type(&mut s)?;
                        self.tags.push(t);
                    }
                }
            }
            if !s.is_empty() {
                return s.err(format!("section was shorter than expected size ({size} bytes expected, {} decoded)", size - s.remaining()));
            }
        }
        if self.bodies.len() != bodies as usize {
            return r.err(format!("function count is {bodies}, but code section is absent"));
        }
        if self.data_count.is_some_and(|n| n as usize != self.data.len()) {
            return r.err("data segments count does not match the data count section");
        }
        Ok(())
    }

    fn type_section(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        let mut seen = std::collections::HashMap::new();
        for i in 0..s.count(MAX_TYPES, "types")? {
            match s.u8()? {
                0x60 => {}
                b @ (0x5e | 0x5f | 0x4e | 0x4f | 0x50) => {
                    s.pos -= 1;
                    return s.err(format!("unknown type form: 0x{b:02x}: the GC proposal is not implemented"));
                }
                b => {
                    s.pos -= 1;
                    return s.err(format!("unknown type form: 0x{b:02x}"));
                }
            }
            let mut list = |most, what: &str| -> WasmResult<Box<[ValType]>> {
                let n = s.count(most, what)?;
                (0..n).map(|_| s.val_type()).collect()
            };
            let t = FuncType { params: list(MAX_PARAMS, "param")?, results: list(MAX_RESULTS, "return")? };
            room.add(s, std::mem::size_of::<FuncType>() + 4 + t.params.len() + t.results.len())?;
            // The key of the map is the text of the type: one byte for each value type.
            let key: Vec<u8> = t.params.iter().map(|t| *t as u8).chain([0xff]).chain(t.results.iter().map(|t| *t as u8)).collect();
            self.canon.push(*seen.entry(key).or_insert(i));
            self.types.push(t);
        }
        Ok(())
    }

    fn import_section(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        for _ in 0..s.count(MAX_IMPORTS, "imports")? {
            let (module, name) = (s.name()?, s.name()?);
            room.add(s, module.len() + name.len() + std::mem::size_of::<Import>() + std::mem::size_of::<Global>())?;
            let ty = match s.u8()? {
                0 => {
                    let t = self.type_index(s)?;
                    self.funcs.push(t);
                    self.imported_funcs += 1;
                    ExternType::Func(t)
                }
                1 => {
                    let ty = s.table_type()?;
                    self.tables.push(Table { ty, init: None });
                    self.imported_tables += 1;
                    ExternType::Table(ty)
                }
                2 => {
                    let l = s.memory_type()?;
                    self.memories.push(l);
                    self.imported_memories += 1;
                    ExternType::Memory(l)
                }
                3 => {
                    let ty = s.global_type()?;
                    self.add_global(ty, None);
                    self.imported_globals += 1;
                    ExternType::Global(ty)
                }
                4 => {
                    let t = self.tag_type(s)?;
                    self.tags.push(t);
                    self.imported_tags += 1;
                    ExternType::Tag(t)
                }
                b => {
                    s.pos -= 1;
                    return s.err(format!("unknown import desc 0x{b:02x}"));
                }
            };
            self.imports.push(Import { module, name, ty });
        }
        if self.tables.len() > MAX_TABLES as usize {
            return s.err(format!("table count exceeds internal limit of {MAX_TABLES}"));
        }
        self.check_memories(s)
    }

    fn check_memories(&self, s: &Reader) -> WasmResult<()> {
        if self.memories.len() > MAX_MEMORIES as usize {
            return s.err(format!("memory count exceeds internal limit of {MAX_MEMORIES}"));
        }
        Ok(())
    }

    fn add_global(&mut self, ty: GlobalType, init: Option<ConstExpr>) {
        self.globals.push(Global { ty, slot: self.global_slots, cell: None, init });
        self.global_slots += ty.ty.slots();
    }

    fn table(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        room.add(s, std::mem::size_of::<Table>())?;
        // A table with a value for its elements: 0x40, 0x00, the type, and the expression.
        let init = s.peek() == Some(0x40);
        if init {
            s.pos += 1;
            if s.u8()? != 0 {
                return s.err("invalid table definition");
            }
        }
        let ty = s.table_type()?;
        let init = if init { Some(self.const_expr(s, ty.elem, room)?) } else { None };
        self.tables.push(Table { ty, init });
        if self.tables.len() > MAX_TABLES as usize {
            return s.err(format!("table count exceeds internal limit of {MAX_TABLES}"));
        }
        Ok(())
    }

    fn export_section(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        let mut names = std::collections::HashSet::new();
        for _ in 0..s.count(MAX_EXPORTS, "exports")? {
            let name = s.name()?;
            // The set of the names goes away after this function, but it needs memory now.
            room.add(s, 2 * name.len() + 2 * std::mem::size_of::<Export>())?;
            let (kind, index) = match s.u8()? {
                0 => {
                    let f = self.func_index(s)?;
                    self.declare(f);
                    (ExportKind::Func, f)
                }
                1 => (ExportKind::Table, self.table_index(s)?),
                2 => (ExportKind::Memory, self.memory_index(s)?),
                3 => (ExportKind::Global, self.index(s, self.globals.len(), "global")?),
                4 => (ExportKind::Tag, self.index(s, self.tags.len(), "tag")?),
                b => return s.err(format!("invalid export kind 0x{b:02x}")),
            };
            if !names.insert(name.clone()) {
                return s.err(format!("Duplicate export name '{name}' for {} {index}", ["function", "table", "memory", "global", "tag"][kind as usize]));
            }
            self.exports.push(Export { name, kind, index });
        }
        Ok(())
    }

    fn element_section(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        for _ in 0..s.count(MAX_ELEMS, "segment")? {
            room.add(s, std::mem::size_of::<Elem>())?;
            let flags = s.u32()?;
            if flags > 7 {
                return s.err(format!("illegal flag value {flags} for element segment"));
            }
            let exprs = flags & 4 != 0;
            let mut table = 0;
            let mode = match flags & 3 {
                0 | 2 => {
                    if flags & 2 != 0 {
                        table = self.table_index(s)?;
                    } else if self.tables.is_empty() {
                        return s.err("out of bounds table index 0");
                    }
                    Mode::Active(table, self.const_expr(s, ValType::I32, room)?)
                }
                1 => Mode::Passive,
                _ => Mode::Declared,
            };
            let ty = if flags & 3 == 0 {
                ValType::FuncRef
            } else if exprs {
                s.ref_type()?
            } else {
                match s.u8()? {
                    0 => ValType::FuncRef,
                    b => return s.err(format!("illegal element kind 0x{b:02x}. Must be 0x00")),
                }
            };
            if matches!(mode, Mode::Active(..)) && self.tables[table as usize].ty.elem != ty {
                return s.err(format!("Element segment of type {} is not a subtype of referenced table {table} (type {})", ty.name(), self.tables[table as usize].ty.elem.name()));
            }
            let n = s.count(MAX_TABLE_INIT, "number of elements")?;
            let items = if exprs {
                room.add(s, n as usize * std::mem::size_of::<ConstExpr>())?;
                let mut list = Vec::with_capacity((n as usize).min(s.remaining()));
                for _ in 0..n {
                    list.push(self.const_expr(s, ty, room)?);
                }
                ElemItems::Exprs(list.into())
            } else {
                room.add(s, n as usize * 4)?;
                let mut list = Vec::with_capacity((n as usize).min(s.remaining()));
                for _ in 0..n {
                    let f = self.func_index(s)?;
                    self.declare(f);
                    list.push(f);
                }
                ElemItems::Funcs(list.into())
            };
            self.elems.push(Elem { ty, mode, items });
        }
        Ok(())
    }

    fn data_section(&mut self, s: &mut Reader, room: &mut Room) -> WasmResult<()> {
        for _ in 0..s.count(MAX_DATA, "data segments")? {
            room.add(s, std::mem::size_of::<Data>())?;
            let mode = match s.u32()? {
                0 if self.memories.is_empty() => return s.err("invalid memory index: 0 for data segment"),
                0 => Mode::Active(0, self.const_expr(s, ValType::I32, room)?),
                1 => Mode::Passive,
                2 => {
                    let m = self.memory_index(s)?;
                    Mode::Active(m, self.const_expr(s, ValType::I32, room)?)
                }
                f => return s.err(format!("illegal flag value {f} for data segment")),
            };
            let n = s.u32()? as usize;
            let at = s.pos;
            s.take(n)?;
            self.data.push(Data { mode, bytes: at..at + n });
        }
        Ok(())
    }

    fn const_expr(&mut self, s: &mut Reader, want: ValType, room: &mut Room) -> WasmResult<ConstExpr> {
        let mut types: Vec<ValType> = Vec::new();
        let mut ops: Vec<ConstOp> = Vec::new();
        loop {
            let at = s.pos;
            let op = s.u8()?;
            let (ty, op) = match op {
                0x41 => (ValType::I32, ConstOp::Num(s.i32()? as u32 as u64)),
                0x42 => (ValType::I64, ConstOp::Num(s.i64()? as u64)),
                0x43 => (ValType::F32, ConstOp::Num(s.fixed32()? as u64)),
                0x44 => (ValType::F64, ConstOp::Num(s.fixed64()?)),
                0xfd => {
                    if s.u32()? != 12 {
                        s.pos = at;
                        return s.err("opcode is not allowed in constant expressions");
                    }
                    let lo = s.fixed64()? as u128;
                    (ValType::V128, ConstOp::V128(lo | (s.fixed64()? as u128) << 64))
                }
                0xd0 => (s.heap_type()?, ConstOp::Null),
                0xd2 => {
                    let f = self.func_index(s)?;
                    self.declare(f);
                    (ValType::FuncRef, ConstOp::Func(f))
                }
                0x23 => {
                    let g = self.index(s, self.globals.len(), "global")?;
                    let ty = self.globals[g as usize].ty;
                    if ty.mutable {
                        s.pos = at;
                        return s.err("mutable globals cannot be used in constant expressions");
                    }
                    (ty.ty, ConstOp::Global(g))
                }
                0x6a..=0x6c | 0x7c..=0x7e => {
                    let ty = if op < 0x70 { ValType::I32 } else { ValType::I64 };
                    if types.pop() != Some(ty) || types.pop() != Some(ty) {
                        s.pos = at;
                        return s.err("type error in a constant expression");
                    }
                    let op = match op {
                        0x6a => ConstOp::Add32,
                        0x6b => ConstOp::Sub32,
                        0x6c => ConstOp::Mul32,
                        0x7c => ConstOp::Add64,
                        0x7d => ConstOp::Sub64,
                        _ => ConstOp::Mul64,
                    };
                    (ty, op)
                }
                0x0b => {
                    if types != [want] {
                        s.pos = at;
                        let have = types.last().map_or("nothing", |t| t.name());
                        return s.err(format!("type error in constant expression: expected {}, got {have}", want.name()));
                    }
                    if ops.len() == 1 {
                        return Ok(ConstExpr::One(ops[0]));
                    }
                    room.add(s, ops.len() * std::mem::size_of::<ConstOp>())?;
                    return Ok(ConstExpr::Many(ops.into()));
                }
                _ => {
                    s.pos = at;
                    return s.err(format!("opcode 0x{op:02x} is not allowed in constant expressions"));
                }
            };
            types.push(ty);
            ops.push(op);
        }
    }

    fn declare(&mut self, f: u32) {
        if self.declared.len() < self.funcs.len() {
            self.declared.resize(self.funcs.len(), false);
        }
        self.declared[f as usize] = true;
    }

    /// Read an index into an index space with `n` items.
    fn index(&self, s: &mut Reader, n: usize, what: &str) -> WasmResult<u32> {
        let at = s.pos;
        let i = s.u32()?;
        if i as usize >= n {
            s.pos = at;
            return s.err(format!("{what} index {i} out of bounds ({n} entries)"));
        }
        Ok(i)
    }

    pub(super) fn type_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.types.len(), "type")
    }

    pub(super) fn func_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.funcs.len(), "function")
    }

    pub(super) fn table_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.tables.len(), "table")
    }

    pub(super) fn memory_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.memories.len(), "memory")
    }

    pub(super) fn global_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.globals.len(), "global")
    }

    pub(super) fn tag_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.tags.len(), "tag")
    }

    pub(super) fn elem_index(&self, s: &mut Reader) -> WasmResult<u32> {
        self.index(s, self.elems.len(), "element segment")
    }

    pub(super) fn data_index(&self, s: &mut Reader) -> WasmResult<u32> {
        // The code section comes before the data section: the number of the segments is in a section of its own.
        match self.data_count {
            Some(n) => self.index(s, n as usize, "data segment"),
            None => s.err("data count section required"),
        }
    }

    fn tag_type(&self, s: &mut Reader) -> WasmResult<u32> {
        if s.u8()? != 0 {
            return s.err("invalid tag attribute");
        }
        let t = self.type_index(s)?;
        if !self.types[t as usize].results.is_empty() {
            return s.err(format!("tag signature {t} has non-void return"));
        }
        Ok(t)
    }
}
