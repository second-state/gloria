//! Multi-column layout (CSS Multi-column Layout Level 1).
//!
//! The container lays out its content one time, as one block formatting context that has the width of a column
//! and no end: the strip. Then it finds the places where the strip can break, selects the breaks for the height
//! of the columns, and cuts the fragment tree of the strip into the columns. The content has one layout for each
//! container, also when the columns balance: only the selection of the breaks runs more than one time.
//!
//! The strip has three kinds of places:
//!
//! - An atom does not break: a line box, a replaced box, a float, and each box
//!   that is not a block container in normal flow (a flex container, a grid, a table, a multi-column container).
//!   The top border and the top padding of a block are one atom with the first line of the block.
//! - A slice breaks at each position: the part of a block that has no content.
//! - The other places are margins between boxes. A column does not start in a margin, so a margin at a break
//!   goes away.
//!
//! Some breaks are bad (`Appeal`): `break-before`, `break-after`, `break-inside`, `orphans`, and `widows` do not want
//! them. A column ends at the last place that is better, if it has one.

use super::float::FloatCtx;
use super::fragment::{BoxContent, FragKind, Fragment};
use super::gaps::{EDGE, Gaps, MAX_CELLS, Piece};
use super::tree::{BoxKind, Fieldset, LayoutBox};
use super::{BoxHeight, meter, Cb, LayoutCx};
use crate::geom::{Point, Rect, Size as GSize};
use crate::style::*;
use std::cell::Cell;

/// The largest number of columns of one container, and the largest used value of `column-count`. The content
/// after the last break stays in the last column.
pub const MAX_COLUMNS: usize = 1000;

/// The number of heights that the search for the balanced height tries, and the number of heights by halves after them.
const BALANCE_STEPS: usize = 64;
const HALVES: usize = 16;

/// The smallest step of that search in pixels.
const SMALL_STEP: f32 = 1.0 / 64.0;

/// True if the box is a multi-column container.
pub(super) fn applies(b: &LayoutBox) -> bool {
    matches!(b.kind, BoxKind::Block | BoxKind::Cell | BoxKind::Caption) && b.control.is_none() && b.fieldset != Fieldset::Legend && b.style.is_multicol()
}

/// The used gap between two columns. `normal` is 1em.
fn used_gap(style: &ComputedStyle, available: f32) -> f32 {
    let gap = if style.column_gap.is_normal() { style.font_size } else { style.column_gap.resolve(available) };
    gap.max(0.0)
}

/// The number of the columns, the width of a column, and the gap, for a content box with the width `available`
/// (section 3, the pseudo-algorithm).
pub fn columns(style: &ComputedStyle, available: f32) -> (usize, f32, f32) {
    let gap = used_gap(style, available);
    let width = match &style.column_width {
        Size::Lp(lp) => Some(lp.px.max(1.0)),
        _ => None,
    };
    let count = style.column_count.map(|n| (n.max(1) as usize).min(MAX_COLUMNS));
    let fit = |w: f32| (((available + gap) / (w + gap)).floor().max(1.0) as usize).min(MAX_COLUMNS);
    let n = match (width, count) {
        (None, Some(n)) => n,
        (Some(w), None) => fit(w),
        (Some(w), Some(n)) => n.min(fit(w)),
        (None, None) => 1,
    };
    let w = match width {
        None => (available - (n as f32 - 1.0) * gap) / n as f32,
        Some(_) => (available + gap) / n as f32 - gap,
    };
    (n, w.max(0.0), gap)
}

/// The min-content and max-content widths of a container whose content has the widths `content`.
pub(super) fn intrinsic(style: &ComputedStyle, content: (f32, f32)) -> (f32, f32) {
    // A percentage of a width that is not known is zero.
    let gap = used_gap(style, 0.0);
    let (min, max) = match &style.column_width {
        Size::Lp(lp) => (content.0.min(lp.px), content.1.max(lp.px)),
        _ => content,
    };
    match style.column_count {
        Some(n) => {
            let n = (n.max(1) as usize).min(MAX_COLUMNS) as f32;
            (min * n + (n - 1.0) * gap, max * n + (n - 1.0) * gap)
        }
        None => (min, max),
    }
}

/// A part of the strip, from `top` to `bottom`.
#[derive(Clone, Copy, Debug)]
struct Seg {
    top: f32,
    bottom: f32,
}

/// The places of the strip where it can break. After `normalize`, each list is in order and its parts do not overlap.
#[derive(Default)]
struct Strip {
    atoms: Vec<Seg>,
    slices: Vec<Seg>,
    /// The positions of `break-before: column` and `break-after: column`.
    forced: Vec<f32>,
    /// The tops of the boxes with a break before them that `break-before` or `break-after` does not want.
    avoid: Vec<f32>,
    /// The boxes with `break-inside: avoid`, and the same list without the ones in another one.
    nested: Vec<Seg>,
    whole: Vec<Seg>,
    /// The blocks with two or more lines for which `orphans` or `widows` is more than one, and the tops of their lines.
    blocks: Vec<Block>,
    lines: Vec<f32>,
    /// The atoms and the slices before `normalize` made them one.
    parts: Vec<Seg>,
    /// The number of places that the search for better breaks read.
    places: Cell<usize>,
}

