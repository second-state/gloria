//! The calculated order: the order of a host without collation data.
//!
//! It has three levels, as the Unicode Collation Algorithm (UCA) has:
//! - Primary: the base characters. White space is before punctuation, punctuation is before symbols, symbols are
//!   before digits, and digits are before letters. Letters compare without case and without accents.
//! - Secondary: the accents (the combining marks after the canonical decomposition).
//! - Tertiary: the case. Lower case is before upper case.
//!
//! It is not the order of UCA and CLDR:
//! - Within one group, the primary order is the order of the code points of the lower case letters. A small table gives
//!   the letters `ß æ œ ø ł đ ħ ı` their base letters. Katakana compares as hiragana.
//! - A digit of each script has its number value. Other numeric characters are symbols or letters.
//! - There are no contractions and no tailorings.
//! - `ignorePunctuation` ignores white space and punctuation completely.
//! - `caseFirst: "lower"` is the same as `"false"`.

use std::cmp::Ordering;

use crate::normalize::{ccc, normalize, Form};
use crate::regexp::has_property;

// The groups of the primary level. The group is in the top byte of a primary weight.
const SPACE: u32 = 1 << 24;
const PUNCTUATION: u32 = 2 << 24;
const SYMBOL: u32 = 3 << 24;
const DIGIT: u32 = 4 << 24;
const LETTER: u32 = 5 << 24;

// Secondary weights. A mark has a weight that is larger than all of them.
const COMMON: u32 = 0x20;
const VARIANT: u32 = 0x30;
const MARK: u32 = 0x100;

/// Letters without a decomposition that sort as base letters with a secondary difference.
const BASE_LETTERS: [(u32, &str); 8] = [(0xDF, "ss"), (0xE6, "ae"), (0xF8, "o"), (0x111, "d"), (0x127, "h"), (0x131, "i"), (0x142, "l"), (0x153, "oe")];

/// The three levels of the sort key of a string.
#[derive(Default)]
struct Key {
    primary: Vec<u32>,
    secondary: Vec<u32>,
    tertiary: Vec<u8>,
}

/// The number value of a decimal digit of a script. Each range of the category Nd is a list of sets of ten digits.
pub(super) fn digit_value(c: u32) -> Option<u32> {
    if c < 0x80 {
        return (0x30..0x3A).contains(&c).then(|| c - 0x30);
    }
    if !has_property("Nd", c) {
        return None;
    }
    let mut start = c;
    while start > 0 && has_property("Nd", start - 1) {
        start -= 1;
    }
    Some((c - start) % 10)
}

fn lower(c: u32) -> u32 {
    match char::from_u32(c) {
        Some(ch) => {
            let mut it = crate::unicode::lowercase(ch);
            match (it.next(), it.next()) {
                (Some(l), None) => l as u32,
                _ => c,
            }
        }
        None => c,
    }
}

/// The settings of the calculated order.
pub(super) struct Simple {
    /// An index into `SENSITIVITIES`.
    pub sensitivity: u8,
    pub ignore_punctuation: bool,
    pub numeric: bool,
    pub upper_first: bool,
}

impl Simple {
    /// Add the weights of one code point of NFD text. A digit goes to `digits` when the numeric order is on.
    fn push(&self, key: &mut Key, c: u32) {
        if c < 0x80 {
            // The fast path for ASCII.
            let b = c as u8;
            if b.is_ascii_alphabetic() {
                key.primary.push(LETTER | b.to_ascii_lowercase() as u32);
                key.secondary.push(COMMON);
                key.tertiary.push(b.is_ascii_uppercase() as u8);
            } else if b.is_ascii_digit() {
                self.plain(key, DIGIT | (c - 0x30));
            } else if b == b' ' || (9..=13).contains(&b) {
                self.variable(key, SPACE | c);
            } else if b.is_ascii_punctuation() && !matches!(b, b'$' | b'+' | b'<' | b'=' | b'>' | b'^' | b'`' | b'|' | b'~') {
                self.variable(key, PUNCTUATION | c);
            } else if b.is_ascii_punctuation() {
                self.plain(key, SYMBOL | c);
            }
            // Other control characters have no weight.
            return;
        }
        if ccc(c) != 0 || has_property("M", c) {
            key.secondary.push(MARK + c);
            return;
        }
        if has_property("Cc", c) || has_property("Cf", c) || (0xD800..0xE000).contains(&c) {
            if c == 0x85 {
                self.variable(key, SPACE | c);
            }
            return;
        }
        if let Some(v) = digit_value(c) {
            return self.plain(key, DIGIT | v);
        }
        if char::from_u32(c).is_some_and(crate::unicode::is_white_space) {
            return self.variable(key, SPACE | c);
        }
        if has_property("P", c) {
            return self.variable(key, PUNCTUATION | c);
        }
        if has_property("S", c) {
            return self.plain(key, SYMBOL | c);
        }
        let folded = lower(c);
        let upper = folded != c || has_property("Lu", c);
        if let Some((_, base)) = BASE_LETTERS.iter().find(|(l, _)| *l == folded) {
            for b in base.bytes() {
                key.primary.push(LETTER | b as u32);
                key.secondary.push(COMMON);
                key.tertiary.push(upper as u8);
            }
            key.secondary.push(VARIANT);
            return;
        }
        // Katakana sorts as hiragana, with a tertiary difference.
        if (0x30A1..=0x30F6).contains(&folded) {
            key.primary.push(LETTER | (folded - 0x60));
            key.secondary.push(COMMON);
            key.tertiary.push(1);
            return;
        }
        key.primary.push(LETTER | folded);
        key.secondary.push(COMMON);
        key.tertiary.push(upper as u8);
    }

