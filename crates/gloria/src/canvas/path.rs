//! The paths of a canvas: the current default path of a context and the path of a `Path2D` object.
//!
//! A path is a list of segments (`crate::svg::path::Seg`). The functions follow the "building paths" section of
//! the HTML Standard. Each function takes the transform that moves its arguments to the coordinates of the path:
//! the current transformation matrix for a context, and the identity for a `Path2D` object.

use crate::svg::path::{Seg, Sub};
use crate::svg::Tf;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The largest number of segments of one path. A segment over the limit is dropped.
pub const MAX_SEGMENTS: usize = 200_000;

/// A transform of the plane with the precision of a JavaScript number:
/// `x' = a x + c y + e` and `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Mat {
    pub const IDENTITY: Mat = Mat { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn from(v: [f64; 6]) -> Mat {
        Mat { a: v[0], b: v[1], c: v[2], d: v[3], e: v[4], f: v[5] }
    }

    pub fn values(&self) -> [f64; 6] {
        [self.a, self.b, self.c, self.d, self.e, self.f]
    }

    /// The transform that applies `inner` first and then `self`.
    pub fn then(&self, inner: &Mat) -> Mat {
        Mat {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    fn point(&self, x: f64, y: f64) -> (f32, f32) {
        let (x, y) = self.apply(x, y);
        (x as f32, y as f32)
    }

    pub fn invert(&self) -> Option<Mat> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Mat { a, b, c, d, e: -(a * self.e + c * self.f), f: -(b * self.e + d * self.f) })
    }

    pub fn tf(&self) -> Tf {
        Tf { a: self.a as f32, b: self.b as f32, c: self.c as f32, d: self.d as f32, e: self.e as f32, f: self.f as f32 }
    }

    pub fn is_finite(&self) -> bool {
        self.values().iter().all(|v| v.is_finite())
    }
}

/// Moves each point of a list of segments.
pub fn transform(segs: &[Seg], m: &Mat) -> Vec<Seg> {
    let p = |x: f32, y: f32| m.point(x as f64, y as f64);
    segs.iter()
        .map(|s| match *s {
            Seg::Move(x, y) => {
                let q = p(x, y);
                Seg::Move(q.0, q.1)
            }
            Seg::Line(x, y) => {
                let q = p(x, y);
                Seg::Line(q.0, q.1)
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                let (a, b, c) = (p(x1, y1), p(x2, y2), p(x, y));
                Seg::Cubic(a.0, a.1, b.0, b.1, c.0, c.1)
            }
            Seg::Close => Seg::Close,
        })
        .collect()
}

/// A path that a script builds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub segs: Vec<Seg>,
    /// The first point of the last subpath, and its last point. `None`: the path has no subpath.
    start: Option<(f32, f32)>,
    last: Option<(f32, f32)>,
    /// True if the limit dropped a segment.
    pub over: bool,
}

impl Path {
    pub fn from_segs(segs: Vec<Seg>) -> Path {
        let mut path = Path::default();
        for seg in segs {
            path.push(seg);
        }
        path
    }

    pub fn clear(&mut self) {
        *self = Path::default();
    }

    fn push(&mut self, seg: Seg) {
        if self.segs.len() >= MAX_SEGMENTS {
            self.over = true;
            return;
        }
        match seg {
            Seg::Move(x, y) => (self.start, self.last) = (Some((x, y)), Some((x, y))),
            Seg::Line(x, y) | Seg::Cubic(_, _, _, _, x, y) => {
                if self.start.is_none() {
                    self.start = Some((x, y));
                }
                self.last = Some((x, y));
            }
            // The next segment starts a subpath at the first point of this one.
            Seg::Close => self.last = self.start,
        }
        self.segs.push(seg);
    }

    pub fn move_to(&mut self, m: &Mat, x: f64, y: f64) {
        let p = m.point(x, y);
        self.push(Seg::Move(p.0, p.1));
    }

    pub fn close(&mut self) {
        if self.last.is_some() {
            self.push(Seg::Close);
        }
    }

