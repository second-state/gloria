//! The sizes of the form controls that are block containers, as in Chrome: the numbers of characters of a text field
//! and the rows of a list box.

use super::tree::{Control, LayoutBox};
use super::LayoutCx;
use crate::geom::Size as GSize;
use crate::style::{Appearance, ComputedStyle, LineHeight};

/// Chrome does not use the average width of the characters of these fonts: a text field has the width of a number of
/// zeros. The default font of Chrome on macOS, which `serif` names, is Times.
const ZERO_WIDTH: [&str; 35] = [
    "serif", "american typewriter", "arial hebrew", "chalkboard", "cochin", "corsiva hebrew", "courier", "euphemia ucas",
    "geneva", "gill sans", "hei", "helvetica", "hoefler text", "inaimathi", "kai", "lucida grande", "marker felt", "monaco",
    "mshtakan", "new peninim mt", "osaka", "raanana", "stheiti", "symbol", "times", "apple braille", "apple ligothic",
    "apple lisung", "apple symbols", "applegothic", "applemyungjo", "#gungseo", "#headlinea", "#pcmyungjo", "#pilgi",
];

/// The room of the scroll bar of a `textarea`.
const SCROLL_BAR: f32 = 16.0;

impl LayoutCx<'_> {
    /// The line height in a text field. A `line-height` that is less than the normal one has no effect.
    pub(super) fn field_line(&mut self, style: &ComputedStyle) -> f32 {
        let line = self.line_height(style);
        if style.line_height == LineHeight::Normal { line } else { line.max(self.normal_line(style)) }
    }

    fn normal_line(&mut self, style: &ComputedStyle) -> f32 {
        let m = self.metrics(style);
        m.ascent + m.descent + m.line_gap
    }

    /// The width of `cols` characters in a text field. The last character of an `input` has room for a wide one.
    fn field_width(&mut self, style: &ComputedStyle, cols: u32, input: bool) -> f32 {
        let (font, size) = (self.font(style), style.font_size);
        let cols = cols as f32;
        if style.font_family.first().is_some_and(|f| ZERO_WIDTH.iter().any(|z| z.eq_ignore_ascii_case(f))) {
            return (cols * self.text.measure(font, size, "0")).ceil();
        }
        let x = self.text.average_width(font, size);
        let average = x.max(x.round());
        if input {
            let widest = average.max(self.metrics(style).ascent.round());
            (average * (cols - 1.0).max(0.0) + widest).ceil()
        } else {
            (average * cols).ceil()
        }
    }

    /// The size that a form control has when its width or height is `auto`: content-box width and height.
    pub fn control_size(&mut self, b: &LayoutBox) -> (Option<f32>, Option<f32>) {
        let style = &b.style;
        match &b.control {
            Some(Control::TextInput { cols }) => (cols.map(|cols| self.field_width(style, cols, true)), Some(self.field_line(style))),
            Some(Control::TextArea { cols, rows }) => (Some(self.field_width(style, *cols, false) + SCROLL_BAR), Some(*rows as f32 * self.line_height(style))),
            Some(Control::Select { options, rows: 1 }) => {
                let pad = if style.appearance == Appearance::None { 0.0 } else { 16.0 * style.used_zoom() };
                let width = match self.contained(b).0 {
                    Some(w) => w,
                    None => options.iter().fold(0.0f32, |w, o| w.max(self.measure(style, o))),
                };
                (Some(width + pad), None)
            }
            // The options are the children of a list box: they give the width.
            Some(Control::Select { rows, .. }) => (self.contained(b).0, Some(*rows as f32 * self.row_height(b))),
            // The width of 34 characters, as in Chrome.
            Some(Control::File) => (Some((34.0 * self.measure(style, "0")).ceil()), None),
            Some(Control::Button | Control::InputButton | Control::Content) | None => (None, None),
            Some(Control::Symbol(ty)) => {
                let m = self.metrics(style);
                (Some(super::marker::Symbol::new(*ty, style, m.ascent).width), Some(m.ascent + m.descent))
            }
        }
    }

    /// The height of one row of a list box: the height of the first option.
    fn row_height(&mut self, list: &LayoutBox) -> f32 {
        let is_option = |b: &&LayoutBox| b.node.is_some() && b.style.min_height != crate::style::Size::Auto;
        let option = list.children.iter().flat_map(|c| std::iter::once(c).chain(c.children.iter())).find(is_option);
        let Some(option) = option else {
            let style = &list.style;
            return self.line_height(style).max(1.2 * style.font_size) + style.used_zoom();
        };
        let dims = self.dims(&option.style, 0.0);
        let line = self.line_height(&option.style);
        Self::clamp_height_in(&option.style, line, Some(line), None, &dims) + dims.bp_v()
    }

    /// The line of a text field has its place in the middle of the content box, also if it is higher than the box.
    /// Returns the offsets of the line box and of its baseline from the top of the content box.
    pub(super) fn field_place(&mut self, style: &ComputedStyle, content: GSize) -> (f32, f32) {
        let line = self.field_line(style);
        let m = self.metrics(style);
        let top = (content.height - line) / 2.0;
        (top, top + style.leading_above(&m, line) + m.ascent)
    }
}
