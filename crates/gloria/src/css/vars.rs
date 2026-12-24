//! The text of a value with references: `var()` and `env()` (CSS Custom Properties 1), and the functions of
//! `super::functions`: `attr()`, `if()`, and the functions of `@function`.
//!
//! A sheet parses each such text one time into a flat list of operations. The substitution runs the list, so its time
//! is the number of operations plus the bytes of its result, and no text nests on the stack. The limits for input that is
//! not trusted are in docs/browser-design.md, section 5, "The limits of `var()`".

use super::functions::{self, AttrRef, Condition, Env, Frame};
use crate::layout::meter;
use cssparser::{ParseError, Parser, ParserInput, Token};
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// The custom properties of a style: the names with `--`, and the texts of the computed values.
///
/// The styles that inherit the properties share one map, and a map shares each text that it did not make with the map
/// or with the sheet that the text comes from.
#[derive(Debug, Default)]
pub struct CustomMap {
    values: HashMap<Rc<str>, Rc<str>>,
    /// The bytes of the texts that the cascade made for this map (`set_made`).
    made: usize,
    /// True if the children of an element with this map get another map (`set_resets`).
    resets: bool,
    /// The map that the children get, for one registry (`child`).
    child: RefCell<Option<Child>>,
}

/// The map that the children of an element get from the map of the element: the registered properties that do not
/// inherit have their initial values there (`registered::Registry::reset_own`).
#[derive(Debug)]
struct Child {
    /// The map `initial` of the registry that made the map. A map can live longer than a registry.
    registry: Weak<CustomMap>,
    /// `None`: the children get the map of the element.
    map: Option<Rc<CustomMap>>,
}

impl CustomMap {
    pub fn new() -> CustomMap {
        CustomMap::default()
    }

    /// Records the bytes of the texts of the map that no other map and no sheet has.
    pub(crate) fn set_made(&mut self, bytes: usize) {
        self.made = bytes;
    }

    /// Records if a registered property that does not inherit has another value than its initial value. The cascade
    /// calls this for each map that it makes from declarations.
    pub(crate) fn set_resets(&mut self, resets: bool) {
        self.resets = resets;
    }

    /// The bytes that the map owns, as an estimate for the layout limit: its table and the texts that it made. The
    /// function does not read the entries, because each style with the map calls it (`style::ComputedStyle::list_bytes`).
    /// The map of the children counts here from the start, because the style with this map is the only style that
    /// counts it (`gives`), and the cascade makes it after the count of that style.
    pub(crate) fn bytes(&self) -> usize {
        let table = self.values.len() * 2 * std::mem::size_of::<Rc<str>>();
        table * (1 + self.resets as usize) + self.made
    }

    /// The map that the children get, if a registry with the map `initial` made it. `Some(None)`: this map.
    pub(crate) fn child(&self, initial: &Rc<CustomMap>) -> Option<Option<Rc<CustomMap>>> {
        self.child.borrow().as_ref().filter(|c| std::ptr::eq(c.registry.as_ptr(), Rc::as_ptr(initial))).map(|c| c.map.clone())
    }

    pub(crate) fn set_child(&self, initial: &Rc<CustomMap>, map: Option<Rc<CustomMap>>) {
        *self.child.borrow_mut() = Some(Child { registry: Rc::downgrade(initial), map });
    }

    /// True if `map` is the map that the children of an element with this map get, and it is not this map.
    pub(crate) fn gives(&self, map: &Rc<CustomMap>) -> bool {
        self.child.borrow().as_ref().and_then(|c| c.map.as_ref()).is_some_and(|m| Rc::ptr_eq(m, map))
    }
}

/// A copy has the texts of the map that it is made from. That map counts them.
impl Clone for CustomMap {
    fn clone(&self) -> CustomMap {
        CustomMap { values: self.values.clone(), made: 0, resets: false, child: RefCell::default() }
    }
}

impl PartialEq for CustomMap {
    fn eq(&self, other: &CustomMap) -> bool {
        self.values == other.values && self.resets == other.resets
    }
}

impl std::ops::Deref for CustomMap {
    type Target = HashMap<Rc<str>, Rc<str>>;

    fn deref(&self) -> &Self::Target {
        &self.values
    }
}

