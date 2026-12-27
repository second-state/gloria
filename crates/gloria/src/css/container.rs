//! Container queries (CSS Conditional 5, "Container Queries"): the conditions of `@container`, and the sizes of the
//! containers that the cascade reads.
//!
//! The styles of an element in a container depend on the layout of the container, and the layout depends on the styles.
//! The page runs the two in turn (`Core::update_pass`): the cascade reads the sizes of the last layout
//! (`Containers::sizes`) and records the elements that read them (`Containers::readers`). After a layout, only the
//! readers below a container with a new size get new styles. A container has size containment, so its size does not
//! depend on its content, and the turns end. A limit stops a document whose sizes do not settle.

use crate::count::{shared_text, Deep, Kept, Text};
use super::registered::{Registry, Syntax};
use super::serialize::{len_text, number};
use super::sheet::{parse_cmp, Cmp};
use super::values::{parse_len, parse_number, Ctx, Len};
use super::functions::{without_marks, Env, Facts, Texts};
use super::vars::{substitute_for_parser, CustomMap, VarText};
use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::Size;
use crate::layout::fragment::Fragment;
use crate::layout::meter;
use crate::style::{ComputedStyle, Contain, ContainerType};
use cssparser::{ParseError, Parser, ParserInput, Token};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The largest number of passes of the cascade and of the layout that one update adds for new sizes of containers. A
/// chain of nested containers, each with a size that depends on the query of the one around it, needs one pass for each
/// level.
pub(crate) const MAX_PASSES: usize = 16;

thread_local! {
    static READ: Cell<bool> = const { Cell::new(false) };
}

/// A value of the element that the cascade computes now reads the size of a container.
pub(super) fn note_read() {
    READ.with(|r| r.set(true));
}

/// Gives the answer of `note_read` since the last call.
pub(super) fn take_read() -> bool {
    READ.with(|r| r.replace(false))
}

// ---- The conditions ----

/// An `@container` rule around a rule.
pub struct ContainerRule {
    /// The rule matches if one of the conditions matches.
    pub(crate) queries: Vec<Query>,
    /// The `@container` rule around this rule: it must match too, with its own container.
    pub(crate) outer: Option<Kept<ContainerRule>>,
}

/// One condition of `@container`: a name, a query, or the two.
pub(crate) struct Query {
    pub(crate) name: Option<Rc<str>>,
    node: Option<Node>,
    /// The text of the query without the name, as CSSOM gives it.
    text: String,
    pub(crate) needs: Needs,
    /// The query has a part that the engine does not know: no container matches.
    unknown: bool,
}

/// The sizes that a query reads.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Needs {
    width: bool,
    height: bool,
    inline: bool,
    block: bool,
}

impl Needs {
    /// True if the query reads a size.
    pub(crate) fn any(self) -> bool {
        self.width || self.height || self.inline || self.block
    }

    /// True if an element with this style is a container for the query.
    pub(crate) fn accepts(self, style: &ComputedStyle) -> bool {
        match style.container_type {
            _ if !self.any() => true,
            ContainerType::Size => true,
            ContainerType::Normal => false,
            ContainerType::InlineSize => {
                let vertical = is_vertical(style);
                !self.block && !(if vertical { self.width } else { self.height })
            }
        }
    }
}

/// The content of `style()` in a condition of `if()`: it asks the element, not a container.
pub(super) struct StyleQuery(Node);

impl std::fmt::Debug for StyleQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("StyleQuery")
    }
}

impl Deep for StyleQuery {
    fn deep(&self) -> usize {
        self.0.deep()
    }
}

impl Deep for ContainerRule {
    fn deep(&self) -> usize {
        self.queries.deep()
    }
}

impl Deep for Query {
    fn deep(&self) -> usize {
        self.name.as_ref().map_or(0, |n| shared_text(n)) + self.node.deep() + self.text.deep()
    }
}

impl Deep for Node {
    fn deep(&self) -> usize {
        match self {
            Node::Size(Feature::Length(_, limit)) => limit.as_ref().map_or(0, |l| l.1.deep()),
            Node::Size(_) | Node::Range(..) => 0,
            Node::Custom(name, _) => name.deep(),
            Node::Not(node) => node.deep(),
            Node::All(list) | Node::Any(list) => list.deep(),
        }
    }
}

