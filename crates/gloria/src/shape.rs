//! The basic shapes of CSS Shapes 1 and 2: the values of `clip-path` and `shape-outside`, the outline of a shape in
//! its reference box, the values between two shapes, and the space that a float with a shape takes.

use crate::css::values::{Ctx, Len, LP};
use crate::geom::{Edges, Point, Radii, Rect};
use crate::style::{BgImage, FromSv};
use crate::svg::path::{self, Seg};
use std::rc::Rc;

/// The largest number of points of the outline of a path. The text of a page controls the number of its curves.
const MAX_POINTS: usize = 1 << 16;
/// A float with more lines around its shape uses its margin box: each line of text reads all of them.
const MAX_FLOAT_EDGES: usize = 1 << 12;

/// A radius of `circle()` or `ellipse()`.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeRadius<L> {
    ClosestSide,
    FarthestSide,
    Length(L),
}

/// The reference box of a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeBox {
    Margin,
    Border,
    Padding,
    Content,
    /// The boxes of SVG. A box of HTML has its content box and its border box for them (CSS Masking 1, section 7.5).
    Fill,
    Stroke,
    View,
    /// The box in the middle of the border (`border-shape` only).
    HalfBorder,
}

impl ShapeBox {
    pub const NAMES: [(&'static str, ShapeBox); 8] = [
        ("margin-box", ShapeBox::Margin),
        ("border-box", ShapeBox::Border),
        ("padding-box", ShapeBox::Padding),
        ("content-box", ShapeBox::Content),
        ("fill-box", ShapeBox::Fill),
        ("stroke-box", ShapeBox::Stroke),
        ("view-box", ShapeBox::View),
        ("half-border-box", ShapeBox::HalfBorder),
    ];

    pub fn name(self) -> &'static str {
        ShapeBox::NAMES.iter().find(|n| n.1 == self).map_or("", |n| n.0)
    }
}

/// A basic shape in its reference box.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape<L> {
    pub form: Form<L>,
    pub area: ShapeBox,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Form<L> {
    /// The reference box with its corners.
    Box,
    /// A `clipPath` element (`clip-path` only).
    Url(Rc<str>),
    /// The distances from the top, right, bottom, and left edges, and the radii of the four corners (horizontal,
    /// vertical).
    Inset([L; 4], [[L; 2]; 4]),
    /// The radius and the center. Without a center, the property gives one.
    Circle(ShapeRadius<L>, Option<[L; 2]>),
    Ellipse(ShapeRadius<L>, ShapeRadius<L>, Option<[L; 2]>),
    /// The points, and true for the fill rule `evenodd`.
    Polygon(Vec<[L; 2]>, bool),
    Path(ShapePath<L>),
    /// The pixels of an image (`shape-outside` only).
    Image(BgImage),
}

/// The commands of `path()` or `shape()`. The first command is a `Move` that is not relative.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapePath<L> {
    pub commands: Vec<PathCommand<L>>,
    pub even_odd: bool,
    /// True for `shape()`. The commands of `path()` are not relative.
    pub shape: bool,
}

/// One command. `true` in the first field: the coordinates are relative to the point where the command starts.
#[derive(Clone, Debug, PartialEq)]
pub enum PathCommand<L> {
    Move(bool, [L; 2]),
    Line(bool, [L; 2]),
    Horizontal(bool, L),
    Vertical(bool, L),
    /// The end point and the two control points.
    Cubic(bool, [L; 2], [L; 2], [L; 2]),
    /// The end point and the second control point.
    SmoothCubic(bool, [L; 2], [L; 2]),
    Quadratic(bool, [L; 2], [L; 2]),
    SmoothQuadratic(bool, [L; 2]),
    Arc { relative: bool, to: [L; 2], radii: [L; 2], angle: f32, large: bool, sweep: bool },
    Close,
}

/// The value of `clip-path` and `shape-outside`. `None` is `none`.
pub type ShapeValue<L> = Option<Rc<Shape<L>>>;

