//! `hanging-punctuation` (CSS Text 3, section 9.2): a mark at the edge of a line is outside of the line box. It does not
//! count for the line breaks, for the alignment, and for the justification.

use super::*;
use gloria_js::unicode::in_category;

/// An opening bracket or a quote.
fn opens(c: char) -> bool {
    matches!(c, '\'' | '"') || ["Ps", "Pi", "Pf"].iter().any(|category| in_category(category, c))
}

/// A closing bracket or a quote.
fn closes(c: char) -> bool {
    matches!(c, '\'' | '"') || ["Pe", "Pi", "Pf"].iter().any(|category| in_category(category, c))
}

/// A stop or a comma.
fn stops(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '\u{60C}' | '\u{6D4}' | '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}' | '\u{FE50}' | '\u{FE51}' | '\u{FE52}' | '\u{FF61}'
            | '\u{FF64}'
    )
}

/// True if the unit can be between a hanging mark and the edge of the line: it has no text, and no border and no
/// padding in the direction of the line.
fn no_edge(unit: &Unit, boxes: &[IBox]) -> bool {
    match unit {
        Unit::Open(k) => boxes[*k].start_edge() == 0.0,
        Unit::Close(k) => boxes[*k].end_edge() == 0.0,
        Unit::Space { solid, collapsible, .. } => *collapsible && !solid,
        Unit::Abs(_) | Unit::Float(_) | Unit::Done | Unit::Newline(..) => true,
        _ => false,
    }
}

fn has_text(unit: &Unit) -> bool {
    matches!(unit, Unit::Word { .. } | Unit::Raw { .. } | Unit::Atomic { .. } | Unit::PairOpen(..) | Unit::PairClose(_) | Unit::Gap { .. })
        || matches!(unit, Unit::Space { solid, collapsible, .. } if *solid || !collapsible)
}

/// The width of the mark at the start of the first line of a block container that hangs. `units` starts with the first
/// unit of the line.
pub(super) fn start(cx: &mut LayoutCx, units: &[Unit], runs: &[Run], boxes: &[IBox]) -> f32 {
    for unit in units {
        if let Unit::Word { text, run, .. } = unit {
            let style = &runs[*run].style;
            let Some(c) = text.chars().next().filter(|c| style.inherited.text.hanging.first() && opens(*c)) else { return 0.0 };
            return cx.measure(style, c.encode_utf8(&mut [0; 4]));
        }
        if !no_edge(unit, boxes) {
            return 0.0;
        }
    }
    0.0
}

/// The width of the mark at the end of the word `at` that hangs if the line ends after the word. `full` is true if the
/// word does not fit into the line without that.
pub(super) fn end(cx: &mut LayoutCx, units: &[Unit], runs: &[Run], boxes: &[IBox], at: usize, full: bool) -> f32 {
    let Some(Unit::Word { text, run, .. }) = units.get(at) else { return 0.0 };
    let style = &runs[*run].style;
    let hanging = style.inherited.text.hanging;
    if hanging == HangingPunctuation::NONE {
        return 0.0;
    }
    let Some(c) = text.chars().next_back() else { return 0.0 };
    let stop = stops(c) && (hanging.force_end() || (full && hanging.allow_end()));
    if !stop && !(hanging.last() && closes(c)) {
        return 0.0;
    }
    // The units up to the next text, which is on the next line.
    let rest = &units[at + 1..];
    let next = rest.iter().position(has_text);
    if (!stop && next.is_some()) || !rest[..next.unwrap_or(rest.len())].iter().all(|u| no_edge(u, boxes)) {
        return 0.0;
    }
    cx.measure(style, c.encode_utf8(&mut [0; 4]))
}
