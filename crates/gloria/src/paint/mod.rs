//! The display list: the paint commands of one page, in paint order.
//!
//! The host reads the list and draws it. All coordinates are CSS pixels. The host multiplies by the device pixel ratio.

mod border_image;
pub mod build;
pub(crate) mod decoration;
mod edge;
mod space;
pub(crate) mod text_clip;

use crate::geom::{Color, Edges, Point, Radii, Rect};
use crate::host::FontId;
pub use crate::style::MaskComposite;
pub use crate::writing::TextFlow;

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

impl Gradient {
    /// The alpha at a point, from 0 to 255.
    pub(crate) fn alpha_at(&self, p: Point) -> f32 {
        let at = match self.shape {
            GradientShape::Linear { start, end } => {
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                ((p.x - start.x) * dx + (p.y - start.y) * dy) / (dx * dx + dy * dy).max(f32::MIN_POSITIVE)
            }
            GradientShape::Radial { center, radius_x, radius_y } => ((p.x - center.x) / radius_x).hypot((p.y - center.y) / radius_y),
            GradientShape::Conic { center, angle } => (((p.x - center.x).atan2(center.y - p.y).to_degrees() - angle) / 360.0).rem_euclid(1.0),
        };
        let (Some(first), Some(last)) = (self.stops.first(), self.stops.last()) else { return 0.0 };
        let length = last.0 - first.0;
        let at = if self.repeating && length > 0.0 { first.0 + (at - first.0).rem_euclid(length) } else { at };
        // The first stop after the point.
        let i = self.stops.partition_point(|s| s.0 <= at);
        match (i.checked_sub(1).map(|i| self.stops[i]), self.stops.get(i)) {
            (Some((a, from)), Some(&(b, to))) => f32::from(from.a) + (f32::from(to.a) - f32::from(from.a)) * (at - a) / (b - a),
            (Some((_, c)), None) | (None, Some(&(_, c))) => f32::from(c.a),
            (None, None) => 0.0,
        }
    }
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

/// One filter function of a group (Filter Effects 1, section 5). The functions operate in the sRGB color space.
/// `gloria::filter` has the exact formula of each function and a software implementation (`filter::apply`).
///
/// The builder clamps each amount to its range, so the values are finite and not negative. The lengths are in
/// CSS pixels of the coordinates of the item: a transform scales a blur and moves a shadow.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// A Gaussian blur with this standard deviation.
    Blur(f32),
    /// Multiplies R, G, and B by the amount.
    Brightness(f32),
    /// `C' = amount * C + (0.5 - 0.5 * amount)` for R, G, and B.
    Contrast(f32),
    /// The amount is from 0 to 1.
    Grayscale(f32),
    /// The angle in degrees.
    HueRotate(f32),
    /// The amount is from 0 to 1. `C' = amount + C * (1 - 2 * amount)` for R, G, and B.
    Invert(f32),
    /// The amount is from 0 to 1. Multiplies the alpha by the amount.
    Opacity(f32),
    Saturate(f32),
    /// The amount is from 0 to 1.
    Sepia(f32),
    /// A copy of the alpha of the group, blurred with the standard deviation `std_dev`, moved by `offset`, and
    /// filled with `color`. The group is drawn over the shadow.
    DropShadow { offset: Point, std_dev: f32, color: Color },
    /// An SVG `filter` element (`filter: url(#id)`). `origin` is the origin of its user space in the coordinates of the
    /// item, and `zoom` is the number of CSS pixels of one unit. A host applies it with `filter::apply`. A host that
    /// does not know it draws the group without the filter.
    Svg { filter: std::rc::Rc<crate::svg::SvgFilter>, origin: Point, zoom: f32 },
}

/// A blend mode of Compositing and Blending Level 1, section 10 (`mix-blend-mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Source over: no blend.
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// `plus-lighter`: the sum of the two colors with premultiplied alpha, and the sum of the alphas, each at most 1.
    PlusLighter,
}

const BLEND_NAMES: [(&str, BlendMode); 17] = [
    ("normal", BlendMode::Normal),
    ("multiply", BlendMode::Multiply),
    ("screen", BlendMode::Screen),
    ("overlay", BlendMode::Overlay),
    ("darken", BlendMode::Darken),
    ("lighten", BlendMode::Lighten),
    ("color-dodge", BlendMode::ColorDodge),
    ("color-burn", BlendMode::ColorBurn),
    ("hard-light", BlendMode::HardLight),
    ("soft-light", BlendMode::SoftLight),
    ("difference", BlendMode::Difference),
    ("exclusion", BlendMode::Exclusion),
    ("hue", BlendMode::Hue),
    ("saturation", BlendMode::Saturation),
    ("color", BlendMode::Color),
    ("luminosity", BlendMode::Luminosity),
    ("plus-lighter", BlendMode::PlusLighter),
];

