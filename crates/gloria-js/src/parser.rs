//! The parser: source text in, syntax tree out.
//!
//! Recursive descent. All early errors are found here.
//! - `parser/expr.rs`: expressions.
//! - `parser/stmt.rs`: statements.
//! - `parser/func.rs`: functions, classes, binding patterns.

mod expr;
mod func;
mod module;
mod skip;
mod stmt;

pub use skip::{check_second_parse, check_skipped_bodies};
use stmt::Ctx;

use crate::ast::{Expr, Function, FunctionKind, Module, Name, Param, Pattern, Program};
use crate::lexer::{Kw, Lexer, LoneSurrogates, Tk, Token};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The cause of a parse failure.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    /// A syntax error or an early error. `name` is `SyntaxError` (very rarely `ReferenceError`).
    Syntax {
        name: &'static str,
        message: String,
        pos: u32,
    },
    /// The syntax is valid JS, but the parser does not support it yet.
    Unsupported(String),
}

type R<T> = Result<T, ParseError>;

/// Parse the source as a script. `force_strict` is for direct `eval` and the Function constructor.
pub fn parse_script(source: &str, force_strict: bool) -> Result<Program, ParseError> {
    if source.len() >= u32::MAX as usize {
        return Err(ParseError::Unsupported("source is larger than 4 GB".into()));
    }
    parse_eval(source, &EvalOuter { strict: force_strict, ..EvalOuter::default() })
}

/// What the code around a direct `eval` permits in the eval code.
#[derive(Debug, Clone, Default)]
pub struct EvalOuter {
    /// The code around the call is strict.
    pub strict: bool,
    /// `new.target` is permitted: the call is in a function that is not an arrow function.
    pub new_target: bool,
    /// `super.x` is permitted.
    pub super_prop: bool,
    /// `super()` is permitted.
    pub super_call: bool,
    /// `arguments` is not permitted: the call is in a class field initializer or a static block.
    pub no_arguments: bool,
    /// The private names of the enclosing classes, without `#`.
    pub private_names: Vec<String>,
    /// The lone surrogates of the source. See `lexer::source_from_utf16`.
    pub lone_surrogates: Vec<(u32, u16)>,
    /// The source is a trusted text of the host: the parser does not read the bodies of the functions in a function
    /// (`parser/skip.rs`). It does not find the early errors in these bodies.
    pub skip_bodies: bool,
}

/// Parse the source of a direct `eval`. `outer` describes the code around the call.
pub fn parse_eval(source: &str, outer: &EvalOuter) -> Result<Program, ParseError> {
    if source.len() >= u32::MAX as usize {
        return Err(ParseError::Unsupported("source is larger than 4 GB".into()));
    }
    parse_script_with(source, outer)
}

fn parse_script_with(source: &str, outer: &EvalOuter) -> Result<Program, ParseError> {
    let mut p = Parser::new(source, &outer.lone_surrogates, false)?;
    p.skip_bodies = outer.skip_bodies;
    p.f.strict = outer.strict;
    p.f.new_target = outer.new_target;
    p.f.super_prop = outer.super_prop;
    p.f.super_call = outer.super_call;
    p.f.no_arguments = outer.no_arguments;
    if !outer.private_names.is_empty() {
        let mut class = ClassScope::default();
        for n in &outer.private_names {
            class.declared.insert(n.as_str().into(), PRIV_OTHER);
        }
        p.classes.push(class);
    }
    p.scopes.push(Scope::new(true));
    let body = p.parse_body(Tk::Eof, true)?;
    p.pop_class()?;
    Ok(Program {
        body,
        strict: p.f.strict,
        is_module: false,
        regexps: p.regexp_positions(),
    })
}

