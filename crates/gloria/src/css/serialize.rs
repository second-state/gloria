//! The serialization of CSS values (CSSOM, section 6.7): the text of a specified value, of a computed value, and
//! of a shorthand from its longhands.

use super::counter::{quoted, style_text};
use super::grid::{Breadth, GridAreas, GridAutoFlow, GridLine, TrackEntry, TrackSize};
use super::properties::{longhand_names, ItemSyn, LayerSyn, Prop, Sv, Syn};
use super::values::{parse_color, CssColor, Ctx, Len, LP};
use crate::geom::Color;
use crate::shape::{Form, PathCommand, ShapeBox, ShapePath, ShapeRadius, ShapeValue};
use crate::style::*;
use cssparser::{Parser, ParserInput, Token};
use std::collections::HashMap;

/// A number with six digits, as Chrome writes it: a large and a small number have an exponent.
pub fn number(v: f32) -> String {
    number64(f64::from(v))
}

pub fn number64(v: f64) -> String {
    if !v.is_finite() {
        return if v > 0.0 { "infinite".to_string() } else { "0".to_string() };
    }
    if v == 0.0 {
        return "0".to_string();
    }
    let text = format!("{v:.5e}");
    let Some((digits, exponent)) = text.split_once('e') else { return text };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let trim = |s: &str| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() };
    if (-4..6).contains(&exponent) {
        return trim(&format!("{v:.*}", (5 - exponent) as usize));
    }
    format!("{}e{}{:02}", trim(digits), if exponent < 0 { '-' } else { '+' }, exponent.abs())
}

// ---- Specified values ----

/// The unit that a zero without a unit gets.
#[derive(Clone, Copy, PartialEq)]
enum Zero {
    Number,
    Px,
    Deg,
    /// A number, and a percentage is a number too: 50% is 0.5.
    Factor,
}

/// How the text of a value serializes.
#[derive(Clone, Copy)]
struct Rules {
    zero: Zero,
    /// The identifiers keep their case: names of fonts, of animations, and of counters.
    names: bool,
}

/// The unit of a zero in the arguments of a function.
fn zero_of(function: &str) -> Zero {
    match function {
        "scale" | "scalex" | "scaley" | "scalez" | "scale3d" => Zero::Factor,
        "rotate" | "rotatex" | "rotatey" | "rotatez" | "skew" | "skewx" | "skewy" | "hue-rotate" => Zero::Deg,
        "translate" | "translatex" | "translatey" | "translatez" | "translate3d" | "perspective" | "blur" | "drop-shadow" | "inset" | "circle"
        | "ellipse" | "polygon" | "rect" | "xywh" | "shape" | "minmax" | "fit-content" | "linear-gradient" | "repeating-linear-gradient"
        | "-webkit-linear-gradient" | "radial-gradient" | "repeating-radial-gradient" => Zero::Px,
        _ => Zero::Number,
    }
}

fn syntax_rules(syn: Syn) -> Rules {
    let zero = match syn {
        Syn::Len
        | Syn::Lp
        | Syn::LpNN
        | Syn::Size
        | Syn::BoxSize
        | Syn::SizeMax
        | Syn::Basis
        | Syn::SizeLimit
        | Syn::Margin
        | Syn::Inset
        | Syn::FontSize
        | Syn::BorderWidth
        | Syn::StrokeWidth
        | Syn::Spacing
        | Syn::Layers(LayerSyn::Position | LayerSyn::Axis(_) | LayerSyn::Size)
        | Syn::Position2
        | Syn::OffsetAnchor
        | Syn::OffsetPosition
        | Syn::BgSize
        | Syn::Radius
        | Syn::Spacing1
        | Syn::OriginAxis(_)
        | Syn::ScrollPadding
        | Syn::IntrinsicSize
        | Syn::ClipMargin
        | Syn::Shadows
        | Syn::TextShadows
        | Syn::Origin
        | Syn::Translate
        | Syn::Perspective
        | Syn::VAlign
        | Syn::Gap
        | Syn::ColumnWidth
        | Syn::RuleInset
        | Syn::Reflect
        | Syn::Indent
        | Syn::AutoLp
        | Syn::DecorThickness
        | Syn::DecorInset
        | Syn::Tracks
        | Syn::AutoTracks => Zero::Px,
        _ => Zero::Number,
    };
    Rules { zero, names: matches!(syn, Syn::Families | Syn::Items(ItemSyn::AnimationName)) }
}

