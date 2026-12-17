//! The interpreter of the internal code.
//!
//! `run` is the loop for one instance: it has the stack, the state of the instance, and the bytes of memory 0 as local
//! references, so an instruction needs no search in the heap of the engine. The loop leaves (`Step`) for everything that
//! can run a script, allocate in the heap, or end the call, and it gives the state back first. Thus the collector sees
//! all values.
//!
//! The validator checked the code. The interpreter does not depend on that for its safety: each index has a check, and
//! code that is wrong gives the trap `INTERNAL`.

use super::code::*;
use super::module::*;
use super::types::*;
use super::*;
use crate::builtins::arraybuffer;
use crate::heap::MARK_TRAP;
use crate::interp::{JsResult, Vm};

/// The slots that the frames of all active calls can use together.
const LIVE: usize = 1 << 17;
/// The number of registers that an instruction can name.
const WINDOW: usize = 1 << 16;
/// The size of the stack. A frame starts below `LIVE`, so each of its registers is in the stack.
pub const SLOTS: usize = LIVE + WINDOW;
const MAX_FRAMES: usize = 50_000;

/// The value of `Frame::pc` before the function starts.
const ENTER: u32 = u32::MAX;

/// The steps between two looks at the limits of the engine.
const FUEL: i64 = 1 << 18;
/// The most bytes of code for one byte of a body: an instruction of one byte can make one `Ins` of 16 bytes.
const CODE_PER_BYTE: usize = 17;

const INTERNAL: &str = "internal error";
const MEMORY: &str = "memory access out of bounds";
const TABLE: &str = "table index is out of bounds";
const SIGNATURE: &str = "null function or function signature mismatch";
const FLOAT: &str = "float unrepresentable in integer range";

/// A call. The frame of the function that runs is not in `Stack::frames` while the loop has it.
#[derive(Clone, Copy)]
pub struct Frame {
    pub instance: ObjId,
    /// The index in `Module::bodies`.
    pub func: u32,
    /// The next instruction.
    pub pc: u32,
    /// The first slot.
    pub base: u32,
}

/// The reason why the loop stops.
enum Step {
    Done,
    /// The current frame belongs to a different instance.
    Switch,
    /// The steps of this part are used.
    Tick,
    /// The current frame is at its start, and its function has no code.
    Compile,
    Overflow,
    Trap(&'static str),
    /// Call a function that the loop cannot run: a JavaScript function, or a function of a different realm.
    /// The arguments are at the register `at`.
    Call { instance: ObjId, func: u32, at: u16, tail: bool },
    /// An instruction that needs the engine.
    Slow(Ins),
}

type Regs = [u64; WINDOW];

#[inline(always)]
fn window(stack: &mut [u64], base: usize) -> Option<&mut Regs> {
    stack.get_mut(base..)?.first_chunk_mut::<WINDOW>()
}

#[inline(always)]
fn read<const N: usize>(mem: &[u8], at: u64) -> Option<[u8; N]> {
    mem.get(usize::try_from(at).ok()?..)?.first_chunk::<N>().copied()
}

#[inline(always)]
fn write<const N: usize>(mem: &mut [u8], at: u64, v: [u8; N]) -> Option<()> {
    *mem.get_mut(usize::try_from(at).ok()?..)?.first_chunk_mut::<N>()? = v;
    Some(())
}

#[inline(always)]
fn vector(regs: &Regs, r: u16) -> u128 {
    regs[r as usize] as u128 | (regs[r.wrapping_add(1) as usize] as u128) << 64
}

#[inline(always)]
fn set_vector(regs: &mut Regs, r: u16, v: u128) {
    regs[r as usize] = v as u64;
    regs[r.wrapping_add(1) as usize] = (v >> 64) as u64;
}

/// The reference to the function `i` of the module of an instance.
pub fn function(inst: &Instance, id: ObjId, i: u32) -> u64 {
    match inst.imports.get(i as usize) {
        Some(FuncImport::Wasm(o, i)) => func_ref(*o, *i),
        _ => func_ref(id, i),
    }
}

/// The value of a constant expression.
pub fn constant(heap: &Heap, inst: &Instance, id: ObjId, e: &ConstExpr) -> [u64; 2] {
    let one = |op: &ConstOp| match op {
        ConstOp::Num(n) => [*n, 0],
        ConstOp::V128(v) => [*v as u64, (*v >> 64) as u64],
        ConstOp::Func(f) => [function(inst, id, *f), 0],
        ConstOp::Global(g) => global_value(heap, inst, *g),
        _ => [NULL, 0],
    };
    let ops = match e {
        ConstExpr::One(op) => return one(op),
        ConstExpr::Many(ops) => ops,
    };
    let mut stack: Vec<[u64; 2]> = Vec::new();
    for op in ops {
        let v = match op {
            ConstOp::Add32 | ConstOp::Sub32 | ConstOp::Mul32 | ConstOp::Add64 | ConstOp::Sub64 | ConstOp::Mul64 => {
                let b = stack.pop().unwrap_or_default()[0];
                let a = stack.pop().unwrap_or_default()[0];
                let narrow = |v: u64| v as u32 as u64;
                let v = match op {
                    ConstOp::Add32 => narrow(a.wrapping_add(b)),
                    ConstOp::Sub32 => narrow(a.wrapping_sub(b)),
                    ConstOp::Mul32 => narrow(a.wrapping_mul(b)),
                    ConstOp::Add64 => a.wrapping_add(b),
                    ConstOp::Sub64 => a.wrapping_sub(b),
                    _ => a.wrapping_mul(b),
                };
                [v, 0]
            }
            op => one(op),
        };
        stack.push(v);
    }
    stack.pop().unwrap_or_default()
}

/// The value of the global variable `g` of an instance.
pub fn global_value(heap: &Heap, inst: &Instance, g: u32) -> [u64; 2] {
    let Some(g) = inst.module.globals.get(g as usize) else { return [0; 2] };
    if let Some(c) = g.cell {
        return inst.cells.get(c as usize).map_or([0; 2], |c| global(heap, *c).bits);
    }
    let at = |i: u32| inst.globals.get((g.slot + i) as usize).copied().unwrap_or(0);
    [at(0), if g.ty.ty == ValType::V128 { at(1) } else { 0 }]
}

// ---- Floating point ----

pub fn quiet32(x: f32, f: fn(f32) -> f32) -> f32 {
    if x.is_nan() {
        x + x
    } else {
        f(x)
    }
}

pub fn quiet64(x: f64, f: fn(f64) -> f64) -> f64 {
    if x.is_nan() {
        x + x
    } else {
        f(x)
    }
}

macro_rules! min_max {
    ($min:ident, $max:ident, $f:ty) => {
        pub fn $min(a: $f, b: $f) -> $f {
            if a.is_nan() || b.is_nan() {
                a + b
            } else if a == b {
                // Only -0 and +0 are equal and different.
                <$f>::from_bits(a.to_bits() | b.to_bits())
            } else if a < b {
                a
            } else {
                b
            }
        }
        pub fn $max(a: $f, b: $f) -> $f {
            if a.is_nan() || b.is_nan() {
                a + b
            } else if a == b {
                <$f>::from_bits(a.to_bits() & b.to_bits())
            } else if a > b {
                a
            } else {
                b
            }
        }
    };
}
min_max!(min32, max32, f32);
min_max!(min64, max64, f64);

/// The result of a conversion of a number to an integer that traps.
fn truncate(op: Op, x: f64) -> Option<u64> {
    let within = |low: f64, high: f64| x > low && x < high;
    match op {
        Op::I32TruncF32S | Op::I32TruncF64S => within(-2147483649.0, 2147483648.0).then_some(x as i32 as u32 as u64),
        Op::I32TruncF32U | Op::I32TruncF64U => within(-1.0, 4294967296.0).then_some(x as u32 as u64),
        Op::I64TruncF32S | Op::I64TruncF64S => (-9223372036854775808.0..9223372036854775808.0).contains(&x).then_some(x as i64 as u64),
        _ => within(-1.0, 18446744073709551616.0).then_some(x as u64),
    }
}

// ---- Tables and memories ----

/// The bytes of the memory `m`. The loop has the bytes of memory 0; a module can import one memory two times.
fn memory_of<'a>(heap: &'a mut Heap, inst: &Instance, mem: &'a mut [u8], m: usize) -> Option<&'a mut [u8]> {
    let o = *inst.memories.get(m)?;
    if m == 0 || o == inst.memories[0] {
        return Some(mem);
    }
    let buffer = memory(heap, o).buffer;
    Some(&mut arraybuffer::buf_mut(heap, buffer).data)
}

fn part(start: u32, n: u32, len: usize) -> Option<std::ops::Range<usize>> {
    let end = start as u64 + n as u64;
    (end <= len as u64).then_some(start as usize..end as usize)
}

fn bulk(heap: &mut Heap, inst: &mut Instance, id: ObjId, mem: &mut [u8], i: &Ins, regs: &Regs) -> Result<(), &'static str> {
    let at = |n: u16| regs[i.a.wrapping_add(n) as usize] as u32;
    let (x, y, n) = (at(0), at(1), at(2));
    let (low, high) = (i.imm as u32 as usize, (i.imm >> 32) as usize);
    match i.op {
        Op::MemFill => {
            let mem = memory_of(heap, inst, mem, low).ok_or(INTERNAL)?;
            let to = part(x, n, mem.len()).ok_or(MEMORY)?;
            mem[to].fill(y as u8);
        }
        Op::MemCopy => {
            let same = match (inst.memories.get(low), inst.memories.get(high)) {
                (Some(a), Some(b)) => a == b,
                _ => return Err(INTERNAL),
            };
            if same {
                let mem = memory_of(heap, inst, mem, low).ok_or(INTERNAL)?;
                let to = part(x, n, mem.len()).ok_or(MEMORY)?;
                let from = part(y, n, mem.len()).ok_or(MEMORY)?;
                mem.copy_within(from, to.start);
            } else {
                // Two memories: the bytes go through a small buffer, after the two checks.
                part(x, n, memory_of(heap, inst, mem, low).ok_or(INTERNAL)?.len()).ok_or(MEMORY)?;
                part(y, n, memory_of(heap, inst, mem, high).ok_or(INTERNAL)?.len()).ok_or(MEMORY)?;
                let mut part = [0u8; 4096];
                let mut done = 0;
                while done < n as usize {
                    let len = part.len().min(n as usize - done);
                    let (from, to) = (y as usize + done, x as usize + done);
                    part[..len].copy_from_slice(&memory_of(heap, inst, mem, high).ok_or(INTERNAL)?[from..from + len]);
                    memory_of(heap, inst, mem, low).ok_or(INTERNAL)?[to..to + len].copy_from_slice(&part[..len]);
                    done += len;
                }
            }
        }
        Op::MemInit => {
            let module = inst.module.clone();
            let data = module.data.get(high).ok_or(INTERNAL)?;
            let bytes = if inst.dropped_data[high] { &[] } else { &module.bytes[data.bytes.clone()] };
            let mem = memory_of(heap, inst, mem, low).ok_or(INTERNAL)?;
            let to = part(x, n, mem.len()).ok_or(MEMORY)?;
            let from = part(y, n, bytes.len()).ok_or(MEMORY)?;
            mem[to].copy_from_slice(&bytes[from]);
        }
        Op::TableInit => {
            let module = inst.module.clone();
            let elem = module.elems.get(high).ok_or(INTERNAL)?;
            let o = *inst.tables.get(low).ok_or(INTERNAL)?;
            let len = if inst.dropped_elems[high] { 0 } else { elem.items.len() };
            let to = part(x, n, table(heap, o).elems.len()).ok_or(TABLE)?;
            let from = part(y, n, len).ok_or("element segment out of bounds")?;
            for (to, from) in to.zip(from) {
                let v = match &elem.items {
                    ElemItems::Funcs(f) => function(inst, id, f[from]),
                    ElemItems::Exprs(e) => constant(heap, inst, id, &e[from])[0],
                };
                table_mut(heap, o).elems[to] = v;
            }
        }
        Op::TableCopy => {
            let (a, b) = (*inst.tables.get(low).ok_or(INTERNAL)?, *inst.tables.get(high).ok_or(INTERNAL)?);
            let to = part(x, n, table(heap, a).elems.len()).ok_or(TABLE)?;
            let from = part(y, n, table(heap, b).elems.len()).ok_or(TABLE)?;
            if a == b {
                table_mut(heap, a).elems.copy_within(from, to.start);
            } else {
                let source = std::mem::take(&mut table_mut(heap, b).elems);
                table_mut(heap, a).elems[to].copy_from_slice(&source[from]);
                table_mut(heap, b).elems = source;
            }
        }
        Op::TableFill => {
            let o = *inst.tables.get(low).ok_or(INTERNAL)?;
            let elems = &mut table_mut(heap, o).elems;
            let to = part(x, n, elems.len()).ok_or(TABLE)?;
            elems[to].fill(regs[i.a.wrapping_add(1) as usize]);
        }
        _ => return Err(INTERNAL),
    }
    Ok(())
}