impl<L> PathCommand<L> {
    fn map<M>(&self, f: &mut dyn FnMut(&L) -> Option<M>) -> Option<PathCommand<M>> {
        use PathCommand as C;
        let mut two = |p: &[L; 2]| Some([f(&p[0])?, f(&p[1])?]);
        Some(match self {
            C::Move(r, p) => C::Move(*r, two(p)?),
            C::Line(r, p) => C::Line(*r, two(p)?),
            C::Horizontal(r, x) => C::Horizontal(*r, f(x)?),
            C::Vertical(r, y) => C::Vertical(*r, f(y)?),
            C::Cubic(r, p, a, b) => C::Cubic(*r, two(p)?, two(a)?, two(b)?),
            C::SmoothCubic(r, p, b) => C::SmoothCubic(*r, two(p)?, two(b)?),
            C::Quadratic(r, p, a) => C::Quadratic(*r, two(p)?, two(a)?),
            C::SmoothQuadratic(r, p) => C::SmoothQuadratic(*r, two(p)?),
            C::Arc { relative, to, radii, angle, large, sweep } => {
                C::Arc { relative: *relative, to: two(to)?, radii: two(radii)?, angle: *angle, large: *large, sweep: *sweep }
            }
            C::Close => C::Close,
        })
    }
}

impl<L> Form<L> {
    /// The form with each length changed by `f`, in a fixed order.
    pub(crate) fn map<M>(&self, f: &mut dyn FnMut(&L) -> Option<M>) -> Option<Form<M>> {
        fn radius<L, M>(r: &ShapeRadius<L>, f: &mut dyn FnMut(&L) -> Option<M>) -> Option<ShapeRadius<M>> {
            Some(match r {
                ShapeRadius::ClosestSide => ShapeRadius::ClosestSide,
                ShapeRadius::FarthestSide => ShapeRadius::FarthestSide,
                ShapeRadius::Length(l) => ShapeRadius::Length(f(l)?),
            })
        }
        fn two<L, M>(p: &[L; 2], f: &mut dyn FnMut(&L) -> Option<M>) -> Option<[M; 2]> {
            Some([f(&p[0])?, f(&p[1])?])
        }
        fn place<L, M>(p: &Option<[L; 2]>, f: &mut dyn FnMut(&L) -> Option<M>) -> Option<Option<[M; 2]>> {
            p.as_ref().map_or(Some(None), |p| two(p, f).map(Some))
        }
        Some(match self {
            Form::Box => Form::Box,
            Form::Url(url) => Form::Url(url.clone()),
            Form::Image(image) => Form::Image(image.clone()),
            Form::Inset(e, r) => {
                let edges = [f(&e[0])?, f(&e[1])?, f(&e[2])?, f(&e[3])?];
                Form::Inset(edges, [two(&r[0], f)?, two(&r[1], f)?, two(&r[2], f)?, two(&r[3], f)?])
            }
            Form::Circle(r, at) => Form::Circle(radius(r, f)?, place(at, f)?),
            Form::Ellipse(x, y, at) => Form::Ellipse(radius(x, f)?, radius(y, f)?, place(at, f)?),
            Form::Polygon(points, even_odd) => Form::Polygon(points.iter().map(|p| two(p, f)).collect::<Option<_>>()?, *even_odd),
            Form::Path(p) => Form::Path(ShapePath {
                commands: p.commands.iter().map(|c| c.map(f)).collect::<Option<_>>()?,
                even_odd: p.even_odd,
                shape: p.shape,
            }),
        })
    }
}

impl FromSv for ShapeValue<LP> {
    fn from_sv(sv: &crate::css::properties::Sv, ctx: &Ctx) -> Option<ShapeValue<LP>> {
        let crate::css::properties::Sv::Shape(shape) = sv else { return None };
        let Some(shape) = shape else { return Some(None) };
        let form = match &shape.form {
            Form::Image(image) => Form::Image(BgImage::from_sv(&crate::css::properties::Sv::Image(image.clone()), ctx)?),
            form => form.map(&mut |l: &Len| Some(l.to_lp(ctx)))?,
        };
        Some(Some(Rc::new(Shape { form, area: shape.area })))
    }
}

/// The bytes of a computed shape, for `ComputedStyle::list_bytes`.
pub fn bytes(shape: &ShapeValue<LP>) -> usize {
    shape.as_ref().map_or(0, |s| std::mem::size_of::<Shape<LP>>() + form_bytes(&s.form))
}