impl StyleQuery {
    /// Parses the text in the parentheses. `None`: the engine does not know the answer.
    pub(super) fn parse(input: &mut Parser) -> Option<StyleQuery> {
        let mut state = State::default();
        let start = input.state();
        let (node, _) = condition(input, Leaf::Style, &mut state, 0).filter(|_| input.is_exhausted() && !state.unknown).or_else(|| {
            input.reset(&start);
            style_feature(input)
        })?;
        node.map(StyleQuery)
    }

    /// The answer for an element with these custom properties.
    /// The caller gives the values of the texts with references.
    pub(super) fn matches(&self, custom: &CustomMap, env: &Env, texts: &Texts) -> bool {
        self.0.eval(&Subject { size: None, vertical: false, custom, parent: Some(env.parent), ctx: *env.ctx, registry: env.registry, facts: env.facts, texts: Some(texts) })
    }

    /// The texts in the query.
    pub(super) fn texts<'t>(&'t self, out: &mut Vec<&'t VarText>) {
        self.0.walk(&mut |n| match n {
            Node::Custom(_, Some(text)) => out.push(text),
            Node::Range(_, a, b) => out.extend([a, b]),
            _ => {}
        });
    }

    /// The names of the custom properties that the query compares.
    pub(super) fn names<'t>(&'t self, out: &mut Vec<&'t str>) {
        self.0.walk(&mut |n| match n {
            Node::Custom(name, _) => out.push(name),
            Node::Range(_, a, b) => out.extend([a, b].into_iter().map(|t| &**t).filter(|t| t.starts_with("--"))),
            _ => {}
        });
    }
}

enum Node {
    Size(Feature),
    /// `style(--x)` and `style(--x: value)`.
    Custom(String, Option<VarText>),
    /// One comparison of a range in `style()`.
    Range(Cmp, VarText, VarText),
    Not(Box<Node>),
    All(Vec<Node>),
    Any(Vec<Node>),
}

#[derive(Clone, Copy, PartialEq)]
enum Name {
    Width,
    Height,
    Inline,
    Block,
}

enum Feature {
    /// A size and its limit. Without a limit, the query is true if the size is not zero.
    Length(Name, Option<(Cmp, Len)>),
    /// The two numbers of a ratio.
    Ratio(Option<(Cmp, f32, f32)>),
    /// `Some(true)`: `portrait`.
    Orientation(Option<bool>),
}

/// The container of a query.
pub(crate) struct Subject<'a> {
    /// The size of the content box. `None`: the query reads no size.
    pub size: Option<Size>,
    /// The writing mode of the container is vertical.
    pub vertical: bool,
    pub custom: &'a CustomMap,
    /// The custom properties of the element around the container.
    pub parent: Option<&'a CustomMap>,
    pub ctx: Ctx,
    pub registry: &'a Registry,
    /// What the functions in the values of a query read.
    pub facts: Option<&'a Facts<'a>>,
    /// The values of the texts with references, if the caller has them.
    pub texts: Option<&'a Texts>,
}

/// What the parser of a condition finds in parentheses.
#[derive(Clone, Copy, PartialEq)]
enum Leaf {
    Size,
    Style,
}

/// The state of the parser of one query.
#[derive(Default)]
struct State {
    needs: Needs,
    unknown: bool,
}

type Parsed = (Option<Node>, String);

impl Query {
    /// Parses one condition. `None`: the prelude is not valid.
    fn parse(input: &mut Parser) -> Option<Query> {
        let name = input
            .try_parse(|i| {
                let name = i.expect_ident().map_err(|_| ())?.clone();
                if is_name(&name) { Ok(Rc::<str>::from(&*name)) } else { Err(()) }
            })
            .ok();
        let mut state = State::default();
        let (node, text) = if name.is_some() && input.is_exhausted() { (None, String::new()) } else { condition(input, Leaf::Size, &mut state, 0)? };
        input.is_exhausted().then_some(Query { name, node, text, needs: state.needs, unknown: state.unknown })
    }

    /// The name as an identifier of CSS, and the text of the query.
    fn texts(&self) -> [String; 2] {
        let mut name = String::new();
        if let Some(n) = &self.name {
            // A write to a `String` does not fail.
            let _ = cssparser::serialize_identifier(n, &mut name);
        }
        [name, self.text.clone()]
    }