/// The lines of a block container.
struct Block {
    /// The place of the first line in `Strip::lines`, and the number of the lines.
    first: usize,
    count: usize,
    orphans: usize,
    widows: usize,
}

/// How good a break is (CSS Fragmentation 3, section 4.4). The last one is the best.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Appeal {
    /// `break-before`, `break-after`, or `break-inside` does not want it.
    Avoided,
    /// The block has too few lines before it or after it.
    Lines,
    Perfect,
}

/// The number of places that the search for better breaks reads for one container. After it, each break is where the
/// content does not fit.
const MAX_PLACES: usize = 256 * 1024;

/// The number of boxes with `break-inside: avoid` in one column that the search reads.
const MAX_PLACES_IN_COLUMN: usize = 1000;

/// The columns that `Strip::fill` made.
struct Filled {
    tops: Vec<f32>,
    /// One of the breaks is not a good one.
    bad: bool,
    /// The smallest height with which more content fits into one of the columns.
    next: f32,
}

/// What `collect` found in one fragment: the first part (the one with the smallest top) and the largest bottom.
#[derive(Clone, Copy)]
struct Found {
    top: f32,
    first_bottom: f32,
    first_atom: bool,
    bottom: f32,
    /// The box, or its first content, does not want a break before it. The same for the end and a break after it.
    avoid: (bool, bool),
}

/// True if the columns can cut the fragment: a block container in normal flow that shows its overflow.
fn breakable(f: &Fragment) -> bool {
    let FragKind::Box(b) = &f.kind else { return false };
    let s = &b.style;
    b.role == "block"
        && !b.inline
        && b.content == BoxContent::None
        && !s.is_floating()
        && !s.is_out_of_flow()
        && !s.clips_overflow()
        && !s.has_transform()
        && !s.makes_space()
        && !s.has_filter()
        && !s.containment(false).has(Contain::SIZE | Contain::INLINE_SIZE)
}

/// Adds the atoms, the slices, and the forced breaks of a fragment. `oy` is the position of the border box of
/// the parent fragment in the strip.
fn collect(f: &Fragment, oy: f32, strip: &mut Strip) -> Option<Found> {
    let top = oy + f.rect.y;
    let bottom = top + f.rect.height;
    // The box has siblings in normal flow.
    let mut flows = false;
    let mut avoid = (false, false);
    if let Some(b) = f.as_box() {
        if b.style.is_out_of_flow() {
            return None;
        }
        if !b.inline && !b.style.is_floating() {
            flows = true;
            avoid = (b.style.break_before.avoids_column(), b.style.break_after.avoids_column());
            if b.style.break_before == BreakBetween::Column {
                strip.forced.push(top);
            }
            if b.style.break_after == BreakBetween::Column {
                strip.forced.push(bottom);
            }
        }
    }
    let size = bottom > top;
    // The stack is low (`gloria_js::guard`): the fragment does not break.
    if !breakable(f) || crate::guard::stack_low() {
        if !size {
            return None;
        }
        strip.atoms.push(Seg { top, bottom });
        return Some(Found { top, first_bottom: bottom, first_atom: true, bottom, avoid });
    }
    if size && f.as_box().is_some_and(|b| b.style.break_inside.avoids_column()) {
        strip.nested.push(Seg { top, bottom });
    }
    if let Some(b) = f.as_box() {
        strip.block(&b.style, f.children.iter(), top);
    }
    let (inner, ends) = strip.children(f.children.iter(), top);
    avoid.0 |= ends.0;
    avoid.1 |= ends.1;
    let avoid = if flows { avoid } else { (false, false) };
    match inner {
        None if !size => None,
        None => {
            strip.slices.push(Seg { top, bottom });
            Some(Found { top, first_bottom: bottom, first_atom: false, bottom, avoid })
        }
        Some(mut found) => {
            if found.top > top {
                // No break between the top edge of a block and its first content.
                if found.first_atom {
                    strip.atoms.push(Seg { top, bottom: found.first_bottom });
                } else {
                    strip.slices.push(Seg { top, bottom: found.top });
                }
                found.top = top;
            }
            if bottom > found.bottom {
                strip.slices.push(Seg { top: found.bottom, bottom });
                found.bottom = bottom;
            }
            found.avoid = avoid;
            Some(found)
        }
    }
}

