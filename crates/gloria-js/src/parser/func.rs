//! Functions, classes, binding patterns.

use super::expr::{prop_key_start, str_eq};
use super::*;
use crate::ast::*;
use std::rc::Rc;

impl<'a> Parser<'a> {
    /// A function that starts with `function`. The current token is `function`. If `decl` is true, this is a function declaration.
    pub(super) fn parse_function(
        &mut self,
        start: u32,
        is_async: bool,
        decl: bool,
    ) -> R<Rc<Function>> {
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
        let outer_strict = self.f.strict;
        let f = self.parse_function_rest(
            name.map(|n| (n, name_pos, decl)),
            FunctionKind::Normal,
            is_async,
            is_gen,
            start,
        )?;
        if decl && f.strict && !outer_strict {
            if let Some(n) = &f.name {
                self.check_strict_name(n, name_pos)?;
            }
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
    pub(super) fn parse_function_rest(
        &mut self,
        name: Option<(Name, u32, bool)>,
        kind: FunctionKind,
        is_async: bool,
        is_gen: bool,
        start: u32,
    ) -> R<Rc<Function>> {
        self.enter()?;
        let method = matches!(
            kind,
            FunctionKind::Method
                | FunctionKind::Getter
                | FunctionKind::Setter
                | FunctionKind::ClassConstructor
                | FunctionKind::DerivedConstructor
        );
        let state = FnState {
            strict: self.f.strict,
            yield_kw: is_gen,
            await_kw: is_async,
            in_function: true,
            super_prop: method,
            super_call: kind == FunctionKind::DerivedConstructor,
            new_target: true,
            ..FnState::default()
        };
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.push_scope(true);

        // Parameters.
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

        let body = self.parse_function_body(simple)?;

        // The body can make the function strict. Thus the names are checked again here.
        let unique = self.f.strict || !simple || method;
        let mut seen = HashSet::new();
        for n in &names {
            self.check_ident(n, params_pos, true)?;
            if !seen.insert(n.clone()) && unique {
                return self.err(params_pos, &format!("duplicate parameter `{n}`"));
            }
        }
        if let Some((n, pos, false)) = &name {
            self.check_ident(n, *pos, true)?;
        }

        self.pop_scope();
        self.allow_in = old_in;
        self.track = saved_track;
        let inner = std::mem::replace(&mut self.f, outer);
        self.leave();
        Ok(Rc::new(Function {
            name: name.map(|n| n.0),
            kind,
            is_async,
            is_generator: is_gen,
            params,
            rest,
            body,
            strict: inner.strict,
            simple_params: simple,
            has_direct_eval: inner.has_direct_eval,
            uses_arguments: inner.uses_arguments,
            uses_this: inner.uses_this,
            span: (start, self.prev_end),
        }))
    }

    /// A function body in `{ ... }`. `simple` tells if the parameters are simple.
    pub(super) fn parse_function_body(&mut self, simple: bool) -> R<Vec<Stmt>> {
        self.expect(Tk::LBrace)?;
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let old_octal = self.octal_pos.take();
        let body = self.parse_body(Tk::RBrace, simple)?;
        self.octal_pos = old_octal;
        self.allow_in = old_in;
        self.next()?;
        Ok(body)
    }

    /// A class. The current token is `class`. If `decl` is true, this is a class declaration: the name is necessary.
    pub(super) fn parse_class(&mut self, decl: bool) -> R<Rc<Class>> {
        self.enter()?;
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
        let derived = super_class.is_some();
        self.expect(Tk::LBrace)?;
        self.classes.push(ClassScope::default());
        let mut constructor = None;
        let mut members = Vec::new();
        while !self.is(Tk::RBrace) {
            if self.eat(Tk::Semi)? {
                continue;
            }
            self.parse_class_member(derived, &mut constructor, &mut members)?;
        }
        self.next()?;
        self.pop_class()?;
        self.f.strict = old_strict;
        self.leave();
        Ok(Rc::new(Class {
            name,
            super_class,
            constructor,
            members,
            decorators,
            span: (start, self.prev_end),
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
        })
    }

    fn parse_class_member(
        &mut self,
        derived: bool,
        constructor: &mut Option<Rc<Function>>,
        members: &mut Vec<ClassMember>,
    ) -> R<()> {
        let decorators_pos = self.tok.start;
        let decorators = if self.is(Tk::At) { self.parse_decorators()? } else { Vec::new() };
        let mut is_static = false;
        if self.is_kw(Kw::Static) {
            let pk = self.peek();
            if !matches!(
                pk.kind,
                Tk::LParen | Tk::Assign | Tk::Semi | Tk::RBrace | Tk::Eof
            ) {
                self.next()?;
                is_static = true;
                if self.is(Tk::LBrace) {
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
                    return Ok(());
                }
            }
        }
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
        let named = |s: &str| matches!(&key, PropName::Str(k) if str_eq(k, s));
        let private_name = match &key {
            PropName::Private(n) => Some(n.clone()),
            _ => None,
        };
        let static_bit = if is_static { PRIV_STATIC } else { 0 };

        if self.is(Tk::LParen) {
            if auto_accessor {
                return self.unexpected();
            }
            if is_static && named("prototype") {
                return self.err(
                    key_pos,
                    "a static method must not have the name `prototype`",
                );
            }
            if !is_static && named("constructor") {
                // The constructor.
                if is_async || is_gen || accessor.is_some() {
                    return self.err(
                        key_pos,
                        "a constructor must not be a getter, a setter, a generator or async",
                    );
                }
                if constructor.is_some() {
                    return self.err(key_pos, "a class can have only one constructor");
                }
                if !decorators.is_empty() {
                    return self.err(decorators_pos, "a constructor must not have decorators");
                }
                let kind = if derived {
                    FunctionKind::DerivedConstructor
                } else {
                    FunctionKind::ClassConstructor
                };
                *constructor = Some(self.parse_function_rest(None, kind, false, false, start)?);
                return Ok(());
            }
            let (kind, bit) = match accessor {
                Some(true) => (FunctionKind::Getter, PRIV_GET),
                Some(false) => (FunctionKind::Setter, PRIV_SET),
                None => (FunctionKind::Method, PRIV_OTHER),
            };
            if let Some(n) = &private_name {
                self.declare_private(n, key_pos, bit | static_bit)?;
            }
            let func = self.parse_function_rest(None, kind, is_async, is_gen, start)?;
            let kind = match accessor {
                Some(true) => ClassMemberKind::Getter(func),
                Some(false) => ClassMemberKind::Setter(func),
                None => ClassMemberKind::Method(func),
            };
            members.push(ClassMember {
                key,
                is_static,
                kind,
                decorators,
            });
            return Ok(());
        }
        if is_async || is_gen || accessor.is_some() {
            return self.unexpected();
        }

        // A field.
        if named("constructor") || (is_static && named("prototype")) {
            return self.err(key_pos, "this name is not permitted for a field");
        }
        if let Some(n) = &private_name {
            self.declare_private(n, key_pos, PRIV_OTHER | static_bit)?;
        }
        let init = if self.eat(Tk::Assign)? {
            Some(self.parse_field_init()?)
        } else {
            None
        };
        self.semicolon()?;
        let kind = if auto_accessor {
            // A private name with a space cannot occur in source text. The position makes it different for each accessor.
            let storage: Name = format!("accessor {key_pos}").into();
            let span = (start, self.prev_end);
            let getter = self.accessor_function(&storage, true, span);
            let setter = self.accessor_function(&storage, false, span);
            ClassMemberKind::Accessor { storage, init, getter, setter }
        } else {
            ClassMemberKind::Field(init)
        };
        members.push(ClassMember {
            key,
            is_static,
            kind,
            decorators,
        });
        Ok(())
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

    /// A field initializer. It becomes a function whose body is one `Return`.
    fn parse_field_init(&mut self) -> R<Rc<Function>> {
        let start = self.tok.start;
        let state = self.class_init_state();
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.push_scope(true);
        let e = self.parse_assign(None)?;
        self.pop_scope();
        self.allow_in = old_in;
        self.track = saved_track;
        let inner = std::mem::replace(&mut self.f, outer);
        Ok(self.class_init_function(vec![Stmt::Return(Some(e))], &inner, start))
    }

    /// `static { ... }`. The current token is `{`.
    fn parse_static_block(&mut self) -> R<Rc<Function>> {
        let start = self.tok.start;
        self.next()?;
        let mut state = self.class_init_state();
        state.await_reserved = true;
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.push_scope(true);
        let mut body = Vec::new();
        while !self.is(Tk::RBrace) {
            body.push(Stmt::Pos(self.tok.start));
            body.push(self.parse_statement(Ctx::List)?);
        }
        self.next()?;
        self.pop_scope();
        self.allow_in = old_in;
        self.track = saved_track;
        let inner = std::mem::replace(&mut self.f, outer);
        Ok(self.class_init_function(body, &inner, start))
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