    /// True if the query is true for the container that the cascade found with `name` and `needs`.
    pub(crate) fn matches(&self, subject: &Subject) -> bool {
        !self.unknown && (!self.needs.any() || subject.size.is_some()) && self.node.as_ref().is_none_or(|n| n.eval(subject))
    }

    /// True if the query has `style()`.
    pub(crate) fn reads_style(&self) -> bool {
        fn walk(n: &Node) -> bool {
            match n {
                Node::Size(_) => false,
                Node::Custom(..) | Node::Range(..) => true,
                Node::Not(n) => walk(n),
                Node::All(list) | Node::Any(list) => list.iter().any(walk),
            }
        }
        self.node.as_ref().is_some_and(walk)
    }
}

/// True for an identifier that can be the name of a container.
pub(super) fn is_name(name: &str) -> bool {
    !["none", "and", "or", "not", "initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|k| name.eq_ignore_ascii_case(k))
}

/// Parses the prelude of `@container`. `None`: the prelude is not valid.
pub(super) fn parse_prelude(input: &mut Parser) -> Option<Vec<Query>> {
    let list = input.parse_comma_separated(|i| Query::parse(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))).ok()?;
    Some(list)
}

/// The texts of the prelude of an `@container` rule, for `CSSContainerRule`: the condition, the name, and the query. The
/// last two are empty for a list. `None`: the prelude is not valid.
pub(super) fn prelude_texts(input: &mut Parser) -> Option<[String; 3]> {
    let list = parse_prelude(input)?;
    let one = |q: &Query| {
        let [name, text] = q.texts();
        if name.is_empty() || text.is_empty() { name + &text } else { format!("{name} {text}") }
    };
    let condition = list.iter().map(one).collect::<Vec<_>>().join(", ");
    let [name, query] = if let [q] = list.as_slice() { q.texts() } else { Default::default() };
    Some([condition, name, query])
}

/// A list of parts with `and` or with `or`, or one part with `not`.
fn condition(input: &mut Parser, leaf: Leaf, state: &mut State, depth: usize) -> Option<Parsed> {
    if input.try_parse(|i| i.expect_ident_matching("not")).is_ok() {
        let (node, text) = in_parens(input, leaf, state, depth)?;
        return Some((node.map(|n| Node::Not(Box::new(n))), format!("not {text}")));
    }
    let (first, mut text) = in_parens(input, leaf, state, depth)?;
    let mut list: Vec<Node> = first.into_iter().collect();
    let mut word: Option<&str> = None;
    while !input.is_exhausted() {
        let next = input.expect_ident().ok()?;
        let next = if next.eq_ignore_ascii_case("and") { "and" } else if next.eq_ignore_ascii_case("or") { "or" } else { return None };
        // One list does not have `and` and `or`.
        if word.is_some_and(|w| w != next) {
            return None;
        }
        word = Some(next);
        let (node, t) = in_parens(input, leaf, state, depth)?;
        list.extend(node);
        // The text grows in its place: a copy for each part makes the time quadratic.
        text.extend([" ", next, " ", &t]);
    }
    let node = match word {
        None => list.pop(),
        Some("and") => Some(Node::All(list)),
        Some(_) => Some(Node::Any(list)),
    };
    Some((node, text))
}

