//! Line breaking: where a line can end. This is a small part of UAX 14, not the full tables.

/// True for a character that is 1 em wide in East Asian text: ideographs, kana, hangul, full-width forms.
pub fn is_wide(c: char) -> bool {
    let c = c as u32;
    (0x1100..=0x115F).contains(&c)
        || (0x2E80..=0x303E).contains(&c)
        || (0x3041..=0x33FF).contains(&c)
        || (0x3400..=0x4DBF).contains(&c)
        || (0x4E00..=0x9FFF).contains(&c)
        || (0xA000..=0xA4CF).contains(&c)
        || (0xAC00..=0xD7A3).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFE30..=0xFE4F).contains(&c)
        || (0xFF00..=0xFF60).contains(&c)
        || (0xFFE0..=0xFFE6).contains(&c)
        || (0x1F300..=0x1FAFF).contains(&c)
        || (0x20000..=0x3FFFD).contains(&c)
}

/// True for a character that has no width: combining marks and format characters.
pub fn is_zero_width(c: char) -> bool {
    let c = c as u32;
    (0x0300..=0x036F).contains(&c)
        || (0x200B..=0x200F).contains(&c)
        || (0x2060..=0x2064).contains(&c)
        || c == 0xFEFF
        || c == 0x00AD
        || (0xFE00..=0xFE0F).contains(&c)
}

/// True for a character around which a line can break without a space (UAX 14 class ID and the kana).
/// Hangul syllables are not in this set: Korean text breaks at spaces by default in most layouts.
fn is_ideographic(c: char) -> bool {
    let u = c as u32;
    is_wide(c) && !(0xAC00..=0xD7A3).contains(&u) && !(0x1100..=0x115F).contains(&u)
}

/// Closing punctuation and other characters that must not start a line (UAX 14 classes CL, CP, EX, IS, NS).
fn no_break_before(c: char) -> bool {
    matches!(
        c,
        '!' | '%' | ')' | ',' | '.' | ':' | ';' | '?' | ']' | '}' | '\u{00A0}' | '\u{2060}' | '\u{FEFF}'
            | '、' | '。' | '，' | '．' | '：' | '；' | '！' | '？' | '）' | '］' | '｝' | '〉' | '》' | '」' | '』'
            | '】' | '〕' | '〗' | '’' | '”' | '…' | '‥' | 'ー' | '々' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ' | '・' | '％' | '‰'
            | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ'
            | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | '\u{FF09}'..='\u{FF0F}'
    ) || is_zero_width(c) && c != '\u{200B}' && c != '\u{00AD}'
}

/// Opening punctuation and other characters that must not end a line (UAX 14 class OP and the glue characters).
fn no_break_after(c: char) -> bool {
    matches!(
        c,
        '(' | '[' | '{' | '\u{00A0}' | '\u{2060}' | '\u{FEFF}' | '（' | '［' | '｛' | '〈' | '《' | '「' | '『' | '【'
            | '〔' | '〖' | '‘' | '“' | '$' | '¥' | '￥' | '£' | '#'
    )
}

/// True if a line can break between `a` and `b`, where neither is a white space character.
/// `break_all` is true for `word-break: break-all`.
pub fn can_break_between(a: char, b: char, break_all: bool) -> bool {
    if a == '\u{200B}' {
        return true;
    }
    if no_break_before(b) || no_break_after(a) {
        return false;
    }
    if a == '\u{00AD}' {
        return true;
    }
    if is_ideographic(a) || is_ideographic(b) {
        return true;
    }
    if break_all {
        return true;
    }
    // A break is possible after a hyphen that follows a letter and before a letter: `well-known`.
    // A break is possible after a slash before a letter: the parts of a URL.
    (a == '-' || a == '\u{2010}' || a == '/') && gloria_js::unicode::is_alphabetic(b)
}

