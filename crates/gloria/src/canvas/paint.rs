//! The pixels of a canvas: the sources of color, the compositing operators, the shadow, and the clip.
//!
//! The rasterizer of `crate::svg::raster` gives the coverage of each pixel of a shape. This file puts a color on
//! each covered pixel. The bitmap has 8-bit RGBA pixels without premultiplied alpha, so `putImageData` and
//! `getImageData` give back each pixel exactly. The arithmetic of one pixel uses premultiplied alpha.

use crate::svg::raster::{add_polygon, scan, Edge, Gradient};
use crate::svg::Tf;

/// The largest number of values of the buffer of one shadow.
pub const MAX_SHADOW_CELLS: usize = 32 * 1024 * 1024;
/// The largest margin of the buffer of a shadow in pixels. The blur of a point does not go farther.
const MAX_SHADOW_MARGIN: usize = 1024;

/// A value of `globalCompositeOperation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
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
}

const OPS: [(&str, Op); 26] = [
    ("source-over", Op::SourceOver),
    ("source-in", Op::SourceIn),
    ("source-out", Op::SourceOut),
    ("source-atop", Op::SourceAtop),
    ("destination-over", Op::DestinationOver),
    ("destination-in", Op::DestinationIn),
    ("destination-out", Op::DestinationOut),
    ("destination-atop", Op::DestinationAtop),
    ("lighter", Op::Lighter),
    ("copy", Op::Copy),
    ("xor", Op::Xor),
    ("multiply", Op::Multiply),
    ("screen", Op::Screen),
    ("overlay", Op::Overlay),
    ("darken", Op::Darken),
    ("lighten", Op::Lighten),
    ("color-dodge", Op::ColorDodge),
    ("color-burn", Op::ColorBurn),
    ("hard-light", Op::HardLight),
    ("soft-light", Op::SoftLight),
    ("difference", Op::Difference),
    ("exclusion", Op::Exclusion),
    ("hue", Op::Hue),
    ("saturation", Op::Saturation),
    ("color", Op::Color),
    ("luminosity", Op::Luminosity),
];

impl Op {
    pub fn parse(name: &str) -> Option<Op> {
        OPS.iter().find(|o| o.0 == name).map(|o| o.1)
    }

    pub fn name(self) -> &'static str {
        OPS.iter().find(|o| o.1 == self).map_or("source-over", |o| o.0)
    }

    /// True if the operator changes a pixel that the source does not cover. A draw with such an operator
    /// changes each pixel of the clipping region.
    fn unbounded(self) -> bool {
        matches!(self, Op::SourceIn | Op::SourceOut | Op::DestinationIn | Op::DestinationAtop | Op::Copy)
    }

    /// True for a blend mode: an operator that is not a Porter-Duff operator.
    pub(crate) fn blends(self) -> bool {
        self as u8 >= Op::Multiply as u8
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 {
        for v in &mut c {
            *v = l + (*v - l) * l / (l - n);
        }
    }
    if x > 1.0 {
        for v in &mut c {
            *v = l + (*v - l) * (1.0 - l) / (x - l);
        }
    }
    c
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if x > n {
        [(c[0] - n) * s / (x - n), (c[1] - n) * s / (x - n), (c[2] - n) * s / (x - n)]
    } else {
        [0.0; 3]
    }
}

