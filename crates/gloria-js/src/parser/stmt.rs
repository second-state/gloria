//! Statements.

use super::expr::Cover;
use super::*;
use crate::ast::*;

/// The position of a statement. It decides if a declaration is permitted here.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ctx {
    /// In a statement list: all forms are permitted.
    List,
    /// The body of a loop or `with`: only statements.
    Body,
    /// A branch of `if`: sloppy mode permits a function declaration here.
    IfBody,
    /// After a label in a statement list: sloppy mode permits a function declaration.
    LabelList,
    /// After a label in other positions.
    LabelBody,
}

/// A `switch` statement while the parser reads its clauses.
struct SwitchHead {
    disc: Expr,
    cases: Vec<SwitchCase>,
    has_default: bool,
}

enum ForHead {
    None,
    Decl(VarKind, Vec<Declarator>),
    Expr(Expr),
}

/// Push `Stmt::Pos(pos)`.
#[inline(never)]
fn push_pos(body: &mut Vec<Stmt>, pos: u32) {
    body.push(Stmt::Pos(pos));
}

impl<'a> Parser<'a> {
    /// The statements of a function body or a script, until `end` (`end` is not consumed). The directive prologue at the start is handled here.
    ///
    /// The frame of this function is on the stack once for each level of nested functions. Thus a statement of
    /// the prologue is in a function of its own.
    pub(super) fn parse_body(&mut self, end: Tk, simple_params: bool) -> R<Vec<Stmt>> {
        let mut body = Vec::new();
        let mut prologue = true;
        while !self.is(end) {
            if prologue && self.is(Tk::Str) {
                prologue = self.parse_directive(&mut body, simple_params)?;
                continue;
            }
            prologue = false;
            self.parse_list_item(&mut body)?;
        }
        Ok(body)
    }

    /// One statement of a statement list, after its position. The loop of each statement list is on the stack once
    /// for each level of nested statement lists. Each value of a `Stmt` is a slot in the frame of a debug build.
    /// Thus a function of its own pushes the position, and `map` moves the statement in its own frame. This
    /// function is inlined into the loop, so the loop has one frame and not two.
    #[inline(always)]
    pub(super) fn parse_list_item(&mut self, body: &mut Vec<Stmt>) -> R<()> {
        push_pos(body, self.tok.start);
        self.parse_statement(Ctx::List).map(|s| body.push(s))
    }

    /// A statement of the directive prologue: it starts with a string. Give true if the prologue continues.
    #[inline(never)]
    fn parse_directive(&mut self, body: &mut Vec<Stmt>, simple_params: bool) -> R<bool> {
        let mut prologue = true;
        let pos = self.tok.start;
        let text = &self.src[pos as usize + 1..self.tok.end as usize - 1];
        let use_strict = text == "use strict";
        body.push(Stmt::Pos(pos));
        let stmt = self.parse_statement(Ctx::List)?;
        if matches!(stmt, Stmt::Expr(Expr::Str(_))) {
            if use_strict {
                if !simple_params {
                    return self.err(pos, "\"use strict\" is not permitted in a function with non-simple parameters");
                }
                if !self.f.strict {
                    self.f.strict = true;
                    if let Some(p) = self.octal_pos {
                        return self
                            .err(p, "strict mode does not permit a legacy octal escape");
                    }
                }
            }
        } else {
            prologue = false;
        }
        body.push(stmt);
        Ok(prologue)
    }

    pub(super) fn parse_statement(&mut self, ctx: Ctx) -> R<Stmt> {
        self.enter()?;
        let r = self.parse_statement_inner(ctx);
        self.leave();
        r
    }

