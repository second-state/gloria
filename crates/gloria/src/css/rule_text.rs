//! The rules in a text, for the rule objects of the CSSOM (`js/globals.js`): the class of each rule, its text, and the
//! normal forms of its prelude (CSSOM, section 6.7.3, "serialize a CSS rule").
//!
//! The cascade does not use this module: it reads the texts of the rules with `css::sheet`. A rule that this parser gives
//! is a rule for the parser of the sheets too.

use super::select::{self, Impl};
use super::sheet::{self, MediaList};
use crate::host::FontFormats;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput, ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser,
    ToCss, Token,
};
use selectors::parser::ParseRelative;
use selectors::SelectorList;

/// The place of a list of rules. It decides which items are valid and what a selector can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A sheet, or a group rule in no style rule and in no `@scope` rule.
    Sheet,
    /// A style rule, or a group rule in it.
    Style,
    /// An `@scope` rule, or a group rule in it.
    Scope,
    /// An `@keyframes` rule.
    Keyframes,
    /// An `@page` rule: declarations and margin rules.
    Page,
    /// An `@function` rule, or a group rule in it.
    Function,
}

/// The margin rules of `@page` (CSS Paged Media 3, section 5).
const MARGINS: [&str; 16] = [
    "top-left-corner", "top-left", "top-center", "top-right", "top-right-corner", "bottom-left-corner", "bottom-left", "bottom-center", "bottom-right",
    "bottom-right-corner", "left-top", "left-middle", "left-bottom", "right-top", "right-middle", "right-bottom",
];

/// One rule, or the declarations between two rules (`nested`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RuleText {
    /// The name that selects the class of the object.
    pub kind: &'static str,
    /// The text for the parser of the sheets, with the end of each block.
    pub text: String,
    /// The index of the `{` of the block in UTF-16 units, or the length of the text of a rule without a block.
    pub open: usize,
    /// The texts for the members of the object. The first one of a rule with a block is the normal form of its prelude.
    pub parts: Vec<Option<String>>,
}

/// Why `insertRule` refuses a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    Syntax,
    /// The rule is valid, but not at this place.
    Hierarchy,
}

struct Rules<'a> {
    source: &'a str,
    place: Place,
    quirk: bool,
    out: Vec<RuleText>,
    /// The valid declarations before this place, until the next rule.
    bare: String,
    errors: usize,
    misplaced: bool,
}

/// The rules of a text that are valid at a place. The others are not in the result, as in `cssRules`.
pub(crate) fn rules(source: &str, place: Place, quirk: bool) -> Vec<RuleText> {
    parse(source, place, quirk).out
}

/// The one rule of a text, for `insertRule` and `appendRule`.
pub(crate) fn one_rule(source: &str, place: Place, quirk: bool) -> Result<RuleText, Refused> {
    let mut parsed = parse(source, place, quirk);
    if parsed.misplaced {
        return Err(Refused::Hierarchy);
    }
    match parsed.out.pop() {
        Some(rule) if parsed.out.is_empty() && (parsed.errors == 0 || matches!(rule.kind, "nested" | "function-declarations")) => Ok(rule),
        _ => Err(Refused::Syntax),
    }
}

fn parse(source: &str, place: Place, quirk: bool) -> Rules<'_> {
    let mut rules = Rules { source, place, quirk, out: Vec::new(), bare: String::new(), errors: 0, misplaced: false };
    let mut input = ParserInput::new(source);
    let mut input = Parser::new(&mut input);
    let mut errors = 0;
    if place == Place::Sheet {
        errors += StyleSheetParser::new(&mut input, &mut rules).filter(Result::is_err).count();
    } else {
        errors += RuleBodyParser::new(&mut input, &mut rules).filter(Result::is_err).count();
    }
    rules.errors = errors;
    rules.flush();
    rules
}

