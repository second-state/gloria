//! Unicode normalization: NFC, NFD, NFKC, and NFKD (Unicode Standard Annex 15).
//!
//! The input and the result are UTF-16. A surrogate without a partner is a code point with no mapping. It stays as it is.
//! The tables are in `normalize_tables.rs`. `scripts/gen-normalize-tables.py` generates them.

use crate::normalize_tables::{CCC, COMP, DECOMP_DATA, DECOMP_KEYS, DECOMP_OFFS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

// The constants of the Hangul syllable algorithm (Unicode Standard, section 3.12).
const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// The canonical combining class of a code point.
pub(crate) fn ccc(c: u32) -> u8 {
    if c < 0x300 {
        return 0;
    }
    let found = CCC.binary_search_by(|&(lo, hi, _)| {
        if c < lo {
            std::cmp::Ordering::Greater
        } else if c > hi {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    });
    found.map_or(0, |i| CCC[i].2)
}

/// Read the code points of UTF-16 text. A surrogate without a partner is one code point.
fn code_points(s: &[u16]) -> impl Iterator<Item = u32> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        let c = *s.get(i)? as u32;
        i += 1;
        if (0xD800..0xDC00).contains(&c) {
            if let Some(&low @ 0xDC00..=0xDFFF) = s.get(i) {
                i += 1;
                return Some(0x10000 + ((c - 0xD800) << 10) + (low as u32 - 0xDC00));
            }
        }
        Some(c)
    })
}

fn push_utf16(out: &mut Vec<u16>, c: u32) {
    if c >= 0x10000 {
        let c = c - 0x10000;
        out.push(0xD800 + (c >> 10) as u16);
        out.push(0xDC00 + (c & 0x3FF) as u16);
    } else {
        out.push(c as u16);
    }
}

/// Add the full decomposition of `c` to `out`. `compat` also uses the compatibility mappings.
pub(crate) fn decompose(c: u32, compat: bool, out: &mut Vec<u32>) {
    if c < 0xA0 {
        out.push(c);
        return;
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&c) {
        let s = c - S_BASE;
        out.push(L_BASE + s / N_COUNT);
        out.push(V_BASE + (s % N_COUNT) / T_COUNT);
        if !s.is_multiple_of(T_COUNT) {
            out.push(T_BASE + s % T_COUNT);
        }
        return;
    }
    if let Ok(i) = DECOMP_KEYS.binary_search_by_key(&c, |k| k >> 11) {
        let key = DECOMP_KEYS[i];
        if compat || key & (1 << 10) == 0 {
            let start = DECOMP_OFFS[i] as usize;
            let len = (key & 0x3FF) as usize;
            // A mapping can contain a code point that has a mapping. The depth is small.
            for d in code_points(&DECOMP_DATA[start..start + len]) {
                decompose(d, compat, out);
            }
            return;
        }
    }
    out.push(c);
}

/// Put each sequence of code points that have a combining class into the order of the classes. The sort is stable.
pub(crate) fn reorder(cps: &mut [u32]) {
    let mut i = 0;
    while i < cps.len() {
        if ccc(cps[i]) == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < cps.len() && ccc(cps[i]) != 0 {
            i += 1;
        }
        cps[start..i].sort_by_key(|&c| ccc(c));
    }
}

/// The primary composite of a pair, if there is one.
fn compose_pair(a: u32, b: u32) -> Option<u32> {
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return Some(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE).is_multiple_of(T_COUNT) && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return Some(a + (b - T_BASE));
    }
    COMP.binary_search_by_key(&(a, b), |&(x, y, _)| (x, y)).ok().map(|i| COMP[i].2)
}

/// The canonical composition algorithm. The input is in canonical order.
fn compose(cps: &mut Vec<u32>) {
    let mut out = 0;
    // The index in the result of the last starter, and the class of the last code point after it.
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;
    for i in 0..cps.len() {
        let c = cps[i];
        let class = ccc(c);
        if let Some(s) = starter {
            // A code point between the starter and `c` blocks `c` when its class is not lower than the class of `c`.
            let adjacent = out == s + 1;
            if adjacent || (last_class != 0 && last_class < class) {
                if let Some(p) = compose_pair(cps[s], c) {
                    cps[s] = p;
                    continue;
                }
            }
        }
        if class == 0 {
            starter = Some(out);
        }
        last_class = class;
        cps[out] = c;
        out += 1;
    }
    cps.truncate(out);
}

/// Normalize UTF-16 text.
pub fn normalize(s: &[u16], form: Form) -> Vec<u16> {
    // Text below U+00C0 has no mapping and no combining class in the canonical forms. Below U+00A0 also in the compatibility forms.
    let limit = if matches!(form, Form::Nfc | Form::Nfd) { 0xC0 } else { 0xA0 };
    if s.iter().all(|&c| c < limit) {
        return s.to_vec();
    }
    let compat = matches!(form, Form::Nfkc | Form::Nfkd);
    let mut cps = Vec::with_capacity(s.len());
    for c in code_points(s) {
        decompose(c, compat, &mut cps);
    }
    reorder(&mut cps);
    if matches!(form, Form::Nfc | Form::Nfkc) {
        compose(&mut cps);
    }
    let mut out = Vec::with_capacity(cps.len());
    for c in cps {
        push_utf16(&mut out, c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str, form: Form) -> String {
        String::from_utf16(&normalize(&s.encode_utf16().collect::<Vec<_>>(), form)).unwrap()
    }

    #[test]
    fn the_four_forms() {
        // U+1E9B U+0323: the example of the four forms in Unicode Standard Annex 15.
        let s = "\u{1E9B}\u{0323}";
        assert_eq!(n(s, Form::Nfc), "\u{1E9B}\u{0323}");
        assert_eq!(n(s, Form::Nfd), "\u{017F}\u{0323}\u{0307}");
        assert_eq!(n(s, Form::Nfkc), "\u{1E69}");
        assert_eq!(n(s, Form::Nfkd), "s\u{0323}\u{0307}");
    }

    #[test]
    fn hangul_and_exclusions() {
        assert_eq!(n("\u{AC01}", Form::Nfd), "\u{1100}\u{1161}\u{11A8}");
        assert_eq!(n("\u{1100}\u{1161}\u{11A8}", Form::Nfc), "\u{AC01}");
        // U+0958 is a composition exclusion.
        assert_eq!(n("\u{0958}", Form::Nfc), "\u{0915}\u{093C}");
        // A singleton: the Angstrom sign.
        assert_eq!(n("\u{212B}", Form::Nfc), "\u{00C5}");
        // A mark with a lower class between the starter and the mark does not block the composition.
        assert_eq!(n("a\u{0323}\u{0302}", Form::Nfc), "\u{1EAD}");
        // A mark with the same class blocks it.
        assert_eq!(n("a\u{0308}\u{0302}", Form::Nfc), "\u{00E4}\u{0302}");
    }

    #[test]
    fn lone_surrogate_stays() {
        let s = [0xD800u16, 0x0041, 0x030A];
        assert_eq!(normalize(&s, Form::Nfc), vec![0xD800, 0x00C5]);
    }
}