/// The bytes of the lists of a form.
pub(crate) fn form_bytes(form: &Form<LP>) -> usize {
    match form {
        Form::Polygon(points, _) => std::mem::size_of_val(points.as_slice()),
        Form::Path(p) => std::mem::size_of_val(p.commands.as_slice()),
        Form::Image(image) => crate::style::image_bytes(image),
        _ => 0,
    }
}

/// The shape between two shapes (CSS Shapes 1, section 4.3), or `None` if they have no values between them: the two
/// have the same function, the same reference box, the same fill rule, and the same commands or the same number of
/// points. `lp` gives the value between two lengths, and `t` is the place of the result.
pub fn mix(a: &ShapeValue<LP>, b: &ShapeValue<LP>, t: f32, lp: &dyn Fn(&LP, &LP) -> Option<LP>) -> Option<ShapeValue<LP>> {
    let (Some(a), Some(b)) = (a, b) else { return None };
    if a.area != b.area {
        return None;
    }
    Some(Some(Rc::new(Shape { form: mix_form(&a.form, &b.form, t, lp)?, area: a.area })))
}

/// `mix` for two forms.
pub(crate) fn mix_form(a: &Form<LP>, b: &Form<LP>, t: f32, lp: &dyn Fn(&LP, &LP) -> Option<LP>) -> Option<Form<LP>> {
    if matches!(a, Form::Image(_)) {
        return None;
    }
    // A shape without a center has its center in the middle, if the other one has a center.
    let (mut a, mut b) = (a.clone(), b.clone());
    if let (Form::Circle(_, x) | Form::Ellipse(_, _, x), Form::Circle(_, y) | Form::Ellipse(_, _, y)) = (&mut a, &mut b) {
        if x.is_some() != y.is_some() {
            [x, y].into_iter().for_each(|at| {
                at.get_or_insert_with(|| [LP::percent(0.5), LP::percent(0.5)]);
            });
        }
    }
    // The lengths of `b` in the order of `Form::map`. The structure of `a` with those lengths must be `b`.
    let mut lengths = Vec::new();
    b.map(&mut |l| {
        lengths.push(l.clone());
        Some(())
    });
    let mut from = lengths.iter();
    let same = a.map(&mut |_| from.next().cloned())?;
    if from.next().is_some() {
        return None;
    }
    let mut angles = Vec::new();
    if !same_structure(&same, &b, &mut angles) {
        return None;
    }
    let mut to = lengths.iter();
    let mut form = a.map(&mut |l| lp(l, to.next()?))?;
    if let Form::Path(p) = &mut form {
        let mut angles = angles.into_iter();
        for c in &mut p.commands {
            if let PathCommand::Arc { angle, large, sweep, .. } = c {
                let (to, l, s) = angles.next()?;
                *angle += (to - *angle) * t;
                // A flag is true for the full time if one end has it (CSS Shapes 2, section 3.1).
                (*large, *sweep) = (*large || l, *sweep || s);
            }
        }
    }
    Some(form)
}

/// True if the two forms are equal but for the angles and the flags of their arcs. `angles` gets those of `b`.
fn same_structure(a: &Form<LP>, b: &Form<LP>, angles: &mut Vec<(f32, bool, bool)>) -> bool {
    let (Form::Path(x), Form::Path(y)) = (a, b) else { return a == b };
    x.even_odd == y.even_odd
        && x.shape == y.shape
        && x.commands.len() == y.commands.len()
        && x.commands.iter().zip(&y.commands).all(|(x, y)| match (x, y) {
            (PathCommand::Arc { relative: a, .. }, PathCommand::Arc { relative: b, angle, large, sweep, .. }) => {
                angles.push((*angle, *large, *sweep));
                a == b
            }
            (x, y) => x == y,
        })
}

/// The reference boxes of a box, with the radii of their corners.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boxes {
    pub margin: (Rect, Radii),
    pub border: (Rect, Radii),
    pub padding: (Rect, Radii),
    pub content: (Rect, Radii),
}

