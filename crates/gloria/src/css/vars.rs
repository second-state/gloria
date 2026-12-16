//! The text of a value with references: `var()` and `env()` (CSS Custom Properties 1).
//!
//! A sheet parses each such text one time into a flat list of operations. The substitution runs the list, so its time
//! is the number of operations plus the bytes of its result, and no text nests on the stack. The limits for input that is
//! not trusted are in docs/browser-design.md, section 5, "The limits of `var()`".

use crate::layout::meter;
use cssparser::{ParseError, Parser, ParserInput, Token};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// The custom properties of a style: the names with `--`, and the texts of the computed values.
pub type CustomMap = HashMap<Rc<str>, Rc<str>>;

/// The largest number of bytes of the value of a custom property, and of a value after the substitution. Chrome has the
/// same number.
pub const MAX_VALUE_BYTES: usize = 2 << 20;

/// One operation of a substitution.
#[derive(Clone, Debug)]
enum Op {
    /// Adds the bytes between two places of the text.
    Text(u32, u32),
    /// Adds the value of a custom property and goes to the operation with the index. Without a value the next operation
    /// runs: the fallback.
    Var(Rc<str>, u32),
    /// Adds `0px`: an environment variable of the edges of the screen or of the on-screen keyboard.
    Zero,
    /// The reference has no value and no fallback.
    Missing,
}

/// True for an environment variable that is zero: the viewport is a rectangle without a cut, and the host makes the
/// viewport smaller for its on-screen keyboard. The names are the names of Chrome, in lower case.
fn is_zero_env(name: &str) -> bool {
    let side = |s: &str| matches!(s, "top" | "right" | "bottom" | "left");
    name.strip_prefix("safe-area-inset-").or_else(|| name.strip_prefix("safe-area-max-inset-")).is_some_and(side)
        || name.strip_prefix("keyboard-inset-").is_some_and(|s| side(s) || matches!(s, "width" | "height"))
}

/// The text of a value, and the references in it.
#[derive(Clone, Debug)]
pub struct VarText {
    text: Rc<str>,
    /// Empty: the text has no reference.
    ops: Rc<[Op]>,
    /// The kinds of units in the text (`registered::unit_kinds`), when the cascade asked for them.
    pub(super) units: Cell<Option<u8>>,
}

impl PartialEq for VarText {
    fn eq(&self, other: &VarText) -> bool {
        self.text == other.text
    }
}

impl std::ops::Deref for VarText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl VarText {
    /// `None`: a reference in the text is not valid, or the text is too long.
    pub fn new(text: &str) -> Option<VarText> {
        if text.len() > MAX_VALUE_BYTES {
            return None;
        }
        // Most custom properties have no function. A name can have an escape (`\76 ar(--a)`).
        let mut ops = Vec::new();
        if text.contains('(') {
            let mut input = ParserInput::new(text);
            let mut from = 0;
            scan(&mut Parser::new(&mut input), text, &mut ops, &mut from).ok()?;
            if !ops.is_empty() {
                push_text(&mut ops, from, text.len());
            }
        }
        Some(VarText { text: text.into(), ops: ops.into(), units: Cell::new(None) })
    }

    pub(super) fn shared(&self) -> Option<Rc<str>> {
        Some(self.text.clone())
    }

    pub fn has_references(&self) -> bool {
        !self.ops.is_empty()
    }

    /// The names of the custom properties in the text, also in the fallbacks.
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.ops.iter().filter_map(|op| if let Op::Var(name, _) = op { Some(&**name) } else { None })
    }
}

fn push_text(ops: &mut Vec<Op>, from: usize, to: usize) {
    if from < to {
        ops.push(Op::Text(from as u32, to as u32));
    }
}

type Parsed = Result<(), ParseError<'static, ()>>;

/// The error of a reference that is not valid.
fn invalid(input: &Parser) -> ParseError<'static, ()> {
    ParseError { kind: cssparser::ParseErrorKind::Custom(()), location: input.current_source_location() }
}

/// Puts the operations of the tokens up to the end of the input into `ops`. `from` is the place of the first byte that no
/// operation has.
fn scan(input: &mut Parser, text: &str, ops: &mut Vec<Op>, from: &mut usize) -> Parsed {
    if crate::guard::stack_low() {
        return Err(invalid(input));
    }
    loop {
        let start = input.position().byte_index();
        let Ok(token) = input.next_including_whitespace_and_comments().cloned() else { return Ok(()) };
        // The errors of `parse_nested_block` need the lifetime of the input, so the result of a block is a value here.
        let mut ok = true;
        match &token {
            Token::Function(name) if name.eq_ignore_ascii_case("var") || name.eq_ignore_ascii_case("env") => {
                push_text(ops, *from, start);
                let custom = name.eq_ignore_ascii_case("var");
                let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                    ok = reference(i, text, ops, custom).is_ok();
                    while i.next().is_ok() {}
                    Ok(())
                });
                *from = input.position().byte_index();
            }
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                    ok = scan(i, text, ops, from).is_ok();
                    while i.next().is_ok() {}
                    Ok(())
                });
            }
            _ => {}
        }
        if !ok {
            return Err(invalid(input));
        }
    }
}

