//! The Unicode Collation Algorithm (UTS 10) with the tables of the host: the CLDR root collation and a tailoring.
//!
//! A comparison makes no sort key. A `Cursor` gives the collation elements of a text one after the other, and the levels
//! compare the elements of two cursors. Thus the memory of a comparison does not grow with the length of the texts.
//! The second and the third level read the texts again, if the levels before them are equal.
//!
//! The fast path (`Order::fast`) compares the characters that have one primary weight, without the decomposition. It
//! gives the rest to the cursors at the first character that it does not know.

use std::cmp::Ordering;

use super::simple;
use crate::builtins::intl::data::{CollationRoot, CollationTable};
use crate::interp::JsResult;
use crate::normalize::{ccc, decompose, reorder};

/// The first value that is an index and not a primary weight. `SPECIAL` of `scripts/locale_data/collation.py` is the same.
const SPECIAL: u16 = 0xA000;
/// The usual weights of the second and the third level.
const COMMON2: u16 = 2 << 7;
const COMMON3: u16 = 5 << 8;
const CASE: u16 = 0xC000;

/// The code points that have an entry in `Order::latin`: Latin, then Cyrillic.
const LATIN: usize = 0x180;
const CYRILLIC: std::ops::Range<u32> = 0x400..0x460;

/// A sequence of marks with more code points than this is not in the canonical order. A text has this only to do harm.
const MAX_MARKS: usize = 1024;
/// The characters before the current character that a cursor keeps, for a context. A context has less than 16.
const KEEP: usize = 16;
/// The largest number of characters after the current character that a context has.
const MAX_AFTER: usize = 64;

/// The number of marks after a character that a discontiguous contraction examines. Text of a language has less than 30
/// (Unicode Standard Annex 15, "Stream-Safe Text Format").
const MAX_SKIP: usize = 64;

/// The comparison calls `tick` one time for this number of elements.
const TICK: u64 = 256;

/// A collation element: the weights of the three levels. 0 is "no weight".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Ce {
    p: u32,
    s: u16,
    t: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    /// The number of levels: 1, 2, or 3. The tests use 4 (the fourth level of `shifted`).
    pub strength: u8,
    /// Compare the case after the first level (`sensitivity: "case"`).
    pub case_level: bool,
    /// An index into `CASE_FIRST`.
    pub case_first: u8,
    /// White space and punctuation have no weight on the first three levels (`ignorePunctuation`).
    pub shifted: bool,
    pub numeric: bool,
}

/// The weights of a character that has one primary weight. An accent of the character has `s2` and `t2`.
/// `p` is 0 for each other character.
#[derive(Clone, Copy, Default)]
struct Fast {
    p: u32,
    s: u16,
    t: u16,
    s2: u16,
    t2: u16,
    /// The character can be the first character of a contraction.
    start: bool,
    /// The character can be a next character of a contraction that a character of this table starts.
    next: bool,
}

/// The buffers of the two cursors. The engine keeps them between the comparisons.
#[derive(Default)]
pub(crate) struct Scratch([Buffers; 2]);

#[derive(Default)]
struct Buffers {
    cps: Vec<u32>,
    ces: Vec<Ce>,
}

/// A collation order: the tables and the settings.
pub(crate) struct Order {
    root: &'static CollationRoot,
    tailoring: Option<&'static CollationTable>,
    pub(super) settings: Settings,
    latin: Box<[Fast]>,
}

