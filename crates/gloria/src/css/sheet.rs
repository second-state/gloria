//! Style sheets: rules, at-rules, and media queries.


use crate::count::{self, shared_text, Deep, Kept, Tally};
use crate::layout::meter::BLOCK;
use super::bytes::Owner;
use super::container::ContainerRule;
use super::counter::{CounterStyleRule, Source};
use super::registered::{PropertyRule, Registration};
use super::font_face::FontFaceRule;
use super::properties::{has_var, parse_property, Decl, Declaration, PValue};
use super::nest::{Nest, RuleSelectors, MAX_STYLE_NESTING};
use super::select::{parse_nested_selectors, parse_scope_bounds, parse_scoped_selectors, parse_selectors, supports_selector, Impl};
use super::values::{dimension, parse_ident, parse_len, parse_number, Ctx, Len};
use super::functions::{FunctionRule, Local, Signature};
use super::vars::VarText;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use selectors::parser::ParseRelative;
use selectors::SelectorList;
use crate::host::FontFormats;
use crate::style::{ColorSchemes, Easing};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The numbers that media queries read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Device {
    /// The width of the viewport in CSS pixels.
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
    /// True if the user asked for less motion: `(prefers-reduced-motion: reduce)` matches.
    pub reduced_motion: bool,
    /// The device has a touch screen (`Page::set_touch_points`).
    pub touch: bool,
    /// The color scheme that the user prefers (`prefers-color-scheme`).
    pub color_scheme: ColorScheme,
    pub contrast: Contrast,
    /// The color schemes that `<meta name=color-scheme>` gives the document. No media query reads them: they are
    /// the meaning of `color-scheme: normal`.
    pub schemes: ColorSchemes,
}

/// A color scheme that the user prefers (`Page::set_color_scheme`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

/// The contrast that the user prefers (`Page::set_contrast`): the value of the media feature `prefers-contrast`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contrast {
    #[default]
    NoPreference,
    More,
    Less,
    /// The user selected colors, and their contrast is not more and not less.
    Custom,
}