    /// The frame of this function is on the stack once for each level of nested statements. Thus each arm only
    /// calls a function: the locals of the arms are in the frames of those functions, and only the frame of the
    /// arm that runs is on the stack (docs/js-engine-design.md, section 5a).
    fn parse_statement_inner(&mut self, ctx: Ctx) -> R<Stmt> {
        let start = self.tok.start;
        match self.tok.kind {
            Tk::LBrace => return self.parse_block_stmt(),
            Tk::Semi => return self.parse_empty_stmt(),
            Tk::At => {
                // Decorators, then a class declaration.
                self.parse_class_decorators()?;
            }
            Tk::Ident => {}
            _ => return self.parse_expr_stmt(),
        }
        if !self.tok.kw.is_reserved() && self.peek_kind() == Tk::Colon {
            return self.parse_labeled(ctx);
        }
        if self.tok.escaped {
            return self.parse_expr_stmt();
        }
        match self.tok.kw {
            Kw::Var => self.parse_var(start),
            Kw::Let => self.parse_let(ctx, start),
            Kw::Const => self.parse_const(ctx, start),
            Kw::Function => self.parse_function_stmt(ctx, start),
            Kw::Async => self.parse_async_stmt(ctx, start),
            Kw::Class => self.parse_class_stmt(ctx, start),
            Kw::If => self.parse_if(),
            Kw::For => self.parse_for(),
            Kw::While => self.parse_while(),
            Kw::Do => self.parse_do_while(),
            Kw::Return => self.parse_return(start),
            Kw::Break | Kw::Continue => self.parse_break(start),
            Kw::Throw => self.parse_throw(),
            Kw::Try => self.parse_try(),
            Kw::Switch => self.parse_switch(),
            Kw::With => self.parse_with(start),
            Kw::Debugger => self.parse_debugger(),
            Kw::Import => self.parse_import_stmt(start),
            Kw::Export => self.parse_export_in_script(start),
            Kw::Using if ctx == Ctx::List => self.parse_using_stmt(start),
            Kw::Await if self.f.await_kw && ctx == Ctx::List => self.parse_await_stmt(start),
            _ => self.parse_expr_stmt(),
        }
    }

    #[inline(never)]
    fn parse_empty_stmt(&mut self) -> R<Stmt> {
        self.next()?;
        Ok(Stmt::Empty)
    }

    #[inline(never)]
    fn parse_const(&mut self, ctx: Ctx, start: u32) -> R<Stmt> {
        if ctx != Ctx::List {
            return self.err(start, "a `const` declaration is not permitted here");
        }
        self.parse_lexical(VarKind::Const, start)
    }

    #[inline(never)]
    fn parse_debugger(&mut self) -> R<Stmt> {
        self.next()?;
        self.semicolon()?;
        Ok(Stmt::Debugger)
    }

    #[inline(never)]
    fn parse_export_in_script(&self, start: u32) -> R<Stmt> {
        self.err(start, "an `export` declaration is permitted only in a module")
    }

    #[inline(never)]
    fn parse_block_stmt(&mut self) -> R<Stmt> {
        Ok(Stmt::Block(self.parse_block()?))
    }

    #[inline(never)]
    fn parse_var(&mut self, start: u32) -> R<Stmt> {
        self.next()?;
        let decls = self.parse_declarators(VarKind::Var)?;
        self.check_inits(VarKind::Var, &decls, start)?;
        self.declare_decls(VarKind::Var, &decls, start)?;
        self.semicolon()?;
        Ok(Stmt::VarDecl(VarDecl {
            kind: VarKind::Var,
            decls,
        }))
    }

    #[inline(never)]
    fn parse_let(&mut self, ctx: Ctx, start: u32) -> R<Stmt> {
        let pk = self.peek();
        if ctx == Ctx::List && self.let_starts_decl(&pk) {
            return self.parse_lexical(VarKind::Let, start);
        }
        if pk.kind == Tk::LBracket {
            return self.err(start, "a `let` declaration is not permitted here");
        }
        self.parse_expr_stmt()
    }

    #[inline(never)]
    fn parse_function_stmt(&mut self, ctx: Ctx, start: u32) -> R<Stmt> {
        match ctx {
            Ctx::List => {}
            Ctx::IfBody | Ctx::LabelList if !self.f.strict => {
                if self.peek_kind() == Tk::Star {
                    return self
                        .err(start, "a generator declaration is not permitted here");
                }
            }
            _ => return self.err(start, "a function declaration is not permitted here"),
        }
        self.parse_function_decl(start, false, ctx)
    }

    #[inline(never)]
    fn parse_async_stmt(&mut self, ctx: Ctx, start: u32) -> R<Stmt> {
        let pk = self.peek();
        if pk.is_kw(Kw::Function) && !pk.nl_before {
            if ctx != Ctx::List {
                return self.err(start, "a function declaration is not permitted here");
            }
            self.next()?;
            return self.parse_function_decl(start, true, ctx);
        }
        self.parse_expr_stmt()
    }

