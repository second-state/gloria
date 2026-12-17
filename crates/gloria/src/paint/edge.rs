//! The polygons of a box whose edge is not a rounded rectangle: `corner-shape` and `border-shape` (CSS Borders 4,
//! sections 3 and 5). The display list has no item for such a box: a polygon clips a usual item.

use super::BorderStyle;
use crate::geom::{Edges, Point, Radii, Rect};
use crate::layout::fragment::BoxFrag;
use crate::shape::{self, Form, Outline, Shape};
use crate::style::Curve;
use crate::svg::path::{self, Sub};
use crate::svg::stroke;
use std::cell::{Cell, OnceCell};
use std::rc::Rc;

/// The largest number of points of the line of one box. The text of a page controls the number of its curves.
const MAX_POINTS: usize = 1 << 13;
/// The largest contour in which `untangle` looks for loops: each step compares each line with each other line. The second
/// number is the largest number of comparisons for one polygon.
const MAX_TANGLED: usize = 256;
const MAX_COMPARED: usize = 1 << 20;
/// The largest number of contours that move into the shape.
const MAX_MOVED: usize = 64;
/// A corner that is longer than this number of line widths gets a cut (the initial value of `stroke-miterlimit`).
const MITER_LIMIT: f32 = 4.0;

/// A polygon for a clip: the points, and true for the fill rule `evenodd`.
pub(super) type Polygon = (Vec<Point>, bool);

/// A closed line of points.
#[derive(Clone, Default)]
struct Contour {
    points: Vec<Point>,
    /// For each line of a curve that goes into the box: true. The list can be shorter than the points.
    hollow: Vec<bool>,
}

/// The line of a box.
pub(super) struct Edge {
    /// The border box.
    rect: Rect,
    border: Edges,
    /// The contours of the outer edge. For `border-shape` with one shape: the line in the middle of the border.
    line: Vec<Contour>,
    even_odd: bool,
    form: EdgeForm,
    /// For each contour of `line`: true if it is a hole.
    holes: OnceCell<Vec<bool>>,
    /// The work of the polygons that this value made, in points.
    work: Cell<usize>,
}

enum EdgeForm {
    /// `corner-shape`: the middle of each corner, and the direction across the line there.
    Corners([(Point, Point); 4]),
    /// `border-shape` with one shape: the width of the line.
    Line(f32),
    /// `border-shape` with two shapes: the contours of the inner edge.
    Ring(Vec<Contour>, bool),
}

impl Edge {
    /// The edge of a box at `rect` (its border box) with these radii, or `None` for a rounded rectangle.
    pub(super) fn of(b: &BoxFrag, rect: Rect, radii: Radii) -> Option<Rc<Edge>> {
        let style = &b.style.edge;
        let border = b.own_border();
        if let [Some(outer), inner] = &style.border {
            let boxes = super::build::shape_boxes(b, rect);
            let contours = |s: &Shape<_>| contours(s, &boxes);
            let (line, even_odd) = contours(outer);
            let form = match inner {
                Some(inner) => {
                    let (inner, even_odd) = contours(inner);
                    EdgeForm::Ring(inner, even_odd)
                }
                None => EdgeForm::Line(border.top),
            };
            return Some(Rc::new(Edge { rect, border, line, even_odd, form, holes: OnceCell::new(), work: Cell::new(0) }));
        }
        let curves = style.curves();
        if curves == [Curve::ROUND; 4] || radii.is_zero() {
            return None;
        }
        let (line, middles) = corners(rect, radii, curves);
        let widths = |n: Point| Point::new(n.x * width_at(&border, n).0, n.y * width_at(&border, n).1);
        let middles = middles.map(|(p, n)| {
            let v = widths(n);
            let length = v.x.hypot(v.y);
            (p, if length > 0.0 { Point::new(v.x / length, v.y / length) } else { n })
        });
        Some(Rc::new(Edge { rect, border, line: vec![line], even_odd: false, form: EdgeForm::Corners(middles), holes: OnceCell::new(), work: Cell::new(0) }))
    }

    /// The outer edge of the border, larger by `grow` on each side.
    pub(super) fn outer(&self, grow: f32) -> Polygon {
        let out = match &self.form {
            EdgeForm::Line(width) => grow + width / 2.0,
            _ => grow,
        };
        let polygon = self.moved(&|_, _| -out);
        (join(polygon), self.even_odd)
    }