    pub fn line_to(&mut self, m: &Mat, x: f64, y: f64) {
        let p = m.point(x, y);
        // Without a subpath, the point starts one.
        self.push(if self.last.is_none() { Seg::Move(p.0, p.1) } else { Seg::Line(p.0, p.1) });
    }

    pub fn quad_to(&mut self, m: &Mat, cpx: f64, cpy: f64, x: f64, y: f64) {
        if self.last.is_none() {
            self.move_to(m, cpx, cpy);
        }
        let (Some(from), q, p) = (self.last, m.point(cpx, cpy), m.point(x, y)) else { return };
        // The cubic curve with the same shape.
        let c1 = (from.0 + (q.0 - from.0) * 2.0 / 3.0, from.1 + (q.1 - from.1) * 2.0 / 3.0);
        let c2 = (p.0 + (q.0 - p.0) * 2.0 / 3.0, p.1 + (q.1 - p.1) * 2.0 / 3.0);
        self.push(Seg::Cubic(c1.0, c1.1, c2.0, c2.1, p.0, p.1));
    }

    pub fn cubic_to(&mut self, m: &Mat, c1: (f64, f64), c2: (f64, f64), x: f64, y: f64) {
        if self.last.is_none() {
            self.move_to(m, c1.0, c1.1);
        }
        let (a, b, p) = (m.point(c1.0, c1.1), m.point(c2.0, c2.1), m.point(x, y));
        self.push(Seg::Cubic(a.0, a.1, b.0, b.1, p.0, p.1));
    }