#[derive(Clone, Debug, PartialEq)]
enum Feature {
    Width(Cmp, f32),
    Height(Cmp, f32),
    AspectRatio(Cmp, f32),
    Resolution(Cmp, f32),
    Orientation(bool),
    /// `prefers-reduced-motion`: true for the value `reduce`.
    ReducedMotion(bool),
    /// `prefers-color-scheme`: true for the value `dark`.
    Dark(bool),
    Contrast(Contrast),
    /// The answer is true for a device with a touch screen (`true`), or for a device without one (`false`).
    Touch(bool),
    /// A feature with a fixed answer.
    Const(bool),
    /// A feature or a value that the engine does not know.
    Unknown,
    /// All of the features: a list with `and`, or a range with two limits (`400px < width <= 700px`).
    All(Vec<Feature>),
    /// One or more of the features: a list with `or`.
    Any(Vec<Feature>),
    Not(Box<Feature>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Cmp {
    Min,
    Max,
    Eq,
    Lt,
    Gt,
}

impl Cmp {
    pub(super) fn eval(self, actual: f32, wanted: f32) -> bool {
        match self {
            Cmp::Min => actual >= wanted,
            Cmp::Max => actual <= wanted,
            Cmp::Eq => (actual - wanted).abs() < 0.01,
            Cmp::Lt => actual < wanted,
            Cmp::Gt => actual > wanted,
        }
    }
    pub(super) fn flip(self) -> Cmp {
        match self {
            Cmp::Min => Cmp::Max,
            Cmp::Max => Cmp::Min,
            Cmp::Lt => Cmp::Gt,
            Cmp::Gt => Cmp::Lt,
            Cmp::Eq => Cmp::Eq,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct MediaQuery {
    negated: bool,
    /// False for a media type that is not `all` or `screen`.
    type_matches: bool,
    features: Vec<Feature>,
}

/// A list of media queries. An empty list matches.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MediaList {
    queries: Vec<MediaQuery>,
}

impl MediaList {
    pub fn parse_str(text: &str) -> MediaList {
        let mut input = ParserInput::new(text);
        let mut parser = Parser::new(&mut input);
        MediaList::parse(&mut parser)
    }

    /// Parses the texts of the media queries of a sheet: its `media` attribute and the `@import` rules above it. The parse
    /// stops if the document has no room for the lists.
    pub(crate) fn parse_all(texts: &[Rc<str>]) -> Vec<Kept<MediaList>> {
        let texts = texts.iter().filter(|text| !text.is_empty());
        texts.take_while(|text| super::bytes::prelude_fits(text)).map(|text| Kept::new(MediaList::parse_str(text))).collect()
    }

    pub fn parse(input: &mut Parser) -> MediaList {
        let mut queries = Vec::new();
        MediaList::each_query(input, &mut |q| {
            queries.push(q);
            true
        });
        MediaList { queries }
    }

    /// Gives each query of a list to `f`, until `f` returns false.
    fn each_query(input: &mut Parser, f: &mut dyn FnMut(MediaQuery) -> bool) {
        if input.is_exhausted() {
            return;
        }
        loop {
            let query = input
                .parse_until_before(cssparser::Delimiter::Comma, |i| {
                    parse_query(i).map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                // A query that does not parse never matches.
                .unwrap_or(MediaQuery {
                    negated: false,
                    type_matches: false,
                    features: Vec::new(),
                });
            if !f(query) || input.next().is_err() {
                return;
            }
        }
    }

    /// `matches` for the text of a list. It makes no list.
    pub(crate) fn text_matches(text: &str, device: &Device) -> bool {
        let mut input = ParserInput::new(text);
        let (mut empty, mut found) = (true, false);
        MediaList::each_query(&mut Parser::new(&mut input), &mut |q| {
            empty = false;
            found = q.matches(device);
            !found
        });
        empty || found
    }

    /// True if the text is one media query that is valid.
    pub(super) fn is_query(text: &str) -> bool {
        let mut input = ParserInput::new(text);
        parse_query(&mut Parser::new(&mut input)).is_ok()
    }

    pub fn matches(&self, device: &Device) -> bool {
        self.queries.is_empty()
            || self.queries.iter().any(|q| q.matches(device))
    }
}

impl MediaQuery {
    fn matches(&self, device: &Device) -> bool {
        let features = if self.type_matches { self.features.first().map_or(Some(true), |f| f.eval(device)) } else { Some(false) };
        features.is_some_and(|m| m != self.negated)
    }
}

impl Feature {
    /// `None`: the engine does not know the feature or its value, so `not` gives no answer too (Media Queries 4,
    /// section 3.1).
    fn eval(&self, d: &Device) -> Option<bool> {
        // `stop` ends the list, and an unknown item makes the other answer unknown.
        let list = |list: &[Feature], stop: bool| {
            let mut answer = Some(!stop);
            for f in list {
                match f.eval(d) {
                    Some(b) if b == stop => return Some(stop),
                    Some(_) => {}
                    None => answer = None,
                }
            }
            answer
        };
        Some(match self {
            Feature::Width(c, v) => c.eval(d.width, *v),
            Feature::Height(c, v) => c.eval(d.height, *v),
            Feature::AspectRatio(c, v) => c.eval(d.width / d.height.max(1.0), *v),
            Feature::Resolution(c, v) => c.eval(d.device_pixel_ratio, *v),
            Feature::Orientation(portrait) => (d.height >= d.width) == *portrait,
            Feature::ReducedMotion(reduce) => d.reduced_motion == *reduce,
            Feature::Dark(dark) => (d.color_scheme == ColorScheme::Dark) == *dark,
            Feature::Contrast(contrast) => d.contrast == *contrast,
            Feature::Touch(touch) => d.touch == *touch,
            Feature::Const(b) => *b,
            Feature::Unknown => return None,
            Feature::All(features) => return list(features, false),
            Feature::Any(features) => return list(features, true),
            Feature::Not(f) => return f.eval(d).map(|b| !b),
        })
    }
}

fn parse_query(input: &mut Parser) -> Result<MediaQuery, ()> {
    let mut q = MediaQuery { negated: false, type_matches: true, features: Vec::new() };
    if let Ok(word) = input.try_parse(parse_ident) {
        let prefix = matches!(word.as_str(), "not" | "only");
        q.negated = word == "not";
        let medium = if prefix { input.try_parse(parse_ident).ok() } else { Some(word) };
        let Some(medium) = medium else {
            // Without a media type, the form is `not (feature)`.
            if !q.negated {
                return Err(());
            }
            q.negated = false;
            q.features.push(Feature::Not(Box::new(parse_in_parens(input, 0)?)));
            return if input.is_exhausted() { Ok(q) } else { Err(()) };
        };
        if matches!(medium.as_str(), "and" | "or" | "not" | "only" | "layer") {
            return Err(());
        }
        q.type_matches = matches!(medium.as_str(), "all" | "screen");
        if !input.is_exhausted() {
            input.expect_ident_matching("and").map_err(|_| ())?;
            if input.try_parse(|i| i.expect_ident_matching("not")).is_ok() {
                q.features.push(Feature::Not(Box::new(parse_in_parens(input, 0)?)));
                return if input.is_exhausted() { Ok(q) } else { Err(()) };
            }
            // A query with a media type has only `and` between its features.
            q.features.push(parse_condition(input, false, 0)?);
        }
    } else {
        // An empty query in a list is not valid: `print,` matches nothing.
        q.features.push(parse_condition(input, true, 0)?);
    }
    Ok(q)
}

/// A list of features in parentheses with `and` or with `or` between them.
fn parse_condition(input: &mut Parser, or_allowed: bool, depth: usize) -> Result<Feature, ()> {
    let mut list = vec![parse_in_parens(input, depth)?];
    let mut any = None;
    while !input.is_exhausted() {
        let or = match parse_ident(input)?.as_str() {
            "and" => false,
            "or" if or_allowed => true,
            _ => return Err(()),
        };
        // One list does not have `and` and `or`.
        if any.is_some_and(|a| a != or) {
            return Err(());
        }
        any = Some(or);
        list.push(parse_in_parens(input, depth)?);
    }
    Ok(if any == Some(true) { Feature::Any(list) } else { Feature::All(list) })
}

/// One feature in parentheses, or a condition in parentheses: `(width < 600px)`, `(not (hover))`,
/// `((width < 600px) or (width > 900px))`.
///
/// A condition that nests deeper than `MAX_NESTING`, or deeper than the free stack permits, is not valid.
fn parse_in_parens(input: &mut Parser, depth: usize) -> Result<Feature, ()> {
    if depth > super::MAX_NESTING || crate::guard::stack_low() {
        return Err(());
    }
    input.expect_parenthesis_block().map_err(|_| ())?;
    input
        .parse_nested_block(|i| {
            if let Ok(f) = i.try_parse(|i| {
                let f = parse_feature(i)?;
                if i.is_exhausted() { Ok(f) } else { Err(()) }
            }) {
                return Ok(f);
            }
            let r = if i.try_parse(|i| i.expect_ident_matching("not")).is_ok() {
                parse_in_parens(i, depth + 1).map(|f| Feature::Not(Box::new(f)))
            } else {
                parse_condition(i, true, depth + 1)
            };
            r.map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_| ())
}

/// The value of a media feature in pixels, as a ratio, or as a resolution in `dppx`.
fn feature_value(input: &mut Parser) -> Result<f32, ()> {
    let ctx = Ctx::new(16.0, 16.0, 0.0, 0.0);
    // A length with a math function: `calc(1rem * 2 + 31rem)`, `min()`, `max()`, `clamp()`.
    let state = input.state();
    if matches!(input.next(), Ok(Token::Function(_))) {
        input.reset(&state);
        if let Ok(len) = input.try_parse(|i| parse_len(i, false)) {
            return Ok(len.to_px(&ctx, 0.0));
        }
        let n = parse_number(input)?;
        return if input.try_parse(|i| i.expect_delim('/')).is_ok() { Ok(n / parse_number(input)?.max(0.0001)) } else { Ok(n) };
    }
    input.reset(&state);
    match input.next().map_err(|_| ())?.clone() {
        Token::Number { value, .. } => {
            if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                let d = parse_number(input)?;
                return Ok(value / d.max(0.0001));
            }
            Ok(value)
        }
        Token::Dimension {
            value, ref unit, ..
        } => dppx(value, unit).or_else(|| dimension(value, unit).map(|l: Len| l.to_px(&ctx, 0.0))).ok_or(()),
        _ => Err(()),
    }
}

/// A resolution in `dppx`. `None`: the unit is not a unit of a resolution.
pub(crate) fn dppx(value: f32, unit: &str) -> Option<f32> {
    match unit.to_ascii_lowercase().as_str() {
        "dppx" | "x" => Some(value),
        "dpi" => Some(value / 96.0),
        "dpcm" => Some(value * 2.54 / 96.0),
        _ => None,
    }
}

fn parse_feature(input: &mut Parser) -> Result<Feature, ()> {
    let make = |name: &str, cmp: Cmp, v: f32| -> Result<Feature, ()> {
        Ok(match name {
            "width" | "device-width" => Feature::Width(cmp, v),
            "height" | "device-height" => Feature::Height(cmp, v),
            "aspect-ratio" | "device-aspect-ratio" => Feature::AspectRatio(cmp, v),
            "resolution" | "-webkit-device-pixel-ratio" | "device-pixel-ratio" => {
                Feature::Resolution(cmp, v)
            }
            _ => Feature::Unknown,
        })
    };
    // The range form with the value first: `600px <= width`.
    if let Ok(v) = input.try_parse(feature_value) {
        let cmp = parse_cmp(input)?;
        let name = parse_ident(input)?;
        let first = make(&name, cmp.flip(), v)?;
        if input.is_exhausted() {
            return Ok(first);
        }
        // `a < width < b` has two limits.
        let cmp = parse_cmp(input)?;
        let v = feature_value(input)?;
        return Ok(Feature::All(vec![first, make(&name, cmp, v)?]));
    }
    let name = parse_ident(input)?;
    if input.is_exhausted() {
        if name == "prefers-reduced-motion" {
            return Ok(Feature::ReducedMotion(true));
        }
        if name == "prefers-contrast" {
            return Ok(Feature::Not(Box::new(Feature::Contrast(Contrast::NoPreference))));
        }
        if matches!(name.as_str(), "hover" | "any-hover") {
            return Ok(Feature::Touch(false));
        }
        // A feature without a value is true if its value is not zero or `none`.
        return Ok(match name.as_str() {
            "width" | "height" | "device-width" | "device-height" | "aspect-ratio" | "device-aspect-ratio" | "orientation" | "color" | "pointer"
            | "any-pointer" | "resolution" | "-webkit-device-pixel-ratio" | "prefers-color-scheme" | "color-gamut" | "dynamic-range" | "display-mode" | "update" | "scripting"
            | "overflow-block" | "overflow-inline" | "device-posture" | "horizontal-viewport-segments" | "vertical-viewport-segments" | "-webkit-transform-3d" => Feature::Const(true),
            "grid" | "monochrome" | "color-index" | "forced-colors" | "prefers-reduced-transparency" => Feature::Const(false),
            _ => Feature::Unknown,
        });
    }
    if input.try_parse(|i| i.expect_colon()).is_ok() {
        let (cmp, base) = if let Some(rest) = name.strip_prefix("min-") {
            (Cmp::Min, rest)
        } else if let Some(rest) = name.strip_prefix("max-") {
            (Cmp::Max, rest)
        } else if let Some(rest) = name.strip_prefix("-webkit-min-") {
            (Cmp::Min, rest)
        } else if let Some(rest) = name.strip_prefix("-webkit-max-") {
            (Cmp::Max, rest)
        } else {
            (Cmp::Eq, name.as_str())
        };
        if let Ok(word) = input.try_parse(parse_ident) {
            return Ok(match (base, word.as_str()) {
                ("orientation", "portrait") => Feature::Orientation(true),
                ("orientation", "landscape") => Feature::Orientation(false),
                ("prefers-color-scheme", "light") => Feature::Dark(false),
                ("prefers-color-scheme", "dark") => Feature::Dark(true),
                ("prefers-reduced-motion", "reduce") => Feature::ReducedMotion(true),
                ("prefers-reduced-motion", "no-preference") => Feature::ReducedMotion(false),
                ("prefers-contrast", "no-preference") => Feature::Contrast(Contrast::NoPreference),
                ("prefers-contrast", "more") => Feature::Contrast(Contrast::More),
                ("prefers-contrast", "less") => Feature::Contrast(Contrast::Less),
                ("prefers-contrast", "custom") => Feature::Contrast(Contrast::Custom),
                // A touch screen is the only pointer of a device that has one (`Page::set_touch_points`).
                ("hover" | "any-hover", "hover") | ("pointer" | "any-pointer", "fine") => Feature::Touch(false),
                ("hover" | "any-hover", "none") | ("pointer" | "any-pointer", "coarse") => Feature::Touch(true),
                ("pointer" | "any-pointer", "none") => Feature::Const(false),
                // The features with one answer in this engine: the first word of the list.
                (name, word) => {
                    const FIXED: [(&str, &[&str]); 12] = [
                        ("display-mode", &["browser", "standalone", "minimal-ui", "fullscreen", "window-controls-overlay", "picture-in-picture", "tabbed", "borderless"]),
                        ("scripting", &["enabled", "initial-only", "none"]),
                        ("color-gamut", &["srgb", "p3", "rec2020"]),
                        ("dynamic-range", &["standard", "high"]),
                        ("update", &["fast", "slow", "none"]),
                        ("overflow-block", &["scroll", "none", "paged"]),
                        ("overflow-inline", &["scroll", "none"]),
                        ("prefers-reduced-transparency", &["no-preference", "reduce"]),
                        ("forced-colors", &["none", "active"]),
                        ("device-posture", &["continuous", "folded"]),
                        ("scan", &["", "interlace", "progressive"]),
                        ("inverted-colors", &["", "none", "inverted"]),
                    ];
                    match FIXED.iter().find(|(n, _)| *n == name).and_then(|(_, words)| words.iter().position(|w| *w == word)) {
                        Some(at) => Feature::Const(at == 0),
                        None => Feature::Unknown,
                    }
                }
            });
        }
        let v = feature_value(input)?;
        let base = if base == "device-pixel-ratio" {
            "resolution"
        } else {
            base
        };
        return match base {
            "color" => Ok(Feature::Const(cmp.eval(8.0, v))),
            "monochrome" | "color-index" | "grid" => Ok(Feature::Const(cmp.eval(0.0, v))),
            "horizontal-viewport-segments" | "vertical-viewport-segments" | "-webkit-transform-3d" => Ok(Feature::Const(cmp.eval(1.0, v))),
            _ => make(base, cmp, v),
        };
    }
    // The range form with the name first: `width >= 600px`.
    let cmp = parse_cmp(input)?;
    let v = feature_value(input)?;
    make(&name, cmp, v)
}

/// True if the identifier is a `<keyframes-name>`: `none` and the CSS-wide keywords are not.
pub(super) fn keyframes_name(name: &str) -> bool {
    !["none", "initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|w| name.eq_ignore_ascii_case(w))
}

pub(super) fn parse_cmp(input: &mut Parser) -> Result<Cmp, ()> {
    let first = match input.next().map_err(|_| ())? {
        Token::Delim(c) => *c,
        _ => return Err(()),
    };
    let eq = input.try_parse(|i| i.expect_delim('=')).is_ok();
    Ok(match (first, eq) {
        ('<', true) => Cmp::Max,
        ('>', true) => Cmp::Min,
        ('<', false) => Cmp::Lt,
        ('>', false) => Cmp::Gt,
        ('=', _) => Cmp::Eq,
        _ => return Err(()),
    })
}

pub struct StyleRule {
    /// The selectors. In a nested rule, each `&` is the list of the parent rule (`super::nest`).
    pub selectors: SelectorList<Impl>,
    /// The specificity of each selector of a nested rule. The one of a selector in no style rule is in the selector.
    pub(crate) weights: Option<Rc<[u32]>>,
    pub declarations: Kept<Vec<Declaration>>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
    /// The cascade layer of the rule: an index in `Stylesheet::layer_names`. `None`: the rule has no layer.
    pub layer: Option<u32>,
    /// The rule is in an `@starting-style` rule: its declarations apply only to the starting style of an
    /// element (CSS Transitions 2, section 3.3).
    pub starting: bool,
    /// The innermost `@scope` rule around this rule.
    pub scope: Option<Kept<Scope>>,
    /// The innermost `@container` rule around this rule.
    pub container: Option<Kept<ContainerRule>>,
}

/// An `@scope` rule (CSS Cascade 6, section 2.5). Its rules apply to the elements from a scoping root down to its
/// limits.
pub struct Scope {
    /// The selectors of the scoping roots. `None`: the root is the parent element of the `style` or `link` element
    /// of the sheet.
    pub start: Option<SelectorList<Impl>>,
    /// The selectors of the limits. A limit and its descendants are not in the scope.
    pub end: Option<SelectorList<Impl>>,
    /// The `@scope` rule around this rule: a scoping root must be in its scope.
    pub outer: Option<Kept<Scope>>,
}

pub struct Import {
    pub url: String,
    /// The text of the media queries.
    pub media: Rc<str>,
    /// The name of the cascade layer of the rules of the imported sheet, below the layer prefix of this sheet.
    /// Empty: the rules of the imported sheet are in the layer prefix of this sheet.
    pub layer: Vec<Rc<str>>,
    /// The number of items of `Stylesheet::layer_decls` before the import, with the declaration of its layer.
    pub decls_before: usize,
}

/// The name of a cascade layer below the layer prefix of its sheet: its segments from the outermost layer. The
/// segment of an anonymous layer starts with U+0000: the parser changes this character in an identifier to
/// U+FFFD, so no name has it.
pub type LayerName = Rc<[Rc<str>]>;

/// The name of the layer that an `@import` rule gives to the rules of the imported sheet: the prefix of the
/// importing sheet, then the segments of the `@import` rule. The imported sheets share the prefix: a long name in
/// many imports is in memory one time.
pub struct LayerPrefix {
    pub outer: Option<Rc<LayerPrefix>>,
    pub segments: Vec<Rc<str>>,
}

/// A declaration of a cascade layer: a `@layer` rule, or an `@import` rule with a layer. The first declaration of a
/// name fixes the place of the layer in the layer order (CSS Cascade 5, section 6.4.3).
#[derive(Clone)]
pub struct LayerDecl {
    /// An index in `Stylesheet::layer_names`.
    pub name: u32,
    /// The media lists of the `@media` rules around the declaration. All of them must match.
    pub media: Vec<Kept<MediaList>>,
}

/// The cascade layers that an `@import` rule gives to the sheet that it loads (`Stylesheet::import_layers`).
#[derive(Clone, Default)]
pub struct ImportLayers {
    /// The layer of the rules of the imported sheet. `None`: no layer.
    pub prefix: Option<Rc<LayerPrefix>>,
    /// The place of the `@import` rule in the text of the importing sheets (`Stylesheet::import_path`).
    pub path: Vec<u32>,
}

/// One keyframe of an `@keyframes` rule.
#[derive(Clone)]
pub struct Keyframe {
    /// The place of the keyframe in one iteration: 0 for `from` and 1 for `to`.
    pub offset: f32,
    /// The value of `animation-timing-function` in the keyframe. It applies from this keyframe to the next one.
    pub easing: Option<Easing>,
    pub composition: Option<crate::style::AnimationComposition>,
    /// The declarations without `!important` and without the animation properties. The keyframes with one block share them.
    pub declarations: Kept<Vec<Declaration>>,
}

/// An `@keyframes` rule. The keyframes are in the order of their offsets.
#[derive(Clone)]
pub struct Keyframes {
    pub name: String,
    pub frames: Vec<Keyframe>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
    /// The cascade layer of the rule, as `StyleRule::layer`.
    pub layer: Option<u32>,
}

/// An `@position-try` rule (CSS Anchor Positioning, section 6.4).
#[derive(Clone)]
pub struct PositionTryRule {
    pub name: Rc<str>,
    /// The declarations that the rule accepts (`properties::position_try_takes`), without `!important`.
    pub declarations: Vec<Declaration>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
    /// The cascade layer of the rule, as `StyleRule::layer`.
    pub layer: Option<u32>,
}

#[derive(Default)]
pub struct Stylesheet {
    pub rules: Vec<StyleRule>,
    pub keyframes: Vec<Kept<Keyframes>>,
    pub position_tries: Vec<Kept<PositionTryRule>>,
    pub imports: Vec<Import>,
    /// The `@font-face` rules that are valid (`super::font_face`).
    pub font_faces: Vec<Kept<FontFaceRule>>,
    /// The `@counter-style` rules that define a counter style (`super::counter`).
    pub counter_styles: Vec<Kept<CounterStyleRule>>,
    /// The `@font-feature-values` rules.
    pub(crate) feature_values: Vec<Kept<super::feature_values::FeatureValuesRule>>,
    /// The `@function` rules (`super::functions`).
    pub functions: Vec<Kept<FunctionRule>>,
    /// The `@property` rules that register a custom property (`super::registered`).
    pub properties: Vec<Kept<PropertyRule>>,
    /// The names of the cascade layers of the sheet, below `layer_prefix`. Each name is in the list one time.
    pub layer_names: Vec<LayerName>,
    /// The layer declarations of the sheet, in the order of the text.
    pub layer_decls: Vec<LayerDecl>,
    /// The layer that the `@import` rule of the sheet gives to it (CSS Cascade 5, section 6.4.2.3): the names of
    /// the sheet are below it, and the rules without a layer of their own are in it. `None`: no layer.
    pub layer_prefix: Option<Rc<LayerPrefix>>,
    /// The place of the `@import` rule of the sheet in the text of the importing sheets: for each step, two times
    /// the number of layer declarations before the import (`Import::decls_before`). Empty for a sheet that no
    /// `@import` rule loaded. The layer declaration `j` of the sheet has the place `import_path` and `2 * j + 1`,
    /// so the places of all declarations of a document compare in the order of the text.
    pub import_path: Vec<u32>,
    /// The sheet has an `@scope` rule without a start: its rules depend on the place of the element of the sheet.
    pub implicit_scope: bool,
    /// The bytes of the lists of the sheet, and of the parts of the rules that do not count themselves (`crate::count`).
    count: Tally,
}

impl Deep for MediaList {
    fn deep(&self) -> usize {
        self.queries.deep()
    }
}

impl Deep for MediaQuery {
    fn deep(&self) -> usize {
        self.features.deep()
    }
}

impl Deep for Feature {
    fn deep(&self) -> usize {
        match self {
            Feature::All(list) | Feature::Any(list) => list.deep(),
            Feature::Not(feature) => feature.deep(),
            _ => 0,
        }
    }
}

/// The declarations count themselves.
impl Deep for Keyframe {}

impl Deep for Keyframes {
    fn deep(&self) -> usize {
        self.name.deep() + self.frames.deep() + self.media.deep()
    }
}

impl Deep for PositionTryRule {
    fn deep(&self) -> usize {
        shared_text(&self.name) + self.declarations.deep() + self.media.deep()
    }
}

/// The selectors count in the sheet: they name long names that the sheet counts one time.
impl Deep for Scope {}

impl Stylesheet {
    /// The cascade layers that the import with the index `i` gives to the sheet that it loads.
    pub fn import_layers(&self, i: usize) -> ImportLayers {
        let import = &self.imports[i];
        let prefix = if import.layer.is_empty() {
            self.layer_prefix.clone()
        } else {
            Some(Rc::new(LayerPrefix { outer: self.layer_prefix.clone(), segments: import.layer.clone() }))
        };
        let mut path = self.import_path.clone();
        path.push(2 * import.decls_before as u32);
        ImportLayers { prefix, path }
    }

    /// Puts the rules of an imported sheet into the layer of its `@import` rule.
    pub fn enter_layers(&mut self, outer: &ImportLayers) {
        self.layer_prefix = outer.prefix.clone();
        self.import_path = outer.path.clone();
    }

    /// Makes the URLs of the sheet absolute: the `@import` rules, the `background-image` values, and the files
    /// of the `@font-face` rules.
    /// A URL in a declaration with `var()` stays as written.
    ///
    /// The function stops at the layout limit (`crate::count::full`): a long base makes each URL long.
    pub fn resolve_urls(&mut self, base: &str) {
        for import in &mut self.imports {
            let before = import.url.deep();
            import.url = crate::navigate::resolve(base, &import.url);
            self.count.sub(before);
            self.count.add(import.url.deep());
            if count::full() {
                return;
            }
        }
        for face in &mut self.font_faces {
            if !count::fits(face.sources.len().saturating_mul(base.len())) {
                return;
            }
            face.edit(|face| face.sources.iter_mut().for_each(|source| source.url = crate::navigate::resolve(base, &source.url)));
        }
        let shared: Rc<str> = base.into();
        self.count.add(shared_text(base));
        for rule in &mut self.rules {
            if urls(&rule.declarations) > 0 {
                rule.declarations.edit(|list| resolve_declarations(list, &shared));
                if count::full() {
                    return;
                }
            }
        }
        for rule in &mut self.position_tries {
            if urls(&rule.declarations) > 0 {
                rule.edit(|rule| resolve_declarations(&mut rule.declarations, &shared));
            }
        }
        for rule in &mut self.keyframes {
            if rule.frames.iter().all(|f| urls(&f.declarations) == 0) {
                continue;
            }
            rule.edit(|rule| {
                // The keyframes of one block share the new declarations too.
                let mut made: HashMap<usize, Kept<Vec<Declaration>>> = HashMap::new();
                let mut old = Vec::new();
                for frame in &mut rule.frames {
                    let new = made.entry(frame.declarations.address()).or_insert_with(|| {
                        let mut list = (*frame.declarations).clone();
                        resolve_declarations(&mut list, &shared);
                        Kept::new(list)
                    });
                    // An old list stays until the end, so no new list gets its address.
                    let new = new.clone();
                    old.push(std::mem::replace(&mut frame.declarations, new));
                    if count::full() {
                        break;
                    }
                }
            });
        }
    }

    /// Puts the media lists `media` around each rule, each layer declaration, and each `@font-face` rule: the lists of the
    /// element or of the `@import` rule of the sheet. The function stops at the layout limit.
    pub(crate) fn add_media(&mut self, media: &[Kept<MediaList>]) {
        if media.is_empty() {
            return;
        }
        let rules = self.rules.iter_mut().map(|r| &mut r.media);
        for list in rules.chain(self.layer_decls.iter_mut().map(|d| &mut d.media)) {
            let before = list.deep();
            list.reserve_exact(media.len());
            list.extend(media.iter().cloned());
            self.count.add(list.deep() - before);
            if count::full() {
                return;
            }
        }
        for face in &mut self.font_faces {
            face.edit(|face| face.media.extend(media.iter().cloned()));
        }
    }

    /// Gives the memory that the lists of the sheet do not use back, and counts the lists of the rules that count
    /// themselves.
    fn settle(&mut self) {
        self.rules.shrink_to_fit();
        self.layer_decls.shrink_to_fit();
        self.layer_names.shrink_to_fit();
        self.imports.shrink_to_fit();
        let small = self.keyframes.deep() + self.position_tries.deep() + self.font_faces.deep() + self.counter_styles.deep();
        self.count.add(small + self.feature_values.deep() + self.functions.deep() + self.properties.deep());
    }

    /// Gives the URL of each image and of each font of the sheet. `None`: the text of a custom property or of a
    /// declaration with `var()` can have a URL.
    pub(crate) fn each_url(&self, f: &mut dyn FnMut(Option<&str>)) {
        self.font_faces.iter().flat_map(|face| &face.sources).for_each(|s| f(Some(&s.url)));
        // The initial value is absolute: it names its file also in `var()` of another sheet.
        self.properties.iter().filter_map(|p| p.registration.initial.as_deref()).filter(|t| can_have_url(t)).for_each(|_| f(None));
        let frames = self.keyframes.iter().flat_map(|k| &k.frames).map(|f| &*f.declarations);
        let rules = self.rules.iter().map(|r| &*r.declarations).chain(self.position_tries.iter().map(|r| &r.declarations));
        for d in rules.chain(frames).flatten() {
            match &d.decl {
                Decl::Longhand(_, PValue::Value(v)) => v.image_urls(&mut |url| f(Some(url))),
                Decl::Custom(_, text) | Decl::WithVar(_, text, _) if can_have_url(text) => f(None),
                _ => {}
            }
        }
    }
}

/// The number of the values of the declarations that `resolve_declarations` changes.
fn urls(list: &[Declaration]) -> usize {
    let mut n = 0;
    for d in list {
        match &d.decl {
            Decl::Longhand(_, PValue::Value(v)) => v.image_urls(&mut |_| n += 1),
            Decl::WithVar(..) => n += 1,
            _ => {}
        }
    }
    n
}

/// Makes the URLs of the declarations absolute (`Stylesheet::resolve_urls`), if the document has room for them.
fn resolve_declarations(list: &mut [Declaration], base: &Rc<str>) {
    if !count::fits(urls(list).saturating_mul(base.len())) {
        return;
    }
    for d in list {
        match &mut d.decl {
            Decl::Longhand(_, PValue::Value(v)) => v.resolve_urls(base),
            Decl::WithVar(_, _, sheet) => *sheet = Some(base.clone()),
            _ => {}
        }
    }
}

/// True if a text of CSS can have a URL. An escape can hide the name of a function.
fn can_have_url(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("url(") || text.contains("image-set(") || text.contains('\\')
}

/// The parser of a block that has only declarations: the `style` attribute and a keyframe.
struct DeclParser {
    quirk: bool,
    owner: Owner,
}

impl<'i> DeclarationParser<'i> for DeclParser {
    type Declaration = Vec<Declaration>;
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _start: &ParserState,
    ) -> Result<Vec<Declaration>, ParseError<'i, ()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start);
        parse_owned_declaration(&name, raw, self.quirk, self.owner).ok_or_else(|| input.new_custom_error(()))
    }
}

impl<'i> AtRuleParser<'i> for DeclParser {
    type Prelude = ();
    type AtRule = Vec<Declaration>;
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for DeclParser {
    type Prelude = ();
    type QualifiedRule = Vec<Declaration>;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, Vec<Declaration>, ()> for DeclParser {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

/// The text of a value without `!important`, and without the white space and the comments around it.
pub(super) fn split_priority(text: &str) -> (&str, bool) {
    let text = text.trim_ascii();
    if !text.contains("/*") {
        return match text.rfind('!') {
            Some(bang) if text[bang + 1..].trim_ascii().eq_ignore_ascii_case("important") => (text[..bang].trim_ascii_end(), true),
            _ => (text, false),
        };
    }
    // A comment can be between each two tokens, and it can have a `!`. `ends` has the end of each of the last three tokens.
    let mut input = ParserInput::new(text);
    let mut input = Parser::new(&mut input);
    let first = input.position();
    let (mut start, mut ends, mut words) = (None, [0; 3], [false; 2]);
    loop {
        let before = input.slice_from(first).len();
        let Ok(token) = input.next_including_whitespace_and_comments() else { break };
        let (word, block) = match token {
            Token::WhiteSpace(_) | Token::Comment(_) => continue,
            Token::Delim('!') => (Some(false), false),
            Token::Ident(name) if name.eq_ignore_ascii_case("important") => (Some(true), false),
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => (None, true),
            _ => (None, false),
        };
        if block {
            let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                while i.next().is_ok() {}
                Ok(())
            });
        }
        start.get_or_insert(before);
        ends = [ends[1], ends[2], input.slice_from(first).len()];
        words = [word == Some(false), words[0] && word == Some(true)];
    }
    let start = start.unwrap_or(text.len());
    let end = if words[1] { ends[0] } else { ends[2] };
    (text.get(start..end).unwrap_or(""), words[1])
}

/// True if the text has a `!` that is not in a block (CSS Syntax 3, `<declaration-value>`): no value has one.
pub(crate) fn has_bang(text: &str) -> bool {
    if !text.contains('!') {
        return false;
    }
    let mut input = ParserInput::new(text);
    let mut input = Parser::new(&mut input);
    while let Ok(token) = input.next() {
        if matches!(token, Token::Delim('!')) {
            return true;
        }
    }
    false
}

/// Parses one declaration from the name and the text of the value, for a value that no sheet keeps. Returns `None` if the
/// declaration is not valid. `quirk` is true in a document in quirks mode (`super::quirks`).
pub fn parse_declaration(name: &str, raw: &str, quirk: bool) -> Option<Vec<Declaration>> {
    parse_owned_declaration(name, raw, quirk, Owner::Element)
}

fn parse_owned_declaration(name: &str, raw: &str, quirk: bool, owner: Owner) -> Option<Vec<Declaration>> {
    let custom = name.starts_with("--");
    if !custom && !super::properties::is_property(&name.to_ascii_lowercase()) {
        return None;
    }
    if super::nests_too_deep(raw) || !super::bytes::value_fits(&name.to_ascii_lowercase(), raw, owner) {
        return None;
    }
    let (value, important) = split_priority(raw);
    if has_bang(value) {
        return None;
    }
    if custom {
        return Some(vec![Declaration {
            decl: Decl::Custom(name.into(), VarText::new(value)?),
            important,
            logical: false,
        }]);
    }
    let name = name.to_ascii_lowercase();
    let logical = super::properties::is_logical(&name);
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    if has_var(&mut parser) {
        let canonical = super::properties::canonical_name(&name);
        if canonical != "all"
            && super::properties::Prop::from_name(canonical).is_none()
            && super::properties::shorthand(canonical).is_none()
        {
            return None;
        }
        return Some(vec![Declaration {
            decl: Decl::WithVar(canonical.to_string(), VarText::new(value)?, None),
            important,
            logical,
        }]);
    }
    if name == "all" {
        return Some(vec![Declaration { decl: Decl::All(super::properties::parse_all(value)?), important, logical }]);
    }
    let value = if quirk { super::quirks::value(&name, value) } else { value.into() };
    let value = value.as_ref();
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut out = Vec::new();
    if super::math::reads_element(value) {
        // The value is different for each element: the cascade parses the text for the element.
        let (ok, found) = super::math::with_element(&name, None, || parse_property(&name, &mut parser, &mut out).is_ok());
        if ok && found {
            return Some(vec![Declaration { decl: Decl::WithVar(super::properties::canonical_name(&name).to_string(), VarText::new(value)?, None), important, logical }]);
        }
        out.clear();
        parser = Parser::new(&mut input);
    }
    parse_property(&name, &mut parser, &mut out).ok()?;
    Some(
        out.into_iter()
            .map(|(p, v)| Declaration {
                decl: Decl::Longhand(p, v),
                important,
                logical,
            })
            .collect(),
    )
}

/// The bytes of declarations that the parser holds until it makes their rule.
fn declarations_bytes(list: &[Declaration]) -> usize {
    std::mem::size_of_val(list) + list.iter().map(Deep::deep).sum::<usize>()
}

fn parse_declaration_block(input: &mut Parser, quirk: bool, owner: Owner) -> Vec<Declaration> {
    let mut parser = DeclParser { quirk, owner };
    let mut out = Vec::new();
    // The declarations of a sheet count. The ones of a `style` attribute go away after the cascade of its element: they do
    // not count, and they need no more than the limit of the document.
    let (mut held, mut sum) = (Tally::default(), 0);
    for decls in RuleBodyParser::new(input, &mut parser).flatten() {
        let bytes = declarations_bytes(&decls);
        sum += bytes;
        if owner == Owner::Sheet {
            held.add(bytes);
        }
        out.extend(decls);
        // The document has no room for one more value (`crate::count::full`): the rest of the block is dropped.
        if crate::count::full() || !count::fits_alone(sum) {
            break;
        }
    }
    out
}

/// Parses the text of a `style` attribute.
pub fn parse_style_attribute(text: &str, quirk: bool) -> Vec<Declaration> {
    let mut input = ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    parse_declaration_block(&mut parser, quirk, Owner::Element)
}

enum AtPrelude {
    Media(MediaList),
    /// `@import` with the URL, the layer (`Some(None)`: an anonymous layer), and the media list.
    Import(String, Option<Option<Vec<Rc<str>>>>, Rc<str>),
    FontFace,
    /// `@keyframes` with the name of the animation.
    Keyframes(String),
    Supports(bool),
    /// `@scope` with the selectors of the scoping roots and of the limits, and their bytes.
    Scope(Option<SelectorList<Impl>>, Option<SelectorList<Impl>>, usize),
    /// `@container` with its conditions.
    Container(Vec<super::container::Query>),
    /// `@starting-style`.
    StartingStyle,
    /// `@counter-style` with the name of the style.
    CounterStyle(Rc<str>),
    /// `@font-feature-values` with its families.
    FeatureValues(Vec<String>),
    /// `@function` with its name and its parameters.
    Function(Signature),
    /// `@position-try` with its name.
    PositionTry(Rc<str>),
    Property(String),
    /// `@layer` with its names. The block form has one name or none (an anonymous layer).
    Layer(Vec<Vec<Rc<str>>>),
    /// A rule with a block of rules that always applies (`@document`).
    /// A rule that is read and dropped.
    Skip,
}

struct RuleParser<'a> {
    sheet: &'a mut Stylesheet,
    media: Vec<Kept<MediaList>>,
    quirk: bool,
    /// The full name of the cascade layer of the rules that the parser reads now. Empty: no layer.
    layer: Vec<Rc<str>>,
    /// The index of `layer` in `Stylesheet::layer_names`.
    layer_index: Option<u32>,
    /// The index of each name in `Stylesheet::layer_names`.
    names: HashMap<LayerName, u32>,
    /// The names with a declaration outside of `@media` rules: a second such declaration changes nothing.
    declared: HashSet<u32>,
    /// The parser reads the rules of an `@starting-style` rule.
    starting: bool,
    /// Who wrote the `@counter-style` rules of the sheet.
    source: super::counter::Source,
    /// The `@scope` rule of the rules that the parser reads now.
    scope: Option<Kept<Scope>>,
    /// The `@container` rule of the rules that the parser reads now.
    container: Option<Kept<ContainerRule>>,
    /// The innermost style rule around the rules that the parser reads now. `None` in an `@scope` rule in it.
    nest: Option<Rc<Nest>>,
    /// The declarations of the style rule or of the `@scope` rule that the parser reads now, until the next rule.
    bare: Vec<Declaration>,
    /// The bytes of `bare`.
    bare_bytes: Tally,
    /// The long names of the selectors that the sheet counts.
    long: super::bytes::Names,
    /// The number of the bytes of the text of the sheet.
    len: usize,
    /// The formats of the font files that the page reads, for `font-format()`.
    fonts: FontFormats,
}

/// The CSS-wide keywords. They are not valid as a segment of a layer name.
const WIDE_KEYWORDS: [&str; 5] = ["initial", "inherit", "unset", "revert", "revert-layer"];

/// Parses a layer name: identifiers with a `.` between them, without white space.
pub(super) fn parse_layer_name<'i>(input: &mut Parser<'i, '_>) -> Result<Vec<Rc<str>>, ParseError<'i, ()>> {
    let mut name = Vec::new();
    loop {
        let segment = input.expect_ident()?.clone();
        if WIDE_KEYWORDS.iter().any(|k| segment.eq_ignore_ascii_case(k)) {
            return Err(input.new_custom_error(()));
        }
        name.push(Rc::from(&*segment));
        let state = input.state();
        if !matches!(input.next_including_whitespace(), Ok(Token::Delim('.'))) {
            input.reset(&state);
            return Ok(name);
        }
        // An identifier follows the `.` without white space.
        let state = input.state();
        if !matches!(input.next_including_whitespace(), Ok(Token::Ident(_))) {
            return Err(input.new_custom_error(()));
        }
        input.reset(&state);
    }
}

/// A segment for an anonymous layer. Each call gives a new segment.
fn anonymous_segment() -> Rc<str> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("\0{}", NEXT.fetch_add(1, Ordering::Relaxed)).into()
}

impl RuleParser<'_> {
    /// Records a declaration of the layer with the full name `name`. Its last `own` segments are new values of the parser.
    /// Returns its index in `Stylesheet::layer_names`.
    fn declare_layer(&mut self, name: &[Rc<str>], own: usize) -> u32 {
        let index = match self.names.get(name) {
            Some(i) => *i,
            None => {
                let i = self.sheet.layer_names.len() as u32;
                let segments: usize = name.iter().rev().take(own).map(|s| shared_text(s)).sum();
                self.sheet.count.add(std::mem::size_of::<LayerName>() + 2 * std::mem::size_of::<usize>() + BLOCK + std::mem::size_of_val(name) + segments);
                let name: LayerName = name.into();
                self.sheet.layer_names.push(name.clone());
                self.names.insert(name, i);
                i
            }
        };
        if !self.declared.contains(&index) {
            if self.media.is_empty() {
                self.declared.insert(index);
            }
            let media = self.media.clone();
            self.sheet.count.add(std::mem::size_of::<LayerDecl>() + media.deep());
            self.sheet.layer_decls.push(LayerDecl { name: index, media });
        }
        index
    }

    /// True if the document has room for the result of the parse of the text up to the end of the block or of the prelude.
    fn fits(&self, input: &mut Parser) -> bool {
        // Most sheets are so small that no part of them can be too large.
        let rest = self.len.saturating_sub(input.position().byte_index());
        rest.saturating_mul(super::bytes::PRELUDE_TOKEN) <= count::room() || {
            let state = input.state();
            let start = input.position();
            while input.next().is_ok() {}
            let fits = super::bytes::prelude_fits(input.slice_from(start));
            input.reset(&state);
            fits
        }
    }

    /// Reads the rules in the block of a rule that has selectors with `bytes` bytes. The sheet counts them if a rule is in
    /// the block: without one, no value keeps the selectors.
    fn nested_in(&mut self, bytes: usize, input: &mut Parser) {
        let rules = self.sheet.rules.len();
        self.sheet.count.add(bytes);
        self.nested(input);
        if self.sheet.rules.len() == rules {
            self.sheet.count.sub(bytes);
        }
    }

    /// The full name of a layer whose rule is in the current layer.
    fn full_name(&self, name: &[Rc<str>]) -> Vec<Rc<str>> {
        self.layer.iter().chain(name).cloned().collect()
    }

    fn nested(&mut self, input: &mut Parser) {
        // Rules that nest too deep for the stack (`gloria_js::guard`) are dropped.
        if crate::guard::stack_low() {
            return;
        }
        // The values of the rules count for the document of the sheet when the parser makes them. Above the layout limit
        // the parser stops between two rules, and the rest of the sheet is dropped: the page refuses the document, so no
        // code reads the rules (docs/browser-design.md, section 9, "The layout limit").
        if self.scope.is_none() && self.nest.is_none() {
            let mut iter = StyleSheetParser::new(input, self);
            while iter.next().is_some() && !crate::count::full() {}
            return;
        }
        // The block of a rule in a style rule can have declarations too. They are for the elements of the style rule. The
        // declarations in an `@scope` rule are for the scoping root.
        let mut iter = RuleBodyParser::new(input, self);
        while iter.next().is_some() && !crate::count::full() {}
        self.flush_bare();
    }

    fn push_rule(&mut self, selectors: RuleSelectors, mut declarations: Vec<Declaration>) {
        declarations.shrink_to_fit();
        self.sheet.count.add(std::mem::size_of::<StyleRule>() + self.media.len() * std::mem::size_of::<Kept<MediaList>>() + if self.media.is_empty() { 0 } else { BLOCK });
        self.sheet.rules.push(StyleRule {
            selectors: selectors.list,
            weights: selectors.weights,
            declarations: Kept::new(declarations),
            media: self.media.clone(),
            layer: self.layer_index,
            starting: self.starting,
            scope: self.scope.clone(),
            container: self.container.clone(),
        });
    }

    /// Makes a rule from the declarations before this place: for the elements of the style rule, with its selectors and
    /// their specificity (also the ones with a pseudo-element), or for the scoping root, without a specificity.
    fn flush_bare(&mut self) {
        if !self.bare.is_empty() {
            let declarations = std::mem::take(&mut self.bare);
            // The rule counts them now.
            self.bare_bytes.resize(0);
            let selectors = self.nest.as_ref().map_or_else(|| SelectorList::implicit_scope().into(), |n| n.selectors.clone());
            self.push_rule(selectors, declarations);
        }
    }
}

impl<'i> DeclarationParser<'i> for RuleParser<'_> {
    type Declaration = ();
    type Error = ();

    fn parse_value<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>, _start: &ParserState) -> Result<(), ParseError<'i, ()>> {
        // A rule can look like a declaration (`a:hover .b {}`). It ends here at its name or at its block, so the parser does
        // not read the rest of the block around it for each rule (CSS Syntax 3, "consume a declaration").
        let custom = name.starts_with("--");
        if !custom && !super::properties::is_property(&name.to_ascii_lowercase()) {
            return Err(input.new_custom_error(()));
        }
        let start = input.position();
        while let Ok(token) = input.next() {
            if !custom && matches!(token, Token::CurlyBracketBlock) {
                return Err(input.new_custom_error(()));
            }
        }
        let declarations = parse_owned_declaration(&name, input.slice_from(start), self.quirk, Owner::Sheet).ok_or_else(|| input.new_custom_error(()))?;
        self.bare_bytes.add(declarations_bytes(&declarations));
        self.bare.extend(declarations);
        Ok(())
    }
}

