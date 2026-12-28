//! The `@font-face` rule (CSS Fonts Level 4, section 4): the descriptors of one font face of a page.

use crate::count::{Deep, Kept};
use super::sheet::MediaList;
use crate::host::FontFormats;
use cssparser::{Parser, ParserInput, Token, UnicodeRange};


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

/// The format with a name of `format()`, in lower case.
pub(crate) fn format_named(name: &str) -> FontFormats {
    match name {
        "truetype" | "opentype" | "truetype-variations" | "opentype-variations" | "ttf" | "otf" => FontFormats::SFNT,
        "woff" | "woff-variations" => FontFormats::WOFF,
        "woff2" | "woff2-variations" => FontFormats::WOFF2,
        _ => FontFormats::NONE,
    }
}

impl FontSource {
    /// The format of the file: from `format()`, or else from the URL. `None`: the entry does not say.
    /// `Some(FontFormats::NONE)`: a format that no host can state (a collection, SVG, EOT).
    pub fn format(&self) -> Option<FontFormats> {
        if let Some(format) = &self.format {
            return Some(format_named(format));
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
    /// The range of `font-stretch` in percent.
    pub width: (f32, f32),
    /// The ranges of `unicode-range`, each with its first and its last code point. The default is all code points.
    pub ranges: Vec<(u32, u32)>,
    pub display: FontDisplay,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
}

impl Deep for FontFaceRule {
    fn deep(&self) -> usize {
        self.family.deep() + self.sources.deep() + self.ranges.deep() + self.media.deep()
    }
}

impl Deep for FontSource {
    fn deep(&self) -> usize {
        self.url.deep() + self.format.deep()
    }
}

impl FontFaceRule {
    /// Makes a rule from the descriptors of the block: the name in lower case, and the text of the value.
    /// A rule without `font-family` or without a `url()` in `src` is not valid.
    pub(crate) fn from_descriptors(descriptors: &[(String, String)], media: Vec<Kept<MediaList>>) -> Option<FontFaceRule> {
        let mut rule = FontFaceRule {
            family: String::new(),
            sources: Vec::new(),
            weight: (400, 400),
            italic: false,
            width: (100.0, 100.0),
            ranges: vec![(0, 0x10FFFF)],
            display: FontDisplay::Auto,
            media,
        };
        // A later descriptor with a valid value replaces an earlier one.
        for (name, value) in descriptors {
            rule.apply(name, value);
        }
        (!rule.family.is_empty() && !rule.sources.is_empty()).then_some(rule)
    }

    /// Reads one descriptor of the block: the name in lower case, and the text of the value. A value that the
    /// function does not read leaves the rule as it is.
    fn apply(&mut self, name: &str, value: &str) {
        let mut input = ParserInput::new(value);
        let mut parser = Parser::new(&mut input);
        match name {
            "font-family" => {
                if let Some(family) = parse_family(&mut parser) {
                    self.family = family;
                }
            }
            "src" => {
                let sources = parse_src(&mut parser);
                if !sources.is_empty() {
                    self.sources = sources;
                }
            }
            "font-weight" => {
                if let Some(weight) = parse_weight(&mut parser) {
                    self.weight = weight;
                }
            }
            "font-style" => {
                if let Ok(word) = parser.expect_ident_cloned() {
                    match word.to_ascii_lowercase().as_str() {
                        "normal" | "auto" => self.italic = false,
                        "italic" | "oblique" => self.italic = true,
                        _ => {}
                    }
                }
            }
            "font-stretch" => {
                if let Some(first) = parse_stretch(&mut parser) {
                    let second = parse_stretch(&mut parser).unwrap_or(first);
                    self.width = (first.min(second), first.max(second));
                } else if parser.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
                    self.width = (100.0, 100.0);
                }
            }
            "unicode-range" => {
                let ranges = parser.parse_comma_separated(|i| UnicodeRange::parse(i).map(|r| (r.start, r.end)).map_err(cssparser::ParseError::<()>::from));
                if let Ok(ranges) = ranges {
                    self.ranges = ranges;
                }
            }
            "font-display" => {
                if let Ok(word) = parser.expect_ident_cloned() {
                    self.display = match word.to_ascii_lowercase().as_str() {
                        "auto" => FontDisplay::Auto,
                        "block" => FontDisplay::Block,
                        "swap" => FontDisplay::Swap,
                        "fallback" => FontDisplay::Fallback,
                        "optional" => FontDisplay::Optional,
                        _ => self.display,
                    };
                }
            }
            _ => {}
        }
    }

    /// True if a range of the rule has the character.
    pub fn has_char(&self, c: char) -> bool {
        self.ranges.iter().any(|(first, last)| (*first..=*last).contains(&(c as u32)))
    }
}

/// The descriptors of a `FontFace` of a script (CSS Font Loading, section 2.1): the name of the attribute, and
/// the name of the descriptor of `@font-face`. The order is the order of the members of `FontFaceDescriptors`.
pub(crate) const SCRIPT_DESCRIPTORS: [(&str, &str); 10] = [
    ("ascentOverride", "ascent-override"),
    ("descentOverride", "descent-override"),
    ("display", "font-display"),
    ("featureSettings", "font-feature-settings"),
    ("lineGapOverride", "line-gap-override"),
    ("stretch", "font-stretch"),
    ("style", "font-style"),
    ("unicodeRange", "unicode-range"),
    ("variationSettings", "font-variation-settings"),
    ("weight", "font-weight"),
];

impl FontFaceRule {
    /// The rule of a `FontFace` of a script. The family is the text of the script, as it is. `src` is the text of
    /// a list of `url()` entries, or `None` for a face whose bytes the script gave. `descriptors` has the name of
    /// a descriptor of `@font-face` and the text of its value. `Err`: a value does not match the grammar of its
    /// descriptor, or `src` has no `url()` entry.
    pub(crate) fn for_script(family: &str, src: Option<&str>, descriptors: &[(&str, String)]) -> Result<FontFaceRule, ()> {
        let mut rule = FontFaceRule {
            family: family.to_string(),
            sources: Vec::new(),
            weight: (400, 400),
            italic: false,
            width: (100.0, 100.0),
            ranges: vec![(0, 0x10FFFF)],
            display: FontDisplay::Auto,
            media: Vec::new(),
        };
        if let Some(src) = src {
            let mut input = ParserInput::new(src);
            rule.sources = parse_src(&mut Parser::new(&mut input));
            if rule.sources.is_empty() {
                return Err(());
            }
        }
        for (name, value) in descriptors {
            rule.set_descriptor(name, value)?;
        }
        Ok(rule)
    }

