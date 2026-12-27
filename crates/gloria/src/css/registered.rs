//! Registered custom properties (CSS Properties and Values API 1): `@property` and `CSS.registerProperty`.
//!
//! A registered custom property has a syntax. Its computed value is a value of that syntax, so `--x: 2em` of an
//! element with a font size of 16px is `32px` for the element and for its descendants. The style keeps the computed
//! value as text, as it keeps the value of each custom property: `var()` puts text into a declaration, and the text of a
//! computed value parses again. The animator parses the text to find the values between two values.

use crate::count::{Deep, Kept, Text};
use crate::layout::meter::BLOCK;
use super::serialize::{lp, normal_names, number};
use super::sheet::MediaList;
use super::vars::CustomMap;
use super::values::{parse_angle, parse_color, parse_integer, parse_len, parse_number, parse_number_or_percent, parse_percentage, parse_time, CssColor, Ctx, LP};
use crate::geom::Color;
use cssparser::{ParseError, Parser, ParserInput, Token};
use std::collections::HashMap;
use std::rc::Rc;

/// The largest number of `@property` rules that the engine keeps for one sheet, and of the properties that the scripts
/// of one document register.
pub const MAX_PROPERTY_RULES: usize = 4096;

/// The largest number of items of a value that is a list. A longer list is not valid.
const MAX_ITEMS: usize = 16384;

/// The work for one byte of a value that the parser of a syntax reads, in bytes of plain text.
const PARSE_WORK: usize = 16;

/// A data type of a syntax. The names are case-sensitive.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Type {
    Length,
    Number,
    Percentage,
    LengthPercentage,
    Color,
    Image,
    Url,
    Integer,
    Angle,
    Time,
    Resolution,
    TransformFunction,
    TransformList,
    CustomIdent,
    Str,
}

const TYPES: &[(&str, Type)] = &[
    ("length", Type::Length),
    ("number", Type::Number),
    ("percentage", Type::Percentage),
    ("length-percentage", Type::LengthPercentage),
    ("color", Type::Color),
    ("image", Type::Image),
    ("url", Type::Url),
    ("integer", Type::Integer),
    ("angle", Type::Angle),
    ("time", Type::Time),
    ("resolution", Type::Resolution),
    ("transform-function", Type::TransformFunction),
    ("transform-list", Type::TransformList),
    ("custom-ident", Type::CustomIdent),
    ("string", Type::Str),
];

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Type(Type),
    Ident(String),
}

/// How many values a component of a syntax takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Count {
    One,
    /// `+`: a list with white space.
    Spaces,
    /// `#`: a list with commas.
    Commas,
}

/// The syntax of a registered custom property: the alternatives, or `None` for `*`.
#[derive(Clone, Debug, PartialEq)]
pub struct Syntax(Option<Vec<(Part, Count)>>);

impl Deep for Syntax {
    fn deep(&self) -> usize {
        self.0.as_ref().map_or(0, |list| {
            let names: usize = list.iter().map(|(part, _)| if let Part::Ident(name) = part { name.deep() } else { 0 }).sum();
            list.capacity() * std::mem::size_of::<(Part, Count)>() + BLOCK + names
        })
    }
}

impl Syntax {
    /// The syntax `*`.
    pub(super) const ANY: Syntax = Syntax(None);

    pub(super) fn is_any(&self) -> bool {
        self.0.is_none()
    }

    /// True if the syntax has one component, which is a type.
    pub(super) fn is_one_component(&self) -> bool {
        matches!(self.0.as_deref(), Some([(Part::Type(_), _)]))
    }

    /// True if a value can be a `url()`.
    pub(super) fn has_url(&self) -> bool {
        self.0.as_ref().is_some_and(|list| list.iter().any(|(part, _)| *part == Part::Type(Type::Url)))
    }

    /// Parses a syntax string (section 5.4). `None`: the string is not a syntax.
    pub fn parse(text: &str) -> Option<Syntax> {
        let text = text.trim_ascii();
        if text == "*" {
            return Some(Syntax(None));
        }
        if !super::bytes::syntax_fits(text) {
            return None;
        }
        text.split('|').map(|part| Self::component(part.trim_ascii())).collect::<Option<Vec<_>>>().map(|list| Syntax(Some(list)))
    }

