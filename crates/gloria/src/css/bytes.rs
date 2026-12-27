//! The bytes that the values of a style sheet own in plain containers (`crate::count::Deep`), and the question if a text
//! can be parsed in the room of the document (docs/browser-design.md, section 9, "The layout limit").
//!
//! The parser of a sheet looks at the limit between two rules and between two declarations. It cannot stop in one list
//! of selectors or in one value. Thus it asks first: the number of the tokens of the text is a measure of the memory that
//! the result needs.

use super::properties::{Decl, Declaration, PValue, Prop, Sv};
use super::select::{Ident, Impl, PseudoClass, PseudoElement};
use super::values::Len;
use crate::count::{self, plain, Deep};
use crate::layout::meter::BLOCK;
use crate::shape::ShapeBox;
use crate::style::{CounterStyle, Ray, Route, ShadowSv};
use cssparser::{Parser, ParserInput, Token};
use selectors::attr::{NamespaceConstraint, ParsedAttrSelectorOperation};
use selectors::parser::{Component, Selector};
use selectors::SelectorList;
use std::collections::HashSet;
use std::mem::size_of;

plain!(Prop, ShapeBox, CounterStyle);

impl Deep for Len {
    fn deep(&self) -> usize {
        if let Len::Calc(c) = self { c.deep() } else { 0 }
    }
}

impl<L: Deep> Deep for Route<L> {
    fn deep(&self) -> usize {
        match self {
            Route::Path(_) => 0,
            Route::Ray(Ray { at, .. }) => at.deep(),
            Route::Shape(form) => form.deep(),
        }
    }
}

impl Deep for ShadowSv {
    fn deep(&self) -> usize {
        self.x.deep() + self.y.deep() + self.blur.deep() + self.spread.deep()
    }
}

impl Deep for Sv {
    fn deep(&self) -> usize {
        match self {
            Sv::Tags(list) => list.deep(),
            Sv::Kw(text) | Sv::Str(text) => text.deep(),
            Sv::Len(l) | Sv::FitContent(l) | Sv::ClipMargin(_, l) => l.deep(),
            Sv::CalcSize(c) => c.deep(),
            Sv::Families(list) => list.deep(),
            Sv::Pair(a, b) => a.deep() + b.deep(),
            Sv::Origin(list) => list.deep(),
            Sv::SizePair(a, b) => a.deep() + b.deep(),
            Sv::Shadows(list) => list.deep(),
            Sv::GapList(list) => list.deep(),
            Sv::Reflect(side, l, image) => side.deep() + l.deep() + image.deep(),
            Sv::IntrinsicSize(_, l) => l.deep(),
            Sv::ClipRect(list) => list.deep(),
            Sv::Transform(list) => list.deep(),
            Sv::Filters(list) => list.deep(),
            Sv::AutoTracks(list) => list.deep(),
            Sv::Content(list) => list.deep(),
            Sv::Counters(list) => list.deep(),
            Sv::Names(list) => list.deep(),
            Sv::Quotes(list) => list.deep(),
            Sv::List(list) => list.deep(),
            Sv::InitialLetter(_)
            | Sv::Alternates(_)
            | Sv::Num(_)
            | Sv::Color(_)
            | Sv::Image(_)
            | Sv::Shape(_)
            | Sv::Shapes(_)
            | Sv::WillChange(_)
            | Sv::CounterStyle(_)
            | Sv::DecorLines(_)
            | Sv::TouchAction(_)
            | Sv::Tracks(_)
            | Sv::Areas(_)
            | Sv::GridLine(_)
            | Sv::AutoFlow(_)
            | Sv::Anchor(_)
            | Sv::Align(_)
            | Sv::Ratio(..)
            | Sv::Oblique(_)
            | Sv::Repeat(..)
            | Sv::Easing(_)
            | Sv::Motion(_)
            | Sv::Route(_)
            | Sv::OffsetRotate(..) => 0,
        }
    }
}

impl Deep for PValue {
    fn deep(&self) -> usize {
        if let PValue::Value(v) = self { v.deep() } else { 0 }
    }
}

