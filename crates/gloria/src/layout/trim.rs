//! `text-box-trim` (CSS Inline 3, section 5): the first line of a block container has no space above its text, and the
//! last line has no space below it.
//!
//! The trim of a container goes to its first and to its last child in normal flow, if the child is a block container
//! without a border and a padding at that edge. The line knows the place: the edge is a distance from the baseline
//! (`text-box-edge` of the block container that has the line).

use super::tree::{BoxKind, Fieldset, LayoutBox};
use super::LayoutCx;
use crate::style::*;

/// The edges of a block container whose line has the trim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trim {
    pub start: bool,
    pub end: bool,
}

impl Trim {
    pub fn any(self) -> bool {
        self.start || self.end
    }

    /// A number for the key of `layout_box`.
    pub fn bits(self) -> u32 {
        u32::from(self.start) | u32::from(self.end) << 1
    }
}

impl<'a> LayoutCx<'a> {
    /// The trim of the lines in a block container: its own one, and the one of the container around it.
    pub(super) fn trim_of(&self, b: &LayoutBox) -> Trim {
        if !matches!(b.kind, BoxKind::Block | BoxKind::Cell | BoxKind::Caption) || b.fieldset != Fieldset::No {
            return Trim::default();
        }
        let own = b.style.text_box_trim;
        let outer = self.trim.filter(|t| std::ptr::eq(t.0, b)).map_or(Trim::default(), |t| t.1);
        if outer.any() {
            // The trim comes from a box around the box: a result that reads it does not stay (`super::kept`).
            self.unkept.set(true);
        }
        Trim { start: own.start() || outer.start, end: own.end() || outer.end }
    }

    /// Gives the part of `trim` that the child `c` takes to the layout of `c`.
    pub(super) fn trim_child(&mut self, c: &LayoutBox, trim: Trim, cb_width: f32) {
        let mut trim = trim;
        if trim.any() {
            let dims = self.dims(&c.style, cb_width);
            trim.start &= dims.border.top + dims.padding.top == 0.0;
            trim.end &= dims.border.bottom + dims.padding.bottom == 0.0;
        }
        self.trim = trim.any().then_some((c as *const LayoutBox, trim));
    }

    /// The distance from the baseline up to the edge of the text at the start, and the distance down to the edge at the
    /// end.
    pub(super) fn text_edges(&mut self, style: &ComputedStyle) -> (f32, f32) {
        use TextBoxEdge as E;
        let m = self.metrics(style);
        let over = match style.inherited.text.box_edge {
            E::Auto | E::Text | E::TextAlphabetic => m.ascent,
            E::Cap | E::CapAlphabetic => {
                let font = self.font(style);
                self.text.cap_height(font, style.font_size)
            }
            E::Ex | E::ExAlphabetic => m.x_height,
        };
        let under = match style.inherited.text.box_edge {
            E::Auto | E::Text | E::Cap | E::Ex => m.descent,
            E::TextAlphabetic | E::CapAlphabetic | E::ExAlphabetic => 0.0,
        };
        (over, under)
    }

    /// `text_edges` from the baseline of the lines of a block container (`metrics_on`).
    pub(super) fn text_edges_on(&mut self, style: &ComputedStyle, central: bool) -> (f32, f32) {
        let (over, under) = self.text_edges(style);
        let to_line = self.metrics(style).ascent - self.metrics_on(style, central).ascent;
        (over - to_line, under + to_line)
    }
}
