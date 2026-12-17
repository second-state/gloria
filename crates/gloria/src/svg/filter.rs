//! The `filter` element (Filter Effects 1): its primitives as a list, and the pixel operations.
//!
//! `Renderer::graph` reads a `filter` element into an `SvgFilter`. The list has the lengths in the units of the
//! user, so one `SvgFilter` applies to an image of each resolution. `SvgFilter::run` applies the list to pixels.
//! The axes of the image are parallel to the axes of the user space: the caller handles a turn.
//!
//! The buffers have 8 bits for each channel with premultiplied alpha, as in the other browsers.

use super::path::numbers;
use super::raster::{add_polygon, Layer, Paint, Texture};
use super::render::{fit, Renderer, State, Viewport};
use super::style::{parse_len, Len};
use super::{Node, Picture, Tf};
use crate::canvas::paint::{compose, Op as Compose};
use crate::filter::{blur_pixels, color_matrix, matrix_pixel};
use crate::geom::Color;
use crate::paint::{Filter, Image};
use std::collections::HashMap;
use std::rc::Rc;

/// The largest number of primitives of one filter. The primitives after them have no effect.
const MAX_PRIMITIVES: usize = 64;
/// The largest number of inputs of one `feMerge`.
const MAX_INPUTS: usize = 64;
/// The largest number of values of the kernel of `feConvolveMatrix`.
const MAX_KERNEL: usize = 1024;
/// The largest number of values of one `tableValues`.
const MAX_TABLE: usize = 1024;
/// The largest number of octaves of `feTurbulence`. One more octave changes a color by less than one step.
const MAX_OCTAVES: u32 = 9;
/// The largest number of pixels of all buffers of one filter at one time.
pub(super) const MAX_BUFFERS: usize = 64 * 1024 * 1024;
/// The work that `filter::apply` gives to one SVG filter, in the steps of `Renderer::work`.
const APPLY_WORK: u64 = 400_000_000;

/// An input of a primitive.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Input {
    Source,
    SourceAlpha,
    /// The result of a primitive before this one.
    Step(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeMode {
    Duplicate,
    Wrap,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Light {
    /// The direction to the light.
    Distant([f32; 3]),
    Point([f32; 3]),
    /// The place, the point that it lights, the exponent, and the cosine of the angle of the cone.
    Spot([f32; 3], [f32; 3], f32, f32),
}

/// The operation of a primitive. Each length is in the units of the user.
#[derive(Clone, Debug, PartialEq)]
enum Op {
    /// The input without a change: a primitive whose attributes turn it off.
    Pass,
    /// No pixel: a primitive with an error, or one that is not implemented.
    Empty,
    Blur(f32, f32),
    Offset(f32, f32),
    Merge,
    Flood(Color),
    Composite(Compose),
    Arithmetic([f32; 4]),
    Matrix(Box<[f32; 20]>),
    /// A table for each channel: red, green, blue, and alpha.
    Transfer(Box<[[u8; 256]; 4]>),
    Shadow { dx: f32, dy: f32, blur: (f32, f32), color: Color },
    /// `dilate` or `erode`, and the two radii.
    Morphology(bool, f32, f32),
    Turbulence { noise: Rc<Noise>, frequency: (f32, f32), octaves: u32, fractal: bool, stitch: Option<[f32; 4]> },
    /// The scale, and the channels for x and y.
    Displace((f32, f32), usize, usize),
    /// An image with premultiplied alpha, the transform from its pixels to the user space, and its rectangle.
    Image(Rc<Image>, Tf, [f32; 4]),
    Tile,
    Convolve { order: (usize, usize), kernel: Rc<[f32]>, bias: f32, target: (usize, usize), edge: EdgeMode, keep_alpha: bool },
    /// The height of the surface, the constant, the exponent of the specular light, the light, and its color.
    Light { surface: f32, k: f32, specular: Option<f32>, light: Light, color: Color },
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    op: Op,
    inputs: Vec<Input>,
    /// The primitive subregion: x, y, width, and height.
    area: [f32; 4],
    /// True if the operation uses linear colors (`color-interpolation-filters`).
    linear: bool,
}

/// A `filter` element that is ready to apply to an image of any resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgFilter {
    steps: Vec<Step>,
    /// The filter region: x, y, width, and height in the units of the user.
    region: [f32; 4],
}

/// The map from the user space to the pixels of a buffer: the scale and the place of the origin.
#[derive(Clone, Copy, Debug)]
pub(super) struct Space {
    pub sx: f32,
    pub sy: f32,
    pub ox: f32,
    pub oy: f32,
}

impl Space {
    /// The pixels of a rectangle: x0, y0, x1, y1. A pixel that the rectangle covers in part is in it.
    fn pixels(&self, [x, y, w, h]: [f32; 4], bw: usize, bh: usize) -> [usize; 4] {
        // The error of the numbers must not add a pixel.
        let low = |v: f32, n: usize| (v + 0.01).floor().clamp(0.0, n as f32) as usize;
        let high = |v: f32, n: usize| (v - 0.01).ceil().clamp(0.0, n as f32) as usize;
        [low(x * self.sx + self.ox, bw), low(y * self.sy + self.oy, bh), high((x + w) * self.sx + self.ox, bw), high((y + h) * self.sy + self.oy, bh)]
    }
}

/// A buffer of a filter.
struct Buffer {
    px: Vec<u8>,
    /// True if the colors are linear.
    linear: bool,
}

/// The tables from sRGB to linear colors and back, for values of 8 bits.
fn tables() -> &'static [[u8; 256]; 2] {
    static TABLES: std::sync::OnceLock<[[u8; 256]; 2]> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let to = |f: fn(f32) -> f32| std::array::from_fn(|i| (f(i as f32 / 255.0) * 255.0 + 0.5) as u8);
        [
            to(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }),
            to(|v| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }),
        ]
    })
}

fn floats(p: &[u8; 4]) -> [f32; 4] {
    p.map(|v| v as f32 / 255.0)
}

/// The bytes of a color with premultiplied alpha.
fn bytes(c: [f32; 4]) -> [u8; 4] {
    let a = if c[3].is_nan() { 0.0 } else { c[3].clamp(0.0, 1.0) };
    [c[0].clamp(0.0, a), c[1].clamp(0.0, a), c[2].clamp(0.0, a), a].map(|v| (v * 255.0 + 0.5) as u8)
}

/// Changes the color of each pixel through a table for each channel. The tables apply to colors without
/// premultiplied alpha.
fn through(px: &mut [u8], tables: [&[u8; 256]; 4]) {
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        let plain = if a == 0 || a == 255 { *p } else { [p[0], p[1], p[2], p[3]].map(|v| ((v as u32 * 255 + a / 2) / a).min(255) as u8) };
        let alpha = tables[3][a as usize];
        for j in 0..3 {
            p[j] = ((tables[j][if a == 0 { 0 } else { plain[j] } as usize] as u32 * alpha as u32 + 127) / 255) as u8;
        }
        p[3] = alpha;
    }
}

const SAME: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i as u8;
        i += 1;
    }
    t
};

fn convert(px: &mut [u8], linear: bool) {
    let t = &tables()[usize::from(!linear)];
    through(px, [t, t, t, &SAME]);
}