impl BlendMode {
    /// The blend mode of a CSS keyword. The keywords are in lower case.
    pub fn from_kw(s: &str) -> Option<BlendMode> {
        BLEND_NAMES.iter().find(|b| b.0 == s).map(|b| b.1)
    }

    /// The CSS keyword.
    pub fn name(self) -> &'static str {
        BLEND_NAMES.iter().find(|b| b.1 == self).map_or("normal", |b| b.0)
    }
}

/// The backdrop of a group (`backdrop-filter`, Filter Effects 2).
#[derive(Clone, Debug, PartialEq)]
pub struct Backdrop {
    /// The border box of the element, in the coordinates of the item.
    pub rect: Rect,
    pub radii: Radii,
    /// Not empty.
    pub filters: Vec<Filter>,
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
        /// The form of vertical text, or `Horizontal`. See `TextFlow` for what the host draws.
        flow: TextFlow,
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
    /// Starts a projection: the picture of a plane that a 3D transform with a perspective turns. Only such a
    /// transform makes this item; each other transform is a `PushTransform`. The host does these steps:
    ///
    /// 1. It starts a new transparent layer in the coordinates of the items. `bounds` contains the items.
    /// 2. It draws the items up to the matching `PopProjection` into the layer.
    /// 3. It draws the layer through `matrix` and through the transforms and the clips that are open at the push.
    ///
    /// `matrix` has three rows with three numbers. A point (x, y) of the items goes to the page point (X / W, Y / W)
    /// with (X, Y, W) = matrix * (x, y, 1). A point with `W <= 0` is behind the viewer: the host does not draw it.
    ///
    /// A host that cannot draw a projection uses `affine` as the matrix of a `PushTransform`: it is the nearest
    /// affine map at the center of the box.
    PushProjection {
        matrix: [f32; 9],
        bounds: Rect,
        affine: [f32; 6],
    },
    PopProjection,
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
    /// Starts a group with effects: `filter`, `backdrop-filter`, `mix-blend-mode`, and the isolation of a stacking
    /// context. The host does these steps:
    ///
    /// 1. It starts a new transparent layer.
    /// 2. If `backdrop` is not `None`: it copies the pixels of the layer below (the pixels that the items before
    ///    the push drew into the nearest open group, or into the page), applies the filters of the backdrop to the
    ///    copy, and draws the copy into the new layer inside the rounded rectangle of the backdrop.
    /// 3. It draws the items up to the matching `PopEffect` into the new layer.
    /// 4. It applies `filters` to the layer, in order.
    /// 5. If `mask` is not `None`: it multiplies the layer by the coverage of the mask (`GroupMask`).
    /// 6. It multiplies the layer by `opacity`.
    /// 7. It composites the layer into the layer below with `blend`, through the clips that are open at the push.
    ///
    /// `bounds` contains the items before the filters. A group can have no filters, an opacity of 1, and the blend
    /// mode `Normal`: it isolates the blend modes of the items in it. A host that does not know this item draws
    /// the items without the effects.
    PushEffect {
        bounds: Rect,
        opacity: f32,
        filters: Vec<Filter>,
        blend: BlendMode,
        backdrop: Option<Box<Backdrop>>,
        mask: Option<Box<GroupMask>>,
    },
    PopEffect,
}

/// The mask of a group (`mask-image`): for each pixel of the group, the coverage from 0 to 1. The host starts with
/// the first layer, and it combines each other layer with the result of the layers before it. The layers draw with
/// the transform that is current at the push of the group, and without its clips.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupMask {
    /// The layers from the bottom to the top.
    pub layers: Vec<MaskLayer>,
}

/// One layer of a mask. The host draws `items` into a new transparent layer. The coverage of a pixel is its alpha
/// value. If `luminance` is true, the coverage is the luminance of the color, multiplied by the alpha value.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayer {
    /// Images and gradients, with clips. There is no group and no text in the list.
    pub items: Vec<DisplayItem>,
    pub luminance: bool,
    /// The combination with the layers before it. With the coverage `s` of this layer and `d` of the layers before
    /// it: `Add` is `s + d - s * d`, `Subtract` is `s * (1 - d)`, `Intersect` is `s * d`, and `Exclude` is
    /// `s * (1 - d) + d * (1 - s)`. It has no effect for the first layer.
    pub composite: MaskComposite,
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