impl Strip {
    /// Collects the children of a block container whose border box starts at `top`. Also gives what `Found::avoid` is for
    /// the first child and for the last child.
    fn children<'f>(&mut self, list: impl Iterator<Item = &'f Fragment>, top: f32) -> (Option<Found>, (bool, bool)) {
        let mut inner: Option<Found> = None;
        let mut first = false;
        // True if the last box in normal flow does not want a break after it.
        let mut after: Option<bool> = None;
        for c in list {
            let Some(found) = collect(c, top, self) else { continue };
            if c.as_box().is_some_and(|b| !b.inline && !b.style.is_floating()) {
                match after {
                    None => first = found.avoid.0,
                    Some(after) if after || found.avoid.0 => self.avoid.push(found.top),
                    _ => {}
                }
                after = Some(found.avoid.1);
            }
            inner = Some(match inner {
                None => found,
                Some(i) => Found { bottom: i.bottom.max(found.bottom), ..if found.top < i.top { found } else { i } },
            });
        }
        (inner, (first, after.unwrap_or(false)))
    }

    /// Records the lines of a block container whose border box starts at `top`.
    fn block<'f>(&mut self, style: &ComputedStyle, children: impl Iterator<Item = &'f Fragment>, top: f32) {
        let text = &style.inherited.text;
        let (orphans, widows) = (text.orphans.0 as usize, text.widows.0 as usize);
        if orphans <= 1 && widows <= 1 {
            return;
        }
        let first = self.lines.len();
        self.lines.extend(children.filter(|c| matches!(c.kind, FragKind::Line) && c.rect.height > 0.0).map(|c| top + c.rect.y));
        let count = self.lines.len() - first;
        // The order of the lines is the order of their places, also for a block in a block formatting context of its own.
        if count < 2 || self.lines[first..].windows(2).any(|w| !matches!(w[0].partial_cmp(&w[1]), Some(std::cmp::Ordering::Less))) {
            self.lines.truncate(first);
            return;
        }
        self.blocks.push(Block { first, count, orphans, widows });
    }

    /// Puts each list in order. Atoms that overlap become one atom, and slices that touch become one slice.
    fn normalize(&mut self) {
        fn merge(list: &mut Vec<Seg>, touch: bool) {
            list.retain(|s| s.top.is_finite() && s.bottom.is_finite());
            list.sort_by(|a, b| a.top.total_cmp(&b.top));
            let mut out: Vec<Seg> = Vec::with_capacity(list.len());
            for s in list.iter() {
                match out.last_mut() {
                    Some(last) if s.top < last.bottom || (touch && s.top == last.bottom) => last.bottom = last.bottom.max(s.bottom),
                    _ => out.push(*s),
                }
            }
            *list = out;
        }
        self.parts = self.atoms.iter().chain(&self.slices).copied().filter(|s| s.top.is_finite() && s.bottom.is_finite()).collect();
        self.parts.sort_by(|a, b| a.top.total_cmp(&b.top));
        merge(&mut self.atoms, false);
        merge(&mut self.slices, true);
        self.nested.retain(|s| s.top.is_finite() && s.bottom.is_finite());
        self.nested.sort_by(|a, b| a.top.total_cmp(&b.top).then(b.bottom.total_cmp(&a.bottom)));
        self.whole.clone_from(&self.nested);
        merge(&mut self.whole, false);
        for list in [&mut self.forced, &mut self.avoid] {
            list.retain(|f| f.is_finite());
            list.sort_by(f32::total_cmp);
        }
        let lines = &self.lines;
        self.blocks.sort_by(|a, b| lines[a.first].total_cmp(&lines[b.first]));
    }

    fn bytes(&self) -> usize {
        (self.atoms.capacity() + self.slices.capacity() + self.whole.capacity() + self.nested.capacity() + self.parts.capacity()) * std::mem::size_of::<Seg>()
            + (self.forced.capacity() + self.avoid.capacity() + self.lines.capacity()) * 4
            + self.blocks.capacity() * std::mem::size_of::<Block>()
    }

    /// The box with `break-inside: avoid` that has `p` between its top and its bottom.
    fn whole_at(&self, p: f32) -> Option<Seg> {
        let i = self.whole.partition_point(|w| w.top < p);
        let w = *self.whole.get(i.checked_sub(1)?)?;
        (w.bottom > p).then_some(w)
    }

    /// The last place between `t` and `p` that can start a column.
    fn last_top(&self, t: f32, p: f32) -> Option<f32> {
        let mut i = self.parts.partition_point(|s| s.top < p);
        while let Some(top) = i.checked_sub(1).map(|i| self.parts[i].top).filter(|top| *top > t) {
            self.places.set(self.places.get() + 1);
            if self.places.get() > MAX_PLACES {
                return None;
            }
            if self.atom_inside(top).is_none() {
                return Some(top);
            }
            i -= 1;
        }
        None
    }

    /// How good a break at `p` is for a column that starts at `t`. The place can move up, so that a block has enough lines
    /// after the break. With `early` false, the content that fits into the column ends at `p`.
    fn judge(&self, t: f32, p: f32, early: bool) -> (Appeal, f32) {
        let (lines, p) = self.judge_lines(t, p, early);
        let at = self.avoid.partition_point(|a| *a < p);
        if self.avoid.get(at) == Some(&p) || self.whole_at(p).is_some() {
            return (Appeal::Avoided, p);
        }
        (lines, p)
    }

    fn judge_lines(&self, t: f32, p: f32, early: bool) -> (Appeal, f32) {
        let i = self.blocks.partition_point(|b| self.lines[b.first] < p);
        let Some(b) = i.checked_sub(1).map(|i| &self.blocks[i]) else { return (Appeal::Perfect, p) };
        let lines = &self.lines[b.first..b.first + b.count];
        // The line after the break, and the first line of the column.
        let k = lines.partition_point(|l| *l < p);
        if k == b.count {
            return (Appeal::Perfect, p);
        }
        // No break is before the first column: a line that starts above it is in it.
        let start = if t > 0.0 { lines.partition_point(|l| *l < t) } else { 0 };
        // A part after a break has the lines before this break that the break before it needs after itself.
        let least = if start == 0 { b.orphans } else { b.orphans.max(b.widows) };
        if k - start < least {
            return (Appeal::Lines, p);
        }
        // Too few lines are after the break: more lines go to the next column, but the orphans stay.
        let last = b.count.saturating_sub(b.widows).max(start + b.orphans).min(k);
        // As in Chrome, a break that no other place in the block makes better is a good one.
        let appeal = if early && b.count - last < b.widows { Appeal::Lines } else { Appeal::Perfect };
        (appeal, if last < k { lines[last] } else { p })
    }

    /// The break of a column that starts at `t`, if its content fits up to `p`: the last place with the best appeal.
    fn best(&self, t: f32, p: f32) -> (Appeal, f32) {
        let mut best = self.judge(t, p, false);
        let mut at = p;
        while best.0 != Appeal::Perfect && self.places.get() <= MAX_PLACES {
            // Each place in a box with `break-inside: avoid` has the same problem.
            at = match self.whole_at(at).filter(|w| best.0 == Appeal::Avoided && w.top > t) {
                Some(w) => w.top,
                None => match self.last_top(t, at) {
                    Some(top) => top,
                    None => break,
                },
            };
            let found = self.judge(t, at, true);
            if found.0 > best.0 && found.1 > t {
                best = found;
            }
        }
        // All places are in a box that does not want a break: the break is at least not in a box in it.
        if best.0 == Appeal::Avoided {
            let after = &self.nested[self.nested.partition_point(|w| w.top <= t)..];
            if let Some(w) = after.iter().take(MAX_PLACES_IN_COLUMN).take_while(|w| w.top < best.1).find(|w| w.bottom > best.1) {
                best.1 = w.top;
            }
        }
        best
    }

    /// The end of the last atom or slice.
    fn bottom(&self) -> f32 {
        let last = |list: &[Seg]| list.last().map_or(0.0, |s| s.bottom);
        last(&self.atoms).max(last(&self.slices))
    }

    /// The atom that has `p` between its top and its bottom.
    fn atom_inside(&self, p: f32) -> Option<Seg> {
        let i = self.atoms.partition_point(|a| a.top < p);
        let a = *self.atoms.get(i.checked_sub(1)?)?;
        (a.bottom > p).then_some(a)
    }

    fn in_slice(&self, p: f32) -> bool {
        let i = self.slices.partition_point(|s| s.top <= p);
        i > 0 && p < self.slices[i - 1].bottom
    }

    /// The first top of an atom or of a slice at `p` or after it.
    fn next_top(&self, p: f32) -> Option<f32> {
        let a = self.atoms.get(self.atoms.partition_point(|a| a.top < p)).map(|a| a.top);
        let s = self.slices.get(self.slices.partition_point(|s| s.top < p)).map(|s| s.top);
        match (a, s) {
            (Some(a), Some(s)) => Some(a.min(s)),
            (a, s) => a.or(s),
        }
    }

    /// The first position at `p` or after it where a column can start. `p` is not in an atom.
    fn start_after(&self, p: f32) -> Option<f32> {
        if self.in_slice(p) {
            Some(p)
        } else {
            self.next_top(p)
        }
    }

    /// The tops of the columns for the part of the strip from `start` to `end`, with columns of the height `h`.
    /// The function makes at most `cap` columns.
    fn fill(&self, start: f32, end: f32, h: f32, cap: usize) -> Filled {
        let mut out = Filled { tops: Vec::new(), bad: false, next: f32::INFINITY };
        let mut tops = vec![start];
        let mut t = start;
        while tops.len() < cap {
            let p = t + h;
            let mut next = if p < end {
                match self.atom_inside(p) {
                    // The atom does not fit: it starts the next column, if this column has other content.
                    Some(a) if a.top > t && (self.in_slice(t) || self.atom_inside(t).is_some() || self.next_top(t).is_some_and(|n| n < a.top)) => Some(a.top),
                    // The atom is higher than a column: it stays, and its end is outside of the column.
                    Some(a) => self.start_after(a.bottom),
                    None => self.start_after(p),
                }
            } else {
                None
            };
            if let Some(forced) = self.forced.get(self.forced.partition_point(|f| *f <= t)) {
                if next.is_none_or(|n| *forced < n) {
                    next = Some(*forced);
                }
            }
            // A forced break is always good.
            let natural = next.filter(|n| *n < end && self.forced.binary_search_by(|f| f.total_cmp(n)).is_err());
            if let Some(n) = natural {
                let (appeal, at) = self.best(t, n);
                out.bad |= appeal != Appeal::Perfect;
                next = Some(at);
                out.next = out.next.min(p - t + self.missing(p, n));
            }
            match next {
                Some(n) if n > t && n < end => {
                    tops.push(n);
                    t = n;
                }
                _ => break,
            }
        }
        out.tops = tops;
        out
    }

    /// The height of the content of a column from `t` whose next column starts at `next`.
    fn extent(&self, t: f32, next: f32) -> f32 {
        let mut bottom = t;
        if let Some(a) = self.atoms.partition_point(|a| a.top < next).checked_sub(1).map(|i| self.atoms[i]) {
            if a.top >= t {
                bottom = bottom.max(a.bottom);
            }
        }
        if let Some(s) = self.slices.partition_point(|s| s.top < next).checked_sub(1).map(|i| self.slices[i]) {
            bottom = bottom.max(s.bottom.min(next));
        }
        bottom - t
    }

    /// The height that a column that ends at `p` needs more to have the first content that is not in it. `n` is the
    /// first place from `p` on where a column can start.
    fn missing(&self, p: f32, n: f32) -> f32 {
        if let Some(w) = self.whole_at(p) {
            return w.bottom - p;
        }
        if let Some(a) = self.atom_inside(p) {
            return a.bottom - p;
        }
        // The slice that has `n`, as it was before `normalize`. A margin before it does not count.
        let i = self.parts.partition_point(|s| s.top <= n);
        let part = i.checked_sub(1).map(|i| self.parts[i]).filter(|s| s.bottom > n);
        part.map_or(0.0, |s| s.bottom - n)
    }

    /// The height of an equal division of the part from `start` to `end` between `n` columns. The forced breaks divide
    /// the part first, and the highest piece gets each other column.
    fn equal(&self, start: f32, end: f32, n: usize) -> f32 {
        let from = self.forced.partition_point(|f| *f <= start);
        let to = self.forced.partition_point(|f| *f < end).max(from);
        if from == to || to - from >= n {
            return (end - start) / n as f32;
        }
        // The order of the bits of two positive numbers is the order of the numbers.
        let mut pieces = std::collections::BinaryHeap::with_capacity(to - from + 1);
        let mut top = start;
        for next in self.forced[from..to].iter().copied().chain([end]) {
            let height = (next - top).max(0.0);
            pieces.push((height.to_bits(), height.to_bits(), 1u32));
            top = next;
        }
        for _ in pieces.len()..n {
            let Some((_, height, parts)) = pieces.pop() else { break };
            pieces.push(((f32::from_bits(height) / (parts + 1) as f32).to_bits(), height, parts + 1));
        }
        pieces.peek().map_or(0.0, |(bits, ..)| f32::from_bits(*bits))
    }

    /// The smallest height with which the part from `start` to `end` needs at most `n` columns and has no bad break.
    /// As Chrome, the search starts with the height of an equal division and adds the smallest height that one of the
    /// columns needs for more content. After `BALANCE_STEPS` heights it takes the height by halves.
    fn balance(&self, start: f32, end: f32, n: usize) -> f32 {
        let total = (end - start).max(1.0);
        let mut h = self.equal(start, end, n).max(1.0);
        let mut lo = h;
        let mut fitted = None;
        for _ in 0..BALANCE_STEPS {
            let filled = self.fill(start, end, h, n + 1);
            let fits = filled.tops.len() <= n;
            if fits && !filled.bad {
                return h;
            }
            if fits && fitted.is_none() {
                fitted = Some(h);
            }
            if !fits {
                lo = h;
            }
            if !filled.next.is_finite() {
                break;
            }
            h = filled.next.max(h + SMALL_STEP);
        }
        if let Some(h) = fitted {
            return h;
        }
        let mut hi = total;
        for _ in 0..HALVES {
            let mid = (lo + hi) / 2.0;
            if self.fill(start, end, mid, n + 1).tops.len() <= n {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }
}

/// One column.
struct Col {
    /// The position in the strip where the column starts.
    top: f32,
    /// The position in the strip where the part of a box ends, if the box continues in the next column.
    cut: f32,
    /// The position of the column in the content box of the container.
    x: f32,
    y: f32,
}

/// The columns of a container, in the order of the strip.
struct Cutter<'c> {
    cols: &'c [Col],
}