impl SvgFilter {
    /// The work of the filter for an image of `pixels` pixels, in the steps of the rasterizer.
    fn cost(&self, pixels: usize) -> u64 {
        let each = |s: &Step| match &s.op {
            Op::Pass | Op::Empty => 1,
            Op::Flood(_) | Op::Offset(..) | Op::Tile => 1,
            Op::Merge => s.inputs.len() as u64 * 3,
            Op::Composite(_) | Op::Arithmetic(_) | Op::Matrix(_) | Op::Transfer(_) | Op::Displace(..) | Op::Image(..) => 4,
            Op::Blur(..) | Op::Shadow { .. } => 24,
            Op::Morphology(..) => 24,
            Op::Turbulence { octaves, .. } => 4 + 24 * *octaves as u64,
            Op::Convolve { kernel, .. } => 2 + kernel.len() as u64,
            Op::Light { .. } => 16,
        };
        self.steps.iter().map(each).sum::<u64>().saturating_add(2).saturating_mul(pixels as u64)
    }

    /// The work for one pixel in the units of `filter::cost` (about one nanosecond each).
    pub(crate) fn work(&self) -> u64 {
        self.cost(1).saturating_mul(4)
    }

    /// The work of `apply` for an image with this number of pixels for one unit of the user.
    pub(crate) fn page_work(&self, scale: f32) -> u64 {
        let [_, _, w, h] = self.region;
        let pixels = (w * scale * h * scale).clamp(1.0, crate::filter::MAX_PIXELS as f32);
        self.cost(pixels as usize).min(APPLY_WORK)
    }

    /// An estimate of the bytes of the filter.
    pub(crate) fn bytes(&self) -> usize {
        let image = |s: &Step| if let Op::Image(i, ..) = &s.op { i.rgba.len() } else { 0 };
        let table = |s: &Step| if matches!(s.op, Op::Turbulence { .. }) { 22_000 } else if matches!(s.op, Op::Transfer(_)) { 1024 } else { 0 };
        self.steps.iter().map(|s| std::mem::size_of::<Step>() + image(s) + table(s)).sum()
    }

    /// A filter that gives no pixel: the element does not show.
    pub(crate) fn nothing() -> SvgFilter {
        SvgFilter { steps: vec![Step { op: Op::Empty, inputs: Vec::new(), area: [0.0; 4], linear: false }], region: [0.0; 4] }
    }

    /// The distance in the units of the user from a pixel of the source to the farthest pixel that it changes.
    /// `None`: the filter can move a pixel to each place.
    pub(super) fn reach(&self) -> Option<f32> {
        self.steps.iter().try_fold(0.0, |sum, s| {
            Some(
                sum + match &s.op {
                    Op::Blur(x, y) => 3.0 * x.max(*y),
                    Op::Offset(x, y) => x.abs().max(y.abs()),
                    Op::Shadow { dx, dy, blur, .. } => 3.0 * blur.0.max(blur.1) + dx.abs().max(dy.abs()),
                    Op::Morphology(_, x, y) => x.max(*y),
                    Op::Displace(s, ..) => s.0.abs().max(s.1.abs()) / 2.0,
                    Op::Tile | Op::Convolve { .. } => return None,
                    _ => 0.0,
                },
            )
        })
    }

    pub(super) fn region(&self) -> [f32; 4] {
        self.region
    }

    /// Applies the filter to an image with premultiplied alpha. `space` maps the user space to the pixels. `room`
    /// is the number of pixels that the buffers can have. `None`: the filter needs more work or memory.
    pub(super) fn run(&self, source: Vec<u8>, w: usize, h: usize, space: Space, work: &mut u64, room: usize) -> Option<Vec<u8>> {
        let count = w * h;
        let cost = self.cost(count);
        if cost >= *work {
            *work = 0;
            return None;
        }
        *work -= cost;
        let region = space.pixels(self.region, w, h);
        let mut source = Buffer { px: source, linear: false };
        crop(&mut source.px, w, region);
        // The last primitive that reads each result.
        let mut last = vec![0; self.steps.len()];
        for (i, step) in self.steps.iter().enumerate() {
            for input in &step.inputs {
                if let Input::Step(k) = input {
                    last[*k] = i;
                }
            }
        }
        let source = Rc::new(source);
        let mut results: Vec<Option<Rc<Buffer>>> = Vec::with_capacity(self.steps.len());
        for (i, step) in self.steps.iter().enumerate() {
            // The source, the result, the two inputs after their conversion, and a buffer of the operation.
            let held = results.iter().flatten().count() + 5;
            if held.saturating_mul(count) > room {
                return None;
            }
            let inputs: Vec<Rc<Buffer>> = step
                .inputs
                .iter()
                .map(|input| match input {
                    Input::Source => source.clone(),
                    Input::SourceAlpha => {
                        let mut px = source.px.clone();
                        px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = [0, 0, 0, p[3]]);
                        Rc::new(Buffer { px, linear: step.linear })
                    }
                    Input::Step(k) => results[*k].clone().unwrap_or_else(|| source.clone()),
                })
                .collect();
            let mut out = step.run(&inputs, w, h, space, region, &self.steps);
            let [x0, y0, x1, y1] = space.pixels(step.area, w, h);
            crop(&mut out.px, w, [x0.max(region[0]), y0.max(region[1]), x1.min(region[2]), y1.min(region[3])]);
            results.push(Some(Rc::new(out)));
            for (k, result) in results.iter_mut().enumerate() {
                if last[k] <= i && k != i {
                    *result = None;
                }
            }
        }
        let out = results.pop().flatten()?;
        drop(results);
        let mut out = Rc::try_unwrap(out).unwrap_or_else(|b| Buffer { px: b.px.clone(), linear: b.linear });
        if out.linear {
            convert(&mut out.px, false);
        }
        Some(out.px)
    }

    /// Applies the filter to an image of a host. `matrix` maps the user space to the pixels of the image. A filter
    /// that needs too much work leaves the image without a pixel.
    pub(crate) fn apply(&self, px: &mut [u8], w: usize, h: usize, matrix: Tf) {
        let mut work = APPLY_WORK;
        let flat = matrix.b.abs() < 1e-4 && matrix.c.abs() < 1e-4 && matrix.a > 0.0 && matrix.d > 0.0;
        if flat {
            // Only the filter region has an effect, and only it shows.
            let space = Space { sx: matrix.a, sy: matrix.d, ox: matrix.e, oy: matrix.f };
            let [x0, y0, x1, y1] = space.pixels(self.region, w, h);
            let (rw, rh) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
            let mut part = Vec::with_capacity(rw * rh * 4);
            if rw > 0 {
                (y0..y1).for_each(|y| part.extend_from_slice(&px[(y * w + x0) * 4..][..rw * 4]));
            }
            px.fill(0);
            let space = Space { ox: space.ox - x0 as f32, oy: space.oy - y0 as f32, ..space };
            if let Some(out) = (!part.is_empty()).then(|| self.run(part, rw, rh, space, &mut work, MAX_BUFFERS)).flatten() {
                for (y, row) in (y0..y1).zip(out.chunks_exact(rw * 4)) {
                    px[(y * w + x0) * 4..][..rw * 4].copy_from_slice(row);
                }
            }
            return;
        }
        // The image has a turn: a straight copy of the filter region gets the filter, and it goes back.
        let [x, y, rw, rh] = self.region;
        let (sx, sy) = (matrix.a.hypot(matrix.b), matrix.c.hypot(matrix.d));
        let k = (crate::filter::MAX_PIXELS as f32 / (rw * sx * rh * sy).max(1.0)).sqrt().min(1.0);
        let (sx, sy) = (sx * k, sy * k);
        let (bw, bh) = ((rw * sx).ceil().max(1.0) as usize, (rh * sy).ceil().max(1.0) as usize);
        let space = Space { sx, sy, ox: -x * sx, oy: -y * sy };
        let straight = Tf { a: sx, b: 0.0, c: 0.0, d: sy, e: space.ox, f: space.oy };
        let (Some(back), Some(user)) = (matrix.invert(), straight.invert()) else { return px.fill(0) };
        if bw.saturating_mul(bh) > crate::filter::MAX_PIXELS.saturating_add(bw).saturating_add(bh) {
            return px.fill(0);
        }
        let mut copy = Layer::new(bw, bh);
        let all = |w: usize, h: usize| [(0.0, 0.0), (w as f32, 0.0), (w as f32, h as f32), (0.0, h as f32)];
        let mut draw = |layer: &mut Layer, from: Vec<u8>, fw: usize, fh: usize, tf: Tf| {
            let Some(texture) = Texture::new(from, fw, fh, tf, false) else { return };
            let mut edges = Vec::new();
            add_polygon(&mut edges, &all(fw, fh), &tf);
            layer.fill(&mut edges, false, &Paint::Texture(Box::new(texture)), 1.0, &mut work);
        };
        draw(&mut copy, px.to_vec(), w, h, straight.then(&back));
        let mut left = APPLY_WORK;
        let out = self.run(copy.px, bw, bh, space, &mut left, MAX_BUFFERS);
        let mut result = Layer::new(w, h);
        if let Some(out) = out {
            draw(&mut result, out, bw, bh, matrix.then(&user));
        }
        px.copy_from_slice(&result.px);
    }
}

