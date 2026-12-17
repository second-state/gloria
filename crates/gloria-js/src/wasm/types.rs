//! The types of WebAssembly, and the limits of the JavaScript API.

/// The type of a value. A reference type is always nullable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    V128,
    FuncRef,
    ExternRef,
    ExnRef,
}

impl ValType {
    /// The number of 64-bit slots that a value needs.
    #[inline]
    pub fn slots(self) -> u32 {
        if self == ValType::V128 {
            2
        } else {
            1
        }
    }

    pub fn is_ref(self) -> bool {
        matches!(self, ValType::FuncRef | ValType::ExternRef | ValType::ExnRef)
    }

    /// The name in the text format.
    pub fn name(self) -> &'static str {
        match self {
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F32 => "f32",
            ValType::F64 => "f64",
            ValType::V128 => "v128",
            ValType::FuncRef => "funcref",
            ValType::ExternRef => "externref",
            ValType::ExnRef => "exnref",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FuncType {
    pub params: Box<[ValType]>,
    pub results: Box<[ValType]>,
}

impl FuncType {
    pub fn param_slots(&self) -> u32 {
        slots(&self.params)
    }
    pub fn result_slots(&self) -> u32 {
        slots(&self.results)
    }
}

/// The number of slots of a list of values.
pub fn slots(types: &[ValType]) -> u32 {
    types.iter().map(|t| t.slots()).sum()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    pub min: u32,
    pub max: Option<u32>,
}

impl Limits {
    /// The limits of an import: an object with the size `now` and the maximum `max` matches them.
    pub fn accept(&self, now: u32, max: Option<u32>) -> bool {
        now >= self.min && self.max.is_none_or(|m| max.is_some_and(|x| x <= m))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TableType {
    pub elem: ValType,
    pub limits: Limits,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GlobalType {
    pub ty: ValType,
    pub mutable: bool,
}

/// The bytes of one page of a linear memory.
pub const PAGE: usize = 1 << 16;

// The limits of the WebAssembly JavaScript Interface, section "Implementation-defined Limits".
pub const MAX_TYPES: u32 = 1_000_000;
pub const MAX_FUNCS: u32 = 1_000_000;
pub const MAX_IMPORTS: u32 = 1_000_000;
pub const MAX_EXPORTS: u32 = 1_000_000;
pub const MAX_GLOBALS: u32 = 1_000_000;
pub const MAX_TAGS: u32 = 1_000_000;
pub const MAX_DATA: u32 = 100_000;
pub const MAX_TABLES: u32 = 100_000;
pub const MAX_TABLE_SIZE: u32 = 10_000_000;
pub const MAX_TABLE_INIT: u32 = 10_000_000;
pub const MAX_MEMORIES: u32 = 100;
pub const MAX_PAGES: u32 = 65_536;
pub const MAX_PARAMS: u32 = 1_000;
pub const MAX_RESULTS: u32 = 1_000;
pub const MAX_BODY: u32 = 7_654_321;
pub const MAX_LOCALS: u32 = 50_000;

// The limits of Gloria. The specification permits an implementation to have limits for its resources.
/// The largest number of element segments. It is the limit of the specification for data segments.
pub const MAX_ELEMS: u32 = 100_000;
/// The largest number of slots of one function: its locals and its operands. The internal code names a slot with 16 bits.
pub const MAX_SLOTS: u32 = 65_000;