impl Cutter<'_> {
    /// The column that has the position `y` of the strip.
    fn col_of(&self, y: f32) -> usize {
        self.cols.partition_point(|c| c.top <= y).saturating_sub(1)
    }

    /// The position in the content box of the container of the position `y` of the strip.
    fn place(&self, y: f32) -> Point {
        let col = &self.cols[self.col_of(y)];
        Point::new(col.x, col.y + y - col.top)
    }

    /// Cuts a fragment into its parts in the columns. `oy` is the position of the border box of the parent
    /// fragment in the strip. Each part goes to `out` with its column; its `rect.y` is a position in the strip.
    fn cut(&self, mut f: Fragment, oy: f32, out: &mut Vec<(usize, Fragment)>) {
        // The place of a box with `column-span: all`.
        if matches!(f.kind, FragKind::Line) && f.children.is_empty() && f.rect.height == 0.0 {
            return;
        }
        let top = oy + f.rect.y;
        let bottom = top + f.rect.height;
        let first = self.col_of(top);
        let last = self.cols.partition_point(|c| c.top < bottom).saturating_sub(1).max(first);
        // The stack is low (`gloria_js::guard`), or the pass holds more than its limit: the fragment stays whole.
        if first == last || !breakable(&f) || crate::guard::stack_low() || meter::over() {
            f.rect.y = top;
            out.push((first, f));
            return;
        }
        let mut inner = Vec::new();
        for c in std::mem::take(&mut f.children) {
            self.cut(c, top, &mut inner);
        }
        let Some(whole) = f.as_box() else { return };
        // `box-decoration-break: slice`: a part has the border and the padding only at an end of the box.
        let mut parts: Vec<Fragment> = (first..=last)
            .map(|j| {
                let t = if j == first { top } else { top.max(self.cols[j].top) };
                let b = if j == last { bottom } else { bottom.min(self.cols[j].cut) };
                let mut part = whole.clone();
                if j > first {
                    part.border.top = 0.0;
                    part.padding.top = 0.0;
                    part.first_baseline = None;
                    part.role = PART;
                }
                if j < last {
                    part.border.bottom = 0.0;
                    part.padding.bottom = 0.0;
                }
                part.last_baseline = None;
                part.end_baseline = None;
                Fragment::new(Rect::new(f.rect.x, t, f.rect.width, (b - t).max(0.0)), FragKind::Box(Box::new(part)), Vec::new())
            })
            .collect();
        for (col, mut child) in inner {
            let part = &mut parts[col.clamp(first, last) - first];
            child.rect.y -= part.rect.y;
            part.children.push(child);
        }
        let shows = |p: &Fragment| p.rect.height > 0.0 || !p.children.is_empty();
        let any = parts.iter().any(shows);
        for (i, part) in parts.into_iter().enumerate() {
            if shows(&part) || (!any && i == 0) {
                out.push((first + i, part));
            }
        }
    }
}

