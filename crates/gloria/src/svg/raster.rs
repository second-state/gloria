//! The rasterizer: polygons to pixels with anti-aliasing.
//!
//! Each row of pixels has `SUB` scan lines. On a scan line, the fill rule gives the spans that are inside the
//! shape. A span adds its exact length in each pixel to the coverage of the pixel. The coverage of a pixel is thus
//! exact for vertical sides, and it has `SUB` + 1 values for horizontal sides.
//!
//! A crisp shape (`shape-rendering`) has one scan line for each row, through the middle of its pixels. A pixel is in the
//! shape if its middle is in it. A middle on a side is in the shape only at the right side and at the bottom, as in Skia.

use super::Tf;
use crate::canvas::paint::{compose, Op};

/// The number of scan lines for each row of pixels.
pub const SUB: usize = 16;

/// One side of a polygon in pixel coordinates. `y0` is less than `y1`.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    x0: f32,
    y0: f32,
    y1: f32,
    /// The change of x for one pixel of y.
    slope: f32,
    /// +1 for a side that goes down, -1 for a side that goes up.
    dir: i8,
}

/// Adds the sides of a closed polygon. `tf` moves the points to pixel coordinates.
pub fn add_polygon(edges: &mut Vec<Edge>, points: &[(f32, f32)], tf: &Tf) {
    const LIMIT: f32 = 1.0e7;
    let at = |i: usize| {
        let (x, y) = tf.apply(points[i].0, points[i].1);
        (x.clamp(-LIMIT, LIMIT), y.clamp(-LIMIT, LIMIT))
    };
    if points.len() < 2 {
        return;
    }
    let mut a = at(points.len() - 1);
    for i in 0..points.len() {
        let b = at(i);
        // A horizontal side adds nothing. A coordinate that is not a number does not compare, and it is dropped.
        if a.1 < b.1 {
            edges.push(Edge { x0: a.0, y0: a.1, y1: b.1, slope: (b.0 - a.0) / (b.1 - a.1), dir: 1 });
        } else if b.1 < a.1 {
            edges.push(Edge { x0: b.0, y0: b.1, y1: a.1, slope: (a.0 - b.0) / (a.1 - b.1), dir: -1 });
        }
        a = b;
    }
}

/// Finds the coverage of each pixel of a shape in a buffer of `w` by `h` pixels. `row` gets each row of pixels
/// that the shape touches: the y coordinate, the x coordinate of the first value, and the coverage values
/// (0 to 1). A crisp shape has only the values 0 and 1. `work` is the number of steps that the caller still accepts; the scan stops when it is zero.
pub fn scan(edges: &mut Vec<Edge>, even_odd: bool, crisp: bool, w: usize, h: usize, work: &mut u64, row: &mut dyn FnMut(usize, usize, &[f32])) {
    if w == 0 || h == 0 {
        return;
    }
    edges.retain(|e| e.y1 > 0.0 && e.y0 < h as f32 && e.slope.is_finite());
    if edges.is_empty() {
        return;
    }
    edges.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    *work = work.saturating_sub((w / 4 + edges.len() * 4) as u64);
    // `acc` has the differences of the coverage: the sum of its values up to a pixel is the coverage of the pixel.
    let mut acc = vec![0.0f32; w + 2];
    let mut cov = vec![0.0f32; w];
    let mut active: Vec<usize> = Vec::new();
    let mut crossings: Vec<(f32, i8)> = Vec::new();
    let mut next = 0;
    // The small distance puts a side at the middle of a row below the scan line.
    let (lines, part, middle) = if crisp { (1, 1.0, 0.4999) } else { (SUB, 1.0 / SUB as f32, 0.5) };
    let width = w as f32;
    let mut y = 0usize;
    while y < h && *work > 0 {
        if active.is_empty() {
            // No side crosses this row: go to the row of the next side.
            let Some(e) = edges.get(next) else { break };
            y = y.max(e.y0.max(0.0) as usize);
            if y >= h {
                break;
            }
        }
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        for s in 0..lines {
            let yc = y as f32 + (s as f32 + middle) * part;
            while next < edges.len() && edges[next].y0 <= yc {
                active.push(next);
                next += 1;
            }
            active.retain(|&i| edges[i].y1 > yc);
            if active.is_empty() {
                continue;
            }
            // The crossings are sorted: a scan line with many sides needs more for each of them.
            let n = active.len() as u64;
            *work = work.saturating_sub(n + n * u64::from(n.ilog2()) / 4);
            crossings.clear();
            crossings.extend(active.iter().map(|&i| (edges[i].x0 + (yc - edges[i].y0) * edges[i].slope, edges[i].dir)));
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0i32;
            let mut start = 0.0f32;
            for &(x, dir) in &crossings {
                let was = if even_odd { winding & 1 != 0 } else { winding != 0 };
                winding += dir as i32;
                let is = if even_odd { winding & 1 != 0 } else { winding != 0 };
                if !was && is {
                    start = x;
                } else if was && !is {
                    let (start, x) = if crisp { ((start + 0.5).floor(), (x + 0.5).floor()) } else { (start, x) };
                    let (x0, x1) = (start.clamp(0.0, width), x.clamp(0.0, width));
                    if x1 > x0 {
                        let (i0, i1) = (x0 as usize, x1 as usize);
                        acc[i0] += part * (i0 as f32 + 1.0 - x0);
                        acc[i0 + 1] += part * (x0 - i0 as f32);
                        acc[i1] -= part * (i1 as f32 + 1.0 - x1);
                        acc[i1 + 1] -= part * (x1 - i1 as f32);
                        lo = lo.min(i0);
                        hi = hi.max(i1.min(w - 1));
                    }
                }
            }
        }
        if lo <= hi {
            let mut sum = 0.0;
            for i in lo..=hi {
                sum += acc[i];
                cov[i] = sum.clamp(0.0, 1.0);
            }
            acc[lo..=(hi + 2).min(w + 1)].fill(0.0);
            row(y, lo, &cov[lo..=hi]);
        }
        y += 1;
    }
}