impl Boxes {
    pub(crate) fn of(&self, area: ShapeBox) -> (Rect, Radii) {
        match area {
            ShapeBox::Margin => self.margin,
            ShapeBox::Border | ShapeBox::Stroke | ShapeBox::View => self.border,
            ShapeBox::Padding => self.padding,
            ShapeBox::Content | ShapeBox::Fill => self.content,
            ShapeBox::HalfBorder => {
                let ((b, r), (p, _)) = (self.border, self.padding);
                let half = Edges::new((p.y - b.y) / 2.0, (b.right() - p.right()) / 2.0, (b.bottom() - p.bottom()) / 2.0, (p.x - b.x) / 2.0);
                (b.inset(&half), r.shrink(&half))
            }
        }
    }
}

/// A shape in page coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum Outline {
    Rounded(Rect, Radii),
    /// The points, and true for the fill rule `evenodd`.
    Polygon(Vec<Point>, bool),
}

impl Shape<LP> {
    /// The outline of the shape for a box with these reference boxes.
    pub fn outline(&self, boxes: &Boxes) -> Outline {
        let (rect, corners) = boxes.of(self.area);
        self.form.outline(rect, corners, None)
    }
}

impl Form<LP> {
    /// The outline of the form in the box `rect` with the radii `corners`. `middle` is the center of a circle or of an
    /// ellipse without a center. `None` is the center of the box.
    pub(crate) fn outline(&self, rect: Rect, corners: Radii, middle: Option<Point>) -> Outline {
        let (w, h) = (rect.width, rect.height);
        let center = |at: &[LP; 2]| Point::new(rect.x + at[0].resolve(w), rect.y + at[1].resolve(h));
        let middle = |at: &Option<[LP; 2]>| at.as_ref().map(center).or(middle).unwrap_or(Point::new(rect.x + w / 2.0, rect.y + h / 2.0));
        // The distances from the center to the two sides of one axis give a radius with a keyword.
        let radius = |r: &ShapeRadius<LP>, near: f32, far: f32, base: f32| match r {
            ShapeRadius::ClosestSide => near.abs().min(far.abs()),
            ShapeRadius::FarthestSide => near.abs().max(far.abs()),
            ShapeRadius::Length(l) => l.resolve(base).max(0.0),
        };
        let ellipse = |c: Point, rx: f32, ry: f32| Outline::Rounded(Rect::new(c.x - rx, c.y - ry, 2.0 * rx, 2.0 * ry), Radii([(rx, ry); 4]));
        match self {
            // The paint makes a mask of a `clipPath` element, and `FloatShape::of_rows` has the pixels of an image.
            Form::Box | Form::Url(_) | Form::Image(_) => Outline::Rounded(rect, corners),
            Form::Inset(edges, radii) => {
                let [top, right, bottom, left] = [edges[0].resolve(h), edges[1].resolve(w), edges[2].resolve(h), edges[3].resolve(w)];
                let inner = Rect::new(rect.x + left, rect.y + top, (w - left - right).max(0.0), (h - top - bottom).max(0.0));
                let radii = Radii(radii.each_ref().map(|r| (r[0].resolve(w).max(0.0), r[1].resolve(h).max(0.0))));
                Outline::Rounded(inner, radii.fit(&inner))
            }
            Form::Circle(r, at) => {
                let c = middle(at);
                let near = [c.x - rect.x, rect.right() - c.x, c.y - rect.y, rect.bottom() - c.y];
                let r = match r {
                    ShapeRadius::ClosestSide => near.iter().fold(f32::MAX, |a, d| a.min(d.abs())),
                    ShapeRadius::FarthestSide => near.iter().fold(0.0, |a: f32, d| a.max(d.abs())),
                    // A percentage is a part of the diagonal of the box, divided by the square root of 2.
                    ShapeRadius::Length(l) => l.resolve(w.hypot(h) / std::f32::consts::SQRT_2).max(0.0),
                };
                ellipse(c, r, r)
            }
            Form::Ellipse(rx, ry, at) => {
                let c = middle(at);
                ellipse(c, radius(rx, c.x - rect.x, rect.right() - c.x, w), radius(ry, c.y - rect.y, rect.bottom() - c.y, h))
            }
            Form::Polygon(points, even_odd) => Outline::Polygon(points.iter().map(center).collect(), *even_odd),
            Form::Path(p) => {
                let mut budget = MAX_POINTS;
                let subs = path::flatten(&segments(&p.commands, rect), 0.05, &mut budget);
                let mut points = Vec::new();
                for sub in subs {
                    let contour: Vec<Point> = sub.pts.iter().map(|(x, y)| Point::new(*x, *y)).collect();
                    join(&mut points, &contour);
                }
                Outline::Polygon(points, p.even_odd)
            }
        }
    }
}