    fn component(text: &str) -> Option<(Part, Count)> {
        let (name, count) = match text.as_bytes().last()? {
            b'+' => (&text[..text.len() - 1], Count::Spaces),
            b'#' => (&text[..text.len() - 1], Count::Commas),
            _ => (text, Count::One),
        };
        if let Some(name) = name.strip_prefix('<') {
            let name = name.strip_suffix('>')?;
            let ty = TYPES.iter().find(|(n, _)| *n == name)?.1;
            // The transform list is a list.
            return (ty != Type::TransformList || count == Count::One).then_some((Part::Type(ty), count));
        }
        let mut input = ParserInput::new(name);
        let mut input = Parser::new(&mut input);
        let ident = custom_ident(&mut input)?;
        (input.is_exhausted() && name.trim_ascii_end().len() == name.len()).then_some((Part::Ident(ident), count))
    }

    /// Parses a value for an element. `None`: the value is not valid, or the syntax is `*`.
    pub(crate) fn value(&self, text: &str, ctx: &Ctx) -> Option<Value> {
        if super::nests_too_deep(text) {
            return None;
        }
        self.0.as_ref()?.iter().find_map(|(part, count)| {
            let transforms = *part == Part::Type(Type::TransformList);
            let kind = match count {
                _ if transforms => Kind::Transforms,
                Count::Commas => Kind::Commas,
                _ => Kind::Spaces,
            };
            let mut input = ParserInput::new(text);
            let mut input = Parser::new(&mut input);
            if transforms && input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
                return input.is_exhausted().then_some(Value { items: Vec::new(), kind });
            }
            let mut items = vec![item(part, &mut input, ctx)?];
            while !input.is_exhausted() {
                match count {
                    // A transform list is one component with its own list.
                    Count::One if !transforms => return None,
                    Count::Commas => input.expect_comma().ok()?,
                    _ => {}
                }
                if items.len() == MAX_ITEMS {
                    return None;
                }
                items.push(item(part, &mut input, ctx)?);
            }
            Some(Value { items, kind })
        })
    }
}

/// A `<custom-ident>` without the CSS-wide keywords and `default`.
fn custom_ident(input: &mut Parser) -> Option<String> {
    let ident = input.expect_ident().ok()?.to_string();
    let reserved = ["initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|k| ident.eq_ignore_ascii_case(k));
    (!reserved).then_some(ident)
}

/// The unit of a number in a computed value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    None,
    Percent,
    Deg,
    Second,
    Dppx,
}

/// One computed value of a data type.
#[derive(Clone, Debug, PartialEq)]
enum Item {
    Length(LP),
    Num(f32, Unit),
    Integer(i32),
    /// A color, and its text.
    Color(CssColor, String),
    /// A transform function with its arguments.
    Function(&'static str, Vec<Item>),
    /// A value without values between it and another one.
    Text(String),
}

/// The computed value of a registered custom property.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Value {
    items: Vec<Item>,
    kind: Kind,
}

/// The kind of the list of a value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Spaces,
    Commas,
    /// A transform list: an empty list is `none`.
    Transforms,
}

/// The names of the transform functions, as a computed value writes them.
const TRANSFORMS: [&str; 21] = [
    "matrix", "matrix3d", "translate", "translateX", "translateY", "translateZ", "translate3d", "scale", "scaleX", "scaleY", "scaleZ", "scale3d",
    "rotate", "rotateX", "rotateY", "rotateZ", "rotate3d", "skew", "skewX", "skewY", "perspective",
];

