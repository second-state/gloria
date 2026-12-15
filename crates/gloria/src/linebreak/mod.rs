//! The Unicode Line Breaking Algorithm (UAX 14, Unicode 17.0.0).
//!
//! `entry` gives the Line_Break class of a character after rule LB1, with the other properties that the rules
//! read. `find_breaks` applies the rules LB2 to LB31 to the entries of one text and gives the break opportunity
//! before each character. The tailorable rules have their default behavior.
//!
//! The functions read entries, not characters: the layout changes the entry of a character for the `word-break`
//! and `line-break` properties of CSS before it calls `find_breaks` (`crate::layout::linebreak`).
//!
//! There is no dictionary. The characters of the class SA (Thai, Lao, Khmer, Myanmar) have the class AL or CM
//! (rule LB1), so a run of them has no break opportunity.
//! No function recurses.

mod tables;

pub use tables::UNICODE_VERSION;

/// The Line_Break class of a character after rule LB1. The classes AI, SG, XX, and SA are not here: the table
/// has AL or CM for them. The last five classes are parts of a class of the standard that one rule reads.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Class {
    BK,
    CR,
    LF,
    CM,
    NL,
    WJ,
    ZW,
    GL,
    SP,
    ZWJ,
    B2,
    BA,
    BB,
    HY,
    HH,
    CB,
    CL,
    CP,
    EX,
    IN,
    NS,
    OP,
    QU,
    IS,
    NU,
    PO,
    PR,
    SY,
    AL,
    /// A small kana or a prolonged sound mark. `find_breaks` reads it as NS (rule LB1). CSS reads it as ID for
    /// each `line-break` that is not `strict`.
    CJ,
    EB,
    EM,
    H2,
    H3,
    HL,
    ID,
    JL,
    JV,
    JT,
    RI,
    AK,
    AP,
    AS,
    VF,
    VI,
    /// QU with General_Category Pi (rules LB15a and LB19).
    QUPI,
    /// QU with General_Category Pf (rules LB15b and LB19).
    QUPF,
    /// U+25CC DOTTED CIRCLE: AL, and a base of rule LB28a.
    DC,
    /// ID that is Extended_Pictographic and not assigned (rule LB30b).
    XP,
    /// AL that is Extended_Pictographic and not assigned (rule LB30b).
    XA,
}

use Class::*;

const CLASSES: [Class; 50] = [
    BK, CR, LF, CM, NL, WJ, ZW, GL, SP, ZWJ, B2, BA, BB, HY, HH, CB, CL, CP, EX, IN, NS, OP, QU, IS, NU, PO, PR, SY, AL,
    CJ, EB, EM, H2, H3, HL, ID, JL, JV, JT, RI, AK, AP, AS, VF, VI, QUPI, QUPF, DC, XP, XA,
];

/// The bit of an entry for East_Asian_Width F, W, or H.
const EAST: u8 = 0x80;
/// The bit of an entry for a character of a word of `word-break: keep-all`.
const KEEP: u8 = 0x40;

/// The entry of an East Asian ideograph.
const IDEOGRAPH: u8 = ID as u8 | EAST;

/// The class of a character and the other data that the rules read, in one byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry(u8);

impl Entry {
    pub const fn new(class: Class, east_asian: bool) -> Entry {
        Entry(class as u8 | if east_asian { EAST } else { 0 })
    }

    pub fn class(self) -> Class {
        CLASSES[(self.0 & 0x3F) as usize]
    }

    /// True for East_Asian_Width F, W, or H.
    pub fn east_asian(self) -> bool {
        self.0 & EAST != 0
    }

    /// The entry with another class. The other data stays.
    pub fn with_class(self, class: Class) -> Entry {
        Entry(self.0 & 0xC0 | class as u8)
    }

    /// The entry of a character of a word that does not break (`word-break: keep-all` of CSS): `find_breaks`
    /// gives no break opportunity between two such entries.
    pub fn keep(self) -> Entry {
        Entry(self.0 | KEEP)
    }
}

