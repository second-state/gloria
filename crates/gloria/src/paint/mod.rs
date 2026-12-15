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

/// A gradient: a color for each point of the plane.
///
/// The shape gives each point a position, which is a number. A stop is a position and a color. The list has two
/// stops or more, and the positions do not decrease. A position can be less than 0 or more than 1.
/// Between two stops the color changes linearly, with premultiplied alpha. A color hint of CSS is already a
/// group of stops. Before the first stop the color is the first color. After the last stop it is the last color.
/// If `repeating` is true, the part between the first stop and the last stop repeats in the two directions.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub shape: GradientShape,
    pub stops: Vec<(f32, Color)>,
    pub repeating: bool,
}

/// The shape of a gradient. The points are in the coordinates of the item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    /// The position of a point is the place of its projection on the line from `start` (0) to `end` (1).
    Linear { start: Point, end: Point },
    /// The position is 0 at the center and 1 on the ellipse with these radii: for a point at the distance
    /// `(dx, dy)` from the center it is `sqrt((dx / radius_x)^2 + (dy / radius_y)^2)`. The radii are more than zero.
    Radial { center: Point, radius_x: f32, radius_y: f32 },
    /// The position is the angle of the ray from the center to the point, as a part of one turn. Position 0 is
    /// the ray at `angle` degrees, where 0 is up and 90 is right. The position grows clockwise to 1.
    Conic { center: Point, angle: f32 },
}

/// How the host draws an image whose size on the screen is not its size in pixels (`image-rendering`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sampling {
    /// A filter that mixes the pixels around each point, for example bilinear: for photographs.
    #[default]
    Smooth,
    /// The nearest pixel, without a mix: each pixel of the image stays a sharp rectangle (`pixelated`, `crisp-edges`).
    Nearest,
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
    /// A rounded rectangle filled with a gradient. The rectangle only limits the fill: the shape of the gradient
    /// has its own points. A background that repeats is one item for each tile.
    Gradient {
        rect: Rect,
        radii: Radii,
        gradient: Gradient,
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
    /// The text is in logical order and has one direction. With `rtl`, the host draws its glyphs from right to
    /// left, and it uses the mirrored glyphs of the characters with the property Bidi_Mirrored (rule L4 of the
    /// Unicode Bidirectional Algorithm): the first character of the text is at the right end.
    Text {
        origin: Point,
        text: String,
        font: FontId,
        size: f32,
        color: Color,
        letter_spacing: f32,
        word_spacing: f32,
        width: f32,
        rtl: bool,
    },
    /// A straight line, for text decorations.
    Line {
        from: Point,
        to: Point,
        width: f32,
        color: Color,
        style: BorderStyle,
    },
    /// The part `source` of an image (in image pixels), drawn into `rect`. `sampling` says how the host finds the
    /// color of a point when the size of `rect` in device pixels is not the size of `source`.
    Image {
        rect: Rect,
        image: ImageId,
        source: Rect,
        radii: Radii,
        sampling: Sampling,
    },
    /// Starts a clip. The items up to the matching `PopClip` are drawn only inside the rounded rectangle.
    PushClip {
        rect: Rect,
        radii: Radii,
    },
    PopClip,
    /// Starts a clip with the shape of a polygon. The points are in page coordinates. The fill rule is `evenodd`
    /// if `even_odd` is true, and `nonzero` if not. The matching `PopClip` ends the clip.
    PushClipPolygon {
        points: Vec<Point>,
        even_odd: bool,
    },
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
    /// Starts a group with a blur. The host draws the items up to the matching `PopBlur` together, then blurs the
    /// group with a Gaussian function that has a standard deviation of `radius / 2`. `bounds` contains the items
    /// before the blur.
    PushBlur {
        radius: f32,
        bounds: Rect,
    },
    PopBlur,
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