impl Rules<'_> {
    fn flush(&mut self) {
        // An `@page` rule keeps all its declarations before its margin rules.
        if self.place == Place::Page && self.out.first().is_some_and(|r| r.kind == "nested") {
            let text = std::mem::take(&mut self.bare);
            self.out[0].text.push_str(&text);
        } else if self.place == Place::Page && !self.bare.is_empty() {
            let text = std::mem::take(&mut self.bare);
            self.out.insert(0, RuleText { kind: "nested", text, open: 0, parts: Vec::new() });
        } else if !self.bare.is_empty() {
            let text = std::mem::take(&mut self.bare);
            let kind = if self.place == Place::Function { "function-declarations" } else { "nested" };
            self.out.push(RuleText { kind, text, open: 0, parts: Vec::new() });
        }
    }

    /// Records a rule with a block. The parser is at the start of the block.
    fn block(&mut self, start: &ParserState, input: &mut Parser, kind: &'static str, parts: Vec<Option<String>>) {
        self.flush();
        let open = input.slice_from(start.position()).encode_utf16().count() - 1;
        while input.next_including_whitespace_and_comments().is_ok() {}
        let mut text = input.slice_from(start.position()).to_string();
        // At the end of the source the block can have no `}`, and a string, a comment, or a block in it can have no end.
        if self.source.as_bytes().get(input.position().byte_index()) == Some(&b'}') {
            text.push('}');
        } else {
            close(&mut text);
        }
        // The other members of these rules come from the parser of the sheets.
        self.out.push(RuleText { kind, text, open, parts });
    }
}

/// Adds the ends of the blocks, of the string, and of the comment that the text does not have.
fn close(text: &mut String) {
    let bytes = text.as_bytes();
    let mut open: Vec<u8> = Vec::new();
    let mut end = "";
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                // An escape at the end of the text is U+FFFD outside of a string.
                if i + 1 == bytes.len() {
                    end = "fffd ";
                }
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => match text[i + 2..].find("*/") {
                Some(at) => i += at + 3,
                None => {
                    end = "*/";
                    break;
                }
            },
            quote @ (b'"' | b'\'') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote && bytes[i] != b'\n' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i >= bytes.len() {
                    if i > bytes.len() {
                        text.pop();
                    }
                    end = if quote == b'"' { "\"" } else { "'" };
                    break;
                }
            }
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b'{' => open.push(b'}'),
            c @ (b')' | b']' | b'}') if open.last() == Some(&c) => {
                open.pop();
            }
            _ => {}
        }
        i += 1;
    }
    text.push_str(end);
    text.extend(open.iter().rev().map(|c| *c as char));
}

impl<'i> DeclarationParser<'i> for Rules<'_> {
    type Declaration = ();
    type Error = ();

    fn parse_value<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>, _start: &ParserState) -> Result<(), ParseError<'i, ()>> {
        let start = input.position();
        while input.next_including_whitespace_and_comments().is_ok() {}
        let value = input.slice_from(start);
        // The block of an `@page` rule has descriptors too: the style object drops what is not valid.
        let valid = match self.place {
            Place::Page => true,
            Place::Function => super::functions::is_local(&name, value),
            _ => sheet::parse_declaration(&name, value, self.quirk).is_some(),
        };
        if !valid {
            return Err(input.new_custom_error(()));
        }
        let mut text = value.to_string();
        close(&mut text);
        let _ = cssparser::serialize_identifier(&name, &mut self.bare);
        self.bare.push(':');
        self.bare.push_str(&text);
        self.bare.push(';');
        Ok(())
    }
}

impl<'i> RuleBodyItemParser<'i, (), ()> for Rules<'_> {
    fn parse_declarations(&self) -> bool {
        self.place != Place::Keyframes
    }
    fn parse_qualified(&self) -> bool {
        true
    }
}

impl<'i> QualifiedRuleParser<'i> for Rules<'_> {
    type Prelude = (&'static str, String);
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude<'t>(&mut self, input: &mut Parser<'i, 't>) -> Result<(&'static str, String), ParseError<'i, ()>> {
        if self.place == Place::Keyframes {
            return Ok(("keyframe", keyframe_selector(input).ok_or_else(|| input.new_custom_error(()))?));
        }
        if matches!(self.place, Place::Page | Place::Function) {
            return Err(input.new_custom_error(()));
        }
        Ok(("style", selector_list(input, self.place).ok_or_else(|| input.new_custom_error(()))?))
    }

    fn parse_block<'t>(&mut self, (kind, text): (&'static str, String), start: &ParserState, input: &mut Parser<'i, 't>) -> Result<(), ParseError<'i, ()>> {
        self.block(start, input, kind, vec![Some(text)]);
        Ok(())
    }
}

