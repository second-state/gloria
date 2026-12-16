//! The projection of a picture: the pixels of a plane that a perspective turns (`DisplayItem::PushProjection`).

use gloria::geom::Rect;
use tiny_skia::{Pixmap, Transform};

/// The largest number of pixels of the picture of a plane.
const MAX_PIXELS: f64 = 16_000_000.0;

/// Three rows with three numbers.
type Matrix3 = [f64; 9];

/// The picture of a plane, and its way to the device pixels.
pub(crate) struct Plane {
    /// From the coordinates of the items to the device pixels.
    matrix: Matrix3,
    /// The place of the picture in the coordinates of the items, and the pixels for each unit.
    origin: (f64, f64),
    scale: (f64, f64),
    pub size: (u32, u32),
}

impl Plane {
    /// `outer` is the transform at the push, and `device` is the size of the layer. `None`: nothing shows.
    pub fn new(matrix: &[f32; 9], bounds: &Rect, outer: Transform, device: (u32, u32)) -> Option<Plane> {
        let t = [outer.sx, outer.kx, outer.tx, outer.ky, outer.sy, outer.ty, 0.0, 0.0, 1.0].map(f64::from);
        let m = matrix.map(f64::from);
        let matrix: Matrix3 = std::array::from_fn(|i| (0..3).map(|k| t[i / 3 * 3 + k] * m[k * 3 + i % 3]).sum());
        let (x, y, w, h) = (f64::from(bounds.x), f64::from(bounds.y), f64::from(bounds.width), f64::from(bounds.height));
        if !(w > 0.0 && h > 0.0) || matrix.iter().any(|v| !v.is_finite()) {
            return None;
        }
        // The resolution: the largest number of device pixels for one unit, at the points that show.
        let (mut sx, mut sy) = (0.0f64, 0.0f64);
        for i in 0..=8 {
            for j in 0..=8 {
                let (px, py) = (x + w * f64::from(i) / 8.0, y + h * f64::from(j) / 8.0);
                let [dx, dy, dw] = apply(&matrix, px, py);
                if dw < 1e-3 {
                    continue;
                }
                let (dx, dy) = (dx / dw, dy / dw);
                let (over_x, over_y) = (f64::from(device.0), f64::from(device.1));
                if dx < -over_x || dy < -over_y || dx > 2.0 * over_x || dy > 2.0 * over_y {
                    continue;
                }
                let d = |row: usize, col: usize, at: f64| (matrix[row * 3 + col] - at * matrix[6 + col]) / dw;
                sx = sx.max(d(0, 0, dx).hypot(d(1, 0, dy)));
                sy = sy.max(d(0, 1, dx).hypot(d(1, 1, dy)));
            }
        }
        let (mut sx, mut sy) = (if sx == 0.0 { 1.0 } else { sx.clamp(0.1, 8.0) }, if sy == 0.0 { 1.0 } else { sy.clamp(0.1, 8.0) });
        let pixels = w * sx * h * sy;
        if pixels > MAX_PIXELS {
            let part = (MAX_PIXELS / pixels).sqrt();
            (sx, sy) = (sx * part, sy * part);
        }
        // One transparent pixel around the picture makes the edges smooth.
        let size = ((w * sx).ceil() + 2.0, (h * sy).ceil() + 2.0);
        if size.0 > 65_000.0 || size.1 > 65_000.0 {
            return None;
        }
        Some(Plane { matrix, origin: (x - 1.0 / sx, y - 1.0 / sy), scale: (sx, sy), size: (size.0 as u32, size.1 as u32) })
    }

    /// The transform for the items of the plane.
    pub fn transform(&self) -> Transform {
        let ((sx, sy), (x, y)) = (self.scale, self.origin);
        Transform::from_row(sx as f32, 0.0, 0.0, sy as f32, (-x * sx) as f32, (-y * sy) as f32)
    }

