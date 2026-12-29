//! The motion path (CSS Motion Path 1): `offset-path`, `offset-distance`, `offset-rotate`, `offset-anchor`, and
//! `offset-position`. Each route other than `path()` reads the boxes of the containing block. The overflow pass of the layout
//! gives them to the fragment of the box (`BoxFrag::around`).

use crate::count::{Deep, Kept, Text};
use crate::layout::meter::BLOCK;
use super::{ComputedStyle, FromSv};
use crate::css::properties::Sv;
use crate::css::values::{limit_px, Ctx, LP};
use crate::geom::{Point, Radii, Rect};
use crate::shape::{Boxes, Form, Outline, ShapeBox};
use crate::svg::path::{self, Seg};
use std::cell::{OnceCell, RefCell};

/// The largest number of points of a path.
const MAX_POINTS: usize = 1 << 16;

/// The largest number of parts of one curve.
const MAX_PARTS: usize = 32;

/// The properties of the motion path. `RarerStyle` shares the group.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub path: OffsetPath,
    pub distance: LP,
    pub rotate: OffsetRotate,
    /// `None` is `auto`: the value of `transform-origin`.
    pub anchor: Option<[LP; 2]>,
    pub position: OffsetPosition,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion { path: OffsetPath(None), distance: LP::ZERO, rotate: OffsetRotate { auto: true, angle: 0.0 }, anchor: None, position: OffsetPosition::Normal }
    }
}

/// The value of `offset-position`: the start of a ray, and the center of a circle or an ellipse, if they have none.
#[derive(Clone, Debug, PartialEq)]
pub enum OffsetPosition {
    /// The center of the reference box.
    Normal,
    /// The top left corner of the box itself.
    Auto,
    At([LP; 2]),
}

/// The value of `offset-path`. `None` is `none`. The elements that one rule gives a path share its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetPath(pub Option<Kept<MotionPath>>);

/// The form of a motion path.
#[derive(Clone, Debug, PartialEq)]
pub enum Route<L> {
    /// `path("...")` with absolute commands. Its origin is the top left corner of the box, as in Chrome.
    Path(Text),
    Ray(Ray<L>),
    /// A basic shape in the containing block, or a box of the containing block (`Form::Box`).
    Shape(Form<L>),
}

