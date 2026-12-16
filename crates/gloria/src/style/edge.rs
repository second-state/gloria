//! The edge of a box with another form than a rounded rectangle: `corner-shape` (CSS Borders 4, section 3) and
//! `border-shape` (the same, section 5). `paint::edge` makes the polygons.

use super::{FromSv, ShapeValue};
use crate::css::properties::Sv;
use crate::css::values::{Ctx, LP};

/// The parameter of the superellipse of a corner: 1 is an ellipse, 0 is a line, and a negative number is a curve
/// that goes into the box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub f32);

impl Curve {
    pub const ROUND: Curve = Curve(1.0);
    pub const NAMES: [(&'static str, f32); 6] = [
        ("round", 1.0),
        ("squircle", 2.0),
        ("bevel", 0.0),
        ("scoop", -1.0),
        ("notch", f32::NEG_INFINITY),
        ("square", f32::INFINITY),
    ];

    pub(crate) fn text(self) -> String {
        match self.0 {
            f32::INFINITY => "superellipse(infinity)".to_string(),
            f32::NEG_INFINITY => "superellipse(-infinity)".to_string(),
            v => format!("superellipse({})", crate::css::serialize::number(v)),
        }
    }

    /// The value between two curves. The place of the middle of the curve on the diagonal is linear in `t`.
    pub(crate) fn mix(self, to: Curve, t: f32) -> Curve {
        let half = |s: f32| 0.5f64.powf(0.5f64.powf(f64::from(s).abs()));
        let place = |c: Curve| if c.0 < 0.0 { 1.0 - half(c.0) } else { half(c.0) };
        let p = (place(self) + (place(to) - place(self)) * f64::from(t)).clamp(0.0, 1.0);
        let curve = |p: f64| (0.5f64.ln() / p.ln()).log2() as f32;
        Curve(if p >= 1.0 {
            f32::INFINITY
        } else if p <= 0.0 {
            f32::NEG_INFINITY
        } else if p < 0.5 {
            -curve(1.0 - p)
        } else {
            curve(p)
        })
    }
}

impl FromSv for Curve {
    fn from_sv(sv: &Sv, _: &Ctx) -> Option<Curve> {
        if let Sv::Num(v) = sv { Some(Curve(*v)) } else { None }
    }
}

impl FromSv for [ShapeValue<LP>; 2] {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<[ShapeValue<LP>; 2]> {
        let Sv::Shapes([outer, inner]) = sv else { return None };
        let one = |shape: &ShapeValue<_>| ShapeValue::from_sv(&Sv::Shape(shape.clone()), ctx);
        Some([one(outer)?, one(inner)?])
    }
}

/// The properties of the edge. `RarerStyle` shares the group.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeStyle {
    pub top_left: Curve,
    pub top_right: Curve,
    pub bottom_right: Curve,
    pub bottom_left: Curve,
    /// `border-shape`. With one shape, the border is a line of its width along the shape. With two, it is the area
    /// between them.
    pub border: [ShapeValue<LP>; 2],
}

impl Default for EdgeStyle {
    fn default() -> EdgeStyle {
        EdgeStyle { top_left: Curve::ROUND, top_right: Curve::ROUND, bottom_right: Curve::ROUND, bottom_left: Curve::ROUND, border: [None, None] }
    }
}

impl EdgeStyle {
    /// The curves in the order of `Radii`.
    pub(crate) fn curves(&self) -> [Curve; 4] {
        [self.top_left, self.top_right, self.bottom_right, self.bottom_left]
    }
}