fn item(part: &Part, input: &mut Parser, ctx: &Ctx) -> Option<Item> {
    let ty = match part {
        Part::Ident(name) => {
            let ident = input.expect_ident().ok()?;
            return (**ident == **name).then(|| Item::Text(identifier(name)));
        }
        Part::Type(ty) => *ty,
    };
    input.skip_whitespace();
    let start = input.position();
    Some(match ty {
        Type::Length => Item::Length(parse_len(input, false).ok()?.to_lp(ctx)),
        Type::LengthPercentage => Item::Length(parse_len(input, true).ok()?.to_lp(ctx)),
        Type::Number => Item::Num(parse_number(input).ok()?, Unit::None),
        Type::Percentage => Item::Num(parse_percentage(input).ok()?, Unit::Percent),
        Type::Integer => Item::Integer(parse_integer(input, i32::MIN).ok()?),
        Type::Angle => {
            // A number without a unit is not an angle here.
            if input.try_parse(|i| i.expect_number()).is_ok() {
                return None;
            }
            Item::Num(parse_angle(input).ok()?, Unit::Deg)
        }
        Type::Time => Item::Num(parse_time(input, f32::MIN).ok()? / 1000.0, Unit::Second),
        Type::Resolution => match input.next().ok()? {
            Token::Dimension { value, unit, .. } => Item::Num(super::sheet::dppx(*value, unit)?, Unit::Dppx),
            _ => return None,
        },
        Type::Color => {
            // The system colors and `light-dark()` have the values of the color scheme.
            let color = parse_color(input).ok()?.in_scheme(ctx.dark);
            let text = match &color {
                CssColor::Rgba(c) => super::color::legacy_text(*c),
                CssColor::Abs(c) => c.text(),
                CssColor::Current => "currentcolor".to_string(),
                _ => normal_names(input.slice_from(start)),
            };
            Item::Color(color, text)
        }
        Type::Url => {
            let url = input.expect_url().ok()?;
            let mut text = "url(".to_string();
            cssparser::serialize_string(&url, &mut text).ok()?;
            text.push(')');
            Item::Text(text)
        }
        Type::Image => {
            let function = matches!(input.next().ok()?.clone(), Token::Function(_));
            if function {
                skip_block(input);
            }
            let text = input.slice_from(start);
            valid("list-style-image", text).then(|| Item::Text(normal_names(text))).filter(|_| !text.trim_ascii().eq_ignore_ascii_case("none"))?
        }
        Type::CustomIdent => Item::Text(identifier(&custom_ident(input)?)),
        Type::Str => {
            let mut text = String::new();
            cssparser::serialize_string(input.expect_string().ok()?, &mut text).ok()?;
            Item::Text(text)
        }
        Type::TransformFunction | Type::TransformList => {
            let Token::Function(name) = input.next().ok()?.clone() else { return None };
            let name = *TRANSFORMS.iter().find(|n| n.eq_ignore_ascii_case(&name))?;
            let args: Result<Vec<Item>, ParseError<()>> = input.parse_nested_block(|i| {
                let mut args = Vec::new();
                while !i.is_exhausted() {
                    if !args.is_empty() {
                        i.expect_comma()?;
                    }
                    let place = args.len();
                    args.push(transform_argument(name, place, i, ctx).ok_or_else(|| i.new_custom_error(()))?);
                }
                Ok(args)
            });
            let args = args.ok()?;
            if !valid("transform", input.slice_from(start)) {
                return None;
            }
            Item::Function(name, args)
        }
    })
}

fn transform_argument(name: &str, place: usize, input: &mut Parser, ctx: &Ctx) -> Option<Item> {
    if name.starts_with("translate") || name == "perspective" {
        return match input.try_parse(|i| i.expect_ident().map(|s| identifier(s))) {
            Ok(word) => Some(Item::Text(word)),
            Err(_) => Some(Item::Length(parse_len(input, true).ok()?.to_lp(ctx))),
        };
    }
    if name.starts_with("skew") || (name.starts_with("rotate") && (name != "rotate3d" || place == 3)) {
        return Some(Item::Num(parse_angle(input).ok()?, Unit::Deg));
    }
    Some(Item::Num(parse_number_or_percent(input).ok()?, Unit::None))
}

fn skip_block(input: &mut Parser) {
    let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
        while i.next().is_ok() {}
        Ok(())
    });
}

/// True if a property takes the text.
fn valid(property: &str, text: &str) -> bool {
    super::properties::parse_property_text(property, text, &mut Vec::new()).is_ok()
}

fn identifier(name: &str) -> String {
    let mut out = String::new();
    let _ = cssparser::serialize_identifier(name, &mut out);
    out
}