impl Deep for Declaration {
    fn deep(&self) -> usize {
        match &self.decl {
            Decl::Longhand(_, v) | Decl::All(v) => v.deep(),
            Decl::Custom(..) => 0,
            // The declarations of a sheet share the text of its URL.
            Decl::WithVar(name, ..) => name.deep(),
        }
    }
}

/// The names of the selectors of a sheet that are in memory: a name longer than `INLINE` is one allocation for all
/// selectors of the thread, and a sheet counts it one time.
pub(super) type Names = HashSet<Ident>;

/// The largest name that `LocalName` keeps in its own 8 bytes.
const INLINE: usize = 7;

/// The bytes of the allocation of a long name: the entry of the table of the crate `string_cache`, and the text.
const NAME: usize = 48 + 2 * BLOCK;

fn name(ident: &Ident, names: &mut Names) -> usize {
    if ident.0.len() <= INLINE || !names.insert(ident.clone()) { 0 } else { ident.0.len() + NAME }
}

/// The header of an allocation of the crate `selectors`: at most the number of the owners, the specificity with the flags,
/// and the length, in four words.
const HEADER: usize = 4 * size_of::<usize>() + BLOCK;

/// The bytes of a list of selectors. An `&` in it is `Component::ParentSelector`: the list of the parent counts in the
/// parent rule.
pub(super) fn list_bytes(list: &SelectorList<Impl>, names: &mut Names) -> usize {
    slice_bytes(list.slice(), names)
}

fn slice_bytes(list: &[Selector<Impl>], names: &mut Names) -> usize {
    // A list with one selector has no allocation of its own.
    let own = if list.len() == 1 { 0 } else { HEADER + std::mem::size_of_val(list) };
    own + list.iter().map(|s| selector_bytes(s, names)).sum::<usize>()
}

fn selector_bytes(selector: &Selector<Impl>, names: &mut Names) -> usize {
    if crate::guard::stack_low() {
        return 0;
    }
    let one = |component: &Component<Impl>| match component {
        Component::LocalName(n) => name(&n.name, names) + name(&n.lower_name, names),
        Component::ID(i) | Component::Class(i) => name(i, names),
        Component::AttributeInNoNamespaceExists { local_name, local_name_lower } => name(local_name, names) + name(local_name_lower, names),
        Component::AttributeInNoNamespace { local_name, value, .. } => name(local_name, names) + value.0.deep(),
        Component::AttributeOther(a) => {
            let value = if let ParsedAttrSelectorOperation::WithValue { value, .. } = &a.operation { value.0.deep() } else { 0 };
            let space = if let Some(NamespaceConstraint::Specific((prefix, _))) = &a.namespace { name(prefix, names) } else { 0 };
            std::mem::size_of_val(&**a) + BLOCK + name(&a.local_name, names) + name(&a.local_name_lower, names) + value + space
        }
        Component::Negation(list) | Component::Is(list) | Component::Where(list) => slice_bytes(list.slice(), names),
        Component::NthOf(nth) => HEADER + size_of::<usize>() + std::mem::size_of_val(nth.selectors()) + nth.selectors().iter().map(|s| selector_bytes(s, names)).sum::<usize>(),
        Component::Has(list) => std::mem::size_of_val(&**list) + BLOCK + list.iter().map(|r| selector_bytes(&r.selector, names)).sum::<usize>(),
        Component::Slotted(s) | Component::Host(Some(s)) => selector_bytes(s, names),
        Component::Part(parts) => std::mem::size_of_val(&**parts) + BLOCK + parts.iter().map(|p| name(p, names)).sum::<usize>(),
        Component::Invalid(text) => size_of::<usize>() + size_of::<String>() + BLOCK + text.len() + BLOCK,
        Component::NonTSPseudoClass(PseudoClass::State(i)) | Component::PseudoElement(PseudoElement::Highlight(i)) => name(i, names),
        Component::NonTSPseudoClass(PseudoClass::Lang(ranges)) => 2 * size_of::<usize>() + BLOCK + std::mem::size_of_val(&**ranges) + ranges.iter().map(|r| r.0.deep()).sum::<usize>(),
        Component::NonTSPseudoClass(PseudoClass::HostContext(list)) => 3 * size_of::<usize>() + BLOCK + slice_bytes(list.0.slice(), names),
        _ => 0,
    };
    HEADER + selector.iter_raw_match_order().map(one).sum::<usize>() + selector.len() * size_of::<Component<Impl>>()
}