/// Writes the tokens of a value up to the end of the input. The value nests at most `MAX_NESTING` levels: the
/// parser accepted it.
fn write_tokens(input: &mut Parser, rules: Rules, out: &mut String) {
    if crate::guard::stack_low() {
        return;
    }
    let mut space = false;
    loop {
        // A color is one component: the hex form and `rgb()` have one serialization.
        let before = input.state();
        let color_start = match input.next_including_whitespace_and_comments() {
            Ok(Token::Hash(_) | Token::IDHash(_)) => true,
            Ok(Token::Function(name)) if ["color-mix", "light-dark", "contrast-color"].iter().any(|n| name.eq_ignore_ascii_case(n)) => true,
            Ok(Token::Function(name)) => ["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "color"].iter().any(|n| name.eq_ignore_ascii_case(n)),
            _ => false,
        };
        input.reset(&before);
        if color_start {
            // The functions that read the element stay in the text.
            let words = |i: &mut Parser| {
                let start = i.position();
                let text = super::color::color_words(i, 0)?;
                let source = i.slice_from(start);
                Ok::<_, ()>(if super::math::reads_element(source) { source.to_string() } else { text })
            };
            if let Ok(text) = input.try_parse(words) {
                if space {
                    out.push(' ');
                }
                space = false;
                out.push_str(&text);
                continue;
            }
            input.reset(&before);
        }
        if let Some(text) = super::math::text(input) {
            if space {
                out.push(' ');
            }
            space = false;
            out.push_str(&text);
            continue;
        }
        let Ok(token) = input.next_including_whitespace_and_comments().cloned() else { return };
        if matches!(token, Token::WhiteSpace(_) | Token::Comment(_)) {
            space |= !out.is_empty() && !out.ends_with([' ', '(', '[']);
            continue;
        }
        if matches!(token, Token::Comma) {
            out.push_str(", ");
            space = false;
            continue;
        }
        if let Token::Delim(c @ ('/' | '*' | '+' | '-')) = token {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            out.push(c);
            out.push(' ');
            space = false;
            // The white space after the operator is in the text.
            while input.try_parse(|i| i.expect_whitespace().map(|_| ())).is_ok() {}
            continue;
        }
        if space && !out.ends_with(' ') {
            out.push(' ');
        }
        space = false;
        match token {
            Token::Ident(ref name) if rules.names => cssparser::serialize_identifier(name, out).unwrap_or_default(),
            Token::Ident(ref name) => cssparser::serialize_identifier(&name.to_ascii_lowercase(), out).unwrap_or_default(),
            Token::QuotedString(ref s) => out.push_str(&quoted(s)),
            Token::UnquotedUrl(ref url) => {
                out.push_str("url(");
                out.push_str(&quoted(url));
                out.push(')');
            }
            Token::Number { value, .. } => {
                out.push_str(&number(value));
                if value == 0.0 {
                    out.push_str(match rules.zero {
                        Zero::Number | Zero::Factor => "",
                        Zero::Px => "px",
                        Zero::Deg => "deg",
                    });
                }
            }
            Token::Percentage { unit_value, .. } if rules.zero == Zero::Factor => out.push_str(&number(unit_value)),
            Token::Percentage { unit_value, .. } => {
                out.push_str(&number((f64::from(unit_value) * 1.0e8).round() as f32 / 1.0e6));
                out.push('%');
            }
            Token::Dimension { value, ref unit, .. } => {
                out.push_str(&number(value));
                out.push_str(&unit.to_ascii_lowercase());
            }
            Token::Function(ref name) => {
                let lower = name.to_ascii_lowercase();
                // The arguments of `repeat()` are tracks. The others have the unit of the function.
                let zero = if lower == "repeat" { rules.zero } else { zero_of(&lower) };
                let mut inner = String::new();
                if lower == "calc-size" {
                    inner = size_function(input).unwrap_or_default();
                } else {
                    write_block(input, Rules { zero, ..rules }, &mut inner);
                }
                out.push_str(&function_text(&lower, inner));
            }
            Token::ParenthesisBlock => {
                out.push('(');
                write_block(input, rules, out);
                out.push(')');
            }
            Token::SquareBracketBlock => {
                // The names of grid lines.
                out.push('[');
                write_block(input, Rules { names: true, ..rules }, out);
                out.push(']');
            }
            other => {
                use cssparser::ToCss;
                let _ = other.to_css(out);
            }
        }
    }
}

/// The arguments of `calc-size()`.
fn size_function(input: &mut Parser) -> Result<String, ()> {
    let arguments = |i: &mut Parser| -> Result<String, ()> {
        let mut basis = String::new();
        let rules = Rules { zero: Zero::Px, names: false };
        let _: Result<(), cssparser::ParseError<()>> = i.parse_until_before(cssparser::Delimiter::Comma, |i| {
            write_tokens(i, rules, &mut basis);
            Ok(())
        });
        i.expect_comma().map_err(|_| ())?;
        Ok(format!("{basis}, {}", super::math::size_text(i)?))
    };
    input.parse_nested_block(|i| arguments(i).map_err(|()| i.new_custom_error::<(), ()>(()))).map_err(|_| ())
}

fn write_block(input: &mut Parser, rules: Rules, out: &mut String) {
    let mut inner = String::new();
    let _: Result<(), cssparser::ParseError<()>> = input.parse_nested_block(|i| {
        write_tokens(i, rules, &mut inner);
        Ok(())
    });
    out.push_str(&inner);
}

/// The functions of `transform` whose name has a capital letter.
const CAPITALS: [&str; 11] = ["translateX", "translateY", "translateZ", "scaleX", "scaleY", "scaleZ", "rotateX", "rotateY", "rotateZ", "skewX", "skewY"];

/// The text of a function from its name in lower case and the normal form of its arguments. Some functions have a
/// shorter form or another order in the text.
fn function_text(name: &str, inner: String) -> String {
    let plain = name.strip_prefix("repeating-").unwrap_or(name);
    let inner = match plain {
        "drop-shadow" => shadow_words(&inner),
        "grayscale" | "invert" | "opacity" | "sepia" => match inner.parse::<f32>() {
            Ok(v) if v > 1.0 => "1".to_string(),
            _ => inner,
        },
        "linear-gradient" | "radial-gradient" | "conic-gradient" => gradient_words(plain, &inner),
        "-webkit-gradient" => point_gradient_words(&inner),
        "image-set" | "-webkit-image-set" => return format!("image-set({})", items(&inner).into_iter().map(image_option_words).collect::<Vec<_>>().join(", ")),
        "circle" | "ellipse" | "polygon" => shape_words(&inner),
        "ray" => ray_words(&inner),
        "inset" => {
            let (edges, round) = inner.split_once(" round ").map_or((&*inner, String::new()), |(e, r)| (e, format!(" round {r}")));
            let four = match components(edges)[..] {
                [a] => [a, a, a, a],
                [a, b] => [a, b, a, b],
                [a, b, c] => [a, b, c, b],
                [a, b, c, d] => [a, b, c, d],
                _ => return format!("inset({inner})"),
            };
            format!("{}{round}", sides(&four))
        }
        _ => inner,
    };
    let name = CAPITALS.iter().find(|n| n.eq_ignore_ascii_case(name)).copied().unwrap_or(name);
    format!("{name}({inner})")
}

/// The words of a shadow: the color is first, and `inset` is last.
fn shadow_words(shadow: &str) -> String {
    let is_length = |p: &str| p.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')) || p.split_once('(').is_some_and(|(name, _)| super::math::is_math(name));
    let (lengths, rest): (Vec<&str>, Vec<&str>) = components(shadow).into_iter().partition(|p| is_length(p));
    let (inset, color): (Vec<&str>, Vec<&str>) = rest.into_iter().partition(|p| *p == "inset");
    [color, lengths, inset].concat().join(" ")
}

/// One option of `image-set()`: the image, the resolution, and the type. A string is a URL.
fn image_option_words(option: &str) -> String {
    let words = components(option);
    let image = match words.first() {
        Some(s) if s.starts_with('"') => format!("url({s})"),
        Some(s) => s.to_string(),
        None => return String::new(),
    };
    let (kind, density): (Vec<&str>, Vec<&str>) = words[1..].iter().partition(|w| w.starts_with("type("));
    [vec![image.as_str()], density, kind].concat().join(" ")
}

/// The words of a basic shape: without the initial radii, and with the position of the center on both axes.
fn shape_words(inner: &str) -> String {
    let inner = inner.strip_prefix("nonzero, ").unwrap_or(inner);
    let (radii, at) = match inner.strip_prefix("at ") {
        Some(at) => ("", Some(at)),
        None => inner.split_once(" at ").map_or((inner, None), |(r, at)| (r, Some(at))),
    };
    let radii = if matches!(radii, "closest-side" | "closest-side closest-side") { "" } else { radii };
    let at = at.map(|at| format!("at {}", position_words(at)));
    [radii, at.as_deref().unwrap_or("")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The arguments of `-webkit-gradient()`: the keywords of the points are percentages, and the position of a stop is a number.
fn point_gradient_words(inner: &str) -> String {
    let word = |w: &str| match w {
        "left" | "top" => "0%".to_string(),
        "center" => "50%".to_string(),
        "right" | "bottom" => "100%".to_string(),
        w => w.to_string(),
    };
    let args = items(inner).into_iter().map(|arg| {
        let position = arg.strip_prefix("color-stop(").and_then(|a| a.split_once('%'));
        match position.and_then(|(v, rest)| Some((v.parse::<f32>().ok()?, rest))) {
            Some((v, rest)) => format!("color-stop({}{rest}", number(v / 100.0)),
            None if arg.contains('(') && !super::math::reads_element(arg) && ["from(", "to(", "color-stop("].iter().any(|f| arg.starts_with(f)) => arg.to_string(),
            None => components(arg).into_iter().map(word).collect::<Vec<_>>().join(" "),
        }
    });
    args.collect::<Vec<_>>().join(", ")
}

/// The arguments of a gradient of CSS Images 4 in the shortest form. `name` has no `repeating-`.
fn gradient_words(name: &str, inner: &str) -> String {
    let args = items(inner);
    let Some((first, stops)) = args.split_first() else { return String::new() };
    let words = components(first);
    let mut config: Vec<String> = Vec::new();
    // The interpolation is at the end of the first argument.
    let space = words.iter().position(|w| *w == "in").map(|at| {
        let len = words[at + 1..].iter().take_while(|w| !matches!(**w, "to" | "from" | "at") && !w.starts_with(|c: char| c.is_ascii_digit() || c == '-')).count();
        (at, words[at..=at + len].join(" "))
    });
    let others: Vec<&str> = match &space {
        Some((at, text)) => {
            let n = components(text).len();
            [&words[..*at], &words[at + n..]].concat()
        }
        None => words,
    };
    let starts = |w: &[&str]| w.iter().position(|w| *w == "at");
    let place = |at: Option<usize>| at.map(|i| position_words(&others[i + 1..].join(" "))).filter(|p| p != "center center" && p != "50% 50%");
    let is_config = space.is_some()
        || match name {
            "linear-gradient" => others.first() == Some(&"to") || super::values::angle_of_text(first).is_some() || *first == "0px",
            "radial-gradient" => {
                let shape = |w: &&str| matches!(*w, "circle" | "ellipse" | "at" | "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner");
                others.first().is_some_and(shape) || others.first().is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit() || c == '.') || w.split_once('(').is_some_and(|(n, _)| super::math::is_math(n)))
            }
            _ => matches!(others.first(), Some(&"from" | &"at")),
        };
    if is_config {
        match name {
            "linear-gradient" => match others[..] {
                [] | ["to", "bottom"] => {}
                ["to", a @ ("top" | "bottom"), b] => config.push(format!("to {b} {a}")),
                [angle] if angle != "to" => match super::values::angle_of_text(angle) {
                    Some(180.0) => {}
                    _ => config.push(if angle == "0px" { "0deg".to_string() } else { angle.to_string() }),
                },
                _ => config.push(others.join(" ")),
            },
            "radial-gradient" => {
                let at = starts(&others);
                let shape = &others[..at.unwrap_or(others.len())];
                let sized = shape.iter().any(|w| !matches!(*w, "circle" | "ellipse" | "farthest-corner" | "farthest-side" | "closest-side" | "closest-corner"));
                config.extend((shape.contains(&"circle") && !sized).then(|| "circle".to_string()));
                config.extend(shape.iter().filter(|w| !matches!(**w, "circle" | "ellipse" | "farthest-corner")).map(|w| w.to_string()));
                config.extend(place(at).map(|p| format!("at {p}")));
            }
            _ => {
                let at = starts(&others);
                let from = &others[..at.unwrap_or(others.len())];
                if from.len() > 1 && !matches!(super::values::angle_of_text(from[1]), Some(0.0)) && from[1] != "0" {
                    config.push(from.join(" "));
                }
                config.extend(place(at).map(|p| format!("at {p}")));
            }
        }
        config.extend(space.map(|(_, text)| text.strip_suffix(" shorter hue").map_or(text.clone(), str::to_string)).filter(|t| t != "in srgb"));
    }
    let stops = if is_config { stops } else { &args[..] };
    let unit = |p: &str| if p == "0" { if name == "conic-gradient" { "0deg".to_string() } else { "0px".to_string() } } else { p.to_string() };
    let mut out: Vec<String> = if config.is_empty() { Vec::new() } else { vec![config.join(" ")] };
    for stop in stops {
        match components(stop)[..] {
            // A stop with two positions is two stops.
            [color, a, b] => out.extend([format!("{color} {}", unit(a)), format!("{color} {}", unit(b))]),
            [color, a] => out.push(format!("{color} {}", unit(a))),
            _ => out.push(unit(stop)),
        }
    }
    out.join(", ")
}

/// The normal form of the text of a value that is valid for the syntax.
fn normal(source: &str, rules: Rules) -> String {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    let mut out = String::new();
    write_tokens(&mut parser, rules, &mut out);
    out
}

/// The normal form of the text of a value whose identifiers keep their case.
pub(crate) fn normal_names(source: &str) -> String {
    normal(source.trim_ascii(), Rules { zero: Zero::Number, names: true })
}

/// The parts of a text between the characters that `split` accepts, out of brackets and strings.
fn split_top(text: &str, split: impl Fn(char) -> bool) -> Vec<&str> {
    let (mut depth, mut quote, mut escaped, mut from) = (0i32, None, false, 0);
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if depth == 0 && split(c) => {
                out.push(text[from..i].trim_ascii());
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(text[from..].trim_ascii());
    out
}

/// The items of a list with commas.
fn items(text: &str) -> Vec<&str> {
    split_top(text, |c| c == ',')
}

/// The components of a value with spaces.
fn components(text: &str) -> Vec<&str> {
    split_top(text, |c| c == ' ').into_iter().filter(|p| !p.is_empty()).collect()
}

/// The text of one specified value (or of one item of a list) from its text in the source.
fn specified(syn: Syn, value: &Sv, source: &str) -> String {
    if matches!(syn, Syn::TouchAction) && source.trim_ascii().eq_ignore_ascii_case("manipulation") {
        return "manipulation".to_string();
    }
    // The value of a color with one of these functions is different for each element.
    if matches!(syn, Syn::Color) && super::math::reads_element(source) {
        return source.trim_ascii().to_string();
    }
    // A value with one form only: its text does not depend on the source.
    if let Some(text) = plain_text(value) {
        return text;
    }
    if let (Syn::Tags(features), Sv::Tags(list)) = (syn, value) {
        return tags_text(list, features);
    }
    let text = normal(source, syntax_rules(syn));
    match syn {
        // `ex-height` is the metric of a number without a name.
        Syn::Items(ItemSyn::Easing) if text.starts_with("steps(") || text.starts_with("linear(") => match value {
            Sv::Easing(e) => e.text(),
            _ => text,
        },
        Syn::OriginAxis(_) => match text.as_str() {
            "left" | "top" => "0%".to_string(),
            "center" => "50%".to_string(),
            "right" | "bottom" => "100%".to_string(),
            _ => text,
        },
        Syn::SizeAdjust => text.trim_start_matches("ex-height ").to_string(),
        Syn::Shadows | Syn::TextShadows => items(&text).into_iter().map(shadow_words).collect::<Vec<_>>().join(", "),
        Syn::Alpha => match (value, text.strip_suffix('%')) {
            (Sv::Num(v), Some(_)) => number(*v),
            _ => text,
        },
        // An integer has all its digits, and a large one is the limit.
        Syn::Int | Syn::ZIndex | Syn::ColumnCount | Syn::Lines | Syn::LineClamp => match source.trim_ascii().parse::<i128>() {
            Ok(v) => v.clamp(i32::MIN.into(), i32::MAX.into()).to_string(),
            Err(_) => text,
        },
        Syn::Reflect => match components(&text)[..] {
            [side] => format!("{side} 0px"),
            [side, image] if image.ends_with(')') && !image.starts_with("calc(") => format!("{side} 0px {image}"),
            _ => text,
        },
        Syn::Ratio => {
            let sides = components(&text).into_iter().filter(|w| *w != "auto").collect::<Vec<_>>().join(" ");
            let auto = components(&text).contains(&"auto");
            match (auto, sides.as_str()) {
                (_, "") => "auto".to_string(),
                (auto, s) => format!("{}{s}{}", if auto { "auto " } else { "" }, if s.contains(" / ") { "" } else { " / 1" }),
            }
        }
        Syn::Origin => match components(&text)[..] {
            [x, y, z] => format!("{} {z}", position_words(&format!("{x} {y}"))),
            _ => position_words(&text),
        },
        Syn::Translate => match components(&text)[..] {
            [x, "0px"] | [x, "0px", "0px"] => x.to_string(),
            [x, y, "0px"] => format!("{x} {y}"),
            _ => text,
        },
        Syn::Scale => {
            let parts: Vec<String> = components(&normal(source, Rules { zero: Zero::Factor, names: false })).into_iter().map(str::to_string).collect();
            match &parts[..] {
                [x, y] | [x, y, _] if x == y && parts.get(2).is_none_or(|z| z == "1") => x.clone(),
                [x, y, z] if z == "1" => format!("{x} {y}"),
                _ => parts.join(" "),
            }
        }
        Syn::Rotate if text == "none" => text,
        Syn::Rotate => {
            let parts = components(&text);
            let angle = parts.iter().find(|p| super::values::angle_of_text(p).is_some() || p.contains('(')).copied().unwrap_or("");
            let axis: Vec<&str> = parts.iter().copied().filter(|p| *p != angle).collect();
            match axis[..] {
                [] | ["z"] | ["0", "0", "1"] => angle.to_string(),
                ["x"] | ["1", "0", "0"] => format!("x {angle}"),
                ["y"] | ["0", "1", "0"] => format!("y {angle}"),
                _ => format!("{} {angle}", axis.join(" ")),
            }
        }
        Syn::ClipRect => match text.strip_prefix("rect(").and_then(|t| t.strip_suffix(')')) {
            Some(inner) if !inner.contains(", ") => format!("rect({})", components(inner).join(", ")),
            _ => text,
        },
        Syn::Shape(outside) => {
            let default = if outside { "margin-box" } else { "border-box" };
            let parts = components(&text);
            let (boxes, shape): (Vec<&str>, Vec<&str>) = parts.into_iter().partition(|p| p.ends_with("-box"));
            let shape = match value {
                Sv::Shape(Some(s)) => specified_path(&s.form).unwrap_or_else(|| shape.join(" ")),
                _ => shape.join(" "),
            };
            with_box(shape, &boxes, default)
        }
        Syn::BorderShape => match value {
            Sv::Shapes(shapes) => {
                let mut shapes = shapes.iter().flatten();
                let words = components(&text).into_iter().map(|word| match if word.ends_with("-box") { None } else { shapes.next() } {
                    Some(s) => specified_path(&s.form).unwrap_or_else(|| word.to_string()),
                    None => word.to_string(),
                });
                words.collect::<Vec<_>>().join(" ")
            }
            _ => text,
        },
        Syn::BgSize | Syn::Layers(LayerSyn::Size) => items(&text).into_iter().map(size_words).collect::<Vec<_>>().join(", "),
        Syn::OffsetAnchor | Syn::OffsetPosition if text == "auto" || text == "normal" => text,
        Syn::Position2 | Syn::OffsetAnchor | Syn::OffsetPosition | Syn::Layers(LayerSyn::Position) => items(&text).into_iter().map(position_words).collect::<Vec<_>>().join(", "),
        Syn::Radius | Syn::SnapAlign => match components(&text)[..] {
            [a, b] if a == b => a.to_string(),
            _ => text,
        },
        Syn::ClipMargin => {
            let parts = components(&text);
            let edge = parts.iter().find(|p| p.ends_with("-box") && **p != "padding-box");
            let length = parts.iter().find(|p| !p.ends_with("-box")).filter(|l| **l != "0px");
            match (edge, length) {
                (Some(e), Some(l)) => format!("{e} {l}"),
                (Some(p), None) | (None, Some(p)) => p.to_string(),
                (None, None) => "0px".to_string(),
            }
        }
        // The computed value has the name `flow-start` for `flex-start`.
        Syn::Align(_) => text.trim_start_matches("first ").to_string(),
        Syn::SnapType => text.strip_suffix(" proximity").unwrap_or(&text).to_string(),
        Syn::Svg(name) => svg_words(name, &text),
        Syn::PathData => match value {
            Sv::Str(path) => path.clone(),
            _ => text,
        },
        Syn::OffsetPath => match value {
            Sv::Motion(Some(path)) => route_text(&path.route, path.area, &|_| String::new()),
            Sv::Route(_) => {
                let (boxes, shape): (Vec<&str>, Vec<&str>) = components(&text).into_iter().partition(|p| p.ends_with("-box"));
                with_box(shape.join(" "), &boxes, "border-box")
            }
            _ => "none".to_string(),
        },
        Syn::OffsetRotate => {
            let words = components(&text);
            let (names, angles): (Vec<&str>, Vec<&str>) = words.iter().partition(|w| matches!(**w, "auto" | "reverse"));
            [names, angles].concat().join(" ")
        }
        // A name that is one identifier has no quotation marks.
        Syn::Items(ItemSyn::AnimationName) => match value {
            Sv::Str(name) => animation_name_text(name),
            _ => text,
        },
        _ => text,
    }
}

/// The text of a presentation property of SVG from its normal form.
fn svg_words(name: &str, text: &str) -> String {
    match name {
        "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" => match text.strip_suffix('%').and_then(|p| p.parse::<f32>().ok()) {
            Some(p) => number(p / 100.0),
            None => text.to_string(),
        },
        "stroke-dasharray" => text.replace(',', "").split_ascii_whitespace().collect::<Vec<_>>().join(", "),
        // The text ends at the last part that the rest of the order does not give.
        "paint-order" => {
            let words = components(text);
            fn full<'a>(list: &[&'a str]) -> Vec<&'a str> {
                let rest = ["fill", "stroke", "markers"].into_iter().filter(|w| !list.contains(w));
                list.iter().copied().chain(rest).collect()
            }
            (1..words.len()).find(|n| full(&words[..*n]) == full(&words)).map_or(text.to_string(), |n| words[..n].join(" "))
        }
        _ => text.to_string(),
    }
}

fn size_one(s: &Size) -> String {
    match s {
        Size::Lp(l) => lp(l),
        _ => "auto".to_string(),
    }
}

/// A size of a background image. One size is the width, and the text has the height too.
fn size_words(text: &str) -> String {
    match components(text)[..] {
        ["auto", "auto"] => "auto".to_string(),
        [one] if !matches!(one, "auto" | "cover" | "contain") => format!("{one} auto"),
        _ => text.to_string(),
    }
}

