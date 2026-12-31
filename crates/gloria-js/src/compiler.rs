//! Bytecode compiler: syntax tree in, `FunctionProto` out.
//!
//! Rules:
//! - The parser already checked the syntax. An `Err` here has only one meaning: "not implemented".
//! - Temporary registers work like a stack: record `next_reg`, then go back to it after use.
//! - Local variables get registers at the start of the scope. Variables that inner functions use go into boxes.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::ast::*;
use crate::bytecode::*;
use crate::heap::{Atom, Heap, CONFIGURABLE, ENUMERABLE, WC, WEC};
use crate::scope::{self, NEW_TARGET, THIS};

type R<T> = Result<T, String>;

/// The error of a tree that is too deep for the stack of the thread (`guard`). It is not "not implemented":
/// the callers of the compiler make a SyntaxError from it, the same error that the parser gives.
pub const TOO_DEEP: &str = "nesting too deep";

static NEXT_PROTO_ID: AtomicU32 = AtomicU32::new(1);

/// A new number for `FunctionProto::id`.
pub(crate) fn next_proto_id() -> u32 {
    NEXT_PROTO_ID.fetch_add(1, Ordering::Relaxed)
}

/// The number in the name of the next hidden variable that holds a dynamic scope object.
static NEXT_DYN_ID: AtomicU32 = AtomicU32::new(1);

/// What the code around a direct `eval` permits in the eval code.
pub const EVAL_NEW_TARGET: u8 = 1;
pub const EVAL_SUPER_PROP: u8 = 2;
pub const EVAL_SUPER_CALL: u8 = 4;
pub const EVAL_NO_ARGUMENTS: u8 = 8;

/// One link of a chain of member accesses and calls (`Compiler::access_chain`).
enum Link<'e> {
    /// `x.p`, `x[k]`, or `x.#p`: the member expression.
    Member(&'e Expr),
    /// `x.p(...)`: the call expression. Its callee is a member expression, and `x` is the `this` value of the call.
    Method(&'e Expr),
    /// `x(...)`: the call expression.
    Call(&'e Expr),
}

/// One item of the scope chain that a direct `eval` sees. The chain starts at the innermost scope.
#[derive(Debug, Clone)]
enum ChainItem {
    /// A static binding. Its box is an upvalue of the eval code. The index is its position among the `Name` items.
    Name(Name, LKind),
    /// A dynamic scope object. The hidden variable with this name holds it. True for the object of a `with` statement.
    Dyn(Name, bool),
    /// The end of a function. The `var` declarations of sloppy eval code stop here.
    FnTop,
    /// A parameter name, seen from a default value of the parameters. A `var` of this name in eval code is a SyntaxError.
    Blocked(Name),
}

/// The static description of the scope chain at one direct `eval` call.
#[derive(Debug)]
pub struct EvalSite {
    chain: Vec<ChainItem>,
    /// Where the box of each `Name` item of the chain is, in order.
    pub captures: Vec<UpvalDesc>,
    /// The code at the call is strict.
    pub strict: bool,
    /// The `EVAL_*` flags.
    pub flags: u8,
    /// The private names that the eval code can use, without `#`.
    pub private_names: Vec<String>,
}

/// Where the `var` declarations of a program go.
#[derive(Clone, PartialEq, Eq)]
enum EvalMode {
    /// The program is not eval code.
    None,
    /// Sloppy eval code outside all functions: `var` goes to the global object.
    Global,
    /// Sloppy eval code in a function: `var` goes to the scope object of the function. The hidden variable with this name holds the object.
    Function(Name),
    /// Strict eval code: `var` is local to the eval code.
    Local,
}

/// What a `var` declaration of sloppy eval code finds in the scope chain of the call.
#[derive(PartialEq, Eq)]
enum VarTarget {
    /// A `let`, `const`, class or block function of the same name is in the way: SyntaxError.
    Conflict,
    /// The function already has a variable with this name.
    Static,
    /// No binding exists.
    New,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LKind {
    Var,
    Let,
    Const,
    /// Function declaration in a block: it can be assigned. It has no "not initialized yet" check.
    Func,
    /// The name of the function expression itself: it cannot be assigned. In sloppy mode, an assignment does not report an error.
    FuncName,
    /// A simple `catch` parameter. It works like `let`. But a `var` of the same name in eval code is permitted (Annex B.3.4).
    Catch,
    /// `arguments` of a function that only reads `arguments.length`: the variable holds the count of the actual
    /// arguments, not the arguments object (`scope::arguments_only_length`). Only that read can use it.
    ArgCount,
}

impl LKind {
    fn tdz(self) -> bool {
        matches!(self, LKind::Let | LKind::Const | LKind::Catch)
    }
}

struct Local {
    name: Name,
    reg: Reg,
    boxed: bool,
    kind: LKind,
    /// The declaration is already compiled. After this point, variables that are not boxed need no "not initialized yet" check.
    ready: bool,
}

struct Scope {
    locals: Vec<Local>,
    mark: Reg,
    in_switch: bool,
    /// The hidden variable with this name holds a scope object that is directly around the names of this scope. True:
    /// the scope is the body of a `with` statement. False: it is the body of a function whose parameters have a scope
    /// of their own, and the object has the variables that sloppy eval code in the body adds.
    dyn_var: Option<(Name, bool)>,
}

enum Ctl {
    Target { labels: Vec<Name>, is_loop: bool, plain_break: bool, breaks: Vec<usize>, continues: Vec<usize>, iter: Option<Reg> },
    Handler,
    /// The finalizer, and the number of scopes that were open at the `try` statement.
    Finally(Rc<Vec<Stmt>>, usize),
    /// A scope with `using` declarations. `base` is the first of its six registers (see `dispose_begin`).
    /// `is_async` is true if the scope has an `await using` declaration.
    Dispose { base: Reg, is_async: bool },
    /// The iterator of an array pattern, with its handler. A `yield` in the pattern can return through it.
    PatternIter(Reg),
}

#[derive(Clone, Copy)]
enum Loc {
    Reg { reg: Reg, kind: LKind, ready: bool },
    Box { reg: Reg, kind: LKind },
    Upval { idx: u16, kind: LKind },
    Global,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    /// `var` and plain assignment.
    Assign,
    /// `let`, `const`, class, and `catch` parameter: initialization.
    Lex,
    /// A pattern in the parameters: each name can be read after it has its value.
    Param,
}

enum Ref {
    Var(Name),
    Named { obj: Reg, name: Atom },
    Indexed { obj: Reg, key: Reg },
    Private { obj: Reg, key: Reg },
    /// `super.x` and `super[x]`. `base` holds the prototype of the home object. `key` is not a property key yet.
    Super { base: Reg, key: Reg, this: Reg },
    /// A name that a dynamic scope can hold. `env` holds the scope object that has the binding, or `undefined`.
    Dyn { name: Name, env: Reg },
    /// A call as an assignment target. The code that makes this reference throws. Thus a read or a write emits nothing.
    Invalid,
}

struct Fs {
    code: Vec<Instr>,
    /// The largest position in `code` that a jump can have as its target.
    label: usize,
    nums: Vec<f64>,
    bigints: Vec<Rc<crate::bigint::BigInt>>,
    regexps: Vec<crate::builtins::regexp::RegExpData>,
    protos: Vec<Rc<FunctionProto>>,
    upvals: Vec<UpvalDesc>,
    upval_names: Vec<(Name, LKind)>,
    scopes: Vec<Scope>,
    next_reg: Reg,
    max_reg: Reg,
    captured: HashSet<Name>,
    ctl: Vec<Ctl>,
    chain_exits: Vec<Vec<usize>>,
    strict: bool,
    is_arrow: bool,
    is_generator: bool,
    is_async: bool,
    /// The iterator registers of the `for await` loops that are open now.
    async_iters: Vec<Reg>,
    is_derived: bool,
    /// Top level of a script: `let`, `const`, and class go into the global declaration table. `var` and functions go into the global object.
    lex_global: bool,
    var_global: bool,
    completion: Option<Reg>,
    needs_args: bool,
    /// The register that gets the count of the actual arguments at the call (`FunctionProto::argc_reg`).
    argc_reg: Option<Reg>,
    ntemplates: u32,
    /// All variables go into boxes: the function, or a function in it, contains a direct `eval`.
    box_all: bool,
    /// The hidden variable that holds the scope object for the variables that sloppy eval code adds to this function.
    evalvars: Option<Name>,
    /// The index in `scopes` of the scope with the `var` declarations of the body. It is 1 if the parameters have a
    /// scope of their own and the function has a sloppy direct `eval`. If not, it is 0.
    body_scope: usize,
    /// The `EVAL_*` flags for a direct `eval` in this function.
    eflags: u8,
    eval_mode: EvalMode,
    /// The level is a function or strict eval code: it has its own `var` scope.
    fn_top: bool,
    /// Eval code: the block functions that Annex B.3.2.3 does not copy to a `var`.
    no_hoist: Vec<Name>,
    /// Global eval code: for each block function, the register that tells if the `var` was declared.
    annexb_flags: Vec<(Name, Reg)>,
    /// The function declarations in blocks that Annex B.3.2 does not copy to a `var`.
    blocked: Vec<*const Function>,
    /// While the parameters with default values are compiled: the names of all parameters.
    param_scope: Option<Vec<Name>>,
    /// While the parameters with default values are compiled: the names of the parameters that have no value yet.
    param_tdz: Vec<Name>,
    eval_sites: Vec<Rc<EvalSite>>,
    /// The position in the source text of the code that the compiler emits now.
    cur_pos: u32,
    /// The position table: the index of an instruction, and the position of the code from that instruction on.
    positions: Vec<(u32, u32)>,
}

/// What the compiler needs to compile a function at its first call (`FunctionProto::later`).
#[derive(Debug)]
pub struct LaterCode {
    /// The variables of the functions around the function that it can read, in the order of `FunctionProto::upvals`.
    pub(crate) outer: Box<[(Atom, LKind)]>,
    pub(crate) name: Option<Atom>,
    pub(crate) kind: FunctionKind,
    /// The function is a declaration: its name is not a variable of its own.
    pub(crate) is_decl: bool,
    /// The places in the source text (`parser::FunctionAt`).
    pub(crate) start: u32,
    pub(crate) params_at: u32,
    pub(crate) code: std::cell::OnceCell<Rc<FunctionProto>>,
}

impl LaterCode {
    /// The compiled function, if the function had a call.
    pub fn code(&self) -> Option<&Rc<FunctionProto>> {
        self.code.get()
    }

    /// The bytes of the record, without the code.
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<LaterCode>() + std::mem::size_of_val(&self.outer[..])
    }

    pub(crate) fn into_code(self) -> Option<Rc<FunctionProto>> {
        self.code.into_inner()
    }
}

/// A function with less text than this compiles with the code around it: its code is not larger than a `LaterCode`.
pub(crate) const LATER_TEXT: u32 = 40;

/// Compile the function `f`, which has a `LaterCode`. The second call of this function gives the same result.
pub(crate) fn compile_later(heap: &mut Heap, f: &FunctionProto) -> R<Rc<FunctionProto>> {
    let Some(later) = &f.later else { return Err("internal error: the function has its code".into()) };
    if let Some(p) = later.code.get() {
        return Ok(p.clone());
    }
    let at = crate::parser::FunctionAt {
        name: later.name.map(|n| heap.atom_to_rust(n).into()),
        kind: later.kind,
        is_async: f.is_async,
        is_generator: f.is_generator,
        start: later.start,
        params_at: later.params_at,
        end: match later.kind {
            // `FunctionProto::span` of a class constructor is the class.
            FunctionKind::ClassConstructor | FunctionKind::DerivedConstructor => f.origin.source.len() as u32,
            _ => f.span.1,
        },
        strict: f.strict,
        is_module: f.origin.later == Later::Module,
    };
    let tree = parse_again(&f.origin, &at, true)?;
    let names = later.outer.iter().map(|(n, k)| (heap.atom_to_rust(*n).into(), *k)).collect();
    let trusted = std::mem::replace(&mut heap.compile_trusted, f.trusted);
    let mut c = Compiler { heap, funcs: Vec::new(), eval_site: None, dyn_depth: 0, origin: f.origin.clone(), argc_read: false, outer: None, called: std::ptr::null() };
    // The level around the function. Each name that is not in `outer` is a global name.
    let around = c.new_fs(HashSet::new(), true);
    c.funcs.push(around);
    c.outer = Some(OuterVars { names, boxes: f.upvals.to_vec() });
    c.called = Rc::as_ptr(&tree);
    let r = complete(c.function(&tree, None, later.is_decl));
    let around = c.funcs.swap_remove(0);
    heap.compile_trusted = trusted;
    r?;
    let mut p = around.protos.into_iter().next().unwrap();
    if let Some(p) = Rc::get_mut(&mut p) {
        // The name can come from the place of the function, and the text of a class constructor is the class.
        p.name = f.name;
        p.span = f.span;
    }
    debug_assert!(p.upvals.len() == f.upvals.len() && p.length == f.length);
    Ok(later.code.get_or_init(|| p).clone())
}

/// The steps that the first call of `f` adds to the count of the steps, for its parse and its compile: one for each
/// byte of its text. A script with functions in functions can make this work much larger than its own text.
pub(crate) fn later_steps(f: &FunctionProto) -> u64 {
    match f.origin.later {
        Later::Script | Later::Module => (f.span.1 - f.span.0) as u64,
        _ => 0,
    }
}

/// Parse a function again (`parser::parse_function_at`). The first parse of a text of the host skipped the bodies of
/// the inner functions, so it did not find a syntax error in them: the test of the host that calls
/// `parser::check_skipped_bodies` finds it. The first parse of a text of a script read all of it. Thus an error is a
/// limit of the nesting (the stack is low), or an error of the host.
fn parse_again(origin: &crate::bytecode::Origin, at: &crate::parser::FunctionAt, skip_bodies: bool) -> R<Rc<Function>> {
    let regexps = (origin.later != Later::Host).then_some(&origin.regexps[..]);
    match crate::parser::parse_function_at(&origin.source, at, skip_bodies, regexps) {
        Ok(tree) => Ok(tree),
        // The parser gives these two messages for its limits of the stack (`Parser::enter`, `Parser::check_chain`).
        // The text parsed on a stack with room, so one of them here says that the stack is low.
        Err(crate::parser::ParseError::Syntax { message, pos, .. }) if message != TOO_DEEP && message != crate::parser::TOO_LONG => {
            Err(format!("internal error: a syntax error in the second parse at {pos}: {message}"))
        }
        Err(_) => Err(TOO_DEEP.into()),
    }
}

pub struct Compiler<'h> {
    heap: &'h mut Heap,
    funcs: Vec<Fs>,
    /// The call site, when the program is the code of a direct `eval`.
    eval_site: Option<Rc<EvalSite>>,
    /// The number of dynamic scopes that are open now. When it is 0, each name has a static location.
    dyn_depth: u32,
    /// Where the source text is in its file. `Heap::origin` gives the values.
    origin: Rc<crate::bytecode::Origin>,
    /// A read of `arguments.length` resolves `arguments` now: a variable of the kind `LKind::ArgCount` is permitted.
    argc_read: bool,
    /// The variables of the functions around the function that `compile_later` compiles. The state of the function
    /// takes them.
    outer: Option<OuterVars>,
    /// A function that compiles at once: the function that `compile_later` compiles, or the function expression that
    /// the code calls where it is (`(function () { ... })()`), because a later compile parses it again.
    called: *const Function,
}

/// The variables of the functions around a function: the names and the kinds, and where the closure gets each box.
#[derive(Default)]
struct OuterVars {
    names: Vec<(Name, LKind)>,
    boxes: Vec<UpvalDesc>,
}

/// Compile a program into one function. With `is_eval`, the top-level `let` and `const` are local.
pub fn compile_program(heap: &mut Heap, program: &Program, source: SourceText, is_eval: bool, later: Later) -> R<Rc<FunctionProto>> {
    let origin = heap.new_origin(source, later, &program.regexps);
    let mut c = Compiler { heap, funcs: Vec::new(), eval_site: None, dyn_depth: 0, origin, argc_read: false, outer: None, called: std::ptr::null() };
    complete(c.program(program, is_eval))
}

/// How a top-level binding of a module starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModuleBinding {
    /// An import of a name. The linker gives the box of the other module.
    Import,
    /// `var` and function declarations. The box starts with `undefined`.
    Var,
    /// `let`, `const`, classes, and `import * as ns`. The box starts as "not initialized".
    Lexical,
}

/// The compiled form of a module.
///
/// All top-level bindings of a module are in boxes. The two functions get the boxes as upvalues,
/// in the order of `bindings`. Thus an import is an upvalue that points at the box of the exporter.
pub struct CompiledModule {
    pub bindings: Vec<(Name, ModuleBinding)>,
    /// Creates the top-level function declarations. The linker calls it before any module runs.
    pub init: Rc<FunctionProto>,
    /// The body. It is an async function if the module has a top-level `await`.
    pub body: Rc<FunctionProto>,
}

/// Compile a module. `heap.referrer` must hold the name of the module.
pub fn compile_module(heap: &mut Heap, module: &Module, source: SourceText) -> R<CompiledModule> {
    let origin = heap.new_origin(source, Later::Module, &module.program.regexps);
    let mut c = Compiler { heap, funcs: Vec::new(), eval_site: None, dyn_depth: 0, origin, argc_read: false, outer: None, called: std::ptr::null() };
    complete(c.module(module))
}

/// Compile the code of a direct `eval` against the scope chain of its call site.
pub fn compile_eval(heap: &mut Heap, program: &Program, source: SourceText, site: &Rc<EvalSite>) -> R<Rc<FunctionProto>> {
    let dyn_depth = site.chain.iter().filter(|i| matches!(i, ChainItem::Dyn(..))).count() as u32;
    // The variables around the code can be in objects of the call site.
    let origin = heap.new_origin(source, Later::Never, &[]);
    let mut c = Compiler { heap, funcs: Vec::new(), eval_site: Some(site.clone()), dyn_depth, origin, argc_read: false, outer: None, called: std::ptr::null() };
    complete(c.program(program, true))
}

/// The result of the compiler is correct only if no reader of the tree stopped at the stack guard.
fn complete<T>(r: R<T>) -> R<T> {
    if scope::take_too_deep() {
        return Err(TOO_DEEP.into());
    }
    r
}

/// A use of `arguments` other than `arguments.length` found a variable of the kind `LKind::ArgCount`.
/// `scope::arguments_only_length` and the compiler do not agree about the forms of a read.
const ARGC_ERROR: &str = "internal error: `arguments` holds the count of the arguments";

/// The name of the rest parameter of the default constructor of a derived class.
const DEFAULT_CTOR_ARGS: &str = "%args";

fn is_simple(e: &Expr) -> bool {
    matches!(e, Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Ident(_) | Expr::This)
}

/// The value of a number literal that is an int.
fn int_literal(e: &Expr) -> Option<i32> {
    match e {
        Expr::Num(n) if (*n as i32) as f64 == *n && (*n != 0.0 || n.is_sign_positive()) => Some(*n as i32),
        _ => None,
    }
}

/// This expression writes the destination register only in the last instruction.
fn writes_dst_last(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Binary { .. } | Expr::Function(_) | Expr::Unary { .. }
    )
}

fn is_anon_fn(e: &Expr) -> bool {
    match e {
        Expr::Function(f) => f.name.is_none(),
        Expr::Class(c) => c.name.is_none(),
        _ => false,
    }
}

/// A chain of binary operators while the compiler reads it (`Compiler::binary_chain`).
struct OpChain<'e> {
    /// The links in the order of the evaluation: the operator and the right side.
    links: Vec<(BinaryOp, &'e Expr)>,
    /// The left side of the first link.
    first: &'e Expr,
    dst: Reg,
    /// The value of the links before the current link.
    acc: Reg,
    /// The current link.
    i: usize,
    /// The state of the current link while its right side compiles.
    wait: Option<OpWait>,
}

impl OpChain<'_> {
    /// The register that the current link writes.
    fn out(&self) -> Reg {
        if self.i + 1 == self.links.len() {
            self.dst
        } else {
            self.acc
        }
    }
}

/// A link of a chain of binary operators whose right side compiles.
struct OpWait {
    /// The registers to release after the link.
    link_mark: Reg,
    /// The left side.
    a: Reg,
    /// The right side.
    b: Reg,
    /// The registers to release after the right side.
    expr_mark: Reg,
}

