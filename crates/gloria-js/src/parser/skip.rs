//! The bodies of inner functions in a trusted text of the host (`EvalOuter::skip_bodies`).
//!
//! The parser reads only the tokens of such a body: it finds the `}` at its end, and it collects the names that the
//! body can mention. The compiler needs only these names before the first call of the function: they tell which
//! variables of the outer functions go into boxes, and which variables the function gets
//! (docs/js-engine-design.md, section 2c, "The bodies of inner functions"). The first call parses the function
//! again, with all checks (`parse_function_at`).
//!
//! The set of names can have more names than the body mentions (a property key, a label, a name that the body
//! declares again). More names give more boxes, never a wrong result. A name that the set does not have and that
//! the body mentions gives a wrong variable. Thus each identifier token that is not after `.` or `?.` goes into the
//! set. The rule that decides if `/` starts a regular expression looks only at the token before it. The text of the
//! host is fixed: `check_skipped_bodies` compares the result with a full parse for each file, and a test of the host
//! calls it.

use super::*;
use crate::lexer::Val;
use crate::scope::{private_var, ACTIVE_FN, EVAL_ANY, NEW_TARGET, THIS};

/// The kinds of the open brackets of a body.
const BRACE: u8 = 0;
const PAREN: u8 = 1;
const BRACKET: u8 = 2;
/// `${` of a template: the `}` that closes it continues the template.
const SUBST: u8 = 3;

impl<'a> Parser<'a> {
    /// Skip the body of a function, if the rules permit it. The current token is the `{` of the body, and the state of
    /// the function is the current state. Return the names of the body, or `None` if the body must be parsed:
    /// then the parser is at the `{` again. `start` is the start of the text of the function.
    #[inline(never)]
    pub(super) fn skip_body(&mut self, start: u32) -> R<Option<HashSet<Name>>> {
        // A function directly in the program compiles at once (`Compiler::function_later`).
        if !self.skip_bodies || self.fn_depth < 2 || !self.f.strict || !self.is(Tk::LBrace) {
            return Ok(None);
        }
        let lexer = self.lx.clone();
        let brace = self.tok.clone();
        let prev_end = self.prev_end;
        let names = self.scan_body()?;
        // A short function compiles with the code around it: the compiler needs its body.
        if self.prev_end - start < crate::compiler::LATER_TEXT {
            self.lx = lexer;
            self.tok = brace;
            self.prev_end = prev_end;
            return Ok(None);
        }
        Ok(Some(names))
    }

    /// Read the tokens of a body to its `}`, and move past it. The current token is the `{`.
    fn scan_body(&mut self) -> R<HashSet<Name>> {
        // The names are text of the source while the scan runs: a name that the body mentions ten times costs one
        // allocation. The text is trusted, so the hash function does not need to resist attacks.
        let mut names: FastSet<&'a str> = FastSet::default();
        // The names that the lexer gave as a value: a name with an escape or with a character that is not ASCII.
        let mut escaped: Vec<Name> = Vec::new();
        let mut open: Vec<u8> = Vec::new();
        // The kind of the token before the current one, the keywords of the two tokens before it (`Kw::None` for a
        // property name), and if the token before ends an expression.
        let (mut prev, mut prev_kw, mut prev2_kw, mut ends) = (Tk::LBrace, Kw::None, Kw::None, false);
        self.lx.bare = true;
        self.next()?;
        loop {
            if self.is(Tk::RBrace) && open.last() == Some(&SUBST) {
                open.pop();
                self.tok = self.lx.rescan_template(self.tok.start, self.tok.nl_before)?;
            } else if matches!(self.tok.kind, Tk::Slash | Tk::SlashEq) && !ends {
                self.tok = self.lx.rescan_regex(self.tok.start, self.tok.nl_before)?;
            }
            let after_dot = matches!(prev, Tk::Dot | Tk::QDot);
            let kw = if self.tok.escaped { Kw::None } else { self.tok.kw };
            ends = match self.tok.kind {
                Tk::Eof => {
                    self.lx.bare = false;
                    return self.unexpected();
                }
                Tk::LBrace => {
                    open.push(BRACE);
                    false
                }
                Tk::LParen => {
                    // `eval(` is a direct eval: the code can use each name.
                    if prev_kw == Kw::Eval {
                        names.extend([EVAL_ANY, THIS, NEW_TARGET, ACTIVE_FN, "arguments"]);
                        self.f.has_direct_eval = true;
                    }
                    open.push(PAREN);
                    false
                }
                Tk::LBracket => {
                    open.push(BRACKET);
                    false
                }
                Tk::RBrace => {
                    if open.pop().is_none() {
                        break;
                    }
                    true
                }
                Tk::RParen | Tk::RBracket => {
                    open.pop();
                    true
                }
                Tk::Template => {
                    let tail = matches!(self.tok.val, Val::Tpl { tail: true, .. });
                    if !tail {
                        open.push(SUBST);
                    }
                    tail
                }
                Tk::Private => {
                    // `#x` is a hidden variable of the class scope. Its name is the text of the token.
                    match &self.tok.val {
                        Val::Name(n) => escaped.push(private_var(n)),
                        _ => _ = names.insert(&self.src[self.tok.start as usize..self.tok.end as usize]),
                    }
                    true
                }
                Tk::Ident if after_dot => {
                    if kw == Kw::Target && prev2_kw == Kw::New {
                        names.insert(NEW_TARGET);
                        self.f.uses_this = true;
                    }
                    true
                }
                Tk::Ident => match kw {
                    Kw::This => {
                        names.insert(THIS);
                        self.f.uses_this = true;
                        true
                    }
                    Kw::Super => {
                        names.extend([THIS, NEW_TARGET, ACTIVE_FN]);
                        self.f.uses_this = true;
                        true
                    }
                    Kw::Null | Kw::True | Kw::False => true,
                    k if k.is_reserved() => false,
                    _ => {
                        if kw == Kw::Arguments {
                            self.f.uses_arguments = true;
                        }
                        match &self.tok.val {
                            Val::Name(n) => escaped.push(n.clone()),
                            _ => _ = names.insert(&self.src[self.tok.start as usize..self.tok.end as usize]),
                        }
                        true
                    }
                },
                Tk::Num | Tk::BigInt | Tk::Str | Tk::Regex | Tk::PlusPlus | Tk::MinusMinus => true,
                _ => false,
            };
            // A property name is not a keyword: `a.eval(` is not a direct eval.
            prev2_kw = prev_kw;
            prev_kw = if self.tok.kind == Tk::Ident && !after_dot { kw } else { Kw::None };
            prev = self.tok.kind;
            self.next()?;
        }
        self.lx.bare = false;
        self.next()?;
        let mut set: HashSet<Name> = names.into_iter().map(Rc::from).collect();
        set.extend(escaped);
        Ok(set)
    }
}