impl std::ops::DerefMut for CustomMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // A change of a value makes the map of the children wrong.
        self.resets = false;
        *self.child.get_mut() = None;
        &mut self.values
    }
}

impl FromIterator<(Rc<str>, Rc<str>)> for CustomMap {
    fn from_iter<I: IntoIterator<Item = (Rc<str>, Rc<str>)>>(iter: I) -> CustomMap {
        CustomMap { values: iter.into_iter().collect(), ..CustomMap::default() }
    }
}

/// The largest number of bytes of the value of a custom property, and of a value after the substitution. Chrome has the
/// same number.
pub const MAX_VALUE_BYTES: usize = 2 << 20;

/// The bytes of text that one operation counts as: an operation can add no byte.
const OP_BYTES: usize = 4;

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
    /// Adds the value of an attribute and goes to the operation with the index, as `Var` does.
    Attr(Rc<AttrRef>, u32),
    /// Adds the empty string: `attr(name)` without the attribute.
    Empty,
    /// The start of an `if()`, and its end.
    Open,
    Close,
    /// The branch after this operation does not apply if the condition is false: goes to the operation with the index.
    Test(Rc<Condition>, u32),
    Goto(u32),
    /// Adds the result of a function of `@function` for the arguments.
    Call(Rc<str>, Rc<[VarText]>),
}

/// True for the name of a function that the substitution replaces.
pub(super) fn is_reference(name: &str) -> bool {
    (name.starts_with("--") && name.len() > 2) || ["var", "env", "attr", "if"].iter().any(|n| name.eq_ignore_ascii_case(n))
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
    /// A text without references.
    pub(super) fn plain(text: &str) -> Option<VarText> {
        (text.len() <= MAX_VALUE_BYTES).then(|| VarText { text: text.into(), ops: Rc::from([]), units: Cell::new(None) })
    }

    /// `None`: a reference in the text is not valid, or the text is too long.
    pub fn new(text: &str) -> Option<VarText> {
        // U+FFFF is in the marks of `functions::mark`.
        if text.len() > MAX_VALUE_BYTES || functions::is_tainted(text) {
            return None;
        }
        // Most custom properties have no function. A name can have an escape (`\76 ar(--a)`).
        let mut ops = Vec::new();
        if text.contains('(') {
            let mut input = ParserInput::new(text);
            let mut from = 0;
            scan(&mut Parser::new(&mut input), text, &mut ops, &mut from, false).ok()?;
            if !ops.is_empty() {
                push_text(&mut ops, from, text.len());
            }
        }
        if super::math::reads_element(text) || ops.iter().any(|op| matches!(op, Op::Attr(..) | Op::Call(..) | Op::Test(..))) {
            functions::note_use();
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
        let mut names = Vec::new();
        self.each_name(&mut |name| names.push(name));
        names.into_iter()
    }

    /// Gives `f` each name of `names`. The nesting of the texts has the limit of a value.
    pub(super) fn each_name<'t>(&'t self, f: &mut dyn FnMut(&'t str)) {
        for op in self.ops.iter() {
            match op {
                Op::Var(name, _) => f(name),
                Op::Call(_, args) => args.iter().for_each(|a| a.each_name(f)),
                Op::Test(condition, _) => {
                    let (mut names, mut texts) = (Vec::new(), Vec::new());
                    condition.names(&mut names);
                    condition.texts(&mut texts);
                    names.into_iter().for_each(&mut *f);
                    texts.into_iter().for_each(|t| t.each_name(f));
                }
                _ => {}
            }
        }
    }

    /// True if the text has a function whose result can depend on the font of the element, also without a unit in the text.
    pub(super) fn has_functions(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::Attr(..) | Op::Call(..) | Op::Test(..)))
    }
}

fn push_text(ops: &mut Vec<Op>, from: usize, to: usize) {
    if from < to {
        ops.push(Op::Text(from as u32, to as u32));
    }
}

type Parsed<T = ()> = Result<T, ParseError<'static, ()>>;

/// The error of a reference that is not valid.
fn invalid(input: &Parser) -> ParseError<'static, ()> {
    ParseError { kind: cssparser::ParseErrorKind::Custom(()), location: input.current_source_location() }
}