impl Item {
    fn text(&self) -> String {
        match self {
            Item::Length(l) => lp(l),
            Item::Num(v, unit) => match unit {
                Unit::None => number(*v),
                Unit::Percent => format!("{}%", number((f64::from(*v) * 1.0e6).round() as f32 / 1.0e4)),
                Unit::Deg => format!("{}deg", number(*v)),
                Unit::Second => format!("{}s", number(*v)),
                Unit::Dppx => format!("{}dppx", number(*v)),
            },
            Item::Integer(v) => v.to_string(),
            Item::Color(_, text) | Item::Text(text) => text.clone(),
            Item::Function(name, args) => format!("{name}({})", args.iter().map(Item::text).collect::<Vec<_>>().join(", ")),
        }
    }

    /// The value between two values, or `None` if they have none.
    fn mix(&self, other: &Item, t: f32) -> Option<Item> {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Some(match (self, other) {
            (Item::Length(a), Item::Length(b)) => Item::Length(crate::animate::lp_mix(a, b, t)?),
            (Item::Num(a, x), Item::Num(b, y)) if x == y => Item::Num(lerp(*a, *b), *x),
            (Item::Integer(a), Item::Integer(b)) => Item::Integer((f64::from(*a) + (f64::from(*b) - f64::from(*a)) * f64::from(t) + 0.5).floor() as i32),
            (Item::Color(a, _), Item::Color(b, _)) => color(crate::animate::color_mix(known(a)?, known(b)?, t)),
            (a, b) => a.arguments(b, |a, b| a.mix(b, t))?,
        })
    }

    /// The sum of two values, or `None` if they have none.
    fn add(&self, other: &Item) -> Option<Item> {
        Some(match (self, other) {
            (Item::Length(a), Item::Length(b)) => Item::Length(crate::animate::lp_add(a, b)?),
            (Item::Num(a, x), Item::Num(b, y)) if x == y => Item::Num(a + b, *x),
            (Item::Integer(a), Item::Integer(b)) => Item::Integer(a.saturating_add(*b)),
            (Item::Color(a, _), Item::Color(b, _)) => color(crate::animate::color_add(known(a)?, known(b)?, 1.0)),
            _ => return None,
        })
    }

    /// Two functions with the same name: the function whose arguments `f` makes. Two equal values: the value.
    fn arguments(&self, other: &Item, f: impl Fn(&Item, &Item) -> Option<Item>) -> Option<Item> {
        match (self, other) {
            (Item::Function(name, a), Item::Function(other, b)) if name == other && a.len() == b.len() => {
                Some(Item::Function(name, a.iter().zip(b).map(|(a, b)| f(a, b)).collect::<Option<_>>()?))
            }
            (a, b) => (a == b).then(|| a.clone()),
        }
    }

    /// A transform function that changes nothing, with the name of this function.
    fn identity(&self) -> Option<Item> {
        let Item::Function(name, args) = self else { return None };
        // The axis of `rotate3d()` and the distance of `perspective()` have no such value here.
        let one = match *name {
            "matrix" | "matrix3d" | "rotate3d" | "perspective" => return None,
            name => name.starts_with("scale"),
        };
        let args = args.iter().map(|a| match a {
            Item::Length(_) => Some(Item::Length(LP::ZERO)),
            Item::Num(_, unit) => Some(Item::Num(if one { 1.0 } else { 0.0 }, *unit)),
            _ => None,
        });
        Some(Item::Function(name, args.collect::<Option<_>>()?))
    }
}

/// The sRGB color, or `None` if it needs the color of the element.
fn known(c: &CssColor) -> Option<Color> {
    matches!(c, CssColor::Rgba(_) | CssColor::Abs(_)).then(|| c.resolve(Color::TRANSPARENT))
}

fn color(c: Color) -> Item {
    Item::Color(CssColor::Rgba(c), super::color::legacy_text(c))
}

impl Value {
    /// The number of a value that is one length, number, percentage, angle, time, or resolution, and the name of its type.
    pub(super) fn magnitude(&self) -> Option<(&'static str, f32)> {
        match self.items.as_slice() {
            [Item::Length(l)] if !l.has_percent() => Some(("px", l.px)),
            [Item::Num(v, unit)] => {
                let unit = match unit {
                    Unit::None => "",
                    Unit::Percent => "%",
                    Unit::Deg => "deg",
                    Unit::Second => "s",
                    Unit::Dppx => "dppx",
                };
                Some((unit, *v))
            }
            _ => None,
        }
    }

}