/// A position with both axes. The horizontal one is first.
fn position_words(text: &str) -> String {
    let parts = components(text);
    let vertical = |p: &str| matches!(p, "top" | "bottom");
    match parts[..] {
        [one] if vertical(one) => format!("center {one}"),
        [one] => format!("{one} center"),
        [a, b] if vertical(a) || matches!(b, "left" | "right") => format!("{b} {a}"),
        [_, _] => text.to_string(),
        // The pairs of an edge and a distance.
        _ if vertical(parts[0]) || parts[0] == "center" && !vertical(parts[1]) => {
            let second = parts.iter().skip(1).position(|p| matches!(*p, "left" | "right" | "center")).map_or(parts.len(), |i| i + 1);
            [&parts[second..], &parts[..second]].concat().join(" ")
        }
        _ => text.to_string(),
    }
}

/// The text of a specified `path()`, or `None` for another shape.
fn specified_path(form: &Form<Len>) -> Option<String> {
    let Form::Path(path) = form else { return None };
    (!path.shape).then(|| path_text(path, true, &|l: &Len| if let Len::Px(v) = l { number(*v) } else { "0".to_string() }))
}

/// The text of a shape with its reference box. The default box is not in the text.
fn with_box(shape: String, boxes: &[&str], default: &str) -> String {
    match boxes[..] {
        [area] if shape.is_empty() => area.to_string(),
        [area] if area != default => format!("{shape} {area}"),
        _ => shape,
    }
}

/// The arguments of `ray()` in the order of the syntax, without the size `closest-side`.
fn ray_words(inner: &str) -> String {
    let parts = components(inner);
    let at = parts.iter().position(|p| *p == "at").unwrap_or(parts.len());
    let is_size = |p: &str| RaySize::from_kw(p).is_some();
    let (mut words, place) = (parts[..at].to_vec(), parts.get(at + 1..).unwrap_or_default());
    // The words of a ray can come after its position.
    let after = place.iter().position(|p| is_size(p) || *p == "contain" || super::values::angle_of_text(p).is_some()).unwrap_or(place.len());
    words.extend(&place[after..]);
    words.sort_by_key(|w| if is_size(w) { 1 } else if *w == "contain" { 2 } else { 0 });
    words.retain(|w| *w != "closest-side");
    let text = words.join(" ");
    if after == 0 { text } else { format!("{text} at {}", position_words(&place[..after].join(" "))) }
}

/// The text of an `offset-path`. `one` gives the text of a length.
fn route_text(route: &Route<LP>, area: ShapeBox, form: &dyn Fn(&Form<LP>) -> String) -> String {
    let text = match route {
        Route::Path(text) => text.to_string(),
        Route::Ray(ray) => {
            let size = RaySize::NAMES.iter().find(|n| n.1 == ray.size && ray.size != RaySize::ClosestSide).map_or(String::new(), |n| format!(" {}", n.0));
            let at = ray.at.as_ref().map_or(String::new(), |[x, y]| format!(" at {} {}", lp(x), lp(y)));
            format!("ray({}deg{size}{}{at})", number(ray.angle), if ray.contain { " contain" } else { "" })
        }
        Route::Shape(f) => form(f),
    };
    let boxes = if area == ShapeBox::Border && !text.is_empty() { Vec::new() } else { vec![area.name()] };
    with_box(text, &boxes, "")
}

/// The specified text of a position on each axis.
pub(super) fn position_axes(source: &str) -> (String, String) {
    let words = position_words(&normal(source, syntax_rules(Syn::Position2)));
    let parts = components(&words);
    let at = parts.iter().skip(1).position(|p| matches!(*p, "top" | "bottom" | "center")).map_or(1, |i| i + 1);
    (parts[..at].join(" "), parts[at..].join(" "))
}

/// The text of `will-change`.
pub fn will_change_text(names: &[crate::style::Text]) -> String {
    if names.is_empty() {
        return "auto".to_string();
    }
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(", ")
}