impl<'i> RuleBodyItemParser<'i, (), ()> for RuleParser<'_> {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        true
    }
}

/// True if the engine implements the declaration: the parser accepts it, and layout or paint reads the value.
pub fn supports_declaration(name: &str, value: &str) -> bool {
    !has_bang(value) && parse_declaration(name, value, false).is_some_and(|d| super::properties::has_effect(&d))
}

/// Evaluates the text of a condition of `@supports`.
pub fn supports_text(condition: &str) -> bool {
    page_supports(condition, FontFormats::NONE)
}

/// The same as `supports_text`, for a page that reads the font files with the formats `fonts` (`CSS.supports`).
pub(crate) fn page_supports(condition: &str, fonts: FontFormats) -> bool {
    let mut input = ParserInput::new(condition);
    let mut parser = Parser::new(&mut input);
    supports_condition(&mut parser, fonts).unwrap_or(false)
}

/// Evaluates the condition of `@supports` (CSS Conditional 3, section 6): one term, `not` and one term, or terms with
/// `and` or with `or` between them. `None`: the text is not a condition.
pub(super) fn supports_condition(input: &mut Parser, fonts: FontFormats) -> Option<bool> {
    if crate::guard::stack_low() {
        return None;
    }
    if input.try_parse(|i| i.expect_ident_matching("not")).is_ok() {
        let term = supports_term(input, fonts)?;
        return input.is_exhausted().then_some(!term);
    }
    let mut result = supports_term(input, fonts)?;
    let mut all = None;
    while !input.is_exhausted() {
        let and = match input.next().ok()? {
            Token::Ident(word) if word.eq_ignore_ascii_case("and") => true,
            Token::Ident(word) if word.eq_ignore_ascii_case("or") => false,
            _ => return None,
        };
        // One condition has only `and` or only `or`.
        if all.is_some_and(|a| a != and) {
            return None;
        }
        all = Some(and);
        let term = supports_term(input, fonts)?;
        result = if and { result && term } else { result || term };
    }
    Some(result)
}

