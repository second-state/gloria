//! The code of the static texts of a host as bytes that its build makes (docs/js-engine-design.md, section 2c, "The
//! code from the build").
//!
//! A build script of the host calls `encode` with its texts. The bytes have the form of the table of the thread
//! (`thread_code.rs`) for each text: the list of the names, and the tree of functions in which each `Atom` is an
//! index into that list. The host gives the bytes to each engine (`Vm::set_code_snapshot`). When the table of the
//! thread does not have a text, the engine decodes the code of the text from the bytes and does not parse or compile
//! it. If the bytes do not match the text or the engine, the engine compiles the text as before.
//!
//! The encoding does not depend on the machine that makes it: each number is little-endian with a fixed size, no
//! value is a `usize`, and the decoder calculates the bytes that a function holds on the machine that runs it. The
//! decoder reads each value with a bounds check, and it does not panic for bad bytes: it gives `None`.

use std::rc::Rc;

use crate::ast::{BinaryOp, FunctionKind, ImportPhase};
use crate::bytecode::{CodeCounters, ErrKind, FunctionProto, Instr, Origin, RareConstants, SourceText, UpvalDesc};
use crate::compiler::{LKind, LaterCode};
use crate::heap::Atom;
use crate::thread_code::ThreadCode;

/// The first bytes of a snapshot.
const MAGIC: &[u8; 8] = b"GLORIAJS";

/// The version of the encoding. Change it with each change of the form that `RECORD_SHAPE` does not show.
const FORMAT: u32 = 1;

/// The fields of the records other than the instructions, in the order of the encoding. A change of a record must
/// change this text, so that the fingerprint of an old snapshot does not match.
const RECORD_SHAPE: &str = "names: count, (length, u16...); functions: count, (name, flags u16, nregs, nparams, length, \
    argc_reg?, span, ntemplates, ic sites, code, nums f64, upvals (from_local, index), positions, rare? (bigints hex, \
    regexps (source, flags, legacy)), later? (outer (name, kind), name?, kind, is_decl, start, params_at), protos)";

/// A stable 64-bit hash of `bytes`. It is the same on each machine.
fn hash(bytes: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h = 0x9e37_79b9_7f4a_7c15 ^ bytes.len() as u64;
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*w)).wrapping_mul(K);
    }
    let mut b = [0u8; 8];
    b[..rest.len()].copy_from_slice(rest);
    h = (h.rotate_left(5) ^ u64::from_le_bytes(b)).wrapping_mul(K);
    // The last steps of MurmurHash3: each bit of `h` changes each bit of the result.
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

/// The fingerprint of the engine: the version of the encoding, the shape of the instructions, of the enums, and of the
/// records, and the version of the crate. A snapshot of an engine with another fingerprint is not used.
fn fingerprint() -> u64 {
    let text = format!("{FORMAT} {} {INSTR_SHAPE} {ENUM_SHAPE} {RECORD_SHAPE}", env!("CARGO_PKG_VERSION"));
    hash(text.as_bytes())
}

struct Writer {
    out: Vec<u8>,
}

impl Writer {
    fn u8(&mut self, v: u8) {
        self.out.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }
    /// A length or a count. The encoder refuses a value that does not fit into 32 bits.
    fn len(&mut self, v: usize) -> Result<(), String> {
        self.u32(u32::try_from(v).map_err(|_| "a list is too long for the snapshot")?);
        Ok(())
    }
    fn units(&mut self, s: &[u16]) -> Result<(), String> {
        self.len(s.len())?;
        s.iter().for_each(|u| self.u16(*u));
        Ok(())
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    /// The `Atom` of each index of the list of names.
    atoms: &'a [Atom],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.data.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        b.copy_from_slice(self.take(N)?);
        Some(b)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }
    fn bool(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    /// A count of items of at least `min` bytes each. The count must fit into the bytes that remain, so that a bad
    /// count does not make a large allocation.
    fn count(&mut self, min: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(min)? <= self.data.len() - self.at).then_some(n)
    }
    fn units(&mut self) -> Option<Vec<u16>> {
        let n = self.count(2)?;
        let b = self.take(n * 2)?;
        Some(b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect())
    }
}

/// A field of an instruction.
trait Field: Sized {
    fn put(self, w: &mut Writer);
    fn get(r: &mut Reader) -> Option<Self>;
}