/// Clears the pixels outside of a rectangle.
fn crop(px: &mut [u8], w: usize, [x0, y0, x1, y1]: [usize; 4]) {
    for (y, row) in px.chunks_exact_mut(w * 4).enumerate() {
        if y < y0 || y >= y1 || x1 <= x0 {
            row.fill(0);
        } else {
            row[..x0 * 4].fill(0);
            row[x1 * 4..].fill(0);
        }
    }
}

/// Moves the pixels by whole pixels. A place without a source pixel is transparent.
fn shifted(px: &[u8], w: usize, h: usize, dx: f32, dy: f32) -> Vec<u8> {
    let (dx, dy) = (whole(dx), whole(dy));
    let mut out = vec![0; px.len()];
    if dx.unsigned_abs() as usize >= w || dy.unsigned_abs() as usize >= h {
        return out;
    }
    let (from, to) = ((-dx).max(0) as usize, dx.max(0) as usize);
    let n = w - dx.unsigned_abs() as usize;
    for y in 0..h {
        let sy = y as i64 - dy;
        if (0..h as i64).contains(&sy) {
            let sy = sy as usize;
            out[(y * w + to) * 4..][..n * 4].copy_from_slice(&px[(sy * w + from) * 4..][..n * 4]);
        }
    }
    out
}

fn whole(v: f32) -> i64 {
    if v.is_finite() { v.clamp(-1e6, 1e6).round() as i64 } else { 0 }
}

/// The largest (or the smallest) value of `2 r + 1` values around each value of a line, with the values before the
/// line and after it as transparent. The time does not depend on the radius (van Herk and Gil-Werman).
fn extreme(line: &[u8], r: usize, dilate: bool, out: &mut [u8], scratch: &mut [Vec<u8>; 3]) {
    let pick = |a: u8, b: u8| if dilate { a.max(b) } else { a.min(b) };
    let k = 2 * r + 1;
    let [padded, up, down] = scratch;
    padded.clear();
    padded.resize(r, 0);
    padded.extend_from_slice(line);
    padded.resize(line.len() + 2 * r, 0);
    let n = padded.len();
    up.clear();
    up.extend_from_slice(padded);
    down.clear();
    down.extend_from_slice(padded);
    for i in 1..n {
        if i % k != 0 {
            up[i] = pick(up[i - 1], up[i]);
        }
    }
    for i in (0..n - 1).rev() {
        if (i + 1) % k != 0 {
            down[i] = pick(down[i + 1], down[i]);
        }
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = pick(down[i], up[i + k - 1]);
    }
}

fn morphology(px: &[u8], w: usize, h: usize, dilate: bool, rx: usize, ry: usize) -> Vec<u8> {
    let mut out = px.to_vec();
    let mut scratch = [Vec::new(), Vec::new(), Vec::new()];
    // `lines` lines of `n` pixels. The distance of two pixels is `step`, and the one of two lines is `stride`.
    let mut pass = |lines: usize, n: usize, step: usize, stride: usize, r: usize| {
        let (mut line, mut done) = (vec![0; n], vec![0; n]);
        let r = r.min(n);
        for l in 0..lines {
            for j in 0..4 {
                for (i, v) in line.iter_mut().enumerate() {
                    *v = out[(l * stride + i * step) * 4 + j];
                }
                extreme(&line, r, dilate, &mut done, &mut scratch);
                for (i, v) in done.iter().enumerate() {
                    out[(l * stride + i * step) * 4 + j] = *v;
                }
            }
        }
    };
    if rx > 0 {
        pass(h, w, 1, w, rx);
    }
    if ry > 0 {
        pass(w, h, w, 1, ry);
    }
    out
}