/// Evaluates one term of a condition of `@supports`. A function or a block in parentheses that the engine does not
/// know is false.
fn supports_term(input: &mut Parser, fonts: FontFormats) -> Option<bool> {
    let term: Result<bool, ParseError<()>> = match input.next().ok()?.clone() {
        Token::ParenthesisBlock => input.parse_nested_block(|i| {
            let state = i.state();
            if let Ok(name) = i.expect_ident_cloned() {
                if i.expect_colon().is_ok() {
                    let start = i.position();
                    while i.next().is_ok() {}
                    return Ok(supports_declaration(&name, split_priority(i.slice_from(start)).0));
                }
            }
            i.reset(&state);
            let inner = supports_condition(i, fonts);
            while i.next().is_ok() {}
            Ok(inner.unwrap_or(false))
        }),
        Token::Function(name) => input.parse_nested_block(|i| {
            let answer = match name.to_ascii_lowercase().as_str() {
                "selector" => supports_selector(i),
                "font-format" => i.expect_ident_cloned().is_ok_and(|name| i.is_exhausted() && fonts.contains(super::font_face::format_named(&name.to_ascii_lowercase()))),
                // `font-tech()`: the engine does not know what the fonts of the host can do.
                _ => false,
            };
            while i.next().is_ok() {}
            Ok(answer)
        }),
        _ => return None,
    };
    Some(term.unwrap_or(false))
}