/// The entry of a character.
#[inline]
pub fn entry(c: char) -> Entry {
    let cp = c as u32;
    if cp < 0x80 {
        return tables::ASCII[cp as usize];
    }
    // CJK Unified Ideographs.
    if (0x4E00..=0x9FFF).contains(&cp) {
        return Entry(IDEOGRAPH);
    }
    entry_from_table(cp)
}

fn entry_from_table(cp: u32) -> Entry {
    let table = tables::ENTRIES;
    match table.binary_search_by(|&(first, last, _)| {
        if last < cp {
            std::cmp::Ordering::Less
        } else if first > cp {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    }) {
        Ok(i) => table[i].2,
        Err(_) => Entry::new(AL, false),
    }
}

/// True for a character with the class PO or PR and East_Asian_Width A, F, or W.
pub fn is_wide_affix(c: char) -> bool {
    tables::WIDE_AFFIXES.binary_search(&(c as u32)).is_ok()
}

/// What is before a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Break {
    /// A line cannot end here.
    No,
    /// A line can end here.
    Allowed,
    /// A line must end here.
    Mandatory,
}

/// A class of the standard: the parts of QU, AL, and ID are their class, and CJ is NS (rule LB1).
fn base(class: Class) -> Class {
    match class {
        QUPI | QUPF => QU,
        DC | XA => AL,
        XP => ID,
        CJ => NS,
        c => c,
    }
}

/// The context that the rules read before a character: the class of the standard, the class of the table, and
/// East_Asian_Width. `None` is the start of the text.
#[derive(Clone, Copy)]
struct Seen {
    class: Class,
    raw: Class,
    east: bool,
}

fn seen(e: Entry) -> Seen {
    let raw = e.class();
    Seen { class: base(raw), raw, east: e.east_asian() }
}

/// True if rule LB9 joins a combining mark to a character of this class.
fn takes_marks(class: Class) -> bool {
    !matches!(class, BK | CR | LF | NL | SP | ZW)
}

/// The next character from `from` that rule LB9 does not join to the character before it. `after` is the class
/// of the character before `from`.
fn next_base(entries: &[Entry], from: usize, after: Class) -> Option<(usize, Seen)> {
    let mut i = from;
    if takes_marks(after) {
        while i < entries.len() && matches!(entries[i].class(), CM | ZWJ) {
            i += 1;
        }
    }
    let e = *entries.get(i)?;
    let mut s = seen(e);
    if matches!(s.class, CM | ZWJ) {
        // Rule LB10.
        s.class = AL;
        s.raw = AL;
    }
    Some((i, s))
}