/// One part of a condition: a condition or a feature in parentheses, or `style()`. Other text in parentheses is valid, and
/// the engine does not know its answer (`State::unknown`).
fn in_parens(input: &mut Parser, leaf: Leaf, state: &mut State, depth: usize) -> Option<Parsed> {
    if depth > super::MAX_NESTING || crate::guard::stack_low() {
        return None;
    }
    input.skip_whitespace();
    let start = input.position();
    let style = match input.next().ok()? {
        Token::ParenthesisBlock => false,
        Token::Function(name) if leaf == Leaf::Size && name.eq_ignore_ascii_case("style") => true,
        Token::Function(_) => {
            let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| { while i.next().is_ok() {} Ok(()) });
            state.unknown = true;
            return Some((None, input.slice_from(start).to_string()));
        }
        _ => return None,
    };
    let leaf = if style { Leaf::Style } else { leaf };
    let result: Result<Parsed, ParseError<()>> = input.parse_nested_block(|i| {
        let at = i.state();
        let nested = match i.next() {
            Ok(Token::ParenthesisBlock | Token::Function(_)) => true,
            Ok(Token::Ident(word)) => word.eq_ignore_ascii_case("not"),
            _ => false,
        };
        i.reset(&at);
        // `(calc(1px) < width)` starts with a function too.
        let mut parsed = None;
        if nested {
            let mut own = State::default();
            parsed = condition(i, leaf, &mut own, depth + 1).filter(|_| i.is_exhausted() && !own.unknown);
            match &parsed {
                Some(_) => state.needs = state.needs.with(own.needs),
                None => i.reset(&at),
            }
        }
        parsed = parsed.or_else(|| if leaf == Leaf::Style { style_feature(i) } else { size_feature(i, &mut state.needs) });
        parsed.ok_or_else(|| i.new_custom_error(()))
    });
    Some(match result {
        Ok((node, text)) if style => (node, format!("style({text})")),
        Ok((node, text)) => (node, format!("({text})")),
        Err(_) => {
            state.unknown = true;
            (None, input.slice_from(start).to_string())
        }
    })
}

impl Needs {
    fn with(self, o: Needs) -> Needs {
        Needs { width: self.width || o.width, height: self.height || o.height, inline: self.inline || o.inline, block: self.block || o.block }
    }
}

fn cmp_text(cmp: Cmp) -> &'static str {
    match cmp {
        Cmp::Min => ">=",
        Cmp::Max => "<=",
        Cmp::Eq => "=",
        Cmp::Lt => "<",
        Cmp::Gt => ">",
    }
}

/// True if the two comparisons of `a < x < b` have one direction.
fn one_way(a: Cmp, b: Cmp) -> bool {
    let up = |c| matches!(c, Cmp::Lt | Cmp::Max);
    let down = |c| matches!(c, Cmp::Gt | Cmp::Min);
    (up(a) && up(b)) || (down(a) && down(b))
}

/// The limit of a feature: a length, or a ratio.
enum Limit {
    Length(Len),
    Ratio(f32, f32),
}

/// Parses a limit. A number is a ratio, and zero is also a length.
fn limit(input: &mut Parser, ratio: bool) -> Option<(Limit, String)> {
    if ratio {
        let a = parse_number(input).ok().filter(|v| *v >= 0.0)?;
        let b = if input.try_parse(|i| i.expect_delim('/')).is_ok() { parse_number(input).ok().filter(|v| *v >= 0.0)? } else { 1.0 };
        return Some((Limit::Ratio(a, b), format!("{} / {}", number(a), number(b))));
    }
    input.skip_whitespace();
    let start = input.position();
    let len = parse_len(input, false).ok()?;
    let text = match &len {
        Len::Calc(_) => {
            let source = input.slice_from(start);
            let mut i = ParserInput::new(source);
            super::math::text(&mut Parser::new(&mut i)).unwrap_or_else(|| source.to_string())
        }
        len => len_text(len),
    };
    Some((Limit::Length(len), text))
}

/// The names of the features, with the size that each one reads. `None`: the feature reads the two sizes.
fn feature_name(name: &str) -> Option<(&'static str, Option<Name>)> {
    const NAMES: [(&str, Option<Name>); 6] = [
        ("width", Some(Name::Width)),
        ("height", Some(Name::Height)),
        ("inline-size", Some(Name::Inline)),
        ("block-size", Some(Name::Block)),
        ("aspect-ratio", None),
        ("orientation", None),
    ];
    NAMES.into_iter().find(|(n, _)| name.eq_ignore_ascii_case(n))
}

