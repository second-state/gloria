//! The functions that a text gives to a value before the parser of the property reads it: `attr()`, `if()`, and the functions
//! of `@function` (CSS Values 5, sections 7 and 10, and CSS Mixins 1). `super::vars` compiles the texts and runs the substitution.
//!
//! The limits for input that is not trusted, and the rule for the data of an attribute in a URL, are in
//! docs/browser-design.md, section 5, "The limits of `var()`" and "Functions in values".

use crate::count::{shared_text, Deep, Kept, Text};
use super::container::StyleQuery;
use super::registered::{self, Registry, Syntax};
use super::sheet::{Device, MediaList};
use super::values::Ctx;
use super::vars::{self, CustomMap, Found, VarText};
use super::math::Place;
use crate::layout::meter;
use cssparser::{ParseError, Parser, ParserInput, Token};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hasher};
use std::rc::Rc;

/// The largest number of functions and attributes whose evaluation waits for another one. A function that calls itself is
/// not valid, as in Chrome.
const MAX_CALLS: usize = 32;

/// The largest number of local properties and parameters of functions whose value waits for another one. Each of them is on
/// the stack.
const MAX_LOCALS: usize = 128;

/// The bytes that one operation counts in `meter::text` when a substitution in a function stops and starts again.
const OP_WORK: usize = 16;

/// The bytes that the evaluation of one function counts in `meter::text`: the work of small functions has a limit too.
const CALL_WORK: usize = 256;

/// The largest number of names in `ATTRS`. With more names each attribute counts as read.
const MAX_NAMES: usize = 4096;

thread_local! {
    /// The hashes of the names of the attributes that the texts of the thread read with `attr()`, as the page wrote them
    /// and in lower case. The table stays after the page, so it has no text of a page. Two names with one hash make work,
    /// and they change no result.
    static ATTRS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    /// A text of CSS of the thread has a function that reads the element.
    static IN_USE: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn hash(name: &str) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(name.as_bytes());
    h.finish()
}

/// True if a text of CSS of the thread reads an attribute with this name.
pub(crate) fn reads_attribute(name: &str) -> bool {
    ATTRS.with_borrow(|a| !a.is_empty() && (a.len() >= MAX_NAMES || a.contains(&hash(name))))
}

/// Records that the cascade needs the facts of each element.
pub(super) fn note_use() {
    IN_USE.set(true);
}

/// False if no text of CSS of the thread has a function that reads the element.
pub(super) fn in_use() -> bool {
    IN_USE.get()
}

// ---- The data of the page that must not go into a URL ----

/// The marks around a text that comes from an attribute. They are comments for a parser. `VarText::new` accepts no text
/// with U+FFFF, so a page cannot write a mark.
pub(super) const TAINT: [&str; 2] = ["/*\u{ffff}<*/", "/*\u{ffff}>*/"];

/// True if a part of the text comes from an attribute.
pub(crate) fn is_tainted(text: &str) -> bool {
    text.contains('\u{ffff}')
}

/// The text without the marks: for a script, for a comparison, and for the parser of a property.
pub(crate) fn without_marks(text: &str) -> std::borrow::Cow<'_, str> {
    if is_tainted(text) { text.replace(TAINT[0], "").replace(TAINT[1], "").into() } else { text.into() }
}

/// A new text that has data of `from`: it gets the marks if `from` has them.
pub(crate) fn mark(text: String, from: &str) -> String {
    if is_tainted(from) { TAINT[0].to_string() + &text + TAINT[1] } else { text }
}

/// True if a URL in the text has data of an attribute (CSS Values 5, section 7.8.1): such a declaration is not valid.
/// The places come from the bytes, not from the tokens: a string without an end can hide a mark from the tokens.
pub(super) fn has_tainted_url(text: &str) -> bool {
    if !is_tainted(text) {
        return false;
    }
    let mut places: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    for (at, _) in text.match_indices('\u{ffff}') {
        if text[at..].starts_with("\u{ffff}<") {
            if depth == 0 {
                places.push((at, text.len()));
            }
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
            if let Some(last) = places.last_mut().filter(|_| depth == 0) {
                last.1 = at;
            }
        }
    }
    let mut input = ParserInput::new(text);
    tainted_urls(&mut Parser::new(&mut input), &places, false)
}