impl Field for u8 {
    fn put(self, w: &mut Writer) {
        w.u8(self)
    }
    fn get(r: &mut Reader) -> Option<u8> {
        r.u8()
    }
}

impl Field for u16 {
    fn put(self, w: &mut Writer) {
        w.u16(self)
    }
    fn get(r: &mut Reader) -> Option<u16> {
        r.u16()
    }
}

impl Field for i16 {
    fn put(self, w: &mut Writer) {
        w.u16(self as u16)
    }
    fn get(r: &mut Reader) -> Option<i16> {
        Some(r.u16()? as i16)
    }
}

impl Field for u32 {
    fn put(self, w: &mut Writer) {
        w.u32(self)
    }
    fn get(r: &mut Reader) -> Option<u32> {
        r.u32()
    }
}

impl Field for i32 {
    fn put(self, w: &mut Writer) {
        w.u32(self as u32)
    }
    fn get(r: &mut Reader) -> Option<i32> {
        Some(r.u32()? as i32)
    }
}

impl Field for bool {
    fn put(self, w: &mut Writer) {
        w.u8(self as u8)
    }
    fn get(r: &mut Reader) -> Option<bool> {
        r.bool()
    }
}

/// In the table of the thread, an `Atom` is an index into the list of the names of the text.
impl Field for Atom {
    fn put(self, w: &mut Writer) {
        w.u32(self.0)
    }
    fn get(r: &mut Reader) -> Option<Atom> {
        let i = r.u32()? as usize;
        r.atoms.get(i).copied()
    }
}

/// The `Field` of each enum without data: the index of the variant in its list. The match of `put` has no `_` arm, so
/// a new variant does not compile until it is in the list. The text of the lists is a part of the fingerprint.
macro_rules! small_enums {
    ($($t:ident: $($v:ident),*;)*) => {
        const ENUM_SHAPE: &str = stringify!($($t: $($v),*;)*);
        $(impl Field for $t {
            fn put(self, w: &mut Writer) {
                const ALL: &[$t] = &[$($t::$v),*];
                match self {
                    $($t::$v)|* => {}
                }
                w.u8(ALL.iter().position(|x| *x == self).unwrap_or(0) as u8)
            }
            fn get(r: &mut Reader) -> Option<$t> {
                const ALL: &[$t] = &[$($t::$v),*];
                ALL.get(r.u8()? as usize).copied()
            }
        })*
    };
}

small_enums! {
    BinaryOp: Add, Sub, Mul, Div, Mod, Exp, Shl, Shr, UShr, BitAnd, BitOr, BitXor, Eq, Ne, StrictEq, StrictNe, Lt, Le, Gt,
        Ge, In, Instanceof;
    ErrKind: Type, Reference, Syntax, Range;
    ImportPhase: Evaluation, Defer, Source;
    FunctionKind: Normal, Arrow, Method, Getter, Setter, ClassConstructor, DerivedConstructor, ClassFieldInit;
    LKind: Var, Let, Const, Func, FuncName, Catch, ArgCount;
}

/// The encoding of the instructions. The list has each variant of `Instr` with its fields and their types: the
/// match of `put_instr` has no `_` arm, and `get_instr` makes each variant with its fields, so a new variant or a new
/// field does not compile until it is in the list. The tag of a variant is its index in the list. The text of the
/// list is a part of the fingerprint.
macro_rules! instrs {
    ($($v:ident $({ $($f:ident: $t:ident),* })?),* $(,)?) => {
        const INSTR_SHAPE: &str = stringify!($($v $({ $($f: $t),* })?),*);

        #[allow(clippy::enum_variant_names)]
        #[derive(Clone, Copy)]
        enum Tag {
            $($v),*
        }

        const TAGS: &[Tag] = &[$(Tag::$v),*];
        const _: () = assert!(TAGS.len() <= 256, "the tag of an instruction is one byte");

        fn put_instr(w: &mut Writer, i: &Instr) {
            match *i {
                $(Instr::$v $({ $($f),* })? => {
                    w.u8(Tag::$v as u8);
                    $($(<$t as Field>::put($f, w);)*)?
                })*
            }
        }

        fn get_instr(r: &mut Reader) -> Option<Instr> {
            Some(match TAGS.get(r.u8()? as usize)? {
                $(Tag::$v => Instr::$v $({ $($f: <$t as Field>::get(r)?),* })?,)*
            })
        }
    };
}