/// The value of `ray()`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ray<L> {
    /// In degrees. Zero goes up, and the angle grows clockwise.
    pub angle: f32,
    pub size: RaySize,
    pub contain: bool,
    pub at: Option<[L; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaySize {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    Sides,
}

impl RaySize {
    pub const NAMES: [(&'static str, RaySize); 5] = [
        ("closest-side", RaySize::ClosestSide),
        ("closest-corner", RaySize::ClosestCorner),
        ("farthest-side", RaySize::FarthestSide),
        ("farthest-corner", RaySize::FarthestCorner),
        ("sides", RaySize::Sides),
    ];

    pub fn from_kw(name: &str) -> Option<RaySize> {
        RaySize::NAMES.iter().find(|n| n.0 == name).map(|n| n.1)
    }
}

#[derive(Debug)]
pub struct MotionPath {
    pub route: Route<LP>,
    /// The box of the containing block that the route reads.
    pub area: ShapeBox,
    line: OnceCell<Line>,
    /// The lines of a shape, with the box and the center that they have.
    placed: RefCell<Option<(Placed, Line)>>,
}

/// The reference box of a shape, the radii of its corners, and the center that the property gives.
type Placed = (Rect, Radii, Option<Point>);

/// The lines and the curves of a path, with the distance of each part from the start.
#[derive(Debug)]
struct Line {
    curves: Vec<Curve>,
    parts: Vec<Part>,
    length: f32,
    start: Point,
    /// True if a distance after the end starts again.
    closed: bool,
}

/// A cubic curve, or a line: then the control points are its ends.
type Curve = [Point; 4];

/// A part of a curve between two parameters.
#[derive(Debug)]
struct Part {
    /// The distance from the start of the path.
    from: f32,
    length: f32,
    curve: u32,
    t: [f32; 2],
}

fn curve_at([a, b, c, d]: &Curve, t: f32) -> Point {
    let u = 1.0 - t;
    let (e, f, g, h) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point::new(a.x * e + b.x * f + c.x * g + d.x * h, a.y * e + b.y * f + c.y * g + d.y * h)
}

impl Line {
    fn new(segments: &[Seg], closed: bool) -> Line {
        // A path with very many curves gets fewer parts for each curve: it does not end before its last point.
        let most = (MAX_POINTS / segments.len().max(1)).max(1);
        let mut line = Line { curves: Vec::new(), parts: Vec::new(), length: 0.0, start: Point::default(), closed };
        let (mut first, mut at) = (Point::default(), Point::default());
        for (i, s) in segments.iter().enumerate() {
            match *s {
                Seg::Move(x, y) => {
                    first = Point::new(x, y);
                    at = first;
                    if i == 0 {
                        line.start = first;
                    }
                }
                Seg::Line(x, y) => line.add([at, at, Point::new(x, y), Point::new(x, y)], 1, &mut at),
                Seg::Close => line.add([at, at, first, first], 1, &mut at),
                Seg::Cubic(a, b, c, d, x, y) => line.add([at, Point::new(a, b), Point::new(c, d), Point::new(x, y)], most, &mut at),
            }
        }
        crate::css::select::use_steps(8 * line.parts.len() as u64);
        // The count of the path has no room of the lists.
        line.curves.shrink_to_fit();
        line.parts.shrink_to_fit();
        line
    }

    /// `most`: the largest number of parts of the curve. A line has one part.
    fn add(&mut self, curve: Curve, most: usize, at: &mut Point) {
        let straight = curve[0] == curve[1] && curve[2] == curve[3];
        *at = curve[3];
        let distance = |a: Point, b: Point| (b.x - a.x).hypot(b.y - a.y);
        let polygon: f32 = curve.windows(2).map(|w| distance(w[0], w[1])).sum();
        if polygon <= 0.0 || !polygon.is_finite() {
            return;
        }
        let count = if straight { 1 } else { (polygon.sqrt().ceil() as usize).clamp(8, MAX_PARTS).min(most) };
        let (mut t0, mut a) = (0.0, curve[0]);
        for i in 1..=count {
            let t1 = i as f32 / count as f32;
            let b = curve_at(&curve, t1);
            let chord = distance(a, b);
            // The two chords through the middle are nearer to the curve: the error is the third part of the difference.
            let halves = if straight { chord } else { [a, b].iter().map(|p| distance(*p, curve_at(&curve, (t0 + t1) / 2.0))).sum() };
            let length = (4.0 * halves - chord) / 3.0;
            if length > 0.0 {
                self.parts.push(Part { from: self.length, length, curve: self.curves.len() as u32, t: [t0, t1] });
                self.length += length;
            }
            (t0, a) = (t1, b);
        }
        self.curves.push(curve);
    }

    fn bytes(&self) -> usize {
        std::mem::size_of_val(self.curves.as_slice()) + std::mem::size_of_val(self.parts.as_slice()) + 2 * BLOCK
    }

    /// The largest number of bytes of the lines of a shape, in each box.
    fn most_bytes(form: &Form<LP>) -> usize {
        use crate::shape::PathCommand as C;
        // An arc has at most four curves.
        let (lines, curves) = match form {
            Form::Polygon(points, _) => (points.len(), 0),
            Form::Path(path) => path.commands.iter().fold((0, 0), |(lines, curves), command| match command {
                C::Move(..) => (lines, curves),
                C::Line(..) | C::Horizontal(..) | C::Vertical(..) | C::Close => (lines + 1, curves),
                C::Cubic(..) | C::SmoothCubic(..) | C::Quadratic(..) | C::SmoothQuadratic(..) => (lines, curves + 1),
                C::Arc { .. } => (lines, curves + 4),
            }),
            Form::Circle(..) | Form::Ellipse(..) => (0, 4),
            // Four sides, four corners, and the line to the start.
            Form::Inset(..) | Form::Box | Form::Url(_) | Form::Image(_) => (5, 4),
        };
        // An arc can be one line, so the number of the segments can be smaller than this sum, and a curve can have more
        // parts than this. All curves together have at most `MAX_POINTS` parts, or one part for each segment.
        let parts = lines + (curves * MAX_PARTS).min(MAX_POINTS.max(curves));
        (lines + curves) * std::mem::size_of::<Curve>() + parts * std::mem::size_of::<Part>() + 2 * BLOCK
    }

    /// The point at a distance, and the direction of the path there in degrees. `distance` gets the length of the path.
    /// A point between two segments has the direction of the first one, as in Chrome.
    fn at(&self, distance: impl Fn(f32) -> f32) -> (f32, f32, f32) {
        let mut at = distance(self.length).clamp(f32::MIN, f32::MAX);
        if self.closed && self.length > 0.0 {
            at = at.rem_euclid(self.length);
        }
        let i = self.parts.partition_point(|p| p.from + self.length * 1e-6 < at).saturating_sub(1);
        let Some(part) = self.parts.get(i) else { return (self.start.x, self.start.y, 0.0) };
        let curve = &self.curves[part.curve as usize];
        let s = ((at - part.from) / part.length).clamp(0.0, 1.0);
        let t = part.t[0] + (part.t[1] - part.t[0]) * s;
        let straight = curve[0] == curve[1] && curve[2] == curve[3];
        let point = if straight { Point::new(curve[0].x + (curve[3].x - curve[0].x) * s, curve[0].y + (curve[3].y - curve[0].y) * s) } else { curve_at(curve, t) };
        let u = 1.0 - t;
        let slope = |f: fn(&Point) -> f32| {
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| f(&curve[i]));
            u * u * (b - a) + 2.0 * u * t * (c - b) + t * t * (d - c)
        };
        let mut way = if straight { (curve[3].x - curve[0].x, curve[3].y - curve[0].y) } else { (slope(|p| p.x), slope(|p| p.y)) };
        // A control point at the end of a curve: the part gives the direction.
        if way.0.hypot(way.1) <= self.length * 1e-6 {
            let (a, b) = (curve_at(curve, part.t[0]), curve_at(curve, part.t[1]));
            way = (b.x - a.x, b.y - a.y);
        }
        (point.x, point.y, way.1.atan2(way.0).to_degrees())
    }
}

impl PartialEq for MotionPath {
    fn eq(&self, other: &MotionPath) -> bool {
        self.route == other.route && self.area == other.area
    }
}

impl MotionPath {
    pub fn new(route: Route<LP>, area: ShapeBox) -> Kept<MotionPath> {
        Kept::new(MotionPath { route, area, line: OnceCell::new(), placed: RefCell::new(None) })
    }

}

/// The lines have many more bytes than the text, and the paint makes them after the count of the path: this function
/// makes the lines of a text now. The layout gives the box of a shape later: its lines count with their largest size. The
/// lines of a polygon have that size. A curve has 8 to 32 parts, and it counts with 32.
impl Deep for MotionPath {
    fn deep(&self) -> usize {
        match &self.route {
            Route::Path(text) => self.path_line(text).bytes(),
            Route::Ray(_) => 0,
            Route::Shape(form) => form.deep() + Line::most_bytes(form),
        }
    }
}

impl MotionPath {

    fn path_line(&self, text: &str) -> &Line {
        self.line.get_or_init(|| {
            let segments = path::parse_path(path::path_string(text).unwrap_or_default(), MAX_POINTS);
            Line::new(&segments, matches!(segments.last(), Some(Seg::Close)))
        })
    }

    /// This path with each length multiplied by `f`. The numbers of `path()` have no zoom: `offset_place` applies it.
    pub(crate) fn scaled(&self, f: f32) -> Option<Kept<MotionPath>> {
        Some(MotionPath::new(self.route.map(&mut |l| Some(l.scaled(f)))?, self.area))
    }

    /// The value between two paths, or `None` if there is none.
    pub(crate) fn mix(&self, other: &MotionPath, t: f32, lp: &dyn Fn(&LP, &LP) -> Option<LP>) -> Option<Kept<MotionPath>> {
        if self.area != other.area {
            return None;
        }
        let route = match (&self.route, &other.route) {
            (Route::Path(a), Route::Path(b)) => Route::Path(path::text_between(a, b, t)?.into()),
            (Route::Shape(a), Route::Shape(b)) => Route::Shape(crate::shape::mix_form(a, b, t, lp)?),
            (Route::Ray(a), Route::Ray(b)) if (a.size, a.contain) == (b.size, b.contain) => {
                let middle = [LP::percent(0.5), LP::percent(0.5)];
                let at = match (&a.at, &b.at) {
                    (None, None) => None,
                    (x, y) => {
                        let (x, y) = (x.as_ref().unwrap_or(&middle), y.as_ref().unwrap_or(&middle));
                        Some([lp(&x[0], &y[0])?, lp(&x[1], &y[1])?])
                    }
                };
                Route::Ray(Ray { angle: a.angle + (b.angle - a.angle) * t, at, ..*a })
            }
            _ => return None,
        };
        Some(MotionPath::new(route, self.area))
    }
}

impl<L> Route<L> {
    /// The route with each length changed by `f`.
    pub(crate) fn map<M>(&self, f: &mut dyn FnMut(&L) -> Option<M>) -> Option<Route<M>> {
        Some(match self {
            Route::Path(text) => Route::Path(text.clone()),
            Route::Ray(Ray { angle, size, contain, at }) => {
                let at = match at {
                    Some([x, y]) => Some([f(x)?, f(y)?]),
                    None => None,
                };
                Route::Ray(Ray { angle: *angle, size: *size, contain: *contain, at })
            }
            Route::Shape(form) => Route::Shape(form.map(f)?),
        })
    }
}

impl Ray<LP> {
    /// The length of the ray from `from`, a point in the coordinates of the box with the size (`w`, `h`).
    fn length(&self, from: Point, w: f32, h: f32) -> f32 {
        let (x, y) = ([from.x.abs(), (w - from.x).abs()], [from.y.abs(), (h - from.y).abs()]);
        let (near, far) = ((x[0].min(x[1]), y[0].min(y[1])), (x[0].max(x[1]), y[0].max(y[1])));
        match self.size {
            RaySize::ClosestSide => near.0.min(near.1),
            RaySize::FarthestSide => far.0.max(far.1),
            RaySize::ClosestCorner => near.0.hypot(near.1),
            RaySize::FarthestCorner => far.0.hypot(far.1),
            // The distance to the side that the ray crosses. A ray that starts outside of the box has no length.
            RaySize::Sides if from.x < 0.0 || from.y < 0.0 || from.x > w || from.y > h => 0.0,
            // The rounding of the sine and the cosine decides for a ray along a side, as in Chrome.
            RaySize::Sides => {
                let (s, c) = self.angle.to_radians().sin_cos();
                let vertical = if c >= 0.0 { y[0] } else { y[1] };
                let horizontal = if s >= 0.0 { x[1] } else { x[0] };
                if vertical * s.abs() > horizontal * c.abs() { horizontal / s.abs() } else { vertical / c.abs() }
            }
        }
    }
}

/// The value of `offset-rotate`: an angle in degrees, and true if the direction of the path adds to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetRotate {
    pub auto: bool,
    pub angle: f32,
}