/// The record of a character in `CollationTable::strings`.
enum Record<'a> {
    Values(&'a [u16]),
    /// The value of the character alone, the number of the contexts, and the contexts.
    Contexts(u16, usize, &'a [u16]),
    /// The value of the character alone, and ranges of characters.
    Swap(u16, &'a [u16]),
}

/// One context of a character.
struct Context<'a> {
    before: usize,
    after: usize,
    value: u16,
    units: &'a [u16],
}

impl CollationTable {
    /// The value of a code point. 0 is "no data".
    fn value(&self, c: u32) -> u16 {
        let i = self.starts.partition_point(|s| *s <= c).wrapping_sub(1);
        let (Some(start), Some(len), Some(data)) = (self.starts.get(i), self.lengths.get(i), self.data.get(i)) else { return 0 };
        let at = c - start;
        if at >= *len as u32 {
            0
        } else if data >> 31 != 0 {
            (*data as u16).wrapping_add(at as u16)
        } else {
            self.values.get(*data as usize + at as usize).copied().unwrap_or(0)
        }
    }

    /// The collation element of a value that has only one.
    fn single(&self, value: u16) -> Option<Ce> {
        if value < SPECIAL {
            return Some(Ce { p: self.base.wrapping_add((value as u32).wrapping_mul(self.unit)), s: COMMON2, t: COMMON3 });
        }
        let i = (value - SPECIAL) as usize;
        if let Some(&ce) = self.ces32.get(i) {
            let (p, s) = (ce & 0xFFFF_0000, (ce >> 8 & 0xFF) as u16);
            let s = if p == 0 && s != 0 { s + 16 } else { s };
            return Some(Ce { p, s: s << 7, t: (ce as u16) << 8 });
        }
        self.ces64.get(i - self.ces32.len()).map(|&ce| Ce { p: (ce >> 32) as u32, s: (ce >> 16) as u16, t: ce as u16 })
    }

    /// The record of a value that is not one element.
    fn record(&self, value: u16) -> Option<Record<'_>> {
        let i = (value.checked_sub(SPECIAL)? as usize).checked_sub(self.ces32.len() + self.ces64.len())?;
        let (&head, rest) = self.strings.get(*self.offsets.get(i)? as usize..)?.split_first()?;
        let n = (head & 0xFFF) as usize;
        Some(match head >> 12 {
            0 => Record::Values(rest.get(..n)?),
            1 => Record::Contexts(*rest.first()?, n, &rest[1..]),
            _ => Record::Swap(*rest.first()?, rest.get(1..1 + 2 * n)?),
        })
    }

    /// Add the elements of a value without its contexts.
    fn push(&self, value: u16, out: &mut Vec<Ce>) {
        if let Some(ce) = self.single(value) {
            out.push(ce);
            return;
        }
        let alone = match self.record(value) {
            Some(Record::Values(list)) => {
                out.extend(list.iter().filter_map(|v| self.single(*v)));
                return;
            }
            Some(Record::Contexts(alone, ..) | Record::Swap(alone, _)) => alone,
            None => return,
        };
        match self.record(alone) {
            Some(Record::Values(list)) => out.extend(list.iter().filter_map(|v| self.single(*v))),
            _ => out.extend(self.single(alone)),
        }
    }
}

/// The contexts of a record.
fn contexts(count: usize, mut units: &[u16]) -> impl Iterator<Item = Context<'_>> {
    (0..count).map_while(move |_| {
        let [head, value, rest @ ..] = units else { return None };
        let (text, rest) = rest.split_at_checked((head & 0x3F) as usize)?;
        units = rest;
        Some(Context { before: (head >> 12) as usize, after: (head >> 6 & 0x3F) as usize, value: *value, units: text })
    })
}

/// The code points of well-formed UTF-16 units.
fn code_points(units: &[u16]) -> impl Iterator<Item = u32> + '_ {
    char::decode_utf16(units.iter().copied()).map(|c| c.map_or_else(|e| e.unpaired_surrogate() as u32, |c| c as u32))
}

/// Read one code point of a text at `at`, and the number of its units.
fn read(text: &[u16], at: usize) -> Option<(u32, usize)> {
    let c = *text.get(at)? as u32;
    if (0xD800..0xDC00).contains(&c) {
        if let Some(&low @ 0xDC00..=0xDFFF) = text.get(at + 1) {
            return Some((0x10000 + ((c - 0xD800) << 10) + (low as u32 - 0xDC00), 2));
        }
    }
    Some((c, 1))
}

/// The elements of one text.
struct Cursor<'a> {
    order: &'a Order,
    text: &'a [u16],
    /// The place in `text` of the next code point that is not in `cps`.
    pos: usize,
    /// Code points of the text in the canonical decomposition. The current one is at `at`.
    cps: &'a mut Vec<u32>,
    at: usize,
    /// The elements of the last character. The next one is at `ce_at`.
    ces: &'a mut Vec<Ce>,
    ce_at: usize,
    /// The last primary weight was a variable element of `shifted`.
    after_variable: bool,
    /// The digit before the current place was a part of a number with a value that is not zero.
    in_number: bool,
    /// The weight of the fourth level of the last element.
    fourth: u32,
    /// The marks that `context` examined since the last call of `tick`.
    marks: u64,
}