/// A row of columns: the columns before a box with `column-span: all`, or the columns that wrap after the last column.
struct Row {
    y: f32,
    height: f32,
    columns: usize,
    /// The columns continue the columns of the row before.
    wrapped: bool,
}

/// The rows of a container whose columns wrap (CSS Multi-column Layout 2, sections 3.4 and 3.5).
struct Wrapping {
    height: f32,
    gap: f32,
    /// The top of the current row.
    top: f32,
}

impl Wrapping {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    /// Goes to the row that has room at `y`, and returns the place in it.
    fn go_to(&mut self, y: f32) -> f32 {
        let step = self.height + self.gap;
        if y > self.top && y >= self.bottom() - 0.01 && step > 0.0 {
            self.top += step * (((y - self.bottom() + 0.01) / step).floor().max(0.0) + 1.0);
        }
        y.max(self.top)
    }
}

/// The gaps between the columns and between the rows of columns. Column `j` starts at `j * (width + gap)`.
fn gaps(style: &ComputedStyle, rows: &[Row], (count, width, gap): (usize, f32, f32), row_gap: f32) -> Gaps {
    let mut out = Gaps { multicol: true, ..Gaps::default() };
    let wide = rows.iter().map(|r| r.columns).max().unwrap_or(0);
    // These two have a rule next to a column without content too.
    let wide = if matches!(style.rules.column.items, RuleItems::All | RuleItems::Around) { wide.max(count) } else { wide };
    // Each box with `column-span: all` starts a row, so a page decides the two numbers.
    if rows.len().saturating_mul(wide) > MAX_CELLS {
        return out;
    }
    // The number of the gap before each row.
    let mut n = 0;
    let before: Vec<u32> = rows
        .iter()
        .map(|r| {
            let number = if r.wrapped && row_gap > 0.0 { n } else { EDGE };
            n += u32::from(number != EDGE);
            number
        })
        .collect();
    for j in 1..wide {
        let pieces = rows.iter().enumerate().map(|(k, r)| Piece {
            start: r.y,
            end: r.y + r.height,
            before: before[k],
            after: before.get(k + 1).copied().unwrap_or(EDGE),
            spanned: false,
            sides: [r.columns >= j, r.columns > j],
        });
        out.push(0, j as f32 * (width + gap) - gap, gap, pieces);
    }
    for (k, r) in rows.iter().enumerate().filter(|(k, _)| before[*k] != EDGE) {
        let pieces = (0..wide.max(1)).map(|j| Piece {
            start: j as f32 * (width + gap),
            end: j as f32 * (width + gap) + width,
            before: j.checked_sub(1).map_or(EDGE, |j| j as u32),
            after: if j + 1 < wide { j as u32 } else { EDGE },
            spanned: false,
            sides: [rows[k - 1].columns > j, r.columns > j],
        });
        out.push(1, r.y - row_gap, row_gap, pieces);
    }
    out
}

