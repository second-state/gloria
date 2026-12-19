//! The layout of a document in quirks mode (the Quirks Mode Standard; HTML Standard, sections 15.3.4 and 15.3.10).
//! `docs/browser-design.md`, section 6, "Quirks mode", has the rules and the differences from the standards.

use super::block::Margin;
use super::tree::{BoxKind, LayoutBox};
use super::{multicol, Cb, Dims, LayoutCx};
use crate::css::properties::Prop;
use crate::dom::QuirksMode;
use crate::style::*;

impl LayoutCx<'_> {
    pub(super) fn in_quirks(&self) -> bool {
        self.quirks == QuirksMode::Quirks
    }

    /// The line height calculation quirk applies in limited quirks mode too.
    pub(super) fn has_line_quirk(&self) -> bool {
        self.quirks != QuirksMode::NoQuirks
    }

    /// A vertical margin of a box. In quirks mode, the margins of the engine sheet with the unit `__qem` have a mark.
    fn margin(&self, style: &ComputedStyle, side: Prop, v: f32) -> Margin {
        if self.in_quirks() && style.quirk.has(side) { Margin::quirky(v) } else { Margin::of(v) }
    }

    pub(super) fn own_top_margin(&self, style: &ComputedStyle, dims: &Dims) -> Margin {
        self.margin(style, Prop::MarginTop, dims.margin.top)
    }

    pub(super) fn own_bottom_margin(&self, style: &ComputedStyle, dims: &Dims) -> Margin {
        self.margin(style, Prop::MarginBottom, dims.margin.bottom)
    }

    /// The bottom margin of a box that its margins collapse through. It has the mark of the top margin, as in Chrome.
    pub(super) fn own_through_margin(&self, style: &ComputedStyle, dims: &Dims) -> Margin {
        self.margin(style, Prop::MarginTop, dims.margin.bottom)
    }

    /// True if the margins with the mark go away at the start and at the end of the content: the body, and each cell.
    pub(super) fn drops_margins(&self, b: &LayoutBox) -> bool {
        self.in_quirks() && (b.kind == BoxKind::Cell || b.style.quirk.is_body())
    }

    /// True if the box fills its containing block: the root element fills the viewport, and the body fills the root element.
    pub(super) fn fills(&self, b: &LayoutBox) -> bool {
        let s = &b.style;
        self.in_quirks()
            && (s.is_root || s.quirk.is_body())
            && s.height.is_auto()
            && matches!(b.kind, BoxKind::Block | BoxKind::Flex | BoxKind::Grid)
            && !s.is_floating()
            && !s.is_out_of_flow()
            && !b.is_inline_level()
    }

    /// The content-box height of a box that fills its containing block, with the limits of the height.
    pub(super) fn fill_height(&self, b: &LayoutBox, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        let height = cb_height.filter(|_| self.fills(b))?;
        Some(self.clamp_height(&b.style, Self::stretch_height(&b.style, height, dims), cb_height, dims))
    }

    /// The base of the percentage heights in the content of a box without a definite height. The base of the
    /// containing block goes through a box with `height: auto`. It does not go through a cell, a box out of flow, a flex
    /// container, a grid, and a multi-column container.
    pub(super) fn base_through(&self, b: &LayoutBox, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        if !self.in_quirks() {
            return None;
        }
        let through = b.kind == BoxKind::Block && b.style.height.is_auto() && !b.style.is_out_of_flow() && !multicol::applies(b);
        self.fill_height(b, cb_height, dims).or(cb_height.filter(|_| through))
    }

    /// The height of the containing block for the things that read no base from a box around it: the limits of a
    /// replaced element, the offsets of a relative box, and `stretch`.
    pub(super) fn real_base(&self, height: Option<f32>) -> Option<f32> {
        if height.is_some() {
            self.read_context();
        }
        height.filter(|_| !self.base_passed)
    }

    /// The containing block for a block in the content of `parent`. A cell gives its height to the percentages of its
    /// children, but the height does not go through a child.
    pub(super) fn cb_in(&self, parent: &ComputedStyle, c: &LayoutBox, cb: Cb) -> Cb {
        let stops = self.in_quirks() && parent.display == Display::TableCell && c.node.is_some() && c.kind == BoxKind::Block && c.style.height.is_auto();
        Cb { height: cb.height.filter(|_| !stops), ..cb }
    }
}