    /// The inner edge of the border, with `extra` more space inside of it.
    pub(super) fn inner(&self, extra: &Edges) -> Polygon {
        let add = |a: &Edges, b: &Edges| Edges::new(a.top + b.top, a.right + b.right, a.bottom + b.bottom, a.left + b.left);
        let inset = add(&self.border, extra);
        let same = [extra.right, extra.bottom, extra.left].iter().all(|v| *v == extra.top);
        let more = if same { extra.top } else { 0.0 };
        let (lines, even_odd) = match &self.form {
            EdgeForm::Corners(_) => (self.moved(&|n, hollow| across(&inset, n, hollow)), false),
            EdgeForm::Line(width) => (self.moved(&|_, _| width / 2.0 + more), self.even_odd),
            EdgeForm::Ring(inner, even_odd) => (moved(inner, &OnceCell::new(), &self.work, &|_, _| more), *even_odd),
        };
        if same && !self.has_sides() {
            return (join(lines), even_odd);
        }
        let rect = self.rect.inset(&inset);
        (join(lines.into_iter().map(|l| cut(l, &rect)).collect()), even_odd)
    }

    /// The inner edge as the clip of the content: a shape does not make it larger than the rectangle of the clip.
    pub(super) fn clip(&self, extra: &Edges, rect: &Rect) -> Polygon {
        let (points, even_odd) = self.inner(extra);
        (if self.has_sides() { points } else { cut(points, rect) }, even_odd)
    }

    /// The contours of `line` after each line moved into the shape by `distance`.
    fn moved(&self, distance: &dyn Fn(Point, bool) -> f32) -> Vec<Vec<Point>> {
        moved(&self.line, &self.holes, &self.work, distance)
    }

    /// The work of the polygons up to now, in the steps of a hit test. One fragment is one step.
    pub(super) fn steps(&self) -> u64 {
        (self.work.get() / 2) as u64
    }

    /// The line at the part `t` of the width of the border.
    fn between(&self, t: f32) -> Vec<Vec<Point>> {
        self.moved(&|n, hollow| across(&self.border, n, hollow) * t)
    }

    /// The area between two polygons, for the fill rule `evenodd`.
    pub(super) fn ring(outer: Polygon, inner: Polygon) -> Polygon {
        let mut points = outer.0;
        shape::join(&mut points, &inner.0);
        (points, true)
    }

    /// The area of the border.
    pub(super) fn border(&self) -> Polygon {
        Edge::ring(self.outer(0.0), self.inner(&Edges::default()))
    }

    /// True if each side of the border has its own width, color, and style. A `border-shape` has the ones of the top side.
    pub(super) fn has_sides(&self) -> bool {
        matches!(self.form, EdgeForm::Corners(_))
    }

    /// The width of the border of one side.
    pub(super) fn width(&self, side: usize) -> f32 {
        match &self.form {
            EdgeForm::Corners(_) => [self.border.top, self.border.right, self.border.bottom, self.border.left][side],
            EdgeForm::Line(width) => *width,
            EdgeForm::Ring(..) => 0.0,
        }
    }

    /// The part of the border that belongs to one side (top, right, bottom, left). The lines between the sides go
    /// across the middle of the corners.
    pub(super) fn side(&self, side: usize) -> Polygon {
        let EdgeForm::Corners(middles) = &self.form else { return (Vec::new(), false) };
        let r = &self.rect;
        let far = r.width + r.height + 2.0;
        let ((a, across_a), (b, across_b)) = (middles[side], middles[(side + 1) % 4]);
        let at = |p: Point, n: Point, d: f32| Point::new(p.x + n.x * d, p.y + n.y * d);
        let deep = 1.5 * [self.border.top, self.border.right, self.border.bottom, self.border.left].into_iter().fold(0.0, f32::max);
        let center = Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0);
        (vec![at(a, across_a, -far), at(b, across_b, -far), at(b, across_b, deep), center, at(a, across_a, deep)], false)
    }

    /// The marks of a border with a style for one width: the dashes, the dots, or the two lines. `None`: the border is
    /// solid in its full area, as a `border-shape` always is in Chrome.
    pub(super) fn marks(&self, style: BorderStyle, width: f32) -> Option<Polygon> {
        if width <= 0.0 || !self.has_sides() {
            return None;
        }
        if style == BorderStyle::Double && width >= 3.0 {
            let mut points = self.outer(0.0).0;
            for line in self.between(1.0 / 3.0).into_iter().chain(self.between(2.0 / 3.0)) {
                shape::join(&mut points, &line);
            }
            shape::join(&mut points, &self.inner(&Edges::default()).0);
            return Some((points, true));
        }
        let dots = match style {
            BorderStyle::Dotted => true,
            BorderStyle::Dashed => false,
            _ => return None,
        };
        let mut budget = MAX_POINTS * 4;
        let mut points = Vec::new();
        // A border that is wider than its box has no line in its middle.
        for line in self.between(0.5).into_iter().filter(|l| !l.is_empty()) {
            let length: f32 = lines(&line).map(|(a, b)| (b.x - a.x).hypot(b.y - a.y)).sum();
            let (mark, step) = if dots { (0.0, 2.0 * width) } else { (2.0 * width, 3.0 * width) };
            // A whole number of steps, so that the last mark is not cut.
            let step = length / (length / step).round().max(1.0);
            let style = stroke::StrokeStyle {
                width: if dots { width } else { width * 1.5 },
                cap: if dots { stroke::Cap::Round } else { stroke::Cap::Butt },
                join: stroke::Join::Miter,
                miter_limit: MITER_LIMIT,
                dashes: vec![mark, (step - mark).max(0.0)],
                dash_offset: 0.0,
            };
            let sub = Sub { pts: line.iter().map(|p| (p.x, p.y)).collect(), closed: true };
            for polygon in stroke::stroke(&[sub], &style, 0.1, &mut budget) {
                let polygon: Vec<Point> = polygon.into_iter().map(|(x, y)| Point::new(x, y)).collect();
                shape::join(&mut points, &polygon);
            }
        }
        Some((points, false))
    }
}

