//! Sets of characters, and the case rules of regular expressions.
//!
//! A character is a code point (with the u or v flag) or a UTF-16 code unit (without them).
//! A `CharSet` holds closed ranges `(first, last)`. The ranges are sorted and they do not touch.

use std::sync::OnceLock;

/// The largest code point.
pub(super) const MAX_CP: u32 = 0x10FFFF;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct CharSet {
    ranges: Vec<(u32, u32)>,
}

impl CharSet {
    pub fn new() -> CharSet {
        CharSet::default()
    }

    /// Make a set from ranges in any order.
    pub fn from_ranges(ranges: &[(u32, u32)]) -> CharSet {
        let mut s = CharSet { ranges: ranges.to_vec() };
        s.normalize();
        s
    }

    pub fn single(c: u32) -> CharSet {
        CharSet { ranges: vec![(c, c)] }
    }

    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    fn normalize(&mut self) {
        self.ranges.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(self.ranges.len());
        for &(lo, hi) in &self.ranges {
            match out.last_mut() {
                Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
                _ => out.push((lo, hi)),
            }
        }
        self.ranges = out;
    }

    pub fn add(&mut self, lo: u32, hi: u32) {
        // The usual case: the new range is after all other ranges.
        match self.ranges.last_mut() {
            Some(last) if lo > last.1.saturating_add(1) => self.ranges.push((lo, hi)),
            None => self.ranges.push((lo, hi)),
            _ => {
                self.ranges.push((lo, hi));
                self.normalize();
            }
        }
    }

    pub fn add_set(&mut self, other: &CharSet) {
        if other.ranges.is_empty() {
            return;
        }
        self.ranges.extend_from_slice(&other.ranges);
        self.normalize();
    }

    pub fn contains(&self, c: u32) -> bool {
        contains(&self.ranges, c)
    }

    /// All characters from 0 to `max` that are not in the set.
    pub fn complement(&self, max: u32) -> CharSet {
        let mut out = Vec::with_capacity(self.ranges.len() + 1);
        let mut next = 0u32;
        for &(lo, hi) in &self.ranges {
            if lo > max {
                break;
            }
            if lo > next {
                out.push((next, lo - 1));
            }
            next = hi.saturating_add(1);
        }
        if next <= max {
            out.push((next, max));
        }
        CharSet { ranges: out }
    }

    pub fn intersect(&self, other: &CharSet) -> CharSet {
        let mut u = self.complement(MAX_CP);
        u.add_set(&other.complement(MAX_CP));
        u.complement(MAX_CP)
    }

    pub fn subtract(&self, other: &CharSet) -> CharSet {
        self.intersect(&other.complement(MAX_CP))
    }

    /// The set has exactly one character.
    pub fn as_single(&self) -> Option<u32> {
        match self.ranges[..] {
            [(lo, hi)] if lo == hi => Some(lo),
            _ => None,
        }
    }
}

