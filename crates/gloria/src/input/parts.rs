//! The drag of the parts that the page paints above a box: the thumb of a scroll bar and the resize handle. A press on
//! the track of a scroll bar scrolls by one page.

use crate::dom::{DomTree, NodeId};
use crate::geom::{Point, Size};
use crate::page::Page;
use crate::paint::build::parts::{Part, Parts, HANDLE};
use crate::style::Cursor;

/// The part that the pointer drags.
pub(crate) enum PartDrag {
    /// The thumb of a bar: the box (`None` is the viewport), the axis (`Parts::bars`), and the distance from the start of
    /// the thumb to the pointer.
    Thumb { node: Option<NodeId>, axis: usize, grab: f32 },
    /// The press was on a track. It moves nothing more.
    Track,
    /// The resize handle: the distance from the pointer to the corner, and the smallest size of the border box.
    Handle { node: NodeId, grab: Point, min: Size },
}

impl PartDrag {
    pub fn node(&self) -> Option<NodeId> {
        match self {
            PartDrag::Thumb { node, .. } => *node,
            PartDrag::Track => None,
            PartDrag::Handle { node, .. } => Some(*node),
        }
    }
}

/// The part of a page by which a press on the track scrolls, as in Chrome.
const PAGE: f32 = 0.875;

/// The distance by which a press on a button of a scroll bar scrolls, as in Chrome.
const LINE: f32 = 40.0;

impl Page {
    /// The cursor over a scroll bar or over a resize handle.
    pub(crate) fn part_cursor(&self, x: f32, y: f32) -> Option<Cursor> {
        let parts = self.c.parts_at(&self.dom, x, y, None)?;
        Some(match (parts.part?, parts.axes) {
            (Part::Handle, (true, false)) => Cursor::ColResize,
            (Part::Handle, (false, true)) => Cursor::RowResize,
            (Part::Handle, _) => Cursor::NwseResize,
            _ => Cursor::Default,
        })
    }

    /// The part of a scroll bar below the pointer has `:hover`.
    pub(crate) fn hover_bar(&mut self, x: f32, y: f32) {
        // Without a style of the page for the parts of the bars the state changes nothing.
        if !self.c.looks.is_empty() || self.c.looks.hot[0].is_some() {
            let hot = self.c.parts_at(&self.dom, x, y, None).and_then(|p| p.hot());
            self.c.set_hot_bar(0, hot);
        }
    }

    /// The user releases the part that the pointer drags.
    pub(crate) fn release_part(&mut self) {
        self.input.part = None;
        self.c.set_hot_bar(1, None);
    }

    /// The default action of a pointer press on a scroll bar. Returns false if no bar is at the point.
    pub(crate) fn bar_pointer_down(&mut self, x: f32, y: f32) -> bool {
        let Some(parts) = self.c.parts_at(&self.dom, x, y, None) else { return false };
        let (axis, step) = match parts.part {
            Some(Part::Thumb(axis)) => (axis, None),
            Some(Part::Track(axis)) => (axis, Some(PAGE)),
            Some(Part::Button(axis, _)) => (axis, Some(0.0)),
            _ => return false,
        };
        let Some(bar) = parts.bars[axis] else { return false };
        self.c.set_hot_bar(1, parts.hot());
        let distance = bar.along(parts.point) - bar.at;
        if let Some(step) = step {
            let step = match parts.part {
                Some(Part::Button(_, slot)) => if slot.goes_back() { -LINE } else { LINE },
                _ if distance < 0.0 => -step * bar.view,
                _ => step * bar.view,
            };
            let old = self.part_offset(parts.node);
            self.scroll_part(parts.node, axis, if axis == 0 { old.y } else { old.x } + step, false);
            self.input.part = Some(PartDrag::Track);
        } else {
            self.input.part = Some(PartDrag::Thumb { node: parts.node, axis, grab: distance });
        }
        true
    }

