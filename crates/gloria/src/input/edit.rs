//! Text editing without layout: the boundaries in a text, and the operations on a value with a selection.
//!
//! The boundaries are an approximation of UAX 29. There is no Unicode table: the functions know the combining
//! marks of the common scripts, variation selectors, emoji sequences with U+200D, flags, and Hangul syllables.
//! Words are runs of one class: letters and digits, ideographs and kana, white space, other characters.

use gloria_js::unicode;

/// True for a character that continues the cluster of the character before it.
fn is_extend(c: char) -> bool {
    let u = c as u32;
    match u {
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 => true,
        0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED => true,
        // The Indic blocks have the same plan: signs at the start, vowel signs and the virama, stress marks.
        0x0900..=0x0DFF => {
            let o = u & 0x7F;
            matches!(o, 0x00..=0x03 | 0x3A..=0x3C | 0x3E..=0x4F | 0x51..=0x57 | 0x62..=0x63)
        }
        0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E | 0x0EB1 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECE => true,
        0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C | 0x200D | 0x20D0..=0x20FF | 0x3099..=0x309A => true,
        0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0xE0100..=0xE01EF => true,
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hangul {
    L,
    V,
    T,
    Lv,
    Lvt,
    Other,
}

fn hangul(c: char) -> Hangul {
    match c as u32 {
        0x1100..=0x115F | 0xA960..=0xA97C => Hangul::L,
        0x1160..=0x11A7 | 0xD7B0..=0xD7C6 => Hangul::V,
        0x11A8..=0x11FF | 0xD7CB..=0xD7FB => Hangul::T,
        u @ 0xAC00..=0xD7A3 => {
            if (u - 0xAC00) % 28 == 0 {
                Hangul::Lv
            } else {
                Hangul::Lvt
            }
        }
        _ => Hangul::Other,
    }
}

fn is_regional_indicator(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

/// The end of the cluster that starts at `at`. `at` is a character boundary.
pub fn next_boundary(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices();
    let Some((_, first)) = chars.next() else { return text.len() };
    let mut prev = first;
    let mut flags = usize::from(is_regional_indicator(first));
    for (i, c) in chars {
        let joins = if prev == '\r' {
            c == '\n'
        } else if matches!(prev, '\n') {
            false
        } else if is_extend(c) || prev == '\u{200D}' {
            true
        } else if is_regional_indicator(c) && is_regional_indicator(prev) {
            flags += 1;
            flags % 2 == 0
        } else {
            matches!(
                (hangul(prev), hangul(c)),
                (Hangul::L, Hangul::L | Hangul::V | Hangul::Lv | Hangul::Lvt)
                    | (Hangul::V | Hangul::Lv, Hangul::V | Hangul::T)
                    | (Hangul::T | Hangul::Lvt, Hangul::T)
            )
        };
        if !joins {
            return at + i;
        }
        prev = c;
    }
    text.len()
}

/// The start of the cluster that ends at `at`.
pub fn prev_boundary(text: &str, at: usize) -> usize {
    if at == 0 {
        return 0;
    }
    // A cluster does not go across a line break, so the search starts at the start of the line.
    let mut pos = text[..floor_boundary(text, at - 1)].rfind('\n').map_or(0, |i| i + 1);
    loop {
        let next = next_boundary(text, pos);
        if next >= at {
            return pos;
        }
        pos = next;
    }
}

/// All cluster boundaries of a text, with 0 and the length.
pub fn boundaries(text: &str) -> Vec<usize> {
    let mut out = vec![0];
    let mut pos = 0;
    while pos < text.len() {
        pos = next_boundary(text, pos);
        out.push(pos);
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Space,
    Word,
    Ideograph,
    Other,
}

fn class(c: char) -> Class {
    if unicode::is_white_space(c) {
        Class::Space
    } else if matches!(c as u32, 0x2E80..=0x2FFF | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF) {
        Class::Ideograph
    } else if unicode::is_alphanumeric(c) || c == '_' || is_extend(c) {
        Class::Word
    } else {
        Class::Other
    }
}

fn char_before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn char_at(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// The position after a move by one word to the left: the start of the word before `at`.
pub fn prev_word(text: &str, at: usize) -> usize {
    let mut pos = at;
    while let Some(c) = char_before(text, pos).filter(|c| class(*c) == Class::Space) {
        pos -= c.len_utf8();
    }
    let Some(kind) = char_before(text, pos).map(class) else { return pos };
    while let Some(c) = char_before(text, pos).filter(|c| class(*c) == kind) {
        pos -= c.len_utf8();
    }
    pos
}

/// The position after a move by one word to the right: the end of the word after `at`.
pub fn next_word(text: &str, at: usize) -> usize {
    let mut pos = at;
    while let Some(c) = char_at(text, pos).filter(|c| class(*c) == Class::Space) {
        pos += c.len_utf8();
    }
    let Some(kind) = char_at(text, pos).map(class) else { return pos };
    while let Some(c) = char_at(text, pos).filter(|c| class(*c) == kind) {
        pos += c.len_utf8();
    }
    pos
}

/// The word at a position: the run of one class around it. A double click selects this range.
pub fn word_range(text: &str, at: usize) -> (usize, usize) {
    let kind = match char_at(text, at).or_else(|| char_before(text, at)) {
        Some(c) => class(c),
        None => return (0, 0),
    };
    let (mut start, mut end) = (at, at);
    while let Some(c) = char_before(text, start).filter(|c| class(*c) == kind) {
        start -= c.len_utf8();
    }
    while let Some(c) = char_at(text, end).filter(|c| class(*c) == kind) {
        end += c.len_utf8();
    }
    (start, end)
}

/// The length of a text in UTF-16 code units. `maxlength` and `minlength` count these units.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The largest character boundary that is not after `at`.
pub fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The value of a text control with its selection. `anchor` and `focus` are byte offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub text: String,
    pub anchor: usize,
    pub focus: usize,
}

impl Buffer {
    pub fn new(text: String, anchor: usize, focus: usize) -> Buffer {
        let anchor = floor_boundary(&text, anchor);
        let focus = floor_boundary(&text, focus);
        Buffer { text, anchor, focus }
    }

    /// The start and the end of the selection.
    pub fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.focus), self.anchor.max(self.focus))
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.focus
    }

    pub fn selected_text(&self) -> &str {
        let (start, end) = self.range();
        &self.text[start..end]
    }

    /// Moves the focus. The anchor follows it unless `extend` is true.
    pub fn move_to(&mut self, to: usize, extend: bool) {
        self.focus = floor_boundary(&self.text, to);
        if !extend {
            self.anchor = self.focus;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.focus = self.text.len();
    }

    /// Removes the selected text. Returns true if the text changed.
    pub fn delete_selection(&mut self) -> bool {
        let (start, end) = self.range();
        self.text.replace_range(start..end, "");
        self.anchor = start;
        self.focus = start;
        start != end
    }

    /// Replaces the selection with text. A one-line control drops line breaks. `max_length` is the largest length of
    /// the value in UTF-16 code units: the function inserts only the part that fits. Returns true if the text changed.
    pub fn insert(&mut self, text: &str, multiline: bool, max_length: Option<usize>) -> bool {
        let mut clean = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => {
                    if c == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    if multiline {
                        clean.push('\n');
                    }
                }
                c => clean.push(c),
            }
        }
        if let Some(max) = max_length {
            let kept = utf16_len(&self.text) - utf16_len(self.selected_text());
            let mut room = max.saturating_sub(kept);
            let mut end = 0;
            for c in clean.chars() {
                if c.len_utf16() > room {
                    break;
                }
                room -= c.len_utf16();
                end += c.len_utf8();
            }
            clean.truncate(end);
        }
        let removed = self.has_selection();
        if clean.is_empty() && !removed {
            return false;
        }
        let (start, end) = self.range();
        self.text.replace_range(start..end, &clean);
        self.anchor = start + clean.len();
        self.focus = self.anchor;
        true
    }

    /// Backspace: removes the selection, or the cluster (or the word) before the caret.
    pub fn delete_backward(&mut self, word: bool) -> bool {
        if !self.has_selection() {
            self.anchor = if word { prev_word(&self.text, self.focus) } else { prev_boundary(&self.text, self.focus) };
        }
        self.delete_selection()
    }

    /// Delete: removes the selection, or the cluster (or the word) after the caret.
    pub fn delete_forward(&mut self, word: bool) -> bool {
        if !self.has_selection() {
            self.anchor = if word { next_word(&self.text, self.focus) } else { next_boundary(&self.text, self.focus) };
        }
        self.delete_selection()
    }

    /// The position after a move to the left. Without `extend`, a selection collapses to its start.
    pub fn left(&self, word: bool, extend: bool) -> usize {
        if self.has_selection() && !extend {
            self.range().0
        } else if word {
            prev_word(&self.text, self.focus)
        } else {
            prev_boundary(&self.text, self.focus)
        }
    }

    /// The position after a move to the right. Without `extend`, a selection collapses to its end.
    pub fn right(&self, word: bool, extend: bool) -> usize {
        if self.has_selection() && !extend {
            self.range().1
        } else if word {
            next_word(&self.text, self.focus)
        } else {
            next_boundary(&self.text, self.focus)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters() {
        assert_eq!(boundaries("ab"), [0, 1, 2]);
        // A letter with a combining mark, two flags, a family emoji, a Hangul syllable of three jamo.
        assert_eq!(boundaries("e\u{301}x"), [0, 3, 4]);
        assert_eq!(boundaries("\u{1F1E8}\u{1F1F3}\u{1F1E9}\u{1F1EA}"), [0, 8, 16]);
        assert_eq!(boundaries("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}a"), [0, 18, 19]);
        assert_eq!(boundaries("\u{1112}\u{1161}\u{11AB}"), [0, 9]);
        assert_eq!(boundaries("a\r\nb\n\nc"), [0, 1, 3, 4, 5, 6, 7]);
        assert_eq!(prev_boundary("e\u{301}x", 3), 0);
        assert_eq!(prev_boundary("中文", 6), 3);
        assert_eq!(prev_boundary("a\n\nb", 2), 1);
        assert_eq!(prev_boundary("a\n\nb", 3), 2);
    }

    #[test]
    fn words() {
        let t = "one  two.three 中文字 x";
        assert_eq!(next_word(t, 0), 3);
        assert_eq!(next_word(t, 3), 8);
        assert_eq!(next_word(t, 8), 9);
        assert_eq!(prev_word(t, 8), 5);
        assert_eq!(prev_word(t, 5), 0);
        assert_eq!(word_range(t, 6), (5, 8));
        assert_eq!(word_range(t, 3), (3, 5));
        assert_eq!(word_range(t, 18), (15, 24));
        assert_eq!(word_range(t, t.len()), (t.len() - 1, t.len()));
    }

    #[test]
    fn insert_obeys_the_maximum_length() {
        let mut b = Buffer::new("abcd".to_string(), 1, 3);
        assert!(b.insert("xyz\n12", false, Some(5)));
        assert_eq!((b.text.as_str(), b.anchor, b.focus), ("axyzd", 4, 4));
        // U+1F600 is two UTF-16 code units: it does not fit into one unit.
        let mut b = Buffer::new("ab".to_string(), 2, 2);
        assert!(!b.insert("\u{1F600}", false, Some(3)));
        assert!(b.insert("a\r\nb\rc", true, None));
        assert_eq!(b.text, "aba\nb\nc");
    }
}