/// Adds a contour to a polygon. A line goes from the first point of the polygon to the contour and back: the two ways
/// cancel each other, so the polygon has the shape of all contours with each of the two fill rules.
pub fn join(polygon: &mut Vec<Point>, contour: &[Point]) {
    let Some(&first) = contour.first() else { return };
    let base = polygon.first().copied();
    polygon.extend(contour);
    polygon.push(first);
    polygon.extend(base);
}

/// The commands as absolute segments in page coordinates.
pub(crate) fn segments(commands: &[PathCommand<LP>], rect: Rect) -> Vec<Seg> {
    use PathCommand as C;
    let mut out = Vec::with_capacity(commands.len());
    // The current point, the start of the subpath, and the last control point with the kind of its curve.
    let mut at = (rect.x, rect.y);
    let mut start = at;
    let mut control: Option<((f32, f32), bool)> = None;
    for command in commands {
        let origin = |relative: bool| if relative { at } else { (rect.x, rect.y) };
        let point = |relative: bool, p: &[LP; 2]| (origin(relative).0 + p[0].resolve(rect.width), origin(relative).1 + p[1].resolve(rect.height));
        let reflected = |cubic: bool| match control {
            Some(((x, y), kind)) if kind == cubic => (2.0 * at.0 - x, 2.0 * at.1 - y),
            _ => at,
        };
        let mut next = None;
        let to = match command {
            C::Move(r, p) => {
                let p = point(*r, p);
                out.push(Seg::Move(p.0, p.1));
                start = p;
                p
            }
            C::Line(r, p) => point(*r, p),
            C::Horizontal(r, x) => (origin(*r).0 + x.resolve(rect.width), at.1),
            C::Vertical(r, y) => (at.0, origin(*r).1 + y.resolve(rect.height)),
            C::Cubic(r, p, _, b) | C::SmoothCubic(r, p, b) => {
                let a = if let C::Cubic(_, _, a, _) = command { point(*r, a) } else { reflected(true) };
                let (b, p) = (point(*r, b), point(*r, p));
                out.push(Seg::Cubic(a.0, a.1, b.0, b.1, p.0, p.1));
                next = Some((b, true));
                p
            }
            C::Quadratic(r, p, _) | C::SmoothQuadratic(r, p) => {
                let a = if let C::Quadratic(_, _, a) = command { point(*r, a) } else { reflected(false) };
                let p = point(*r, p);
                out.push(path::quadratic(at.0, at.1, a.0, a.1, p.0, p.1));
                next = Some((a, false));
                p
            }
            C::Arc { relative, to, radii, angle, large, sweep } => {
                let p = point(*relative, to);
                // A percentage of a radius is a part of the diagonal, as for a circle.
                let base = rect.width.hypot(rect.height) / std::f32::consts::SQRT_2;
                path::arc(&mut out, at, (radii[0].resolve(base), radii[1].resolve(base)), *angle, *large, *sweep, p);
                p
            }
            C::Close => {
                out.push(Seg::Close);
                start
            }
        };
        if matches!(command, C::Line(..) | C::Horizontal(..) | C::Vertical(..)) {
            out.push(Seg::Line(to.0, to.1));
        }
        (at, control) = (to, next);
    }
    out
}

/// The path of a rounded rectangle. It starts after the top left corner and goes to the right.
pub(crate) fn rounded(rect: Rect, radii: Radii) -> Vec<Seg> {
    let Radii(r) = radii.fit(&rect);
    let mut segs = vec![Seg::Move(rect.x + r[0].0, rect.y)];
    let corners = [
        ((rect.right() - r[1].0, rect.y), (rect.right(), rect.y + r[1].1), r[1]),
        ((rect.right(), rect.bottom() - r[2].1), (rect.right() - r[2].0, rect.bottom()), r[2]),
        ((rect.x + r[3].0, rect.bottom()), (rect.x, rect.bottom() - r[3].1), r[3]),
        ((rect.x, rect.y + r[0].1), (rect.x + r[0].0, rect.y), r[0]),
    ];
    for (from, to, radius) in corners {
        segs.push(Seg::Line(from.0, from.1));
        path::arc(&mut segs, from, radius, 0.0, false, true, to);
    }
    segs
}

