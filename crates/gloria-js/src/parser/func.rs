//! Functions, classes, binding patterns.

use super::expr::{prop_key_start, return_body, str_eq};
use super::*;
use crate::ast::*;
use std::rc::Rc;

/// A function kind that has a home object: `super.x` is permitted.
fn is_method(kind: FunctionKind) -> bool {
    matches!(
        kind,
        FunctionKind::Method
            | FunctionKind::Getter
            | FunctionKind::Setter
            | FunctionKind::ClassConstructor
            | FunctionKind::DerivedConstructor
    )
}

/// What `parse_function_rest` knows about a function before its parameters.
struct FnSig {
    /// The name, its position, and whether it is the name of a declaration.
    name: Option<(Name, u32, bool)>,
    kind: FunctionKind,
    is_async: bool,
    is_gen: bool,
    start: u32,
}

/// The start of a class, to the `{`.
#[derive(Default)]
struct ClassHead {
    decorators: Vec<Expr>,
    start: u32,
    /// The strict mode of the code around the class.
    old_strict: bool,
    name: Option<Name>,
    super_class: Option<Expr>,
}

/// The start of a member of a class: the decorators, the prefixes, and the key.
struct MemberHead {
    decorators: Vec<Expr>,
    decorators_pos: u32,
    is_static: bool,
    start: u32,
    is_async: bool,
    is_gen: bool,
    /// `Some(true)` is a getter. `Some(false)` is a setter.
    accessor: Option<bool>,
    /// `accessor x`.
    auto_accessor: bool,
    key_pos: u32,
    key: PropName,
}

/// Add a method of a class to `members`, or record the constructor.
#[inline(never)]
fn add_method(
    head: MemberHead,
    kind: FunctionKind,
    func: Rc<Function>,
    constructor: &mut Option<Rc<Function>>,
    members: &mut Vec<ClassMember>,
) {
    if matches!(kind, FunctionKind::ClassConstructor | FunctionKind::DerivedConstructor) {
        *constructor = Some(func);
        return;
    }
    let kind = match head.accessor {
        Some(true) => ClassMemberKind::Getter(func),
        Some(false) => ClassMemberKind::Setter(func),
        None => ClassMemberKind::Method(func),
    };
    members.push(ClassMember {
        key: head.key,
        is_static: head.is_static,
        kind,
        decorators: head.decorators,
    });
}

impl Default for MemberHead {
    fn default() -> MemberHead {
        MemberHead {
            decorators: Vec::new(),
            decorators_pos: 0,
            is_static: false,
            start: 0,
            is_async: false,
            is_gen: false,
            accessor: None,
            auto_accessor: false,
            key_pos: 0,
            key: PropName::Num(0.0),
        }
    }
}

/// The key is the string `s`.
fn key_is(key: &PropName, s: &str) -> bool {
    matches!(key, PropName::Str(k) if str_eq(k, s))
}

/// A function while the parser reads its parameters and its body.
struct FnBuild {
    sig: FnSig,
    outer: Outer,
    p: Params,
}

impl<'a> Parser<'a> {
    /// A function that starts with `function`. The current token is `function`. If `decl` is true, this is a function declaration.
    pub(super) fn parse_function(
        &mut self,
        start: u32,
        is_async: bool,
        decl: bool,
    ) -> R<Rc<Function>> {
        let (name, is_gen, name_pos) = self.parse_function_name(decl)?;
        let outer_strict = self.f.strict;
        let f = self.parse_function_rest(
            name.map(|n| (n, name_pos, decl)),
            FunctionKind::Normal,
            is_async,
            is_gen,
            start,
        );
        match f {
            Ok(f) if decl && f.strict && !outer_strict => self.check_decl_name(f, name_pos),
            r => r,
        }
    }

    /// The `*` and the name after `function`. Give the name, whether the function is a generator, and the position
    /// of the name.
    #[inline(never)]
    fn parse_function_name(&mut self, decl: bool) -> R<(Option<Name>, bool, u32)> {
        self.next()?;
        let is_gen = self.eat(Tk::Star)?;
        let name_pos = self.tok.start;
        let name = if decl {
            // The name of a declaration is bound outside. Check it with the outer rules.
            Some(self.binding_ident()?)
        } else if self.tok.kind == Tk::Ident {
            // The name of a function expression is bound inside the function. Check it after the body.
            let n = self.tok.name();
            self.next()?;
            Some(n)
        } else {
            None
        };
        Ok((name, is_gen, name_pos))
    }