/// Binary search in sorted ranges.
pub(super) fn contains(ranges: &[(u32, u32)], c: u32) -> bool {
    ranges
        .binary_search_by(|&(lo, hi)| {
            if c < lo {
                std::cmp::Ordering::Greater
            } else if c > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

// ---- Case ----

fn one(mut it: impl Iterator<Item = char>) -> Option<char> {
    let c = it.next()?;
    match it.next() {
        None => Some(c),
        Some(_) => None,
    }
}

/// Simple case folding: the `scf` function of the Unicode standard (the C and S lines of CaseFolding.txt).
///
/// The repository has no copy of CaseFolding.txt. This function calculates the value from the case
/// mappings of the standard library (Unicode 17): lowercase of uppercase, with the known exceptions.
pub(super) fn scf(c: u32) -> u32 {
    match c {
        // ASCII.
        0x41..=0x5A => c + 32,
        0..=0x7F => c,
        // These two have only Turkic (T) lines.
        0x130 | 0x131 => c,
        // The lines that Unicode 15.1 added. Their uppercase has more than one character.
        0x1FD3 => 0x390,
        0x1FE3 => 0x3B0,
        0xFB05 => 0xFB06,
        // Cherokee folds to uppercase.
        0x13A0..=0x13F5 => c,
        0x13F8..=0x13FD => c - 8,
        0xAB70..=0xABBF => c - 0xAB70 + 0x13A0,
        _ => {
            let Some(ch) = char::from_u32(c) else { return c };
            let up = one(ch.to_uppercase()).unwrap_or(ch);
            one(up.to_lowercase()).unwrap_or(up) as u32
        }
    }
}

/// Canonicalize without the u and v flags (ES2025 22.2.2.7.3). `c` is a code unit.
pub(super) fn upper_canon(c: u32) -> u32 {
    if c < 128 {
        return if (0x61..=0x7A).contains(&c) { c - 32 } else { c };
    }
    let Some(ch) = char::from_u32(c) else { return c };
    match one(ch.to_uppercase()) {
        Some(u) if (u as u32) >= 128 && (u as u32) <= 0xFFFF => u as u32,
        _ => c,
    }
}

/// The case table of one mode.
pub(super) struct CaseTable {
    /// `(c, canonical c)` for each character that is equal to a different character when case is ignored. Sorted by `c`.
    by_char: Vec<(u32, u32)>,
    /// The same pairs as `(canonical c, c)`, sorted.
    by_canon: Vec<(u32, u32)>,
}

fn build(unicode: bool) -> CaseTable {
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut scan = |lo: u32, hi: u32| {
        for c in lo..=hi {
            let k = if unicode { scf(c) } else { upper_canon(c) };
            if k != c {
                pairs.push((c, k));
                pairs.push((k, k));
            }
        }
    };
    // CJK ideographs, Hangul syllables, surrogates and private use characters have no case.
    scan(0, 0x33FF);
    scan(0xA000, 0xABFF);
    scan(0xF900, 0xFFFF);
    if unicode {
        scan(0x10000, 0x1FFFF);
    }
    pairs.sort_unstable();
    pairs.dedup();
    let mut by_canon: Vec<(u32, u32)> = pairs.iter().map(|&(c, k)| (k, c)).collect();
    by_canon.sort_unstable();
    CaseTable { by_char: pairs, by_canon }
}

/// The table for the u and v flags (`unicode`) or for patterns without them.
pub(super) fn case_table(unicode: bool) -> &'static CaseTable {
    static UNICODE: OnceLock<CaseTable> = OnceLock::new();
    static LEGACY: OnceLock<CaseTable> = OnceLock::new();
    if unicode {
        UNICODE.get_or_init(|| build(true))
    } else {
        LEGACY.get_or_init(|| build(false))
    }
}

impl CaseTable {
    /// The Canonicalize operation of the specification, for a pattern that ignores case.
    pub fn canon(&self, c: u32) -> u32 {
        match self.by_char.binary_search_by_key(&c, |&(ch, _)| ch) {
            Ok(i) => self.by_char[i].1,
            Err(_) => c,
        }
    }

    /// All characters that have the canonical form `k`. Empty if only `k` has it.
    fn orbit(&self, k: u32) -> &[(u32, u32)] {
        let lo = self.by_canon.partition_point(|&(x, _)| x < k);
        let hi = self.by_canon.partition_point(|&(x, _)| x <= k);
        &self.by_canon[lo..hi]
    }

    /// Add each character that is equal to a member of the set when case is ignored.
    pub fn close(&self, set: &CharSet) -> CharSet {
        let mut out = set.clone();
        let mut extra = Vec::new();
        // For a small set, look at the members. For a large set, look at the table.
        let size: u64 = set.ranges().iter().map(|&(lo, hi)| (hi - lo) as u64 + 1).sum();
        if size <= 64 {
            for &(lo, hi) in set.ranges() {
                for c in lo..=hi {
                    extra.extend(self.orbit(self.canon(c)).iter().map(|&(_, x)| (x, x)));
                }
            }
        } else {
            let mut hit: Vec<u32> = self.by_char.iter().filter(|&&(c, _)| set.contains(c)).map(|&(_, k)| k).collect();
            hit.sort_unstable();
            hit.dedup();
            extra.extend(self.by_char.iter().filter(|&&(_, k)| hit.binary_search(&k).is_ok()).map(|&(c, _)| (c, c)));
        }
        if !extra.is_empty() {
            out.add_set(&CharSet::from_ranges(&extra));
        }
        out
    }

    /// Replace each member with its canonical form. This is MaybeSimpleCaseFolding for the v flag.
    pub fn fold(&self, set: &CharSet) -> CharSet {
        let mut remove = Vec::new();
        let mut add = Vec::new();
        for &(c, k) in &self.by_char {
            if c != k && set.contains(c) {
                remove.push((c, c));
                add.push((k, k));
            }
        }
        if remove.is_empty() {
            return set.clone();
        }
        let mut out = set.subtract(&CharSet::from_ranges(&remove));
        out.add_set(&CharSet::from_ranges(&add));
        out
    }

    /// The characters that are not their own canonical form.
    pub fn not_canonical(&self) -> CharSet {
        let v: Vec<(u32, u32)> = self.by_char.iter().filter(|&&(c, k)| c != k).map(|&(c, _)| (c, c)).collect();
        CharSet::from_ranges(&v)
    }
}
