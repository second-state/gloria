//! Multi-column layout (CSS Multi-column Layout Level 1).
//!
//! The container lays out its content one time, as one block formatting context that has the width of a column
//! and no end: the strip. Then it finds the places where the strip can break, selects the breaks for the height
//! of the columns, and cuts the fragment tree of the strip into the columns. The content has one layout for each
//! container, also when the columns balance: only the selection of the breaks runs more than one time.
//!
//! The strip has three kinds of places:
//!
//! - An atom does not break: a line box, a replaced box, a float, a box with `break-inside: avoid`, and each box
//!   that is not a block container in normal flow (a flex container, a grid, a table, a multi-column container).
//!   The top border and the top padding of a block are one atom with the first line of the block.
//! - A slice breaks at each position: the part of a block that has no content.
//! - The other places are margins between boxes. A column does not start in a margin, so a margin at a break
//!   goes away.

use super::float::FloatCtx;
use super::fragment::{BoxContent, BoxFrag, FragKind, Fragment};
use super::tree::{BoxKind, Fieldset, LayoutBox};
use super::{BoxHeight, meter, Cb, LayoutCx};
use crate::geom::{Edges, Point, Rect, Size as GSize};
use crate::style::*;
use std::rc::Rc;

/// The largest number of columns of one container, and the largest used value of `column-count`. The content
/// after the last break stays in the last column.
pub const MAX_COLUMNS: usize = 1000;

/// The number of heights that the search for the balanced height tries, after the smallest height.
const BALANCE_STEPS: usize = 16;