/// The blend function of a separable blend mode for one channel (Compositing and Blending Level 1, section 10.1).
/// `cb` is the backdrop and `cs` is the source, without premultiplied alpha.
fn blend_channel(op: Op, cb: f32, cs: f32) -> f32 {
    let screen = |a: f32, b: f32| a + b - a * b;
    let hard_light = |cb: f32, cs: f32| if cs <= 0.5 { cb * 2.0 * cs } else { screen(cb, 2.0 * cs - 1.0) };
    match op {
        Op::Multiply => cb * cs,
        Op::Screen => screen(cb, cs),
        Op::Overlay => hard_light(cs, cb),
        Op::Darken => cb.min(cs),
        Op::Lighten => cb.max(cs),
        Op::ColorDodge => {
            if cb == 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        Op::ColorBurn => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        Op::HardLight => hard_light(cb, cs),
        Op::SoftLight => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        Op::Difference => (cb - cs).abs(),
        Op::Exclusion => cb + cs - 2.0 * cb * cs,
        _ => cs,
    }
}

/// The result of one compositing operator for one pixel. `s` is the source and `d` is the destination. The two
/// colors and the result have premultiplied alpha.
pub fn compose(op: Op, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    let (sa, da) = (s[3], d[3]);
    // The Porter-Duff operators: the result is `fa * s + fb * d`.
    let (fa, fb) = match op {
        Op::SourceOver => (1.0, 1.0 - sa),
        Op::SourceIn => (da, 0.0),
        Op::SourceOut => (1.0 - da, 0.0),
        Op::SourceAtop => (da, 1.0 - sa),
        Op::DestinationOver => (1.0 - da, 1.0),
        Op::DestinationIn => (0.0, sa),
        Op::DestinationOut => (0.0, 1.0 - sa),
        Op::DestinationAtop => (1.0 - da, sa),
        Op::Copy => (1.0, 0.0),
        Op::Xor => (1.0 - da, 1.0 - sa),
        Op::Lighter => return std::array::from_fn(|j| (s[j] + d[j]).min(1.0)),
        _ => {
            // A blend mode: the source over the destination, and the part where the two are has the blend function.
            let unmul = |c: [f32; 4]| if c[3] > 0.0 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [0.0; 3] };
            let (cs, cb) = (unmul(s), unmul(d));
            let b = match op {
                Op::Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
                Op::Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
                Op::Color => set_lum(cs, lum(cb)),
                Op::Luminosity => set_lum(cb, lum(cs)),
                _ => std::array::from_fn(|j| blend_channel(op, cb[j], cs[j])),
            };
            let both = sa * da;
            return [
                s[0] * (1.0 - da) + d[0] * (1.0 - sa) + both * b[0],
                s[1] * (1.0 - da) + d[1] * (1.0 - sa) + both * b[1],
                s[2] * (1.0 - da) + d[2] * (1.0 - sa) + both * b[2],
                sa + da - both,
            ];
        }
    };
    std::array::from_fn(|j| fa * s[j] + fb * d[j])
}

/// The color of a pixel of the bitmap with premultiplied alpha.
#[inline]
fn load(p: &[u8]) -> [f32; 4] {
    let a = p[3] as f32 / 255.0;
    [p[0] as f32 / 255.0 * a, p[1] as f32 / 255.0 * a, p[2] as f32 / 255.0 * a, a]
}