/// A hash set with the fast hash function of the engine.
type FastSet<T> = HashSet<T, std::hash::BuildHasherDefault<crate::heap::FastHasher>>;

/// Compare the parse of a trusted text with `skip_bodies` with a full parse of the text. A host calls it in a test
/// for each of its texts. The full parse finds each syntax error. Then, for each function of the parse with
/// `skip_bodies`: a function of the full parse has the same text and kind. For each body that the parser skipped:
/// the set of names has each name that the full body mentions, and the function uses `this`, `arguments`, and a
/// direct `eval` if the full function does. Each other function of the full parse is in a skipped body. Return the
/// number of skipped bodies.
pub fn check_skipped_bodies(source: &str) -> Result<usize, String> {
    let full = parse_eval(source, &EvalOuter::default()).map_err(|e| format!("{e:?}"))?;
    let skipped = parse_eval(source, &EvalOuter { skip_bodies: true, ..EvalOuter::default() }).map_err(|e| format!("{e:?}"))?;
    let (mut a, mut b) = (Functions(Vec::new()), Functions(Vec::new()));
    crate::scope::walk_stmts(&mut a, &full.body);
    crate::scope::walk_stmts(&mut b, &skipped.body);
    let full: HashMap<u32, Rc<Function>> = a.0.into_iter().map(|f| (f.span.0, f)).collect();
    let mut bodies = Vec::new();
    for g in &b.0 {
        let Some(f) = full.get(&g.span.0) else { return Err(format!("no function at {} in the full parse", g.span.0)) };
        if f.span != g.span || f.params_at != g.params_at || f.kind != g.kind {
            return Err(format!("the function at {} has the text {:?} in the full parse and {:?} after a skip", g.span.0, f.span, g.span));
        }
        if !g.body_skipped {
            continue;
        }
        bodies.push(g.span);
        let names = crate::scope::all_names(g);
        if let Some(n) = crate::scope::all_names(f).iter().find(|n| !names.contains(*n)) {
            return Err(format!("the skipped body of the function at {} does not have the name `{n}`", g.span.0));
        }
        if (f.uses_this && !g.uses_this) || (f.uses_arguments && !g.uses_arguments) || (f.has_direct_eval && !g.has_direct_eval) {
            return Err(format!("the skipped body of the function at {} has other flags", g.span.0));
        }
    }
    bodies.sort_unstable();
    let parsed: HashSet<u32> = b.0.iter().map(|g| g.span.0).collect();
    for f in full.values().filter(|f| !parsed.contains(&f.span.0)) {
        // The skipped body that starts last before the function.
        let i = bodies.partition_point(|s| s.0 < f.span.0);
        if i == 0 || bodies[i - 1].1 < f.span.1 {
            return Err(format!("the function at {} is not in a skipped body", f.span.0));
        }
    }
    Ok(bodies.len())
}

/// Collect each function of a tree.
struct Functions(Vec<Rc<Function>>);

impl crate::scope::Visitor for Functions {
    fn func(&mut self, f: &Rc<Function>) {
        self.0.push(f.clone());
        crate::scope::walk_function(self, f);
    }
}