/// `strings`: a string here is a URL.
fn tainted_urls(input: &mut Parser, places: &[(usize, usize)], strings: bool) -> bool {
    if crate::guard::stack_low() {
        return true;
    }
    let touches = |from: usize, to: usize| {
        let at = places.partition_point(|p| p.1 <= from);
        places.get(at).is_some_and(|p| p.0 < to)
    };
    loop {
        let start = input.position().byte_index();
        let Ok(token) = input.next_including_whitespace_and_comments().cloned() else { return false };
        let bad = match &token {
            Token::UnquotedUrl(_) | Token::BadUrl(_) | Token::BadString(_) => touches(start, input.position().byte_index()),
            Token::QuotedString(_) if strings => touches(start, input.position().byte_index()),
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                let is = |names: &[&str]| matches!(&token, Token::Function(name) if names.iter().any(|n| name.eq_ignore_ascii_case(n)));
                let inner: Result<bool, ParseError<()>> = input.parse_nested_block(|i| {
                    let bad = tainted_urls(i, places, is(&["url", "src", "image-set", "-webkit-image-set", "image"]));
                    while i.next().is_ok() {}
                    Ok(bad)
                });
                inner.unwrap_or(true) || (is(&["url", "src"]) && touches(start, input.position().byte_index()))
            }
            _ => false,
        };
        if bad {
            return true;
        }
    }
}

// ---- attr() ----

/// How `attr()` reads the value of the attribute.
#[derive(Clone, Debug)]
enum AttrType {
    /// The value is a string. `true`: without a type, an attribute that is not there is the empty string.
    String(bool),
    /// The value is a number, and the text gets the unit.
    Unit(Rc<str>),
    Syntax(Syntax),
    /// A type that the engine does not know: the function gives its fallback.
    Unknown,
}

/// The arguments of `attr()` before the fallback.
#[derive(Clone, Debug)]
pub(super) struct AttrRef {
    /// The name as the page wrote it, and in lower case.
    name: Rc<str>,
    lower: Rc<str>,
    kind: AttrType,
}

impl Deep for AttrRef {
    fn deep(&self) -> usize {
        let kind = match &self.kind {
            AttrType::Unit(unit) => shared_text(unit),
            AttrType::Syntax(syntax) => syntax.deep(),
            AttrType::String(_) | AttrType::Unknown => 0,
        };
        shared_text(&self.name) + shared_text(&self.lower) + kind
    }
}

impl AttrRef {
    /// Parses the name and the type. `None`: the function is not valid.
    pub(super) fn parse(input: &mut Parser) -> Option<AttrRef> {
        let name: Rc<str> = input.expect_ident().ok().map(|n| Rc::from(&**n))?;
        let state = input.state();
        let kind = match input.next().cloned() {
            Err(_) => AttrType::String(true),
            Ok(Token::Comma) => {
                input.reset(&state);
                AttrType::String(true)
            }
            Ok(Token::Delim('%')) => AttrType::Unit("%".into()),
            Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("raw-string") => AttrType::String(false),
            Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("number") => AttrType::Unit("".into()),
            Ok(Token::Ident(word)) => match super::math::is_unit(&word) {
                true => AttrType::Unit(word.to_ascii_lowercase().into()),
                false => AttrType::Unknown,
            },
            Ok(Token::Function(f)) if f.eq_ignore_ascii_case("type") => AttrType::Syntax(type_argument(input).filter(|s| !s.has_url())?),
            Ok(_) => return None,
        };
        let lower: Rc<str> = name.to_ascii_lowercase().into();
        ATTRS.with_borrow_mut(|a| if a.len() < MAX_NAMES { a.extend([hash(&name), hash(&lower)]); });
        Some(AttrRef { name, lower, kind })
    }

    /// True if an attribute that is not there gives the empty string when the function has no fallback.
    pub(super) fn is_plain(&self) -> bool {
        matches!(self.kind, AttrType::String(true))
    }
}

/// The syntax in the parentheses of `type()`. The parser is behind the name of the function.
fn type_argument(input: &mut Parser) -> Option<Syntax> {
    let inner: Result<Option<Syntax>, ParseError<()>> = input.parse_nested_block(|i| {
        i.skip_whitespace();
        let start = i.position();
        while i.next().is_ok() {}
        Ok(Syntax::parse(i.slice_from(start)))
    });
    inner.ok().flatten()
}

// ---- if() ----

/// The values of the texts with references in a condition, by the address of the text.
pub(super) type Texts = HashMap<*const VarText, Option<Text>>;