    fn plain(&self, key: &mut Key, primary: u32) {
        key.primary.push(primary);
        key.secondary.push(COMMON);
        key.tertiary.push(0);
    }

    /// White space and punctuation: no weight when `ignorePunctuation` is on.
    fn variable(&self, key: &mut Key, primary: u32) {
        if !self.ignore_punctuation {
            self.plain(key, primary);
        }
    }

    fn key(&self, text: &[u16]) -> Key {
        let nfd = normalize(text, Form::Nfd);
        let cps = crate::builtins::intl::casing::code_points(&nfd);
        let mut key = Key::default();
        let mut i = 0;
        while i < cps.len() {
            // A sequence of digits is one number when the numeric order is on: the count of the digits, then the digits.
            if self.numeric && digit_value(cps[i]).is_some() {
                let mut digits = Vec::new();
                while let Some(v) = cps.get(i).and_then(|c| digit_value(*c)) {
                    digits.push(v);
                    i += 1;
                }
                let zeros = digits.iter().take_while(|d| **d == 0).count().min(digits.len() - 1);
                let digits = &digits[zeros..];
                self.plain(&mut key, DIGIT | (0x100 + digits.len().min(0xFF_FF00) as u32));
                for d in digits {
                    self.plain(&mut key, DIGIT | d);
                }
                continue;
            }
            self.push(&mut key, cps[i]);
            i += 1;
        }
        key
    }

    pub(super) fn compare(&self, a: &[u16], b: &[u16]) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        let (ka, kb) = (self.key(a), self.key(b));
        let mut order = ka.primary.cmp(&kb.primary);
        if order == Ordering::Equal && matches!(self.sensitivity, 1 | 3) {
            order = ka.secondary.cmp(&kb.secondary);
        }
        if order == Ordering::Equal && matches!(self.sensitivity, 2 | 3) {
            order = ka.tertiary.cmp(&kb.tertiary);
            if self.upper_first {
                order = order.reverse();
            }
        }
        order
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmp(c: &Simple, a: &str, b: &str) -> i32 {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        c.compare(&u(a), &u(b)) as i32
    }

    #[test]
    fn levels() {
        let variant = Simple { sensitivity: 3, ignore_punctuation: false, numeric: false, upper_first: false };
        assert_eq!(cmp(&variant, "a", "B"), -1);
        assert_eq!(cmp(&variant, "a", "A"), -1);
        assert_eq!(cmp(&variant, "A", "b"), -1);
        assert_eq!(cmp(&variant, "a", "\u{e1}"), -1);
        assert_eq!(cmp(&variant, "\u{e1}", "b"), -1);
        assert_eq!(cmp(&variant, "o\u{308}", "\u{f6}"), 0);
        assert_eq!(cmp(&variant, "", " "), -1);
        assert_eq!(cmp(&variant, " ", "*"), -1);
        assert_eq!(cmp(&variant, "*", "1"), -1);
        assert_eq!(cmp(&variant, "9", "a"), -1);
        let base = Simple { sensitivity: 0, ignore_punctuation: false, numeric: false, upper_first: false };
        assert_eq!(cmp(&base, "Aa", "\u{e1}\u{c1}"), 0);
        let case = Simple { sensitivity: 2, ignore_punctuation: false, numeric: false, upper_first: false };
        assert_eq!(cmp(&case, "Aa", "A\u{e3}"), 0);
        assert_eq!(cmp(&case, "Aa", "aA"), 1);
        let upper = Simple { sensitivity: 3, ignore_punctuation: false, numeric: false, upper_first: true };
        assert_eq!(cmp(&upper, "a", "A"), 1);
    }

    #[test]
    fn numeric_and_punctuation() {
        let numeric = Simple { sensitivity: 3, ignore_punctuation: false, numeric: true, upper_first: false };
        assert_eq!(cmp(&numeric, "a2", "a10"), -1);
        assert_eq!(cmp(&numeric, "a02", "a2"), 0);
        assert_eq!(cmp(&numeric, "a10", "a9b"), 1);
        let plain = Simple { sensitivity: 3, ignore_punctuation: false, numeric: false, upper_first: false };
        assert_eq!(cmp(&plain, "a2", "a10"), 1);
        let ignore = Simple { sensitivity: 3, ignore_punctuation: true, numeric: false, upper_first: false };
        assert_eq!(cmp(&ignore, "a-b", "ab"), 0);
        assert_eq!(cmp(&ignore, "", " *"), 0);
    }
}