/// The prelude of an at-rule: the kind of the rule, and its texts.
struct AtPrelude {
    kind: &'static str,
    parts: Vec<Option<String>>,
}

impl<'i> AtRuleParser<'i> for Rules<'_> {
    type Prelude = AtPrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>) -> Result<AtPrelude, ParseError<'i, ()>> {
        let error = input.new_custom_error(());
        let name = name.to_ascii_lowercase();
        let nests = matches!(&*name, "media" | "supports" | "container" | "layer" | "scope" | "starting-style");
        if self.place == Place::Keyframes {
            return Err(error);
        }
        if self.place == Place::Style && !nests {
            self.misplaced |= matches!(&*name, "import" | "namespace" | "font-face" | "keyframes" | "-webkit-keyframes" | "page" | "property" | "counter-style" | "position-try" | "function" | "font-feature-values");
            return Err(error);
        }
        if self.place == Place::Function && !matches!(&*name, "media" | "supports" | "container") {
            return Err(error);
        }
        if self.place == Place::Page || MARGINS.contains(&&*name) {
            if self.place != Place::Page || !MARGINS.contains(&&*name) || input.expect_exhausted().is_err() {
                return Err(error);
            }
            return Ok(AtPrelude { kind: "margin", parts: vec![Some(name)] });
        }
        let start = input.position();
        let mut source = None;
        let (kind, parts) = match &*name {
            "media" => ("media", vec![Some(media_list(input).join(", "))]),
            "supports" => {
                let valid = sheet::supports_condition(input, FontFormats::NONE).is_some();
                while input.next().is_ok() {}
                let text = input.slice_from(start).trim_ascii().to_string();
                ("supports", vec![valid.then_some(text)])
            }
            "container" => {
                let texts = super::container::prelude_texts(input);
                ("container", texts.map_or(vec![None], |t| t.into_iter().map(Some).collect()))
            }
            "layer" if input.is_exhausted() => ("layer", vec![Some(String::new())]),
            "layer" => {
                let names = input.parse_comma_separated(sheet::parse_layer_name)?;
                ("layer", names.iter().map(|n| Some(identifiers(n))).collect())
            }
            "scope" => {
                // `&` in the limits is the scoping root.
                let start = if input.try_parse(|i| i.expect_parenthesis_block()).is_ok() { Some(scope_bound(input, self.place)?) } else { None };
                let end = if input.try_parse(|i| i.expect_ident_matching("to")).is_ok() {
                    input.expect_parenthesis_block()?;
                    Some(scope_bound(input, Place::Scope)?)
                } else {
                    None
                };
                let text = [start.as_ref().map(|s| format!("({s})")), end.as_ref().map(|s| format!("to ({s})"))];
                ("scope", vec![Some(text.into_iter().flatten().collect::<Vec<_>>().join(" ")), start, end])
            }
            "starting-style" => ("starting-style", vec![Some(String::new())]),
            "font-face" => ("font-face", vec![Some(String::new())]),
            "keyframes" | "-webkit-keyframes" => {
                let name = match input.next()? {
                    Token::Ident(name) if sheet::keyframes_name(name) => name.to_string(),
                    Token::QuotedString(name) => name.to_string(),
                    _ => return Err(error),
                };
                ("keyframes", vec![Some(identifier(&name)), Some(name)])
            }
            "position-try" => ("position-try", vec![crate::style::parse_dashed(input).ok().map(|n| identifier(&n))]),
            "function" => ("function", super::functions::Signature::parse(input).map_or(vec![None], |s| s.parts())),
            "page" => ("page", vec![page_selector(input)]),
            "property" | "counter-style" | "font-feature-values" => {
                // The parser of the sheets reads the rule (`$.propertyRule`, `$.counterRule`, `$.featureRule`).
                while input.next().is_ok() {}
                (["property", "counter-style", "font-feature-values"].into_iter().find(|n| *n == &*name).unwrap_or_default(), vec![Some(String::new())])
            }
            "namespace" => {
                let prefix = input.try_parse(|i| i.expect_ident_cloned()).ok().map(|p| p.to_string());
                let url = input.expect_url_or_string()?.to_string();
                let before = prefix.as_ref().map_or(String::new(), |p| identifier(p) + " ");
                source = Some(format!("@namespace {before}{};", url_text(&url)));
                ("namespace", vec![Some(url), Some(prefix.unwrap_or_default())])
            }
            "import" => {
                let url = input.expect_url_or_string()?.to_string();
                let mut text = format!("@import {}", url_text(&url));
                let mut layer = None;
                if input.try_parse(|i| i.expect_ident_matching("layer")).is_ok() {
                    text.push_str(" layer");
                    layer = Some(String::new());
                } else if let Ok(name) = input.try_parse(|i| -> Result<String, ParseError<'i, ()>> {
                    i.expect_function_matching("layer")?;
                    i.parse_nested_block(|i| Ok(identifiers(&sheet::parse_layer_name(i)?)))
                }) {
                    text.push_str(&format!(" layer({name})"));
                    layer = Some(name);
                }
                let supports = input.try_parse(|i| -> Result<String, ParseError<'i, ()>> {
                    i.expect_function_matching("supports")?;
                    i.parse_nested_block(|i| {
                        let start = i.position();
                        while i.next().is_ok() {}
                        Ok(i.slice_from(start).trim_ascii().to_string())
                    })
                });
                let supports = supports.ok().inspect(|s| text.push_str(&format!(" supports({s})")));
                let media = media_list(input).join(", ");
                if !media.is_empty() {
                    text.push(' ');
                }
                // A new media list goes to the end of the text.
                source = Some(text.clone() + &media + ";");
                ("import", vec![Some(text), Some(url), layer, supports, Some(media)])
            }
            _ => return Err(error),
        };
        if parts[0].is_none() {
            return Err(error);
        }
        input.expect_exhausted()?;
        Ok(match source {
            // A rule without a block. The last part is its text.
            Some(text) => AtPrelude { kind, parts: parts.into_iter().chain([Some(text)]).collect() },
            None => AtPrelude { kind, parts },
        })
    }

    fn rule_without_block(&mut self, prelude: AtPrelude, _start: &ParserState) -> Result<(), ()> {
        let AtPrelude { kind, mut parts } = prelude;
        let rule = match kind {
            "namespace" | "import" => {
                let text = parts.pop().flatten().unwrap_or_default();
                RuleText { kind, open: text.encode_utf16().count(), text, parts }
            }
            "layer" if self.place != Place::Style && parts[0].as_deref() != Some("") => {
                let names = parts.iter().flatten().map(String::as_str).collect::<Vec<_>>().join(", ");
                RuleText { kind: "layers", text: format!("@layer {names};"), open: 0, parts }
            }
            _ => return Err(()),
        };
        self.flush();
        self.out.push(rule);
        Ok(())
    }

    fn parse_block<'t>(&mut self, prelude: AtPrelude, start: &ParserState, input: &mut Parser<'i, 't>) -> Result<(), ParseError<'i, ()>> {
        let AtPrelude { kind, parts } = prelude;
        if matches!(kind, "namespace" | "import") || (kind == "layer" && parts.len() > 1) {
            return Err(input.new_custom_error(()));
        }
        self.block(start, input, kind, parts);
        Ok(())
    }
}

