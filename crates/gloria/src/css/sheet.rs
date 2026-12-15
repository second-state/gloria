//! Style sheets: rules, at-rules, and media queries.

use super::font_face::FontFaceRule;
use super::properties::{has_var, parse_property, Decl, Declaration};
use super::select::{parse_selectors, Impl};
use super::values::{dimension, parse_ident, parse_len, Ctx, Len};
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use selectors::SelectorList;
use crate::style::Easing;
use std::rc::Rc;

/// The numbers that media queries read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Device {
    /// The width of the viewport in CSS pixels.
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
    /// True if the user asked for less motion: `(prefers-reduced-motion: reduce)` matches.
    pub reduced_motion: bool,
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
    /// A feature with a fixed answer.
    Const(bool),
    /// All of the features: a list with `and`, or a range with two limits (`400px < width <= 700px`).
    All(Vec<Feature>),
    /// One or more of the features: a list with `or`.
    Any(Vec<Feature>),
    Not(Box<Feature>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cmp {
    Min,
    Max,
    Eq,
    Lt,
    Gt,
}

impl Cmp {
    fn eval(self, actual: f32, wanted: f32) -> bool {
        match self {
            Cmp::Min => actual >= wanted,
            Cmp::Max => actual <= wanted,
            Cmp::Eq => (actual - wanted).abs() < 0.01,
            Cmp::Lt => actual < wanted,
            Cmp::Gt => actual > wanted,
        }
    }
    fn flip(self) -> Cmp {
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

    pub fn parse(input: &mut Parser) -> MediaList {
        let mut queries = Vec::new();
        if input.is_exhausted() {
            return MediaList { queries };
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
            queries.push(query);
            if input.next().is_err() {
                break;
            }
        }
        MediaList { queries }
    }

    pub fn matches(&self, device: &Device) -> bool {
        self.queries.is_empty()
            || self.queries.iter().any(|q| {
                let m = q.type_matches && q.features.iter().all(|f| f.eval(device));
                m != q.negated
            })
    }
}

impl Feature {
    fn eval(&self, d: &Device) -> bool {
        match self {
            Feature::Width(c, v) => c.eval(d.width, *v),
            Feature::Height(c, v) => c.eval(d.height, *v),
            Feature::AspectRatio(c, v) => c.eval(d.width / d.height.max(1.0), *v),
            Feature::Resolution(c, v) => c.eval(d.device_pixel_ratio, *v),
            Feature::Orientation(portrait) => (d.height >= d.width) == *portrait,
            Feature::ReducedMotion(reduce) => d.reduced_motion == *reduce,
            Feature::Const(b) => *b,
            Feature::All(list) => list.iter().all(|f| f.eval(d)),
            Feature::Any(list) => list.iter().any(|f| f.eval(d)),
            Feature::Not(f) => !f.eval(d),
        }
    }
}

fn parse_query(input: &mut Parser) -> Result<MediaQuery, ()> {
    let mut q = MediaQuery {
        negated: false,
        type_matches: true,
        features: Vec::new(),
    };
    let mut need_and = false;
    let mut has_type = false;
    if let Ok(word) = input.try_parse(parse_ident) {
        let mut word = word;
        if word == "not" || word == "only" {
            q.negated = word == "not";
            // Without a media type, the form is `not (feature)`.
            word = input.try_parse(parse_ident).unwrap_or_default();
        }
        if !word.is_empty() {
            q.type_matches = matches!(word.as_str(), "all" | "screen");
            need_and = true;
            has_type = true;
        }
    }
    if need_and && !input.is_exhausted() {
        input.expect_ident_matching("and").map_err(|_| ())?;
    }
    if !input.is_exhausted() {
        // A query with a media type or with `not` has only `and` between its features.
        q.features.push(parse_condition(input, !has_type && !q.negated, 0)?);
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
    let ctx = Ctx {
        em: 16.0,
        rem: 16.0,
        vw: 0.0,
        vh: 0.0,
    };
    // A length with a math function: `calc(1rem * 2 + 31rem)`, `min()`, `max()`, `clamp()`.
    let state = input.state();
    if matches!(input.next(), Ok(Token::Function(_))) {
        input.reset(&state);
        return parse_len(input, false, false).map(|l| l.to_px(&ctx, 0.0)).map_err(|_| ());
    }
    input.reset(&state);
    match input.next().map_err(|_| ())?.clone() {
        Token::Number { value, .. } => {
            if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                let d = input.expect_number().map_err(|_| ())?;
                return Ok(value / d.max(0.0001));
            }
            Ok(value)
        }
        Token::Dimension {
            value, ref unit, ..
        } => match unit.to_ascii_lowercase().as_str() {
            "dppx" | "x" => Ok(value),
            "dpi" => Ok(value / 96.0),
            "dpcm" => Ok(value * 2.54 / 96.0),
            u => dimension(value, u)
                .map(|l: Len| l.to_px(&ctx, 0.0))
                .ok_or(()),
        },
        _ => Err(()),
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
            _ => return Err(()),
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
        // A feature without a value is true if its value is not zero or `none`.
        return Ok(Feature::Const(
            matches!(
                name.as_str(),
                "width"
                    | "height"
                    | "color"
                    | "hover"
                    | "pointer"
                    | "any-hover"
                    | "any-pointer"
                    | "grid"
                    | "resolution"
            ) && name != "grid",
        ));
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
                ("prefers-color-scheme", w) => Feature::Const(w == "light"),
                ("prefers-reduced-motion", "reduce") => Feature::ReducedMotion(true),
                ("prefers-reduced-motion", "no-preference") => Feature::ReducedMotion(false),
                ("prefers-contrast", w) => Feature::Const(w == "no-preference"),
                ("hover" | "any-hover", w) => Feature::Const(w == "hover"),
                ("pointer" | "any-pointer", w) => Feature::Const(w == "fine"),
                ("display-mode", w) => Feature::Const(w == "browser"),
                ("scripting", w) => Feature::Const(w == "none"),
                _ => Feature::Const(false),
            });
        }
        let v = feature_value(input)?;
        let base = if base == "device-pixel-ratio" {
            "resolution"
        } else {
            base
        };
        return match base {
            "color" | "monochrome" | "color-index" => Ok(Feature::Const(
                cmp.eval(if base == "color" { 8.0 } else { 0.0 }, v),
            )),
            _ => make(base, cmp, v),
        };
    }
    // The range form with the name first: `width >= 600px`.
    let cmp = parse_cmp(input)?;
    let v = feature_value(input)?;
    make(&name, cmp, v)
}

