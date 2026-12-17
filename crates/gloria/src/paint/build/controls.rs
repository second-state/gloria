//! The boxes and the marks of the form controls (`crate::theme` has the colors).

use super::{Builder, DisplayItem};
use crate::dom::{DomTree, ElementState};
use crate::geom::{Color, Edges, Point, Radii, Rect};
use crate::layout::fragment::{BoxContent, BoxFrag, Fragment};
use crate::paint::BorderStyle;
use crate::style::{Appearance, ComputedStyle, Direction};
use crate::theme::{self, Part, Theme};

/// The radius of the corners of a control.
const RADIUS: f32 = 2.0;

fn round(r: f32) -> Radii {
    Radii([(r, r); 4])
}

impl Builder<'_> {
    /// The part of the theme that paints the box. `None`: the box has the look of its style.
    pub(super) fn theme_part(&self, b: &BoxFrag) -> Option<(Part, Theme)> {
        if b.style.appearance == Appearance::None {
            return None;
        }
        match b.node {
            Some(n) => theme::part(self.input.dom, n, &b.style).map(|part| (part, Theme::of(self.input.dom, n, &b.style))),
            // The button of a file control.
            None => (b.role == "control" && b.style.authored == 0).then(|| (Part::Button, Theme::of_file_button(&b.style))),
        }
    }

    /// Paints a control with the look of the theme. Returns false if the box has the look of its style.
    pub(super) fn themed(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect) -> bool {
        let Some((part, theme)) = self.theme_part(b) else { return false };
        let zoom = b.style.used_zoom();
        let radii = round(RADIUS * zoom);
        self.outer_shadows(&b.style, rect, radii);
        if part != Part::Mark {
            let (fill, line) = theme.colors(part);
            // The width of the line is a whole number of pixels, as the width of each border.
            self.control_box(rect, fill, line, radii, zoom.floor().max(1.0));
        }
        match b.content {
            BoxContent::Check { radio, checked } => {
                let mixed = !radio && b.node.is_some_and(|n| self.input.dom.state(n).contains(ElementState::INDETERMINATE));
                self.check(rect, &theme, radio, checked, mixed, zoom);
            }
            _ => self.box_content(f, b, rect, radii),
        }
        true
    }

    fn control_box(&mut self, rect: Rect, fill: Color, line: Color, radii: Radii, width: f32) {
        self.items.push(DisplayItem::Rect { rect, color: fill, radii });
        self.items.push(DisplayItem::Border { rect, widths: Edges::new(width, width, width, width), colors: [line; 4], styles: [BorderStyle::Solid; 4], radii });
    }

    /// A check box or a radio button: a square in the middle of the box.
    fn check(&mut self, rect: Rect, theme: &Theme, radio: bool, checked: bool, mixed: bool, zoom: f32) {
        let size = rect.width.min(rect.height);
        let r = Rect::new(rect.x + (rect.width - size) / 2.0, rect.y + (rect.height - size) / 2.0, size, size);
        let theme = if checked || mixed { theme.on_accent() } else { *theme };
        let (fill, line) = theme.colors(Part::Field);
        if radio {
            let line = if checked { theme.accent() } else { line };
            self.control_box(r, fill, line, round(size / 2.0), zoom);
            if checked {
                let dot = size * 0.6;
                let rect = Rect::new(r.x + size * 0.2, r.y + size * 0.2, dot, dot);
                self.items.push(DisplayItem::Rect { rect, color: line, radii: round(dot / 2.0) });
            }
            return;
        }
        let radii = round(RADIUS * zoom);
        if !checked && !mixed {
            return self.control_box(r, fill, line, radii, zoom);
        }
        self.items.push(DisplayItem::Rect { rect: r, color: theme.accent(), radii });
        let color = theme.mark();
        let p = |x: f32, y: f32| Point::new(r.x + size * x, r.y + size * y);
        if mixed {
            let height = size * 2.0 / 13.0;
            let rect = Rect::new(r.x + size * 0.2, r.y + (size - height) / 2.0, size * 0.6, height);
            return self.items.push(DisplayItem::Rect { rect, color, radii: round(height / 2.0) });
        }
        let width = size * 0.16;
        // The two lines of the mark meet at almost a right angle: each of them is longer by one half of its width there.
        for (from, to, start, end) in [(p(0.2, 0.5), p(0.4, 0.7), 0.0, 0.5), (p(0.4, 0.7), p(0.8, 0.2), 0.5, 0.0)] {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let k = width / dx.hypot(dy).max(0.01);
            let from = Point::new(from.x - dx * k * start, from.y - dy * k * start);
            let to = Point::new(to.x + dx * k * end, to.y + dy * k * end);
            self.items.push(DisplayItem::Line { from, to, width, color, style: BorderStyle::Solid });
        }
    }

    /// The arrow of a drop-down list: 8 pixels wide and 4 pixels high, at the end side. Its line does not become wider
    /// with the zoom, as in Chrome.
    pub(super) fn select_arrow(&mut self, style: &ComputedStyle, rect: Rect) {
        let z = style.used_zoom();
        let x = if style.direction == Direction::Rtl { rect.x + 6.5 * z } else { rect.right() - 6.5 * z };
        let y = rect.y + rect.height / 2.0;
        let tip = Point::new(x, y + 2.0 * z);
        for side in [-4.0, 4.0] {
            self.items.push(DisplayItem::Line { from: Point::new(x + side * z, y - 2.0 * z), to: tip, width: 1.0, color: style.color, style: BorderStyle::Solid });
        }
    }
}