impl<'i> AtRuleParser<'i> for RuleParser<'_> {
    type Prelude = AtPrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<AtPrelude, ParseError<'i, ()>> {
        if !self.fits(input) {
            return Err(input.new_custom_error(()));
        }
        // Only the conditional group rules, `@layer`, `@scope`, and `@starting-style` are valid in a style rule.
        let nests = |name: &str| matches!(name, "media" | "supports" | "container" | "layer" | "scope" | "starting-style");
        if self.nest.is_some() && !nests(&name.to_ascii_lowercase()) {
            return Err(input.new_custom_error(()));
        }
        Ok(match name.to_ascii_lowercase().as_str() {
            "media" => AtPrelude::Media(MediaList::parse(input)),
            "import" => {
                let url = input.expect_url_or_string()?.to_string();
                let layer = if input.try_parse(|i| i.expect_ident_matching("layer")).is_ok() {
                    Some(None)
                } else {
                    input
                        .try_parse(|i| {
                            i.expect_function_matching("layer")?;
                            i.parse_nested_block(|i| {
                                let name = parse_layer_name(i)?;
                                i.expect_exhausted()?;
                                Ok(name)
                            })
                        })
                        .ok()
                        .map(Some)
                };
                // `supports()` after the URL is not implemented: the media list then fails to parse and the import
                // does not apply.
                let start = input.position();
                while input.next().is_ok() {}
                AtPrelude::Import(url, layer, input.slice_from(start).trim_ascii().into())
            }
            "font-face" => AtPrelude::FontFace,
            "position-try" => {
                let name = crate::style::parse_dashed(input).map_err(|_| input.new_custom_error(()))?;
                input.expect_exhausted()?;
                AtPrelude::PositionTry(Rc::from(&*name))
            }
            "keyframes" | "-webkit-keyframes" => {
                let name = match input.next()?.clone() {
                    Token::Ident(name) if keyframes_name(&name) => name.to_string(),
                    Token::QuotedString(name) => name.to_string(),
                    _ => return Err(input.new_custom_error(())),
                };
                input.expect_exhausted()?;
                AtPrelude::Keyframes(name)
            }
            "supports" => AtPrelude::Supports(supports_condition(input, self.fonts).unwrap_or(false)),
            "scope" => {
                // In another `@scope` rule, the start has scoped selectors of that rule. In a style rule, it has nested
                // selectors.
                let relative = match (&self.nest, &self.scope) {
                    (Some(_), _) => ParseRelative::ForNesting,
                    (None, Some(_)) => ParseRelative::ForScope,
                    (None, None) => ParseRelative::No,
                };
                let start = if input.try_parse(|i| i.expect_parenthesis_block()).is_ok() { Some(scope_bound(input, relative)?) } else { None };
                let mut bytes = start.as_ref().map_or(0, |list| super::bytes::list_bytes(list, &mut self.long));
                let start = start.map(|list| self.nest.as_ref().map_or(list.clone(), |n| n.resolve(&list).list));
                let end = if input.try_parse(|i| i.expect_ident_matching("to")).is_ok() {
                    input.expect_parenthesis_block()?;
                    Some(scope_bound(input, ParseRelative::ForScope)?)
                } else {
                    None
                };
                input.expect_exhausted()?;
                bytes += end.as_ref().map_or(0, |list| super::bytes::list_bytes(list, &mut self.long));
                AtPrelude::Scope(start, end, bytes)
            }
            "container" => AtPrelude::Container(super::container::parse_prelude(input).ok_or_else(|| input.new_custom_error(()))?),
            "starting-style" => {
                input.expect_exhausted()?;
                AtPrelude::StartingStyle
            }
            "counter-style" => match super::counter::parse_rule_name(input, self.source == super::counter::Source::Predefined) {
                Ok(name) => AtPrelude::CounterStyle(name),
                Err(()) => return Err(input.new_custom_error(())),
            },
            "font-feature-values" => AtPrelude::FeatureValues(super::feature_values::parse_families(input).ok_or_else(|| input.new_custom_error(()))?),
            "function" => AtPrelude::Function(Signature::parse(input).ok_or_else(|| input.new_custom_error(()))?),
            "property" => {
                let name = input.expect_ident()?.to_string();
                input.expect_exhausted()?;
                AtPrelude::Property(name)
            }
            "layer" => {
                if input.is_exhausted() {
                    AtPrelude::Layer(Vec::new())
                } else {
                    AtPrelude::Layer(input.parse_comma_separated(parse_layer_name)?)
                }
            }
            _ => {
                while input.next().is_ok() {}
                AtPrelude::Skip
            }
        })
    }

    fn rule_without_block(&mut self, prelude: AtPrelude, _start: &ParserState) -> Result<(), ()> {
        match prelude {
            AtPrelude::Import(url, layer, media) => {
                let layer = match layer {
                    Some(name) => {
                        let own = name.unwrap_or_else(|| vec![anonymous_segment()]);
                        let name = self.full_name(&own);
                        // The import keeps the segments, also if the sheet has the name already.
                        self.sheet.count.add(own.iter().map(|s| shared_text(s)).sum());
                        self.declare_layer(&name, 0);
                        name
                    }
                    None => self.layer.clone(),
                };
                self.sheet.count.add(std::mem::size_of::<Import>() + url.deep() + shared_text(&media) + layer.capacity() * std::mem::size_of::<Rc<str>>() + BLOCK);
                self.sheet.imports.push(Import {
                    url,
                    media,
                    layer,
                    decls_before: self.sheet.layer_decls.len(),
                });
            }
            // The statement form: `@layer a, b.c;`.
            AtPrelude::Layer(names) if !names.is_empty() && self.nest.is_none() => {
                for own in names {
                    let name = self.full_name(&own);
                    self.declare_layer(&name, own.len());
                    if count::full() {
                        break;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn parse_block<'t>(
        &mut self,
        prelude: AtPrelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<(), ParseError<'i, ()>> {
        self.flush_bare();
        match prelude {
            AtPrelude::Media(list) => {
                self.media.push(Kept::new(list));
                self.nested(input);
                self.media.pop();
            }
            AtPrelude::Supports(true) => self.nested(input),
            AtPrelude::Scope(start, end, bytes) => {
                self.sheet.implicit_scope |= start.is_none();
                let outer = self.scope.take();
                self.scope = Some(Kept::new(Scope { start, end, outer: outer.clone() }));
                // `&` in the rules of the scope is the scoping root.
                let nest = self.nest.take();
                self.nested_in(bytes, input);
                (self.scope, self.nest) = (outer, nest);
            }
            AtPrelude::Container(queries) => {
                let outer = self.container.take();
                self.container = Some(Kept::new(ContainerRule { queries, outer: outer.clone() }));
                self.nested(input);
                self.container = outer;
            }
            AtPrelude::StartingStyle => {
                let outer = std::mem::replace(&mut self.starting, true);
                self.nested(input);
                self.starting = outer;
            }
            // The block form has one name or none.
            AtPrelude::Layer(mut names) if names.len() <= 1 => {
                let own = names.pop().unwrap_or_else(|| vec![anonymous_segment()]);
                let name = self.full_name(&own);
                let index = self.declare_layer(&name, own.len());
                let outer = (std::mem::replace(&mut self.layer, name), self.layer_index.replace(index));
                self.nested(input);
                (self.layer, self.layer_index) = outer;
            }
            AtPrelude::FontFace => {
                let descriptors = parse_descriptors(input);
                // A sheet with more rules than the limit keeps the first ones (`crate::font::MAX_FONT_FACE_RULES`).
                if self.sheet.font_faces.len() < crate::font::MAX_FONT_FACE_RULES {
                    self.sheet.font_faces.extend(FontFaceRule::from_descriptors(&descriptors, self.media.clone()).map(Kept::new));
                }
            }
            AtPrelude::CounterStyle(name) => {
                // The descriptors have the syntax of the descriptors of `@font-face`: a name and a value.
                let descriptors = parse_descriptors(input);
                // A sheet with more rules than the limit keeps the first ones.
                if self.sheet.counter_styles.len() < super::counter::MAX_COUNTER_STYLE_RULES {
                    let rule = CounterStyleRule::from_descriptors(name, &descriptors, self.media.clone(), self.layer_index, self.source);
                    self.sheet.counter_styles.extend(rule.map(Kept::new));
                }
            }
            AtPrelude::Property(name) => {
                let descriptors = parse_descriptors(input);
                // A sheet with more rules than the limit keeps the first ones.
                if self.sheet.properties.len() < super::registered::MAX_PROPERTY_RULES {
                    let registration = Registration::from_descriptors(&name, &descriptors);
                    self.sheet.properties.extend(registration.map(|r| Kept::new(PropertyRule { registration: Kept::new(r), media: self.media.clone(), layer: self.layer_index })));
                }
            }
            AtPrelude::FeatureValues(families) => {
                if !self.fits(input) {
                    return Err(input.new_custom_error(()));
                }
                let rule = super::feature_values::FeatureValuesRule::parse(families, self.media.clone(), self.layer_index, input);
                self.sheet.feature_values.push(Kept::new(rule));
            }
            AtPrelude::Function(signature) => {
                let mut parser = FunctionParser { media: Vec::new(), body: Vec::new(), held: Tally::default() };
                parser.read(input);
                self.sheet.functions.push(Kept::new(FunctionRule { signature, body: parser.body, media: self.media.clone(), layer: self.layer_index }));
            }
            AtPrelude::PositionTry(name) => {
                let mut declarations = parse_declaration_block(input, false, Owner::Sheet);
                declarations.retain(|d| !d.important && super::properties::position_try_takes(&d.decl));
                self.sheet.position_tries.push(Kept::new(PositionTryRule { name, declarations, media: self.media.clone(), layer: self.layer_index }));
            }
            AtPrelude::Keyframes(name) => {
                let mut frames = Vec::new();
                let mut held = Tally::default();
                let mut parser = KeyframeParser { quirk: self.quirk };
                for list in RuleBodyParser::new(input, &mut parser).flatten() {
                    held.add(std::mem::size_of_val(&*list));
                    frames.extend(list);
                    if crate::count::full() {
                        break;
                    }
                }
                // A stable sort: keyframes with the same offset keep the order of the rule.
                frames.sort_by(|a, b| a.offset.total_cmp(&b.offset));
                self.sheet.keyframes.push(Kept::new(Keyframes { name, frames, media: self.media.clone(), layer: self.layer_index }));
            }
            AtPrelude::Supports(false) | AtPrelude::Skip | AtPrelude::Import(..) | AtPrelude::Layer(_) => {
                while input.next().is_ok() {}
            }
        }
        Ok(())
    }
}

/// Parses the selectors in the parentheses of the prelude of an `@scope` rule.
fn scope_bound<'i>(input: &mut Parser<'i, '_>, relative: ParseRelative) -> Result<SelectorList<Impl>, ParseError<'i, ()>> {
    input.parse_nested_block(|i| parse_scope_bounds(i, relative).map_err(|_| i.new_custom_error(())))
}

/// The offsets in the selector of a keyframe.
pub(super) fn keyframe_offsets<'i>(input: &mut Parser<'i, '_>) -> Result<Vec<f32>, ParseError<'i, ()>> {
    input.parse_comma_separated(|i| match i.next()?.clone() {
        Token::Ident(word) if word.eq_ignore_ascii_case("from") => Ok(0.0),
        Token::Ident(word) if word.eq_ignore_ascii_case("to") => Ok(1.0),
        Token::Percentage { unit_value, .. } if (0.0..=1.0).contains(&unit_value) => Ok(unit_value),
        _ => Err(i.new_custom_error(())),
    })
}

/// The parser of the keyframes in the block of an `@keyframes` rule.
struct KeyframeParser {
    quirk: bool,
}

impl<'i> QualifiedRuleParser<'i> for KeyframeParser {
    /// The offsets of the selector: `from`, `to`, and percentages.
    type Prelude = Vec<f32>;
    type QualifiedRule = Vec<Keyframe>;
    type Error = ();

    fn parse_prelude<'t>(&mut self, input: &mut Parser<'i, 't>) -> Result<Vec<f32>, ParseError<'i, ()>> {
        let state = input.state();
        let start = input.position();
        while input.next().is_ok() {}
        if !super::bytes::prelude_fits(input.slice_from(start)) {
            return Err(input.new_custom_error(()));
        }
        input.reset(&state);
        keyframe_offsets(input)
    }

    fn parse_block<'t>(
        &mut self,
        offsets: Vec<f32>,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Vec<Keyframe>, ParseError<'i, ()>> {
        use super::properties::{Prop, Sv};
        let (mut easing, mut composition) = (None, None);
        let mut declarations = Vec::new();
        for d in parse_declaration_block(input, self.quirk, Owner::Sheet) {
            match &d.decl {
                _ if d.important => {}
                // `all` sets no property of a keyframe, as in Chrome.
                Decl::All(_) => {}
                Decl::WithVar(name, ..) if name == "all" => {}
                Decl::Longhand(Prop::AnimationTimingFunction, PValue::Value(Sv::List(list))) => {
                    if let Some(Sv::Easing(e)) = list.first() {
                        easing = Some(e.clone());
                    }
                }
                Decl::Longhand(Prop::AnimationComposition, PValue::Value(Sv::List(list))) => {
                    if let Some(Sv::Kw(k)) = list.first() {
                        composition = crate::style::AnimationComposition::from_kw(k);
                    }
                }
                Decl::Longhand(p, _) if p.name().starts_with("animation-") || p.name().starts_with("transition-") => {}
                _ => declarations.push(d),
            }
        }
        let declarations = Kept::new(declarations);
        Ok(offsets.into_iter().map(|offset| Keyframe { offset, easing: easing.clone(), composition, declarations: declarations.clone() }).collect())
    }
}

impl<'i> AtRuleParser<'i> for KeyframeParser {
    type Prelude = ();
    type AtRule = Vec<Keyframe>;
    type Error = ();
}

impl<'i> DeclarationParser<'i> for KeyframeParser {
    type Declaration = Vec<Keyframe>;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, Vec<Keyframe>, ()> for KeyframeParser {
    fn parse_declarations(&self) -> bool {
        false
    }
    fn parse_qualified(&self) -> bool {
        true
    }
}

/// The parser of the body of an `@function` rule: declarations, `@media`, and `@supports`. The other rules do not apply.
struct FunctionParser {
    media: Vec<Kept<MediaList>>,
    body: Vec<Local>,
    /// The bytes of `body` until the rule exists.
    held: Tally,
}

impl FunctionParser {
    fn read(&mut self, input: &mut Parser) {
        if crate::guard::stack_low() {
            return;
        }
        let mut iter = RuleBodyParser::new(input, self);
        while iter.next().is_some() && !count::full() {}
    }
}

impl<'i> DeclarationParser<'i> for FunctionParser {
    type Declaration = ();
    type Error = ();
    fn parse_value<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>, _start: &ParserState) -> Result<(), ParseError<'i, ()>> {
        let start = input.position();
        while input.next().is_ok() {}
        super::functions::add_local(&mut self.body, &name, input.slice_from(start), &self.media);
        self.held.add(std::mem::size_of::<Local>() + self.media.deep());
        Ok(())
    }
}

impl<'i> AtRuleParser<'i> for FunctionParser {
    /// The media list, or the answer of `@supports`.
    type Prelude = Result<MediaList, bool>;
    type AtRule = ();
    type Error = ();

    fn parse_prelude<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>) -> Result<Self::Prelude, ParseError<'i, ()>> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "media" => Ok(MediaList::parse(input)),
            "supports" => Err(supports_condition(input, FontFormats::NONE).unwrap_or(false)),
            _ => {
                while input.next().is_ok() {}
                Err(false)
            }
        })
    }

    fn parse_block<'t>(&mut self, prelude: Self::Prelude, _start: &ParserState, input: &mut Parser<'i, 't>) -> Result<(), ParseError<'i, ()>> {
        match prelude {
            Ok(list) => {
                self.media.push(Kept::new(list));
                self.read(input);
                self.media.pop();
            }
            Err(true) => self.read(input),
            Err(false) => while input.next().is_ok() {},
        }
        Ok(())
    }
}