type Reg = u16;

instrs! {
    Nop, Move { dst: Reg, src: Reg }, LoadInt { dst: Reg, v: i32 }, LoadNum { dst: Reg, idx: u32 },
    LoadStr { dst: Reg, atom: Atom }, LoadBigInt { dst: Reg, idx: u32 }, NewRegExp { dst: Reg, idx: u32 },
    LoadUndef { dst: Reg }, LoadNull { dst: Reg }, LoadBool { dst: Reg, v: bool }, LoadEmpty { dst: Reg },
    LoadThis { dst: Reg }, LoadNewTarget { dst: Reg }, LoadCallee { dst: Reg }, MakeBox { reg: Reg },
    CopyBox { reg: Reg }, GetBox { dst: Reg, boxr: Reg }, SetBox { boxr: Reg, src: Reg },
    GetUpval { dst: Reg, idx: u16 }, SetUpval { idx: u16, src: Reg }, CheckTdz { src: Reg, name: Atom },
    Throw { src: Reg }, ThrowIfNotEmpty { src: Reg }, SetHome { func: Reg, home: Reg },
    ThrowError { kind: ErrKind, msg: Atom }, ToObject { dst: Reg, src: Reg }, NewScopeObject { dst: Reg },
    WithHas { env: Reg, name: Atom, found: u32 }, DynHas { env: Reg, name: Atom, found: u32 },
    DynGet { dst: Reg, env: Reg, name: Atom }, DynSet { env: Reg, name: Atom, src: Reg },
    DeclEvalVar { obj: Reg, name: Atom }, SetEvalVar { obj: Reg, name: Atom, src: Reg },
    EvalGlobalCheck { name: Atom, kind: u8 }, DeclEvalGlobalVar { name: Atom },
    DeclEvalGlobalFunc { name: Atom, src: Reg }, EvalGlobalAnnexB { name: Atom, flag: Reg },
    MapArgument { args: Reg, index: u16, boxr: Reg }, GetGlobal { dst: Reg, name: Atom, ic: u16 },
    SetGlobal { name: Atom, src: Reg, ic: u16 }, HasGlobal { dst: Reg, name: Atom },
    SetGlobalChecked { name: Atom, src: Reg, had: Reg }, TypeofGlobal { dst: Reg, name: Atom },
    DeleteGlobal { dst: Reg, name: Atom }, DeclGlobalVar { name: Atom }, DeclGlobalFunc { name: Atom, src: Reg },
    DeclGlobalLex { name: Atom, is_const: bool }, InitGlobalLex { name: Atom, src: Reg },
    Bin { op: BinaryOp, dst: Reg, a: Reg, b: Reg }, Neg { dst: Reg, src: Reg }, ToNumber { dst: Reg, src: Reg },
    ToNumeric { dst: Reg, src: Reg }, Not { dst: Reg, src: Reg }, BitNot { dst: Reg, src: Reg },
    Typeof { dst: Reg, src: Reg }, Inc { dst: Reg, src: Reg }, Dec { dst: Reg, src: Reg },
    ToString { dst: Reg, src: Reg }, ToPropertyKey { dst: Reg, src: Reg }, RequireCoercible { src: Reg },
    KeyOnce { obj: Reg, key: Reg }, Jmp { target: u32 }, JmpTrue { cond: Reg, target: u32 },
    JmpFalse { cond: Reg, target: u32 }, CmpJmpFalse { op: BinaryOp, a: Reg, b: Reg, target: u32 },
    CmpJmpFalseI { op: BinaryOp, a: Reg, imm: i16, target: u32 }, BinI { op: BinaryOp, dst: Reg, a: Reg, imm: i32 },
    JmpNullish { src: Reg, target: u32 }, JmpNotUndef { src: Reg, target: u32 }, NewObject { dst: Reg },
    NewArray { dst: Reg }, ArrayPush { arr: Reg, src: Reg }, ArrayPushHole { arr: Reg },
    ArraySpread { arr: Reg, src: Reg }, GetNamed { dst: Reg, obj: Reg, name: Atom, ic: u16 },
    SetNamed { obj: Reg, name: Atom, src: Reg, ic: u16 }, GetLength { dst: Reg, obj: Reg },
    GetIndexed { dst: Reg, obj: Reg, key: Reg }, SetIndexed { obj: Reg, key: Reg, src: Reg },
    DefineNamed { obj: Reg, name: Atom, src: Reg }, DefineIndexed { obj: Reg, key: Reg, src: Reg },
    DefineMethod { obj: Reg, key: Reg, func: Reg, flags: u8 },
    DefineGetter { obj: Reg, key: Reg, func: Reg, flags: u8 },
    DefineSetter { obj: Reg, key: Reg, func: Reg, flags: u8 }, SetFuncName { func: Reg, key: Reg },
    SetProto { obj: Reg, src: Reg }, CopyProps { obj: Reg, src: Reg },
    CopyRest { dst: Reg, src: Reg, excluded: Reg }, DeleteNamed { dst: Reg, obj: Reg, name: Atom },
    DeleteIndexed { dst: Reg, obj: Reg, key: Reg }, SuperBase { dst: Reg },
    GetSuper { dst: Reg, base: Reg, key: Reg, this: Reg }, SetSuper { base: Reg, key: Reg, this: Reg, src: Reg },
    Call { dst: Reg, base: Reg, argc: u16 }, New { dst: Reg, base: Reg, argc: u16 },
    CallSpread { dst: Reg, callee: Reg, this: Reg, args: Reg }, NewSpread { dst: Reg, callee: Reg, args: Reg },
    SuperCall { dst: Reg, args: Reg }, DirectEval { dst: Reg, base: Reg, argc: u16, idx: u32 },
    DirectEvalSpread { dst: Reg, base: Reg, args: Reg, idx: u32 }, SuperCallIn { dst: Reg, args: Reg, func: Reg },
    InitFieldsOf { this_reg: Reg, func: Reg }, Return { src: Reg }, ReturnDerived { src: Reg, this_reg: Reg },
    PushHandler { target: u32, dst: Reg }, PopHandler, Closure { dst: Reg, idx: u32 },
    LaterClosure { dst: Reg, idx: u32 }, ClassSetup { ctor: Reg, parent: Reg, proto: Reg },
    SetFields { ctor: Reg, func: Reg },
    ApplyDecorators { elements: Reg, class: Reg, class_decorators: Reg, derived: bool },
    RunInitializers { list: Reg, this: Reg }, FieldInitializers { slot: Reg, this: Reg, value: Reg, done: bool },
    InitFields { this_reg: Reg }, CreateArguments { dst: Reg, unmapped: bool }, CreateRest { dst: Reg, start: u16 },
    GenStart, Yield { dst: Reg, src: Reg, kind: u8 }, YieldStarCall { iter: Reg, val: Reg },
    YieldStarCheck { val: Reg, smode: Reg }, GetAsyncIterator { iter: Reg, src: Reg },
    IterCallNext { dst: Reg, iter: Reg }, IterUnpack { dst: Reg, src: Reg, done: u32 },
    IterCloseAsyncStart { dst: Reg, iter: Reg, skip: u32, suppress: bool }, ThrowIfNotObject { src: Reg },
    NewPrivateName { dst: Reg, atom: Atom }, GetPrivate { dst: Reg, obj: Reg, key: Reg },
    SetPrivate { obj: Reg, key: Reg, src: Reg }, DefinePrivate { obj: Reg, key: Reg, src: Reg, kind: u8 },
    HasPrivate { dst: Reg, obj: Reg, key: Reg }, JmpResumeNext { val: Reg, target: u32 },
    YieldStarStep { iter: Reg, val: Reg }, ForInPrep { dst: Reg, src: Reg },
    ForInNext { dst: Reg, iter: Reg, done: u32 }, GetIterator { iter: Reg, src: Reg },
    IterNext { dst: Reg, iter: Reg, done: u32 }, IterClose { iter: Reg, suppress: bool },
    ImportCall { dst: Reg, spec: Reg, has_options: bool, phase: ImportPhase }, ImportMeta { dst: Reg },
    UsingAdd { stack: Reg, src: Reg, is_await: bool }, DisposeStep { base: Reg, val: Reg, done: u32 },
    GetTemplate { dst: Reg, cooked: Reg, raw: Reg, idx: u32 },
}

