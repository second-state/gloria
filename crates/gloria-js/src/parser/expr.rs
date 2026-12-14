//! Expressions.
//!
//! The parser reads destructuring assignment and arrow parameters as expressions first. When it sees `=` or `=>`, it converts them to `Pattern`.
//! Some forms are valid in only one reading (`{a = 1}`, `[...a,]`, a parenthesized target, a duplicate `__proto__`).
//! `Cover` records them first. When the reading is known, the parser reports the error or drops the record.

use super::*;
use crate::ast::*;
use crate::lexer::{utf16, Val};
use std::rc::Rc;

/// Errors whose reading is not yet known. Each item is a position.
#[derive(Default)]
pub(super) struct Cover {
    /// `{a = 1}`: valid only as a pattern.
    shorthand: Option<u32>,
    /// A comma after a rest element: not valid as a pattern.
    trailing_comma: Option<u32>,
    /// A parenthesized thing that is not a simple target: not valid as an assignment pattern.
    paren_assign: Option<u32>,
    /// Any parenthesized thing: not valid as a binding pattern.
    paren_bind: Option<u32>,
    /// A duplicate `__proto__`: valid only as a pattern.
    double_proto: Option<u32>,
}

type Cv<'c> = Option<&'c mut Cover>;

enum Op {
    Bin(BinaryOp),
    Log(LogicalOp),
}

/// A prefix operator of a unary expression.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Unary(UnaryOp),
    Update(UpdateOp),
    Await,
}

const PREC_BITOR: u8 = 3;
const PREC_REL: u8 = 7;
const PREC_EXP: u8 = 11;

pub(super) fn str_eq(s: &[u16], t: &str) -> bool {
    s.len() == t.len() && s.iter().zip(t.bytes()).all(|(a, b)| *a == b as u16)
}

fn is_arrow(e: &Expr) -> bool {
    matches!(e, Expr::Function(f) if f.kind == FunctionKind::Arrow)
}

pub(super) fn prop_key_start(t: &Token, class: bool) -> bool {
    matches!(
        t.kind,
        Tk::Ident | Tk::Str | Tk::Num | Tk::BigInt | Tk::LBracket
    ) || (class && t.kind == Tk::Private)
}

impl<'a> Parser<'a> {
    pub(super) fn check_expr_errors(&self, c: &Cover) -> R<()> {
        if let Some(p) = c.shorthand {
            return self.err(
                p,
                "a shorthand property in an object literal must not have an initializer",
            );
        }
        if let Some(p) = c.double_proto {
            return self.err(p, "duplicate `__proto__` in an object literal");
        }
        Ok(())
    }

    pub(super) fn check_pattern_errors(&self, c: &Cover, binding: bool) -> R<()> {
        if let Some(p) = c.trailing_comma {
            return self.err(p, "a comma is not permitted after a rest element");
        }
        if let Some(p) = if binding {
            c.paren_bind
        } else {
            c.paren_assign
        } {
            return self.err(p, "a destructuring target must not be parenthesized");
        }
        Ok(())
    }

    /// An arrow function ended here. An operator, a call or a member access must not follow it.
    fn just_arrow(&self, e: &Expr) -> bool {
        self.arrow_end == self.prev_end && is_arrow(e)
    }