/// How a gradient continues outside of its stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Spread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientKind {
    /// The position of a point is the place of its projection on the line from the first point to the second.
    Linear { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// The position is 0 at the focal point and 1 on the circle.
    Radial { cx: f32, cy: f32, r: f32, fx: f32, fy: f32 },
    /// The gradient of the 2D context of a canvas between two circles. The position `t` of a point is the largest
    /// number for which the circle with the center `c0 + t (c1 - c0)` and the radius `r0 + t (r1 - r0)` goes
    /// through the point and has a radius that is not negative. A point without such a circle has no color.
    TwoCircles { x0: f32, y0: f32, r0: f32, x1: f32, y1: f32, r1: f32 },
    /// The position is the angle of the ray from the center to the point, as a part of one turn. Position 0 is
    /// the ray at `angle` radians from the positive x axis, and the position grows clockwise.
    Conic { cx: f32, cy: f32, angle: f32 },
}

/// A gradient that is ready to paint.
#[derive(Clone, Debug)]
pub struct Gradient {
    /// From pixel coordinates to the coordinates of the gradient.
    inverse: Tf,
    kind: GradientKind,
    spread: Spread,
    /// The colors of 256 positions from 0 to 1, with premultiplied alpha.
    table: Vec<[f32; 4]>,
}

impl Gradient {
    /// `stops` has the offsets (0 to 1, not decreasing) and the colors (red, green, blue, alpha; 0 to 1) of one
    /// stop or more. `inverse` moves a pixel to the coordinates of `kind`.
    pub fn new(kind: GradientKind, spread: Spread, stops: &[(f32, [f32; 4])], inverse: Tf) -> Gradient {
        let mut table = Vec::with_capacity(256);
        let mut k = 0;
        for i in 0..256 {
            let t = i as f32 / 255.0;
            while k + 1 < stops.len() && stops[k + 1].0 <= t {
                k += 1;
            }
            let c = if t <= stops[0].0 || k + 1 >= stops.len() {
                stops[if t <= stops[0].0 { 0 } else { k }].1
            } else {
                let (a, b) = (stops[k], stops[k + 1]);
                let f = (t - a.0) / (b.0 - a.0);
                std::array::from_fn(|j| a.1[j] + (b.1[j] - a.1[j]) * f)
            };
            table.push([c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]);
        }
        let kind = match kind {
            // A focal point outside of the circle moves to the circle.
            GradientKind::Radial { cx, cy, r, fx, fy } => {
                let (dx, dy) = (fx - cx, fy - cy);
                let d = (dx * dx + dy * dy).sqrt();
                let k = if d > r * 0.999 { r * 0.999 / d } else { 1.0 };
                GradientKind::Radial { cx, cy, r, fx: cx + dx * k, fy: cy + dy * k }
            }
            linear => linear,
        };
        Gradient { inverse, kind, spread, table }
    }

