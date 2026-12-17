//! The values that a style sheet and a `style` attribute accept only in quirks mode (the Quirks Mode Standard, sections
//! 3.1 and 3.2): a color without `#`, and a length without a unit. The functions change the text of a value before the
//! parser of the property reads it, so the parser knows nothing about the mode.

use cssparser::{Parser, ParserInput, Token};
use std::borrow::Cow;

/// The properties of section 3.1. `border-color` is a shorthand of four of them.
const COLORS: [&str; 7] = ["background-color", "border-bottom-color", "border-color", "border-left-color", "border-right-color", "border-top-color", "color"];

/// The properties of section 3.2, as Chrome has them: `mask-position` is more than the standard has. `clip` has its
/// lengths in `rect()`.
const LENGTHS: [&str; 35] = [
    "-webkit-mask-position", "background-position", "border-bottom-width", "border-left-width", "border-right-width", "border-spacing", "border-top-width",
    "border-width", "bottom", "clip", "font-size", "height", "left", "letter-spacing", "margin", "margin-bottom", "margin-left", "margin-right", "margin-top",
    "mask-position", "max-height", "max-width", "min-height", "min-width", "padding", "padding-bottom", "padding-left", "padding-right", "padding-top", "right",
    "text-indent", "top", "vertical-align", "width", "word-spacing",
];

/// The text of the value with `#` before each color and with `px` after each length. `name` is in lower case.
pub(crate) fn value<'a>(name: &str, text: &'a str) -> Cow<'a, str> {
    let colors = COLORS.contains(&name);
    if !colors && !LENGTHS.contains(&name) {
        return Cow::Borrowed(text);
    }
    let mut input = ParserInput::new(text);
    let mut out = String::new();
    // The part of the text up to here is in `out`.
    let mut copied = 0;
    change(&mut Parser::new(&mut input), text, name, &mut out, &mut copied);
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

fn change(input: &mut Parser, text: &str, name: &str, out: &mut String, copied: &mut usize) {
    loop {
        input.skip_whitespace();
        let start = input.position().byte_index();
        let Ok(token) = input.next().cloned() else { return };
        if matches!(&token, Token::Function(f) if name == "clip" && f.eq_ignore_ascii_case("rect")) {
            let _ = input.parse_nested_block(|i| {
                // Without the name, a `rect()` in it is not read: the function does not recurse deeper.
                change(i, text, "", out, copied);
                Ok::<(), cssparser::ParseError<()>>(())
            });
            continue;
        }
        let source = &text[start..input.position().byte_index()];
        let new = if COLORS.contains(&name) {
            color(&token)
        } else {
            matches!(token, Token::Number { value, .. } if value != 0.0).then(|| format!("{source}px"))
        };
        if let Some(new) = new {
            out.push_str(&text[*copied..start]);
            out.push_str(&new);
            *copied = input.position().byte_index();
        }
    }
}

/// The hash color that the token stands for. An integer and an integer with a unit get zeros in front up to six digits.
fn color(token: &Token) -> Option<String> {
    let digits = match token {
        Token::Number { int_value: Some(v), .. } if *v >= 0 => format!("{v:06}"),
        Token::Dimension { int_value: Some(v), unit, .. } if *v >= 0 => format!("{:0>6}", format!("{v}{unit}")),
        Token::Ident(name) => name.to_string(),
        _ => return None,
    };
    (matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{digits}"))
}

#[cfg(test)]
mod tests {
    use super::value;

    #[test]
    fn a_length_gets_its_unit() {
        for (name, text, want) in [
            ("width", "20", "20px"),
            ("width", "20px", "20px"),
            ("margin", "1 -2 3em 0", "1px -2px 3em 0"),
            ("margin", "1e3/* */ +4", "1e3px/* */ +4px"),
            ("clip", "rect(1, auto, 3px, 4)", "rect(1px, auto, 3px, 4px)"),
            ("clip", "rect(rect(1), 2)", "rect(rect(1), 2px)"),
            ("width", "calc(7)", "calc(7)"),
            ("flex-basis", "30", "30"),
            ("border", "3 solid", "3 solid"),
        ] {
            assert_eq!(value(name, text), want, "{name}: {text}");
        }
    }

    #[test]
    fn a_color_gets_its_hash() {
        for (text, want) in [
            ("ff0000", "#ff0000"),
            ("FF0", "#FF0"),
            ("123456", "#123456"),
            ("123", "#000123"),
            ("12", "#000012"),
            ("000080", "#000080"),
            ("0000ff", "#0000ff"),
            ("00ff00", "#00ff00"),
            ("+12", "#000012"),
            ("1e3", "1e3"),
            ("5e5e5e", "5e5e5e"),
            ("-123", "-123"),
            ("1234567", "1234567"),
            ("ff0000ff", "ff0000ff"),
            ("red", "red"),
        ] {
            assert_eq!(value("color", text), want, "{text}");
        }
        assert_eq!(value("border-color", "ff0 red 00f"), "#ff0 red #00000f");
        assert_eq!(value("outline-color", "ff0000"), "ff0000");
        assert_eq!(value("background", "ff0000"), "ff0000");
    }
}