    #[inline(never)]
    fn parse_class_stmt(&mut self, ctx: Ctx, start: u32) -> R<Stmt> {
        if ctx != Ctx::List {
            return self.err(start, "a class declaration is not permitted here");
        }
        let c = self.parse_class(true)?;
        if let Some(n) = &c.name {
            self.declare_lex(n, start, Bind::Lexical)?;
        }
        Ok(Stmt::Class(c))
    }

    #[inline(never)]
    fn parse_if(&mut self) -> R<Stmt> {
        self.next()?;
        let test = self.parse_paren_expr()?;
        let cons = self.parse_statement(Ctx::IfBody)?;
        let alt = if self.eat_kw(Kw::Else)? {
            Some(Box::new(self.parse_statement(Ctx::IfBody)?))
        } else {
            None
        };
        Ok(Stmt::If {
            test,
            cons: Box::new(cons),
            alt,
        })
    }

    #[inline(never)]
    fn parse_while(&mut self) -> R<Stmt> {
        self.next()?;
        let test = self.parse_paren_expr()?;
        let body = self.parse_loop_body()?;
        Ok(Stmt::While {
            test,
            body: Box::new(body),
        })
    }

    #[inline(never)]
    fn parse_do_while(&mut self) -> R<Stmt> {
        self.next()?;
        let body = self.parse_loop_body()?;
        self.expect_kw(Kw::While)?;
        let test = self.parse_paren_expr()?;
        // The semicolon after `do ... while (x)` is always optional.
        self.eat(Tk::Semi)?;
        Ok(Stmt::DoWhile {
            body: Box::new(body),
            test,
        })
    }

    #[inline(never)]
    fn parse_return(&mut self, start: u32) -> R<Stmt> {
        if !self.f.in_function {
            return self.err(start, "`return` is permitted only in a function");
        }
        self.next()?;
        if self.is(Tk::Semi) || self.is(Tk::RBrace) || self.is(Tk::Eof) || self.tok.nl_before {
            return self.return_end(None);
        }
        match self.parse_expression(None) {
            Ok(e) => self.return_end(Some(e)),
            Err(e) => Err(e),
        }
    }

    /// The end of a `return` statement.
    #[inline(never)]
    fn return_end(&mut self, arg: Option<Expr>) -> R<Stmt> {
        self.semicolon()?;
        Ok(Stmt::Return(arg))
    }

    /// `break` or `continue`.
    #[inline(never)]
    fn parse_break(&mut self, start: u32) -> R<Stmt> {
        let is_break = self.tok.kw == Kw::Break;
        self.next()?;
        let mut label = None;
        if self.is_ident() && !self.tok.nl_before {
            let name = self.tok.name();
            match self.f.labels.iter().find(|l| l.0 == name) {
                None => {
                    return self
                        .err(self.tok.start, &format!("label `{name}` does not exist"))
                }
                Some((_, false)) if !is_break => {
                    return self.err(
                        self.tok.start,
                        &format!("label `{name}` does not mark a loop"),
                    );
                }
                _ => {}
            }
            self.next()?;
            label = Some(name);
        } else if is_break && self.f.breakable == 0 {
            return self.err(start, "`break` is permitted only in a loop or a `switch`");
        } else if !is_break && self.f.loops == 0 {
            return self.err(start, "`continue` is permitted only in a loop");
        }
        self.semicolon()?;
        Ok(if is_break {
            Stmt::Break(label)
        } else {
            Stmt::Continue(label)
        })
    }

    #[inline(never)]
    fn parse_throw(&mut self) -> R<Stmt> {
        self.next()?;
        if self.tok.nl_before {
            return self.err(
                self.tok.start,
                "a line break is not permitted after `throw`",
            );
        }
        let arg = self.parse_expression(None)?;
        self.semicolon()?;
        Ok(Stmt::Throw(arg))
    }

    #[inline(never)]
    fn parse_with(&mut self, start: u32) -> R<Stmt> {
        if self.f.strict {
            return self.err(start, "strict mode does not permit `with`");
        }
        self.next()?;
        let object = self.parse_paren_expr()?;
        let body = self.parse_statement(Ctx::Body)?;
        Ok(Stmt::With {
            object,
            body: Box::new(body),
        })
    }