/// The bytes of memory that the parser needs at most for one token of a prelude: a list of selectors or of conditions.
pub(super) const PRELUDE_TOKEN: usize = 64;

/// True if the document has room for the result of the parse of a prelude with the text `text`.
pub(super) fn prelude_fits(text: &str) -> bool {
    text.len().saturating_mul(PRELUDE_TOKEN) <= count::room() || {
        let mut input = ParserInput::new(text);
        count::fits(prelude_bytes(&mut Parser::new(&mut input), 0))
    }
}

/// An estimate of the bytes of the result of the parse of a prelude: at most the bytes that it has. A simple selector has
/// at least one name or one `*`, and a list has a block for each item.
fn prelude_bytes(input: &mut Parser, depth: usize) -> usize {
    let mut n = 0;
    if crate::guard::stack_low() {
        return n;
    }
    while let Ok(token) = input.next() {
        let (one, block) = match token {
            Token::Comma => (PRELUDE_TOKEN, false),
            Token::Ident(_) | Token::IDHash(_) | Token::Hash(_) | Token::Delim('*' | '&') => (32, false),
            Token::Function(_) => (32, true),
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => (0, true),
            _ => (0, false),
        };
        n += one;
        // A deeper block is not valid (`MAX_NESTING`).
        if block && depth < super::MAX_NESTING {
            let more: Result<usize, cssparser::ParseError<()>> = input.parse_nested_block(|i| Ok(prelude_bytes(i, depth + 1)));
            n += more.unwrap_or(0);
        }
    }
    n
}

/// Who has the result of the parse of a value.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Owner {
    /// A sheet keeps the value, and it counts.
    Sheet,
    /// The value goes away after the cascade of one element (a `style` attribute). It does not count: a value of its kind
    /// needs no more than the limit of the document.
    Element,
}

/// True if the document has room for the result of the parse of the value `text` of a property.
pub(super) fn value_fits(property: &str, text: &str, owner: Owner) -> bool {
    // Most values are small. No kind of value has more than `MOST` bytes for each byte of its text.
    const MOST: usize = 256;
    let fits = |bytes| if owner == Owner::Sheet { count::fits(bytes) } else { count::fits_alone(bytes) };
    text.len() < 256 || text.len().saturating_mul(MOST) <= count::room() || fits(value_bytes(property, text))
}

/// True if the document has room for the parts of a syntax of a custom property (`<length> | auto`).
pub(super) fn syntax_fits(text: &str) -> bool {
    text.len() < 256 || count::fits(text.bytes().filter(|b| *b == b'|').count().saturating_mul(SYNTAX_PART))
}

/// The bytes of one part of a syntax.
const SYNTAX_PART: usize = 48;

/// An estimate of the bytes of the result of the parse of a value: at most the bytes that it has. The test
/// `the_estimate_of_a_value_is_below_its_memory` of `sheet_memory.rs` compares the two.
pub(crate) fn value_bytes(property: &str, text: &str) -> usize {
    let mut input = ParserInput::new(text);
    let input = &mut Parser::new(&mut input);
    if property.starts_with("--") {
        // The value is a text. Only its functions (`var()`) have a structure.
        return tokens(input, &Costs { token: 0, item: 0, words: None }, In::Value, 0);
    }
    let property = super::properties::canonical_name(property);
    let grid = property.starts_with("grid");
    let item = match property {
        // A shorthand gives a list to each of its longhands.
        "animation" => 560,
        "transition" => 330,
        "background" | "mask" => 700,
        "will-change" | "anchor-name" | "position-try-fallbacks" => 80,
        "background-image" | "mask-image" | "font-family" | "font" | "text-shadow" | "box-shadow" => 32,
        _ => 0,
    };
    // A row of areas in a shorthand has lists of its own for the sizes and the names of its lines.
    let words = grid.then_some(if property == "grid-template-areas" { 0 } else { 128 });
    tokens(input, &Costs { token: if grid { 40 } else { 16 }, item, words }, In::Value, 0)
}