impl<'a> Cursor<'a> {
    fn new(order: &'a Order, text: &'a [u16], start: usize, buffers: &'a mut Buffers) -> Self {
        let Buffers { cps, ces } = buffers;
        cps.clear();
        ces.clear();
        Cursor { order, text, pos: start, cps, at: 0, ces, ce_at: 0, after_variable: false, in_number: false, fourth: 0, marks: 0 }
    }

    /// Make the code point at `at + n` available, if the text has it. The marks after a code point come with it.
    fn fill(&mut self, n: usize) {
        while self.cps.len() <= self.at + n {
            let Some((c, units)) = read(self.text, self.pos) else { return };
            self.pos += units;
            let from = self.cps.len();
            let mut marks = false;
            decompose_fast(c, self.cps);
            while let Some((c, units)) = read(self.text, self.pos) {
                if c < 0x300 || self.cps.len() - from > MAX_MARKS {
                    break;
                }
                let end = self.cps.len();
                decompose_fast(c, self.cps);
                if ccc(self.cps[end]) == 0 {
                    self.cps.truncate(end);
                    break;
                }
                marks = true;
                self.pos += units;
            }
            if marks {
                reorder(&mut self.cps[from..]);
            }
        }
    }

    fn get(&mut self, n: usize) -> Option<u32> {
        self.fill(n);
        self.cps.get(self.at + n).copied()
    }

    /// The next element. An element without a weight can come at each place: the levels ignore it.
    fn next(&mut self) -> Option<Ce> {
        if self.ce_at == self.ces.len() {
            self.ces.clear();
            self.ce_at = 0;
            if self.at > 256 {
                self.cps.drain(..self.at - KEEP);
                self.at = KEEP;
            }
            let c = self.get(0)?;
            self.element(c);
        }
        let mut ce = self.ces.get(self.ce_at).copied().unwrap_or_default();
        self.ce_at = (self.ce_at + 1).min(self.ces.len());
        let order = self.order;
        if order.settings.shifted {
            self.fourth = if ce == Ce::default() { 0 } else { u32::MAX };
            if ce.p != 0 {
                self.after_variable = (2..=order.root.last_variable_rank as u32).contains(&(ce.p >> 16));
                if self.after_variable {
                    self.fourth = ce.p;
                    ce = Ce::default();
                }
            } else if self.after_variable {
                self.fourth = 0;
                ce = Ce::default();
            }
        }
        ce.p = order.reordered(ce.p);
        Some(ce)
    }

    /// Put the elements of the character at `at` into `ces`, and go after it.
    fn element(&mut self, c: u32) {
        let order = self.order;
        if order.settings.numeric {
            if let Some(d) = digit_value(c) {
                return self.digit(d);
            }
            self.in_number = false;
        }
        let (table, value) = order.value(c);
        let Some(table) = table else {
            self.ces.push(order.implicit(c));
            self.at += 1;
            return;
        };
        match if value < SPECIAL { None } else { table.record(value) } {
            Some(Record::Contexts(_, count, units)) => {
                let value = self.context(count, units).unwrap_or(value);
                table.push(value, self.ces);
            }
            Some(Record::Swap(_, ranges)) => {
                if let Some(next) = self.get(1) {
                    if ranges.as_chunks().0.iter().any(|&[first, last]| (first as u32..=last as u32).contains(&next)) {
                        order.push(next, self.ces);
                        self.at += 1;
                    }
                }
                table.push(value, self.ces);
            }
            _ => table.push(value, self.ces),
        }
        self.at += 1;
    }