#[inline]
fn store(p: &mut [u8], c: [f32; 4]) {
    let a = (c[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    if a == 0 {
        p[..4].fill(0);
        return;
    }
    let k = 255.0 / c[3];
    for j in 0..3 {
        p[j] = (c[j] * k + 0.5).clamp(0.0, 255.0) as u8;
    }
    p[3] = a;
}

/// Puts a source color on one pixel. `s` has premultiplied alpha. `m` is the part of the pixel that the clipping
/// region has (0 to 1).
#[inline]
fn blend(p: &mut [u8], s: [f32; 4], op: Op, m: f32) {
    if m <= 0.0 {
        return;
    }
    if op == Op::SourceOver {
        if s[3] <= 0.0 {
            return;
        }
        if m >= 1.0 && s[3] >= 0.9999 {
            // An opaque source replaces the pixel: the bytes of the color go into the bitmap without a change.
            for j in 0..3 {
                p[j] = (s[j] * 255.0 + 0.5).min(255.0) as u8;
            }
            p[3] = 255;
            return;
        }
    }
    let d = load(p);
    let mut r = compose(op, s, d);
    if m < 1.0 {
        for j in 0..4 {
            r[j] = d[j] + (r[j] - d[j]) * m;
        }
    }
    store(p, r);
}

/// The work of the draws of a context. The unit is the time of about one nanosecond on the machine of the
/// measurement (docs/browser-design.md, section 6, "Canvas", "The work of a draw"). The bindings change the work
/// into steps of the task, so the step budget of a task stops a script that only draws.
pub struct Work {
    /// The work that the task can still do. A draw stops when it needs more.
    left: u64,
    /// The work that the task did not get as steps yet.
    spent: u64,
    /// True after a draw stopped because it needed more work than `left`.
    over: bool,
}

/// The units of work for one step of the interpreter.
pub const WORK_PER_STEP: u64 = 5;
/// The work for one side of a shape on one line of the rasterizer.
pub const SCAN_WORK: u64 = 16;
/// The work for one pixel that a draw changes with one color and the operator `source-over`.
pub const PIXEL_WORK: u64 = 8;
/// The work for one value of one pass of the blur of a shadow.
pub const BLUR_WORK: u64 = 4;
/// The work for one pixel of the mask of a clipping region.
pub const MASK_WORK: u64 = 2;
/// The number of bytes that a copy moves for one unit of work.
pub const COPY_BYTES: u64 = 16;
/// The work for one point of the lines of a path.
pub const POINT_WORK: u64 = 8;
/// The work for one point of the lines of a stroke with dashes.
pub const DASH_POINT_WORK: u64 = 32;
/// The work for one byte of the pixels of a PNG file.
pub const ENCODE_WORK: u64 = 3;

impl Default for Work {
    fn default() -> Work {
        Work { left: u64::MAX, spent: 0, over: false }
    }
}

impl Work {
    /// Sets the work that the task can still do. The work that the task did not get as steps yet counts.
    pub fn set_left(&mut self, left: u64) {
        self.left = left.saturating_sub(self.spent);
    }

    /// Counts `n` units. False: the task has less work left, and the caller does not do the work.
    pub fn take(&mut self, n: u64) -> bool {
        self.spent = self.spent.saturating_add(n);
        crate::work::items(n.min(self.left));
        if n > self.left {
            (self.left, self.over) = (0, true);
            return false;
        }
        self.left -= n;
        true
    }

    /// Counts the work of a copy of `bytes` bytes. The copy is fast, so the caller does it in each case.
    pub fn copy(&mut self, bytes: usize) {
        self.take(bytes as u64 / COPY_BYTES);
    }

    /// The steps of the work since the last call, and true if a draw stopped. The part of a step stays.
    pub fn settle(&mut self) -> (u64, bool) {
        let steps = self.spent / WORK_PER_STEP;
        self.spent %= WORK_PER_STEP;
        (steps, std::mem::take(&mut self.over))
    }
}

/// Runs the rasterizer for a draw. `lines` is the number of steps of the rasterizer that the draw can still do
/// (`MAX_WORK`). `cost` is the work for each pixel that `row` gets. When the task has no work left, the
/// rasterizer stops, and `row` gets no more pixels.
#[allow(clippy::too_many_arguments)]
fn metered_scan(edges: &mut Vec<Edge>, even_odd: bool, w: usize, h: usize, work: &mut Work, lines: &mut u64, cost: u64, row: &mut dyn FnMut(usize, usize, &[f32])) {
    // The rasterizer makes two buffers with one value for each pixel of a row.
    work.copy(w * 8);
    let allowed = (*lines).min(work.left / SCAN_WORK);
    let most_pixels = work.left / cost.max(1);
    let (mut rest, mut pixels) = (allowed, 0u64);
    scan(edges, even_odd, false, w, h, &mut rest, &mut |y, x0, cov| {
        if pixels <= most_pixels {
            pixels += cov.len() as u64;
            row(y, x0, cov);
        }
    });
    let used = allowed - rest;
    *lines -= used;
    work.take(used.saturating_mul(SCAN_WORK).saturating_add(pixels.saturating_mul(cost)));
    // The rasterizer stopped at the work of the task, not at the limit of one draw.
    if (rest == 0 && *lines > 0) || pixels > most_pixels {
        (work.left, work.over) = (0, true);
    }
}

/// The pixels of an image as a source of color: `drawImage` and a pattern.
#[derive(Clone)]
pub struct ImageSource<'a> {
    /// RGBA without premultiplied alpha, `w` by `h` pixels.
    pub px: &'a [u8],
    pub w: usize,
    pub h: usize,
    /// From the coordinates of the bitmap of the canvas to the coordinates of the image. The pixel `i` of the
    /// image is between `i` and `i + 1`.
    pub inverse: Tf,
    pub repeat_x: bool,
    pub repeat_y: bool,
    /// The source rectangle of `drawImage` (x0, y0, x1, y1): no color comes from a pixel outside of it.
    pub bounds: Option<[f32; 4]>,
    /// True for a filter that mixes the four pixels around a point. False for the nearest pixel.
    pub smooth: bool,
}

impl ImageSource<'_> {
    #[inline]
    fn texel(&self, x: usize, y: usize) -> [f32; 4] {
        let i = (y * self.w + x) * 4;
        load(&self.px[i..i + 4])
    }

    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (mut u, mut v) = self.inverse.apply(x, y);
        if !(u.is_finite() && v.is_finite()) || self.w == 0 || self.h == 0 {
            return [0.0; 4];
        }
        let (w, h) = (self.w as f32, self.h as f32);
        // The range of the pixels that give color on each axis.
        let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, w, h);
        if let Some(b) = self.bounds {
            (x0, y0, x1, y1) = (b[0].max(0.0), b[1].max(0.0), b[2].min(w), b[3].min(h));
            u = u.clamp(x0, x1);
            v = v.clamp(y0, y1);
        } else {
            if self.repeat_x {
                u = u.rem_euclid(w);
            } else if u < 0.0 || u >= w {
                return [0.0; 4];
            }
            if self.repeat_y {
                v = v.rem_euclid(h);
            } else if v < 0.0 || v >= h {
                return [0.0; 4];
            }
        }
        let (lo_x, hi_x) = (x0.floor() as i64, ((x1.ceil() as i64) - 1).max(x0.floor() as i64));
        let (lo_y, hi_y) = (y0.floor() as i64, ((y1.ceil() as i64) - 1).max(y0.floor() as i64));
        let pick = |i: i64, lo: i64, hi: i64, n: usize, repeat: bool| -> usize {
            if repeat && self.bounds.is_none() {
                i.rem_euclid(n as i64) as usize
            } else {
                i.clamp(lo, hi).clamp(0, n as i64 - 1) as usize
            }
        };
        if !self.smooth {
            return self.texel(pick(u.floor() as i64, lo_x, hi_x, self.w, self.repeat_x), pick(v.floor() as i64, lo_y, hi_y, self.h, self.repeat_y));
        }
        let (fu, fv) = (u - 0.5, v - 0.5);
        let (iu, iv) = (fu.floor(), fv.floor());
        let (tu, tv) = (fu - iu, fv - iv);
        let xa = pick(iu as i64, lo_x, hi_x, self.w, self.repeat_x);
        let ya = pick(iv as i64, lo_y, hi_y, self.h, self.repeat_y);
        if tu == 0.0 && tv == 0.0 {
            return self.texel(xa, ya);
        }
        let xb = pick(iu as i64 + 1, lo_x, hi_x, self.w, self.repeat_x);
        let yb = pick(iv as i64 + 1, lo_y, hi_y, self.h, self.repeat_y);
        let (a, b, c, d) = (self.texel(xa, ya), self.texel(xb, ya), self.texel(xa, yb), self.texel(xb, yb));
        std::array::from_fn(|j| (a[j] * (1.0 - tu) + b[j] * tu) * (1.0 - tv) + (c[j] * (1.0 - tu) + d[j] * tu) * tv)
    }
}

