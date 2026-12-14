//! `Intl.Segmenter`: grapheme clusters, words, and sentences by the default rules of UAX 29.
//!
//! The property tables are in `segment_tables.rs`. They are Unicode properties, not locale data: the host gives nothing.
//!
//! Limits:
//! - The rules are the same for all locales. The locale tailorings of CLDR are not implemented
//!   (for example the sentence break suppressions for abbreviations).
//! - There is no dictionary. Text in a script that writes words without spaces (Chinese, Japanese, Thai, Khmer, Lao)
//!   breaks by the default rules: each ideograph, kana sequence, or letter with its marks is one word segment.
//! - `isWordLike` is true when a segment has a letter, a digit, or an ideograph.

use std::rc::Rc;

use super::segment_tables::*;
use super::*;

const PROTO: &str = "IntlSegmenterPrototype";
const SEGMENTS_PROTO: &str = "IntlSegmentsPrototype";
const ITERATOR_PROTO: &str = "IntlSegmentIteratorPrototype";

const GRANULARITIES: [&str; 3] = ["grapheme", "word", "sentence"];

/// The internal slots of an `Intl.Segmenter` object.
#[derive(Clone, Default)]
pub struct Segmenter {
    locale: String,
    /// An index into `GRANULARITIES`.
    granularity: u8,
}

/// The internal slots of a %Segments% object or a %SegmentIterator% object. The string is `IntlObject::values[0]`.
#[derive(Clone)]
pub struct Segments {
    granularity: u8,
    /// The boundaries as code unit indexes, sorted. The first is 0 and the last is the length of the string.
    /// An empty string has only the boundary 0.
    breaks: Rc<[u32]>,
    /// For each segment of the word granularity: is it word-like.
    word_like: Rc<[bool]>,
    /// The index of the next segment of an iterator.
    position: usize,
    iterator: bool,
}