    /// Run `f` with `allow_in` set to true (inside parentheses, brackets and braces).
    fn with_in<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let old = std::mem::replace(&mut self.allow_in, true);
        let r = f(self);
        self.allow_in = old;
        r
    }

    /// An expression with commas.
    pub(super) fn parse_expression(&mut self, mut cover: Cv) -> R<Expr> {
        let first = self.parse_assign(cover.as_deref_mut())?;
        if !self.is(Tk::Comma) {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.eat(Tk::Comma)? {
            list.push(self.parse_assign(cover.as_deref_mut())?);
        }
        Ok(Expr::Seq(list))
    }

    pub(super) fn parse_assign(&mut self, cover: Cv) -> R<Expr> {
        self.enter()?;
        // Count the chain length of the inner expression separately. On exit, keep the larger value.
        let saved = std::mem::take(&mut self.chain);
        let r = self.parse_assign_inner(cover);
        self.chain = self.chain.max(saved);
        self.leave();
        r
    }

    /// The chain has one more link. A chain such as `a + b + c` or `a.b.c` adds one level to the syntax tree for each link.
    fn chain_link(&mut self, left: u32) -> R<()> {
        self.chain = self.chain.max(left) + 1;
        if self.chain > MAX_CHAIN || self.chain as usize * CHAIN_LINK_STACK > crate::guard::stack_remaining() {
            return self.err(self.tok.start, "expression too long");
        }
        Ok(())
    }

    fn parse_assign_inner(&mut self, cover: Cv) -> R<Expr> {
        if self.tok.kind == Tk::Ident && self.tok.kw == Kw::Yield && self.f.yield_kw {
            if self.tok.escaped {
                return self.err(self.tok.start, "a keyword must not contain an escape");
            }
            return self.parse_yield();
        }
        let mut own = Cover::default();
        let is_own = cover.is_none();
        let c: &mut Cover = match cover {
            Some(c) => c,
            None => &mut own,
        };
        // Put the records of the outer expression away first. This part looks only at its own records.
        let saved = (
            c.paren_assign.take(),
            c.trailing_comma.take(),
            c.double_proto.take(),
        );
        let start = self.tok.start;
        if matches!(self.tok.kind, Tk::LParen | Tk::Ident) {
            self.potential_arrow_at = start;
        }
        let left = self.parse_cond(Some(c))?;
        let result = match self.assign_op() {
            Some(op) => {
                let target = match op {
                    None => {
                        if matches!(left, Expr::Array(_) | Expr::Object(_)) {
                            self.check_pattern_errors(c, false)?;
                        }
                        self.assign_pattern_from(left, start, true)?
                    }
                    Some(op) => {
                        let allow_call = matches!(op, AssignOp::Binary(_));
                        self.check_simple_target(&left, start, allow_call)?;
                        match left {
                            Expr::Ident(n) => Pattern::Ident(n),
                            e => Pattern::Expr(Box::new(e)),
                        }
                    }
                };
                // `(a) = function () {}` does not give the name `a` to the function. A name in parentheses
                // is an expression target, not a name target.
                let target = match target {
                    Pattern::Ident(n) if self.src.as_bytes()[start as usize] == b'(' => Pattern::Expr(Box::new(Expr::Ident(n))),
                    t => t,
                };
                // The left side is now a pattern. Its records are not useful any more.
                c.paren_assign = None;
                c.trailing_comma = None;
                c.double_proto = None;
                if c.shorthand.is_some_and(|p| p >= start) {
                    c.shorthand = None;
                }
                self.next()?;
                let value = self.parse_assign(None)?;
                Expr::Assign {
                    op,
                    target: Box::new(target),
                    value: Box::new(value),
                }
            }
            None => {
                if is_own {
                    self.check_expr_errors(c)?;
                }
                left
            }
        };
        if saved.0.is_some() {
            c.paren_assign = saved.0;
        }
        if saved.1.is_some() {
            c.trailing_comma = saved.1;
        }
        if saved.2.is_some() {
            c.double_proto = saved.2;
        }
        Ok(result)
    }

    /// If the current token is an assignment operator, return it. The outer `Some` means "is an assignment". The inner `None` means `=`.
    fn assign_op(&self) -> Option<Option<AssignOp>> {
        use AssignOp::{Binary as B, Logical as L};
        Some(match self.tok.kind {
            Tk::Assign => None,
            Tk::PlusEq => Some(B(BinaryOp::Add)),
            Tk::MinusEq => Some(B(BinaryOp::Sub)),
            Tk::StarEq => Some(B(BinaryOp::Mul)),
            Tk::SlashEq => Some(B(BinaryOp::Div)),
            Tk::PercentEq => Some(B(BinaryOp::Mod)),
            Tk::StarStarEq => Some(B(BinaryOp::Exp)),
            Tk::ShlEq => Some(B(BinaryOp::Shl)),
            Tk::ShrEq => Some(B(BinaryOp::Shr)),
            Tk::UShrEq => Some(B(BinaryOp::UShr)),
            Tk::AmpEq => Some(B(BinaryOp::BitAnd)),
            Tk::PipeEq => Some(B(BinaryOp::BitOr)),
            Tk::CaretEq => Some(B(BinaryOp::BitXor)),
            Tk::AmpAmpEq => Some(L(LogicalOp::And)),
            Tk::PipePipeEq => Some(L(LogicalOp::Or)),
            Tk::QQEq => Some(L(LogicalOp::Nullish)),
            _ => return None,
        })
    }

    /// The current token can start an expression.
    fn starts_expr(&self) -> bool {
        match self.tok.kind {
            Tk::Ident => !(self.is_kw(Kw::In) || self.is_kw(Kw::Instanceof)),
            Tk::Num
            | Tk::BigInt
            | Tk::Str
            | Tk::Template
            | Tk::Regex
            | Tk::LParen
            | Tk::LBracket
            | Tk::LBrace
            | Tk::Plus
            | Tk::Minus
            | Tk::Bang
            | Tk::Tilde
            | Tk::PlusPlus
            | Tk::MinusMinus
            | Tk::Slash
            | Tk::SlashEq
            | Tk::Private
            | Tk::At => true,
            _ => false,
        }
    }

    fn parse_yield(&mut self) -> R<Expr> {
        self.track.yield_expr.get_or_insert(self.tok.start);
        self.next()?;
        if self.tok.nl_before {
            return Ok(Expr::Yield {
                arg: None,
                delegate: false,
            });
        }
        if self.eat(Tk::Star)? {
            let arg = self.parse_assign(None)?;
            return Ok(Expr::Yield {
                arg: Some(Box::new(arg)),
                delegate: true,
            });
        }
        if self.starts_expr() {
            let arg = self.parse_assign(None)?;
            return Ok(Expr::Yield {
                arg: Some(Box::new(arg)),
                delegate: false,
            });
        }
        Ok(Expr::Yield {
            arg: None,
            delegate: false,
        })
    }

    fn parse_cond(&mut self, cover: Cv) -> R<Expr> {
        let test = self.parse_binary(0, cover)?;
        if !self.is(Tk::Question) || self.just_arrow(&test) {
            return Ok(test);
        }
        self.next()?;
        let cons = self.with_in(|p| p.parse_assign(None))?;
        self.expect(Tk::Colon)?;
        let alt = self.parse_assign(None)?;
        Ok(Expr::Cond {
            test: Box::new(test),
            cons: Box::new(cons),
            alt: Box::new(alt),
        })
    }

    fn binop(&self) -> Option<(u8, Op)> {
        use BinaryOp::*;
        Some(match self.tok.kind {
            Tk::QQ => (1, Op::Log(LogicalOp::Nullish)),
            Tk::PipePipe => (1, Op::Log(LogicalOp::Or)),
            Tk::AmpAmp => (2, Op::Log(LogicalOp::And)),
            Tk::Pipe => (3, Op::Bin(BitOr)),
            Tk::Caret => (4, Op::Bin(BitXor)),
            Tk::Amp => (5, Op::Bin(BitAnd)),
            Tk::EqEq => (6, Op::Bin(Eq)),
            Tk::Ne => (6, Op::Bin(Ne)),
            Tk::EqEqEq => (6, Op::Bin(StrictEq)),
            Tk::NeEq => (6, Op::Bin(StrictNe)),
            Tk::Lt => (7, Op::Bin(Lt)),
            Tk::Le => (7, Op::Bin(Le)),
            Tk::Gt => (7, Op::Bin(Gt)),
            Tk::Ge => (7, Op::Bin(Ge)),
            Tk::Shl => (8, Op::Bin(Shl)),
            Tk::Shr => (8, Op::Bin(Shr)),
            Tk::UShr => (8, Op::Bin(UShr)),
            Tk::Plus => (9, Op::Bin(Add)),
            Tk::Minus => (9, Op::Bin(Sub)),
            Tk::Star => (10, Op::Bin(Mul)),
            Tk::Slash => (10, Op::Bin(Div)),
            Tk::Percent => (10, Op::Bin(Mod)),
            Tk::StarStar => (PREC_EXP, Op::Bin(Exp)),
            Tk::Ident if self.is_kw(Kw::Instanceof) => (PREC_REL, Op::Bin(Instanceof)),
            Tk::Ident if self.is_kw(Kw::In) && self.allow_in => (PREC_REL, Op::Bin(In)),
            _ => return None,
        })
    }

    fn parse_binary(&mut self, min: u8, cover: Cv) -> R<Expr> {
        let mut left;
        // The left side is a unary expression without parentheses. It is not permitted as the left side of `**`.
        let mut left_unary = false;
        if self.is(Tk::Private) {
            // `#x in obj`
            let name = self.tok.name();
            let pos = self.tok.start;
            if min > PREC_REL {
                return self.unexpected();
            }
            self.use_private(&name, pos)?;
            self.next()?;
            if !(self.is_kw(Kw::In) && self.allow_in) {
                return self.unexpected();
            }
            self.next()?;
            let object = self.parse_binary(PREC_REL + 1, None)?;
            left = Expr::PrivateIn {
                name,
                object: Box::new(object),
            };
        } else {
            (left, left_unary) = self.parse_unary(cover)?;
            if self.just_arrow(&left) {
                return Ok(left);
            }
        }
        // The last logical operator at this level. `??` must not mix directly with `||` and `&&`.
        let mut last: Option<LogicalOp> = None;
        while let Some((prec, op)) = self.binop() {
            if prec < min {
                break;
            }
            let pos = self.tok.start;
            let left_chain = std::mem::take(&mut self.chain);
            match op {
                Op::Bin(BinaryOp::Exp) => {
                    if left_unary {
                        return self.err(
                            pos,
                            "the left side of `**` must not be a unary expression; add parentheses",
                        );
                    }
                    self.next()?;
                    self.enter()?;
                    let right = self.parse_binary(PREC_EXP, None)?;
                    self.leave();
                    left = Expr::Binary {
                        op: BinaryOp::Exp,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                    last = None;
                }
                Op::Bin(op) => {
                    self.next()?;
                    let right = self.parse_binary(prec + 1, None)?;
                    left = Expr::Binary {
                        op,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                    last = None;
                }
                Op::Log(op) => {
                    let mixed = match op {
                        LogicalOp::Nullish => matches!(last, Some(LogicalOp::And | LogicalOp::Or)),
                        _ => last == Some(LogicalOp::Nullish),
                    };
                    if mixed {
                        return self.err(pos, "add parentheses to mix `??` with `||` or `&&`");
                    }
                    self.next()?;
                    let right = match op {
                        LogicalOp::Nullish => self.parse_binary(PREC_BITOR, None)?,
                        _ => self.parse_binary(prec + 1, None)?,
                    };
                    left = Expr::Logical {
                        op,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                    last = Some(op);
                }
            }
            left_unary = false;
            self.chain_link(left_chain)?;
        }
        Ok(left)
    }

    /// Return the expression, and tell if it is a unary expression without parentheses.
    ///
    /// The frame of this function is on the stack once for each level of nested expressions. Thus it calls the
    /// two forms through functions that are not inlined: the locals of the form that does not run are not in
    /// the frame (docs/js-engine-design.md, section 5a).
    fn parse_unary(&mut self, cover: Cv) -> R<(Expr, bool)> {
        let op = match self.tok.kind {
            Tk::Plus => Prefix::Unary(UnaryOp::Plus),
            Tk::Minus => Prefix::Unary(UnaryOp::Neg),
            Tk::Bang => Prefix::Unary(UnaryOp::Not),
            Tk::Tilde => Prefix::Unary(UnaryOp::BitNot),
            Tk::PlusPlus => Prefix::Update(UpdateOp::Inc),
            Tk::MinusMinus => Prefix::Update(UpdateOp::Dec),
            Tk::Ident => match self.tok.kw {
                Kw::Delete if !self.tok.escaped => Prefix::Unary(UnaryOp::Delete),
                Kw::Void if !self.tok.escaped => Prefix::Unary(UnaryOp::Void),
                Kw::Typeof if !self.tok.escaped => Prefix::Unary(UnaryOp::Typeof),
                Kw::Await if self.f.await_kw => Prefix::Await,
                _ => return self.parse_postfix(cover),
            },
            _ => return self.parse_postfix(cover),
        };
        self.parse_prefix(op)
    }

    /// A unary expression with a prefix operator. The current token is the operator.
    #[inline(never)]
    fn parse_prefix(&mut self, op: Prefix) -> R<(Expr, bool)> {
        let pos = self.tok.start;
        if op == Prefix::Await {
            if self.tok.escaped {
                return self.err(pos, "a keyword must not contain an escape");
            }
            self.track.await_expr.get_or_insert(pos);
            self.note_top_level_await();
        }
        self.enter()?;
        self.next()?;
        let arg_pos = self.tok.start;
        let (arg, _) = self.parse_unary(None)?;
        self.leave();
        match op {
            Prefix::Unary(op) => {
                if op == UnaryOp::Delete {
                    self.check_delete(&arg, pos)?;
                }
                Ok((
                    Expr::Unary {
                        op,
                        arg: Box::new(arg),
                    },
                    true,
                ))
            }
            Prefix::Update(op) => {
                self.check_simple_target(&arg, arg_pos, true)?;
                Ok((
                    Expr::Update {
                        op,
                        prefix: true,
                        arg: Box::new(arg),
                    },
                    false,
                ))
            }
            Prefix::Await => Ok((Expr::Await(Box::new(arg)), true)),
        }
    }

    /// A left-hand-side expression, and a postfix `++` or `--` after it.
    #[inline(never)]
    fn parse_postfix(&mut self, cover: Cv) -> R<(Expr, bool)> {
        let start = self.tok.start;
        let expr = self.parse_lhs(cover)?;
        if self.just_arrow(&expr) {
            return Ok((expr, false));
        }
        if matches!(self.tok.kind, Tk::PlusPlus | Tk::MinusMinus) && !self.tok.nl_before {
            let op = if self.is(Tk::PlusPlus) {
                UpdateOp::Inc
            } else {
                UpdateOp::Dec
            };
            self.check_simple_target(&expr, start, true)?;
            self.next()?;
            return Ok((
                Expr::Update {
                    op,
                    prefix: false,
                    arg: Box::new(expr),
                },
                false,
            ));
        }
        Ok((expr, false))
    }

    fn check_delete(&self, arg: &Expr, pos: u32) -> R<()> {
        match arg {
            Expr::Ident(_) if self.f.strict => {
                self.err(pos, "strict mode does not permit `delete` of an identifier")
            }
            Expr::Member {
                prop: MemberProp::Private(_),
                ..
            } => self.err(pos, "`delete` of a private member is not permitted"),
            Expr::OptionalChain(inner) => self.check_delete(inner, pos),
            _ => Ok(()),
        }
    }

    /// Check that `e` is permitted as the target of operators such as `+=` and `++`.
    /// `allow_call`: in sloppy mode, `f() = 1` is a runtime error, not a syntax error.
    fn check_simple_target(&self, e: &Expr, pos: u32, allow_call: bool) -> R<()> {
        match e {
            Expr::Ident(n) => {
                if self.f.strict && (&**n == "eval" || &**n == "arguments") {
                    return self.err(
                        pos,
                        &format!("strict mode does not permit an assignment to `{n}`"),
                    );
                }
                Ok(())
            }
            Expr::Member { .. } | Expr::SuperMember(_) => Ok(()),
            // Annex B: a call as an assignment target is a ReferenceError at run time, not an early error.
            Expr::Call { .. } if allow_call && !self.f.strict => Ok(()),
            _ => self.err(pos, "invalid assignment target"),
        }
    }

    /// Convert an expression to an assignment target. `[a, b]` and `{a, b}` become patterns.
    pub(super) fn assign_pattern_from(
        &mut self,
        e: Expr,
        pos: u32,
        allow_call: bool,
    ) -> R<Pattern> {
        match e {
            Expr::Array(elems) => {
                let n = elems.len();
                let mut out = Vec::with_capacity(n);
                let mut rest = None;
                for (i, el) in elems.into_iter().enumerate() {
                    match el {
                        ArrayElem::Hole => out.push(None),
                        ArrayElem::Expr(e) => out.push(Some(self.pat_elem_from(e, pos)?)),
                        ArrayElem::Spread(e) => {
                            if i + 1 != n {
                                return self.err(pos, "a rest element must be last");
                            }
                            rest = Some(Box::new(self.assign_pattern_from(e, pos, false)?));
                        }
                    }
                }
                Ok(Pattern::Array { elems: out, rest })
            }
            Expr::Object(props) => {
                let n = props.len();
                let mut out = Vec::with_capacity(n);
                let mut rest = None;
                for (i, p) in props.into_iter().enumerate() {
                    match p {
                        Prop::Init { key, value, .. } => {
                            let el = self.pat_elem_from(value, pos)?;
                            out.push(PatProp {
                                key,
                                target: el.target,
                                default: el.default,
                            });
                        }
                        Prop::Spread(e) => {
                            if i + 1 != n {
                                return self.err(pos, "a rest property must be last");
                            }
                            if matches!(e, Expr::Array(_) | Expr::Object(_)) {
                                return self.err(
                                    pos,
                                    "the target of a rest property must not be a pattern",
                                );
                            }
                            rest = Some(Box::new(self.assign_pattern_from(e, pos, false)?));
                        }
                        _ => return self.err(pos, "invalid destructuring target"),
                    }
                }
                Ok(Pattern::Object { props: out, rest })
            }
            e => {
                self.check_simple_target(&e, pos, allow_call)?;
                Ok(match e {
                    Expr::Ident(n) => Pattern::Ident(n),
                    e => Pattern::Expr(Box::new(e)),
                })
            }
        }
    }

    fn pat_elem_from(&mut self, e: Expr, pos: u32) -> R<PatElem> {
        match e {
            Expr::Assign {
                op: None,
                target,
                value,
            } => Ok(PatElem {
                target: *target,
                default: Some(*value),
            }),
            e => Ok(PatElem {
                target: self.assign_pattern_from(e, pos, false)?,
                default: None,
            }),
        }
    }

    /// Convert an expression to one arrow parameter.
    fn param_from(&mut self, e: Expr, pos: u32) -> R<Param> {
        let el = self.pat_elem_from(e, pos)?;
        self.check_binding_pattern(&el.target, pos)?;
        Ok(Param {
            target: el.target,
            default: el.default,
        })
    }

    /// A binding pattern must not contain a member expression.
    fn check_binding_pattern(&self, p: &Pattern, pos: u32) -> R<()> {
        match p {
            Pattern::Ident(_) => Ok(()),
            Pattern::Expr(_) => self.err(pos, "a parameter must not be a member expression"),
            Pattern::Array { elems, rest } => {
                for e in elems.iter().flatten() {
                    self.check_binding_pattern(&e.target, pos)?;
                }
                match rest {
                    Some(r) => self.check_binding_pattern(r, pos),
                    None => Ok(()),
                }
            }
            Pattern::Object { props, rest } => {
                for p in props {
                    self.check_binding_pattern(&p.target, pos)?;
                }
                match rest {
                    Some(r) => self.check_binding_pattern(r, pos),
                    None => Ok(()),
                }
            }
        }
    }

    /// Left-hand-side expression: `new`, calls, member access, optional chains.
    pub(super) fn parse_lhs(&mut self, mut cover: Cv) -> R<Expr> {
        let start = self.tok.start;
        let e = if self.is_kw(Kw::New) {
            self.parse_new()?
        } else if self.is_kw(Kw::Super) {
            self.parse_super()?
        } else if self.is_kw(Kw::Import) {
            self.parse_import()?
        } else {
            self.parse_primary(cover.as_deref_mut())?
        };
        if self.just_arrow(&e) {
            return Ok(e);
        }
        self.parse_subscripts(e, start, cover, true)
    }

    /// The `.x`, `[x]`, `(...)`, templates and `?.` after `e`. If `calls` is false, do not consume calls (the callee of `new`).
    fn parse_subscripts(&mut self, mut e: Expr, start: u32, mut cover: Cv, calls: bool) -> R<Expr> {
        let mut in_chain = false;
        let mut any = false;
        loop {
            match self.tok.kind {
                Tk::Dot => {
                    self.first_subscript(&mut any, start, cover.as_deref_mut())?;
                    self.next()?;
                    let pos = self.tok.start;
                    let prop = self.parse_member_name()?;
                    e = Expr::Member {
                        object: Box::new(e),
                        prop,
                        optional: false,
                        pos,
                    };
                }
                Tk::QDot => {
                    if !calls {
                        return self.err(
                            self.tok.start,
                            "an optional chain is not permitted in the target of `new`",
                        );
                    }
                    self.first_subscript(&mut any, start, cover.as_deref_mut())?;
                    self.next()?;
                    in_chain = true;
                    let pos = self.tok.start;
                    match self.tok.kind {
                        Tk::LParen => {
                            let args = self.parse_args()?;
                            e = Expr::Call {
                                callee: Box::new(e),
                                args,
                                optional: true,
                                pos,
                            };
                        }
                        Tk::LBracket => {
                            self.next()?;
                            let prop = self.with_in(|p| p.parse_expression(None))?;
                            self.expect(Tk::RBracket)?;
                            e = Expr::Member {
                                object: Box::new(e),
                                prop: MemberProp::Computed(Box::new(prop)),
                                optional: true,
                                pos,
                            };
                        }
                        Tk::Template => {
                            return self.err(
                                self.tok.start,
                                "a template must not follow an optional chain",
                            )
                        }
                        _ => {
                            let prop = self.parse_member_name()?;
                            e = Expr::Member {
                                object: Box::new(e),
                                prop,
                                optional: true,
                                pos,
                            };
                        }
                    }
                }
                Tk::LBracket => {
                    self.first_subscript(&mut any, start, cover.as_deref_mut())?;
                    let pos = self.tok.start;
                    self.next()?;
                    let prop = self.with_in(|p| p.parse_expression(None))?;
                    self.expect(Tk::RBracket)?;
                    e = Expr::Member {
                        object: Box::new(e),
                        prop: MemberProp::Computed(Box::new(prop)),
                        optional: false,
                        pos,
                    };
                }
                Tk::LParen if calls => {
                    if !any && self.async_at == start && !self.tok.nl_before {
                        // `async (...)`: a call, or the parameters of an async arrow function.
                        e = self.parse_async_call(e, start)?;
                        if self.just_arrow(&e) {
                            return Ok(e);
                        }
                        any = true;
                        self.chain_link(0)?;
                        continue;
                    }
                    self.first_subscript(&mut any, start, cover.as_deref_mut())?;
                    let pos = self.tok.start;
                    let args = self.parse_args()?;
                    if matches!(&e, Expr::Ident(n) if &**n == "eval") {
                        self.f.has_direct_eval = true;
                    }
                    e = Expr::Call {
                        callee: Box::new(e),
                        args,
                        optional: false,
                        pos,
                    };
                }
                Tk::Template => {
                    if in_chain {
                        return self.err(
                            self.tok.start,
                            "a template must not follow an optional chain",
                        );
                    }
                    self.first_subscript(&mut any, start, cover.as_deref_mut())?;
                    e = self.parse_template(Some(e))?;
                }
                _ => break,
            }
            self.chain_link(0)?;
        }
        if in_chain {
            e = Expr::OptionalChain(Box::new(e));
        }
        Ok(e)
    }

    /// The first subscript: the thing before it is an expression, not a pattern.
    fn first_subscript(&mut self, any: &mut bool, start: u32, cover: Cv) -> R<()> {
        if *any {
            return Ok(());
        }
        *any = true;
        if let Some(c) = cover {
            if let Some(p) = c.shorthand.filter(|p| *p >= start) {
                return self.err(
                    p,
                    "a shorthand property in an object literal must not have an initializer",
                );
            }
            if let Some(p) = c.double_proto.filter(|p| *p >= start) {
                return self.err(p, "duplicate `__proto__` in an object literal");
            }
            c.paren_assign = None;
            c.trailing_comma = None;
        }
        Ok(())
    }

    /// The name after `.`: an identifier (keywords are permitted) or a private name.
    fn parse_member_name(&mut self) -> R<MemberProp> {
        match self.tok.kind {
            Tk::Ident => {
                let name = self.tok.name();
                self.next()?;
                Ok(MemberProp::Name(name))
            }
            Tk::Private => {
                let name = self.tok.name();
                self.use_private(&name, self.tok.start)?;
                self.next()?;
                Ok(MemberProp::Private(name))
            }
            _ => self.unexpected(),
        }
    }

    pub(super) fn parse_args(&mut self) -> R<Vec<Arg>> {
        self.expect(Tk::LParen)?;
        let old = std::mem::replace(&mut self.allow_in, true);
        let mut args = Vec::new();
        while !self.is(Tk::RParen) {
            if self.eat(Tk::Ellipsis)? {
                args.push(Arg::Spread(self.parse_assign(None)?));
            } else {
                args.push(Arg::Expr(self.parse_assign(None)?));
            }
            if !self.is(Tk::RParen) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        self.allow_in = old;
        Ok(args)
    }

    /// Put the three flags of the current function away and clear them. The parenthesized text can be arrow parameters.
    fn take_flags(&mut self) -> (bool, bool, bool) {
        let old = (
            self.f.uses_this,
            self.f.uses_arguments,
            self.f.has_direct_eval,
        );
        self.f.uses_this = false;
        self.f.uses_arguments = false;
        self.f.has_direct_eval = false;
        old
    }

    fn merge_flags(&mut self, old: (bool, bool, bool)) {
        self.f.uses_this |= old.0;
        self.f.uses_arguments |= old.1;
        self.f.has_direct_eval |= old.2;
    }

    /// `async (...)`. If `=>` follows, it is an async arrow function.
    fn parse_async_call(&mut self, callee: Expr, start: u32) -> R<Expr> {
        let saved_track = std::mem::take(&mut self.track);
        let saved_flags = self.take_flags();
        let old_in = std::mem::replace(&mut self.allow_in, true);
        self.next()?;
        let mut c = Cover::default();
        let mut args = Vec::new();
        // A comma after a spread argument: permitted in a call, not in parameters.
        let mut spread_comma = None;
        while !self.is(Tk::RParen) {
            if self.eat(Tk::Ellipsis)? {
                args.push(Arg::Spread(self.parse_assign(Some(&mut c))?));
                if self.is(Tk::Comma) {
                    spread_comma = Some(self.tok.start);
                }
            } else {
                args.push(Arg::Expr(self.parse_assign(Some(&mut c))?));
            }
            if !self.is(Tk::RParen) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        self.allow_in = old_in;
        if self.is(Tk::Arrow) && !self.tok.nl_before {
            self.check_pattern_errors(&c, true)?;
            if let Some(p) = spread_comma {
                return self.err(p, "a comma is not permitted after a rest parameter");
            }
            let inner = std::mem::replace(&mut self.track, saved_track);
            if let Some(p) = inner.yield_expr.or(inner.await_expr).or(inner.await_ident) {
                return self.err(p, "`yield` and `await` are not permitted in the parameters of an async arrow function");
            }
            let n = args.len();
            let mut params = Vec::with_capacity(n);
            let mut rest = None;
            for (i, a) in args.into_iter().enumerate() {
                match a {
                    Arg::Expr(e) => params.push(self.param_from(e, start)?),
                    Arg::Spread(e) => {
                        if i + 1 != n {
                            return self.err(start, "a rest parameter must be last");
                        }
                        let p = self.assign_pattern_from(e, start, false)?;
                        self.check_binding_pattern(&p, start)?;
                        rest = Some(p);
                    }
                }
            }
            let flags = self.take_flags();
            self.merge_flags(saved_flags);
            return self.parse_arrow(params, rest, true, start, flags);
        }
        self.check_expr_errors(&c)?;
        self.track.merge(saved_track);
        self.merge_flags(saved_flags);
        Ok(Expr::Call {
            callee: Box::new(callee),
            args,
            optional: false,
            pos: start,
        })
    }

    fn parse_new(&mut self) -> R<Expr> {
        self.enter()?;
        self.next()?;
        if self.eat(Tk::Dot)? {
            if !self.is_kw(Kw::Target) {
                return self.unexpected();
            }
            if !self.f.new_target {
                return self.err(
                    self.tok.start,
                    "`new.target` is permitted only in a function",
                );
            }
            self.f.uses_this = true;
            self.next()?;
            self.leave();
            return Ok(Expr::NewTarget);
        }
        let start = self.tok.start;
        let callee = self.parse_new_callee(start)?;
        let args = if self.is(Tk::LParen) {
            self.parse_args()?
        } else {
            Vec::new()
        };
        self.leave();
        Ok(Expr::New {
            callee: Box::new(callee),
            args,
            pos: start,
        })
    }

    /// The expression after `new` with its member accesses, before the arguments. The locals of this function are
    /// not in the frame of `parse_new`, which stays on the stack while the arguments are parsed.
    #[inline(never)]
    fn parse_new_callee(&mut self, start: u32) -> R<Expr> {
        let callee = self.parse_new_target(start)?;
        self.parse_subscripts(callee, start, None, false)
    }

    /// The expression after `new`, before its member accesses.
    fn parse_new_target(&mut self, start: u32) -> R<Expr> {
        if self.is_kw(Kw::New) {
            self.parse_new()
        } else if self.is_kw(Kw::Super) {
            let e = self.parse_super()?;
            if matches!(e, Expr::SuperCall(_)) {
                return self.err(start, "`new super()` is not permitted");
            }
            Ok(e)
        } else if self.is_kw(Kw::Import) {
            let e = self.parse_import()?;
            if matches!(e, Expr::ImportCall(_) | Expr::ImportCallWithOptions { .. } | Expr::ImportPhaseCall { .. }) {
                return self.err(start, "`new import()` is not permitted");
            }
            Ok(e)
        } else {
            // The target of `new` must not be an arrow function.
            self.potential_arrow_at = u32::MAX;
            self.parse_primary(None)
        }
    }

    fn parse_super(&mut self) -> R<Expr> {
        let pos = self.tok.start;
        self.next()?;
        self.f.uses_this = true;
        match self.tok.kind {
            Tk::LParen => {
                if !self.f.super_call {
                    return self.err(
                        pos,
                        "`super()` is permitted only in the constructor of a derived class",
                    );
                }
                Ok(Expr::SuperCall(self.parse_args()?))
            }
            Tk::Dot => {
                if !self.f.super_prop {
                    return self.err(pos, "`super` is permitted only in a method");
                }
                self.next()?;
                if self.tok.kind != Tk::Ident {
                    return self.unexpected();
                }
                let name = self.tok.name();
                self.next()?;
                Ok(Expr::SuperMember(MemberProp::Name(name)))
            }
            Tk::LBracket => {
                if !self.f.super_prop {
                    return self.err(pos, "`super` is permitted only in a method");
                }
                self.next()?;
                let prop = self.with_in(|p| p.parse_expression(None))?;
                self.expect(Tk::RBracket)?;
                Ok(Expr::SuperMember(MemberProp::Computed(Box::new(prop))))
            }
            _ => self.unexpected(),
        }
    }

    fn parse_import(&mut self) -> R<Expr> {
        let pos = self.tok.start;
        self.next()?;
        let mut phase = ImportPhase::Evaluation;
        if self.eat(Tk::Dot)? {
            if self.is_kw(Kw::Meta) {
                if self.module.is_none() {
                    return self.err(pos, "`import.meta` is permitted only in a module");
                }
                self.next()?;
                return Ok(Expr::ImportMeta);
            }
            // Proposals after ES2025: `import.defer(x)` and `import.source(x)`.
            phase = match (self.tok.kind == Tk::Ident && !self.tok.escaped).then(|| self.tok.name()).as_deref() {
                Some("defer") => ImportPhase::Defer,
                Some("source") => ImportPhase::Source,
                _ => return self.unexpected(),
            };
            self.next()?;
        }
        if !self.is(Tk::LParen) {
            return self.unexpected();
        }
        self.next()?;
        let arg = self.with_in(|p| p.parse_assign(None))?;
        let mut options = None;
        if self.eat(Tk::Comma)? && !self.is(Tk::RParen) {
            options = Some(self.with_in(|p| p.parse_assign(None))?);
            self.eat(Tk::Comma)?;
        }
        self.expect(Tk::RParen)?;
        if phase != ImportPhase::Evaluation {
            return Ok(Expr::ImportPhaseCall { phase, specifier: Box::new(arg), options: options.map(Box::new) });
        }
        Ok(match options {
            Some(o) => Expr::ImportCallWithOptions {
                specifier: Box::new(arg),
                options: Box::new(o),
            },
            None => Expr::ImportCall(Box::new(arg)),
        })
    }

    fn parse_primary(&mut self, cover: Cv) -> R<Expr> {
        let start = self.tok.start;
        match self.tok.kind {
            Tk::Num => {
                if self.tok.octal && self.f.strict {
                    return self.err(start, "strict mode does not permit a legacy octal number");
                }
                let t = self.take()?;
                match t.val {
                    Val::Num(v) => Ok(Expr::Num(v)),
                    _ => Ok(Expr::Num(f64::NAN)),
                }
            }
            Tk::BigInt => {
                let t = self.take()?;
                match t.val {
                    Val::Big(d) => Ok(Expr::BigInt(d)),
                    _ => Ok(Expr::BigInt(Rc::from("0"))),
                }
            }
            Tk::Str => {
                if self.tok.octal {
                    if self.f.strict {
                        return self
                            .err(start, "strict mode does not permit a legacy octal escape");
                    }
                    self.octal_pos.get_or_insert(start);
                }
                let t = self.take()?;
                match t.val {
                    Val::Str(s) => Ok(Expr::Str(s)),
                    _ => Ok(Expr::Str(utf16(""))),
                }
            }
            Tk::Template => self.parse_template(None),
            Tk::Slash | Tk::SlashEq => {
                self.tok = self.lx.rescan_regex(start, self.tok.nl_before)?;
                let t = self.take()?;
                match t.val {
                    Val::Regex { pattern, flags } => {
                        use crate::regexp::{Flags, Regex, RegexError};
                        let f = match Flags::parse(&flags) {
                            Ok(f) => f,
                            Err(m) => return self.err(start, &m),
                        };
                        match Regex::new(&pattern, f) {
                            Ok(r) => Ok(Expr::Regex { pattern, flags, compiled: Rc::new(r) }),
                            Err(RegexError::Syntax(m)) => self.err(start, &format!("invalid regular expression: {m}")),
                            Err(RegexError::Unsupported(m)) => self.unsupported(&format!("regular expression: {m}")),
                        }
                    }
                    _ => self.unexpected(),
                }
            }
            Tk::LParen => self.parse_paren(cover),
            Tk::LBracket => self.parse_array(cover),
            Tk::LBrace => self.parse_object(cover),
            Tk::At => {
                self.parse_class_decorators()?;
                Ok(Expr::Class(self.parse_class(false)?))
            }
            Tk::Ident => {
                if !self.tok.escaped {
                    match self.tok.kw {
                        Kw::This => {
                            self.f.uses_this = true;
                            self.next()?;
                            return Ok(Expr::This);
                        }
                        Kw::Null => {
                            self.next()?;
                            return Ok(Expr::Null);
                        }
                        Kw::True => {
                            self.next()?;
                            return Ok(Expr::Bool(true));
                        }
                        Kw::False => {
                            self.next()?;
                            return Ok(Expr::Bool(false));
                        }
                        Kw::Function => {
                            return Ok(Expr::Function(self.parse_function(start, false, false)?));
                        }
                        Kw::Class => return Ok(Expr::Class(self.parse_class(false)?)),
                        Kw::Async => {
                            if let Some(e) = self.parse_async_primary()? {
                                return Ok(e);
                            }
                        }
                        _ => {}
                    }
                }
                let t = self.take()?;
                let name = t.name();
                if self.is(Tk::Arrow) && self.potential_arrow_at == start {
                    if self.tok.nl_before {
                        return self
                            .err(self.tok.start, "a line break is not permitted before `=>`");
                    }
                    // Check the parameter name with the outer rules first. After the body, check it with the inner rules.
                    self.check_ident(&name, start, true)?;
                    if &*name == "await" {
                        self.track.await_ident.get_or_insert(start);
                    }
                    let param = Param {
                        target: Pattern::Ident(name),
                        default: None,
                    };
                    return self.parse_arrow(
                        vec![param],
                        None,
                        false,
                        start,
                        (false, false, false),
                    );
                }
                self.check_ident(&name, start, false)?;
                self.note_ident_ref(&name, start)?;
                Ok(Expr::Ident(name))
            }
            _ => self.unexpected(),
        }
    }

    /// The current token is `async`. If it starts an async function or an async arrow function, parse it.
    /// If not, return `None`: `async` is a usual identifier.
    fn parse_async_primary(&mut self) -> R<Option<Expr>> {
        let start = self.tok.start;
        let pk = self.peek();
        if pk.is_kw(Kw::Function) && !pk.nl_before {
            self.next()?;
            return Ok(Some(Expr::Function(
                self.parse_function(start, true, false)?,
            )));
        }
        if self.potential_arrow_at != start {
            return Ok(None);
        }
        if pk.kind == Tk::Ident
            && !pk.nl_before
            && !pk.kw.is_reserved()
            && self.peek2().kind == Tk::Arrow
        {
            // `async x => ...`
            self.next()?;
            let t = self.take()?;
            if self.tok.nl_before {
                return self.err(self.tok.start, "a line break is not permitted before `=>`");
            }
            let param = Param {
                target: Pattern::Ident(t.name()),
                default: None,
            };
            return Ok(Some(self.parse_arrow(
                vec![param],
                None,
                true,
                start,
                (false, false, false),
            )?));
        }
        self.async_at = start;
        Ok(None)
    }

    /// `(`: a parenthesized expression, or arrow parameters.
    fn parse_paren(&mut self, cover: Cv) -> R<Expr> {
        let start = self.tok.start;
        let can_arrow = self.potential_arrow_at == start;
        self.next()?;
        let saved_track = std::mem::take(&mut self.track);
        let saved_flags = self.take_flags();
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let mut c = Cover::default();
        let mut items = Vec::new();
        let mut rest = None;
        let mut trailing = None;
        while !self.is(Tk::RParen) {
            if self.is(Tk::Ellipsis) {
                if !can_arrow {
                    return self.unexpected();
                }
                self.next()?;
                rest = Some(self.parse_binding_target()?);
                if !self.is(Tk::RParen) {
                    return self.err(self.tok.start, "a rest parameter must be last");
                }
                break;
            }
            items.push(self.parse_assign(Some(&mut c))?);
            if self.is(Tk::Comma) {
                let p = self.tok.start;
                self.next()?;
                if self.is(Tk::RParen) {
                    trailing = Some(p);
                }
            } else {
                break;
            }
        }
        self.expect(Tk::RParen)?;
        self.allow_in = old_in;
        if can_arrow && self.is(Tk::Arrow) {
            if self.tok.nl_before {
                return self.err(self.tok.start, "a line break is not permitted before `=>`");
            }
            self.check_pattern_errors(&c, true)?;
            let inner = std::mem::replace(&mut self.track, saved_track);
            // Give an `await` identifier in the parameters to the outer level: the outer level can be the parameters of an async arrow function.
            self.track.await_ident = self.track.await_ident.or(inner.await_ident);
            if let Some(p) = inner.yield_expr.or(inner.await_expr) {
                return self.err(
                    p,
                    "`yield` and `await` expressions are not permitted in arrow parameters",
                );
            }
            let mut params = Vec::with_capacity(items.len());
            for e in items {
                params.push(self.param_from(e, start)?);
            }
            let flags = self.take_flags();
            self.merge_flags(saved_flags);
            return self.parse_arrow(params, rest, false, start, flags);
        }
        if items.is_empty() || rest.is_some() {
            return self.unexpected();
        }
        if let Some(p) = trailing {
            return self.err(
                p,
                "a comma is not permitted after a parenthesized expression",
            );
        }
        self.check_expr_errors(&c)?;
        self.track.merge(saved_track);
        self.merge_flags(saved_flags);
        let e = if items.len() == 1 {
            items.pop().unwrap_or(Expr::Null)
        } else {
            Expr::Seq(items)
        };
        if let Some(c) = cover {
            let simple = matches!(
                e,
                Expr::Ident(_) | Expr::Member { .. } | Expr::SuperMember(_)
            );
            if !simple && c.paren_assign.is_none() {
                c.paren_assign = Some(start);
            }
            if c.paren_bind.is_none() {
                c.paren_bind = Some(start);
            }
        }
        Ok(e)
    }

    /// An arrow function. The current token is `=>`. `flags` tells if the parameters use `this`, `arguments` or direct `eval`.
    fn parse_arrow(
        &mut self,
        params: Vec<Param>,
        rest: Option<Pattern>,
        is_async: bool,
        start: u32,
        flags: (bool, bool, bool),
    ) -> R<Expr> {
        self.next()?;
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
        let state = FnState {
            strict: self.f.strict,
            yield_kw: false,
            await_kw: is_async,
            in_function: true,
            super_prop: self.f.super_prop,
            super_call: self.f.super_call,
            new_target: self.f.new_target,
            no_arguments: self.f.no_arguments,
            uses_this: flags.0,
            uses_arguments: flags.1,
            has_direct_eval: flags.2,
            ..FnState::default()
        };
        let outer = std::mem::replace(&mut self.f, state);
        let saved_track = std::mem::take(&mut self.track);
        self.push_scope(true);
        for n in &names {
            self.declare_param(n);
        }
        let body = if self.is(Tk::LBrace) {
            self.parse_function_body(simple)?
        } else {
            let e = self.parse_assign(None)?;
            vec![Stmt::Return(Some(e))]
        };
        // The body can make the function strict. Thus the parameter names are checked here.
        let mut seen = HashSet::new();
        for n in &names {
            self.check_ident(n, start, true)?;
            if !seen.insert(n.clone()) {
                return self.err(start, &format!("duplicate parameter `{n}`"));
            }
        }
        self.pop_scope();
        self.track = saved_track;
        let inner = std::mem::replace(&mut self.f, outer);
        // An arrow function has no `this` and no `arguments` of its own: their use counts for the outer function.
        self.f.uses_this |= inner.uses_this;
        self.f.uses_arguments |= inner.uses_arguments;
        self.f.has_direct_eval |= inner.has_direct_eval;
        self.arrow_end = self.prev_end;
        Ok(Expr::Function(Rc::new(Function {
            name: None,
            kind: FunctionKind::Arrow,
            is_async,
            is_generator: false,
            params,
            rest,
            body,
            strict: inner.strict,
            simple_params: simple,
            has_direct_eval: inner.has_direct_eval,
            uses_arguments: inner.uses_arguments,
            uses_this: inner.uses_this,
            span: (start, self.prev_end),
        })))
    }

    /// A template. If `tag` has a value, this is a tagged template.
    fn parse_template(&mut self, tag: Option<Expr>) -> R<Expr> {
        let mut cooked = Vec::new();
        let mut raw = Vec::new();
        let mut exprs = Vec::new();
        loop {
            let pos = self.tok.start;
            let Val::Tpl {
                cooked: c,
                raw: r,
                tail,
            } = std::mem::replace(&mut self.tok.val, Val::None)
            else {
                return self.unexpected();
            };
            if c.is_none() && tag.is_none() {
                return self.err(pos, "invalid escape in a template");
            }
            cooked.push(c);
            raw.push(r);
            self.next()?;
            if tail {
                break;
            }
            exprs.push(self.with_in(|p| p.parse_expression(None))?);
            if !self.is(Tk::RBrace) {
                return self.unexpected();
            }
            self.tok = self
                .lx
                .rescan_template(self.tok.start, self.tok.nl_before)?;
        }
        Ok(match tag {
            Some(tag) => Expr::TaggedTemplate {
                tag: Box::new(tag),
                cooked,
                raw,
                exprs,
            },
            None => Expr::Template {
                quasis: cooked.into_iter().flatten().collect(),
                exprs,
            },
        })
    }

    fn parse_array(&mut self, mut cover: Cv) -> R<Expr> {
        self.next()?;
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let mut elems = Vec::new();
        while !self.is(Tk::RBracket) {
            if self.eat(Tk::Comma)? {
                elems.push(ArrayElem::Hole);
                continue;
            }
            if self.eat(Tk::Ellipsis)? {
                elems.push(ArrayElem::Spread(self.parse_assign(cover.as_deref_mut())?));
                if self.is(Tk::Comma) {
                    if let Some(c) = cover.as_deref_mut() {
                        c.trailing_comma.get_or_insert(self.tok.start);
                    }
                }
            } else {
                elems.push(ArrayElem::Expr(self.parse_assign(cover.as_deref_mut())?));
            }
            if !self.is(Tk::RBracket) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        self.allow_in = old_in;
        Ok(Expr::Array(elems))
    }

    fn parse_object(&mut self, mut cover: Cv) -> R<Expr> {
        self.next()?;
        let old_in = std::mem::replace(&mut self.allow_in, true);
        let mut props = Vec::new();
        let mut has_proto = false;
        while !self.is(Tk::RBrace) {
            if self.eat(Tk::Ellipsis)? {
                props.push(Prop::Spread(self.parse_assign(cover.as_deref_mut())?));
                if self.is(Tk::Comma) {
                    if let Some(c) = cover.as_deref_mut() {
                        c.trailing_comma.get_or_insert(self.tok.start);
                    }
                }
            } else {
                props.push(self.parse_property(cover.as_deref_mut(), &mut has_proto)?);
            }
            if !self.is(Tk::RBrace) {
                self.expect(Tk::Comma)?;
            }
        }
        self.next()?;
        self.allow_in = old_in;
        Ok(Expr::Object(props))
    }

    fn parse_property(&mut self, mut cover: Cv, has_proto: &mut bool) -> R<Prop> {
        let start = self.tok.start;
        let mut is_async = false;
        let mut is_gen = false;
        // `Some(true)` is a getter. `Some(false)` is a setter.
        let mut accessor = None;
        if self.is_kw(Kw::Async) {
            let pk = self.peek();
            if !pk.nl_before && (prop_key_start(&pk, false) || pk.kind == Tk::Star) {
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
            && prop_key_start(&self.peek(), false)
        {
            accessor = Some(self.is_kw(Kw::Get));
            self.next()?;
        }
        let key_pos = self.tok.start;
        let id = if self.tok.kind == Tk::Ident {
            Some(self.tok.name())
        } else {
            None
        };
        let key = self.parse_prop_name(false)?;
        if let Some(get) = accessor {
            if !self.is(Tk::LParen) {
                return self.unexpected();
            }
            let kind = if get {
                FunctionKind::Getter
            } else {
                FunctionKind::Setter
            };
            let func = self.parse_function_rest(None, kind, false, false, start)?;
            return Ok(if get {
                Prop::Getter { key, func }
            } else {
                Prop::Setter { key, func }
            });
        }
        if self.is(Tk::LParen) {
            let func =
                self.parse_function_rest(None, FunctionKind::Method, is_async, is_gen, start)?;
            return Ok(Prop::Method { key, func });
        }
        if is_async || is_gen {
            return self.unexpected();
        }
        if self.eat(Tk::Colon)? {
            let value = self.parse_assign(cover.as_deref_mut())?;
            let is_proto = matches!(&key, PropName::Str(s) if str_eq(s, "__proto__"));
            if is_proto {
                if *has_proto {
                    match cover {
                        Some(c) => {
                            c.double_proto.get_or_insert(key_pos);
                        }
                        None => {
                            return self.err(key_pos, "duplicate `__proto__` in an object literal")
                        }
                    }
                }
                *has_proto = true;
            }
            return Ok(Prop::Init {
                key,
                value,
                is_proto,
            });
        }
        // Shorthand: `{a}`, or `{a = 1}` in a pattern.
        let Some(name) = id else {
            return self.unexpected();
        };
        self.check_ident(&name, key_pos, false)?;
        self.note_ident_ref(&name, key_pos)?;
        let value = if self.is(Tk::Assign) {
            let Some(c) = cover else {
                return self.err(
                    key_pos,
                    "a shorthand property in an object literal must not have an initializer",
                );
            };
            self.check_ident(&name, key_pos, true)?;
            c.shorthand.get_or_insert(key_pos);
            self.next()?;
            let default = self.parse_assign(None)?;
            Expr::Assign {
                op: None,
                target: Box::new(Pattern::Ident(name)),
                value: Box::new(default),
            }
        } else {
            Expr::Ident(name)
        };
        Ok(Prop::Init {
            key,
            value,
            is_proto: false,
        })
    }

    /// A property name. If `class` is true, a private name is permitted.
    pub(super) fn parse_prop_name(&mut self, class: bool) -> R<PropName> {
        let start = self.tok.start;
        match self.tok.kind {
            Tk::Ident => {
                let name = self.tok.name();
                self.next()?;
                Ok(PropName::Str(utf16(&name)))
            }
            Tk::Str => {
                if self.tok.octal && self.f.strict {
                    return self.err(start, "strict mode does not permit a legacy octal escape");
                }
                let t = self.take()?;
                match t.val {
                    Val::Str(s) => Ok(PropName::Str(s)),
                    _ => self.unexpected(),
                }
            }
            Tk::Num => {
                if self.tok.octal && self.f.strict {
                    return self.err(start, "strict mode does not permit a legacy octal number");
                }
                let t = self.take()?;
                match t.val {
                    Val::Num(v) => Ok(PropName::Num(v)),
                    _ => self.unexpected(),
                }
            }
            Tk::BigInt => {
                let t = self.take()?;
                match t.val {
                    Val::Big(d) => Ok(PropName::Str(utf16(&d))),
                    _ => self.unexpected(),
                }
            }
            Tk::LBracket => {
                self.next()?;
                let e = self.with_in(|p| p.parse_assign(None))?;
                self.expect(Tk::RBracket)?;
                Ok(PropName::Computed(Box::new(e)))
            }
            Tk::Private if class => {
                let name = self.tok.name();
                self.next()?;
                Ok(PropName::Private(name))
            }
            _ => self.unexpected(),
        }
    }
}