    /// The device pixels of the picture, with the place of their top left corner.
    pub fn project(&self, picture: &Pixmap, device: (u32, u32)) -> Option<(i32, i32, Pixmap)> {
        let back = invert(&self.matrix)?;
        let (x0, y0, x1, y1) = self.device_bounds(device)?;
        let mut out = Pixmap::new(x1 - x0, y1 - y0)?;
        let (width, height) = (picture.width() as usize, picture.height() as usize);
        let source = picture.data();
        let pixel = |x: i64, y: i64| -> [f64; 4] {
            if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
                return [0.0; 4];
            }
            let at = (y as usize * width + x as usize) * 4;
            std::array::from_fn(|i| f64::from(source[at + i]))
        };
        let columns = out.width();
        for (i, target) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (dx, dy) = (x0 + i as u32 % columns, y0 + i as u32 / columns);
            let [x, y, w] = apply(&back, f64::from(dx) + 0.5, f64::from(dy) + 0.5);
            let (x, y) = (x / w, y / w);
            // The point is behind the viewer, or the plane has no point there.
            if !x.is_finite() || !y.is_finite() || apply(&self.matrix, x, y)[2] <= 0.0 {
                continue;
            }
            let (px, py) = ((x - self.origin.0) * self.scale.0 - 0.5, (y - self.origin.1) * self.scale.1 - 0.5);
            if px < -1.0 || py < -1.0 || px > width as f64 || py > height as f64 {
                continue;
            }
            let (cx, cy) = (px.floor(), py.floor());
            let (fx, fy) = (px - cx, py - cy);
            let (cx, cy) = (cx as i64, cy as i64);
            let corners = [(pixel(cx, cy), (1.0 - fx) * (1.0 - fy)), (pixel(cx + 1, cy), fx * (1.0 - fy)), (pixel(cx, cy + 1), (1.0 - fx) * fy), (pixel(cx + 1, cy + 1), fx * fy)];
            for (k, t) in target.iter_mut().enumerate() {
                *t = corners.iter().map(|(p, part)| p[k] * part).sum::<f64>().round() as u8;
            }
        }
        Some((x0 as i32, y0 as i32, out))
    }

    /// The device pixels that the picture can reach.
    fn device_bounds(&self, device: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let (right, bottom) = (self.origin.0 + f64::from(self.size.0) / self.scale.0, self.origin.1 + f64::from(self.size.1) / self.scale.1);
        let corners = [(self.origin.0, self.origin.1), (right, self.origin.1), (right, bottom), (self.origin.0, bottom)].map(|(x, y)| apply(&self.matrix, x, y));
        if corners.iter().any(|c| c[2] < 1e-3) {
            // A part is behind the viewer: the rest can be at each pixel.
            return corners.iter().any(|c| c[2] > 0.0).then_some((0, 0, device.0, device.1));
        }
        let x = corners.map(|c| c[0] / c[2]);
        let y = corners.map(|c| c[1] / c[2]);
        let low = |v: [f64; 4], max: u32| v.iter().fold(f64::MAX, |a, b| a.min(*b)).floor().clamp(0.0, f64::from(max)) as u32;
        let high = |v: [f64; 4], max: u32| v.iter().fold(f64::MIN, |a, b| a.max(*b)).ceil().clamp(0.0, f64::from(max)) as u32;
        let found = (low(x, device.0), low(y, device.1), high(x, device.0), high(y, device.1));
        (found.0 < found.2 && found.1 < found.3).then_some(found)
    }
}

fn apply(m: &Matrix3, x: f64, y: f64) -> [f64; 3] {
    [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5], m[6] * x + m[7] * y + m[8]]
}

fn invert(h: &Matrix3) -> Option<Matrix3> {
    let det = h[0] * (h[4] * h[8] - h[5] * h[7]) - h[1] * (h[3] * h[8] - h[5] * h[6]) + h[2] * (h[3] * h[7] - h[4] * h[6]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let c = |a: usize, b: usize, c: usize, d: usize| (h[a] * h[b] - h[c] * h[d]) / det;
    Some([c(4, 8, 5, 7), c(2, 7, 1, 8), c(1, 5, 2, 4), c(5, 6, 3, 8), c(0, 8, 2, 6), c(2, 3, 0, 5), c(3, 7, 4, 6), c(1, 6, 0, 7), c(0, 4, 1, 3)])
}
