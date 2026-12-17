//! WebVTT (<https://w3c.github.io/webvtt/>): the parser of a file of text tracks, and the parser of the text of a cue.
//!
//! Not implemented: regions, the `STYLE` blocks, and `::cue`. The parser skips these blocks.

use crate::input::media::CueText;

/// A larger file is not a text track.
pub(crate) const MAX_FILE_BYTES: usize = 4 << 20;
/// The parser stops after this number of cues.
pub(crate) const MAX_CUES: usize = 20_000;

pub(crate) type Shown = CueText;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Align {
    Start,
    #[default]
    Center,
    End,
    Left,
    Right,
}

impl Align {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Align::Start => "start",
            Align::Center => "center",
            Align::End => "end",
            Align::Left => "left",
            Align::Right => "right",
        }
    }

    pub(crate) fn of(name: &str) -> Option<Align> {
        [Align::Start, Align::Center, Align::End, Align::Left, Align::Right].into_iter().find(|a| a.name() == name)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Cue {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// `rl`, `lr`, or empty.
    pub vertical: &'static str,
    /// The line, and true for a percentage. `None`: `auto`.
    pub line: Option<(f64, bool)>,
    /// The position in percent. `None`: `auto`.
    pub position: Option<f64>,
    pub size: Option<f64>,
    pub align: Align,
}

/// Parses a file. `None`: the file does not start as a WebVTT file does.
pub(crate) fn parse(bytes: &[u8]) -> Option<Vec<Cue>> {
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes));
    let rest = text.strip_prefix("WEBVTT")?;
    if !(rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r'])) {
        return None;
    }
    let mut lines = Lines(Some(rest));
    // The rest of the first line, and the lines of the header.
    lines.next();
    let mut cues = Vec::new();
    let mut line = lines.next();
    // A header without an empty line ends at the first timing line.
    while let Some(l) = line {
        if l.is_empty() || l.contains("-->") {
            break;
        }
        line = lines.next();
    }
    while let Some(first) = line {
        if first.is_empty() {
            line = lines.next();
            continue;
        }
        // A block: an identifier or nothing, the timing line, and the text.
        let (id, timing) = if first.contains("-->") {
            ("", first)
        } else {
            match lines.next() {
                Some(second) if second.contains("-->") => (first, second),
                // A comment, a style, a region, or an unknown block: it ends at an empty line or at a timing line.
                mut other => {
                    while other.is_some_and(|l| !l.is_empty() && !l.contains("-->")) {
                        other = lines.next();
                    }
                    line = other;
                    continue;
                }
            }
        };
        let mut body = String::new();
        line = lines.next();
        while let Some(l) = line.filter(|l| !l.is_empty() && !l.contains("-->")) {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(l);
            line = lines.next();
        }
        if let Some(mut cue) = timing_line(timing) {
            cue.id = id.replace('\0', "\u{FFFD}");
            cue.text = body.replace('\0', "\u{FFFD}");
            cues.push(cue);
            if cues.len() >= MAX_CUES {
                break;
            }
        }
    }
    Some(cues)
}

/// The lines of a text, with each of the three kinds of line ends.
struct Lines<'a>(Option<&'a str>);

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        let text = self.0?;
        match text.find(['\n', '\r']) {
            Some(i) => {
                let end = if text[i..].starts_with("\r\n") { i + 2 } else { i + 1 };
                self.0 = Some(&text[end..]);
                Some(&text[..i])
            }
            None => {
                self.0 = None;
                Some(text)
            }
        }
    }
}

fn timing_line(line: &str) -> Option<Cue> {
    let (start, rest) = line.split_once("-->")?;
    let start = timestamp(start.trim_ascii())?;
    let rest = rest.trim_ascii_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.')).unwrap_or(rest.len());
    let mut cue = Cue { start, end: timestamp(&rest[..end])?, ..Default::default() };
    for setting in rest[end..].split_ascii_whitespace() {
        let Some((name, value)) = setting.split_once(':') else { continue };
        match name {
            "vertical" if value == "rl" => cue.vertical = "rl",
            "vertical" if value == "lr" => cue.vertical = "lr",
            "line" => {
                let number = value.split(',').next().unwrap_or_default();
                cue.line = match number.strip_suffix('%') {
                    Some(_) => percentage(number).map(|p| (p, true)).or(cue.line),
                    None => number.parse::<i32>().ok().map(|n| (n as f64, false)).or(cue.line),
                };
            }
            "position" => cue.position = percentage(value.split(',').next().unwrap_or_default()).or(cue.position),
            "size" => cue.size = percentage(value).or(cue.size),
            "align" => cue.align = Align::of(value).unwrap_or(cue.align),
            _ => {}
        }
    }
    Some(cue)
}

fn percentage(text: &str) -> Option<f64> {
    let number = text.strip_suffix('%')?;
    let plain = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    number.parse::<f64>().ok().filter(|v| plain && (0.0..=100.0).contains(v))
}

/// `[hours:]minutes:seconds.milliseconds`.
fn timestamp(text: &str) -> Option<f64> {
    let (rest, ms) = text.split_once('.')?;
    let digits = |s: &str, min: usize, max: usize| (s.len() >= min && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<f64>().ok()).flatten();
    let parts: Vec<&str> = rest.split(':').collect();
    let (h, m, s) = match parts[..] {
        [m, s] => (0.0, digits(m, 2, 2)?, digits(s, 2, 2)?),
        [h, m, s] => (digits(h, 1, 12)?, digits(m, 2, 2)?, digits(s, 2, 2)?),
        _ => return None,
    };
    let ms = digits(ms, 3, 3)?;
    (m < 60.0 && s < 60.0).then_some(h * 3600.0 + m * 60.0 + s + ms / 1000.0)
}