fn parse_cmp(input: &mut Parser) -> Result<Cmp, ()> {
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
    pub selectors: SelectorList<Impl>,
    pub declarations: Rc<Vec<Declaration>>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Rc<MediaList>>,
}

pub struct Import {
    pub url: String,
    pub media: Rc<MediaList>,
}

/// One keyframe of an `@keyframes` rule.
pub struct Keyframe {
    /// The place of the keyframe in one iteration: 0 for `from` and 1 for `to`.
    pub offset: f32,
    /// The value of `animation-timing-function` in the keyframe. It applies from this keyframe to the next one.
    pub easing: Option<Easing>,
    /// The declarations without `!important` and without the animation properties.
    pub declarations: Vec<Declaration>,
}

/// An `@keyframes` rule. The keyframes are in the order of their offsets.
pub struct Keyframes {
    pub name: String,
    pub frames: Vec<Keyframe>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Rc<MediaList>>,
}

#[derive(Default)]
pub struct Stylesheet {
    pub rules: Vec<StyleRule>,
    pub keyframes: Vec<Rc<Keyframes>>,
    pub imports: Vec<Import>,
    /// The `@font-face` rules that are valid (`super::font_face`).
    pub font_faces: Vec<Rc<FontFaceRule>>,
}

impl Stylesheet {
    /// Makes the URLs of the sheet absolute: the `@import` rules, the `background-image` values, and the files
    /// of the `@font-face` rules.
    /// A URL in a declaration with `var()` stays as written.
    pub fn resolve_urls(&mut self, base: &str) {
        use crate::css::properties::{Decl, PValue, Sv};
        use crate::style::BgImage;
        for import in &mut self.imports {
            import.url = crate::navigate::resolve(base, &import.url);
        }
        for face in &mut self.font_faces {
            let Some(face) = Rc::get_mut(face) else { continue };
            for source in &mut face.sources {
                source.url = crate::navigate::resolve(base, &source.url);
            }
        }
        for rule in &mut self.rules {
            let Some(decls) = Rc::get_mut(&mut rule.declarations) else { continue };
            for d in decls {
                if let Decl::Longhand(_, PValue::Value(Sv::Image(BgImage::Url(u)))) = &mut d.decl {
                    *u = crate::navigate::resolve(base, u);
                }
            }
        }
    }
}