/// Lays out a multi-column container with a known content-box width. The fragment is at (0, 0).
pub(super) fn layout<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, content_w: f32, cb: Cb, box_height: BoxHeight) -> Fragment {
    let style = &b.style;
    let dims = cx.dims(style, cb.width);
    let mark = cx.abs.len();
    let (count, width, gap) = columns(style, content_w);
    // The first column is at the start of the inline direction (CSS Multi-column Layout 1, section 2).
    let rtl = style.direction == Direction::Rtl;
    let column_x = |j: usize| {
        let x = j as f32 * (width + gap);
        if rtl { content_w - width - x } else { x }
    };
    let ratio_h = if box_height.value().is_none() { cx.ratio_height(style, content_w, cb.height, &dims) } else { None };
    let inner_h = cx.known_height(style, box_height, cb.height, &dims).or(ratio_h.map(|h| cx.clamp_height(style, h, cb.height, &dims)));
    // The largest height of a column: the height of the container, or its `max-height`.
    // The columns of `column-height` do not depend on it.
    let column_height = if let Size::Lp(l) = &style.column_height { Some(l.px.max(0.0)) } else { None };
    let limit = column_height.or(inner_h).or_else(|| LayoutCx::height_of(style, &style.max_height, cb.height, &dims).map(|v| v.max(0.0)));

    // The strip. A box with `column-span: all` in it only records its place.
    let outer = cx.spanners.replace(Vec::new());
    let mut floats = FloatCtx::new();
    let flow = cx.layout_contents(b, width, box_height.base(inner_h), &mut floats, Point::default(), false, false);
    let spanners = std::mem::replace(&mut cx.spanners, outer).unwrap_or_default();
    let strip_abs = cx.abs.len();
    let mut strip = Strip::default();
    strip.block(style, flow.fragments.iter(), 0.0);
    strip.children(flow.fragments.iter(), 0.0);
    strip.normalize();
    let strip_bytes = strip.bytes();
    meter::add(strip_bytes);
    let content_end = flow.height.max(floats.bottom()).max(strip.bottom());

    // The rows of columns, and the boxes with `column-span: all` between them.
    let mut cols: Vec<Col> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut spans: Vec<(usize, Fragment)> = Vec::new();
    let mut y = 0.0f32;
    let mut start = 0.0f32;
    let wraps = style.column_wrap == ColumnWrap::Wrap || (style.column_wrap == ColumnWrap::Auto && column_height.is_some());
    let row_gap = if style.row_gap.is_normal() { style.font_size } else { style.row_gap.resolve_positive(inner_h.unwrap_or(0.0)) };
    let mut wrapping = limit.filter(|_| wraps).map(|height| Wrapping { height, gap: row_gap, top: 0.0 });
    for i in 0..=spanners.len() {
        let spanner = spanners.get(i);
        let next_row = spanner.map_or(f32::INFINITY, |s| s.1.max(start));
        let end = match spanner {
            Some(_) => start + strip.extent(start, next_row),
            None => content_end,
        };
        // The rows whose columns are full.
        if let Some(w) = wrapping.as_mut().filter(|_| start < end) {
            y = w.go_to(y);
            loop {
                let height = (w.bottom() - y).max(0.0);
                let tops = strip.fill(start, end, height.max(1.0), count + 1).tops;
                if tops.len() <= count || cols.len() + count >= MAX_COLUMNS || meter::over() {
                    break;
                }
                for (j, t) in tops[..count].iter().enumerate() {
                    cols.push(Col { top: *t, cut: (t + height.max(1.0)).min(tops[j + 1]), x: column_x(j), y });
                }
                rows.push(Row { y, height, columns: count, wrapped: y == w.top && w.top > 0.0 });
                start = tops[count];
                w.top += w.height + w.gap;
                y = w.top;
            }
        }
        let available = limit.map(|l| (wrapping.as_ref().map_or(l, Wrapping::bottom) - y).max(0.0));
        // The columns before a box with `column-span: all` balance always.
        let balance = spanner.is_some() || style.column_fill == ColumnFill::Balance;
        let (h, fixed) = match (balance, available) {
            (true, a) => {
                let h = strip.balance(start, end, count);
                match a {
                    Some(a) if h > a => (a, Some(a)),
                    _ => (h, None),
                }
            }
            (false, Some(a)) => (a, Some(a)),
            (false, None) => (f32::INFINITY, None),
        };
        let most = if wrapping.is_some() { MAX_COLUMNS.saturating_sub(cols.len()).clamp(1, count) } else { MAX_COLUMNS };
        let tops = strip.fill(start, end, h.max(1.0), most).tops;
        let height = fixed.unwrap_or_else(|| {
            let mut tallest = 0.0f32;
            for (j, t) in tops.iter().enumerate() {
                tallest = tallest.max(match tops.get(j + 1) {
                    Some(next) => strip.extent(*t, *next),
                    // A margin after the last box does not make the columns higher than the balanced height.
                    None => strip.extent(*t, next_row).max((end - t).min(h)),
                });
            }
            tallest
        });
        for (j, t) in tops.iter().enumerate() {
            cols.push(Col { top: *t, cut: (t + height).min(next_row), x: column_x(j), y });
        }
        // The columns of the last row are as high as the rest of a container with a height. The parts of the
        // boxes keep the height of the content.
        let column_h = match (spanner, column_height, inner_h) {
            (None, Some(_), _) => available.map_or(height, |a| height.max(a)),
            (None, None, Some(inner)) if wrapping.is_none() => height.max(inner - y),
            _ => height,
        };
        if start < end || wrapping.is_none() {
            rows.push(Row { y, height: column_h, columns: tops.len(), wrapped: wrapping.as_ref().is_some_and(|w| y == w.top && y > 0.0) });
        }
        y += if column_height.is_some() { column_h } else { height };
        if let Some((spanner, at)) = spanner {
            // The margins of the box do not collapse with other margins.
            let margin = cx.dims(&spanner.style, content_w).margin;
            let span_cb = Cb { width: content_w, height: inner_h };
            let span_abs = cx.abs.len();
            let mut placed = cx.layout_block_level(spanner, span_cb, &mut FloatCtx::new(), Point::default(), y + margin.top, Some(style));
            let (_, ry) = cx.relative_offset(&spanner.style, span_cb, false);
            let mut after = placed.fragment.rect.y - ry + placed.fragment.rect.height + margin.bottom;
            if let Some(w) = wrapping.as_mut().filter(|w| y > w.top && after > w.bottom() + 0.01) {
                // The box does not fit below the columns: it starts the next row.
                let down = w.bottom() + w.gap - y;
                if let Some(row) = rows.last_mut() {
                    row.height = w.bottom() - row.y;
                }
                w.top += w.height + w.gap;
                rows.push(Row { y: w.top, height: 0.0, columns: count, wrapped: true });
                placed.fragment.rect.y += down;
                cx.shift_abs(span_abs, 0.0, down);
                after += down;
            }
            y = after;
            spans.push((cols.len(), placed.fragment));
            start = at.max(start);
        }
    }
    let cols_bytes = cols.capacity() * std::mem::size_of::<Col>();
    meter::add(cols_bytes);

    let content_h = match inner_h {
        Some(h) => h,
        None => cx.content_height(b, box_height, y, cb.height, &dims),
    };
    let mut frag = cx.make_box(b, GSize::new(content_w, content_h), &dims, "multicol");
    let (ox, oy) = (dims.content_x(), dims.content_y());
    let cutter = Cutter { cols: &cols };

    // The parts of the strip, in the order of the columns, with each spanning box after the columns before it.
    let mut parts: Vec<(usize, Fragment)> = Vec::new();
    for f in flow.fragments {
        cutter.cut(f, 0.0, &mut parts);
    }
    parts.sort_by_key(|p| p.0);
    let mut spans = spans.into_iter().peekable();
    let span_at = |f: &mut Fragment| {
        f.rect.x += ox;
        f.rect.y += oy;
    };
    for (col, mut f) in parts {
        while let Some((_, mut span)) = spans.next_if(|s| s.0 <= col) {
            span_at(&mut span);
            frag.children.push(span);
        }
        let c = &cols[col];
        f.rect.x += ox + c.x;
        f.rect.y = oy + c.y + (f.rect.y - c.top);
        frag.children.push(f);
    }
    for (_, mut span) in spans {
        span_at(&mut span);
        frag.children.push(span);
    }

    // The paint puts a rule into the middle of each gap.
    if style.rules.shows() {
        let mut gaps = gaps(style, &rows, (count, width, gap), row_gap);
        gaps.mirror = rtl.then_some(content_w);
        frag.children.extend(gaps.fragment(cx, ox, oy));
    }

    // The static positions of the positioned boxes: the ones of the strip are positions in the strip.
    for entry in &mut cx.abs[mark..strip_abs] {
        let p = cutter.place(entry.pos.y);
        entry.pos = Point::new(ox + p.x + entry.pos.x, oy + p.y);
    }
    cx.shift_abs(strip_abs, ox, oy);
    let baseline = |v: Option<f32>| v.map(|v| oy + cutter.place(v).y);
    let (first, last) = (baseline(flow.first_baseline), baseline(flow.last_baseline));
    if let Some(bf) = frag.as_box_mut() {
        bf.first_baseline = first;
        bf.last_baseline = last;
        // The columns are the content that has the padding at its end.
        let far = cols.iter().map(|c| if rtl { content_w - c.x } else { c.x + width });
        bf.flow_end = (far.fold(0.0, f32::max), y);
    }
    meter::sub(strip_bytes + cols_bytes);
    frag
}