/// The condition of a branch of `if()`.
#[derive(Debug)]
pub(super) enum Condition {
    Style(StyleQuery),
    Media(MediaList),
    Supports(bool),
    /// A function that the engine does not know: the branch does not apply.
    Unknown,
    Not(Box<Condition>),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

impl Deep for Condition {
    fn deep(&self) -> usize {
        match self {
            Condition::Style(q) => q.deep(),
            Condition::Media(list) => list.deep(),
            Condition::Supports(_) | Condition::Unknown => 0,
            Condition::Not(c) => c.deep(),
            Condition::All(list) | Condition::Any(list) => list.deep(),
        }
    }
}

impl Condition {
    /// Parses a condition up to the `:` after it. `None`: the text is not a condition.
    pub(super) fn parse(input: &mut Parser) -> Option<Condition> {
        if crate::guard::stack_low() {
            return None;
        }
        if input.try_parse(|i| i.expect_ident_matching("not")).is_ok() {
            return Some(Condition::Not(Box::new(Condition::part(input)?)));
        }
        let first = Condition::part(input)?;
        let Ok(word) = input.try_parse(|i| i.expect_ident_cloned()) else { return Some(first) };
        let and = word.eq_ignore_ascii_case("and");
        if !and && !word.eq_ignore_ascii_case("or") {
            return None;
        }
        let mut list = vec![first, Condition::part(input)?];
        while input.try_parse(|i| i.expect_ident_matching(if and { "and" } else { "or" })).is_ok() {
            list.push(Condition::part(input)?);
        }
        Some(if and { Condition::All(list) } else { Condition::Any(list) })
    }

    fn part(input: &mut Parser) -> Option<Condition> {
        match input.next().ok()?.clone() {
            Token::ParenthesisBlock => {
                let inner: Result<Option<Condition>, ParseError<()>> = input.parse_nested_block(|i| {
                    let inner = Condition::parse(i).filter(|_| i.is_exhausted());
                    while i.next().is_ok() {}
                    Ok(inner)
                });
                inner.ok().flatten()
            }
            Token::Function(name) => {
                let inner: Result<Condition, ParseError<()>> = input.parse_nested_block(|i| {
                    i.skip_whitespace();
                    let start = i.position();
                    if name.eq_ignore_ascii_case("style") {
                        let query = StyleQuery::parse(i);
                        while i.next().is_ok() {}
                        return Ok(query.map_or(Condition::Unknown, Condition::Style));
                    }
                    while i.next().is_ok() {}
                    let text = i.slice_from(start);
                    Ok(if name.eq_ignore_ascii_case("media") {
                        let name = text.trim_ascii();
                        let is_type = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
                        // A feature without a value (`color`) is not a media type.
                        let list = if is_type && ["all", "screen", "print"].iter().any(|t| name.eq_ignore_ascii_case(t)) { name.to_string() } else { format!("({text})") };
                        Condition::Media(MediaList::parse_str(&list))
                    } else if name.eq_ignore_ascii_case("supports") {
                        Condition::Supports(super::sheet::supports_text(&format!("({text})")))
                    } else {
                        Condition::Unknown
                    })
                });
                inner.ok()
            }
            _ => None,
        }
    }

    /// The texts with references in the condition.
    pub(super) fn texts<'t>(&'t self, out: &mut Vec<&'t VarText>) {
        match self {
            Condition::Style(q) => q.texts(out),
            Condition::Media(_) | Condition::Supports(_) | Condition::Unknown => {}
            Condition::Not(c) => c.texts(out),
            Condition::All(list) | Condition::Any(list) => list.iter().for_each(|c| c.texts(out)),
        }
    }

    /// The names of the custom properties that the condition compares.
    pub(super) fn names<'t>(&'t self, out: &mut Vec<&'t str>) {
        match self {
            Condition::Style(q) => q.names(out),
            Condition::Media(_) | Condition::Supports(_) | Condition::Unknown => {}
            Condition::Not(c) => c.names(out),
            Condition::All(list) | Condition::Any(list) => list.iter().for_each(|c| c.names(out)),
        }
    }

    /// The answer. `None`: the condition has a part that the engine does not know. The nesting has the limit of a value.
    fn eval(&self, run: &Env, custom: &CustomMap, texts: &Texts) -> Option<bool> {
        Some(match self {
            Condition::Style(q) => q.matches(custom, run, texts),
            Condition::Media(list) => run.facts.is_some_and(|f| list.matches(&f.device)),
            Condition::Supports(b) => *b,
            Condition::Unknown => return None,
            Condition::Not(c) => !c.eval(run, custom, texts)?,
            Condition::All(list) => {
                let all: Vec<Option<bool>> = list.iter().map(|c| c.eval(run, custom, texts)).collect();
                if all.contains(&Some(false)) { false } else if all.contains(&None) { return None } else { true }
            }
            Condition::Any(list) => {
                let all: Vec<Option<bool>> = list.iter().map(|c| c.eval(run, custom, texts)).collect();
                if all.contains(&Some(true)) { true } else if all.contains(&None) { return None } else { false }
            }
        })
    }
}