struct DeclParser {
    quirk: bool,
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
        parse_declaration(&name, raw, self.quirk).ok_or_else(|| input.new_custom_error(()))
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

/// Parses one declaration from the name and the text of the value. Returns `None` if the declaration is not valid.
pub fn parse_declaration(name: &str, raw: &str, quirk: bool) -> Option<Vec<Declaration>> {
    if super::nests_too_deep(raw) {
        return None;
    }
    let mut value = raw.trim_ascii();
    let mut important = false;
    if let Some(bang) = value.rfind('!') {
        if value[bang + 1..].trim_ascii().eq_ignore_ascii_case("important") {
            important = true;
            value = value[..bang].trim_ascii_end();
        }
    }
    if name.starts_with("--") {
        return Some(vec![Declaration {
            decl: Decl::Custom(name.to_string(), value.to_string()),
            important,
            logical: false,
        }]);
    }
    let name = name.to_ascii_lowercase();
    let logical = super::properties::is_inline_logical(&name);
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    if has_var(&mut parser) {
        let canonical = super::properties::canonical_name(&name);
        if super::properties::Prop::from_name(canonical).is_none()
            && super::properties::shorthand(canonical).is_none()
        {
            return None;
        }
        return Some(vec![Declaration {
            decl: Decl::WithVar(canonical.to_string(), value.to_string()),
            important,
            logical,
        }]);
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut out = Vec::new();
    parse_property(&name, &mut parser, quirk, &mut out).ok()?;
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

fn parse_declaration_block(input: &mut Parser, quirk: bool) -> Vec<Declaration> {
    let mut parser = DeclParser { quirk };
    let mut out = Vec::new();
    for decls in RuleBodyParser::new(input, &mut parser).flatten() {
        out.extend(decls);
    }
    out
}

/// Parses the text of a `style` attribute.
pub fn parse_style_attribute(text: &str, quirk: bool) -> Vec<Declaration> {
    let mut input = ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    parse_declaration_block(&mut parser, quirk)
}

enum AtPrelude {
    Media(MediaList),
    Import(String, MediaList),
    FontFace,
    /// `@keyframes` with the name of the animation.
    Keyframes(String),
    Supports(bool),
    /// A rule with a block of rules that always applies (`@layer`, `@document`).
    Group,
    /// A rule that is read and dropped.
    Skip,
}

struct RuleParser<'a> {
    sheet: &'a mut Stylesheet,
    media: Vec<Rc<MediaList>>,
    quirk: bool,
}

impl RuleParser<'_> {
    fn nested(&mut self, input: &mut Parser) {
        // Rules that nest too deep for the stack (`gloria_js::guard`) are dropped.
        if crate::guard::stack_low() {
            return;
        }
        let mut iter = StyleSheetParser::new(input, self);
        while iter.next().is_some() {}
    }
}

/// True if the engine implements the declaration: the parser accepts it, and layout or paint reads the value.
pub fn supports_declaration(name: &str, value: &str) -> bool {
    parse_declaration(name, value, false).is_some_and(|d| super::properties::has_effect(name, value, &d))
}

/// Evaluates the text of a condition of `@supports` (`CSS.supports`).
pub fn supports_text(condition: &str) -> bool {
    let mut input = ParserInput::new(condition);
    let mut parser = Parser::new(&mut input);
    supports_condition(&mut parser)
}

/// Evaluates the condition of `@supports`.
fn supports_condition(input: &mut Parser) -> bool {
    if crate::guard::stack_low() {
        return false;
    }
    let mut result: Option<bool> = None;
    let mut negate_next = false;
    let mut op_and = true;
    while let Ok(token) = input.next().cloned() {
        match token {
            Token::Ident(ref word) => match word.to_ascii_lowercase().as_str() {
                "not" => negate_next = true,
                "and" => op_and = true,
                "or" => op_and = false,
                _ => return false,
            },
            Token::ParenthesisBlock => {
                let inner: Result<bool, ParseError<()>> = input.parse_nested_block(|i| {
                    let state = i.state();
                    if let Ok(name) = i.expect_ident_cloned() {
                        if i.expect_colon().is_ok() {
                            let start = i.position();
                            while i.next().is_ok() {}
                            return Ok(supports_declaration(&name, i.slice_from(start)));
                        }
                    }
                    i.reset(&state);
                    Ok(supports_condition(i))
                });
                let mut v = inner.unwrap_or(false);
                if negate_next {
                    v = !v;
                    negate_next = false;
                }
                result = Some(match result {
                    None => v,
                    Some(r) if op_and => r && v,
                    Some(r) => r || v,
                });
            }
            Token::Function(_) => {
                // `selector()` and `font-tech()` are not evaluated: the answer is false.
                let _: Result<(), ParseError<()>> = input.parse_nested_block(|i| {
                    while i.next().is_ok() {}
                    Ok(())
                });
                negate_next = false;
                result = Some(match result {
                    None => false,
                    Some(r) if op_and => false && r,
                    Some(r) => r,
                });
            }
            _ => return false,
        }
    }
    result.unwrap_or(false)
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
        Ok(match name.to_ascii_lowercase().as_str() {
            "media" => AtPrelude::Media(MediaList::parse(input)),
            "import" => {
                let url = input.expect_url_or_string()?.to_string();
                // `layer()` and `supports()` after the URL are not implemented: the media list then fails to parse
                // and the import does not apply.
                AtPrelude::Import(url, MediaList::parse(input))
            }
            "font-face" => AtPrelude::FontFace,
            "keyframes" | "-webkit-keyframes" | "-moz-keyframes" => {
                let name = match input.next()?.clone() {
                    Token::Ident(name) | Token::QuotedString(name) => name.to_string(),
                    _ => return Err(input.new_custom_error(())),
                };
                input.expect_exhausted()?;
                AtPrelude::Keyframes(name)
            }
            "supports" => AtPrelude::Supports(supports_condition(input)),
            "layer" | "document" | "-moz-document" => {
                while input.next().is_ok() {}
                AtPrelude::Group
            }
            _ => {
                while input.next().is_ok() {}
                AtPrelude::Skip
            }
        })
    }