    /// Sets one descriptor of the rule of a `FontFace` of a script. `Err`: the value does not match the grammar of
    /// the descriptor, and the rule stays as it is.
    pub(crate) fn set_descriptor(&mut self, name: &str, value: &str) -> Result<(), ()> {
        if !valid_descriptor(name, value) {
            return Err(());
        }
        self.apply(name, value);
        Ok(())
    }

    /// The text of a descriptor of the rule for the attribute of its `FontFace`: the values that the engine
    /// reads. A descriptor that the engine does not read has the text `normal`.
    pub(crate) fn descriptor_text(&self, name: &str) -> String {
        match name {
            "font-style" => (if self.italic { "italic" } else { "normal" }).to_string(),
            "font-weight" => match self.weight {
                (400, 400) => "normal".to_string(),
                (low, high) if low == high => low.to_string(),
                (low, high) => format!("{low} {high}"),
            },
            "font-stretch" if self.width != (100.0, 100.0) => {
                let one = |v: f32| format!("{}%", super::serialize::number(v));
                if self.width.0 == self.width.1 { one(self.width.0) } else { format!("{} {}", one(self.width.0), one(self.width.1)) }
            }
            "unicode-range" => {
                let one = |(first, last): &(u32, u32)| if first == last { format!("U+{first:X}") } else { format!("U+{first:X}-{last:X}") };
                self.ranges.iter().map(one).collect::<Vec<_>>().join(", ")
            }
            "font-display" => match self.display {
                FontDisplay::Auto => "auto",
                FontDisplay::Block => "block",
                FontDisplay::Swap => "swap",
                FontDisplay::Fallback => "fallback",
                FontDisplay::Optional => "optional",
            }
            .to_string(),
            _ => "normal".to_string(),
        }
    }
}

/// True if the text is the name of one family.
pub(super) fn is_one_family(value: &str) -> bool {
    let mut input = ParserInput::new(value);
    let mut p = Parser::new(&mut input);
    parse_family(&mut p).is_some() && p.is_exhausted() && !super::properties::is_wide_keyword(value.trim_ascii())
}

/// The normal form of a `src` descriptor. `None`: an entry is not valid.
pub(super) fn font_sources_text(value: &str) -> Option<String> {
    fn function<'i>(i: &mut Parser<'i, '_>, name: &str) -> Result<String, cssparser::ParseError<'i, ()>> {
        i.expect_function_matching(name)?;
        i.parse_nested_block(|i| {
            let mut out = String::new();
            let text = i.expect_ident_or_string()?.to_string();
            i.expect_exhausted()?;
            let _ = cssparser::serialize_string(&text, &mut out);
            Ok(format!("{name}({out})"))
        })
    }
    let mut input = ParserInput::new(value);
    let mut p = Parser::new(&mut input);
    let entries: Result<Vec<String>, cssparser::ParseError<()>> = p.parse_comma_separated(|i| {
        if let Ok(local) = i.try_parse(|i| function(i, "local")) {
            return Ok(local);
        }
        let mut out = super::rule_text::url_text(&i.expect_url()?);
        while !i.is_exhausted() {
            // `tech()` has a list of keywords.
            let part = i.try_parse(|i| function(i, "format")).or_else(|_| {
                i.expect_function_matching("tech")?;
                i.parse_nested_block(|i| Ok(format!("tech({})", i.parse_comma_separated(|i| Ok(i.expect_ident()?.to_ascii_lowercase()))?.join(", "))))
            });
            out = format!("{out} {}", part?);
        }
        Ok(out)
    });
    entries.ok().map(|list| list.join(", "))
}

/// True if a value matches the grammar of a descriptor of `@font-face` (CSS Fonts Level 4, section 4, and the
/// overrides of Level 5). A `FontFace` of a script checks each value with it. The rules of a sheet are not checked
/// so: the parser of a sheet reads the part of a value that it knows.
pub(crate) fn valid_descriptor(name: &str, value: &str) -> bool {
    let mut input = ParserInput::new(value);
    let mut p = Parser::new(&mut input);
    let ok = match name {
        "font-style" => valid_style(&mut p),
        "font-weight" => return parse_weight(&mut p).is_some(),
        "font-stretch" => {
            p.try_parse(|i| i.expect_ident_matching("auto")).is_ok() || (stretch_value(&mut p) && (p.is_exhausted() || stretch_value(&mut p)))
        }
        "unicode-range" => p.parse_comma_separated(|i| UnicodeRange::parse(i).map(|_| ()).map_err(cssparser::ParseError::<()>::from)).is_ok(),
        "font-feature-settings" => normal_or_list(&mut p, |i| {
            feature_entry(i).map(|_| ())
        }),
        "font-variation-settings" => normal_or_list(&mut p, |i| {
            variation_entry(i).map(|_| ())
        }),
        "font-display" => p.expect_ident_cloned().is_ok_and(|w| ["auto", "block", "swap", "fallback", "optional"].iter().any(|k| w.eq_ignore_ascii_case(k))),
        "ascent-override" | "descent-override" | "line-gap-override" => override_value(&mut p) && (p.is_exhausted() || override_value(&mut p)),
        "size-adjust" => matches!(p.next(), Ok(Token::Percentage { unit_value, .. }) if *unit_value >= 0.0),
        _ => false,
    };
    ok && p.is_exhausted()
}

/// `auto | normal | italic | oblique [ <angle [-90deg,90deg]>{1,2} ]?`
fn valid_style(p: &mut Parser) -> bool {
    let Ok(word) = p.expect_ident_cloned() else { return false };
    match word.to_ascii_lowercase().as_str() {
        "auto" | "normal" | "italic" => true,
        "oblique" => {
            for _ in 0..2 {
                if p.is_exhausted() {
                    break;
                }
                let degrees = match p.next() {
                    Ok(Token::Dimension { value, unit, .. }) => match unit.to_ascii_lowercase().as_str() {
                        "deg" => *value,
                        "grad" => *value * 0.9,
                        "rad" => value.to_degrees(),
                        "turn" => *value * 360.0,
                        _ => return false,
                    },
                    _ => return false,
                };
                if !(-90.0..=90.0).contains(&degrees) {
                    return false;
                }
            }
            true
        }
        _ => false,
    }
}

/// The keywords of `font-stretch` with their widths in percent.
pub(crate) const WIDTHS: [(&str, f32); 9] = [
    ("normal", 100.0),
    ("ultra-condensed", 50.0),
    ("extra-condensed", 62.5),
    ("condensed", 75.0),
    ("semi-condensed", 87.5),
    ("semi-expanded", 112.5),
    ("expanded", 125.0),
    ("extra-expanded", 150.0),
    ("ultra-expanded", 200.0),
];

/// `normal | <percentage [0,∞]>` and the keywords of `font-stretch`, for one value: the width in percent.
pub(crate) fn parse_stretch(p: &mut Parser) -> Option<f32> {
    p.try_parse(|i| match i.next() {
        Ok(Token::Ident(word)) => WIDTHS.iter().find(|(k, _)| word.eq_ignore_ascii_case(k)).map(|(_, v)| *v).ok_or(()),
        Ok(Token::Percentage { unit_value, .. }) if *unit_value >= 0.0 => Ok(unit_value * 100.0),
        _ => Err(()),
    })
    .ok()
}

fn stretch_value(p: &mut Parser) -> bool {
    parse_stretch(p).is_some()
}

/// `normal | <percentage [0,∞]>`: one value of `ascent-override`, `descent-override`, or `line-gap-override`.
fn override_value(p: &mut Parser) -> bool {
    match p.next() {
        Ok(Token::Ident(word)) => word.eq_ignore_ascii_case("normal"),
        Ok(Token::Percentage { unit_value, .. }) => *unit_value >= 0.0,
        _ => false,
    }
}

/// `<opentype-tag>`: a string of four characters from U+20 to U+7E.
fn opentype_tag<'i>(p: &mut Parser<'i, '_>) -> Result<[u8; 4], cssparser::ParseError<'i, ()>> {
    let tag = p.expect_string()?.clone();
    match <[u8; 4]>::try_from(tag.as_bytes()) {
        Ok(tag) if tag.iter().all(|c| (b' '..=b'~').contains(c)) => Ok(tag),
        _ => Err(p.new_custom_error(())),
    }
}

/// An entry of `font-feature-settings`: a tag, and an integer, `on`, or `off`.
pub(crate) fn feature_entry<'i>(p: &mut Parser<'i, '_>) -> Result<([u8; 4], f32), cssparser::ParseError<'i, ()>> {
    let tag = opentype_tag(p)?;
    let value: Result<f32, cssparser::ParseError<()>> = p.try_parse(|i| match i.next()?.clone() {
        Token::Number { int_value: Some(n), .. } if n >= 0 => Ok(n as f32),
        Token::Ident(word) if word.eq_ignore_ascii_case("on") => Ok(1.0),
        Token::Ident(word) if word.eq_ignore_ascii_case("off") => Ok(0.0),
        _ => Err(i.new_custom_error(())),
    });
    Ok((tag, value.unwrap_or(1.0)))
}

/// An entry of `font-variation-settings`: a tag and a number.
pub(crate) fn variation_entry<'i>(p: &mut Parser<'i, '_>) -> Result<([u8; 4], f32), cssparser::ParseError<'i, ()>> {
    Ok((opentype_tag(p)?, p.expect_number()?))
}

/// `normal`, or a list with commas whose entries `entry` reads.
fn normal_or_list(p: &mut Parser, entry: impl for<'i, 't> FnMut(&mut Parser<'i, 't>) -> Result<(), cssparser::ParseError<'i, ()>>) -> bool {
    p.try_parse(|i| i.expect_ident_matching("normal")).is_ok() || p.parse_comma_separated(entry).is_ok()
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

    fn rule(css: &str) -> Option<Kept<FontFaceRule>> {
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
