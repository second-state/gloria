//! The syntax tree. The parser makes it. The bytecode compiler reads it.
//!
//! Rules:
//! - The name of an identifier is a `Name` (`Rc<str>`). The value of a string literal is UTF-16 (`JsStr`), because it can contain lone surrogates.
//! - The parser does all early error checks. The compiler does not check syntax again.
//! - A position is a UTF-8 byte offset in the source.

use std::rc::Rc;

pub type Name = Rc<str>;
pub type JsStr = Rc<[u16]>;

#[derive(Debug, Clone)]
pub struct Program {
    pub body: Vec<Stmt>,
    /// The source starts with `"use strict"`, or it is a module.
    pub strict: bool,
    pub is_module: bool,
    /// The position of each regular expression literal in the source, in increasing order. A second parse of a
    /// function needs them (`parser/skip.rs`).
    pub regexps: Box<[u32]>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Empty,
    /// Not a statement of the source text. The parser puts it before each statement of a statement list.
    /// It holds the position of that statement. The compiler records the position for the code that follows.
    Pos(u32),
    Debugger,
    Expr(Expr),
    Block(Vec<Stmt>),
    VarDecl(VarDecl),
    /// A function declaration. `name` is always present.
    Function(Rc<Function>),
    /// A class declaration. `name` is always present.
    Class(Rc<Class>),
    If { test: Expr, cons: Box<Stmt>, alt: Option<Box<Stmt>> },
    For { init: Option<ForInit>, test: Option<Expr>, update: Option<Expr>, body: Box<Stmt> },
    ForIn { left: ForTarget, right: Expr, body: Box<Stmt> },
    ForOf { left: ForTarget, right: Expr, body: Box<Stmt>, is_await: bool },
    While { test: Expr, body: Box<Stmt> },
    DoWhile { body: Box<Stmt>, test: Expr },
    Return(Option<Expr>),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr),
    Try { block: Vec<Stmt>, handler: Option<CatchClause>, finalizer: Option<Rc<Vec<Stmt>>> },
    Switch { disc: Expr, cases: Vec<SwitchCase> },
    Labeled { label: Name, body: Box<Stmt> },
    With { object: Expr, body: Box<Stmt> },
}