/// The role of a part of a block box after its first part: the box continues from the column before.
pub(crate) const PART: &str = "block-part";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_for_better_breaks_has_a_limit() {
        // No place is a good one: all boxes are in a box that does not want a break, and the place before each box is bad.
        let mut strip = Strip::default();
        let count = 50_000;
        for i in 0..count {
            let top = i as f32 * 2.0;
            strip.slices.push(Seg { top, bottom: top + 2.0 });
            strip.avoid.push(top);
            strip.nested.push(Seg { top, bottom: top + 2.0 });
        }
        let end = count as f32 * 2.0;
        strip.normalize();
        let h = strip.balance(0.0, end, 500);
        assert!(strip.places.get() > 1000);
        assert!(strip.places.get() <= MAX_PLACES + 1000, "{}", strip.places.get());
        assert!(strip.fill(0.0, end, h, MAX_COLUMNS).tops.len() <= 500);
    }

    #[test]
    fn the_forced_breaks_divide_the_content_first() {
        let strip = Strip { forced: vec![0.0, 10.0, 40.0], ..Strip::default() };
        // The pieces are 10 and 30 high, and the third column is for the second piece.
        assert_eq!(strip.equal(0.0, 40.0, 3), 15.0);
        assert_eq!(strip.equal(0.0, 40.0, 2), 30.0);
        assert_eq!(strip.equal(10.0, 40.0, 3), 10.0);
    }
}
