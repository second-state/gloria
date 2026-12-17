//! The internal code of a function: instructions with registers.
//!
//! A register is a slot of the frame. A frame has the parameters, the other locals, and then one slot for each
//! place of the operand stack. The compiler calculates the place of each operand, so no instruction changes a stack
//! pointer. A slot has 64 bits. A vector needs two slots. A 32-bit value is zero-extended: thus one instruction
//! does `and`, `==`, or an unsigned comparison for both integer types.

/// One instruction: 16 bytes. `d` is the register of the result, and `a` and `b` are the operands. The low 32 bits
/// of `imm` are the target of a branch or the offset of a memory access.
#[derive(Clone, Copy, Debug)]
pub struct Ins {
    pub op: Op,
    pub d: u16,
    pub a: u16,
    pub b: u16,
    pub imm: u64,
}

impl Ins {
    pub fn new(op: Op, d: u32, a: u32, b: u32, imm: u64) -> Ins {
        Ins { op, d: d as u16, a: a as u16, b: b as u16, imm }
    }
}

/// An operation. `I` at the end of a name means that `imm` is the second operand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u16)]
pub enum Op {
    Unreachable,
    // ---- Control ----
    Br,
    BrIf,
    BrIfZ,
    /// Compare two registers and branch.
    BrEq,
    BrNe,
    BrLtS32,
    BrLeS32,
    BrLtS64,
    BrLeS64,
    BrLtU,
    BrLeU,
    /// Compare a register with the high 32 bits of `imm` and branch.
    BrEqI,
    BrNeI,
    BrLtSI,
    BrGtSI,
    BrLeSI,
    BrGeSI,
    BrLtUI,
    BrGtUI,
    BrLeUI,
    BrGeUI,
    /// `imm + 1` instructions `Br` follow. The register `a` selects one of them.
    BrTable,
    Ret,
    /// Return the value of one slot.
    Ret1,
    /// Call the function `imm`. The frame of the callee starts at the register `d`: the arguments are there.
    Call,
    CallImport,
    /// The type is in the low half of `imm`, and the table is in the high half. `a` is the index.
    CallIndirect,
    ReturnCall,
    ReturnCallImport,
    ReturnCallIndirect,
    Throw,
    ThrowRef,
    // ---- Moves ----
    Move,
    Move2,
    /// Copy `imm` slots. The source is not below the target.
    CopyN,
    Const,
    /// `imm` is the index of a vector in the pool.
    ConstV,
    /// The low 16 bits of `imm` are the register of the condition.
    Select,
    Select2,
    GlobalGet,
    GlobalSet,
    GlobalGet2,
    GlobalSet2,
    /// A global variable that has an object.
    CellGet,
    CellSet,
    // ---- Memory 0 ----
    Load32,
    Load64,
    Load8U,
    Load16U,
    Load8S32,
    Load16S32,
    Load8S64,
    Load16S64,
    Load32S64,
    Store8,
    Store16,
    Store32,
    Store64,
    /// The address is the sum of two registers.
    Load32X,
    Load8UX,
    Load64X,
    /// An access to a memory that is not memory 0. The high half of `imm` is the opcode, and `b` or `d` is the memory.
    LoadM,
    StoreM,
    /// The high half of `imm` is: the operation (8 bits), the lane (8 bits), the memory (16 bits).
    LoadV,
    StoreV,
    MemSize,
    MemGrow,
    MemFill,
    MemCopy,
    MemInit,
    DataDrop,
    // ---- Tables and references ----
    TableGet,
    TableSet,
    TableSize,
    TableGrow,
    TableFill,
    TableCopy,
    TableInit,
    ElemDrop,
    RefFunc,
    // ---- Integers ----
    Eqz,
    Eq,
    Ne,
    LtS32,
    LeS32,
    LtS64,
    LeS64,
    LtU,
    LeU,
    EqI,
    NeI,
    LtS32I,
    GtS32I,
    LeS32I,
    GeS32I,
    LtS64I,
    GtS64I,
    LeS64I,
    GeS64I,
    LtUI,
    GtUI,
    LeUI,
    GeUI,
    And,
    Or,
    Xor,
    AndI,
    OrI,
    XorI,
    Add32,
    Sub32,
    Mul32,
    Add32I,
    Mul32I,
    Shl32,
    ShrS32,
    ShrU32,
    Shl32I,
    ShrS32I,
    /// A shift of either type: the value is zero-extended, and the compiler made the count correct.
    ShrUI,
    Rotl32,
    Rotr32,
    Rotl32I,
    DivS32,
    DivU32,
    RemS32,
    RemU32,
    Clz32,
    Ctz32,
    Popcnt,
    Ext8S32,
    Ext16S32,
    Add64,
    Sub64,
    Mul64,
    Add64I,
    Mul64I,
    Shl64,
    ShrS64,
    ShrU64,
    Shl64I,
    ShrS64I,
    Rotl64,
    Rotr64,
    Rotl64I,
    DivS64,
    DivU64,
    RemS64,
    RemU64,
    Clz64,
    Ctz64,
    Ext8S64,
    Ext16S64,
    Ext32S64,
    Wrap,
    // ---- Floating point ----
    FEq32,
    FNe32,
    FLt32,
    FLe32,
    FEq64,
    FNe64,
    FLt64,
    FLe64,
    FAbs32,
    FNeg32,
    FCeil32,
    FFloor32,
    FTrunc32,
    FNearest32,
    FSqrt32,
    FAdd32,
    FSub32,
    FMul32,
    FDiv32,
    FMin32,
    FMax32,
    FCopysign32,
    FAbs64,
    FNeg64,
    FCeil64,
    FFloor64,
    FTrunc64,
    FNearest64,
    FSqrt64,
    FAdd64,
    FSub64,
    FMul64,
    FDiv64,
    FMin64,
    FMax64,
    FCopysign64,
    // ---- Conversions ----
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    I32SatF32S,
    I32SatF32U,
    I32SatF64S,
    I32SatF64U,
    I64SatF32S,
    I64SatF32U,
    I64SatF64S,
    I64SatF64U,
    F32ConvI32S,
    F32ConvI32U,
    F32ConvI64S,
    F32ConvI64U,
    F32Demote,
    F64ConvI32S,
    F64ConvI32U,
    F64ConvI64S,
    F64ConvI64U,
    F64Promote,
    // ---- Vectors ----
    /// The low 16 bits of `imm` are the operation, the next 16 bits are the lane, and the high half is the third operand.
    Simd,
    /// The same, with a result of one slot.
    SimdS,
    /// `imm` is the index of the lanes in the pool.
    Shuffle,
}

/// What a `catch` clause of a `try_table` takes.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    /// The instructions of the body: from `start` to `end`, without `end`.
    pub start: u32,
    pub end: u32,
    /// The index of the tag. `None` takes all exceptions.
    pub tag: Option<u32>,
    /// The label gets the reference to the exception after the values.
    pub with_ref: bool,
    /// The register for the first value.
    pub dst: u16,
    pub target: u32,
}

pub struct FuncCode {
    pub ins: Box<[Ins]>,
    /// The slots of the parameters, of all locals, and of the full frame.
    pub params: u32,
    pub locals: u32,
    pub slots: u32,
    pub results: u32,
    pub handlers: Box<[Handler]>,
    /// The constants of vectors and the lanes of `i8x16.shuffle`.
    pub pool: Box<[u128]>,
}

impl FuncCode {
    pub fn bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<FuncCode>() + self.ins.len() * size_of::<Ins>() + self.handlers.len() * size_of::<Handler>() + self.pool.len() * size_of::<u128>()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_instruction_is_small() {
        assert_eq!(std::mem::size_of::<super::Ins>(), 16);
    }
}