fn identifier(name: &str) -> String {
    let mut out = String::new();
    let _ = cssparser::serialize_identifier(name, &mut out);
    out
}

fn identifiers(names: &[std::rc::Rc<str>]) -> String {
    names.iter().map(|n| identifier(n)).collect::<Vec<_>>().join(".")
}

pub(super) fn url_text(url: &str) -> String {
    let mut out = String::from("url(");
    let _ = cssparser::serialize_string(url, &mut out);
    out + ")"
}

/// The selectors of a style rule at a place, in their normal form.
fn selector_list(input: &mut Parser, place: Place) -> Option<String> {
    input.skip_whitespace();
    let start = input.position();
    let list = match place {
        Place::Sheet | Place::Keyframes | Place::Page | Place::Function => select::parse_selectors(input),
        Place::Style => select::parse_nested_selectors(input),
        Place::Scope => select::parse_scoped_selectors(input),
    };
    let list = list.ok()?;
    Some(selector_text(&list, input.slice_from(start)))
}

/// The normal form of a list of selectors that a style rule at this place can have. `None`: the text is not such a list.
pub(crate) fn selectors(text: &str, place: Place) -> Option<String> {
    let mut input = ParserInput::new(text);
    selector_list(&mut Parser::new(&mut input), place)
}

fn scope_bound<'i>(input: &mut Parser<'i, '_>, place: Place) -> Result<String, ParseError<'i, ()>> {
    let relative = match place {
        Place::Style => ParseRelative::ForNesting,
        Place::Scope => ParseRelative::ForScope,
        Place::Sheet | Place::Keyframes | Place::Page | Place::Function => ParseRelative::No,
    };
    input.parse_nested_block(|i| {
        i.skip_whitespace();
        let start = i.position();
        let list = select::parse_scope_bounds(i, relative).map_err(|_| i.new_custom_error(()))?;
        Ok(selector_text(&list, i.slice_from(start)))
    })
}