fn class(table: &[(u32, u32, u8)], c: u32) -> u8 {
    let found = table.binary_search_by(|&(lo, hi, _)| {
        if c < lo {
            std::cmp::Ordering::Greater
        } else if c > hi {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    });
    found.map_or(0, |i| table[i].2)
}

// ---- Grapheme clusters (UAX 29, section 3.1.1) ----

mod gcb {
    pub const CR: u8 = 1;
    pub const LF: u8 = 2;
    pub const CONTROL: u8 = 3;
    pub const EXTEND: u8 = 4;
    pub const ZWJ: u8 = 5;
    pub const RI: u8 = 6;
    pub const PREPEND: u8 = 7;
    pub const SPACING_MARK: u8 = 8;
    pub const L: u8 = 9;
    pub const V: u8 = 10;
    pub const T: u8 = 11;
    pub const LV: u8 = 12;
    pub const LVT: u8 = 13;
}

fn grapheme_class(c: u32) -> u8 {
    // The table does not have the Hangul syllables.
    if (0xAC00..0xD7A4).contains(&c) {
        return if (c - 0xAC00).is_multiple_of(28) { gcb::LV } else { gcb::LVT };
    }
    class(&GRAPHEME, c)
}

/// For each code point after the first: is there a boundary before it.
fn grapheme_breaks(cps: &[u32]) -> Vec<bool> {
    use gcb::*;
    let mut out = Vec::with_capacity(cps.len());
    // The state of the text before the boundary: the count of regional indicators, the state of the emoji
    // sequence (1: pictograph and extenders, 2: the same and a ZWJ), and the state of the Indic conjunct
    // (1: consonant, 2: consonant and a linker).
    let (mut ri, mut pict, mut conjunct) = (0usize, 0u8, 0u8);
    for i in 1..cps.len() {
        let (p, c) = (cps[i - 1], cps[i]);
        let (a, b) = (grapheme_class(p), grapheme_class(c));
        pict = match (class(&EXTENDED_PICTOGRAPHIC, p) == 1, pict, a) {
            (true, _, _) => 1,
            (_, 1, EXTEND) => 1,
            (_, 1, ZWJ) => 2,
            _ => 0,
        };
        conjunct = match (class(&INCB, p), conjunct) {
            (1, _) => 1,
            (3, 1 | 2) => 2,
            (2, s @ (1 | 2)) => s,
            _ => 0,
        };
        ri = if a == RI { ri + 1 } else { 0 };
        let no_break = (a == CR && b == LF)
            || (!matches!(a, CONTROL | CR | LF)
                && !matches!(b, CONTROL | CR | LF)
                && ((a == L && matches!(b, L | V | LV | LVT))
                    || (matches!(a, LV | V) && matches!(b, V | T))
                    || (matches!(a, LVT | T) && b == T)
                    || matches!(b, EXTEND | ZWJ | SPACING_MARK)
                    || a == PREPEND
                    || (conjunct == 2 && class(&INCB, c) == 1)
                    || (pict == 2 && class(&EXTENDED_PICTOGRAPHIC, c) == 1)
                    || (a == RI && b == RI && ri % 2 == 1)));
        out.push(!no_break);
    }
    out
}

// ---- Words (UAX 29, section 4.1.1) ----

mod wb {
    pub const CR: u8 = 1;
    pub const LF: u8 = 2;
    pub const NEWLINE: u8 = 3;
    pub const EXTEND: u8 = 4;
    pub const ZWJ: u8 = 5;
    pub const RI: u8 = 6;
    pub const FORMAT: u8 = 7;
    pub const KATAKANA: u8 = 8;
    pub const HEBREW_LETTER: u8 = 9;
    pub const ALETTER: u8 = 10;
    pub const SINGLE_QUOTE: u8 = 11;
    pub const DOUBLE_QUOTE: u8 = 12;
    pub const MID_NUM_LET: u8 = 13;
    pub const MID_LETTER: u8 = 14;
    pub const MID_NUM: u8 = 15;
    pub const NUMERIC: u8 = 16;
    pub const EXTEND_NUM_LET: u8 = 17;
    pub const WSEG_SPACE: u8 = 18;
}

/// The code points that the rules see, after the rule "ignore Extend, Format, and ZWJ after a character":
/// the index of each such code point and its class.
fn significant(classes: &[u8], ignored: impl Fn(u8) -> bool, stop: impl Fn(u8) -> bool) -> Vec<(usize, u8)> {
    let mut out: Vec<(usize, u8)> = Vec::new();
    for (i, &c) in classes.iter().enumerate() {
        // An ignored character at the start of the text, or after a line break, is a character of its own.
        if ignored(c) && out.last().is_some_and(|&(_, prev)| !stop(prev)) {
            continue;
        }
        out.push((i, c));
    }
    out
}

fn word_breaks(cps: &[u32]) -> Vec<bool> {
    use wb::*;
    let classes: Vec<u8> = cps.iter().map(|&c| class(&WORD, c)).collect();
    let mut out = vec![false; cps.len().saturating_sub(1)];
    let sig = significant(&classes, |c| matches!(c, EXTEND | FORMAT | ZWJ), |c| matches!(c, CR | LF | NEWLINE));
    let at = |k: isize| if k >= 0 { sig.get(k as usize).map_or(0, |s| s.1) } else { 0 };
    let ah = |c: u8| matches!(c, ALETTER | HEBREW_LETTER);
    let mid_letter = |c: u8| matches!(c, MID_LETTER | MID_NUM_LET | SINGLE_QUOTE);
    let mid_num = |c: u8| matches!(c, MID_NUM | MID_NUM_LET | SINGLE_QUOTE);
    let mut ri = 0usize;
    for (k, &(i, b)) in sig.iter().enumerate().skip(1) {
        let k = k as isize;
        let a = at(k - 1);
        let (before, after) = (at(k - 2), at(k + 1));
        ri = if a == RI { ri + 1 } else { 0 };
        let newline = |c: u8| matches!(c, CR | LF | NEWLINE);
        let no_break = if a == CR && b == LF {
            true
        } else if newline(a) || newline(b) {
            false
        } else {
            // WB3c and WB3d look at the characters next to the boundary, before the "ignore" rule.
            (classes[i - 1] == ZWJ && class(&EXTENDED_PICTOGRAPHIC, cps[i]) == 1)
                || (classes[i - 1] == WSEG_SPACE && b == WSEG_SPACE)
                || (ah(a) && ah(b))
                || (ah(a) && mid_letter(b) && ah(after))
                || (ah(before) && mid_letter(a) && ah(b))
                || (a == HEBREW_LETTER && b == SINGLE_QUOTE)
                || (a == HEBREW_LETTER && b == DOUBLE_QUOTE && after == HEBREW_LETTER)
                || (before == HEBREW_LETTER && a == DOUBLE_QUOTE && b == HEBREW_LETTER)
                || (a == NUMERIC && b == NUMERIC)
                || (ah(a) && b == NUMERIC)
                || (a == NUMERIC && ah(b))
                || (before == NUMERIC && mid_num(a) && b == NUMERIC)
                || (a == NUMERIC && mid_num(b) && after == NUMERIC)
                || (a == KATAKANA && b == KATAKANA)
                || ((ah(a) || matches!(a, NUMERIC | KATAKANA | EXTEND_NUM_LET)) && b == EXTEND_NUM_LET)
                || (a == EXTEND_NUM_LET && (ah(b) || matches!(b, NUMERIC | KATAKANA)))
                || (a == RI && b == RI && ri % 2 == 1)
        };
        out[i - 1] = !no_break;
    }
    out
}

/// A segment is word-like when it has a letter, a digit, or an ideograph.
fn is_word_like(cps: &[u32]) -> bool {
    use wb::*;
    cps.iter().any(|&c| matches!(class(&WORD, c), ALETTER | HEBREW_LETTER | NUMERIC | KATAKANA) || char::from_u32(c).is_some_and(crate::unicode::is_alphanumeric))
}

// ---- Sentences (UAX 29, section 5.1) ----

mod sb {
    pub const CR: u8 = 1;
    pub const LF: u8 = 2;
    pub const EXTEND: u8 = 3;
    pub const SEP: u8 = 4;
    pub const FORMAT: u8 = 5;
    pub const SP: u8 = 6;
    pub const LOWER: u8 = 7;
    pub const UPPER: u8 = 8;
    pub const OLETTER: u8 = 9;
    pub const NUMERIC: u8 = 10;
    pub const ATERM: u8 = 11;
    pub const SCONTINUE: u8 = 12;
    pub const STERM: u8 = 13;
    pub const CLOSE: u8 = 14;
}

fn sentence_breaks(cps: &[u32]) -> Vec<bool> {
    use sb::*;
    let classes: Vec<u8> = cps.iter().map(|&c| class(&SENTENCE, c)).collect();
    let mut out = vec![false; cps.len().saturating_sub(1)];
    let para = |c: u8| matches!(c, SEP | CR | LF);
    let sig = significant(&classes, |c| matches!(c, EXTEND | FORMAT), para);
    let term = |c: u8| matches!(c, STERM | ATERM);
    for k in 1..sig.len() {
        let (i, b) = sig[k];
        let a = sig[k - 1].1;
        let before = if k >= 2 { sig[k - 2].1 } else { 0 };
        let is_break = if para(a) {
            !(a == CR && b == LF)
        } else if (a == ATERM && b == NUMERIC) || (a == ATERM && matches!(before, UPPER | LOWER) && b == UPPER) {
            false
        } else {
            // Look back for: a terminator, then Close characters, then spaces.
            let mut j = k;
            let mut spaces = false;
            while j > 0 && sig[j - 1].1 == SP {
                j -= 1;
                spaces = true;
            }
            while j > 0 && sig[j - 1].1 == CLOSE {
                j -= 1;
            }
            match (j > 0).then(|| sig[j - 1].1).filter(|c| term(*c)) {
                None => false,
                Some(t) => {
                    // SB8: a lower case letter comes before the next letter or terminator.
                    let lower_follows = t == ATERM && sig[k..].iter().map(|s| s.1).find(|c| matches!(*c, OLETTER | UPPER | LOWER) || para(*c) || term(*c)) == Some(LOWER);
                    let no_break = lower_follows || matches!(b, SCONTINUE) || term(b) || (!spaces && b == CLOSE) || b == SP || para(b);
                    !no_break
                }
            }
        };
        out[i - 1] = is_break;
    }
    out
}

/// The boundaries of a string as code unit indexes, and the word-like flag of each segment.
fn boundaries(text: &[u16], granularity: u8) -> (Vec<u32>, Vec<bool>) {
    let cps = super::casing::code_points(text);
    let flags = match granularity {
        0 => grapheme_breaks(&cps),
        1 => word_breaks(&cps),
        _ => sentence_breaks(&cps),
    };
    let mut breaks = vec![0u32];
    let mut word_like = Vec::new();
    let mut unit = 0u32;
    let mut start = 0;
    for (i, &c) in cps.iter().enumerate() {
        unit += if c >= 0x10000 { 2 } else { 1 };
        if i + 1 == cps.len() || flags[i] {
            breaks.push(unit);
            if granularity == 1 {
                word_like.push(is_word_like(&cps[start..=i]));
            }
            start = i + 1;
        }
    }
    (breaks, word_like)
}

// ---- The objects ----

fn segmenter_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.Segmenter must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::Segmenter(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = options_object(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let r = resolve_locale(vm, &requested, &[], &[], &|_, _, _| Vec::new());
    let granularity = string_option(vm, options, "granularity", &GRANULARITIES)?;
    let granularity = granularity.and_then(|g| GRANULARITIES.iter().position(|x| *x == g)).unwrap_or(0) as u8;
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::Segmenter(Box::new(Segmenter { locale: r.locale, granularity }));
    }
    Ok(obj)
}

fn this_segmenter(vm: &mut Vm, this: Value, method: &str) -> JsResult<Segmenter> {
    match intl_data(vm, this) {
        Some(IntlData::Segmenter(s)) => Ok((**s).clone()),
        _ => vm.type_err(&format!("Intl.Segmenter.prototype.{method} called on an object that is not an Intl.Segmenter")),
    }
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_segmenter(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &s.locale);
    set_str(vm, o, "granularity", GRANULARITIES[s.granularity as usize]);
    Ok(Value::obj(o))
}

fn new_segments(vm: &mut Vm, proto: &'static str, data: Segments, string: Value) -> Value {
    let p = vm.realm.intrinsics[proto];
    let kind = ObjectKind::Intl(Box::new(IntlObject { data: IntlData::Segments(Box::new(data)), values: vec![string] }));
    Value::obj(vm.heap.alloc_object(Value::obj(p), kind))
}

fn segment(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_segmenter(vm, this, "segment")?;
    let string = vm.to_str(arg(args, 0))?;
    let text = vm.to_u16(string)?;
    vm.tick(text.len() as u64)?;
    let (breaks, word_like) = boundaries(&text, s.granularity);
    let data = Segments { granularity: s.granularity, breaks: breaks.into(), word_like: word_like.into(), position: 0, iterator: false };
    Ok(new_segments(vm, SEGMENTS_PROTO, data, string))
}

/// The %Segments% object or the %SegmentIterator% object of `this`, and its string.
fn this_segments(vm: &mut Vm, this: Value, iterator: bool, method: &str) -> JsResult<(Segments, Value)> {
    let found = match &vm.heap.obj(this.as_obj().unwrap_or(vm.realm.object_proto)).kind {
        ObjectKind::Intl(o) => match &o.data {
            IntlData::Segments(s) if s.iterator == iterator => Some(((**s).clone(), o.values[0])),
            _ => None,
        },
        _ => None,
    };
    match found {
        Some(f) if this.is_object() => Ok(f),
        _ => vm.type_err(&format!("{method} called on an object of the wrong type")),
    }
}

/// CreateSegmentDataObject for the segment with the index `n`.
fn segment_data(vm: &mut Vm, s: &Segments, string: Value, n: usize) -> JsResult<Value> {
    let (start, end) = (s.breaks[n] as usize, s.breaks[n + 1] as usize);
    let text = vm.to_u16(string)?;
    let o = vm.new_object();
    let part = vm.heap.str_from_u16(&text[start..end]);
    set_prop(vm, o, "segment", part);
    set_prop(vm, o, "index", Value::int(start as i32));
    set_prop(vm, o, "input", string);
    if s.granularity == 1 {
        set_prop(vm, o, "isWordLike", Value::bool(s.word_like[n]));
    }
    Ok(Value::obj(o))
}

fn containing(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (s, string) = this_segments(vm, this, false, "%Segments.prototype%.containing")?;
    let n = vm.to_integer(arg(args, 0))?;
    let len = *s.breaks.last().unwrap_or(&0) as f64;
    if n < 0.0 || n >= len {
        return Ok(Value::UNDEFINED);
    }
    // The last boundary that is not after the index.
    let k = s.breaks.partition_point(|&b| b as f64 <= n) - 1;
    segment_data(vm, &s, string, k)
}

fn segments_iterator(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (mut s, string) = this_segments(vm, this, false, "%Segments.prototype%[Symbol.iterator]")?;
    s.iterator = true;
    s.position = 0;
    Ok(new_segments(vm, ITERATOR_PROTO, s, string))
}

fn iterator_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (s, string) = this_segments(vm, this, true, "%SegmentIterator.prototype%.next")?;
    if s.position + 1 >= s.breaks.len() {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    if let Some(IntlObject { data: IntlData::Segments(d), .. }) = intl_object_mut(vm, this) {
        d.position += 1;
    }
    let v = segment_data(vm, &s, string, s.position)?;
    Ok(vm.iter_result(v, false))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (ctor, proto) = super::class(vm, intl, "Segmenter", 0, segmenter_ctor, PROTO);
    vm.method(ctor, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
    vm.method(proto, "segment", 1, segment);

    let segments = vm.new_object();
    vm.realm.intrinsics.insert(SEGMENTS_PROTO, segments);
    vm.method(segments, "containing", 1, containing);
    let sym = vm.realm.sym_iterator;
    vm.method_sym(segments, sym, "[Symbol.iterator]", 0, segments_iterator, WC);

    let iterator = vm.heap.alloc_object(Value::obj(vm.realm.iterator_proto), ObjectKind::Ordinary);
    vm.realm.intrinsics.insert(ITERATOR_PROTO, iterator);
    vm.method(iterator, "next", 0, iterator_next);
    string_tag(vm, iterator, "Segmenter String Iterator");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str, granularity: u8) -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let (breaks, _) = boundaries(&units, granularity);
        breaks.windows(2).map(|w| String::from_utf16_lossy(&units[w[0] as usize..w[1] as usize])).collect()
    }

    #[test]
    fn graphemes() {
        assert_eq!(split("a\u{301}b", 0), ["a\u{301}", "b"]);
        assert_eq!(split("\r\n", 0), ["\r\n"]);
        assert_eq!(split("\u{1F468}\u{1F3FB}\u{200D}\u{1F9B0}", 0).len(), 1);
        assert_eq!(split("\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}", 0).len(), 2);
        assert_eq!(split("\u{1102}\u{1162}\u{11A9}", 0).len(), 1);
        assert_eq!(split("", 0).len(), 0);
    }

    #[test]
    fn words_and_sentences() {
        assert_eq!(split("Hello, world! 3.14 can't", 1), ["Hello", ",", " ", "world", "!", " ", "3.14", " ", "can't"]);
        assert_eq!(split("Hello world? Foo bar! Mr. smith", 2), ["Hello world? ", "Foo bar! ", "Mr. smith"]);
    }

    /// The test files of the Unicode Character Database, when scripts/get-ucd.sh fetched them.
    #[test]
    fn unicode_test_files() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/ucd");
        for (name, granularity) in [("GraphemeBreakTest.txt", 0), ("WordBreakTest.txt", 1), ("SentenceBreakTest.txt", 2)] {
            let Ok(text) = std::fs::read_to_string(dir.join(name)) else { continue };
            let mut failed = Vec::new();
            for line in text.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                let mut cps = Vec::new();
                let mut expected = Vec::new();
                for token in line.split_whitespace() {
                    match token {
                        "÷" => expected.push(true),
                        "×" => expected.push(false),
                        hex => cps.push(u32::from_str_radix(hex, 16).unwrap()),
                    }
                }
                let flags = match granularity {
                    0 => grapheme_breaks(&cps),
                    1 => word_breaks(&cps),
                    _ => sentence_breaks(&cps),
                };
                if flags[..] != expected[1..expected.len() - 1] {
                    failed.push(line.to_string());
                }
            }
            assert!(failed.is_empty(), "{name}: {} lines fail, the first: {}", failed.len(), failed[0]);
        }
    }
}