/// The bits of the flags of a function record.
const STRICT: u16 = 1;
const TRUSTED: u16 = 1 << 1;
const ARROW: u16 = 1 << 2;
const GENERATOR: u16 = 1 << 3;
const ASYNC: u16 = 1 << 4;
const CTOR: u16 = 1 << 5;
const CLASS_CTOR: u16 = 1 << 6;
const DERIVED: u16 = 1 << 7;
const NEEDS_ARGS: u16 = 1 << 8;
const ARGC_REG: u16 = 1 << 9;
const RARE: u16 = 1 << 10;
const LATER: u16 = 1 << 11;
const LATER_DECL: u16 = 1 << 12;
const LATER_NAME: u16 = 1 << 13;
const ALL_FLAGS: u16 = (1 << 14) - 1;

/// The functions of the tree `root` in breadth-first order: the inner functions of one function are next to each
/// other, after it. The nesting of functions has only the limit of the parser, so this uses a list, not recursion.
fn breadth_first(root: &FunctionProto) -> Vec<&FunctionProto> {
    let mut order = vec![root];
    let mut i = 0;
    while i < order.len() {
        let p = order[i];
        order.extend(p.protos.iter().map(|c| &**c));
        i += 1;
    }
    order
}

/// Encode the code of one text.
fn put_code(w: &mut Writer, code: &ThreadCode) -> Result<(), String> {
    w.len(code.names.len())?;
    for n in code.names.iter() {
        w.units(n)?;
    }
    let order = breadth_first(&code.root);
    w.len(order.len())?;
    for p in order {
        put_function(w, p)?;
    }
    Ok(())
}