/// What gives a shape its color.
#[derive(Clone)]
pub enum Source<'a> {
    /// One color with premultiplied alpha.
    Solid([f32; 4]),
    Gradient(Box<Gradient>),
    Image(Box<ImageSource<'a>>),
}

impl Source<'_> {
    /// The work for one pixel that a draw changes with this source and this operator.
    fn pixel_work(&self, op: Op) -> u64 {
        let source = match self {
            Source::Solid(_) => 0,
            Source::Gradient(_) => 8,
            Source::Image(i) => {
                if i.smooth {
                    20
                } else {
                    10
                }
            }
        };
        PIXEL_WORK + source + if op.blends() { 10 } else { 0 }
    }

    /// The color at a point of the bitmap, with premultiplied alpha.
    #[inline]
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        match self {
            Source::Solid(c) => *c,
            Source::Gradient(g) => g.at(x, y),
            Source::Image(i) => i.at(x, y),
        }
    }
}

/// A shape: polygons in their own coordinates, the transform to the coordinates of the bitmap, and the fill rule.
pub struct Shape {
    pub polygons: Vec<Vec<(f32, f32)>>,
    pub tf: Tf,
    pub even_odd: bool,
}

impl Shape {
    /// The sides of the shape, moved by an offset in pixels.
    fn edges(&self, dx: f32, dy: f32) -> Vec<Edge> {
        let tf = Tf::translate(dx, dy).then(&self.tf);
        let mut edges = Vec::new();
        for p in &self.polygons {
            add_polygon(&mut edges, p, &tf);
        }
        edges
    }