/// The contours of a shape.
fn contours(shape: &Shape<crate::css::values::LP>, boxes: &shape::Boxes) -> (Vec<Contour>, bool) {
    let mut budget = MAX_POINTS;
    let contour = |points: Vec<Point>| Contour { points, hollow: Vec::new() };
    let points = |subs: Vec<Sub>| subs.into_iter().map(|s| contour(s.pts.into_iter().map(|(x, y)| Point::new(x, y)).collect())).collect();
    let (rect, _) = boxes.of(shape.area);
    if let Form::Path(p) = &shape.form {
        return (points(path::flatten(&shape::segments(&p.commands, rect), 0.05, &mut budget)), p.even_odd);
    }
    match shape.outline(boxes) {
        Outline::Rounded(rect, radii) => (points(path::flatten(&shape::rounded(rect, radii), 0.02, &mut budget)), false),
        Outline::Polygon(mut points, even_odd) => {
            points.truncate(MAX_POINTS);
            (vec![contour(points)], even_odd)
        }
    }
}

/// The line of a rectangle with four superellipses, clockwise from the left end of the top side. The second
/// value is the middle of each corner with the direction into the box there.
fn corners(rect: Rect, radii: Radii, curves: [Curve; 4]) -> (Contour, [(Point, Point); 4]) {
    let (mut points, mut hollow) = (Vec::new(), Vec::new());
    let mut first = 0;
    let mut middles = [(Point::default(), Point::default()); 4];
    for i in 0..4 {
        let (rx, ry) = radii.0[i];
        // The corner, and the direction from the corner into the box.
        let (x, y, sx, sy) = [(rect.x, rect.y, 1.0, 1.0), (rect.right(), rect.y, -1.0, 1.0), (rect.right(), rect.bottom(), -1.0, -1.0), (rect.x, rect.bottom(), 1.0, -1.0)][i];
        if rx <= 0.0 || ry <= 0.0 || curves[i].0 == f32::INFINITY {
            points.push(Point::new(x, y));
            hollow.push(false);
            let d = std::f32::consts::FRAC_1_SQRT_2;
            middles[i] = (Point::new(x, y), Point::new(sx * d, sy * d));
            continue;
        }
        // The place (a, b) on the curve, as parts of the radii from the corner. The curve goes from (0, 1) to (1, 0).
        let s = curves[i].0;
        let power = 0.5f32.powf(s.abs() - 1.0);
        let steps = match s {
            0.0 => 2,
            _ if s.abs() > 12.0 => 2,
            _ => ((rx.max(ry).sqrt() * 3.0) as usize).clamp(8, 32) & !1,
        };
        let at = |k: usize| -> (f32, f32) {
            let angle = k as f32 / steps as f32 * std::f32::consts::FRAC_PI_2;
            let (u, v) = match k {
                0 => (0.0, 1.0),
                _ if k == steps => (1.0, 0.0),
                _ => (angle.sin().powf(power), angle.cos().powf(power)),
            };
            if s < 0.0 { (u, v) } else { (1.0 - v, 1.0 - u) }
        };
        let place = |(a, b): (f32, f32)| Point::new(x + sx * a * rx, y + sy * b * ry);
        let mut corner: Vec<Point> = (0..=steps).map(|k| place(at(k))).collect();
        // The line across the curve at its middle: the curve is symmetric there, but for the two radii.
        let (nx, ny) = (ry * sx, rx * sy);
        let length = nx.hypot(ny);
        middles[i] = (corner[steps / 2], Point::new(nx / length, ny / length));
        // The curves of two opposite corners go the other way.
        if i % 2 == 1 {
            corner.reverse();
        }
        points.extend(corner);
        hollow.resize(points.len() - 1, s < 0.0);
        // The line to the next corner is a side of the box.
        hollow.push(false);
        if i == 0 {
            first = points.len() - 1;
        }
    }
    points.rotate_left(first);
    hollow.rotate_left(first);
    (Contour { points, hollow }, middles)
}

