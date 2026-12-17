//! The first line of a block container with a `::first-line` style (CSS Pseudo-Elements 4, section 2.1).
//!
//! The boxes have two styles: the usual one, and one for the first line (`LayoutBox::line`). Thus the content has units
//! two times. `prepare` makes the units of the first line, and the line breaks as each line does. `resume` makes the
//! units of the other lines, and it finds the place where the first line ended. The atomic inlines and the floats have
//! one layout.

use super::*;

/// The content of an inline formatting context as units.
pub(super) struct Prepared<'a> {
    pub units: Vec<Unit<'a>>,
    pub runs: Vec<Run>,
    pub boxes: Vec<IBox<'a>>,
    pub pairs: Vec<Pair<'a>>,
    /// The bytes that the layout pass counts for it (`super::super::meter`).
    pub bytes: usize,
    /// The level of each paragraph.
    pub levels: Vec<u8>,
    pub contained: Vec<(*const LayoutBox, usize)>,
    pub texts: Vec<(usize, u32, &'a LineText)>,
}

/// An atomic inline that has its layout.
type Placed = (Option<Fragment>, Dims, (usize, usize));

/// The parts of the content that have their layout when the first line is complete.
pub(super) struct Rest {
    pub atoms: std::vec::IntoIter<Placed>,
    /// For each float: true if the first line placed it.
    pub floats: std::vec::IntoIter<bool>,
}

pub(super) fn prepare<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, width: f32, cb: Cb, on_first_line: bool, rest: Option<Rest>) -> Prepared<'a> {
    // The finder of the layout pass keeps its lists from one inline formatting context to the next. A context
    // in an atomic inline of this one makes its own.
    let finder = std::mem::take(&mut cx.finder);
    let annotation = b.style.display == Display::RubyText;
    let parent_wraps = space_mode(&b.style).wrap;
    let mut col = Collector {
        cx,
        units: Vec::new(),
        runs: Vec::new(),
        boxes: Vec::new(),
        pairs: Vec::new(),
        one_line: usize::from(annotation),
        central: is_central(&b.style),
        state: SegState { after_space: true, in_word: false, space_wraps: None },
        finder,
        cb,
        available: width,
        parent_wraps,
        bytes: 0,
        containers: [None; 2],
        contained: Vec::new(),
        on_first_line,
        rest,
        texts: Vec::new(),
    };
    col.collect(&b.children);
    if annotation {
        col.trim(0);
    }
    let Collector { mut units, runs, boxes, mut pairs, mut bytes, mut finder, contained, texts, .. } = col;
    bytes += split_words(cx, &mut units, &runs, &mut finder);
    bytes += autospace::add(cx, &mut units, &runs);
    finder.clear();
    cx.finder = finder;
    let (levels, bidi_bytes) = resolve_bidi(cx, &mut units, &runs, &boxes, &b.style);
    bytes += bidi_bytes + place_pairs(cx, &mut units, &runs, &boxes, &mut pairs, cb);
    if annotation && width.is_finite() && !cx.is_sizing() {
        // The annotation has the width of its pair.
        let level = levels.first().copied().unwrap_or(0);
        spread(cx, &mut units, 0, width, b.style.ruby_align, level, &runs, &boxes, &mut bytes);
    }
    Prepared { units, runs, boxes, pairs, bytes, levels, contained, texts }
}

/// The units for the lines after the first line, and the index of the first unit of the second line. The first line
/// ended before `old.units[end]`.
pub(super) fn resume<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, width: f32, cb: Cb, mut old: Prepared<'a>, end: usize) -> (Prepared<'a>, usize) {
    // The end of the first line: the number of its units that are not text, and the end of the text after the last one.
    let (mut others, mut text, mut pairs) = (0, None, 0);
    for u in &old.units[..end] {
        match u {
            Unit::Word { run, src, .. } | Unit::Space { run, src, .. } => text = Some((*run, src.1)),
            Unit::Raw { .. } | Unit::Gap { .. } | Unit::Soft(_) => {}
            _ => {
                pairs += usize::from(matches!(u, Unit::PairOpen(..)));
                others += 1;
                text = None;
            }
        }
    }
    if let Some((run, at)) = &mut text {
        // The text of the first line can have other offsets.
        if let Some((_, start, line)) = old.texts.iter().find(|t| t.0 == *run) {
            *at = start + line.usual((*at - start) as usize) as u32;
        }
    }
    let (mut atoms, mut floats) = (Vec::new(), Vec::new());
    for u in &mut old.units {
        match u {
            Unit::Atomic { frag, dims, abs, .. } => atoms.push((frag.take(), *dims, *abs)),
            Unit::Float(_) => floats.push(false),
            Unit::Done => floats.push(true),
            _ => {}
        }
    }
    // Each annotation has its positioned boxes one time: in the list of the layout of the line that it is on.
    drop_abs(cx, &mut old.pairs, pairs..usize::MAX);
    crate::layout::meter::sub(old.bytes);
    drop(old);
    let mut new = prepare(cx, b, width, cb, false, Some(Rest { atoms: atoms.into_iter(), floats: floats.into_iter() }));
    drop_abs(cx, &mut new.pairs, 0..pairs);
    let mut i = 0;
    while others > 0 && i < new.units.len() {
        others -= usize::from(!matches!(new.units[i], Unit::Word { .. } | Unit::Space { .. } | Unit::Raw { .. } | Unit::Gap { .. } | Unit::Soft(_)));
        i += 1;
    }
    let Some((of_run, at)) = text else { return (new, i) };
    while let Some(unit) = new.units.get(i) {
        let (Unit::Word { run, src, .. } | Unit::Space { run, src, .. }) = unit else {
            if matches!(unit, Unit::Soft(_)) {
                i += 1;
                continue;
            }
            break;
        };
        if *run > of_run || (*run == of_run && src.1 > at) {
            break;
        }
        i += 1;
    }
    // The first line ended in a word (`overflow-wrap`).
    if let Some(Unit::Word { text, width, run, break_before, src, .. }) = new.units.get_mut(i).filter(|u| matches!(u, Unit::Word { run, .. } if *run == of_run)) {
        if src.0 < at {
            let mut cut = ((at - src.0) as usize).min(text.len());
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            *text = text.split_off(cut);
            *width = cx.measure(&new.runs[*run].style, text);
            *break_before = true;
            src.0 = at;
        }
    }
    (new, i)
}

/// Removes the positioned boxes of the annotations of some pairs from the list of the layout pass.
fn drop_abs(cx: &mut LayoutCx, pairs: &mut [Pair], which: std::ops::Range<usize>) {
    let mut all: Vec<(usize, &mut (usize, usize))> =
        pairs.iter_mut().enumerate().flat_map(|(k, p)| p.annotations.iter_mut().map(move |a| (k, &mut a.abs))).filter(|(_, abs)| abs.0 < abs.1).collect();
    // A pair in the base of another pair has its annotations before the annotations of the other pair.
    all.sort_by_key(|(_, abs)| abs.0);
    let mut removed = 0;
    for (k, abs) in all {
        *abs = (abs.0 - removed, abs.1 - removed);
        if which.contains(&k) {
            cx.abs.drain(abs.0..abs.1);
            removed += abs.1 - abs.0;
            abs.1 = abs.0;
        }
    }
}