    /// Find the context of the character at `at`. The result is its value. `at` goes to the last character of the context.
    fn context(&mut self, count: usize, units: &[u16]) -> Option<u16> {
        self.fill(MAX_AFTER);
        let found = contexts(count, units).find(|c| {
            let Some(start) = self.at.checked_sub(c.before) else { return false };
            let mut cps = code_points(c.units);
            (start..self.at).chain(self.at + 1..self.at + 1 + c.after).all(|i| cps.next() == self.cps.get(i).copied())
        });
        // A discontiguous contraction (UTS 10, section 7.2, S2.1): a mark after the context that no mark between blocks.
        let (before, mut after, mut value) = found.map_or((0, 0, None), |c| (c.before, c.after, Some(c.value)));
        let end = self.at + 1 + after;
        let mut i = end;
        let mut last = 0;
        // The marks that the contraction took. They go away from the buffer.
        let mut taken = 0;
        while let Some(&mark) = self.cps.get(i) {
            let class = ccc(mark);
            if class == 0 || i - end > MAX_SKIP {
                break;
            }
            let longer = if class > last {
                contexts(count, units).find(|c| {
                    let mut cps = code_points(c.units);
                    c.before == before
                        && c.after == after + 1
                        && (0..before).all(|k| cps.next() == self.cps.get(self.at - before + k).copied())
                        && (0..after).all(|k| cps.next() == self.cps.get(self.at + 1 + k).copied())
                        && cps.next() == Some(mark)
                })
            } else {
                None
            };
            match longer {
                Some(c) => {
                    // The mark moves to the end of the context.
                    self.cps[end + taken..=i].rotate_right(1);
                    taken += 1;
                    after += 1;
                    value = Some(c.value);
                }
                None => last = class,
            }
            i += 1;
        }
        self.marks += (i - end) as u64;
        self.at += after;
        value
    }

    /// The elements of a digit in the numeric order. The first element of a number is the count of its digits.
    fn digit(&mut self, d: u32) {
        let base = (self.order.root.digit_rank as u32) << 16;
        let next = self.get(1).and_then(digit_value).is_some();
        if !self.in_number {
            if d == 0 && next {
                self.at += 1;
                return;
            }
            self.in_number = true;
            let mut count = 1;
            let mut i = self.at + 1;
            while self.cps.get(i).is_some_and(|c| digit_value(*c).is_some()) {
                i += 1;
                count += 1;
            }
            if i == self.cps.len() {
                let mut pos = self.pos;
                while let Some((c, units)) = read(self.text, pos) {
                    if count == 0xFFFF || digit_value(c).is_none() {
                        break;
                    }
                    pos += units;
                    count += 1;
                }
            }
            self.ces.push(Ce { p: base | count, s: COMMON2, t: COMMON3 });
        }
        self.ces.push(Ce { p: base | (d + 1), s: COMMON2, t: COMMON3 });
        self.in_number = next;
        self.at += 1;
    }
}

/// The value of a digit. The usual letters and ideographs get a fast answer.
fn digit_value(c: u32) -> Option<u32> {
    if (0x3A..0x660).contains(&c) || (0x3400..0xA000).contains(&c) {
        return None;
    }
    simple::digit_value(c)
}

/// The canonical decomposition. The ideographs of the first two blocks and the text below U+00C0 have none.
fn decompose_fast(c: u32, out: &mut Vec<u32>) {
    if c < 0xC0 || (0x3400..0xA000).contains(&c) {
        out.push(c);
    } else {
        decompose(c, false, out);
    }
}

impl Order {
    pub(super) fn new(root: &'static CollationRoot, tailoring: Option<&'static CollationTable>, settings: Settings) -> Order {
        let mut order = Order { root, tailoring, settings, latin: Box::default() };
        order.latin = order.latin_table();
        order
    }

    /// The bytes of the order. The tables of the host are not in it.
    pub(super) fn bytes(&self) -> usize {
        size_of::<Order>() + size_of_val(&*self.latin)
    }

