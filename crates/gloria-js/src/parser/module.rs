//! Module items: `import` and `export` declarations.
//!
//! Each module item becomes an ordinary statement. The entries go into `ModuleState`. See `ast::Module`.

use super::*;
use crate::ast::*;
use crate::lexer::Val;
use std::rc::Rc;

/// The import and export entries of the module that the parser reads.
#[derive(Default)]
pub(super) struct ModuleState {
    requests: Vec<ModuleRequest>,
    imports: Vec<ImportEntry>,
    exports: Vec<ExportEntry>,
    export_names: HashSet<Name>,
    /// The local names in `export { x }` without `from`. The end of the module checks that they are declared.
    local_refs: Vec<(Name, u32)>,
    has_tla: bool,
}

impl<'a> Parser<'a> {
    /// The current scope is the top level of a module.
    pub(super) fn at_module_top(&self) -> bool {
        self.module.is_some() && self.scopes.len() == 1
    }

    /// An `await` expression or a `for await` statement was found. Record it if it is at the top level of a module.
    pub(super) fn note_top_level_await(&mut self) {
        if !self.f.in_function {
            if let Some(m) = &mut self.module {
                m.has_tla = true;
            }
        }
    }

    fn mstate(&mut self) -> &mut ModuleState {
        self.module.as_mut().expect("the parser does not read a module")
    }

    /// The current token is this contextual keyword (`as`, `from`), without an escape.
    fn is_word(&self, word: &str) -> bool {
        self.tok.kind == Tk::Ident && !self.tok.escaped && &*self.tok.name() == word
    }

    fn expect_word(&mut self, word: &str) -> R<()> {
        if self.is_word(word) {
            self.next()
        } else {
            self.unexpected()
        }
    }

    pub(super) fn parse_module_items(&mut self) -> R<Module> {
        let mut body = Vec::new();
        while !self.is(Tk::Eof) {
            body.push(Stmt::Pos(self.tok.start));
            if self.is_kw(Kw::Import) {
                let pk = self.peek();
                if pk.kind != Tk::LParen && pk.kind != Tk::Dot {
                    self.parse_import_decl()?;
                    body.push(Stmt::Empty);
                    continue;
                }
            } else if self.is(Tk::At) {
                // Decorators, then `class`, `export class`, or `export default class`.
                let pos = self.tok.start;
                self.pending_decorators = self.parse_decorators()?;
                if self.is_kw(Kw::Export) {
                    let pk = self.peek();
                    if !(pk.is_kw(Kw::Class) || pk.is_kw(Kw::Default) && self.peek2().is_kw(Kw::Class)) {
                        return self.err(pos, "a class must follow the decorators");
                    }
                    body.push(self.parse_export_decl()?);
                } else if self.is_kw(Kw::Class) {
                    body.push(self.parse_statement(Ctx::List)?);
                } else {
                    return self.err(pos, "a class must follow the decorators");
                }
                continue;
            } else if self.is_kw(Kw::Export) {
                body.push(self.parse_export_decl()?);
                continue;
            }
            body.push(self.parse_statement(Ctx::List)?);
        }
        let state = *self.module.take().expect("the parser does not read a module");
        let top = &self.scopes[0];
        for (name, pos) in &state.local_refs {
            if !top.lex.contains_key(name) && !top.vars.contains(name) {
                return self.err(*pos, &format!("the module exports `{name}` but does not declare it"));
            }
        }
        // `import { a } from "m"; export { a }` exports the binding of the other module directly.
        // `import * as ns from "m"; export { ns }` exports the namespace object of the other module.
        let mut exports = state.exports;
        for e in &mut exports {
            if let ExportEntry::Local { export, local } = e {
                // The binding of `import defer * as ns` holds the deferred namespace object. It stays a local export.
                let deferred = |i: &ImportEntry| i.name.is_none() && state.requests[i.request as usize].phase == ImportPhase::Defer;
                if let Some(i) = state.imports.iter().find(|i| i.local == *local && !deferred(i)) {
                    *e = ExportEntry::Indirect { export: export.clone(), request: i.request, name: i.name.clone() };
                }
            }
        }
        let regexps = self.regexp_positions();
        Ok(Module {
            program: Program { body, strict: true, is_module: true, regexps },
            requests: state.requests,
            imports: state.imports,
            exports,
            has_tla: state.has_tla,
        })
    }