/// The text of a list of selectors (CSSOM, section 6.7.2). `source` is the text that the parser read.
fn selector_text(list: &SelectorList<Impl>, source: &str) -> String {
    // The parser does not keep the name of a pseudo-element with a prefix of a vendor, or of one that it does not
    // implement.
    let lower = source.to_ascii_lowercase();
    if list.slice().iter().any(|s| s.pseudo_element() == Some(&select::PseudoElement::Other)) || ["-webkit-", "-moz-", "-ms-"].iter().any(|p| lower.contains(p)) {
        return source.trim_ascii().to_string();
    }
    let mut text = list.to_css_string();
    // `select::parse_list` puts `:host-context()` into `:host()`.
    while let Some(at) = text.find(":host(:host-context(") {
        let mut depth = 0;
        let end = text[at..].char_indices().find(|(_, c)| {
            depth += i32::from(*c == '(') - i32::from(*c == ')');
            depth == 0 && *c == ')'
        });
        let Some((end, _)) = end else { break };
        text.remove(at + end);
        text.replace_range(at..at + ":host(".len(), "");
    }
    // The name of an element of HTML is in lower case.
    if source.bytes().any(|b| b.is_ascii_uppercase()) {
        let mut input = ParserInput::new(&text);
        let mut out = String::new();
        lower_types(&mut Parser::new(&mut input), &mut out);
        return out;
    }
    text
}

/// Copies the text of selectors with the names of the elements in lower case.
fn lower_types(input: &mut Parser, out: &mut String) {
    if crate::guard::stack_low() {
        return;
    }
    let mut is_type = true;
    loop {
        let start = input.position();
        let Ok(token) = input.next_including_whitespace() else { return };
        let token = token.clone();
        let lower = is_type && matches!(token, Token::Ident(_));
        is_type = !matches!(token, Token::Colon | Token::Delim('.'));
        let end = match &token {
            Token::Function(_) | Token::ParenthesisBlock => ")",
            Token::SquareBracketBlock => "]",
            _ => "",
        };
        let text = input.slice_from(start);
        out.push_str(&if lower { text.to_ascii_lowercase() } else { text.to_string() });
        if !end.is_empty() {
            // The arguments of these are not selectors.
            let names = ["lang", "dir", "state", "part", "highlight"];
            let plain = end == "]" || matches!(&token, Token::Function(name) if names.iter().any(|n| name.eq_ignore_ascii_case(n)));
            let _ = input.parse_nested_block(|i| -> Result<(), ParseError<()>> {
                if plain {
                    let start = i.position();
                    while i.next().is_ok() {}
                    out.push_str(i.slice_from(start));
                } else {
                    lower_types(i, out);
                }
                Ok(())
            });
            out.push_str(end);
        }
    }
}

