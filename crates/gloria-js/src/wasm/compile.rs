//! The validator and the compiler of a function body.
//!
//! The two are one pass over the body: `validate` runs it without code, and `compile` runs it again and makes the
//! instructions. Thus the compiler sees each rule of the validator, and a module needs no memory for the code of a
//! function that no call reaches.
//!
//! The compiler keeps the place of each operand. The home of an operand is a slot above the locals. A `local.get`
//! and a constant make no instruction: the operand is a reference to the local or to the constant until an
//! instruction reads it. A write to a local first copies its old value to the homes of the operands that refer to
//! it. No operand refers to a local at the start of a block, because the paths through the block could differ.

use super::code::*;
use super::module::Module;
use super::reader::*;
use super::types::*;

const NONE: u32 = u32::MAX;

/// The deepest nesting of the blocks of one function. A block needs only two bytes in the module.
const MAX_NESTING: usize = 500_000;
/// The operands and the locals that the validation of a module handles in lists. An instruction of two bytes can name a
/// block type with 1000 results, so the work is not proportional to the size of the module. Such an instruction also
/// makes 1000 instructions of the internal code: `Body::count` has the limit for one function.
const MAX_WORK: u64 = 1 << 28;

/// The most values that a branch moves with one instruction for each value.
const FEW: usize = 4;

#[derive(Clone, Copy)]
enum Loc {
    /// The value is in the home of the operand.
    Home,
    /// The value is in a local. `next` is the next older operand for the same local.
    Local { reg: u32, next: u32 },
    Const(u64),
}

#[derive(Clone, Copy)]
struct Val {
    /// `None` is a value of unknown type in code that does not run.
    ty: Option<ValType>,
    home: u32,
    loc: Loc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Func,
    Block,
    Loop,
    If,
    Else,
    Try,
}

#[derive(Clone, Copy)]
enum BlockType {
    Empty,
    One(ValType),
    Type(u32),
}

#[derive(Clone, Copy)]
struct Ctrl {
    kind: Kind,
    ty: BlockType,
    /// The number of operands and the first free slot at the start, without the parameters.
    height: u32,
    base: u32,
    /// The last branch to the end of the block. Each such branch has the one before it as its target until the end.
    patch: u32,
    /// A loop: its first instruction. An `if`: the branch to the `else`. A `try_table`: its first handler.
    at: u32,
    /// The stub for the last `br_table` that needed one.
    stub_of: u32,
    stub_at: u32,
    /// The place of the last `br_table` that names the label.
    seen: u32,
    unreachable: bool,
    live_in: bool,
}

/// The tables of a compilation. The validation of a module uses them again for each function.
#[derive(Default)]
pub struct Scratch {
    stack: Vec<Val>,
    ctrl: Vec<Ctrl>,
    locals: Vec<ValType>,
    /// The slot of each local, and for each slot the newest operand that refers to it.
    regs: Vec<u32>,
    heads: Vec<u32>,
    labels: Vec<u32>,
    /// The operands and the locals that the functions handled in lists.
    pub work: u64,
}

pub fn validate(m: &Module, bytes: &[u8], i: usize, s: &mut Scratch) -> WasmResult<()> {
    run::<false>(m, bytes, i, s).map(|_| ())
}

pub fn compile(m: &Module, bytes: &[u8], i: usize) -> WasmResult<FuncCode> {
    run::<true>(m, bytes, i, &mut Scratch::default())
}

fn run<const EMIT: bool>(m: &Module, bytes: &[u8], i: usize, s: &mut Scratch) -> WasmResult<FuncCode> {
    let body = &m.bodies[i].body;
    let index = m.imported_funcs + i as u32;
    let c = Body::<EMIT> {
        m,
        r: Reader::part(bytes, body.start as usize, body.end as usize),
        s,
        sp: 0,
        max: 0,
        clean: 0,
        live: true,
        last: NONE,
        ins: Vec::new(),
        handlers: Vec::new(),
        open: Vec::new(),
        pool: Vec::new(),
        work: 0,
        most_work: 16 * body.len() as u64 + (1 << 16),
    };
    c.function(m.funcs[index as usize]).map_err(|e| WasmError { message: format!("Compiling function #{index} failed: {}", e.message), at: e.at })
}

struct Body<'a, 's, const EMIT: bool> {
    m: &'a Module,
    r: Reader<'a>,
    s: &'s mut Scratch,
    /// The first free slot, and the largest value of it.
    sp: u32,
    max: u32,
    /// No operand below this index refers to a local.
    clean: usize,
    /// The code at this place can run.
    live: bool,
    /// The last instruction, if it only calculates the value of the newest operand.
    last: u32,
    ins: Vec<Ins>,
    handlers: Vec<Handler>,
    /// The handlers of the `try_table` blocks that are not at their end.
    open: Vec<Handler>,
    pool: Vec<u128>,
    /// The part of `Scratch::work` for the block types of this function, and its limit.
    work: u64,
    most_work: u64,
}

use ValType::*;

fn single(t: ValType) -> &'static [ValType] {
    match t {
        I32 => &[I32],
        I64 => &[I64],
        F32 => &[F32],
        F64 => &[F64],
        V128 => &[V128],
        FuncRef => &[FuncRef],
        ExternRef => &[ExternRef],
        ExnRef => &[ExnRef],
    }
}

/// The branch that compares and jumps in place of a comparison and a branch. `sense` is the result of the
/// comparison that jumps.
fn fuse(i: &Ins, sense: bool) -> Option<Ins> {
    let rr = |op, not, swap_not: bool| {
        let (a, b) = if !sense && swap_not { (i.b, i.a) } else { (i.a, i.b) };
        Some(Ins { op: if sense { op } else { not }, d: 0, a, b, imm: 0 })
    };
    let ri = |op, not| (i.imm <= u32::MAX as u64).then_some(Ins { op: if sense { op } else { not }, d: 0, a: i.a, b: 0, imm: i.imm << 32 });
    match i.op {
        Op::Eqz => Some(Ins { op: if sense { Op::BrIfZ } else { Op::BrIf }, d: 0, a: i.a, b: 0, imm: 0 }),
        Op::Eq => rr(Op::BrEq, Op::BrNe, false),
        Op::Ne => rr(Op::BrNe, Op::BrEq, false),
        Op::LtS32 => rr(Op::BrLtS32, Op::BrLeS32, true),
        Op::LeS32 => rr(Op::BrLeS32, Op::BrLtS32, true),
        Op::LtS64 => rr(Op::BrLtS64, Op::BrLeS64, true),
        Op::LeS64 => rr(Op::BrLeS64, Op::BrLtS64, true),
        Op::LtU => rr(Op::BrLtU, Op::BrLeU, true),
        Op::LeU => rr(Op::BrLeU, Op::BrLtU, true),
        Op::EqI => ri(Op::BrEqI, Op::BrNeI),
        Op::NeI => ri(Op::BrNeI, Op::BrEqI),
        Op::LtS32I => ri(Op::BrLtSI, Op::BrGeSI),
        Op::GtS32I => ri(Op::BrGtSI, Op::BrLeSI),
        Op::LeS32I => ri(Op::BrLeSI, Op::BrGtSI),
        Op::GeS32I => ri(Op::BrGeSI, Op::BrLtSI),
        Op::LtUI => ri(Op::BrLtUI, Op::BrGeUI),
        Op::GtUI => ri(Op::BrGtUI, Op::BrLeUI),
        Op::LeUI => ri(Op::BrLeUI, Op::BrGtUI),
        Op::GeUI => ri(Op::BrGeUI, Op::BrLtUI),
        _ => None,
    }
}

impl<'a, 's, const EMIT: bool> Body<'a, 's, EMIT> {
    // ---- The control blocks and the types ----