/// A function in a source text that the parser accepted before.
pub struct FunctionAt {
    pub name: Option<Name>,
    pub kind: FunctionKind,
    pub is_async: bool,
    pub is_generator: bool,
    /// See `Function::span`.
    pub start: u32,
    /// See `Function::params_at`.
    pub params_at: u32,
    /// The end of the function. The parser does not read the text after it: `x => x` at the head of a `for` can
    /// have an `in` after it that is not an operator.
    pub end: u32,
    /// The function is strict code.
    pub strict: bool,
    /// The text is a module.
    pub is_module: bool,
}

/// Parse one function of `source` again. The first parse of the full text found the early errors that need the code
/// around the function. Thus this parse permits each form that only some places permit. With `skip_bodies`, the
/// parser does not read the bodies of the functions in the function (`parser/skip.rs`). `regexps` has the positions of the regular expression
/// literals of the text (`Program::regexps`), or `None` for a text of the host.
pub fn parse_function_at(source: &str, at: &FunctionAt, skip_bodies: bool, regexps: Option<&[u32]>) -> Result<Rc<Function>, ParseError> {
    let arrow = at.kind == FunctionKind::Arrow;
    let mut p = Parser::start_at(&source[..at.end as usize], &[], at.is_module, if arrow { at.start } else { at.params_at })?;
    p.skip_bodies = skip_bodies;
    p.known_regexps = regexps;
    p.f = FnState { strict: at.strict, super_prop: true, super_call: true, new_target: true, in_function: true, ..FnState::default() };
    p.scopes.push(Scope::new(true));
    // The private names go into this class. Nothing reads them: the first parse checked them.
    p.classes.push(ClassScope::default());
    if !arrow {
        // The last item: the first parse checked the name.
        let name = at.name.clone().map(|n| (n, at.start, true));
        return p.parse_function_rest(name, at.kind, at.is_async, at.is_generator, at.start);
    }
    match p.parse_assign(None)? {
        Expr::Function(f) => Ok(f),
        _ => p.err(at.start, "an arrow function must be here"),
    }
}

/// Parse the source as a module.
pub fn parse_module(source: &str) -> Result<Module, ParseError> {
    if source.len() >= u32::MAX as usize {
        return Err(ParseError::Unsupported("source is larger than 4 GB".into()));
    }
    let mut p = Parser::new(source, &[], true)?;
    p.f.strict = true;
    p.f.await_kw = true;
    p.scopes.push(Scope::new(true));
    p.parse_module_items()
}

/// The nesting limit. Above it, the parser reports a syntax error.
const MAX_DEPTH: u32 = 2000;
/// The length limit of one chain (`a + b + c`, `a.b.c`). In the syntax tree, each link of a chain is one more level.
/// A very long chain causes a stack overflow in code that reads the tree recursively. This includes the drop of the tree.
const MAX_CHAIN: u32 = 10_000;
/// The message for a chain that is too long for `MAX_CHAIN` or for the stack (`Parser::check_chain`).
pub(crate) const TOO_LONG: &str = "expression too long";
/// The free stack that the parser needs for each link of a chain. It is two times the stack that the drop of the
/// tree uses for one level. The drop is the only code that reads the tree recursively without the guard: it runs
/// where the parser started, and the tree that this rule permits needs less stack than the parser had there.
const CHAIN_LINK_STACK: usize = 256;

/// How a name is bound in a scope.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    /// `let`, `const`, `class`.
    Lexical,
    /// A function declaration in a block. Sloppy mode permits duplicates.
    BlockFn,
    Param,
    /// `catch (e)`. `var e` can have the same name.
    CatchSimple,
    /// `catch ([e])`, `catch ({e})`.
    CatchPattern,
}

struct Scope {
    /// A function body, the top level of a script, a static block: `var` stops here.
    is_fn: bool,
    lex: HashMap<Name, Bind>,
    /// The `var` names declared in this scope or in inner scopes.
    vars: HashSet<Name>,
}

impl Scope {
    fn new(is_fn: bool) -> Scope {
        Scope {
            is_fn,
            lex: HashMap::new(),
            vars: HashSet::new(),
        }
    }
}

