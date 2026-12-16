//! The two ends of a selection, for the handles that a host with a touch screen draws (docs/browser-design.md, section
//! 7, "The handles of a selection"). The page draws no handle.

use super::{edit, text_control_kind};
use crate::dom::{DomTree, NodeId, Pos};
use crate::editing as doc;
use crate::geom::{Point, Rect};
use crate::page::Page;
use crate::style::UserSelect;
use std::cmp::Ordering;

/// One end of a selection, in the order of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionEnd {
    Start,
    End,
}

/// The places of the two ends of a selection (`Page::selection_ends`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionEnds {
    /// The rectangle of a caret at the start of the selected text: its line gives the height.
    pub start: Rect,
    /// The rectangle of a caret at the end.
    pub end: Rect,
}

impl Page {
    /// The places of the two ends of the selection in the viewport of the host: the selection that `selected_text`
    /// gives. `None` if it is empty. The places change when the page scrolls, zooms, or has a new layout: a host that
    /// shows handles reads them after each `pump` that asks for paint. A place can be outside of the screen.
    pub fn selection_ends(&mut self) -> Option<SelectionEnds> {
        self.in_key_frame(|page| {
            page.update_layout();
            let (start, end) = page.local_ends()?;
            Some(SelectionEnds { start: page.on_screen(start)?, end: page.on_screen(end)? })
        })
    }

    /// Moves one end of the selection to the text at a point of the viewport of the host. The other end stays. The
    /// point is in the line of the text: a host subtracts the distance from the line to the finger on its handle. An
    /// end that goes over the other one becomes the other one, and the result is the end that is at the point now. The
    /// selection does not become empty. `None` if there is no selection.
    pub fn move_selection_end(&mut self, end: SelectionEnd, x: f32, y: f32) -> Option<SelectionEnd> {
        self.in_key_frame(|page| {
            page.update_layout();
            let at = page.in_frame(0, |top| top.c.view().point_in_page(Point::new(x, y)))?;
            let at = page.point_in_frame(page.frame, at)?;
            let order = match page.selected_control() {
                Some(n) => page.move_control_end(n, end, at),
                None => page.move_document_end(end, at),
            }?;
            Some(match order {
                Ordering::Less => SelectionEnd::Start,
                Ordering::Equal => end,
                Ordering::Greater => SelectionEnd::End,
            })
        })
    }

    fn selected_control(&self) -> Option<NodeId> {
        self.dom.document_data().focus.filter(|n| text_control_kind(&self.dom, *n).is_some())
    }

    /// The selected part of the value of a text control.
    fn control_range(&self, n: NodeId) -> Option<(usize, usize)> {
        let value = self.dom.control_value(n);
        let (a, b) = self.dom.selection(n);
        let range = (edit::floor_boundary(&value, a.min(b)), edit::floor_boundary(&value, a.max(b)));
        (range.0 < range.1).then_some(range)
    }

    /// The places of the two ends in the viewport of the current document.
    fn local_ends(&mut self) -> Option<(Rect, Rect)> {
        if let Some(n) = self.selected_control() {
            let (a, b) = self.control_range(n)?;
            return Some((self.place_in_control(n, Some(a))?, self.place_in_control(n, Some(b))?));
        }
        let (start, end, _) = doc::range(&self.dom).filter(|r| r.0 != r.1)?;
        let map = self.selection_map()?;
        let text = self.c.hosts.text.get_mut().as_mut();
        let parts = map.range_parts(&self.dom, text, start, end);
        let mut rect = |i: usize, last: bool, pos: Pos| {
            let part = &parts[i];
            let rect = match part.text {
                Some((a, b)) => {
                    let rects = map.text_parts(&self.dom, text, part.node, (part.src.0 + a, part.src.0 + b));
                    if last { rects.last().copied() } else { rects.first().copied() }
                }
                None => map.box_rect(part.node),
            }?;
            // At the break of a line, a boundary point has two places: the one at the selected text is right.
            let place = map.place(&self.dom, text, pos).map(|p| p.rect);
            let touches = |p: &Rect| p.x <= rect.right() + 1.0 && p.right() >= rect.x - 1.0 && p.y < rect.bottom() && p.bottom() > rect.y;
            let edge = Rect::new(if last { rect.right() } else { rect.x }, rect.y, 0.0, rect.height);
            Some(place.filter(touches).unwrap_or(edge))
        };
        let last = parts.len().checked_sub(1)?;
        Some((rect(0, false, start)?, rect(last, true, end)?))
    }

    /// Moves an end of the selection of a text control. The result is the order of the new place and of the other end.
    fn move_control_end(&mut self, n: NodeId, end: SelectionEnd, at: Point) -> Option<Ordering> {
        let (a, b) = self.control_range(n)?;
        let other = if end == SelectionEnd::Start { b } else { a };
        let to = self.text_offset_at(n, at.x, at.y)?;
        if to != other {
            self.set_text_selection(n, other, to);
        }
        Some(to.cmp(&other))
    }

    /// The same for the selection of the document.
    fn move_document_end(&mut self, end: SelectionEnd, at: Point) -> Option<Ordering> {
        let (a, b, _) = doc::range(&self.dom).filter(|r| r.0 != r.1)?;
        let other = if end == SelectionEnd::Start { b } else { a };
        // The selection stays in its editing host and in an element with `user-select: contain`.
        let root = doc::editing_host(&self.dom, other.node).or_else(|| doc::user_select_root(&self.dom, other.node, UserSelect::Contain));
        let map = self.selection_map()?;
        let to = map.position_at(&self.dom, self.c.hosts.text.get_mut().as_mut(), at.x, at.y, root, root.is_some())?;
        let order = doc::compare(&self.dom, to, other);
        if order == Ordering::Equal || doc::user_select(&self.dom, to.node) == UserSelect::None {
            return Some(Ordering::Equal);
        }
        self.set_user_selection(Some((other, to)));
        Some(order)
    }
}