fn put_function(w: &mut Writer, p: &FunctionProto) -> Result<(), String> {
    // Each field is here: a new field of `FunctionProto` does not compile until the encoder knows it.
    let FunctionProto { code, caches, nums, rare, protos, upvals, nregs, nparams, length, name, strict, trusted, is_arrow,
        is_generator, is_async, is_ctor, is_class_ctor, is_derived, needs_args, argc_reg, span, ntemplates, id: _,
        positions, origin, later, bytes: _ } = p;
    if (origin.line, origin.column, origin.is_eval) != (0, 0, false) {
        return Err("the text of a snapshot starts a file".into());
    }
    let mut flags = 0;
    for (on, bit) in [(*strict, STRICT), (*trusted, TRUSTED), (*is_arrow, ARROW), (*is_generator, GENERATOR),
        (*is_async, ASYNC), (*is_ctor, CTOR), (*is_class_ctor, CLASS_CTOR), (*is_derived, DERIVED),
        (*needs_args, NEEDS_ARGS), (argc_reg.is_some(), ARGC_REG), (rare.is_some(), RARE), (later.is_some(), LATER),
        (later.as_ref().is_some_and(|l| l.is_decl), LATER_DECL), (later.as_ref().is_some_and(|l| l.name.is_some()), LATER_NAME)] {
        if on {
            flags |= bit;
        }
    }
    name.put(w);
    w.u16(flags);
    w.u16(*nregs);
    w.u16(*nparams);
    w.u16(*length);
    if let Some(r) = argc_reg {
        w.u16(*r);
    }
    w.u32(span.0);
    w.u32(span.1);
    w.u32(*ntemplates);
    if caches.len() % crate::ic::IC_WAYS != 0 {
        return Err("the inline caches are not whole cells".into());
    }
    w.len(caches.len() / crate::ic::IC_WAYS)?;
    w.len(code.len())?;
    for i in code.iter() {
        put_instr(w, i);
    }
    w.len(nums.len())?;
    nums.iter().for_each(|n| w.u64(n.to_bits()));
    w.len(upvals.len())?;
    for UpvalDesc { from_local, index } in upvals.iter() {
        w.u8(*from_local as u8);
        w.u16(*index);
    }
    w.len(positions.len())?;
    w.out.extend_from_slice(positions);
    if let Some(r) = rare {
        let RareConstants { bigints, regexps, eval_sites } = &**r;
        if !eval_sites.is_empty() {
            return Err("a text with a direct eval has no snapshot".into());
        }
        w.len(bigints.len())?;
        for b in bigints {
            if b.is_negative() {
                return Err("a BigInt literal is not negative".into());
            }
            let hex = b.to_string_radix(16);
            w.len(hex.len())?;
            w.out.extend_from_slice(hex.as_bytes());
        }
        w.len(regexps.len())?;
        for r in regexps {
            w.units(&r.source)?;
            w.units(&r.flags)?;
            w.u8(r.legacy as u8);
        }
    }
    if let Some(l) = later {
        let LaterCode { outer, name, kind, is_decl: _, start, params_at, code } = &**l;
        if code.get().is_some() {
            return Err("the copy of a later function has no code".into());
        }
        w.len(outer.len())?;
        for (a, k) in outer.iter() {
            a.put(w);
            k.put(w);
        }
        if let Some(n) = name {
            n.put(w);
        }
        kind.put(w);
        w.u32(*start);
        w.u32(*params_at);
    }
    w.len(protos.len())?;
    Ok(())
}