// ---- @function ----

/// A parameter of a function.
pub struct Param {
    pub name: Rc<str>,
    /// The text of the syntax.
    pub ty: String,
    syntax: Syntax,
    pub default: Option<VarText>,
}

/// The name, the parameters, and the type of the result of an `@function` rule.
pub struct Signature {
    pub name: Rc<str>,
    pub params: Vec<Param>,
    /// The text of the syntax.
    pub returns: String,
    syntax: Syntax,
}

/// The type of a parameter or of a result: a component of a syntax, or `type()`.
fn css_type(input: &mut Parser) -> Option<(String, Syntax)> {
    if input.try_parse(|i| i.expect_function_matching("type")).is_ok() {
        let inner: Result<Option<(String, Syntax)>, ParseError<()>> = input.parse_nested_block(|i| {
            i.skip_whitespace();
            let start = i.position();
            while i.next().is_ok() {}
            let text = i.slice_from(start).trim_ascii().to_string();
            Ok(Syntax::parse(&text).map(|s| (text, s)))
        });
        return inner.ok().flatten();
    }
    input.skip_whitespace();
    let start = input.position();
    if input.try_parse(|i| i.expect_delim('*')).is_err() {
        input.try_parse(|i| i.expect_delim('<')).ok()?;
        input.expect_ident().ok()?;
        input.expect_delim('>').ok()?;
        let state = input.state();
        if !matches!(input.next_including_whitespace(), Ok(Token::Delim('+' | '#'))) {
            input.reset(&state);
        }
    }
    let text = input.slice_from(start).to_string();
    Syntax::parse(&text).map(|s| (text, s))
}

impl Signature {
    /// Parses the prelude of an `@function` rule. `None`: the rule is not valid.
    pub(super) fn parse(input: &mut Parser) -> Option<Signature> {
        let name: Rc<str> = input.expect_function().ok().map(|n| Rc::from(&**n))?;
        let params: Result<Option<Vec<Param>>, ParseError<()>> = input.parse_nested_block(|i| {
            let mut list: Vec<Param> = Vec::new();
            let mut names: HashSet<Rc<str>> = HashSet::new();
            while !i.is_exhausted() {
                let Some(p) = Param::parse(i).filter(|p| names.insert(p.name.clone())) else {
                    while i.next().is_ok() {}
                    return Ok(None);
                };
                list.push(p);
                if i.next().is_ok() && i.is_exhausted() {
                    return Ok(None);
                }
            }
            Ok(Some(list))
        });
        let params = params.ok()??;
        let (returns, syntax) = if input.try_parse(|i| i.expect_ident_matching("returns")).is_ok() { css_type(input)? } else { ("*".to_string(), Syntax::ANY) };
        input.is_exhausted().then_some(Signature { name, params, returns, syntax })
    }
}

impl Signature {
    /// The texts for the rule object: the normal form of the prelude after `@function`, the name, the type of the result,
    /// and for each parameter its name, its type, and its default value.
    pub(super) fn parts(&self) -> Vec<Option<String>> {
        let name = |name: &str| {
            let mut out = String::new();
            let _ = cssparser::serialize_identifier(name, &mut out);
            out
        };
        // A type that is not one component is in `type()`.
        let typed = |ty: &str, syntax: &Syntax| if syntax.is_one_component() { ty.to_string() } else { format!("type({ty})") };
        let params: Vec<String> = self.params.iter().map(|p| {
            let ty = if p.syntax.is_any() { String::new() } else { format!(" {}", typed(&p.ty, &p.syntax)) };
            let default = p.default.as_ref().map_or(String::new(), |d| format!(": {}", &**d));
            name(&p.name) + &ty + &default
        }).collect();
        let returns = if self.syntax.is_any() { String::new() } else { format!(" returns {}", typed(&self.returns, &self.syntax)) };
        let mut out = vec![Some(format!("{}({}){returns}", name(&self.name), params.join(", "))), Some(self.name.to_string()), Some(self.returns.clone())];
        for p in &self.params {
            out.extend([Some(p.name.to_string()), Some(p.ty.clone()), p.default.as_ref().map(|d| d.to_string())]);
        }
        out
    }
}

