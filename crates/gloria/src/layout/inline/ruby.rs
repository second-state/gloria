//! The layout of the ruby pairs of an inline formatting context (CSS Ruby Annotation Layout 1, sections 3 and 4).
//!
//! The base of a pair is inline content of the line: its text has the units `Word` and `Space` between a
//! `PairOpen` and a `PairClose`. An annotation is a block container with one line. The width of a pair is the
//! width of its widest part. `Gap` units fill the narrower parts, as `ruby-align` says. The line breaks only
//! before a pair or after it.

use super::*;

/// A ruby base with its annotations.
pub(super) struct Pair<'a> {
    /// The inline box of the base. `None` if the stack was low: then the pair is empty.
    pub base: Option<usize>,
    /// A line can break before the pair.
    pub break_before: bool,
    pub width: f32,
    pub align: RubyAlign,
    pub annotations: Vec<Annotation<'a>>,
    pub overhang: RubyOverhang,
    /// The largest parts of the pair that can be above the text before it and after it: the empty space of the base, and
    /// one half of the font size of the annotation.
    pub over: [(f32, f32); 2],
}

pub(super) struct Annotation<'a> {
    pub b: &'a LayoutBox,
    pub under: bool,
    pub dims: Dims,
    pub frag: Option<Fragment>,
    /// The range of its positioned boxes in the list of the layout pass.
    pub abs: (usize, usize),
    /// The distance from the start of the pair to the margin box.
    pub x: f32,
    /// The distance from the baseline of the line up to the top of the margin box.
    pub above: f32,
}

impl<'a> Collector<'a, '_> {
    /// Adds the units of the base of a pair. `place_pairs` lays out the annotations.
    pub(super) fn pair(&mut self, c: &'a LayoutBox, sides: &[bool]) {
        let k = self.pairs.len();
        // The style of the `ruby` box says if a line can break before the base: the space or the text before the
        // pair and the base are in that box.
        let wraps = space_mode(&c.style).wrap;
        let break_before = if self.state.in_word { wraps } else { self.state.space_wraps.unwrap_or(wraps) };
        let annotations: Vec<Annotation> = c.children[1..]
            .iter()
            .zip(sides)
            .map(|(b, under)| Annotation { b, under: *under, dims: Dims::default(), frag: None, abs: (0, 0), x: 0.0, above: 0.0 })
            .collect();
        let bytes = 2 * std::mem::size_of::<Pair>() + annotations.capacity() * std::mem::size_of::<Annotation>();
        crate::layout::meter::add(bytes);
        self.bytes += bytes;
        self.pairs.push(Pair { base: None, break_before, width: 0.0, align: c.style.ruby_align, annotations, overhang: c.style.inherited.text.ruby_overhang, over: [(0.0, 0.0); 2] });
        self.push(Unit::PairOpen(k, None));
        let start = self.units.len();
        // The white space at the two ends of a base goes away.
        self.state.after_space = true;
        if !crate::guard::stack_low() {
            let base = self.boxes.len();
            self.one_line += 1;
            self.collect(&c.children[..1]);
            self.one_line -= 1;
            if let Some(ib) = self.boxes.get_mut(base) {
                ib.pair = Some(k);
                self.pairs[k].base = Some(base);
            }
        }
        self.trim(start);
        // The first text of the base breaks as text of the `ruby` box: the base has `white-space: nowrap`.
        let first = self.units[start..].iter_mut().find_map(|u| match u {
            Unit::Raw { break_before, .. } | Unit::Atomic { break_before, .. } => Some(break_before),
            _ => None,
        });
        if let Some(first) = first {
            *first = break_before;
        }
        self.push(Unit::PairClose(k));
        self.state = SegState { after_space: false, in_word: true, space_wraps: None };
    }

    /// Removes the collapsible space at the end of the units from `start` on.
    pub(super) fn trim(&mut self, start: usize) {
        for i in (start..self.units.len()).rev() {
            match self.units[i] {
                Unit::Open(_) | Unit::Close(_) | Unit::Abs(_) | Unit::Float(_) => {}
                Unit::Space { collapsible: true, .. } => {
                    self.units.remove(i);
                    self.finder.drop_space();
                    return;
                }
                _ => return,
            }
        }
    }
}