/// Parses a size feature: `width`, `min-width: 1px`, `width > 1px`, `1px < width < 2px`.
fn size_feature(input: &mut Parser, needs: &mut Needs) -> Option<Parsed> {
    let make = |name: Option<Name>, limit: Option<(Cmp, Limit)>| -> Option<Node> {
        Some(Node::Size(match (name, limit) {
            (Some(n), None) => Feature::Length(n, None),
            (Some(n), Some((cmp, Limit::Length(l)))) => Feature::Length(n, Some((cmp, l))),
            (None, None) => Feature::Ratio(None),
            (None, Some((cmp, Limit::Ratio(a, b)))) => Feature::Ratio(Some((cmp, a, b))),
            _ => return None,
        }))
    };
    let start = input.state();
    let (node, text, name) = if let Ok(ident) = input.try_parse(|i| i.expect_ident().map(|s| s.to_ascii_lowercase())) {
        let (prefix, base) = match &ident {
            s if s.starts_with("min-") => (Some(Cmp::Min), &s[4..]),
            s if s.starts_with("max-") => (Some(Cmp::Max), &s[4..]),
            s => (None, s.as_str()),
        };
        let (text, name) = feature_name(base)?;
        let is_orientation = text == "orientation";
        if input.is_exhausted() {
            if prefix.is_some() {
                return None;
            }
            let node = if is_orientation { Node::Size(Feature::Orientation(None)) } else { make(name, None)? };
            (node, text.to_string(), name)
        } else if input.try_parse(|i| i.expect_colon()).is_ok() {
            if is_orientation {
                let value = input.expect_ident().ok()?.to_ascii_lowercase();
                if prefix.is_some() || !matches!(value.as_str(), "portrait" | "landscape") {
                    return None;
                }
                (Node::Size(Feature::Orientation(Some(value == "portrait"))), format!("{text}: {value}"), name)
            } else {
                let (v, t) = limit(input, name.is_none())?;
                (make(name, Some((prefix.unwrap_or(Cmp::Eq), v)))?, format!("{ident}: {t}"), name)
            }
        } else {
            if prefix.is_some() || is_orientation {
                return None;
            }
            let cmp = parse_cmp(input).ok()?;
            let (v, t) = limit(input, name.is_none())?;
            (make(name, Some((cmp, v)))?, format!("{text} {} {t}", cmp_text(cmp)), name)
        }
    } else {
        // The value is first. The name after it says if it is a ratio.
        let ranged = |input: &mut Parser, ratio: bool| -> Option<(Node, String, Option<Name>)> {
            let (a, at) = limit(input, ratio)?;
            let first = parse_cmp(input).ok()?;
            let (text, name) = feature_name(input.expect_ident().ok()?)?;
            if text == "orientation" || ratio != name.is_none() {
                return None;
            }
            let node = make(name, Some((first.flip(), a)))?;
            let out = format!("{at} {} {text}", cmp_text(first));
            if input.is_exhausted() {
                return Some((node, out, name));
            }
            let second = parse_cmp(input).ok().filter(|s| one_way(first, *s))?;
            let (b, bt) = limit(input, ratio)?;
            Some((Node::All(vec![node, make(name, Some((second, b)))?]), format!("{out} {} {bt}", cmp_text(second)), name))
        };
        match ranged(input, false) {
            Some(r) => r,
            None => {
                input.reset(&start);
                ranged(input, true)?
            }
        }
    };
    if !input.is_exhausted() {
        return None;
    }
    match name {
        Some(Name::Width) => needs.width = true,
        Some(Name::Height) => needs.height = true,
        Some(Name::Inline) => needs.inline = true,
        Some(Name::Block) => needs.block = true,
        None => (needs.inline, needs.block) = (true, true),
    }
    Some((Some(node), text))
}