/// How a private name is declared (bit flags).
const PRIV_GET: u8 = 1;
const PRIV_SET: u8 = 2;
const PRIV_OTHER: u8 = 4;
const PRIV_STATIC: u8 = 8;

#[derive(Default)]
struct ClassScope {
    declared: HashMap<Name, u8>,
    /// The private names that are used. The end of the class checks that they are declared.
    used: Vec<(Name, u32)>,
}

/// The state of the current function. A new function gets a new state.
#[derive(Clone, Default)]
struct FnState {
    strict: bool,
    /// `yield` is a keyword (in a generator).
    yield_kw: bool,
    /// `await` is a keyword (in an async function).
    await_kw: bool,
    /// `await` is not permitted as an identifier (in a class static block).
    await_reserved: bool,
    /// `return` is permitted.
    in_function: bool,
    super_prop: bool,
    super_call: bool,
    new_target: bool,
    /// `arguments` is not permitted (in a class field initializer and in a static block).
    no_arguments: bool,
    uses_this: bool,
    uses_arguments: bool,
    has_direct_eval: bool,
    /// The enclosing labels. The second item tells if the label marks a loop.
    labels: Vec<(Name, bool)>,
    /// The number of enclosing loops.
    loops: u32,
    /// The number of enclosing loops and `switch` statements.
    breakable: u32,
}

/// Things that are not permitted in arrow parameters. The parser reads them as expressions first and records the positions. It reports the error when it knows that this is an arrow function.
#[derive(Clone, Copy, Default)]
struct Track {
    yield_expr: Option<u32>,
    await_expr: Option<u32>,
    await_ident: Option<u32>,
}

impl Track {
    fn merge(&mut self, o: Track) {
        self.yield_expr = self.yield_expr.or(o.yield_expr);
        self.await_expr = self.await_expr.or(o.await_expr);
        self.await_ident = self.await_ident.or(o.await_ident);
    }
}

/// The parameters of a function while the parser reads its body.
#[derive(Default)]
struct Params {
    list: Vec<Param>,
    rest: Option<Pattern>,
    /// The names that the parameters bind.
    names: Vec<Name>,
    /// The parameters are simple: names without defaults and without a rest parameter.
    simple: bool,
    /// The position for an error of a parameter name.
    pos: u32,
}

/// The state of the outer function while the parser reads an inner function or a class element. The end of the
/// inner function puts it back.
struct Outer {
    f: FnState,
    track: Track,
    allow_in: bool,
}

struct Parser<'a> {
    lx: Lexer<'a>,
    /// The decorators that were read before `class` or before `export`. The next `parse_class` takes them.
    pending_decorators: Vec<crate::ast::Expr>,
    /// The position of the first of them, if they are directly before `class`.
    pending_decorators_start: Option<u32>,
    src: &'a str,
    tok: Token,
    /// The end of the previous token.
    prev_end: u32,
    f: FnState,
    scopes: Vec<Scope>,
    classes: Vec<ClassScope>,
    depth: u32,
    /// The stack position at the start of the parse.
    /// An `async` without an escape is at this position. It can start an async arrow function.
    async_at: u32,
    /// `in` is permitted as an operator (not in a `for` head).
    allow_in: bool,
    /// A `(` or an identifier at this position can start arrow parameters.
    potential_arrow_at: u32,
    /// The end of the last arrow function. An operator must not follow an arrow function.
    arrow_end: u32,
    track: Track,
    /// The length of the longest chain in the expression that was parsed last.
    chain: u32,
    /// The position of the first legacy octal escape in the directive prologue.
    octal_pos: Option<u32>,
    /// The parser reads a module. This holds the import and export entries.
    module: Option<Box<module::ModuleState>>,
    /// See `EvalOuter::skip_bodies`.
    skip_bodies: bool,
    /// The positions of the regular expression literals of the text, from the first parse (`Program::regexps`). A text
    /// of the host has `None`.
    known_regexps: Option<&'a [u32]>,
    /// The positions of the regular expression literals that this parser read.
    regexps: Vec<u32>,
    /// The number of functions around the current token. A class field initializer and a static block do not count.
    fn_depth: u32,
}