    fn rule_without_block(&mut self, prelude: AtPrelude, _start: &ParserState) -> Result<(), ()> {
        if let AtPrelude::Import(url, media) = prelude {
            self.sheet.imports.push(Import {
                url,
                media: Rc::new(media),
            });
        }
        Ok(())
    }

    fn parse_block<'t>(
        &mut self,
        prelude: AtPrelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<(), ParseError<'i, ()>> {
        match prelude {
            AtPrelude::Media(list) => {
                self.media.push(Rc::new(list));
                self.nested(input);
                self.media.pop();
            }
            AtPrelude::Supports(true) | AtPrelude::Group => self.nested(input),
            AtPrelude::FontFace => {
                let mut parser = FontFaceParser;
                let descriptors: Vec<(String, String)> = RuleBodyParser::new(input, &mut parser).flatten().collect();
                // A sheet with more rules than the limit keeps the first ones (`crate::font::MAX_FONT_FACE_RULES`).
                if self.sheet.font_faces.len() < crate::font::MAX_FONT_FACE_RULES {
                    self.sheet.font_faces.extend(FontFaceRule::from_descriptors(&descriptors, self.media.clone()).map(Rc::new));
                }
            }
            AtPrelude::Keyframes(name) => {
                let mut frames = Vec::new();
                let mut parser = KeyframeParser { quirk: self.quirk };
                for list in RuleBodyParser::new(input, &mut parser).flatten() {
                    frames.extend(list);
                }
                // A stable sort: keyframes with the same offset keep the order of the rule.
                frames.sort_by(|a, b| a.offset.total_cmp(&b.offset));
                self.sheet.keyframes.push(Rc::new(Keyframes { name, frames, media: self.media.clone() }));
            }
            AtPrelude::Supports(false) | AtPrelude::Skip | AtPrelude::Import(..) => {
                while input.next().is_ok() {}
            }
        }
        Ok(())
    }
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
        input.parse_comma_separated(|i| match i.next()?.clone() {
            Token::Ident(word) if word.eq_ignore_ascii_case("from") => Ok(0.0),
            Token::Ident(word) if word.eq_ignore_ascii_case("to") => Ok(1.0),
            Token::Percentage { unit_value, .. } if (0.0..=1.0).contains(&unit_value) => Ok(unit_value),
            _ => Err(i.new_custom_error(())),
        })
    }

    fn parse_block<'t>(
        &mut self,
        offsets: Vec<f32>,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Vec<Keyframe>, ParseError<'i, ()>> {
        use super::properties::{PValue, Prop, Sv};
        let mut easing = None;
        let mut declarations = Vec::new();
        for d in parse_declaration_block(input, self.quirk) {
            match &d.decl {
                _ if d.important => {}
                Decl::Longhand(Prop::AnimationTimingFunction, PValue::Value(Sv::List(list))) => {
                    if let Some(Sv::Easing(e)) = list.first() {
                        easing = Some(*e);
                    }
                }
                Decl::Longhand(p, _) if p.name().starts_with("animation-") || p.name().starts_with("transition-") => {}
                _ => declarations.push(d),
            }
        }
        Ok(offsets.into_iter().map(|offset| Keyframe { offset, easing, declarations: declarations.clone() }).collect())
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
        Ok((
            name.to_ascii_lowercase(),
            input.slice_from(start).trim_ascii().to_string(),
        ))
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
    type Prelude = SelectorList<Impl>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<SelectorList<Impl>, ParseError<'i, ()>> {
        parse_selectors(input).map_err(|_| input.new_custom_error(()))
    }

    fn parse_block<'t>(
        &mut self,
        selectors: SelectorList<Impl>,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<(), ParseError<'i, ()>> {
        let declarations = parse_declaration_block(input, self.quirk);
        self.sheet.rules.push(StyleRule {
            selectors,
            declarations: Rc::new(declarations),
            media: self.media.clone(),
        });
        Ok(())
    }
}

/// Parses a style sheet. Rules and declarations that are not valid are dropped.
/// `quirk` permits lengths without a unit (quirks mode).
pub fn parse_stylesheet(css: &str, quirk: bool) -> Stylesheet {
    let mut sheet = Stylesheet::default();
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let mut rules = RuleParser {
        sheet: &mut sheet,
        media: Vec::new(),
        quirk,
    };
    rules.nested(&mut parser);
    sheet
}