/// Parses a feature of `style()`: `--x`, `--x: value`, `--x > 1px`, `1 < --x < 2`. The engine answers only for the custom
/// properties.
fn style_feature(input: &mut Parser) -> Option<Parsed> {
    let start = input.state();
    if let Ok(name) = input.try_parse(|i| i.expect_ident().map(|s| s.to_string())) {
        let custom = name.starts_with("--") && name.len() > 2;
        let mut text = String::new();
        let _ = cssparser::serialize_identifier(&name, &mut text);
        if input.is_exhausted() {
            return custom.then_some((Some(Node::Custom(name, None)), text));
        }
        if input.try_parse(|i| i.expect_colon()).is_ok() {
            let value = rest(input)?;
            // A value with a bad reference has an unknown result.
            let node = VarText::new(&value).map(|v| Node::Custom(name, Some(v)));
            return custom.then(|| (node, if value.is_empty() { format!("{text}:") } else { format!("{text}: {value}") }));
        }
        input.reset(&start);
    }
    // A range: the values are between the comparisons.
    let mut sides: Vec<String> = Vec::new();
    let mut cmps: Vec<Cmp> = Vec::new();
    input.skip_whitespace();
    let mut from = input.position();
    loop {
        let state = input.state();
        match input.next() {
            Err(_) => {
                sides.push(input.slice_from(from).trim_ascii().to_string());
                break;
            }
            Ok(Token::Delim('<' | '>' | '=')) => {
                let side = input.slice_from(from);
                sides.push(side[..side.len() - 1].trim_ascii().to_string());
                input.reset(&state);
                cmps.push(parse_cmp(input).ok()?);
                from = input.position();
            }
            Ok(Token::Semicolon | Token::Delim('!')) => return None,
            Ok(_) => {}
        }
    }
    if sides.iter().any(String::is_empty) || sides.len() != cmps.len() + 1 {
        return None;
    }
    if !matches!(cmps.as_slice(), [_]) && !matches!(cmps.as_slice(), [a, b] if one_way(*a, *b)) {
        return None;
    }
    let texts: Option<Vec<VarText>> = sides.iter().map(|side| VarText::new(side)).collect();
    let node = texts.map(|texts| {
        let mut ranges = cmps.iter().zip(texts.windows(2)).map(|(c, pair)| Node::Range(*c, pair[0].clone(), pair[1].clone())).collect::<Vec<_>>();
        if ranges.len() == 1 { ranges.remove(0) } else { Node::All(ranges) }
    });
    let mut text = sides[0].clone();
    for (c, side) in cmps.iter().zip(&sides[1..]) {
        text = format!("{text} {} {side}", cmp_text(*c));
    }
    Some((node, text))
}

/// The value of a declaration in `style()`, without `!important`.
fn rest(input: &mut Parser) -> Option<String> {
    input.skip_whitespace();
    let start = input.position();
    loop {
        match input.next() {
            // The position after a function is known only now: the parser jumps over its block at the next token.
            Err(_) => return Some(input.slice_from(start).trim_ascii().to_string()),
            Ok(Token::Delim('!')) => {
                let value = input.slice_from(start);
                input.expect_ident_matching("important").ok()?;
                input.expect_exhausted().ok()?;
                return Some(value[..value.len() - 1].trim_ascii().to_string());
            }
            Ok(Token::Semicolon | Token::BadString(_) | Token::BadUrl(_) | Token::CloseParenthesis | Token::CloseSquareBracket | Token::CloseCurlyBracket) => return None,
            Ok(_) => {}
        }
    }
}

// ---- The answers ----

impl Node {
    /// Gives `f` each node.
    fn walk<'t>(&'t self, f: &mut dyn FnMut(&'t Node)) {
        f(self);
        match self {
            Node::Size(_) | Node::Custom(..) | Node::Range(..) => {}
            Node::Not(n) => n.walk(f),
            Node::All(list) | Node::Any(list) => list.iter().for_each(|n| n.walk(f)),
        }
    }

    /// The nesting has the limit `MAX_NESTING`.
    fn eval(&self, s: &Subject) -> bool {
        match self {
            Node::Size(f) => s.size.is_some_and(|size| f.eval(s, size)),
            Node::Custom(name, value) => s.custom(name, value.as_ref()),
            Node::Range(cmp, a, b) => match (s.magnitude(a), s.magnitude(b)) {
                // A zero without a unit is a number and a length.
                (Some((ta, a)), Some((tb, b))) => (ta == tb || matches!((ta, tb), ("0", "" | "px") | ("" | "px", "0"))) && cmp.eval(a, b),
                _ => false,
            },
            Node::Not(n) => !n.eval(s),
            Node::All(list) => list.iter().all(|n| n.eval(s)),
            Node::Any(list) => list.iter().any(|n| n.eval(s)),
        }
    }
}

impl Feature {
    fn eval(&self, s: &Subject, size: Size) -> bool {
        match self {
            Feature::Length(name, limit) => {
                let v = match (name, s.vertical) {
                    (Name::Width, _) | (Name::Inline, false) | (Name::Block, true) => size.width,
                    _ => size.height,
                };
                match limit {
                    Some((cmp, len)) => cmp.eval(v, snap(len.to_px(&s.ctx, 0.0))),
                    None => v != 0.0,
                }
            }
            Feature::Ratio(Some((cmp, a, b))) => cmp.eval(size.width * b, size.height * a),
            Feature::Ratio(None) => size.width != 0.0 && size.height != 0.0,
            Feature::Orientation(Some(portrait)) => (size.height >= size.width) == *portrait,
            Feature::Orientation(None) => true,
        }
    }
}

