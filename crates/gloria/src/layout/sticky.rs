//! `position: sticky`: the offset of each sticky box for the current scroll offsets. The offset of a box that follows its
//! anchor (`super::anchor`) comes from the same walk.
//!
//! A sticky box stays in flow. Layout does not move it. After each change of a scroll offset, `update` finds the
//! offset that keeps the box in the scrollport of its nearest scroll container, and it writes the offset into the
//! fragment. Paint, the hit test, and the rectangles that scripts read add the offset (`Fragment::origin`).

use super::anchor::Moving;
use super::fragment::{BoxFrag, Fragment};
use crate::dom::NodeId;
use crate::geom::{Point, Rect, Size};
use crate::style::Position;
use std::collections::HashMap;

/// True if a box below `f` has `position: sticky` or an anchor.
pub fn any(f: &Fragment) -> bool {
    if crate::guard::stack_low() {
        return false;
    }
    f.as_box().is_some_and(|b| b.style.position == Position::Sticky || b.sticky.anchor.is_some()) || f.children.iter().any(any)
}

struct Walk<'a> {
    viewport: Size,
    moving: Moving<'a>,
    shifts: HashMap<NodeId, Point>,
}

/// Sets the offset of each sticky box below `root`, the fragment of the viewport. `scroll` is the scroll offset of
/// the viewport, and `scroll_of` gives the scroll offset of a scroll container.
/// Returns the sum of the sticky offsets that move each node: its own offset and the offsets of its ancestors.
/// A node that does not move is not in the map. The second result is true if a position option of a box with an anchor does
/// not fit at its offset. `fresh` is true while no frame showed the options.
pub fn update(root: &Fragment, viewport: Size, scroll: Point, scroll_of: &dyn Fn(NodeId) -> Point, fresh: bool) -> (HashMap<NodeId, Point>, bool) {
    let moving = Moving { scroll, scroll_of, moved: HashMap::new(), fresh, misfit: false };
    let mut walk = Walk { viewport, moving, shifts: HashMap::new() };
    let port = Rect::new(0.0, 0.0, viewport.width, viewport.height);
    walk.fragment(root, Point::default(), port, port, Point::default(), true);
    (walk.shifts, walk.moving.misfit)
}

/// The offset of one sticky box (CSS Positioned Layout Level 3, section 3.4). `rect` is the border box, `port` is
/// the scrollport of the nearest scroll container, and `cb` is the containing block. All are in viewport coordinates.
fn offset(b: &BoxFrag, rect: Rect, port: Rect, cb: Rect) -> Point {
    let style = &b.style;
    let m = style.margin(cb.width);
    let mut d = Point::default();
    // The start side wins if the two sides of one axis disagree: it is applied last.
    if let Some(right) = style.right.resolve(Some(port.width)) {
        let limit = port.right() - right;
        if rect.right() > limit {
            d.x = (limit - rect.right()).max((cb.x + m.left - rect.x).min(0.0));
        }
    }
    if let Some(left) = style.left.resolve(Some(port.width)) {
        let limit = port.x + left;
        if rect.x + d.x < limit {
            d.x = (limit - rect.x).min((cb.right() - m.right - rect.right()).max(0.0));
        }
    }
    if let Some(bottom) = style.bottom.resolve(Some(port.height)) {
        let limit = port.bottom() - bottom;
        if rect.bottom() > limit {
            d.y = (limit - rect.bottom()).max((cb.y + m.top - rect.y).min(0.0));
        }
    }
    if let Some(top) = style.top.resolve(Some(port.height)) {
        let limit = port.y + top;
        if rect.y + d.y < limit {
            d.y = (limit - rect.y).min((cb.bottom() - m.bottom - rect.bottom()).max(0.0));
        }
    }
    d
}

impl Walk<'_> {
    /// `off` is the viewport position of the origin of the parent fragment. `port` and `cb` are the scrollport and
    /// the containing block for `f`. `shift` is the sum of the sticky offsets of the ancestors.
    fn fragment(&mut self, f: &Fragment, off: Point, port: Rect, cb: Rect, shift: Point, top: bool) {
        if crate::guard::stack_low() {
            return;
        }
        let mut pos = Point::new(off.x + f.rect.x, off.y + f.rect.y);
        let Some(b) = f.as_box() else {
            for c in &f.children {
                self.fragment(c, pos, port, cb, shift, false);
            }
            return;
        };
        let mut shift = shift;
        let mut own = Point::default();
        if b.style.position == Position::Sticky {
            own = offset(b, Rect::new(pos.x, pos.y, f.rect.width, f.rect.height), port, cb);
        }
        if let Some(a) = &b.sticky.anchor {
            own = self.moving.offset(a);
        }
        if let Some(n) = b.node.filter(|_| own != Point::default() || b.sticky.is_hidden()) {
            self.moving.moved.entry(n).or_insert((own, b.sticky.is_hidden()));
        }
        b.sticky.set(own);
        pos = Point::new(pos.x + own.x, pos.y + own.y);
        shift = Point::new(shift.x + own.x, shift.y + own.y);
        if let Some(n) = b.node {
            if shift != Point::default() {
                self.shifts.entry(n).or_insert(shift);
            }
        }
        if f.children.is_empty() {
            return;
        }

        let viewport = b.role == "viewport";
        let clips = b.style.scrolls() && !b.inline;
        let scroll = match b.node {
            _ if viewport => self.moving.scroll,
            Some(n) => (self.moving.scroll_of)(n),
            None => Point::default(),
        };
        let border_box = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let padding_box = border_box.inset(&b.border);
        let child_port = if viewport {
            Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height)
        } else if clips {
            padding_box
        } else {
            port
        };
        // An inline box, a table row, and a table row group are not containing blocks.
        let child_cb = if b.inline || matches!(b.role, "row" | "row-group") {
            cb
        } else {
            let content = padding_box.inset(&b.padding);
            let (mut left, mut right, mut bottom) = (content.x, content.right(), content.bottom());
            if clips || viewport {
                // The containing block that a scroll container makes is its scrollable area. The content of a
                // box from right to left overflows to the left.
                if b.style.direction == crate::style::Direction::Rtl {
                    left = left.min(pos.x + b.overflow.x + b.border.left + b.padding.left);
                } else {
                    right = right.max(pos.x + b.overflow.right() - b.border.right - b.padding.right);
                }
                bottom = bottom.max(pos.y + b.overflow.bottom() - b.border.bottom - b.padding.bottom);
            }
            Rect::new(left - scroll.x, content.y - scroll.y, right - left, bottom - content.y)
        };
        for c in &f.children {
            // A fixed box does not scroll with the viewport.
            let fixed = top && c.as_box().is_some_and(|cb| cb.style.position == Position::Fixed);
            let child_off = if fixed { pos } else { Point::new(pos.x - scroll.x, pos.y - scroll.y) };
            self.fragment(c, child_off, child_port, child_cb, shift, false);
        }
    }
}
