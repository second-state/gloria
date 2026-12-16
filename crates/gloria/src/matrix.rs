//! The matrices of CSS Transforms 2: the product, the projection to the plane of the page, the inverse, and the
//! parts for an interpolation.

use crate::css::values::LP;
use crate::geom::{Point, Rect};
use crate::style::TransformOp;

/// A matrix of four columns with four numbers, in the order of `matrix3d()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Matrix4(pub [f64; 16]);

/// The projection of a plane to the page: three rows with three numbers. A point (x, y) of the plane goes to
/// (X / W, Y / W) with (X, Y, W) = H * (x, y, 1). A point with a `W` that is not positive is behind the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Homography(pub [f64; 9]);

/// A `W` below this value is behind the viewer, or too near.
const NEAR: f64 = 1e-4;

impl Matrix4 {
    pub const IDENTITY: Matrix4 = Matrix4([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn from_2d(m: [f32; 6]) -> Matrix4 {
        let m = m.map(f64::from);
        Matrix4([m[0], m[1], 0.0, 0.0, m[2], m[3], 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, m[4], m[5], 0.0, 1.0])
    }

    /// The matrix as a `matrix()`, if it has that form.
    pub fn as_2d(&self) -> Option<[f32; 6]> {
        let m = &self.0;
        let flat = [2, 3, 6, 7, 8, 9, 11, 14].iter().all(|k| m[*k] == 0.0) && m[10] == 1.0 && m[15] == 1.0;
        flat.then(|| [m[0], m[1], m[4], m[5], m[12], m[13]].map(|v| v as f32))
    }

    pub fn translation(x: f64, y: f64, z: f64) -> Matrix4 {
        let mut m = Matrix4::IDENTITY;
        m.0[12..15].copy_from_slice(&[x, y, z]);
        m
    }

    /// `perspective()` with a distance. A distance below 1 pixel is 1 pixel (CSS Transforms 2, section 6).
    pub fn perspective(distance: f32) -> Matrix4 {
        let mut m = Matrix4::IDENTITY;
        m.0[11] = -1.0 / f64::from(distance.max(1.0));
        m
    }

    /// A rotation around an axis. An axis without a length gives the identity.
    pub fn rotation(axis: [f32; 3], degrees: f32) -> Matrix4 {
        Quaternion::of(axis, degrees).map_or(Matrix4::IDENTITY, |q| q.matrix())
    }

    /// The matrix of one function. `size` is the size of the reference box: it gives the percentages.
    pub fn of(op: &TransformOp<LP>, size: (f32, f32)) -> Matrix4 {
        use TransformOp as T;
        match op {
            T::Translate(x, y) => Matrix4::translation(x.resolve(size.0).into(), y.resolve(size.1).into(), 0.0),
            T::Translate3(x, y, z) => Matrix4::translation(x.resolve(size.0).into(), y.resolve(size.1).into(), z.resolve(0.0).into()),
            T::Scale(x, y) => Matrix4::scale([*x, *y, 1.0]),
            T::Scale3(s) => Matrix4::scale(*s),
            T::Rotate(deg) => Matrix4::rotation([0.0, 0.0, 1.0], *deg),
            T::Rotate3(axis, deg) => Matrix4::rotation(*axis, *deg),
            T::Skew(x, y) => Matrix4::from_2d([1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0]),
            T::Matrix(m) => Matrix4::from_2d(*m),
            T::Matrix3(m) => Matrix4(m.map(f64::from)),
            T::Perspective(None) => Matrix4::IDENTITY,
            T::Perspective(Some(d)) => Matrix4::perspective(d.resolve(0.0)),
        }
    }

    /// The matrix of a list of functions.
    pub fn of_list(ops: &[TransformOp<LP>], size: (f32, f32)) -> Matrix4 {
        ops.iter().fold(Matrix4::IDENTITY, |m, op| m.mul(&Matrix4::of(op, size)))
    }

    fn scale(s: [f32; 3]) -> Matrix4 {
        let mut m = Matrix4::IDENTITY;
        (m.0[0], m.0[5], m.0[10]) = (s[0].into(), s[1].into(), s[2].into());
        m
    }

    /// `self * b`: a point goes through `b` first.
    pub fn mul(&self, b: &Matrix4) -> Matrix4 {
        let (a, b) = (&self.0, &b.0);
        Matrix4(std::array::from_fn(|i| {
            let (col, row) = (i / 4, i % 4);
            (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
        }))
    }

    /// The matrix around a point: the point is the origin of the matrix.
    pub fn around(&self, x: f64, y: f64, z: f64) -> Matrix4 {
        Matrix4::translation(x, y, z).mul(self).mul(&Matrix4::translation(-x, -y, -z))
    }

    /// The matrix whose result is in the plane of the page: the plane of an element with `transform-style: flat`.
    pub fn flatten(&self) -> Matrix4 {
        let mut m = self.0;
        for k in [2, 6, 8, 9, 11, 14] {
            m[k] = 0.0;
        }
        m[10] = 1.0;
        Matrix4(m)
    }

    /// The projection of the plane z = 0.
    pub fn homography(&self) -> Homography {
        let m = &self.0;
        Homography([m[0], m[4], m[12], m[1], m[5], m[13], m[3], m[7], m[15]])
    }

    /// The depth of a point of the plane z = 0, after the projection. A larger value is nearer to the viewer.
    pub fn depth(&self, p: (f64, f64)) -> f64 {
        let m = &self.0;
        (m[2] * p.0 + m[6] * p.1 + m[14]) / (m[3] * p.0 + m[7] * p.1 + m[15])
    }

    /// True if the viewer sees the back of the plane z = 0.
    pub fn shows_back(&self) -> bool {
        self.homography().det() * self.det() < -1e-12
    }

    fn det(&self) -> f64 {
        let m = &self.0;
        let pair = |a: usize, b: usize, r: usize, s: usize| m[a * 4 + r] * m[b * 4 + s] - m[b * 4 + r] * m[a * 4 + s];
        pair(0, 1, 0, 1) * pair(2, 3, 2, 3) - pair(0, 2, 0, 1) * pair(1, 3, 2, 3) + pair(0, 3, 0, 1) * pair(1, 2, 2, 3)
            + pair(1, 2, 0, 1) * pair(0, 3, 2, 3)
            - pair(1, 3, 0, 1) * pair(0, 2, 2, 3)
            + pair(2, 3, 0, 1) * pair(0, 1, 2, 3)
    }

    /// The bottom row that gives `rhs` as the product with this matrix, whose own bottom row is (0, 0, 0, 1).
    fn bottom_row(&self, rhs: [f64; 4]) -> Option<[f64; 4]> {
        // Gauss elimination for `p * self = rhs`: one equation for each column.
        let mut rows: [[f64; 5]; 4] = std::array::from_fn(|c| {
            let m = &self.0[c * 4..c * 4 + 4];
            [m[0], m[1], m[2], m[3], rhs[c]]
        });
        for c in 0..4 {
            let best = (c..4).max_by(|a, b| rows[*a][c].abs().total_cmp(&rows[*b][c].abs()))?;
            rows.swap(c, best);
            if rows[c][c].abs() < 1e-12 {
                return None;
            }
            let pivot = rows[c];
            for (r, row) in rows.iter_mut().enumerate() {
                if r != c {
                    let f = row[c] / pivot[c];
                    for (v, p) in row.iter_mut().zip(pivot) {
                        *v -= f * p;
                    }
                }
            }
        }
        Some(std::array::from_fn(|c| rows[c][4] / rows[c][c]))
    }

    /// The matrix between two matrices (CSS Transforms 2, section 13.1), or `None` if a matrix has no inverse.
    pub fn mix(&self, other: &Matrix4, t: f64) -> Option<Matrix4> {
        let (a, b) = (Parts::of(self)?, Parts::of(other)?);
        let three = |x: [f64; 3], y: [f64; 3]| std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t);
        Some(
            Parts {
                translation: three(a.translation, b.translation),
                scale: three(a.scale, b.scale),
                skew: three(a.skew, b.skew),
                perspective: std::array::from_fn(|i| a.perspective[i] + (b.perspective[i] - a.perspective[i]) * t),
                rotation: a.rotation.slerp(b.rotation, t),
            }
            .matrix(),
        )
    }
}

impl Homography {
    /// The projection as a `matrix()`, if it has no perspective.
    pub fn affine(&self) -> Option<[f32; 6]> {
        let h = &self.0;
        // A part below this limit moves no point of a page by a visible distance.
        let flat = h[6].abs() < 1e-9 && h[7].abs() < 1e-9 && h[8].abs() > NEAR && h[8] > 0.0;
        flat.then(|| [h[0], h[3], h[1], h[4], h[2], h[5]].map(|v| (v / h[8]) as f32))
    }

    pub fn det(&self) -> f64 {
        let h = &self.0;
        h[0] * (h[4] * h[8] - h[5] * h[7]) - h[1] * (h[3] * h[8] - h[5] * h[6]) + h[2] * (h[3] * h[7] - h[4] * h[6])
    }

    pub fn invert(&self) -> Option<Homography> {
        let h = &self.0;
        let det = self.det();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let c = |a: usize, b: usize, c: usize, d: usize| (h[a] * h[b] - h[c] * h[d]) / det;
        Some(Homography([c(4, 8, 5, 7), c(2, 7, 1, 8), c(1, 5, 2, 4), c(5, 6, 3, 8), c(0, 8, 2, 6), c(2, 3, 0, 5), c(3, 7, 4, 6), c(1, 6, 0, 7), c(0, 4, 1, 3)]))
    }

    fn raw(&self, x: f64, y: f64) -> [f64; 3] {
        let h = &self.0;
        [h[0] * x + h[1] * y + h[2], h[3] * x + h[4] * y + h[5], h[6] * x + h[7] * y + h[8]]
    }

    /// The point of the plane that shows at a point of the page. `None`: the plane is not there, or it is behind
    /// the viewer.
    pub fn unproject(&self, p: Point) -> Option<Point> {
        let [x, y, w] = self.invert()?.raw(p.x.into(), p.y.into());
        let (x, y) = (x / w, y / w);
        (self.raw(x, y)[2] > NEAR && x.is_finite() && y.is_finite()).then(|| Point::new(x as f32, y as f32))
    }

    /// The polygon that a rectangle of the plane covers on the page. The part behind the viewer goes away.
    pub fn quad(&self, r: &Rect) -> Vec<(f64, f64)> {
        let corners = [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())].map(|(x, y)| self.raw(x.into(), y.into()));
        let mut out = Vec::with_capacity(5);
        for (i, a) in corners.iter().enumerate() {
            let b = &corners[(i + 1) % 4];
            if a[2] >= NEAR {
                out.push((a[0] / a[2], a[1] / a[2]));
            }
            if (a[2] >= NEAR) != (b[2] >= NEAR) {
                let t = (NEAR - a[2]) / (b[2] - a[2]);
                let at = |k: usize| a[k] + (b[k] - a[k]) * t;
                out.push((at(0) / NEAR, at(1) / NEAR));
            }
        }
        out
    }

    /// The smallest rectangle with the projection of a rectangle.
    pub fn bounds(&self, r: &Rect) -> Rect {
        let quad = self.quad(r);
        let Some(first) = quad.first() else { return Rect::default() };
        let (mut x0, mut y0, mut x1, mut y1) = (first.0, first.1, first.0, first.1);
        for (x, y) in quad {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32)
    }

    /// The affine map that is the nearest one at a point of the plane, as a `matrix()`.
    pub fn near(&self, x: f32, y: f32) -> [f32; 6] {
        let h = &self.0;
        let (x, y) = (f64::from(x), f64::from(y));
        let [px, py, w] = self.raw(x, y);
        let w = if w.abs() < NEAR { NEAR } else { w };
        let (px, py) = (px / w, py / w);
        let d = |row: usize, col: usize, p: f64| (h[row * 3 + col] - p * h[6 + col]) / w;
        let (a, b, c, e) = (d(0, 0, px), d(1, 0, py), d(0, 1, px), d(1, 1, py));
        [a, b, c, e, px - a * x - c * y, py - b * x - e * y].map(|v| v as f32)
    }
}

/// A rotation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Quaternion([f64; 4]);

impl Quaternion {
    /// The rotation around an axis, or `None` for an axis without a length.
    pub fn of(axis: [f32; 3], degrees: f32) -> Option<Quaternion> {
        let [x, y, z] = axis.map(f64::from);
        let length = (x * x + y * y + z * z).sqrt();
        if length == 0.0 || !length.is_finite() {
            return None;
        }
        // `half` is exact for the usual angles: a rotation of 90 degrees has no small remainder.
        let (s, c) = (f64::from(degrees).to_radians() / 2.0).sin_cos();
        Some(Quaternion([x / length * s, y / length * s, z / length * s, c]))
    }

