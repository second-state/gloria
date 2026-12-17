//! Random functions that are valid and that do not trap, and their results from a model that does not use the
//! compiler. The compiler keeps operands in locals and in constants until an instruction reads them, it joins a
//! comparison and a branch, and it moves the values of a branch. The model checks each of these.

/// The types of the operands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum T {
    I32,
    I64,
    F64,
    V,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Val {
    I32(u32),
    I64(u64),
    F64(f64),
    V(u128),
}

impl Val {
    fn i32(self) -> u32 {
        match self {
            Val::I32(x) => x,
            v => panic!("not an i32: {v:?}"),
        }
    }
    fn i64(self) -> u64 {
        match self {
            Val::I64(x) => x,
            v => panic!("not an i64: {v:?}"),
        }
    }
    fn f64(self) -> f64 {
        match self {
            Val::F64(x) => x,
            v => panic!("not an f64: {v:?}"),
        }
    }
    fn v(self) -> u128 {
        match self {
            Val::V(x) => x,
            v => panic!("not a v128: {v:?}"),
        }
    }
}

/// The locals of the function: 0 and 1 are the parameters, 8 to 10 are the counters of the loops.
pub const LOCALS: [T; 11] = [T::I32, T::I64, T::I32, T::I32, T::I64, T::I64, T::V, T::F64, T::I32, T::I32, T::I32];
const COUNTERS: u32 = 8;

pub enum E {
    Const(Val),
    Get(u32),
    Tee(u32, Box<E>),
    GlobalGet(u32),
    /// The opcode and the operands.
    Bin(T, u8, Box<E>, Box<E>),
    /// The type of the result, the operation, and the operand.
    Un(T, u8, Box<E>),
    /// A comparison: its result is an i32.
    Cmp(T, u8, Box<E>, Box<E>),
    Select(T, bool, Box<E>, Box<E>, Box<E>),
    Block(T, Vec<S>, Box<E>),
    If(T, Box<E>, Box<E>, Box<E>),
    /// `block (result t) value cond br_if 0 drop rest end`
    BrIf(T, Box<E>, Box<E>, Box<E>),
    /// `block (result t) stmts value br 0 end`
    Br(T, Vec<S>, Box<E>),
    /// The targets (0: the inner block, 1: the outer one), the default, and the number for the inner block.
    BrTable(T, Box<E>, Box<E>, Vec<u8>, u8, i64),
    /// `n` values of the type in one block, the condition of a `br_if` in it, and the sum after the block.
    Multi(T, Vec<E>, Box<E>),
    /// `value loop (param i32) (result i32) stmts (i32.const k) i32.add counter br_if 0 end`
    LoopParam(Box<E>, Vec<S>, u32, i32, u32),
    Call1(Box<E>, Box<E>),
    Call6(Vec<E>),
    CallIndirect(Box<E>, Box<E>, Box<E>),
    /// The opcode of the load, the offset, and the address. `Some` for the address with two parts.
    Load(u8, u32, Box<E>, Option<Box<E>>),
    /// `block (result t) try_table (result t) (catch $t 0) stmts cond if v1 throw end v2 end end`. `true`: a call of
    /// another function throws.
    Try(T, Vec<S>, Box<E>, Box<E>, Box<E>, bool),
    Splat(Box<E>),
    VAdd(Box<E>, Box<E>),
    Lane(u8, Box<E>),
}

pub enum S {
    Set(u32, E),
    Drop(E),
    GlobalSet(u32, E),
    /// The opcode of the store, the offset, the address, and the value.
    Store(u8, u32, E, E),
    /// The counter, the number of rounds, and the body.
    Loop(u32, u32, Vec<S>),
    ReturnIf(E, E),
    /// `cond if a b return_call $f1 end`
    TailIf(E, E, E),
    If(E, Vec<S>, Vec<S>),
    /// `block stmts cond br_if 0 stmts end`
    Exit(Vec<S>, E, Vec<S>),
}

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
    fn chance(&mut self, n: u64) -> bool {
        self.next(n) == 0
    }
}

pub struct Gen {
    pub rng: Rng,
    loops: u32,
}

impl Gen {
    pub fn new(seed: u64) -> Gen {
        Gen { rng: Rng(seed | 1), loops: 0 }
    }

    pub fn number(&mut self, t: T) -> Val {
        const SMALL: [i64; 10] = [0, 1, 2, -1, 7, 31, 32, 63, 255, -2147483648];
        let x = if self.rng.chance(2) { SMALL[self.rng.next(10) as usize] } else { self.rng.next(u64::MAX) as i64 };
        match t {
            T::I32 => Val::I32(x as u32),
            T::I64 => Val::I64(x as u64),
            T::F64 => Val::F64((x >> 20) as f64 / 8.0),
            T::V => Val::V((x as u128) << 64 | (x as u64 as u128)),
        }
    }