/// The content of one `var()` (`custom`) or `env()`.
fn reference(input: &mut Parser, text: &str, ops: &mut Vec<Op>, custom: bool) -> Parsed {
    let name = match input.expect_ident() {
        Ok(name) if !custom || (name.starts_with("--") && name.len() > 2) => Rc::<str>::from(&**name),
        _ => return Err(invalid(input)),
    };
    let at = ops.len();
    let mut zero = !custom && is_zero_env(&name);
    if custom {
        ops.push(Op::Var(name, 0));
    } else {
        // `env(name 0 1)`: the engine knows no environment variable with an index.
        while input.try_parse(|i| i.expect_integer()).is_ok() {
            zero = false;
        }
    }
    if input.is_exhausted() {
        ops.push(Op::Missing);
    } else {
        if input.expect_comma().is_err() {
            return Err(invalid(input));
        }
        input.skip_whitespace();
        let mut from = input.position().byte_index();
        scan(input, text, ops, &mut from)?;
        let end = input.position().byte_index();
        let end = from + text[from..end].trim_ascii_end().len();
        push_text(ops, from, end);
    }
    if zero {
        ops.truncate(at);
        ops.push(Op::Zero);
    }
    // An empty fallback of `env()` must leave an operation: a text without operations has no reference.
    if !custom && ops.len() == at {
        ops.push(Op::Text(0, 0));
    }
    let end = ops.len() as u32;
    if let Some(Op::Var(_, to)) = ops.get_mut(at).filter(|_| custom) {
        *to = end;
    }
    Ok(())
}

/// What a custom property gives to a `var()`.
pub(super) enum Found {
    /// `None`: the property has no value, and the fallback runs.
    Value(Option<Rc<str>>),
    /// The reference is in a cycle: the text has no value, and the fallback does not run.
    Cycle,
    /// The caller must find the value first, and then run the substitution again.
    Later,
}

/// A substitution that can wait for a value.
#[derive(Default)]
pub(super) struct Substitution {
    out: String,
    /// The full text is one reference to this value.
    whole: Option<Rc<str>>,
    at: usize,
    /// The last byte of `out` and the next byte come from two texts.
    seam: bool,
    /// The text has no value. The substitution goes on, because it must find each cycle.
    failed: bool,
}

impl Substitution {
    /// Runs up to the end or up to a reference that has no value yet. Returns false for the second.
    pub(super) fn run(&mut self, text: &VarText, find: &mut dyn FnMut(&str) -> Found) -> bool {
        while let Some(op) = text.ops.get(self.at) {
            match op {
                Op::Text(from, to) => self.push(&text.text[*from as usize..*to as usize]),
                Op::Zero => {
                    self.seam = true;
                    self.push("0px");
                    self.seam = true;
                }
                Op::Missing => self.failed = true,
                Op::Var(name, end) => match find(name) {
                    Found::Later => return false,
                    Found::Cycle => {
                        self.failed = true;
                        self.at = *end as usize;
                        continue;
                    }
                    Found::Value(Some(value)) => {
                        self.at = *end as usize;
                        if self.at == text.ops.len() && self.out.is_empty() && !self.failed {
                            self.whole = Some(value);
                        } else {
                            self.seam = true;
                            self.push(&value);
                            self.seam = true;
                        }
                        continue;
                    }
                    Found::Value(None) => self.seam = true,
                },
            }
            self.at += 1;
        }
        true
    }

    fn push(&mut self, text: &str) {
        let Some(first) = text.bytes().next().filter(|_| !self.failed) else { return };
        // Two tokens of two texts do not become one token (CSS Syntax 3, section 9).
        let joins = self.seam && self.out.bytes().next_back().is_some_and(|last| makes_one_token(last, first));
        if self.out.len() + text.len() + 4 * usize::from(joins) > meter::text_room().min(MAX_VALUE_BYTES) {
            self.failed = true;
            self.out = String::new();
            return;
        }
        if joins {
            self.out.push_str("/**/");
        }
        self.out.push_str(text);
        self.seam = false;
    }

