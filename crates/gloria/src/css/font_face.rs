//! The `@font-face` rule (CSS Fonts Level 4, section 4): the descriptors of one font face of a page.

use super::sheet::MediaList;
use crate::host::FontFormats;
use cssparser::{Parser, ParserInput, Token, UnicodeRange};
use std::rc::Rc;

/// The value of the `font-display` descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FontDisplay {
    #[default]
    Auto,
    Block,
    Swap,
    Fallback,
    Optional,
}

/// One entry of the `src` descriptor that names a file.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSource {
    /// The URL. `Stylesheet::resolve_urls` makes it absolute.
    pub url: String,
    /// The argument of `format()`, in lower case.
    pub format: Option<String>,
}

impl FontSource {
    /// The format of the file: from `format()`, or else from the URL. `None`: the entry does not say.
    /// `Some(FontFormats::NONE)`: a format that no host can state (a collection, SVG, EOT).
    pub fn format(&self) -> Option<FontFormats> {
        let named = |name: &str| match name {
            "truetype" | "opentype" | "truetype-variations" | "opentype-variations" | "ttf" | "otf" => FontFormats::SFNT,
            "woff" | "woff-variations" => FontFormats::WOFF,
            "woff2" | "woff2-variations" => FontFormats::WOFF2,
            _ => FontFormats::NONE,
        };
        if let Some(format) = &self.format {
            return Some(named(format));
        }
        // A `data:` URL has a MIME type, and another URL has a path with an extension.
        if let Some(rest) = self.url.get(..5).filter(|p| p.eq_ignore_ascii_case("data:")).map(|_| &self.url[5..]) {
            let mime = rest.split([';', ',']).next().unwrap_or("").trim_ascii().to_ascii_lowercase();
            return match mime.rsplit(['/', '-']).next().unwrap_or("") {
                "woff2" => Some(FontFormats::WOFF2),
                "woff" => Some(FontFormats::WOFF),
                "ttf" | "otf" | "truetype" | "opentype" | "sfnt" => Some(FontFormats::SFNT),
                _ => None,
            };
        }
        let path = self.url.split(['?', '#']).next().unwrap_or("");
        let extension = path.rsplit('/').next().and_then(|file| file.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase());
        match extension.as_deref() {
            Some("ttf" | "otf") => Some(FontFormats::SFNT),
            Some("woff") => Some(FontFormats::WOFF),
            Some("woff2") => Some(FontFormats::WOFF2),
            Some("eot" | "svg" | "ttc" | "otc") => Some(FontFormats::NONE),
            _ => None,
        }
    }
}

/// An `@font-face` rule that has a family and one or more files.
#[derive(Clone, Debug, PartialEq)]
pub struct FontFaceRule {
    /// The name of the family, as the author wrote it. The comparison of family names ignores the case.
    pub family: String,
    /// The `url()` entries of `src`, in order. A `local()` entry is not in the list: the engine does not ask
    /// the host for the fonts of the system.
    pub sources: Vec<FontSource>,
    /// The range of `font-weight`: one number is a range of one value.
    pub weight: (u16, u16),
    /// True for `font-style: italic` and `oblique`.
    pub italic: bool,
    /// The ranges of `unicode-range`, each with its first and its last code point. The default is all code points.
    pub ranges: Vec<(u32, u32)>,
    pub display: FontDisplay,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Rc<MediaList>>,
}