/// The text of `font-family`. A name that is not one identifier is a string, and so is the name of a generic family in quotation marks.
pub(crate) fn families_text(list: &[String]) -> String {
    let one = |f: &String| if f.starts_with('"') || (ident(f) == *f && !super::properties::is_wide_keyword(f)) { f.clone() } else { quoted(f) };
    list.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// The text of OpenType tags with their values. The value 1 of a feature is not in the text.
fn tags_text(list: &[([u8; 4], f32)], features: bool) -> String {
    let one = |(tag, value): &([u8; 4], f32)| {
        let tag = quoted(&String::from_utf8_lossy(tag));
        if features && *value == 1.0 { tag } else { format!("{tag} {}", number(*value)) }
    };
    list.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// The text of a value that has one form only, or `None`.
fn plain_text(value: &Sv) -> Option<String> {
    Some(match value {
        Sv::Kw(s) => s.clone(),
        Sv::WillChange(names) => will_change_text(names),
        Sv::Color(CssColor::Current) => "currentcolor".to_string(),
        Sv::Image(BgImage::None) => "none".to_string(),
        Sv::DecorLines(bits) => decor_text(DecorLines(*bits)),
        Sv::AutoFlow(flow) => auto_flow_text(*flow),
        Sv::GridLine(line) => grid_line_text(line),
        Sv::Repeat(x, y) => repeat_text(*x, *y),
        Sv::Areas(areas) => areas_text(areas),
        Sv::CounterStyle(style) => style_text(style),
        Sv::Counters(list) => counters_text(list),
        Sv::Names(list) => names_text(list),
        Sv::Content(list) => content_list_text(list, &|url| url.to_string()),
        Sv::Families(list) => families_text(list),
        Sv::Alternates(list) => Alternates::text_of(list),
        Sv::InitialLetter(v) => v.text(),
        Sv::TouchAction(bits) => TouchAction(*bits).words(),
        Sv::Oblique(angle) if *angle == 0.0 => "normal".to_string(),
        Sv::Quotes(pairs) => quotes_text(pairs),
        Sv::Anchor(value) => value.text(),
        Sv::Align(a) if a.kind == AlignKind::Start => a.text(),
        Sv::Tracks(list) if list.is_empty() => "none".to_string(),
        _ => return None,
    })
}

/// The text of a component that the source does not have: a longhand that a shorthand sets to its initial value.
fn initial_text(prop: Prop, value: &Sv) -> String {
    if matches!(prop.syntax(), Syn::OffsetRotate) {
        return "auto".to_string();
    }
    if let Some(text) = plain_text(value) {
        return text;
    }
    match value {
        Sv::Num(v) if matches!(prop, Prop::TransitionDuration | Prop::TransitionDelay | Prop::AnimationDuration | Prop::AnimationDelay) => if v.is_sign_negative() { "auto".to_string() } else { format!("{}s", number(v / 1000.0)) },
        Sv::Num(v) => number(*v),
        Sv::Len(l) => len_text(l),
        Sv::Pair(a, b) => format!("{} {}", len_text(a), len_text(b)),
        Sv::Origin(p) => p.iter().map(len_text).collect::<Vec<_>>().join(" "),
        Sv::Color(CssColor::Rgba(Color::TRANSPARENT)) => "transparent".to_string(),
        Sv::Color(c) => c.used_text(Color::TRANSPARENT.into(), "currentcolor"),
        Sv::Easing(e) => e.text(),
        Sv::Motion(None) => "none".to_string(),
        Sv::SizePair(a, _) => initial_text(prop, a),
        Sv::AutoTracks(list) => list.iter().map(|t| track_text(t, &len_text)).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// The text of a specified length.
pub(super) fn len_text(l: &Len) -> String {
    let unit = |v: f32, unit: &str| format!("{}{unit}", number(v));
    match l {
        Len::Px(v) => unit(*v, "px"),
        Len::Em(v) | Len::Qem(v) => unit(*v, "em"),
        Len::Rem(v) => unit(*v, "rem"),
        Len::Lh(v) => unit(*v, "lh"),
        Len::Rlh(v) => unit(*v, "rlh"),
        Len::Vw(v) => unit(*v, "vw"),
        Len::Vh(v) => unit(*v, "vh"),
        Len::Vmin(v) => unit(*v, "vmin"),
        Len::Vmax(v) => unit(*v, "vmax"),
        Len::Cq(c, v) => unit(*v, c.name()),
        Len::Font(u, v) => unit(*v, u.name()),
        Len::Pct(v) => percent(*v),
        Len::Calc(_) => String::new(),
    }
}

fn percent(v: f32) -> String {
    // An infinite percentage of a calculation shows as the largest number.
    format!("{}%", number(((f64::from(v) * 1.0e8).round() as f32 / 1.0e6).clamp(f32::MIN, f32::MAX)))
}

/// The longhands of `border-image` with the texts of their initial values.
const BORDER_IMAGE_INITIAL: [(&str, &str); 5] =
    [("border-image-source", "none"), ("border-image-slice", "100%"), ("border-image-width", "1"), ("border-image-outset", "0"), ("border-image-repeat", "stretch")];

/// The shortest text of the edges or of the repetition of a border image. `fill` is last.
fn border_image_text(text: &str) -> String {
    let (fill, v): (Vec<&str>, Vec<&str>) = components(text).into_iter().partition(|p| *p == "fill");
    let at = |i: usize| v.get(i).or_else(|| v.get(i.saturating_sub(2))).or(v.first()).copied().unwrap_or("");
    let edges = sides(&[at(0), at(1), at(2), at(3)]);
    if fill.is_empty() { edges } else { edges + " fill" }
}

/// The texts of the components of a declaration. A value takes the last text that gave it.
struct Texts {
    list: super::properties::Sources,
    /// For a long list: the place of the last text of each value, for each of `SIDES`.
    places: HashMap<String, [Option<usize>; 3]>,
}

impl Texts {
    /// `left top` has one value for the two axes: each axis takes the text without a side of the other axis.
    const SIDES: [&'static [&'static str]; 3] = [&[], &["top", "bottom"], &["left", "right"]];

    fn new(list: super::properties::Sources) -> Texts {
        let mut places: HashMap<String, [Option<usize>; 3]> = HashMap::new();
        if list.len() > 64 {
            for (i, (value, text)) in list.iter().enumerate() {
                let known = places.entry(format!("{value:?}")).or_default();
                for (place, sides) in known.iter_mut().zip(Self::SIDES) {
                    if !sides.iter().any(|s| text.starts_with(s)) {
                        *place = Some(i);
                    }
                }
            }
        }
        Texts { list, places }
    }

    /// The text of a value that begins with no word of `SIDES[sides]`.
    fn find(&self, value: &Sv, sides: usize) -> Option<&str> {
        if !self.places.is_empty() {
            return self.places.get(&format!("{value:?}"))?[sides].map(|i| &*self.list[i].1);
        }
        let own = |text: &str| !Self::SIDES[sides].iter().any(|s| text.starts_with(s));
        self.list.iter().rev().find(|(v, text)| v == value && own(text)).map(|(_, text)| &**text)
    }
}

/// The computed values of a border image for the four sides, in the shortest form.
pub(crate) fn edges_text(edges: &[BorderImageEdge; 4]) -> String {
    let text = edges.each_ref().map(|e| match e {
        BorderImageEdge::Auto => "auto".to_string(),
        BorderImageEdge::Number(n) => number(*n),
        BorderImageEdge::Lp(l) => lp(l),
    });
    sides(&text.each_ref().map(String::as_str))
}

pub(crate) fn slice_text(slice: &BorderSlice) -> String {
    edges_text(&slice.edges) + if slice.fill { " fill" } else { "" }
}

pub(crate) fn border_repeat_text((x, y): (BorderRepeat, BorderRepeat)) -> String {
    pair(&kw(&x), &kw(&y))
}

/// The texts of the longhands of a declaration without `var()`: each longhand with its specified value.
/// `None` if the value is not valid for the property.
pub fn declared(name: &str, text: &str) -> Option<Vec<(Prop, String)>> {
    if super::math::reads_element(text) { super::math::with_element(name, None, || declared_in(name, text)).0 } else { declared_in(name, text) }
}

fn declared_in(name: &str, text: &str) -> Option<Vec<(Prop, String)>> {
    use super::properties::PValue;
    let (values, sources) = super::properties::parse_with_sources(name, text)?;
    super::math::restart();
    let sources = Texts::new(sources);
    let source = |value: &Sv| sources.find(value, 0);
    // One value of a list for the gaps has the syntax of the property of one line.
    let syntax = |prop: Prop| if let Syn::Rule(rule) = prop.syntax() { rule.value() } else { prop.syntax() };
    let one = |prop: Prop, value: &Sv| match match prop.syntax() {
        Syn::Layers(LayerSyn::Axis(false)) => sources.find(value, 1),
        Syn::Layers(LayerSyn::Axis(true)) => sources.find(value, 2),
        _ => source(value),
    } {
        Some(text) => specified(syntax(prop), value, text),
        None => initial_text(prop, value),
    };
    let len = |l: &Len| match source(&Sv::Len(l.clone())) {
        Some(text) => normal(text, syntax_rules(Syn::Lp)),
        None => len_text(l),
    };
    Some(
        values
            .into_iter()
            .map(|(prop, value)| {
                let text = match &value {
                    PValue::Inherit => "inherit".to_string(),
                    PValue::Initial => "initial".to_string(),
                    PValue::Unset => "unset".to_string(),
                    PValue::Revert => "revert".to_string(),
                    PValue::RevertLayer => "revert-layer".to_string(),
                    PValue::Value(v @ Sv::List(_)) if matches!(prop.syntax(), Syn::BorderSlice | Syn::BorderEdges(_) | Syn::BorderRepeat) => match source(v) {
                        Some(text) => border_image_text(&normal(text, syntax_rules(prop.syntax()))),
                        None if prop.name().starts_with("-webkit-") => "initial".to_string(),
                        None => BORDER_IMAGE_INITIAL.iter().find(|(name, _)| *name == prop.name()).map_or(String::new(), |(_, text)| text.to_string()),
                    },
                    PValue::Value(v @ Sv::List(_)) if matches!(prop.syntax(), Syn::Cursor) => normal(source(v).unwrap_or("auto"), syntax_rules(Syn::Cursor)),
                    PValue::Value(Sv::GapList(parts)) => {
                        let part = |(times, list): &(Times, Vec<Sv>)| times.text(&list.iter().map(|v| one(prop, v)).collect::<Vec<_>>().join(", "));
                        parts.iter().map(part).collect::<Vec<_>>().join(", ")
                    }
                    PValue::Value(Sv::List(list)) if matches!(prop.syntax(), Syn::Indent) => list.iter().map(|v| one(prop, v)).collect::<Vec<_>>().join(" "),
                    PValue::Value(Sv::List(list)) if matches!(prop.syntax(), Syn::TwoColors) => {
                        let color = |v: &Sv| source(v).map_or_else(|| initial_text(prop, v), |text| specified(Syn::Color, v, text));
                        list.iter().map(color).collect::<Vec<_>>().join(" ")
                    }
                    PValue::Value(Sv::List(list)) => list.iter().map(|v| one(prop, v)).collect::<Vec<_>>().join(", "),
                    PValue::Value(v) if source(v).is_some() => one(prop, v),
                    // The shorthand `border-radius` gives each corner one length of each axis.
                    PValue::Value(Sv::Pair(h, v)) if matches!(prop.syntax(), Syn::Radius) => {
                        let (h, v) = (len(h), len(v));
                        if h == v { h } else { format!("{h} {v}") }
                    }
                    PValue::Value(Sv::Tracks(list)) => tracks_text(list, &len),
                    PValue::Value(Sv::AutoTracks(list)) if !list.is_empty() => list.iter().map(|t| track_text(t, &len)).collect::<Vec<_>>().join(" "),
                    PValue::Value(v) => one(prop, v),
                };
                (prop, text)
            })
            .collect(),
    )
}

// ---- Shorthands ----

/// The text of a shorthand from the texts of its longhands, in the order of `longhand_names`. `None` if the
/// shorthand cannot represent the longhands. The texts have the normal form of this module.
/// `current` is the color of the element for a computed style, and `None` for a specified value.
pub fn shorthand_text(name: &str, values: &[&str], current: Option<&str>) -> Option<String> {
    let names = longhand_names(name)?;
    if names.len() != values.len() || values.iter().any(|v| v.is_empty()) {
        return None;
    }
    // A CSS-wide keyword is the value of all longhands or of none.
    let wide = |v: &str| matches!(v, "inherit" | "initial" | "unset" | "revert" | "revert-layer");
    if values.iter().any(|v| wide(v)) {
        return values.iter().all(|v| v == &values[0]).then(|| values[0].to_string());
    }
    let v = values;
    // The components that are not initial, or `none_text` if all are.
    let join = |parts: &[(&str, &str)], none_text: &str| {
        let shown: Vec<&str> = parts.iter().filter(|(v, initial)| v != initial).map(|(v, _)| *v).collect();
        if shown.is_empty() { none_text.to_string() } else { shown.join(" ") }
    };
    Some(match name {
        "margin" | "padding" | "inset" | "scroll-margin" | "scroll-padding" | "border-width" | "border-style" | "border-color" => sides(v),
        "corner-shape" => sides(v),
        "corner-top-shape" | "corner-right-shape" | "corner-bottom-shape" | "corner-left-shape" | "corner-block-start-shape" | "corner-block-end-shape"
        | "corner-inline-start-shape" | "corner-inline-end-shape" => pair(v[0], v[1]),
        "border-radius" => {
            let corners: Vec<Vec<&str>> = v.iter().map(|c| components(c)).collect();
            let h: Vec<&str> = corners.iter().filter_map(|c| c.first().copied()).collect();
            let w: Vec<&str> = corners.iter().filter_map(|c| c.last().copied()).collect();
            if h.len() != 4 {
                return None;
            }
            let (h, w) = (sides(&h), sides(&w));
            if h == w { h } else { format!("{h} / {w}") }
        }
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block" | "border-inline-width"
        | "border-inline-style" | "border-inline-color" | "border-block-width" | "border-block-style" | "border-block-color" | "gap"
        | "border-spacing" | "overflow" | "overscroll-behavior" | "contain-intrinsic-size" | "scroll-margin-inline" | "scroll-margin-block" | "scroll-padding-inline" | "scroll-padding-block" | "place-items" | "place-self" | "place-content" => pair(v[0], v[1]),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-inline" | "border-block" | "border-inline-start"
        | "border-inline-end" | "border-block-start" | "border-block-end" | "outline" => {
            // `border` sets the border image to its initial value, so it cannot represent another one.
            let image = |n: &str| BORDER_IMAGE_INITIAL.iter().find(|(name, _)| *name == n).map(|(_, initial)| *initial);
            if names.iter().zip(v).any(|(n, v)| image(n).is_some_and(|initial| initial != *v)) {
                return None;
            }
            // The sides have one width, one style, and one color.
            let part = |suffix: &str| {
                let mut of_part = names.iter().zip(v).filter(|(n, _)| image(n).is_none() && n.ends_with(suffix)).map(|(_, v)| *v);
                let first = of_part.next()?;
                of_part.all(|v| v == first).then_some(first)
            };
            let (width, style, color) = (part("-width")?, part("-style")?, part("-color")?);
            // The text of a line in which each part has its initial value.
            let initial = match name {
                "outline" => "none",
                _ if name.contains("-inline-") || name.contains("-block-") => "none",
                _ => "",
            };
            match current {
                Some(_) => format!("{width} {style} {color}"),
                // `border: none` has no text: the longhands have it.
                None => Some(join(&[(width, "medium"), (style, "none"), (color, "currentcolor")], initial)).filter(|t| !t.is_empty())?,
            }
        }
        "marker" => return v.iter().all(|m| *m == v[0]).then(|| v[0].to_string()),
        "background-position" | "mask-position" => return positions(v[0], v[1]),
        "background" | "mask" => {
            let mut v = v.to_vec();
            let at = if name == "mask" { 1 } else { 2 };
            let position = positions(v[at], v[at + 1])?;
            v[at] = &position;
            v.remove(at + 1);
            return Some(layers(&v, name == "mask", current.is_some()));
        }
        "border-image" if current.is_some() && v[0] == "none" || v.iter().zip(BORDER_IMAGE_INITIAL).all(|(v, i)| *v == i.1) => "none".to_string(),
        "border-image" if current.is_none() && v[1..].iter().zip(&BORDER_IMAGE_INITIAL[1..]).all(|(v, i)| *v == i.1) => v[0].to_string(),
        "border-image" => format!("{} {} / {} / {} {}", v[0], v[1], v[2], v[3], v[4]),
        "font" => {
            let (style, weight, size, line_height, family, caps) = (v[0], v[1], v[2], v[3], v[4], v[6]);
            let weight = if weight == "400" { "normal" } else { weight };
            // The shorthand has only the keywords of `font-stretch`, and only `small-caps` of `font-variant`.
            let percent = v[11].strip_suffix('%').and_then(|p| p.parse::<f32>().ok());
            let width = percent.map_or(Some(v[11]), |p| super::font_face::WIDTHS.iter().find(|w| w.1 == p).map(|w| w.0))?;
            let initial = |i: usize| v[i] == if matches!(i, 12 | 15) { "auto" } else if i == 16 { "none" } else { "normal" };
            if !matches!(caps, "normal" | "small-caps") || ![5, 7, 8, 9, 10, 12, 13, 14, 15, 16].into_iter().all(initial) {
                return None;
            }
            let mut out: Vec<&str> = [style, caps, weight, width].into_iter().filter(|v| *v != "normal").collect();
            out.push(size);
            if line_height != "normal" {
                out.extend(["/", line_height]);
            }
            out.push(family);
            out.join(" ")
        }
        "font-variant" => match v {
            ["none", rest @ ..] => return rest.iter().all(|w| *w == "normal").then(|| "none".to_string()),
            _ => join(&v.iter().map(|w| (*w, "normal")).collect::<Vec<_>>(), "normal"),
        },
        "font-synthesis" => {
            let on = ["weight", "style", "small-caps"].into_iter().zip(v).filter(|(_, v)| **v == "auto");
            join(&on.map(|(word, _)| (word, "")).collect::<Vec<_>>(), "none")
        }
        "flex" => v.join(" "),
        "flex-flow" if current.is_some() => format!("{} {}", v[0], v[1]),
        "flex-flow" => join(&[(v[0], "row"), (v[1], "nowrap")], "row"),
        "grid-row" | "grid-column" => grid_lines(v),
        "grid-area" => grid_lines(&[v[0], v[1], v[2], v[3]]),
        "grid" if current.is_some() => format!("{} / {} / {} / {} / {} / {}", v[0], v[1], v[2], v[5], v[3], v[4]),
        "grid-template" => return grid_template(v[0], v[1], v[2]),
        "grid" => {
            let (rows, columns, areas, auto_rows, auto_columns, flow) = (v[0], v[1], v[2], v[3], v[4], v[5]);
            if auto_rows == "auto" && auto_columns == "auto" && flow == "row" {
                return grid_template(rows, columns, areas);
            }
            if areas != "none" {
                return None;
            }
            let auto = |flow: &str, tracks: &str| {
                let mut out = "auto-flow".to_string();
                if flow.ends_with("dense") {
                    out.push_str(" dense");
                }
                if tracks != "auto" {
                    out.push(' ');
                    out.push_str(tracks);
                }
                out
            };
            if flow.starts_with("column") {
                if columns != "none" || auto_rows != "auto" {
                    return None;
                }
                format!("{rows} / {}", auto(flow, auto_columns))
            } else {
                if rows != "none" || auto_columns != "auto" {
                    return None;
                }
                format!("{} / {columns}", auto(flow, auto_rows))
            }
        }
        "white-space" => match (v[0], v[1]) {
            ("collapse", "wrap") => "normal".to_string(),
            ("preserve", "nowrap") => "pre".to_string(),
            ("preserve", "wrap") => "pre-wrap".to_string(),
            ("preserve-breaks", "wrap") => "pre-line".to_string(),
            (collapse, mode) => join(&[(collapse, "collapse"), (mode, "wrap")], "normal"),
        },
        "text-wrap" => join(&[(v[0], "wrap"), (v[1], "auto")], "wrap"),
        "list-style" if current.is_some() => format!("{} {} {}", v[1], v[2], v[0]),
        "list-style" => {
            let (ty, position, image) = (v[0], v[1], v[2]);
            // `none` is the type and the image.
            if ty == "none" && image == "none" {
                join(&[(position, "outside"), ("none", "")], "none")
            } else {
                join(&[(position, "outside"), (image, "none"), (ty, "disc")], "disc")
            }
        }
        "position-try" if v[0] == "normal" => v[1].to_string(),
        "position-try" => format!("{} {}", v[0], v[1]),
        "container" if v[1] == "normal" => v[0].to_string(),
        "container" => format!("{} / {}", v[0], v[1]),
        "page-break-before" | "page-break-after" => match v[0] {
            "page" => "always".to_string(),
            "auto" | "avoid" | "left" | "right" => v[0].to_string(),
            _ => return None,
        },
        "offset" => {
            let mut parts: Vec<&str> = v[..1].iter().copied().filter(|p| *p != "normal").collect();
            if current.is_some() {
                parts.extend(&v[1..4]);
            } else if v[1] != "none" {
                parts.push(v[1]);
                parts.extend([(v[2], "0px"), (v[3], "auto")].iter().filter(|(v, initial)| v != initial).map(|(v, _)| *v));
            } else if parts.is_empty() {
                parts.push("normal");
            }
            let anchor = if v[4] == "auto" { String::new() } else { format!(" / {}", v[4]) };
            format!("{}{anchor}", parts.join(" "))
        }
        "columns" => {
            let widths = join(&[(v[0], "auto"), (v[1], "auto")], "auto");
            // Chrome does not write `column-wrap`.
            match v[2] {
                "auto" => widths,
                height => format!("{widths} / {height}"),
            }
        }
        "-webkit-mask-box-image" if current.is_none() => return None,
        "-webkit-mask-box-image" if v[0] == "none" => "none".to_string(),
        "-webkit-mask-box-image" => format!("{} {} / {} / {} {}", v[0], v[1], v[2], v[3], v[4]),
        "column-rule" | "row-rule" => return rules(v[0], v[1], v[2], current.is_some()),
        "rule" => return (v[..3] == v[3..]).then(|| rules(v[0], v[1], v[2], current.is_some()))?,
        "rule-width" | "rule-style" | "rule-color" | "rule-break" | "rule-visibility-items" => return (v[0] == v[1]).then(|| v[0].to_string()),
        name if name.contains("rule-inset") => {
            // The two axes need the same values.
            let one = if name.starts_with("rule") {
                let (a, b) = v.split_at(v.len() / 2);
                if a != b {
                    return None;
                }
                a
            } else {
                v
            };
            match *one {
                [a, b] if name.ends_with("-start") || name.ends_with("-end") => return (a == b).then(|| a.to_string()),
                [a, b] => pair(a, b),
                [a, b, c, d] if a == b && b == c && c == d => a.to_string(),
                [a, b, c, d] => format!("{a} {b} / {c} {d}"),
                _ => return None,
            }
        }
        "text-decoration" => join(&[(v[0], "none"), (v[1], "auto"), (v[2], "solid"), (v[3], current.unwrap_or("currentcolor"))], "none"),
        "text-box" => match (v[0], v[1]) {
            ("none", "auto") => "normal".to_string(),
            ("trim-both", "auto") => "trim-both".to_string(),
            ("trim-both", edge) => edge.to_string(),
            (trim, "auto") => trim.to_string(),
            (trim, edge) => format!("{trim} {edge}"),
        },
        "text-emphasis" | "-webkit-text-stroke" if current.is_some() => v.join(" "),
        "-webkit-text-stroke" => join(&[(v[0], "0px"), (v[1], "currentcolor")], "0px"),
        "text-emphasis" => join(&[(v[0], "none"), (v[1], "currentcolor")], "none"),
        "transition" => return transition(v),
        "animation" => animation(v, current.is_some()),
        _ => return None,
    })
}

/// The text of `column-rule` or `row-rule` from the lists of the widths, of the styles, and of the colors. The three lists need
/// the same structure.
fn rules(width: &str, style: &str, color: &str, computed: bool) -> Option<String> {
    let lists = [items(width), items(style), items(color)];
    let count = lists[0].len();
    if lists.iter().any(|l| l.len() != count) {
        return None;
    }
    let line = |[width, style, color]: [&str; 3]| {
        let parts = [(width, "medium"), (style, "none"), (color, "currentcolor")];
        let shown = |(v, initial): &(&str, &str)| v != initial && !(computed && *v == "none") || (computed && *initial != "none");
        let parts: Vec<&str> = parts.iter().filter(|p| shown(p)).map(|p| p.0).collect();
        if parts.is_empty() { "medium".to_string() } else { parts.join(" ") }
    };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let one = [lists[0][i], lists[1][i], lists[2][i]];
        let inner = one.map(|t| t.strip_prefix("repeat(").and_then(|t| t.strip_suffix(')')));
        let [Some(a), Some(b), Some(c)] = inner else {
            if inner.iter().any(Option::is_some) {
                return None;
            }
            out.push(line(one));
            continue;
        };
        let parts = [items(a), items(b), items(c)];
        if parts.iter().any(|p| p.len() != parts[0].len() || p[0] != parts[0][0]) {
            return None;
        }
        let lines: Vec<String> = (1..parts[0].len()).map(|k| line([parts[0][k], parts[1][k], parts[2][k]])).collect();
        out.push(format!("repeat({}, {})", parts[0][0], lines.join(", ")));
    }
    Some(out.join(", "))
}

/// The shortest text of two values.
fn pair(a: &str, b: &str) -> String {
    if a == b { a.to_string() } else { format!("{a} {b}") }
}

/// The shortest text of the values of the four sides in the order top, right, bottom, left.
fn sides(v: &[&str]) -> String {
    let n = match (v[1] == v[3], v[0] == v[2], v[0] == v[1]) {
        (true, true, true) => 1,
        (true, true, false) => 2,
        (true, false, _) => 3,
        _ => 4,
    };
    v[..n].join(" ")
}

/// The text of `grid-row`, `grid-column`, and `grid-area`: a line that the parser makes from the line before it is
/// not in the text.
fn grid_lines(v: &[&str]) -> String {
    // The line that an absent line is, for the line `v[i]`.
    let implied = |from: &str| {
        let name = from != "auto" && !from.contains(' ') && !from.starts_with(|c: char| c.is_ascii_digit() || c == '-' && from[1..].starts_with(|c: char| c.is_ascii_digit()));
        if name { from.to_string() } else { "auto".to_string() }
    };
    let mut n = v.len();
    while n > 1 {
        // The third line of `grid-area` is the end of the first; the other lines follow the line of their axis.
        let from = if v.len() == 4 && n > 2 { n - 3 } else { 0 };
        if v[n - 1] != implied(v[from]) {
            break;
        }
        n -= 1;
    }
    v[..n].join(" / ")
}

fn grid_template(rows: &str, columns: &str, areas: &str) -> Option<String> {
    if areas == "none" {
        return Some(if rows == "none" && columns == "none" { "none".to_string() } else { format!("{rows} / {columns}") });
    }
    // The form with one string for each row: each row is one track without a repetition.
    let strings = components(areas);
    let fits = |list: &str| components(list).iter().all(|t| !t.starts_with("repeat(") && *t != "subgrid");
    if !fits(rows) || !fits(columns) || rows == "none" {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    let mut next = strings.iter();
    for track in components(rows) {
        if track.starts_with('[') {
            out.push(track);
            continue;
        }
        out.push(next.next()?);
        if track != "auto" {
            out.push(track);
        }
    }
    if next.next().is_some() {
        return None;
    }
    let mut text = out.join(" ");
    if columns != "none" {
        text.push_str(" / ");
        text.push_str(columns);
    }
    Some(text)
}

/// The value of the property `d` for a `path()`. `None`: another shape.
pub(super) fn path_data(form: &Form<Len>) -> Option<String> {
    match form {
        Form::Path(path) if !path.shape && !path.even_odd => Some(path_text(path, false, &|l: &Len| if let Len::Px(v) = l { number(*v) } else { "0".to_string() })),
        _ => None,
    }
}

/// The text of a `path()`. The coordinates are numbers, and `one` gives the text of one. The commands of a computed
/// value are absolute.
fn path_text<L>(path: &ShapePath<L>, specified: bool, one: &dyn Fn(&L) -> String) -> String {
    use PathCommand as C;
    let two = |p: &[L; 2]| format!("{} {}", one(&p[0]), one(&p[1]));
    let word = |relative: bool, name: char| if relative && specified { name.to_ascii_lowercase() } else { name };
    let command = |command: &PathCommand<L>| match command {
        C::Move(r, p) => format!("{} {}", word(*r, 'M'), two(p)),
        C::Line(r, p) => format!("{} {}", word(*r, 'L'), two(p)),
        C::Horizontal(r, x) => format!("{} {}", word(*r, 'H'), one(x)),
        C::Vertical(r, y) => format!("{} {}", word(*r, 'V'), one(y)),
        C::Cubic(r, p, a, b) => format!("{} {} {} {}", word(*r, 'C'), two(a), two(b), two(p)),
        C::SmoothCubic(r, p, b) => format!("{} {} {}", word(*r, 'S'), two(b), two(p)),
        C::Quadratic(r, p, a) => format!("{} {} {}", word(*r, 'Q'), two(a), two(p)),
        C::SmoothQuadratic(r, p) => format!("{} {}", word(*r, 'T'), two(p)),
        C::Arc { relative, to, radii, angle, large, sweep } => {
            format!("{} {} {} {} {} {}", word(*relative, 'A'), two(radii), number(*angle), u8::from(*large), u8::from(*sweep), two(to))
        }
        C::Close => "Z".to_string(),
    };
    let commands: Vec<String> = path.commands.iter().map(command).collect();
    format!("path({}{})", if path.even_odd { "evenodd, " } else { "" }, quoted(&commands.join(" ")))
}

fn shape_function(path: &ShapePath<LP>) -> String {
    use PathCommand as C;
    let two = |p: &[LP; 2]| format!("{} {}", lp(&p[0]), lp(&p[1]));
    let by = |relative: &bool| if *relative { "by" } else { "to" };
    let commands = path.commands.iter().enumerate().map(|(i, command)| match command {
        C::Move(_, p) if i == 0 => format!("from {}", two(p)),
        C::Move(r, p) => format!("move {} {}", by(r), two(p)),
        C::Line(r, p) => format!("line {} {}", by(r), two(p)),
        C::Horizontal(r, x) => format!("hline {} {}", by(r), lp(x)),
        C::Vertical(r, y) => format!("vline {} {}", by(r), lp(y)),
        C::Cubic(r, p, a, b) => format!("curve {} {} with {} / {}", by(r), two(p), two(a), two(b)),
        C::SmoothCubic(r, p, b) => format!("smooth {} {} with {}", by(r), two(p), two(b)),
        C::Quadratic(r, p, a) => format!("curve {} {} with {}", by(r), two(p), two(a)),
        C::SmoothQuadratic(r, p) => format!("smooth {} {}", by(r), two(p)),
        C::Arc { relative, to, radii, angle, large, sweep } => {
            let mut text = format!("arc {} {} of {}", by(relative), two(to), lp(&radii[0]));
            if radii[0] != radii[1] {
                text = format!("{text} {}", lp(&radii[1]));
            }
            if *sweep {
                text.push_str(" cw");
            }
            if *large {
                text.push_str(" large");
            }
            if *angle != 0.0 {
                text = format!("{text} rotate {}deg", number(*angle));
            }
            text
        }
        C::Close => "close".to_string(),
    });
    format!("shape({}{})", if path.even_odd { "evenodd " } else { "" }, commands.collect::<Vec<_>>().join(", "))
}

/// The text of a list of positions from its two axes. `None`: the lists have different lengths.
fn positions(x: &str, y: &str) -> Option<String> {
    let (x, y) = (items(x), items(y));
    (x.len() == y.len()).then(|| x.iter().zip(&y).map(|(x, y)| format!("{x} {y}")).collect::<Vec<_>>().join(", "))
}

/// The text of `background` or `mask`. A specified value has a layer for each value of the longest list. A computed
/// value has a layer for each image, and the computed text of `background` has each part.
fn layers(v: &[&str], mask: bool, computed: bool) -> String {
    let (color, lists) = if mask { (None, v) } else { (Some(v[0]), &v[1..]) };
    let lists: Vec<Vec<&str>> = lists.iter().map(|l| items(l)).collect();
    let count = if computed { lists[0].len() } else { lists.iter().map(Vec::len).max().unwrap_or(0) };
    let initial: &[&str] = if mask { &["none", "0% 0%", "auto", "repeat", "border-box", "border-box", "add", "match-source"] } else { &["none", "0% 0%", "auto", "repeat", "padding-box", "border-box", "scroll"] };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let get = |k: usize| match lists.get(k) {
            Some(list) if computed => list[i % list.len()],
            Some(list) => list.get(i).copied().unwrap_or(initial[k]),
            None => "",
        };
        let last = i + 1 == count;
        let (image, position, size, repeat, origin, clip) = (get(0), get(1), get(2), get(3), get(4), get(5));
        if computed && !mask {
            let color = color.filter(|_| last).map_or(String::new(), |c| format!("{c} "));
            out.push(format!("{color}{image} {repeat} {} {position} / {size} {origin} {clip}", get(6)));
            continue;
        }
        let mut parts = Vec::new();
        if image != "none" {
            parts.push(image.to_string());
        }
        if size != "auto" {
            parts.push(format!("{position} / {size}"));
        } else if position != "0% 0%" {
            parts.push(position.to_string());
        }
        if repeat != "repeat" {
            parts.push(repeat.to_string());
        }
        if mask {
            match (origin, clip) {
                ("border-box", "border-box") => {}
                ("border-box", "no-clip") => parts.push(clip.to_string()),
                (origin, clip) if origin == clip => parts.push(clip.to_string()),
                _ => parts.push(format!("{origin} {clip}")),
            }
            parts.extend([(get(6), "add"), (get(7), "match-source")].iter().filter(|(v, initial)| v != initial).map(|(v, _)| v.to_string()));
        } else {
            let attachment = get(6);
            if attachment != "scroll" {
                parts.push(attachment.to_string());
            }
            if origin == clip {
                parts.push(origin.to_string());
            } else if (origin, clip) != ("padding-box", "border-box") {
                parts.push(format!("{origin} {clip}"));
            }
            if last {
                parts.extend(color.filter(|c| *c != "transparent").map(str::to_string));
            }
        }
        out.push(if parts.is_empty() { "none".to_string() } else { parts.join(" ") });
    }
    out.join(", ")
}

fn transition(v: &[&str]) -> Option<String> {
    let lists: Vec<Vec<&str>> = v.iter().map(|l| items(l)).collect();
    let count = lists[0].len();
    if lists.iter().any(|l| l.len() != count) || (count > 1 && lists[0].contains(&"none")) {
        return None;
    }
    let one = |i: usize| {
        let (property, duration, easing, delay, behavior) = (lists[0][i], lists[1][i], lists[2][i], lists[3][i], lists[4][i]);
        let mut out = Vec::new();
        if property != "all" {
            out.push(property);
        }
        // The first time is the duration.
        if !zero_time(duration) || !zero_time(delay) {
            out.push(duration);
        }
        if easing != "ease" {
            out.push(easing);
        }
        if !zero_time(delay) {
            out.push(delay);
        }
        if behavior != "normal" {
            out.push(behavior);
        }
        if out.is_empty() { "all".to_string() } else { out.join(" ") }
    };
    Some((0..count).map(one).collect::<Vec<_>>().join(", "))
}

fn zero_time(text: &str) -> bool {
    matches!(text, "0s" | "0ms")
}

/// The text of `animation`. A specified value has each part, and a computed value has only the parts that are not
/// initial.
fn animation(v: &[&str], computed: bool) -> String {
    let lists: Vec<Vec<&str>> = v.iter().map(|l| items(l)).collect();
    const INITIAL: [&str; 7] = ["auto", "ease", "0s", "1", "normal", "none", "running"];
    let part = |k: usize, i: usize| {
        let list = &lists[k];
        if computed { Some(list[i % list.len()]) } else { list.get(i).copied() }
    };
    if !computed {
        let count = lists.iter().map(Vec::len).max().unwrap_or(0);
        return (0..count).map(|i| (0..8).filter_map(|k| part(k, i)).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(", ");
    }
    let one = |i: usize| {
        let get = |k: usize| part(k, i).unwrap_or("");
        let name = get(7);
        let plain = name.trim_matches('"');
        let delay = !zero_time(get(2));
        // A part stays in the text if the name is a keyword of it.
        let like_keyword = |k: usize| match k {
            1 => super::properties::easing_from_text(plain).is_some(),
            3 => plain == "infinite",
            4 => AnimationDirection::from_kw(plain).is_some(),
            5 => name != "none" && AnimationFillMode::from_kw(plain).is_some(),
            6 => AnimationPlayState::from_kw(plain).is_some(),
            _ => false,
        };
        let shown = |k: &usize| match k {
            0 => get(0) != "auto" || delay,
            2 => delay,
            k => get(*k) != INITIAL[*k] || like_keyword(*k),
        };
        let mut out: Vec<&str> = (0..7).filter(shown).map(|k| if k == 0 && get(0) == "auto" { "0s" } else { get(k) }).collect();
        if name != "none" {
            out.push(name);
        }
        if out.is_empty() { "none".to_string() } else { out.join(" ") }
    };
    (0..lists[7].len()).map(one).collect::<Vec<_>>().join(", ")
}

// ---- The values that a specified value and a computed value write in the same way ----

fn decor_text(lines: DecorLines) -> String {
    let names = [(DecorLines::UNDERLINE, "underline"), (DecorLines::OVERLINE, "overline"), (DecorLines::LINE_THROUGH, "line-through"), (DecorLines::BLINK, "blink")];
    let list: Vec<&str> = names.iter().filter(|(bit, _)| lines.0 & bit != 0).map(|(_, n)| *n).collect();
    if list.is_empty() { "none".to_string() } else { list.join(" ") }
}

fn auto_flow_text(flow: GridAutoFlow) -> String {
    match (flow.column, flow.dense) {
        (false, false) => "row",
        (false, true) => "dense",
        (true, false) => "column",
        (true, true) => "column dense",
    }
    .to_string()
}

fn ident(name: &str) -> String {
    let mut out = String::new();
    let _ = cssparser::serialize_identifier(name, &mut out);
    out
}

/// The name of an animation. A name that is a keyword is a string.
fn animation_name_text(name: &str) -> String {
    if name.eq_ignore_ascii_case("none") || super::properties::is_wide_keyword(name) { quoted(name) } else { ident(name) }
}

fn grid_line_text(line: &GridLine) -> String {
    match line {
        GridLine::Auto => "auto".to_string(),
        GridLine::Ident(name) => ident(name),
        GridLine::Line(n, None) => n.to_string(),
        GridLine::Line(n, Some(name)) => format!("{n} {}", ident(name)),
        GridLine::Span(n, None) => format!("span {n}"),
        GridLine::Span(1, Some(name)) => format!("span {}", ident(name)),
        GridLine::Span(n, Some(name)) => format!("span {n} {}", ident(name)),
    }
}

fn repeat_text(x: RepeatMode, y: RepeatMode) -> String {
    let word = |m: RepeatMode| match m {
        RepeatMode::Repeat => "repeat",
        RepeatMode::Space => "space",
        RepeatMode::Round => "round",
        RepeatMode::NoRepeat => "no-repeat",
    };
    match (x, y) {
        (RepeatMode::Repeat, RepeatMode::NoRepeat) => "repeat-x".to_string(),
        (RepeatMode::NoRepeat, RepeatMode::Repeat) => "repeat-y".to_string(),
        (x, y) => pair(word(x), word(y)),
    }
}

fn areas_text(areas: &GridAreas) -> String {
    if areas.rows == 0 {
        return "none".to_string();
    }
    let mut cells = vec![vec!["."; areas.columns]; areas.rows];
    for a in &areas.areas {
        for row in &mut cells[a.rows.0..a.rows.1] {
            row[a.columns.0..a.columns.1].fill(&a.name);
        }
    }
    cells.iter().map(|row| quoted(&row.join(" "))).collect::<Vec<_>>().join(" ")
}

fn names_text(list: &[crate::style::Text]) -> String {
    let names: Vec<String> = list.iter().map(|n| ident(n)).collect();
    if names.is_empty() { "none".to_string() } else { names.join(" ") }
}

fn counters_text(list: &[(String, i32)]) -> String {
    if list.is_empty() {
        return "none".to_string();
    }
    list.iter().map(|(name, n)| format!("{} {n}", ident(name))).collect::<Vec<_>>().join(" ")
}

fn quotes_text(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(a, b)| format!("{} {}", quoted(a), quoted(b))).collect::<Vec<_>>().join(" ")
}

pub(crate) fn content_list_text(list: &[ContentItem], url: &dyn Fn(&str) -> String) -> String {
    // `decimal` is the style of a counter without a style.
    let style = |s: &CounterStyle| match style_text(s) {
        s if s == "decimal" => String::new(),
        s => format!(", {s}"),
    };
    let mut alt = false;
    list.iter()
        .map(|item| match item {
            ContentItem::Alt(s) if std::mem::replace(&mut alt, true) => quoted(s),
            ContentItem::Alt(s) => format!("/ {}", quoted(s)),
            ContentItem::Text(s) => quoted(s),
            ContentItem::Counter(name, s) => format!("counter({}{})", ident(name), style(s)),
            ContentItem::Counters(name, separator, s) => format!("counters({}, {}{})", ident(name), quoted(separator), style(s)),
            ContentItem::OpenQuote => "open-quote".to_string(),
            ContentItem::CloseQuote => "close-quote".to_string(),
            ContentItem::NoOpenQuote => "no-open-quote".to_string(),
            ContentItem::NoCloseQuote => "no-close-quote".to_string(),
            ContentItem::Image(u) => format!("url({})", quoted(&url(u))),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn breadth_text<L>(b: &Breadth<L>, len: &dyn Fn(&L) -> String) -> String {
    match b {
        Breadth::Len(l) => len(l),
        Breadth::Fr(f) => format!("{}fr", number(*f)),
        Breadth::MinContent => "min-content".to_string(),
        Breadth::MaxContent => "max-content".to_string(),
        Breadth::Auto => "auto".to_string(),
        Breadth::FitContent(l) => format!("fit-content({})", len(l)),
    }
}

fn track_text<L>(t: &TrackSize<L>, len: &dyn Fn(&L) -> String) -> String {
    let (min, max) = (breadth_text(&t.min, len), breadth_text(&t.max, len));
    if min == max || (min == "auto" && matches!(t.max, Breadth::Fr(_) | Breadth::FitContent(_))) {
        max
    } else {
        format!("minmax({min}, {max})")
    }
}

pub fn tracks_text<L>(list: &[TrackEntry<L>], len: &dyn Fn(&L) -> String) -> String {
    if list.is_empty() {
        return "none".to_string();
    }
    let names = |n: &[String]| format!("[{}]", n.iter().map(|n| ident(n)).collect::<Vec<_>>().join(" "));
    list.iter()
        .map(|e| match e {
            TrackEntry::Names(n) => names(n),
            TrackEntry::Track(t) => track_text(t, len),
            // A repetition has no repetition in it.
            TrackEntry::Repeat { fit, entries } => format!("repeat({}, {})", if *fit { "auto-fit" } else { "auto-fill" }, tracks_text(entries, len)),
            TrackEntry::Subgrid => "subgrid".to_string(),
            TrackEntry::NameRepeat(lists) => format!("repeat(auto-fill, {})", lists.iter().map(|n| names(n)).collect::<Vec<_>>().join(" ")),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The tracks of a grid after the layout. `zoom` is the zoom of the grid.
pub fn used_tracks_text(t: &crate::layout::fragment::GridTracks, zoom: f32) -> String {
    let names = |n: &Vec<String>| format!("[{}]", n.iter().map(|n| ident(n)).collect::<Vec<_>>().join(" "));
    if t.subgrid {
        return std::iter::once("subgrid".to_string()).chain(t.names.iter().map(names)).collect::<Vec<_>>().join(" ");
    }
    if t.sizes.is_empty() {
        return "none".to_string();
    }
    let mut out: Vec<String> = Vec::new();
    for (i, line) in t.names.iter().enumerate() {
        out.extend((!line.is_empty()).then(|| names(line)));
        out.extend(t.sizes.get(i).map(|s| format!("{}px", number(s / zoom))));
    }
    out.join(" ")
}

// ---- Computed values ----

/// A computed length with a percentage.
pub fn lp(v: &LP) -> String {
    let px = |v: f32| format!("{}px", number(v));
    if let Some(f) = v.as_formula() {
        return f.text();
    }
    if v.percent == 0.0 {
        return match (v.has_percent(), v.px) {
            (false, _) => px(v.px),
            (true, 0.0) => "0%".to_string(),
            (true, p) if p < 0.0 => format!("calc(0% - {})", px(-p)),
            (true, p) => format!("calc(0% + {})", px(p)),
        };
    }
    let linear = match v.px {
        0.0 => percent(v.percent),
        p if p < 0.0 => format!("{} - {}", percent(v.percent), px(-p)),
        p => format!("{} + {}", percent(v.percent), px(p)),
    };
    if let Some((step, by)) = v.step() {
        return format!("{}{linear}, {})", step.text(), px(by));
    }
    // The limits are those of `min()`, `max()`, and `clamp()`.
    let (lo, hi) = v.limits();
    match (lo.is_finite(), hi.is_finite()) {
        (false, false) if v.px == 0.0 => linear,
        (false, false) => format!("calc({linear})"),
        (true, false) => format!("max({linear}, {})", px(lo)),
        (false, true) => format!("min({linear}, {})", px(hi)),
        (true, true) => format!("clamp({}, {linear}, {})", px(lo), px(hi)),
    }
}

/// What the computed text of a longhand needs from the element and its document.
pub struct Computed<'a> {
    pub style: &'a ComputedStyle,
    /// The units of the lengths that the style keeps as the style sheet gives them (the lengths of a gradient).
    pub ctx: Ctx,
    /// The used color as text.
    pub color: &'a dyn Fn(&CssColor) -> String,
    /// The absolute URL.
    pub url: &'a dyn Fn(&str) -> String,
}

/// The values of a mask property. The values after the last image have no effect, and Chrome does not give them.
fn of_masks<T: Clone + crate::style::Deep>(s: &ComputedStyle, layers: &Layers<T>) -> Layers<T> {
    Layers(layers.0.iter().take(s.mask_image.0.len()).cloned().collect())
}

fn list<T>(layers: &Layers<T>, text: impl Fn(&T) -> String) -> String {
    layers.0.iter().map(text).collect::<Vec<_>>().join(", ")
}

/// The name of a keyword value: the name of the variant with hyphens.
fn kw(v: &dyn std::fmt::Debug) -> String {
    let mut out = String::new();
    for (i, c) in format!("{v:?}").chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

impl Computed<'_> {
    fn len(&self, l: &Len) -> String {
        lp(&l.to_lp(&self.ctx))
    }

    fn at(&self, at: &[Len; 2]) -> String {
        format!("{} {}", self.len(&at[0]), self.len(&at[1]))
    }

    fn image(&self, image: &BgImage) -> String {
        match image {
            BgImage::None => "none".to_string(),
            BgImage::Url(u) => format!("url({})", quoted(&(self.url)(u))),
            BgImage::Gradient(g) => self.gradient(g),
            BgImage::Set(set) => {
                let option = |o: &SetOption| {
                    let kind = o.kind.as_ref().map_or(String::new(), |k| format!(" type({})", quoted(k)));
                    // The parser accepts no set in a set.
                    let image = if matches!(o.image, BgImage::Set(..)) { String::new() } else { self.image(&o.image) };
                    format!("{image} {}dppx{kind}", number(o.density))
                };
                format!("image-set({})", set.options.iter().map(option).collect::<Vec<_>>().join(", "))
            }
        }
    }

    /// `-webkit-gradient()`.
    fn point_gradient(&self, g: &Gradient, [from, to]: [&[Len; 2]; 2], radii: Option<[f32; 2]>) -> String {
        let one = |l: &Len| match l {
            Len::Px(v) => number(*v),
            l => self.len(l),
        };
        let point = |p: &[Len; 2]| format!("{} {}", one(&p[0]), one(&p[1]));
        let mut parts = match radii {
            None => vec!["linear".to_string(), point(from), point(to)],
            Some([a, b]) => vec!["radial".to_string(), point(from), number(a), point(to), number(b)],
        };
        parts.extend(g.stops.iter().filter_map(|stop| match stop {
            GradientStop::Color(c, None) => Some(format!("from({})", (self.color)(c))),
            GradientStop::Color(c, Some(Len::Pct(v))) => Some(format!("color-stop({}, {})", number(*v), (self.color)(c))),
            GradientStop::Color(c, Some(_)) => Some(format!("to({})", (self.color)(c))),
            GradientStop::Hint(_) => None,
        }));
        format!("-webkit-gradient({})", parts.join(", "))
    }

    /// The old syntax of a gradient. It names the start side, and its angle grows counter-clockwise from the right.
    fn webkit_gradient(&self, g: &Gradient) -> String {
        let mut parts = Vec::new();
        let name = match &g.kind {
            GradientKind::Linear(GradientAngle::Degrees(180.0)) => {
                parts.push("top".to_string());
                "linear-gradient"
            }
            GradientKind::Linear(GradientAngle::Degrees(a)) => {
                parts.push(format!("{}deg", number(90.0 - a)));
                "linear-gradient"
            }
            GradientKind::Linear(GradientAngle::Corner(x, y)) => {
                let x = if *x < 0.0 { "right" } else if *x > 0.0 { "left" } else { "" };
                let y = if *y < 0.0 { "bottom" } else if *y > 0.0 { "top" } else { "" };
                parts.push([x, y].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
                "linear-gradient"
            }
            GradientKind::Radial { ellipse, size, at } => {
                if *at != [Len::Pct(0.5), Len::Pct(0.5)] || *size != RadialSize::FarthestCorner || !ellipse {
                    parts.push(self.at(at));
                }
                match size {
                    RadialSize::Ellipse(x, y) => parts.push(format!("{} {}", self.len(x), self.len(y))),
                    RadialSize::FarthestCorner if *ellipse => {}
                    size => {
                        let size = if *size == RadialSize::FarthestCorner { "cover".to_string() } else { kw(size) };
                        parts.push(format!("{} {size}", if *ellipse { "ellipse" } else { "circle" }));
                    }
                }
                "radial-gradient"
            }
            GradientKind::Conic { .. } => "conic-gradient",
            GradientKind::Points { from, to, radii } => return self.point_gradient(g, [from, to], *radii),
        };
        parts.extend(self.stops(g));
        format!("-webkit-{}{name}({})", if g.repeating { "repeating-" } else { "" }, parts.join(", "))
    }

    fn stops<'b>(&'b self, g: &'b Gradient) -> impl Iterator<Item = String> + 'b {
        g.stops.iter().map(|stop| match stop {
            GradientStop::Color(c, None) => (self.color)(c),
            GradientStop::Color(c, Some(l)) => format!("{} {}", (self.color)(c), self.len(l)),
            GradientStop::Hint(l) => self.len(l),
        })
    }

    fn gradient(&self, g: &Gradient) -> String {
        if g.webkit {
            return self.webkit_gradient(g);
        }
        let mut parts = Vec::new();
        let center = |at: &[Len; 2]| *at == [Len::Pct(0.5), Len::Pct(0.5)];
        let name = match &g.kind {
            GradientKind::Linear(angle) => {
                match angle {
                    GradientAngle::Degrees(180.0) => {}
                    GradientAngle::Degrees(a) => parts.push(format!("{}deg", number(*a))),
                    GradientAngle::Corner(x, y) => {
                        let x = if *x < 0.0 { " left" } else if *x > 0.0 { " right" } else { "" };
                        let y = if *y < 0.0 { " top" } else if *y > 0.0 { " bottom" } else { "" };
                        if (x, y) != ("", " bottom") {
                            parts.push(format!("to{x}{y}"));
                        }
                    }
                }
                "linear-gradient"
            }
            GradientKind::Radial { ellipse, size, at } => {
                let mut words = Vec::new();
                match size {
                    RadialSize::Circle(r) => words.push(self.len(r)),
                    RadialSize::Ellipse(x, y) => words.push(format!("{} {}", self.len(x), self.len(y))),
                    size => {
                        if !ellipse {
                            words.push("circle".to_string());
                        }
                        if *size != RadialSize::FarthestCorner {
                            words.push(kw(size));
                        }
                    }
                }
                if !center(at) {
                    words.push(format!("at {}", self.at(at)));
                }
                if !words.is_empty() {
                    parts.push(words.join(" "));
                }
                "radial-gradient"
            }
            GradientKind::Conic { from, at } => {
                let mut words = Vec::new();
                if *from != 0.0 {
                    words.push(format!("from {}deg", number(*from)));
                }
                if !center(at) {
                    words.push(format!("at {}", self.at(at)));
                }
                if !words.is_empty() {
                    parts.push(words.join(" "));
                }
                "conic-gradient"
            }
            GradientKind::Points { .. } => return self.webkit_gradient(g),
        };
        if let Some(method) = g.method.filter(|m| *m != super::color::Interpolation::SRGB) {
            let has_config = match &g.kind {
                GradientKind::Linear(a) => !matches!(a, GradientAngle::Degrees(180.0)) && *a != GradientAngle::Corner(0.0, 1.0),
                _ => !parts.is_empty(),
            };
            match parts.first_mut().filter(|_| has_config) {
                Some(config) => *config = format!("{config} {}", method.text()),
                None => parts.push(method.text()),
            }
        }
        parts.extend(self.stops(g));
        format!("{}{name}({})", if g.repeating { "repeating-" } else { "" }, parts.join(", "))
    }

    fn size(&self, size: &BgSize) -> String {
        match size {
            BgSize::Cover => "cover".to_string(),
            BgSize::Contain => "contain".to_string(),
            BgSize::Explicit(a, b) if a.is_auto() && b.is_auto() => "auto".to_string(),
            BgSize::Explicit(a, b) => format!("{} {}", size_one(a), size_one(b)),
        }
    }

    fn shape(&self, shape: &ShapeValue<LP>, default: ShapeBox) -> String {
        let Some(shape) = shape else { return "none".to_string() };
        with_box(self.form(&shape.form), &[shape.area.name()], default.name())
    }

    /// The text of a basic shape without its box. `Form::Box` has none.
    fn form(&self, form: &Form<LP>) -> String {
        let point = |p: &[LP; 2]| format!("{} {}", lp(&p[0]), lp(&p[1]));
        let radius = |r: &ShapeRadius<LP>| match r {
            ShapeRadius::ClosestSide => "closest-side".to_string(),
            ShapeRadius::FarthestSide => "farthest-side".to_string(),
            ShapeRadius::Length(l) => lp(l),
        };
        let function = |name: &str, radii: &[&ShapeRadius<LP>], at: &Option<[LP; 2]>| {
            let mut parts = Vec::new();
            if radii.iter().any(|r| **r != ShapeRadius::ClosestSide) {
                parts.extend(radii.iter().map(|r| radius(r)));
            }
            if let Some(at) = at {
                parts.push(format!("at {}", point(at)));
            }
            format!("{name}({})", parts.join(" "))
        };
        match form {
            Form::Box => String::new(),
            Form::Url(url) => format!("url({})", quoted(url)),
            Form::Inset(edges, radii) => {
                let text = |v: [LP; 4]| {
                    let v = v.map(|l| lp(&l));
                    sides(&v.each_ref().map(String::as_str))
                };
                let (x, y) = (text(radii.clone().map(|r| r[0].clone())), text(radii.clone().map(|r| r[1].clone())));
                let round = match () {
                    _ if x != y => format!(" round {x} / {y}"),
                    _ if x != "0px" => format!(" round {x}"),
                    _ => String::new(),
                };
                format!("inset({}{round})", text(edges.clone()))
            }
            Form::Circle(r, at) => function("circle", &[r], at),
            Form::Ellipse(x, y, at) => function("ellipse", &[x, y], at),
            Form::Polygon(points, even_odd) => {
                let points: Vec<String> = points.iter().map(point).collect();
                format!("polygon({}{})", if *even_odd { "evenodd, " } else { "" }, points.join(", "))
            }
            Form::Path(path) if path.shape => shape_function(path),
            Form::Image(image) => self.image(image),
            Form::Path(path) => path_text(path, false, &|l: &LP| number(l.px)),
        }
    }

    /// The value of a presentation property of SVG. A property without a declaration has the initial value.
    fn svg(&self, prop: Prop, value: &SvgValue) -> String {
        let Some(text) = &value.0 else {
            return match prop {
                Prop::Fill | Prop::StopColor | Prop::FloodColor => "rgb(0, 0, 0)",
                Prop::LightingColor => "rgb(255, 255, 255)",
                Prop::Stroke | Prop::StrokeDasharray | Prop::MarkerStart | Prop::MarkerMid | Prop::MarkerEnd | Prop::VectorEffect => "none",
                Prop::PaintOrder => "normal",
                Prop::MaskType => "luminance",
                Prop::TransformBox => "view-box",
                Prop::ColorInterpolationFilters => "linearrgb",
                Prop::ColorInterpolation => "srgb",
                Prop::StrokeWidth => "1px",
                Prop::StrokeLinecap => "butt",
                Prop::StrokeLinejoin => "miter",
                Prop::StrokeMiterlimit => "4",
                Prop::StrokeDashoffset => "0px",
                Prop::FillRule | Prop::ClipRule => "nonzero",
                Prop::TextAnchor => "start",
                Prop::DominantBaseline | Prop::AlignmentBaseline | Prop::ShapeRendering => "auto",
                Prop::BaselineShift | Prop::Cx | Prop::Cy | Prop::X | Prop::Y | Prop::R => "0px",
                Prop::Rx | Prop::Ry => "auto",
                Prop::D => "none",
                _ => "1",
            }
            .to_string();
        };
        if matches!(prop, Prop::Fill | Prop::Stroke | Prop::StopColor | Prop::FloodColor | Prop::LightingColor) {
            let mut input = ParserInput::new(text);
            let mut parser = Parser::new(&mut input);
            if let Ok(c) = parser.parse_entirely(|i| parse_color(i).map_err(|_| i.new_custom_error::<(), ()>(()))) {
                return (self.color)(&c);
            }
            // The color after the reference to a paint server.
            if let [url, color] = components(text)[..] {
                if let Some(c) = crate::svg::style::parse_color(color) {
                    return format!("{} {}", normal(url, Rules { zero: Zero::Number, names: false }), (self.color)(&c));
                }
            }
        }
        if prop == Prop::D {
            return text.to_string();
        }
        let text = svg_words(prop.name(), &normal(text, Rules { zero: Zero::Number, names: false }));
        let px = |text: &str| if text.parse::<f32>().is_ok() { format!("{text}px") } else { text.to_string() };
        match prop {
            // These lengths are not negative: the result of a calculation moves into the range.
            Prop::StrokeWidth | Prop::R | Prop::Rx | Prop::Ry if text.starts_with('-') && text.ends_with('%') => "0%".to_string(),
            Prop::FillOpacity | Prop::StrokeOpacity | Prop::StopOpacity | Prop::FloodOpacity => text.parse::<f32>().map_or(text, |v| number(v.clamp(0.0, 1.0))),
            Prop::StrokeWidth | Prop::StrokeDashoffset | Prop::BaselineShift if text == "baseline" => "0px".to_string(),
            Prop::StrokeWidth | Prop::StrokeDashoffset | Prop::BaselineShift | Prop::Cx | Prop::Cy | Prop::X | Prop::Y | Prop::R | Prop::Rx | Prop::Ry => px(&text),
            Prop::StrokeDasharray => items(&text).into_iter().map(px).collect::<Vec<_>>().join(", "),
            _ => text,
        }
    }

    /// The text of a longhand, or `None` if `computed_text` of the bindings gives it.
    pub fn text(&self, prop: Prop) -> Option<String> {
        use Prop as P;
        let s = self.style;
        let seconds = |ms: &f32| format!("{}s", number(ms / 1000.0));
        let px = |v: f32| format!("{}px", number(v));
        let inset = |i: &RuleInset| i.0.as_ref().map_or("overlap-join".to_string(), lp);
        let tracks = |t: &[TrackSize<LP>]| t.iter().map(|t| track_text(t, &|l| lp(l))).collect::<Vec<_>>().join(" ");
        Some(match prop {
            P::BackgroundImage => list(&s.background_image, |i| self.image(i)),
            P::BackgroundPositionX => list(&s.background_position_x, lp),
            P::BackgroundPositionY => list(&s.background_position_y, lp),
            P::BackgroundSize => list(&s.background_size, |v| self.size(v)),
            P::BackgroundRepeat => list(&s.background_repeat, |r| repeat_text(r.x, r.y)),
            P::BackgroundOrigin => list(&s.background_origin, |v| kw(v)),
            P::BackgroundClip => list(&s.background_clip, |v| kw(v)),
            P::BackgroundAttachment => list(&s.background_attachment, |v| kw(v)),
            P::BorderImageSource => self.image(&s.border_image_source),
            P::MaskImage => list(&of_masks(s, &s.mask_image), |i| self.image(i)),
            P::MaskPositionX => list(&of_masks(s, &s.mask_position_x), lp),
            P::MaskPositionY => list(&of_masks(s, &s.mask_position_y), lp),
            P::MaskSize => list(&of_masks(s, &s.mask_size), |v| self.size(v)),
            P::MaskRepeat => list(&of_masks(s, &s.mask_repeat), |r| repeat_text(r.x, r.y)),
            P::MaskOrigin => list(&of_masks(s, &s.mask_origin), |v| kw(v)),
            P::MaskClip => list(&of_masks(s, &s.mask_clip), |v| kw(v)),
            P::MaskComposite => list(&of_masks(s, &s.mask_composite), |v| kw(v)),
            P::BackgroundBlendMode => list(&s.background_blend_mode, |v| v.name().to_string()),
            P::MaskMode => list(&of_masks(s, &s.mask_mode), |v| kw(v)),
            P::TextDecorationLine => decor_text(s.text_decoration_line),
            P::VerticalAlign => match &s.vertical_align {
                VerticalAlign::Length(l) => lp(l),
                other => kw(other),
            },
            P::TextOverflow => match &s.text_overflow {
                TextOverflow::Text(t) => quoted(t),
                other => kw(other),
            },
            P::ScrollbarWidth => kw(&s.scrollbar_width),
            P::ScrollbarGutter => match s.scrollbar_gutter {
                ScrollbarGutter::StableBothEdges => "stable both-edges".to_string(),
                other => kw(&other),
            },
            P::Resize => kw(&s.resize),
            P::FieldSizing => kw(&s.field_sizing),
            P::AlignSelf => s.align_self.text(),
            P::AlignContent => s.align_content.text(),
            P::BreakBefore => kw(&s.break_before),
            P::BreakAfter => kw(&s.break_after),
            P::HangingPunctuation => s.inherited.text.hanging.text(),
            P::TextBoxTrim => kw(&s.text_box_trim),
            P::TextBoxEdge => match s.inherited.text.box_edge {
                TextBoxEdge::Auto => "auto",
                TextBoxEdge::Text => "text",
                TextBoxEdge::TextAlphabetic => "text alphabetic",
                TextBoxEdge::Cap => "cap text",
                TextBoxEdge::CapAlphabetic => "cap alphabetic",
                TextBoxEdge::Ex => "ex text",
                TextBoxEdge::ExAlphabetic => "ex alphabetic",
            }
            .to_string(),
            P::Orphans => s.inherited.text.orphans.0.to_string(),
            P::Widows => s.inherited.text.widows.0.to_string(),
            P::JustifyItems => s.justify_items.text(),
            P::JustifySelf => s.justify_self.text(),
            P::GridTemplateColumns => tracks_text(&s.grid_template_columns, &|l| lp(l)),
            P::GridTemplateRows => tracks_text(&s.grid_template_rows, &|l| lp(l)),
            P::GridTemplateAreas => areas_text(&s.grid_template_areas),
            P::GridAutoColumns => tracks(&s.grid_auto_columns),
            P::GridAutoRows => tracks(&s.grid_auto_rows),
            P::GridAutoFlow => auto_flow_text(s.grid_auto_flow),
            P::GridRowStart => grid_line_text(&s.grid_row_start),
            P::GridRowEnd => grid_line_text(&s.grid_row_end),
            P::GridColumnStart => grid_line_text(&s.grid_column_start),
            P::GridColumnEnd => grid_line_text(&s.grid_column_end),
            P::OutlineStyle => if s.outline_style.auto { "auto".to_string() } else { kw(&s.outline_style.line) },
            P::ClipPath => self.shape(&s.clip_path, ShapeBox::Border),
            P::ShapeOutside => self.shape(&s.shape_outside, ShapeBox::Margin),
            P::ShapeMargin => lp(&s.shape_margin),
            P::ShapeImageThreshold => number(s.shape_image_threshold.clamp(0.0, 1.0)),
            P::ObjectViewBox => self.shape(&s.object_view_box, ShapeBox::Content),
            P::ColumnRuleWidth => s.rules.column.width.text(|w| px(*w)),
            P::ColumnRuleStyle => s.rules.column.style.text(|v| kw(v)),
            P::ColumnRuleColor => s.rules.column.color.text(|c| (self.color)(c)),
            P::ColumnRuleBreak => kw(&s.rules.column.breaks),
            P::ColumnRuleVisibilityItems => kw(&s.rules.column.items),
            P::ColumnRuleInsetCapStart => inset(&s.rules.column.cap_start),
            P::ColumnRuleInsetCapEnd => inset(&s.rules.column.cap_end),
            P::ColumnRuleInsetJunctionStart => inset(&s.rules.column.junction_start),
            P::ColumnRuleInsetJunctionEnd => inset(&s.rules.column.junction_end),
            P::RowRuleWidth => s.rules.row.width.text(|w| px(*w)),
            P::RowRuleStyle => s.rules.row.style.text(|v| kw(v)),
            P::RowRuleColor => s.rules.row.color.text(|c| (self.color)(c)),
            P::RowRuleBreak => kw(&s.rules.row.breaks),
            P::RowRuleVisibilityItems => kw(&s.rules.row.items),
            P::RowRuleInsetCapStart => inset(&s.rules.row.cap_start),
            P::RowRuleInsetCapEnd => inset(&s.rules.row.cap_end),
            P::RowRuleInsetJunctionStart => inset(&s.rules.row.junction_start),
            P::RowRuleInsetJunctionEnd => inset(&s.rules.row.junction_end),
            P::RuleOverlap => kw(&s.rules.overlap),
            P::ColumnHeight => if let Size::Lp(l) = &s.column_height { lp(l) } else { "auto".to_string() },
            P::ColumnWrap => if s.column_wrap == ColumnWrap::NoWrap { "nowrap".to_string() } else { kw(&s.column_wrap) },
            P::MarginTrim => kw(&s.margin_trim),
            P::WebkitMaskBoxImageSource => self.image(&s.mask_box.source),
            P::WebkitMaskBoxImageSlice => slice_text(&s.mask_box.slice),
            P::WebkitMaskBoxImageWidth => edges_text(&s.mask_box.width),
            P::WebkitMaskBoxImageOutset => edges_text(&s.mask_box.outset),
            P::WebkitMaskBoxImageRepeat => border_repeat_text(s.mask_box.repeat),
            P::WebkitBoxReflect => s.box_reflect.as_ref().map_or("none".to_string(), |r| {
                let image = match &r.mask {
                    BoxImage { source: BgImage::None, .. } => "none".to_string(),
                    m => format!("{} {} / {} / {} {}", self.image(&m.source), slice_text(&m.slice), edges_text(&m.width), edges_text(&m.outset), border_repeat_text(m.repeat)),
                };
                format!("{} {} {image}", kw(&r.side), lp(&r.offset))
            }),
            P::CornerTopLeftShape => s.edge.top_left.text(),
            P::CornerTopRightShape => s.edge.top_right.text(),
            P::CornerBottomRightShape => s.edge.bottom_right.text(),
            P::CornerBottomLeftShape => s.edge.bottom_left.text(),
            P::BorderShape => match &s.edge.border {
                [outer, None] => self.shape(outer, ShapeBox::HalfBorder),
                [outer, inner] => format!("{} {}", self.shape(outer, ShapeBox::Border), self.shape(inner, ShapeBox::Padding)),
            },
            P::OffsetPath => s.motion.path.0.as_ref().map_or("none".to_string(), |p| route_text(&p.route, p.area, &|f| self.form(f))),
            P::OffsetDistance => lp(&s.motion.distance),
            P::OffsetRotate => format!("{}{}deg", if s.motion.rotate.auto { "auto " } else { "" }, number(s.motion.rotate.angle)),
            P::OffsetPosition => match &s.motion.position {
                OffsetPosition::Normal => "normal".to_string(),
                OffsetPosition::Auto => "auto".to_string(),
                OffsetPosition::At([x, y]) => format!("{} {}", lp(x), lp(y)),
            },
            P::OffsetAnchor => s.motion.anchor.as_ref().map_or("auto".to_string(), |[x, y]| format!("{} {}", lp(x), lp(y))),
            P::Content => match &s.content {
                Content::Normal => "normal".to_string(),
                Content::None => "none".to_string(),
                Content::Items(items) => content_list_text(items, self.url),
            },
            P::CounterReset => counters_text(&s.counter_reset),
            P::CounterIncrement => counters_text(&s.counter_increment),
            P::CounterSet => counters_text(&s.counter_set),
            P::ContainerType => kw(&s.container_type),
            P::ContainerName => names_text(&s.container_name),
            P::AnchorName => AnchorValue::Names(s.anchor.names.clone()).text(),
            P::AnchorScope => AnchorValue::Scope(s.anchor.scope.clone()).text(),
            P::PositionAnchor => AnchorValue::Anchor(s.anchor.anchor.clone()).text(),
            P::PositionArea => AnchorValue::Area(s.anchor.area).text(),
            P::PositionTryFallbacks => AnchorValue::Tries(s.anchor.tries.clone()).text(),
            P::PositionTryOrder => AnchorValue::Order(s.anchor.order).text(),
            P::PositionVisibility => AnchorValue::Visibility(s.anchor.visibility).text(),
            P::BoxDecorationBreak => kw(&s.box_decoration_break),
            P::ObjectFit => kw(&s.object_fit),
            P::AspectRatio => match (s.aspect_ratio.auto, s.aspect_ratio.sides) {
                (_, None) => "auto".to_string(),
                (auto, Some([w, h])) => format!("{}{} / {}", if auto { "auto " } else { "" }, number(w), number(h)),
            },
            P::TransitionProperty => list(&s.transition_property, |p| match p {
                TransitionProperty::All => "all".to_string(),
                TransitionProperty::None => "none".to_string(),
                TransitionProperty::Name(n) => ident(n),
            }),
            P::TransitionDuration => list(&s.transition_duration, seconds),
            P::TransitionDelay => list(&s.transition_delay, seconds),
            P::TransitionTimingFunction => list(&s.transition_timing_function, Easing::text),
            P::AnimationName => list(&s.animation_name, |n| n.as_ref().map_or("none".to_string(), |n| animation_name_text(n))),
            P::AnimationDuration => list(&s.animation_duration, seconds),
            P::AnimationDelay => list(&s.animation_delay, seconds),
            P::AnimationTimingFunction => list(&s.animation_timing_function, Easing::text),
            P::AnimationIterationCount => list(&s.animation_iteration_count, |n| number(*n)),
            P::AnimationDirection => list(&s.animation_direction, |v| kw(v)),
            P::AnimationFillMode => list(&s.animation_fill_mode, |v| kw(v)),
            P::AnimationComposition => list(&s.animation_composition, |v| kw(v)),
            P::AnimationPlayState => list(&s.animation_play_state, |v| kw(v)),
            P::ListStylePosition => kw(&s.list_style_position),
            P::ListStyleImage => self.image(&s.list_style_image),
            P::Quotes => match &s.quotes {
                Quotes::Auto => "auto".to_string(),
                Quotes::None => "none".to_string(),
                Quotes::Pairs(pairs) => quotes_text(pairs),
            },
            P::CaptionSide => kw(&s.caption_side),
            P::TextDecorationStyle => kw(&s.text_decoration_style),
            P::InitialLetter => s.initial_letter.text(),
            P::BaselineSource => kw(&s.baseline_source),
            P::CaretAnimation => kw(&s.inherited.text.caret_animation),
            P::CaretShape => kw(&s.inherited.text.caret_shape),
            P::UserModify => s.inherited.text.user_modify.text().to_string(),
            P::Overlay => kw(&s.overlay),
            P::ReadingFlow => kw(&s.reading_flow),
            P::ReadingOrder => s.reading_order.to_string(),
            P::BorderSpacingX => px(s.border_spacing[0]),
            P::BorderSpacingY => px(s.border_spacing[1]),
            P::RubyOverhang => kw(&s.inherited.text.ruby_overhang),
            P::TextAutospace => kw(&s.inherited.text.autospace),
            P::TextDecorationInset => match &s.text_decoration_inset {
                DecorInset::Auto => "auto".to_string(),
                DecorInset::Sides(start, end) if start == end => lp(start),
                DecorInset::Sides(start, end) => format!("{} {}", lp(start), lp(end)),
            },
            P::TextDecorationThickness => match &s.text_decoration_thickness {
                DecorThickness::Auto => "auto".to_string(),
                DecorThickness::FromFont => "from-font".to_string(),
                DecorThickness::Lp(l) => lp(l),
            },
            P::TextDecorationSkipInk => kw(&s.inherited.text.skip_ink),
            P::TextUnderlineOffset => size_one(&s.inherited.text.underline_offset),
            P::TabSize => match s.inherited.text.tab_size {
                TabSize::Number(n) => number(n),
                TabSize::Px(v) => format!("{}px", number(v)),
            },
            P::TextAlignLast => kw(&s.inherited.text.text_align_last),
            P::EmptyCells => kw(&s.inherited.text.empty_cells),
            P::TextSecurity => kw(&s.inherited.text.security),
            P::TextStrokeWidth => format!("{}px", number(s.inherited.text.stroke_width)),
            P::UserDrag => kw(&s.user_drag),
            P::TextJustify => kw(&s.inherited.text.text_justify),
            P::HyphenateCharacter => s.inherited.text.hyphenate_character.0.as_ref().map_or("auto".to_string(), |t| quoted(t)),
            P::TextTransform => s.text_transform.text(),
            P::TextIndent => {
                let i = &s.inherited.text.indent;
                format!("{}{}{}", lp(&i.length), if i.hanging { " hanging" } else { "" }, if i.each_line { " each-line" } else { "" })
            }
            P::LineClamp | P::WebkitLineClamp => match if prop == P::LineClamp { s.line_clamp } else { s.webkit_line_clamp } {
                LineClamp(0) => "none".to_string(),
                LineClamp(n) => n.to_string(),
            },
            P::FontStretch => format!("{}%", number(s.inherited.font.stretch.0)),
            P::FontVariantLigatures => s.inherited.font.ligatures.text(),
            P::FontVariantCaps => s.inherited.font.caps.text(),
            P::FontVariantAlternates => s.inherited.font.alternates.text(),
            P::FontVariantNumeric => s.inherited.font.numeric.text(),
            P::FontVariantEastAsian => s.inherited.font.east_asian.text(),
            P::FontVariantPosition => s.inherited.font.position.text(),
            P::FontKerning => kw(&s.inherited.font.kerning),
            P::FontFeatureSettings | P::FontVariationSettings => {
                let features = prop == P::FontFeatureSettings;
                let tags = if features { &s.inherited.font.features } else { &s.inherited.font.variations };
                tags.0.as_ref().map_or("normal".to_string(), |list| tags_text(list, features))
            }
            P::FontOpticalSizing => kw(&s.inherited.font.optical_sizing),
            P::FontSizeAdjust => match s.inherited.font.size_adjust {
                FontSizeAdjust::None => "none".to_string(),
                FontSizeAdjust::FromFont => "from-font".to_string(),
                FontSizeAdjust::ExHeight(v) => number(v),
            },
            P::FontSynthesisWeight => kw(&s.inherited.font.synthesis_weight),
            P::FontSynthesisStyle => kw(&s.inherited.font.synthesis_style),
            P::FontSynthesisSmallCaps => kw(&s.inherited.font.synthesis_small_caps),
            P::WebkitBoxAlign => kw(&s.webkit_box_align),
            P::WebkitBoxPack => kw(&s.webkit_box_pack),
            P::WebkitBoxDirection => kw(&s.inherited.text.webkit_box_direction),
            P::WebkitBoxFlex => number(s.webkit_box_flex),
            P::WebkitBoxOrdinalGroup => s.webkit_box_ordinal_group.to_string(),
            P::WebkitBoxOrient => kw(&s.webkit_box_orient),
            P::ColorScheme => s.inherited.color_scheme.text(),
            P::Fill => self.svg(prop, &s.inherited.fill),
            P::Stroke => self.svg(prop, &s.inherited.stroke),
            P::FillOpacity => self.svg(prop, &s.inherited.fill_opacity),
            P::StrokeOpacity => self.svg(prop, &s.inherited.stroke_opacity),
            P::StrokeWidth => self.svg(prop, &s.inherited.stroke_width),
            P::StrokeLinecap => self.svg(prop, &s.inherited.stroke_linecap),
            P::StrokeLinejoin => self.svg(prop, &s.inherited.stroke_linejoin),
            P::StrokeMiterlimit => self.svg(prop, &s.inherited.stroke_miterlimit),
            P::StrokeDasharray => self.svg(prop, &s.inherited.stroke_dasharray),
            P::StrokeDashoffset => self.svg(prop, &s.inherited.stroke_dashoffset),
            P::FillRule => self.svg(prop, &s.inherited.fill_rule),
            P::ClipRule => self.svg(prop, &s.inherited.clip_rule),
            P::TextAnchor => self.svg(prop, &s.inherited.svg.text_anchor),
            P::DominantBaseline => self.svg(prop, &s.inherited.svg.dominant_baseline),
            P::AlignmentBaseline => self.svg(prop, &s.rarer.svg.alignment_baseline),
            P::BaselineShift => self.svg(prop, &s.rarer.svg.baseline_shift),
            P::MarkerStart => self.svg(prop, &s.inherited.svg.marker_start),
            P::MarkerMid => self.svg(prop, &s.inherited.svg.marker_mid),
            P::MarkerEnd => self.svg(prop, &s.inherited.svg.marker_end),
            P::PaintOrder => self.svg(prop, &s.inherited.svg.paint_order),
            P::ColorInterpolationFilters => self.svg(prop, &s.inherited.svg.color_interpolation_filters),
            P::ColorInterpolation => self.svg(prop, &s.inherited.svg.color_interpolation),
            P::ShapeRendering => self.svg(prop, &s.inherited.svg.shape_rendering),
            P::VectorEffect => self.svg(prop, &s.rarer.svg.vector_effect),
            P::MaskType => self.svg(prop, &s.rarer.svg.mask_type),
            P::TransformBox => self.svg(prop, &s.rarer.svg.transform_box),
            P::Cx => self.svg(prop, &s.rarer.svg.cx),
            P::Cy => self.svg(prop, &s.rarer.svg.cy),
            P::X => self.svg(prop, &s.rarer.svg.x),
            P::Y => self.svg(prop, &s.rarer.svg.y),
            P::R => self.svg(prop, &s.rarer.svg.r),
            P::Rx => self.svg(prop, &s.rarer.svg.rx),
            P::Ry => self.svg(prop, &s.rarer.svg.ry),
            P::D => self.svg(prop, &s.rarer.svg.d),
            P::FloodColor => self.svg(prop, &s.rarer.svg.flood_color),
            P::FloodOpacity => self.svg(prop, &s.rarer.svg.flood_opacity),
            P::LightingColor => self.svg(prop, &s.rarer.svg.lighting_color),
            P::StopColor => self.svg(prop, &s.stop_color),
            P::StopOpacity => self.svg(prop, &s.stop_opacity),
            _ => return None,
        })
    }
}