/// The pixels of an image with an alpha above a threshold (`shape-image-threshold`): the first pixel and the end of the last
/// pixel of each row. The two are equal for a row without such a pixel.
pub struct ImageRows {
    /// The natural size of the image in CSS pixels.
    pub size: (f32, f32),
    /// True for an image with a ratio and without a natural size.
    pub ratio_only: bool,
    /// The number of pixels in a row.
    pub width: u32,
    pub rows: Vec<(u32, u32)>,
}

impl ImageRows {
    pub fn new(image: &crate::paint::Image, threshold: f32, size: (f32, f32), ratio_only: bool) -> ImageRows {
        let limit = alpha_limit(threshold);
        let rows = image.rgba.chunks_exact((image.width as usize * 4).max(4)).map(|row| {
            let inside = |p: &[u8; 4]| p[3] > limit;
            let pixels = row.as_chunks::<4>().0;
            let first = pixels.iter().position(inside).unwrap_or(0);
            let end = pixels.iter().rposition(inside).map_or(0, |i| i + 1);
            (first as u32, end as u32)
        });
        ImageRows { size, ratio_only, width: image.width, rows: rows.collect() }
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<ImageRows>() + std::mem::size_of_val(self.rows.as_slice())
    }
}

/// The largest alpha that is not in the shape.
pub(crate) fn alpha_limit(threshold: f32) -> u8 {
    (threshold.clamp(0.0, 1.0) * 255.0) as u8
}

/// The space that a float with `shape-outside` takes next to lines: the shape with its margin, in the coordinates of
/// the float context.
pub struct FloatShape {
    /// The lines around the shape: the two ends of each.
    edges: Vec<(Point, Point)>,
    margin: f32,
    /// The margin box of the float. The shape has no effect outside of it.
    limit: Rect,
}

impl FloatShape {
    /// The shape of a float. `boxes` is in the coordinates of the float context.
    pub fn new(shape: &Shape<LP>, margin: f32, boxes: &Boxes) -> FloatShape {
        let points = match shape.outline(boxes) {
            Outline::Polygon(points, _) if points.len() <= MAX_FLOAT_EDGES => points,
            Outline::Polygon(..) => {
                let r = boxes.margin.0;
                vec![Point::new(r.x, r.y), Point::new(r.right(), r.y), Point::new(r.right(), r.bottom()), Point::new(r.x, r.bottom())]
            }
            Outline::Rounded(rect, radii) => {
                let segs = rounded(rect, radii);
                let mut budget = MAX_POINTS;
                let subs = path::flatten(&segs, 0.05, &mut budget);
                subs.iter().flat_map(|s| &s.pts).map(|(x, y)| Point::new(*x, *y)).collect()
            }
        };
        let edges: Vec<_> = points.iter().zip(points.iter().skip(1).chain(points.first())).map(|(a, b)| (*a, *b)).collect();
        crate::layout::meter::add(std::mem::size_of_val(edges.as_slice()));
        FloatShape { edges, margin: margin.max(0.0), limit: boxes.margin.0 }
    }

    /// The shape of an image. Each row is (top, bottom, left, right) in the coordinates of the float context, from top to bottom.
    pub(crate) fn of_rows(rows: impl Iterator<Item = [f32; 4]>, count: usize, margin: f32, boxes: &Boxes) -> FloatShape {
        // Rows that follow each other become one row, so that the shape has at most `MAX_FLOAT_EDGES` lines.
        let part = count.div_ceil(MAX_FLOAT_EDGES / 2).max(1);
        let limit = boxes.margin.0;
        let mut list: Vec<[f32; 4]> = Vec::new();
        for (i, [top, bottom, left, right]) in rows.enumerate() {
            if left >= right || bottom <= limit.y || top >= limit.bottom() {
                continue;
            }
            match list.last_mut() {
                Some(l) if l[1] == top && ((l[2], l[3]) == (left, right) || i % part != 0) => *l = [l[0], bottom, l[2].min(left), l[3].max(right)],
                _ => list.push([top, bottom, left, right]),
            }
        }
        let edges: Vec<_> = list.iter().flat_map(|[top, bottom, left, right]| [left, right].map(|x| (Point::new(*x, *top), Point::new(*x, *bottom)))).collect();
        crate::layout::meter::add(std::mem::size_of_val(edges.as_slice()));
        FloatShape { edges, margin: margin.max(0.0), limit }
    }

