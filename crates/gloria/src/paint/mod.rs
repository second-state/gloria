//! The display list: the paint commands of one page, in paint order.
//!
//! The host reads the list and draws it. All coordinates are CSS pixels. The host multiplies by the device pixel ratio.

pub mod build;

use crate::geom::{Color, Edges, Point, Radii, Rect};
use crate::host::FontId;

/// A decoded image of the page. `Page::image` returns the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BorderStyle {
    #[default]
    None,
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

impl BorderStyle {
    pub fn is_visible(self) -> bool {
        !matches!(self, BorderStyle::None | BorderStyle::Hidden)
    }
}

/// A linear gradient. `start` and `end` are points in page coordinates. A stop has a position from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
    pub start: Point,
    pub end: Point,
    pub stops: Vec<(f32, Color)>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DisplayItem {
    /// A filled rectangle.
    Rect {
        rect: Rect,
        color: Color,
        radii: Radii,
    },
    /// The four borders of a box. `rect` is the border box. The order of the arrays is top, right, bottom, left.
    Border {
        rect: Rect,
        widths: Edges,
        colors: [Color; 4],
        styles: [BorderStyle; 4],
        radii: Radii,
    },
    /// A rectangle filled with a gradient.
    Gradient {
        rect: Rect,
        radii: Radii,
        gradient: LinearGradient,
    },
    /// A box shadow. `rect` is the border box (outer shadow) or the padding box (inset shadow).
    Shadow {
        rect: Rect,
        radii: Radii,
        offset: Point,
        blur: f32,
        spread: f32,
        color: Color,
        inset: bool,
    },
    /// One run of text on one line. `origin` is the left end of the baseline. `width` is the width that layout used.
    Text {
        origin: Point,
        text: String,
        font: FontId,
        size: f32,
        color: Color,
        letter_spacing: f32,
        word_spacing: f32,
        width: f32,
    },
    /// A straight line, for text decorations.
    Line {
        from: Point,
        to: Point,
        width: f32,
        color: Color,
        style: BorderStyle,
    },
    /// The part `source` of an image (in image pixels), drawn into `rect`.
    Image {
        rect: Rect,
        image: ImageId,
        source: Rect,
        radii: Radii,
    },
    /// Starts a clip. The items up to the matching `PopClip` are drawn only inside the rounded rectangle.
    PushClip {
        rect: Rect,
        radii: Radii,
    },
    PopClip,
    /// Starts a transform. The matrix is `[a, b, c, d, e, f]` as in CSS `matrix()`. It applies in page coordinates.
    PushTransform {
        matrix: [f32; 6],
    },
    PopTransform,
    /// Starts a group. The host draws the items up to the matching `PopOpacity` together, then blends them with the opacity.
    PushOpacity {
        opacity: f32,
        bounds: Rect,
    },
    PopOpacity,
}

/// The paint commands of one page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
    /// The color behind the page (the canvas background).
    pub background: Color,
}

/// A decoded image: 8-bit RGBA, not premultiplied, rows from top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