    /// A string literal that is used as an import or export name. It must be well-formed Unicode.
    fn string_name(&mut self) -> R<Name> {
        let pos = self.tok.start;
        let Val::Str(s) = &self.tok.val else { return self.unexpected() };
        let Ok(text) = String::from_utf16(s) else {
            return self.err(pos, "an import or export name must not contain a lone surrogate");
        };
        self.next()?;
        Ok(Rc::from(text))
    }

    /// An import or export name: an identifier name (reserved words are permitted) or a string literal.
    /// The second item tells if it is a string literal.
    fn module_export_name(&mut self) -> R<(Name, bool)> {
        match self.tok.kind {
            Tk::Str => Ok((self.string_name()?, true)),
            Tk::Ident => {
                let n = self.tok.name();
                self.next()?;
                Ok((n, false))
            }
            _ => self.unexpected(),
        }
    }

    fn add_export_name(&mut self, name: &Name, pos: u32) -> R<()> {
        if !self.mstate().export_names.insert(name.clone()) {
            return self.err(pos, &format!("duplicate export `{name}`"));
        }
        Ok(())
    }

    /// The module specifier, the optional `with { ... }` and the semicolon. Return the index of the request.
    fn parse_module_request(&mut self, phase: ImportPhase) -> R<u32> {
        let Val::Str(s) = &self.tok.val else { return self.unexpected() };
        if !self.is(Tk::Str) {
            return self.unexpected();
        }
        let specifier: Name = Rc::from(String::from_utf16_lossy(s));
        self.next()?;
        let mut attributes: Vec<(Name, Name)> = Vec::new();
        if self.is_kw(Kw::With) {
            self.next()?;
            self.expect(Tk::LBrace)?;
            while !self.is(Tk::RBrace) {
                let pos = self.tok.start;
                let (key, _) = self.module_export_name()?;
                self.expect(Tk::Colon)?;
                let Val::Str(v) = &self.tok.val else { return self.unexpected() };
                if !self.is(Tk::Str) {
                    return self.unexpected();
                }
                let value: Name = Rc::from(String::from_utf16_lossy(v));
                self.next()?;
                if attributes.iter().any(|(k, _)| *k == key) {
                    return self.err(pos, &format!("duplicate import attribute `{key}`"));
                }
                attributes.push((key, value));
                if !self.is(Tk::RBrace) {
                    self.expect(Tk::Comma)?;
                }
            }
            self.next()?;
            attributes.sort();
        }
        self.semicolon()?;
        let request = ModuleRequest { specifier, attributes, phase };
        let requests = &mut self.mstate().requests;
        let index = match requests.iter().position(|r| *r == request) {
            Some(i) => i,
            None => {
                requests.push(request);
                requests.len() - 1
            }
        };
        Ok(index as u32)
    }

    /// Read the local name of an import and declare it.
    fn import_binding(&mut self) -> R<Name> {
        let pos = self.tok.start;
        let local = self.binding_ident()?;
        self.declare_lex(&local, pos, Bind::Lexical)?;
        Ok(local)
    }