    fn locals_of(&self, t: T, write: bool) -> Vec<u32> {
        let n = if write { COUNTERS } else { LOCALS.len() as u32 };
        (0..n).filter(|i| LOCALS[*i as usize] == t).collect()
    }

    fn leaf(&mut self, t: T) -> E {
        let locals = self.locals_of(t, false);
        match self.rng.next(4) {
            0 | 1 => E::Get(locals[self.rng.next(locals.len() as u64) as usize]),
            2 if t == T::I32 => E::GlobalGet(0),
            2 if t == T::I64 => E::GlobalGet(1),
            _ => E::Const(self.number(t)),
        }
    }

    fn any_type(&mut self) -> T {
        [T::I32, T::I64, T::I32, T::I64, T::F64, T::V][self.rng.next(6) as usize]
    }

    pub fn expr(&mut self, t: T, d: u32) -> E {
        if d == 0 || self.rng.chance(4) {
            return self.leaf(t);
        }
        let d = d - 1;
        let b = |g: &mut Gen, t| Box::new(g.expr(t, d));
        let int = t == T::I32 || t == T::I64;
        match self.rng.next(23) {
            0 => {
                let locals = self.locals_of(t, true);
                E::Tee(locals[self.rng.next(locals.len() as u64) as usize], b(self, t))
            }
            1 | 2 | 3 if int => {
                // add sub mul div_s div_u rem_s rem_u and or xor shl shr_s shr_u rotl rotr
                let op = self.rng.next(15) as u8;
                E::Bin(t, op, b(self, t), b(self, t))
            }
            1 | 2 if t == T::F64 => E::Bin(t, self.rng.next(3) as u8, b(self, t), b(self, t)),
            4 if t == T::I32 => {
                let ct = [T::I32, T::I64, T::F64][self.rng.next(3) as usize];
                let op = if ct == T::F64 { self.rng.next(2) as u8 } else { self.rng.next(10) as u8 };
                E::Cmp(ct, op, b(self, ct), b(self, ct))
            }
            5 if int => {
                // clz ctz popcnt, and the conversions
                let op = self.rng.next(6) as u8;
                let from = match (t, op) {
                    (T::I32, 3) => T::I64,
                    (T::I32, 4) => T::F64,
                    (T::I64, 3 | 4) => T::I32,
                    (T::I64, 5) => T::F64,
                    _ => t,
                };
                E::Un(t, op, b(self, from))
            }
            5 if t == T::F64 => E::Un(t, 0, b(self, T::I32)),
            6 => E::Select(t, self.rng.chance(2), b(self, t), b(self, t), b(self, T::I32)),
            7 => {
                let n = self.rng.next(3) as u32;
                E::Block(t, self.stmts(n, d), b(self, t))
            }
            8 | 9 => E::If(t, b(self, T::I32), b(self, t), b(self, t)),
            10 => E::BrIf(t, b(self, t), b(self, T::I32), b(self, t)),
            11 => {
                let n = self.rng.next(3) as u32;
                E::Br(t, self.stmts(n, d), b(self, t))
            }
            12 if int => {
                let n = self.rng.next(4) as usize;
                let targets = (0..n).map(|_| self.rng.next(2) as u8).collect();
                E::BrTable(t, b(self, t), b(self, T::I32), targets, self.rng.next(2) as u8, self.rng.next(100) as i64)
            }
            13 if int => {
                let n = 2 + self.rng.next(5) as usize;
                E::Multi(t, (0..n).map(|_| self.expr(t, d)).collect(), b(self, T::I32))
            }
            14 if t == T::I32 && self.loops < 3 => {
                let counter = COUNTERS + self.loops;
                self.loops += 1;
                let n = self.rng.next(3) as u32;
                let body = self.stmts(n, d);
                let k = self.number(T::I32).i32() as i32;
                self.loops -= 1;
                E::LoopParam(b(self, T::I32), body, counter, k, 1 + self.rng.next(4) as u32)
            }
            15 if t == T::I64 => match self.rng.next(2) {
                0 => E::Call1(b(self, T::I32), b(self, T::I64)),
                _ => E::CallIndirect(b(self, T::I32), b(self, T::I64), b(self, T::I32)),
            },
            15 if t == T::I32 => E::Call6((0..6).map(|_| self.expr(T::I32, d)).collect()),
            16 | 17 if int => {
                let op = match t {
                    T::I32 => [0x28, 0x2c, 0x2f][self.rng.next(3) as usize],
                    T::I64 => [0x29, 0x34][self.rng.next(2) as usize],
                    _ => 0,
                };
                let two = t == T::I32 && op == 0x28 && self.rng.chance(2);
                E::Load(op, self.rng.next(16) as u32, b(self, T::I32), two.then(|| b(self, T::I32)))
            }
            21 if int => {
                let n = self.rng.next(3) as u32;
                let body = self.stmts(n, d);
                E::Try(t, body, b(self, T::I32), b(self, t), b(self, t), self.rng.chance(2))
            }
            18 if t == T::V => E::Splat(b(self, T::I32)),
            19 if t == T::V => E::VAdd(b(self, T::V), b(self, T::V)),
            20 if t == T::I32 => E::Lane(self.rng.next(4) as u8, b(self, T::V)),
            _ => self.leaf(t),
        }
    }