    /// The result at the end, and the bytes of the new text. `None`: the text has no value.
    pub(super) fn end(self, text: &VarText) -> (Option<Rc<str>>, usize) {
        meter::text(text.ops.len() + self.out.len());
        match self.whole {
            _ if self.failed => (None, 0),
            Some(value) => (Some(value), 0),
            None => {
                let new = self.out.len();
                (Some(self.out.into()), new)
            }
        }
    }
}

/// True if the bytes at the end of a token and at the start of the next token can be in one token.
fn makes_one_token(last: u8, first: u8) -> bool {
    let name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') || !b.is_ascii();
    match last {
        b'#' | b'@' => name(first) || first == b'\\',
        b'.' | b'+' => first.is_ascii_digit() || first == b'.',
        b'/' => first == b'*',
        last if name(last) => name(first) || matches!(first, b'\\' | b'(' | b'%' | b'.' | b'+'),
        _ => false,
    }
}

/// The text with a value for each reference. `None`: a name has no value and no fallback, or the result is above a limit.
pub(super) fn substitute(text: &VarText, values: &CustomMap) -> Option<Rc<str>> {
    if !text.has_references() {
        return Some(text.text.clone());
    }
    let mut work = Substitution::default();
    work.run(text, &mut |name| Found::Value(values.get(name).cloned()));
    work.end(text).0
}

/// The value of a property after the substitution, for a parser. The parser reads each byte of it.
pub(super) fn substitute_for_parser(text: &VarText, values: &CustomMap) -> Option<Rc<str>> {
    substitute(text, values).filter(|t| {
        let room = t.len() <= meter::text_room();
        if room {
            meter::text(t.len());
        }
        room
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, values: &[(&str, &str)]) -> Option<String> {
        let values = values.iter().map(|(n, v)| (Rc::from(*n), Rc::from(*v))).collect();
        substitute(&VarText::new(text)?, &values).map(|t| t.to_string())
    }

    /// The results are from Chrome 159.
    #[test]
    fn a_reference_becomes_the_value_or_the_fallback() {
        for (text, b, wanted) in [
            ("[var(--c, 3)]", "", Some("[3]")),
            ("[var(--c, 3 )]", "", Some("[3]")),
            ("[var(--c , )]", "", Some("[]")),
            ("[var(--c,/**/ 3)]", "", Some("[3]")),
            ("[ var(--c,var(--d, 4)) ]", "", Some("[ 4 ]")),
            ("(var(--b)) {var(--b)} f(var(--b))", "1", Some("(1) {1} f(1)")),
            ("VAR( /**/ --b /**/ )", "1", Some("1")),
            ("\\76 ar(--b)", "1", Some("1")),
            ("xvar(--b)", "1", Some("xvar(--b)")),
            ("\"var(--b)\" '(' var(--b)", "1", Some("\"var(--b)\" '(' 1")),
            ("var(--c)", "", None),
            ("var(--c, var(--d))", "", None),
            ("env(nope, 4)", "", Some("4")),
            ("env(nope,)", "", Some("")),
            ("env(x 0 1, 2)", "", Some("2")),
            ("env(nope)", "", None),
            ("env(safe-area-inset-top)", "", Some("0px")),
            ("calc(1px + env(safe-area-max-inset-left, 5px))", "", Some("calc(1px + 0px)")),
            ("env(keyboard-inset-height, var(--c))", "", Some("0px")),
            ("a env(safe-area-inset-top)a", "", Some("a 0px/**/a")),
            ("env(safe-area-inset-top 0, 5px)", "", Some("5px")),
            ("env(SAFE-AREA-INSET-TOP, 5px)", "", Some("5px")),
            // Two tokens stay two tokens.
            ("var(--b)px", "x", Some("x/**/px")),
            ("var(--b)(1)", "x", Some("x/**/(1)")),
            ("var(--b)%", "1", Some("1/**/%")),
            ("var(--b).5", "1", Some("1/**/.5")),
            ("var(--b)+5", "1", Some("1/**/+5")),
            ("var(--b)5", "#", Some("#/**/5")),
            ("var(--b)5", "-", Some("-/**/5")),
            ("var(--b)y", "\"x\"", Some("\"x\"y")),
            ("var(--b)var(--b)", "a", Some("a/**/a")),
            ("a/**/var(--b)b", "", Some("a/**/b")),
            (",var(--b),", "a", Some(",a,")),
        ] {
            assert_eq!(run(text, &[("--b", b)]).as_deref(), wanted, "{text}");
        }
    }

    #[test]
    fn a_reference_with_bad_syntax_makes_the_declaration_invalid() {
        for text in ["var()", "var(b)", "var(--b c)", "var(--)", "env()", "env(x y)", "env(safe-area-inset-top, var())", "f(var())", "var(--a, var())"] {
            assert!(VarText::new(text).is_none(), "{text}");
        }
    }
}