impl Subject<'_> {
    /// The value of a text in a query: the text with the values of its `var()`.
    fn substitute(&self, text: &VarText) -> Option<Text> {
        if let Some(value) = self.texts.and_then(|t| t.get(&std::ptr::from_ref(text))) {
            return value.clone();
        }
        let none = CustomMap::new();
        let env = Env { facts: self.facts, registry: self.registry, ctx: &self.ctx, parent: self.parent.unwrap_or(&none), units: true, calls: Cell::new(0), locals: Cell::new(0) };
        substitute_for_parser(text, self.custom, &env)
    }

    fn custom(&self, name: &str, value: Option<&VarText>) -> bool {
        let own = self.custom.get(name).map(|v| without_marks(v));
        let own = own.as_deref().map(|v| v.trim_ascii());
        let registered = self.registry.get(name);
        let initial = || registered.and_then(|r| r.initial.clone());
        let Some(value) = value else {
            return own.is_some() && (registered.is_none() || own != initial().as_deref());
        };
        let is = |k: &str| value.eq_ignore_ascii_case(k);
        let inherited = || self.parent.map_or_else(initial, |p| p.get(name).cloned());
        let wanted = if is("initial") {
            initial()
        } else if is("inherit") {
            inherited()
        } else if is("unset") || is("revert") || is("revert-layer") {
            if registered.is_some_and(|r| !r.def.inherits) { initial() } else { inherited() }
        } else {
            let text = self.substitute(value);
            match text.and_then(|t| if self.registry.has_syntax(name) { registered?.def.compute(&t, &self.ctx).map(Text::from) } else { Some(t) }) {
                Some(t) => Some(t),
                None => return false,
            }
        };
        let wanted = wanted.as_deref().map(without_marks);
        own == wanted.as_deref().map(|v| v.trim_ascii())
    }

    /// The number and the type of a side of a range. The type of a zero without a unit is "0". A name of a custom property is the value of that property.
    fn magnitude(&self, side: &VarText) -> Option<(&'static str, f32)> {
        thread_local! {
            static NUMBERS: Option<Syntax> = Syntax::parse("<number> | <length> | <percentage> | <angle> | <time> | <resolution>");
        }
        let text = if side.starts_with("--") {
            // The parser reads the text for each container, as it reads the text of `substitute`.
            let text = self.custom.get(&**side).filter(|t| t.len() <= meter::text_room())?.clone();
            meter::text(text.len());
            text
        } else {
            self.substitute(side)?
        };
        let (unit, value) = NUMBERS.with(|s| s.as_ref()?.value(&text, &self.ctx))?.magnitude()?;
        Some((if unit.is_empty() && value == 0.0 && !text.trim_ascii_end().ends_with(')') { "0" } else { unit }, value))
    }
}

// ---- The sizes ----

/// What the cascade and the layout of one document know about its containers.
#[derive(Default)]
pub(crate) struct Containers {
    /// The elements with a `container-type`, and the size of the content box that the styles of their descendants read.
    /// `None`: the element has no box with size containment, or it had no layout.
    sizes: HashMap<NodeId, Option<Size>>,
    /// The elements whose style, or the style of a pseudo-element of them, reads the size of a container.
    readers: HashSet<NodeId>,
    /// `sizes` has the sizes of the last layout.
    current: bool,
    /// A style reads the metrics of a font (`ex`, `cap`): a font that arrives changes the styles.
    pub(crate) reads_fonts: Cell<bool>,
}

impl Containers {
    /// Starts a pass for the full document: the pass finds the readers again. The sizes of the last layout stay: most
    /// passes give the containers the same sizes.
    pub(crate) fn begin_full(&mut self) {
        self.readers.clear();
        self.reads_fonts.set(false);
    }

    /// True if no style reads a size that is not the size of the last layout.
    pub(crate) fn is_current(&self) -> bool {
        self.current || self.readers.is_empty()
    }

    /// The page made a new layout.
    pub(crate) fn layout_changed(&mut self) {
        self.current = false;
    }