    /// A gradient with the colors between the stops in linear light (`color-interpolation: linearRGB`).
    pub fn in_linear_rgb(kind: GradientKind, spread: Spread, stops: &[(f32, [f32; 4])], inverse: Tf) -> Gradient {
        use crate::css::color::{linear_to_srgb, srgb_to_linear};
        let of = |c: [f32; 4], f: fn(f64) -> f64| [f(c[0] as f64) as f32, f(c[1] as f64) as f32, f(c[2] as f64) as f32, c[3]];
        let stops: Vec<(f32, [f32; 4])> = stops.iter().map(|(at, c)| (*at, of(*c, srgb_to_linear))).collect();
        let mut gradient = Gradient::new(kind, spread, &stops, inverse);
        for c in gradient.table.iter_mut().filter(|c| c[3] > 0.0) {
            let a = c[3];
            let [r, g, b, _] = of([c[0] / a, c[1] / a, c[2] / a, a], linear_to_srgb);
            *c = [r * a, g * a, b * a, a];
        }
        gradient
    }

    /// The color at a point in pixel coordinates, with premultiplied alpha.
    pub fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (gx, gy) = self.inverse.apply(x, y);
        let t = match self.kind {
            GradientKind::Linear { x1, y1, x2, y2 } => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                ((gx - x1) * dx + (gy - y1) * dy) / (dx * dx + dy * dy)
            }
            GradientKind::Radial { cx, cy, r, fx, fy } => {
                // The ray from the focal point through the point meets the circle at the distance 1 / t.
                let (dx, dy) = (gx - fx, gy - fy);
                let (ox, oy) = (fx - cx, fy - cy);
                let a = dx * dx + dy * dy;
                let b = 2.0 * (ox * dx + oy * dy);
                let c = ox * ox + oy * oy - r * r;
                if a == 0.0 {
                    0.0
                } else {
                    2.0 * a / (-b + (b * b - 4.0 * a * c).max(0.0).sqrt())
                }
            }
            GradientKind::TwoCircles { x0, y0, r0, x1, y1, r1 } => {
                let (cdx, cdy, dr) = ((x1 - x0) as f64, (y1 - y0) as f64, (r1 - r0) as f64);
                let (pdx, pdy, r0) = ((gx - x0) as f64, (gy - y0) as f64, r0 as f64);
                // The radius at `t` is the distance to the center at `t`: a t^2 - 2 b t + c = 0.
                let a = cdx * cdx + cdy * cdy - dr * dr;
                let b = pdx * cdx + pdy * cdy + r0 * dr;
                let c = pdx * pdx + pdy * pdy - r0 * r0;
                let valid = |t: f64| t.is_finite() && r0 + t * dr >= 0.0;
                let t = if a == 0.0 {
                    Some(c / (2.0 * b)).filter(|t| b != 0.0 && valid(*t))
                } else {
                    let disc = b * b - a * c;
                    if disc < 0.0 {
                        None
                    } else {
                        let root = disc.sqrt();
                        let (t1, t2) = ((b + root) / a, (b - root) / a);
                        let (hi, lo) = (t1.max(t2), t1.min(t2));
                        Some(hi).filter(|t| valid(*t)).or(Some(lo).filter(|t| valid(*t)))
                    }
                };
                match t {
                    Some(t) => t as f32,
                    None => return [0.0; 4],
                }
            }
            GradientKind::Conic { cx, cy, angle } => {
                let turn = ((gy - cy).atan2(gx - cx) - angle) / std::f32::consts::TAU;
                // The last position is a little less than one turn: it does not wrap to the first color.
                (turn - turn.floor()).min(0.999_999)
            }
        };

        let t = match self.spread {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => t - t.floor(),
            Spread::Reflect => {
                let m = t.rem_euclid(2.0);
                if m > 1.0 {
                    2.0 - m
                } else {
                    m
                }
            }
        };
        self.table[((t * 255.0 + 0.5) as usize).min(255)]
    }
}

/// Pixels as a paint: the tile of a pattern, or an image.
#[derive(Clone, Debug)]
pub struct Texture {
    /// RGBA with premultiplied alpha.
    px: Vec<u8>,
    w: usize,
    h: usize,
    /// From pixel coordinates to the coordinates of the texture. The pixel `i` is between `i` and `i + 1`.
    inverse: Tf,
    repeat: bool,
}