/// Decode the code of one text. `source` is the text.
fn get_code(data: &[u8], source: &'static str) -> Option<ThreadCode> {
    let mut r = Reader { data, at: 0, atoms: &[] };
    let n = r.count(4)?;
    let mut names: Vec<Rc<[u16]>> = Vec::with_capacity(n);
    for _ in 0..n {
        names.push(r.units()?.into());
    }
    // In the table of the thread, the `Atom` of a name is its index.
    let atoms: Vec<Atom> = (0..n as u32).map(Atom).collect();
    let mut r = Reader { data, at: r.at, atoms: &atoms };
    let mut origin = Origin::new(SourceText::Static(source), Rc::from(""), (0, 0, false), CodeCounters::default());
    origin.later = crate::bytecode::Later::Host;
    let origin = Rc::new(origin);
    let total = r.count(32)?;
    let mut made: Vec<Option<FunctionProto>> = Vec::with_capacity(total);
    let mut counts: Vec<usize> = Vec::with_capacity(total);
    for _ in 0..total {
        let (p, n) = get_function(&mut r, &origin, source.len())?;
        made.push(Some(p));
        counts.push(n);
    }
    if r.at != data.len() {
        return None;
    }
    // The inner functions of function `i` are the functions `first[i]..first[i] + counts[i]`. Each function after the
    // first is an inner function of one function before it.
    let mut first = Vec::with_capacity(total + 1);
    let mut next = 1usize;
    for (i, n) in counts.iter().enumerate() {
        if i > 0 && next <= i {
            return None;
        }
        first.push(next);
        next = next.checked_add(*n)?;
    }
    if next != total {
        return None;
    }
    let mut done: Vec<Option<Rc<FunctionProto>>> = vec![None; total];
    for i in (0..total).rev() {
        let mut p = made[i].take()?;
        let mut protos = Vec::with_capacity(counts[i]);
        for d in done.get_mut(first[i]..first[i] + counts[i])? {
            protos.push(d.take()?);
        }
        p.protos = protos.into();
        done[i] = Some(Rc::new(p));
    }
    let root = done.first_mut()?.take()?;
    Some(ThreadCode { root, names: names.into() })
}

