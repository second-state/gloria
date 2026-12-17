//! The rules in the gaps of a grid, a flex container, and a multi-column container (CSS Gap Decorations 1). The layout
//! gives the gaps and their pieces (`layout::gaps`).

use super::{Builder, DisplayItem, Radii};
use crate::geom::{Edges, Rect, Size};
use crate::layout::fragment::{BoxContent, BoxFrag, Fragment};
use crate::layout::gaps::{EDGE, Gap, Gaps, Piece};
use crate::style::{AxisRules, BorderStyle, RuleBreak, RuleInset, RuleItems, RuleOverlap};

/// The rules of a gap: the first and the last piece of each.
fn runs(gaps: &Gaps, axis: usize, gap: &Gap, rules: &AxisRules, mut out: impl FnMut(&Piece, &Piece, bool)) {
    let shows = |p: &Piece| {
        let items = match rules.items {
            RuleItems::All => true,
            RuleItems::Normal if !gaps.multicol => true,
            RuleItems::Around => p.sides[0] || p.sides[1],
            RuleItems::Normal | RuleItems::Between => p.sides[0] && p.sides[1],
        };
        items && (!p.spanned || rules.breaks == RuleBreak::None)
    };
    let continues = |p: &Piece| {
        if p.before == EDGE {
            // The tracks have no distance, or a box with `column-span: all` is between two rows of columns.
            return !gaps.multicol;
        }
        match rules.breaks {
            RuleBreak::None => true,
            RuleBreak::Normal => axis == 1 || !gaps.multicol,
            RuleBreak::Intersection => false,
        }
    };
    let mut run: Option<(&Piece, &Piece, bool)> = None;
    for (k, p) in gaps.pieces[gap.pieces.start as usize..gap.pieces.end as usize].iter().enumerate() {
        if let Some((first, last, edge)) = run.filter(|_| !shows(p) || !continues(p)) {
            out(first, last, edge);
            run = None;
        }
        if shows(p) {
            run = Some(match run {
                Some((first, _, edge)) => (first, p, edge),
                None => (p, p, k == 0 || gaps.multicol),
            });
        }
    }
    if let Some((first, last, edge)) = run {
        out(first, last, edge);
    }
}

impl Builder<'_> {
    /// Paints the rules of a container, above its background and below its content.
    pub(super) fn gap_rules(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect) {
        let rules = &b.style.rules;
        let list = f.children.iter().find_map(|c| match &c.as_box()?.content {
            BoxContent::Gaps(gaps) => Some(gaps),
            _ => None,
        });
        let Some(gaps) = list.filter(|_| self.hit.is_none() && rules.shows()) else { return };
        // The rules move with the content of a scroll container, and the container clips them.
        let clip = self.clip_of(f, crate::geom::Point::new(rect.x, rect.y));
        if let Some(clip) = &clip {
            self.push_box_clip(clip);
        }
        let scroll = self.scroll_of(f);
        let content = rect.inset(&b.border).inset(&b.padding).translate(-scroll.x, -scroll.y);
        let first = usize::from(rules.overlap == RuleOverlap::ColumnOverRow);
        for axis in [first, 1 - first] {
            self.axis_rules(b, gaps, axis, content);
        }
        if clip.is_some() {
            self.pop_clip();
        }
    }

    fn axis_rules(&mut self, b: &BoxFrag, gaps: &Gaps, axis: usize, content: Rect) {
        let style = &b.style;
        let both = [&style.rules.column, &style.rules.row];
        let (rules, other) = (both[axis], both[1 - axis]);
        if !rules.shows() {
            return;
        }
        let mode = b.flow.unwrap_or_default();
        let size = mode.size(Size::new(content.width, content.height));
        // The distance between an end of a rule and the gap that it meets.
        let crossings = &gaps.axes[1 - axis];
        let joins = rules.insets().iter().any(|i| i.0.is_none());
        let n = if joins { crossings.len() } else { 0 };
        let crossing = (other.width.values(n), other.style.values(n));
        let inset = |at: u32, edge: bool, cap: &RuleInset, junction: &RuleInset| {
            if at == EDGE && edge {
                return cap.0.as_ref().map_or(0.0, |l| l.resolve(0.0));
            }
            let gap = crossings.get(at as usize).map_or(0.0, |g| g.size);
            junction.0.as_ref().map_or_else(
                || {
                    let i = at as usize;
                    let width = if crossing.1.get(i).is_some_and(|s| s.is_visible()) { *crossing.0[i] } else { 0.0 };
                    -(gap + width) / 2.0
                },
                |l| l.resolve(gap),
            )
        };
        let count = gaps.axes[axis].len();
        let (widths, lines, colors) = (rules.width.values(count), rules.style.values(count), rules.color.values(count));
        for (i, gap) in gaps.axes[axis].iter().enumerate() {
            let (width, line) = (*widths[i], *lines[i]);
            if width <= 0.0 || !line.is_visible() {
                continue;
            }
            if self.full() {
                return;
            }
            let color = colors[i].resolve(style.color);
            let last = gap.pieces.end;
            runs(gaps, axis, gap, rules, |from, to, edge| {
                let start = from.start + inset(from.before, edge, &rules.cap_start, &rules.junction_start);
                let edge = gaps.multicol || gaps.pieces.get(last as usize - 1).is_some_and(|p| std::ptr::eq(p, to));
                let end = to.end - inset(to.after, edge, &rules.cap_end, &rules.junction_end);
                if end <= start {
                    return;
                }
                let at = gap.start + (gap.size - width) / 2.0;
                let mut r = if axis == 0 { Rect::new(at, start, width, end - start) } else { Rect::new(start, at, end - start, width) };
                if let Some(total) = gaps.mirror {
                    r.x = total - r.x - r.width;
                }
                let r = mode.rect_out(r, size, false).translate(content.x, content.y);
                // The line is one side of a border: the left one, or the top one.
                let side = if (axis == 0) != mode.is_vertical() { 3 } else { 0 };
                let mut styles = [BorderStyle::None; 4];
                styles[side] = line;
                let widths = if side == 3 { Edges::new(0.0, 0.0, 0.0, width) } else { Edges::new(width, 0.0, 0.0, 0.0) };
                self.items.push(DisplayItem::Border { rect: r, widths, colors: [color; 4], styles, radii: Radii::ZERO });
            });
        }
    }
}