/// The selector of a keyframe: percentages. `None`: the selector is not valid.
fn keyframe_selector(input: &mut Parser) -> Option<String> {
    let offsets = sheet::keyframe_offsets(input).ok()?;
    // The percentages have a precision of `f32`.
    let one = |offset: &f32| format!("{}%", (f64::from(*offset) * 1e6).round() / 1e4);
    Some(offsets.iter().map(one).collect::<Vec<_>>().join(", "))
}

/// The normal form of a `keyText`.
pub(crate) fn key_text(text: &str) -> Option<String> {
    let mut input = ParserInput::new(text);
    let mut input = Parser::new(&mut input);
    keyframe_selector(&mut input).filter(|_| input.is_exhausted())
}

/// The selector of an `@page` rule: a name and pseudo-classes without white space between them. One selector, or none.
fn page_selector(input: &mut Parser) -> Option<String> {
    let mut out = String::new();
    input.skip_whitespace();
    if let Ok(name) = input.try_parse(|i| i.expect_ident_cloned()) {
        if name.eq_ignore_ascii_case("auto") {
            return None;
        }
        out = identifier(&name);
    }
    while !input.is_exhausted() {
        if !matches!(input.next_including_whitespace(), Ok(Token::Colon)) {
            return None;
        }
        let Ok(Token::Ident(name)) = input.next_including_whitespace() else { return None };
        let name = name.to_ascii_lowercase();
        if !matches!(&*name, "first" | "left" | "right" | "blank") {
            return None;
        }
        out.push(':');
        out.push_str(&name);
    }
    Some(out)
}

/// The normal form of the selector of an `@page` rule.
pub(crate) fn page_text(text: &str) -> Option<String> {
    let mut input = ParserInput::new(text);
    page_selector(&mut Parser::new(&mut input))
}

/// The normal form of a list of media queries (Media Queries 4, section 2.4, "serialize a media query"). A query that is not
/// valid is `not all`.
fn media_list(input: &mut Parser) -> Vec<String> {
    let mut out = Vec::new();
    while !input.is_exhausted() {
        let text: Result<String, ParseError<()>> = input.parse_until_before(cssparser::Delimiter::Comma, |i| {
            let start = i.position();
            while i.next().is_ok() {}
            Ok(i.slice_from(start).to_string())
        });
        out.push(text.ok().and_then(|t| media_query(&t)).unwrap_or_else(|| "not all".to_string()));
        if input.next().is_ok() && input.is_exhausted() {
            // The list ends with a comma.
            out.push("not all".to_string());
        }
    }
    out
}

/// The normal forms of the queries of the text of a media list.
pub(crate) fn media_queries(text: &str) -> Vec<String> {
    let mut input = ParserInput::new(text);
    media_list(&mut Parser::new(&mut input))
}

/// The normal form of one media query. `None`: the text is not one query.
fn media_query(text: &str) -> Option<String> {
    if !MediaList::is_query(text) {
        return None;
    }
    let mut input = ParserInput::new(text);
    let mut out = String::new();
    condition_text(&mut Parser::new(&mut input), &mut out);
    Some(out.trim_ascii().to_string())
}

/// Writes the tokens of a condition with one space between two words, after a `:`, and around an operator.
fn condition_text(input: &mut Parser, out: &mut String) {
    if crate::guard::stack_low() {
        return;
    }
    let space = |out: &mut String| {
        if !out.is_empty() && !out.ends_with([' ', '(']) {
            out.push(' ');
        }
    };
    while let Ok(token) = input.next_including_whitespace_and_comments() {
        let token = token.clone();
        match &token {
            // A comment ends a word: `screen/**/and (width)`.
            Token::WhiteSpace(_) | Token::Comment(_) => space(out),
            Token::Colon | Token::Comma => {
                out.truncate(out.trim_ascii_end().len());
                out.push_str(if token == Token::Colon { ": " } else { ", " });
            }
            Token::Delim('=') if out.ends_with("< ") || out.ends_with("> ") => {
                out.pop();
                out.push_str("= ");
            }
            Token::Delim(c @ ('<' | '>' | '=' | '/')) => {
                space(out);
                out.push(*c);
                out.push(' ');
            }
            Token::ParenthesisBlock | Token::Function(_) => {
                match &token {
                    Token::Function(name) => out.push_str(&format!("{}(", name.to_ascii_lowercase())),
                    _ => out.push('('),
                }
                let _ = input.parse_nested_block(|i| -> Result<(), ParseError<()>> {
                    condition_text(i, out);
                    Ok(())
                });
                out.truncate(out.trim_ascii_end().len());
                out.push(')');
            }
            _ => {
                // `(a)and (b)`
                if out.ends_with(')') && matches!(token, Token::Ident(_)) {
                    out.push(' ');
                }
                out.push_str(&token.to_css_string().to_ascii_lowercase());
            }
        }
    }
}