    /// The axis and the angle in degrees.
    pub fn axis_angle(&self) -> ([f32; 3], f32) {
        let [x, y, z, w] = self.0;
        let s = (x * x + y * y + z * z).sqrt();
        if s < 1e-9 {
            return ([0.0, 0.0, 1.0], 0.0);
        }
        ([x / s, y / s, z / s].map(|v| v as f32), (2.0 * s.atan2(w)).to_degrees() as f32)
    }

    /// The rotation `b`, and then this one.
    pub fn mul(&self, b: &Quaternion) -> Quaternion {
        let ([ax, ay, az, aw], [bx, by, bz, bw]) = (self.0, b.0);
        Quaternion([
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ])
    }

    /// The rotation between two rotations, on the short way.
    pub fn slerp(self, other: Quaternion, t: f64) -> Quaternion {
        let (a, mut b) = (self.0, other.0);
        let mut dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        if dot < 0.0 {
            (b, dot) = (b.map(|v| -v), -dot);
        }
        if dot >= 1.0 - 1e-12 {
            return self;
        }
        let theta = dot.acos();
        let w = (t * theta).sin() / (1.0 - dot * dot).sqrt();
        let own = (t * theta).cos() - dot * w;
        Quaternion(std::array::from_fn(|i| a[i] * own + b[i] * w))
    }