impl Texture {
    /// `to_pixels` moves the coordinates of the texture to the pixels of the buffer. `None`: the texture has no
    /// pixel, or the transform has no inverse. An image that the drawing shows at less than one half of its size
    /// loses one half of its columns or rows first: each of them keeps its part of the color.
    pub fn new(mut px: Vec<u8>, mut w: usize, mut h: usize, mut to_pixels: Tf, repeat: bool) -> Option<Texture> {
        if w == 0 || h == 0 || px.len() != w * h * 4 {
            return None;
        }
        loop {
            let (kx, ky) = (to_pixels.a.hypot(to_pixels.b), to_pixels.c.hypot(to_pixels.d));
            let (nw, nh) = (if kx <= 0.5 { w.div_ceil(2) } else { w }, if ky <= 0.5 { h.div_ceil(2) } else { h });
            if repeat || (nw, nh) == (w, h) {
                break;
            }
            let (sx, sy) = (if nw < w { 2 } else { 1 }, if nh < h { 2 } else { 1 });
            let mut small = vec![0u8; nw * nh * 4];
            for y in 0..nh {
                let (y0, y1) = (y * sy, (y * sy + sy - 1).min(h - 1));
                for x in 0..nw {
                    let (x0, x1) = (x * sx, (x * sx + sx - 1).min(w - 1));
                    let at = [(y0 * w + x0) * 4, (y0 * w + x1) * 4, (y1 * w + x0) * 4, (y1 * w + x1) * 4];
                    for j in 0..4 {
                        let sum: u32 = at.iter().map(|i| px[i + j] as u32).sum();
                        small[(y * nw + x) * 4 + j] = ((sum + 2) / 4) as u8;
                    }
                }
            }
            to_pixels = to_pixels.then(&Tf::scale(w as f32 / nw as f32, h as f32 / nh as f32));
            (px, w, h) = (small, nw, nh);
        }
        Some(Texture { px, w, h, inverse: to_pixels.invert()?, repeat })
    }

    /// The color at a point in pixel coordinates, with premultiplied alpha: a mix of the four pixels around it.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (u, v) = self.inverse.apply(x, y);
        if !(u.is_finite() && v.is_finite()) {
            return [0.0; 4];
        }
        let (w, h) = (self.w as f32, self.h as f32);
        let (u, v) = if self.repeat { (u.rem_euclid(w), v.rem_euclid(h)) } else { (u.clamp(0.0, w), v.clamp(0.0, h)) };
        let (fu, fv) = (u - 0.5, v - 0.5);
        let (iu, iv) = (fu.floor(), fv.floor());
        let (mut tu, mut tv) = (fu - iu, fv - iv);
        // The error of the numbers must not make a sharp tile soft.
        for t in [&mut tu, &mut tv] {
            if *t < 0.004 {
                *t = 0.0;
            } else if *t > 0.996 {
                *t = 1.0;
            }
        }
        let place = |i: f32, n: usize| {
            let i = i as i64;
            (if self.repeat { i.rem_euclid(n as i64) } else { i.clamp(0, n as i64 - 1) }) as usize
        };
        let (x0, x1, y0, y1) = (place(iu, self.w), place(iu + 1.0, self.w), place(iv, self.h), place(iv + 1.0, self.h));
        let mut out = [0.0f32; 4];
        for (x, y, k) in [(x0, y0, (1.0 - tu) * (1.0 - tv)), (x1, y0, tu * (1.0 - tv)), (x0, y1, (1.0 - tu) * tv), (x1, y1, tu * tv)] {
            if k > 0.0 {
                let p = &self.px[(y * self.w + x) * 4..][..4];
                for j in 0..4 {
                    out[j] += p[j] as f32 * k;
                }
            }
        }
        out.map(|c| c / 255.0)
    }
}

/// What fills a shape.
#[derive(Clone, Debug)]
pub enum Paint {
    /// Red, green, blue, and alpha from 0 to 1. The alpha is not premultiplied.
    Solid([f32; 4]),
    Gradient(Box<Gradient>),
    Texture(Box<Texture>),
}

/// The rectangle of the pixels that changed. It is empty if `x1` is not more than `x0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Dirty {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Dirty {
    fn add(&mut self, x0: usize, y0: usize, x1: usize, y1: usize) {
        if self.x1 <= self.x0 {
            *self = Dirty { x0, y0, x1, y1 };
        } else {
            *self = Dirty { x0: self.x0.min(x0), y0: self.y0.min(y0), x1: self.x1.max(x1), y1: self.y1.max(y1) };
        }
    }
}

