//! The parser: source text in, syntax tree out.
//!
//! Recursive descent. All early errors are found here.
//! - `parser/expr.rs`: expressions.
//! - `parser/stmt.rs`: statements.
//! - `parser/func.rs`: functions, classes, binding patterns.

mod expr;
mod func;
mod module;
mod stmt;

use stmt::Ctx;

use crate::ast::{Module, Name, Pattern, Program};
use crate::lexer::{Kw, Lexer, LoneSurrogates, Tk, Token};
use std::collections::{HashMap, HashSet};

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
}

/// Parse the source of a direct `eval`. `outer` describes the code around the call.
pub fn parse_eval(source: &str, outer: &EvalOuter) -> Result<Program, ParseError> {
    if source.len() >= u32::MAX as usize {
        return Err(ParseError::Unsupported("source is larger than 4 GB".into()));
    }
    match parse_script_with(source, outer, SOFT_BUDGET) {
        // Deeply nested source is rare. When it occurs, parse again from the start on a thread with a large stack.
        Err(ParseError::Unsupported(m)) if m == STACK_LOW => parse_on_big_stack(source, outer),
        r => r,
    }
}

fn parse_script_with(
    source: &str,
    outer: &EvalOuter,
    stack_budget: usize,
) -> Result<Program, ParseError> {
    let mut p = Parser::new(source, &outer.lone_surrogates, stack_budget, false)?;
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
    })
}

/// Carry the result back from the parse thread.
struct Carry(Result<Program, ParseError>);

// Safety: the parse thread creates all `Rc` values in the syntax tree. It gives the result only when it ends.
// Then the thread keeps no copy of an `Rc`. Only one thread touches the reference counts at a time.
unsafe impl Send for Carry {}

fn parse_on_big_stack(source: &str, outer: &EvalOuter) -> Result<Program, ParseError> {
    let low = || Err(ParseError::Unsupported(STACK_LOW.into()));
    std::thread::scope(|s| {
        let run = move || {
            Carry(parse_script_with(source, outer, BIG_STACK - (1 << 20)))
        };
        match std::thread::Builder::new()
            .stack_size(BIG_STACK)
            .spawn_scoped(s, run)
        {
            Ok(h) => match h.join() {
                Ok(c) => c.0,
                Err(_) => low(),
            },
            Err(_) => low(),
        }
    })
}

/// Parse the source as a module.
pub fn parse_module(source: &str) -> Result<Module, ParseError> {
    if source.len() >= u32::MAX as usize {
        return Err(ParseError::Unsupported("source is larger than 4 GB".into()));
    }
    match parse_module_with(source, SOFT_BUDGET) {
        Err(ParseError::Unsupported(m)) if m == STACK_LOW => parse_module_on_big_stack(source),
        r => r,
    }
}

fn parse_module_with(source: &str, stack_budget: usize) -> Result<Module, ParseError> {
    let mut p = Parser::new(source, &[], stack_budget, true)?;
    p.f.strict = true;
    p.f.await_kw = true;
    p.scopes.push(Scope::new(true));
    p.parse_module_items()
}

/// Carry the result back from the parse thread. See `Carry`.
struct CarryModule(Result<Module, ParseError>);

// Safety: the same as for `Carry`.
unsafe impl Send for CarryModule {}

fn parse_module_on_big_stack(source: &str) -> Result<Module, ParseError> {
    let low = || Err(ParseError::Unsupported(STACK_LOW.into()));
    std::thread::scope(|s| {
        let run = move || CarryModule(parse_module_with(source, BIG_STACK - (1 << 20)));
        match std::thread::Builder::new().stack_size(BIG_STACK).spawn_scoped(s, run) {
            Ok(h) => match h.join() {
                Ok(c) => c.0,
                Err(_) => low(),
            },
            Err(_) => low(),
        }
    })
}

/// The nesting limit. Above it, the parser reports a syntax error.
const MAX_DEPTH: u32 = 2000;
/// The length limit of one chain (`a + b + c`, `a.b.c`). In the syntax tree, each link of a chain is one more level.
/// A very long chain causes a stack overflow in code that reads the tree recursively. This includes the drop of the tree.
const MAX_CHAIN: u32 = 10_000;
/// The parser uses this much of the caller stack at most. Above it, the parser moves to the thread with a large stack.
const SOFT_BUDGET: usize = 256 << 10;
/// The stack size of the thread with a large stack. The system gives the memory only when the thread uses it.
const BIG_STACK: usize = 512 << 20;
const STACK_LOW: &str = "nesting too deep for the stack";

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
    stack_base: usize,
    stack_budget: usize,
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
}

#[inline(never)]
fn stack_pos() -> usize {
    let x = 0u8;
    std::hint::black_box(&x) as *const u8 as usize
}

impl<'a> Parser<'a> {
    /// A module does not permit HTML comments.
    fn new(src: &'a str, lone: &'a LoneSurrogates, stack_budget: usize, is_module: bool) -> R<Parser<'a>> {
        let mut lx = Lexer::new(src, lone, !is_module);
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
            stack_base: stack_pos(),
            stack_budget,
            async_at: u32::MAX,
            allow_in: true,
            potential_arrow_at: u32::MAX,
            arrow_end: u32::MAX,
            track: Track::default(),
            chain: 0,
            octal_pos: None,
            module: is_module.then(Default::default),
        })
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
        if self.depth > MAX_DEPTH {
            return self.err(self.tok.start, "nesting too deep");
        }
        if self.stack_base.abs_diff(stack_pos()) > self.stack_budget {
            return self.unsupported(STACK_LOW);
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