/// The widths of the sides that a line with the direction `n` into the box touches: the horizontal one, the vertical one.
fn width_at(border: &Edges, n: Point) -> (f32, f32) {
    (if n.x > 0.0 { border.left } else { border.right }, if n.y > 0.0 { border.top } else { border.bottom })
}

/// The distance between the outer edge and the inner edge where the direction into the box is `n`. A curve that goes into
/// the box meets the left side where it is horizontal.
fn across(border: &Edges, n: Point, hollow: bool) -> f32 {
    let (w, h) = width_at(border, n);
    let (w, h) = if hollow { (h, w) } else { (w, h) };
    w * n.x * n.x + h * n.y * n.y
}

fn lines(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points.iter().zip(points.iter().skip(1).chain(points.first())).map(|(a, b)| (*a, *b))
}

/// Two times the area. It is positive for a contour that goes clockwise on the screen.
fn area(points: &[Point]) -> f32 {
    let base = points.first().copied().unwrap_or_default();
    lines(points).map(|(a, b)| (a.x - base.x) * (b.y - base.y) - (b.x - base.x) * (a.y - base.y)).sum()
}

/// One polygon from contours.
fn join(contours: Vec<Vec<Point>>) -> Vec<Point> {
    let mut points = Vec::new();
    contours.iter().for_each(|c| shape::join(&mut points, c));
    points
}

/// The contours after each line moved into the shape by the distance that `distance` gives for its direction and for
/// `Contour::hollow`. A contour in another contour is a hole.
fn moved(contours: &[Contour], holes: &OnceCell<Vec<bool>>, work: &Cell<usize>, distance: &dyn Fn(Point, bool) -> f32) -> Vec<Vec<Point>> {
    let points: usize = contours.iter().map(|c| c.points.len()).sum();
    let count = |n: usize| work.set(work.get().saturating_add(n));
    count(points);
    if contours.len() > MAX_MOVED {
        return contours.iter().map(|c| c.points.clone()).collect();
    }
    let is_hole = |i: usize| {
        count(points);
        let Some(first) = contours[i].points.first() else { return false };
        contours.iter().enumerate().filter(|(j, o)| *j != i && super::build::polygon_contains(&o.points, true, *first)).count() % 2 == 1
    };
    let hole = |i: usize| holes.get_or_init(|| (0..contours.len()).map(is_hole).collect())[i];
    let mut room = MAX_COMPARED;
    let out = contours.iter().enumerate().map(|(i, c)| move_contour(c, distance, &|| hole(i), &mut room)).collect();
    count(MAX_COMPARED - room);
    out
}