    pub fn stmts(&mut self, n: u32, d: u32) -> Vec<S> {
        (0..n).map(|_| self.stmt(d)).collect()
    }

    fn stmt(&mut self, d: u32) -> S {
        let t = self.any_type();
        match self.rng.next(10) {
            0..=2 => {
                let locals = self.locals_of(t, true);
                S::Set(locals[self.rng.next(locals.len() as u64) as usize], self.expr(t, d))
            }
            3 => S::Drop(self.expr(t, d)),
            4 => {
                let g = self.rng.next(2) as u32;
                S::GlobalSet(g, self.expr(if g == 0 { T::I32 } else { T::I64 }, d))
            }
            5 => {
                let (t, op) = match self.rng.next(5) {
                    0 => (T::I32, 0x36),
                    1 => (T::I32, 0x3a),
                    2 => (T::I64, 0x37),
                    3 => (T::I64, 0x3d),
                    _ => (T::V, 0x0b),
                };
                S::Store(op, self.rng.next(16) as u32, self.expr(T::I32, d), self.expr(t, d))
            }
            6 if self.loops < 3 && d > 0 => {
                let counter = COUNTERS + self.loops;
                self.loops += 1;
                let n = 1 + self.rng.next(3) as u32;
                let body = self.stmts(n, d - 1);
                self.loops -= 1;
                S::Loop(counter, 1 + self.rng.next(3) as u32, body)
            }
            7 if self.rng.chance(4) => S::ReturnIf(self.expr(T::I32, d), self.expr(T::I64, d)),
            7 if self.rng.chance(3) => S::TailIf(self.expr(T::I32, d), self.expr(T::I32, d), self.expr(T::I64, d)),
            8 if d > 0 => {
                let (a, b) = (self.rng.next(3) as u32, self.rng.next(3) as u32);
                S::If(self.expr(T::I32, d - 1), self.stmts(a, d - 1), self.stmts(b, d - 1))
            }
            9 if d > 0 => {
                let (a, b) = (self.rng.next(3) as u32, self.rng.next(3) as u32);
                S::Exit(self.stmts(a, d - 1), self.expr(T::I32, d - 1), self.stmts(b, d - 1))
            }
            _ => S::Drop(self.expr(t, d)),
        }
    }
}

// ---- The bytes ----

fn uleb(mut n: u64, out: &mut Vec<u8>) {
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 128);
    }
}

fn sleb(mut n: i64, out: &mut Vec<u8>) {
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        if (n == 0 && b & 64 == 0) || (n == -1 && b & 64 != 0) {
            out.push(b);
            return;
        }
        out.push(b | 128);
    }
}

fn code(t: T) -> u8 {
    match t {
        T::I32 => 0x7f,
        T::I64 => 0x7e,
        T::F64 => 0x7c,
        T::V => 0x7b,
    }
}

/// The index of the type `[] -> [t; n]` for `n` from 2 to 6.
fn multi_type(t: T, n: usize) -> u8 {
    (if t == T::I32 { 3 } else { 8 }) + n as u8 - 2
}
const LOOP_TYPE: u8 = 13;

const MASK: i64 = 0x7f8;

fn address(a: &E, b: &Option<Box<E>>, out: &mut Vec<u8>) {
    a.emit(out);
    out.push(0x41);
    sleb(if b.is_some() { 0x3f8 } else { MASK }, out);
    out.push(0x71);
    if let Some(b) = b {
        b.emit(out);
        out.extend([0x41]);
        sleb(0x3f8, out);
        out.extend([0x71, 0x6a]);
    }
}