    /// Adds the part of an ellipse from the angle `start` with the length `sweep` (positive: clockwise).
    /// The path must be at the first point of the arc.
    fn arc_curves(&mut self, m: &Mat, center: (f64, f64), radii: (f64, f64), rotation: f64, start: f64, sweep: f64) {
        if sweep == 0.0 || !sweep.is_finite() {
            return;
        }
        let count = ((sweep.abs() / FRAC_PI_2 - 1e-9).ceil()).clamp(1.0, 4.0);
        let step = sweep / count;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let (sin, cos) = rotation.sin_cos();
        let at = |px: f64, py: f64| {
            let (x, y) = (radii.0 * px, radii.1 * py);
            (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
        };
        for i in 0..count as usize {
            let a1 = start + step * i as f64;
            let a2 = a1 + step;
            let (s1, c1) = a1.sin_cos();
            let (s2, c2) = a2.sin_cos();
            let p1 = at(c1 - k * s1, s1 + k * c1);
            let p2 = at(c2 + k * s2, s2 - k * c2);
            let p = at(c2, s2);
            let (a, b, c) = (m.point(p1.0, p1.1), m.point(p2.0, p2.1), m.point(p.0, p.1));
            self.push(Seg::Cubic(a.0, a.1, b.0, b.1, c.0, c.1));
        }
    }

    /// `ellipse()` and `arc()`. The radii are not negative.
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(&mut self, m: &Mat, x: f64, y: f64, rx: f64, ry: f64, rotation: f64, start: f64, end: f64, ccw: bool) {
        let sweep = if !ccw {
            if end - start >= TAU {
                TAU
            } else {
                let s = (end - start) % TAU;
                if s < 0.0 {
                    s + TAU
                } else {
                    s
                }
            }
        } else if start - end >= TAU {
            -TAU
        } else {
            let s = (end - start) % TAU;
            if s > 0.0 {
                s - TAU
            } else {
                s
            }
        };
        let (sin, cos) = rotation.sin_cos();
        let (px, py) = (rx * start.cos(), ry * start.sin());
        // A line goes from the last point of the path to the first point of the arc.
        self.line_to(m, x + px * cos - py * sin, y + px * sin + py * cos);
        self.arc_curves(m, (x, y), (rx, ry), rotation, start, sweep);
    }

    /// `arcTo()`. The radius is not negative. `inverse` moves a point of the path back to the coordinates of the
    /// arguments.
    pub fn arc_to(&mut self, m: &Mat, inverse: Option<&Mat>, p1: (f64, f64), p2: (f64, f64), radius: f64) {
        if self.last.is_none() {
            self.move_to(m, p1.0, p1.1);
        }
        let Some((last, inverse)) = self.last.zip(inverse) else {
            self.line_to(m, p1.0, p1.1);
            return;
        };
        let p0 = inverse.apply(last.0 as f64, last.1 as f64);
        let (v1, v2) = ((p0.0 - p1.0, p0.1 - p1.1), (p2.0 - p1.0, p2.1 - p1.1));
        let (l1, l2) = ((v1.0 * v1.0 + v1.1 * v1.1).sqrt(), (v2.0 * v2.0 + v2.1 * v2.1).sqrt());
        let cross = v1.0 * v2.1 - v1.1 * v2.0;
        // The three points are on one line, two of them are equal, or the radius is zero: a line to the first point.
        if radius == 0.0 || l1 < 1e-12 || l2 < 1e-12 || cross.abs() < 1e-12 * l1 * l2 {
            self.line_to(m, p1.0, p1.1);
            return;
        }
        let (u1, u2) = ((v1.0 / l1, v1.1 / l1), (v2.0 / l2, v2.1 / l2));
        let angle = (u1.0 * u2.0 + u1.1 * u2.1).clamp(-1.0, 1.0).acos();
        let distance = radius / (angle / 2.0).tan();
        let t1 = (p1.0 + u1.0 * distance, p1.1 + u1.1 * distance);
        let t2 = (p1.0 + u2.0 * distance, p1.1 + u2.1 * distance);
        let bisector = (u1.0 + u2.0, u1.1 + u2.1);
        let length = (bisector.0 * bisector.0 + bisector.1 * bisector.1).sqrt();
        let to_center = radius / (angle / 2.0).sin();
        let center = (p1.0 + bisector.0 / length * to_center, p1.1 + bisector.1 / length * to_center);
        let a1 = (t1.1 - center.1).atan2(t1.0 - center.0);
        let a2 = (t2.1 - center.1).atan2(t2.0 - center.0);
        // The arc is the short way from the first tangent point to the second one.
        let mut sweep = (a2 - a1) % TAU;
        if sweep > PI {
            sweep -= TAU;
        } else if sweep < -PI {
            sweep += TAU;
        }
        self.line_to(m, t1.0, t1.1);
        self.arc_curves(m, center, (radius, radius), 0.0, a1, sweep);
    }

    pub fn rect(&mut self, m: &Mat, x: f64, y: f64, w: f64, h: f64) {
        self.move_to(m, x, y);
        self.line_to(m, x + w, y);
        self.line_to(m, x + w, y + h);
        self.line_to(m, x, y + h);
        self.close();
    }

    /// `roundRect()`. `radii` has the radii of the corners in the order upper left, upper right, lower right,
    /// lower left. No radius is negative.
    pub fn round_rect(&mut self, m: &Mat, mut x: f64, mut y: f64, mut w: f64, mut h: f64, radii: [(f64, f64); 4]) {
        let [mut ul, mut ur, mut lr, mut ll] = radii;
        if w < 0.0 {
            x += w;
            w = -w;
            std::mem::swap(&mut ul, &mut ur);
            std::mem::swap(&mut ll, &mut lr);
        }
        if h < 0.0 {
            y += h;
            h = -h;
            std::mem::swap(&mut ul, &mut ll);
            std::mem::swap(&mut ur, &mut lr);
        }
        let (top, right, bottom, left) = (ul.0 + ur.0, ur.1 + lr.1, lr.0 + ll.0, ul.1 + ll.1);
        let scale = (w / top).min(h / right).min(w / bottom).min(h / left);
        if scale < 1.0 {
            for r in [&mut ul, &mut ur, &mut lr, &mut ll] {
                *r = (r.0 * scale, r.1 * scale);
            }
        }
        self.move_to(m, x + ul.0, y);
        self.line_to(m, x + w - ur.0, y);
        self.arc_curves(m, (x + w - ur.0, y + ur.1), ur, 0.0, -FRAC_PI_2, FRAC_PI_2);
        self.line_to(m, x + w, y + h - lr.1);
        self.arc_curves(m, (x + w - lr.0, y + h - lr.1), lr, 0.0, 0.0, FRAC_PI_2);
        self.line_to(m, x + ll.0, y + h);
        self.arc_curves(m, (x + ll.0, y + h - ll.1), ll, 0.0, FRAC_PI_2, FRAC_PI_2);
        self.line_to(m, x, y + ul.1);
        self.arc_curves(m, (x + ul.0, y + ul.1), ul, 0.0, PI, FRAC_PI_2);
        self.close();
        self.move_to(m, x, y);
    }

    /// `Path2D.addPath()`: adds the segments of a path after a transform.
    pub fn add_path(&mut self, other: &[Seg], m: &Mat) {
        for seg in transform(other, m) {
            self.push(seg);
        }
    }
}

/// True if a point is in the shape of the subpaths. Each subpath counts as closed. A point on a side is in the shape.
pub fn contains(subs: &[Sub], x: f32, y: f32, even_odd: bool) -> bool {
    let mut winding = 0i32;
    for sub in subs {
        let n = sub.pts.len();
        for i in 0..n {
            let (a, b) = (sub.pts[i], sub.pts[(i + 1) % n]);
            // The distance from the point to the side.
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
            let (qx, qy) = (a.0 + dx * t - x, a.1 + dy * t - y);
            if n > 1 && qx * qx + qy * qy < 1e-8 {
                return true;
            }
            // A ray from the point to the right crosses the side.
            if (a.1 <= y) != (b.1 <= y) {
                let at = a.0 + (y - a.1) / (b.1 - a.1) * dx;
                if at > x {
                    winding += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
    }
    if even_odd {
        winding & 1 != 0
    } else {
        winding != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::path::flatten;

    const I: Mat = Mat::IDENTITY;

    fn points(path: &Path) -> Vec<Sub> {
        flatten(&path.segs, 0.01, &mut 100_000)
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn a_line_without_a_subpath_starts_one() {
        let mut p = Path::default();
        p.line_to(&I, 1.0, 2.0);
        p.line_to(&I, 3.0, 4.0);
        assert_eq!(p.segs, [Seg::Move(1.0, 2.0), Seg::Line(3.0, 4.0)]);
        // A close without a subpath does nothing, and a line after a close starts at the first point.
        let mut p = Path::default();
        p.close();
        assert!(p.segs.is_empty());
        p.rect(&I, 1.0, 1.0, 2.0, 2.0);
        p.line_to(&I, 9.0, 9.0);
        let subs = points(&p);
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[1].pts, [(1.0, 1.0), (9.0, 9.0)]);
    }

    #[test]
    fn an_arc_is_on_its_circle() {
        let mut p = Path::default();
        p.ellipse(&I, 10.0, 10.0, 5.0, 5.0, 0.0, 0.0, PI, false);
        let subs = points(&p);
        assert!(near(subs[0].pts[0], (15.0, 10.0)));
        assert!(near(*subs[0].pts.last().unwrap(), (5.0, 10.0)));
        // Clockwise on the screen: the arc goes through the bottom point.
        assert!(subs[0].pts.iter().all(|q| (((q.0 - 10.0).powi(2) + (q.1 - 10.0).powi(2)).sqrt() - 5.0).abs() < 0.02 && q.1 >= 10.0 - 1e-3));
        // Counterclockwise: through the top point.
        let mut p = Path::default();
        p.ellipse(&I, 10.0, 10.0, 5.0, 5.0, 0.0, 0.0, PI, true);
        assert!(points(&p)[0].pts.iter().all(|q| q.1 <= 10.0 + 1e-3));
        // A difference of one turn or more is the full circle, and an arc after a point starts with a line.
        let mut p = Path::default();
        p.move_to(&I, 0.0, 0.0);
        p.ellipse(&I, 10.0, 10.0, 5.0, 2.0, 0.0, 0.0, 7.0, false);
        assert_eq!(p.segs.len(), 6);
        assert_eq!(p.segs[1], Seg::Line(15.0, 10.0));
        assert!(points(&p)[0].pts.iter().any(|q| near(*q, (10.0, 12.0))));
    }

    #[test]
    fn arc_to_makes_a_round_corner() {
        let mut p = Path::default();
        p.move_to(&I, 0.0, 0.0);
        p.arc_to(&I, Some(&I), (10.0, 0.0), (10.0, 10.0), 4.0);
        let subs = points(&p);
        assert!(near(subs[0].pts[1], (6.0, 0.0)));
        assert!(near(*subs[0].pts.last().unwrap(), (10.0, 4.0)));
        assert!(subs[0].pts[1..].iter().all(|q| (((q.0 - 6.0).powi(2) + (q.1 - 4.0).powi(2)).sqrt() - 4.0).abs() < 0.02));
        // Points on one line give a line to the first point.
        let mut p = Path::default();
        p.move_to(&I, 0.0, 0.0);
        p.arc_to(&I, Some(&I), (5.0, 0.0), (10.0, 0.0), 4.0);
        assert_eq!(p.segs, [Seg::Move(0.0, 0.0), Seg::Line(5.0, 0.0)]);
    }

    #[test]
    fn a_round_rect_scales_radii_that_are_too_large() {
        let mut p = Path::default();
        p.round_rect(&I, 0.0, 0.0, 10.0, 10.0, [(10.0, 10.0); 4]);
        // The radii become 5: the path is a circle.
        let subs = points(&p);
        assert!(subs[0].pts.iter().all(|q| (((q.0 - 5.0).powi(2) + (q.1 - 5.0).powi(2)).sqrt() - 5.0).abs() < 0.02));
        assert!(subs[0].closed);
        // A negative width gives the same shape as the rectangle from the other side.
        let mut a = Path::default();
        a.round_rect(&I, 10.0, 0.0, -10.0, 6.0, [(1.0, 1.0), (2.0, 2.0), (0.0, 0.0), (0.0, 0.0)]);
        let mut b = Path::default();
        b.round_rect(&I, 0.0, 0.0, 10.0, 6.0, [(2.0, 2.0), (1.0, 1.0), (0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(a.segs, b.segs);
    }

    #[test]
    fn a_transform_applies_when_a_point_goes_in() {
        let m = Mat { a: 2.0, b: 0.0, c: 0.0, d: 3.0, e: 1.0, f: 1.0 };
        let mut p = Path::default();
        p.move_to(&m, 1.0, 1.0);
        p.line_to(&Mat::IDENTITY, 5.0, 5.0);
        assert_eq!(p.segs, [Seg::Move(3.0, 4.0), Seg::Line(5.0, 5.0)]);
        assert_eq!(m.then(&m.invert().unwrap()), Mat::IDENTITY);
    }

    #[test]
    fn the_limit_drops_segments() {
        let mut p = Path::default();
        for i in 0..MAX_SEGMENTS + 10 {
            p.line_to(&I, i as f64, 0.0);
        }
        assert_eq!(p.segs.len(), MAX_SEGMENTS);
        assert!(p.over);
    }

    #[test]
    fn point_in_shape() {
        let mut p = Path::default();
        p.rect(&I, 0.0, 0.0, 10.0, 10.0);
        p.rect(&I, 2.0, 2.0, 6.0, 6.0);
        let subs = points(&p);
        assert!(contains(&subs, 1.0, 1.0, false) && contains(&subs, 5.0, 5.0, false));
        assert!(contains(&subs, 1.0, 1.0, true) && !contains(&subs, 5.0, 5.0, true));
        assert!(!contains(&subs, 11.0, 5.0, false));
        // A point on a side is in the shape.
        assert!(contains(&subs, 10.0, 5.0, false) && contains(&subs, 0.0, 0.0, true));
    }
}