/// Adds the break opportunity before each character of a text to `out` (rules LB2 to LB31). The first value is
/// `No` (rule LB2). The end of the text is a mandatory break (rule LB3), which is not in the list.
pub fn find_breaks(entries: &[Entry], out: &mut Vec<Break>) {
    out.reserve(entries.len());
    // The character before the position, the one before it, and the last one that is not a space. A character
    // with its combining marks is one character (rule LB9).
    let mut prev: Option<Seen> = None;
    let mut prev2: Option<Seen> = None;
    let mut last: Option<Seen> = None;
    // The class of the table of the character before the position: the rules LB4 to LB9 read it.
    let mut before: Option<Class> = None;
    // Rule LB8: ZW SP* is before the position.
    let mut after_zw = false;
    // Rule LB15a: `last` is an initial quotation mark after the context of the rule.
    let mut opening_quote = false;
    // Rule LB25: 1 after NU (SY | IS)*, 2 after NU (SY | IS)* (CL | CP).
    let mut number = 0u8;
    // Rule LB30a: the number of RI at the end of the text before the position.
    let mut indicators = 0usize;
    // The character before the position is a letter or a digit without a combining mark.
    let mut plain_letter = false;
    // The two characters before the position are such a letter and a space.
    let mut plain_space = false;
    // The character before the position is an East Asian ideograph without a combining mark.
    let mut plain_ideograph = false;

    for (i, &e) in entries.iter().enumerate() {
        let raw = e.class();
        let Some(b) = before else {
            // Rule LB2.
            out.push(Break::No);
            let mut s = seen(e);
            if matches!(raw, CM | ZWJ) {
                s.class = AL;
                s.raw = AL;
            }
            before = Some(raw);
            after_zw = raw == ZW;
            opening_quote = s.raw == QUPI;
            number = u8::from(s.class == NU);
            indicators = usize::from(s.class == RI);
            if raw != SP {
                last = Some(s);
            }
            prev = Some(s);
            continue;
        };
        // The usual cases: a letter or a digit after a letter or a digit (rules LB23, LB25, and LB28), a space
        // after one (rule LB7), and a letter or a digit after that space (rule LB18). No rule before them
        // applies, and the context is simple.
        let plain = e.0 == AL as u8 || e.0 == NU as u8;
        if plain && (plain_letter || plain_space) {
            out.push(if plain_letter { Break::No } else { Break::Allowed });
            let cur = Seen { class: raw, raw, east: false };
            prev2 = prev;
            prev = Some(cur);
            last = Some(cur);
            before = Some(raw);
            number = u8::from(raw == NU);
            plain_letter = true;
            plain_space = false;
            continue;
        }
        if plain_letter && e.0 == SP as u8 {
            out.push(Break::No);
            prev2 = prev;
            prev = Some(Seen { class: SP, raw: SP, east: false });
            before = Some(SP);
            number = 0;
            plain_letter = false;
            plain_space = true;
            continue;
        }
        if plain_ideograph && e.0 == IDEOGRAPH {
            // An ideograph after an ideograph (rule LB31).
            out.push(Break::Allowed);
            prev2 = prev;
            continue;
        }
        plain_space = false;
        plain_letter = false;
        plain_ideograph = false;
        before = Some(raw);
        // Rules LB4 and LB5.
        let mandatory = matches!(b, BK | LF | NL) || (b == CR && raw != LF);
        // Rule LB9: the mark joins the character before it, and the context does not change.
        if !mandatory && matches!(raw, CM | ZWJ) && takes_marks(b) {
            out.push(Break::No);
            continue;
        }
        let mut cur = seen(e);
        if matches!(raw, CM | ZWJ) {
            // Rule LB10.
            cur.class = AL;
            cur.raw = AL;
        }
        let c = cur.class;
        let p = prev.map(|s| s.class);
        let answer = if mandatory {
            Break::Mandatory
        } else if matches!(raw, BK | CR | LF | NL | SP | ZW) {
            // Rules LB6 and LB7.
            Break::No
        } else if after_zw {
            // Rule LB8.
            Break::Allowed
        } else if b == ZWJ {
            // Rule LB8a.
            Break::No
        } else if pair(entries, i, cur, prev, prev2, last, opening_quote, number, indicators) {
            // Not between two characters of a word of `word-break: keep-all`.
            if entries[i - 1].0 & e.0 & KEEP != 0 {
                Break::No
            } else {
                Break::Allowed
            }
        } else {
            Break::No
        };
        out.push(answer);

        // The context of the next position.
        if raw == ZW {
            after_zw = true;
        } else if raw != SP {
            after_zw = false;
        }
        number = match (number, c) {
            (_, NU) => 1,
            (1, SY | IS) => 1,
            (1, CL | CP) => 2,
            _ => 0,
        };
        indicators = if c == RI { indicators + 1 } else { 0 };
        if raw != SP {
            opening_quote = cur.raw == QUPI && matches!(p, None | Some(BK | CR | LF | NL | OP | QU | GL | SP | ZW));
            last = Some(cur);
        }
        prev2 = prev;
        prev = Some(cur);
        plain_letter = plain;
        plain_ideograph = e.0 == IDEOGRAPH;
    }
}