impl Param {
    /// Parses a parameter up to the comma after it.
    fn parse(input: &mut Parser) -> Option<Param> {
        let name: Rc<str> = input.expect_ident().ok().filter(|n| n.starts_with("--") && n.len() > 2).map(|n| Rc::from(&**n))?;
        let (ty, syntax) = input.try_parse(|i| css_type(i).ok_or(())).unwrap_or(("*".to_string(), Syntax::ANY));
        let mut default = None;
        if input.try_parse(|i| i.expect_colon()).is_ok() {
            let text = VarText::new(&argument(input)?)?;
            // The type of the parameter must accept its default value.
            if !text.has_references() && !syntax.is_any() {
                let read = || syntax.value(&text, &Ctx::new(16.0, 16.0, 0.0, 0.0));
                super::math::with_element("result", Some(Place::default()), read).0?;
            }
            default = Some(text);
        }
        let state = input.state();
        let end = matches!(input.next(), Err(_) | Ok(Token::Comma));
        input.reset(&state);
        end.then_some(Param { name, ty, syntax, default })
    }
}

/// The text of an argument up to the comma after it: a text without a comma, or a text in braces. `None`: not valid.
pub(super) fn argument(input: &mut Parser) -> Option<String> {
    // A `;` or a `!` outside of the blocks makes the text invalid, also in the braces.
    let read = |i: &mut Parser, braces: bool| {
        i.skip_whitespace();
        let start = i.position();
        let mut ok = true;
        while let Ok(token) = i.next() {
            ok &= !matches!(token, Token::Delim('!') | Token::Semicolon) && (braces || *token != Token::CurlyBracketBlock);
        }
        let text = i.slice_from(start).trim_ascii();
        (ok && !text.is_empty()).then(|| text.to_string())
    };
    input.skip_whitespace();
    let text: Result<Option<String>, ParseError<()>> = if input.try_parse(|i| i.expect_curly_bracket_block()).is_ok() {
        input.parse_nested_block(|i| Ok(read(i, true)))
    } else {
        input.parse_until_before(cssparser::Delimiter::Comma, |i| Ok(read(i, false)))
    };
    text.ok().flatten()
}

/// A declaration in the body of a function: `result` or a local custom property.
pub struct Local {
    name: Rc<str>,
    text: VarText,
    /// The media lists of the `@media` rules around the declaration. All of them must match.
    media: Vec<Kept<MediaList>>,
}

/// An `@function` rule.
pub struct FunctionRule {
    pub signature: Signature,
    pub body: Vec<Local>,
    pub media: Vec<Kept<MediaList>>,
    pub layer: Option<u32>,
}

impl Deep for Param {
    fn deep(&self) -> usize {
        shared_text(&self.name) + self.ty.deep() + self.syntax.deep()
    }
}

impl Deep for Local {
    fn deep(&self) -> usize {
        shared_text(&self.name) + self.media.deep()
    }
}

impl Deep for FunctionRule {
    fn deep(&self) -> usize {
        let s = &self.signature;
        shared_text(&s.name) + s.params.deep() + s.returns.deep() + s.syntax.deep() + self.body.deep() + self.media.deep()
    }
}

impl FunctionRule {
    /// True if each media query in the body has the same answer for the two devices.
    pub(super) fn same_media(&self, same: &dyn Fn(&[Kept<MediaList>]) -> bool) -> bool {
        same(&self.media) && self.body.iter().all(|l| same(&l.media))
    }
}

/// True for a declaration that the body of a function can have: `result` or a custom property, without `!important`.
pub(super) fn is_local(name: &str, value: &str) -> bool {
    local(name, value).is_some()
}