impl Step {
    fn run(&self, inputs: &[Rc<Buffer>], w: usize, h: usize, space: Space, region: [usize; 4], steps: &[Step]) -> Buffer {
        let empty = || vec![0u8; w * h * 4];
        // An input with the colors of this step.
        let input = |i: usize| -> Vec<u8> {
            let Some(b) = inputs.get(i) else { return empty() };
            let mut px = b.px.clone();
            if b.linear != self.linear {
                convert(&mut px, self.linear);
            }
            px
        };
        let color = |c: Color| {
            let mut p = [c.r, c.g, c.b, 255];
            if self.linear {
                convert(&mut p, true);
            }
            let a = c.a as f32 / 255.0;
            [p[0] as f32 / 255.0 * a, p[1] as f32 / 255.0 * a, p[2] as f32 / 255.0 * a, a]
        };
        // An operation that does not change a color keeps the colors of its input.
        let same = |px: Vec<u8>| Buffer { px, linear: inputs.first().is_some_and(|b| b.linear) };
        let raw = || inputs.first().map_or_else(empty, |b| b.px.clone());
        let px = match &self.op {
            Op::Pass => return same(raw()),
            Op::Empty => empty(),
            Op::Blur(x, y) => {
                let mut px = input(0);
                blur_pixels(&mut px, w, h, x * space.sx, y * space.sy);
                px
            }
            Op::Offset(dx, dy) => return same(shifted(&raw(), w, h, dx * space.sx, dy * space.sy)),
            Op::Merge => {
                let mut out = empty();
                for i in 0..inputs.len() {
                    over(&mut out, &input(i));
                }
                out
            }
            Op::Flood(c) => {
                let c = bytes(color(*c));
                let mut out = empty();
                out.as_chunks_mut::<4>().0.fill(c);
                out
            }
            Op::Composite(op) => {
                let (mut a, b) = (input(0), input(1));
                for (s, d) in a.as_chunks_mut::<4>().0.iter_mut().zip(b.as_chunks::<4>().0) {
                    *s = bytes(compose(*op, floats(s), floats(d)));
                }
                a
            }
            Op::Arithmetic([k1, k2, k3, k4]) => {
                let (mut a, b) = (input(0), input(1));
                for (s, d) in a.as_chunks_mut::<4>().0.iter_mut().zip(b.as_chunks::<4>().0) {
                    let (p, q) = (floats(s), floats(d));
                    *s = bytes(std::array::from_fn(|j| k1 * p[j] * q[j] + k2 * p[j] + k3 * q[j] + k4));
                }
                a
            }
            Op::Matrix(m) => {
                let mut px = input(0);
                px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = bytes(matrix_pixel(m, floats(p))));
                px
            }
            Op::Transfer(t) => {
                let mut px = input(0);
                through(&mut px, [&t[0], &t[1], &t[2], &t[3]]);
                px
            }
            Op::Shadow { dx, dy, blur, color: c } => {
                let top = input(0);
                // The blur comes first: the part of the copy outside of the buffer has an effect on the part in it.
                let mut shadow = top.to_vec();
                blur_pixels(&mut shadow, w, h, blur.0 * space.sx, blur.1 * space.sy);
                let mut shadow = shifted(&shadow, w, h, dx * space.sx, dy * space.sy);
                let c = color(*c);
                for p in shadow.as_chunks_mut::<4>().0 {
                    let a = p[3] as f32 / 255.0;
                    *p = bytes(c.map(|v| v * a));
                }
                over(&mut shadow, &top);
                shadow
            }
            Op::Morphology(dilate, rx, ry) => {
                let (rx, ry) = (whole(rx * space.sx).max(0) as usize, whole(ry * space.sy).max(0) as usize);
                return same(morphology(&raw(), w, h, *dilate, rx, ry));
            }
            Op::Turbulence { noise, frequency, octaves, fractal, stitch } => {
                let mut out = empty();
                let (kx, ky) = (1.0 / space.sx, 1.0 / space.sy);
                for y in region[1]..region[3] {
                    for x in region[0]..region[2] {
                        // The half of a unit is in no specification. The other browsers have it.
                        let point = ((x as f32 + 0.5 - space.ox) * kx + 0.5, (y as f32 + 0.5 - space.oy) * ky + 0.5);
                        let c = noise.color(point, *frequency, *octaves, *fractal, *stitch);
                        let a = c[3];
                        out[(y * w + x) * 4..][..4].copy_from_slice(&bytes([c[0] * a, c[1] * a, c[2] * a, a]));
                    }
                }
                out
            }
            Op::Displace(scale, cx, cy) => {
                let (from, map) = (raw(), input(1));
                let mut out = empty();
                let (sx, sy) = (scale.0 * space.sx, scale.1 * space.sy);
                for y in 0..h {
                    for x in 0..w {
                        let m = &map[(y * w + x) * 4..][..4];
                        let a = m[3] as f32;
                        let value = |c: usize| if c == 3 { a / 255.0 } else if a > 0.0 { (m[c] as f32 / a).min(1.0) } else { 0.0 };
                        let (px, py) = ((x as f32 + 0.5 + sx * (value(*cx) - 0.5)).floor(), (y as f32 + 0.5 + sy * (value(*cy) - 0.5)).floor());
                        if px >= 0.0 && py >= 0.0 && px < w as f32 && py < h as f32 {
                            let at = (py as usize * w + px as usize) * 4;
                            out[(y * w + x) * 4..][..4].copy_from_slice(&from[at..at + 4]);
                        }
                    }
                }
                return same(out);
            }
            Op::Image(image, tf, [x, y, iw, ih]) => {
                let mut layer = Layer::new(w, h);
                let to_pixels = Tf { a: space.sx, b: 0.0, c: 0.0, d: space.sy, e: space.ox, f: space.oy };
                if let Some(texture) = Texture::new(image.rgba.clone(), image.width as usize, image.height as usize, to_pixels.then(tf), false) {
                    let mut edges = Vec::new();
                    add_polygon(&mut edges, &[(*x, *y), (x + iw, *y), (x + iw, y + ih), (*x, y + ih)], &to_pixels);
                    layer.fill(&mut edges, false, &Paint::Texture(Box::new(texture)), 1.0, &mut { u64::MAX });
                }
                return Buffer { px: layer.px, linear: false };
            }
            Op::Tile => {
                let from = raw();
                // The tile is the subregion of the input, also where the filter region cuts it.
                let [x, y, tw, th] = match self.inputs.first() {
                    Some(Input::Step(k)) => steps[*k].area,
                    _ => [f32::NEG_INFINITY; 4],
                };
                let (tx, ty) = (whole(x * space.sx + space.ox), whole(y * space.sy + space.oy));
                let (tw, th) = (whole(tw * space.sx), whole(th * space.sy));
                let mut out = empty();
                if tw > 0 && th > 0 {
                    let inside = |v: usize, start: i64, n: i64, end: usize| {
                        let at = start + (v as i64 - start).rem_euclid(n);
                        (0..end as i64).contains(&at).then_some(at as usize)
                    };
                    for y in region[1]..region[3] {
                        let Some(sy) = inside(y, ty, th, h) else { continue };
                        for x in region[0]..region[2] {
                            if let Some(sx) = inside(x, tx, tw, w) {
                                out[(y * w + x) * 4..][..4].copy_from_slice(&from[(sy * w + sx) * 4..][..4]);
                            }
                        }
                    }
                } else if !matches!(self.inputs.first(), Some(Input::Step(_))) {
                    // The source fills the filter region: the tile is the same as the source.
                    out.copy_from_slice(&from);
                }
                return same(out);
            }
            Op::Convolve { order, kernel, bias, target, edge, keep_alpha } => {
                let mut from = input(0);
                if *keep_alpha {
                    // The colors without premultiplied alpha.
                    for p in from.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 0) {
                        let a = p[3] as u32;
                        p[..3].iter_mut().for_each(|v| *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8);
                    }
                }
                let index = |v: i64, start: usize, end: usize| -> Option<usize> {
                    let (a, b) = (start as i64, end as i64);
                    if v >= a && v < b {
                        return Some(v as usize);
                    }
                    match edge {
                        EdgeMode::Duplicate => Some(v.clamp(a, b - 1) as usize),
                        EdgeMode::Wrap => Some((a + (v - a).rem_euclid(b - a)) as usize),
                        EdgeMode::None => None,
                    }
                };
                let mut out = empty();
                for y in region[1]..region[3] {
                    for x in region[0]..region[2] {
                        let mut sum = [0.0f32; 4];
                        for i in 0..order.1 {
                            let Some(sy) = index(y as i64 - target.1 as i64 + i as i64, region[1], region[3]) else { continue };
                            for j in 0..order.0 {
                                let Some(sx) = index(x as i64 - target.0 as i64 + j as i64, region[0], region[2]) else { continue };
                                let k = kernel[(order.1 - 1 - i) * order.0 + order.0 - 1 - j];
                                let p = &from[(sy * w + sx) * 4..][..4];
                                for c in 0..4 {
                                    sum[c] += p[c] as f32 * k;
                                }
                            }
                        }
                        let own = from[(y * w + x) * 4 + 3] as f32 / 255.0;
                        let mut c = sum.map(|v| v / 255.0);
                        if *keep_alpha {
                            c = [(c[0] + bias).clamp(0.0, 1.0) * own, (c[1] + bias).clamp(0.0, 1.0) * own, (c[2] + bias).clamp(0.0, 1.0) * own, own];
                        } else {
                            c = c.map(|v| v + bias);
                        }
                        out[(y * w + x) * 4..][..4].copy_from_slice(&bytes(c));
                    }
                }
                out
            }
            Op::Light { surface, k, specular, light, color: c } => {
                let from = raw();
                let mut out = empty();
                let c = color(Color { a: 255, ..*c });
                let z = (space.sx * space.sy).sqrt();
                let place = |p: [f32; 3]| [p[0] * space.sx + space.ox, p[1] * space.sy + space.oy, p[2] * z];
                let unit = |v: [f32; 3]| {
                    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if n > 0.0 { v.map(|c| c / n) } else { [0.0; 3] }
                };
                let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                let height = |x: usize, y: usize| from[(y * w + x) * 4 + 3] as f32 / 255.0;
                for y in region[1]..region[3] {
                    for x in region[0]..region[2] {
                        let n = normal(&height, x, y, region, surface * z);
                        let at = [x as f32 + 0.5, y as f32 + 0.5, surface * z * height(x, y)];
                        let (l, strength) = match *light {
                            Light::Distant(l) => (l, 1.0),
                            Light::Point(p) => {
                                let p = place(p);
                                (unit([p[0] - at[0], p[1] - at[1], p[2] - at[2]]), 1.0)
                            }
                            Light::Spot(p, to, exponent, cone) => {
                                let (p, to) = (place(p), place(to));
                                let l = unit([p[0] - at[0], p[1] - at[1], p[2] - at[2]]);
                                let s = unit([to[0] - p[0], to[1] - p[1], to[2] - p[2]]);
                                let d = -dot(l, s);
                                (l, if d <= 0.0 || d < cone { 0.0 } else { d.powf(exponent) })
                            }
                        };
                        let value = match specular {
                            None => k * dot(n, l).max(0.0),
                            Some(e) => k * dot(n, unit([l[0], l[1], l[2] + 1.0])).max(0.0).powf(*e),
                        } * strength;
                        let lit = [c[0], c[1], c[2]].map(|v| (v * value).clamp(0.0, 1.0));
                        let a = if specular.is_some() { lit[0].max(lit[1]).max(lit[2]) } else { 1.0 };
                        out[(y * w + x) * 4..][..4].copy_from_slice(&bytes([lit[0], lit[1], lit[2], a]));
                    }
                }
                out
            }
        };
        Buffer { px, linear: self.linear }
    }
}