    /// `import` in a script: only `import(...)` and `import.meta` are expressions.
    #[inline(never)]
    fn parse_import_stmt(&mut self, start: u32) -> R<Stmt> {
        let kind = self.peek_kind();
        if kind == Tk::LParen || kind == Tk::Dot {
            return self.parse_expr_stmt();
        }
        self.err(
            start,
            "an `import` declaration is permitted only in a module",
        )
    }

    #[inline(never)]
    fn parse_using_stmt(&mut self, start: u32) -> R<Stmt> {
        let pk = self.peek();
        if pk.kind == Tk::Ident && !pk.kw.is_reserved() && !pk.nl_before {
            return self.parse_using(VarKind::Using, start);
        }
        self.parse_expr_stmt()
    }

    #[inline(never)]
    fn parse_await_stmt(&mut self, start: u32) -> R<Stmt> {
        let pk = self.peek();
        if pk.is_kw(Kw::Using) && !pk.nl_before && !pk.escaped {
            let pk2 = self.peek2();
            if pk2.kind == Tk::Ident && !pk2.kw.is_reserved() && !pk2.nl_before {
                self.note_top_level_await();
                self.next()?;
                return self.parse_using(VarKind::AwaitUsing, start);
            }
        }
        self.parse_expr_stmt()
    }

    /// An expression statement. It is not inlined, so its locals are not in the frame of `parse_statement_inner`
    /// for the other statements.
    #[inline(never)]
    fn parse_expr_stmt(&mut self) -> R<Stmt> {
        match self.parse_expression(None) {
            Ok(e) => self.expr_stmt_end(e),
            Err(e) => Err(e),
        }
    }

    /// The end of an expression statement.
    #[inline(never)]
    fn expr_stmt_end(&mut self, e: Expr) -> R<Stmt> {
        self.semicolon()?;
        Ok(Stmt::Expr(e))
    }

    /// `( expression )`.
    fn parse_paren_expr(&mut self) -> R<Expr> {
        self.expect(Tk::LParen)?;
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let e = self.parse_expression(None)?;
        self.allow_in = old_in;
        self.expect(Tk::RParen)?;
        Ok(e)
    }

    /// The frame of this function is on the stack once for each level of nested loops. Thus it does not unpack the
    /// result: each unpacked copy of a `Stmt` is a slot in the frame of a debug build.
    fn parse_loop_body(&mut self) -> R<Stmt> {
        self.f.loops += 1;
        self.f.breakable += 1;
        let body = self.parse_statement(Ctx::Body);
        if body.is_ok() {
            self.f.loops -= 1;
            self.f.breakable -= 1;
        }
        body
    }

    /// `{ ... }` with its own scope.
    fn parse_block(&mut self) -> R<Vec<Stmt>> {
        self.expect(Tk::LBrace)?;
        self.push_scope(false);
        let body = self.parse_block_rest()?;
        self.pop_scope();
        Ok(body)
    }

    /// The statements in a block and the final `}`.
    fn parse_block_rest(&mut self) -> R<Vec<Stmt>> {
        let mut body = Vec::new();
        while !self.is(Tk::RBrace) {
            self.parse_list_item(&mut body)?;
        }
        self.next()?;
        Ok(body)
    }

    /// If this token follows `let`, then `let` starts a declaration.
    pub(super) fn let_starts_decl(&self, pk: &Token) -> bool {
        pk.kind == Tk::LBracket
            || pk.kind == Tk::LBrace
            || (pk.kind == Tk::Ident && !pk.kw.is_reserved())
    }

    fn parse_lexical(&mut self, kind: VarKind, start: u32) -> R<Stmt> {
        self.next()?;
        let decls = self.parse_declarators(kind)?;
        self.check_inits(kind, &decls, start)?;
        self.declare_decls(kind, &decls, start)?;
        self.semicolon()?;
        Ok(Stmt::VarDecl(VarDecl { kind, decls }))
    }

    /// A `using` or `await using` declaration as a statement. The current token is `using`.
    fn parse_using(&mut self, kind: VarKind, start: u32) -> R<Stmt> {
        if self.scopes.len() == 1 && self.module.is_none() {
            return self.err(start, "a `using` declaration is not permitted at the top level of a script");
        }
        self.next()?;
        let decls = self.parse_using_declarators()?;
        self.check_inits(kind, &decls, start)?;
        self.declare_decls(kind, &decls, start)?;
        self.semicolon()?;
        Ok(Stmt::VarDecl(VarDecl { kind, decls }))
    }