    /// An `import` declaration. The current token is `import`.
    fn parse_import_decl(&mut self) -> R<()> {
        self.next()?;
        if self.is(Tk::Str) {
            self.parse_module_request(ImportPhase::Evaluation)?;
            return Ok(());
        }
        // Proposals after ES2025: `import defer * as ns from` and `import source x from`.
        if self.is_word("defer") && self.peek().kind == Tk::Star {
            self.next()?;
            self.next()?;
            self.expect_word("as")?;
            let local = self.import_binding()?;
            self.expect_word("from")?;
            let request = self.parse_module_request(ImportPhase::Defer)?;
            self.mstate().imports.push(ImportEntry { request, name: None, local });
            return Ok(());
        }
        // `import source from "m"` imports the default export with the name `source`.
        if self.is_word("source") {
            let pk = self.peek();
            if pk.kind == Tk::Ident && (&*pk.name() != "from" || self.peek2().kind == Tk::Ident) {
                self.next()?;
                let local = self.import_binding()?;
                self.expect_word("from")?;
                let request = self.parse_module_request(ImportPhase::Source)?;
                self.mstate().imports.push(ImportEntry { request, name: Some(SOURCE_BINDING.into()), local });
                return Ok(());
            }
        }
        // (the name in the other module, the local name)
        let mut names: Vec<(Option<Name>, Name)> = Vec::new();
        let mut more = true;
        if self.tok.kind == Tk::Ident {
            let local = self.import_binding()?;
            names.push((Some("default".into()), local));
            more = self.eat(Tk::Comma)?;
        }
        if more {
            if self.eat(Tk::Star)? {
                self.expect_word("as")?;
                let local = self.import_binding()?;
                names.push((None, local));
            } else if self.eat(Tk::LBrace)? {
                while !self.is(Tk::RBrace) {
                    if self.is(Tk::Str) {
                        let name = self.string_name()?;
                        self.expect_word("as")?;
                        let local = self.import_binding()?;
                        names.push((Some(name), local));
                    } else if self.tok.kind == Tk::Ident {
                        let pk = self.peek();
                        if pk.kind == Tk::Ident && !pk.escaped && &*pk.name() == "as" {
                            let name = self.tok.name();
                            self.next()?;
                            self.next()?;
                            let local = self.import_binding()?;
                            names.push((Some(name), local));
                        } else {
                            let local = self.import_binding()?;
                            names.push((Some(local.clone()), local));
                        }
                    } else {
                        return self.unexpected();
                    }
                    if !self.is(Tk::RBrace) {
                        self.expect(Tk::Comma)?;
                    }
                }
                self.next()?;
            } else {
                return self.unexpected();
            }
        }
        self.expect_word("from")?;
        let request = self.parse_module_request(ImportPhase::Evaluation)?;
        let m = self.mstate();
        for (name, local) in names {
            m.imports.push(ImportEntry { request, name, local });
        }
        Ok(())
    }

    /// An `export` declaration. The current token is `export`.
    fn parse_export_decl(&mut self) -> R<Stmt> {
        let start = self.tok.start;
        self.next()?;
        if self.eat(Tk::Star)? {
            if self.is_word("as") {
                self.next()?;
                let pos = self.tok.start;
                let (export, _) = self.module_export_name()?;
                self.add_export_name(&export, pos)?;
                self.expect_word("from")?;
                let request = self.parse_module_request(ImportPhase::Evaluation)?;
                self.mstate().exports.push(ExportEntry::Indirect { export, request, name: None });
            } else {
                self.expect_word("from")?;
                let request = self.parse_module_request(ImportPhase::Evaluation)?;
                self.mstate().exports.push(ExportEntry::Star { request });
            }
            return Ok(Stmt::Empty);
        }
        if self.eat(Tk::LBrace)? {
            // (local name, it is a string literal, export name, position)
            let mut specs: Vec<(Name, bool, Name, u32)> = Vec::new();
            while !self.is(Tk::RBrace) {
                let pos = self.tok.start;
                let (local, is_str) = self.module_export_name()?;
                let export = if self.is_word("as") {
                    self.next()?;
                    self.module_export_name()?.0
                } else {
                    local.clone()
                };
                specs.push((local, is_str, export, pos));
                if !self.is(Tk::RBrace) {
                    self.expect(Tk::Comma)?;
                }
            }
            self.next()?;
            if self.is_word("from") {
                self.next()?;
                for (_, _, export, pos) in &specs {
                    self.add_export_name(export, *pos)?;
                }
                let request = self.parse_module_request(ImportPhase::Evaluation)?;
                let m = self.mstate();
                for (local, _, export, _) in specs {
                    m.exports.push(ExportEntry::Indirect { export, request, name: Some(local) });
                }
            } else {
                for (local, is_str, export, pos) in specs {
                    if is_str {
                        return self.err(pos, "a string literal is not permitted as the local name of an export");
                    }
                    self.check_ident(&local, pos, false)?;
                    self.add_export_name(&export, pos)?;
                    let m = self.mstate();
                    m.local_refs.push((local.clone(), pos));
                    m.exports.push(ExportEntry::Local { export, local });
                }
                self.semicolon()?;
            }
            return Ok(Stmt::Empty);
        }
        if self.is_kw(Kw::Default) {
            self.next()?;
            return self.parse_export_default(start);
        }
        if self.is(Tk::At) {
            // `export @dec class C {}`. Decorators before and after `export` are not permitted together.
            if !self.pending_decorators.is_empty() {
                return self.err(self.tok.start, "decorators are not permitted before and after `export`");
            }
            self.parse_class_decorators()?;
        }
        let is_decl = self.is_kw(Kw::Var)
            || self.is_kw(Kw::Const)
            || self.is_kw(Kw::Function)
            || self.is_kw(Kw::Class)
            || (self.is_kw(Kw::Let) && self.let_starts_decl(&self.peek()))
            || (self.is_kw(Kw::Async) && {
                let pk = self.peek();
                pk.is_kw(Kw::Function) && !pk.nl_before
            });
        if !is_decl {
            return self.unexpected();
        }
        let pos = self.tok.start;
        let stmt = self.parse_statement(Ctx::List)?;
        let mut names = Vec::new();
        match &stmt {
            Stmt::VarDecl(d) => d.decls.iter().for_each(|d| bound_names(&d.target, &mut names)),
            Stmt::Function(f) => names.extend(f.name.clone()),
            Stmt::Class(c) => names.extend(c.name.clone()),
            _ => return self.err(pos, "a declaration must follow `export`"),
        }
        for n in names {
            self.add_export_name(&n, pos)?;
            self.mstate().exports.push(ExportEntry::Local { export: n.clone(), local: n });
        }
        Ok(stmt)
    }