// ---- The loop ----

/// The state of the engine that the loop holds.
struct Cx<'a> {
    heap: &'a mut Heap,
    inst: &'a mut Instance,
    mem: &'a mut [u8],
    stack: &'a mut [u64],
    frames: &'a mut Vec<Frame>,
    /// The number of frames below the call that Rust code started.
    floor: usize,
    fuel: i64,
}

/// Run the frame `cur` until something needs the engine.
fn run(cx: &mut Cx, cur: &mut Frame) -> Step {
    let module = cx.inst.module.clone();
    let module = &*module;
    let Cx { heap, inst, mem, stack, frames, floor, fuel: fuel_left } = cx;
    let mem: &mut [u8] = mem;
    let id = cur.instance;
    let mut fuel = *fuel_left;
    let mut func = cur.func as usize;
    let mut base = cur.base as usize;
    let mut pc = cur.pc as usize;
    let mut code: &FuncCode;
    let mut regs: &mut Regs;

    macro_rules! leave {
        ($step:expr) => {{
            *cur = Frame { instance: id, func: func as u32, pc: pc as u32, base: base as u32 };
            *fuel_left = fuel;
            return $step;
        }};
    }
    macro_rules! trap {
        ($message:expr) => {
            leave!(Step::Trap($message))
        };
    }

    // The start of a function: check the stack, and set the locals to zero.
    macro_rules! start {
        () => {{
            let Some(c) = module.bodies.get(func).and_then(|_| module.code(func)) else {
                pc = ENTER as usize;
                leave!(Step::Compile)
            };
            if base + c.slots as usize > LIVE || frames.len() > MAX_FRAMES {
                pc = ENTER as usize;
                leave!(Step::Overflow)
            }
            code = c;
            pc = 0;
            let Some(r) = window(stack, base) else { trap!(INTERNAL) };
            regs = r;
            let (from, to) = (c.params as usize, c.locals as usize);
            if from < to {
                regs[from..to.min(WINDOW)].fill(0);
                fuel -= (to - from) as i64 / 8;
            }
        }};
    }
    macro_rules! resume {
        () => {{
            let Some(c) = module.bodies.get(func).and_then(|_| module.code(func)) else { trap!(INTERNAL) };
            code = c;
            let Some(r) = window(stack, base) else { trap!(INTERNAL) };
            regs = r;
        }};
    }

    if cur.pc == ENTER {
        start!()
    } else {
        resume!()
    }

    // Start the function `$f` of this module. Its arguments are at the register `$at`.
    macro_rules! enter {
        ($f:expr, $at:expr, $tail:expr) => {{
            let at = $at as usize;
            fuel -= pc as i64;
            if $tail {
                let n = module.func_type(module.imported_funcs + $f as u32).param_slots() as usize;
                for i in 0..n {
                    regs[i] = regs[(at + i) & (WINDOW - 1)];
                }
            } else {
                frames.push(Frame { instance: id, func: func as u32, pc: pc as u32, base: base as u32 });
                fuel += pc as i64;
                base += at;
            }
            func = $f;
            start!();
            if fuel < 0 {
                leave!(Step::Tick)
            }
        }};
    }
    // Call the function `$f` of the instance `$o`, which is not this instance.
    macro_rules! enter_other {
        ($o:expr, $f:expr, $at:expr, $tail:expr) => {{
            let (o, f, at): (ObjId, u32, u16) = ($o, $f, $at);
            let other = heap.live_obj(o).map(|x| x.realm);
            let Some(callee) = heap.live_obj(o).and_then(|_| instance_slot(heap, o).as_ref()) else { trap!(INTERNAL) };
            let imported = callee.module.imported_funcs;
            if f < imported || other != Some(heap.realm_id) {
                leave!(Step::Call { instance: o, func: f, at, tail: $tail })
            }
            let mut to = base + at as usize;
            if $tail {
                let n = callee.module.func_type(f).param_slots() as usize;
                for i in 0..n {
                    regs[i] = regs[(at as usize + i) & (WINDOW - 1)];
                }
                to = base;
            } else {
                frames.push(Frame { instance: id, func: func as u32, pc: pc as u32, base: base as u32 });
            }
            fuel -= 16;
            *cur = Frame { instance: o, func: f - imported, pc: ENTER, base: to as u32 };
            *fuel_left = fuel;
            return Step::Switch;
        }};
    }
    macro_rules! finish {
        () => {{
            fuel -= pc as i64;
            if frames.len() <= *floor {
                leave!(Step::Done)
            }
            let Some(f) = frames.pop() else { leave!(Step::Done) };
            if f.instance != id {
                *cur = f;
                *fuel_left = fuel;
                return Step::Switch;
            }
            func = f.func as usize;
            base = f.base as usize;
            pc = f.pc as usize;
            resume!();
        }};
    }
    macro_rules! jump {
        ($i:expr) => {{
            let to = $i.imm as u32 as usize;
            fuel -= pc as i64 - to as i64;
            pc = to;
            if fuel < 0 {
                leave!(Step::Tick)
            }
        }};
    }
    macro_rules! r {
        ($r:expr) => {
            regs[$r as usize]
        };
    }
    macro_rules! set {
        ($i:expr, $v:expr) => {{
            let v = $v;
            regs[$i.d as usize] = v;
        }};
    }
    macro_rules! flag {
        ($i:expr, $v:expr) => {{
            let v = $v;
            regs[$i.d as usize] = v as u64;
        }};
    }
    macro_rules! f32s {
        ($i:expr, |$a:ident, $b:ident| $v:expr) => {{
            let ($a, $b) = (f32::from_bits(r!($i.a) as u32), f32::from_bits(r!($i.b) as u32));
            set!($i, ($v).to_bits() as u64)
        }};
        ($i:expr, |$a:ident| $v:expr) => {{
            let $a = f32::from_bits(r!($i.a) as u32);
            set!($i, ($v).to_bits() as u64)
        }};
        ($i:expr, $op:tt) => {
            flag!($i, f32::from_bits(r!($i.a) as u32) $op f32::from_bits(r!($i.b) as u32))
        };
    }
    macro_rules! f64s {
        ($i:expr, |$a:ident, $b:ident| $v:expr) => {{
            let ($a, $b) = (f64::from_bits(r!($i.a)), f64::from_bits(r!($i.b)));
            set!($i, ($v).to_bits())
        }};
        ($i:expr, |$a:ident| $v:expr) => {{
            let $a = f64::from_bits(r!($i.a));
            set!($i, ($v).to_bits())
        }};
        ($i:expr, $op:tt) => {
            flag!($i, f64::from_bits(r!($i.a)) $op f64::from_bits(r!($i.b)))
        };
    }
    macro_rules! address {
        ($i:expr) => {
            (r!($i.a) as u32 as u64 + $i.imm as u32 as u64)
        };
    }
    macro_rules! load {
        ($i:expr, $mem:expr, $at:expr, $n:literal, |$b:ident| $v:expr) => {
            match read::<$n>($mem, $at) {
                Some($b) => set!($i, $v),
                None => trap!(MEMORY),
            }
        };
    }
    macro_rules! store {
        ($i:expr, $mem:expr, $n:literal) => {{
            let v = *r!($i.b).to_le_bytes().first_chunk::<$n>().unwrap_or(&[0; $n]);
            if write::<$n>($mem, address!($i), v).is_none() {
                trap!(MEMORY)
            }
        }};
    }
    // The loads and the stores for the bytes `$mem`.
    macro_rules! access {
        ($i:expr, $op:expr, $mem:expr) => {
            match $op {
                Op::Load32 => load!($i, $mem, address!($i), 4, |b| u32::from_le_bytes(b) as u64),
                Op::Load64 => load!($i, $mem, address!($i), 8, |b| u64::from_le_bytes(b)),
                Op::Load8U => load!($i, $mem, address!($i), 1, |b| b[0] as u64),
                Op::Load16U => load!($i, $mem, address!($i), 2, |b| u16::from_le_bytes(b) as u64),
                Op::Load8S32 => load!($i, $mem, address!($i), 1, |b| b[0] as i8 as i32 as u32 as u64),
                Op::Load16S32 => load!($i, $mem, address!($i), 2, |b| i16::from_le_bytes(b) as i32 as u32 as u64),
                Op::Load8S64 => load!($i, $mem, address!($i), 1, |b| b[0] as i8 as i64 as u64),
                Op::Load16S64 => load!($i, $mem, address!($i), 2, |b| i16::from_le_bytes(b) as i64 as u64),
                Op::Load32S64 => load!($i, $mem, address!($i), 4, |b| i32::from_le_bytes(b) as i64 as u64),
                Op::Store8 => store!($i, $mem, 1),
                Op::Store16 => store!($i, $mem, 2),
                Op::Store32 => store!($i, $mem, 4),
                Op::Store64 => store!($i, $mem, 8),
                _ => trap!(INTERNAL),
            }
        };
    }

    loop {
        let Some(i) = code.ins.get(pc) else { trap!(INTERNAL) };
        pc += 1;
        match i.op {
            Op::Unreachable => trap!("unreachable"),

            // ---- Control ----
            Op::Br => jump!(i),
            Op::BrIf => {
                if r!(i.a) != 0 {
                    jump!(i)
                }
            }
            Op::BrIfZ => {
                if r!(i.a) == 0 {
                    jump!(i)
                }
            }
            Op::BrEq => {
                if r!(i.a) == r!(i.b) {
                    jump!(i)
                }
            }
            Op::BrNe => {
                if r!(i.a) != r!(i.b) {
                    jump!(i)
                }
            }
            Op::BrLtS32 => {
                if (r!(i.a) as i32) < r!(i.b) as i32 {
                    jump!(i)
                }
            }
            Op::BrLeS32 => {
                if r!(i.a) as i32 <= r!(i.b) as i32 {
                    jump!(i)
                }
            }
            Op::BrLtS64 => {
                if (r!(i.a) as i64) < r!(i.b) as i64 {
                    jump!(i)
                }
            }
            Op::BrLeS64 => {
                if r!(i.a) as i64 <= r!(i.b) as i64 {
                    jump!(i)
                }
            }
            Op::BrLtU => {
                if r!(i.a) < r!(i.b) {
                    jump!(i)
                }
            }
            Op::BrLeU => {
                if r!(i.a) <= r!(i.b) {
                    jump!(i)
                }
            }
            Op::BrEqI => {
                if r!(i.a) == i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrNeI => {
                if r!(i.a) != i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrLtSI => {
                if (r!(i.a) as i32) < (i.imm >> 32) as i32 {
                    jump!(i)
                }
            }
            Op::BrGtSI => {
                if r!(i.a) as i32 > (i.imm >> 32) as i32 {
                    jump!(i)
                }
            }
            Op::BrLeSI => {
                if r!(i.a) as i32 <= (i.imm >> 32) as i32 {
                    jump!(i)
                }
            }
            Op::BrGeSI => {
                if r!(i.a) as i32 >= (i.imm >> 32) as i32 {
                    jump!(i)
                }
            }
            Op::BrLtUI => {
                if r!(i.a) < i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrGtUI => {
                if r!(i.a) > i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrLeUI => {
                if r!(i.a) <= i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrGeUI => {
                if r!(i.a) >= i.imm >> 32 {
                    jump!(i)
                }
            }
            Op::BrTable => pc += (r!(i.a) as u32 as u64).min(i.imm) as usize,
            Op::Ret1 => {
                regs[0] = r!(i.a);
                finish!()
            }
            Op::Ret => {
                let a = i.a as usize;
                for k in 0..(i.imm as usize).min(WINDOW) {
                    regs[k] = regs[(a + k) & (WINDOW - 1)];
                }
                finish!()
            }
            Op::Call => enter!(i.imm as usize, i.d, false),
            Op::ReturnCall => enter!(i.imm as usize, i.d, true),
            Op::CallImport | Op::ReturnCallImport => {
                let tail = i.op == Op::ReturnCallImport;
                match inst.imports.get(i.imm as usize) {
                    Some(FuncImport::Host(_)) => leave!(Step::Call { instance: id, func: i.imm as u32, at: i.d, tail }),
                    Some(FuncImport::Wasm(o, f)) if *o == id => enter!((*f - module.imported_funcs) as usize, i.d, tail),
                    Some(FuncImport::Wasm(o, f)) => enter_other!(*o, *f, i.d, tail),
                    None => trap!(INTERNAL),
                }
            }
            Op::CallIndirect | Op::ReturnCallIndirect => {
                let tail = i.op == Op::ReturnCallIndirect;
                let Some(t) = inst.tables.get((i.imm >> 32) as usize) else { trap!(INTERNAL) };
                let Some(f) = table(heap, *t).elems.get(r!(i.a) as u32 as usize) else { trap!(TABLE) };
                let Some((o, f)) = func_parts(*f) else { trap!(SIGNATURE) };
                let want = i.imm as u32 as usize;
                if o == id {
                    if module.canon.get(want) != module.funcs.get(f as usize).and_then(|t| module.canon.get(*t as usize)) {
                        trap!(SIGNATURE)
                    }
                    if f < module.imported_funcs {
                        leave!(Step::Call { instance: id, func: f, at: i.d, tail })
                    }
                    enter!((f - module.imported_funcs) as usize, i.d, tail)
                } else {
                    let Some(other) = heap.live_obj(o).and_then(|_| instance_slot(heap, o).as_ref()) else { trap!(INTERNAL) };
                    if module.types.get(want) != Some(other.module.func_type(f)) {
                        trap!(SIGNATURE)
                    }
                    enter_other!(o, f, i.d, tail)
                }
            }

            // ---- Moves ----
            Op::Move => set!(i, r!(i.a)),
            Op::Move2 => {
                let v = vector(regs, i.a);
                set_vector(regs, i.d, v)
            }
            Op::CopyN => {
                for k in 0..(i.imm as usize).min(WINDOW) {
                    regs[(i.d as usize + k) & (WINDOW - 1)] = regs[(i.a as usize + k) & (WINDOW - 1)];
                }
            }
            Op::Const => set!(i, i.imm),
            Op::ConstV => {
                let Some(v) = code.pool.get(i.imm as usize) else { trap!(INTERNAL) };
                set_vector(regs, i.d, *v)
            }
            Op::Select => set!(i, if r!(i.imm as u16) != 0 { r!(i.a) } else { r!(i.b) }),
            Op::Select2 => {
                let v = vector(regs, if r!(i.imm as u16) != 0 { i.a } else { i.b });
                set_vector(regs, i.d, v)
            }
            Op::GlobalGet => {
                let Some(v) = inst.globals.get(i.imm as usize) else { trap!(INTERNAL) };
                set!(i, *v)
            }
            Op::GlobalSet => {
                let Some(v) = inst.globals.get_mut(i.imm as usize) else { trap!(INTERNAL) };
                *v = r!(i.a)
            }
            Op::GlobalGet2 => {
                let Some([a, b]) = inst.globals.get(i.imm as usize..).and_then(|s| s.first_chunk()) else { trap!(INTERNAL) };
                set_vector(regs, i.d, *a as u128 | (*b as u128) << 64)
            }
            Op::GlobalSet2 => {
                let Some(v) = inst.globals.get_mut(i.imm as usize..).and_then(|s| s.first_chunk_mut::<2>()) else { trap!(INTERNAL) };
                *v = [r!(i.a), r!(i.a.wrapping_add(1))]
            }
            Op::CellGet => {
                let Some(c) = inst.cells.get(i.imm as usize) else { trap!(INTERNAL) };
                let g = global(heap, *c);
                set!(i, g.bits[0]);
                if g.ty.ty == ValType::V128 {
                    regs[i.d.wrapping_add(1) as usize] = g.bits[1];
                }
            }
            Op::CellSet => {
                let Some(c) = inst.cells.get(i.imm as usize) else { trap!(INTERNAL) };
                let g = global_mut(heap, *c);
                g.bits[0] = r!(i.a);
                if g.ty.ty == ValType::V128 {
                    g.bits[1] = r!(i.a.wrapping_add(1));
                }
            }

            // ---- Memory ----
            Op::Load32X => load!(i, mem, (r!(i.a) as u32).wrapping_add(r!(i.b) as u32) as u64 + i.imm, 4, |b| u32::from_le_bytes(b) as u64),
            Op::Load64X => load!(i, mem, (r!(i.a) as u32).wrapping_add(r!(i.b) as u32) as u64 + i.imm, 8, |b| u64::from_le_bytes(b)),
            Op::Load8UX => load!(i, mem, (r!(i.a) as u32).wrapping_add(r!(i.b) as u32) as u64 + i.imm, 1, |b| b[0] as u64),
            Op::Load32 => access!(i, Op::Load32, mem),
            Op::Load64 => access!(i, Op::Load64, mem),
            Op::Load8U => access!(i, Op::Load8U, mem),
            Op::Load16U => access!(i, Op::Load16U, mem),
            Op::Load8S32 => access!(i, Op::Load8S32, mem),
            Op::Load16S32 => access!(i, Op::Load16S32, mem),
            Op::Load8S64 => access!(i, Op::Load8S64, mem),
            Op::Load16S64 => access!(i, Op::Load16S64, mem),
            Op::Load32S64 => access!(i, Op::Load32S64, mem),
            Op::Store8 => access!(i, Op::Store8, mem),
            Op::Store16 => access!(i, Op::Store16, mem),
            Op::Store32 => access!(i, Op::Store32, mem),
            Op::Store64 => access!(i, Op::Store64, mem),
            Op::LoadM | Op::StoreM => {
                let (m, op) = if i.op == Op::LoadM { (i.b, i.imm >> 32) } else { (i.d, i.imm >> 32) };
                let Some(mem) = memory_of(heap, inst, mem, m as usize) else { trap!(INTERNAL) };
                let op = OTHER_MEMORY.iter().find(|o| **o as u64 == op).copied().unwrap_or(Op::Unreachable);
                access!(i, op, mem)
            }
            Op::LoadV | Op::StoreV => {
                let what = i.imm >> 32;
                let (op, lane) = (what as u8, (what >> 8) as u8);
                let Some(mem) = memory_of(heap, inst, mem, (what >> 16) as usize) else { trap!(INTERNAL) };
                if i.op == Op::LoadV {
                    let Some(v) = simd::load(op, lane, mem, address!(i), || vector(regs, i.b)) else { trap!(MEMORY) };
                    set_vector(regs, i.d, v)
                } else if simd::store(op, lane, mem, address!(i), vector(regs, i.b)).is_none() {
                    trap!(MEMORY)
                }
            }
            Op::MemSize => {
                let Some(mem) = memory_of(heap, inst, mem, i.imm as usize) else { trap!(INTERNAL) };
                set!(i, (mem.len() / PAGE) as u64)
            }
            Op::MemFill | Op::MemCopy | Op::MemInit | Op::TableFill | Op::TableCopy | Op::TableInit => {
                let n = r!(i.a.wrapping_add(2)) as u32;
                if let Err(e) = bulk(heap, inst, id, mem, i, regs) {
                    trap!(e)
                }
                fuel -= n as i64 / if matches!(i.op, Op::MemFill | Op::MemCopy | Op::MemInit) { 64 } else { 4 };
                if fuel < 0 {
                    leave!(Step::Tick)
                }
            }
            Op::DataDrop => {
                if let Some(d) = inst.dropped_data.get_mut(i.imm as usize) {
                    *d = true;
                }
            }
            Op::ElemDrop => {
                if let Some(d) = inst.dropped_elems.get_mut(i.imm as usize) {
                    *d = true;
                }
            }

            // ---- Tables and references ----
            Op::TableGet => {
                let Some(t) = inst.tables.get(i.imm as usize) else { trap!(INTERNAL) };
                let Some(v) = table(heap, *t).elems.get(r!(i.a) as u32 as usize) else { trap!(TABLE) };
                set!(i, *v)
            }
            Op::TableSet => {
                let Some(t) = inst.tables.get(i.imm as usize) else { trap!(INTERNAL) };
                let Some(v) = table_mut(heap, *t).elems.get_mut(r!(i.a) as u32 as usize) else { trap!(TABLE) };
                *v = r!(i.b)
            }
            Op::TableSize => {
                let Some(t) = inst.tables.get(i.imm as usize) else { trap!(INTERNAL) };
                set!(i, table(heap, *t).elems.len() as u64)
            }
            Op::RefFunc => set!(i, function(inst, id, i.imm as u32)),
            Op::MemGrow | Op::TableGrow | Op::Throw | Op::ThrowRef => leave!(Step::Slow(*i)),

            // ---- Integers ----
            Op::Eqz => flag!(i, r!(i.a) == 0),
            Op::Eq => flag!(i, r!(i.a) == r!(i.b)),
            Op::Ne => flag!(i, r!(i.a) != r!(i.b)),
            Op::LtS32 => flag!(i, (r!(i.a) as i32) < r!(i.b) as i32),
            Op::LeS32 => flag!(i, r!(i.a) as i32 <= r!(i.b) as i32),
            Op::LtS64 => flag!(i, (r!(i.a) as i64) < r!(i.b) as i64),
            Op::LeS64 => flag!(i, r!(i.a) as i64 <= r!(i.b) as i64),
            Op::LtU => flag!(i, r!(i.a) < r!(i.b)),
            Op::LeU => flag!(i, r!(i.a) <= r!(i.b)),
            Op::EqI => flag!(i, r!(i.a) == i.imm),
            Op::NeI => flag!(i, r!(i.a) != i.imm),
            Op::LtS32I => flag!(i, (r!(i.a) as i32) < i.imm as i32),
            Op::GtS32I => flag!(i, r!(i.a) as i32 > i.imm as i32),
            Op::LeS32I => flag!(i, r!(i.a) as i32 <= i.imm as i32),
            Op::GeS32I => flag!(i, r!(i.a) as i32 >= i.imm as i32),
            Op::LtS64I => flag!(i, (r!(i.a) as i64) < i.imm as i64),
            Op::GtS64I => flag!(i, r!(i.a) as i64 > i.imm as i64),
            Op::LeS64I => flag!(i, r!(i.a) as i64 <= i.imm as i64),
            Op::GeS64I => flag!(i, r!(i.a) as i64 >= i.imm as i64),
            Op::LtUI => flag!(i, r!(i.a) < i.imm),
            Op::GtUI => flag!(i, r!(i.a) > i.imm),
            Op::LeUI => flag!(i, r!(i.a) <= i.imm),
            Op::GeUI => flag!(i, r!(i.a) >= i.imm),
            Op::And => set!(i, r!(i.a) & r!(i.b)),
            Op::Or => set!(i, r!(i.a) | r!(i.b)),
            Op::Xor => set!(i, r!(i.a) ^ r!(i.b)),
            Op::AndI => set!(i, r!(i.a) & i.imm),
            Op::OrI => set!(i, r!(i.a) | i.imm),
            Op::XorI => set!(i, r!(i.a) ^ i.imm),
            Op::Add32 => set!(i, (r!(i.a) as u32).wrapping_add(r!(i.b) as u32) as u64),
            Op::Sub32 => set!(i, (r!(i.a) as u32).wrapping_sub(r!(i.b) as u32) as u64),
            Op::Mul32 => set!(i, (r!(i.a) as u32).wrapping_mul(r!(i.b) as u32) as u64),
            Op::Add32I => set!(i, (r!(i.a) as u32).wrapping_add(i.imm as u32) as u64),
            Op::Mul32I => set!(i, (r!(i.a) as u32).wrapping_mul(i.imm as u32) as u64),
            Op::Shl32 => set!(i, (r!(i.a) as u32).wrapping_shl(r!(i.b) as u32) as u64),
            Op::ShrS32 => set!(i, (r!(i.a) as i32).wrapping_shr(r!(i.b) as u32) as u32 as u64),
            Op::ShrU32 => set!(i, (r!(i.a) as u32).wrapping_shr(r!(i.b) as u32) as u64),
            Op::Shl32I => set!(i, (r!(i.a) as u32).wrapping_shl(i.imm as u32) as u64),
            Op::ShrS32I => set!(i, (r!(i.a) as i32).wrapping_shr(i.imm as u32) as u32 as u64),
            Op::ShrUI => set!(i, r!(i.a).wrapping_shr(i.imm as u32)),
            Op::Rotl32 => set!(i, (r!(i.a) as u32).rotate_left(r!(i.b) as u32 & 31) as u64),
            Op::Rotr32 => set!(i, (r!(i.a) as u32).rotate_right(r!(i.b) as u32 & 31) as u64),
            Op::Rotl32I => set!(i, (r!(i.a) as u32).rotate_left(i.imm as u32 & 31) as u64),
            Op::DivS32 => {
                let (a, b) = (r!(i.a) as i32, r!(i.b) as i32);
                match a.checked_div(b) {
                    Some(v) => set!(i, v as u32 as u64),
                    None if b == 0 => trap!("divide by zero"),
                    None => trap!("divide result unrepresentable"),
                }
            }
            Op::DivU32 => match (r!(i.a) as u32).checked_div(r!(i.b) as u32) {
                Some(v) => set!(i, v as u64),
                None => trap!("divide by zero"),
            },
            Op::RemS32 => {
                let (a, b) = (r!(i.a) as i32, r!(i.b) as i32);
                if b == 0 {
                    trap!("remainder by zero")
                }
                set!(i, a.wrapping_rem(b) as u32 as u64)
            }
            Op::RemU32 => match (r!(i.a) as u32).checked_rem(r!(i.b) as u32) {
                Some(v) => set!(i, v as u64),
                None => trap!("remainder by zero"),
            },
            Op::Clz32 => set!(i, (r!(i.a) as u32).leading_zeros() as u64),
            Op::Ctz32 => set!(i, (r!(i.a) as u32).trailing_zeros() as u64),
            Op::Popcnt => set!(i, r!(i.a).count_ones() as u64),
            Op::Ext8S32 => set!(i, r!(i.a) as i8 as i32 as u32 as u64),
            Op::Ext16S32 => set!(i, r!(i.a) as i16 as i32 as u32 as u64),
            Op::Add64 => set!(i, r!(i.a).wrapping_add(r!(i.b))),
            Op::Sub64 => set!(i, r!(i.a).wrapping_sub(r!(i.b))),
            Op::Mul64 => set!(i, r!(i.a).wrapping_mul(r!(i.b))),
            Op::Add64I => set!(i, r!(i.a).wrapping_add(i.imm)),
            Op::Mul64I => set!(i, r!(i.a).wrapping_mul(i.imm)),
            Op::Shl64 => set!(i, r!(i.a).wrapping_shl(r!(i.b) as u32)),
            Op::ShrS64 => set!(i, (r!(i.a) as i64).wrapping_shr(r!(i.b) as u32) as u64),
            Op::ShrU64 => set!(i, r!(i.a).wrapping_shr(r!(i.b) as u32)),
            Op::Shl64I => set!(i, r!(i.a).wrapping_shl(i.imm as u32)),
            Op::ShrS64I => set!(i, (r!(i.a) as i64).wrapping_shr(i.imm as u32) as u64),
            Op::Rotl64 => set!(i, r!(i.a).rotate_left(r!(i.b) as u32 & 63)),
            Op::Rotr64 => set!(i, r!(i.a).rotate_right(r!(i.b) as u32 & 63)),
            Op::Rotl64I => set!(i, r!(i.a).rotate_left(i.imm as u32 & 63)),
            Op::DivS64 => {
                let (a, b) = (r!(i.a) as i64, r!(i.b) as i64);
                match a.checked_div(b) {
                    Some(v) => set!(i, v as u64),
                    None if b == 0 => trap!("divide by zero"),
                    None => trap!("divide result unrepresentable"),
                }
            }
            Op::DivU64 => match r!(i.a).checked_div(r!(i.b)) {
                Some(v) => set!(i, v),
                None => trap!("divide by zero"),
            },
            Op::RemS64 => {
                let (a, b) = (r!(i.a) as i64, r!(i.b) as i64);
                if b == 0 {
                    trap!("remainder by zero")
                }
                set!(i, a.wrapping_rem(b) as u64)
            }
            Op::RemU64 => match r!(i.a).checked_rem(r!(i.b)) {
                Some(v) => set!(i, v),
                None => trap!("remainder by zero"),
            },
            Op::Clz64 => set!(i, r!(i.a).leading_zeros() as u64),
            Op::Ctz64 => set!(i, r!(i.a).trailing_zeros() as u64),
            Op::Ext8S64 => set!(i, r!(i.a) as i8 as i64 as u64),
            Op::Ext16S64 => set!(i, r!(i.a) as i16 as i64 as u64),
            Op::Ext32S64 => set!(i, r!(i.a) as i32 as i64 as u64),
            Op::Wrap => set!(i, r!(i.a) as u32 as u64),

            // ---- Floating point ----
            Op::FEq32 => f32s!(i, ==),
            Op::FNe32 => f32s!(i, !=),
            Op::FLt32 => f32s!(i, <),
            Op::FLe32 => f32s!(i, <=),
            Op::FEq64 => f64s!(i, ==),
            Op::FNe64 => f64s!(i, !=),
            Op::FLt64 => f64s!(i, <),
            Op::FLe64 => f64s!(i, <=),
            // The operations on the sign do not change a NaN.
            Op::FAbs32 => set!(i, r!(i.a) & 0x7fff_ffff),
            Op::FNeg32 => set!(i, r!(i.a) ^ 0x8000_0000),
            Op::FCopysign32 => set!(i, r!(i.a) & 0x7fff_ffff | r!(i.b) & 0x8000_0000),
            Op::FCeil32 => f32s!(i, |a| quiet32(a, f32::ceil)),
            Op::FFloor32 => f32s!(i, |a| quiet32(a, f32::floor)),
            Op::FTrunc32 => f32s!(i, |a| quiet32(a, f32::trunc)),
            Op::FNearest32 => f32s!(i, |a| quiet32(a, f32::round_ties_even)),
            Op::FSqrt32 => f32s!(i, |a| a.sqrt()),
            Op::FAdd32 => f32s!(i, |a, b| a + b),
            Op::FSub32 => f32s!(i, |a, b| a - b),
            Op::FMul32 => f32s!(i, |a, b| a * b),
            Op::FDiv32 => f32s!(i, |a, b| a / b),
            Op::FMin32 => f32s!(i, |a, b| min32(a, b)),
            Op::FMax32 => f32s!(i, |a, b| max32(a, b)),
            Op::FAbs64 => set!(i, r!(i.a) & (u64::MAX >> 1)),
            Op::FNeg64 => set!(i, r!(i.a) ^ (1 << 63)),
            Op::FCopysign64 => set!(i, r!(i.a) & (u64::MAX >> 1) | r!(i.b) & (1 << 63)),
            Op::FCeil64 => f64s!(i, |a| quiet64(a, f64::ceil)),
            Op::FFloor64 => f64s!(i, |a| quiet64(a, f64::floor)),
            Op::FTrunc64 => f64s!(i, |a| quiet64(a, f64::trunc)),
            Op::FNearest64 => f64s!(i, |a| quiet64(a, f64::round_ties_even)),
            Op::FSqrt64 => f64s!(i, |a| a.sqrt()),
            Op::FAdd64 => f64s!(i, |a, b| a + b),
            Op::FSub64 => f64s!(i, |a, b| a - b),
            Op::FMul64 => f64s!(i, |a, b| a * b),
            Op::FDiv64 => f64s!(i, |a, b| a / b),
            Op::FMin64 => f64s!(i, |a, b| min64(a, b)),
            Op::FMax64 => f64s!(i, |a, b| max64(a, b)),

            // ---- Conversions ----
            Op::I32TruncF32S | Op::I32TruncF32U | Op::I64TruncF32S | Op::I64TruncF32U => match truncate(i.op, f32::from_bits(r!(i.a) as u32) as f64) {
                Some(v) => set!(i, v),
                None => trap!(FLOAT),
            },
            Op::I32TruncF64S | Op::I32TruncF64U | Op::I64TruncF64S | Op::I64TruncF64U => match truncate(i.op, f64::from_bits(r!(i.a))) {
                Some(v) => set!(i, v),
                None => trap!(FLOAT),
            },
            Op::I32SatF32S => set!(i, f32::from_bits(r!(i.a) as u32) as i32 as u32 as u64),
            Op::I32SatF32U => set!(i, f32::from_bits(r!(i.a) as u32) as u32 as u64),
            Op::I32SatF64S => set!(i, f64::from_bits(r!(i.a)) as i32 as u32 as u64),
            Op::I32SatF64U => set!(i, f64::from_bits(r!(i.a)) as u32 as u64),
            Op::I64SatF32S => set!(i, f32::from_bits(r!(i.a) as u32) as i64 as u64),
            Op::I64SatF32U => set!(i, f32::from_bits(r!(i.a) as u32) as u64),
            Op::I64SatF64S => set!(i, f64::from_bits(r!(i.a)) as i64 as u64),
            Op::I64SatF64U => set!(i, f64::from_bits(r!(i.a)) as u64),
            Op::F32ConvI32S => set!(i, (r!(i.a) as i32 as f32).to_bits() as u64),
            Op::F32ConvI32U => set!(i, (r!(i.a) as u32 as f32).to_bits() as u64),
            Op::F32ConvI64S => set!(i, (r!(i.a) as i64 as f32).to_bits() as u64),
            Op::F32ConvI64U => set!(i, (r!(i.a) as f32).to_bits() as u64),
            Op::F32Demote => set!(i, (f64::from_bits(r!(i.a)) as f32).to_bits() as u64),
            Op::F64ConvI32S => set!(i, (r!(i.a) as i32 as f64).to_bits()),
            Op::F64ConvI32U => set!(i, (r!(i.a) as u32 as f64).to_bits()),
            Op::F64ConvI64S => set!(i, (r!(i.a) as i64 as f64).to_bits()),
            Op::F64ConvI64U => set!(i, (r!(i.a) as f64).to_bits()),
            Op::F64Promote => set!(i, (f32::from_bits(r!(i.a) as u32) as f64).to_bits()),

            // ---- Vectors ----
            Op::Simd | Op::SimdS => {
                let (a, b, c) = (vector(regs, i.a), vector(regs, i.b), vector(regs, (i.imm >> 32) as u16));
                if i.op == Op::Simd {
                    set_vector(regs, i.d, simd::vector(i.imm as u16, (i.imm >> 16) as u8, a, b, c))
                } else {
                    set!(i, simd::scalar(i.imm as u16, (i.imm >> 16) as u8, a))
                }
            }
            Op::Shuffle => {
                let Some(lanes) = code.pool.get(i.imm as usize) else { trap!(INTERNAL) };
                let v = simd::shuffle(vector(regs, i.a), vector(regs, i.b), *lanes);
                set_vector(regs, i.d, v)
            }
        }
    }
}

/// The instructions that `LoadM` and `StoreM` can have.
const OTHER_MEMORY: [Op; 13] = [
    Op::Load32,
    Op::Load64,
    Op::Load8U,
    Op::Load16U,
    Op::Load8S32,
    Op::Load16S32,
    Op::Load8S64,
    Op::Load16S64,
    Op::Load32S64,
    Op::Store8,
    Op::Store16,
    Op::Store32,
    Op::Store64,
];

// ---- The calls ----

impl Vm {
    /// Make the stack of the interpreter, if there is none. The caller uses the values `held` after the call
    /// (`Vm::make_room`).
    pub(crate) fn wasm_stack(&mut self, held: &[Value]) -> JsResult<()> {
        if self.wasm.slots.is_empty() {
            self.make_room(SLOTS * 8, held);
            self.heap_room(SLOTS * 8, "Maximum call stack size exceeded")?;
            self.wasm.slots = vec![0; SLOTS];
            self.wasm.top = 0;
            self.heap.charge(SLOTS * 8);
        }
        Ok(())
    }

    /// The error of a trap: a `WebAssembly.RuntimeError`.
    #[cold]
    pub(crate) fn wasm_trap<T>(&mut self, message: &str) -> JsResult<T> {
        let error = crate::builtins::webassembly::make_error(self, crate::builtins::webassembly::RUNTIME, message);
        self.trap_of(error)
    }

    /// The error of a call that needs more stack than there is. It is a trap too.
    #[cold]
    pub(crate) fn wasm_overflow<T>(&mut self) -> JsResult<T> {
        match self.range_err::<T>("Maximum call stack size exceeded") {
            Err(error) => self.trap_of(error),
            ok => ok,
        }
    }

    fn trap_of<T>(&mut self, error: Value) -> JsResult<T> {
        if let Some(o) = error.as_obj() {
            self.heap.obj_mut(o).marks |= MARK_TRAP;
        }
        Err(error)
    }
}

/// Call the function `func` of an instance, which is in the current realm. The arguments are in the slots from
/// `base`, and the results come to the same place. The caller made the stack (`Vm::wasm_stack`), and the slots below
/// `Stack::top` belong to other calls.
pub fn call(vm: &mut Vm, o: ObjId, func: u32, base: usize) -> JsResult<()> {
    if vm.too_deep() || base >= LIVE {
        return vm.wasm_overflow();
    }
    let (floor, top) = (vm.wasm.frames.len(), vm.wasm.top);
    vm.wasm.frames.push(Frame { instance: o, func: func - instance(&vm.heap, o).module.imported_funcs, pc: ENTER, base: base as u32 });
    let r = drive(vm, floor);
    vm.wasm.frames.truncate(floor);
    vm.wasm.top = top;
    r
}

/// The slots that the frame uses now.
fn extent(heap: &Heap, f: &Frame) -> usize {
    let m = &instance(heap, f.instance).module;
    if f.pc != ENTER {
        if let Some(c) = m.code(f.func as usize) {
            return c.slots as usize;
        }
    }
    m.func_type(m.imported_funcs + f.func).param_slots() as usize
}

/// Run the newest frame until the calls above `floor` are at their end.
fn drive(vm: &mut Vm, floor: usize) -> JsResult<()> {
    let mut mark = vm.gc_mark();
    let mut fuel = FUEL;
    loop {
        let Some(mut cur) = vm.wasm.frames.pop() else { return Ok(()) };
        // The loop gets the stack, the state of the instance, and the bytes of memory 0.
        let Some(mut inst) = instance_slot_mut(&mut vm.heap, cur.instance).take() else { return vm.wasm_trap(INTERNAL) };
        let buffer = inst.memories.first().map(|m| memory(&vm.heap, *m).buffer);
        let mut bytes = buffer.map_or(Vec::new(), |b| std::mem::take(&mut arraybuffer::buf_mut(&mut vm.heap, b).data));
        let (mut slots, mut frames) = (std::mem::take(&mut vm.wasm.slots), std::mem::take(&mut vm.wasm.frames));
        let o = cur.instance;
        let mut cx = Cx { heap: &mut vm.heap, inst: &mut inst, mem: &mut bytes, stack: &mut slots, frames: &mut frames, floor, fuel };
        let step = run(&mut cx, &mut cur);
        fuel = cx.fuel;
        vm.wasm.slots = slots;
        vm.wasm.frames = frames;
        if let Some(b) = buffer {
            arraybuffer::buf_mut(&mut vm.heap, b).data = bytes;
        }
        *instance_slot_mut(&mut vm.heap, o) = Some(inst);

        vm.wasm.frames.push(cur);
        if matches!(step, Step::Switch) && fuel >= 0 {
            continue;
        }
        vm.wasm.top = cur.base as usize + extent(&vm.heap, &cur);
        // The steps count for the limit of the engine, also before a call of a script.
        let used = FUEL - fuel;
        let grows = matches!(step, Step::Slow(Ins { op: Op::MemGrow, .. }) | Step::Compile);
        fuel = FUEL;
        let r = match vm.tick(used.max(0) as u64) {
            Ok(()) => engine_step(vm, step, cur, floor),
            Err(v) => return Err(v),
        };
        if grows {
            // The step can have made a full collection (`Vm::make_room`): an older mark is not correct then.
            mark = vm.gc_mark();
        }
        match r {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(v) => unwind(vm, floor, v)?,
        }
        vm.safepoint(mark, &[]);
    }
}

/// Do the work of a step that needs the engine. The result is true at the end of the call. The frame `cur` is the
/// newest one.
fn engine_step(vm: &mut Vm, step: Step, cur: Frame, floor: usize) -> JsResult<bool> {
    let base = cur.base as usize;
    match step {
        Step::Done => return Ok(true),
        Step::Switch | Step::Tick => {}
        Step::Compile => compile(vm, cur)?,
        Step::Overflow => vm.wasm_overflow()?,
        Step::Trap(message) => vm.wasm_trap(message)?,
        Step::Call { instance: o, func, at, tail } => {
            let at = base + at as usize;
            if tail {
                // The function is at its end: its handlers do not see an exception of the callee.
                vm.wasm.frames.pop();
            }
            let results = instance(&vm.heap, o).module.func_type(func).result_slots() as usize;
            call_outside(vm, o, func, at)?;
            if tail {
                vm.wasm.slots.copy_within(at..at + results, base);
                vm.wasm.top = vm.wasm.top.max(base + results);
                return Ok(vm.wasm.frames.len() <= floor);
            }
        }
        Step::Slow(i) => {
            let reg = |r: u16| base + r as usize;
            match i.op {
                Op::MemGrow => {
                    let o = instance(&vm.heap, cur.instance).memories[i.imm as usize];
                    let n = vm.wasm.slots[reg(i.a)] as u32;
                    let old = grow_memory(vm, o, n).unwrap_or(u32::MAX);
                    vm.wasm.slots[reg(i.d)] = old as u64;
                }
                Op::TableGrow => {
                    let o = instance(&vm.heap, cur.instance).tables[i.imm as usize];
                    let (v, n) = (vm.wasm.slots[reg(i.a)], vm.wasm.slots[reg(i.b)] as u32);
                    let old = grow_table(vm, o, n, v).unwrap_or(u32::MAX);
                    vm.wasm.slots[reg(i.d)] = old as u64;
                }
                Op::Throw => {
                    let tag_object = instance(&vm.heap, cur.instance).tags[i.imm as usize];
                    let t = tag(&vm.heap, tag_object);
                    let types = t.params.clone();
                    if t.js {
                        let v = vm.wasm.slots[reg(i.a)];
                        return Err(reference_value(v));
                    }
                    let values = vm.wasm.slots[reg(i.a)..][..slots(&types) as usize].into();
                    return Err(crate::builtins::webassembly::new_exception(vm, tag_object, types, values));
                }
                Op::ThrowRef => {
                    let v = vm.wasm.slots[reg(i.a)];
                    if v == NULL {
                        return vm.wasm_trap("rethrowing null value");
                    }
                    return Err(Value::from_bits(v));
                }
                _ => return vm.wasm_trap(INTERNAL),
            }
        }
    }
    Ok(false)
}

/// Make the code of the function that the frame starts.
fn compile(vm: &mut Vm, f: Frame) -> JsResult<()> {
    let m = instance(&vm.heap, f.instance).module.clone();
    let Some(body) = m.bodies.get(f.func as usize).map(|b| b.body.len()) else { return vm.wasm_trap(INTERNAL) };
    vm.tick(body as u64)?;
    // The code can need 16 bytes for each byte of the body. The heap must have room for it before the compiler
    // allocates it.
    let most = body.saturating_mul(CODE_PER_BYTE);
    vm.make_room(most, &[]);
    if vm.heap.no_room(most) {
        return vm.out_of_memory();
    }
    match m.compile(f.func as usize) {
        Ok(bytes) => {
            vm.heap.charge(bytes);
            vm.tick(0)
        }
        // The validator accepted the function.
        Err(_) => vm.wasm_trap(INTERNAL),
    }
}

/// Call a function that the loop does not run. The arguments are in the slots from `at`, and the results go there.
pub fn call_outside(vm: &mut Vm, o: ObjId, func: u32, at: usize) -> JsResult<()> {
    if let Some(FuncImport::Host(f)) = instance(&vm.heap, o).imports.get(func as usize) {
        let f = *f;
        return crate::builtins::webassembly::call_host(vm, f, o, func, at);
    }
    let realm = vm.heap.obj(o).realm;
    let from = vm.enter_realm(realm);
    vm.native_depth += 1;
    let r = call(vm, o, func, at);
    vm.native_depth -= 1;
    vm.leave_realm(from);
    r
}

/// An exception: continue at the innermost handler that takes it, or give it to the caller of the engine.
fn unwind(vm: &mut Vm, floor: usize, v: Value) -> JsResult<()> {
    if v.as_obj().is_some_and(|o| vm.heap.obj(o).marks & MARK_TRAP != 0) {
        return Err(v);
    }
    while vm.fatal.is_none() && vm.wasm.frames.len() > floor {
        let Some(f) = vm.wasm.frames.pop() else { break };
        if f.pc == ENTER {
            continue;
        }
        let inst = instance(&vm.heap, f.instance);
        let module = inst.module.clone();
        let Some(code) = module.code(f.func as usize) else { continue };
        let thrown = match wasm_object(&vm.heap, v) {
            Some(WasmObject::Exception(e)) => Some(e),
            _ => None,
        };
        // The exception came from the instruction before `pc`.
        let at = f.pc.wrapping_sub(1);
        let found = code.handlers.iter().find(|h| {
            h.start <= at
                && at < h.end
                && h.tag.is_none_or(|t| match (inst.tags.get(t as usize), thrown) {
                    (Some(t), Some(e)) => *t == e.tag,
                    (Some(t), None) => tag(&vm.heap, *t).js,
                    (None, _) => false,
                })
        });
        let steps = code.handlers.len() as u64;
        let Some(h) = found else {
            vm.tick(steps)?;
            continue;
        };
        let mut to = f.base as usize + h.dst as usize;
        let mut put = |bits: u64| {
            if let Some(s) = vm.wasm.slots.get_mut(to) {
                *s = bits;
            }
            to += 1;
        };
        if h.tag.is_some() {
            match thrown {
                Some(e) => e.values.iter().for_each(|b| put(*b)),
                None => put(value_reference(v)),
            }
        }
        if h.with_ref {
            put(v.bits());
        }
        vm.wasm.frames.push(Frame { pc: h.target, ..f });
        vm.wasm.top = f.base as usize + code.slots as usize;
        return vm.tick(steps);
    }
    Err(v)
}

/// The bits of a JavaScript value as an `externref`: the value `null` is the null reference.
pub fn value_reference(v: Value) -> u64 {
    if v.is_null() {
        NULL
    } else {
        v.bits()
    }
}

/// The JavaScript value of an `externref`.
pub fn reference_value(bits: u64) -> Value {
    if bits == NULL {
        Value::NULL
    } else {
        Value::from_bits(bits)
    }
}

/// Add pages to a memory. Return the old number of pages, or `None` if this is not possible.
/// The block of bytes moves to a new ArrayBuffer, and the old one is detached.
pub fn grow_memory(vm: &mut Vm, o: ObjId, pages: u32) -> Option<u32> {
    let (buffer, max) = (memory(&vm.heap, o).buffer, memory(&vm.heap, o).max);
    let old_pages = (arraybuffer::buf(&vm.heap, buffer).data.len() / PAGE) as u32;
    let new_pages = old_pages.checked_add(pages).filter(|n| *n <= max.unwrap_or(MAX_PAGES).min(MAX_PAGES))?;
    let data = grow_bytes(vm, buffer, new_pages as usize * PAGE)?;
    let new = arraybuffer::move_wasm_buffer(vm, buffer, data);
    memory_mut(&mut vm.heap, o).buffer = new;
    Some(old_pages)
}

/// Take the bytes of a buffer and make them longer. The caller gives them to a buffer. `None` if there is no room: then
/// the buffer still has its bytes.
pub fn grow_bytes(vm: &mut Vm, buffer: ObjId, len: usize) -> Option<Vec<u8>> {
    let data = &arraybuffer::buf(&vm.heap, buffer).data;
    let (old, cap) = (data.len(), data.capacity());
    if len as f64 > arraybuffer::MAX_BYTES {
        return None;
    }
    let more = len.saturating_sub(cap);
    if more != 0 {
        vm.make_room(more, &[]);
        if vm.heap.no_room(more) {
            return None;
        }
    }
    let mut data = std::mem::take(&mut arraybuffer::buf_mut(&mut vm.heap, buffer).data);
    if more != 0 {
        // A program that grows its memory page by page must not copy all bytes each time.
        let spare = (len / 8).min(vm.heap.room().saturating_sub(more) / 2);
        if data.try_reserve_exact(len + spare - old).is_err() && data.try_reserve_exact(len - old).is_err() {
            arraybuffer::buf_mut(&mut vm.heap, buffer).data = data;
            return None;
        }
        vm.heap.charge(data.capacity().saturating_sub(cap));
        vm.steps += old as u64 / 64;
    }
    data.resize(len, 0);
    vm.steps += (len - old) as u64 / 64;
    Some(data)
}

/// Add elements to a table. Return the old length, or `None` if this is not possible.
pub fn grow_table(vm: &mut Vm, o: ObjId, n: u32, v: u64) -> Option<u32> {
    let t = table(&vm.heap, o);
    let (old, cap) = (t.elems.len(), t.elems.capacity());
    let len = (old as u32).checked_add(n).filter(|l| *l <= t.max.unwrap_or(MAX_TABLE_SIZE).min(MAX_TABLE_SIZE))? as usize;
    let room = vm.heap.room();
    if len > cap && len - cap > room / 8 {
        return None;
    }
    let elems = &mut table_mut(&mut vm.heap, o).elems;
    let more = crate::heap::grow_vec_to(elems, len, room);
    elems.resize(len, v);
    vm.heap.charge(more);
    vm.steps += n as u64 / 4;
    Some(old as u32)
}
