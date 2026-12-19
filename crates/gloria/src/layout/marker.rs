//! The symbols of the list markers (`disc`, `circle`, `square`, and the two disclosure symbols).
//!
//! The sizes are those of Chrome: they come from the ascent of the font in whole device pixels, not from a glyph.

use std::rc::Rc;

use super::fragment::{BoxContent, BoxFrag, FragKind, Fragment};
use crate::geom::{Edges, Rect};
use crate::style::{Bullet, ComputedStyle};

/// The space between the symbol of an outside marker and the list item, or an image and the list item, in device pixels.
const SPACE: f32 = 7.0;

/// The box of a symbol in the space of its line.
pub(super) struct Symbol {
    /// The size of the box on the inline axis.
    pub width: f32,
    /// The distance from the start of the box to the list item, for an outside marker.
    pub offset: f32,
    /// The symbol in the box: the top of the box is at the ascent of the font.
    pub rect: Rect,
}

impl Symbol {
    /// `ascent` is the rounded ascent of the font (`ComputedStyle::line_metrics`).
    pub fn new(ty: Bullet, style: &ComputedStyle, ascent: f32) -> Symbol {
        let p = style.inherited.pixels;
        if ty.is_disclosure() {
            let size = super::layout_unit(style.font_size * 0.66);
            return Symbol { width: size, offset: size + (SPACE + 1.0) / p, rect: Rect::new(0.0, ascent - size, size, size) };
        }
        let ascent = (ascent * p).round();
        let part = (ascent * 2.0 / 3.0).floor();
        let size = ((part + 1.0) / 2.0).floor();
        let top = (3.0 * (ascent - part) / 2.0).floor();
        Symbol { width: (size + 2.0) / p, offset: (part + SPACE + 1.0) / p, rect: Rect::new(1.0 / p, top / p, size / p, size / p) }
    }
}

/// The margins of a marker in a line, at its start and at its end. `None` is an image.
pub(super) fn inside_margins(symbol: Option<Bullet>, style: &ComputedStyle) -> (f32, f32) {
    let p = style.inherited.pixels;
    match symbol {
        None => (0.0, SPACE / p),
        Some(b) if b.is_disclosure() => (0.0, style.font_size * 0.4),
        Some(_) => (-1.0 / p, style.font_size),
    }
}

/// The space between an outside image and its list item.
pub(super) fn image_space(style: &ComputedStyle) -> f32 {
    SPACE / style.inherited.pixels
}

/// The fragment of a marker without text.
pub(super) fn fragment(rect: Rect, style: &Rc<ComputedStyle>, content: BoxContent) -> Fragment {
    Fragment::new(
        rect,
        FragKind::Box(Box::new(BoxFrag {
            style: style.clone(),
            node: None,
            border: Edges::default(),
            padding: Edges::default(),
            margin: Edges::default(),
            inset: Edges::default(),
            content,
            inline: false,
            first_baseline: None,
            last_baseline: None,
            end_baseline: None,
            flow_end: (0.0, 0.0),
            tracks: None,
            overflow: Rect::default(),
            sticky: Default::default(),
            flow: Default::default(),
            order: 0,
            slice: None,
            role: "marker",
            paint: Default::default(),
        })),
        Vec::new(),
    )
}