fn move_contour(contour: &Contour, distance: &dyn Fn(Point, bool) -> f32, hole: &dyn Fn() -> bool, room: &mut usize) -> Vec<Point> {
    let mut p: Vec<Point> = Vec::with_capacity(contour.points.len());
    let mut hollow: Vec<bool> = Vec::with_capacity(contour.hollow.len());
    let near = |a: Point, b: Point| (a.x - b.x).hypot(a.y - b.y) <= 1e-3;
    for (i, q) in contour.points.iter().enumerate() {
        // Of two points in one place, the line after the second one stays.
        if p.last().is_some_and(|l| near(*l, *q)) {
            p.pop();
            hollow.pop();
        }
        p.push(*q);
        hollow.push(contour.hollow.get(i).copied().unwrap_or(false));
    }
    while p.len() > 1 && near(p[0], p[p.len() - 1]) {
        p.pop();
    }
    if p.len() < 3 {
        return Vec::new();
    }
    let turned = area(&p) < 0.0;
    if turned {
        p.reverse();
    }
    // Each line with its direction into the contour and its distance.
    let mut sides: Vec<(Point, f32)> = lines(&p)
        .zip(&hollow)
        .map(|((a, b), hollow)| {
            let length = (b.x - a.x).hypot(b.y - a.y);
            let n = Point::new((a.y - b.y) / length, (b.x - a.x) / length);
            (n, distance(n, *hollow))
        })
        .collect();
    // A contour that does not move needs no look at the other contours.
    if sides.iter().zip(&hollow).any(|((n, d), hollow)| *d != 0.0 || distance(Point::new(-n.x, -n.y), *hollow) != 0.0) && hole() {
        sides.iter_mut().zip(&hollow).for_each(|((n, d), hollow)| *d = -distance(Point::new(-n.x, -n.y), *hollow));
    }
    let mut out;
    if sides.iter().all(|s| s.1 == 0.0) {
        out = p;
    } else {
        out = Vec::with_capacity(p.len() + 8);
        for (i, q) in p.iter().enumerate() {
            // The line that ends at the point, and the line that starts there.
            let ((n, d), (m, e)) = (sides[(i + p.len() - 1) % p.len()], sides[i]);
            let det = n.x * m.y - n.y * m.x;
            let cos = n.x * m.x + n.y * m.y;
            let v = if det.abs() < 1e-3 && cos > 0.0 { Some(Point::new((n.x * d + m.x * e) / 2.0, (n.y * d + m.y * e) / 2.0)) } else { None };
            let v = v.or_else(|| (det.abs() >= 1e-3).then(|| Point::new((d * m.y - e * n.y) / det, (n.x * e - m.x * d) / det)));
            match v.filter(|v| v.x.hypot(v.y) <= MITER_LIMIT * d.abs().max(e.abs())) {
                Some(v) => out.push(Point::new(q.x + v.x, q.y + v.y)),
                None => out.extend([Point::new(q.x + n.x * d, q.y + n.y * d), Point::new(q.x + m.x * e, q.y + m.y * e)]),
            }
        }
        out = untangle(out, room);
    }
    if turned {
        out.reverse();
    }
    out
}

/// Removes the loops that go the other way. They come from a part of the line that is smaller than the distance. `room` is
/// the number of comparisons that the polygon can still make.
fn untangle(mut p: Vec<Point>, room: &mut usize) -> Vec<Point> {
    if p.len() > MAX_TANGLED {
        return p;
    }
    let mut keep = 0;
    'next: for _ in 0..16 {
        let n = p.len();
        let Some(left) = room.checked_sub(n * n / 2) else { break };
        *room = left;
        let mut seen = 0;
        for i in 0..n {
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                let Some(x) = crossing(p[i], p[i + 1], p[j], p[(j + 1) % n]) else { continue };
                seen += 1;
                if seen <= keep {
                    continue;
                }
                let one: Vec<Point> = std::iter::once(x).chain(p[i + 1..=j].iter().copied()).collect();
                let two: Vec<Point> = std::iter::once(x).chain(p[j + 1..].iter().copied()).chain(p[..=i].iter().copied()).collect();
                let (a, b) = (area(&one), area(&two));
                if a <= 0.0 && a <= b {
                    p = two;
                } else if b <= 0.0 {
                    p = one;
                } else {
                    // The two parts are parts of the shape.
                    keep += 1;
                }
                continue 'next;
            }
        }
        break;
    }
    if area(&p) <= 0.0 { Vec::new() } else { p }
}

/// The point where two lines cross.
fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let (r, s) = (Point::new(b.x - a.x, b.y - a.y), Point::new(d.x - c.x, d.y - c.y));
    let det = r.x * s.y - r.y * s.x;
    if det.abs() < 1e-9 {
        return None;
    }
    let q = Point::new(c.x - a.x, c.y - a.y);
    let (t, u) = ((q.x * s.y - q.y * s.x) / det, (q.x * r.y - q.y * r.x) / det);
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| Point::new(a.x + r.x * t, a.y + r.y * t))
}

/// The part of a contour in a rectangle.
fn cut(mut points: Vec<Point>, r: &Rect) -> Vec<Point> {
    if r.width <= 0.0 || r.height <= 0.0 {
        return Vec::new();
    }
    let sides: [&dyn Fn(Point) -> f32; 4] = [&|p| p.x - r.x, &|p| p.y - r.y, &|p| r.right() - p.x, &|p| r.bottom() - p.y];
    for inside in sides {
        if points.iter().all(|p| inside(*p) >= 0.0) {
            continue;
        }
        let mut out = Vec::with_capacity(points.len() + 4);
        for (a, b) in lines(&points) {
            let (da, db) = (inside(a), inside(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                out.push(Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        }
        points = out;
    }
    points
}