    /// The part after `export default`.
    fn parse_export_default(&mut self, start: u32) -> R<Stmt> {
        let default: Name = "default".into();
        self.add_export_name(&default, start)?;
        let pos = self.tok.start;
        let is_async = self.is_kw(Kw::Async) && {
            let pk = self.peek();
            pk.is_kw(Kw::Function) && !pk.nl_before
        };
        if is_async || self.is_kw(Kw::Function) {
            if is_async {
                self.next()?;
            }
            let pk = self.peek();
            let anonymous = pk.kind == Tk::LParen || (pk.kind == Tk::Star && self.peek2().kind == Tk::LParen);
            let mut f = self.parse_function(pos, is_async, !anonymous)?;
            if anonymous {
                if let Some(f) = Rc::get_mut(&mut f) {
                    f.name = Some(default.clone());
                }
            }
            let local = f.name.clone().unwrap_or_else(|| default.clone());
            self.declare_lex(&local, pos, Bind::Lexical)?;
            self.mstate().exports.push(ExportEntry::Local { export: default, local });
            return Ok(Stmt::Function(f));
        }
        if self.is(Tk::At) {
            if !self.pending_decorators.is_empty() {
                return self.err(self.tok.start, "decorators are not permitted before and after `export`");
            }
            self.parse_class_decorators()?;
        }
        if self.is_kw(Kw::Class) {
            let mut c = self.parse_class(false)?;
            if c.name.is_none() {
                if let Some(c) = Rc::get_mut(&mut c) {
                    c.name = Some(default.clone());
                }
            }
            let local = c.name.clone().unwrap_or_else(|| default.clone());
            self.declare_lex(&local, pos, Bind::Lexical)?;
            self.mstate().exports.push(ExportEntry::Local { export: default, local });
            return Ok(Stmt::Class(c));
        }
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let e = self.parse_assign(None)?;
        self.allow_in = old_in;
        self.semicolon()?;
        self.declare_lex(&default, pos, Bind::Lexical)?;
        self.mstate().exports.push(ExportEntry::Local { export: default.clone(), local: default.clone() });
        Ok(Stmt::VarDecl(VarDecl { kind: VarKind::Const, decls: vec![Declarator { target: Pattern::Ident(default), init: Some(e) }] }))
    }
}