    /// The left and the right edge of the shape in the band from `top` to `bottom`. `None`: the shape is not in the
    /// band, and the lines use the full width.
    pub fn extent(&self, top: f32, bottom: f32) -> Option<(f32, f32)> {
        let (top, bottom) = (top.max(self.limit.y), bottom.min(self.limit.bottom()));
        if top > bottom {
            return None;
        }
        let m = self.margin;
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for &(a, b) in &self.edges {
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            // A shape that only touches the band is not in it. The arcs have a small error.
            if b.y <= top - m + 0.01 || a.y >= bottom + m - 0.01 {
                continue;
            }
            let slope = if b.y - a.y > 1e-4 { (b.x - a.x) / (b.y - a.y) } else { 0.0 };
            let x = |y: f32| if b.y - a.y > 1e-4 { a.x + (y - a.y) * slope } else { a.x };
            let mut reach = |px: f32, distance: f32| {
                let d = if distance <= 0.0 { m } else { (m * m - distance * distance).max(0.0).sqrt() };
                (left, right) = (left.min(px - d), right.max(px + d));
            };
            // The part of the line in the band: its ends have the extremes.
            let (low, high) = (a.y.max(top), b.y.min(bottom));
            if low <= high {
                for p in [(x(low), low), (x(high), high)] {
                    reach(p.0, 0.0);
                }
                if b.y - a.y <= 1e-4 {
                    reach(b.x, 0.0);
                }
            }
            if m > 0.0 {
                // The margin reaches from a point outside of the band into it. The distance to the band with the
                // largest reach is where the circle has the direction of the line.
                let best = m * slope.abs() / (1.0 + slope * slope).sqrt();
                for (edge, from, to, sign) in [(top, a.y, b.y.min(top), -1.0f32), (bottom, a.y.max(bottom), b.y, 1.0)] {
                    if from > to || (edge - from).abs().min((edge - to).abs()) >= m {
                        continue;
                    }
                    for y in [from, to, (edge + sign * best).clamp(from, to)] {
                        let distance = (y - edge).abs();
                        if distance < m {
                            reach(x(y), distance);
                            if b.y - a.y <= 1e-4 {
                                reach(b.x, distance);
                            }
                        }
                    }
                }
            }
        }
        (left <= right).then(|| (left.max(self.limit.x), right.min(self.limit.right()).max(left.max(self.limit.x))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(rect: Rect) -> Boxes {
        let b = (rect, Radii::ZERO);
        Boxes { margin: b, border: b, padding: b, content: b }
    }

    #[test]
    fn the_extent_of_a_circle_with_a_margin() {
        let circle = Shape { form: Form::Circle(ShapeRadius::Length(LP::px(40.0)), None), area: ShapeBox::Margin };
        let boxes = boxes(Rect::new(0.0, 0.0, 100.0, 100.0));
        let near = |a: Option<(f32, f32)>, l: f32, r: f32| {
            let (x, y) = a.expect("the shape is in the band");
            assert!((x - l).abs() < 0.2 && (y - r).abs() < 0.2, "{a:?} is not ({l}, {r})");
        };
        let s = FloatShape::new(&circle, 0.0, &boxes);
        assert_eq!(s.extent(0.0, 9.0), None);
        near(s.extent(45.0, 55.0), 10.0, 90.0);
        let half = (40.0f32 * 40.0 - 20.0 * 20.0).sqrt();
        near(s.extent(10.0, 30.0), 50.0 - half, 50.0 + half);
        // A circle with a margin is a larger circle.
        let s = FloatShape::new(&circle, 8.0, &boxes);
        assert_eq!(s.extent(0.0, 1.0), None);
        let half = (48.0f32 * 48.0 - 30.0 * 30.0).sqrt();
        near(s.extent(0.0, 20.0), 50.0 - half, 50.0 + half);
        // The margin box limits the shape.
        near(FloatShape::new(&circle, 20.0, &boxes).extent(45.0, 55.0), 0.0, 100.0);
    }
}
