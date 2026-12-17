//! The change of a fragment tree from the logical space of one writing mode to the space of another.
//!
//! The layout of a formatting context with a vertical writing mode makes fragments in its logical space: x is
//! the inline axis, and y is the block axis (`crate::writing`). `reframe` puts such a tree into the physical
//! space, or into the logical space of the formatting context around an orthogonal flow.

use super::fragment::{BoxContent, FragKind, Fragment, Slice};
use crate::geom::Size;
use crate::writing::Mode;

/// True if the children of the fragment are the content of a line: a line box, the fragment of an inline box, or
/// a text with emphasis marks.
fn in_line(f: &Fragment) -> bool {
    match &f.kind {
        FragKind::Line => true,
        FragKind::Box(b) => b.inline,
        FragKind::Text(_) => true,
    }
}

/// One step: from the logical space of `mode` to the physical space (`out` true), or back. The rectangle of
/// `root` changes only its size, unless `outer` gives the size of the box that its position is relative to (in
/// the space that the step starts from).
fn step(root: &mut Fragment, mode: Mode, out: bool, outer: Option<Size>) {
    if mode == Mode::Htb {
        return;
    }
    let before = Size::new(root.rect.width, root.rect.height);
    root.rect = match outer {
        Some(outer) if out => mode.rect_out(root.rect, outer, false),
        Some(outer) => mode.rect_in(root.rect, outer, false),
        None => crate::geom::Rect::new(root.rect.x, root.rect.y, before.height, before.width),
    };
    // A list of work, not recursion: the tree can be deep. An entry has a fragment whose rectangle is in the
    // new space, and the size that the fragment had in the old space.
    let mut work: Vec<(&mut Fragment, Size)> = vec![(root, before)];
    while let Some((f, size)) = work.pop() {
        let over_right = in_line(f);
        match &mut f.kind {
            FragKind::Box(b) => {
                let turn = |r: &mut crate::geom::Rect| *r = if out { mode.rect_out(*r, size, false) } else { mode.rect_in(*r, size, false) };
                match &mut b.content {
                    BoxContent::Fieldset(legend) => turn(legend),
                    BoxContent::Table(table) => {
                        turn(&mut table.grid);
                        for line in table.lines.iter_mut().flatten() {
                            turn(&mut line.rect);
                            line.vertical = !line.vertical;
                        }
                    }
                    _ => {}
                }
                if out {
                    b.border = mode.edges_out(b.border);
                    b.padding = mode.edges_out(b.padding);
                    b.margin = mode.edges_out(b.margin);
                    b.inset = mode.edges_out(b.inset);
                    if let Some(s) = &mut b.slice {
                        **s = Slice { outside: mode.edges_out(s.outside), border: mode.edges_out(s.border), padding: mode.edges_out(s.padding) };
                    }
                    // A fragment with a style of the cascade is in an orthogonal flow that has its mode already.
                    if let Some(physical) = b.style.physical.clone() {
                        b.style = physical;
                        if b.flow.is_none() {
                            b.flow = Some(mode);
                        }
                    }
                } else {
                    b.border = mode.edges_in(b.border);
                    b.padding = mode.edges_in(b.padding);
                    b.margin = mode.edges_in(b.margin);
                    b.inset = mode.edges_in(b.inset);
                    if let Some(s) = &mut b.slice {
                        **s = Slice { outside: mode.edges_in(s.outside), border: mode.edges_in(s.border), padding: mode.edges_in(s.padding) };
                    }
                }
                // The baselines are distances in the old space.
                b.first_baseline = None;
                b.last_baseline = None;
                b.end_baseline = None;
            }
            FragKind::Text(t) => {
                if let Some(physical) = t.style.physical.clone().filter(|_| out) {
                    t.style = physical;
                }
            }
            FragKind::Line => {}
        }
        for c in &mut f.children {
            let old = Size::new(c.rect.width, c.rect.height);
            c.rect = if out { mode.rect_out(c.rect, size, over_right) } else { mode.rect_in(c.rect, size, over_right) };
            work.push((c, old));
        }
    }
}

/// Changes the fragment tree below `root` from the logical space of `from` to the logical space of `to`. The
/// logical space of `horizontal-tb` is the physical space. `outer` is the size, in the space of `from`, of the
/// box that the position of `root` is relative to; without it, the position of `root` does not change.
pub fn reframe(root: &mut Fragment, from: Mode, to: Mode, outer: Option<Size>) {
    if from == to {
        return;
    }
    step(root, from, true, outer);
    step(root, to, false, outer.map(|o| from.size(o)));
}

/// A point that is relative to a box, in the logical space of `to`. `p` is in the logical space of `from`, and
/// `outer` is the size of the box in that space.
pub fn repoint(p: crate::geom::Point, from: Mode, to: Mode, outer: Size) -> crate::geom::Point {
    if from == to {
        return p;
    }
    to.point_in(from.point_out(p, outer), from.size(outer))
}

/// A rectangle that is relative to a box, in the logical space of `to`.
pub fn rerect(r: crate::geom::Rect, from: Mode, to: Mode, outer: Size) -> crate::geom::Rect {
    if from == to {
        return r;
    }
    to.rect_in(from.rect_out(r, outer, false), from.size(outer), false)
}