impl FromSv for OffsetPath {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<OffsetPath> {
        match sv {
            Sv::Motion(path) => Some(OffsetPath(path.clone())),
            Sv::Route(route) => Some(OffsetPath(Some(MotionPath::new(route.0.map(&mut |l| Some(l.to_lp(ctx)))?, route.1)))),
            _ => None,
        }
    }
}

impl FromSv for OffsetPosition {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<OffsetPosition> {
        match sv {
            Sv::Kw(k) => Some(if k == "auto" { OffsetPosition::Auto } else { OffsetPosition::Normal }),
            sv => <[LP; 2]>::from_sv(sv, ctx).map(OffsetPosition::At),
        }
    }
}

impl FromSv for OffsetRotate {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<OffsetRotate> {
        match sv {
            Sv::OffsetRotate(auto, angle) => Some(OffsetRotate { auto: *auto, angle: *angle }),
            _ => None,
        }
    }
}

impl FromSv for Option<[LP; 2]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Option<[LP; 2]>> {
        match sv {
            Sv::Kw(_) => Some(None),
            sv => <[LP; 2]>::from_sv(sv, ctx).map(Some),
        }
    }
}

impl ComputedStyle {
    /// The point of the motion path, and the angle there in degrees. The lengths have the zoom. `around` has the boxes of
    /// the containing block, and `size` is the size of the box itself: the top left corner of the box is the origin.
    pub(crate) fn offset_place(&self, around: Option<&Boxes>, size: (f32, f32)) -> Option<(f32, f32, f32)> {
        let motion = &self.motion;
        let path = motion.path.0.as_ref()?;
        // The numbers of a path have no limit, and the products of infinite numbers are not numbers.
        let turn = |direction: f32| Some(motion.rotate.angle + if motion.rotate.auto { direction } else { 0.0 }).filter(|a| a.is_finite()).unwrap_or(0.0);
        if let Route::Path(text) = &path.route {
            let line = path.path_line(text);
            let zoom = self.used_zoom();
            let (x, y, direction) = line.at(|length| motion.distance.resolve(length * zoom) / zoom);
            return Some((limit_px(x * zoom), limit_px(y * zoom), turn(direction)));
        }
        let boxes = around?;
        let rect = boxes.of(path.area).0;
        let point = |p: &[LP; 2]| Point::new(rect.x + p[0].resolve(rect.width), rect.y + p[1].resolve(rect.height));
        let given = match &motion.position {
            OffsetPosition::Normal => None,
            OffsetPosition::Auto => Some(Point::default()),
            OffsetPosition::At(p) => Some(point(p)),
        };
        match &path.route {
            Route::Path(_) => None,
            Route::Ray(ray) => {
                let from = ray.at.as_ref().map(point).or(given).unwrap_or(Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0));
                let mut length = ray.length(Point::new(from.x - rect.x, from.y - rect.y), rect.width, rect.height);
                if ray.contain {
                    length = (length - size.0.max(size.1) / 2.0).max(0.0);
                }
                let distance = motion.distance.resolve(length);
                let (s, c) = ray.angle.to_radians().sin_cos();
                Some((limit_px(from.x + s * distance), limit_px(from.y - c * distance), turn(ray.angle - 90.0)))
            }
            Route::Shape(form) => {
                // The corners of the border box, for each box, as in Chrome.
                let key: Placed = (rect, boxes.border.1, given);
                let mut placed = path.placed.borrow_mut();
                if placed.as_ref().is_none_or(|p| p.0 != key) {
                    *placed = Some((key, Line::new(&shape_segments(form, key), true)));
                }
                let (x, y, direction) = placed.as_ref()?.1.at(|length| motion.distance.resolve(length));
                Some((limit_px(x), limit_px(y), turn(direction)))
            }
        }
    }

    /// The transform of the motion path for a box with the size of `rect`: the translation, the angle in degrees, and
    /// the translation before the rotation. The origin is the point of `transform-origin`.
    pub(crate) fn offset_transform(&self, rect: &Rect, around: Option<&Boxes>) -> Option<([f32; 2], f32, [f32; 2])> {
        let (x, y, angle) = self.offset_place(around, (rect.width, rect.height))?;
        let point = |p: &[LP]| [p[0].resolve(rect.width), p[1].resolve(rect.height)];
        let origin = point(&self.transform_origin);
        let anchor = self.motion.anchor.as_ref().map_or(origin, |a| point(a));
        Some(([x - origin[0], y - origin[1]], angle, [origin[0] - anchor[0], origin[1] - anchor[1]]))
    }

    /// True if the motion path reads the containing block.
    pub(crate) fn moves_around(&self) -> bool {
        self.motion.path.0.as_ref().is_some_and(|p| !matches!(p.route, Route::Path(_)))
    }
}