impl E {
    pub fn emit(&self, out: &mut Vec<u8>) {
        match self {
            E::Const(v) => match v {
                Val::I32(x) => {
                    out.push(0x41);
                    sleb(*x as i32 as i64, out);
                }
                Val::I64(x) => {
                    out.push(0x42);
                    sleb(*x as i64, out);
                }
                Val::F64(x) => {
                    out.push(0x44);
                    out.extend(x.to_le_bytes());
                }
                Val::V(x) => {
                    out.extend([0xfd, 0x0c]);
                    out.extend(x.to_le_bytes());
                }
            },
            E::Get(i) => out.extend([0x20, *i as u8]),
            E::Tee(i, e) => {
                e.emit(out);
                out.extend([0x22, *i as u8]);
            }
            E::GlobalGet(g) => out.extend([0x23, *g as u8]),
            E::Bin(t, op, a, b) => {
                a.emit(out);
                b.emit(out);
                // A divisor is `(y | 2) >> 1`: never 0 or -1, thus no division traps.
                if matches!((t, op), (T::I32 | T::I64, 3..=6)) {
                    match t {
                        T::I32 => out.extend([0x41, 2, 0x72, 0x41, 1, 0x76]),
                        _ => out.extend([0x42, 2, 0x84, 0x42, 1, 0x88]),
                    }
                }
                out.push(match t {
                    T::I32 => 0x6a + op,
                    T::I64 => 0x7c + op,
                    _ => 0xa0 + op,
                });
            }
            E::Un(t, op, a) => {
                a.emit(out);
                match (t, op) {
                    (T::I32, 4) => out.extend([0xfc, 2]),
                    (T::I64, 5) => out.extend([0xfc, 6]),
                    (T::I32, _) => out.push([0x67, 0x68, 0x69, 0xa7, 0, 0xc0][*op as usize]),
                    (T::I64, _) => out.push([0x79, 0x7a, 0x7b, 0xac, 0xad, 0][*op as usize]),
                    _ => out.push(0xb7),
                }
            }
            E::Cmp(t, op, a, b) => {
                a.emit(out);
                b.emit(out);
                out.push(match t {
                    T::I32 => 0x46 + op,
                    T::I64 => 0x51 + op,
                    _ => [0x63, 0x61][*op as usize],
                });
            }
            E::Select(t, typed, a, b, c) => {
                a.emit(out);
                b.emit(out);
                c.emit(out);
                if *typed {
                    out.extend([0x1c, 1, code(*t)]);
                } else {
                    out.push(0x1b);
                }
            }
            E::Block(t, stmts, e) => {
                out.extend([0x02, code(*t)]);
                stmts.iter().for_each(|s| s.emit(out));
                e.emit(out);
                out.push(0x0b);
            }
            E::If(t, c, a, b) => {
                c.emit(out);
                out.extend([0x04, code(*t)]);
                a.emit(out);
                out.push(0x05);
                b.emit(out);
                out.push(0x0b);
            }
            E::BrIf(t, v, c, rest) => {
                out.extend([0x02, code(*t)]);
                v.emit(out);
                c.emit(out);
                out.extend([0x0d, 0, 0x1a]);
                rest.emit(out);
                out.push(0x0b);
            }
            E::Br(t, stmts, v) => {
                out.extend([0x02, code(*t)]);
                stmts.iter().for_each(|s| s.emit(out));
                v.emit(out);
                out.extend([0x0c, 0, 0x0b]);
            }
            E::BrTable(t, v, i, targets, default, k) => {
                out.extend([0x02, code(*t), 0x02, code(*t)]);
                v.emit(out);
                i.emit(out);
                out.push(0x0e);
                uleb(targets.len() as u64, out);
                out.extend(targets);
                out.push(*default);
                out.push(0x0b);
                E::Const(if *t == T::I32 { Val::I32(*k as u32) } else { Val::I64(*k as u64) }).emit(out);
                out.extend([if *t == T::I32 { 0x6a } else { 0x7c }, 0x0b]);
            }
            E::Multi(t, values, c) => {
                let add = if *t == T::I32 { 0x6a } else { 0x7c };
                out.extend([0x02, multi_type(*t, values.len())]);
                values.iter().for_each(|v| v.emit(out));
                c.emit(out);
                out.extend([0x0d, 0]);
                E::Const(if *t == T::I32 { Val::I32(1) } else { Val::I64(1) }).emit(out);
                out.extend([add, 0x0b]);
                out.extend(std::iter::repeat_n(add, values.len() - 1));
            }
            E::LoopParam(v, stmts, counter, k, n) => {
                v.emit(out);
                out.push(0x41);
                sleb(*n as i64, out);
                out.extend([0x21, *counter as u8, 0x03, LOOP_TYPE]);
                stmts.iter().for_each(|s| s.emit(out));
                out.push(0x41);
                sleb(*k as i64, out);
                out.extend([0x6a, 0x20, *counter as u8, 0x41, 1, 0x6b, 0x22, *counter as u8, 0x0d, 0, 0x0b]);
            }
            E::Call1(a, b) => {
                a.emit(out);
                b.emit(out);
                out.extend([0x10, 1]);
            }
            E::Call6(args) => {
                args.iter().for_each(|a| a.emit(out));
                out.extend([0x10, 2]);
            }
            E::CallIndirect(a, b, i) => {
                a.emit(out);
                b.emit(out);
                i.emit(out);
                out.extend([0x41, 1, 0x71, 0x11, 0, 0]);
            }
            E::Load(op, offset, a, b) => {
                address(a, b, out);
                out.extend([*op, 0]);
                uleb(*offset as u64, out);
            }
            E::Try(t, stmts, c, v1, v2, call) => {
                let tag = if *t == T::I32 { 0 } else { 1 };
                out.extend([0x02, code(*t), 0x1f, code(*t), 1, 0, tag, 0]);
                stmts.iter().for_each(|s| s.emit(out));
                c.emit(out);
                out.extend([0x04, 0x40]);
                v1.emit(out);
                if *call {
                    out.extend([0x10, 5 + tag]);
                } else {
                    out.extend([0x08, tag]);
                }
                out.push(0x0b);
                v2.emit(out);
                out.extend([0x0b, 0x0b]);
            }
            E::Splat(a) => {
                a.emit(out);
                out.extend([0xfd, 17]);
            }
            E::VAdd(a, b) => {
                a.emit(out);
                b.emit(out);
                out.extend([0xfd, 0xae, 1]);
            }
            E::Lane(l, a) => {
                a.emit(out);
                out.extend([0xfd, 27, *l]);
            }
        }
    }
}