impl<'i> QualifiedRuleParser<'i> for FunctionParser {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (), ()> for FunctionParser {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

/// Reads the descriptors of a block: the name in lower case, and the text of the value. It stops at the layout limit.
fn parse_descriptors(input: &mut Parser) -> Vec<(String, String)> {
    let mut parser = FontFaceParser;
    let mut held = Tally::default();
    let mut out = Vec::new();
    for one in RuleBodyParser::new(input, &mut parser).flatten() {
        held.add(std::mem::size_of_val(&one) + one.deep());
        out.push(one);
        if count::full() {
            break;
        }
    }
    out
}

struct FontFaceParser;

impl<'i> DeclarationParser<'i> for FontFaceParser {
    type Declaration = (String, String);
    type Error = ();
    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _start: &ParserState,
    ) -> Result<(String, String), ParseError<'i, ()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let (name, value) = (name.to_ascii_lowercase(), input.slice_from(start).trim_ascii());
        if !super::bytes::value_fits(&name, value, Owner::Sheet) {
            return Err(input.new_custom_error(()));
        }
        Ok((name, value.to_string()))
    }
}

impl<'i> AtRuleParser<'i> for FontFaceParser {
    type Prelude = ();
    type AtRule = (String, String);
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for FontFaceParser {
    type Prelude = ();
    type QualifiedRule = (String, String);
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (String, String), ()> for FontFaceParser {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

impl<'i> QualifiedRuleParser<'i> for RuleParser<'_> {
    type Prelude = RuleSelectors;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<RuleSelectors, ParseError<'i, ()>> {
        if !self.fits(input) {
            return Err(input.new_custom_error(()));
        }
        let parse = match (&self.nest, &self.scope) {
            (Some(_), _) => parse_nested_selectors,
            (None, Some(_)) => parse_scoped_selectors,
            (None, None) => parse_selectors,
        };
        let list = parse(input).map_err(|_| input.new_custom_error(()))?;
        // The selectors with the list of the parent in them have the same bytes: they share that list.
        let bytes = super::bytes::list_bytes(&list, &mut self.long);
        let mut selectors = self.nest.as_ref().map_or_else(|| RuleSelectors::from(list.clone()), |nest| nest.resolve(&list));
        selectors.bytes = bytes + selectors.weights.as_ref().map_or(0, |w| 2 * std::mem::size_of::<usize>() + BLOCK + std::mem::size_of_val(&**w));
        Ok(selectors)
    }

    fn parse_block<'t>(
        &mut self,
        selectors: RuleSelectors,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<(), ParseError<'i, ()>> {
        self.flush_bare();
        let bytes = selectors.bytes;
        let nest = Nest::new(selectors, self.nest.as_deref());
        if nest.depth > MAX_STYLE_NESTING {
            while input.next().is_ok() {}
            return Ok(());
        }
        let nest = Rc::new(nest);
        let outer = self.nest.replace(nest.clone());
        let rules = self.sheet.rules.len();
        self.nested_in(bytes, input);
        if self.sheet.rules.len() > rules {
            self.sheet.count.add(nest.parent_bytes());
        }
        self.nest = outer;
        Ok(())
    }
}