/// Decode one function record. Give the function without its inner functions, and their number.
fn get_function(r: &mut Reader, origin: &Rc<Origin>, text: usize) -> Option<(FunctionProto, usize)> {
    let name = Atom::get(r)?;
    let flags = r.u16()?;
    if flags & !ALL_FLAGS != 0 {
        return None;
    }
    let on = |bit| flags & bit != 0;
    let (nregs, nparams, length) = (r.u16()?, r.u16()?, r.u16()?);
    let argc_reg = if on(ARGC_REG) { Some(r.u16()?) } else { None };
    let span = (r.u32()?, r.u32()?);
    if span.0 > span.1 || span.1 as usize > text {
        return None;
    }
    let ntemplates = r.u32()?;
    let sites = r.count(0)?;
    let n = r.count(1)?;
    let mut code = Vec::with_capacity(n);
    for _ in 0..n {
        code.push(get_instr(r)?);
    }
    // Each cache cell belongs to one instruction: the number of the bytes limits the memory of the cells.
    if sites > code.len() || sites > crate::ic::NO_IC as usize {
        return None;
    }
    let n = r.count(8)?;
    let mut nums = Vec::with_capacity(n);
    for _ in 0..n {
        nums.push(f64::from_bits(r.u64()?));
    }
    let n = r.count(3)?;
    let mut upvals = Vec::with_capacity(n);
    for _ in 0..n {
        upvals.push(UpvalDesc { from_local: r.bool()?, index: r.u16()? });
    }
    let n = r.count(1)?;
    let positions: Box<[u8]> = r.take(n)?.into();
    let rare = if on(RARE) {
        let n = r.count(4)?;
        let mut bigints = Vec::with_capacity(n);
        for _ in 0..n {
            let len = r.count(1)?;
            bigints.push(Rc::new(crate::bigint::BigInt::parse(r.take(len)?, 16)?));
        }
        let n = r.count(9)?;
        let mut regexps = Vec::with_capacity(n);
        for _ in 0..n {
            let (source, flags) = (r.units()?, r.units()?);
            let legacy = r.bool()?;
            // The program of a regular expression is not in the snapshot: the engine compiles the pattern again.
            let parsed = crate::regexp::Flags::parse(&flags).ok()?;
            let regex = crate::regexp::Regex::new(&source, parsed).ok()?;
            regexps.push(crate::builtins::regexp::RegExpData { regex: Rc::new(regex), source: source.into(), flags: flags.into(), legacy });
        }
        Some(Box::new(RareConstants { bigints, regexps, eval_sites: Vec::new() }))
    } else {
        None
    };
    let later = if on(LATER) {
        let n = r.count(5)?;
        let mut outer = Vec::with_capacity(n);
        for _ in 0..n {
            outer.push((Atom::get(r)?, LKind::get(r)?));
        }
        let name = if on(LATER_NAME) { Some(Atom::get(r)?) } else { None };
        let kind = FunctionKind::get(r)?;
        let (start, params_at) = (r.u32()?, r.u32()?);
        if start as usize > text || (params_at as usize > text && params_at != crate::ast::NO_PARENS) {
            return None;
        }
        Some(Box::new(LaterCode { outer: outer.into(), name, kind, is_decl: on(LATER_DECL), start, params_at, code: Default::default() }))
    } else {
        None
    };
    let protos = r.count(32)?;
    let code: Box<[Instr]> = code.into();
    let caches = crate::ic::new_caches(sites);
    let rare_bytes = rare.as_ref().map_or(0, |r| r.bytes());
    let mut bytes = FunctionProto::bytes_of(code.len(), caches.len(), nums.len(), rare_bytes, protos, upvals.len(), positions.len());
    if let Some(l) = &later {
        bytes += l.bytes();
    }
    origin.count(bytes);
    let p = FunctionProto {
        code,
        caches,
        nums: nums.into(),
        rare,
        protos: Box::new([]),
        upvals: upvals.into(),
        nregs,
        nparams,
        length,
        name,
        strict: on(STRICT),
        trusted: on(TRUSTED),
        is_arrow: on(ARROW),
        is_generator: on(GENERATOR),
        is_async: on(ASYNC),
        is_ctor: on(CTOR),
        is_class_ctor: on(CLASS_CTOR),
        is_derived: on(DERIVED),
        needs_args: on(NEEDS_ARGS),
        argc_reg,
        span,
        ntemplates,
        id: crate::compiler::next_proto_id(),
        positions,
        origin: origin.clone(),
        later,
        bytes,
    };
    Some((p, protos))
}

/// The size of the head of a snapshot, and of the entry of one text in its index.
const HEAD: usize = 8 + 4 + 8 + 4;
const ENTRY: usize = 8 + 4 + 4 + 8;