fn local(name: &str, value: &str) -> Option<(Rc<str>, VarText)> {
    let custom = name.starts_with("--") && name.len() > 2;
    if super::nests_too_deep(value) || !(custom || name.eq_ignore_ascii_case("result")) {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut input = Parser::new(&mut input);
    while let Ok(token) = input.next() {
        if *token == Token::Delim('!') {
            return None;
        }
    }
    Some((if custom { name.into() } else { "result".into() }, VarText::new(value.trim_ascii())?))
}

/// Adds a declaration to the body of a function.
pub(super) fn add_local(body: &mut Vec<Local>, name: &str, value: &str, media: &[Kept<MediaList>]) {
    if let Some((name, text)) = local(name, value) {
        body.push(Local { name, text, media: media.to_vec() });
    }
}

/// A local property of a running function.
enum Value {
    Text(Option<Text>),
    /// The value waits for other values.
    Busy,
}

/// The names of a running function. They hide the names of the function that called it and the custom properties of the
/// element. A call has two frames: one with the parameters, whose default values do not see the body, and one in it with the body.
pub(super) struct Frame<'f> {
    body: HashMap<&'f str, &'f VarText>,
    params: HashMap<&'f str, (&'f Param, Option<Text>)>,
    values: RefCell<HashMap<String, Value>>,
    /// The frame around this one. For the body, it is the frame of the parameters.
    caller: Option<&'f Frame<'f>>,
}

impl Frame<'_> {
    /// The value for `var(name)` in the function.
    pub(super) fn find(&self, name: &str, env: &Env, find: &mut dyn FnMut(&str) -> Found) -> Found {
        match self.values.borrow().get(name) {
            Some(Value::Text(v)) => return Found::Value(v.clone()),
            Some(Value::Busy) => return Found::Cycle,
            None => {}
        }
        let (local, param) = (self.body.get(name), self.params.get(name));
        if local.is_none() && param.is_none() {
            return match self.caller {
                Some(c) => c.find(name, env, find),
                None => find(name),
            };
        }
        if env.locals.get() >= MAX_LOCALS || crate::guard::stack_low() {
            return Found::Cycle;
        }
        env.locals.set(env.locals.get() + 1);
        self.values.borrow_mut().insert(name.to_string(), Value::Busy);
        let is = |text: &VarText, words: &[&str]| words.iter().any(|w| text.eq_ignore_ascii_case(w));
        let value = match local {
            // A CSS-wide keyword: `initial` is the argument, and `inherit` is the value outside of the function.
            Some(text) if is(text, &["inherit"]) => match self.caller.and_then(|params| params.caller) {
                Some(c) => c.find(name, env, find),
                None => find(name),
            },
            Some(text) if is(text, &["initial"]) => match self.caller.filter(|c| c.params.contains_key(name)) {
                Some(c) => c.find(name, env, find),
                None => Found::Value(None),
            },
            Some(text) if is(text, &["unset", "revert", "revert-layer"]) => Found::Value(None),
            Some(text) => env.run(text, find, Some(self)),
            None => self.argument(name, env, find),
        };
        env.locals.set(env.locals.get() - 1);
        let mut values = self.values.borrow_mut();
        match value {
            Found::Value(v) => {
                values.insert(name.to_string(), Value::Text(v.clone()));
                Found::Value(v)
            }
            Found::Cycle => {
                values.insert(name.to_string(), Value::Text(None));
                Found::Value(None)
            }
            Found::Later => {
                values.remove(name);
                Found::Later
            }
        }
    }

    /// The argument of a parameter, or its default value.
    fn argument(&self, name: &str, env: &Env, find: &mut dyn FnMut(&str) -> Found) -> Found {
        let Some((param, given)) = self.params.get(name) else { return Found::Value(None) };
        if let Some(value) = given.clone().and_then(|v| env.typed(&param.syntax, v)) {
            return Found::Value(Some(value));
        }
        match param.default.as_ref().map(|d| env.run(d, find, Some(self))) {
            Some(Found::Value(Some(v))) => Found::Value(env.typed(&param.syntax, v)),
            Some(other) => other,
            None => Found::Value(None),
        }
    }
}

// ---- The evaluation ----

/// The functions of a tree by name, with the order of their cascade layer.
pub(super) type Functions = HashMap<Rc<str>, (u32, Kept<FunctionRule>)>;

/// What the functions read from an element. The cascade makes it one time for an element, and only if a text of the thread
/// has such a function.
pub(crate) struct Facts<'a> {
    attrs: HashMap<Rc<str>, VarText>,
    /// The names of attributes have no case: the element is an HTML element.
    html: bool,
    pub(super) place: Place,
    pub(super) device: Device,
    /// The functions of the trees around the element, from the innermost one.
    pub(super) functions: Vec<&'a Functions>,
}