    /// The body made a declaration strict: check its name with the strict rules.
    #[inline(never)]
    fn check_decl_name(&self, f: Rc<Function>, name_pos: u32) -> R<Rc<Function>> {
        if let Some(n) = &f.name {
            self.check_strict_name(n, name_pos)?;
        }
        Ok(f)
    }

    /// Names that strict mode does not permit as a binding.
    fn check_strict_name(&self, name: &str, pos: u32) -> R<()> {
        let kw = Kw::of(name);
        if kw.is_strict_reserved() || kw == Kw::Eval || kw == Kw::Arguments {
            return self.err(
                pos,
                &format!("strict mode does not permit a binding of `{name}`"),
            );
        }
        Ok(())
    }

    /// The parameters and the body of a function. The current token is `(`.
    /// If the third item of `name` is true, the name is the name of a declaration (already checked).
    ///
    /// The frame of this function is on the stack while the body is parsed. Thus the work before and after the
    /// body is in functions that are not inlined (docs/js-engine-design.md, section 5a).
    pub(super) fn parse_function_rest(
        &mut self,
        name: Option<(Name, u32, bool)>,
        kind: FunctionKind,
        is_async: bool,
        is_gen: bool,
        start: u32,
    ) -> R<Rc<Function>> {
        self.enter()?;
        let mut b = self.function_start(FnSig { name, kind, is_async, is_gen, start });
        self.parse_params(kind, &mut b.p)?;
        if let Some(names) = self.skip_body(start)? {
            return self.function_end(b, Vec::new(), Some(names));
        }
        match self.parse_function_body(b.p.simple) {
            Ok(body) => self.function_end(b, body, None),
            Err(e) => Err(e),
        }
    }

    /// Make the state of a new function the current state.
    #[inline(never)]
    fn function_start(&mut self, sig: FnSig) -> FnBuild {
        let FnSig { kind, is_async, is_gen, .. } = sig;
        let state = FnState {
            strict: self.f.strict,
            yield_kw: is_gen,
            await_kw: is_async,
            in_function: true,
            super_prop: is_method(kind),
            super_call: kind == FunctionKind::DerivedConstructor,
            new_target: true,
            ..FnState::default()
        };
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.push_scope(true);
        self.fn_depth += 1;
        FnBuild { sig, outer: Outer { f: outer, track: saved_track, allow_in: old_in }, p: Params::default() }
    }