impl S {
    fn emit(&self, out: &mut Vec<u8>) {
        match self {
            S::Set(i, e) => {
                e.emit(out);
                out.extend([0x21, *i as u8]);
            }
            S::Drop(e) => {
                e.emit(out);
                out.push(0x1a);
            }
            S::GlobalSet(g, e) => {
                e.emit(out);
                out.extend([0x24, *g as u8]);
            }
            S::Store(op, offset, a, v) => {
                address(a, &None, out);
                v.emit(out);
                if *op == 0x0b {
                    out.extend([0xfd, 0x0b, 0]);
                } else {
                    out.extend([*op, 0]);
                }
                uleb(*offset as u64, out);
            }
            S::Loop(counter, n, body) => {
                out.push(0x41);
                sleb(*n as i64, out);
                out.extend([0x21, *counter as u8, 0x03, 0x40]);
                body.iter().for_each(|s| s.emit(out));
                out.extend([0x20, *counter as u8, 0x41, 1, 0x6b, 0x22, *counter as u8, 0x0d, 0, 0x0b]);
            }
            S::ReturnIf(c, v) => {
                c.emit(out);
                out.extend([0x04, 0x40]);
                v.emit(out);
                out.extend([0x0f, 0x0b]);
            }
            S::TailIf(c, a, b) => {
                c.emit(out);
                out.extend([0x04, 0x40]);
                a.emit(out);
                b.emit(out);
                out.extend([0x12, 1, 0x0b]);
            }
            S::If(c, a, b) => {
                c.emit(out);
                out.extend([0x04, 0x40]);
                a.iter().for_each(|s| s.emit(out));
                out.push(0x05);
                b.iter().for_each(|s| s.emit(out));
                out.push(0x0b);
            }
            S::Exit(a, c, b) => {
                out.extend([0x02, 0x40]);
                a.iter().for_each(|s| s.emit(out));
                c.emit(out);
                out.extend([0x0d, 0]);
                b.iter().for_each(|s| s.emit(out));
                out.push(0x0b);
            }
        }
    }
}

// ---- The model ----

pub struct State {
    pub locals: Vec<Val>,
    pub globals: [Val; 2],
    pub memory: Vec<u8>,
}

/// `Err` is the value of a `return`.
type R = Result<Val, u64>;

fn f1(a: u32, b: u64) -> u64 {
    (a as i32 as i64 as u64).wrapping_mul(3).wrapping_add(b ^ 5)
}

fn lanes(v: u128) -> [u32; 4] {
    std::array::from_fn(|i| (v >> (32 * i)) as u32)
}

impl State {
    pub fn new(p0: u32, p1: u64) -> State {
        let locals = LOCALS
            .iter()
            .enumerate()
            .map(|(i, t)| match (i, t) {
                (0, _) => Val::I32(p0),
                (1, _) => Val::I64(p1),
                (_, T::I32) => Val::I32(0),
                (_, T::I64) => Val::I64(0),
                (_, T::F64) => Val::F64(0.0),
                (_, T::V) => Val::V(0),
            })
            .collect();
        State { locals, globals: [Val::I32(0), Val::I64(0)], memory: vec![0; 1 << 16] }
    }

    fn at(offset: u32, av: u32, bv: Option<u32>) -> usize {
        let base = match bv {
            Some(bv) => (av & 0x3f8).wrapping_add(bv & 0x3f8),
            None => av & MASK as u32,
        };
        base as usize + offset as usize
    }

    fn read<const N: usize>(&self, at: usize) -> [u8; N] {
        self.memory[at..at + N].try_into().unwrap()
    }