    /// The default action of a press on a resize handle. Returns false if no handle is at the point.
    pub(crate) fn handle_pointer_down(&mut self, x: f32, y: f32) -> bool {
        let Some(parts) = self.c.parts_at(&self.dom, x, y, None).filter(|p| p.part == Some(Part::Handle)) else { return false };
        let Some(node) = parts.node else { return false };
        let size = size_at(&parts);
        let grab = Point::new(parts.rect.width - size.width, parts.rect.height - size.height);
        let min = Size::new(parts.rect.width.min(HANDLE), parts.rect.height.min(HANDLE));
        self.input.part = Some(PartDrag::Handle { node, grab, min });
        true
    }

    /// The default action of a pointer move while the pointer drags a part. Returns false if it drags none.
    pub(crate) fn part_pointer_move(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = &self.input.part else { return false };
        let of = drag.node();
        match *drag {
            PartDrag::Track => {}
            PartDrag::Thumb { axis, grab, .. } => {
                let bar = self.c.parts_at(&self.dom, x, y, Some(of)).and_then(|p| Some((p.bars[axis]?, p.point)));
                if let Some((bar, point)) = bar {
                    self.scroll_part(of, axis, bar.offset_at(bar.along(point) - grab), true);
                }
            }
            PartDrag::Handle { node, grab, min } => {
                if let Some(parts) = self.c.parts_at(&self.dom, x, y, Some(of)) {
                    self.resize(node, &parts, grab, min);
                }
            }
        }
        true
    }

    fn part_offset(&self, node: Option<NodeId>) -> Point {
        node.map_or(self.c.view_scroll(), |n| self.dom.scroll_offset(n))
    }

    /// True while the user holds a scroll: fingers scroll or zoom, or the pointer drags the thumb of a scroll bar. The
    /// container does not snap, and `scrollend` waits.
    pub(crate) fn holds_scroll(&self) -> bool {
        self.touch_moves_page() || matches!(self.input.part, Some(PartDrag::Thumb { .. }))
    }

    /// Moves a scroll container or the viewport to an offset on one axis, at once. `held`: the pointer drags the
    /// thumb. Without it the scroll has a direction, as a scroll of the wheel has.
    fn scroll_part(&mut self, node: Option<NodeId>, axis: usize, to: f32, held: bool) {
        let old = self.part_offset(node);
        let (dx, dy) = if axis == 0 { (0.0, to - old.y) } else { (to - old.x, 0.0) };
        match node {
            Some(n) => {
                let range = self.c.scroll_area(n);
                self.scroll_box(n, range, dx, dy, held);
            }
            None => {
                self.pan_viewport(Point::new(dx, dy), held);
            }
        }
    }

    /// Gives an element the size that puts its resize handle at the pointer: its `style` attribute gets `width` and
    /// `height`, as in Chrome.
    fn resize(&mut self, node: NodeId, parts: &Parts, grab: Point, min: Size) {
        let border_box = self.dom.style(node).is_some_and(|s| s.box_sizing == crate::style::BoxSizing::BorderBox);
        // The box has the lengths with the zoom, and the `style` attribute has them without it.
        let zoom = self.dom.style(node).map_or(1.0, |s| s.used_zoom());
        let edges = if border_box { Size::new(0.0, 0.0) } else { parts.edges };
        let size = size_at(parts);
        let mut values = Vec::new();
        for (name, on, old, new, edge) in [
            ("width", parts.axes.0, parts.rect.width, (size.width + grab.x).max(min.width), edges.width),
            ("height", parts.axes.1, parts.rect.height, (size.height + grab.y).max(min.height), edges.height),
        ] {
            if on && (new - old).abs() >= 0.01 {
                values.push((name, format!("{}px", ((new - edge).max(0.0) / zoom * 100.0).round() / 100.0)));
            }
        }
        // One task: a script that runs after it can remove the element.
        if !values.is_empty() {
            self.task(move |vm| values.iter().try_for_each(|(name, value)| crate::js::collections::set_decl(vm, node, name, value, false)));
        }
    }
}

/// The size of the border box that has its corner at the point.
fn size_at(parts: &Parts) -> Size {
    let width = if parts.left { parts.rect.right() - parts.point.x } else { parts.point.x - parts.rect.x };
    Size::new(width, parts.point.y - parts.rect.y)
}