/// Draws the pixels of `top` over `below`.
fn over(below: &mut [u8], top: &[u8]) {
    for (d, s) in below.as_chunks_mut::<4>().0.iter_mut().zip(top.as_chunks::<4>().0) {
        match s[3] {
            0 => {}
            255 => *d = *s,
            a => {
                let keep = 255 - a as u32;
                *d = std::array::from_fn(|j| (s[j] as u32 + (d[j] as u32 * keep + 127) / 255).min(255) as u8);
            }
        }
    }
}

/// The normal of the surface at a pixel (Filter Effects 1, section 9.10.1): the Sobel operator, which uses only the
/// pixels in the region.
fn normal(height: &impl Fn(usize, usize) -> f32, x: usize, y: usize, [x0, y0, x1, y1]: [usize; 4], surface: f32) -> [f32; 3] {
    let (left, right) = (x.saturating_sub(1).max(x0), (x + 1).min(x1 - 1));
    let (top, bottom) = (y.saturating_sub(1).max(y0), (y + 1).min(y1 - 1));
    let (mut dx, mut wx, mut dy, mut wy) = (0.0, 0.0, 0.0, 0.0);
    for yy in top..=bottom {
        let k = if yy == y { 2.0 } else { 1.0 };
        dx += k * (height(right, yy) - height(left, yy));
        wx += k;
    }
    for xx in left..=right {
        let k = if xx == x { 2.0 } else { 1.0 };
        dy += k * (height(xx, bottom) - height(xx, top));
        wy += k;
    }
    let part = |d: f32, weight: f32, span: usize| if span > 0 { -surface * d * 2.0 / (weight * span as f32) } else { 0.0 };
    let (nx, ny) = (part(dx, wx, right - left), part(dy, wy, bottom - top));
    let n = (nx * nx + ny * ny + 1.0).sqrt();
    [nx / n, ny / n, 1.0 / n]
}

const LATTICE: usize = 256;

/// The number of a cell of the noise. A number that is far away keeps room for the sums and for the octaves.
fn cell(v: f32) -> i64 {
    v.clamp(-1e15, 1e15) as i64
}

/// The tables of the noise function for one seed (Filter Effects 1, section 9.21).
#[derive(Clone, Debug, PartialEq)]
struct Noise {
    lattice: Vec<usize>,
    gradient: Vec<[[f32; 2]; 4]>,
}

impl Noise {
    fn new(seed: f32) -> Noise {
        const M: i64 = 2_147_483_647;
        let seed = seed.trunc().clamp(-2e9, 2e9) as i64;
        let mut seed = if seed <= 0 { -(seed % (M - 1)) + 1 } else { seed.min(M - 1) };
        let mut random = || {
            seed = 16807 * (seed % 127_773) - 2836 * (seed / 127_773);
            if seed <= 0 {
                seed += M;
            }
            seed
        };
        let mut lattice: Vec<usize> = (0..LATTICE).collect();
        let mut gradient = vec![[[0.0f32; 2]; 4]; LATTICE];
        for k in 0..4 {
            for g in gradient.iter_mut() {
                let mut v = [0.0f32; 2];
                for c in &mut v {
                    *c = (random() % (2 * LATTICE as i64) - LATTICE as i64) as f32 / LATTICE as f32;
                }
                let s = v[0].hypot(v[1]);
                g[k] = if s > 0.0 { [v[0] / s, v[1] / s] } else { v };
            }
        }
        for i in (1..LATTICE).rev() {
            let j = (random() % LATTICE as i64) as usize;
            lattice.swap(i, j);
        }
        for i in 0..LATTICE + 2 {
            lattice.push(lattice[i]);
            gradient.push(gradient[i]);
        }
        Noise { lattice, gradient }
    }

    /// The noise of the four channels at a point. `wrap` has the width, the height, and the end of the tile.
    fn noise(&self, x: f32, y: f32, wrap: Option<[i64; 4]>) -> [f32; 4] {
        let (tx, ty) = (x + 4096.0, y + 4096.0);
        let (mut bx0, mut by0) = (cell(tx.floor()), cell(ty.floor()));
        let (mut bx1, mut by1) = (bx0 + 1, by0 + 1);
        let (rx0, ry0) = (tx - tx.floor(), ty - ty.floor());
        let (rx1, ry1) = (rx0 - 1.0, ry0 - 1.0);
        if let Some([w, h, wx, wy]) = wrap {
            for b in [&mut bx0, &mut bx1] {
                if *b >= wx {
                    *b -= w;
                }
            }
            for b in [&mut by0, &mut by1] {
                if *b >= wy {
                    *b -= h;
                }
            }
        }
        let mask = |v: i64| (v & 255) as usize;
        let (i, j) = (self.lattice[mask(bx0)], self.lattice[mask(bx1)]);
        let (b00, b10) = (self.lattice[i + mask(by0)], self.lattice[j + mask(by0)]);
        let (b01, b11) = (self.lattice[i + mask(by1)], self.lattice[j + mask(by1)]);
        let curve = |t: f32| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (curve(rx0), curve(ry0));
        let mix = |t: f32, a: f32, b: f32| a + t * (b - a);
        std::array::from_fn(|k| {
            let at = |b: usize, x: f32, y: f32| x * self.gradient[b][k][0] + y * self.gradient[b][k][1];
            mix(sy, mix(sx, at(b00, rx0, ry0), at(b10, rx1, ry0)), mix(sx, at(b01, rx0, ry1), at(b11, rx1, ry1)))
        })
    }