/// The texts of the items are texts of the value that the items come from.
impl crate::count::Deep for Value {
    fn deep(&self) -> usize {
        std::mem::size_of_val(&*self.items) + crate::layout::meter::BLOCK
    }
}

impl Value {

    pub(crate) fn text(&self) -> String {
        if self.items.is_empty() {
            return "none".to_string();
        }
        self.items.iter().map(Item::text).collect::<Vec<_>>().join(if self.kind == Kind::Commas { ", " } else { " " })
    }

    /// The value between two values, or `None` if they have none.
    pub(crate) fn mix(&self, other: &Value, t: f32) -> Option<Value> {
        if self.kind != other.kind {
            return None;
        }
        if self.kind == Kind::Transforms {
            return self.mix_transforms(other, t);
        }
        if self.items.len() != other.items.len() {
            return None;
        }
        let items = self.items.iter().zip(&other.items).map(|(a, b)| a.mix(b, t)).collect::<Option<_>>()?;
        Some(Value { items, kind: self.kind })
    }

    /// Two lists with the same functions have the functions between them, and a shorter list gets functions that change
    /// nothing. Other lists become matrices.
    fn mix_transforms(&self, other: &Value, t: f32) -> Option<Value> {
        let by_matrix = |a: &str, b: &str| {
            let (name, numbers) = crate::animate::transform_text_mix(a, b, t)?;
            Some(Item::Function(name, numbers.into_iter().map(|v| Item::Num(v, Unit::None)).collect()))
        };
        // The numbers of a matrix, the axis of a rotation, and the distance of a perspective do not interpolate one by one.
        let pair = |a: &Item, b: &Item| match (a, b) {
            (Item::Function("rotate3d", x), Item::Function("rotate3d", y)) if x.len() == y.len() && x[..x.len() - 1] == y[..y.len() - 1] => a.mix(b, t),
            (Item::Function(x @ ("matrix" | "matrix3d" | "rotate3d" | "perspective"), _), Item::Function(y, _)) if x == y => by_matrix(&a.text(), &b.text()),
            _ => a.mix(b, t),
        };
        let pairs = || -> Option<Vec<Item>> {
            (0..self.items.len().max(other.items.len()))
                .map(|i| match (self.items.get(i), other.items.get(i)) {
                    (Some(a), Some(b)) => pair(a, b),
                    (Some(a), None) => a.mix(&a.identity()?, t),
                    (None, b) => b?.identity()?.mix(b?, t),
                })
                .collect()
        };
        let items = pairs().or_else(|| Some(vec![by_matrix(&self.text(), &other.text())?]));
        Some(Value { items: items?, kind: self.kind })
    }

    /// The sum of the underlying value and this value (`composite: add`), or `None` if they have none.
    pub(crate) fn add_to(&self, under: &Value) -> Option<Value> {
        if self.kind != under.kind || (self.kind != Kind::Transforms && self.items.len() != under.items.len()) {
            return None;
        }
        let items = if self.kind == Kind::Transforms {
            under.items.iter().chain(&self.items).cloned().collect()
        } else {
            under.items.iter().zip(&self.items).map(|(a, b)| a.add(b)).collect::<Option<_>>()?
        };
        Some(Value { items, kind: self.kind })
    }
}

/// The registration of a custom property.
#[derive(Clone, Debug)]
pub struct Registration {
    pub name: Text,
    /// The syntax as the author wrote it.
    pub syntax_text: String,
    pub syntax: Syntax,
    pub inherits: bool,
    /// The text of the initial value. `None` only with the syntax `*`.
    pub initial: Option<String>,
}

impl Deep for Registration {
    fn deep(&self) -> usize {
        self.syntax_text.deep() + self.syntax.deep() + self.initial.deep()
    }
}

impl Registration {
    /// `None`: the registration is not valid (section 2.4). The initial value must not depend on an element.
    pub fn new(name: &str, syntax_text: &str, inherits: bool, initial: Option<&str>) -> Option<Registration> {
        if name.len() < 3 || !name.starts_with("--") {
            return None;
        }
        let syntax = Syntax::parse(syntax_text)?;
        let initial = initial.map(str::trim_ascii);
        let ok = match (&syntax.0, initial) {
            (None, None) => true,
            (None, Some(text)) => is_independent(text),
            (Some(_), None) => false,
            (Some(_), Some(text)) => is_independent(text) && syntax.value(text, &Ctx::new(16.0, 16.0, 0.0, 0.0)).is_some(),
        };
        ok.then(|| Registration { name: name.into(), syntax_text: syntax_text.to_string(), syntax, inherits, initial: initial.map(str::to_string) })
    }