    fn matrix(&self) -> Matrix4 {
        let [x, y, z, w] = self.0;
        // `1 - 2 * s * s` of a right angle has a remainder of some units in the last place.
        let clean = |v: f64| if v.abs() < 1e-15 { 0.0 } else { v };
        Matrix4(
            [
                1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 0.0,
                2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 0.0,
                2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y), 0.0,
                0.0, 0.0, 0.0, 1.0,
            ]
            .map(clean),
        )
    }
}

/// The parts of a matrix (CSS Transforms 2, section 13.1.1).
struct Parts {
    translation: [f64; 3],
    scale: [f64; 3],
    /// The shears xy, xz, and yz.
    skew: [f64; 3],
    perspective: [f64; 4],
    rotation: Quaternion,
}

impl Parts {
    fn of(matrix: &Matrix4) -> Option<Parts> {
        if matrix.0[15] == 0.0 {
            return None;
        }
        let m = matrix.0.map(|v| v / matrix.0[15]);
        let mut plain = Matrix4(m);
        for k in [3, 7, 11] {
            plain.0[k] = 0.0;
        }
        plain.0[15] = 1.0;
        if !plain.det().is_finite() || plain.det().abs() < 1e-12 {
            return None;
        }
        let perspective = if m[3] != 0.0 || m[7] != 0.0 || m[11] != 0.0 { plain.bottom_row([m[3], m[7], m[11], m[15]])? } else { [0.0, 0.0, 0.0, 1.0] };
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let minus = |a: [f64; 3], b: [f64; 3], f: f64| -> [f64; 3] { std::array::from_fn(|i| a[i] - b[i] * f) };
        let unit = |a: [f64; 3]| {
            let length = dot(a, a).sqrt();
            (a.map(|v| v / length), length)
        };
        let column = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
        let (c0, sx) = unit(column(0));
        let xy = dot(c0, column(1));
        let (c1, sy) = unit(minus(column(1), c0, xy));
        let xz = dot(c0, column(2));
        let c2 = minus(column(2), c0, xz);
        let yz = dot(c1, c2);
        let (c2, sz) = unit(minus(c2, c1, yz));
        let cross = [c1[1] * c2[2] - c1[2] * c2[1], c1[2] * c2[0] - c1[0] * c2[2], c1[0] * c2[1] - c1[1] * c2[0]];
        let sign = if dot(c0, cross) < 0.0 { -1.0 } else { 1.0 };
        let (c0, c1, c2) = (c0.map(|v| v * sign), c1.map(|v| v * sign), c2.map(|v| v * sign));
        let half = |v: f64| 0.5 * v.max(0.0).sqrt();
        let signed = |v: f64, negative: bool| if negative { -v } else { v };
        Some(Parts {
            translation: column(3),
            scale: [sx * sign, sy * sign, sz * sign],
            skew: [xy / sy, xz / sz, yz / sz],
            perspective,
            rotation: Quaternion([
                signed(half(1.0 + c0[0] - c1[1] - c2[2]), c2[1] > c1[2]),
                signed(half(1.0 - c0[0] + c1[1] - c2[2]), c0[2] > c2[0]),
                signed(half(1.0 - c0[0] - c1[1] + c2[2]), c1[0] > c0[1]),
                half(1.0 + c0[0] + c1[1] + c2[2]),
            ]),
        })
    }

