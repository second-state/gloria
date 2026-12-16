//! `text-autospace: normal` (CSS Text 4, section 8.1): the space between an ideograph and a letter or a digit.
//!
//! A `Soft` unit after the first of the two characters has the space. It has no text, and it goes away at the end of a
//! line. The size and the classes are the ones of Chrome, which a small page measured.

use super::*;
use gloria_js::unicode::in_category;

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Ideograph,
    Letter,
    Other,
}

/// The characters that count as ideographs. Hangul, the kana, and the bopomofo are in it, and the halfwidth forms and the
/// fullwidth forms are not.
#[rustfmt::skip]
const IDEOGRAPHS: [(u32, u32); 44] = [
    (0x2C7, 0x2C7), (0x2C9, 0x2CB), (0x2D9, 0x2D9), (0x2EA, 0x2EB), (0x1100, 0x11FF), (0x3005, 0x3007),
    (0x3013, 0x3013), (0x3021, 0x3029), (0x3031, 0x3035), (0x3038, 0x303C), (0x3041, 0x3096), (0x309B, 0x309F),
    (0x30A1, 0x30FA), (0x30FC, 0x30FF), (0x3105, 0x312F), (0x3131, 0x318E), (0x31A0, 0x31BF), (0x31F0, 0x31FF),
    (0x3400, 0x4DBF), (0x4E00, 0xA48C), (0xA960, 0xA97C), (0xAC00, 0xD7A3), (0xD7B0, 0xD7C6), (0xD7CB, 0xD7FB),
    (0xF900, 0xFA6D), (0xFA70, 0xFAD9), (0x16FE0, 0x16FE1), (0x16FE3, 0x16FE3), (0x16FF2, 0x16FF6),
    (0x17000, 0x18CD5), (0x18CFF, 0x18D1E), (0x18D80, 0x18DF2), (0x1AFF0, 0x1AFF3), (0x1AFF5, 0x1AFFB),
    (0x1AFFD, 0x1AFFE), (0x1B000, 0x1B122), (0x1B132, 0x1B132), (0x1B150, 0x1B152), (0x1B155, 0x1B155),
    (0x1B164, 0x1B167), (0x1B170, 0x1B2FB), (0x20000, 0x2EE40), (0x2F800, 0x2FA00), (0x30000, 0x323AF),
];

fn class(c: char) -> Class {
    let code = c as u32;
    if c.is_ascii() {
        return if c.is_ascii_alphanumeric() { Class::Letter } else { Class::Other };
    }
    let at = IDEOGRAPHS.partition_point(|r| r.1 < code);
    if IDEOGRAPHS.get(at).is_some_and(|r| r.0 <= code) {
        return Class::Ideograph;
    }
    if !(0xFF00..0xFFF0).contains(&code) && (in_category("L", c) || in_category("Nd", c)) { Class::Letter } else { Class::Other }
}

/// Puts the spaces into the units. Returns the bytes of the new units (`super::meter`).
pub(super) fn add<'a>(cx: &mut LayoutCx<'a>, units: &mut Vec<Unit<'a>>, runs: &[Run]) -> usize {
    let applies = |run: usize| runs[run].style.inherited.text.autospace == TextAutospace::Normal;
    if !(0..runs.len()).any(applies) {
        return 0;
    }
    let mut bytes = 0;
    let mut grow = |text: usize| {
        let size = 2 * std::mem::size_of::<Unit>() + text.max(crate::layout::meter::BLOCK);
        crate::layout::meter::add(size);
        bytes += size;
    };
    let mut out: Vec<Unit<'a>> = Vec::with_capacity(units.len());
    // The last character: its class, its run, and the place after its unit in `out`.
    let mut last: Option<(Class, usize, usize)> = None;
    let apart = |a: Class, b: Class| matches!((a, b), (Class::Ideograph, Class::Letter) | (Class::Letter, Class::Ideograph));
    for u in std::mem::take(units) {
        // The pass is above its limit: the page does not use the result.
        if crate::layout::meter::over() {
            break;
        }
        match u {
            Unit::Word { text, width, run, break_before, level, src, shy } if applies(run) => {
                let mut cuts = vec![0];
                let mut before = None;
                let mut first = None;
                for (at, c) in text.char_indices() {
                    // A mark has the class of its base.
                    if before.is_some() && !c.is_ascii() && in_category("M", c) {
                        continue;
                    }
                    let class = class(c);
                    first.get_or_insert(class);
                    if before.is_some_and(|b| apart(b, class)) {
                        cuts.push(at);
                    }
                    before = Some(class);
                }
                let space = runs[run].style.font_size / 8.0;
                if let (Some((class, of, at)), Some(first)) = (last, first) {
                    if apart(class, first) {
                        grow(0);
                        out.insert(at, Unit::Soft(runs[of].style.font_size / 8.0));
                    }
                }
                if cuts.len() == 1 {
                    out.push(Unit::Word { text, width, run, break_before, level, src, shy });
                } else {
                    for (i, &at) in cuts.iter().enumerate() {
                        let end = cuts.get(i + 1).copied().unwrap_or(text.len());
                        let part = text[at..end].to_string();
                        if i > 0 {
                            grow(0);
                            out.push(Unit::Soft(space));
                        }
                        grow(part.capacity());
                        let width = cx.measure(&runs[run].style, &part);
                        let src = (src_at(src, text.len(), at), src_at(src, text.len(), end));
                        out.push(Unit::Word { text: part, width, run, break_before: break_before && i == 0, level, src, shy: shy && end == text.len() });
                    }
                }
                last = before.map(|class| (class, run, out.len()));
            }
            // The space goes over the edges of inline boxes.
            Unit::Open(_) | Unit::Close(_) | Unit::Abs(_) | Unit::Float(_) | Unit::Done => out.push(u),
            _ => {
                last = None;
                out.push(u);
            }
        }
    }
    *units = out;
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_classes_are_the_ones_of_chrome() {
        assert!(IDEOGRAPHS.windows(2).all(|w| w[0].1 < w[1].0));
        for c in "\u{4E2D}\u{3042}\u{30AB}\u{AC00}\u{20000}\u{3105}".chars() {
            assert!(class(c) == Class::Ideograph, "{c}");
        }
        for c in "a1\u{E9}\u{5D0}\u{663}".chars() {
            assert!(class(c) == Class::Letter, "{c}");
        }
        for c in "\u{3002}\u{FF21}\u{FF76}(\u{20}\u{200B}".chars() {
            assert!(class(c) == Class::Other, "{c}");
        }
    }
}