impl FontFaceRule {
    /// Makes a rule from the descriptors of the block: the name in lower case, and the text of the value.
    /// A rule without `font-family` or without a `url()` in `src` is not valid.
    pub(crate) fn from_descriptors(descriptors: &[(String, String)], media: Vec<Rc<MediaList>>) -> Option<FontFaceRule> {
        let mut rule = FontFaceRule {
            family: String::new(),
            sources: Vec::new(),
            weight: (400, 400),
            italic: false,
            ranges: vec![(0, 0x10FFFF)],
            display: FontDisplay::Auto,
            media,
        };
        // A later descriptor with a valid value replaces an earlier one.
        for (name, value) in descriptors {
            let mut input = ParserInput::new(value);
            let mut parser = Parser::new(&mut input);
            match name.as_str() {
                "font-family" => {
                    if let Some(family) = parse_family(&mut parser) {
                        rule.family = family;
                    }
                }
                "src" => {
                    let sources = parse_src(&mut parser);
                    if !sources.is_empty() {
                        rule.sources = sources;
                    }
                }
                "font-weight" => {
                    if let Some(weight) = parse_weight(&mut parser) {
                        rule.weight = weight;
                    }
                }
                "font-style" => {
                    if let Ok(word) = parser.expect_ident_cloned() {
                        match word.to_ascii_lowercase().as_str() {
                            "normal" | "auto" => rule.italic = false,
                            "italic" | "oblique" => rule.italic = true,
                            _ => {}
                        }
                    }
                }
                "unicode-range" => {
                    let ranges = parser.parse_comma_separated(|i| UnicodeRange::parse(i).map(|r| (r.start, r.end)).map_err(cssparser::ParseError::<()>::from));
                    if let Ok(ranges) = ranges {
                        rule.ranges = ranges;
                    }
                }
                "font-display" => {
                    if let Ok(word) = parser.expect_ident_cloned() {
                        rule.display = match word.to_ascii_lowercase().as_str() {
                            "auto" => FontDisplay::Auto,
                            "block" => FontDisplay::Block,
                            "swap" => FontDisplay::Swap,
                            "fallback" => FontDisplay::Fallback,
                            "optional" => FontDisplay::Optional,
                            _ => rule.display,
                        };
                    }
                }
                _ => {}
            }
        }
        (!rule.family.is_empty() && !rule.sources.is_empty()).then_some(rule)
    }

    /// True if a range of the rule has the character.
    pub fn has_char(&self, c: char) -> bool {
        self.ranges.iter().any(|(first, last)| (*first..=*last).contains(&(c as u32)))
    }
}

/// The value of `font-family` in a rule: one string, or identifiers with spaces between them.
fn parse_family(input: &mut Parser) -> Option<String> {
    if let Ok(name) = input.try_parse(|i| i.expect_string_cloned()) {
        return input.is_exhausted().then(|| name.to_string());
    }
    let mut words: Vec<String> = Vec::new();
    while let Ok(word) = input.try_parse(|i| i.expect_ident_cloned()) {
        words.push(word.to_string());
    }
    (!words.is_empty() && input.is_exhausted()).then(|| words.join(" "))
}

/// The value of `font-weight` in a rule: `normal`, `bold`, a number, or two of them for a range.
fn parse_weight(input: &mut Parser) -> Option<(u16, u16)> {
    let one = |input: &mut Parser| -> Option<u16> {
        match input.next().ok()?.clone() {
            Token::Ident(word) if word.eq_ignore_ascii_case("normal") => Some(400),
            Token::Ident(word) if word.eq_ignore_ascii_case("bold") => Some(700),
            Token::Number { value, .. } if (1.0..=1000.0).contains(&value) => Some(value as u16),
            _ => None,
        }
    };
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return input.is_exhausted().then_some((400, 400));
    }
    let first = one(input)?;
    if input.is_exhausted() {
        return Some((first, first));
    }
    let second = one(input)?;
    input.is_exhausted().then_some((first.min(second), first.max(second)))
}