/// A buffer of pixels: 8-bit RGBA with premultiplied alpha, transparent at the start.
pub struct Layer {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    dirty: Dirty,
}

fn blend(p: &mut [u8], src: &[f32; 4], k: f32) {
    let keep = 1.0 - src[3] * k;
    for j in 0..4 {
        p[j] = (src[j] * k * 255.0 + p[j] as f32 * keep + 0.5) as u8;
    }
}

impl Layer {
    pub fn new(w: usize, h: usize) -> Layer {
        // The system gives the zero pages of a large buffer only when the layer writes to them.
        Layer { w, h, px: vec![0; w * h * 4], dirty: Dirty::default() }
    }

    /// Fills a shape with a paint. The steps of `work` count the sides and the pixels.
    pub fn fill(&mut self, edges: &mut Vec<Edge>, even_odd: bool, paint: &Paint, opacity: f32, work: &mut u64) {
        self.fill_edges(edges, even_odd, false, paint, opacity, work);
    }

    /// Fills a shape. The sides of a crisp shape are not soft.
    pub fn fill_edges(&mut self, edges: &mut Vec<Edge>, even_odd: bool, crisp: bool, paint: &Paint, opacity: f32, work: &mut u64) {
        let (w, h) = (self.w, self.h);
        let (px, dirty) = (&mut self.px, &mut self.dirty);
        let mut pixels = 0;
        scan(edges, even_odd, crisp, w, h, work, &mut |y, x0, cov| {
            pixels += cov.len() as u64;
            dirty.add(x0, y, x0 + cov.len(), y + 1);
            let row = &mut px[(y * w + x0) * 4..(y * w + x0 + cov.len()) * 4];
            match paint {
                Paint::Solid(c) => {
                    let a = c[3] * opacity;
                    let src = [c[0] * a, c[1] * a, c[2] * a, a];
                    for (p, &k) in row.as_chunks_mut::<4>().0.iter_mut().zip(cov) {
                        if k > 0.0 {
                            blend(p, &src, k);
                        }
                    }
                }
                Paint::Gradient(g) => {
                    for (i, (p, &k)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cov).enumerate() {
                        if k > 0.0 {
                            blend(p, &g.at((x0 + i) as f32 + 0.5, y as f32 + 0.5), k * opacity);
                        }
                    }
                }
                Paint::Texture(t) => {
                    for (i, (p, &k)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cov).enumerate() {
                        if k > 0.0 {
                            blend(p, &t.at((x0 + i) as f32 + 0.5, y as f32 + 0.5), k * opacity);
                        }
                    }
                }
            }
        });
        *work = work.saturating_sub(if matches!(paint, Paint::Solid(_)) { pixels / 2 } else { pixels * 2 });
    }

    /// Draws a layer of the same size on top of this layer. The mask and the opacity make the top layer weaker.
    /// `mode` is a blend mode.
    pub fn composite(&mut self, top: &Layer, opacity: f32, mask: Option<&Mask>, mode: Option<Op>, work: &mut u64) {
        let d = top.dirty;
        if d.x1 <= d.x0 || top.w != self.w || top.h != self.h {
            return;
        }
        let cost = if mode.is_some() { 8 } else { 1 };
        *work = work.saturating_sub((cost * (d.x1 - d.x0) * (d.y1 - d.y0)) as u64);
        for y in d.y0..d.y1 {
            for x in d.x0..d.x1 {
                let i = y * self.w + x;
                let s = &top.px[i * 4..i * 4 + 4];
                if s[3] == 0 {
                    continue;
                }
                let k = opacity * mask.map_or(1.0, |m| m.a[i] as f32 / 255.0);
                if k > 0.0 {
                    let src = [s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0, s[3] as f32 / 255.0];
                    let p = &mut self.px[i * 4..i * 4 + 4];
                    match mode {
                        None => blend(p, &src, k),
                        Some(mode) => {
                            let below = std::array::from_fn(|j| p[j] as f32 / 255.0);
                            let c = compose(mode, src.map(|v| v * k), below);
                            for j in 0..4 {
                                p[j] = (c[j] * 255.0 + 0.5) as u8;
                            }
                        }
                    }
                }
            }
        }
        self.dirty.add(d.x0, d.y0, d.x1, d.y1);
    }