    fn matrix(&self) -> Matrix4 {
        let mut m = Matrix4::IDENTITY;
        for (i, p) in self.perspective.iter().enumerate() {
            m.0[i * 4 + 3] = *p;
        }
        let mut shear = Matrix4::IDENTITY;
        (shear.0[4], shear.0[8], shear.0[9]) = (self.skew[0], self.skew[1], self.skew[2]);
        let mut scale = Matrix4::IDENTITY;
        (scale.0[0], scale.0[5], scale.0[10]) = (self.scale[0], self.scale[1], self.scale[2]);
        let [x, y, z] = self.translation;
        m.mul(&Matrix4::translation(x, y, z)).mul(&self.rotation.matrix()).mul(&shear).mul(&scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &Matrix4, b: &Matrix4) -> bool {
        a.0.iter().zip(b.0).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn the_parts_of_a_matrix_make_the_matrix() {
        let m = Matrix4::perspective(300.0)
            .mul(&Matrix4::translation(10.0, 20.0, 30.0))
            .mul(&Matrix4::rotation([1.0, 2.0, 3.0], 50.0))
            .mul(&Matrix4::from_2d([2.0, 0.0, 0.5, 3.0, 0.0, 0.0]));
        // The parts are those of the matrix whose last number is 1. It has the same projection.
        let m = Matrix4(m.0.map(|v| v / m.0[15]));
        assert!(near(&m.mix(&Matrix4::IDENTITY, 0.0).expect("parts"), &m));
        assert!(near(&Matrix4::IDENTITY.mix(&m, 1.0).expect("parts"), &m));
    }

    #[test]
    fn a_homography_has_an_inverse() {
        let m = Matrix4::perspective(100.0).mul(&Matrix4::rotation([0.0, 1.0, 0.0], 45.0)).around(50.0, 50.0, 0.0);
        let h = m.homography();
        let p = h.unproject(Point::new(40.0, 60.0)).expect("a point in front of the viewer");
        let [x, y, w] = h.raw(p.x.into(), p.y.into());
        assert!((x / w - 40.0).abs() < 1e-3 && (y / w - 60.0).abs() < 1e-3);
        assert!(h.affine().is_none());
        // The affine map is exact at its point.
        let a = h.near(50.0, 50.0);
        assert!((a[0] * 50.0 + a[2] * 50.0 + a[4] - 50.0).abs() < 1e-3);
    }

    #[test]
    fn the_back_of_a_plane() {
        let turn = |deg: f32| Matrix4::rotation([0.0, 1.0, 0.0], deg);
        assert!(!turn(0.0).shows_back() && !turn(89.0).shows_back() && turn(91.0).shows_back() && turn(180.0).shows_back());
        // A mirror in the plane does not turn the plane.
        assert!(!Matrix4::from_2d([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).shows_back());
    }
}