/// Parses the text of the predefined counter styles (`super::counter`).
pub(crate) fn parse_predefined_counter_styles(css: &str) -> Vec<Kept<CounterStyleRule>> {
    // The table is a value of the thread (`crate::count`).
    let _outside = crate::count::outside();
    parse_sheet(css, false, Source::Predefined, FontFormats::NONE).counter_styles
}

/// Parses the text of one `@counter-style` rule for `CSSCounterStyleRule`. `None`: the text is not such a rule.
/// A rule that defines no counter style is a rule here.
pub(crate) fn parse_counter_style_rule(css: &str) -> Option<Kept<CounterStyleRule>> {
    let mut rules = parse_sheet(css, false, Source::Cssom, FontFormats::NONE).counter_styles;
    (rules.len() == 1).then(|| rules.pop()).flatten()
}

/// Parses the text of one `@property` rule for `CSSPropertyRule`. `None`: the text is not such a rule.
pub(crate) fn parse_property_rule(css: &str) -> Option<Kept<Registration>> {
    let mut rules = parse_sheet(css, false, Source::Cssom, FontFormats::NONE).properties;
    (rules.len() == 1).then(|| rules.remove(0).registration.clone())
}

/// Parses a style sheet. Rules and declarations that are not valid are dropped.
/// `quirk` permits lengths without a unit (quirks mode).
pub fn parse_stylesheet(css: &str, quirk: bool) -> Stylesheet {
    parse_page_stylesheet(css, quirk, FontFormats::NONE)
}

/// The same as `parse_stylesheet`, for a page that reads the font files with the formats `fonts`.
pub(crate) fn parse_page_stylesheet(css: &str, quirk: bool, fonts: FontFormats) -> Stylesheet {
    parse_sheet(css, quirk, Source::Page, fonts)
}

fn parse_sheet(css: &str, quirk: bool, source: Source, fonts: FontFormats) -> Stylesheet {
    let mut sheet = Stylesheet::default();
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let mut rules = RuleParser {
        sheet: &mut sheet,
        media: Vec::new(),
        quirk,
        layer: Vec::new(),
        layer_index: None,
        names: HashMap::new(),
        declared: HashSet::new(),
        starting: false,
        source,
        scope: None,
        container: None,
        nest: None,
        bare: Vec::new(),
        bare_bytes: Tally::default(),
        long: Default::default(),
        len: css.len(),
        fonts,
    };
    rules.nested(&mut parser);
    sheet.settle();
    sheet
}