/// The rules LB11 to LB31 for the position before the character `i`: true if a line can break there.
/// `cur` is the character, `prev` the character before it, `prev2` the character before that one, and `last`
/// the last character before the position that is not a space.
#[allow(clippy::too_many_arguments)]
fn pair(
    entries: &[Entry],
    i: usize,
    cur: Seen,
    prev: Option<Seen>,
    prev2: Option<Seen>,
    last: Option<Seen>,
    opening_quote: bool,
    number: u8,
    indicators: usize,
) -> bool {
    let c = cur.class;
    let Some(prev) = prev else { return false };
    let p = prev.class;
    let pp = prev2.map(|s| s.class);
    let l = last.map(|s| s.class);
    let alpha = |x: Class| matches!(x, AL | HL);
    // The characters after this one: only some rules read them.
    let next = || next_base(entries, i + 1, c);

    // Rule LB11.
    if c == WJ || p == WJ {
        return false;
    }
    // Rule LB12.
    if p == GL {
        return false;
    }
    // Rule LB12a.
    if c == GL && !matches!(p, SP | BA | HY | HH) {
        return false;
    }
    // Rule LB13.
    if matches!(c, EX | CL | CP | SY) {
        return false;
    }
    // Rule LB14.
    if l == Some(OP) {
        return false;
    }
    // Rule LB15a.
    if opening_quote {
        return false;
    }
    // Rule LB15b.
    if cur.raw == QUPF {
        match next() {
            None => return false,
            Some((_, n)) if matches!(n.class, SP | GL | WJ | CL | QU | CP | EX | IS | SY | BK | CR | LF | NL | ZW) => return false,
            _ => {}
        }
    }
    if c == IS {
        // Rule LB15c.
        if p == SP && next().is_some_and(|(_, n)| n.class == NU) {
            return true;
        }
        // Rule LB15d.
        return false;
    }
    // Rule LB16.
    if matches!(l, Some(CL | CP)) && c == NS {
        return false;
    }
    // Rule LB17.
    if l == Some(B2) && c == B2 {
        return false;
    }
    // Rule LB18.
    if p == SP {
        return true;
    }
    // Rule LB19.
    if c == QU && cur.raw != QUPI {
        return false;
    }
    if p == QU && prev.raw != QUPF {
        return false;
    }
    // Rule LB19a.
    if c == QU && (!prev.east || next().is_none_or(|(_, n)| !n.east)) {
        return false;
    }
    if p == QU && (!cur.east || prev2.is_none_or(|s| !s.east)) {
        return false;
    }
    // Rule LB20.
    if c == CB || p == CB {
        return true;
    }
    // Rule LB20a.
    if matches!(p, HY | HH) && alpha(c) && matches!(pp, None | Some(BK | CR | LF | NL | SP | ZW | CB | GL)) {
        return false;
    }
    // Rule LB21.
    if matches!(c, BA | HH | HY | NS) || p == BB {
        return false;
    }
    // Rule LB21a.
    if pp == Some(HL) && matches!(p, HY | HH) && c != HL {
        return false;
    }
    // Rule LB21b.
    if p == SY && c == HL {
        return false;
    }
    // Rule LB22.
    if c == IN {
        return false;
    }
    // Rule LB23.
    if (alpha(p) && c == NU) || (p == NU && alpha(c)) {
        return false;
    }
    // Rule LB23a.
    if (p == PR && matches!(c, ID | EB | EM)) || (matches!(p, ID | EB | EM) && c == PO) {
        return false;
    }
    // Rule LB24.
    if (matches!(p, PR | PO) && alpha(c)) || (alpha(p) && matches!(c, PR | PO)) {
        return false;
    }
    // Rule LB25.
    if number != 0 && matches!(c, PO | PR) {
        return false;
    }
    if matches!(p, PO | PR) && c == OP {
        if let Some((at, n)) = next() {
            if n.class == NU || (n.class == IS && next_base(entries, at + 1, IS).is_some_and(|(_, m)| m.class == NU)) {
                return false;
            }
        }
    }
    if c == NU && (matches!(p, PO | PR | HY | IS) || number == 1) {
        return false;
    }
    // Rule LB26.
    if (p == JL && matches!(c, JL | JV | H2 | H3)) || (matches!(p, JV | H2) && matches!(c, JV | JT)) || (matches!(p, JT | H3) && c == JT) {
        return false;
    }
    // Rule LB27.
    if (matches!(p, JL | JV | JT | H2 | H3) && c == PO) || (p == PR && matches!(c, JL | JV | JT | H2 | H3)) {
        return false;
    }
    // Rule LB28.
    if alpha(p) && alpha(c) {
        return false;
    }
    // Rule LB28a.
    let aksara = |s: Seen| matches!(s.raw, AK | DC | AS);
    if p == AP && aksara(cur) {
        return false;
    }
    if aksara(prev) && matches!(c, VF | VI) {
        return false;
    }
    if prev2.is_some_and(aksara) && p == VI && matches!(cur.raw, AK | DC) {
        return false;
    }
    if aksara(prev) && aksara(cur) && next().is_some_and(|(_, n)| n.class == VF) {
        return false;
    }
    // Rule LB29.
    if p == IS && alpha(c) {
        return false;
    }
    // Rule LB30.
    if matches!(p, AL | HL | NU) && c == OP && !cur.east {
        return false;
    }
    if p == CP && !prev.east && matches!(c, AL | HL | NU) {
        return false;
    }
    // Rule LB30a.
    if p == RI && c == RI && indicators % 2 == 1 {
        return false;
    }
    // Rule LB30b.
    if (p == EB || matches!(prev.raw, XP | XA)) && c == EM {
        return false;
    }
    // Rule LB31.
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with `|` at each break opportunity and `!` at each mandatory break.
    fn marked(text: &str) -> String {
        let entries: Vec<Entry> = text.chars().map(entry).collect();
        let mut breaks = Vec::new();
        find_breaks(&entries, &mut breaks);
        let mut out = String::new();
        for (c, b) in text.chars().zip(breaks) {
            match b {
                Break::No => {}
                Break::Allowed => out.push('|'),
                Break::Mandatory => out.push('!'),
            }
            out.push(c);
        }
        out
    }

    #[test]
    fn classes_of_the_table() {
        assert_eq!(entry('a').class(), AL);
        assert_eq!(entry(' ').class(), SP);
        assert_eq!(entry('\u{00A0}').class(), GL);
        assert_eq!(entry('\u{00AD}').class(), BA);
        assert_eq!(entry('\u{2010}').class(), HH);
        assert_eq!(entry('\u{200B}').class(), ZW);
        assert_eq!(entry('\u{201C}').class(), QUPI);
        assert_eq!(entry('\u{201D}').class(), QUPF);
        assert_eq!(entry('\u{25CC}').class(), DC);
        assert_eq!(entry('\u{3041}').class(), CJ);
        assert_eq!(entry('中'), Entry::new(ID, true));
        for c in ['\u{4E00}', '中', '\u{9FFF}'] {
            assert_eq!(entry(c), entry_from_table(c as u32));
        }
        // Rule LB1: Thai letters are AL and Thai marks are CM; an unassigned code point is AL.
        assert_eq!(entry('\u{0E01}').class(), AL);
        assert_eq!(entry('\u{0E31}').class(), CM);
        assert_eq!(entry('\u{0378}').class(), AL);
        // An unassigned code point of a pictographic block.
        assert_eq!(entry('\u{1FAFF}').class(), XP);
        assert_eq!(entry('\u{1F8FF}').class(), XA);
        assert!(is_wide_affix('°') && is_wide_affix('￥') && !is_wide_affix('%'));
    }

    #[test]
    fn words_and_spaces() {
        assert_eq!(marked("a big dog"), "a |big |dog");
        assert_eq!(marked("a  b"), "a  |b");
        assert_eq!(marked("a\u{00A0}b c"), "a\u{00A0}b |c");
        assert_eq!(marked("a\u{200B}b"), "a\u{200B}|b");
        assert_eq!(marked("a\u{2060}b"), "a\u{2060}b");
        assert_eq!(marked("a\nb\r\nc"), "a\n!b\r\n!c");
    }

    #[test]
    fn punctuation() {
        assert_eq!(marked("well-known a/b 1-2 -x"), "well-|known |a/|b |1-2 |-x");
        assert_eq!(marked("(a) [b], c! d?"), "(a) |[b], |c! |d?");
        assert_eq!(marked("a (b"), "a |(b");
        assert_eq!(marked("f(x) a ) b"), "f(x) |a ) |b");
        assert_eq!(marked("say \u{201C}hi\u{201D} now"), "say |\u{201C}hi\u{201D} |now");
        assert_eq!(marked("a\u{2014}b"), "a|\u{2014}|b");
        assert_eq!(marked("soft\u{00AD}hyphen"), "soft\u{00AD}|hyphen");
        assert_eq!(marked("http://a.org/b?c=d"), "http://|a.org/|b?|c=d");
    }

    #[test]
    fn numbers() {
        assert_eq!(marked("$1,234.56 100% 3.14"), "$1,234.56 |100% |3.14");
        assert_eq!(marked("$(12.35) 2,1234"), "$(12.35) |2,1234");
        assert_eq!(marked("a .5 b"), "a |.5 |b");
    }

    #[test]
    fn east_asian_text() {
        assert_eq!(marked("你好，世界。"), "你|好，|世|界。");
        assert_eq!(marked("「你」a"), "「你」|a");
        assert_eq!(marked("中文abc中文"), "中|文|abc|中|文");
        // A small kana is NS without a tailoring.
        assert_eq!(marked("きゃく"), "きゃ|く");
        // Hangul: the jamo of a syllable stay together, and syllables break.
        assert_eq!(marked("한국"), "한|국");
        assert_eq!(marked("\u{1100}\u{1161}\u{11A8}"), "\u{1100}\u{1161}\u{11A8}");
        // Rule LB19a: a quotation mark breaks from East Asian text on its two sides only.
        assert_eq!(marked("中\u{201C}文\u{201D}中"), "中|\u{201C}文\u{201D}|中");
        assert_eq!(marked("a\u{201C}文"), "a\u{201C}文");
    }

    #[test]
    fn marks_emoji_and_indicators() {
        assert_eq!(marked("a\u{0301}b c\u{0301}"), "a\u{0301}b |c\u{0301}");
        // A mark after a space is AL (rule LB10).
        assert_eq!(marked("a \u{0301}b"), "a |\u{0301}b");
        assert_eq!(marked("👍🏽👍"), "👍🏽|👍");
        assert_eq!(marked("👨\u{200D}👩\u{200D}👧中"), "👨\u{200D}👩\u{200D}👧|中");
        assert_eq!(marked("🇩🇪🇫🇷🇯🇵"), "🇩🇪|🇫🇷|🇯🇵");
    }

    #[test]
    fn aksara_clusters() {
        // Balinese: a consonant, the virama, a consonant (rule LB28a).
        assert_eq!(marked("\u{1B13}\u{1B44}\u{1B13}\u{1B13}"), "\u{1B13}\u{1B44}\u{1B13}|\u{1B13}");
        // The dotted circle is a base.
        assert_eq!(marked("\u{25CC}\u{1B44}\u{1B13}"), "\u{25CC}\u{1B44}\u{1B13}");
    }

    #[test]
    fn south_east_asian_text_has_no_dictionary() {
        assert_eq!(marked("ภาษาไทย ภาษา"), "ภาษาไทย |ภาษา");
    }

    #[test]
    fn keep_all_entries() {
        let entries: Vec<Entry> = "中文a".chars().map(|c| entry(c).keep()).collect();
        let mut breaks = Vec::new();
        find_breaks(&entries, &mut breaks);
        assert_eq!(breaks, [Break::No, Break::No, Break::No]);
    }
}