/// The normal form of the value of a descriptor of `@font-face`. `None`: the value is not valid, or no rule has the
/// descriptor.
pub(super) fn descriptor_value(name: &str, value: &str) -> Option<String> {
    use super::font_face::{font_sources_text, valid_descriptor};
    match name {
        "font-family" => {
            // One family, and no CSS-wide keyword.
            super::font_face::is_one_family(value).then(|| super::serialize::declared("font-family", value))??.pop().map(|(_, text)| text)
        }
        "src" => font_sources_text(value),
        _ if !valid_descriptor(name, value) => None,
        "unicode-range" => {
            let mut input = ParserInput::new(value);
            let ranges = Parser::new(&mut input).parse_comma_separated(|i| cssparser::UnicodeRange::parse(i).map_err(ParseError::<()>::from));
            Some(ranges.ok()?.iter().map(ToCss::to_css_string).collect::<Vec<_>>().join(", "))
        }
        _ => {
            let mut input = ParserInput::new(value);
            let mut input = Parser::new(&mut input);
            let mut out = String::new();
            while let Ok(token) = input.next_including_whitespace_and_comments() {
                match token {
                    Token::WhiteSpace(_) | Token::Comment(_) if out.ends_with(' ') => {}
                    Token::WhiteSpace(_) | Token::Comment(_) => out.push(' '),
                    Token::Comma => {
                        out.truncate(out.trim_ascii_end().len());
                        out.push_str(", ");
                    }
                    Token::QuotedString(_) => out.push_str(&token.to_css_string()),
                    _ => out.push_str(&token.to_css_string().to_ascii_lowercase()),
                }
            }
            Some(out.trim_ascii().to_string())
        }
    }
}

/// The names of the descriptors of `@font-face`.
pub(super) const FONT_DESCRIPTORS: [&str; 13] = [
    "font-family",
    "src",
    "font-style",
    "font-weight",
    "font-stretch",
    "unicode-range",
    "font-display",
    "font-feature-settings",
    "font-variation-settings",
    "ascent-override",
    "descent-override",
    "line-gap-override",
    "size-adjust",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_gets_its_ends() {
        for (text, wanted) in [
            ("a{b:c", "a{b:c}"),
            ("a{b:\"x", "a{b:\"x\"}"),
            ("a{b:'x\\", "a{b:'x'}"),
            ("a{b:(x[{", "a{b:(x[{}])}"),
            ("a{/* } */ b:c /* x", "a{/* } */ b:c /* x*/}"),
            ("a{b:x\\", "a{b:x\\fffd }"),
        ] {
            let mut out = text.to_string();
            close(&mut out);
            assert_eq!(out, wanted);
        }
    }

    #[test]
    fn the_text_of_a_media_list() {
        for (text, wanted) in [
            ("screen AND (min-width:10PX)", "screen and (min-width: 10px)"),
            ("(width>=10px)and (orientation:landscape),not all,only screen and (color)", "(width >= 10px) and (orientation: landscape), not all, only screen and (color)"),
            ("(10px<width<=20px)", "(10px < width <= 20px)"),
            ("(aspect-ratio:16/9)", "(aspect-ratio: 16 / 9)"),
            ("print , ??", "print, not all"),
            ("", ""),
        ] {
            assert_eq!(media_queries(text).join(", "), wanted);
            assert_eq!(media_queries(wanted).join(", "), wanted);
        }
    }
}