impl<'a> Facts<'a> {
    pub(super) fn new(device: Device, functions: Vec<&'a Functions>, place: Place, html: bool) -> Facts<'a> {
        Facts { attrs: HashMap::new(), html, place, device, functions }
    }

    /// Reads the attributes that the texts name. The value of an attribute can name other attributes.
    pub(super) fn read_attributes<'d, I: Iterator<Item = (&'d str, &'d str)>>(&mut self, attrs: &mut dyn FnMut() -> I) {
        // A value below the limit of the calls can name an attribute of the next round.
        for _ in 0..=MAX_CALLS {
            let names = ATTRS.with_borrow(HashSet::len);
            for (name, value) in attrs() {
                if reads_attribute(name) && !self.attrs.contains_key(name) {
                    let value = if is_tainted(value) { value.replace('\u{ffff}', "\u{fffd}") } else { value.to_string() };
                    let text = if super::nests_too_deep(&value) { None } else { VarText::new(&value) };
                    meter::text(value.len());
                    // A text with a function that is not valid is only good for a string.
                    if let Some(text) = text.or_else(|| VarText::plain(&value)) {
                        self.attrs.insert(name.into(), text);
                    }
                }
            }
            if ATTRS.with_borrow(HashSet::len) == names {
                return;
            }
        }
    }
}

/// The result of a function: its text. `Later`: a custom property of the element has no value yet.
pub(super) type Answer = Found;

/// What a substitution reads.
pub(super) struct Env<'e> {
    pub facts: Option<&'e Facts<'e>>,
    pub registry: &'e Registry,
    pub ctx: &'e Ctx,
    /// The custom properties of the parent of the element.
    pub parent: &'e CustomMap,
    /// `ctx` has the font size of the element. If not, a typed value keeps its relative units.
    pub units: bool,
    pub calls: Cell<usize>,
    /// The number of the local properties that wait.
    pub locals: Cell<usize>,
}