    fn color(&self, (x, y): (f32, f32), (mut fx, mut fy): (f32, f32), octaves: u32, fractal: bool, stitch: Option<[f32; 4]>) -> [f32; 4] {
        let mut wrap = None;
        if let Some([tx, ty, tw, th]) = stitch {
            // A tile has a whole number of cells of the noise.
            let fitted = |f: f32, size: f32| {
                if f <= 0.0 || size <= 0.0 {
                    return f;
                }
                let (low, high) = ((size * f).floor() / size, (size * f).ceil() / size);
                if low > 0.0 && f / low < high / f { low } else { high }
            };
            (fx, fy) = (fitted(fx, tw), fitted(fy, th));
            let (w, h) = (cell(tw * fx + 0.5), cell(th * fy + 0.5));
            wrap = Some([w, h, cell(tx * fx) + 4096 + w, cell(ty * fy) + 4096 + h]);
        }
        let (mut vx, mut vy, mut ratio) = (x * fx, y * fy, 1.0);
        let mut sum = [0.0f32; 4];
        for _ in 0..octaves {
            let n = self.noise(vx, vy, wrap);
            for k in 0..4 {
                sum[k] += if fractal { n[k] } else { n[k].abs() } / ratio;
            }
            (vx, vy, ratio) = (vx * 2.0, vy * 2.0, ratio * 2.0);
            if let Some([w, h, wx, wy]) = &mut wrap {
                (*w, *h, *wx, *wy) = (*w * 2, *h * 2, 2 * *wx - 4096, 2 * *wy - 4096);
            }
        }
        sum.map(|v| if fractal { (v + 1.0) / 2.0 } else { v }.clamp(0.0, 1.0))
    }
}