/// A part of the text of a cue.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token {
    Text(String),
    /// The name, the classes separated by spaces, and the annotation.
    Start(&'static str, String, String),
    End(&'static str),
    Time(f64),
}

const TAGS: [&str; 8] = ["c", "i", "b", "u", "ruby", "rt", "v", "lang"];

/// Splits the text of a cue into its parts. Unknown tags are not in the result, and the order of the tags is not checked.
pub(crate) fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(tag) = rest.strip_prefix('<') else {
            let end = rest.find('<').unwrap_or(rest.len());
            out.push(Token::Text(unescape(&rest[..end])));
            rest = &rest[end..];
            continue;
        };
        let end = tag.find('>').unwrap_or(tag.len());
        let inner = &tag[..end];
        rest = tag.get(end + 1..).unwrap_or("");
        if let Some(name) = inner.strip_prefix('/') {
            out.extend(TAGS.iter().find(|t| **t == name).map(|t| Token::End(t)));
        } else if inner.starts_with(|c: char| c.is_ascii_digit()) {
            out.extend(timestamp(inner).map(Token::Time));
        } else {
            let (head, annotation) = inner.split_once([' ', '\t', '\n']).unwrap_or((inner, ""));
            let mut parts = head.split('.');
            let name = parts.next().unwrap_or("");
            if let Some(name) = TAGS.iter().find(|t| **t == name) {
                let classes: Vec<&str> = parts.filter(|c| !c.is_empty()).collect();
                let annotation: Vec<&str> = annotation.split_ascii_whitespace().collect();
                out.push(Token::Start(name, classes.join(" "), unescape(&annotation.join(" "))));
            }
        }
    }
    out
}

/// The text of a cue without its tags.
pub(crate) fn plain_text(text: &str) -> String {
    let mut out = String::new();
    // The annotation of `rt` is in parentheses: the text has one line.
    for t in tokens(text) {
        match t {
            Token::Text(t) => out.push_str(&t),
            Token::Start("rt", ..) => out.push('('),
            Token::End("rt") => out.push(')'),
            _ => {}
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.as_bytes().iter().take(12).position(|b| *b == b';');
        let c = end.and_then(|end| match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "lrm" => Some('\u{200E}'),
            "rlm" => Some('\u{200F}'),
            "nbsp" => Some('\u{A0}'),
            name => {
                let code = name.strip_prefix('#')?;
                let code = match code.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => code.parse().ok()?,
                };
                char::from_u32(code).filter(|c| *c != '\0')
            }
        });
        match (c, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gives_its_cues() {
        let text = "\u{FEFF}WEBVTT - a title\nX: y\n\nNOTE a\ncomment\n\nSTYLE\n::cue { color: red }\n\nfirst\n00:01.000 --> 00:02.500 line:-2 position:10%,line-left size:50% align:start vertical:rl\nHello <b>you</b>\nnext\n\n1:00:00.000-->1:00:01.000\r\nlater\r\n\r\nbad --> 00:01.000\nno\n\n00:03.000 --> 00:04.000 line:30% align:nope size:101%\n";
        let cues = parse(text.as_bytes()).unwrap();
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0], Cue { id: "first".into(), start: 1.0, end: 2.5, text: "Hello <b>you</b>\nnext".into(), vertical: "rl", line: Some((-2.0, false)), position: Some(10.0), size: Some(50.0), align: Align::Start });
        assert_eq!((cues[1].start, cues[1].end, &*cues[1].text), (3600.0, 3601.0, "later"));
        assert_eq!((cues[2].line, cues[2].size, cues[2].align, &*cues[2].text), (Some((30.0, true)), None, Align::Center, ""));
    }

    #[test]
    fn a_file_without_the_signature_is_not_a_track() {
        assert_eq!(parse(b"WEBVTTX\n"), None);
        assert_eq!(parse(b"1\n00:00.000 --> 00:01.000\na"), None);
        assert_eq!(parse(b"WEBVTT"), Some(Vec::new()));
        // A timing line ends the header.
        assert_eq!(parse(b"WEBVTT\n00:00.000 --> 00:01.000\na").unwrap().len(), 1);
    }

    #[test]
    fn the_number_of_cues_has_a_limit() {
        let text = format!("WEBVTT\n\n{}", "00:00.000 --> 00:01.000\na\n\n".repeat(MAX_CUES + 5));
        assert_eq!(parse(text.as_bytes()).unwrap().len(), MAX_CUES);
    }

    #[test]
    fn the_text_of_a_cue_has_tags_and_references() {
        let t = tokens("a &amp; b<v.x.y  Ann  Lee>c</v><00:01.000><nope>d&#65;&bad; &");
        assert_eq!(t, [
            Token::Text("a & b".into()),
            Token::Start("v", "x y".into(), "Ann Lee".into()),
            Token::Text("c".into()),
            Token::End("v"),
            Token::Time(1.0),
            Token::Text("dA&bad; &".into()),
        ]);
        assert_eq!(plain_text("<ruby>a<rt>b</rt></ruby><i"), "a(b)");
    }
}