    /// True if the document has no container.
    pub(super) fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    pub(super) fn size(&self, node: NodeId) -> Option<Size> {
        self.sizes.get(&node).copied().flatten()
    }

    /// Records the style of an element.
    pub(super) fn note(&mut self, node: NodeId, container: bool, reads: bool) {
        /// The estimate for an item of the two tables.
        const ITEM: usize = 48;
        if container {
            self.sizes.entry(node).or_insert_with(|| {
                crate::layout::meter::add(ITEM);
                None
            });
        } else if !self.sizes.is_empty() {
            self.sizes.remove(&node);
        }
        if reads {
            if self.readers.insert(node) {
                crate::layout::meter::add(ITEM);
            }
        } else if !self.readers.is_empty() {
            self.readers.remove(&node);
        }
    }

    /// Reads the sizes of the containers from the fragment tree. Returns the elements that read a size that changed.
    pub(crate) fn update(&mut self, dom: &Dom, root: &Fragment) -> Vec<NodeId> {
        self.current = true;
        // The tables are not roots of the collector: they can have all elements of the document. An identity that another
        // element has now costs at most one style, because `note` writes the two tables for each new style.
        self.sizes.retain(|n, _| crate::dom::is_live(dom, *n));
        self.readers.retain(|n| crate::dom::is_live(dom, *n));
        if self.readers.is_empty() || self.sizes.is_empty() {
            return Vec::new();
        }
        let mut found: HashMap<NodeId, Size> = HashMap::new();
        // A list of work, not recursion: the tree can be deep.
        let mut work = vec![root];
        while let Some(f) = work.pop() {
            if let Some(b) = f.as_box() {
                if let Some(n) = b.node.filter(|n| !b.inline && self.sizes.contains_key(n) && contains(&b.style)) {
                    // The queries and the units read lengths without the zoom of the container, as in Chrome.
                    let zoom = b.style.used_zoom();
                    let width = (f.rect.width - b.border.horizontal() - b.padding.horizontal()) / zoom;
                    let height = (f.rect.height - b.border.vertical() - b.padding.vertical()) / zoom;
                    found.entry(n).or_insert(Size::new(snap(width.max(0.0)), snap(height.max(0.0))));
                }
            }
            work.extend(&f.children);
        }
        let mut changed: HashMap<NodeId, bool> = HashMap::new();
        for (n, size) in &mut self.sizes {
            let new = found.get(n).copied();
            if *size != new {
                // Only the inline size of a container with `container-type: inline-size` has an effect.
                let same = match (dom.style(*n), *size, new) {
                    (Some(s), Some(a), Some(b)) if s.container_type == ContainerType::InlineSize => {
                        if is_vertical(s) { a.height == b.height } else { a.width == b.width }
                    }
                    _ => false,
                };
                *size = new;
                if !same {
                    changed.insert(*n, true);
                }
            }
        }
        if changed.is_empty() {
            return Vec::new();
        }
        // `changed` has the answer for each ancestor that a reader before found: each element is read one time.
        let mut out = Vec::new();
        for &reader in &self.readers {
            let mut path = Vec::new();
            // The pseudo-elements of a container read its size.
            let mut at = Some(reader);
            let hit = loop {
                let Some(n) = at else { break false };
                if let Some(hit) = changed.get(&n) {
                    break *hit;
                }
                path.push(n);
                at = dom.flat_parent_element(n);
            };
            for n in path {
                changed.insert(n, hit);
            }
            if hit {
                out.push(reader);
            }
        }
        out
    }
}

/// The sizes of the containers have a precision of 1/64 pixel, so that the sum of some fractions does not make a new size.
fn snap(v: f32) -> f32 {
    (v * 64.0).round() / 64.0
}

fn is_vertical(style: &ComputedStyle) -> bool {
    crate::writing::Mode::of(style.writing_mode).is_vertical()
}

/// True if the box of an element with this style has the size containment of its `container-type`: the box of a table, the
/// parts of a table, and an inline box have none (`ComputedStyle::containment`).
pub(crate) fn contains(style: &ComputedStyle) -> bool {
    style.container_type != ContainerType::Normal && style.containment(style.display.is_inline_box()).has(Contain::SIZE | Contain::INLINE_SIZE)
}