#[derive(Debug, Clone)]
pub struct CatchClause {
    /// `None` for `catch {}` without a parameter.
    pub param: Option<Pattern>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub struct SwitchCase {
    /// `None` for `default:`.
    pub test: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
    /// `using x = ...`. The binding is constant. The end of the scope disposes the value.
    Using,
    /// `await using x = ...`.
    AwaitUsing,
}

impl VarKind {
    /// The binding cannot be assigned.
    pub fn is_const(self) -> bool {
        !matches!(self, VarKind::Var | VarKind::Let)
    }
    pub fn is_using(self) -> bool {
        matches!(self, VarKind::Using | VarKind::AwaitUsing)
    }
}

#[derive(Debug, Clone)]
pub struct VarDecl {
    pub kind: VarKind,
    pub decls: Vec<Declarator>,
}

#[derive(Debug, Clone)]
pub struct Declarator {
    pub target: Pattern,
    pub init: Option<Expr>,
}

#[derive(Debug, Clone)]
pub enum ForInit {
    VarDecl(VarDecl),
    Expr(Expr),
}

/// The X in `for (X in ...)` and `for (X of ...)`.
#[derive(Debug, Clone)]
pub enum ForTarget {
    /// `for (var x of ...)`. `init` is present only in `for (var x = 1 in o)` (a legacy form in sloppy mode).
    Decl { kind: VarKind, target: Pattern, init: Option<Expr> },
    /// `for (x of ...)`, `for ([a, b] of ...)`, `for (o.p of ...)`.
    Pattern(Pattern),
}

/// A binding target or an assignment target.
///
/// In a declaration (`var`, `let`, parameters, `catch`), a leaf is always `Ident`.
/// In an assignment (`[a.b, c] = x`), a leaf can also be `Expr`: a member expression.
/// In sloppy mode, the full target of an assignment can also be a call (`f() = 1`). It throws ReferenceError at run time.
#[derive(Debug, Clone)]
pub enum Pattern {
    Ident(Name),
    /// Only in an assignment. `Expr::Member`, `Expr::SuperMember`, or `Expr::Call` (sloppy mode only).
    Expr(Box<Expr>),
    Array { elems: Vec<Option<PatElem>>, rest: Option<Box<Pattern>> },
    Object { props: Vec<PatProp>, rest: Option<Box<Pattern>> },
}

#[derive(Debug, Clone)]
pub struct PatElem {
    pub target: Pattern,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct PatProp {
    pub key: PropName,
    pub target: Pattern,
    pub default: Option<Expr>,
}

/// The name of a property in an object literal, a class or a pattern.
#[derive(Debug, Clone)]
pub enum PropName {
    /// Identifiers and string literals are both here: `{a: 1}`, `{"a": 1}`.
    Str(JsStr),
    /// `{1: x}`, `{1.5: x}`.
    Num(f64),
    /// `{[expr]: x}`.
    Computed(Box<Expr>),
    /// `#x`. Only in a class. The name does not include `#`.
    Private(Name),
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Str(JsStr),
    Bool(bool),
    Null,
    /// A string of decimal digits without the final `n`. Hexadecimal and other radixes are already converted to decimal.
    BigInt(Rc<str>),
    /// `compiled` is the pattern that the parser compiled to find early errors.
    Regex { pattern: JsStr, flags: JsStr, compiled: Rc<crate::regexp::Regex> },
    /// A template without a tag. `quasis.len() == exprs.len() + 1`.
    Template { quasis: Vec<JsStr>, exprs: Vec<Expr> },
    /// A tagged template. In `cooked`, a part with an invalid escape is `None`.
    TaggedTemplate { tag: Box<Expr>, cooked: Vec<Option<JsStr>>, raw: Vec<JsStr>, exprs: Vec<Expr> },
    Ident(Name),
    This,
    NewTarget,
    ImportMeta,
    Array(Vec<ArrayElem>),
    Object(Vec<Prop>),
    /// Function expressions and arrow functions.
    Function(Rc<Function>),
    Class(Rc<Class>),
    Unary { op: UnaryOp, arg: Box<Expr> },
    Update { op: UpdateOp, prefix: bool, arg: Box<Expr> },
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr> },
    Logical { op: LogicalOp, left: Box<Expr>, right: Box<Expr> },
    /// If `op` is `None`, this is `=`, and `target` can be a pattern. If not, `target` is `Ident` or `Expr`.
    Assign { op: Option<AssignOp>, target: Box<Pattern>, value: Box<Expr> },
    Cond { test: Box<Expr>, cons: Box<Expr>, alt: Box<Expr> },
    /// `optional` tells if `?.` is before this link. `pos` is the position of the `(`. An error of the call reports it.
    Call { callee: Box<Expr>, args: Vec<Arg>, optional: bool, pos: u32 },
    /// `pos` is the position of the expression after `new`.
    New { callee: Box<Expr>, args: Vec<Arg>, pos: u32 },
    /// `pos` is the position of the property name or of the `[`.
    Member { object: Box<Expr>, prop: MemberProp, optional: bool, pos: u32 },
    /// Wraps a full `a?.b.c` chain. If one link short-circuits, the value of the full chain is `undefined`.
    OptionalChain(Box<Expr>),
    SuperMember(MemberProp),
    SuperCall(Vec<Arg>),
    Seq(Vec<Expr>),
    Yield { arg: Option<Box<Expr>>, delegate: bool },
    Await(Box<Expr>),
    /// `import(x)`.
    ImportCall(Box<Expr>),
    /// `import(x, options)`. With one argument only, the parser gives `ImportCall`.
    ImportCallWithOptions { specifier: Box<Expr>, options: Box<Expr> },
    /// `import.defer(x)` and `import.source(x)`, with the optional second argument.
    ImportPhaseCall { phase: ImportPhase, specifier: Box<Expr>, options: Option<Box<Expr>> },
    /// `#x in obj`.
    PrivateIn { name: Name, object: Box<Expr> },
}

#[derive(Debug, Clone)]
pub enum MemberProp {
    /// `a.b`
    Name(Name),
    /// `a[b]`
    Computed(Box<Expr>),
    /// `a.#b`
    Private(Name),
}

#[derive(Debug, Clone)]
pub enum ArrayElem {
    /// The hole in `[, x]`.
    Hole,
    Expr(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Arg {
    Expr(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Prop {
    /// `a: 1`, `a` (shorthand: `value` is `Expr::Ident`), `[k]: v`.
    /// `is_proto` is true for a property that is not computed, is not shorthand, and has the name `__proto__`. It sets the prototype.
    Init { key: PropName, value: Expr, is_proto: bool },
    Method { key: PropName, func: Rc<Function> },
    Getter { key: PropName, func: Rc<Function> },
    Setter { key: PropName, func: Rc<Function> },
    Spread(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    Shl,
    Shr,
    UShr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Instanceof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOp {
    And,
    Or,
    Nullish,
}

/// Compound assignment. `a += b` is `Binary(Add)`. `a &&= b` is `Logical(And)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Binary(BinaryOp),
    Logical(LogicalOp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    /// Function declarations and function expressions.
    Normal,
    Arrow,
    /// Methods, getters and setters in object literals and classes. `new` is not permitted on them. They can use `super.x`.
    Method,
    Getter,
    Setter,
    /// The constructor of a class without `extends`.
    ClassConstructor,
    /// The constructor of a class with `extends`. It can use `super()`.
    DerivedConstructor,
    /// Class field initializers and static blocks. The parser wraps each one in a function.
    ClassFieldInit,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub target: Pattern,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: Option<Name>,
    pub kind: FunctionKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub params: Vec<Param>,
    pub rest: Option<Pattern>,
    /// The expression body of an arrow function becomes one `Stmt::Return`.
    pub body: Vec<Stmt>,
    pub strict: bool,
    /// All parameters are identifiers without defaults, and there is no rest parameter.
    pub simple_params: bool,
    /// The body (without nested non-arrow functions) calls `eval(...)` directly.
    pub has_direct_eval: bool,
    /// The body or the parameters (without nested non-arrow functions) use the name `arguments`.
    pub uses_arguments: bool,
    /// The body or the parameters (without nested non-arrow functions) use `this`, `super` or `new.target`.
    pub uses_this: bool,
    /// The range `[start, end)` in the source, for `Function.prototype.toString`.
    pub span: (u32, u32),
    /// The position of the `(` of the parameters. `NO_PARENS` for an arrow function, and for a function that has no
    /// text of its own (a field initializer, for example).
    pub params_at: u32,
    /// All names that the function and the functions in it mention (`scope::all_names` fills it at its first call).
    pub names: std::cell::OnceCell<std::collections::HashSet<Name>>,
    /// The parser did not read the body (`parser::EvalOuter::skip_bodies`). `body` is empty, and `names` has each name
    /// that the text of the body can mention: more names than the body mentions, never fewer.
    pub body_skipped: bool,
}

/// See `Function::params_at`.
pub const NO_PARENS: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub struct Class {
    pub name: Option<Name>,
    pub super_class: Option<Expr>,
    /// `None` if the class has no written constructor.
    pub constructor: Option<Rc<Function>>,
    pub members: Vec<ClassMember>,
    /// The decorators before `class`, in source order.
    pub decorators: Vec<Expr>,
    pub span: (u32, u32),
}

#[derive(Debug, Clone)]
pub struct ClassMember {
    pub key: PropName,
    pub is_static: bool,
    pub kind: ClassMemberKind,
    /// The decorators of the member, in source order.
    pub decorators: Vec<Expr>,
}

#[derive(Debug, Clone)]
pub enum ClassMemberKind {
    Method(Rc<Function>),
    Getter(Rc<Function>),
    Setter(Rc<Function>),
    /// A field. The initializer becomes a `ClassFieldInit` function whose body is one `Return`. `None` if there is no initializer.
    Field(Option<Rc<Function>>),
    /// `static { ... }`. `key` is not used (it is `PropName::Num(0.0)`).
    StaticBlock(Rc<Function>),
    /// `accessor x = init`. The value is in a private field with the name `storage`. No source text can
    /// contain this name. `getter` and `setter` read and write the field. `init` is as for `Field`.
    Accessor { storage: Name, init: Option<Rc<Function>>, getter: Rc<Function>, setter: Rc<Function> },
}

/// A parsed module: the body and the import and export entries.
///
/// The parser changes each module item into an ordinary statement and records the entry here:
/// - An `import` declaration becomes `Stmt::Empty`.
/// - `export var x`, `export function f() {}` and the other declarations stay as the declaration.
/// - `export default <expression>` becomes `const default = <expression>`. The name `default` is a
///   reserved word. Thus no other binding can have this name.
/// - `export default function () {}` and `export default class {}` get the name `default`.
#[derive(Debug, Clone)]
pub struct Module {
    pub program: Program,
    /// The modules that this module requests, in source order, without duplicates.
    pub requests: Vec<ModuleRequest>,
    pub imports: Vec<ImportEntry>,
    pub exports: Vec<ExportEntry>,
    /// The top level of the module contains `await` or `for await`.
    pub has_tla: bool,
}

/// The phase of an import: how far the engine processes the module that the import requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    /// An ordinary import. The engine evaluates the module before the importer.
    Evaluation,
    /// `import defer * as ns from` and `import.defer()`. The engine links the module.
    /// It evaluates the module at the first read of a property of the namespace object.
    Defer,
    /// `import source x from` and `import.source()`. The engine only loads the module.
    Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleRequest {
    pub specifier: Name,
    /// The import attributes (`with { type: "json" }`), sorted by key.
    pub attributes: Vec<(Name, Name)>,
    pub phase: ImportPhase,
}

/// The import name of `import source x from`. It is not an identifier, thus no export has this name.
pub const SOURCE_BINDING: &str = "*source*";

#[derive(Debug, Clone)]
pub struct ImportEntry {
    /// The index in `Module::requests`.
    pub request: u32,
    /// The name that the other module exports. `None` for `import * as ns`.
    /// `SOURCE_BINDING` for `import source x from`: the binding is the module source object of the other module.
    pub name: Option<Name>,
    pub local: Name,
}

#[derive(Debug, Clone)]
pub enum ExportEntry {
    /// The module exports its own binding `local` with the name `export`.
    Local { export: Name, local: Name },
    /// The module exports again a name of another module. If `name` is `None`, the value is the
    /// namespace object of the other module (`export * as ns from`). If `name` is `SOURCE_BINDING`,
    /// the value is the module source object of the other module.
    Indirect { export: Name, request: u32, name: Option<Name> },
    /// `export * from`.
    Star { request: u32 },
}