impl<'a> Parser<'a> {
    /// A module does not permit HTML comments.
    fn new(src: &'a str, lone: &'a LoneSurrogates, is_module: bool) -> R<Parser<'a>> {
        Parser::start_at(src, lone, is_module, 0)
    }

    /// A parser that starts at the byte `at` of the text. The start of a token is there.
    fn start_at(src: &'a str, lone: &'a LoneSurrogates, is_module: bool, at: u32) -> R<Parser<'a>> {
        let mut lx = Lexer::new(src, lone, !is_module);
        if at != 0 {
            lx.go_to(at);
        }
        let tok = lx.next_token()?;
        Ok(Parser {
            lx,
            pending_decorators: Vec::new(),
            pending_decorators_start: None,
            src,
            tok,
            prev_end: 0,
            f: FnState::default(),
            scopes: Vec::new(),
            classes: Vec::new(),
            depth: 0,
            async_at: u32::MAX,
            allow_in: true,
            potential_arrow_at: u32::MAX,
            arrow_end: u32::MAX,
            track: Track::default(),
            chain: 0,
            octal_pos: None,
            module: is_module.then(Default::default),
            skip_bodies: false,
            known_regexps: None,
            regexps: Vec::new(),
            fn_depth: 0,
        })
    }

    /// The value of `Program::regexps`. The parser can read a literal two times.
    fn regexp_positions(&mut self) -> Box<[u32]> {
        let mut list = std::mem::take(&mut self.regexps);
        list.sort_unstable();
        list.dedup();
        list.into()
    }

    // ---- Tokens ----

    fn err<T>(&self, pos: u32, message: &str) -> R<T> {
        Err(ParseError::Syntax {
            name: "SyntaxError",
            message: message.into(),
            pos,
        })
    }

    fn unexpected<T>(&self) -> R<T> {
        if self.tok.kind == Tk::Eof {
            return self.err(self.tok.start, "unexpected end of source");
        }
        let text = &self.src[self.tok.start as usize..self.tok.end as usize];
        self.err(self.tok.start, &format!("unexpected `{text}`"))
    }

    fn unsupported<T>(&self, what: &str) -> R<T> {
        Err(ParseError::Unsupported(what.into()))
    }

    fn next(&mut self) -> R<()> {
        self.prev_end = self.tok.end;
        self.tok = self.lx.next_token()?;
        Ok(())
    }

    /// Take the current token and read the next one.
    fn take(&mut self) -> R<Token> {
        self.prev_end = self.tok.end;
        let next = self.lx.next_token()?;
        Ok(std::mem::replace(&mut self.tok, next))
    }

    #[inline]
    fn is(&self, kind: Tk) -> bool {
        self.tok.kind == kind
    }

    #[inline]
    fn is_kw(&self, kw: Kw) -> bool {
        self.tok.is_kw(kw)
    }

    fn eat(&mut self, kind: Tk) -> R<bool> {
        if self.tok.kind == kind {
            self.next()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn eat_kw(&mut self, kw: Kw) -> R<bool> {
        if self.tok.is_kw(kw) {
            self.next()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect(&mut self, kind: Tk) -> R<()> {
        if self.tok.kind == kind {
            self.next()
        } else {
            self.unexpected()
        }
    }

    fn expect_kw(&mut self, kw: Kw) -> R<()> {
        if self.tok.is_kw(kw) {
            self.next()
        } else {
            self.unexpected()
        }
    }

    /// Look at the next token without a move. On a lexer error, return `Eof`: the parser reports the real error when it gets there.
    fn peek(&self) -> Token {
        let mut lx = self.lx.clone();
        lx.next_token().unwrap_or_else(|_| self.eof_token())
    }

    /// The kind of the next token. The token is in the frame of this function, not in the frame of the caller.
    #[inline(never)]
    fn peek_kind(&self) -> Tk {
        self.peek().kind
    }

    /// Look at the token after the next one.
    fn peek2(&self) -> Token {
        let mut lx = self.lx.clone();
        if lx.next_token().is_err() {
            return self.eof_token();
        }
        lx.next_token().unwrap_or_else(|_| self.eof_token())
    }

    fn eof_token(&self) -> Token {
        Token {
            kind: Tk::Eof,
            kw: Kw::None,
            start: self.tok.end,
            end: self.tok.end,
            nl_before: false,
            escaped: false,
            octal: false,
            val: crate::lexer::Val::None,
        }
    }

    /// The semicolon at the end of a statement. If it is absent, apply automatic semicolon insertion.
    fn semicolon(&mut self) -> R<()> {
        if self.tok.kind == Tk::Semi {
            return self.next();
        }
        if self.tok.kind == Tk::RBrace || self.tok.kind == Tk::Eof || self.tok.nl_before {
            return Ok(());
        }
        self.unexpected()
    }

    // ---- Nesting depth ----

    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        // The count is the limit on a large stack. The guard is the limit on a small stack.
        if self.depth > MAX_DEPTH || crate::guard::stack_low() {
            return self.err(self.tok.start, "nesting too deep");
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    // ---- Identifiers ----

    /// The current token is an identifier and is not an always-reserved word.
    fn is_ident(&self) -> bool {
        self.tok.kind == Tk::Ident && !self.tok.kw.is_reserved()
    }

    /// Check that a name is permitted as an identifier here. `binding` means a declaration, not a reference.
    fn check_ident(&self, name: &str, pos: u32, binding: bool) -> R<()> {
        let kw = Kw::of(name);
        if kw == Kw::None {
            return Ok(());
        }
        if kw.is_reserved() {
            return self.err(pos, &format!("`{name}` is a reserved word"));
        }
        if self.f.strict && kw.is_strict_reserved() {
            return self.err(pos, &format!("`{name}` is a reserved word in strict mode"));
        }
        if kw == Kw::Yield && self.f.yield_kw {
            return self.err(
                pos,
                "`yield` is not permitted as an identifier in a generator",
            );
        }
        if kw == Kw::Await && (self.f.await_kw || self.f.await_reserved || self.module.is_some()) {
            return self.err(pos, "`await` is not permitted as an identifier here");
        }
        if binding && self.f.strict && (kw == Kw::Eval || kw == Kw::Arguments) {
            return self.err(
                pos,
                &format!("strict mode does not permit a binding of `{name}`"),
            );
        }
        Ok(())
    }

    /// Read a binding identifier.
    fn binding_ident(&mut self) -> R<Name> {
        if self.tok.kind != Tk::Ident {
            return self.unexpected();
        }
        let name = self.tok.name();
        self.check_ident(&name, self.tok.start, true)?;
        if self.tok.kw == Kw::Await {
            self.track.await_ident.get_or_insert(self.tok.start);
        }
        self.next()?;
        Ok(name)
    }

    /// Record a reference to an identifier.
    fn note_ident_ref(&mut self, name: &str, pos: u32) -> R<()> {
        match Kw::of(name) {
            Kw::Arguments => {
                if self.f.no_arguments {
                    return self.err(pos, "`arguments` is not permitted in a class field initializer or a static block");
                }
                self.f.uses_arguments = true;
            }
            Kw::Await => {
                self.track.await_ident.get_or_insert(pos);
            }
            _ => {}
        }
        Ok(())
    }

    // ---- Scopes ----

    fn push_scope(&mut self, is_fn: bool) {
        self.scopes.push(Scope::new(is_fn));
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// The current scope is the top level of a function body, a script or a static block.
    fn at_fn_top(&self) -> bool {
        self.scopes.last().is_some_and(|s| s.is_fn)
    }

    /// Declare a `var` name (a top-level function declaration is also one).
    fn declare_var(&mut self, name: &Name, pos: u32) -> R<()> {
        for i in (0..self.scopes.len()).rev() {
            let scope = &mut self.scopes[i];
            if let Some(Bind::Lexical | Bind::BlockFn | Bind::CatchPattern) = scope.lex.get(name) {
                return self.err(pos, &format!("`{name}` is already declared"));
            }
            scope.vars.insert(name.clone());
            if scope.is_fn {
                break;
            }
        }
        Ok(())
    }

    /// Declare a block-level name.
    fn declare_lex(&mut self, name: &Name, pos: u32, kind: Bind) -> R<()> {
        let strict = self.f.strict;
        let Some(scope) = self.scopes.last_mut() else {
            return Ok(());
        };
        let dup = match scope.lex.get(name) {
            Some(Bind::BlockFn) => !(kind == Bind::BlockFn && !strict),
            Some(_) => true,
            None => false,
        };
        if dup || scope.vars.contains(name) {
            return self.err(pos, &format!("`{name}` is already declared"));
        }
        scope.lex.insert(name.clone(), kind);
        Ok(())
    }

    /// Declare a function parameter. Duplicates are checked elsewhere.
    fn declare_param(&mut self, name: &Name) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.lex.insert(name.clone(), Bind::Param);
        }
    }

    // ---- Private names ----

    fn use_private(&mut self, name: &Name, pos: u32) -> R<()> {
        match self.classes.last_mut() {
            Some(c) => {
                c.used.push((name.clone(), pos));
                Ok(())
            }
            None => self.err(pos, &format!("private name `#{name}` is not declared")),
        }
    }

    fn declare_private(&mut self, name: &Name, pos: u32, how: u8) -> R<()> {
        if &**name == "constructor" {
            return self.err(pos, "a private name must not be `#constructor`");
        }
        let Some(c) = self.classes.last_mut() else {
            return Ok(());
        };
        let old = c.declared.get(name).copied().unwrap_or(0);
        let accessor = PRIV_GET | PRIV_SET;
        // Only one getter and one setter (both static or both not static) can have the same name.
        let ok = old == 0
            || (old & PRIV_OTHER == 0
                && how & PRIV_OTHER == 0
                && old & how & accessor == 0
                && old & PRIV_STATIC == how & PRIV_STATIC);
        if !ok {
            return self.err(pos, &format!("duplicate private name `#{name}`"));
        }
        c.declared.insert(name.clone(), old | how);
        Ok(())
    }

    /// End of a class: check the private names that are used. Pass undeclared names to the outer class. Report an error if there is no outer class.
    fn pop_class(&mut self) -> R<()> {
        let Some(c) = self.classes.pop() else {
            return Ok(());
        };
        for (name, pos) in c.used {
            if c.declared.contains_key(&name) {
                continue;
            }
            match self.classes.last_mut() {
                Some(outer) => outer.used.push((name, pos)),
                None => return self.err(pos, &format!("private name `#{name}` is not declared")),
            }
        }
        Ok(())
    }
}

/// Collect the names that a binding target declares.
fn bound_names(p: &Pattern, out: &mut Vec<Name>) {
    match p {
        Pattern::Ident(n) => out.push(n.clone()),
        Pattern::Expr(_) => {}
        Pattern::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                bound_names(&e.target, out);
            }
            if let Some(r) = rest {
                bound_names(r, out);
            }
        }
        Pattern::Object { props, rest } => {
            for p in props {
                bound_names(&p.target, out);
            }
            if let Some(r) = rest {
                bound_names(r, out);
            }
        }
    }
}