/// The value of `src`: a list with commas. An entry that the function does not know is dropped; the other
/// entries stay (CSS Fonts Level 4, section 4.3.1).
fn parse_src(input: &mut Parser) -> Vec<FontSource> {
    let mut out = Vec::new();
    loop {
        let entry: Result<Option<FontSource>, cssparser::ParseError<()>> = input.parse_until_before(cssparser::Delimiter::Comma, |i| {
            let Ok(url) = i.try_parse(|i| i.expect_url_or_string()) else {
                // `local()` and other things: read the entry to its end.
                while i.next().is_ok() {}
                return Ok(None);
            };
            let mut source = FontSource { url: url.to_string(), format: None };
            let mut valid = true;
            while let Ok(token) = i.next().cloned() {
                match token {
                    Token::Function(name) if name.eq_ignore_ascii_case("format") => {
                        let format: Result<String, cssparser::ParseError<()>> = i.parse_nested_block(|i| Ok(i.expect_ident_or_string()?.to_ascii_lowercase()));
                        match format {
                            Ok(format) => source.format = Some(format),
                            Err(_) => valid = false,
                        }
                    }
                    // `tech()` names a technology of the font. The engine does not examine it.
                    Token::Function(name) if name.eq_ignore_ascii_case("tech") => {
                        let _: Result<(), cssparser::ParseError<()>> = i.parse_nested_block(|i| {
                            while i.next().is_ok() {}
                            Ok(())
                        });
                    }
                    _ => valid = false,
                }
            }
            Ok((valid && !source.url.is_empty()).then_some(source))
        });
        out.extend(entry.ok().flatten());
        if input.expect_comma().is_err() {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(css: &str) -> Option<Rc<FontFaceRule>> {
        crate::css::sheet::parse_stylesheet(css, false).font_faces.first().cloned()
    }

    #[test]
    fn the_descriptors_parse() {
        let r = rule(
            "@font-face { font-family: 'My Font'; src: local(Arial), url(a.woff2) format('woff2'), url(\"a.woff\") format(woff) tech(variations), url(a.ttf);
               font-weight: 300 700; font-style: italic; unicode-range: U+0-7F, u+4??, U+20AC; font-display: swap; ascent-override: 90% }",
        )
        .unwrap();
        assert_eq!(r.family, "My Font");
        let sources: Vec<(&str, Option<&str>)> = r.sources.iter().map(|s| (s.url.as_str(), s.format.as_deref())).collect();
        assert_eq!(sources, [("a.woff2", Some("woff2")), ("a.woff", Some("woff")), ("a.ttf", None)]);
        assert_eq!((r.weight, r.italic, r.display), ((300, 700), true, FontDisplay::Swap));
        assert_eq!(r.ranges, [(0, 0x7F), (0x400, 0x4FF), (0x20AC, 0x20AC)]);
        assert!(r.has_char('a') && r.has_char('\u{20AC}') && !r.has_char('\u{4E2D}'));
    }

    #[test]
    fn the_defaults_and_the_rules_that_are_not_valid() {
        let r = rule("@font-face { font-family: Open Sans; src: url(a.ttf); font-weight: bold; font-style: oblique 10deg; font-display: nonsense; unicode-range: nonsense }").unwrap();
        assert_eq!((r.family.as_str(), r.weight, r.italic, r.display), ("Open Sans", (700, 700), true, FontDisplay::Auto));
        assert_eq!(r.ranges, [(0, 0x10FFFF)]);
        assert!(rule("@font-face { src: url(a.ttf) }").is_none(), "no family");
        assert!(rule("@font-face { font-family: a }").is_none(), "no file");
        assert!(rule("@font-face { font-family: a; src: local(b) }").is_none(), "only a local font");
        assert!(rule("@font-face { font-family: a, b; src: url(a.ttf) }").is_none(), "a list of families");
        // An entry of `src` that is not valid does not remove the other entries.
        let r = rule("@font-face { font-family: a; src: url(a.ttf) nonsense, url(b.ttf) }").unwrap();
        assert_eq!(r.sources.len(), 1);
        assert_eq!(r.sources[0].url, "b.ttf");
    }

    #[test]
    fn the_format_of_a_source() {
        let format = |url: &str, format: Option<&str>| FontSource { url: url.to_string(), format: format.map(str::to_string) }.format();
        assert_eq!(format("a.bin", Some("woff2")), Some(FontFormats::WOFF2));
        assert_eq!(format("a.bin", Some("opentype")), Some(FontFormats::SFNT));
        assert_eq!(format("a.bin", Some("embedded-opentype")), Some(FontFormats::NONE));
        assert_eq!(format("http://h/a.WOFF?v=1#x", None), Some(FontFormats::WOFF));
        assert_eq!(format("http://h/a.ttf", None), Some(FontFormats::SFNT));
        assert_eq!(format("http://h/a.eot", None), Some(FontFormats::NONE));
        assert_eq!(format("http://h/font", None), None);
        assert_eq!(format("data:font/woff2;base64,AAAA", None), Some(FontFormats::WOFF2));
        assert_eq!(format("data:application/x-font-ttf;base64,AAAA", None), Some(FontFormats::SFNT));
        assert_eq!(format("data:application/octet-stream;base64,AAAA", None), None);
    }

    #[test]
    fn a_rule_in_a_media_rule_has_the_media_list() {
        let sheet = crate::css::sheet::parse_stylesheet("@media (min-width: 900px) { @font-face { font-family: a; src: url(a.ttf) } } @font-face { font-family: b; src: url(b.ttf) }", false);
        assert_eq!(sheet.font_faces.iter().map(|f| f.media.len()).collect::<Vec<_>>(), [1, 0]);
    }
}