/// Puts the operations of the tokens up to the end of the input into `ops`. `from` is the place of the first byte that no
/// operation has. With `stops`, a `;` ends the text. The result is the place of the end.
fn scan(input: &mut Parser, text: &str, ops: &mut Vec<Op>, from: &mut usize, stops: bool) -> Parsed<usize> {
    if crate::guard::stack_low() {
        return Err(invalid(input));
    }
    loop {
        let start = input.position().byte_index();
        let Ok(token) = input.next_including_whitespace_and_comments().cloned() else { return Ok(start) };
        // The errors of `parse_nested_block` need the lifetime of the input, so the result of a block is a value here.
        let mut ok = true;
        match &token {
            Token::Semicolon if stops => return Ok(start),
            Token::Function(name) if is_reference(name) => {
                push_text(ops, *from, start);
                let custom = name.eq_ignore_ascii_case("var");
                let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                    ok = match &**name {
                        n if n.starts_with("--") => call(i, n, ops),
                        n if n.eq_ignore_ascii_case("attr") => attribute(i, text, ops),
                        n if n.eq_ignore_ascii_case("if") => branches(i, text, ops),
                        _ => reference(i, text, ops, custom),
                    }
                    .is_ok();
                    while i.next().is_ok() {}
                    Ok(())
                });
                *from = input.position().byte_index();
            }
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                    ok = scan(i, text, ops, from, false).is_ok();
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

/// The content of one `attr()`.
fn attribute(input: &mut Parser, text: &str, ops: &mut Vec<Op>) -> Parsed {
    let Some(attr) = AttrRef::parse(input) else { return Err(invalid(input)) };
    let at = ops.len();
    let plain = attr.is_plain();
    let attr = Rc::new(attr);
    ops.push(Op::Attr(attr.clone(), 0));
    if input.is_exhausted() {
        ops.push(if plain { Op::Empty } else { Op::Missing });
    } else {
        fallback(input, text, ops)?;
    }
    ops[at] = Op::Attr(attr, ops.len() as u32);
    Ok(())
}

/// The content of one call of a function of `@function`.
fn call(input: &mut Parser, name: &str, ops: &mut Vec<Op>) -> Parsed {
    let mut args = Vec::new();
    while !input.is_exhausted() {
        if !args.is_empty() && input.expect_comma().is_err() {
            return Err(invalid(input));
        }
        match functions::argument(input).and_then(|a| VarText::new(&a)) {
            Some(a) => args.push(a),
            None => return Err(invalid(input)),
        }
    }
    ops.push(Op::Call(name.into(), args.into()));
    Ok(())
}

/// The content of one `if()`.
fn branches(input: &mut Parser, text: &str, ops: &mut Vec<Op>) -> Parsed {
    ops.push(Op::Open);
    let mut ends = Vec::new();
    while !input.is_exhausted() {
        let mut test = None;
        if input.try_parse(|i| i.expect_ident_matching("else")).is_err() {
            let Some(condition) = Condition::parse(input) else { return Err(invalid(input)) };
            test = Some((ops.len(), Rc::new(condition)));
            ops.push(Op::Missing);
        }
        if input.expect_colon().is_err() {
            return Err(invalid(input));
        }
        input.skip_whitespace();
        let mut from = input.position().byte_index();
        let end = scan(input, text, ops, &mut from, true)?;
        push_text(ops, from, end);
        ends.push(ops.len());
        ops.push(Op::Missing);
        let next = ops.len() as u32;
        if let Some((at, condition)) = test {
            ops[at] = Op::Test(condition, next);
        }
    }
    if ends.is_empty() {
        return Err(invalid(input));
    }
    // No branch applies.
    ops.push(Op::Missing);
    let close = ops.len() as u32;
    for at in ends {
        ops[at] = Op::Goto(close);
    }
    ops.push(Op::Close);
    Ok(())
}

/// The fallback of a reference, with the comma before it.
fn fallback(input: &mut Parser, text: &str, ops: &mut Vec<Op>) -> Parsed {
    if input.expect_comma().is_err() {
        return Err(invalid(input));
    }
    input.skip_whitespace();
    let mut from = input.position().byte_index();
    scan(input, text, ops, &mut from, false)?;
    let end = input.position().byte_index();
    let end = from + text[from..end].trim_ascii_end().len();
    push_text(ops, from, end);
    Ok(())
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
        fallback(input, text, ops)?;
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
    /// The `if()` functions around the place. True: a condition read data of an attribute, so the result has the mark.
    open: Vec<bool>,
}

impl Substitution {
    /// Runs up to the end or up to a reference that has no value yet. Returns false for the second.
    pub(super) fn run(&mut self, text: &VarText, find: &mut dyn FnMut(&str) -> Found, env: &Env, frame: Option<&Frame>) -> bool {
        // After the limit of the pass a long list of operations has no value, as a long text has none.
        if OP_BYTES * text.ops.len() > meter::text_room() {
            self.failed = true;
            return true;
        }
        while let Some(op) = text.ops.get(self.at) {
            match op {
                Op::Text(from, to) => self.push(&text.text[*from as usize..*to as usize]),
                Op::Zero => self.join("0px"),
                Op::Missing => self.failed = true,
                Op::Empty => self.join("''"),
                Op::Open => self.open.push(false),
                Op::Close => {
                    if self.open.pop() == Some(true) {
                        self.join(functions::TAINT[1]);
                    }
                }
                Op::Goto(to) => {
                    self.at = *to as usize;
                    continue;
                }
                Op::Test(condition, other) => {
                    let Some((applies, tainted)) = env.test(condition, find, frame) else { return false };
                    if tainted && self.open.last() == Some(&false) {
                        self.open.pop();
                        self.open.push(true);
                        self.join(functions::TAINT[0]);
                    }
                    if !applies {
                        self.at = *other as usize;
                        continue;
                    }
                }
                Op::Call(name, args) => match env.function(name, args, find, frame) {
                    Found::Later => return false,
                    Found::Value(Some(value)) => self.join(&value),
                    Found::Cycle | Found::Value(None) => self.failed = true,
                },
                Op::Var(..) | Op::Attr(..) => match match op {
                    Op::Var(name, end) => (end, match frame {
                        Some(f) => f.find(name, env, find),
                        None => find(name),
                    }),
                    Op::Attr(attr, end) => (end, env.attribute(attr, find)),
                    _ => return true,
                } {
                    (_, Found::Later) => return false,
                    (end, Found::Cycle) => {
                        self.failed = true;
                        self.at = *end as usize;
                        continue;
                    }
                    (end, Found::Value(Some(value))) => {
                        self.at = *end as usize;
                        if self.at == text.ops.len() && self.out.is_empty() && !self.failed {
                            self.whole = Some(value);
                        } else {
                            self.join(&value);
                        }
                        continue;
                    }
                    (_, Found::Value(None)) => self.seam = true,
                },
            }
            self.at += 1;
        }
        true
    }

    /// Adds a text that does not come from the text with the operations.
    fn join(&mut self, text: &str) {
        self.seam = true;
        self.push(text);
        self.seam = true;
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

    /// The work up to the place where the substitution stopped. One operation counts as `each` bytes.
    pub(super) fn work(&self, each: usize) -> usize {
        (self.at + 1) * each + self.out.len()
    }

    /// The result at the end, and the bytes of the new text. `None`: the text has no value.
    pub(super) fn end(self, text: &VarText) -> (Option<Rc<str>>, usize) {
        meter::text(OP_BYTES * text.ops.len() + self.out.len());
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
pub(super) fn substitute(text: &VarText, values: &CustomMap, env: &Env) -> Option<Rc<str>> {
    if !text.has_references() {
        return Some(text.text.clone());
    }
    let mut work = Substitution::default();
    work.run(text, &mut |name| Found::Value(values.get(name).cloned()), env, None);
    work.end(text).0
}

/// The value of a property after the substitution, for a parser. The parser reads each byte of it. `None` also for a value
/// with data of an attribute in a URL.
pub(super) fn substitute_for_parser(text: &VarText, values: &CustomMap, env: &Env) -> Option<Rc<str>> {
    let text = substitute(text, values, env).filter(|t| !functions::has_tainted_url(t))?;
    Some(if functions::is_tainted(&text) { functions::without_marks(&text).into() } else { text }).filter(|t| {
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
        let env = Env { facts: None, registry: &Default::default(), ctx: &super::super::values::Ctx::new(16.0, 16.0, 800.0, 600.0), parent: &CustomMap::new(), units: true, calls: Cell::new(0), locals: Cell::new(0) };
        substitute(&VarText::new(text)?, &values, &env).map(|t| t.to_string())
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