/// The closed path of a shape. A circle and an ellipse start at the right, and a box starts at the left of its top edge.
fn shape_segments(form: &Form<LP>, (rect, corners, center): Placed) -> Vec<Seg> {
    if let Form::Path(path) = form {
        return crate::shape::segments(&path.commands, rect);
    }
    match form.outline(rect, corners, center) {
        Outline::Rounded(r, _) if matches!(form, Form::Circle(..) | Form::Ellipse(..)) => {
            let (rx, ry) = (r.width / 2.0, r.height / 2.0);
            let (left, right, y) = ((r.x, r.y + ry), (r.right(), r.y + ry), r.y + ry);
            let mut segments = vec![Seg::Move(right.0, y)];
            path::arc(&mut segments, right, (rx, ry), 0.0, false, true, left);
            path::arc(&mut segments, left, (rx, ry), 0.0, false, true, right);
            segments.push(Seg::Close);
            segments
        }
        Outline::Rounded(r, radii) => {
            let mut segments = crate::shape::rounded(r, radii);
            segments.push(Seg::Close);
            segments
        }
        Outline::Polygon(points, _) => {
            let points: Vec<f32> = points.iter().flat_map(|p| [p.x, p.y]).collect();
            path::polyline(&points, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::properties::{Decl, PValue};

    fn motion_path(value: &str) -> Kept<MotionPath> {
        let declarations = crate::css::sheet::parse_declaration("offset-path", value, false).unwrap_or_else(|| panic!("{value} is not valid"));
        let Decl::Longhand(_, PValue::Value(sv)) = &declarations[0].decl else { panic!("{value}: a value") };
        OffsetPath::from_sv(sv, &Ctx::new(16.0, 16.0, 0.0, 0.0)).and_then(|p| p.0).unwrap_or_else(|| panic!("{value} has no path"))
    }

    /// The count of a shape is not below the bytes of the shape and of its lines in a large box, and for lines it is not far
    /// above them.
    #[test]
    fn the_count_of_a_motion_path_is_the_memory_of_its_lines() {
        let list = |n: usize, one: &dyn Fn(usize) -> String| (0..n).map(one).collect::<Vec<_>>().join(",");
        let polygon = |n: usize| format!("polygon({})", list(n, &|i| format!("{}px {}%", i * 7 % 1000, i * 13 % 100)));
        let shape = |n: usize, one: &dyn Fn(usize) -> String| format!("shape(from 0 0,{})", list(n, one));
        // The largest count for each byte of the memory.
        let cases = [
            ("a polygon", polygon(2000), 1.05),
            ("a long polygon", polygon(100_000), 1.05),
            ("lines", shape(2000, &|i| format!("line to {}px {}px", i * 7 % 1000, i * 13 % 1000)), 1.05),
            ("large curves", shape(1500, &|i| format!("curve to {}px {}px with {}px 0px / 9px 5000px", i * 7 % 1000, i * 13 % 1000, 3000 + i)), 1.05),
            ("small curves", shape(1500, &|i| format!("curve by 1px 1px with {}px 0px", 1 + i % 2)), 2.7),
            ("many curves", shape(50_000, &|i| format!("curve by 1px 1px with {}px 0px", 1 + i % 2)), 1.3),
            ("arcs", shape(500, &|i| format!("arc by {}px 1px of 2000px large", 1 + i % 2)), 1.05),
            ("arcs and lines", shape(30_000, &|i| if i % 9 == 0 { "arc by 1px 1px of 2000px large".into() } else { "arc by 1px 1px of 0px".into() }), 4.0),
            ("a circle", "circle(4000px at 0 0)".into(), 1.1),
            ("a small circle", "circle(4px at 0 0)".into(), 4.0),
            ("an ellipse", "ellipse(4000px 3000px at 0 0)".into(), 1.1),
            ("an inset", "inset(1px round 1000px)".into(), 1.1),
            ("a box", "content-box".into(), 1.1),
        ];
        let rect = Rect::new(0.0, 0.0, 5000.0, 5000.0);
        let mut wrong = Vec::new();
        for (name, value, most) in cases {
            let path = motion_path(&value);
            let Route::Shape(form) = &path.route else { panic!("{name}: a shape") };
            let line = Line::new(&shape_segments(form, (rect, Radii([(1500.0, 1500.0); 4]), None)), true);
            assert_eq!((line.curves.capacity(), line.parts.capacity()), (line.curves.len(), line.parts.len()), "{name}");
            let (memory, count) = (form.deep() + line.bytes(), MotionPath::deep(&path));
            eprintln!("{name}: {memory} bytes, counts {count}");
            if count < memory || count as f64 > memory as f64 * most {
                wrong.push(format!("{name}: {memory} bytes, counts {count}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