    pub fn eval(&mut self, e: &E) -> R {
        Ok(match e {
            E::Const(v) => *v,
            E::Get(i) => self.locals[*i as usize],
            E::Tee(i, e) => {
                let v = self.eval(e)?;
                self.locals[*i as usize] = v;
                v
            }
            E::GlobalGet(g) => self.globals[*g as usize],
            E::Bin(t, op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                match t {
                    T::I32 => {
                        let (x, mut y) = (a.i32(), b.i32());
                        if (3..=6).contains(op) {
                            y = (y | 2) >> 1;
                        }
                        Val::I32(match op {
                            0 => x.wrapping_add(y),
                            1 => x.wrapping_sub(y),
                            2 => x.wrapping_mul(y),
                            3 => (x as i32).wrapping_div(y as i32) as u32,
                            4 => x / y,
                            5 => (x as i32).wrapping_rem(y as i32) as u32,
                            6 => x % y,
                            7 => x & y,
                            8 => x | y,
                            9 => x ^ y,
                            10 => x.wrapping_shl(y),
                            11 => (x as i32).wrapping_shr(y) as u32,
                            12 => x.wrapping_shr(y),
                            13 => x.rotate_left(y & 31),
                            _ => x.rotate_right(y & 31),
                        })
                    }
                    T::I64 => {
                        let (x, mut y) = (a.i64(), b.i64());
                        if (3..=6).contains(op) {
                            y = (y | 2) >> 1;
                        }
                        Val::I64(match op {
                            0 => x.wrapping_add(y),
                            1 => x.wrapping_sub(y),
                            2 => x.wrapping_mul(y),
                            3 => (x as i64).wrapping_div(y as i64) as u64,
                            4 => x / y,
                            5 => (x as i64).wrapping_rem(y as i64) as u64,
                            6 => x % y,
                            7 => x & y,
                            8 => x | y,
                            9 => x ^ y,
                            10 => x.wrapping_shl(y as u32),
                            11 => (x as i64).wrapping_shr(y as u32) as u64,
                            12 => x.wrapping_shr(y as u32),
                            13 => x.rotate_left(y as u32 & 63),
                            _ => x.rotate_right(y as u32 & 63),
                        })
                    }
                    _ => {
                        let (x, y) = (a.f64(), b.f64());
                        Val::F64(match op {
                            0 => x + y,
                            1 => x - y,
                            _ => x * y,
                        })
                    }
                }
            }
            E::Un(t, op, a) => {
                let v = self.eval(a)?;
                match (*t, v) {
                    (T::I32, Val::I32(x)) => Val::I32(match op {
                        0 => x.leading_zeros(),
                        1 => x.trailing_zeros(),
                        2 => x.count_ones(),
                        _ => x as i8 as i32 as u32,
                    }),
                    (T::I32, Val::I64(x)) => Val::I32(x as u32),
                    (T::I32, Val::F64(x)) => Val::I32(x as i32 as u32),
                    (T::I64, Val::I64(x)) => Val::I64(match op {
                        0 => x.leading_zeros() as u64,
                        1 => x.trailing_zeros() as u64,
                        _ => x.count_ones() as u64,
                    }),
                    (T::I64, Val::I32(x)) if *op == 3 => Val::I64(x as i32 as i64 as u64),
                    (T::I64, Val::I32(x)) => Val::I64(x as u64),
                    (T::I64, Val::F64(x)) => Val::I64(x as i64 as u64),
                    (T::F64, Val::I32(x)) => Val::F64(x as i32 as f64),
                    other => panic!("an operation of the model: {other:?}"),
                }
            }
            E::Cmp(t, op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                let r = match t {
                    T::I32 | T::I64 => {
                        let (x, y) = match t {
                            T::I32 => (a.i32() as u64, b.i32() as u64),
                            _ => (a.i64(), b.i64()),
                        };
                        let (sx, sy) = match t {
                            T::I32 => (x as u32 as i32 as i64, y as u32 as i32 as i64),
                            _ => (x as i64, y as i64),
                        };
                        match op {
                            0 => x == y,
                            1 => x != y,
                            2 => sx < sy,
                            3 => x < y,
                            4 => sx > sy,
                            5 => x > y,
                            6 => sx <= sy,
                            7 => x <= y,
                            8 => sx >= sy,
                            9 => x >= y,
                            _ => panic!("no such comparison"),
                        }
                    }
                    _ => match op {
                        0 => a.f64() < b.f64(),
                        _ => a.f64() == b.f64(),
                    },
                };
                Val::I32(r as u32)
            }
            E::Select(_, _, a, b, c) => {
                let (a, b, c) = (self.eval(a)?, self.eval(b)?, self.eval(c)?);
                if c.i32() != 0 {
                    a
                } else {
                    b
                }
            }
            E::Block(_, stmts, e) => {
                self.run(stmts)?;
                self.eval(e)?
            }
            E::If(_, c, a, b) => {
                if self.eval(c)?.i32() != 0 {
                    self.eval(a)?
                } else {
                    self.eval(b)?
                }
            }
            E::BrIf(_, v, c, rest) => {
                let v = self.eval(v)?;
                if self.eval(c)?.i32() != 0 {
                    v
                } else {
                    self.eval(rest)?
                }
            }
            E::Br(_, stmts, v) => {
                self.run(stmts)?;
                self.eval(v)?
            }
            E::BrTable(_, v, i, targets, default, k) => {
                let v = self.eval(v)?;
                let i = self.eval(i)?.i32() as usize;
                let target = targets.get(i).copied().unwrap_or(*default);
                match (target, v) {
                    (1, v) => v,
                    (_, Val::I32(x)) => Val::I32(x.wrapping_add(*k as u32)),
                    (_, v) => Val::I64(v.i64().wrapping_add(*k as u64)),
                }
            }
            E::Multi(t, values, c) => {
                let mut list = Vec::new();
                for v in values {
                    list.push(self.eval(v)?);
                }
                let taken = self.eval(c)?.i32() != 0;
                let bits = |v: &Val| if *t == T::I32 { v.i32() as u64 } else { v.i64() };
                let mut sum = list.iter().map(bits).fold(0u64, |a, b| a.wrapping_add(b));
                if !taken {
                    sum = sum.wrapping_add(1);
                }
                if *t == T::I32 {
                    Val::I32(sum as u32)
                } else {
                    Val::I64(sum)
                }
            }
            E::LoopParam(v, stmts, counter, k, n) => {
                let mut x = self.eval(v)?.i32();
                self.locals[*counter as usize] = Val::I32(*n);
                loop {
                    self.run(stmts)?;
                    x = x.wrapping_add(*k as u32);
                    let c = self.locals[*counter as usize].i32().wrapping_sub(1);
                    self.locals[*counter as usize] = Val::I32(c);
                    if c == 0 {
                        break;
                    }
                }
                Val::I32(x)
            }
            E::Call1(a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                Val::I64(f1(a.i32(), b.i64()))
            }
            E::Call6(args) => {
                let mut sum = 0u32;
                for (i, a) in args.iter().enumerate() {
                    sum = sum.wrapping_add(self.eval(a)?.i32().wrapping_mul(i as u32 + 1));
                }
                Val::I32(sum)
            }
            E::CallIndirect(a, b, i) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                self.eval(i)?;
                Val::I64(f1(a.i32(), b.i64()))
            }
            E::Load(op, offset, a, b) => {
                let av = self.eval(a)?.i32();
                let bv = match b {
                    Some(b) => Some(self.eval(b)?.i32()),
                    None => None,
                };
                let at = State::at(*offset, av, bv);
                match op {
                    0x28 => Val::I32(u32::from_le_bytes(self.read(at))),
                    0x2c => Val::I32(self.memory[at] as i8 as i32 as u32),
                    0x2f => Val::I32(u16::from_le_bytes(self.read(at)) as u32),
                    0x29 => Val::I64(u64::from_le_bytes(self.read(at))),
                    _ => Val::I64(i32::from_le_bytes(self.read(at)) as i64 as u64),
                }
            }
            E::Try(_, stmts, c, v1, v2, _) => {
                self.run(stmts)?;
                if self.eval(c)?.i32() != 0 {
                    self.eval(v1)?
                } else {
                    self.eval(v2)?
                }
            }
            E::Splat(a) => {
                let x = self.eval(a)?.i32() as u128;
                Val::V(x | x << 32 | x << 64 | x << 96)
            }
            E::VAdd(a, b) => {
                let (a, b) = (lanes(self.eval(a)?.v()), lanes(self.eval(b)?.v()));
                Val::V((0..4).fold(0, |v, i| v | (a[i].wrapping_add(b[i]) as u128) << (32 * i)))
            }
            E::Lane(l, a) => Val::I32(lanes(self.eval(a)?.v())[*l as usize]),
        })
    }

    pub fn run(&mut self, stmts: &[S]) -> Result<(), u64> {
        for s in stmts {
            match s {
                S::Set(i, e) => {
                    let v = self.eval(e)?;
                    self.locals[*i as usize] = v;
                }
                S::Drop(e) => {
                    self.eval(e)?;
                }
                S::GlobalSet(g, e) => {
                    let v = self.eval(e)?;
                    self.globals[*g as usize] = v;
                }
                S::Store(op, offset, a, v) => {
                    let at = self.eval(a)?.i32() as usize & MASK as usize;
                    let at = at + *offset as usize;
                    let v = self.eval(v)?;
                    let bytes: Vec<u8> = match (op, v) {
                        (0x36, Val::I32(x)) => x.to_le_bytes().into(),
                        (0x3a, Val::I32(x)) => vec![x as u8],
                        (0x37, Val::I64(x)) => x.to_le_bytes().into(),
                        (0x3d, Val::I64(x)) => (x as u16).to_le_bytes().into(),
                        (_, Val::V(x)) => x.to_le_bytes().into(),
                        other => panic!("a store of the model: {other:?}"),
                    };
                    self.memory[at..at + bytes.len()].copy_from_slice(&bytes);
                }
                S::Loop(counter, n, body) => {
                    self.locals[*counter as usize] = Val::I32(*n);
                    loop {
                        self.run(body)?;
                        let c = self.locals[*counter as usize].i32().wrapping_sub(1);
                        self.locals[*counter as usize] = Val::I32(c);
                        if c == 0 {
                            break;
                        }
                    }
                }
                S::ReturnIf(c, v) => {
                    if self.eval(c)?.i32() != 0 {
                        return Err(self.eval(v)?.i64());
                    }
                }
                S::TailIf(c, a, b) => {
                    if self.eval(c)?.i32() != 0 {
                        let (a, b) = (self.eval(a)?, self.eval(b)?);
                        return Err(f1(a.i32(), b.i64()));
                    }
                }
                S::If(c, a, b) => {
                    if self.eval(c)?.i32() != 0 {
                        self.run(a)?;
                    } else {
                        self.run(b)?;
                    }
                }
                S::Exit(a, c, b) => {
                    self.run(a)?;
                    if self.eval(c)?.i32() == 0 {
                        self.run(b)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The sum that the function `check` of the module gives.
    pub fn checksum(&self) -> u64 {
        (0..2048).step_by(8).fold(0u64, |acc, at| acc.rotate_left(5) ^ u64::from_le_bytes(self.read(at)))
    }
}

/// The module: the function 0 is `stmts` and then `result`, of the type `(i32, i64) -> i64`.
pub fn module(stmts: &[S], result: &E) -> Vec<u8> {
    let mut types: Vec<Vec<u8>> = vec![
        vec![0x60, 2, 0x7f, 0x7e, 1, 0x7e],
        vec![0x60, 6, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f],
        vec![0x60, 0, 1, 0x7e],
    ];
    for t in [0x7f, 0x7e] {
        for n in 2..=6 {
            let mut ty = vec![0x60, 0, n as u8];
            ty.extend(std::iter::repeat_n(t, n));
            types.push(ty);
        }
    }
    types.push(vec![0x60, 1, 0x7f, 1, 0x7f]);
    types.push(vec![0x60, 1, 0x7f, 0]);
    types.push(vec![0x60, 1, 0x7e, 0]);
    let vec = |items: &[Vec<u8>]| {
        let mut out = Vec::new();
        uleb(items.len() as u64, &mut out);
        out.extend(items.concat());
        out
    };
    let section = |id: u8, body: Vec<u8>, out: &mut Vec<u8>| {
        out.push(id);
        uleb(body.len() as u64, out);
        out.extend(body);
    };
    let mut main = vec![5, 2, 0x7f, 2, 0x7e, 1, 0x7b, 1, 0x7c, 3, 0x7f];
    stmts.iter().for_each(|s| s.emit(&mut main));
    result.emit(&mut main);
    main.push(0x0b);
    let f1 = vec![0, 0x20, 0, 0xac, 0x42, 3, 0x7e, 0x20, 1, 0x42, 5, 0x85, 0x7c, 0x0b];
    let mut f6 = vec![0];
    for i in 0..6u8 {
        f6.extend([0x20, i, 0x41, i + 1, 0x6c]);
    }
    f6.extend([0x6a; 5]);
    f6.push(0x0b);
    let check = vec![2, 1, 0x7f, 1, 0x7e, 0x03, 0x40, 0x20, 1, 0x42, 5, 0x89, 0x20, 0, 0x29, 3, 0, 0x85, 0x21, 1, 0x20, 0, 0x41, 8, 0x6a, 0x22, 0, 0x41, 0x80, 0x10, 0x49, 0x0d, 0, 0x0b, 0x20, 1, 0x0b];
    let globals_of = vec![0, 0x23, 0, 0xad, 0x0b];
    let throw0 = vec![0, 0x20, 0, 0x08, 0, 0x0b];
    let throw1 = vec![0, 0x20, 0, 0x08, 1, 0x0b];
    let bodies: Vec<Vec<u8>> = [main, f1, f6, check, globals_of, throw0, throw1]
        .into_iter()
        .map(|b| {
            let mut out = Vec::new();
            uleb(b.len() as u64, &mut out);
            out.extend(b);
            out
        })
        .collect();
    let mut out = vec![0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
    section(1, vec(&types), &mut out);
    section(3, vec(&[vec![0], vec![0], vec![1], vec![2], vec![2], vec![14], vec![15]]), &mut out);
    section(4, vec(&[vec![0x70, 0, 2]]), &mut out);
    section(5, vec(&[vec![0, 1]]), &mut out);
    section(13, vec(&[vec![0, 14], vec![0, 15]]), &mut out);
    section(6, vec(&[vec![0x7f, 1, 0x41, 0, 0x0b], vec![0x7e, 1, 0x42, 0, 0x0b]]), &mut out);
    let name = |n: &str, kind: u8, i: u8| {
        let mut out = vec![n.len() as u8];
        out.extend(n.bytes());
        out.extend([kind, i]);
        out
    };
    section(7, vec(&[name("main", 0, 0), name("check", 0, 3), name("g0", 0, 4), name("g1", 3, 1)]), &mut out);
    section(9, vec(&[vec![0, 0x41, 0, 0x0b, 2, 1, 1]]), &mut out);
    section(10, vec(&bodies), &mut out);
    out
}