/// True if the box is a multi-column container.
pub(super) fn applies(b: &LayoutBox) -> bool {
    b.kind == BoxKind::Block && b.control.is_none() && b.fieldset != Fieldset::Legend && b.style.is_multicol()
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
    let width = match style.column_width {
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
    let (min, max) = match style.column_width {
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
}

/// What `collect` found in one fragment: the first part (the one with the smallest top) and the largest bottom.
#[derive(Clone, Copy)]
struct Found {
    top: f32,
    first_bottom: f32,
    first_atom: bool,
    bottom: f32,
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
        && s.break_inside != BreakInside::Avoid
        && !s.containment(false).has(Contain::SIZE | Contain::INLINE_SIZE)
}

/// Adds the atoms, the slices, and the forced breaks of a fragment. `oy` is the position of the border box of
/// the parent fragment in the strip.
fn collect(f: &Fragment, oy: f32, strip: &mut Strip) -> Option<Found> {
    let top = oy + f.rect.y;
    let bottom = top + f.rect.height;
    if let Some(b) = f.as_box() {
        if b.style.is_out_of_flow() {
            return None;
        }
        if !b.inline && !b.style.is_floating() {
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
        return Some(Found { top, first_bottom: bottom, first_atom: true, bottom });
    }
    let mut inner: Option<Found> = None;
    for c in &f.children {
        let Some(found) = collect(c, top, strip) else { continue };
        inner = Some(match inner {
            None => found,
            Some(i) => Found { bottom: i.bottom.max(found.bottom), ..if found.top < i.top { found } else { i } },
        });
    }
    match inner {
        None if !size => None,
        None => {
            strip.slices.push(Seg { top, bottom });
            Some(Found { top, first_bottom: bottom, first_atom: false, bottom })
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
            Some(found)
        }
    }
}

impl Strip {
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
        merge(&mut self.atoms, false);
        merge(&mut self.slices, true);
        self.forced.retain(|f| f.is_finite());
        self.forced.sort_by(f32::total_cmp);
    }

    fn bytes(&self) -> usize {
        (self.atoms.capacity() + self.slices.capacity()) * std::mem::size_of::<Seg>() + self.forced.capacity() * 4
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
    fn fill(&self, start: f32, end: f32, h: f32, cap: usize) -> Vec<f32> {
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
            match next {
                Some(n) if n > t && n < end => {
                    tops.push(n);
                    t = n;
                }
                _ => break,
            }
        }
        tops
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

    /// The smallest height with which the part from `start` to `end` needs at most `n` columns. The search
    /// tries the height of an equal division, and then at most `BALANCE_STEPS` heights between that height and
    /// the height of one column, by halves.
    fn balance(&self, start: f32, end: f32, n: usize) -> f32 {
        let total = (end - start).max(1.0);
        let fits = |h: f32| self.fill(start, end, h, n + 1).len() <= n;
        let mut lo = (total / n as f32).max(1.0);
        if fits(lo) {
            return lo;
        }
        let mut hi = total;
        for _ in 0..BALANCE_STEPS {
            let mid = (lo + hi) / 2.0;
            if fits(mid) {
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

/// A row of columns: the columns between two boxes with `column-span: all`.
struct Row {
    y: f32,
    height: f32,
    columns: usize,
}

/// The style of a fragment that only has a place.
fn plain(cx: &mut LayoutCx) -> Rc<ComputedStyle> {
    cx.plain
        .get_or_insert_with(|| {
            // The page keeps the style with the fragment tree.
            meter::add(meter::STYLE);
            let mut style = ComputedStyle::initial();
            style.pointer_events = PointerEvents::None;
            Rc::new(style)
        })
        .clone()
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
    let limit = inner_h.or_else(|| LayoutCx::height_of(style, style.max_height, cb.height, &dims).map(|v| v.max(0.0)));

    // The strip. A box with `column-span: all` in it only records its place.
    let outer = cx.spanners.replace(Vec::new());
    let mut floats = FloatCtx::new();
    let flow = cx.layout_contents(b, width, box_height.base(inner_h), &mut floats, Point::default(), false, false);
    let spanners = std::mem::replace(&mut cx.spanners, outer).unwrap_or_default();
    let strip_abs = cx.abs.len();
    let mut strip = Strip::default();
    for f in &flow.fragments {
        collect(f, 0.0, &mut strip);
    }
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
    for i in 0..=spanners.len() {
        let spanner = spanners.get(i);
        let next_row = spanner.map_or(f32::INFINITY, |s| s.1.max(start));
        let end = match spanner {
            Some(_) => start + strip.extent(start, next_row),
            None => content_end,
        };
        let available = limit.map(|l| (l - y).max(0.0));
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
        let tops = strip.fill(start, end, h.max(1.0), MAX_COLUMNS);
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
        let column_h = match (spanner, inner_h) {
            (None, Some(inner)) => height.max(inner - y),
            _ => height,
        };
        rows.push(Row { y, height: column_h, columns: tops.len() });
        y += height;
        if let Some((spanner, at)) = spanner {
            // The margins of the box do not collapse with other margins.
            let margin = cx.dims(&spanner.style, content_w).margin;
            let span_cb = Cb { width: content_w, height: inner_h };
            let placed = cx.layout_block_level(spanner, span_cb, &mut FloatCtx::new(), Point::default(), y + margin.top, Some(style));
            let (_, ry) = cx.relative_offset(&spanner.style, span_cb, false);
            y = placed.fragment.rect.y - ry + placed.fragment.rect.height + margin.bottom;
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

    // The gaps between the columns that have content. The paint puts a rule into the middle of each gap.
    if rows.iter().any(|r| r.columns > 1) {
        let plain = plain(cx);
        for row in &rows {
            for j in 1..row.columns {
                // The gap is before column `j` in the inline direction.
                let x = if rtl { column_x(j) + width } else { column_x(j) - gap };
                let rect = Rect::new(ox + x, oy + row.y, gap, row.height);
                frag.children.push(Fragment::new_box(
                    rect,
                    BoxFrag {
                        style: plain.clone(),
                        node: None,
                        border: Edges::default(),
                        padding: Edges::default(),
                        margin: Edges::default(),
                        inset: Edges::default(),
                        content: BoxContent::None,
                        inline: false,
                        first_baseline: None,
                        last_baseline: None,
                        overflow: Rect::default(),
                        sticky: Default::default(),
                        flow: Default::default(),
                        order: 0,
                        slice: None,
                        role: RULE,
                    },
                ));
            }
        }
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
    }
    meter::sub(strip_bytes + cols_bytes);
    frag
}

/// The role of the fragment of a gap between two columns.
pub(crate) const RULE: &str = "column-rule";

/// The role of a part of a block box after its first part: the box continues from the column before.
pub(crate) const PART: &str = "block-part";