    /// The box of the points of the shape in the coordinates of the bitmap. `None`: the shape has no point, or
    /// a point is not finite.
    pub(crate) fn bounds(&self) -> Option<[f32; 4]> {
        let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for &(x, y) in self.polygons.iter().flatten() {
            let (x, y) = self.tf.apply(x, y);
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        (b[0] <= b[2]).then_some(b)
    }
}

/// The shadow of a shape.
pub struct Shadow {
    /// The color with premultiplied alpha.
    pub color: [f32; 4],
    /// The value of `shadowBlur`: two times the standard deviation of the blur.
    pub blur: f32,
    pub dx: f32,
    pub dy: f32,
}

/// The bitmap that a draw changes, and the state that applies to each draw.
pub struct Target<'a> {
    pub w: usize,
    pub h: usize,
    pub px: &'a mut [u8],
    /// The clipping region: for each pixel, the part that is in the region (0 to 255).
    pub clip: Option<&'a [u8]>,
    pub op: Op,
    /// `globalAlpha`.
    pub alpha: f32,
    /// The place of the pixel (0, 0) of `px` in the coordinates of the shape and of the source: a buffer for a
    /// part of the bitmap. The shadow of `draw` needs (0, 0).
    pub origin: (i64, i64),
}

impl Target<'_> {
    #[inline]
    fn put(&mut self, i: usize, s: [f32; 4]) {
        let m = self.clip.map_or(1.0, |c| c[i] as f32 / 255.0);
        blend(&mut self.px[i * 4..i * 4 + 4], s, self.op, m);
    }
}

#[inline]
fn scale(c: [f32; 4], k: f32) -> [f32; 4] {
    [c[0] * k, c[1] * k, c[2] * k, c[3] * k]
}

/// The sizes of three box filters that together are near to a Gaussian blur with this standard deviation.
fn box_sizes(sigma: f32) -> [usize; 3] {
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let count = ((12.0 * sigma * sigma - (3 * lower * lower + 12 * lower + 9) as f32) / (-4.0 * lower as f32 - 4.0)).round() as i64;
    std::array::from_fn(|i| if (i as i64) < count { lower as usize } else { upper as usize })
}

/// One box filter along a line of values. `step` is the distance between two values of the line.
fn box_line(values: &mut [f32], start: usize, count: usize, step: usize, size: usize, line: &mut Vec<f32>) {
    let r = size / 2;
    line.clear();
    line.extend((0..count).map(|i| values[start + i * step]));
    let mut sum: f32 = line.iter().take(r + 1).sum();
    for i in 0..count {
        values[start + i * step] = sum / size as f32;
        if i + r + 1 < count {
            sum += line[i + r + 1];
        }
        if i >= r {
            sum -= line[i - r];
        }
    }
}

fn blur(values: &mut [f32], w: usize, h: usize, sigma: f32, work: &mut Work) {
    let mut line = Vec::new();
    for size in box_sizes(sigma) {
        // One pass along the rows and one pass along the columns.
        if size <= 1 || !work.take((values.len() as u64).saturating_mul(2 * BLUR_WORK)) {
            continue;
        }
        for y in 0..h {
            box_line(values, y * w, w, 1, size, &mut line);
        }
        for x in 0..w {
            box_line(values, x, h, w, size, &mut line);
        }
    }
}