/// The width that a unit has on a line.
fn unit_width(u: &Unit, boxes: &[IBox]) -> f32 {
    match u {
        Unit::Word { width, .. } | Unit::Space { width, .. } | Unit::Gap { width, .. } | Unit::Soft(width) => *width,
        Unit::Atomic { frag, dims, .. } => frag.as_ref().map_or(0.0, |f| f.rect.width) + dims.margin.horizontal(),
        Unit::Open(k) => boxes[*k].start_edge(),
        Unit::Close(k) => boxes[*k].end_edge(),
        _ => 0.0,
    }
}

/// Lays out the annotations of the pairs, and gives the pairs their widths. Returns the bytes of the new units
/// (`super::meter`).
pub(super) fn place_pairs<'a>(cx: &mut LayoutCx<'a>, units: &mut Vec<Unit<'a>>, runs: &[Run], boxes: &[IBox<'a>], pairs: &mut [Pair<'a>], cb: Cb) -> usize {
    if pairs.is_empty() {
        return 0;
    }
    let mut bytes = 0;
    let mut out: Vec<Unit<'a>> = Vec::with_capacity(units.len());
    // The pairs that are open: the place of the `PairOpen` unit in `out`, and the width of the base.
    let mut open: Vec<(usize, f32)> = Vec::new();
    for u in std::mem::take(units) {
        match u {
            Unit::PairOpen(..) => open.push((out.len(), 0.0)),
            Unit::PairClose(k) => {
                let Some((from, mut width)) = open.pop() else { continue };
                let pair = &mut pairs[k];
                let mut need = 0.0f32;
                let mut natural: Vec<f32> = Vec::with_capacity(pair.annotations.len());
                let mut size = 0.0;
                for a in &mut pair.annotations {
                    a.dims = cx.dims(&a.b.style, cb.width);
                    let w = cx.intrinsic(a.b).1;
                    natural.push(w);
                    let full = w + a.dims.bp_h() + a.dims.margin.horizontal();
                    if full > need {
                        (need, size) = (full, a.b.style.font_size);
                    }
                }
                if pair.base.is_none() {
                    pair.annotations.clear();
                } else if need > width + 0.01 {
                    // The gaps are in the box of the base.
                    let close = out.pop();
                    // The level of the content of the base: the base is isolated text in the content around it.
                    let rtl = pair.base.is_some_and(|b| boxes[b].b.style.direction == Direction::Rtl);
                    let level = match out[from] {
                        Unit::PairOpen(_, Some(around)) if rtl => (around + 1) | 1,
                        Unit::PairOpen(_, Some(around)) => (around + 2) & !1,
                        _ => 0,
                    };
                    let edges = close.as_ref().map_or(0.0, |c| unit_width(c, boxes)) + unit_width(&out[from + 1], boxes);
                    width = edges + spread(cx, &mut out, from + 2, need - edges, pair.align, level, runs, boxes, &mut bytes);
                    // `space-between` without an opportunity centers the base, and Chrome gives no overhang there.
                    if pair.align != RubyAlign::SpaceBetween {
                        let side = |u: Option<&Unit>| if let Some(Unit::Gap { width, .. }) = u { (*width, size / 2.0) } else { (0.0, 0.0) };
                        pair.over = [side(out.get(from + 2)), side(out.last())];
                    }
                    out.extend(close);
                }
                pair.width = width;
                for (a, natural) in pair.annotations.iter_mut().zip(natural) {
                    let room = (width - a.dims.bp_h() - a.dims.margin.horizontal()).max(natural);
                    // The content of an orthogonal flow does not get the width of the pair.
                    let w = if a.b.kind == BoxKind::Orthogonal { natural } else { room };
                    a.x = if pair.align == RubyAlign::Start { 0.0 } else { (room - w) / 2.0 };
                    let start = cx.abs.len();
                    a.frag = Some(cx.layout_box(a.b, w, cb, None));
                    a.abs = (start, cx.abs.len());
                }
                let first = out[from..].iter().find_map(|u| match u {
                    Unit::Word { break_before, .. } | Unit::Atomic { break_before, .. } => Some(*break_before),
                    _ => None,
                });
                pair.break_before = first.unwrap_or(pair.break_before);
                if let Some(outer) = open.last_mut() {
                    outer.1 += width;
                }
            }
            _ => {
                if let Some(pair) = open.last_mut() {
                    pair.1 += unit_width(&u, boxes);
                }
            }
        }
        out.push(u);
    }
    *units = out;
    bytes + overhang(units, pairs)
}