    /// The parameters of a function, to the `)`, and their names in the scope of the function. Put them into `out`.
    #[inline(never)]
    fn parse_params(&mut self, kind: FunctionKind, out: &mut Params) -> R<()> {
        let params_pos = self.tok.start;
        self.expect(Tk::LParen)?;
        let mut params = Vec::new();
        let mut rest = None;
        while !self.is(Tk::RParen) {
            if self.eat(Tk::Ellipsis)? {
                rest = Some(self.parse_binding_target()?);
                if !self.is(Tk::RParen) {
                    return self.err(
                        self.tok.start,
                        "a rest parameter must be last and must not have a default",
                    );
                }
                break;
            }
            let target = self.parse_binding_target()?;
            let default = if self.eat(Tk::Assign)? {
                Some(self.parse_assign(None)?)
            } else {
                None
            };
            params.push(Param { target, default });
            if !self.is(Tk::RParen) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        if let Some(p) = self.track.yield_expr.or(self.track.await_expr) {
            return self.err(
                p,
                "`yield` and `await` expressions are not permitted in parameters",
            );
        }
        match kind {
            FunctionKind::Getter if !params.is_empty() || rest.is_some() => {
                return self.err(params_pos, "a getter must not have parameters");
            }
            FunctionKind::Setter if params.len() != 1 || rest.is_some() => {
                return self.err(params_pos, "a setter must have exactly one parameter");
            }
            _ => {}
        }
        let simple = rest.is_none()
            && params
                .iter()
                .all(|p| p.default.is_none() && matches!(p.target, Pattern::Ident(_)));
        let mut names = Vec::new();
        for p in &params {
            bound_names(&p.target, &mut names);
        }
        if let Some(r) = &rest {
            bound_names(r, &mut names);
        }
        for n in &names {
            self.declare_param(n);
        }
        *out = Params { list: params, rest, names, simple, pos: params_pos };
        Ok(())
    }

    /// Check the names of the parameters, put the state of the outer function back, and make the function.
    #[inline(never)]
    fn function_end(&mut self, b: FnBuild, body: Vec<Stmt>, body_names: Option<HashSet<Name>>) -> R<Rc<Function>> {
        let FnBuild { sig, outer, p } = b;
        let FnSig { name, kind, is_async, is_gen, start } = sig;
        // The body can make the function strict. Thus the names are checked again here.
        let unique = self.f.strict || !p.simple || is_method(kind);
        let mut seen = HashSet::new();
        for n in &p.names {
            self.check_ident(n, p.pos, true)?;
            if !seen.insert(n.clone()) && unique {
                return self.err(p.pos, &format!("duplicate parameter `{n}`"));
            }
        }
        if let Some((n, pos, false)) = &name {
            self.check_ident(n, *pos, true)?;
        }

        self.pop_scope();
        self.fn_depth -= 1;
        self.allow_in = outer.allow_in;
        self.track = outer.track;
        let inner = std::mem::replace(&mut self.f, outer.f);
        self.leave();
        let f = Rc::new(Function {
            name: name.map(|n| n.0),
            kind,
            is_async,
            is_generator: is_gen,
            params: p.list,
            rest: p.rest,
            body,
            strict: inner.strict,
            simple_params: p.simple,
            has_direct_eval: inner.has_direct_eval,
            uses_arguments: inner.uses_arguments,
            uses_this: inner.uses_this,
            span: (start, self.prev_end),
            params_at: p.pos,
            names: Default::default(),
            body_skipped: body_names.is_some(),
        });
        if let Some(names) = body_names {
            crate::scope::set_skipped_names(&f, names);
        }
        Ok(f)
    }

    /// A function body in `{ ... }`. `simple` tells if the parameters are simple.
    pub(super) fn parse_function_body(&mut self, simple: bool) -> R<Vec<Stmt>> {
        self.expect(Tk::LBrace)?;
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let old_octal = self.octal_pos.take();
        let body = self.parse_body(Tk::RBrace, simple);
        if body.is_ok() {
            self.octal_pos = old_octal;
            self.allow_in = old_in;
            self.next()?;
        }
        body
    }

    /// A class. The current token is `class`. If `decl` is true, this is a class declaration: the name is necessary.
    ///
    /// The frame of this function is on the stack while the members are parsed. Thus the head and the end of the
    /// class are functions that are not inlined.
    pub(super) fn parse_class(&mut self, decl: bool) -> R<Rc<Class>> {
        self.enter()?;
        let mut head = ClassHead::default();
        self.parse_class_head(decl, &mut head)?;
        let derived = head.super_class.is_some();
        let mut constructor = None;
        let mut members = Vec::new();
        while !self.is(Tk::RBrace) {
            if self.eat(Tk::Semi)? {
                continue;
            }
            self.parse_class_member(derived, &mut constructor, &mut members)?;
        }
        self.class_end(head, constructor, members)
    }

    /// The decorators, the name, and `extends` of a class, to the `{`. Put them into `out`.
    #[inline(never)]
    fn parse_class_head(&mut self, decl: bool, out: &mut ClassHead) -> R<()> {
        let decorators = std::mem::take(&mut self.pending_decorators);
        // The source text of a class starts at its decorators.
        let start = self.pending_decorators_start.take().unwrap_or(self.tok.start);
        self.next()?;
        // All code in a class is strict. This includes the name and `extends`.
        let old_strict = std::mem::replace(&mut self.f.strict, true);
        let mut name = None;
        if self.tok.kind == Tk::Ident && !self.is_kw(Kw::Extends) {
            name = Some(self.binding_ident()?);
        } else if decl {
            return self.unexpected();
        }
        let mut super_class = None;
        if self.eat_kw(Kw::Extends)? {
            self.potential_arrow_at = u32::MAX;
            super_class = Some(self.parse_lhs(None)?);
        }
        self.expect(Tk::LBrace)?;
        self.classes.push(ClassScope::default());
        *out = ClassHead { decorators, start, old_strict, name, super_class };
        Ok(())
    }

    /// The `}` of a class: check the private names, and make the class.
    #[inline(never)]
    fn class_end(&mut self, head: ClassHead, constructor: Option<Rc<Function>>, members: Vec<ClassMember>) -> R<Rc<Class>> {
        self.next()?;
        self.pop_class()?;
        self.f.strict = head.old_strict;
        self.leave();
        Ok(Rc::new(Class {
            name: head.name,
            super_class: head.super_class,
            constructor,
            members,
            decorators: head.decorators,
            span: (head.start, self.prev_end),
        }))
    }

    /// A list of decorators. The current token is `@`.
    pub(super) fn parse_decorators(&mut self) -> R<Vec<Expr>> {
        let mut list = Vec::new();
        while self.eat(Tk::At)? {
            list.push(self.parse_decorator()?);
        }
        Ok(list)
    }

    /// The decorators before a class. The current token is `@`. After the list, the current token is `class`.
    pub(super) fn parse_class_decorators(&mut self) -> R<()> {
        self.pending_decorators_start = Some(self.tok.start);
        self.pending_decorators = self.parse_decorators()?;
        if !self.is_kw(Kw::Class) {
            return self.err(self.tok.start, "a class must follow the decorators");
        }
        Ok(())
    }

    /// One decorator, after `@`: `(expression)`, or a name with `.name` and `.#name` parts and then, optionally,
    /// one list of arguments.
    fn parse_decorator(&mut self) -> R<Expr> {
        if self.eat(Tk::LParen)? {
            let old_in = std::mem::replace(&mut self.allow_in, true);
            let e = self.parse_expression(None)?;
            self.allow_in = old_in;
            self.expect(Tk::RParen)?;
            return Ok(e);
        }
        if self.tok.kind != Tk::Ident {
            return self.unexpected();
        }
        let start = self.tok.start;
        let name = self.take()?.name();
        self.check_ident(&name, start, false)?;
        self.note_ident_ref(&name, start)?;
        let mut e = Expr::Ident(name);
        while self.eat(Tk::Dot)? {
            let prop = match self.tok.kind {
                Tk::Ident => MemberProp::Name(self.take()?.name()),
                Tk::Private => {
                    let name = self.tok.name();
                    self.use_private(&name, self.tok.start)?;
                    self.next()?;
                    MemberProp::Private(name)
                }
                _ => return self.unexpected(),
            };
            e = Expr::Member { object: Box::new(e), prop, optional: false, pos: self.prev_end };
        }
        if self.is(Tk::LParen) {
            let args = self.parse_args()?;
            if matches!(&e, Expr::Ident(n) if &**n == "eval") {
                self.f.has_direct_eval = true;
            }
            e = Expr::Call { callee: Box::new(e), args, optional: false, pos: self.prev_end };
        }
        Ok(e)
    }

    /// The getter or the setter of `accessor x`: it reads or writes the private field `storage` of `this`.
    fn accessor_function(&self, storage: &Name, is_getter: bool, span: (u32, u32)) -> Rc<Function> {
        let field = Expr::Member { object: Box::new(Expr::This), prop: MemberProp::Private(storage.clone()), optional: false, pos: span.0 };
        let value: Name = "v".into();
        let (params, body) = if is_getter {
            (Vec::new(), vec![Stmt::Return(Some(field))])
        } else {
            let assign = Expr::Assign { op: None, target: Box::new(Pattern::Expr(Box::new(field))), value: Box::new(Expr::Ident(value.clone())) };
            (vec![Param { target: Pattern::Ident(value), default: None }], vec![Stmt::Expr(assign)])
        };
        Rc::new(Function {
            name: None,
            kind: if is_getter { FunctionKind::Getter } else { FunctionKind::Setter },
            is_async: false,
            is_generator: false,
            params,
            rest: None,
            body,
            strict: true,
            simple_params: true,
            has_direct_eval: false,
            uses_arguments: false,
            uses_this: true,
            span,
            params_at: NO_PARENS,
            names: Default::default(),
            body_skipped: false,
        })
    }

    /// A member of a class. The frame of this function is on the stack while the body of a method, a static block,
    /// or a field initializer is parsed. Thus the start of the member and each form are functions that are not
    /// inlined.
    fn parse_class_member(
        &mut self,
        derived: bool,
        constructor: &mut Option<Rc<Function>>,
        members: &mut Vec<ClassMember>,
    ) -> R<()> {
        let mut head = MemberHead::default();
        self.parse_member_start(&mut head)?;
        if head.is_static && self.is(Tk::LBrace) {
            return self.class_static_block(head, members);
        }
        self.parse_member_key(&mut head)?;
        if self.is(Tk::LParen) {
            return self.class_method(head, derived, constructor, members);
        }
        self.class_field(head, members)
    }

    /// The decorators and `static` at the start of a member. Put them into `head`.
    #[inline(never)]
    fn parse_member_start(&mut self, head: &mut MemberHead) -> R<()> {
        let decorators_pos = self.tok.start;
        let decorators = if self.is(Tk::At) { self.parse_decorators()? } else { Vec::new() };
        let mut is_static = false;
        if self.is_kw(Kw::Static)
            && !matches!(
                self.peek_kind(),
                Tk::LParen | Tk::Assign | Tk::Semi | Tk::RBrace | Tk::Eof
            )
        {
            self.next()?;
            is_static = true;
        }
        head.decorators = decorators;
        head.decorators_pos = decorators_pos;
        head.is_static = is_static;
        Ok(())
    }

    /// `static { ... }`. The current token is `{`.
    #[inline(never)]
    fn class_static_block(&mut self, head: MemberHead, members: &mut Vec<ClassMember>) -> R<()> {
        let MemberHead { decorators, decorators_pos, .. } = head;
        if !decorators.is_empty() {
            return self.err(decorators_pos, "a static block must not have decorators");
        }
        let func = self.parse_static_block()?;
        members.push(ClassMember {
            key: PropName::Num(0.0),
            is_static: true,
            kind: ClassMemberKind::StaticBlock(func),
            decorators,
        });
        Ok(())
    }

    /// The prefixes and the key of a member, after `static`. Put them into `head`.
    #[inline(never)]
    fn parse_member_key(&mut self, head: &mut MemberHead) -> R<()> {
        let start = self.tok.start;
        let mut is_async = false;
        let mut is_gen = false;
        // `Some(true)` is a getter. `Some(false)` is a setter.
        let mut accessor = None;
        if self.is_kw(Kw::Async) {
            let pk = self.peek();
            if !pk.nl_before && (prop_key_start(&pk, true) || pk.kind == Tk::Star) {
                self.next()?;
                is_async = true;
            }
        }
        if self.eat(Tk::Star)? {
            is_gen = true;
        }
        if !is_async
            && !is_gen
            && (self.is_kw(Kw::Get) || self.is_kw(Kw::Set))
            && prop_key_start(&self.peek(), true)
        {
            accessor = Some(self.is_kw(Kw::Get));
            self.next()?;
        }
        // `accessor x`: an auto-accessor.
        let mut auto_accessor = false;
        if !is_async && !is_gen && accessor.is_none() && self.is_kw(Kw::Accessor) {
            let pk = self.peek();
            if !pk.nl_before && prop_key_start(&pk, true) {
                self.next()?;
                auto_accessor = true;
            }
        }
        let key_pos = self.tok.start;
        let key = self.parse_prop_name(true)?;
        head.start = start;
        head.is_async = is_async;
        head.is_gen = is_gen;
        head.accessor = accessor;
        head.auto_accessor = auto_accessor;
        head.key_pos = key_pos;
        head.key = key;
        Ok(())
    }

    /// A method, a getter, a setter, or the constructor. The current token is `(`.
    #[inline(never)]
    fn class_method(
        &mut self,
        head: MemberHead,
        derived: bool,
        constructor: &mut Option<Rc<Function>>,
        members: &mut Vec<ClassMember>,
    ) -> R<()> {
        let kind = self.class_method_kind(&head, derived, constructor.is_some())?;
        match self.parse_function_rest(None, kind, head.is_async, head.is_gen, head.start) {
            Ok(func) => {
                add_method(head, kind, func, constructor, members);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Check a method before its parameters, declare its private name, and give the kind of its function.
    #[inline(never)]
    fn class_method_kind(&mut self, head: &MemberHead, derived: bool, has_constructor: bool) -> R<FunctionKind> {
        let MemberHead { is_static, is_async, is_gen, accessor, key_pos, .. } = *head;
        if head.auto_accessor {
            return self.unexpected();
        }
        if is_static && key_is(&head.key, "prototype") {
            return self.err(
                key_pos,
                "a static method must not have the name `prototype`",
            );
        }
        if !is_static && key_is(&head.key, "constructor") {
            // The constructor.
            if is_async || is_gen || accessor.is_some() {
                return self.err(
                    key_pos,
                    "a constructor must not be a getter, a setter, a generator or async",
                );
            }
            if has_constructor {
                return self.err(key_pos, "a class can have only one constructor");
            }
            if !head.decorators.is_empty() {
                return self.err(head.decorators_pos, "a constructor must not have decorators");
            }
            return Ok(if derived {
                FunctionKind::DerivedConstructor
            } else {
                FunctionKind::ClassConstructor
            });
        }
        let (kind, bit) = match accessor {
            Some(true) => (FunctionKind::Getter, PRIV_GET),
            Some(false) => (FunctionKind::Setter, PRIV_SET),
            None => (FunctionKind::Method, PRIV_OTHER),
        };
        if let PropName::Private(n) = &head.key {
            let static_bit = if is_static { PRIV_STATIC } else { 0 };
            self.declare_private(n, key_pos, bit | static_bit)?;
        }
        Ok(kind)
    }

    /// A field or an auto-accessor. The current token is the token after the key.
    #[inline(never)]
    fn class_field(&mut self, head: MemberHead, members: &mut Vec<ClassMember>) -> R<()> {
        let init = match self.class_field_check(&head) {
            Ok(true) => Some(self.parse_field_init()?),
            Ok(false) => None,
            Err(e) => return Err(e),
        };
        self.class_field_end(head, init, members)
    }

    /// The end of a field: the semicolon. Add the field to `members`.
    #[inline(never)]
    fn class_field_end(&mut self, head: MemberHead, init: Option<Rc<Function>>, members: &mut Vec<ClassMember>) -> R<()> {
        self.semicolon()?;
        let kind = if head.auto_accessor {
            self.auto_accessor(head.start, head.key_pos, init)
        } else {
            ClassMemberKind::Field(init)
        };
        members.push(ClassMember {
            key: head.key,
            is_static: head.is_static,
            kind,
            decorators: head.decorators,
        });
        Ok(())
    }

    /// Check a field before its initializer, and declare its private name. Read the `=` of the initializer, and
    /// give true if it is present.
    #[inline(never)]
    fn class_field_check(&mut self, head: &MemberHead) -> R<bool> {
        if head.is_async || head.is_gen || head.accessor.is_some() {
            return self.unexpected();
        }
        if key_is(&head.key, "constructor") || (head.is_static && key_is(&head.key, "prototype")) {
            return self.err(head.key_pos, "this name is not permitted for a field");
        }
        if let PropName::Private(n) = &head.key {
            let static_bit = if head.is_static { PRIV_STATIC } else { 0 };
            self.declare_private(n, head.key_pos, PRIV_OTHER | static_bit)?;
        }
        self.eat(Tk::Assign)
    }

    /// The member of `accessor x`: a private field for the value, a getter, and a setter.
    #[inline(never)]
    fn auto_accessor(&self, start: u32, key_pos: u32, init: Option<Rc<Function>>) -> ClassMemberKind {
        // A private name with a space cannot occur in source text. The position makes it different for each accessor.
        let storage: Name = format!("accessor {key_pos}").into();
        let span = (start, self.prev_end);
        let getter = self.accessor_function(&storage, true, span);
        let setter = self.accessor_function(&storage, false, span);
        ClassMemberKind::Accessor { storage, init, getter, setter }
    }

    /// The function state for field initializers and static blocks.
    fn class_init_state(&self) -> FnState {
        FnState {
            strict: true,
            super_prop: true,
            new_target: true,
            no_arguments: true,
            ..FnState::default()
        }
    }

    /// Make the state of a field initializer or a static block the current state.
    #[inline(never)]
    fn class_init_start(&mut self, await_reserved: bool) -> Outer {
        let mut state = self.class_init_state();
        state.await_reserved = await_reserved;
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.push_scope(true);
        Outer { f: outer, track: saved_track, allow_in: old_in }
    }

    /// Put the state of the class back, and make the function of a field initializer or a static block.
    #[inline(never)]
    fn class_init_end(&mut self, outer: Outer, body: Vec<Stmt>, start: u32) -> Rc<Function> {
        self.pop_scope();
        self.allow_in = outer.allow_in;
        self.track = outer.track;
        let inner = std::mem::replace(&mut self.f, outer.f);
        self.class_init_function(body, &inner, start)
    }

    /// A field initializer. It becomes a function whose body is one `Return`.
    fn parse_field_init(&mut self) -> R<Rc<Function>> {
        let start = self.tok.start;
        let outer = self.class_init_start(false);
        match self.parse_assign(None) {
            Ok(e) => Ok(self.class_init_end(outer, return_body(e), start)),
            Err(e) => Err(e),
        }
    }

    /// `static { ... }`. The current token is `{`.
    fn parse_static_block(&mut self) -> R<Rc<Function>> {
        let start = self.tok.start;
        self.next()?;
        let outer = self.class_init_start(true);
        let mut body = Vec::new();
        while !self.is(Tk::RBrace) {
            self.parse_list_item(&mut body)?;
        }
        self.next()?;
        Ok(self.class_init_end(outer, body, start))
    }

    fn class_init_function(&self, body: Vec<Stmt>, state: &FnState, start: u32) -> Rc<Function> {
        Rc::new(Function {
            name: None,
            kind: FunctionKind::ClassFieldInit,
            is_async: false,
            is_generator: false,
            params: Vec::new(),
            rest: None,
            body,
            strict: true,
            simple_params: true,
            has_direct_eval: state.has_direct_eval,
            uses_arguments: state.uses_arguments,
            uses_this: state.uses_this,
            span: (start, self.prev_end),
            params_at: NO_PARENS,
            names: Default::default(),
            body_skipped: false,
        })
    }

    /// A binding target: an identifier or a pattern. Used in declarations, parameters and `catch`.
    pub(super) fn parse_binding_target(&mut self) -> R<Pattern> {
        match self.tok.kind {
            Tk::Ident => Ok(Pattern::Ident(self.binding_ident()?)),
            Tk::LBracket => {
                self.enter()?;
                let old_in = std::mem::replace(&mut self.allow_in, true);
                let r = self.parse_array_binding();
                self.allow_in = old_in;
                self.leave();
                r
            }
            Tk::LBrace => {
                self.enter()?;
                let old_in = std::mem::replace(&mut self.allow_in, true);
                let r = self.parse_object_binding();
                self.allow_in = old_in;
                self.leave();
                r
            }
            _ => self.unexpected(),
        }
    }

    fn parse_array_binding(&mut self) -> R<Pattern> {
        self.next()?;
        let mut elems = Vec::new();
        let mut rest = None;
        while !self.is(Tk::RBracket) {
            if self.eat(Tk::Comma)? {
                elems.push(None);
                continue;
            }
            if self.eat(Tk::Ellipsis)? {
                rest = Some(Box::new(self.parse_binding_target()?));
                if !self.is(Tk::RBracket) {
                    return self.err(
                        self.tok.start,
                        "a rest element must be last and must not have a default",
                    );
                }
                break;
            }
            let target = self.parse_binding_target()?;
            let default = if self.eat(Tk::Assign)? {
                Some(self.parse_assign(None)?)
            } else {
                None
            };
            elems.push(Some(PatElem { target, default }));
            if !self.is(Tk::RBracket) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        Ok(Pattern::Array { elems, rest })
    }

    fn parse_object_binding(&mut self) -> R<Pattern> {
        self.next()?;
        let mut props = Vec::new();
        let mut rest = None;
        while !self.is(Tk::RBrace) {
            if self.eat(Tk::Ellipsis)? {
                rest = Some(Box::new(Pattern::Ident(self.binding_ident()?)));
                if !self.is(Tk::RBrace) {
                    return self.err(self.tok.start, "a rest property must be last");
                }
                break;
            }
            let pos = self.tok.start;
            let id = if self.tok.kind == Tk::Ident {
                Some(self.tok.name())
            } else {
                None
            };
            let key = self.parse_prop_name(false)?;
            let target = if self.eat(Tk::Colon)? {
                self.parse_binding_target()?
            } else {
                let Some(name) = id else {
                    return self.unexpected();
                };
                self.check_ident(&name, pos, true)?;
                if &*name == "await" {
                    self.track.await_ident.get_or_insert(pos);
                }
                Pattern::Ident(name)
            };
            let default = if self.eat(Tk::Assign)? {
                Some(self.parse_assign(None)?)
            } else {
                None
            };
            props.push(PatProp {
                key,
                target,
                default,
            });
            if !self.is(Tk::RBrace) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        Ok(Pattern::Object { props, rest })
    }
}