/// Draws the shadow of a shape. Returns false if the buffer of the shadow would be too large.
fn draw_shadow(t: &mut Target, shape: &Shape, src: &Source, shadow: &Shadow, work: &mut Work, lines: &mut u64) -> bool {
    // The blur does not go farther than the margin of the buffer, so a larger deviation has no use. The limit
    // also keeps the sizes of the box filters in the range of their integers.
    let sigma = (shadow.blur / 2.0).max(0.0).min(MAX_SHADOW_MARGIN as f32 / 3.0);
    let m = ((sigma * 3.0).ceil() as i64).min(MAX_SHADOW_MARGIN as i64);
    let unbounded = t.op.unbounded();
    let (w, h) = (t.w as i64, t.h as i64);
    // The buffer has the alpha of the shape at its place after the offset. It has the part of the bitmap that
    // the blur of the shape can reach, and a margin around the bitmap, so the blur brings in the part of the
    // shape that is near to the bitmap. The part is [x0, x1) by [y0, y1) in the coordinates of the bitmap.
    let (mut x0, mut y0, mut x1, mut y1) = (-m, -m, w + m, h + m);
    if !unbounded {
        let Some(b) = shape.bounds() else { return true };
        let edge = |v: f32| v.clamp(-1e9, 1e9) as i64;
        x0 = x0.max(edge((b[0] + shadow.dx).floor()) - m);
        y0 = y0.max(edge((b[1] + shadow.dy).floor()) - m);
        x1 = x1.min(edge((b[2] + shadow.dx).ceil()) + m);
        y1 = y1.min(edge((b[3] + shadow.dy).ceil()) + m);
        if x0 >= x1 || y0 >= y1 {
            return true;
        }
    }
    let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
    if bw.saturating_mul(bh) > MAX_SHADOW_CELLS {
        return false;
    }
    // The buffer, and the pixels of the bitmap that get the shadow.
    let pixels = ((x1.min(w) - x0.max(0)).max(0) * (y1.min(h) - y0.max(0)).max(0)) as u64;
    if !work.take((bw * bh) as u64 / COPY_BYTES * 4 + pixels.saturating_mul(PIXEL_WORK)) {
        return true;
    }
    let mut cover = vec![0.0f32; bw * bh];
    let (ox, oy) = (shadow.dx - x0 as f32, shadow.dy - y0 as f32);
    let mut edges = shape.edges(ox, oy);
    let cost = src.pixel_work(Op::SourceOver) - PIXEL_WORK + 1;
    metered_scan(&mut edges, shape.even_odd, bw, bh, work, lines, cost, &mut |y, x0, cov| {
        for (i, &k) in cov.iter().enumerate() {
            if k > 0.0 {
                let alpha = match src {
                    Source::Solid(c) => c[3],
                    other => other.at((x0 + i) as f32 + 0.5 - ox, y as f32 + 0.5 - oy)[3],
                };
                cover[y * bw + x0 + i] = alpha * k;
            }
        }
    });
    if sigma > 0.0 {
        blur(&mut cover, bw, bh, sigma, work);
    }
    for y in y0.max(0)..y1.min(h) {
        for x in x0.max(0)..x1.min(w) {
            let k = cover[(y - y0) as usize * bw + (x - x0) as usize] * t.alpha;
            if k > 0.0 || unbounded {
                t.put(y as usize * t.w + x as usize, scale(shadow.color, k));
            }
        }
    }
    true
}

/// Draws a shape with a source of color: the shadow first, then the shape. Returns false if the shadow was
/// not drawn because its buffer would be too large. `lines` is the number of steps of the rasterizer that the
/// draw can do; it is zero after a draw that stopped at this limit. The draw counts its work in `work`, and it
/// stops when the task has no work left.
pub fn draw(t: &mut Target, shape: &Shape, src: &Source, shadow: Option<&Shadow>, work: &mut Work, lines: &mut u64) -> bool {
    debug_assert!(shadow.is_none() || t.origin == (0, 0));
    let shadow_ok = match shadow {
        Some(shadow) => draw_shadow(t, shape, src, shadow, work, lines),
        None => true,
    };
    let (ox, oy) = (t.origin.0 as f32, t.origin.1 as f32);
    let mut edges = shape.edges(-ox, -oy);
    let (w, h, alpha) = (t.w, t.h, t.alpha);
    let cost = src.pixel_work(t.op);
    if t.op.unbounded() {
        // The operator changes also the pixels that the shape does not cover: the coverage of each pixel of the
        // bitmap is necessary.
        if !work.take((w * h) as u64 / COPY_BYTES * 4 + ((w * h) as u64).saturating_mul(PIXEL_WORK)) {
            return shadow_ok;
        }
        let mut cover = vec![0.0f32; w * h];
        metered_scan(&mut edges, shape.even_odd, w, h, work, lines, cost - PIXEL_WORK + 1, &mut |y, x0, cov| cover[y * w + x0..y * w + x0 + cov.len()].copy_from_slice(cov));
        for y in 0..h {
            for x in 0..w {
                let k = cover[y * w + x];
                let s = if k > 0.0 { scale(src.at(x as f32 + 0.5 + ox, y as f32 + 0.5 + oy), k * alpha) } else { [0.0; 4] };
                t.put(y * w + x, s);
            }
        }
        return shadow_ok;
    }
    metered_scan(&mut edges, shape.even_odd, w, h, work, lines, cost, &mut |y, x0, cov| {
        for (i, &k) in cov.iter().enumerate() {
            if k > 0.0 {
                let x = x0 + i;
                t.put(y * w + x, scale(src.at(x as f32 + 0.5 + ox, y as f32 + 0.5 + oy), k * alpha));
            }
        }
    });
    shadow_ok
}