/// Puts the annotations above the text next to their pairs (`ruby-overhang`, CSS Ruby 1, section 3.4): a `Soft` unit with a
/// negative width before the pair and after it. Thus an annotation does not go over the start or the end of a line.
fn overhang(units: &mut Vec<Unit>, pairs: &[Pair]) -> usize {
    if pairs.iter().all(|p| p.over.iter().all(|o| o.0 <= 0.0)) {
        return 0;
    }
    let part = |pair: &Pair, side: usize, next: Option<&Unit>| {
        let (empty, half) = pair.over[side];
        match next {
            Some(Unit::Space { text, width, .. }) if text != TAB && pair.overhang == RubyOverhang::Spaces => empty.min(*width),
            Some(Unit::Word { width, .. }) if pair.overhang == RubyOverhang::Auto => empty.min(half).min(width / 2.0),
            Some(Unit::Space { text, width, .. }) if text != TAB => empty.min(half).min(*width),
            _ => 0.0,
        }
    };
    let is_edge = |u: &&Unit| !matches!(u, Unit::Open(_) | Unit::Close(_));
    // The places of the new units, and their widths.
    let mut soft: Vec<(usize, f32)> = Vec::new();
    let mut outer: Option<usize> = None;
    for (i, u) in units.iter().enumerate() {
        match u {
            Unit::PairOpen(k, _) if outer.is_none() => {
                outer = Some(*k);
                // The place is after the text: the line can break between the two, and then the unit goes away.
                let Some(at) = units[..i].iter().rposition(|u| is_edge(&u)) else { continue };
                soft.push((at + 1, part(&pairs[*k], 0, units.get(at))));
            }
            Unit::PairClose(k) if outer == Some(*k) => {
                outer = None;
                soft.push((i + 1, part(&pairs[*k], 1, units[i + 1..].iter().find(is_edge))));
            }
            _ => {}
        }
    }
    soft.retain(|s| s.1 > 0.0);
    let bytes = soft.len() * 2 * std::mem::size_of::<Unit>();
    crate::layout::meter::add(bytes);
    let mut next = soft.into_iter().peekable();
    let mut out = Vec::with_capacity(units.len() + next.len());
    for (i, u) in std::mem::take(units).into_iter().enumerate() {
        while let Some((_, width)) = next.next_if(|s| s.0 == i) {
            out.push(Unit::Soft(-width));
        }
        out.push(u);
    }
    *units = out;
    bytes
}

/// What is before a place in the content of a base or of an annotation.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    Space,
    /// A character or a piece that takes space at its two sides.
    Wide,
    Other,
}