    /// Draws a buffer of `w` by `h` pixels with premultiplied alpha on top of this layer, with its corner at a pixel.
    pub fn place(&mut self, px: &[u8], w: usize, h: usize, x: i64, y: i64, work: &mut u64) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = (x.saturating_add(w as i64).min(self.w as i64), y.saturating_add(h as i64).min(self.h as i64));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        *work = work.saturating_sub(((x1 - x0) * (y1 - y0)) as u64);
        let n = (x1 - x0) as usize * 4;
        for row in y0..y1 {
            let from = &px[((row - y) as usize * w + (x0 - x) as usize) * 4..][..n];
            let to = &mut self.px[(row as usize * self.w + x0 as usize) * 4..][..n];
            for (p, s) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                if s[3] > 0 {
                    blend(p, &s.map(|v| v as f32 / 255.0), 1.0);
                }
            }
        }
        self.dirty.add(x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    }

    /// The pixels as RGBA without premultiplied alpha.
    pub fn into_rgba(mut self) -> Vec<u8> {
        let d = self.dirty;
        for y in d.y0..d.y1 {
            for p in self.px[(y * self.w + d.x0) * 4..(y * self.w + d.x1) * 4].as_chunks_mut::<4>().0 {
                let a = p[3] as u32;
                if a != 0 && a != 255 {
                    for c in &mut p[..3] {
                        *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
        }
        self.px
    }
}

/// One value for each pixel: how much of a layer shows through (0 to 255). It is 0 at the start.
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub a: Vec<u8>,
}

impl Mask {
    pub fn new(w: usize, h: usize) -> Mask {
        Mask { w, h, a: vec![0; w * h] }
    }

    /// Adds a shape to the mask: the result is the union.
    pub fn add(&mut self, edges: &mut Vec<Edge>, even_odd: bool, work: &mut u64) {
        let (w, h) = (self.w, self.h);
        let a = &mut self.a;
        let mut pixels = 0;
        scan(edges, even_odd, false, w, h, work, &mut |y, x0, cov| {
            pixels += cov.len() as u64;
            for (m, &k) in a[y * w + x0..].iter_mut().zip(cov) {
                *m += ((255 - *m) as f32 * k + 0.5) as u8;
            }
        });
        *work = work.saturating_sub(pixels / 2);
    }

    /// Keeps only the part that is in the two masks.
    pub fn intersect(&mut self, other: &Mask) {
        for (m, o) in self.a.iter_mut().zip(&other.a) {
            *m = ((*m as u32 * *o as u32 + 127) / 255) as u8;
        }
    }

    /// The mask of the `mask` element: the luminance of each pixel of a layer, multiplied by its alpha. With
    /// `alpha`, only the alpha.
    pub fn of_layer(layer: &Layer, alpha: bool) -> Mask {
        let mut mask = Mask::new(layer.w, layer.h);
        let d = layer.dirty;
        for y in d.y0..d.y1 {
            for x in d.x0..d.x1 {
                let i = y * layer.w + x;
                let p = &layer.px[i * 4..i * 4 + 4];
                if alpha {
                    mask.a[i] = p[3];
                    continue;
                }
                // The colors have premultiplied alpha, so the sum has the alpha in it.
                mask.a[i] = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32 + 0.5).min(255.0) as u8;
            }
        }
        mask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Paint = Paint::Solid([1.0, 0.0, 0.0, 1.0]);

    fn fill(w: usize, h: usize, polygons: &[&[(f32, f32)]], even_odd: bool, paint: &Paint) -> Layer {
        let mut layer = Layer::new(w, h);
        let mut edges = Vec::new();
        for p in polygons {
            add_polygon(&mut edges, p, &Tf::IDENTITY);
        }
        layer.fill(&mut edges, even_odd, paint, 1.0, &mut { u64::MAX });
        layer
    }

    fn px(layer: &Layer, x: usize, y: usize) -> [u8; 4] {
        let i = (y * layer.w + x) * 4;
        [layer.px[i], layer.px[i + 1], layer.px[i + 2], layer.px[i + 3]]
    }

    fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> [(f32, f32); 4] {
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }

    #[test]
    fn a_rectangle_on_the_pixel_grid_is_exact() {
        let layer = fill(4, 4, &[&square(1.0, 1.0, 3.0, 3.0)], false, &RED);
        for y in 0..4 {
            for x in 0..4 {
                let inside = (1..3).contains(&x) && (1..3).contains(&y);
                assert_eq!(px(&layer, x, y), if inside { [255, 0, 0, 255] } else { [0, 0, 0, 0] }, "{x} {y}");
            }
        }
    }

    #[test]
    fn the_coverage_of_a_side_is_its_part_of_the_pixel() {
        // The sides are at the half of a pixel: the coverage is one half at a side and one quarter at a corner.
        let layer = fill(4, 4, &[&square(0.5, 0.5, 2.5, 2.5)], false, &RED);
        assert_eq!(px(&layer, 1, 1), [255, 0, 0, 255]);
        assert_eq!(px(&layer, 0, 1), [128, 0, 0, 128]);
        assert_eq!(px(&layer, 1, 0), [128, 0, 0, 128]);
        assert_eq!(px(&layer, 2, 2), [64, 0, 0, 64]);
        assert_eq!(px(&layer, 3, 3), [0, 0, 0, 0]);
        // A vertical side at one quarter of a pixel.
        let layer = fill(2, 1, &[&square(0.25, 0.0, 2.0, 1.0)], false, &RED);
        assert_eq!(px(&layer, 0, 0)[3], 191);
        // A diagonal: the triangle covers one half of the pixel on the diagonal.
        let layer = fill(2, 2, &[&[(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)]], false, &RED);
        assert_eq!(px(&layer, 0, 0)[3], 255);
        assert!((px(&layer, 1, 0)[3] as i32 - 128).abs() <= 1 && (px(&layer, 0, 1)[3] as i32 - 128).abs() <= 1);
        assert_eq!(px(&layer, 1, 1)[3], 0);
    }

    #[test]
    fn fill_rules() {
        // Two squares with the same direction, one in the other.
        let (outer, inner) = (square(0.0, 0.0, 6.0, 6.0), square(2.0, 2.0, 4.0, 4.0));
        let layer = fill(6, 6, &[&outer, &inner], false, &RED);
        assert_eq!(px(&layer, 3, 3)[3], 255);
        let layer = fill(6, 6, &[&outer, &inner], true, &RED);
        assert_eq!(px(&layer, 3, 3)[3], 0);
        assert_eq!(px(&layer, 1, 1)[3], 255);
        // The inner square in the other direction is a hole with the two rules.
        let mut hole = inner;
        hole.reverse();
        let layer = fill(6, 6, &[&outer, &hole], false, &RED);
        assert_eq!(px(&layer, 3, 3)[3], 0);
        assert_eq!(px(&layer, 5, 5)[3], 255);
    }

    #[test]
    fn shapes_outside_of_the_buffer_are_clipped() {
        let layer = fill(3, 3, &[&square(-5.0, -5.0, 1.5, 100.0)], false, &RED);
        assert_eq!(px(&layer, 0, 0)[3], 255);
        assert_eq!(px(&layer, 1, 2)[3], 128);
        assert_eq!(px(&layer, 2, 1)[3], 0);
        let layer = fill(3, 3, &[&square(10.0, 10.0, 20.0, 20.0), &square(f32::NAN, 0.0, 1.0, 1.0)], false, &RED);
        assert!(layer.px.iter().all(|b| *b == 0));
        // The work limit stops the scan.
        let mut layer = Layer::new(100, 100);
        let mut edges = Vec::new();
        add_polygon(&mut edges, &square(0.0, 0.0, 100.0, 100.0), &Tf::IDENTITY);
        layer.fill(&mut edges, false, &RED, 1.0, &mut 64);
        assert_eq!(px(&layer, 50, 0)[3], 255);
        assert_eq!(px(&layer, 50, 99)[3], 0);
    }

    #[test]
    fn colors_blend_with_premultiplied_alpha() {
        let mut layer = fill(1, 1, &[&square(0.0, 0.0, 1.0, 1.0)], false, &RED);
        let mut edges = Vec::new();
        add_polygon(&mut edges, &square(0.0, 0.0, 1.0, 1.0), &Tf::IDENTITY);
        layer.fill(&mut edges, false, &Paint::Solid([0.0, 0.0, 1.0, 0.5]), 1.0, &mut { u64::MAX });
        assert_eq!(px(&layer, 0, 0), [128, 0, 128, 255]);
        // A transparent layer under a color with alpha: the result has the color without the alpha in it.
        let layer = fill(1, 1, &[&square(0.0, 0.0, 1.0, 1.0)], false, &Paint::Solid([0.0, 1.0, 0.0, 0.5]));
        assert_eq!(px(&layer, 0, 0), [0, 128, 0, 128]);
        assert_eq!(layer.into_rgba(), [0, 255, 0, 128]);
    }

    #[test]
    fn a_layer_goes_on_a_layer_with_opacity_and_a_mask() {
        let top = fill(2, 1, &[&square(0.0, 0.0, 2.0, 1.0)], false, &RED);
        let mut base = Layer::new(2, 1);
        let mut mask = Mask::new(2, 1);
        let mut edges = Vec::new();
        add_polygon(&mut edges, &square(0.0, 0.0, 1.0, 1.0), &Tf::IDENTITY);
        mask.add(&mut edges, false, &mut { u64::MAX });
        assert_eq!(mask.a, [255, 0]);
        base.composite(&top, 0.5, Some(&mask), None, &mut 1000);
        assert_eq!(px(&base, 0, 0), [128, 0, 0, 128]);
        assert_eq!(px(&base, 1, 0), [0, 0, 0, 0]);
        // The union of two shapes, and the luminance of a white layer.
        add_polygon(&mut edges, &square(0.5, 0.0, 2.0, 1.0), &Tf::IDENTITY);
        mask.add(&mut edges, false, &mut { u64::MAX });
        assert_eq!(mask.a, [255, 255]);
        let white = fill(2, 1, &[&square(1.0, 0.0, 2.0, 1.0)], false, &Paint::Solid([1.0, 1.0, 1.0, 1.0]));
        let luminance = Mask::of_layer(&white, false);
        assert_eq!(luminance.a, [0, 255]);
        mask.intersect(&luminance);
        assert_eq!(mask.a, [0, 255]);
    }

    #[test]
    fn gradients() {
        let stops = [(0.0, [1.0, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])];
        let linear = GradientKind::Linear { x1: 0.0, y1: 0.0, x2: 10.0, y2: 0.0 };
        let paint = Paint::Gradient(Box::new(Gradient::new(linear, Spread::Pad, &stops, Tf::IDENTITY)));
        let layer = fill(30, 1, &[&square(0.0, 0.0, 30.0, 1.0)], false, &paint);
        // The center of the pixel 0 is at 0.05 of the line, and the center of the pixel 5 is at 0.55.
        assert_eq!(px(&layer, 0, 0), [242, 0, 13, 255]);
        assert_eq!(px(&layer, 5, 0), [115, 0, 140, 255]);
        // After the last stop the color is the last color.
        assert_eq!(px(&layer, 20, 0), [0, 0, 255, 255]);
        // `repeat` starts again, and `reflect` goes back.
        let paint = Paint::Gradient(Box::new(Gradient::new(linear, Spread::Repeat, &stops, Tf::IDENTITY)));
        let layer = fill(30, 1, &[&square(0.0, 0.0, 30.0, 1.0)], false, &paint);
        assert_eq!(px(&layer, 10, 0), [242, 0, 13, 255]);
        let paint = Paint::Gradient(Box::new(Gradient::new(linear, Spread::Reflect, &stops, Tf::IDENTITY)));
        let layer = fill(30, 1, &[&square(0.0, 0.0, 30.0, 1.0)], false, &paint);
        assert_eq!(px(&layer, 19, 0), [242, 0, 13, 255]);
        // A radial gradient: the color depends on the distance from the center.
        let radial = GradientKind::Radial { cx: 5.0, cy: 5.0, r: 5.0, fx: 5.0, fy: 5.0 };
        let paint = Paint::Gradient(Box::new(Gradient::new(radial, Spread::Pad, &stops, Tf::IDENTITY)));
        let layer = fill(10, 10, &[&square(0.0, 0.0, 10.0, 10.0)], false, &paint);
        assert!(px(&layer, 5, 5)[0] > 200 && px(&layer, 0, 0)[2] == 255);
        assert_eq!(px(&layer, 2, 5), px(&layer, 7, 4));
        // A stop in the middle, and two stops at the same offset: the color changes at once.
        let hard = [(0.0, [1.0, 0.0, 0.0, 1.0]), (0.5, [1.0, 0.0, 0.0, 1.0]), (0.5, [0.0, 0.0, 1.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])];
        let paint = Paint::Gradient(Box::new(Gradient::new(linear, Spread::Pad, &hard, Tf::IDENTITY)));
        let layer = fill(10, 1, &[&square(0.0, 0.0, 10.0, 1.0)], false, &paint);
        assert_eq!(px(&layer, 4, 0), [255, 0, 0, 255]);
        assert_eq!(px(&layer, 5, 0), [0, 0, 255, 255]);
    }
}