/// Makes the mask of a clipping region: the coverage of a shape, multiplied by the mask before it.
pub fn clip_mask(w: usize, h: usize, shape: &Shape, before: Option<&[u8]>, work: &mut Work, lines: &mut u64) -> Vec<u8> {
    let mut mask = vec![0u8; w * h];
    work.copy(w * h);
    let mut edges = shape.edges(0.0, 0.0);
    metered_scan(&mut edges, shape.even_odd, w, h, work, lines, MASK_WORK, &mut |y, x0, cov| {
        for (i, &k) in cov.iter().enumerate() {
            let at = y * w + x0 + i;
            let old = before.map_or(1.0, |b| b[at] as f32 / 255.0);
            mask[at] = (k * old * 255.0 + 0.5) as u8;
        }
    });
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn porter_duff_operators() {
        // A source with the alpha 0.5 and a destination with the alpha 0.8, premultiplied.
        let (s, d) = ([0.5, 0.0, 0.0, 0.5], [0.0, 0.0, 0.8, 0.8]);
        assert!(near(compose(Op::SourceOver, s, d), [0.5, 0.0, 0.4, 0.9]));
        assert!(near(compose(Op::DestinationOver, s, d), [0.1, 0.0, 0.8, 0.9]));
        assert!(near(compose(Op::SourceIn, s, d), [0.4, 0.0, 0.0, 0.4]));
        assert!(near(compose(Op::DestinationIn, s, d), [0.0, 0.0, 0.4, 0.4]));
        assert!(near(compose(Op::SourceOut, s, d), [0.1, 0.0, 0.0, 0.1]));
        assert!(near(compose(Op::DestinationOut, s, d), [0.0, 0.0, 0.4, 0.4]));
        assert!(near(compose(Op::SourceAtop, s, d), [0.4, 0.0, 0.4, 0.8]));
        assert!(near(compose(Op::DestinationAtop, s, d), [0.1, 0.0, 0.4, 0.5]));
        assert!(near(compose(Op::Xor, s, d), [0.1, 0.0, 0.4, 0.5]));
        assert!(near(compose(Op::Copy, s, d), s));
        assert!(near(compose(Op::Lighter, s, d), [0.5, 0.0, 0.8, 1.0]));
    }

    #[test]
    fn blend_modes_on_opaque_colors() {
        let (s, d) = ([0.5, 0.25, 1.0, 1.0], [0.5, 0.5, 0.25, 1.0]);
        assert!(near(compose(Op::Multiply, s, d), [0.25, 0.125, 0.25, 1.0]));
        assert!(near(compose(Op::Screen, s, d), [0.75, 0.625, 1.0, 1.0]));
        assert!(near(compose(Op::Darken, s, d), [0.5, 0.25, 0.25, 1.0]));
        assert!(near(compose(Op::Lighten, s, d), [0.5, 0.5, 1.0, 1.0]));
        assert!(near(compose(Op::Difference, s, d), [0.0, 0.25, 0.75, 1.0]));
        assert!(near(compose(Op::Exclusion, s, d), [0.5, 0.5, 0.75, 1.0]));
        // The luminosity of the source with the hue and the saturation of the destination.
        let r = compose(Op::Luminosity, s, d);
        assert!((lum([r[0], r[1], r[2]]) - lum([0.5, 0.25, 1.0])).abs() < 1e-4);
        // A blend mode over a transparent destination is the source.
        assert!(near(compose(Op::Multiply, s, [0.0; 4]), s));
    }

    #[test]
    fn names() {
        for (name, op) in OPS {
            assert_eq!(Op::parse(name), Some(op));
            assert_eq!(op.name(), name);
        }
        assert_eq!(Op::parse("Source-Over"), None);
    }

    #[test]
    fn a_blur_keeps_the_sum() {
        let (w, h) = (64, 64);
        let mut values = vec![0.0f32; w * h];
        values[32 * w + 32] = 1.0;
        blur(&mut values, w, h, 3.0, &mut Work::default());
        let sum: f32 = values.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
        assert!(values[32 * w + 32] > values[32 * w + 36] && values[32 * w + 36] > 0.0);
        assert!((values[32 * w + 36] - values[36 * w + 32]).abs() < 1e-6);
    }
}