/// Compile the static texts `texts` as trusted code, and give their code as bytes for `Vm::set_code_snapshot`, and the
/// index and the error of each text that has no code in the bytes. A build script of the host calls this.
pub fn encode(texts: &[&'static str]) -> (Vec<u8>, Vec<(usize, String)>) {
    let mut engine = crate::Engine::new();
    let vm = engine.vm();
    let (mut index, mut data, mut errors) = (Writer { out: Vec::new() }, Writer { out: Vec::new() }, Vec::new());
    let mut seen = std::collections::HashSet::new();
    let mut count = 0u32;
    for (i, text) in texts.iter().enumerate() {
        let text_hash = hash(text.as_bytes());
        if !seen.insert((text_hash, text.len())) {
            continue;
        }
        let code = match vm.compile_shared(text, true) {
            Ok(p) => ThreadCode::new(&vm.heap, &p),
            Err(e) => {
                let (name, message) = vm.error_info(e);
                errors.push((i, format!("the text does not compile: {name:?}: {message}")));
                continue;
            }
        };
        let mut w = Writer { out: Vec::new() };
        if let Err(e) = put_code(&mut w, &code) {
            errors.push((i, e));
            continue;
        }
        let (Ok(len), Ok(size)) = (u32::try_from(text.len()), u32::try_from(w.out.len())) else {
            errors.push((i, "the text is too long for the snapshot".into()));
            continue;
        };
        index.u64(text_hash);
        index.u32(len);
        index.u32(size);
        index.u64(hash(&w.out));
        data.out.extend_from_slice(&w.out);
        count += 1;
    }
    let mut out = Writer { out: Vec::with_capacity(HEAD + index.out.len() + data.out.len()) };
    out.out.extend_from_slice(MAGIC);
    out.u32(FORMAT);
    out.u64(fingerprint());
    out.u32(count);
    out.out.extend_from_slice(&index.out);
    out.out.extend_from_slice(&data.out);
    (out.out, errors)
}

/// The bytes of the code of the text `source` in the snapshot `data`, if the snapshot is of this engine and has the
/// text, and if the bytes have their hash.
fn find<'a>(data: &'a [u8], source: &str) -> Option<&'a [u8]> {
    static FINGERPRINT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let mut r = Reader { data, at: 0, atoms: &[] };
    if r.take(8)? != MAGIC || r.u32()? != FORMAT || r.u64()? != *FINGERPRINT.get_or_init(fingerprint) {
        return None;
    }
    let count = r.count(ENTRY)?;
    let mut end = HEAD.checked_add(count.checked_mul(ENTRY)?)?;
    let mut text_hash = None;
    for _ in 0..count {
        let (h, len, size, sum) = (r.u64()?, r.u32()?, r.u32()? as usize, r.u64()?);
        let start = end;
        end = end.checked_add(size)?;
        if len as usize != source.len() || *text_hash.get_or_insert_with(|| hash(source.as_bytes())) != h {
            continue;
        }
        let bytes = data.get(start..end)?;
        return (hash(bytes) == sum).then_some(bytes);
    }
    None
}

/// The code of the text `source` from the snapshot `data`, in the form of the table of the thread.
pub(crate) fn decode(data: &[u8], source: &'static str) -> Option<ThreadCode> {
    get_code(find(data, source)?, source)
}

#[cfg(test)]
mod tests {
    static TEXT: &str = r#"(function () { 'use strict';
        globalThis.words = (s) => { return s.replace(/(?<w>[a-z]+)-(\d+)/giu, '$<w>$2') + 12345678901234567890n + 0.25; };
        class Point { #x = 1; static #n = 0; constructor(y) { this.y = y; Point.#n++; } get sum() { return this.#x + this.y; } }
        globalThis.point = (y) => { return new Point(y).sum + ' is the sum of the two coordinates'; };
        globalThis.list = function* (n) { for (let i = 0; i < n; i++) { yield `item ${i}`; } };
        globalThis.short = () => 1; })"#;

    /// The decoder of the code of a text, without the check of the hash, gets the bytes of the encoder with random
    /// changes. It must not panic, and the code that it gives must copy into a heap.
    #[test]
    fn the_decoder_does_not_panic_for_bad_bytes() {
        let (data, errors) = super::encode(&[TEXT]);
        assert!(errors.is_empty(), "{errors:?}");
        let entry = super::find(&data, TEXT).expect("the snapshot has the text").to_vec();
        assert!(super::get_code(&entry, TEXT).is_some());
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut engine = crate::Engine::new();
        let (mut decoded, rounds) = (0, 40000);
        for round in 0..rounds {
            let mut d = entry.clone();
            let at = |n: u64, len: usize| n as usize % len;
            match round % 5 {
                0 => {
                    let i = at(next(), d.len());
                    d[i] = next() as u8;
                }
                1 => {
                    for _ in 0..1 + next() % 8 {
                        let i = at(next(), d.len());
                        d[i] ^= 1 << (next() % 8);
                    }
                }
                2 => d.truncate(at(next(), d.len())),
                3 => {
                    // A random number in the place of a count, a length, or an index.
                    let i = at(next(), d.len() - 4);
                    d[i..i + 4].copy_from_slice(&(next() as u32 >> (next() % 32)).to_le_bytes());
                }
                _ => d = (0..at(next(), 4096)).map(|_| next() as u8).collect(),
            }
            if let Some(code) = super::get_code(&d, TEXT) {
                decoded += 1;
                let _ = code.copy_into(&mut engine.vm().heap);
            }
        }
        // A change of an operand of an instruction gives bytes that decode.
        assert!(decoded > rounds / 50, "{decoded}");
    }
}