/// The code of an assignment after its value (`Compiler::assign_end`). `t` holds the value.
enum AssignEnd<'e> {
    /// `name = value`, where a dynamic scope can hold `name`. `env` holds the scope object or `undefined`.
    Dyn { name: &'e Name, env: Reg, t: Reg },
    /// The value is in the register of the variable. It is also the end of `name op= value` for a local variable.
    Local { reg: Reg },
    /// `name = value` in strict code. `had` tells if the global binding existed before the value.
    Global { name: &'e Name, t: Reg, had: Reg },
    /// `name = value`.
    Var { name: &'e Name, t: Reg },
    /// `(name) = value`.
    ParenVar { name: &'e Name, r: Ref, had: Option<Reg>, t: Reg },
    /// The other targets that are expressions (`a.b = value`). It is also the end of `a.b op= 1`.
    Ref { r: Ref, t: Reg },
    /// A destructuring pattern.
    Pattern { pat: &'e Pattern, t: Reg },
    /// `name op= value` for a plain local variable. `a` holds the old value, and `b` gets the value.
    LocalOp { op: BinaryOp, reg: Reg, a: Reg, b: Reg },
    /// `target op= value`. `a` holds the old value, and `b` gets the value.
    RefOp { op: BinaryOp, r: Ref, a: Reg, b: Reg },
    /// `target &&= value`, `||=`, and `??=`. `jump` skips the value and the write.
    Logical { r: Ref, a: Reg, jump: usize },
}

/// The state of the compile of one class body (`Compiler::class_inner`).
struct ClassBuild {
    ctor: Reg,
    proto: Reg,
    /// The array of the records of the decorated elements.
    elements: Option<Reg>,
    /// The field list. Its entries are triples: kind, key, value. Kinds: 0 public field, 1 private field,
    /// 2 private method, 3 private getter, 4 private setter. Private methods come first. Kinds 6 and 7 are for
    /// decorators (`builtins::decorators::FIELD_SLOT`, `METHOD_INITIALIZERS`).
    fields: Option<Reg>,
    /// Static fields and static blocks, in source order.
    statics: Vec<StaticElement>,
    /// For the static field of an accessor (the index in `statics`): the register of the key that gives its
    /// name to an anonymous function.
    static_names: Vec<(usize, Option<Reg>)>,
    /// The functions of decorated private methods stay in registers until the record is made: the index of the
    /// member, the kind, the register.
    kept: Vec<(usize, u8, Reg)>,
}

/// A static field or a static block (`ClassBuild::statics`).
struct StaticElement {
    /// The register of the key. `None` for a block.
    key: Option<Reg>,
    /// The index of the function.
    func: Option<u32>,
    /// The value gets the name of the key at run time.
    late_name: bool,
    /// The key is a private name.
    private: bool,
    /// The slot of the decorators (`Compiler::field_slot`).
    slot: Option<Reg>,
}

/// The constructor of a class that has no constructor in its source.
#[inline(never)]
fn default_constructor(c: &Class) -> Function {
    let derived = c.super_class.is_some();
    // The name cannot occur in source text. `args_array` passes this array on without an iteration.
    let args: Name = DEFAULT_CTOR_ARGS.into();
    Function {
        name: None,
        kind: if derived { FunctionKind::DerivedConstructor } else { FunctionKind::ClassConstructor },
        is_async: false,
        is_generator: false,
        params: Vec::new(),
        rest: if derived { Some(Pattern::Ident(args.clone())) } else { None },
        body: if derived { vec![Stmt::Expr(Expr::SuperCall(vec![Arg::Spread(Expr::Ident(args))]))] } else { Vec::new() },
        strict: true,
        simple_params: !derived,
        has_direct_eval: false,
        uses_arguments: false,
        uses_this: true,
        span: c.span,
        params_at: NO_PARENS,
        names: Default::default(),
        body_skipped: false,
    }
}

fn pattern_names(p: &Pattern, out: &mut Vec<Name>) {
    if scope::too_deep() {
        return;
    }
    match p {
        Pattern::Ident(n) => out.push(n.clone()),
        Pattern::Expr(_) => {}
        Pattern::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                pattern_names(&e.target, out);
            }
            if let Some(r) = rest {
                pattern_names(r, out);
            }
        }
        Pattern::Object { props, rest } => {
            for p in props {
                pattern_names(&p.target, out);
            }
            if let Some(r) = rest {
                pattern_names(r, out);
            }
        }
    }
}

fn lkind(kind: VarKind) -> LKind {
    if kind.is_const() {
        LKind::Const
    } else {
        LKind::Let
    }
}

/// Does the statement list contain a `using` declaration directly? The value is true if one of them is `await using`.
fn using_in(stmts: &[Stmt]) -> Option<bool> {
    let mut found = None;
    for s in stmts {
        if let Stmt::VarDecl(d) = s {
            if d.kind.is_using() {
                found = Some(found == Some(true) || d.kind == VarKind::AwaitUsing);
            }
        }
    }
    found
}

fn as_function_decl(s: &Stmt) -> Option<&Rc<Function>> {
    if scope::too_deep() {
        return None;
    }
    match s {
        Stmt::Function(f) => Some(f),
        Stmt::Labeled { body, .. } => as_function_decl(body),
        _ => None,
    }
}

impl<'h> Compiler<'h> {
    fn fs(&mut self) -> &mut Fs {
        self.funcs.last_mut().unwrap()
    }

    fn new_fs(&self, captured: HashSet<Name>, strict: bool) -> Fs {
        Fs {
            code: Vec::new(),
            nums: Vec::new(),
            bigints: Vec::new(),
            regexps: Vec::new(),
            protos: Vec::new(),
            upvals: Vec::new(),
            upval_names: Vec::new(),
            scopes: vec![Scope { locals: Vec::new(), mark: 0, in_switch: false, dyn_var: None }],
            next_reg: 0,
            max_reg: 0,
            captured,
            ctl: Vec::new(),
            chain_exits: Vec::new(),
            strict,
            is_arrow: false,
            is_generator: false,
            is_async: false,
            async_iters: Vec::new(),
            is_derived: false,
            lex_global: false,
            var_global: false,
            completion: None,
            needs_args: false,
            argc_reg: None,
            ntemplates: 0,
            box_all: false,
            evalvars: None,
            body_scope: 0,
            eflags: 0,
            eval_mode: EvalMode::None,
            fn_top: false,
            no_hoist: Vec::new(),
            annexb_flags: Vec::new(),
            blocked: Vec::new(),
            param_scope: None,
            param_tdz: Vec::new(),
            eval_sites: Vec::new(),
            label: 0,
            cur_pos: 0,
            positions: Vec::new(),
        }
    }

    // ---- Emit instructions ----

    fn emit(&mut self, i: Instr) -> usize {
        let fs = self.fs();
        let at = fs.code.len();
        match fs.positions.last_mut() {
            Some((_, pos)) if *pos == fs.cur_pos => {}
            // A removed instruction can put two entries at one index: the last position is the correct one.
            Some((pc, pos)) if *pc >= at as u32 => *pos = fs.cur_pos,
            _ => fs.positions.push((at as u32, fs.cur_pos)),
        }
        fs.code.push(i);
        at
    }
    /// The code that follows comes from the source text at `pos`.
    fn at(&mut self, pos: u32) {
        self.fs().cur_pos = pos;
    }
    fn here(&mut self) -> usize {
        let fs = self.fs();
        fs.label = fs.code.len();
        fs.code.len()
    }
    fn patch(&mut self, at: usize, to: usize) {
        let fs = self.fs();
        fs.label = fs.label.max(to);
        let to = to as u32;
        match &mut self.fs().code[at] {
            Instr::Jmp { target }
            | Instr::JmpTrue { target, .. }
            | Instr::JmpFalse { target, .. }
            | Instr::CmpJmpFalse { target, .. }
            | Instr::CmpJmpFalseI { target, .. }
            | Instr::JmpNullish { target, .. }
            | Instr::JmpNotUndef { target, .. }
            | Instr::JmpResumeNext { target, .. }
            | Instr::PushHandler { target, .. } => *target = to,
            Instr::ForInNext { done, .. } | Instr::IterNext { done, .. } | Instr::IterUnpack { done, .. } => *done = to,
            Instr::IterCloseAsyncStart { skip, .. } => *skip = to,
            Instr::DisposeStep { done, .. } => *done = to,
            Instr::DynHas { found, .. } | Instr::WithHas { found, .. } => *found = to,
            other => unreachable!("patched instruction is not a jump: {other:?}"),
        }
    }
    fn patch_here(&mut self, at: usize) {
        let h = self.here();
        self.patch(at, h);
    }
    fn jmp(&mut self) -> usize {
        self.emit(Instr::Jmp { target: 0 })
    }
    fn jmp_to(&mut self, to: usize) {
        self.emit(Instr::Jmp { target: to as u32 });
    }
    fn atom(&mut self, s: &str) -> Atom {
        self.heap.atom(s)
    }
    fn throw_error(&mut self, kind: ErrKind, msg: &str) {
        let msg = self.atom(msg);
        self.emit(Instr::ThrowError { kind, msg });
    }

    // ---- Registers ----

    fn alloc(&mut self) -> R<Reg> {
        let fs = self.fs();
        if fs.next_reg >= u16::MAX - 8 {
            return Err("a function uses more than 65000 registers".into());
        }
        let r = fs.next_reg;
        fs.next_reg += 1;
        if fs.next_reg > fs.max_reg {
            fs.max_reg = fs.next_reg;
        }
        Ok(r)
    }
    fn mark(&mut self) -> Reg {
        self.fs().next_reg
    }
    fn release(&mut self, mark: Reg) {
        self.fs().next_reg = mark;
    }

    // ---- Scopes and variables ----

    fn push_scope(&mut self) {
        let mark = self.mark();
        self.fs().scopes.push(Scope { locals: Vec::new(), mark, in_switch: false, dyn_var: None });
    }
    fn pop_scope(&mut self) {
        let s = self.fs().scopes.pop().unwrap();
        self.release(s.mark);
    }

    /// Declare a local variable: allocate a register. Do not emit an initialization instruction.
    fn declare(&mut self, name: &Name, kind: LKind) -> R<(Reg, bool)> {
        let reg = self.alloc()?;
        Ok(self.declare_at(name, kind, reg))
    }
    fn declare_at(&mut self, name: &Name, kind: LKind, reg: Reg) -> (Reg, bool) {
        let fs = self.fs();
        let boxed = fs.box_all || fs.captured.contains(name);
        let ready = !kind.tdz();
        fs.scopes.last_mut().unwrap().locals.push(Local { name: name.clone(), reg, boxed, kind, ready });
        (reg, boxed)
    }
    /// Declare and initialize to `undefined` (a hole when `empty` is true).
    fn declare_init(&mut self, name: &Name, kind: LKind, empty: bool) -> R<Reg> {
        let (reg, boxed) = self.declare(name, kind)?;
        self.emit(if empty { Instr::LoadEmpty { dst: reg } } else { Instr::LoadUndef { dst: reg } });
        if boxed {
            self.emit(Instr::MakeBox { reg });
        }
        Ok(reg)
    }
    /// Declare a hidden variable in the current scope for the value in `reg`. The variable is always in a box.
    fn declare_hidden(&mut self, prefix: &str, reg: Reg) -> Name {
        let name: Name = format!("{prefix}{}", NEXT_DYN_ID.fetch_add(1, Ordering::Relaxed)).into();
        self.emit(Instr::MakeBox { reg });
        self.fs().scopes.last_mut().unwrap().locals.push(Local { name: name.clone(), reg, boxed: true, kind: LKind::Var, ready: true });
        name
    }

    // ---- Dynamic scopes ----

    /// The dynamic scopes that a lookup of `name` crosses before it gets to the static binding, innermost first.
    /// Each item is the hidden variable that holds the scope object, and "it is a `with` object".
    fn dyn_scopes(&self, name: &str) -> Vec<(Name, bool)> {
        let mut out = Vec::new();
        if self.dyn_depth == 0 || name.starts_with('%') || name.starts_with('#') {
            return out;
        }
        for fs in self.funcs.iter().rev() {
            for (si, s) in fs.scopes.iter().enumerate().rev() {
                if let Some(l) = s.locals.iter().rev().find(|l| &*l.name == name) {
                    // The name of a function expression is outside the `var` scope of the function.
                    if si == 0 && l.kind == LKind::FuncName {
                        if let Some(v) = &fs.evalvars {
                            out.push((v.clone(), false));
                        }
                    }
                    return out;
                }
                out.extend(s.dyn_var.clone());
            }
            if let Some(v) = &fs.evalvars {
                out.push((v.clone(), false));
            }
        }
        if let Some(site) = &self.eval_site {
            for item in &site.chain {
                match item {
                    ChainItem::Name(n, _) if &**n == name => return out,
                    ChainItem::Dyn(v, with) => out.push((v.clone(), *with)),
                    _ => {}
                }
            }
        }
        out
    }

    /// Emit the search of the dynamic scopes for `name`. After it, the result register `env` holds the scope object
    /// that has the binding, or `undefined`. `env+1` holds the `this` value for a call.
    fn dyn_resolve(&mut self, name: &str, dyns: &[(Name, bool)]) -> R<Reg> {
        let env = self.alloc()?;
        let this = self.alloc()?;
        self.emit(Instr::LoadUndef { dst: env });
        self.emit(Instr::LoadUndef { dst: this });
        let atom = self.atom(name);
        let m = self.mark();
        let t = self.alloc()?;
        let mut found = Vec::new();
        for (var, with) in dyns {
            // `t` is `env+2`: the instruction reads the scope object there.
            self.load_raw(var, t)?;
            found.push(self.emit(if *with { Instr::WithHas { env, name: atom, found: 0 } } else { Instr::DynHas { env, name: atom, found: 0 } }));
        }
        for j in found {
            self.patch_here(j);
        }
        self.release(m);
        Ok(env)
    }

    /// Read `name` after `dyn_resolve`.
    fn dyn_get(&mut self, name: &str, env: Reg, dst: Reg) -> R<()> {
        let j = self.emit(Instr::JmpNotUndef { src: env, target: 0 });
        self.load_var_static(name, dst)?;
        let end = self.jmp();
        self.patch_here(j);
        let atom = self.atom(name);
        self.emit(Instr::DynGet { dst, env, name: atom });
        self.patch_here(end);
        Ok(())
    }

    /// Write `name` after `dyn_resolve`.
    fn dyn_set(&mut self, name: &str, env: Reg, src: Reg) -> R<()> {
        let j = self.emit(Instr::JmpNotUndef { src: env, target: 0 });
        self.store_var_static(name, src)?;
        let end = self.jmp();
        self.patch_here(j);
        let atom = self.atom(name);
        self.emit(Instr::DynSet { env, name: atom, src });
        self.patch_here(end);
        Ok(())
    }

    /// The description of the scope chain at a direct `eval` call. Return its index in `eval_sites` of the function.
    fn eval_site(&mut self) -> R<u32> {
        let mut chain = Vec::new();
        let mut seen: HashSet<Name> = HashSet::new();
        for fs in self.funcs.iter().rev() {
            let mut func_name = None;
            for n in fs.param_scope.iter().flatten() {
                chain.push(ChainItem::Blocked(n.clone()));
            }
            for (si, s) in fs.scopes.iter().enumerate().rev() {
                for l in s.locals.iter().rev() {
                    if !seen.insert(l.name.clone()) {
                        continue;
                    }
                    if si == 0 && l.kind == LKind::FuncName {
                        func_name = Some(l.name.clone());
                    } else {
                        chain.push(ChainItem::Name(l.name.clone(), l.kind));
                    }
                }
                if let Some((v, with)) = &s.dyn_var {
                    chain.push(ChainItem::Dyn(v.clone(), *with));
                    if !with {
                        chain.push(ChainItem::FnTop);
                    }
                }
            }
            if let Some(v) = &fs.evalvars {
                chain.push(ChainItem::Dyn(v.clone(), false));
            }
            if let Some(n) = func_name {
                chain.push(ChainItem::Name(n, LKind::FuncName));
            }
            if fs.fn_top {
                chain.push(ChainItem::FnTop);
            }
        }
        if let Some(site) = &self.eval_site {
            for item in &site.chain {
                match item {
                    ChainItem::Name(n, _) => {
                        if seen.insert(n.clone()) {
                            chain.push(item.clone());
                        }
                    }
                    _ => chain.push(item.clone()),
                }
            }
        }
        let mut captures = Vec::new();
        let mut private_names = Vec::new();
        for item in &chain {
            let ChainItem::Name(n, _) = item else { continue };
            captures.push(match self.resolve(n)? {
                Loc::Box { reg, .. } => UpvalDesc { from_local: true, index: reg },
                Loc::Upval { idx, .. } => UpvalDesc { from_local: false, index: idx },
                _ => return Err(format!("internal error: variable {n} is visible to eval but is not boxed")),
            });
            if let Some(p) = n.strip_prefix('#') {
                private_names.push(p.to_string());
            }
        }
        let fs = self.fs();
        let site = EvalSite { chain, captures, strict: fs.strict, flags: fs.eflags, private_names };
        fs.eval_sites.push(Rc::new(site));
        Ok((fs.eval_sites.len() - 1) as u32)
    }

    /// What a `var name` of sloppy eval code finds in the scope chain of the call.
    fn eval_var_target(&self, name: &str) -> VarTarget {
        let Some(site) = &self.eval_site else { return VarTarget::New };
        for item in &site.chain {
            match item {
                ChainItem::Name(n, k) if &**n == name => match k {
                    LKind::Let | LKind::Const | LKind::Func => return VarTarget::Conflict,
                    LKind::Var => return VarTarget::Static,
                    LKind::Catch | LKind::FuncName | LKind::ArgCount => {}
                },
                ChainItem::Blocked(n) if &**n == name => return VarTarget::Conflict,
                ChainItem::FnTop => return VarTarget::New,
                _ => {}
            }
        }
        VarTarget::New
    }

    /// Annex B.3.2.3: a binding in a scope between the eval code and the `var` scope stops the copy of a block function.
    fn eval_binding_between(&self, name: &str) -> bool {
        let Some(site) = &self.eval_site else { return false };
        for item in &site.chain {
            match item {
                ChainItem::Name(n, k) if &**n == name => match k {
                    LKind::Let | LKind::Const | LKind::Func | LKind::Catch => return true,
                    LKind::Var => return false,
                    LKind::FuncName | LKind::ArgCount => {}
                },
                ChainItem::Blocked(n) if &**n == name => return true,
                ChainItem::FnTop => return false,
                _ => {}
            }
        }
        false
    }

    /// Sloppy eval code in a function: write the variable `name` of the function directly.
    fn eval_var_store(&mut self, name: &Name, src: Reg) -> R<()> {
        let EvalMode::Function(var) = self.fs().eval_mode.clone() else { return Err("internal error: not eval code in a function".into()) };
        if self.eval_var_target(name) == VarTarget::Static {
            let Some(idx) = self.fs().upval_names.iter().position(|(n, _)| n == name) else {
                return Err("internal error: variable of eval code is not found".into());
            };
            self.emit(Instr::SetUpval { idx: idx as u16, src });
        } else {
            let m = self.mark();
            let t = self.alloc()?;
            self.load_raw(&var, t)?;
            let atom = self.atom(name);
            self.emit(Instr::SetEvalVar { obj: t, name: atom, src });
            self.release(m);
        }
        Ok(())
    }

    /// The declarations of eval code (EvalDeclarationInstantiation). `vars` and `block_funcs` come from `scope::var_names`.
    fn eval_declarations(&mut self, body: &[Stmt], vars: &[Name], block_funcs: &[Name]) -> R<()> {
        let mode = self.fs().eval_mode.clone();
        if mode == EvalMode::Local {
            for v in vars {
                self.declare_init(v, LKind::Var, false)?;
            }
            return Ok(());
        }
        let mut fn_names: Vec<Name> = Vec::new();
        for s in body {
            if let Some(f) = as_function_decl(s) {
                let n = f.name.clone().unwrap();
                if !fn_names.contains(&n) {
                    fn_names.push(n);
                }
            }
        }
        for v in vars.iter().chain(&fn_names) {
            if self.eval_var_target(v) == VarTarget::Conflict {
                self.throw_error(ErrKind::Syntax, &format!("Identifier '{v}' has already been declared"));
                return Ok(());
            }
        }
        let mut hoist: Vec<Name> = Vec::new();
        for f in block_funcs {
            if self.eval_binding_between(f) {
                self.fs().no_hoist.push(f.clone());
            } else {
                hoist.push(f.clone());
            }
        }
        match mode {
            EvalMode::Global => {
                for v in vars.iter().chain(&fn_names) {
                    let name = self.atom(v);
                    self.emit(Instr::EvalGlobalCheck { name, kind: 0 });
                }
                for f in &fn_names {
                    let name = self.atom(f);
                    self.emit(Instr::EvalGlobalCheck { name, kind: 1 });
                }
                for v in vars {
                    if !fn_names.contains(v) {
                        let name = self.atom(v);
                        self.emit(Instr::EvalGlobalCheck { name, kind: 2 });
                    }
                }
                for f in &hoist {
                    let flag = self.alloc()?;
                    let name = self.atom(f);
                    self.emit(Instr::EvalGlobalAnnexB { name, flag });
                    self.fs().annexb_flags.push((f.clone(), flag));
                }
                for v in vars {
                    let name = self.atom(v);
                    self.emit(Instr::DeclEvalGlobalVar { name });
                }
            }
            EvalMode::Function(var) => {
                let m = self.mark();
                let t = self.alloc()?;
                self.load_raw(&var, t)?;
                for v in vars.iter().chain(&fn_names).chain(&hoist) {
                    if self.eval_var_target(v) == VarTarget::New {
                        let name = self.atom(v);
                        self.emit(Instr::DeclEvalVar { obj: t, name });
                    }
                }
                self.release(m);
            }
            _ => {}
        }
        Ok(())
    }

    fn find_in_scope(&self, level: usize, scope: usize, name: &str) -> Option<&Local> {
        self.funcs[level].scopes[scope].locals.iter().rev().find(|l| &*l.name == name)
    }
    fn find_local(&self, level: usize, name: &str) -> Option<&Local> {
        (0..self.funcs[level].scopes.len()).rev().find_map(|s| self.find_in_scope(level, s, name))
    }
    fn mark_ready(&mut self, name: &str) {
        let fs = self.fs();
        for s in fs.scopes.iter_mut().rev() {
            let in_switch = s.in_switch;
            if let Some(l) = s.locals.iter_mut().rev().find(|l| &*l.name == name) {
                if !in_switch {
                    l.ready = true;
                }
                return;
            }
        }
    }

    fn resolve(&mut self, name: &str) -> R<Loc> {
        let top = self.funcs.len() - 1;
        self.resolve_in(top, name)
    }
    fn resolve_in(&mut self, level: usize, name: &str) -> R<Loc> {
        if let Some(l) = self.find_local(level, name) {
            if l.kind == LKind::ArgCount && !self.argc_read {
                return Err(ARGC_ERROR.into());
            }
            return Ok(if l.boxed { Loc::Box { reg: l.reg, kind: l.kind } } else { Loc::Reg { reg: l.reg, kind: l.kind, ready: l.ready } });
        }
        if let Some(i) = self.funcs[level].upval_names.iter().position(|(n, _)| &**n == name) {
            if self.funcs[level].upval_names[i].1 == LKind::ArgCount && !self.argc_read {
                return Err(ARGC_ERROR.into());
            }
            return Ok(Loc::Upval { idx: i as u16, kind: self.funcs[level].upval_names[i].1 });
        }
        if level == 0 {
            return Ok(Loc::Global);
        }
        let (desc, kind) = match self.resolve_in(level - 1, name)? {
            Loc::Global => return Ok(Loc::Global),
            Loc::Reg { .. } => return Err(format!("internal error: variable {name} is used by an inner function but is not boxed")),
            Loc::Box { reg, kind } => (UpvalDesc { from_local: true, index: reg }, kind),
            Loc::Upval { idx, kind } => (UpvalDesc { from_local: false, index: idx }, kind),
        };
        let f = &mut self.funcs[level];
        f.upvals.push(desc);
        f.upval_names.push((name.into(), kind));
        Ok(Loc::Upval { idx: (f.upvals.len() - 1) as u16, kind })
    }

    /// `arguments` resolves to a variable of the kind `LKind::ArgCount`.
    fn arguments_is_count(&mut self) -> R<bool> {
        if !self.dyn_scopes("arguments").is_empty() {
            return Ok(false);
        }
        self.argc_read = true;
        let loc = self.resolve("arguments");
        self.argc_read = false;
        Ok(matches!(loc?, Loc::Reg { kind: LKind::ArgCount, .. } | Loc::Box { kind: LKind::ArgCount, .. } | Loc::Upval { kind: LKind::ArgCount, .. }))
    }

    /// Read a variable. Do not check "not initialized yet".
    fn load_raw(&mut self, name: &str, dst: Reg) -> R<Loc> {
        let loc = self.resolve(name)?;
        match loc {
            Loc::Reg { reg, .. } => {
                if reg != dst {
                    self.emit(Instr::Move { dst, src: reg });
                }
            }
            Loc::Box { reg, .. } => {
                self.emit(Instr::GetBox { dst, boxr: reg });
            }
            Loc::Upval { idx, .. } => {
                self.emit(Instr::GetUpval { dst, idx });
            }
            Loc::Global => {
                let name = self.atom(name);
                self.emit(Instr::GetGlobal { dst, name, ic: 0 });
            }
        }
        Ok(loc)
    }

    fn load_var(&mut self, name: &str, dst: Reg) -> R<()> {
        let dyns = self.dyn_scopes(name);
        if dyns.is_empty() {
            return self.load_var_static(name, dst);
        }
        let m = self.mark();
        let env = self.dyn_resolve(name, &dyns)?;
        self.dyn_get(name, env, dst)?;
        self.release(m);
        Ok(())
    }

    /// A default value reads or writes a parameter that has no value yet: throw ReferenceError.
    fn param_tdz(&mut self, name: &str) -> bool {
        if !self.fs().param_tdz.iter().any(|n| &**n == name) {
            return false;
        }
        self.throw_error(ErrKind::Reference, &format!("Cannot access '{name}' before initialization"));
        true
    }

    /// Read a variable at its static location.
    fn load_var_static(&mut self, name: &str, dst: Reg) -> R<()> {
        if self.param_tdz(name) {
            return Ok(());
        }
        let loc = self.load_raw(name, dst)?;
        let check = match loc {
            Loc::Reg { kind, ready, .. } => kind.tdz() && !ready,
            Loc::Box { kind, .. } | Loc::Upval { kind, .. } => kind.tdz(),
            Loc::Global => false,
        };
        if check {
            let name = self.atom(name);
            self.emit(Instr::CheckTdz { src: dst, name });
        }
        Ok(())
    }

    fn store_var(&mut self, name: &str, src: Reg) -> R<()> {
        let dyns = self.dyn_scopes(name);
        if dyns.is_empty() {
            return self.store_var_static(name, src);
        }
        let m = self.mark();
        let env = self.dyn_resolve(name, &dyns)?;
        self.dyn_set(name, env, src)?;
        self.release(m);
        Ok(())
    }

    /// Write a variable at its static location.
    fn store_var_static(&mut self, name: &str, src: Reg) -> R<()> {
        if self.param_tdz(name) {
            return Ok(());
        }
        let loc = self.resolve(name)?;
        let kind = match loc {
            Loc::Reg { kind, .. } | Loc::Box { kind, .. } | Loc::Upval { kind, .. } => kind,
            Loc::Global => {
                let name = self.atom(name);
                self.emit(Instr::SetGlobal { name, src, ic: 0 });
                return Ok(());
            }
        };
        if kind == LKind::FuncName {
            if self.fs().strict {
                self.throw_error(ErrKind::Type, "Assignment to constant variable.");
            }
            return Ok(());
        }
        let ready = matches!(loc, Loc::Reg { ready: true, .. });
        if kind.tdz() && !ready {
            let m = self.mark();
            let t = self.alloc()?;
            self.load_var_static(name, t)?;
            self.release(m);
        }
        if kind == LKind::Const {
            self.throw_error(ErrKind::Type, "Assignment to constant variable.");
            return Ok(());
        }
        match loc {
            Loc::Reg { reg, .. } => {
                if reg != src {
                    self.emit(Instr::Move { dst: reg, src });
                }
            }
            Loc::Box { reg, .. } => {
                self.emit(Instr::SetBox { boxr: reg, src });
            }
            Loc::Upval { idx, .. } => {
                self.emit(Instr::SetUpval { idx, src });
            }
            Loc::Global => unreachable!(),
        }
        Ok(())
    }

    /// Initialize a lexical binding (`let`, `const`, class).
    fn init_lexical(&mut self, name: &str, src: Reg) -> R<()> {
        let top = self.funcs.len() - 1;
        match self.find_local(top, name).map(|l| (l.reg, l.boxed)) {
            Some((reg, boxed)) => {
                if boxed {
                    self.emit(Instr::SetBox { boxr: reg, src });
                } else if reg != src {
                    self.emit(Instr::Move { dst: reg, src });
                }
                self.mark_ready(name);
            }
            None => {
                // A top-level binding of a module is an upvalue of the module function.
                if let Some(idx) = self.funcs[top].upval_names.iter().position(|(n, _)| &**n == name) {
                    self.emit(Instr::SetUpval { idx: idx as u16, src });
                    return Ok(());
                }
                let name = self.atom(name);
                self.emit(Instr::InitGlobalLex { name, src });
            }
        }
        Ok(())
    }

    fn bind_name(&mut self, name: &str, src: Reg, mode: Bind) -> R<()> {
        match mode {
            Bind::Assign => self.store_var(name, src),
            Bind::Lex => self.init_lexical(name, src),
            Bind::Param => {
                self.fs().param_tdz.retain(|n| &**n != name);
                self.store_var(name, src)
            }
        }
    }

    // ---- Programs and functions ----

    fn program(&mut self, p: &Program, is_eval: bool) -> R<Rc<FunctionProto>> {
        let captured = scope::captured_names_in(&p.body);
        let mut fs = self.new_fs(captured, p.strict);
        fs.box_all = fs.captured.contains(scope::EVAL_ANY);
        let mut mode = match (is_eval, p.strict) {
            (false, _) => EvalMode::None,
            (true, true) => EvalMode::Local,
            (true, false) => EvalMode::Global,
        };
        let site = self.eval_site.clone();
        if let Some(site) = &site {
            // The boxes of the scope chain are the upvalues of the eval code.
            for item in &site.chain {
                if let ChainItem::Name(n, k) = item {
                    fs.upval_names.push((n.clone(), *k));
                    fs.upvals.push(UpvalDesc { from_local: false, index: 0 });
                }
            }
            fs.eflags = site.flags;
            fs.is_arrow = true;
            if let (false, Some(end)) = (p.strict, site.chain.iter().position(|i| matches!(i, ChainItem::FnTop))) {
                let var = site.chain[..end].iter().find_map(|i| match i {
                    ChainItem::Dyn(v, false) => Some(v.clone()),
                    _ => None,
                });
                let Some(var) = var else { return Err("internal error: the function of a sloppy eval has no scope object".into()) };
                mode = EvalMode::Function(var);
            }
        }
        fs.lex_global = !is_eval;
        fs.var_global = matches!(mode, EvalMode::None | EvalMode::Global);
        fs.fn_top = mode == EvalMode::Local;
        fs.eval_mode = mode.clone();
        self.funcs.push(fs);
        if site.is_none() {
            let this: Name = THIS.into();
            let (r, boxed) = self.declare(&this, LKind::Var)?;
            self.emit(Instr::LoadThis { dst: r });
            if boxed {
                self.emit(Instr::MakeBox { reg: r });
            }
        }
        let c = self.alloc()?;
        self.emit(Instr::LoadUndef { dst: c });
        self.fs().completion = Some(c);

        let (vars, _) = scope::var_names(&p.body);
        let (block_funcs, blocked) = if p.strict { (Vec::new(), Vec::new()) } else { scope::block_funcs(&p.body) };
        self.fs().blocked = blocked;
        if mode == EvalMode::None {
            self.global_checks(&p.body, &vars)?;
            for v in &vars {
                let name = self.atom(v);
                self.emit(Instr::DeclGlobalVar { name });
            }
            if !p.strict {
                for v in &block_funcs {
                    let name = self.atom(v);
                    self.emit(Instr::DeclGlobalVar { name });
                }
            }
        } else {
            self.eval_declarations(&p.body, &vars, &block_funcs)?;
        }
        self.declare_block(&p.body, true)?;
        self.stmts(&p.body)?;
        self.emit(Instr::Return { src: c });
        let fs = self.funcs.pop().unwrap();
        Ok(Rc::new(self.finish(fs, None, 0, 0, FunctionKind::Normal, (0, 0), false)))
    }

    /// The checks of GlobalDeclarationInstantiation. A script that fails one of them creates no binding.
    /// A script with one name needs no check here: the instruction that declares the name does the check.
    fn global_checks(&mut self, body: &[Stmt], vars: &[Name]) -> R<()> {
        let mut lexical = Vec::new();
        let mut funcs: Vec<Name> = Vec::new();
        for s in body {
            match s {
                Stmt::VarDecl(d) if d.kind != VarKind::Var => d.decls.iter().for_each(|d| pattern_names(&d.target, &mut lexical)),
                Stmt::Class(c) => lexical.extend(c.name.clone()),
                _ => {
                    if let Some(n) = as_function_decl(s).and_then(|f| f.name.clone()) {
                        if !funcs.contains(&n) {
                            funcs.push(n);
                        }
                    }
                }
            }
        }
        if lexical.len() + funcs.len() + vars.len() < 2 {
            return Ok(());
        }
        for n in &lexical {
            let name = self.atom(n);
            self.emit(Instr::EvalGlobalCheck { name, kind: 3 });
        }
        for n in funcs.iter().chain(vars) {
            let name = self.atom(n);
            self.emit(Instr::EvalGlobalCheck { name, kind: 0 });
        }
        for n in &funcs {
            let name = self.atom(n);
            self.emit(Instr::EvalGlobalCheck { name, kind: 1 });
        }
        for n in vars {
            if !funcs.contains(n) {
                let name = self.atom(n);
                self.emit(Instr::EvalGlobalCheck { name, kind: 2 });
            }
        }
        Ok(())
    }

    fn module(&mut self, m: &Module) -> R<CompiledModule> {
        let body = &m.program.body;
        let mut bindings: Vec<(Name, ModuleBinding)> = Vec::new();
        let mut kinds: Vec<(Name, LKind)> = Vec::new();
        let mut add = |name: &Name, b: ModuleBinding, k: LKind| {
            if !bindings.iter().any(|(n, _)| n == name) {
                bindings.push((name.clone(), b));
                kinds.push((name.clone(), k));
            }
        };
        for i in &m.imports {
            add(&i.local, if i.name.is_some() { ModuleBinding::Import } else { ModuleBinding::Lexical }, LKind::Const);
        }
        let (vars, _) = scope::var_names(body);
        for v in &vars {
            add(v, ModuleBinding::Var, LKind::Var);
        }
        let mut funcs: Vec<&Rc<Function>> = Vec::new();
        for s in body {
            match s {
                Stmt::VarDecl(d) if d.kind != VarKind::Var => {
                    let mut names = Vec::new();
                    d.decls.iter().for_each(|d| pattern_names(&d.target, &mut names));
                    let k = lkind(d.kind);
                    names.iter().for_each(|n| add(n, ModuleBinding::Lexical, k));
                }
                Stmt::Class(c) => add(c.name.as_ref().unwrap(), ModuleBinding::Lexical, LKind::Let),
                Stmt::Function(f) => {
                    add(f.name.as_ref().unwrap(), ModuleBinding::Var, LKind::Var);
                    funcs.push(f);
                }
                _ => {}
            }
        }
        if kinds.len() >= u16::MAX as usize {
            return Err("a module has more than 65000 top-level bindings".into());
        }
        let upvals: Vec<UpvalDesc> = (0..kinds.len()).map(|i| UpvalDesc { from_local: false, index: i as u16 }).collect();

        // The function that creates the function declarations.
        let mut fs = self.new_fs(HashSet::new(), true);
        fs.upvals = upvals.clone();
        fs.upval_names = kinds.clone();
        self.funcs.push(fs);
        let t = self.alloc()?;
        for f in &funcs {
            let n = f.name.as_ref().unwrap();
            let idx = self.function(f, None, true)?;
            self.emit(Instr::Closure { dst: t, idx });
            let slot = kinds.iter().position(|(k, _)| k == n).unwrap();
            self.emit(Instr::SetUpval { idx: slot as u16, src: t });
        }
        self.emit(Instr::LoadUndef { dst: t });
        self.emit(Instr::Return { src: t });
        let fs = self.funcs.pop().unwrap();
        let init = Rc::new(self.finish(fs, None, 0, 0, FunctionKind::Normal, (0, 0), false));

        // The body.
        let mut fs = self.new_fs(scope::captured_names_in(body), true);
        fs.upvals = upvals;
        fs.upval_names = kinds;
        fs.is_async = m.has_tla;
        self.funcs.push(fs);
        let this: Name = THIS.into();
        let (r, boxed) = self.declare(&this, LKind::Var)?;
        self.emit(Instr::LoadUndef { dst: r });
        if boxed {
            self.emit(Instr::MakeBox { reg: r });
        }
        if m.has_tla {
            self.emit(Instr::GenStart);
        }
        self.stmts_disposing(body)?;
        let mk = self.mark();
        let t = self.alloc()?;
        self.emit(Instr::LoadUndef { dst: t });
        self.emit(Instr::Return { src: t });
        self.release(mk);
        let fs = self.funcs.pop().unwrap();
        let body = Rc::new(self.finish(fs, None, 0, 0, FunctionKind::Normal, (0, 0), false));
        Ok(CompiledModule { bindings, init, body })
    }

    /// Give a cache cell to each instruction that reads or writes a property by name. Return the number of cells.
    /// An instruction after cell 65534 gets no cell: it uses the slow path.
    fn assign_caches(&mut self, code: &mut [Instr]) -> usize {
        let length = self.atom("length");
        let mut n = 0usize;
        for i in code.iter_mut() {
            match i {
                Instr::GetNamed { dst, obj, name, .. } if *name == length => *i = Instr::GetLength { dst: *dst, obj: *obj },
                Instr::GetNamed { ic, .. } | Instr::SetNamed { ic, .. } | Instr::GetGlobal { ic, .. } | Instr::SetGlobal { ic, .. } => {
                    *ic = if n < crate::ic::NO_IC as usize { n as u16 } else { crate::ic::NO_IC };
                    n += 1;
                }
                _ => {}
            }
        }
        n.min(crate::ic::NO_IC as usize)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(&mut self, fs: Fs, name: Option<&str>, nparams: u16, length: u16, kind: FunctionKind, span: (u32, u32), plain: bool) -> FunctionProto {
        let name = self.atom(name.unwrap_or(""));
        let mut code = fs.code.into_boxed_slice();
        let caches = crate::ic::new_caches(self.assign_caches(&mut code));
        let positions = crate::bytecode::encode_positions(&fs.positions);
        let rare = RareConstants { bigints: fs.bigints, regexps: fs.regexps, eval_sites: fs.eval_sites };
        let rare_bytes = rare.bytes();
        let bytes = FunctionProto::bytes_of(code.len(), caches.len(), fs.nums.len(), rare_bytes, fs.protos.len(), fs.upvals.len(), positions.len());
        // A script can compile code without end (`eval`, `Function`). The count has the code while it lives.
        self.heap.charge(bytes);
        self.origin.count(bytes);
        FunctionProto {
            bytes,
            trusted: self.heap.compile_trusted,
            code,
            caches,
            nums: fs.nums.into(),
            rare: (rare_bytes != 0).then(|| Box::new(rare)),
            protos: fs.protos.into(),
            upvals: fs.upvals.into(),
            nregs: fs.max_reg.max(nparams) + 1,
            nparams,
            length,
            name,
            strict: fs.strict,
            is_arrow: fs.is_arrow,
            is_generator: fs.is_generator,
            is_async: fs.is_async,
            is_ctor: plain && matches!(kind, FunctionKind::Normal | FunctionKind::ClassConstructor | FunctionKind::DerivedConstructor),
            is_class_ctor: matches!(kind, FunctionKind::ClassConstructor | FunctionKind::DerivedConstructor),
            is_derived: kind == FunctionKind::DerivedConstructor,
            needs_args: fs.needs_args,
            argc_reg: fs.argc_reg,
            span,
            ntemplates: fs.ntemplates,
            id: next_proto_id(),
            positions,
            origin: self.origin.clone(),
            later: None,
        }
    }

    /// The function `f` compiles at its first call, if it can. Return its index in `protos` of the outer function.
    ///
    /// The program compiles at once. In a text of the host, the functions directly in it also do: a file of the
    /// bindings is one function, and the host calls it at once.
    #[inline(never)]
    fn function_later(&mut self, f: &Function, hint: Option<&str>, is_decl: bool) -> R<Option<u32>> {
        let waits = match self.origin.later {
            Later::Never => false,
            Later::Host => self.funcs.len() >= 2 && f.strict,
            Later::Script | Later::Module => !std::ptr::eq(f, self.called),
        };
        let has_text = f.params_at != NO_PARENS || f.kind == FunctionKind::Arrow;
        if !waits || !has_text || f.span.1 - f.span.0 < LATER_TEXT || self.dyn_depth != 0 {
            return Ok(None);
        }
        // A function in a default value of a parameter: the names around it are not complete.
        if self.funcs.iter().any(|fs| fs.param_scope.is_some() || fs.box_all) {
            return Ok(None);
        }
        let Some(names) = scope::outer_names(f, is_decl) else { return Ok(None) };
        let (mut outer, mut upvals) = (Vec::new(), Vec::new());
        // The count of the arguments of the outer function can be one of the variables (`LKind::ArgCount`).
        self.argc_read = true;
        for n in &names {
            let (desc, kind) = match self.resolve(n)? {
                Loc::Global => continue,
                Loc::Reg { .. } => return Err(format!("internal error: variable {n} is used by an inner function but is not boxed")),
                Loc::Box { reg, kind } => (UpvalDesc { from_local: true, index: reg }, kind),
                Loc::Upval { idx, kind } => (UpvalDesc { from_local: false, index: idx }, kind),
            };
            outer.push((self.atom(n), kind));
            upvals.push(desc);
        }
        self.argc_read = false;
        let name = f.name.as_deref().map(|n| self.atom(n));
        let params_before_default = f.params.iter().take_while(|p| p.default.is_none()).count() as u16;
        let plain = !f.is_async && !f.is_generator;
        let mut fs = self.new_fs(HashSet::new(), f.strict);
        fs.is_arrow = f.kind == FunctionKind::Arrow;
        fs.is_generator = f.is_generator;
        fs.is_async = f.is_async;
        fs.upvals = upvals;
        let mut p = self.finish(fs, f.name.as_deref().or(hint), f.params.len() as u16, params_before_default, f.kind, f.span, plain);
        let later = LaterCode { outer: outer.into(), name, kind: f.kind, is_decl, start: f.span.0, params_at: f.params_at, code: Default::default() };
        let bytes = later.bytes();
        self.heap.charge(bytes);
        self.origin.count(bytes);
        p.bytes += bytes;
        p.later = Some(Box::new(later));
        let parent = self.fs();
        parent.protos.push(Rc::new(p));
        Ok(Some((parent.protos.len() - 1) as u32))
    }

    /// Compile a function. Return its index in `protos` of the outer function.
    ///
    /// Each level of nested functions and classes goes through this function. Thus it is a sequence of steps, and
    /// each step is a function with `#[inline(never)]`: the locals of a step are not on the stack while the body
    /// is compiled (docs/js-engine-design.md, section 5a).
    fn function(&mut self, f: &Function, hint: Option<&str>, is_decl: bool) -> R<u32> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        if let Some(idx) = self.function_later(f, hint, is_decl)? {
            return Ok(idx);
        }
        if f.body_skipped {
            return self.function_parsed_again(f, hint, is_decl);
        }
        let (early_start, mapped_args) = self.function_start(f, is_decl)?;
        let (param_names, length) = self.function_params(f, mapped_args)?;
        self.function_decls(f, param_names, early_start)?;
        match (f.kind, hint, f.body.as_slice()) {
            // The initializer of a class field: an anonymous function gets the name of the field.
            (FunctionKind::ClassFieldInit, Some(h), [Stmt::Return(Some(e))]) if is_anon_fn(e) => self.field_init_body(e, h)?,
            _ => self.stmts_disposing(&f.body)?,
        }
        self.function_end(f, hint, length)
    }

    /// The parser did not read the body of `f` (`parser::EvalOuter::skip_bodies`), and the function must compile now:
    /// parse it again, and compile the result.
    #[inline(never)]
    fn function_parsed_again(&mut self, f: &Function, hint: Option<&str>, is_decl: bool) -> R<u32> {
        let at = crate::parser::FunctionAt {
            name: f.name.clone(),
            kind: f.kind,
            is_async: f.is_async,
            is_generator: f.is_generator,
            start: f.span.0,
            params_at: f.params_at,
            end: f.span.1,
            strict: f.strict,
            is_module: self.origin.later == Later::Module,
        };
        // The functions in `f` probably must compile now too. In a text of a script, a full parse reads them one time:
        // without it, a script with many functions in functions makes this call read its text again for each level.
        let tree = parse_again(&self.origin, &at, self.origin.later == Later::Host)?;
        self.called = Rc::as_ptr(&tree);
        self.function(&tree, hint, is_decl)
    }

    /// The start of a function: its state, the name of a function expression, `this`, `new.target`, `arguments`,
    /// and the scope object of sloppy eval code. Give whether the function starts before its parameters get their
    /// values (`GenStart`), and the register of a mapped arguments object.
    #[inline(never)]
    fn function_start(&mut self, f: &Function, is_decl: bool) -> R<(bool, Option<(Reg, bool)>)> {
        let captured = scope::captured_names(f);
        let mut fs = self.new_fs(captured, f.strict);
        let outer = self.outer.take().unwrap_or_default();
        (fs.upval_names, fs.upvals) = (outer.names, outer.boxes);
        fs.cur_pos = f.span.0;
        let is_arrow = f.kind == FunctionKind::Arrow;
        fs.is_arrow = is_arrow;
        fs.is_generator = f.is_generator;
        fs.is_async = f.is_async;
        fs.is_derived = f.kind == FunctionKind::DerivedConstructor;
        fs.box_all = fs.captured.contains(scope::EVAL_ANY);
        fs.fn_top = true;
        fs.eflags = if is_arrow {
            self.funcs.last().map_or(0, |outer| outer.eflags)
        } else {
            let mut flags = EVAL_NEW_TARGET;
            if !matches!(f.kind, FunctionKind::Normal) {
                flags |= EVAL_SUPER_PROP;
            }
            if f.kind == FunctionKind::DerivedConstructor {
                flags |= EVAL_SUPER_CALL;
            }
            if f.kind == FunctionKind::ClassFieldInit {
                flags |= EVAL_NO_ARGUMENTS;
            }
            flags
        };
        let nparams = f.params.len() as u16;
        fs.next_reg = nparams;
        fs.max_reg = nparams;
        self.funcs.push(fs);

        // An async function starts before the parameters get their values: an error in a default value rejects the promise.
        let early_start = f.is_async && !f.is_generator && !f.simple_params;
        if early_start {
            self.emit(Instr::GenStart);
        }
        // The name of the function expression itself.
        if let (Some(n), false, FunctionKind::Normal) = (&f.name, is_decl, f.kind) {
            let (r, boxed) = self.declare(n, LKind::FuncName)?;
            self.emit(Instr::LoadCallee { dst: r });
            if boxed {
                self.emit(Instr::MakeBox { reg: r });
            }
        }
        let mut mapped_args: Option<(Reg, bool)> = None;
        if !is_arrow {
            let this: Name = THIS.into();
            let nt: Name = NEW_TARGET.into();
            let cap_this = self.fs().captured.contains(&this);
            // The constructor of a class reads `this` to run the field initializers.
            if f.uses_this || cap_this || self.fs().is_derived || f.kind == FunctionKind::ClassConstructor {
                let derived = self.fs().is_derived;
                let (r, boxed) = self.declare(&this, if derived { LKind::Let } else { LKind::Var })?;
                self.emit(if derived { Instr::LoadEmpty { dst: r } } else { Instr::LoadThis { dst: r } });
                if boxed {
                    self.emit(Instr::MakeBox { reg: r });
                }
            }
            if self.fs().is_derived && self.fs().captured.contains(scope::ACTIVE_FN) {
                let (r, boxed) = self.declare(&scope::ACTIVE_FN.into(), LKind::Var)?;
                self.emit(Instr::LoadCallee { dst: r });
                if boxed {
                    self.emit(Instr::MakeBox { reg: r });
                }
            }
            if f.uses_this || self.fs().captured.contains(&nt) {
                let (r, boxed) = self.declare(&nt, LKind::Var)?;
                self.emit(Instr::LoadNewTarget { dst: r });
                if boxed {
                    self.emit(Instr::MakeBox { reg: r });
                }
            }
            let args: Name = "arguments".into();
            let has_param = f.params.iter().any(|p| matches!(&p.target, Pattern::Ident(n) if &**n == "arguments"));
            let uses = (f.uses_arguments || self.fs().captured.contains(&args)) && !has_param;
            if uses && !self.fs().captured.contains(scope::EVAL_ANY) && scope::arguments_only_length(f) {
                // The call puts the count into the register (`push_frame`). No arguments object exists.
                let (r, boxed) = self.declare(&args, LKind::ArgCount)?;
                if boxed {
                    self.emit(Instr::MakeBox { reg: r });
                }
                self.fs().argc_reg = Some(r);
            } else if uses {
                let (r, boxed) = self.declare(&args, LKind::Var)?;
                self.emit(Instr::CreateArguments { dst: r, unmapped: f.strict || !f.simple_params });
                // A sloppy function with simple parameters: the arguments object and the parameters share values.
                let can_see = f.uses_arguments || self.fs().captured.contains(scope::EVAL_ANY);
                if !f.strict && f.simple_params && nparams > 0 && can_see {
                    mapped_args = Some((r, boxed));
                } else if boxed {
                    self.emit(Instr::MakeBox { reg: r });
                }
                self.fs().needs_args = true;
            }
            if f.kind == FunctionKind::ClassConstructor {
                let m = self.mark();
                let t = self.alloc()?;
                self.load_raw(THIS, t)?;
                self.emit(Instr::InitFields { this_reg: t });
                self.release(m);
            }
        }

        // The scope object for the variables that sloppy eval code adds to this function.
        if !f.strict && self.fs().captured.contains(scope::EVAL_OWN) {
            let reg = self.alloc()?;
            self.emit(Instr::NewScopeObject { dst: reg });
            let var = self.declare_hidden("%v", reg);
            self.fs().evalvars = Some(var);
            self.dyn_depth += 1;
        }

        Ok((early_start, mapped_args))
    }

    /// The parameters of a function. Give the names that they bind, and the value of the `length` property.
    #[inline(never)]
    fn function_params(&mut self, f: &Function, mapped_args: Option<(Reg, bool)>) -> R<(Vec<Name>, u16)> {
        let is_arrow = f.kind == FunctionKind::Arrow;
        let nparams = f.params.len() as u16;
        // Parameters.
        let mut param_names = Vec::new();
        f.params.iter().for_each(|p| pattern_names(&p.target, &mut param_names));
        if let Some(r) = &f.rest {
            pattern_names(r, &mut param_names);
        }
        if !f.simple_params {
            // An eval in a default value sees the parameters, and `arguments`, in a scope of their own.
            let mut names = param_names.clone();
            if !is_arrow {
                names.push("arguments".into());
            }
            self.fs().param_scope = Some(names);
            // Declare all names first: a function in a default value can use a later parameter.
            for (i, p) in f.params.iter().enumerate() {
                match &p.target {
                    Pattern::Ident(n) => {
                        let (_, boxed) = self.declare_at(n, LKind::Var, i as Reg);
                        if boxed {
                            self.emit(Instr::MakeBox { reg: i as Reg });
                        }
                    }
                    pat => {
                        let mut names = Vec::new();
                        pattern_names(pat, &mut names);
                        for n in &names {
                            self.declare_init(n, LKind::Var, false)?;
                        }
                    }
                }
            }
            match &f.rest {
                // A rest parameter that is not in a box gets its value later, directly.
                Some(Pattern::Ident(n)) if !(self.fs().box_all || self.fs().captured.contains(n)) => {
                    self.declare(n, LKind::Var)?;
                }
                Some(rest) => {
                    let mut names = Vec::new();
                    pattern_names(rest, &mut names);
                    for n in &names {
                        self.declare_init(n, LKind::Var, false)?;
                    }
                }
                None => {}
            }
            // A default value must not read a parameter that has no value yet.
            self.fs().param_tdz = param_names.clone();
        }
        let mut length = 0u16;
        let mut seen_default = false;
        for (i, p) in f.params.iter().enumerate() {
            let reg = i as Reg;
            if p.default.is_some() {
                seen_default = true;
            }
            if !seen_default {
                length += 1;
            }
            if f.simple_params {
                if let Pattern::Ident(n) = &p.target {
                    let (_, mut boxed) = self.declare_at(n, LKind::Var, reg);
                    if mapped_args.is_some() && !boxed {
                        self.fs().scopes.last_mut().unwrap().locals.last_mut().unwrap().boxed = true;
                        boxed = true;
                    }
                    if boxed {
                        self.emit(Instr::MakeBox { reg });
                    }
                }
                continue;
            }
            match &p.target {
                Pattern::Ident(n) => {
                    if let Some(d) = &p.default {
                        let top = self.funcs.len() - 1;
                        let boxed = self.find_in_scope(top, 0, n).is_some_and(|l| l.boxed);
                        let m = self.mark();
                        let t = if boxed { self.alloc()? } else { reg };
                        if boxed {
                            self.emit(Instr::GetBox { dst: t, boxr: reg });
                        }
                        let j = self.emit(Instr::JmpNotUndef { src: t, target: 0 });
                        if is_anon_fn(d) {
                            self.expr_named(d, t, n)?;
                        } else {
                            self.expr(d, t)?;
                        }
                        if boxed {
                            self.emit(Instr::SetBox { boxr: reg, src: t });
                        }
                        self.patch_here(j);
                        self.release(m);
                    }
                    self.fs().param_tdz.retain(|x| x != n);
                }
                pat => {
                    if let Some(d) = &p.default {
                        let j = self.emit(Instr::JmpNotUndef { src: reg, target: 0 });
                        self.expr(d, reg)?;
                        self.patch_here(j);
                    }
                    self.bind_pattern(pat, reg, Bind::Param)?;
                }
            }
        }
        if let Some((args, boxed)) = mapped_args {
            // When two parameters have the same name, only the last one is connected.
            let mut seen: Vec<&Name> = Vec::new();
            for (i, p) in f.params.iter().enumerate().rev() {
                if let Pattern::Ident(n) = &p.target {
                    if !seen.contains(&n) {
                        seen.push(n);
                        self.emit(Instr::MapArgument { args, index: i as u16, boxr: i as Reg });
                    }
                }
            }
            if boxed {
                self.emit(Instr::MakeBox { reg: args });
            }
        }
        if let Some(rest) = &f.rest {
            self.fs().needs_args = true;
            let top = self.funcs.len() - 1;
            let direct = match rest {
                Pattern::Ident(n) => self.find_in_scope(top, 0, n).filter(|l| !l.boxed).map(|l| l.reg),
                _ => None,
            };
            match direct {
                Some(r) => {
                    self.emit(Instr::CreateRest { dst: r, start: nparams });
                }
                None => {
                    let m = self.mark();
                    let t = self.alloc()?;
                    self.emit(Instr::CreateRest { dst: t, start: nparams });
                    self.bind_pattern(rest, t, Bind::Param)?;
                    self.release(m);
                }
            }
            self.fs().param_tdz.clear();
        }

        self.fs().param_scope = None;

        Ok((param_names, length))
    }

    /// The declarations at the top of the body of a function: `var`, functions in blocks (sloppy mode), lexical
    /// declarations, and function declarations.
    #[inline(never)]
    fn function_decls(&mut self, f: &Function, param_names: Vec<Name>, early_start: bool) -> R<()> {
        let is_arrow = f.kind == FunctionKind::Arrow;
        let (vars, _) = scope::var_names(&f.body);
        let (mut block_funcs, blocked) = if f.strict { (Vec::new(), Vec::new()) } else { scope::block_funcs(&f.body) };
        self.fs().blocked = blocked;
        // A block function with the name of a parameter does not set the parameter.
        block_funcs.retain(|n| !param_names.contains(n));
        for n in &param_names {
            self.fs().no_hoist.push(n.clone());
        }
        // The same for a block function with the name `arguments`.
        if !is_arrow {
            block_funcs.retain(|n| &**n != "arguments");
            self.fs().no_hoist.push("arguments".into());
        }
        let top = self.funcs.len() - 1;
        let mut lexical = Vec::new();
        for s in &f.body {
            match s {
                Stmt::VarDecl(d) if d.kind != VarKind::Var => d.decls.iter().for_each(|d| pattern_names(&d.target, &mut lexical)),
                Stmt::Class(c) => lexical.extend(c.name.clone()),
                _ => {}
            }
        }
        self.body_scope(f, &vars)?;
        let body_scope = self.fs().body_scope;
        // A `var` with the name of the function expression is a new variable. It hides the name.
        for v in &vars {
            if self.find_in_scope(top, body_scope, v).is_none_or(|l| l.kind == LKind::FuncName) {
                self.declare_init(v, LKind::Var, false)?;
            }
        }
        if !f.strict {
            for v in &block_funcs {
                if self.find_in_scope(top, body_scope, v).is_none_or(|l| l.kind == LKind::FuncName) && !lexical.contains(v) {
                    self.declare_init(v, LKind::Var, false)?;
                }
            }
        }
        if (f.is_generator || f.is_async) && !early_start {
            self.emit(Instr::GenStart);
        }
        self.declare_block(&f.body, true)?;
        Ok(())
    }

    /// The variables of the body that have the name of a parameter (or `arguments`), and that are not the variable of
    /// the parameter: a function in a default value keeps the variable of the parameter. The variable of the body
    /// starts with the value of the parameter. Without such a function no code can see the difference, and the two
    /// are one variable (`function_decls` finds it).
    #[inline(never)]
    fn body_scope(&mut self, f: &Function, vars: &[Name]) -> R<()> {
        let seen = scope::captured_names_in_params(f);
        if seen.is_empty() {
            return Ok(());
        }
        let top = self.funcs.len() - 1;
        let funcs: Vec<Name> = f.body.iter().filter_map(as_function_decl).filter_map(|f| f.name.clone()).collect();
        let names: Vec<(&Name, Option<(Reg, bool)>)> = vars
            .iter()
            .chain(funcs.iter().filter(|n| !vars.contains(n)))
            .filter_map(|n| {
                let l = self.find_in_scope(top, 0, n).filter(|l| l.kind != LKind::FuncName)?;
                // A function declaration gives the variable its value.
                Some((n, (!funcs.contains(n)).then_some((l.reg, l.boxed))))
            })
            .collect();
        let has_eval = self.fs().evalvars.is_some();
        if has_eval {
            self.push_scope();
            self.fs().body_scope = 1;
        }
        for (i, (n, from)) in names.iter().enumerate() {
            let shared = !has_eval && !seen.contains(scope::EVAL_ANY) && !seen.contains(*n);
            if shared || names[..i].iter().any(|(m, _)| m == n) {
                continue;
            }
            let (reg, boxed) = self.declare(n, LKind::Var)?;
            self.emit(match *from {
                Some((from, true)) => Instr::GetBox { dst: reg, boxr: from },
                Some((from, false)) => Instr::Move { dst: reg, src: from },
                None => Instr::LoadUndef { dst: reg },
            });
            if boxed {
                self.emit(Instr::MakeBox { reg });
            }
        }
        if has_eval {
            let reg = self.alloc()?;
            self.emit(Instr::NewScopeObject { dst: reg });
            let var = self.declare_hidden("%v", reg);
            self.fs().scopes[1].dyn_var = Some((var, false));
            self.dyn_depth += 1;
        }
        Ok(())
    }

    /// The body of the initializer of a class field that is an anonymous function: the function gets the name of
    /// the field.
    #[inline(never)]
    fn field_init_body(&mut self, e: &Expr, h: &str) -> R<()> {
        let m = self.mark();
        let t = self.alloc()?;
        self.expr_named(e, t, h)?;
        self.emit_return(t)?;
        self.release(m);
        Ok(())
    }

    /// The end of a function: the return at the end, and the compiled function in `protos` of the outer function.
    #[inline(never)]
    fn function_end(&mut self, f: &Function, hint: Option<&str>, length: u16) -> R<u32> {
        let nparams = f.params.len() as u16;
        // The return at the end.
        let m = self.mark();
        let t = self.alloc()?;
        self.emit(Instr::LoadUndef { dst: t });
        self.emit_return(t)?;
        self.release(m);

        if self.fs().evalvars.is_some() {
            self.dyn_depth -= 1 + self.fs().body_scope as u32;
        }
        let fs = self.funcs.pop().unwrap();
        let name = f.name.as_deref().or(hint);
        let plain = !f.is_async && !f.is_generator;
        let proto = self.finish(fs, name, nparams, length, f.kind, f.span, plain);
        let parent = self.fs();
        parent.protos.push(Rc::new(proto));
        Ok((parent.protos.len() - 1) as u32)
    }

    fn emit_return(&mut self, src: Reg) -> R<()> {
        if self.fs().is_derived {
            let m = self.mark();
            let t = self.alloc()?;
            self.load_raw(THIS, t)?;
            self.emit(Instr::ReturnDerived { src, this_reg: t });
            self.release(m);
        } else {
            // `return x`: return the register of the variable, if no jump has the return as its target.
            let fs = self.fs();
            let n = fs.code.len();
            match fs.code.last() {
                Some(Instr::Move { dst, src: from }) if *dst == src && fs.label < n => {
                    let from = *from;
                    fs.code[n - 1] = Instr::Return { src: from };
                }
                _ => {
                    fs.code.push(Instr::Return { src });
                }
            }
        }
        Ok(())
    }

    /// Start of a block: declare the `let`, `const`, classes, and functions that the block contains directly, and create the functions.
    /// `fn_top` means the top level of a function body or script: function declarations there are of the `var` kind.
    fn declare_block(&mut self, stmts: &[Stmt], fn_top: bool) -> R<()> {
        let lex_global = fn_top && self.fs().lex_global;
        let var_global = fn_top && self.fs().var_global;
        let top = self.funcs.len() - 1;
        for s in stmts {
            match s {
                Stmt::VarDecl(d) if d.kind != VarKind::Var => {
                    let mut names = Vec::new();
                    d.decls.iter().for_each(|d| pattern_names(&d.target, &mut names));
                    for n in &names {
                        if lex_global {
                            let name = self.atom(n);
                            self.emit(Instr::DeclGlobalLex { name, is_const: d.kind == VarKind::Const });
                        } else {
                            self.declare_init(n, lkind(d.kind), true)?;
                        }
                    }
                }
                Stmt::Class(c) => {
                    let n = c.name.as_ref().unwrap();
                    if lex_global {
                        let name = self.atom(n);
                        self.emit(Instr::DeclGlobalLex { name, is_const: false });
                    } else {
                        self.declare_init(n, LKind::Let, true)?;
                    }
                }
                _ => {}
            }
        }
        // Function declaration: declare first, then create. A later declaration with the same name overrides the earlier one.
        let mut funcs: Vec<&Rc<Function>> = Vec::new();
        for s in stmts {
            if let Some(f) = as_function_decl(s) {
                funcs.push(f);
            }
        }
        let eval_mode = if fn_top { self.fs().eval_mode.clone() } else { EvalMode::None };
        for f in &funcs {
            let n = f.name.as_ref().unwrap();
            if var_global || matches!(eval_mode, EvalMode::Function(_)) {
                continue;
            }
            let scope = self.funcs[top].scopes.len() - 1;
            // As for a `var`: the name of the function expression is another variable.
            if self.find_in_scope(top, scope, n).is_none_or(|l| l.kind == LKind::FuncName) {
                self.declare_init(n, if fn_top { LKind::Var } else { LKind::Func }, false)?;
            }
        }
        for (i, f) in funcs.iter().enumerate() {
            let n = f.name.as_ref().unwrap();
            if funcs[i + 1..].iter().any(|g| g.name == f.name) {
                continue;
            }
            let m = self.mark();
            let t = self.alloc()?;
            let idx = self.function(f, None, true)?;
            self.emit(Instr::Closure { dst: t, idx });
            if matches!(eval_mode, EvalMode::Function(_)) {
                self.eval_var_store(n, t)?;
            } else if var_global {
                let name = self.atom(n);
                self.emit(if eval_mode == EvalMode::Global { Instr::DeclEvalGlobalFunc { name, src: t } } else { Instr::DeclGlobalFunc { name, src: t } });
            } else {
                let scope = self.funcs[top].scopes.len() - 1;
                let l = self.find_in_scope(top, scope, n).unwrap();
                let (reg, boxed) = (l.reg, l.boxed);
                if boxed {
                    self.emit(Instr::SetBox { boxr: reg, src: t });
                } else {
                    self.emit(Instr::Move { dst: reg, src: t });
                }
            }
            self.release(m);
        }
        Ok(())
    }

    // ---- Statements ----

    fn stmts(&mut self, stmts: &[Stmt]) -> R<()> {
        for s in stmts {
            self.stmt(s)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn block(&mut self, stmts: &[Stmt]) -> R<()> {
        self.push_scope();
        self.declare_block(stmts, false)?;
        self.stmts_disposing(stmts)?;
        self.pop_scope();
        Ok(())
    }

    /// Compile a statement list. If it has `using` declarations, dispose the resources at each exit.
    fn stmts_disposing(&mut self, stmts: &[Stmt]) -> R<()> {
        let Some(is_async) = using_in(stmts) else { return self.stmts(stmts) };
        let d = self.dispose_begin(is_async)?;
        self.stmts(stmts)?;
        self.dispose_end(d);
        Ok(())
    }

    /// Start a scope that has `using` declarations. It uses six registers from `base`: the array of resources,
    /// the error in flight (or a hole), the flags, the error of the last await (or a hole), and two registers for an await.
    /// A handler is active until `dispose_end`. Return `base` and the position of the handler instruction.
    fn dispose_begin(&mut self, is_async: bool) -> R<(Reg, usize)> {
        let base = self.alloc()?;
        for _ in 0..5 {
            self.alloc()?;
        }
        self.emit(Instr::NewArray { dst: base });
        self.emit(Instr::LoadEmpty { dst: base + 1 });
        self.emit(Instr::LoadInt { dst: base + 2, v: 0 });
        self.emit(Instr::LoadEmpty { dst: base + 3 });
        let h = self.emit(Instr::PushHandler { target: 0, dst: base + 1 });
        self.fs().ctl.push(Ctl::Dispose { base, is_async });
        Ok((base, h))
    }

    /// End the scope of `dispose_begin`: dispose the resources on the normal path and on the error path.
    fn dispose_end(&mut self, (base, h): (Reg, usize)) {
        let Some(Ctl::Dispose { is_async, .. }) = self.fs().ctl.pop() else { unreachable!() };
        self.emit(Instr::PopHandler);
        self.emit_dispose(base, is_async);
        let end = self.jmp();
        // The error is in `base + 1`. The last `DisposeStep` throws it again, or the error that replaces it.
        self.patch_here(h);
        self.emit_dispose(base, is_async);
        self.patch_here(end);
    }

    /// DisposeResources for the scope with the registers at `base`. If the result is an error, the code throws it.
    fn emit_dispose(&mut self, base: Reg, is_async: bool) {
        let val = base + 4;
        let top = self.here();
        let step = self.emit(Instr::DisposeStep { base, val, done: 0 });
        if is_async {
            // `DisposeStep` continues here only when it needs an await of `val`. A rejection goes to `base + 3`.
            self.emit(Instr::PushHandler { target: top as u32, dst: base + 3 });
            self.emit_await(val);
            self.emit(Instr::PopHandler);
            self.jmp_to(top);
        }
        self.patch_here(step);
    }

    fn stmt(&mut self, s: &Stmt) -> R<()> {
        self.stmt_labeled(s, Vec::new())
    }

    /// A branch of an `if` statement. A function declaration there is in a block of its own (Annex B.3.3).
    fn if_branch(&mut self, s: &Stmt) -> R<()> {
        if matches!(s, Stmt::Function(_)) {
            self.block(std::slice::from_ref(s))
        } else {
            self.stmt(s)
        }
    }

    fn stmt_labeled(&mut self, s: &Stmt, labels: Vec<Name>) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        let m = self.mark();
        let is_loop = matches!(s, Stmt::For { .. } | Stmt::ForIn { .. } | Stmt::ForOf { .. } | Stmt::While { .. } | Stmt::DoWhile { .. });
        if !labels.is_empty() && !is_loop && !matches!(s, Stmt::Labeled { .. }) {
            self.label_target(s, labels)?;
        } else {
            self.stmt_inner(s, labels)?;
        }
        self.release(m);
        Ok(())
    }

    /// A statement with labels that is not a loop: a `break` with one of the labels jumps to its end.
    #[inline(never)]
    fn label_target(&mut self, s: &Stmt, labels: Vec<Name>) -> R<()> {
        self.fs().ctl.push(Ctl::Target { labels, is_loop: false, plain_break: false, breaks: Vec::new(), continues: Vec::new(), iter: None });
        self.stmt_inner(s, Vec::new())?;
        self.end_target(None)
    }

    /// Pop the top jump target. Patch `break` to here and `continue` to `cont`.
    fn end_target(&mut self, cont: Option<usize>) -> R<()> {
        let Some(Ctl::Target { breaks, continues, .. }) = self.fs().ctl.pop() else { unreachable!() };
        for b in breaks {
            self.patch_here(b);
        }
        for c in continues {
            self.patch(c, cont.expect("continue has no target"));
        }
        Ok(())
    }

    /// Emit an await of the value in `val`. The register after `val` must be free: the resume mode goes there.
    fn emit_await(&mut self, val: Reg) {
        self.emit(Instr::Yield { dst: val, src: val, kind: 2 });
        // The engine resumes an await with next (0) or throw (2) only.
        let j = self.emit(Instr::JmpResumeNext { val, target: 0 });
        self.patch_here(j);
    }

    /// Close the iterator of a loop. A `for await` loop awaits the result of the return method.
    fn iter_close(&mut self, iter: Reg, suppress: bool) -> R<()> {
        if !self.fs().async_iters.contains(&iter) {
            self.emit(Instr::IterClose { iter, suppress });
            return Ok(());
        }
        let m = self.mark();
        let t = self.alloc()?;
        self.alloc()?;
        let skip = self.emit(Instr::IterCloseAsyncStart { dst: t, iter, skip: 0, suppress });
        if suppress {
            // The original error wins. Ignore a rejection.
            self.emit(Instr::Yield { dst: t, src: t, kind: 2 });
        } else {
            self.emit_await(t);
            self.emit(Instr::ThrowIfNotObject { src: t });
        }
        self.patch_here(skip);
        self.release(m);
        Ok(())
    }

    fn push_loop(&mut self, labels: Vec<Name>, iter: Option<Reg>) {
        self.fs().ctl.push(Ctl::Target { labels, is_loop: true, plain_break: true, breaks: Vec::new(), continues: Vec::new(), iter });
    }

    /// What to do before a jump out: pop handlers, run `finally`, close iterators. Work from the top of the stack down to item `down_to` (not included).
    fn unwind_ctl(&mut self, down_to: usize) -> R<()> {
        let mut i = self.fs().ctl.len();
        while i > down_to {
            i -= 1;
            match &self.fs().ctl[i] {
                Ctl::Handler => {
                    self.emit(Instr::PopHandler);
                }
                Ctl::Finally(body, depth) => {
                    let (body, depth) = (body.clone(), *depth);
                    self.emit(Instr::PopHandler);
                    let saved = self.fs().ctl.split_off(i);
                    // The finalizer does not see the scopes that are inside the `try` statement.
                    let inner = self.fs().scopes.split_off(depth);
                    let withs = inner.iter().filter(|s| s.dyn_var.is_some()).count() as u32;
                    self.dyn_depth -= withs;
                    let r = self.finalizer(&body);
                    self.dyn_depth += withs;
                    self.fs().scopes.extend(inner);
                    self.fs().ctl.extend(saved);
                    r?;
                }
                Ctl::Target { iter: Some(r), .. } => {
                    let iter = *r;
                    self.iter_close(iter, false)?;
                }
                Ctl::Target { .. } => {}
                Ctl::PatternIter(iter) => {
                    let iter = *iter;
                    self.emit(Instr::PopHandler);
                    // `iter + 2` tells if the iterator is finished.
                    let skip = self.emit(Instr::JmpTrue { cond: iter + 2, target: 0 });
                    self.emit(Instr::IterClose { iter, suppress: false });
                    self.patch_here(skip);
                }
                Ctl::Dispose { base, is_async } => {
                    let (base, is_async) = (*base, *is_async);
                    self.emit(Instr::PopHandler);
                    self.emit_dispose(base, is_async);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn break_continue(&mut self, label: &Option<Name>, is_continue: bool) -> R<()> {
        let idx = self.fs().ctl.iter().rposition(|c| match c {
            Ctl::Target { labels, is_loop, plain_break, .. } => match label {
                Some(l) => labels.contains(l) && (!is_continue || *is_loop),
                None => {
                    if is_continue {
                        *is_loop
                    } else {
                        *plain_break
                    }
                }
            },
            _ => false,
        });
        let Some(idx) = idx else { return Err("internal error: break or continue found no target".into()) };
        self.unwind_ctl(idx + 1)?;
        if !is_continue {
            if let Ctl::Target { iter: Some(r), .. } = &self.fs().ctl[idx] {
                let iter = *r;
                self.iter_close(iter, false)?;
            }
        }
        let j = self.jmp();
        if let Ctl::Target { breaks, continues, .. } = &mut self.fs().ctl[idx] {
            if is_continue {
                continues.push(j);
            } else {
                breaks.push(j);
            }
        }
        Ok(())
    }

    /// The completion value of `if`, `switch`, `try`, `with` and the loops is never empty: it starts as `undefined`.
    fn reset_completion(&mut self) {
        if let Some(c) = self.fs().completion {
            self.emit(Instr::LoadUndef { dst: c });
        }
    }

    /// Compile a finalizer. If it ends normally, the completion value of the `try` statement stays.
    fn finalizer(&mut self, body: &[Stmt]) -> R<()> {
        let Some(c) = self.fs().completion else { return self.block(body) };
        let m = self.mark();
        let saved = self.alloc()?;
        self.emit(Instr::Move { dst: saved, src: c });
        self.emit(Instr::LoadUndef { dst: c });
        self.block(body)?;
        self.emit(Instr::Move { dst: c, src: saved });
        self.release(m);
        Ok(())
    }

    /// Compile one statement. This function only dispatches. Each form with local values is a function with
    /// `#[inline(never)]`: one level of nesting then has only the frame of the form that runs on the stack, not the
    /// locals of all forms (`docs/js-engine-design.md`, section 5a).
    fn stmt_inner(&mut self, s: &Stmt, labels: Vec<Name>) -> R<()> {
        if matches!(
            s,
            Stmt::If { .. } | Stmt::While { .. } | Stmt::DoWhile { .. } | Stmt::For { .. } | Stmt::ForIn { .. } | Stmt::ForOf { .. } | Stmt::Switch { .. } | Stmt::Try { .. }
        ) {
            self.reset_completion();
        }
        match s {
            Stmt::Empty | Stmt::Debugger => Ok(()),
            Stmt::Pos(pos) => {
                self.at(*pos);
                Ok(())
            }
            Stmt::Expr(e) => self.expr_stmt(e),
            Stmt::Block(b) => self.block(b),
            Stmt::VarDecl(d) => self.var_decl(d),
            Stmt::Function(f) => self.function_stmt(f),
            Stmt::Class(c) => self.class_stmt(c),
            Stmt::If { test, cons, alt } => self.if_stmt(test, cons, alt.as_deref()),
            Stmt::While { test, body } => self.while_stmt(test, body, labels),
            Stmt::DoWhile { body, test } => self.do_while_stmt(body, test, labels),
            Stmt::For { init, test, update, body } => self.for_stmt(init.as_ref(), test.as_ref(), update.as_ref(), body, labels),
            Stmt::ForIn { left, right, body } => self.for_in_of(left, right, body, labels, 0),
            Stmt::ForOf { left, right, body, is_await } => self.for_of(left, right, body, labels, *is_await),
            Stmt::Return(e) => self.return_stmt(e.as_ref()),
            Stmt::Break(l) => self.break_continue(l, false),
            Stmt::Continue(l) => self.break_continue(l, true),
            Stmt::Throw(e) => self.throw_stmt(e),
            Stmt::Try { block, handler, finalizer } => self.try_stmt(block, handler, finalizer),
            Stmt::Switch { disc, cases } => self.switch_stmt(disc, cases, labels),
            Stmt::Labeled { label, body } => self.labeled_stmt(label, body, labels),
            Stmt::With { object, body } => self.with_stmt(object, body),
        }
    }

    /// An expression statement. If the code has a completion value, the value of the expression becomes it.
    #[inline(never)]
    fn expr_stmt(&mut self, e: &Expr) -> R<()> {
        match self.fs().completion {
            Some(c) => {
                let t = self.alloc()?;
                self.expr(e, t)?;
                self.emit(Instr::Move { dst: c, src: t });
            }
            None => self.expr_discard(e)?,
        }
        Ok(())
    }

    /// A function declaration. It is already created at the start of the block. In sloppy mode, when execution
    /// gets here, copy it to the `var` of the same name at the function level.
    #[inline(never)]
    fn function_stmt(&mut self, f: &Rc<Function>) -> R<()> {
        if !self.fs().strict {
            let n = f.name.as_ref().unwrap();
            let top = self.funcs.len() - 1;
            let nscopes = self.funcs[top].scopes.len();
            let body_scope = self.fs().body_scope;
            let inner = (body_scope + 1..nscopes).rev().find_map(|s| self.find_in_scope(top, s, n).map(|l| (l.reg, l.boxed, l.kind)));
            let skip = self.fs().blocked.contains(&Rc::as_ptr(f)) || self.fs().no_hoist.contains(n);
            if let (Some((reg, boxed, LKind::Func)), false) = (inner, skip) {
                let t = self.alloc()?;
                if boxed {
                    self.emit(Instr::GetBox { dst: t, boxr: reg });
                } else {
                    self.emit(Instr::Move { dst: t, src: reg });
                }
                if let Some(outer) = self.find_in_scope(top, body_scope, n).map(|l| (l.reg, l.boxed, l.kind)) {
                    if outer.2 == LKind::Var {
                        if outer.1 {
                            self.emit(Instr::SetBox { boxr: outer.0, src: t });
                        } else {
                            self.emit(Instr::Move { dst: outer.0, src: t });
                        }
                    }
                } else if matches!(self.fs().eval_mode, EvalMode::Function(_)) {
                    self.eval_var_store(n, t)?;
                } else if self.fs().var_global {
                    let flag = self.fs().annexb_flags.iter().find(|(f, _)| f == n).map(|(_, r)| *r);
                    let skip = flag.map(|cond| self.emit(Instr::JmpFalse { cond, target: 0 }));
                    let name = self.atom(n);
                    self.emit(Instr::SetGlobal { name, src: t, ic: 0 });
                    if let Some(j) = skip {
                        self.patch_here(j);
                    }
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn class_stmt(&mut self, c: &Class) -> R<()> {
        let t = self.alloc()?;
        self.class(c, t, None)?;
        self.init_lexical(c.name.as_ref().unwrap(), t)
    }

    #[inline(never)]
    fn if_stmt(&mut self, test: &Expr, cons: &Stmt, alt: Option<&Stmt>) -> R<()> {
        let j = self.jump_if_false(test)?;
        self.if_branch(cons)?;
        if let Some(a) = alt {
            let j2 = self.jmp();
            self.patch_here(j);
            self.if_branch(a)?;
            self.patch_here(j2);
        } else {
            self.patch_here(j);
        }
        Ok(())
    }

    #[inline(never)]
    fn while_stmt(&mut self, test: &Expr, body: &Stmt, labels: Vec<Name>) -> R<()> {
        let top = self.here();
        let m = self.mark();
        let j = self.jump_if_false(test)?;
        self.release(m);
        self.push_loop(labels, None);
        self.stmt(body)?;
        self.jmp_to(top);
        self.end_target(Some(top))?;
        self.patch_here(j);
        Ok(())
    }

    #[inline(never)]
    fn do_while_stmt(&mut self, body: &Stmt, test: &Expr, labels: Vec<Name>) -> R<()> {
        let top = self.here();
        self.push_loop(labels, None);
        self.stmt(body)?;
        let cont = self.here();
        let t = self.expr_any(test)?;
        self.emit(Instr::JmpTrue { cond: t, target: top as u32 });
        self.end_target(Some(cont))
    }

    #[inline(never)]
    fn for_stmt(&mut self, init: Option<&ForInit>, test: Option<&Expr>, update: Option<&Expr>, body: &Stmt, labels: Vec<Name>) -> R<()> {
        self.push_scope();
        let mut loop_vars: Vec<Name> = Vec::new();
        let mut dispose = None;
        match init {
            Some(ForInit::VarDecl(d)) => {
                if d.kind.is_using() {
                    dispose = Some(self.dispose_begin(d.kind == VarKind::AwaitUsing)?);
                }
                if d.kind != VarKind::Var {
                    d.decls.iter().for_each(|d| pattern_names(&d.target, &mut loop_vars));
                    for n in &loop_vars {
                        self.declare_init(n, lkind(d.kind), true)?;
                    }
                }
                self.var_decl(d)?;
            }
            Some(ForInit::Expr(e)) => self.expr_discard(e)?,
            None => {}
        }
        // Each iteration has its own copy of the loop variables. The first copy is made after the
        // initializer: a closure from the initializer keeps the variables of the initializer.
        let lvl = self.funcs.len() - 1;
        let boxed: Vec<u16> = loop_vars.iter().filter_map(|n| self.find_local(lvl, n)).filter(|l| l.boxed).map(|l| l.reg).collect();
        for reg in &boxed {
            self.emit(Instr::CopyBox { reg: *reg });
        }
        let top = self.here();
        let mut exit = None;
        if let Some(t) = test {
            let m = self.mark();
            exit = Some(self.jump_if_false(t)?);
            self.release(m);
        }
        self.push_loop(labels, None);
        self.stmt(body)?;
        let cont = self.here();
        for reg in &boxed {
            self.emit(Instr::CopyBox { reg: *reg });
        }
        if let Some(u) = update {
            self.expr_discard(u)?;
        }
        self.jmp_to(top);
        self.end_target(Some(cont))?;
        if let Some(e) = exit {
            self.patch_here(e);
        }
        if let Some(d) = dispose {
            self.dispose_end(d);
        }
        self.pop_scope();
        Ok(())
    }

    fn for_of(&mut self, left: &ForTarget, right: &Expr, body: &Stmt, labels: Vec<Name>, is_await: bool) -> R<()> {
        if is_await && !self.fs().is_async {
            return Err("for await outside an async function".into());
        }
        self.for_in_of(left, right, body, labels, if is_await { 2 } else { 1 })
    }

    #[inline(never)]
    fn return_stmt(&mut self, e: Option<&Expr>) -> R<()> {
        let t = self.alloc()?;
        match e {
            Some(e) => self.expr(e, t)?,
            None => {
                self.emit(Instr::LoadUndef { dst: t });
            }
        }
        if e.is_some() && self.fs().is_async && self.fs().is_generator {
            self.alloc()?;
            self.emit_await(t);
        }
        self.unwind_ctl(0)?;
        self.emit_return(t)
    }

    #[inline(never)]
    fn throw_stmt(&mut self, e: &Expr) -> R<()> {
        let t = self.expr_any(e)?;
        self.emit(Instr::Throw { src: t });
        Ok(())
    }

    #[inline(never)]
    fn switch_stmt(&mut self, disc: &Expr, cases: &[SwitchCase], labels: Vec<Name>) -> R<()> {
        let d = self.alloc()?;
        self.expr(disc, d)?;
        self.push_scope();
        self.fs().scopes.last_mut().unwrap().in_switch = true;
        for c in cases {
            self.declare_block(&c.body, false)?;
        }
        let mut jumps = Vec::new();
        for c in cases {
            if let Some(t) = &c.test {
                let m = self.mark();
                let r = self.expr_any(t)?;
                let cmp = self.alloc()?;
                self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: cmp, a: d, b: r });
                jumps.push(Some(self.emit(Instr::JmpTrue { cond: cmp, target: 0 })));
                self.release(m);
            } else {
                jumps.push(None);
            }
        }
        let default_jump = self.jmp();
        self.fs().ctl.push(Ctl::Target { labels, is_loop: false, plain_break: true, breaks: Vec::new(), continues: Vec::new(), iter: None });
        let mut default_at = None;
        for (c, j) in cases.iter().zip(&jumps) {
            match j {
                Some(j) => self.patch_here(*j),
                None => default_at = Some(self.here()),
            }
            self.stmts(&c.body)?;
        }
        match default_at {
            Some(at) => self.patch(default_jump, at),
            None => self.patch_here(default_jump),
        }
        // A continue in a switch belongs to the outer loop. It is not recorded here.
        self.end_target(None)?;
        self.pop_scope();
        Ok(())
    }

    #[inline(never)]
    fn labeled_stmt(&mut self, label: &Name, body: &Stmt, labels: Vec<Name>) -> R<()> {
        let mut labels = labels;
        labels.push(label.clone());
        self.stmt_labeled(body, labels)
    }

    #[inline(never)]
    fn with_stmt(&mut self, object: &Expr, body: &Stmt) -> R<()> {
        let t = self.alloc()?;
        self.expr(object, t)?;
        self.emit(Instr::ToObject { dst: t, src: t });
        if let Some(c) = self.fs().completion {
            self.emit(Instr::LoadUndef { dst: c });
        }
        self.push_scope();
        let reg = self.alloc()?;
        self.emit(Instr::Move { dst: reg, src: t });
        let var = self.declare_hidden("%w", reg);
        self.fs().scopes.last_mut().unwrap().dyn_var = Some((var, true));
        self.dyn_depth += 1;
        let r = self.stmt(body);
        self.dyn_depth -= 1;
        self.pop_scope();
        r
    }

    #[inline(never)]
    fn var_decl(&mut self, d: &VarDecl) -> R<()> {
        let mode = if d.kind == VarKind::Var { Bind::Assign } else { Bind::Lex };
        for decl in &d.decls {
            let m = self.mark();
            match (&decl.target, &decl.init) {
                (Pattern::Ident(n), Some(init)) if mode == Bind::Assign && !self.dyn_scopes(n).is_empty() => {
                    // Find the scope before the initializer is evaluated.
                    let r = self.var_ref(n)?;
                    let t = self.alloc()?;
                    self.expr_named(init, t, n)?;
                    self.ref_set(&r, t)?;
                }
                (Pattern::Ident(n), Some(init)) => {
                    let t = self.alloc()?;
                    self.expr_named(init, t, n)?;
                    if d.kind.is_using() {
                        self.using_add(t, d.kind == VarKind::AwaitUsing)?;
                    }
                    self.bind_name(n, t, mode)?;
                }
                (Pattern::Ident(n), None) => {
                    if mode == Bind::Lex {
                        let t = self.alloc()?;
                        self.emit(Instr::LoadUndef { dst: t });
                        self.init_lexical(n, t)?;
                    }
                }
                (pat, Some(init)) => {
                    let t = self.alloc()?;
                    self.expr(init, t)?;
                    self.bind_pattern(pat, t, mode)?;
                }
                (_, None) => return Err("internal error: destructuring declaration has no initial value".into()),
            }
            self.release(m);
        }
        Ok(())
    }

    /// Add the value of a `using` declaration to the resources of the innermost scope that has such declarations.
    fn using_add(&mut self, src: Reg, is_await: bool) -> R<()> {
        let Some(Ctl::Dispose { base, .. }) = self.fs().ctl.iter().rev().find(|c| matches!(c, Ctl::Dispose { .. })) else {
            return Err("internal error: a using declaration has no scope".into());
        };
        let stack = *base;
        self.emit(Instr::UsingAdd { stack, src, is_await });
        Ok(())
    }

    #[inline(never)]
    fn for_in_of(&mut self, left: &ForTarget, right: &Expr, body: &Stmt, labels: Vec<Name>, of_kind: u8) -> R<()> {
        // 0 is for-in, 1 is for-of, 2 is for-await-of.
        let is_of = of_kind != 0;
        let is_await = of_kind == 2;
        self.push_scope();
        let mut names: Vec<Name> = Vec::new();
        let mut lex_kind = None;
        if let ForTarget::Decl { kind, target, init } = left {
            if *kind != VarKind::Var {
                pattern_names(target, &mut names);
                let k = lkind(*kind);
                lex_kind = Some(k);
                for n in &names {
                    self.declare_init(n, k, true)?;
                }
            } else if let (Some(init), Pattern::Ident(n)) = (init, target) {
                let m = self.mark();
                let t = self.alloc()?;
                self.expr_named(init, t, n)?;
                self.store_var(n, t)?;
                self.release(m);
            }
        }
        // The iterator uses three slots: the iterator, next, and the finished flag. For-in uses only the first slot.
        let iter = self.alloc()?;
        self.alloc()?;
        self.alloc()?;
        let v = self.alloc()?;
        let exc = self.alloc()?;
        {
            let m = self.mark();
            let src = self.alloc()?;
            self.expr(right, src)?;
            if is_await {
                self.emit(Instr::GetAsyncIterator { iter, src });
                self.fs().async_iters.push(iter);
            } else if is_of {
                self.emit(Instr::GetIterator { iter, src });
            } else {
                self.emit(Instr::ForInPrep { dst: iter, src });
            }
            self.release(m);
        }
        let top = self.here();
        let next = if is_await {
            let m = self.mark();
            let t = self.alloc()?;
            self.alloc()?;
            self.emit(Instr::IterCallNext { dst: t, iter });
            self.emit_await(t);
            let j = self.emit(Instr::IterUnpack { dst: v, src: t, done: 0 });
            self.release(m);
            j
        } else if is_of {
            self.emit(Instr::IterNext { dst: v, iter, done: 0 })
        } else {
            self.emit(Instr::ForInNext { dst: v, iter, done: 0 })
        };
        self.push_loop(labels, if is_of { Some(iter) } else { None });
        let mut handler = None;
        if is_of {
            handler = Some(self.emit(Instr::PushHandler { target: 0, dst: exc }));
            self.fs().ctl.push(Ctl::Handler);
        }
        // In each iteration, give the lexical variables a new binding.
        if lex_kind.is_some() {
            let lvl = self.funcs.len() - 1;
            for n in &names {
                let l = self.find_local(lvl, n).unwrap();
                let (reg, boxed) = (l.reg, l.boxed);
                self.emit(Instr::LoadEmpty { dst: reg });
                if boxed {
                    self.emit(Instr::MakeBox { reg });
                }
            }
        }
        // A `using` declaration in the head: each iteration disposes its value.
        let mut dispose = None;
        match left {
            ForTarget::Decl { kind, target, .. } => {
                if kind.is_using() {
                    dispose = Some(self.dispose_begin(*kind == VarKind::AwaitUsing)?);
                    self.using_add(v, *kind == VarKind::AwaitUsing)?;
                }
                self.bind_pattern(target, v, if *kind == VarKind::Var { Bind::Assign } else { Bind::Lex })?;
            }
            ForTarget::Pattern(p) => self.bind_pattern(p, v, Bind::Assign)?,
        }
        self.stmt(body)?;
        if let Some(d) = dispose {
            self.dispose_end(d);
        }
        if is_of {
            self.fs().ctl.pop();
            self.emit(Instr::PopHandler);
        }
        let cont = self.here();
        self.jmp_to(top);
        if let Some(h) = handler {
            self.patch_here(h);
            self.iter_close(iter, true)?;
            self.emit(Instr::Throw { src: exc });
        }
        // The handler is already popped before continue jumps here, so its target is after PopHandler.
        self.end_target(Some(cont))?;
        self.patch_here(next);
        if is_await {
            self.fs().async_iters.pop();
        }
        self.pop_scope();
        Ok(())
    }

    #[inline(never)]
    fn try_stmt(&mut self, block: &[Stmt], handler: &Option<CatchClause>, finalizer: &Option<Rc<Vec<Stmt>>>) -> R<()> {
        let exc = self.alloc()?;
        let mut fin_handler = None;
        if let Some(f) = finalizer {
            fin_handler = Some(self.emit(Instr::PushHandler { target: 0, dst: exc }));
            let depth = self.fs().scopes.len();
            self.fs().ctl.push(Ctl::Finally(f.clone(), depth));
        }
        if let Some(h) = handler {
            let exc2 = self.alloc()?;
            let ph = self.emit(Instr::PushHandler { target: 0, dst: exc2 });
            self.fs().ctl.push(Ctl::Handler);
            self.block(block)?;
            self.fs().ctl.pop();
            self.emit(Instr::PopHandler);
            let over = self.jmp();
            self.patch_here(ph);
            self.reset_completion();
            self.push_scope();
            if let Some(p) = &h.param {
                let mut names = Vec::new();
                pattern_names(p, &mut names);
                let kind = if matches!(p, Pattern::Ident(_)) { LKind::Catch } else { LKind::Let };
                for n in &names {
                    self.declare_init(n, kind, true)?;
                }
                self.bind_pattern(p, exc2, Bind::Lex)?;
            }
            self.declare_block(&h.body, false)?;
            self.stmts_disposing(&h.body)?;
            self.pop_scope();
            self.patch_here(over);
        } else {
            self.block(block)?;
        }
        if let Some(f) = finalizer {
            self.fs().ctl.pop();
            self.emit(Instr::PopHandler);
            self.finalizer(f)?;
            let end = self.jmp();
            self.patch_here(fin_handler.unwrap());
            self.block(f)?;
            self.emit(Instr::Throw { src: exc });
            self.patch_here(end);
        }
        Ok(())
    }

    // ---- Destructuring ----

    fn prop_key_reg(&mut self, key: &PropName) -> R<Reg> {
        let r = self.alloc()?;
        match key {
            PropName::Str(s) => {
                let atom = self.heap.atom_u16(s);
                self.emit(Instr::LoadStr { dst: r, atom });
            }
            PropName::Num(n) => self.load_num(*n, r),
            PropName::Computed(e) => {
                self.expr(e, r)?;
                self.emit(Instr::ToPropertyKey { dst: r, src: r });
            }
            PropName::Private(n) => {
                self.load_raw(&scope::private_var(n), r)?;
            }
        }
        Ok(r)
    }

    /// The reference of a destructuring target that is evaluated before the value is read: an expression, or a
    /// name that a dynamic scope can hold.
    fn early_ref(&mut self, target: &Pattern, mode: Bind) -> R<Option<Ref>> {
        Ok(match target {
            Pattern::Expr(e) => Some(self.prepare_ref_expr(e)?),
            Pattern::Ident(n) if mode == Bind::Assign && !self.dyn_scopes(n).is_empty() => Some(self.var_ref(n)?),
            _ => None,
        })
    }

    fn bind_pattern(&mut self, p: &Pattern, src: Reg, mode: Bind) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        let m = self.mark();
        match p {
            Pattern::Ident(n) => self.bind_name(n, src, mode)?,
            Pattern::Expr(e) => {
                let r = self.prepare_ref_expr(e)?;
                self.ref_set(&r, src)?;
            }
            Pattern::Array { elems, rest } => {
                let iter = self.alloc()?;
                self.alloc()?;
                let done = self.alloc()?;
                let exc = self.alloc()?;
                let v = self.alloc()?;
                self.emit(Instr::GetIterator { iter, src });
                let h = self.emit(Instr::PushHandler { target: 0, dst: exc });
                self.fs().ctl.push(Ctl::PatternIter(iter));
                for el in elems {
                    let m2 = self.mark();
                    // Evaluate the assignment target first, then get the next value.
                    let target_ref = match el {
                        Some(el) => self.early_ref(&el.target, mode)?,
                        None => None,
                    };
                    self.emit(Instr::LoadUndef { dst: v });
                    let skip = self.emit(Instr::JmpTrue { cond: done, target: 0 });
                    let next = self.emit(Instr::IterNext { dst: v, iter, done: 0 });
                    self.patch_here(skip);
                    self.patch_here(next);
                    if let Some(el) = el {
                        if let Some(d) = &el.default {
                            let j = self.emit(Instr::JmpNotUndef { src: v, target: 0 });
                            match &el.target {
                                Pattern::Ident(n) if is_anon_fn(d) => self.expr_named(d, v, n)?,
                                _ => self.expr(d, v)?,
                            }
                            self.patch_here(j);
                        }
                        match target_ref {
                            Some(r) => self.ref_set(&r, v)?,
                            None => self.bind_pattern(&el.target, v, mode)?,
                        }
                    }
                    self.release(m2);
                }
                if let Some(r) = rest {
                    let m2 = self.mark();
                    let target_ref = self.early_ref(r, mode)?;
                    let arr = self.alloc()?;
                    self.emit(Instr::NewArray { dst: arr });
                    let top = self.here();
                    let out = self.emit(Instr::JmpTrue { cond: done, target: 0 });
                    let next = self.emit(Instr::IterNext { dst: v, iter, done: 0 });
                    self.emit(Instr::ArrayPush { arr, src: v });
                    self.jmp_to(top);
                    self.patch_here(out);
                    self.patch_here(next);
                    match target_ref {
                        Some(rf) => self.ref_set(&rf, arr)?,
                        None => self.bind_pattern(r, arr, mode)?,
                    }
                    self.release(m2);
                }
                self.fs().ctl.pop();
                self.emit(Instr::PopHandler);
                let fin = self.emit(Instr::JmpTrue { cond: done, target: 0 });
                self.emit(Instr::IterClose { iter, suppress: false });
                let end = self.jmp();
                self.patch_here(h);
                let rethrow = self.emit(Instr::JmpTrue { cond: done, target: 0 });
                self.emit(Instr::IterClose { iter, suppress: true });
                self.patch_here(rethrow);
                self.emit(Instr::Throw { src: exc });
                self.patch_here(fin);
                self.patch_here(end);
            }
            Pattern::Object { props, rest } => {
                self.emit(Instr::RequireCoercible { src });
                let excluded = if rest.is_some() {
                    let a = self.alloc()?;
                    self.emit(Instr::NewArray { dst: a });
                    Some(a)
                } else {
                    None
                };
                for pr in props {
                    let m2 = self.mark();
                    let key = self.prop_key_reg(&pr.key)?;
                    if let Some(a) = excluded {
                        self.emit(Instr::ArrayPush { arr: a, src: key });
                    }
                    let target_ref = self.early_ref(&pr.target, mode)?;
                    let v = self.alloc()?;
                    self.emit(Instr::GetIndexed { dst: v, obj: src, key });
                    if let Some(d) = &pr.default {
                        let j = self.emit(Instr::JmpNotUndef { src: v, target: 0 });
                        match &pr.target {
                            Pattern::Ident(n) if is_anon_fn(d) => self.expr_named(d, v, n)?,
                            _ => self.expr(d, v)?,
                        }
                        self.patch_here(j);
                    }
                    match target_ref {
                        Some(r) => self.ref_set(&r, v)?,
                        None => self.bind_pattern(&pr.target, v, mode)?,
                    }
                    self.release(m2);
                }
                if let Some(r) = rest {
                    let target_ref = self.early_ref(r, mode)?;
                    let o = self.alloc()?;
                    self.emit(Instr::CopyRest { dst: o, src, excluded: excluded.unwrap() });
                    match target_ref {
                        Some(rf) => self.ref_set(&rf, o)?,
                        None => self.bind_pattern(r, o, mode)?,
                    }
                }
            }
        }
        self.release(m);
        Ok(())
    }

    // ---- References ----

    fn member_ref(&mut self, object: &Expr, prop: &MemberProp) -> R<Ref> {
        let obj = self.alloc()?;
        self.expr(object, obj)?;
        match prop {
            MemberProp::Name(n) => {
                let name = self.atom(n);
                Ok(Ref::Named { obj, name })
            }
            MemberProp::Computed(k) => {
                let key = self.alloc()?;
                self.expr(k, key)?;
                Ok(Ref::Indexed { obj, key })
            }
            MemberProp::Private(n) => {
                let key = self.alloc()?;
                self.load_raw(&scope::private_var(n), key)?;
                Ok(Ref::Private { obj, key })
            }
        }
    }

    /// The reference `super.x` or `super[x]`. The order is: read `this`, evaluate the key expression, read the
    /// prototype of the home object. The conversion of the key to a property key occurs when the reference is used.
    fn super_ref(&mut self, prop: &MemberProp) -> R<Ref> {
        let this = self.alloc()?;
        self.load_var(THIS, this)?;
        let key = self.alloc()?;
        match prop {
            MemberProp::Name(n) => {
                let atom = self.atom(n);
                self.emit(Instr::LoadStr { dst: key, atom });
            }
            MemberProp::Computed(k) => self.expr(k, key)?,
            MemberProp::Private(_) => return Err("private names".into()),
        }
        let base = self.alloc()?;
        self.emit(Instr::SuperBase { dst: base });
        Ok(Ref::Super { base, key, this })
    }

    fn prepare_ref_expr(&mut self, e: &Expr) -> R<Ref> {
        match e {
            Expr::Ident(n) => self.var_ref(n),
            Expr::Member { object, prop, .. } => self.member_ref(object, prop),
            Expr::SuperMember(prop) => self.super_ref(prop),
            Expr::Call { .. } => {
                let m = self.mark();
                let t = self.alloc()?;
                self.expr(e, t)?;
                self.release(m);
                self.throw_error(ErrKind::Reference, "Invalid left-hand side in assignment");
                Ok(Ref::Invalid)
            }
            _ => Err("internal error: not an assignable target".into()),
        }
    }

    /// The reference to a variable. If a dynamic scope can hold the name, find the scope now.
    fn var_ref(&mut self, n: &Name) -> R<Ref> {
        let dyns = self.dyn_scopes(n);
        if dyns.is_empty() {
            return Ok(Ref::Var(n.clone()));
        }
        let env = self.dyn_resolve(n, &dyns)?;
        Ok(Ref::Dyn { name: n.clone(), env })
    }

    fn prepare_ref(&mut self, p: &Pattern) -> R<Ref> {
        match p {
            Pattern::Ident(n) => self.var_ref(n),
            Pattern::Expr(e) => self.prepare_ref_expr(e),
            _ => Err("internal error: destructuring cannot be used here".into()),
        }
    }

    /// A reference that is read and then written: convert its key to a property key only one time.
    fn ref_key_once(&mut self, r: &Ref) {
        match r {
            Ref::Indexed { obj, key } => {
                self.emit(Instr::KeyOnce { obj: *obj, key: *key });
            }
            Ref::Super { key, .. } => {
                self.emit(Instr::ToPropertyKey { dst: *key, src: *key });
            }
            _ => {}
        }
    }

    fn ref_get(&mut self, r: &Ref, dst: Reg) -> R<()> {
        match r {
            Ref::Var(n) => self.load_var(n, dst)?,
            Ref::Dyn { name, env } => self.dyn_get(name, *env, dst)?,
            Ref::Named { obj, name } => {
                self.emit(Instr::GetNamed { dst, obj: *obj, name: *name, ic: 0 });
            }
            Ref::Indexed { obj, key } => {
                self.emit(Instr::GetIndexed { dst, obj: *obj, key: *key });
            }
            Ref::Private { obj, key } => {
                self.emit(Instr::GetPrivate { dst, obj: *obj, key: *key });
            }
            Ref::Super { base, key, this } => {
                self.emit(Instr::GetSuper { dst, base: *base, key: *key, this: *this });
            }
            Ref::Invalid => {}
        }
        Ok(())
    }

    fn ref_set(&mut self, r: &Ref, src: Reg) -> R<()> {
        match r {
            Ref::Var(n) => self.store_var(n, src)?,
            Ref::Dyn { name, env } => self.dyn_set(name, *env, src)?,
            Ref::Named { obj, name } => {
                self.emit(Instr::SetNamed { obj: *obj, name: *name, src, ic: 0 });
            }
            Ref::Indexed { obj, key } => {
                self.emit(Instr::SetIndexed { obj: *obj, key: *key, src });
            }
            Ref::Private { obj, key } => {
                self.emit(Instr::SetPrivate { obj: *obj, key: *key, src });
            }
            Ref::Super { base, key, this } => {
                self.emit(Instr::SetSuper { base: *base, key: *key, this: *this, src });
            }
            Ref::Invalid => {}
        }
        Ok(())
    }

    // ---- Expressions ----

    fn load_num(&mut self, n: f64, dst: Reg) {
        let i = n as i32;
        if i as f64 == n && (i != 0 || n.is_sign_positive()) {
            self.emit(Instr::LoadInt { dst, v: i });
        } else {
            let fs = self.fs();
            let idx = match fs.nums.iter().position(|x| x.to_bits() == n.to_bits()) {
                Some(i) => i,
                None => {
                    fs.nums.push(n);
                    fs.nums.len() - 1
                }
            };
            self.emit(Instr::LoadNum { dst, idx: idx as u32 });
        }
    }

    /// The register of a local variable that code can read and write without a check, and that no other
    /// function and no dynamic scope can change.
    fn plain_local(&mut self, n: &Name) -> R<Option<Reg>> {
        if (self.dyn_depth != 0 && !self.dyn_scopes(n).is_empty()) || self.fs().param_tdz.iter().any(|p| p == n) {
            return Ok(None);
        }
        Ok(match self.resolve(n)? {
            Loc::Reg { reg, kind: LKind::Var | LKind::Func, .. } => Some(reg),
            Loc::Reg { reg, kind: LKind::Let | LKind::Catch, ready: true } => Some(reg),
            _ => None,
        })
    }

    /// Evaluate an expression whose value is not used.
    fn expr_discard(&mut self, e: &Expr) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        if let Expr::Update { op, arg, .. } = e {
            if let Expr::Ident(n) = &**arg {
                if let Some(reg) = self.plain_local(n)? {
                    self.emit(match op {
                        UpdateOp::Inc => Instr::Inc { dst: reg, src: reg },
                        UpdateOp::Dec => Instr::Dec { dst: reg, src: reg },
                    });
                    return Ok(());
                }
            }
        }
        let m = self.mark();
        let t = self.alloc()?;
        self.expr(e, t)?;
        self.release(m);
        // The last instruction copies the value to the temporary register: remove it, if no jump has the
        // position after it as its target.
        let fs = self.fs();
        if fs.label < fs.code.len() && matches!(fs.code.last(), Some(Instr::Move { dst, .. }) if *dst == t) {
            fs.code.pop();
        }
        Ok(())
    }

    /// Evaluate a test and emit the jump for a false result. Return the position of the jump.
    fn jump_if_false(&mut self, test: &Expr) -> R<usize> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        use BinaryOp::*;
        if let Expr::Binary { op: op @ (Lt | Le | Gt | Ge | Eq | Ne | StrictEq | StrictNe), left, right } = test {
            if let Some(imm) = int_literal(right).and_then(|i| i16::try_from(i).ok()) {
                let a = self.expr_any(left)?;
                return Ok(self.emit(Instr::CmpJmpFalseI { op: *op, a, imm, target: 0 }));
            }
            let a = if is_simple(right) { self.expr_any(left)? } else { self.expr_tmp(left)? };
            let b = self.expr_any(right)?;
            return Ok(self.emit(Instr::CmpJmpFalse { op: *op, a, b, target: 0 }));
        }
        let t = self.expr_any(test)?;
        Ok(self.emit(Instr::JmpFalse { cond: t, target: 0 }))
    }

    /// Evaluate into a new temporary register.
    fn expr_tmp(&mut self, e: &Expr) -> R<Reg> {
        let t = self.alloc()?;
        self.expr(e, t)?;
        Ok(t)
    }

    /// Evaluate and return the register that holds the result. A local variable returns its own register. Do not copy.
    fn expr_any(&mut self, e: &Expr) -> R<Reg> {
        match self.local_reg(e)? {
            Some(reg) => Ok(reg),
            None => self.expr_tmp(e),
        }
    }

    /// If the expression is the name of a local variable that is ready, return the register of the variable.
    fn local_reg(&mut self, e: &Expr) -> R<Option<Reg>> {
        if let Expr::Ident(n) = e {
            if self.dyn_depth == 0 || self.dyn_scopes(n).is_empty() {
                if let Loc::Reg { reg, kind, ready } = self.resolve(n)? {
                    if !kind.tdz() || ready {
                        return Ok(Some(reg));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Evaluate. An anonymous function or class uses `name` as its name.
    fn expr_named(&mut self, e: &Expr, dst: Reg, name: &str) -> R<()> {
        match e {
            Expr::Function(f) if f.name.is_none() => {
                let idx = self.function(f, Some(name), false)?;
                self.emit(Instr::Closure { dst, idx });
                Ok(())
            }
            Expr::Class(c) if c.name.is_none() => self.class(c, dst, Some(name)),
            _ => self.expr(e, dst),
        }
    }

    fn expr(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let m = self.mark();
        self.expr_inner(e, dst)?;
        self.release(m);
        Ok(())
    }

    /// Compile one expression. This function only dispatches. Each form with local values is a function with
    /// `#[inline(never)]`: one level of nesting then has only the frame of the form that runs on the stack, not the
    /// locals of all forms (`docs/js-engine-design.md`, section 5a).
    fn expr_inner(&mut self, e: &Expr, dst: Reg) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        match e {
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::BigInt(_) | Expr::Regex { .. } => self.literal(e, dst),
            Expr::Template { .. } => self.template(e, dst),
            Expr::TaggedTemplate { .. } => self.tagged_template(e, dst),
            Expr::Ident(n) => self.load_var(n, dst),
            Expr::This | Expr::NewTarget | Expr::ImportMeta => self.special_value(e, dst),
            Expr::ImportCall(_) | Expr::ImportCallWithOptions { .. } | Expr::ImportPhaseCall { .. } => self.import_call(e, dst),
            Expr::Array(_) => self.array_literal(e, dst),
            Expr::Object(props) => self.object_literal(props, dst),
            Expr::Function(_) => self.function_value(e, dst),
            Expr::Class(c) => self.class(c, dst, None),
            Expr::Unary { op, arg } => self.unary(*op, arg, dst),
            Expr::Update { .. } => self.update(e, dst),
            Expr::Binary { .. } => self.binary_chain(e, dst),
            Expr::Logical { .. } => self.logical_chain(e, dst),
            Expr::Assign { op, target, value } => self.assign(op, target, value, dst),
            Expr::Cond { .. } => self.cond_chain(e, dst),
            Expr::Member { .. } | Expr::Call { .. } => self.access_chain(e, dst),
            Expr::New { .. } => self.new_expr(e, dst),
            Expr::OptionalChain(_) => self.optional_chain(e, dst),
            Expr::SuperMember(prop) => self.super_member(prop, dst),
            Expr::SuperCall(_) => self.super_call(e, dst),
            Expr::Seq(_) => self.seq(e, dst),
            Expr::Yield { .. } => self.yield_expr(e, dst),
            Expr::Await(_) => self.await_expr(e, dst),
            Expr::PrivateIn { .. } => self.private_in(e, dst),
        }
    }

    /// A number, a string, a boolean, `null`, a BigInt, or a regular expression literal.
    #[inline(never)]
    fn literal(&mut self, e: &Expr, dst: Reg) -> R<()> {
        match e {
            Expr::Num(n) => self.load_num(*n, dst),
            Expr::Str(s) => {
                let atom = self.heap.atom_u16(s);
                self.emit(Instr::LoadStr { dst, atom });
            }
            Expr::Bool(b) => {
                self.emit(Instr::LoadBool { dst, v: *b });
            }
            Expr::Null => {
                self.emit(Instr::LoadNull { dst });
            }
            Expr::BigInt(d) => {
                // The lexer gives decimal digits.
                let b = crate::bigint::BigInt::parse(d.as_bytes(), 10).ok_or("a BigInt literal that is not decimal digits")?;
                let fs = self.fs();
                fs.bigints.push(Rc::new(b));
                let idx = fs.bigints.len() as u32 - 1;
                self.emit(Instr::LoadBigInt { dst, idx });
            }
            Expr::Regex { pattern, flags, compiled } => {
                let fs = self.fs();
                fs.regexps.push(crate::builtins::regexp::RegExpData { regex: compiled.clone(), source: pattern.clone(), flags: flags.clone(), legacy: true });
                let idx = fs.regexps.len() as u32 - 1;
                self.emit(Instr::NewRegExp { dst, idx });
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    #[inline(never)]
    fn template(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Template { quasis, exprs } = e else { unreachable!() };
        let acc = self.alloc()?;
        let s = self.alloc()?;
        let atom = self.heap.atom_u16(&quasis[0]);
        self.emit(Instr::LoadStr { dst: acc, atom });
        for (i, ex) in exprs.iter().enumerate() {
            self.expr(ex, s)?;
            self.emit(Instr::ToString { dst: s, src: s });
            self.emit(Instr::Bin { op: BinaryOp::Add, dst: acc, a: acc, b: s });
            if !quasis[i + 1].is_empty() {
                let atom = self.heap.atom_u16(&quasis[i + 1]);
                self.emit(Instr::LoadStr { dst: s, atom });
                self.emit(Instr::Bin { op: BinaryOp::Add, dst: acc, a: acc, b: s });
            }
        }
        self.emit(Instr::Move { dst, src: acc });
        Ok(())
    }

    #[inline(never)]
    fn tagged_template(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::TaggedTemplate { tag, cooked, raw, exprs } = e else { unreachable!() };
        let base = self.alloc()?;
        let this = self.alloc()?;
        self.callee(tag, base, this)?;
        let tpl = self.alloc()?;
        {
            let m = self.mark();
            let c = self.alloc()?;
            let r = self.alloc()?;
            let t = self.alloc()?;
            self.emit(Instr::NewArray { dst: c });
            self.emit(Instr::NewArray { dst: r });
            for (ck, rw) in cooked.iter().zip(raw) {
                match ck {
                    Some(s) => {
                        let atom = self.heap.atom_u16(s);
                        self.emit(Instr::LoadStr { dst: t, atom });
                    }
                    None => {
                        self.emit(Instr::LoadUndef { dst: t });
                    }
                }
                self.emit(Instr::ArrayPush { arr: c, src: t });
                let atom = self.heap.atom_u16(rw);
                self.emit(Instr::LoadStr { dst: t, atom });
                self.emit(Instr::ArrayPush { arr: r, src: t });
            }
            let idx = self.fs().ntemplates;
            self.fs().ntemplates += 1;
            self.emit(Instr::GetTemplate { dst: tpl, cooked: c, raw: r, idx });
            self.release(m);
        }
        for ex in exprs {
            let r = self.alloc()?;
            self.expr(ex, r)?;
        }
        self.emit(Instr::Call { dst, base, argc: exprs.len() as u16 + 1 });
        Ok(())
    }

    /// `this`, `new.target`, and `import.meta`.
    #[inline(never)]
    fn special_value(&mut self, e: &Expr, dst: Reg) -> R<()> {
        match e {
            Expr::This => {
                if matches!(self.resolve(THIS)?, Loc::Global) {
                    self.emit(Instr::LoadThis { dst });
                } else {
                    self.load_var(THIS, dst)?;
                }
            }
            Expr::NewTarget => {
                if matches!(self.resolve(NEW_TARGET)?, Loc::Global) {
                    self.emit(Instr::LoadNewTarget { dst });
                } else {
                    self.load_var(NEW_TARGET, dst)?;
                }
            }
            Expr::ImportMeta => {
                self.emit(Instr::ImportMeta { dst });
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    /// `import(...)`, also with options and with a phase.
    #[inline(never)]
    fn import_call(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let m = self.mark();
        let t = self.alloc()?;
        let o = self.alloc()?;
        match e {
            Expr::ImportCall(spec) => {
                self.expr(spec, t)?;
                self.emit(Instr::ImportCall { dst, spec: t, has_options: false, phase: ImportPhase::Evaluation });
            }
            Expr::ImportCallWithOptions { specifier, options } => {
                self.expr(specifier, t)?;
                self.expr(options, o)?;
                self.emit(Instr::ImportCall { dst, spec: t, has_options: true, phase: ImportPhase::Evaluation });
            }
            Expr::ImportPhaseCall { phase, specifier, options } => {
                self.expr(specifier, t)?;
                if let Some(options) = options {
                    self.expr(options, o)?;
                }
                self.emit(Instr::ImportCall { dst, spec: t, has_options: options.is_some(), phase: *phase });
            }
            _ => unreachable!(),
        }
        self.release(m);
        Ok(())
    }

    #[inline(never)]
    fn array_literal(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Array(elems) = e else { unreachable!() };
        let arr = self.alloc()?;
        let t = self.alloc()?;
        self.emit(Instr::NewArray { dst: arr });
        for el in elems {
            match el {
                ArrayElem::Hole => {
                    self.emit(Instr::ArrayPushHole { arr });
                }
                ArrayElem::Expr(e) => {
                    self.expr(e, t)?;
                    self.emit(Instr::ArrayPush { arr, src: t });
                }
                ArrayElem::Spread(e) => {
                    self.expr(e, t)?;
                    self.emit(Instr::ArraySpread { arr, src: t });
                }
            }
        }
        self.emit(Instr::Move { dst, src: arr });
        Ok(())
    }

    #[inline(never)]
    fn function_value(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Function(f) = e else { unreachable!() };
        let idx = self.function(f, None, false)?;
        self.emit(Instr::Closure { dst, idx });
        Ok(())
    }

    #[inline(never)]
    fn update(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Update { op, prefix, arg } = e else { unreachable!() };
        if let Expr::Ident(n) = &**arg {
            if let Some(reg) = self.plain_local(n)?.filter(|reg| *reg != dst) {
                // Postfix: the result is the old value as a number.
                let src = if *prefix { reg } else { dst };
                if !*prefix {
                    self.emit(Instr::ToNumeric { dst, src: reg });
                }
                self.emit(match op {
                    UpdateOp::Inc => Instr::Inc { dst: reg, src },
                    UpdateOp::Dec => Instr::Dec { dst: reg, src },
                });
                if *prefix {
                    self.emit(Instr::Move { dst, src: reg });
                }
                return Ok(());
            }
        }
        let r = self.prepare_ref_expr(arg)?;
        let old = self.alloc()?;
        let new = self.alloc()?;
        self.ref_key_once(&r);
        self.ref_get(&r, old)?;
        self.emit(Instr::ToNumeric { dst: old, src: old });
        self.emit(match op {
            UpdateOp::Inc => Instr::Inc { dst: new, src: old },
            UpdateOp::Dec => Instr::Dec { dst: new, src: old },
        });
        self.ref_set(&r, new)?;
        self.emit(Instr::Move { dst, src: if *prefix { new } else { old } });
        Ok(())
    }

    /// A chain `a || b || c` is a loop: the left side of each link is the link before it.
    #[inline(never)]
    fn logical_chain(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let mut links = Vec::new();
        let mut first = e;
        while let Expr::Logical { op, left, right } = first {
            links.push((*op, &**right));
            first = left;
        }
        self.expr(first, dst)?;
        for (op, right) in links.into_iter().rev() {
            let j = self.logical_jump(op, dst);
            self.expr(right, dst)?;
            self.patch_here(j);
        }
        Ok(())
    }

    /// A chain `a ? b : c ? d : e` is a loop: the third operand of each link is the next link.
    #[inline(never)]
    fn cond_chain(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let mut ends = Vec::new();
        let mut x = e;
        while let Expr::Cond { test, cons, alt } = x {
            let j = self.jump_if_false(test)?;
            self.expr(cons, dst)?;
            ends.push(self.jmp());
            self.patch_here(j);
            x = alt;
        }
        self.expr(x, dst)?;
        for j in ends {
            self.patch_here(j);
        }
        Ok(())
    }

    /// Compile a chain of member accesses and calls, such as `a.b(c).d[e]`, with a loop. In the syntax tree, the
    /// object or the callee of each link is the link before it. A recursive compile used a frame of `expr_inner`
    /// and the frames of the call for each link, so a long chain of a minified script was too deep for the stack.
    /// All links use two registers: each link puts its value where the next link reads it.
    #[inline(never)]
    fn access_chain(&mut self, e: &Expr, dst: Reg) -> R<()> {
        if scope::is_arguments_length(e) && self.arguments_is_count()? {
            self.argc_read = true;
            let r = self.load_raw("arguments", dst);
            self.argc_read = false;
            return r.map(|_| ());
        }
        // The links from the last link to the first link. `first` is the expression before the first link. It is
        // `None` if the first link is a call that compiles its callee itself (`callee`).
        let mut links = Vec::new();
        let mut x = e;
        let first = loop {
            match x {
                // `arguments.length` after the first link can be the count of the arguments (see above).
                Expr::Member { object, .. } if links.is_empty() || !scope::is_arguments_length(x) => {
                    links.push(Link::Member(x));
                    x = object;
                }
                Expr::Call { callee, .. } => match &**callee {
                    Expr::Member { object, .. } => {
                        links.push(Link::Method(x));
                        x = object;
                    }
                    Expr::Call { .. } => {
                        links.push(Link::Call(x));
                        x = callee;
                    }
                    _ => {
                        links.push(Link::Call(x));
                        break None;
                    }
                },
                _ => break Some(x),
            }
        };
        // A member access reads the object from `slot`. A call reads the callee from `slot` and `this` from
        // `slot + 1`, and its arguments follow. The object of the first link can be a local variable: then a
        // chain of one link needs no register, and no code reads `slot`.
        let calls = links.iter().any(|l| !matches!(l, Link::Member(_)));
        let local = match (first, links.last()) {
            (Some(x), Some(Link::Member(_))) => self.local_reg(x)?,
            _ => None,
        };
        let slot = if links.len() == 1 && local.is_some() {
            dst
        } else {
            let slot = self.alloc()?;
            if calls {
                self.alloc()?;
            }
            slot
        };
        let top = self.mark();
        for (i, link) in links.iter().enumerate().rev() {
            // The last link puts its value in `dst`. Each other link puts it where the next link reads it.
            let out = match i.checked_sub(1).map(|next| &links[next]) {
                None => dst,
                Some(Link::Method(_)) => slot + 1,
                Some(_) => slot,
            };
            let at_first = i + 1 == links.len();
            if let (true, Link::Method(Expr::Call { callee: e, .. }) | Link::Call(Expr::Call { callee: e, .. })) = (at_first, link) {
                self.note_called(e);
            }
            match *link {
                Link::Member(m) => {
                    let Expr::Member { prop, optional, pos, .. } = m else { unreachable!() };
                    let obj = match (at_first, local) {
                        (true, Some(r)) => r,
                        (true, None) => {
                            let Some(x) = first else { unreachable!() };
                            self.expr(x, slot)?;
                            slot
                        }
                        (false, _) => slot,
                    };
                    if *optional {
                        self.chain_exit(obj)?;
                    }
                    self.member_get(prop, obj, at_first && local.is_some(), *pos, out)?;
                }
                Link::Method(c) => {
                    let Expr::Call { callee, args, optional, pos } = c else { unreachable!() };
                    let Expr::Member { object, prop, optional: optional_member, pos: member_pos } = &**callee else { unreachable!() };
                    if at_first {
                        self.expr(object, slot + 1)?;
                    }
                    if *optional_member {
                        self.chain_exit(slot + 1)?;
                    }
                    self.method_get(prop, slot, *member_pos)?;
                    self.call_args(callee, args, *optional, *pos, slot, out)?;
                }
                Link::Call(c) => {
                    let Expr::Call { callee, args, optional, pos } = c else { unreachable!() };
                    if at_first {
                        self.callee(callee, slot, slot + 1)?;
                    } else {
                        self.emit(Instr::LoadUndef { dst: slot + 1 });
                    }
                    self.call_args(callee, args, *optional, *pos, slot, out)?;
                }
            }
            self.release(top);
        }
        Ok(())
    }

    /// `callee` is the callee of a call: a function expression in it, or `f` of `f.call`, runs now.
    fn note_called(&mut self, callee: &Expr) {
        match callee {
            Expr::Function(f) => self.called = Rc::as_ptr(f),
            Expr::Member { object, .. } => {
                if let Expr::Function(f) = &**object {
                    self.called = Rc::as_ptr(f);
                }
            }
            _ => {}
        }
    }

    /// Read the property `prop` of the object in `obj` into `dst`. If `local` is true, `obj` is the register of a
    /// local variable: the code of a computed key can change it, so the read uses a copy.
    fn member_get(&mut self, prop: &MemberProp, obj: Reg, local: bool, pos: u32, dst: Reg) -> R<()> {
        match prop {
            MemberProp::Name(n) => {
                let name = self.atom(n);
                self.at(pos);
                self.emit(Instr::GetNamed { dst, obj, name, ic: 0 });
            }
            MemberProp::Computed(k) => {
                let obj = if local && !is_simple(k) {
                    let t = self.alloc()?;
                    self.emit(Instr::Move { dst: t, src: obj });
                    t
                } else {
                    obj
                };
                let key = self.expr_any(k)?;
                self.at(pos);
                self.emit(Instr::GetIndexed { dst, obj, key });
            }
            MemberProp::Private(n) => {
                let key = self.alloc()?;
                self.load_raw(&scope::private_var(n), key)?;
                self.emit(Instr::GetPrivate { dst, obj, key });
            }
        }
        Ok(())
    }

    /// Read the method `prop` of the object in `base + 1` (the `this` value of the call) into `base`.
    fn method_get(&mut self, prop: &MemberProp, base: Reg, pos: u32) -> R<()> {
        let this = base + 1;
        match prop {
            MemberProp::Name(n) => {
                let name = self.atom(n);
                self.at(pos);
                self.emit(Instr::GetNamed { dst: base, obj: this, name, ic: 0 });
            }
            MemberProp::Computed(k) => {
                let m = self.mark();
                let key = self.alloc()?;
                self.expr(k, key)?;
                self.at(pos);
                self.emit(Instr::GetIndexed { dst: base, obj: this, key });
                self.release(m);
            }
            MemberProp::Private(n) => {
                let m = self.mark();
                let key = self.alloc()?;
                self.load_raw(&scope::private_var(n), key)?;
                self.emit(Instr::GetPrivate { dst: base, obj: this, key });
                self.release(m);
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn new_expr(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::New { callee, args, pos } = e else { unreachable!() };
        let base = self.alloc()?;
        self.alloc()?;
        self.note_called(callee);
        self.expr(callee, base)?;
        if args.iter().any(|a| matches!(a, Arg::Spread(_))) {
            let arr = self.args_array(args)?;
            self.at(*pos);
            self.emit(Instr::NewSpread { dst, callee: base, args: arr });
        } else {
            for a in args {
                let Arg::Expr(a) = a else { unreachable!() };
                let r = self.alloc()?;
                self.expr(a, r)?;
            }
            self.at(*pos);
            self.emit(Instr::New { dst, base, argc: args.len() as u16 });
        }
        Ok(())
    }

    #[inline(never)]
    fn optional_chain(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::OptionalChain(inner) = e else { unreachable!() };
        self.fs().chain_exits.push(Vec::new());
        self.expr(inner, dst)?;
        let exits = self.fs().chain_exits.pop().unwrap();
        if !exits.is_empty() {
            let end = self.jmp();
            for x in exits {
                self.patch_here(x);
            }
            self.emit(Instr::LoadUndef { dst });
            self.patch_here(end);
        }
        Ok(())
    }

    #[inline(never)]
    fn super_member(&mut self, prop: &MemberProp, dst: Reg) -> R<()> {
        let r = self.super_ref(prop)?;
        self.ref_get(&r, dst)
    }

    #[inline(never)]
    fn super_call(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::SuperCall(args) = e else { unreachable!() };
        let derived = self.fs().is_derived;
        if !derived && matches!(self.resolve(scope::ACTIVE_FN)?, Loc::Global) {
            return Err("super() outside a derived constructor".into());
        }
        let arr = self.args_array(args)?;
        let res = self.alloc()?;
        let mut ctor = None;
        if derived {
            self.emit(Instr::SuperCall { dst: res, args: arr });
        } else {
            // In an arrow function or in eval code: the constructor and `new.target` are in hidden variables.
            let func = self.alloc()?;
            let nt = self.alloc()?;
            self.load_raw(scope::ACTIVE_FN, func)?;
            self.load_raw(NEW_TARGET, nt)?;
            self.emit(Instr::SuperCallIn { dst: res, args: arr, func });
            ctor = Some(func);
        }
        let t = self.alloc()?;
        let loc = self.load_raw(THIS, t)?;
        self.emit(Instr::ThrowIfNotEmpty { src: t });
        match loc {
            Loc::Reg { reg, .. } => {
                self.emit(Instr::Move { dst: reg, src: res });
            }
            Loc::Box { reg, .. } => {
                self.emit(Instr::SetBox { boxr: reg, src: res });
            }
            Loc::Upval { idx, .. } => {
                self.emit(Instr::SetUpval { idx, src: res });
            }
            _ => return Err("internal error: this in derived class constructor".into()),
        }
        match ctor {
            None => self.emit(Instr::InitFields { this_reg: res }),
            Some(func) => self.emit(Instr::InitFieldsOf { this_reg: res, func }),
        };
        self.emit(Instr::Move { dst, src: res });
        Ok(())
    }

    #[inline(never)]
    fn seq(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Seq(es) = e else { unreachable!() };
        for (i, ex) in es.iter().enumerate() {
            if i + 1 == es.len() {
                self.expr(ex, dst)?;
            } else {
                let m = self.mark();
                let t = self.alloc()?;
                self.expr(ex, t)?;
                self.release(m);
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn yield_expr(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Yield { arg, delegate } = e else { unreachable!() };
        if !self.fs().is_generator {
            return Err("internal error: yield is not in a generator".into());
        }
        if *delegate && self.fs().is_async {
            let iter = self.alloc()?;
            self.alloc()?;
            self.alloc()?;
            let val = self.alloc()?;
            let mode = self.alloc()?;
            let smode = self.alloc()?;
            let c = self.alloc()?;
            let t = self.alloc()?;
            self.expr(arg.as_ref().unwrap(), val)?;
            self.emit(Instr::GetAsyncIterator { iter, src: val });
            self.emit(Instr::LoadUndef { dst: val });
            self.emit(Instr::LoadInt { dst: mode, v: 0 });
            let top = self.here();
            self.emit(Instr::Move { dst: smode, src: mode });
            self.emit(Instr::YieldStarCall { iter, val });
            self.emit(Instr::LoadInt { dst: c, v: 2 });
            self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: t, a: mode, b: c });
            let ret_await = self.emit(Instr::JmpTrue { cond: t, target: 0 });
            self.emit_await(val);
            self.emit(Instr::YieldStarCheck { val, smode });
            self.emit(Instr::LoadInt { dst: c, v: 1 });
            self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: t, a: mode, b: c });
            let done = self.emit(Instr::JmpTrue { cond: t, target: 0 });
            self.emit(Instr::LoadInt { dst: c, v: 2 });
            self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: t, a: mode, b: c });
            let ret = self.emit(Instr::JmpTrue { cond: t, target: 0 });
            self.emit(Instr::Yield { dst: val, src: val, kind: 0 });
            self.jmp_to(top);
            self.patch_here(ret_await);
            self.emit_await(val);
            self.patch_here(ret);
            self.unwind_ctl(0)?;
            self.emit_return(val)?;
            self.patch_here(done);
            self.emit(Instr::Move { dst, src: val });
        } else if *delegate {
            let iter = self.alloc()?;
            self.alloc()?;
            self.alloc()?;
            let val = self.alloc()?;
            let mode = self.alloc()?;
            let c = self.alloc()?;
            let t = self.alloc()?;
            self.expr(arg.as_ref().unwrap(), val)?;
            self.emit(Instr::GetIterator { iter, src: val });
            self.emit(Instr::LoadUndef { dst: val });
            self.emit(Instr::LoadInt { dst: mode, v: 0 });
            let top = self.here();
            self.emit(Instr::YieldStarStep { iter, val });
            self.emit(Instr::LoadInt { dst: c, v: 1 });
            self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: t, a: mode, b: c });
            let done = self.emit(Instr::JmpTrue { cond: t, target: 0 });
            self.emit(Instr::LoadInt { dst: c, v: 2 });
            self.emit(Instr::Bin { op: BinaryOp::StrictEq, dst: t, a: mode, b: c });
            let ret = self.emit(Instr::JmpTrue { cond: t, target: 0 });
            self.emit(Instr::Yield { dst: val, src: val, kind: 1 });
            self.jmp_to(top);
            self.patch_here(ret);
            self.unwind_ctl(0)?;
            self.emit_return(val)?;
            self.patch_here(done);
            self.emit(Instr::Move { dst, src: val });
        } else {
            let val = self.alloc()?;
            self.alloc()?;
            match arg {
                Some(a) => self.expr(a, val)?,
                None => {
                    self.emit(Instr::LoadUndef { dst: val });
                }
            }
            if self.fs().is_async {
                self.emit_await(val);
            }
            self.emit(Instr::Yield { dst: val, src: val, kind: 0 });
            let j = self.emit(Instr::JmpResumeNext { val, target: 0 });
            self.unwind_ctl(0)?;
            self.emit_return(val)?;
            self.patch_here(j);
            self.emit(Instr::Move { dst, src: val });
        }
        Ok(())
    }

    #[inline(never)]
    fn await_expr(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::Await(arg) = e else { unreachable!() };
        if !self.fs().is_async {
            return Err("await outside an async function".into());
        }
        let val = self.alloc()?;
        self.alloc()?;
        self.expr(arg, val)?;
        self.emit(Instr::Yield { dst: val, src: val, kind: 2 });
        // The engine resumes an await with next (0) or throw (2) only.
        let j = self.emit(Instr::JmpResumeNext { val, target: 0 });
        self.patch_here(j);
        self.emit(Instr::Move { dst, src: val });
        Ok(())
    }

    #[inline(never)]
    fn private_in(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let Expr::PrivateIn { name, object } = e else { unreachable!() };
        let m = self.mark();
        let obj = self.expr_any(object)?;
        let key = self.alloc()?;
        self.load_raw(&scope::private_var(name), key)?;
        self.emit(Instr::HasPrivate { dst, obj, key });
        self.release(m);
        Ok(())
    }

    /// Compile a chain of binary operators, such as `a + b + c`, with a loop. In the syntax tree, the left side of
    /// each link is the link before it. A recursive compile used one frame of `expr_inner` for each link
    /// (19.7 KB in a debug build), so a chain of 70 links was too deep for the stack.
    ///
    /// In `a ** b ** c`, the right side of a link is a chain too. The loop also goes into such a right side, and a
    /// list holds the chains that wait for its value. The steps and the registers are those of a recursive compile
    /// with `expr_any` for each right side.
    fn binary_chain(&mut self, e: &Expr, dst: Reg) -> R<()> {
        let mut open: Vec<OpChain> = Vec::new();
        let mut cur = self.op_chain(e, dst)?;
        loop {
            if cur.i == cur.links.len() {
                // The chain is complete. It was the right side of a link of the chain before it.
                let Some(outer) = open.pop() else {
                    return Ok(());
                };
                cur = outer;
                let Some(w) = cur.wait.take() else {
                    return Err("internal error: a chain of operators does not wait".into());
                };
                self.release(w.expr_mark);
                let out = cur.out();
                self.emit(Instr::Bin { op: cur.links[cur.i].0, dst: out, a: w.a, b: w.b });
                self.release(w.link_mark);
                cur.i += 1;
                continue;
            }
            let (op, right) = cur.links[cur.i];
            let out = cur.out();
            let m = self.mark();
            let a = match cur.i {
                // The right side can change a local variable of the first operand: then read a copy.
                0 if is_simple(right) => self.expr_any(cur.first)?,
                0 => self.expr_tmp(cur.first)?,
                // The value of the links before the current link.
                _ => cur.acc,
            };
            if let Some(imm) = int_literal(right) {
                self.emit(Instr::BinI { op, dst: out, a, imm });
            } else if matches!(right, Expr::Binary { .. }) {
                // The steps of `expr_any`, `expr_tmp`, `expr`, and `expr_inner` for the right side.
                let b = self.alloc()?;
                let expr_mark = self.mark();
                if scope::too_deep() {
                    return Err(TOO_DEEP.into());
                }
                cur.wait = Some(OpWait { link_mark: m, a, b, expr_mark });
                let inner = self.op_chain(right, b)?;
                open.push(std::mem::replace(&mut cur, inner));
                continue;
            } else {
                let b = self.expr_any(right)?;
                self.emit(Instr::Bin { op, dst: out, a, b });
            }
            self.release(m);
            cur.i += 1;
        }
    }

    /// The links of the chain of binary operators `e` (`binary_chain`).
    fn op_chain<'e>(&mut self, e: &'e Expr, dst: Reg) -> R<OpChain<'e>> {
        let mut links = Vec::new();
        let mut first = e;
        while let Expr::Binary { op, left, right } = first {
            links.push((*op, &**right));
            first = left;
        }
        links.reverse();
        // The value of the links before the current link. Only the last link writes `dst`.
        let acc = if links.len() > 1 { self.alloc()? } else { dst };
        Ok(OpChain { links, first, dst, acc, i: 0, wait: None })
    }

    fn logical_jump(&mut self, op: LogicalOp, r: Reg) -> usize {
        match op {
            LogicalOp::And => self.emit(Instr::JmpFalse { cond: r, target: 0 }),
            LogicalOp::Or => self.emit(Instr::JmpTrue { cond: r, target: 0 }),
            LogicalOp::Nullish => {
                // If it is not empty, skip the right side.
                let to_rhs = self.emit(Instr::JmpNullish { src: r, target: 0 });
                let skip = self.jmp();
                self.patch_here(to_rhs);
                skip
            }
        }
    }

    fn chain_exit(&mut self, r: Reg) -> R<()> {
        let j = self.emit(Instr::JmpNullish { src: r, target: 0 });
        match self.fs().chain_exits.last_mut() {
            Some(v) => v.push(j),
            None => return Err("internal error: ?. is not in an optional chain".into()),
        }
        Ok(())
    }

    fn unary(&mut self, op: UnaryOp, arg: &Expr, dst: Reg) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        match op {
            UnaryOp::Typeof => {
                if let Expr::Ident(n) = arg {
                    let dyns = self.dyn_scopes(n);
                    let name = self.atom(n);
                    let global = matches!(self.resolve(n)?, Loc::Global);
                    if !dyns.is_empty() {
                        let env = self.dyn_resolve(n, &dyns)?;
                        let j = self.emit(Instr::JmpNotUndef { src: env, target: 0 });
                        if global {
                            self.emit(Instr::TypeofGlobal { dst, name });
                        } else {
                            self.load_var_static(n, dst)?;
                            self.emit(Instr::Typeof { dst, src: dst });
                        }
                        let end = self.jmp();
                        self.patch_here(j);
                        self.emit(Instr::DynGet { dst, env, name });
                        self.emit(Instr::Typeof { dst, src: dst });
                        self.patch_here(end);
                        return Ok(());
                    }
                    if global {
                        self.emit(Instr::TypeofGlobal { dst, name });
                        return Ok(());
                    }
                }
                let r = self.expr_any(arg)?;
                self.emit(Instr::Typeof { dst, src: r });
            }
            UnaryOp::Delete => match arg {
                Expr::Member { object, prop, .. } => match self.member_ref(object, prop)? {
                    Ref::Named { obj, name } => {
                        self.emit(Instr::DeleteNamed { dst, obj, name });
                    }
                    Ref::Indexed { obj, key } => {
                        self.emit(Instr::DeleteIndexed { dst, obj, key });
                    }
                    _ => unreachable!(),
                },
                Expr::OptionalChain(inner) => {
                    self.fs().chain_exits.push(Vec::new());
                    self.unary(UnaryOp::Delete, inner, dst)?;
                    let exits = self.fs().chain_exits.pop().unwrap();
                    if !exits.is_empty() {
                        let end = self.jmp();
                        for x in exits {
                            self.patch_here(x);
                        }
                        self.emit(Instr::LoadBool { dst, v: true });
                        self.patch_here(end);
                    }
                }
                Expr::Ident(n) => {
                    let dyns = self.dyn_scopes(n);
                    let name = self.atom(n);
                    let mut found = None;
                    if !dyns.is_empty() {
                        let env = self.dyn_resolve(n, &dyns)?;
                        let j = self.emit(Instr::JmpNotUndef { src: env, target: 0 });
                        found = Some((env, j));
                    }
                    if matches!(self.resolve(n)?, Loc::Global) {
                        self.emit(Instr::DeleteGlobal { dst, name });
                    } else {
                        self.emit(Instr::LoadBool { dst, v: false });
                    }
                    if let Some((env, j)) = found {
                        let end = self.jmp();
                        self.patch_here(j);
                        self.emit(Instr::DeleteNamed { dst, obj: env, name });
                        self.patch_here(end);
                    }
                }
                Expr::SuperMember(_) => {
                    self.throw_error(ErrKind::Reference, "Unsupported reference to 'super'");
                }
                other => {
                    let t = self.alloc()?;
                    self.expr(other, t)?;
                    self.emit(Instr::LoadBool { dst, v: true });
                }
            },
            UnaryOp::Void => {
                let t = self.alloc()?;
                self.expr(arg, t)?;
                self.emit(Instr::LoadUndef { dst });
            }
            _ => {
                let r = self.expr_any(arg)?;
                self.emit(match op {
                    UnaryOp::Neg => Instr::Neg { dst, src: r },
                    UnaryOp::Plus => Instr::ToNumber { dst, src: r },
                    UnaryOp::Not => Instr::Not { dst, src: r },
                    UnaryOp::BitNot => Instr::BitNot { dst, src: r },
                    _ => unreachable!(),
                });
            }
        }
        Ok(())
    }

    /// Compile an assignment: `assign_start` emits the code before the value, and `assign_end` the code after it.
    /// The frame of this function is on the stack once for each level of an expression in the value of an
    /// assignment, so a chain is in a function of its own.
    fn assign<'e>(&mut self, op: &'e Option<AssignOp>, target: &'e Pattern, value: &'e Expr, dst: Reg) -> R<()> {
        if let Expr::Assign { .. } = value {
            return self.assign_chain(op, target, value, dst);
        }
        match self.assign_start(op, target, value, dst) {
            Ok(Some((end, reg, name))) => {
                let r = match name {
                    Some(n) => self.expr_named(value, reg, n),
                    None => self.expr(value, reg),
                };
                match r {
                    Ok(()) => self.assign_end(end, dst),
                    Err(e) => Err(e),
                }
            }
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Compile a chain of assignments with a loop.
    ///
    /// Assignment is right-associative: in `a = b = c`, the value of the first link is the next link. For each
    /// link, `assign_start` emits the code before the value, and the loop goes into the value if it is the next
    /// link. After the last value, `assign_end` emits the code after the value of each link, from the last link to
    /// the first. The steps and the registers are those of a recursive compile with `expr` for each value.
    #[inline(never)]
    fn assign_chain<'e>(&mut self, op: &'e Option<AssignOp>, target: &'e Pattern, value: &'e Expr, dst: Reg) -> R<()> {
        // The links whose value is not complete: the end of the link, its destination, and the mark of `expr`.
        let mut open: Vec<(AssignEnd<'e>, Reg, Reg)> = Vec::new();
        let (mut op, mut target, mut value, mut dst) = (op, target, value, dst);
        while let Some((end, reg, name)) = self.assign_start(op, target, value, dst)? {
            if let Expr::Assign { op: next_op, target: next_target, value: next_value } = value {
                // The steps of `expr` and `expr_inner` for the value, before the next link.
                let m = self.mark();
                if scope::too_deep() {
                    return Err(TOO_DEEP.into());
                }
                open.push((end, dst, m));
                (op, target, value, dst) = (next_op, next_target, next_value, reg);
                continue;
            }
            match name {
                Some(n) => self.expr_named(value, reg, n)?,
                None => self.expr(value, reg)?,
            }
            self.assign_end(end, dst)?;
            break;
        }
        while let Some((end, dst, m)) = open.pop() {
            self.release(m);
            self.assign_end(end, dst)?;
        }
        Ok(())
    }

    /// The code of an assignment before its value. The result is `None` if the assignment is complete. Otherwise
    /// it is the step after the value, the register for the value, and the name for an anonymous function in the
    /// value (`expr_named`).
    #[inline(never)]
    fn assign_start<'e>(
        &mut self,
        op: &'e Option<AssignOp>,
        target: &'e Pattern,
        value: &'e Expr,
        dst: Reg,
    ) -> R<Option<(AssignEnd<'e>, Reg, Option<&'e Name>)>> {
        Ok(Some(match op {
            None => match target {
                Pattern::Ident(n) => {
                    let dyns = self.dyn_scopes(n);
                    if !dyns.is_empty() {
                        // Find the scope before the value is evaluated.
                        let env = self.dyn_resolve(n, &dyns)?;
                        let t = self.alloc()?;
                        return Ok(Some((AssignEnd::Dyn { name: n, env, t }, t, Some(n))));
                    }
                    if writes_dst_last(value) || is_anon_fn(value) {
                        if let Loc::Reg { reg, kind: LKind::Var, .. } = self.resolve(n)? {
                            return Ok(Some((AssignEnd::Local { reg }, reg, Some(n))));
                        }
                    }
                    if let Some(had) = self.global_ref_check(n, value)? {
                        let t = self.alloc()?;
                        return Ok(Some((AssignEnd::Global { name: n, t, had }, t, Some(n))));
                    }
                    let t = self.alloc()?;
                    (AssignEnd::Var { name: n, t }, t, Some(n))
                }
                Pattern::Expr(e) if matches!(&**e, Expr::Ident(_)) => {
                    // A name in parentheses. The value does not get the name.
                    let Expr::Ident(n) = &**e else { unreachable!() };
                    let r = self.var_ref(n)?;
                    let had = if matches!(r, Ref::Var(_)) { self.global_ref_check(n, value)? } else { None };
                    let t = self.alloc()?;
                    (AssignEnd::ParenVar { name: n, r, had, t }, t, None)
                }
                Pattern::Expr(e) => {
                    let r = self.prepare_ref_expr(e)?;
                    let t = self.alloc()?;
                    (AssignEnd::Ref { r, t }, t, None)
                }
                pat => {
                    let t = self.alloc()?;
                    (AssignEnd::Pattern { pat, t }, t, None)
                }
            },
            Some(AssignOp::Binary(bop)) => {
                if let Pattern::Ident(n) = target {
                    if let Some(reg) = self.plain_local(n)? {
                        // Only an assignment in the value can change the variable before the operator reads it.
                        let a = if is_simple(value) {
                            reg
                        } else {
                            let a = self.alloc()?;
                            self.emit(Instr::Move { dst: a, src: reg });
                            a
                        };
                        if let Some(imm) = int_literal(value) {
                            self.emit(Instr::BinI { op: *bop, dst: reg, a, imm });
                        } else if let Some(b) = self.local_reg(value)? {
                            self.emit(Instr::Bin { op: *bop, dst: reg, a, b });
                        } else {
                            let b = self.alloc()?;
                            return Ok(Some((AssignEnd::LocalOp { op: *bop, reg, a, b }, b, None)));
                        }
                        self.assign_end(AssignEnd::Local { reg }, dst)?;
                        return Ok(None);
                    }
                }
                let r = self.prepare_ref(target)?;
                let a = self.alloc()?;
                self.ref_key_once(&r);
                self.ref_get(&r, a)?;
                if let Some(imm) = int_literal(value) {
                    self.emit(Instr::BinI { op: *bop, dst: a, a, imm });
                    self.assign_end(AssignEnd::Ref { r, t: a }, dst)?;
                    return Ok(None);
                }
                let b = self.alloc()?;
                (AssignEnd::RefOp { op: *bop, r, a, b }, b, None)
            }
            Some(AssignOp::Logical(lop)) => {
                let r = self.prepare_ref(target)?;
                let a = self.alloc()?;
                self.ref_key_once(&r);
                self.ref_get(&r, a)?;
                let jump = self.logical_jump(*lop, a);
                let name = match target {
                    Pattern::Ident(n) => Some(n),
                    _ => None,
                };
                (AssignEnd::Logical { r, a, jump }, a, name)
            }
        }))
    }

    /// The code of an assignment after its value. `dst` gets the value of the assignment.
    #[inline(never)]
    fn assign_end(&mut self, end: AssignEnd, dst: Reg) -> R<()> {
        let src = match end {
            AssignEnd::Dyn { name, env, t } => {
                self.dyn_set(name, env, t)?;
                t
            }
            AssignEnd::Local { reg } => {
                if reg != dst {
                    self.emit(Instr::Move { dst, src: reg });
                }
                return Ok(());
            }
            AssignEnd::Global { name, t, had } => {
                let name = self.atom(name);
                self.emit(Instr::SetGlobalChecked { name, src: t, had });
                t
            }
            AssignEnd::Var { name, t } => {
                self.store_var(name, t)?;
                t
            }
            AssignEnd::ParenVar { name, r, had, t } => {
                match had {
                    Some(had) => {
                        let name = self.atom(name);
                        self.emit(Instr::SetGlobalChecked { name, src: t, had });
                    }
                    None => self.ref_set(&r, t)?,
                }
                t
            }
            AssignEnd::Ref { r, t } => {
                self.ref_set(&r, t)?;
                t
            }
            AssignEnd::Pattern { pat, t } => {
                self.bind_pattern(pat, t, Bind::Assign)?;
                t
            }
            AssignEnd::LocalOp { op, reg, a, b } => {
                self.emit(Instr::Bin { op, dst: reg, a, b });
                return self.assign_end(AssignEnd::Local { reg }, dst);
            }
            AssignEnd::RefOp { op, r, a, b } => {
                self.emit(Instr::Bin { op, dst: a, a, b });
                self.ref_set(&r, a)?;
                a
            }
            AssignEnd::Logical { r, a, jump } => {
                self.ref_set(&r, a)?;
                self.patch_here(jump);
                a
            }
        };
        self.emit(Instr::Move { dst, src });
        Ok(())
    }

    /// For `name = value` in strict code, where `name` is a global: the assignment throws a ReferenceError if the
    /// binding does not exist before the value is evaluated, also if the evaluation makes the binding.
    /// Thus emit the test now and return its register. A value that cannot make a binding needs no test.
    fn global_ref_check(&mut self, name: &str, value: &Expr) -> R<Option<Reg>> {
        let inert = matches!(value, Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Function(_));
        if inert || !self.fs().strict || self.fs().param_tdz.iter().any(|n| &**n == name) || !matches!(self.resolve(name)?, Loc::Global) {
            return Ok(None);
        }
        let had = self.alloc()?;
        let name = self.atom(name);
        self.emit(Instr::HasGlobal { dst: had, name });
        Ok(Some(had))
    }

    /// Put the called value in `base` and `this` in `this` (it must be `base+1`).
    fn callee(&mut self, callee: &Expr, base: Reg, this: Reg) -> R<()> {
        if scope::too_deep() {
            return Err(TOO_DEEP.into());
        }
        match callee {
            Expr::Member { object, prop, optional, pos } => {
                self.expr(object, this)?;
                if *optional {
                    self.chain_exit(this)?;
                }
                self.method_get(prop, base, *pos)?;
            }
            // `(a?.b)()`: the call gets `a` as `this`.
            Expr::OptionalChain(inner) if matches!(**inner, Expr::Member { .. }) => {
                self.fs().chain_exits.push(Vec::new());
                self.callee(inner, base, this)?;
                let exits = self.fs().chain_exits.pop().unwrap();
                if !exits.is_empty() {
                    let end = self.jmp();
                    for x in exits {
                        self.patch_here(x);
                    }
                    self.emit(Instr::LoadUndef { dst: base });
                    self.emit(Instr::LoadUndef { dst: this });
                    self.patch_here(end);
                }
            }
            Expr::SuperMember(prop) => {
                let m = self.mark();
                let r = self.super_ref(prop)?;
                self.ref_get(&r, base)?;
                if let Ref::Super { this: t, .. } = r {
                    self.emit(Instr::Move { dst: this, src: t });
                }
                self.release(m);
            }
            Expr::Ident(n) if !self.dyn_scopes(n).is_empty() => {
                // A function that a `with` object holds gets the object as `this`.
                let m = self.mark();
                let dyns = self.dyn_scopes(n);
                let env = self.dyn_resolve(n, &dyns)?;
                self.dyn_get(n, env, base)?;
                self.emit(Instr::Move { dst: this, src: env + 1 });
                self.release(m);
            }
            other => {
                self.expr(other, base)?;
                self.emit(Instr::LoadUndef { dst: this });
            }
        }
        Ok(())
    }

    fn args_array(&mut self, args: &[Arg]) -> R<Reg> {
        let arr = self.alloc()?;
        if let [Arg::Spread(Expr::Ident(n))] = args {
            if &**n == DEFAULT_CTOR_ARGS {
                self.load_var(n, arr)?;
                return Ok(arr);
            }
        }
        self.emit(Instr::NewArray { dst: arr });
        let m = self.mark();
        let t = self.alloc()?;
        for a in args {
            match a {
                Arg::Expr(e) => {
                    self.expr(e, t)?;
                    self.emit(Instr::ArrayPush { arr, src: t });
                }
                Arg::Spread(e) => {
                    self.expr(e, t)?;
                    self.emit(Instr::ArraySpread { arr, src: t });
                }
            }
        }
        self.release(m);
        Ok(arr)
    }

    /// Compile the arguments and the call. The callee is in `base`, and `this` is in `base + 1`. The arguments follow
    /// them: no other register is in use above `base + 1`.
    fn call_args(&mut self, callee: &Expr, args: &[Arg], optional: bool, pos: u32, base: Reg, dst: Reg) -> R<()> {
        let this = base + 1;
        if optional {
            self.chain_exit(base)?;
        }
        if args.iter().any(|a| matches!(a, Arg::Spread(_))) {
            let arr = self.args_array(args)?;
            self.at(pos);
            if scope::is_direct_eval(callee, optional) {
                let idx = self.eval_site()?;
                self.emit(Instr::DirectEvalSpread { dst, base, args: arr, idx });
            } else {
                self.emit(Instr::CallSpread { dst, callee: base, this, args: arr });
            }
        } else {
            for a in args {
                let Arg::Expr(a) = a else { unreachable!() };
                let r = self.alloc()?;
                // `(function (f) { f(); })(function () { ... })`: many libraries have this form.
                if let (Expr::Function(_), Expr::Function(f)) = (callee, a) {
                    self.called = Rc::as_ptr(f);
                }
                self.expr(a, r)?;
            }
            self.at(pos);
            if scope::is_direct_eval(callee, optional) {
                let idx = self.eval_site()?;
                self.emit(Instr::DirectEval { dst, base, argc: args.len() as u16, idx });
            } else {
                self.emit(Instr::Call { dst, base, argc: args.len() as u16 });
            }
        }
        Ok(())
    }

    fn object_literal(&mut self, props: &[Prop], dst: Reg) -> R<()> {
        let obj = self.alloc()?;
        self.emit(Instr::NewObject { dst: obj });
        for p in props {
            let m = self.mark();
            match p {
                Prop::Init { key, value, is_proto } => {
                    if *is_proto {
                        let t = self.expr_tmp(value)?;
                        self.emit(Instr::SetProto { obj, src: t });
                    } else {
                        match key {
                            PropName::Str(s) if crate::heap::array_index(s).is_none() => {
                                let name = self.heap.atom_u16(s);
                                let t = self.alloc()?;
                                let n = String::from_utf16_lossy(s);
                                self.expr_named(value, t, &n)?;
                                self.emit(Instr::DefineNamed { obj, name, src: t });
                            }
                            _ => {
                                let k = self.prop_key_reg(key)?;
                                let t = self.alloc()?;
                                self.expr(value, t)?;
                                if is_anon_fn(value) {
                                    self.emit(Instr::SetFuncName { func: t, key: k });
                                }
                                self.emit(Instr::DefineIndexed { obj, key: k, src: t });
                            }
                        }
                    }
                }
                Prop::Method { key, func } | Prop::Getter { key, func } | Prop::Setter { key, func } => {
                    let k = self.prop_key_reg(key)?;
                    let f = self.alloc()?;
                    let idx = self.function(func, None, false)?;
                    self.emit(Instr::LaterClosure { dst: f, idx });
                    self.emit(match p {
                        Prop::Method { .. } => Instr::DefineMethod { obj, key: k, func: f, flags: WEC },
                        Prop::Getter { .. } => Instr::DefineGetter { obj, key: k, func: f, flags: ENUMERABLE | CONFIGURABLE },
                        _ => Instr::DefineSetter { obj, key: k, func: f, flags: ENUMERABLE | CONFIGURABLE },
                    });
                }
                Prop::Spread(e) => {
                    let t = self.expr_tmp(e)?;
                    self.emit(Instr::CopyProps { obj, src: t });
                }
            }
            self.release(m);
        }
        self.emit(Instr::Move { dst, src: obj });
        Ok(())
    }

    // ---- Classes ----

    fn class(&mut self, c: &Class, dst: Reg, hint: Option<&str>) -> R<()> {
        // The decorators of the class are not in the class. They are evaluated first, with the mode of the code around.
        let m = self.mark();
        let class_decorators = if c.decorators.is_empty() { None } else { Some(self.decorator_list(&c.decorators)?) };
        let saved_strict = self.fs().strict;
        self.fs().strict = true;
        let r = self.class_inner(c, dst, hint, class_decorators);
        self.fs().strict = saved_strict;
        self.release(m);
        r
    }

    /// Evaluate the decorators in order into a new array: each decorator, then its `this` (the object of a member
    /// expression, as for a call). Return the register of the array.
    fn decorator_list(&mut self, decorators: &[Expr]) -> R<Reg> {
        let arr = self.alloc()?;
        self.emit(Instr::NewArray { dst: arr });
        for d in decorators {
            let m = self.mark();
            let base = self.alloc()?;
            let this = self.alloc()?;
            self.callee(d, base, this)?;
            self.emit(Instr::ArrayPush { arr, src: base });
            self.emit(Instr::ArrayPush { arr, src: this });
            self.release(m);
        }
        Ok(arr)
    }

    /// Complete the record of a decorated element (see `builtins::decorators::apply`) and add it to `elements`.
    /// `record` holds the decorators. `name` is the key of a public element. `values` are the functions of the element.
    /// `slot` is the slot of a field or an accessor (`field_slot`).
    fn decorator_record(&mut self, elements: Reg, record: Reg, m: &ClassMember, name: Option<Reg>, values: [Option<Reg>; 2], slot: Option<Reg>) -> R<()> {
        use crate::builtins::decorators::{PRIVATE, STATIC};
        let mk = self.mark();
        let t = self.alloc()?;
        let kind = match &m.kind {
            ClassMemberKind::Method(_) => 0,
            ClassMemberKind::Getter(_) => 1,
            ClassMemberKind::Setter(_) => 2,
            ClassMemberKind::Field(_) => 3,
            ClassMemberKind::Accessor { .. } => 4,
            ClassMemberKind::StaticBlock(_) => return Err("internal error: a static block has no decorators".into()),
        };
        let private = if matches!(m.key, PropName::Private(_)) { PRIVATE } else { 0 };
        self.emit(Instr::LoadInt { dst: t, v: kind | if m.is_static { STATIC } else { 0 } | private });
        self.emit(Instr::ArrayPush { arr: record, src: t });
        match (&m.key, name) {
            // The key of a private element is its private name.
            (PropName::Private(_), _) => {
                let k = self.prop_key_reg(&m.key)?;
                self.emit(Instr::ArrayPush { arr: record, src: k });
            }
            (_, Some(k)) => {
                self.emit(Instr::ArrayPush { arr: record, src: k });
            }
            _ => return Err("internal error: a decorated element has no key".into()),
        }
        for v in [values[0], values[1], slot] {
            match v {
                Some(v) => {
                    self.emit(Instr::ArrayPush { arr: record, src: v });
                }
                None => {
                    self.emit(Instr::LoadUndef { dst: t });
                    self.emit(Instr::ArrayPush { arr: record, src: t });
                }
            }
        }
        self.emit(Instr::ArrayPush { arr: elements, src: record });
        self.release(mk);
        Ok(())
    }

    /// Compile the body of a class. This function only calls the steps. Each step is a function with
    /// `#[inline(never)]`, and each kind of member too: a class in a class then has only the frames of the steps that
    /// run on the stack (`docs/js-engine-design.md`, section 5a).
    fn class_inner(&mut self, c: &Class, dst: Reg, hint: Option<&str>, class_decorators: Option<Reg>) -> R<()> {
        self.push_scope();
        let elements = self.class_private_names(c, class_decorators)?;
        let name = c.name.as_deref().or(hint).unwrap_or("");
        let parent = self.alloc()?;
        match &c.super_class {
            Some(sc) => self.expr(sc, parent)?,
            None => {
                self.emit(Instr::LoadEmpty { dst: parent });
            }
        }
        let ctor = self.alloc()?;
        let proto = self.alloc()?;
        let name_atom = self.class_constructor(c, name, ctor, parent, proto)?;
        let mut b = ClassBuild { ctor, proto, elements, fields: None, statics: Vec::new(), static_names: Vec::new(), kept: Vec::new() };
        self.class_private_methods(c, &mut b)?;
        self.class_method_initializers(c, &mut b)?;
        for (i, m) in c.members.iter().enumerate() {
            self.class_member(&mut b, i, m)?;
        }
        let class = self.class_end(c, b, class_decorators, name_atom)?;
        self.emit(Instr::Move { dst, src: class });
        self.pop_scope();
        Ok(())
    }

    /// Declare the name of the class and its private names. Return the register of the array of the records of the
    /// decorated elements, if the class has decorators.
    #[inline(never)]
    fn class_private_names(&mut self, c: &Class, class_decorators: Option<Reg>) -> R<Option<Reg>> {
        if let Some(n) = &c.name {
            self.declare_init(n, LKind::Const, true)?;
        }
        // Each private name is a hidden constant of the class scope. A getter and a setter share one name.
        let mut private_names: Vec<Name> = Vec::new();
        for m in &c.members {
            if let PropName::Private(n) = &m.key {
                let v = scope::private_var(n);
                if !private_names.contains(&v) {
                    private_names.push(v);
                }
            }
            if let ClassMemberKind::Accessor { storage, .. } = &m.kind {
                private_names.push(scope::private_var(storage));
            }
        }
        // The records of the decorated elements. The functions of decorated private methods stay in registers
        // until the record is made (`ClassBuild::kept`).
        let decorated = class_decorators.is_some() || c.members.iter().any(|m| !m.decorators.is_empty());
        let elements = if decorated {
            let a = self.alloc()?;
            self.emit(Instr::NewArray { dst: a });
            Some(a)
        } else {
            None
        };
        for v in &private_names {
            self.declare_init(v, LKind::Const, true)?;
            let mk = self.mark();
            let t = self.alloc()?;
            let atom = self.atom(v);
            self.emit(Instr::NewPrivateName { dst: t, atom });
            self.init_lexical(v, t)?;
            self.release(mk);
        }
        Ok(elements)
    }

    /// Compile the constructor and make the class: the constructor goes into `ctor`, the prototype into `proto`.
    /// Return the atom of the name of the class.
    #[inline(never)]
    fn class_constructor(&mut self, c: &Class, name: &str, ctor: Reg, parent: Reg, proto: Reg) -> R<Atom> {
        let synthesized;
        let ctor_fn: &Function = match &c.constructor {
            Some(f) => f,
            None => {
                synthesized = default_constructor(c);
                &synthesized
            }
        };
        let idx = self.function(ctor_fn, Some(name), false)?;
        // `toString` of a class is the source text of the whole class.
        let name_atom = self.atom(name);
        if let Some(p) = Rc::get_mut(self.fs().protos.last_mut().unwrap()) {
            p.span = c.span;
            p.name = name_atom;
        }
        self.emit(Instr::Closure { dst: ctor, idx });
        self.emit(Instr::ClassSetup { ctor, parent, proto });
        Ok(name_atom)
    }

    /// The private methods, getters, and setters. They come before the other members in the field list: an
    /// instance gets them before any field initializer runs.
    #[inline(never)]
    fn class_private_methods(&mut self, c: &Class, b: &mut ClassBuild) -> R<()> {
        let mut private_fns: Vec<(usize, &ClassMember, &Rc<Function>, u8)> = Vec::new();
        for (i, m) in c.members.iter().enumerate() {
            if !matches!(m.key, PropName::Private(_)) {
                continue;
            }
            match &m.kind {
                ClassMemberKind::Method(f) => private_fns.push((i, m, f, 1)),
                ClassMemberKind::Getter(f) => private_fns.push((i, m, f, 2)),
                ClassMemberKind::Setter(f) => private_fns.push((i, m, f, 3)),
                // A private accessor is a private getter and a private setter.
                ClassMemberKind::Accessor { getter, setter, .. } => {
                    private_fns.push((i, m, getter, 2));
                    private_fns.push((i, m, setter, 3));
                }
                _ => {}
            }
        }
        for (i, m, f, kind) in private_fns {
            self.class_private_method(b, i, m, f, kind)?;
        }
        Ok(())
    }

    /// One private method (`kind` 1), getter (2), or setter (3).
    #[inline(never)]
    fn class_private_method(&mut self, b: &mut ClassBuild, i: usize, m: &ClassMember, f: &Function, kind: u8) -> R<()> {
        let (ctor, proto) = (b.ctor, b.proto);
        let keep = if m.decorators.is_empty() {
            None
        } else {
            let r = self.alloc()?;
            b.kept.push((i, kind, r));
            Some(r)
        };
        let mk = self.mark();
        let k = self.prop_key_reg(&m.key)?;
        let fr = self.alloc()?;
        let PropName::Private(pn) = &m.key else { unreachable!() };
        let fname = match kind {
            1 => format!("#{pn}"),
            2 => format!("get #{pn}"),
            _ => format!("set #{pn}"),
        };
        let idx = self.function(f, Some(&fname), false)?;
        self.emit(Instr::Closure { dst: fr, idx });
        self.emit(Instr::SetHome { func: fr, home: if m.is_static { ctor } else { proto } });
        if m.is_static {
            self.emit(Instr::DefinePrivate { obj: ctor, key: k, src: fr, kind });
            if let Some(r) = keep {
                self.emit(Instr::Move { dst: r, src: fr });
            }
            self.release(mk);
        } else {
            self.release(mk);
            let arr = self.class_fields(b)?;
            let mk = self.mark();
            let t = self.alloc()?;
            self.emit(Instr::LoadInt { dst: t, v: kind as i32 + 1 });
            self.emit(Instr::ArrayPush { arr, src: t });
            let k = self.prop_key_reg(&m.key)?;
            self.emit(Instr::ArrayPush { arr, src: k });
            let idx = self.function(f, Some(&fname), false)?;
            self.emit(Instr::Closure { dst: t, idx });
            self.emit(Instr::SetHome { func: t, home: proto });
            self.emit(Instr::ArrayPush { arr, src: t });
            if let Some(r) = keep {
                self.emit(Instr::Move { dst: r, src: t });
            }
            self.release(mk);
        }
        Ok(())
    }

    /// The list of the extra initializers of the instance methods: an entry of the field list after the private
    /// methods (`builtins::decorators::METHOD_INITIALIZERS`). Only a class with a decorated instance method, getter,
    /// or setter has it.
    #[inline(never)]
    fn class_method_initializers(&mut self, c: &Class, b: &mut ClassBuild) -> R<()> {
        let method = |m: &ClassMember| matches!(m.kind, ClassMemberKind::Method(_) | ClassMemberKind::Getter(_) | ClassMemberKind::Setter(_));
        if b.elements.is_none() || !c.members.iter().any(|m| !m.is_static && !m.decorators.is_empty() && method(m)) {
            return Ok(());
        }
        let arr = self.class_fields(b)?;
        let mk = self.mark();
        let t = self.alloc()?;
        self.emit(Instr::LoadInt { dst: t, v: crate::builtins::decorators::METHOD_INITIALIZERS });
        self.emit(Instr::ArrayPush { arr, src: t });
        self.emit(Instr::NewArray { dst: t });
        self.emit(Instr::ArrayPush { arr, src: t });
        self.emit(Instr::LoadUndef { dst: t });
        self.emit(Instr::ArrayPush { arr, src: t });
        self.release(mk);
        Ok(())
    }

    /// A new slot for the decorators of a field or an accessor: an array that `builtins::decorators::apply` fills.
    /// An instance field gets an entry before its own entry in the field list `fields`
    /// (`builtins::decorators::FIELD_SLOT`). The register of the slot stays in use.
    fn field_slot(&mut self, fields: Option<Reg>) -> R<Reg> {
        let slot = self.alloc()?;
        self.emit(Instr::NewArray { dst: slot });
        if let Some(arr) = fields {
            let mk = self.mark();
            let t = self.alloc()?;
            self.emit(Instr::LoadInt { dst: t, v: crate::builtins::decorators::FIELD_SLOT });
            self.emit(Instr::ArrayPush { arr, src: t });
            self.emit(Instr::ArrayPush { arr, src: slot });
            self.emit(Instr::LoadUndef { dst: t });
            self.emit(Instr::ArrayPush { arr, src: t });
            self.release(mk);
        }
        Ok(slot)
    }

    /// The register of the field list of the class. The first call makes the list.
    fn class_fields(&mut self, b: &mut ClassBuild) -> R<Reg> {
        Ok(match b.fields {
            Some(a) => a,
            None => {
                let a = self.alloc()?;
                self.emit(Instr::NewArray { dst: a });
                b.fields = Some(a);
                a
            }
        })
    }

    /// One member of the class, in the order of the source.
    #[inline(never)]
    fn class_member(&mut self, b: &mut ClassBuild, i: usize, m: &ClassMember) -> R<()> {
        // The decorators of an element are evaluated before its key.
        let record = match b.elements {
            Some(_) if !m.decorators.is_empty() => Some(self.decorator_list(&m.decorators)?),
            _ => None,
        };
        match &m.kind {
            ClassMemberKind::Method(_) | ClassMemberKind::Getter(_) | ClassMemberKind::Setter(_) if matches!(m.key, PropName::Private(_)) => {
                if let (Some(e), Some(r)) = (b.elements, record) {
                    let f = b.kept.iter().find(|k| k.0 == i).map(|k| k.2);
                    self.decorator_record(e, r, m, None, [f, None], None)?;
                }
                Ok(())
            }
            ClassMemberKind::Method(f) | ClassMemberKind::Getter(f) | ClassMemberKind::Setter(f) => self.class_method(b, m, f, record),
            ClassMemberKind::Field(_) | ClassMemberKind::Accessor { .. } => self.class_field(b, i, m, record),
            ClassMemberKind::StaticBlock(f) => {
                let idx = self.function(f, None, false)?;
                b.statics.push(StaticElement { key: None, func: Some(idx), late_name: false, private: false, slot: None });
                Ok(())
            }
        }
    }

    /// A public method, getter, or setter.
    #[inline(never)]
    fn class_method(&mut self, b: &mut ClassBuild, m: &ClassMember, f: &Function, record: Option<Reg>) -> R<()> {
        let target = if m.is_static { b.ctor } else { b.proto };
        let mk = self.mark();
        let k = self.prop_key_reg(&m.key)?;
        let fr = self.alloc()?;
        let idx = self.function(f, None, false)?;
        // A decorator reads the function.
        self.emit(if b.elements.is_some() { Instr::Closure { dst: fr, idx } } else { Instr::LaterClosure { dst: fr, idx } });
        self.emit(match &m.kind {
            ClassMemberKind::Method(_) => Instr::DefineMethod { obj: target, key: k, func: fr, flags: WC },
            ClassMemberKind::Getter(_) => Instr::DefineGetter { obj: target, key: k, func: fr, flags: CONFIGURABLE },
            _ => Instr::DefineSetter { obj: target, key: k, func: fr, flags: CONFIGURABLE },
        });
        if let (Some(e), Some(r)) = (b.elements, record) {
            self.decorator_record(e, r, m, Some(k), [Some(fr), None], None)?;
        }
        self.release(mk);
        Ok(())
    }

    /// A field or an accessor (`accessor x`).
    #[inline(never)]
    fn class_field(&mut self, b: &mut ClassBuild, i: usize, m: &ClassMember, record: Option<Reg>) -> R<()> {
        let (init, is_accessor) = match &m.kind {
            ClassMemberKind::Accessor { init, .. } => (init, true),
            ClassMemberKind::Field(init) => (init, false),
            _ => unreachable!(),
        };
        // An anonymous function gets the name of the field. A key that is not a literal string gives the name at run time.
        let fname = match &m.key {
            PropName::Str(s) => Some(String::from_utf16_lossy(s)),
            PropName::Private(n) => Some(format!("#{n}")),
            _ => None,
        };
        let late_name = fname.is_none() && matches!(init.as_ref().map(|f| f.body.as_slice()), Some([Stmt::Return(Some(e))]) if is_anon_fn(e));
        let init_idx = match init {
            Some(f) => Some(self.function(f, fname.as_deref(), false)?),
            None => None,
        };
        if is_accessor {
            self.class_accessor(b, i, m, record, init_idx, late_name)
        } else {
            self.class_field_value(b, m, record, init_idx, late_name)
        }
    }

    /// The getter, the setter, and the private field of an accessor. `init_idx` is the function of the initial
    /// value.
    #[inline(never)]
    fn class_accessor(&mut self, b: &mut ClassBuild, i: usize, m: &ClassMember, record: Option<Reg>, init_idx: Option<u32>, late_name: bool) -> R<()> {
        let (proto, elements) = (b.proto, b.elements);
        let target = if m.is_static { b.ctor } else { proto };
        let ClassMemberKind::Accessor { storage, getter, setter, .. } = &m.kind else { unreachable!() };
        // The key of the accessor is evaluated one time. The getter and the setter go on the
        // target as for `get` and `set`. The value is in a private field with the name `storage`.
        let public = !matches!(m.key, PropName::Private(_));
        if !m.is_static && b.fields.is_none() {
            let a = self.alloc()?;
            self.emit(Instr::NewArray { dst: a });
            b.fields = Some(a);
        }
        // The register of a static key stays in use: the static field can need it for the name of a function.
        let static_key = if public && m.is_static { Some(self.prop_key_reg(&m.key)?) } else { None };
        // The slot of the decorators stays in use too. An instance accessor gets the entry of its slot before its
        // own entries in the field list.
        let slot = match (elements, record) {
            (Some(_), Some(_)) => Some(self.field_slot(if m.is_static { None } else { b.fields })?),
            _ => None,
        };
        let mk = self.mark();
        let k = match static_key {
            None if public => Some(self.prop_key_reg(&m.key)?),
            k => k,
        };
        let kept_fn = |kind: u8| b.kept.iter().find(|k| k.0 == i && k.1 == kind).map(|k| k.2);
        let (mut g, mut s) = (kept_fn(2), kept_fn(3));
        if let Some(k) = k {
            let (gr, sr) = (self.alloc()?, self.alloc()?);
            let idx = self.function(getter, None, false)?;
            self.emit(Instr::Closure { dst: gr, idx });
            self.emit(Instr::DefineGetter { obj: target, key: k, func: gr, flags: CONFIGURABLE });
            let idx = self.function(setter, None, false)?;
            self.emit(Instr::Closure { dst: sr, idx });
            self.emit(Instr::DefineSetter { obj: target, key: k, func: sr, flags: CONFIGURABLE });
            (g, s) = (Some(gr), Some(sr));
        }
        if let (Some(e), Some(r)) = (elements, record) {
            self.decorator_record(e, r, m, k, [g, s], slot)?;
        }
        let storage_key = PropName::Private(storage.clone());
        // The key that gives its name to an anonymous function, if the name is not known now.
        let name_key = if late_name { k } else { None };
        if m.is_static {
            self.release(mk);
            let sk = self.prop_key_reg(&storage_key)?;
            b.static_names.push((b.statics.len(), name_key));
            b.statics.push(StaticElement { key: Some(sk), func: init_idx, late_name: false, private: true, slot });
        } else if let Some(arr) = b.fields {
            let t = self.alloc()?;
            if let Some(k) = name_key {
                self.emit(Instr::LoadInt { dst: t, v: 5 });
                self.emit(Instr::ArrayPush { arr, src: t });
                self.emit(Instr::ArrayPush { arr, src: k });
                self.emit(Instr::ArrayPush { arr, src: k });
            }
            self.emit(Instr::LoadInt { dst: t, v: 1 });
            self.emit(Instr::ArrayPush { arr, src: t });
            let sk = self.prop_key_reg(&storage_key)?;
            self.emit(Instr::ArrayPush { arr, src: sk });
            match init_idx {
                Some(idx) => {
                    self.emit(Instr::Closure { dst: t, idx });
                    self.emit(Instr::SetHome { func: t, home: proto });
                }
                None => {
                    self.emit(Instr::LoadUndef { dst: t });
                }
            }
            self.emit(Instr::ArrayPush { arr, src: t });
            self.release(mk);
        }
        Ok(())
    }

    /// The key and the initial value of a field. `init_idx` is the function of the initial value.
    #[inline(never)]
    fn class_field_value(&mut self, b: &mut ClassBuild, m: &ClassMember, record: Option<Reg>, init_idx: Option<u32>, late_name: bool) -> R<()> {
        let (proto, elements) = (b.proto, b.elements);
        if m.is_static {
            let k = self.prop_key_reg(&m.key)?;
            let slot = match (elements, record) {
                (Some(e), Some(r)) => {
                    let slot = self.field_slot(None)?;
                    self.decorator_record(e, r, m, Some(k), [None, None], Some(slot))?;
                    Some(slot)
                }
                _ => None,
            };
            b.statics.push(StaticElement { key: Some(k), func: init_idx, late_name, private: matches!(m.key, PropName::Private(_)), slot });
        } else {
            let arr = self.class_fields(b)?;
            let slot = if elements.is_some() && record.is_some() { Some(self.field_slot(Some(arr))?) } else { None };
            let mk = self.mark();
            let t = self.alloc()?;
            let kind = if matches!(m.key, PropName::Private(_)) { 1 } else { 0 };
            self.emit(Instr::LoadInt { dst: t, v: if late_name { kind | 8 } else { kind } });
            self.emit(Instr::ArrayPush { arr, src: t });
            let k = self.prop_key_reg(&m.key)?;
            self.emit(Instr::ArrayPush { arr, src: k });
            if let (Some(e), Some(r)) = (elements, record) {
                self.decorator_record(e, r, m, Some(k), [None, None], slot)?;
            }
            let fr = self.alloc()?;
            match init_idx {
                Some(idx) => {
                    self.emit(Instr::Closure { dst: fr, idx });
                    self.emit(Instr::SetHome { func: fr, home: proto });
                }
                None => {
                    self.emit(Instr::LoadUndef { dst: fr });
                }
            }
            self.emit(Instr::ArrayPush { arr, src: fr });
            self.release(mk);
        }
        Ok(())
    }

    /// The end of a class: the field list, the decorators, the name of the class, and the static fields and blocks.
    /// Return the register of the class: a class decorator can give another class.
    #[inline(never)]
    fn class_end(&mut self, c: &Class, b: ClassBuild, class_decorators: Option<Reg>, name_atom: Atom) -> R<Reg> {
        let ctor = b.ctor;
        if let Some(arr) = b.fields {
            self.emit(Instr::SetFields { ctor, func: arr });
        }
        // The class that the code after the decorators sees, and the lists of the extra initializers of the static
        // methods and of the class. The registers stay in use.
        let mut class = ctor;
        let mut initializers = None;
        if let Some(elements) = b.elements {
            // The decorators run after the elements are defined, and before the name of the class is initialized.
            let class_decorators = match class_decorators {
                Some(d) => {
                    let mk = self.mark();
                    let t = self.alloc()?;
                    self.emit(Instr::LoadStr { dst: t, atom: name_atom });
                    self.emit(Instr::ArrayPush { arr: d, src: t });
                    self.release(mk);
                    d
                }
                None => {
                    let t = self.alloc()?;
                    self.emit(Instr::LoadUndef { dst: t });
                    t
                }
            };
            class = self.alloc()?;
            self.emit(Instr::Move { dst: class, src: ctor });
            self.emit(Instr::ApplyDecorators { elements, class, class_decorators, derived: c.super_class.is_some() });
            initializers = Some((elements, class_decorators));
        }
        if let Some(n) = &c.name {
            self.init_lexical(n, class)?;
        }
        if let Some((statics, _)) = initializers {
            self.emit(Instr::RunInitializers { list: statics, this: class });
        }
        // The static fields and blocks run with the class of the decorators as `this`. Their home object is the
        // class of the source.
        for (i, StaticElement { key: k, func: idx, late_name, private: is_private, slot }) in b.statics.into_iter().enumerate() {
            let name_key = b.static_names.iter().find(|n| n.0 == i).and_then(|n| n.1);
            let mk = self.mark();
            let base = self.alloc()?;
            let this = self.alloc()?;
            let v = self.alloc()?;
            match idx {
                Some(idx) => {
                    self.emit(Instr::Closure { dst: base, idx });
                    self.emit(Instr::SetHome { func: base, home: ctor });
                    self.emit(Instr::Move { dst: this, src: class });
                    self.emit(Instr::Call { dst: v, base, argc: 0 });
                }
                None => {
                    self.emit(Instr::LoadUndef { dst: v });
                }
            }
            if let Some(k) = k {
                if late_name {
                    self.emit(Instr::SetFuncName { func: v, key: k });
                }
                if let Some(nk) = name_key {
                    self.emit(Instr::SetFuncName { func: v, key: nk });
                }
                if let Some(slot) = slot {
                    self.emit(Instr::FieldInitializers { slot, this: class, value: v, done: false });
                }
                if is_private {
                    self.emit(Instr::DefinePrivate { obj: class, key: k, src: v, kind: 0 });
                } else {
                    self.emit(Instr::DefineIndexed { obj: class, key: k, src: v });
                }
                if let Some(slot) = slot {
                    self.emit(Instr::FieldInitializers { slot, this: class, value: v, done: true });
                }
            }
            self.release(mk);
        }
        if let Some((_, class_initializers)) = initializers {
            self.emit(Instr::RunInitializers { list: class_initializers, this: class });
        }
        Ok(class)
    }
}