/// How white space behaves, from the `white-space` property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceMode {
    /// White space collapses to one space.
    pub collapse: bool,
    /// A line feed makes a new line.
    pub keep_newlines: bool,
    /// Lines can wrap.
    pub wrap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegKind {
    /// Text without a break opportunity inside it.
    Word,
    /// One collapsible space, or one run of preserved spaces. A line can break after it (if lines can wrap).
    Space,
    /// A forced line break.
    Newline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seg {
    pub kind: SegKind,
    pub text: String,
    /// True if a line can break before this segment.
    pub break_before: bool,
    /// The byte range of the segment in the text that `segments` got. The white space that collapsed into a
    /// space is not in the range of that space.
    pub at: (usize, usize),
}

/// The state that goes from one text box to the next in the same inline formatting context.
#[derive(Clone, Copy, Debug, Default)]
pub struct SegState {
    /// The last character was a collapsible space (or the context is at its start): the next collapsible space is dropped.
    pub after_space: bool,
    /// The last character that is not a space, if the last segment was a word.
    pub last_char: Option<char>,
    /// True if a line can break after the last space: `white-space` of the text that has the space decides
    /// this, not the text of the word that follows (CSS Text 3, section 5.1). `None`: no space came yet.
    pub space_wraps: Option<bool>,
}

/// Splits text into words, spaces, and forced breaks.
pub fn segments(text: &str, mode: SpaceMode, break_all: bool, state: &mut SegState) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut word = String::new();
    let mut word_break_before = false;
    let mut prev: Option<char> = state.last_char;
    let mut chars = text.char_indices().peekable();
    // The byte range of the word in work.
    let mut word_at = (0usize, 0usize);

    fn flush(word: &mut String, break_before: bool, at: (usize, usize), out: &mut Vec<Seg>) {
        if !word.is_empty() {
            out.push(Seg { kind: SegKind::Word, text: std::mem::take(word), break_before, at });
        }
    }

    while let Some((index, c)) = chars.next() {
        let here = (index, index + c.len_utf8());
        let is_space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C');
        if is_space {
            flush(&mut word, word_break_before, word_at, &mut out);
            prev = None;
            if c == '\r' && (chars.peek().is_some_and(|p| p.1 == '\n') || !mode.keep_newlines) {
                if !mode.keep_newlines && !state.after_space && mode.collapse {
                    // A lone carriage return is white space.
                    out.push(Seg { kind: SegKind::Space, text: " ".to_string(), break_before: false, at: here });
                    state.after_space = true;
                    state.space_wraps = Some(mode.wrap);
                }
                continue;
            }
            if (c == '\n' || c == '\r') && mode.keep_newlines {
                // Collapsible spaces before a forced break are removed.
                if mode.collapse {
                    while out.last().is_some_and(|s| s.kind == SegKind::Space) {
                        out.pop();
                    }
                }
                out.push(Seg { kind: SegKind::Newline, text: String::new(), break_before: false, at: here });
                state.after_space = true;
                state.space_wraps = None;
                continue;
            }
            if mode.collapse {
                if !state.after_space {
                    out.push(Seg { kind: SegKind::Space, text: " ".to_string(), break_before: false, at: here });
                    state.after_space = true;
                    state.space_wraps = Some(mode.wrap);
                }
            } else {
                // Preserved white space. A tab is eight spaces: tab stops are not implemented.
                let piece = if c == '\t' { "        " } else { " " };
                match out.last_mut() {
                    Some(s) if s.kind == SegKind::Space => {
                        s.text.push_str(piece);
                        s.at.1 = here.1;
                    }
                    _ => out.push(Seg { kind: SegKind::Space, text: piece.to_string(), break_before: false, at: here }),
                }
                state.after_space = false;
                state.space_wraps = Some(mode.wrap);
            }
            continue;
        }
        state.after_space = false;
        match prev {
            Some(p) => {
                if mode.wrap && can_break_between(p, c, break_all) {
                    flush(&mut word, word_break_before, word_at, &mut out);
                    word_break_before = true;
                } else if word.is_empty() {
                    // The first character continues a word of the text box before this one.
                    word_break_before = false;
                }
            }
            None => {
                // After a space: the break opportunity is after the space, so the word can start a line.
                // The space can be in a text box before this one, with another `white-space`.
                word_break_before = state.space_wraps.unwrap_or(mode.wrap);
            }
        }
        // A soft hyphen is a break opportunity. It is not drawn.
        if c != '\u{00AD}' {
            if word.is_empty() {
                word_at.0 = here.0;
            }
            word.push(c);
        }
        word_at.1 = here.1;
        prev = Some(c);
    }
    flush(&mut word, word_break_before, word_at, &mut out);
    state.last_char = prev;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: SpaceMode = SpaceMode { collapse: true, keep_newlines: false, wrap: true };

    fn words(text: &str, mode: SpaceMode) -> Vec<String> {
        let mut state = SegState { after_space: true, last_char: None, space_wraps: None };
        segments(text, mode, false, &mut state)
            .into_iter()
            .map(|s| match s.kind {
                SegKind::Word => format!("{}{}", if s.break_before { "|" } else { "" }, s.text),
                SegKind::Space => "_".repeat(s.text.len()),
                SegKind::Newline => "\\n".to_string(),
            })
            .collect()
    }

    #[test]
    fn collapses_spaces() {
        assert_eq!(words("  a  b\n c ", NORMAL), ["|a", "_", "|b", "_", "|c", "_"]);
    }

    #[test]
    fn breaks_between_ideographs_but_not_before_closing_punctuation() {
        assert_eq!(words("你好，世界。", NORMAL), ["|你", "|好，", "|世", "|界。"]);
        assert_eq!(words("「你」a", NORMAL), ["|「你」", "|a"]);
    }

    #[test]
    fn breaks_after_hyphen_and_slash() {
        assert_eq!(words("well-known a/b 1-2", NORMAL), ["|well-", "|known", "_", "|a/", "|b", "_", "|1-2"]);
    }

    #[test]
    fn keeps_spaces_and_newlines_in_pre() {
        let pre = SpaceMode { collapse: false, keep_newlines: true, wrap: false };
        assert_eq!(words("a  b\n c", pre), ["a", "__", "b", "\\n", "_", "c"]);
        let pre_line = SpaceMode { collapse: true, keep_newlines: true, wrap: true };
        assert_eq!(words("a  \n  b", pre_line), ["|a", "\\n", "|b"]);
    }

    #[test]
    fn no_break_in_nowrap_and_at_nbsp() {
        let nowrap = SpaceMode { collapse: true, keep_newlines: false, wrap: false };
        assert_eq!(words("a b", nowrap), ["a", "_", "b"]);
        assert_eq!(words("a\u{00A0}b c", NORMAL), ["|a\u{00A0}b", "_", "|c"]);
    }

    #[test]
    fn the_text_with_the_space_decides_the_break_after_it() {
        let nowrap = SpaceMode { collapse: true, keep_newlines: false, wrap: false };
        let word = |s: &Seg| format!("{}{}", if s.break_before { "|" } else { "" }, s.text);
        // The space is in text that wraps, and the next word is in text that does not: a line can break.
        let mut state = SegState { after_space: true, last_char: None, space_wraps: None };
        segments("a ", NORMAL, false, &mut state);
        assert_eq!(segments("b c", nowrap, false, &mut state).iter().map(word).collect::<Vec<_>>(), ["|b", " ", "c"]);
        // The space is in text that does not wrap: no line break after it.
        segments(" ", nowrap, false, &mut state);
        assert_eq!(segments("d e", NORMAL, false, &mut state).iter().map(word).collect::<Vec<_>>(), ["d", " ", "|e"]);
    }
}