    /// The registration of an `@property` rule. `None`: the rule registers nothing.
    pub(crate) fn from_descriptors(name: &str, descriptors: &[(String, String)]) -> Option<Registration> {
        let (mut syntax, mut inherits, mut initial) = (None, None, None);
        for (key, value) in descriptors {
            let value = value.trim_ascii();
            match key.as_str() {
                "syntax" => {
                    let mut input = ParserInput::new(value);
                    let mut input = Parser::new(&mut input);
                    if let Some(text) = input.expect_string_cloned().ok().filter(|_| input.is_exhausted()) {
                        syntax = Some(text.to_string());
                    }
                }
                "inherits" if value.eq_ignore_ascii_case("true") => inherits = Some(true),
                "inherits" if value.eq_ignore_ascii_case("false") => inherits = Some(false),
                "initial-value" => initial = Some(value),
                _ => {}
            }
        }
        Registration::new(name, &syntax?, inherits?, initial)
    }

    /// The computed value of a text in which each `var()` has its value. `None`: the text is not valid for the syntax.
    pub(crate) fn compute(&self, text: &str, ctx: &Ctx) -> Option<String> {
        match &self.syntax.0 {
            None => Some(text.trim_ascii().to_string()),
            Some(_) => {
                crate::layout::meter::text(text.len() * PARSE_WORK);
                self.syntax.value(text, ctx).map(|v| v.text())
            }
        }
    }

    /// The text of the rule (`CSSPropertyRule`).
    pub fn css_text(&self) -> String {
        let mut out = format!("@property {} {{ syntax: ", self.name);
        let _ = cssparser::serialize_string(&self.syntax_text, &mut out);
        out.push_str(if self.inherits { "; inherits: true; " } else { "; inherits: false; " });
        if let Some(initial) = &self.initial {
            out.push_str(&format!("initial-value: {initial}; "));
        }
        out.push('}');
        out
    }
}

/// An `@property` rule.
pub struct PropertyRule {
    pub registration: Kept<Registration>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
    /// The cascade layer of the rule, as `StyleRule::layer`.
    pub layer: Option<u32>,
}

impl Deep for PropertyRule {
    fn deep(&self) -> usize {
        self.media.deep()
    }
}

/// The units that depend on the font of the element or of the root element, or on a container.
const FONT_UNITS: [&str; 6] = ["em", "ex", "ch", "cap", "ic", "lh"];
const ROOT_UNITS: [&str; 6] = ["rem", "rex", "rch", "rcap", "ric", "rlh"];

/// True if `f` is true for a token of the text or of a block in it.
fn any_token(input: &mut Parser, f: &dyn Fn(&Token) -> bool) -> bool {
    if crate::guard::stack_low() {
        return true;
    }
    while let Ok(token) = input.next().cloned() {
        if f(&token) {
            return true;
        }
        if matches!(token, Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock) {
            let hit: Result<bool, ParseError<()>> = input.parse_nested_block(|i| Ok(any_token(i, f) && { while i.next().is_ok() {} true }));
            if hit.unwrap_or(true) {
                return true;
            }
        }
    }
    false
}

fn has_token(text: &str, f: &dyn Fn(&Token) -> bool) -> bool {
    let mut input = ParserInput::new(text);
    super::nests_too_deep(text) || any_token(&mut Parser::new(&mut input), f)
}

/// The kinds of units of `unit_kinds`: a unit of the font of the element, a unit of the font of the root element, and a unit
/// of a line height.
pub(super) const FONT: u8 = 1;
pub(super) const ROOT_FONT: u8 = 2;
pub(super) const LINE: u8 = 4;