/// The table of one channel for `feFuncR` and the others.
fn transfer(n: &Node) -> [u8; 256] {
    let number = |name: &str, default: f32| n.attr(name).and_then(|v| numbers(v, 1).first().copied()).unwrap_or(default);
    let values = numbers(n.attr("tableValues").unwrap_or(""), MAX_TABLE);
    let of = |f: &dyn Fn(f32) -> f32| std::array::from_fn(|i| (f(i as f32 / 255.0).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
    match n.attr("type").map(str::trim_ascii) {
        Some("table") if !values.is_empty() => {
            let last = values.len() - 1;
            of(&|c| {
                let k = ((c * last as f32) as usize).min(last);
                let next = values[(k + 1).min(last)];
                values[k] + (c * last as f32 - k as f32) * (next - values[k])
            })
        }
        Some("discrete") if !values.is_empty() => of(&|c| values[((c * values.len() as f32) as usize).min(values.len() - 1)]),
        Some("linear") => {
            let (slope, intercept) = (number("slope", 1.0), number("intercept", 0.0));
            of(&|c| slope * c + intercept)
        }
        Some("gamma") => {
            let (amplitude, exponent, offset) = (number("amplitude", 1.0), number("exponent", 1.0), number("offset", 0.0));
            of(&|c| amplitude * c.powf(exponent) + offset)
        }
        _ => SAME,
    }
}

impl<'a> Renderer<'a> {
    /// Reads a `filter` element for the element `user`. `pixel` is the number of pixels of one unit of the user.
    /// `None`: the element `user` does not show.
    pub(super) fn graph(&mut self, filter: u32, user: u32, st: &State, vp: Viewport, pixel: (f32, f32)) -> Option<SvgFilter> {
        let doc = self.doc;
        self.read(filter);
        let n = &doc.tree.nodes[filter as usize];
        let mut inner = self.inherited(filter);
        inner.color = st.color;
        let region = self.region(n, "filterUnits", user, st, vp)?;
        if !region.iter().all(|v| v.is_finite()) {
            return None;
        }
        let boxed = n.attr("primitiveUnits").map(str::trim_ascii) == Some("objectBoundingBox");
        let bounds = if boxed { self.bounds(user, Tf::IDENTITY, st, vp)? } else { [0.0, 0.0, 1.0, 1.0] };
        let mut steps: Vec<Step> = Vec::new();
        let mut names: HashMap<&str, usize> = HashMap::new();
        for &child in &n.children {
            let p = &doc.tree.nodes[child as usize];
            if !p.name.starts_with("fe") || steps.len() >= MAX_PRIMITIVES {
                continue;
            }
            self.read(child);
            p.children.iter().for_each(|c| self.read(*c));
            if self.work == 0 {
                return None;
            }
            let before = steps.len().checked_sub(1).map_or(Input::Source, Input::Step);
            let input = |name: Option<&str>| match name.map(str::trim_ascii) {
                Some("SourceGraphic") => Input::Source,
                Some("SourceAlpha") => Input::SourceAlpha,
                Some(name) => names.get(name).map_or(before, |k| Input::Step(*k)),
                None => before,
            };
            let pst = inner.with(&p.spec);
            let inputs: Vec<Input> = match &*p.name {
                "feFlood" | "feTurbulence" | "feImage" => Vec::new(),
                "feMerge" => {
                    let nodes = p.children.iter().map(|c| &doc.tree.nodes[*c as usize]).filter(|c| &*c.name == "feMergeNode");
                    nodes.take(MAX_INPUTS).map(|c| input(c.attr("in"))).collect()
                }
                "feBlend" | "feComposite" | "feDisplacementMap" => vec![input(p.attr("in")), input(p.attr("in2"))],
                _ => vec![input(p.attr("in"))],
            };
            // The subregion: the box around the subregions of the inputs, or the filter region.
            let mut area = region;
            if &*p.name != "feTile" && !inputs.is_empty() && inputs.iter().all(|i| matches!(i, Input::Step(_))) {
                let boxes = inputs.iter().filter_map(|i| if let Input::Step(k) = i { Some(steps[*k].area) } else { None });
                let around = boxes.map(|[x, y, w, h]| [x, y, x + w, y + h]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                if let Some([x0, y0, x1, y1]) = around {
                    area = [x0, y0, x1 - x0, y1 - y0];
                }
            }
            let side = |name: &str, base: f32, start: f32, size: f32| match p.attr(name).and_then(parse_len) {
                Some(Len::Percent(v)) if boxed => Some(start + v / 100.0 * size),
                Some(l) if boxed => Some(start + l.resolve(1.0, pst.font_size) * size),
                Some(l) => Some(l.resolve(base, pst.font_size)),
                None => None,
            };
            area[0] = side("x", vp.w, bounds[0], bounds[2]).unwrap_or(area[0]);
            area[1] = side("y", vp.h, bounds[1], bounds[3]).unwrap_or(area[1]);
            area[2] = side("width", vp.w, 0.0, bounds[2]).filter(|v| *v >= 0.0).unwrap_or(area[2]);
            area[3] = side("height", vp.h, 0.0, bounds[3]).filter(|v| *v >= 0.0).unwrap_or(area[3]);
            let op = if area.iter().all(|v| v.is_finite()) { self.primitive(p, &pst, area, boxed.then_some(bounds), pixel) } else { Op::Empty };
            if let Some(name) = p.attr("result").map(str::trim_ascii).filter(|r| !r.is_empty()) {
                names.insert(name, steps.len());
            }
            steps.push(Step { op, inputs, area, linear: self.linear_filters(child) });
        }
        // A filter without a primitive gives transparent pixels.
        (!steps.is_empty()).then_some(SvgFilter { steps, region })
    }

    /// The value of the inherited property `color-interpolation-filters`: true for linear colors.
    fn linear_filters(&self, id: u32) -> bool {
        self.nearest(id, |s| s.linear_filters).unwrap_or(true)
    }

    /// The value of an inherited property of an element that no shape has as its parent.
    pub(super) fn nearest(&self, id: u32, value: impl Fn(&super::style::Spec) -> Option<bool>) -> Option<bool> {
        let mut at = id;
        loop {
            if let Some(v) = value(&self.doc.tree.nodes[at as usize].spec) {
                return Some(v);
            }
            match self.doc.parents.get(at as usize) {
                Some(&parent) if parent != u32::MAX => at = parent,
                _ => return None,
            }
        }
    }

    /// `bounds` has the bounding box if the lengths are parts of it.
    fn primitive(&mut self, p: &Node, st: &State, area: [f32; 4], bounds: Option<[f32; 4]>, pixel: (f32, f32)) -> Op {
        let doc = self.doc;
        let word = |name: &str| p.attr(name).map(str::trim_ascii);
        let list = |name: &str, max: usize| numbers(p.attr(name).unwrap_or(""), max);
        let number = |name: &str, default: f32| list(name, 1).first().copied().unwrap_or(default);
        // One number for the two axes, or two numbers.
        let pair = |name: &str, default: f32| match list(name, 2)[..] {
            [x, y] => (x, y),
            [x] => (x, x),
            _ => (default, default),
        };
        let (kx, ky) = bounds.map_or((1.0, 1.0), |b| (b[2], b[3]));
        let scaled = |(x, y): (f32, f32)| (x * kx, y * ky);
        let flood = || {
            let c = p.spec.flood_color.as_ref().map_or(Color::BLACK, |c| c.resolve(st.color));
            Color { a: (c.a as f32 * p.spec.flood_opacity.unwrap_or(1.0) + 0.5) as u8, ..c }
        };
        // A blur with a negative value, and one with two zeros, changes nothing.
        let deviation = |default: f32| {
            let (x, y) = scaled(pair("stdDeviation", default));
            if x >= 0.0 && y >= 0.0 { (x, y) } else { (0.0, 0.0) }
        };
        match &*p.name {
            "feGaussianBlur" => match deviation(0.0) {
                (0.0, 0.0) => Op::Pass,
                (x, y) => Op::Blur(x, y),
            },
            "feDropShadow" => {
                let (dx, dy) = scaled((number("dx", 2.0), number("dy", 2.0)));
                Op::Shadow { dx, dy, blur: deviation(2.0), color: flood() }
            }
            "feOffset" => {
                let (dx, dy) = scaled((number("dx", 0.0), number("dy", 0.0)));
                Op::Offset(dx, dy)
            }
            "feMerge" => Op::Merge,
            "feFlood" => Op::Flood(flood()),
            "feBlend" => Op::Composite(match word("mode") {
                None | Some("normal") => Compose::SourceOver,
                Some(mode) => Compose::parse(mode).filter(|o| o.blends()).unwrap_or(Compose::SourceOver),
            }),
            "feComposite" => match word("operator") {
                Some("in") => Op::Composite(Compose::SourceIn),
                Some("out") => Op::Composite(Compose::SourceOut),
                Some("atop") => Op::Composite(Compose::SourceAtop),
                Some("xor") => Op::Composite(Compose::Xor),
                Some("lighter") => Op::Composite(Compose::Lighter),
                Some("arithmetic") => Op::Arithmetic([number("k1", 0.0), number("k2", 0.0), number("k3", 0.0), number("k4", 0.0)]),
                _ => Op::Composite(Compose::SourceOver),
            },
            "feColorMatrix" => {
                let values = list("values", 21);
                let matrix = match word("type") {
                    Some("saturate") if values.len() <= 1 => color_matrix(&Filter::Saturate(values.first().copied().unwrap_or(1.0))),
                    Some("hueRotate") if values.len() <= 1 => color_matrix(&Filter::HueRotate(values.first().copied().unwrap_or(0.0))),
                    Some("luminanceToAlpha") => {
                        let mut m = [0.0; 20];
                        (m[15], m[16], m[17]) = (0.2125, 0.7154, 0.0721);
                        Some(m)
                    }
                    None | Some("matrix") => values.try_into().ok(),
                    _ => None,
                };
                matrix.map_or(Op::Pass, |m| Op::Matrix(Box::new(m)))
            }
            "feComponentTransfer" => {
                let mut t = [SAME; 4];
                for c in p.children.iter().map(|c| &doc.tree.nodes[*c as usize]) {
                    if let Some(k) = ["feFuncR", "feFuncG", "feFuncB", "feFuncA"].iter().position(|f| **f == *c.name) {
                        t[k] = transfer(c);
                    }
                }
                Op::Transfer(Box::new(t))
            }
            "feMorphology" => {
                let (x, y) = scaled(pair("radius", 0.0));
                if x < 0.0 || y < 0.0 || (x == 0.0 && y == 0.0) {
                    return Op::Pass;
                }
                Op::Morphology(word("operator") == Some("dilate"), x, y)
            }
            "feTurbulence" => {
                let (fx, fy) = pair("baseFrequency", 0.0);
                if fx < 0.0 || fy < 0.0 {
                    return Op::Empty;
                }
                let octaves = number("numOctaves", 1.0);
                // The tables of the noise.
                self.spend(8192);
                Op::Turbulence {
                    noise: Rc::new(Noise::new(number("seed", 0.0))),
                    frequency: (fx, fy),
                    octaves: if octaves > 0.0 { (octaves as u32).min(MAX_OCTAVES) } else { 0 },
                    fractal: word("type") == Some("fractalNoise"),
                    stitch: (word("stitchTiles") == Some("stitch")).then_some(area),
                }
            }
            "feDisplacementMap" => {
                let channel = |name: &str| match word(name) {
                    Some("R") => 0,
                    Some("G") => 1,
                    Some("B") => 2,
                    _ => 3,
                };
                let scale = number("scale", 0.0);
                Op::Displace(scaled((scale, scale)), channel("xChannelSelector"), channel("yChannelSelector"))
            }
            "feTile" => Op::Tile,
            "feConvolveMatrix" => {
                let order = match list("order", 2)[..] {
                    [x, y] => (x, y),
                    [x] => (x, x),
                    _ => (3.0, 3.0),
                };
                if !(order.0 >= 1.0 && order.1 >= 1.0 && order.0.fract() == 0.0 && order.1.fract() == 0.0 && order.0 * order.1 <= MAX_KERNEL as f32) {
                    return Op::Empty;
                }
                let order = (order.0 as usize, order.1 as usize);
                let mut kernel = list("kernelMatrix", MAX_KERNEL + 1);
                let target = (number("targetX", (order.0 / 2) as f32), number("targetY", (order.1 / 2) as f32));
                if kernel.len() != order.0 * order.1 || !(target.0 >= 0.0 && target.1 >= 0.0 && target.0 < order.0 as f32 && target.1 < order.1 as f32) {
                    return Op::Empty;
                }
                let sum: f32 = kernel.iter().sum();
                let divisor = match number("divisor", 0.0) {
                    0.0 if sum == 0.0 => 1.0,
                    0.0 => sum,
                    d => d,
                };
                kernel.iter_mut().for_each(|k| *k /= divisor);
                Op::Convolve {
                    order,
                    kernel: kernel.into(),
                    bias: number("bias", 0.0),
                    target: (target.0 as usize, target.1 as usize),
                    edge: match word("edgeMode") {
                        Some("wrap") => EdgeMode::Wrap,
                        Some("none") => EdgeMode::None,
                        _ => EdgeMode::Duplicate,
                    },
                    keep_alpha: word("preserveAlpha") == Some("true"),
                }
            }
            "feDiffuseLighting" | "feSpecularLighting" => {
                let source = p.children.iter().map(|c| &doc.tree.nodes[*c as usize]).find(|c| matches!(&*c.name, "feDistantLight" | "fePointLight" | "feSpotLight"));
                let Some(source) = source else { return Op::Empty };
                let v = |name: &str, default: f32| source.attr(name).and_then(|v| numbers(v, 1).first().copied()).unwrap_or(default);
                let place = |x: &str, y: &str, z: &str| {
                    let (x, y, z) = (v(x, 0.0), v(y, 0.0), v(z, 0.0));
                    match bounds {
                        Some(b) => [b[0] + x * b[2], b[1] + y * b[3], z * ((b[2] * b[2] + b[3] * b[3]) / 2.0).sqrt()],
                        None => [x, y, z],
                    }
                };
                let light = match &*source.name {
                    "feDistantLight" => {
                        let (a, e) = (v("azimuth", 0.0).to_radians(), v("elevation", 0.0).to_radians());
                        Light::Distant([a.cos() * e.cos(), a.sin() * e.cos(), e.sin()])
                    }
                    "fePointLight" => Light::Point(place("x", "y", "z")),
                    _ => {
                        let cone = source.attr("limitingConeAngle").and_then(|v| numbers(v, 1).first().copied()).map_or(-1.0, |a| a.abs().min(90.0).to_radians().cos());
                        Light::Spot(place("x", "y", "z"), place("pointsAtX", "pointsAtY", "pointsAtZ"), v("specularExponent", 1.0).clamp(1.0, 128.0), cone)
                    }
                };
                let specular = &*p.name == "feSpecularLighting";
                let k = number(if specular { "specularConstant" } else { "diffuseConstant" }, 1.0).max(0.0);
                Op::Light {
                    surface: number("surfaceScale", 1.0),
                    k,
                    specular: specular.then(|| number("specularExponent", 1.0).clamp(1.0, 128.0)),
                    light,
                    color: p.spec.lighting_color.as_ref().map_or(Color::WHITE, |c| c.resolve(st.color)),
                }
            }
            "feImage" => self.filter_image(p, area, pixel).unwrap_or(Op::Empty),
            _ => Op::Empty,
        }
    }

    /// The picture of `feImage` in its subregion. A reference to an element has no picture.
    fn filter_image(&mut self, p: &Node, area: [f32; 4], pixel: (f32, f32)) -> Option<Op> {
        let doc = self.doc;
        let picture = doc.pictures.get(p.source()?)?;
        let [x, y, w, h] = area;
        if !(w > 0.0 && h > 0.0) {
            return None;
        }
        let aspect = p.attr("preserveAspectRatio");
        if let Picture::Drawing(_) = picture {
            let (pw, ph) = (w * pixel.0, h * pixel.1);
            let k = (super::MAX_SIDE as f32 / pw.max(ph)).min((super::MAX_PIXELS as f32 / (pw * ph)).sqrt()).min(1.0);
            let (pw, ph) = ((pw * k).ceil().max(1.0) as usize, (ph * k).ceil().max(1.0) as usize);
            let tf = Tf::scale(pw as f32 / w, ph as f32 / h);
            let layer = self.off_screen(pw, ph, |r| r.picture(picture, tf, [0.0, 0.0, w, h], aspect))?;
            let image = Image { width: pw as u32, height: ph as u32, rgba: layer.px };
            return Some(Op::Image(Rc::new(image), Tf::translate(x, y).then(&Tf::scale(w / pw as f32, h / ph as f32)), area));
        }
        let pixels = picture.pixels(self.images)?;
        let (px, pw, ph) = (&pixels.rgba[..], pixels.width as usize, pixels.height as usize);
        self.work = self.work.saturating_sub((pw * ph) as u64 / 2);
        let (place, _) = fit(Some([0.0, 0.0, pw as f32, ph as f32]), aspect, area);
        let image = Image { width: pw as u32, height: ph as u32, rgba: super::server::premultiplied(px) };
        let ((x0, y0), (x1, y1)) = (place.apply(0.0, 0.0), place.apply(pw as f32, ph as f32));
        let (x0, y0, x1, y1) = (x0.max(x), y0.max(y), x1.min(x + w), y1.min(y + h));
        Some(Op::Image(Rc::new(image), place, [x0, y0, x1 - x0, y1 - y0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extreme_values_of_a_line() {
        let mut out = [0; 7];
        let mut scratch = [Vec::new(), Vec::new(), Vec::new()];
        extreme(&[0, 0, 9, 0, 0, 0, 3], 1, true, &mut out, &mut scratch);
        assert_eq!(out, [0, 9, 9, 9, 0, 3, 3]);
        extreme(&[5, 6, 7, 8, 9, 9, 9], 1, false, &mut out, &mut scratch);
        assert_eq!(out, [0, 5, 6, 7, 8, 9, 0]);
        extreme(&[0, 0, 9, 0, 0, 0, 3], 7, true, &mut out, &mut scratch);
        assert_eq!(out, [9; 7]);
    }

    #[test]
    fn the_noise_has_the_tables_of_the_specification() {
        // The random numbers of the specification: the seed 1 gives 1043618065 after 10 000 numbers.
        let mut seed = 1i64;
        for _ in 0..10_000 {
            seed = 16807 * (seed % 127_773) - 2836 * (seed / 127_773);
            if seed <= 0 {
                seed += 2_147_483_647;
            }
        }
        assert_eq!(seed, 1_043_618_065);
        let noise = Noise::new(0.0);
        assert_eq!((noise.lattice.len(), noise.gradient.len()), (514, 514));
        // The noise is zero at the points of the lattice.
        assert_eq!(noise.noise(3.0, 4.0, None), [0.0; 4]);
        assert!(noise.noise(3.4, 4.3, None).iter().any(|v| v.abs() > 0.01));
        // A seed out of range gives a table.
        for seed in [f32::MAX, f32::MIN, f32::NAN, -5.0] {
            assert_eq!(Noise::new(seed).lattice.len(), 514);
        }
    }
}