/// The bytes that a value has at least for its parts.
struct Costs {
    /// One token.
    token: usize,
    /// One item of the list of the value.
    item: usize,
    /// The words of a string count, and the string has these bytes too (`grid-template-areas`).
    words: Option<usize>,
}

/// The function whose arguments the parser reads.
#[derive(Clone, Copy, PartialEq)]
enum In {
    /// No function, or a function without a structure of its own.
    Value,
    /// `path()`: its string has the commands.
    Path,
    /// `shape()`: an item is a command.
    Shape,
    /// `var()` and the functions like it: an item is an argument.
    Reference,
}

/// The sum of the bytes of the tokens of a text.
fn tokens(input: &mut Parser, costs: &Costs, place: In, depth: usize) -> usize {
    let mut n = 0usize;
    if crate::guard::stack_low() {
        return n;
    }
    while let Ok(token) = input.next() {
        let (one, block) = match token {
            Token::Comma => (
                match place {
                    In::Shape => 64,
                    In::Reference => 96,
                    _ if depth == 0 => costs.item,
                    _ => 0,
                },
                None,
            ),
            Token::Function(name) if super::vars::is_reference(name) => (128, Some(In::Reference)),
            Token::Function(name) if name.eq_ignore_ascii_case("path") => (costs.token, Some(In::Path)),
            Token::Function(name) if name.eq_ignore_ascii_case("shape") => (costs.token, Some(In::Shape)),
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => (costs.token, Some(In::Value)),
            Token::QuotedString(text) if place == In::Path => (path_commands(text) * 80, None),
            Token::QuotedString(text) if costs.words.is_some() => (text.len().div_ceil(2) * 32 + costs.words.unwrap_or(0), None),
            Token::QuotedString(text) if place == In::Reference => (text.bytes().filter(|b| *b == b'|').count() * SYNTAX_PART, None),
            Token::QuotedString(_) => (costs.token * 4, None),
            Token::UnquotedUrl(_) => (costs.token * 8, None),
            _ => (costs.token, None),
        };
        n += one;
        // A deeper block is not valid (`MAX_NESTING`).
        if let Some(place) = block.filter(|_| depth < super::MAX_NESTING) {
            let more: Result<usize, cssparser::ParseError<()>> = input.parse_nested_block(|i| Ok(tokens(i, costs, place, depth + 1)));
            n += more.unwrap_or(0);
        }
    }
    n
}

/// The number of the commands of a path, at most: a command without a letter has the numbers of the command before it.
fn path_commands(text: &str) -> usize {
    // The numbers of a command, the numbers of the last command until now, and the parts of the last number.
    let (mut arity, mut numbers, mut commands) = (2, 0, 0);
    let (mut number, mut dot, mut last) = (false, false, 0);
    for b in text.bytes() {
        let starts = match b {
            b'0'..=b'9' => !number,
            b'.' => !number || dot,
            b'+' | b'-' => !matches!(last, b'e' | b'E'),
            _ => false,
        };
        match b {
            _ if starts => {
                if numbers % arity == 0 {
                    commands += 1;
                }
                numbers += 1;
                (number, dot) = (true, b == b'.');
            }
            b'0'..=b'9' | b'+' | b'-' => {}
            b'e' | b'E' if number => {}
            b'.' => dot = true,
            _ => {
                number = false;
                if b.is_ascii_alphabetic() {
                    numbers = 0;
                    arity = match b.to_ascii_lowercase() {
                        b'h' | b'v' => 1,
                        b's' | b'q' => 4,
                        b'c' => 6,
                        b'a' => 7,
                        b'z' => {
                            commands += 1;
                            2
                        }
                        _ => 2,
                    };
                }
            }
        }
        last = b;
    }
    commands
}