    /// True if the order has these tables and settings.
    pub(super) fn is(&self, root: &'static CollationRoot, tailoring: Option<&'static CollationTable>, settings: Settings) -> bool {
        let same = match (self.tailoring, tailoring) {
            (Some(a), Some(b)) => std::ptr::eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same && std::ptr::eq(self.root, root) && self.settings == settings
    }

    /// The table that has data for a code point, and the value.
    fn value(&self, c: u32) -> (Option<&'static CollationTable>, u16) {
        for table in self.tailoring.into_iter().chain([self.root.table]) {
            let value = table.value(c);
            if value != 0 {
                return (Some(table), value);
            }
        }
        (None, 0)
    }

    /// Add the elements of a code point without its contexts.
    fn push(&self, c: u32, out: &mut Vec<Ce>) {
        match self.value(c) {
            (Some(table), value) => table.push(value, out),
            _ => out.push(self.implicit(c)),
        }
    }

    /// The element of a code point without data (UTS 10, section 10.1.3).
    fn implicit(&self, c: u32) -> Ce {
        let mut index = 0u32;
        let mut p = ((self.root.unassigned_rank as u32) << 16).wrapping_add(c);
        for &(first, last) in self.root.han {
            if (first..=last).contains(&c) {
                p = ((self.root.han_rank as u32) << 16).wrapping_add(index).wrapping_add(c - first);
                break;
            }
            index = index.wrapping_add(last.saturating_sub(first)).wrapping_add(1);
        }
        Ce { p, s: COMMON2, t: COMMON3 }
    }

    /// The primary weight with the order of the scripts of the tailoring.
    fn reordered(&self, p: u32) -> u32 {
        if let Some(table) = self.tailoring {
            for &(last, distance) in table.reorder {
                if p >> 16 <= last as u32 {
                    return p.wrapping_add((distance as u32) << 16);
                }
            }
        }
        p
    }

    /// Make the table of the fast path.
    fn latin_table(&self) -> Box<[Fast]> {
        let mut nexts: Vec<u32> = Vec::new();
        let mut buffers = Buffers::default();
        let chars = (0..LATIN as u32).chain(CYRILLIC);
        let mut out: Vec<Fast> = chars
            .clone()
            .map(|c| {
                let mut fast = Fast::default();
                let mut cps = Vec::new();
                decompose(c, false, &mut cps);
                let mut known = !(self.settings.numeric && digit_value(c).is_some());
                for &c in &cps {
                    if let (Some(table), value) = self.value(c) {
                        match table.record(value) {
                            Some(Record::Contexts(_, count, units)) => {
                                fast.start = true;
                                for context in contexts(count, units) {
                                    known &= context.before == 0;
                                    nexts.extend(code_points(context.units));
                                }
                            }
                            Some(Record::Swap(..)) => known = false,
                            _ => {}
                        }
                    }
                }
                let text = [c as u16];
                let mut cursor = Cursor::new(self, &text, 0, &mut buffers);
                let ces: [Option<Ce>; 3] = std::array::from_fn(|_| cursor.next());
                let (first, accent) = match ces {
                    [Some(a), None, _] => (a, Ce::default()),
                    [Some(a), Some(b), None] if b.p == 0 => (a, b),
                    _ => return Fast::default(),
                };
                if known && first.p != 0 && first.s != 0 {
                    fast = Fast { p: first.p, s: first.s, t: first.t, s2: accent.s, t2: accent.t, ..fast };
                }
                fast
            })
            .collect();
        for (fast, c) in out.iter_mut().zip(chars) {
            let mut cps = Vec::new();
            decompose(c, false, &mut cps);
            fast.next = cps.iter().any(|c| nexts.contains(c));
        }
        out.into_boxed_slice()
    }

    /// The weights of a character for the fast path. The contexts of the characters of `latin` have no ideographs, and an
    /// ideograph with contexts is not known here.
    fn fast_weights(&self, c: u16) -> Fast {
        let c = c as u32;
        if c < LATIN as u32 {
            return self.latin.get(c as usize).copied().unwrap_or_default();
        }
        if CYRILLIC.contains(&c) {
            return self.latin.get(LATIN + (c - CYRILLIC.start) as usize).copied().unwrap_or_default();
        }
        if (0x4E00..0xA000).contains(&c) {
            let ce = match self.value(c) {
                (Some(table), value) => table.single(value).unwrap_or_default(),
                _ => self.implicit(c),
            };
            return Fast { p: self.reordered(ce.p), s: ce.s, t: ce.t, ..Fast::default() };
        }
        Fast::default()
    }

    /// Compare two texts. `tick` gets the number of the elements that the comparison read.
    pub(super) fn compare(&self, a: &[u16], b: &[u16], scratch: &mut Scratch, tick: &mut dyn FnMut(u64) -> JsResult<()>) -> JsResult<Ordering> {
        // The characters that are the same in the two texts need no weights. The last of them can be a part of a context
        // or of a number with the next characters, so the comparison starts before it, at a character that the fast path knows.
        let backwards = self.tailoring.is_some_and(|t| t.backwards);
        let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        if same == a.len() && same == b.len() {
            return Ok(Ordering::Equal);
        }
        tick(same as u64 / 64)?;
        let mut i = self.boundary(a, same);
        let (mut second, mut third) = (Ordering::Equal, Ordering::Equal);
        let mut x = a.get(i).map(|c| self.fast_weights(*c));
        let mut y = b.get(i).map(|c| self.fast_weights(*c));
        let mut elements = 0;
        let start = i;
        loop {
            let next = (a.get(i + 1).map(|c| self.fast_weights(*c)), b.get(i + 1).map(|c| self.fast_weights(*c)));
            let known = |now: Option<Fast>, next: Option<Fast>| match (now, next) {
                (Some(now), Some(next)) => now.p != 0 && next.p != 0 && !(now.start && next.next),
                (Some(now), None) => now.p != 0,
                _ => true,
            };
            if !known(x, next.0) || !known(y, next.1) {
                break;
            }
            let (Some(f), Some(g)) = (x, y) else {
                // One text is at its end.
                if x.is_some() != y.is_some() {
                    return Ok(x.is_some().cmp(&y.is_some()));
                }
                return self.finish(a, b, start, second, third, backwards, scratch, tick);
            };
            if f.p != g.p {
                return Ok(f.p.cmp(&g.p));
            }
            if second == Ordering::Equal {
                second = (f.s, f.s2).cmp(&(g.s, g.s2));
            }
            if third == Ordering::Equal {
                let key = |f: Fast| (self.third(Ce { p: f.p, s: f.s, t: f.t }), self.third(Ce { p: 0, s: f.s2, t: f.t2 }));
                third = key(f).cmp(&key(g));
            }
            (x, y) = next;
            i += 1;
            elements += 1;
            if elements % TICK == 0 {
                tick(TICK / 4)?;
            }
        }
        // The cursors do the rest.
        let first = self.level(a, b, i, scratch, tick, |ce, _| ce.p)?;
        if first != Ordering::Equal {
            return Ok(first);
        }
        let strength = self.settings.strength;
        if strength >= 2 {
            if backwards {
                second = self.backwards(a, b, start, scratch, tick)?;
            } else if second == Ordering::Equal {
                second = self.level(a, b, i, scratch, tick, |ce, _| ce.s as u32)?;
            }
            if second != Ordering::Equal {
                return Ok(second);
            }
        }
        if self.settings.case_level {
            // The elements without a primary weight have no case on this level.
            let flip = if self.settings.case_first == 1 { 3 } else { 0 };
            return self.level(a, b, start, scratch, tick, |ce, _| if ce.p == 0 { 0 } else { (ce.t >> 14 ^ flip) as u32 + 1 });
        }
        if strength >= 3 {
            if third == Ordering::Equal {
                third = self.level(a, b, i, scratch, tick, |ce, _| self.third(ce) as u32)?;
            }
            if third != Ordering::Equal || strength == 3 {
                return Ok(third);
            }
            return self.level(a, b, start, scratch, tick, |_, fourth| fourth);
        }
        Ok(Ordering::Equal)
    }

    /// The result when the fast path read the two texts to the end and the primary weights are equal.
    #[allow(clippy::too_many_arguments)]
    fn finish(&self, a: &[u16], b: &[u16], start: usize, second: Ordering, third: Ordering, backwards: bool, scratch: &mut Scratch, tick: &mut dyn FnMut(u64) -> JsResult<()>) -> JsResult<Ordering> {
        let Settings { strength, case_level, .. } = self.settings;
        if strength >= 2 && second != Ordering::Equal {
            return if backwards { self.backwards(a, b, start, scratch, tick) } else { Ok(second) };
        }
        if case_level {
            let case = |c: &u16| self.fast_weights(*c).t >> 14;
            let order = a[start..].iter().map(case).cmp(b[start..].iter().map(case));
            return Ok(if self.settings.case_first == 1 { order.reverse() } else { order });
        }
        Ok(if strength >= 3 { third } else { Ordering::Equal })
    }

    /// A place at or before `same` where the comparison can start: the characters before it are the same, and they have no
    /// effect on the characters after it.
    fn boundary(&self, a: &[u16], same: usize) -> usize {
        let mut i = same;
        while i > 0 {
            i -= 1;
            let now = self.fast_weights(a[i]);
            if now.p != 0 && !now.next && (i == 0 || self.fast_weights(a[i - 1]).p != 0) {
                return i;
            }
        }
        0
    }

    /// The weight of the third level, with the case if the order has `caseFirst`.
    fn third(&self, ce: Ce) -> u16 {
        match self.settings.case_first {
            0 => ce.t & !CASE,
            // Upper case is first. An element with only a tertiary weight stays larger than the others.
            1 if ce.s != 0 => ce.t ^ CASE,
            1 if ce.t != 0 => ce.t.wrapping_add(0x4000),
            _ => ce.t,
        }
    }

    /// Compare one level of the two texts from `start`. `key` gives the weight. A weight of 0 has no effect.
    fn level(&self, a: &[u16], b: &[u16], start: usize, scratch: &mut Scratch, tick: &mut dyn FnMut(u64) -> JsResult<()>, key: impl Fn(Ce, u32) -> u32) -> JsResult<Ordering> {
        let [left, right] = &mut scratch.0;
        let mut a = Cursor::new(self, a, start, left);
        let mut b = Cursor::new(self, b, start, right);
        let mut elements = 0;
        let mut weight = |cursor: &mut Cursor| loop {
            elements += 1;
            if elements % TICK == 0 {
                tick(TICK + std::mem::take(&mut cursor.marks) / 4)?;
            }
            match cursor.next().map(|ce| key(ce, cursor.fourth)) {
                Some(0) => {}
                Some(w) => return Ok(w),
                None => return Ok(0),
            }
        };
        loop {
            let (x, y) = (weight(&mut a)?, weight(&mut b)?);
            if x != y || x == 0 {
                return Ok(x.cmp(&y));
            }
        }
    }

    /// Compare the second level from the end. The last difference of the two sequences, with their ends at the same place,
    /// is the first difference from the end.
    fn backwards(&self, a: &[u16], b: &[u16], start: usize, scratch: &mut Scratch, tick: &mut dyn FnMut(u64) -> JsResult<()>) -> JsResult<Ordering> {
        let [left, right] = &mut scratch.0;
        let mut elements = 0;
        let mut next = |cursor: &mut Cursor| -> JsResult<Option<u16>> {
            while let Some(ce) = cursor.next() {
                elements += 1;
                if elements % TICK == 0 {
                    tick(TICK + std::mem::take(&mut cursor.marks) / 4)?;
                }
                if ce.s != 0 {
                    return Ok(Some(ce.s));
                }
            }
            Ok(None)
        };
        let mut count = |text, buffers: &mut Buffers| -> JsResult<usize> {
            let mut cursor = Cursor::new(self, text, start, buffers);
            let mut n = 0;
            while next(&mut cursor)?.is_some() {
                n += 1;
            }
            Ok(n)
        };
        let (n, m) = (count(a, left)?, count(b, right)?);
        let mut a = Cursor::new(self, a, start, left);
        let mut b = Cursor::new(self, b, start, right);
        for _ in m..n {
            next(&mut a)?;
        }
        for _ in n..m {
            next(&mut b)?;
        }
        let mut order = n.cmp(&m);
        while let (Some(x), Some(y)) = (next(&mut a)?, next(&mut b)?) {
            if x != y {
                order = x.cmp(&y);
            }
        }
        Ok(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings = Settings { strength: 3, case_level: false, case_first: 0, shifted: false, numeric: false };

    fn compare(order: &Order, a: &[u16], b: &[u16]) -> (Ordering, u64) {
        let mut steps = 0;
        let mut scratch = Scratch::default();
        let result = order.compare(a, b, &mut scratch, &mut |n| {
            steps += n;
            Ok(())
        });
        // The buffers do not grow with the text.
        for buffers in &scratch.0 {
            assert!(buffers.cps.capacity() < 4 * MAX_MARKS && buffers.ces.capacity() < 100, "{} {}", buffers.cps.capacity(), buffers.ces.capacity());
        }
        (result.unwrap_or_else(|_| panic!("no error")), steps)
    }

    /// Tables with wrong indexes, wrong counts, and wrong ranges. Each value of 16 bits is the value of a character.
    static BAD: CollationTable = CollationTable {
        starts: &[0, 0x300, 0x1000, 0x10_0000],
        lengths: &[0x300, 0x100, 0xFFFF, 0xFFFF],
        data: &[0, 0xFFFF_FFFF, 1 << 31, 0xFFFF_FFF0],
        values: &[0, 0xA000, 0xA001, 0xA002, 0xA003, 0xA004, 0xA005, 0xA006, 0xA007, 0xA008, 0xFFFF, 1, 0xA009],
        ces32: &[0, 0xFFFF_FFFF],
        ces64: &[u64::MAX],
        offsets: &[0, 1, 2, 4, 1000, 7],
        strings: &[0x0FFF, 0x1FFF, 0x1002, 0xA005, 0xFFFF, 0xA006, 0x300, 0x2FFF, 0xA007, 0, 0xFFFF],
        base: u32::MAX,
        unit: u32::MAX,
        case_first: None,
        backwards: true,
        shifted: true,
        reorder: &[(5, i32::MIN), (u16::MAX, i32::MAX)],
    };
    static BAD_ROOT: CollationRoot =
        CollationRoot { table: &BAD, han: &[(0, u32::MAX), (9, 3), (0x3400, 0x9FFF)], han_rank: u16::MAX, unassigned_rank: u16::MAX, digit_rank: u16::MAX, last_variable_rank: u16::MAX };

    #[test]
    fn wrong_tables_of_a_host_do_not_panic() {
        let texts: Vec<Vec<u16>> = (0..400u16).map(|i| (0..9).map(|k| i.wrapping_mul(k * 37 + 1).wrapping_mul(if i % 3 == 0 { 1 } else { 173 })).collect()).collect();
        for tailoring in [None, Some(&BAD)] {
            for (strength, case_level, case_first, shifted, numeric) in [(3, false, 0, false, false), (4, false, 1, true, true), (1, true, 2, true, false)] {
                let order = Order::new(&BAD_ROOT, tailoring, Settings { strength, case_level, case_first, shifted, numeric });
                for pair in texts.windows(2) {
                    compare(&order, &pair[0], &pair[1]);
                }
            }
        }
    }

    /// A root without data: each character has the order of its code point.
    static EMPTY: CollationTable = CollationTable {
        starts: &[],
        lengths: &[],
        data: &[],
        values: &[],
        ces32: &[],
        ces64: &[],
        offsets: &[],
        strings: &[],
        base: 0,
        unit: 0,
        case_first: None,
        backwards: false,
        shifted: false,
        reorder: &[],
    };
    static EMPTY_ROOT: CollationRoot = CollationRoot { table: &EMPTY, han: &[(0x4E00, 0x9FFF)], han_rank: 9, unassigned_rank: 10, digit_rank: 8, last_variable_rank: 7 };

    #[test]
    fn a_root_without_data_has_the_order_of_the_code_points() {
        let order = Order::new(&EMPTY_ROOT, None, SETTINGS);
        let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(compare(&order, &text("ab"), &text("b")).0, Ordering::Less);
        assert_eq!(compare(&order, &text("中"), &text("b")).0, Ordering::Less);
        assert_eq!(compare(&order, &text("\u{e9}"), &text("e\u{301}")).0, Ordering::Equal);
        assert_eq!(compare(&order, &text("a"), &text("")).0, Ordering::Greater);
    }

    #[test]
    fn the_work_counts_and_the_memory_has_a_limit() {
        let order = Order::new(&EMPTY_ROOT, None, SETTINGS);
        for c in [0x61u16, 0x301, 0xE40, 0x4E00, 0xAC00] {
            let a = vec![c; 100_000];
            let mut b = a.clone();
            b[0] = if c == 0x301 { 0x302 } else { 0x62 };
            b.push(0x20);
            let (_, steps) = compare(&order, &a, &b);
            let (_, same) = compare(&order, &a, &a.iter().copied().chain([0x301]).collect::<Vec<_>>());
            // The first pair has its difference at the start. The other pair is the same for 100000 units.
            assert!(same >= 1000 || steps >= 1000, "{c:x}: {steps} {same}");
        }
    }
}