impl Env<'_> {
    fn run(&self, text: &VarText, find: &mut dyn FnMut(&str) -> Found, frame: Option<&Frame>) -> Found {
        if !text.has_references() {
            return Found::Value(text.shared());
        }
        if meter::text_room() < vars::MAX_VALUE_BYTES {
            return Found::Value(None);
        }
        let mut work = vars::Substitution::default();
        if !work.run(text, find, self, frame) {
            // The next run starts again: a text with many names that have no value yet makes many runs.
            meter::text(work.work(OP_WORK));
            return Found::Later;
        }
        Found::Value(work.end(text))
    }

    /// Runs the evaluation of a function or of an attribute. Its depth and its work have limits.
    fn call(&self, f: impl FnOnce() -> Found) -> Found {
        if self.calls.get() >= MAX_CALLS || crate::guard::stack_low() || meter::text_room() < vars::MAX_VALUE_BYTES {
            return Found::Cycle;
        }
        meter::text(CALL_WORK);
        self.calls.set(self.calls.get() + 1);
        let out = f();
        self.calls.set(self.calls.get() - 1);
        out
    }

    /// The text if it is valid for the syntax: its computed value, if the units of the element are known.
    fn typed(&self, syntax: &Syntax, text: Text) -> Option<Text> {
        if syntax.is_any() {
            return Some(text);
        }
        if has_tainted_url(&text) || text.len() > meter::text_room() {
            return None;
        }
        meter::text(text.len());
        let plain = without_marks(&text);
        let place = self.facts.map(|f| f.place);
        let value = super::math::with_element("result", Some(place.unwrap_or_default()), || syntax.value(&plain, self.ctx)).0?;
        if !self.units && registered::unit_kinds(&plain) != 0 {
            return Some(text);
        }
        Some(mark(value.text(), &text).into())
    }

    /// The value of `attr()`. `Value(None)`: the fallback runs.
    pub(super) fn attribute(&self, attr: &AttrRef, find: &mut dyn FnMut(&str) -> Found) -> Answer {
        let Some(facts) = self.facts else { return Found::Value(None) };
        let Some(value) = facts.attrs.get(if facts.html { &attr.lower } else { &attr.name }) else { return Found::Value(None) };
        let text = match &attr.kind {
            AttrType::Unknown => None,
            AttrType::String(_) => {
                let mut text = String::new();
                cssparser::serialize_string(value, &mut text).ok().map(|_| text)
            }
            AttrType::Unit(unit) => {
                let mut input = ParserInput::new(value);
                let mut input = Parser::new(&mut input);
                match (input.next_including_whitespace_and_comments().cloned(), input.next_including_whitespace_and_comments()) {
                    (Ok(Token::Number { value, .. }), Err(_)) => Some(super::serialize::number(value) + unit),
                    _ => None,
                }
            }
            AttrType::Syntax(syntax) => {
                let text = match self.call(|| self.run(value, find, None)) {
                    Found::Value(text) => text,
                    other => return other,
                };
                let valid = |t: &Text| {
                    syntax.is_any() || {
                        meter::text(t.len());
                        super::math::with_element("attr", Some(facts.place), || syntax.value(&without_marks(t), self.ctx)).0.is_some()
                    }
                };
                text.filter(valid).map(|t| t.trim_ascii().to_string())
            }
        };
        Found::Value(text.map(|t| (TAINT[0].to_string() + &t + TAINT[1]).into()))
    }

    /// The answer of a condition, and true if it read data of an attribute. `None`: a custom property has no value yet.
    pub(super) fn test(&self, condition: &Condition, find: &mut dyn FnMut(&str) -> Found, frame: Option<&Frame>) -> Option<(bool, bool)> {
        // A test after the limit has no answer: the work of the names before the limit has an end too.
        if meter::text_room() < vars::MAX_VALUE_BYTES {
            return Some((false, false));
        }
        let mut names = Vec::new();
        condition.names(&mut names);
        let mut custom = CustomMap::new();
        let mut tainted = false;
        for name in names {
            meter::text(name.len() + 4 * OP_WORK);
            let value = match frame {
                Some(f) => f.find(name, self, find),
                None => find(name),
            };
            match value {
                Found::Later => return None,
                Found::Cycle | Found::Value(None) => {}
                Found::Value(Some(v)) => {
                    tainted |= is_tainted(&v);
                    custom.insert(name.into(), if is_tainted(&v) { without_marks(&v).into() } else { v });
                }
            }
        }
        // The texts get their values here, not in the query: a function in them can read other properties, it counts in
        // the depth of the calls, and the mark of an attribute shows in the value.
        let (mut texts, mut values) = (Vec::new(), Texts::new());
        condition.texts(&mut texts);
        for text in texts.into_iter().filter(|t| t.has_references()) {
            let value = match self.run(text, find, frame) {
                Found::Later => return None,
                Found::Cycle => None,
                Found::Value(v) => v,
            };
            tainted |= value.as_deref().is_some_and(is_tainted);
            let value = value.filter(|v| v.len() <= meter::text_room()).map(|v| if is_tainted(&v) { without_marks(&v).into() } else { v });
            // The query parses the value.
            meter::text(value.as_ref().map_or(0, |v| v.len()));
            values.insert(std::ptr::from_ref(text), value);
        }
        Some((condition.eval(self, &custom, &values) == Some(true), tainted))
    }

    /// Calls a function of `@function`. `Value(None)` or `Cycle`: the text is not valid.
    pub(super) fn function(&self, name: &str, args: &[VarText], find: &mut dyn FnMut(&str) -> Found, caller: Option<&Frame>) -> Answer {
        let Some(rule) = self.facts.and_then(|f| f.functions.iter().find_map(|set| set.get(name))) else { return Found::Value(None) };
        let (rule, device) = (&rule.1, self.facts.map(|f| f.device).unwrap_or_default());
        // Each parameter without a default value needs an argument.
        let params = &rule.signature.params;
        if args.len() > params.len() || params[args.len()..].iter().any(|p| p.default.is_none()) {
            return Found::Value(None);
        }
        self.call(|| {
            let mut given = Vec::with_capacity(args.len());
            for a in args {
                match self.run(a, find, caller) {
                    Found::Later => return Found::Later,
                    Found::Cycle => given.push(None),
                    Found::Value(v) => given.push(v),
                }
            }
            let media: usize = rule.body.iter().map(|l| l.media.len()).sum();
            meter::text((rule.body.len() + rule.signature.params.len() + 4 * media) * OP_WORK);
            let body: HashMap<&str, &VarText> = rule.body.iter().filter(|l| l.media.iter().all(|m| m.matches(&device))).map(|l| (&*l.name, &l.text)).collect();
            let Some(&result) = body.get("result") else { return Found::Value(None) };
            let mut given = given.into_iter();
            let params = rule.signature.params.iter().map(|p| (&*p.name, (p, given.next().flatten()))).collect();
            let params = Frame { body: HashMap::new(), params, values: RefCell::new(HashMap::new()), caller };
            let frame = Frame { body, params: HashMap::new(), values: RefCell::new(HashMap::new()), caller: Some(&params) };
            match self.run(result, find, Some(&frame)) {
                Found::Value(Some(v)) => Found::Value(self.typed(&rule.signature.syntax, v)),
                other => other,
            }
        })
    }
}