    /// The declarators after `using`. Each target is an identifier. This does not check for absent initializers and does not declare the names.
    fn parse_using_declarators(&mut self) -> R<Vec<Declarator>> {
        let mut decls = Vec::new();
        loop {
            let pos = self.tok.start;
            let name = self.binding_ident()?;
            if &*name == "let" {
                return self.err(pos, "`let` is not permitted as a name in a `using` declaration");
            }
            let init = if self.eat(Tk::Assign)? { Some(self.parse_assign(None)?) } else { None };
            decls.push(Declarator { target: Pattern::Ident(name), init });
            if !self.eat(Tk::Comma)? {
                break;
            }
        }
        Ok(decls)
    }

    /// The declarators after `var`, `let` or `const`. This does not check for absent initializers and does not declare the names.
    fn parse_declarators(&mut self, kind: VarKind) -> R<Vec<Declarator>> {
        let mut decls = Vec::new();
        loop {
            let pos = self.tok.start;
            let target = self.parse_binding_target()?;
            if kind != VarKind::Var {
                let mut names = Vec::new();
                bound_names(&target, &mut names);
                if names.iter().any(|n| &**n == "let") {
                    return self.err(
                        pos,
                        "`let` is not permitted as a name in a `let` or `const` declaration",
                    );
                }
            }
            let init = if self.eat(Tk::Assign)? {
                Some(self.parse_assign(None)?)
            } else {
                None
            };
            decls.push(Declarator { target, init });
            if !self.eat(Tk::Comma)? {
                break;
            }
        }
        Ok(decls)
    }

    /// A pattern, a `const` and a `using` must have an initializer.
    fn check_inits(&self, kind: VarKind, decls: &[Declarator], pos: u32) -> R<()> {
        for d in decls {
            if d.init.is_none() {
                if !matches!(d.target, Pattern::Ident(_)) {
                    return self.err(pos, "a destructuring declaration must have an initializer");
                }
                if kind.is_using() {
                    return self.err(pos, "a `using` declaration must have an initializer");
                }
                if kind == VarKind::Const {
                    return self.err(pos, "a `const` declaration must have an initializer");
                }
            }
        }
        Ok(())
    }

    /// Declare the names of a declaration in the scope.
    fn declare_decls(
        &mut self,
        kind: VarKind,
        decls: &[Declarator],
        pos: u32,
    ) -> R<()> {
        let mut names = Vec::new();
        for d in decls {
            bound_names(&d.target, &mut names);
        }
        for n in &names {
            match kind {
                VarKind::Var => self.declare_var(n, pos)?,
                _ => self.declare_lex(n, pos, Bind::Lexical)?,
            }
        }
        Ok(())
    }

    fn parse_function_decl(&mut self, start: u32, is_async: bool, ctx: Ctx) -> R<Stmt> {
        // `if (x) function f() {}`: treat it as if a block is around it.
        if ctx == Ctx::IfBody {
            self.push_scope(false);
        }
        match self.parse_function(start, is_async, true) {
            Ok(f) => self.function_decl_end(f, start, ctx),
            Err(e) => Err(e),
        }
    }

    /// Declare the name of a function declaration, and make the statement.
    #[inline(never)]
    fn function_decl_end(&mut self, f: std::rc::Rc<Function>, start: u32, ctx: Ctx) -> R<Stmt> {
        self.declare_function(&f, start)?;
        if ctx == Ctx::IfBody {
            self.pop_scope();
        }
        Ok(Stmt::Function(f))
    }