/// Makes the units from `from` on as wide as `target`, with gaps at the places that `ruby-align` says. The
/// justification opportunities are at each space and at the two sides of each wide character. `level` is the
/// embedding level of the content. Returns the width of the units.
#[allow(clippy::too_many_arguments)]
pub(super) fn spread<'a>(
    cx: &mut LayoutCx<'a>,
    units: &mut Vec<Unit<'a>>,
    from: usize,
    target: f32,
    align: RubyAlign,
    level: u8,
    runs: &[Run],
    boxes: &[IBox<'a>],
    bytes: &mut usize,
) -> f32 {
    let sum: f32 = units[from..].iter().map(|u| unit_width(u, boxes)).sum();
    if target - sum <= 0.01 {
        return sum;
    }
    let mut grow = |text: usize| {
        let size = 2 * std::mem::size_of::<Unit>() + text.max(crate::layout::meter::BLOCK);
        crate::layout::meter::add(size);
        *bytes += size;
    };
    let tail = units.split_off(from);
    // The places of the gaps in `units`.
    let mut slots: Vec<usize> = Vec::new();
    let mut before = Before::Nothing;
    let mut depth = 0usize;
    let spaced = matches!(align, RubyAlign::SpaceAround | RubyAlign::SpaceBetween);
    for u in tail {
        // The pass is above its limit: the page does not use the result.
        if crate::layout::meter::over() {
            units.push(u);
            continue;
        }
        let mut slot = |units: &mut Vec<Unit<'a>>, before: Before, wide: bool, level: u8, grow: &mut dyn FnMut(usize)| {
            if spaced && (before == Before::Space || before == Before::Wide || (wide && before != Before::Nothing)) {
                // The gap is outside of the inline boxes that start here.
                let opens = units[from..].iter().rev().take_while(|u| matches!(u, Unit::Open(_))).count();
                let at = units.len() - opens;
                slots.push(at);
                units.insert(at, Unit::Gap { width: 0.0, level });
                grow(0);
            }
        };
        match u {
            Unit::PairOpen(..) => {
                if depth == 0 {
                    slot(units, before, true, level, &mut grow);
                }
                depth += 1;
                units.push(u);
            }
            Unit::PairClose(_) => {
                depth -= 1;
                before = Before::Wide;
                units.push(u);
            }
            _ if depth > 0 => units.push(u),
            Unit::Word { text, width, run, level, src, .. } => {
                let mut cuts = vec![0];
                let mut last = None;
                for (at, c) in text.char_indices() {
                    if last.is_some_and(|l| spaced && cluster_start(l, c) && (is_wide(l) || is_wide(c))) {
                        cuts.push(at);
                    }
                    last = Some(c);
                }
                for (i, &at) in cuts.iter().enumerate() {
                    let end = cuts.get(i + 1).copied().unwrap_or(text.len());
                    let part = &text[at..end];
                    slot(units, before, part.chars().next().is_some_and(is_wide), level, &mut grow);
                    let width = if cuts.len() == 1 { width } else { cx.measure(&runs[run].style, part) };
                    let src = (src_at(src, text.len(), at), src_at(src, text.len(), end));
                    if i > 0 {
                        grow(part.len());
                    }
                    units.push(Unit::Word { text: part.to_string(), width, run, break_before: i == 0, level, src, shy: false });
                    before = if part.chars().next_back().is_some_and(is_wide) { Before::Wide } else { Before::Other };
                }
            }
            Unit::Space { .. } => {
                before = Before::Space;
                units.push(u);
            }
            Unit::Atomic { level, .. } => {
                slot(units, before, false, level, &mut grow);
                before = Before::Other;
                units.push(u);
            }
            _ => units.push(u),
        }
    }
    let sum: f32 = units[from..].iter().map(|u| unit_width(u, boxes)).sum();
    let free = target - sum;
    if free <= 0.01 {
        return sum;
    }
    let count = slots.len() as f32;
    let (lead, gap, trail) = match align {
        RubyAlign::Start => (0.0, 0.0, free),
        RubyAlign::SpaceBetween if count > 0.0 => (0.0, free / count, 0.0),
        RubyAlign::Center | RubyAlign::SpaceBetween => (free / 2.0, 0.0, free / 2.0),
        RubyAlign::SpaceAround => {
            let gap = free / (count + 1.0);
            (gap / 2.0, gap, gap / 2.0)
        }
    };
    for at in slots {
        if let Unit::Gap { width, .. } = &mut units[at] {
            *width = gap;
        }
    }
    if trail > 0.0 {
        units.push(Unit::Gap { width: trail, level });
        grow(0);
    }
    if lead > 0.0 {
        units.insert(from, Unit::Gap { width: lead, level });
        grow(0);
    }
    target
}

/// How far content goes above the baseline of its line and below it.
#[derive(Clone, Copy)]
pub(super) struct Extent {
    pub top: f32,
    pub bottom: f32,
}

impl Extent {
    pub const EMPTY: Extent = Extent { top: f32::MIN, bottom: f32::MIN };

    pub fn add(&mut self, o: Extent) {
        self.top = self.top.max(o.top);
        self.bottom = self.bottom.max(o.bottom);
    }

    /// The same extent after a move up.
    pub fn shift(&mut self, up: f32) {
        self.top += up;
        self.bottom -= up;
    }

    /// The ascent and the descent that a box needs on its line. `(a, d)` is the room that `line-height` gives.
    /// The annotations do not change it, unless it has less room than the content needs: then the box gets the
    /// missing room, first at the top (CSS Ruby 1, section 3.4). Thus equal lines do not overlap.
    pub fn room(self, a: f32, d: f32) -> (f32, f32) {
        let lack = self.top + self.bottom - a - d;
        if lack <= 0.0 {
            return (a, d);
        }
        let up = (self.top - a).clamp(0.0, lack);
        (a + up, d + lack - up)
    }
}

impl Pair<'_> {
    /// Puts the annotations above the base and below it. `extent` is the extent of the base; it grows.
    pub fn stack(&mut self, extent: &mut Extent) {
        if extent.top == f32::MIN {
            return;
        }
        for a in &mut self.annotations {
            let height = a.frag.as_ref().map_or(0.0, |f| f.rect.height) + a.dims.margin.vertical();
            if a.under {
                a.above = -extent.bottom;
                extent.bottom += height;
            } else {
                extent.top += height;
                a.above = extent.top;
            }
        }
    }
}