    fn params(&self, t: BlockType) -> &'a [ValType] {
        match t {
            BlockType::Type(i) => &self.m.types[i as usize].params,
            _ => &[],
        }
    }

    fn results(&self, t: BlockType) -> &'a [ValType] {
        match t {
            BlockType::Empty => &[],
            BlockType::One(t) => single(t),
            BlockType::Type(i) => &self.m.types[i as usize].results,
        }
    }

    fn block_type(&mut self) -> WasmResult<BlockType> {
        let b = self.r.peek();
        if b == Some(0x40) {
            self.r.pos += 1;
            return Ok(BlockType::Empty);
        }
        // A type index is a signed number of 33 bits; the one-byte negative numbers are the value types.
        if b.is_some_and(|b| b & 0xc0 == 0x40) {
            return Ok(BlockType::One(self.r.val_type()?));
        }
        let at = self.r.pos;
        let i = self.r.signed(33)?;
        if i < 0 || i as usize >= self.m.types.len() {
            self.r.pos = at;
            return self.r.err(format!("block type index {i} is not a signature definition"));
        }
        Ok(BlockType::Type(i as u32))
    }

    /// The index in `ctrl` of the label that the next number names.
    fn label(&mut self) -> WasmResult<usize> {
        let d = self.r.u32()? as usize;
        let n = self.s.ctrl.len();
        if d >= n {
            return self.r.err(format!("invalid branch depth: {d}"));
        }
        Ok(n - 1 - d)
    }

    /// The types that a branch to a label gives.
    fn label_types(&self, l: usize) -> &'a [ValType] {
        let c = &self.s.ctrl[l];
        if c.kind == Kind::Loop {
            self.params(c.ty)
        } else {
            self.results(c.ty)
        }
    }

    fn top(&mut self) -> &mut Ctrl {
        let n = self.s.ctrl.len();
        &mut self.s.ctrl[n - 1]
    }

    fn push_ctrl(&mut self, kind: Kind, ty: BlockType) -> WasmResult<()> {
        if self.s.ctrl.len() >= MAX_NESTING {
            return self.r.err("the blocks nest too deep");
        }
        let c = Ctrl {
            kind,
            ty,
            height: self.s.stack.len() as u32,
            base: self.sp,
            patch: NONE,
            at: NONE,
            stub_of: NONE,
            stub_at: 0,
            seen: 0,
            unreachable: false,
            live_in: self.live,
        };
        self.s.ctrl.push(c);
        if kind != Kind::Func {
            self.push_all(self.params(ty))?;
        }
        Ok(())
    }

    /// Count the work for a list of `n` types.
    fn count(&mut self, n: usize) -> WasmResult<()> {
        self.work += n as u64;
        self.s.work += n as u64;
        if self.work > self.most_work || self.s.work > MAX_WORK {
            return self.r.err("the block types of the function have too many parameters and results");
        }
        Ok(())
    }

    // ---- The operands ----

    fn push_loc(&mut self, ty: Option<ValType>, loc: Loc) -> WasmResult<()> {
        self.s.stack.push(Val { ty, home: self.sp, loc });
        self.sp += ty.map_or(1, |t| t.slots());
        if self.sp > self.max {
            self.max = self.sp;
            if self.sp > MAX_SLOTS {
                return self.r.err(format!("the locals and the operands of the function need more than {MAX_SLOTS} slots"));
            }
        }
        Ok(())
    }

    fn push(&mut self, ty: ValType) -> WasmResult<()> {
        self.push_loc(Some(ty), Loc::Home)
    }

    fn push_all(&mut self, types: &[ValType]) -> WasmResult<()> {
        self.count(types.len())?;
        for t in types {
            self.push(*t)?;
        }
        Ok(())
    }

    fn pop_any(&mut self) -> WasmResult<Val> {
        let c = *self.top();
        if self.s.stack.len() <= c.height as usize {
            if c.unreachable {
                return Ok(Val { ty: None, home: self.sp, loc: Loc::Home });
            }
            return self.r.err("not enough arguments on the stack");
        }
        self.drop_top()
    }

    fn drop_top(&mut self) -> WasmResult<Val> {
        let Some(v) = self.s.stack.pop() else { return self.r.err("not enough arguments on the stack") };
        if let Loc::Local { reg, next } = v.loc {
            self.s.heads[reg as usize] = next;
        }
        self.clean = self.clean.min(self.s.stack.len());
        self.sp = v.home;
        Ok(v)
    }

    fn pop(&mut self, want: ValType) -> WasmResult<Val> {
        let v = self.pop_any()?;
        match v.ty {
            Some(t) if t != want => self.r.err(format!("type error: expected type {}, found type {}", want.name(), t.name())),
            _ => Ok(v),
        }
    }

    fn pop_all(&mut self, types: &[ValType]) -> WasmResult<()> {
        self.count(types.len())?;
        for t in types.iter().rev() {
            self.pop(*t)?;
        }
        Ok(())
    }

    /// Compare the types of the newest operands with `types`.
    fn check_top(&mut self, types: &[ValType]) -> WasmResult<()> {
        self.count(types.len())?;
        let c = *self.top();
        let have = &self.s.stack[c.height as usize..];
        if have.len() < types.len() && !c.unreachable {
            return self.r.err(format!("expected {} elements on the stack for branch, found {}", types.len(), have.len()));
        }
        for (v, want) in have.iter().rev().zip(types.iter().rev()) {
            if v.ty.is_some_and(|t| t != *want) {
                return self.r.err(format!("type error in branch: expected {}, got {}", want.name(), v.ty.map_or("", |t| t.name())));
            }
        }
        Ok(())
    }

    /// Remove the operands of the innermost block.
    fn truncate(&mut self) -> WasmResult<()> {
        let c = *self.top();
        while self.s.stack.len() > c.height as usize {
            self.drop_top()?;
        }
        self.sp = c.base;
        Ok(())
    }

    /// The code after this instruction does not run.
    fn unreachable(&mut self) -> WasmResult<()> {
        self.truncate()?;
        self.top().unreachable = true;
        self.live = false;
        Ok(())
    }

    // ---- The code ----

    /// Add an instruction.
    #[inline]
    fn emit(&mut self, i: Ins) {
        if EMIT && self.live {
            self.ins.push(i);
            self.last = NONE;
        }
    }

    /// Add an instruction that only writes the register `d`.
    #[inline]
    fn def(&mut self, i: Ins) {
        if EMIT && self.live {
            self.last = self.ins.len() as u32;
            self.ins.push(i);
        }
    }

    fn here(&self) -> u32 {
        self.ins.len() as u32
    }

    /// A branch goes to the next instruction.
    fn bind(&mut self) -> u32 {
        self.last = NONE;
        self.here()
    }

    fn set_target(&mut self, at: u32, target: u32) {
        if let Some(i) = self.ins.get_mut(at as usize) {
            i.imm = i.imm & !(u32::MAX as u64) | target as u64;
        }
    }

    /// Give each branch of a list its target.
    fn patch(&mut self, mut at: u32, target: u32) {
        while at != NONE {
            let next = self.ins[at as usize].imm as u32;
            self.set_target(at, target);
            at = next;
        }
    }

    /// The instruction before this place, if it only calculates the value `v`.
    fn def_of(&self, v: &Val) -> Option<Ins> {
        if !EMIT || !matches!(v.loc, Loc::Home) || self.last == NONE || self.last + 1 != self.here() {
            return None;
        }
        self.ins.get(self.last as usize).copied().filter(|i| i.d as u32 == v.home)
    }

    fn undo(&mut self) {
        self.ins.pop();
        self.last = NONE;
    }

    fn mov(&mut self, d: u32, a: u32, two: bool) {
        if d != a {
            self.def(Ins::new(if two { Op::Move2 } else { Op::Move }, d, a, 0, 0));
        }
    }

    /// Write the value of an operand to the register `d`.
    fn write(&mut self, d: u32, v: &Val) {
        if !EMIT {
            return;
        }
        let two = v.ty == Some(V128);
        match v.loc {
            Loc::Home => self.mov(d, v.home, two),
            Loc::Local { reg, .. } => self.mov(d, reg, two),
            Loc::Const(c) => self.def(Ins::new(Op::Const, d, 0, 0, c)),
        }
    }

    /// The register that has the value of an operand.
    fn reg(&mut self, v: &Val) -> u32 {
        match v.loc {
            Loc::Home => v.home,
            Loc::Local { reg, .. } => reg,
            Loc::Const(_) => {
                self.write(v.home, v);
                v.home
            }
        }
    }

    /// Put the operands that refer to a local into their homes.
    fn flush(&mut self) {
        if !EMIT {
            return;
        }
        for i in self.clean..self.s.stack.len() {
            let v = self.s.stack[i];
            if let Loc::Local { reg, .. } = v.loc {
                self.write(v.home, &v);
                self.s.heads[reg as usize] = NONE;
                self.s.stack[i].loc = Loc::Home;
            }
        }
        self.clean = self.s.stack.len();
    }

    /// Put the newest `n` operands into their homes.
    fn settle(&mut self, n: usize) {
        if !EMIT || !self.live {
            return;
        }
        self.flush();
        for i in self.s.stack.len().saturating_sub(n)..self.s.stack.len() {
            let v = self.s.stack[i];
            if matches!(v.loc, Loc::Const(_)) {
                self.write(v.home, &v);
                self.s.stack[i].loc = Loc::Home;
            }
        }
    }

    /// Before a write to the local: its old value goes to the homes of the operands that refer to it.
    fn spill(&mut self, reg: u32) {
        let mut i = std::mem::replace(&mut self.s.heads[reg as usize], NONE);
        while i != NONE {
            let v = self.s.stack[i as usize];
            let Loc::Local { next, .. } = v.loc else { break };
            self.write(v.home, &v);
            self.s.stack[i as usize].loc = Loc::Home;
            i = next;
        }
    }

    fn in_homes(&self, n: usize) -> bool {
        self.s.stack.iter().rev().take(n).all(|v| matches!(v.loc, Loc::Home))
    }

    /// Are the newest `n` operands in the slots from `to`? If there are many, `settle` ran before this call.
    fn in_place(&self, n: usize, to: u32) -> bool {
        let first = self.s.stack.len() - n;
        n == 0 || self.s.stack[first].home == to && (n > FEW || self.in_homes(n))
    }

    /// Copy the newest `n` operands to the slots from `to`, which are not above their homes.
    fn move_down(&mut self, n: usize, to: u32) {
        if !EMIT || !self.live || n == 0 {
            return;
        }
        if n > FEW {
            self.settle(n);
        }
        if self.in_place(n, to) {
            return;
        }
        let from = self.s.stack.len() - n;
        if n > FEW {
            let a = self.s.stack[from].home;
            self.emit(Ins::new(Op::CopyN, to, a, 0, (self.sp - a) as u64));
            return;
        }
        // The targets are in ascending order, and no target is above its source.
        let mut d = to;
        for i in from..from + n {
            let v = self.s.stack[i];
            self.write(d, &v);
            d += v.ty.map_or(1, |t| t.slots());
        }
        self.last = NONE;
    }

    /// Return the newest operands. The state of the operands does not change for the code after a conditional branch.
    fn ret(&mut self, types: &[ValType]) {
        if !EMIT || !self.live {
            return;
        }
        if types.is_empty() {
            self.emit(Ins::new(Op::Ret, 0, 0, 0, 0));
        } else if types.len() == 1 && types[0] != V128 {
            let v = self.s.stack[self.s.stack.len() - 1];
            let a = self.reg(&v);
            self.emit(Ins::new(Op::Ret1, 0, a, 0, 0));
        } else {
            let from = self.s.stack.len() - types.len();
            for i in from..self.s.stack.len() {
                let v = self.s.stack[i];
                self.write(v.home, &v);
            }
            let a = self.s.stack[from].home;
            self.emit(Ins::new(Op::Ret, 0, a, 0, slots(types) as u64));
        }
    }

    /// Add the branch `i` to the label `l`.
    fn branch(&mut self, mut i: Ins, l: usize) {
        if !EMIT || !self.live {
            return;
        }
        let at = self.here();
        let c = &mut self.s.ctrl[l];
        let target = if c.kind == Kind::Loop { c.at } else { std::mem::replace(&mut c.patch, at) };
        i.imm |= target as u64;
        self.emit(i);
    }

    /// The values are at their places, or the function returns them: jump to the label `l`.
    fn jump(&mut self, l: usize, types: &[ValType]) {
        if !EMIT || !self.live {
            return;
        }
        if l == 0 {
            self.ret(types);
        } else {
            self.move_down(types.len(), self.s.ctrl[l].base);
            self.branch(Ins::new(Op::Br, 0, 0, 0, 0), l);
        }
    }

    /// The instruction that branches if the operand is (or is not) zero. The target is not set.
    fn condition(&mut self, v: &Val, sense: bool) -> Ins {
        if let Some(i) = self.def_of(v).and_then(|i| fuse(&i, sense)) {
            self.undo();
            return i;
        }
        let a = self.reg(v);
        Ins::new(if sense { Op::BrIf } else { Op::BrIfZ }, 0, a, 0, 0)
    }

    // ---- The groups of instructions ----

    fn unary(&mut self, from: ValType, to: ValType, op: Op) -> WasmResult<()> {
        let a = self.pop(from)?;
        let a = self.reg(&a);
        self.def(Ins::new(op, self.sp, a, 0, 0));
        self.push(to)
    }

    fn binary(&mut self, from: ValType, to: ValType, op: Op) -> WasmResult<()> {
        let b = self.pop(from)?;
        let a = self.pop(from)?;
        let (a, b) = (self.reg(&a), self.reg(&b));
        self.def(Ins::new(op, self.sp, a, b, 0));
        self.push(to)
    }

    /// The operands of `op` in the opposite order.
    fn swapped(&mut self, from: ValType, to: ValType, op: Op) -> WasmResult<()> {
        let b = self.pop(from)?;
        let a = self.pop(from)?;
        let (a, b) = (self.reg(&a), self.reg(&b));
        self.def(Ins::new(op, self.sp, b, a, 0));
        self.push(to)
    }

    /// An operation with an integer constant. `right` gives the instruction for a constant on the right, and
    /// `left` the one for a constant on the left.
    fn with_const(&mut self, ty: ValType, to: ValType, op: Op, right: Option<(Op, u64)>, left: Option<Op>) -> WasmResult<()> {
        let n = self.s.stack.len();
        if !EMIT || !self.live || n < 2 {
            return self.binary(ty, to, op);
        }
        match (self.s.stack[n - 2].loc, self.s.stack[n - 1].loc, right, left) {
            (_, Loc::Const(_), Some((op, imm)), _) => {
                self.pop(ty)?;
                let a = self.pop(ty)?;
                let a = self.reg(&a);
                self.def(Ins::new(op, self.sp, a, 0, imm));
                self.push(to)
            }
            (Loc::Const(c), _, _, Some(op)) => {
                let b = self.pop(ty)?;
                self.pop(ty)?;
                let b = self.reg(&b);
                self.def(Ins::new(op, self.sp, b, 0, c));
                self.push(to)
            }
            _ => self.binary(ty, to, op),
        }
    }

    /// The constant that is the newest operand.
    fn constant(&self) -> Option<u64> {
        match self.s.stack.last()?.loc {
            Loc::Const(c) => Some(c),
            _ => None,
        }
    }

    fn compare(&mut self, ty: ValType, which: u8) -> WasmResult<()> {
        let c = self.constant();
        let wide = ty == I64;
        let r = |op| c.map(|c| (op, c));
        // In the order of the opcodes: eq ne lt_s lt_u gt_s gt_u le_s le_u ge_s ge_u.
        match which {
            0 => self.with_const(ty, I32, Op::Eq, r(Op::EqI), Some(Op::EqI)),
            1 => self.with_const(ty, I32, Op::Ne, r(Op::NeI), Some(Op::NeI)),
            2 if wide => self.with_const(ty, I32, Op::LtS64, r(Op::LtS64I), Some(Op::GtS64I)),
            2 => self.with_const(ty, I32, Op::LtS32, r(Op::LtS32I), Some(Op::GtS32I)),
            3 => self.with_const(ty, I32, Op::LtU, r(Op::LtUI), Some(Op::GtUI)),
            6 if wide => self.with_const(ty, I32, Op::LeS64, r(Op::LeS64I), Some(Op::GeS64I)),
            6 => self.with_const(ty, I32, Op::LeS32, r(Op::LeS32I), Some(Op::GeS32I)),
            7 => self.with_const(ty, I32, Op::LeU, r(Op::LeUI), Some(Op::GeUI)),
            _ => {
                let (op, right, left) = match (which, wide) {
                    (4, true) => (Op::LtS64, Op::GtS64I, Op::LtS64I),
                    (4, false) => (Op::LtS32, Op::GtS32I, Op::LtS32I),
                    (5, _) => (Op::LtU, Op::GtUI, Op::LtUI),
                    (8, true) => (Op::LeS64, Op::GeS64I, Op::LeS64I),
                    (8, false) => (Op::LeS32, Op::GeS32I, Op::LeS32I),
                    _ => (Op::LeU, Op::GeUI, Op::LeUI),
                };
                let n = self.s.stack.len();
                let left_const = n >= 2 && matches!(self.s.stack[n - 2].loc, Loc::Const(_));
                if EMIT && self.live && (c.is_some() || left_const) {
                    self.with_const(ty, I32, op, r(right), Some(left))
                } else {
                    self.swapped(ty, I32, op)
                }
            }
        }
    }

    /// The integer operations from `clz` to `rotr`, in the order of the opcodes.
    fn integer(&mut self, ty: ValType, which: u8) -> WasmResult<()> {
        let wide = ty == I64;
        let c = self.constant();
        let pick = |a, b| if wide { b } else { a };
        let bits = if wide { 64 } else { 32 };
        let count = |op| c.map(|c| (op, c % bits));
        let mask = if wide { u64::MAX } else { u32::MAX as u64 };
        match which {
            0 => self.unary(ty, ty, pick(Op::Clz32, Op::Clz64)),
            1 => self.unary(ty, ty, pick(Op::Ctz32, Op::Ctz64)),
            2 => self.unary(ty, ty, Op::Popcnt),
            3 => {
                let op = pick(Op::Add32I, Op::Add64I);
                self.with_const(ty, ty, pick(Op::Add32, Op::Add64), c.map(|c| (op, c)), Some(op))
            }
            4 => self.with_const(ty, ty, pick(Op::Sub32, Op::Sub64), c.map(|c| (pick(Op::Add32I, Op::Add64I), c.wrapping_neg() & mask)), None),
            5 => {
                let op = pick(Op::Mul32I, Op::Mul64I);
                self.with_const(ty, ty, pick(Op::Mul32, Op::Mul64), c.map(|c| (op, c)), Some(op))
            }
            6 => self.binary(ty, ty, pick(Op::DivS32, Op::DivS64)),
            7 => self.binary(ty, ty, pick(Op::DivU32, Op::DivU64)),
            8 => self.binary(ty, ty, pick(Op::RemS32, Op::RemS64)),
            9 => self.binary(ty, ty, pick(Op::RemU32, Op::RemU64)),
            10 => self.with_const(ty, ty, Op::And, c.map(|c| (Op::AndI, c)), Some(Op::AndI)),
            11 => self.with_const(ty, ty, Op::Or, c.map(|c| (Op::OrI, c)), Some(Op::OrI)),
            12 => self.with_const(ty, ty, Op::Xor, c.map(|c| (Op::XorI, c)), Some(Op::XorI)),
            13 => self.with_const(ty, ty, pick(Op::Shl32, Op::Shl64), count(pick(Op::Shl32I, Op::Shl64I)), None),
            14 => self.with_const(ty, ty, pick(Op::ShrS32, Op::ShrS64), count(pick(Op::ShrS32I, Op::ShrS64I)), None),
            15 => self.with_const(ty, ty, pick(Op::ShrU32, Op::ShrU64), count(Op::ShrUI), None),
            16 => self.with_const(ty, ty, pick(Op::Rotl32, Op::Rotl64), count(pick(Op::Rotl32I, Op::Rotl64I)), None),
            _ => {
                let left = c.map(|c| (pick(Op::Rotl32I, Op::Rotl64I), (bits - c % bits) % bits));
                self.with_const(ty, ty, pick(Op::Rotr32, Op::Rotr64), left, None)
            }
        }
    }

    /// Give the newest operand a different type. Its bits do not change.
    fn retype(&mut self, from: ValType, to: ValType) -> WasmResult<()> {
        self.check_top(&[from])?;
        let height = self.top().height as usize;
        if self.s.stack.len() > height {
            if let Some(v) = self.s.stack.last_mut() {
                v.ty = Some(to);
            }
            return Ok(());
        }
        self.push(to)
    }

    /// Read the alignment, the memory, and the offset of an access of `1 << size` bytes.
    fn memarg(&mut self, size: u32) -> WasmResult<(u32, u32)> {
        let at = self.r.pos;
        let flags = self.r.u32()?;
        let mem = if flags & 0x40 != 0 { self.r.u32()? } else { 0 };
        if flags >= 0x80 {
            self.r.pos = at;
            return self.r.err("invalid memory access flags");
        }
        let align = flags & 0x3f;
        if align > size {
            self.r.pos = at;
            return self.r.err(format!("invalid alignment; expected maximum alignment is {size}, actual alignment is {align}"));
        }
        if mem as usize >= self.m.memories.len() {
            self.r.pos = at;
            return self.r.err(format!("memory index {mem} exceeds number of declared memories ({})", self.m.memories.len()));
        }
        Ok((mem, self.r.u32()?))
    }

    fn load(&mut self, size: u32, to: ValType, op: Op) -> WasmResult<()> {
        let (mem, off) = self.memarg(size)?;
        let a = self.pop(I32)?;
        let add = self.def_of(&a).filter(|i| i.op == Op::Add32);
        let a = self.reg(&a);
        let sum = match op {
            Op::Load32 => Some(Op::Load32X),
            Op::Load64 => Some(Op::Load64X),
            Op::Load8U => Some(Op::Load8UX),
            _ => None,
        };
        let i = match (mem, add, sum) {
            (0, Some(add), Some(op)) => {
                self.undo();
                Ins { op, d: self.sp as u16, a: add.a, b: add.b, imm: off as u64 }
            }
            (0, ..) => Ins::new(op, self.sp, a, 0, off as u64),
            _ => Ins::new(Op::LoadM, self.sp, a, mem, off as u64 | (op as u64) << 32),
        };
        self.def(i);
        self.push(to)
    }

    fn store(&mut self, size: u32, from: ValType, op: Op) -> WasmResult<()> {
        let (mem, off) = self.memarg(size)?;
        let v = self.pop(from)?;
        let a = self.pop(I32)?;
        let (a, b) = (self.reg(&a), self.reg(&v));
        self.emit(match mem {
            0 => Ins::new(op, 0, a, b, off as u64),
            _ => Ins::new(Op::StoreM, mem, a, b, off as u64 | (op as u64) << 32),
        });
        Ok(())
    }

    /// The last operands go to their homes, and the instruction gets the first of them.
    fn group(&mut self, types: &[ValType], op: Op, imm: u64) -> WasmResult<()> {
        self.check_top(types)?;
        self.settle(types.len());
        self.pop_all(types)?;
        self.emit(Ins::new(op, self.sp, self.sp, 0, imm));
        Ok(())
    }

    fn call(&mut self, ty: &'a FuncType, i: Ins, tail: bool) -> WasmResult<()> {
        self.check_top(&ty.params)?;
        self.settle(ty.params.len());
        self.pop_all(&ty.params)?;
        self.emit(Ins { d: self.sp as u16, ..i });
        if tail {
            if *ty.results != *self.results(self.s.ctrl[0].ty) {
                return self.r.err("tail call type error: the results of the callee are not the results of this function");
            }
            return self.unreachable();
        }
        self.push_all(&ty.results)
    }

    // ---- The function ----

    fn function(mut self, type_index: u32) -> WasmResult<FuncCode> {
        let ty = &self.m.types[type_index as usize];
        self.s.stack.clear();
        self.s.ctrl.clear();
        self.s.locals.clear();
        self.s.locals.extend_from_slice(&ty.params);
        for _ in 0..self.r.u32()? {
            let n = self.r.u32()?;
            if n as usize + self.s.locals.len() > MAX_LOCALS as usize {
                return self.r.err("local count too large");
            }
            let t = self.r.val_type()?;
            self.s.locals.resize(self.s.locals.len() + n as usize, t);
        }
        self.s.work += self.s.locals.len() as u64;
        // Nearly no function has vectors in its locals: then the slot of a local is its index.
        self.sp = self.s.locals.len() as u32;
        if self.s.locals.contains(&V128) {
            self.sp = slots(&self.s.locals);
        }
        if EMIT {
            self.s.regs.clear();
            let mut at = 0;
            for t in &self.s.locals {
                self.s.regs.push(at);
                at += t.slots();
            }
            self.s.heads.clear();
            self.s.heads.resize(at as usize, NONE);
            self.ins.reserve(self.r.remaining() / 2);
        }
        let locals = self.sp;
        if locals > MAX_SLOTS {
            return self.r.err(format!("the locals and the operands of the function need more than {MAX_SLOTS} slots"));
        }
        self.max = locals;
        self.push_ctrl(Kind::Func, BlockType::Type(type_index))?;
        while !self.s.ctrl.is_empty() {
            if self.r.is_empty() {
                return self.r.err("function body must end with \"end\" opcode");
            }
            self.instruction()?;
        }
        if !self.r.is_empty() {
            return self.r.err("operators remaining after end of function");
        }
        Ok(FuncCode {
            ins: self.ins.into(),
            params: ty.param_slots(),
            locals,
            slots: self.max,
            results: ty.result_slots(),
            handlers: self.handlers.into(),
            pool: self.pool.into(),
        })
    }

    fn enter(&mut self, kind: Kind) -> WasmResult<()> {
        let ty = self.block_type()?;
        let cond = if kind == Kind::If { Some(self.pop(I32)?) } else { None };
        let params = self.params(ty);
        self.check_top(params)?;
        // The condition is above all other operands: its register is safe while they go to their homes.
        let cond = cond.map(|v| {
            let fused = self.def_of(&v).and_then(|i| fuse(&i, false));
            // An instruction that moves an operand must not come between the comparison and the branch.
            let lazy = self.s.stack[self.clean..].iter().any(|v| matches!(v.loc, Loc::Local { .. })) || !self.in_homes(params.len());
            match fused {
                Some(_) if !lazy => self.condition(&v, false),
                _ => {
                    let a = self.reg(&v);
                    Ins::new(Op::BrIfZ, 0, a, 0, 0)
                }
            }
        });
        self.settle(params.len());
        self.pop_all(params)?;
        self.push_ctrl(kind, ty)?;
        let at = match cond {
            Some(i) => {
                let at = self.here();
                self.emit(i);
                at
            }
            None => self.bind(),
        };
        self.top().at = at;
        Ok(())
    }

    fn try_table(&mut self) -> WasmResult<()> {
        let ty = self.block_type()?;
        let params = self.params(ty);
        self.check_top(params)?;
        self.settle(params.len());
        let first = self.open.len() as u32;
        let n = self.r.u32()?;
        let over = self.here();
        let live = EMIT && self.live && n != 0;
        if live {
            self.emit(Ins::new(Op::Br, 0, 0, 0, 0));
        }
        for _ in 0..n {
            let kind = self.r.u8()?;
            if kind > 3 {
                return self.r.err(format!("invalid catch kind {kind}"));
            }
            let tag = if kind < 2 { Some(self.m.tag_index(&mut self.r)?) } else { None };
            let with_ref = kind & 1 != 0;
            let l = self.label()?;
            let want = self.label_types(l);
            self.count(want.len())?;
            let params: &[ValType] = tag.map_or(&[], |t| &self.m.types[self.m.tags[t as usize] as usize].params);
            let rest: &[ValType] = if with_ref { &[ExnRef] } else { &[] };
            if want.len() != params.len() + rest.len() || !want.iter().eq(params.iter().chain(rest)) {
                return self.r.err("type error in catch: the values of the exception do not match the branch target");
            }
            // The stub jumps to the label. The handler writes the values to the place that the label wants.
            let dst = if l == 0 { self.sp } else { self.s.ctrl[l].base };
            self.max = self.max.max(dst + slots(want));
            if self.max > MAX_SLOTS {
                return self.r.err(format!("the locals and the operands of the function need more than {MAX_SLOTS} slots"));
            }
            if live {
                self.open.push(Handler { start: 0, end: 0, tag, with_ref, dst: dst as u16, target: self.here() });
                if l == 0 {
                    self.emit(Ins::new(Op::Ret, 0, dst, 0, slots(want) as u64));
                } else {
                    self.branch(Ins::new(Op::Br, 0, 0, 0, 0), l);
                }
            }
        }
        let start = self.bind();
        if live {
            self.set_target(over, start);
            for h in &mut self.open[first as usize..] {
                h.start = start;
            }
        }
        self.pop_all(params)?;
        self.push_ctrl(Kind::Try, ty)?;
        self.top().at = first;
        Ok(())
    }

    /// The end of a block, or of the first part of an `if`: the results go to the place that the label wants.
    fn finish(&mut self) -> WasmResult<()> {
        let c = *self.top();
        let results = self.results(c.ty);
        self.check_top(results)?;
        let have = self.s.stack.len() - c.height as usize;
        if have > results.len() {
            return self.r.err(format!("expected {} elements on the stack for fallthru, found {have}", results.len()));
        }
        if self.live {
            if c.kind == Kind::Func {
                self.ret(results);
            } else {
                self.move_down(results.len(), c.base);
            }
        }
        self.truncate()
    }

    fn end(&mut self) -> WasmResult<()> {
        let mut c = *self.top();
        let (params, results) = (self.params(c.ty), self.results(c.ty));
        if c.kind == Kind::If && params != results {
            return self.r.err("type error in fallthru: an if without else must have the same parameters and results");
        }
        self.finish()?;
        c.patch = self.top().patch;
        if EMIT {
            let here = self.bind();
            if c.kind == Kind::Try {
                for mut h in self.open.drain(c.at.min(self.open.len() as u32) as usize..) {
                    h.end = here;
                    self.handlers.push(h);
                }
            }
            if c.kind == Kind::If && c.live_in {
                self.set_target(c.at, here);
            }
            self.patch(c.patch, here);
            self.live = c.live_in && (self.live || c.patch != NONE || c.kind == Kind::If);
        }
        self.s.ctrl.pop();
        if c.kind != Kind::Func {
            self.push_all(results)?;
        }
        Ok(())
    }

    fn otherwise(&mut self) -> WasmResult<()> {
        if self.top().kind != Kind::If {
            return self.r.err("else does not match an if");
        }
        self.finish()?;
        let l = self.s.ctrl.len() - 1;
        self.branch(Ins::new(Op::Br, 0, 0, 0, 0), l);
        let here = self.bind();
        let c = *self.top();
        if EMIT && c.live_in {
            self.set_target(c.at, here);
        }
        self.live = c.live_in;
        let top = self.top();
        top.kind = Kind::Else;
        top.unreachable = false;
        self.push_all(self.params(c.ty))
    }

    fn br_if(&mut self) -> WasmResult<()> {
        let l = self.label()?;
        let cond = self.pop(I32)?;
        let types = self.label_types(l);
        self.check_top(types)?;
        if self.top().unreachable {
            self.pop_all(types)?;
            return self.push_all(types);
        }
        if !EMIT || !self.live {
            return Ok(());
        }
        let n = types.len();
        let mut cond = cond;
        if n > FEW {
            cond.loc = Loc::Local { reg: self.reg(&cond), next: NONE };
            self.settle(n);
        }
        // A value that is not at its place needs instructions that run only if the branch jumps.
        if l != 0 && self.in_place(n, self.s.ctrl[l].base) {
            let i = self.condition(&cond, true);
            self.branch(i, l);
            return Ok(());
        }
        let i = self.condition(&cond, false);
        let at = self.here();
        self.emit(i);
        self.jump(l, types);
        let here = self.bind();
        self.set_target(at, here);
        Ok(())
    }

    fn br_table(&mut self) -> WasmResult<()> {
        let at = self.r.pos as u32;
        let index = self.pop(I32)?;
        let n = self.r.u32()?;
        if n > MAX_BODY || n as usize > self.r.remaining() {
            return self.r.err("invalid table count: it is larger than the function body");
        }
        self.s.labels.clear();
        let mut arity = None;
        for _ in 0..=n {
            let l = self.label()?;
            let types = self.label_types(l);
            if *arity.get_or_insert(types.len()) != types.len() {
                return self.r.err("br_table: label arity inconsistent");
            }
            // A large table can name one label many times.
            if std::mem::replace(&mut self.s.ctrl[l].seen, at) != at {
                self.check_top(types)?;
            }
            self.s.labels.push(l as u32);
        }
        if EMIT && self.live {
            let values = arity.unwrap_or(0);
            let a = self.reg(&index);
            if values > FEW {
                self.settle(values);
            }
            let table = self.here();
            self.emit(Ins::new(Op::BrTable, 0, a, 0, n as u64));
            let labels = std::mem::take(&mut self.s.labels);
            for l in &labels {
                let l = *l as usize;
                if l != 0 && self.in_place(values, self.s.ctrl[l].base) {
                    self.branch(Ins::new(Op::Br, 0, 0, 0, 0), l);
                } else {
                    self.emit(Ins::new(Op::Br, 0, 0, 0, 0));
                }
            }
            for (i, l) in labels.iter().enumerate() {
                let l = *l as usize;
                let c = self.s.ctrl[l];
                if l != 0 && self.in_place(values, c.base) {
                    continue;
                }
                if c.stub_of != table {
                    let at = self.bind();
                    self.jump(l, self.label_types(l));
                    self.s.ctrl[l].stub_of = table;
                    self.s.ctrl[l].stub_at = at;
                }
                let at = self.s.ctrl[l].stub_at;
                self.set_target(table + 1 + i as u32, at);
            }
            self.s.labels = labels;
        }
        self.unreachable()
    }

    fn select(&mut self, ty: Option<ValType>) -> WasmResult<()> {
        let c = self.pop(I32)?;
        let b = match ty {
            Some(t) => self.pop(t)?,
            None => self.pop_any()?,
        };
        let a = match ty.or(b.ty) {
            Some(t) => self.pop(t)?,
            None => self.pop_any()?,
        };
        let t = ty.or(a.ty).or(b.ty);
        if ty.is_none() && t.is_some_and(|t| t.is_ref()) {
            return self.r.err("select without type is restricted to number and simd types");
        }
        let (a, b, c) = (self.reg(&a), self.reg(&b), self.reg(&c));
        let op = if t == Some(V128) { Op::Select2 } else { Op::Select };
        self.def(Ins::new(op, self.sp, a, b, c as u64));
        self.push_loc(t, Loc::Home)
    }

    fn local(&mut self) -> WasmResult<(u32, ValType)> {
        let at = self.r.pos;
        let i = self.r.u32()?;
        match self.s.locals.get(i as usize) {
            Some(t) => Ok((if EMIT { self.s.regs[i as usize] } else { i }, *t)),
            None => {
                self.r.pos = at;
                self.r.err(format!("invalid local index: {i}"))
            }
        }
    }

    fn local_set(&mut self, tee: bool) -> WasmResult<()> {
        let (reg, ty) = self.local()?;
        let v = self.pop(ty)?;
        if EMIT && self.live {
            let same = matches!(v.loc, Loc::Local { reg: r, .. } if r == reg);
            if !same {
                let spill = self.s.heads[reg as usize] != NONE;
                if !spill && self.def_of(&v).is_some() {
                    // The instruction before this one writes the local, not the home of the operand.
                    if let Some(i) = self.ins.last_mut() {
                        i.d = reg as u16;
                    }
                    self.last = NONE;
                } else {
                    self.spill(reg);
                    self.write(reg, &v);
                    self.last = NONE;
                }
            }
        }
        if tee {
            match v.loc {
                Loc::Const(_) => self.push_loc(Some(ty), v.loc)?,
                _ => self.push_local(reg, ty)?,
            }
        }
        Ok(())
    }

    fn push_local(&mut self, reg: u32, ty: ValType) -> WasmResult<()> {
        if !EMIT || !self.live {
            return self.push(ty);
        }
        let next = std::mem::replace(&mut self.s.heads[reg as usize], self.s.stack.len() as u32);
        self.push_loc(Some(ty), Loc::Local { reg, next })
    }

    fn global(&mut self) -> WasmResult<u32> {
        self.m.global_index(&mut self.r)
    }

    fn num(&mut self, ty: ValType, bits: u64) -> WasmResult<()> {
        self.push_loc(Some(ty), Loc::Const(bits))
    }

    fn instruction(&mut self) -> WasmResult<()> {
        let at = self.r.pos;
        let op = self.r.u8()?;
        match op {
            0x00 => {
                self.emit(Ins::new(Op::Unreachable, 0, 0, 0, 0));
                self.unreachable()
            }
            0x01 => Ok(()),
            0x02 => self.enter(Kind::Block),
            0x03 => self.enter(Kind::Loop),
            0x04 => self.enter(Kind::If),
            0x05 => self.otherwise(),
            0x08 => {
                let tag = self.m.tag_index(&mut self.r)?;
                let ty = &self.m.types[self.m.tags[tag as usize] as usize];
                self.group(&ty.params, Op::Throw, tag as u64)?;
                self.unreachable()
            }
            0x0a => {
                let v = self.pop(ExnRef)?;
                let a = self.reg(&v);
                self.emit(Ins::new(Op::ThrowRef, 0, a, 0, 0));
                self.unreachable()
            }
            0x0b => self.end(),
            0x0c => {
                let l = self.label()?;
                let types = self.label_types(l);
                self.check_top(types)?;
                self.jump(l, types);
                self.unreachable()
            }
            0x0d => self.br_if(),
            0x0e => self.br_table(),
            0x0f => {
                let types = self.label_types(0);
                self.check_top(types)?;
                self.ret(types);
                self.unreachable()
            }
            0x10 | 0x12 => {
                let f = self.m.func_index(&mut self.r)?;
                let tail = op == 0x12;
                let (op, i) = match (f < self.m.imported_funcs, tail) {
                    (true, false) => (Op::CallImport, f),
                    (true, true) => (Op::ReturnCallImport, f),
                    (false, false) => (Op::Call, f - self.m.imported_funcs),
                    (false, true) => (Op::ReturnCall, f - self.m.imported_funcs),
                };
                self.call(self.m.func_type(f), Ins::new(op, 0, 0, 0, i as u64), tail)
            }
            0x11 | 0x13 => {
                let t = self.m.type_index(&mut self.r)?;
                let table = self.m.table_index(&mut self.r)?;
                if self.m.tables[table as usize].ty.elem != FuncRef {
                    return self.r.err(format!("call_indirect: immediate table #{table} is not of function type"));
                }
                let i = self.pop(I32)?;
                let a = self.reg(&i);
                let tail = op == 0x13;
                let op = if tail { Op::ReturnCallIndirect } else { Op::CallIndirect };
                self.call(&self.m.types[t as usize], Ins::new(op, 0, a, 0, t as u64 | (table as u64) << 32), tail)
            }
            0x1a => self.pop_any().map(|_| ()),
            0x1b => self.select(None),
            0x1c => {
                if self.r.u32()? != 1 {
                    return self.r.err("Invalid number of types. Select accepts exactly one type");
                }
                let t = self.r.val_type()?;
                self.select(Some(t))
            }
            0x1f => self.try_table(),
            0x20 => {
                let (reg, ty) = self.local()?;
                self.push_local(reg, ty)
            }
            0x21 => self.local_set(false),
            0x22 => self.local_set(true),
            0x23 => {
                let g = &self.m.globals[self.global()? as usize];
                let (op, at) = match g.cell {
                    Some(c) => (Op::CellGet, c),
                    None if g.ty.ty == V128 => (Op::GlobalGet2, g.slot),
                    None => (Op::GlobalGet, g.slot),
                };
                self.def(Ins::new(op, self.sp, 0, 0, at as u64));
                self.push(g.ty.ty)
            }
            0x24 => {
                let i = self.global()?;
                let g = &self.m.globals[i as usize];
                if !g.ty.mutable {
                    return self.r.err(format!("immutable global #{i} cannot be assigned"));
                }
                let v = self.pop(g.ty.ty)?;
                let a = self.reg(&v);
                let (op, at) = match g.cell {
                    Some(c) => (Op::CellSet, c),
                    None if g.ty.ty == V128 => (Op::GlobalSet2, g.slot),
                    None => (Op::GlobalSet, g.slot),
                };
                self.emit(Ins::new(op, 0, a, 0, at as u64));
                Ok(())
            }
            0x25 => {
                let t = self.m.table_index(&mut self.r)?;
                let i = self.pop(I32)?;
                let a = self.reg(&i);
                self.def(Ins::new(Op::TableGet, self.sp, a, 0, t as u64));
                self.push(self.m.tables[t as usize].ty.elem)
            }
            0x26 => {
                let t = self.m.table_index(&mut self.r)?;
                let v = self.pop(self.m.tables[t as usize].ty.elem)?;
                let i = self.pop(I32)?;
                let (a, b) = (self.reg(&i), self.reg(&v));
                self.emit(Ins::new(Op::TableSet, 0, a, b, t as u64));
                Ok(())
            }
            0x28 => self.load(2, I32, Op::Load32),
            0x29 => self.load(3, I64, Op::Load64),
            0x2a => self.load(2, F32, Op::Load32),
            0x2b => self.load(3, F64, Op::Load64),
            0x2c => self.load(0, I32, Op::Load8S32),
            0x2d => self.load(0, I32, Op::Load8U),
            0x2e => self.load(1, I32, Op::Load16S32),
            0x2f => self.load(1, I32, Op::Load16U),
            0x30 => self.load(0, I64, Op::Load8S64),
            0x31 => self.load(0, I64, Op::Load8U),
            0x32 => self.load(1, I64, Op::Load16S64),
            0x33 => self.load(1, I64, Op::Load16U),
            0x34 => self.load(2, I64, Op::Load32S64),
            0x35 => self.load(2, I64, Op::Load32),
            0x36 => self.store(2, I32, Op::Store32),
            0x37 => self.store(3, I64, Op::Store64),
            0x38 => self.store(2, F32, Op::Store32),
            0x39 => self.store(3, F64, Op::Store64),
            0x3a => self.store(0, I32, Op::Store8),
            0x3b => self.store(1, I32, Op::Store16),
            0x3c => self.store(0, I64, Op::Store8),
            0x3d => self.store(1, I64, Op::Store16),
            0x3e => self.store(2, I64, Op::Store32),
            0x3f => {
                let m = self.m.memory_index(&mut self.r)?;
                self.def(Ins::new(Op::MemSize, self.sp, 0, 0, m as u64));
                self.push(I32)
            }
            0x40 => {
                let m = self.m.memory_index(&mut self.r)?;
                let n = self.pop(I32)?;
                let a = self.reg(&n);
                self.emit(Ins::new(Op::MemGrow, self.sp, a, 0, m as u64));
                self.push(I32)
            }
            0x41 => {
                let n = self.r.i32()?;
                self.num(I32, n as u32 as u64)
            }
            0x42 => {
                let n = self.r.i64()?;
                self.num(I64, n as u64)
            }
            0x43 => {
                let n = self.r.fixed32()?;
                self.num(F32, n as u64)
            }
            0x44 => {
                let n = self.r.fixed64()?;
                self.num(F64, n)
            }
            0x45 => self.unary(I32, I32, Op::Eqz),
            0x46..=0x4f => self.compare(I32, op - 0x46),
            0x50 => self.unary(I64, I32, Op::Eqz),
            0x51..=0x5a => self.compare(I64, op - 0x51),
            0x5b => self.binary(F32, I32, Op::FEq32),
            0x5c => self.binary(F32, I32, Op::FNe32),
            0x5d => self.binary(F32, I32, Op::FLt32),
            0x5e => self.swapped(F32, I32, Op::FLt32),
            0x5f => self.binary(F32, I32, Op::FLe32),
            0x60 => self.swapped(F32, I32, Op::FLe32),
            0x61 => self.binary(F64, I32, Op::FEq64),
            0x62 => self.binary(F64, I32, Op::FNe64),
            0x63 => self.binary(F64, I32, Op::FLt64),
            0x64 => self.swapped(F64, I32, Op::FLt64),
            0x65 => self.binary(F64, I32, Op::FLe64),
            0x66 => self.swapped(F64, I32, Op::FLe64),
            0x67..=0x78 => self.integer(I32, op - 0x67),
            0x79..=0x8a => self.integer(I64, op - 0x79),
            0x8b..=0x91 => {
                const OPS: [Op; 7] = [Op::FAbs32, Op::FNeg32, Op::FCeil32, Op::FFloor32, Op::FTrunc32, Op::FNearest32, Op::FSqrt32];
                self.unary(F32, F32, OPS[op as usize - 0x8b])
            }
            0x92..=0x98 => {
                const OPS: [Op; 7] = [Op::FAdd32, Op::FSub32, Op::FMul32, Op::FDiv32, Op::FMin32, Op::FMax32, Op::FCopysign32];
                self.binary(F32, F32, OPS[op as usize - 0x92])
            }
            0x99..=0x9f => {
                const OPS: [Op; 7] = [Op::FAbs64, Op::FNeg64, Op::FCeil64, Op::FFloor64, Op::FTrunc64, Op::FNearest64, Op::FSqrt64];
                self.unary(F64, F64, OPS[op as usize - 0x99])
            }
            0xa0..=0xa6 => {
                const OPS: [Op; 7] = [Op::FAdd64, Op::FSub64, Op::FMul64, Op::FDiv64, Op::FMin64, Op::FMax64, Op::FCopysign64];
                self.binary(F64, F64, OPS[op as usize - 0xa0])
            }
            0xa7 => self.unary(I64, I32, Op::Wrap),
            0xa8 => self.unary(F32, I32, Op::I32TruncF32S),
            0xa9 => self.unary(F32, I32, Op::I32TruncF32U),
            0xaa => self.unary(F64, I32, Op::I32TruncF64S),
            0xab => self.unary(F64, I32, Op::I32TruncF64U),
            0xac => self.unary(I32, I64, Op::Ext32S64),
            0xad => self.retype(I32, I64),
            0xae => self.unary(F32, I64, Op::I64TruncF32S),
            0xaf => self.unary(F32, I64, Op::I64TruncF32U),
            0xb0 => self.unary(F64, I64, Op::I64TruncF64S),
            0xb1 => self.unary(F64, I64, Op::I64TruncF64U),
            0xb2 => self.unary(I32, F32, Op::F32ConvI32S),
            0xb3 => self.unary(I32, F32, Op::F32ConvI32U),
            0xb4 => self.unary(I64, F32, Op::F32ConvI64S),
            0xb5 => self.unary(I64, F32, Op::F32ConvI64U),
            0xb6 => self.unary(F64, F32, Op::F32Demote),
            0xb7 => self.unary(I32, F64, Op::F64ConvI32S),
            0xb8 => self.unary(I32, F64, Op::F64ConvI32U),
            0xb9 => self.unary(I64, F64, Op::F64ConvI64S),
            0xba => self.unary(I64, F64, Op::F64ConvI64U),
            0xbb => self.unary(F32, F64, Op::F64Promote),
            0xbc => self.retype(F32, I32),
            0xbd => self.retype(F64, I64),
            0xbe => self.retype(I32, F32),
            0xbf => self.retype(I64, F64),
            0xc0 => self.unary(I32, I32, Op::Ext8S32),
            0xc1 => self.unary(I32, I32, Op::Ext16S32),
            0xc2 => self.unary(I64, I64, Op::Ext8S64),
            0xc3 => self.unary(I64, I64, Op::Ext16S64),
            0xc4 => self.unary(I64, I64, Op::Ext32S64),
            0xd0 => {
                let t = self.r.heap_type()?;
                self.num(t, 0)
            }
            0xd1 => {
                let v = self.pop_any()?;
                if v.ty.is_some_and(|t| !t.is_ref()) {
                    return self.r.err("ref.is_null needs a reference");
                }
                let a = self.reg(&v);
                self.def(Ins::new(Op::Eqz, self.sp, a, 0, 0));
                self.push(I32)
            }
            0xd2 => {
                let f = self.m.func_index(&mut self.r)?;
                if !self.m.declared.get(f as usize).copied().unwrap_or(false) {
                    return self.r.err(format!("undeclared reference to function #{f}"));
                }
                self.def(Ins::new(Op::RefFunc, self.sp, 0, 0, f as u64));
                self.push(FuncRef)
            }
            0xfc => self.misc(at),
            0xfd => self.simd(at),
            _ => {
                self.r.pos = at;
                let why = match op {
                    0x06 | 0x07 | 0x09 | 0x18 | 0x19 => ": the legacy exception handling is not implemented",
                    0x14 | 0x15 | 0xd3..=0xd6 | 0xfb => ": the GC proposal is not implemented",
                    0xfe => ": the threads proposal is not implemented",
                    _ => "",
                };
                self.r.err(format!("invalid opcode 0x{op:x}{why}"))
            }
        }
    }

    fn misc(&mut self, at: usize) -> WasmResult<()> {
        const BULK: [ValType; 3] = [I32, I32, I32];
        let op = self.r.u32()?;
        match op {
            0 => self.unary(F32, I32, Op::I32SatF32S),
            1 => self.unary(F32, I32, Op::I32SatF32U),
            2 => self.unary(F64, I32, Op::I32SatF64S),
            3 => self.unary(F64, I32, Op::I32SatF64U),
            4 => self.unary(F32, I64, Op::I64SatF32S),
            5 => self.unary(F32, I64, Op::I64SatF32U),
            6 => self.unary(F64, I64, Op::I64SatF64S),
            7 => self.unary(F64, I64, Op::I64SatF64U),
            8 => {
                let d = self.m.data_index(&mut self.r)?;
                let m = self.m.memory_index(&mut self.r)?;
                self.group(&BULK, Op::MemInit, m as u64 | (d as u64) << 32)
            }
            9 => {
                let d = self.m.data_index(&mut self.r)?;
                self.emit(Ins::new(Op::DataDrop, 0, 0, 0, d as u64));
                Ok(())
            }
            10 => {
                let d = self.m.memory_index(&mut self.r)?;
                let s = self.m.memory_index(&mut self.r)?;
                self.group(&BULK, Op::MemCopy, d as u64 | (s as u64) << 32)
            }
            11 => {
                let m = self.m.memory_index(&mut self.r)?;
                self.group(&BULK, Op::MemFill, m as u64)
            }
            12 => {
                let e = self.m.elem_index(&mut self.r)?;
                let t = self.m.table_index(&mut self.r)?;
                if self.m.elems[e as usize].ty != self.m.tables[t as usize].ty.elem {
                    return self.r.err(format!("table {t} does not have the type of the element segment {e}"));
                }
                self.group(&BULK, Op::TableInit, t as u64 | (e as u64) << 32)
            }
            13 => {
                let e = self.m.elem_index(&mut self.r)?;
                self.emit(Ins::new(Op::ElemDrop, 0, 0, 0, e as u64));
                Ok(())
            }
            14 => {
                let d = self.m.table_index(&mut self.r)?;
                let s = self.m.table_index(&mut self.r)?;
                if self.m.tables[d as usize].ty.elem != self.m.tables[s as usize].ty.elem {
                    return self.r.err(format!("table {s} does not have the type of table {d}"));
                }
                self.group(&BULK, Op::TableCopy, d as u64 | (s as u64) << 32)
            }
            15 => {
                let t = self.m.table_index(&mut self.r)?;
                let n = self.pop(I32)?;
                let v = self.pop(self.m.tables[t as usize].ty.elem)?;
                let (a, b) = (self.reg(&v), self.reg(&n));
                self.emit(Ins::new(Op::TableGrow, self.sp, a, b, t as u64));
                self.push(I32)
            }
            16 => {
                let t = self.m.table_index(&mut self.r)?;
                self.def(Ins::new(Op::TableSize, self.sp, 0, 0, t as u64));
                self.push(I32)
            }
            17 => {
                let t = self.m.table_index(&mut self.r)?;
                self.group(&[I32, self.m.tables[t as usize].ty.elem, I32], Op::TableFill, t as u64)
            }
            _ => {
                self.r.pos = at;
                self.r.err(format!("invalid numeric opcode 0xfc{op:02x}"))
            }
        }
    }

    fn lane(&mut self, n: u8) -> WasmResult<u8> {
        let l = self.r.u8()?;
        if l >= n {
            return self.r.err(format!("invalid lane index {l}"));
        }
        Ok(l)
    }

    fn pool(&mut self, v: u128) -> u64 {
        if EMIT && self.live {
            self.pool.push(v);
        }
        self.pool.len().saturating_sub(1) as u64
    }

    fn v128(&mut self) -> WasmResult<u128> {
        let lo = self.r.fixed64()? as u128;
        Ok(lo | (self.r.fixed64()? as u128) << 64)
    }

    /// The vector operation `op` with the operands `from`. The result has the type `to`.
    fn vector(&mut self, op: u32, lane: u8, from: &[ValType], to: ValType) -> WasmResult<()> {
        let mut regs = [0; 3];
        for i in (0..from.len()).rev() {
            let v = self.pop(from[i])?;
            regs[i] = self.reg(&v);
        }
        let ins = if to == V128 { Op::Simd } else { Op::SimdS };
        self.def(Ins::new(ins, self.sp, regs[0], regs[1], op as u64 | (lane as u64) << 16 | (regs[2] as u64) << 32));
        self.push(to)
    }

    fn simd(&mut self, at: usize) -> WasmResult<()> {
        let op = self.r.u32()?;
        match op {
            // The size of the access: the loads, then `store`, then the accesses to one lane, then the loads with zeros.
            0..=11 | 84..=93 => {
                let size = match op {
                    0 | 11 => 4,
                    1..=6 | 10 | 87 | 91 | 93 => 3,
                    7 | 84 | 88 => 0,
                    8 | 85 | 89 => 1,
                    _ => 2,
                };
                let (mem, off) = self.memarg(size)?;
                let lanes = matches!(op, 84..=91);
                let lane = if lanes { self.lane(16 >> size)? } else { 0 };
                let imm = off as u64 | (op as u64 | (lane as u64) << 8 | (mem as u64) << 16) << 32;
                let store = matches!(op, 11 | 88..=91);
                let v = if store || lanes { Some(self.pop(V128)?) } else { None };
                let a = self.pop(I32)?;
                let a = self.reg(&a);
                let b = v.map_or(0, |v| self.reg(&v));
                if store {
                    self.emit(Ins::new(Op::StoreV, 0, a, b, imm));
                    return Ok(());
                }
                self.def(Ins::new(Op::LoadV, self.sp, a, b, imm));
                self.push(V128)
            }
            12 => {
                let v = self.v128()?;
                let i = self.pool(v);
                self.def(Ins::new(Op::ConstV, self.sp, 0, 0, i));
                self.push(V128)
            }
            13 => {
                let v = self.v128()?;
                if v.to_le_bytes().iter().any(|l| *l >= 32) {
                    return self.r.err("invalid shuffle mask");
                }
                let (b, a) = (self.pop(V128)?, self.pop(V128)?);
                let (a, b) = (self.reg(&a), self.reg(&b));
                let i = self.pool(v);
                self.def(Ins::new(Op::Shuffle, self.sp, a, b, i));
                self.push(V128)
            }
            15..=17 => self.vector(op, 0, &[I32], V128),
            18 => self.vector(op, 0, &[I64], V128),
            19 => self.vector(op, 0, &[F32], V128),
            20 => self.vector(op, 0, &[F64], V128),
            21..=34 => {
                let (n, ty, replace) = match op {
                    21 | 22 => (16, I32, false),
                    23 => (16, I32, true),
                    24 | 25 => (8, I32, false),
                    26 => (8, I32, true),
                    27 | 28 => (4, I32, op == 28),
                    29 | 30 => (2, I64, op == 30),
                    31 | 32 => (4, F32, op == 32),
                    _ => (2, F64, op == 34),
                };
                let lane = self.lane(n)?;
                if replace {
                    self.vector(op, lane, &[V128, ty], V128)
                } else {
                    self.vector(op, lane, &[V128], ty)
                }
            }
            // Three vectors: `bitselect` and the relaxed `madd`, `laneselect`, and `dot_add`.
            82 | 0x105..=0x10c | 0x113 => self.vector(op, 0, &[V128, V128, V128], V128),
            // `any_true`, `all_true`, and `bitmask`.
            83 | 99 | 100 | 131 | 132 | 163 | 164 | 195 | 196 => self.vector(op, 0, &[V128], I32),
            // The shifts.
            107..=109 | 139..=141 | 171..=173 | 203..=205 => self.vector(op, 0, &[V128, I32], V128),
            // One vector.
            77 | 94..=98 | 103..=106 | 116 | 117 | 122 | 124..=129 | 135..=138 | 148 | 160 | 161 | 167..=170 | 192 | 193 | 199..=202 | 224 | 225 | 227
            | 236 | 237 | 239 | 248..=255 | 0x101..=0x104 => self.vector(op, 0, &[V128], V128),
            154 | 162 | 165 | 166 | 175 | 176 | 178..=180 | 187 | 194 | 197 | 198 | 207 | 208 | 210..=212 | 226 | 238 => self.bad_simd(at, op),
            // Two vectors.
            14 | 35..=247 | 0x100 | 0x10d..=0x112 => self.vector(op, 0, &[V128, V128], V128),
            _ => self.bad_simd(at, op),
        }
    }

    fn bad_simd(&mut self, at: usize, op: u32) -> WasmResult<()> {
        self.r.pos = at;
        self.r.err(format!("invalid simd opcode 0xfd{op:02x}"))
    }
}