    /// Declare the name of a function declaration.
    fn declare_function(&mut self, f: &Function, start: u32) -> R<()> {
        if let Some(name) = &f.name {
            if self.at_module_top() {
                // A function declaration at the top level of a module is a lexical declaration.
                self.declare_lex(name, start, Bind::Lexical)?;
            } else if self.at_fn_top() {
                self.declare_var(name, start)?;
            } else {
                let plain = !f.is_async && !f.is_generator;
                self.declare_lex(
                    name,
                    start,
                    if plain { Bind::BlockFn } else { Bind::Lexical },
                )?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn parse_labeled(&mut self, ctx: Ctx) -> R<Stmt> {
        let first = self.f.labels.len();
        // Read adjacent labels together: they mark the same statement.
        loop {
            let name = self.tok.name();
            let pos = self.tok.start;
            self.check_ident(&name, pos, false)?;
            if self.f.labels.iter().any(|l| l.0 == name) {
                return self.err(pos, &format!("duplicate label `{name}`"));
            }
            self.f.labels.push((name, false));
            // One label is one level in the syntax tree.
            self.enter()?;
            self.next()?;
            self.next()?;
            if !(self.is_ident() && self.peek().kind == Tk::Colon) {
                break;
            }
        }
        if self.is_kw(Kw::For) || self.is_kw(Kw::While) || self.is_kw(Kw::Do) {
            for l in &mut self.f.labels[first..] {
                l.1 = true;
            }
        }
        let inner = if matches!(ctx, Ctx::List | Ctx::LabelList) {
            Ctx::LabelList
        } else {
            Ctx::LabelBody
        };
        let mut stmt = self.parse_statement(inner)?;
        let labels = self.f.labels.split_off(first);
        self.depth -= labels.len() as u32;
        for (label, _) in labels.into_iter().rev() {
            stmt = Stmt::Labeled {
                label,
                body: Box::new(stmt),
            };
        }
        Ok(stmt)
    }

    /// `for`, `for-in`, `for-of`. The frame of this function is on the stack once for each level of nested loops.
    /// Thus the head is a function of its own: it gives the statement with an empty body, and the locals of the
    /// head are not on the stack while the body is parsed.
    #[inline(never)]
    fn parse_for(&mut self) -> R<Stmt> {
        let mut stmt = Stmt::Empty;
        self.parse_for_head(&mut stmt)?;
        if let Stmt::For { body, .. } | Stmt::ForIn { body, .. } | Stmt::ForOf { body, .. } = &mut stmt {
            // `map` moves the body in its own frame.
            self.parse_loop_body().map(|s| **body = s)?;
        }
        self.pop_scope();
        Ok(stmt)
    }

    /// The head of a `for` statement, to the `)`. Put the statement into `out`, with `Stmt::Empty` as its body.
    /// The scope of the head stays open: `parse_for` closes it after the body.
    #[inline(never)]
    fn parse_for_head(&mut self, out: &mut Stmt) -> R<()> {
        let for_pos = self.tok.start;
        self.next()?;
        let mut is_await = false;
        if self.tok.kind == Tk::Ident && self.tok.kw == Kw::Await && self.f.await_kw {
            if self.tok.escaped {
                return self.err(self.tok.start, "a keyword must not contain an escape");
            }
            is_await = true;
            self.note_top_level_await();
            self.next()?;
        }
        self.expect(Tk::LParen)?;
        self.push_scope(false);
        let init_pos = self.tok.start;
        let mut cover = Cover::default();
        let starts_let = self.is_kw(Kw::Let);
        let starts_async_of = self.is_kw(Kw::Async) && self.peek().is_kw(Kw::Of);
        let old_in = std::mem::replace(&mut self.allow_in, false);
        let head = if self.is(Tk::Semi) {
            ForHead::None
        } else if self.is_kw(Kw::Var) {
            self.next()?;
            ForHead::Decl(VarKind::Var, self.parse_declarators(VarKind::Var)?)
        } else if self.is_kw(Kw::Const) {
            self.next()?;
            ForHead::Decl(VarKind::Const, self.parse_declarators(VarKind::Const)?)
        } else if starts_let && self.let_starts_decl(&self.peek()) {
            self.next()?;
            ForHead::Decl(VarKind::Let, self.parse_declarators(VarKind::Let)?)
        } else if let Some(kind) = self.for_using_kind() {
            if kind == VarKind::AwaitUsing {
                self.note_top_level_await();
                self.next()?;
            }
            self.next()?;
            ForHead::Decl(kind, self.parse_using_declarators()?)
        } else {
            ForHead::Expr(self.parse_expression(Some(&mut cover))?)
        };
        self.allow_in = old_in;

        let is_of = self.is_kw(Kw::Of);
        let is_in = self.is_kw(Kw::In);
        if (is_of || is_in) && !matches!(head, ForHead::None) {
            let left = match head {
                ForHead::Decl(kind, mut decls) => {
                    if decls.len() != 1 {
                        return self.err(
                            init_pos,
                            "the head of `for-in` and `for-of` can declare only one name",
                        );
                    }
                    if is_in && kind.is_using() {
                        return self.err(init_pos, "a `using` declaration is not permitted in the head of `for-in`");
                    }
                    self.declare_decls(kind, &decls, init_pos)?;
                    let Some(d) = decls.pop() else {
                        return self.unexpected();
                    };
                    // Only `for (var x = 1 in o)` in sloppy mode can have an initializer.
                    if d.init.is_some()
                        && (is_of
                            || kind != VarKind::Var
                            || self.f.strict
                            || !matches!(d.target, Pattern::Ident(_)))
                    {
                        return self.err(init_pos, "a declaration in the head of `for-in` and `for-of` must not have an initializer");
                    }
                    ForTarget::Decl {
                        kind,
                        target: d.target,
                        init: d.init,
                    }
                }
                ForHead::Expr(e) => {
                    if is_of && starts_let {
                        return self.err(
                            init_pos,
                            "the left side of `for-of` must not start with `let`",
                        );
                    }
                    if is_of
                        && starts_async_of
                        && !is_await
                        && matches!(&e, Expr::Ident(n) if &**n == "async")
                    {
                        return self.err(init_pos, "the left side of `for-of` must not be `async`");
                    }
                    if matches!(e, Expr::Array(_) | Expr::Object(_)) {
                        self.check_pattern_errors(&cover, false)?;
                    }
                    ForTarget::Pattern(self.assign_pattern_from(e, init_pos, true)?)
                }
                ForHead::None => return self.unexpected(),
            };
            if is_in && is_await {
                return self.err(for_pos, "`for await` is permitted only with `of`");
            }
            self.next()?;
            let right = if is_of {
                self.parse_assign(None)?
            } else {
                self.parse_expression(None)?
            };
            self.expect(Tk::RParen)?;
            let body = Box::new(Stmt::Empty);
            *out = if is_of {
                Stmt::ForOf {
                    left,
                    right,
                    body,
                    is_await,
                }
            } else {
                Stmt::ForIn { left, right, body }
            };
            return Ok(());
        }

        if is_await {
            return self.err(for_pos, "`for await` is permitted only with `of`");
        }
        let init = match head {
            ForHead::None => None,
            ForHead::Decl(kind, decls) => {
                self.check_inits(kind, &decls, init_pos)?;
                self.declare_decls(kind, &decls, init_pos)?;
                Some(ForInit::VarDecl(VarDecl { kind, decls }))
            }
            ForHead::Expr(e) => {
                self.check_expr_errors(&cover)?;
                Some(ForInit::Expr(e))
            }
        };
        self.expect(Tk::Semi)?;
        let test = if self.is(Tk::Semi) {
            None
        } else {
            Some(self.parse_expression(None)?)
        };
        self.expect(Tk::Semi)?;
        let update = if self.is(Tk::RParen) {
            None
        } else {
            Some(self.parse_expression(None)?)
        };
        self.expect(Tk::RParen)?;
        let body = Box::new(Stmt::Empty);
        *out = Stmt::For {
            init,
            test,
            update,
            body,
        };
        Ok(())
    }

    /// The head of a `for` statement starts with a `using` or `await using` declaration.
    fn for_using_kind(&self) -> Option<VarKind> {
        if self.tok.escaped {
            return None;
        }
        let name = |t: &Token| t.kind == Tk::Ident && !t.kw.is_reserved() && !t.nl_before;
        if self.is_kw(Kw::Using) {
            let pk = self.peek();
            // `for (using of x)` is a `for-of` loop on the variable `using`. `for (using of = x;;)` declares `of`.
            let of = pk.is_kw(Kw::Of) && self.peek2().kind != Tk::Assign;
            return (name(&pk) && !of).then_some(VarKind::Using);
        }
        if self.is_kw(Kw::Await) && self.f.await_kw {
            let pk = self.peek();
            if pk.is_kw(Kw::Using) && !pk.nl_before && !pk.escaped && name(&self.peek2()) {
                return Some(VarKind::AwaitUsing);
            }
        }
        None
    }

    /// The frame of this function is on the stack once for each level of nested `switch` statements. Thus the
    /// steps before and after the statements of a clause are functions of their own.
    // A `?` here makes the frame larger (release build).
    #[allow(clippy::question_mark)]
    fn parse_switch(&mut self) -> R<Stmt> {
        let mut sw = match self.parse_switch_head() {
            Ok(sw) => sw,
            Err(e) => return Err(e),
        };
        while !self.is(Tk::RBrace) {
            let test = match self.parse_case_head(&mut sw) {
                Ok(test) => test,
                Err(e) => return Err(e),
            };
            let mut body = Vec::new();
            while !(self.is(Tk::RBrace) || self.is_kw(Kw::Case) || self.is_kw(Kw::Default)) {
                let pos = self.tok.start;
                let stmt = self.parse_statement(Ctx::List);
                self.case_stmt(&mut body, pos, stmt)?;
            }
            sw.cases.push(SwitchCase { test, body });
        }
        self.parse_switch_end(sw)
    }

    /// `switch (disc) {`.
    #[inline(never)]
    fn parse_switch_head(&mut self) -> R<SwitchHead> {
        self.next()?;
        let disc = self.parse_paren_expr()?;
        self.expect(Tk::LBrace)?;
        self.push_scope(false);
        self.f.breakable += 1;
        Ok(SwitchHead { disc, cases: Vec::new(), has_default: false })
    }

    /// `case test:` or `default:`. The result is the test.
    #[inline(never)]
    fn parse_case_head(&mut self, sw: &mut SwitchHead) -> R<Option<Expr>> {
        let test = if self.eat_kw(Kw::Case)? {
            Some(self.parse_expression(None)?)
        } else if self.is_kw(Kw::Default) {
            if sw.has_default {
                return self.err(self.tok.start, "a `switch` can have only one `default`");
            }
            sw.has_default = true;
            self.next()?;
            None
        } else {
            return self.unexpected();
        };
        self.expect(Tk::Colon)?;
        Ok(test)
    }

    /// A statement of a `case` clause at `pos`, or the error of its parse. The result of the parse comes here, so
    /// the frame of `parse_switch` does not hold it.
    #[inline(never)]
    fn case_stmt(&mut self, body: &mut Vec<Stmt>, pos: u32, stmt: R<Stmt>) -> R<()> {
        let stmt = stmt?;
        if matches!(&stmt, Stmt::VarDecl(d) if d.kind.is_using()) {
            return self.err(pos, "a `using` declaration is not permitted directly in a `case` clause");
        }
        body.push(Stmt::Pos(pos));
        body.push(stmt);
        Ok(())
    }

    /// The `}` of a `switch` statement.
    #[inline(never)]
    fn parse_switch_end(&mut self, sw: SwitchHead) -> R<Stmt> {
        self.next()?;
        self.f.breakable -= 1;
        self.pop_scope();
        Ok(Stmt::Switch { disc: sw.disc, cases: sw.cases })
    }

    fn parse_try(&mut self) -> R<Stmt> {
        let start = self.tok.start;
        self.next()?;
        let block = self.parse_block()?;
        let mut handler = None;
        if self.eat_kw(Kw::Catch)? {
            // The parameter of `catch` and its block are in the same scope.
            self.push_scope(false);
            let mut param = None;
            if self.eat(Tk::LParen)? {
                let pos = self.tok.start;
                let p = self.parse_binding_target()?;
                self.expect(Tk::RParen)?;
                let kind = if matches!(p, Pattern::Ident(_)) {
                    Bind::CatchSimple
                } else {
                    Bind::CatchPattern
                };
                let mut names = Vec::new();
                bound_names(&p, &mut names);
                for n in &names {
                    self.declare_lex(n, pos, kind)?;
                }
                param = Some(p);
            }
            self.expect(Tk::LBrace)?;
            let body = self.parse_block_rest()?;
            self.pop_scope();
            handler = Some(CatchClause { param, body });
        }
        let finalizer = if self.eat_kw(Kw::Finally)? {
            Some(std::rc::Rc::new(self.parse_block()?))
        } else {
            None
        };
        if handler.is_none() && finalizer.is_none() {
            return self.err(start, "`catch` or `finally` must follow `try`");
        }
        Ok(Stmt::Try {
            block,
            handler,
            finalizer,
        })
    }
}