/// The kinds of the units in a text that depend on a font.
pub(super) fn unit_kinds(text: &str) -> u8 {
    let kinds = std::cell::Cell::new(0);
    let all = has_token(text, &|token| {
        if let Token::Dimension { unit, .. } = token {
            let is = |list: &[&str]| list.iter().any(|u| unit.eq_ignore_ascii_case(u));
            for (kind, list) in [(FONT, &FONT_UNITS[..]), (ROOT_FONT, &ROOT_UNITS), (LINE, &["lh", "rlh"])] {
                if is(list) {
                    kinds.set(kinds.get() | kind);
                }
            }
        }
        false
    });
    if all { FONT | ROOT_FONT | LINE } else { kinds.get() }
}

/// True if a value is computationally independent: no unit and no function in it reads an element.
fn is_independent(text: &str) -> bool {
    !has_token(text, &|token| match token {
        Token::Dimension { unit, .. } => {
            FONT_UNITS.iter().chain(&ROOT_UNITS).any(|u| unit.eq_ignore_ascii_case(u)) || unit.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("cq"))
        }
        Token::Function(name) => super::vars::is_reference(name),
        Token::BadUrl(_) | Token::BadString(_) | Token::CloseParenthesis | Token::CloseSquareBracket | Token::CloseCurlyBracket | Token::Semicolon | Token::Delim('!') => true,
        _ => false,
    })
}

/// A registration in a document.
pub(crate) struct Registered {
    pub(crate) def: Kept<Registration>,
    /// The computed initial value. `None`: the guaranteed-invalid value.
    pub(crate) initial: Option<Text>,
}

/// The registered custom properties of a document.
#[derive(Default)]
pub(crate) struct Registry {
    defs: HashMap<Text, Rc<Registered>>,
    /// The properties that do not inherit.
    own: Vec<Rc<Registered>>,
    /// The custom properties of an element without declarations, whose parent has no custom properties.
    pub(crate) initial: Kept<CustomMap>,
}

impl Deep for Registry {
    fn deep(&self) -> usize {
        self.defs.deep() + self.defs.len() * (2 * std::mem::size_of::<usize>() + std::mem::size_of::<Registered>() + BLOCK) + self.own.deep()
    }
}

impl Registry {
    /// A registration later in the list wins.
    pub(crate) fn new(list: impl Iterator<Item = Kept<Registration>>, ctx: &Ctx) -> Registry {
        let mut defs = HashMap::new();
        for def in list {
            let initial = def.initial.as_ref().and_then(|text| def.compute(text, ctx)).map(Text::from);
            defs.insert(def.name.clone(), Rc::new(Registered { def, initial }));
        }
        let own = defs.values().filter(|r| !r.def.inherits).cloned().collect();
        let initial = defs.values().filter_map(|r| Some((r.def.name.clone(), r.initial.clone()?))).collect();
        Registry { defs, own, initial: Kept::new(initial) }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// True if the property is registered with a syntax that is not `*`.
    pub(crate) fn has_syntax(&self, name: &str) -> bool {
        self.get(name).is_some_and(|r| r.def.syntax.0.is_some())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Rc<Registered>> {
        self.defs.get(name)
    }

    /// Gives the properties that do not inherit their initial values, in a style that has the map of its parent. A map
    /// keeps the result, so the elements with one parent get the same map.
    pub(crate) fn reset_own(&self, custom: &mut Kept<CustomMap>) {
        if self.own.is_empty() || Kept::ptr_eq(custom, &self.initial) {
            return;
        }
        if let Some(known) = custom.child(&self.initial) {
            if let Some(map) = known {
                *custom = map;
            }
            return;
        }
        let from = custom.clone();
        for r in &self.own {
            if custom.get(&*r.def.name) != r.initial.as_ref() {
                custom.edit(|map| {
                    match &r.initial {
                        Some(initial) => map.insert(r.def.name.clone(), initial.clone()),
                        None => map.remove(&*r.def.name),
                    };
                });
            }
        }
        if Kept::ptr_eq(&from, custom) {
            from.set_child(&self.initial, None);
        } else {
            custom.set_child(&self.initial, None);
            from.set_child(&self.initial, Some(custom.clone()));
        }
    }

    /// True if `value` of the property `name` is not the value that a child gets: the property does not inherit, and
    /// the value is not its initial value.
    pub(crate) fn resets(&self, name: &str, value: Option<&Text>) -> bool {
        self.defs.get(name).is_some_and(|r| !r.def.inherits && value != r.initial.as_ref())
    }
}
