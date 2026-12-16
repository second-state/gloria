//! The pixel operations of the filter functions (Filter Effects 1, sections 5 and 13).
//!
//! `apply` is a software implementation of a list of `paint::Filter` functions on an RGBA image. The canvas uses it
//! for `ctx.filter`, and the reference backend uses it for the groups of the display list. A host can use it, or
//! it can map each function to the filters of its own graphics library: `color_matrix` gives the matrix of each
//! color function.
//!
//! The functions operate in the sRGB color space, as the specification says for the filter functions
//! (`color-interpolation-filters` does not apply to them). Each function clamps its result to the range of a
//! color, so a list applies one function after the other.
//!
//! The blur is a Gaussian kernel for a standard deviation below 2 pixels, and three box blurs in each direction
//! from 2 pixels (an approximation, as `feGaussianBlur` permits). At the edge of a shape, the result is within 3 %
//! of the Gaussian function (docs/browser-design.md, section 6, "Filters and blend modes").

use crate::paint::Filter;
use crate::svg::Tf;

/// The largest number of functions of a list that the builder of the display list and the canvas use. The
/// functions after this number are dropped.
pub const MAX_FILTERS: usize = 32;
/// The largest number of pixels of an image that `apply` changes. A larger image stays as it is.
pub const MAX_PIXELS: usize = 8 * 1024 * 1024;
/// The largest standard deviation of a blur in device pixels. A larger value is this value.
pub const MAX_STD_DEV: f32 = 1024.0 / 3.0;
/// The largest distance in device pixels that a drop shadow moves its copy. A longer offset is clamped.
pub const MAX_OFFSET: f32 = 4096.0;

/// The work of `apply` for each pixel, in the units of `canvas::paint::Work` (about one nanosecond each).
/// The conversion of the image to the buffer and back.
pub const CONVERT_WORK: u64 = 16;
/// One color function.
pub const COLOR_WORK: u64 = 12;
/// One blur: three box blurs in two directions on four channels.
pub const BLUR_WORK: u64 = 96;
/// The result of `reach` for a list with an SVG filter.
pub const EVERYWHERE: f32 = 1e6;
/// One drop shadow: the blur of the alpha and the composite.
pub const SHADOW_WORK: u64 = 32;

/// What a blur reads outside of the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Transparent black (`edgeMode="none"`): the filter functions of `filter`.
    Transparent,
    /// The pixels of the image, mirrored at its edges (`edgeMode="mirror"`): `backdrop-filter`.
    Mirror,
}

/// The color matrix of a color function: 4 rows (R, G, B, A) of 5 values. The last value of a row is added.
/// The matrix applies to color values from 0 to 1 without premultiplied alpha, and the result is clamped to
/// 0 to 1. `None` for `Blur`, `DropShadow`, and `Svg`.
pub fn color_matrix(f: &Filter) -> Option<[f32; 20]> {
    let rgb = |m: [f32; 9], offset: f32| {
        [
            m[0], m[1], m[2], 0.0, offset, //
            m[3], m[4], m[5], 0.0, offset, //
            m[6], m[7], m[8], 0.0, offset, //
            0.0, 0.0, 0.0, 1.0, 0.0,
        ]
    };
    let diagonal = |k: f32| [k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, k];
    Some(match *f {
        Filter::Blur(_) | Filter::DropShadow { .. } | Filter::Svg { .. } => return None,
        // `feComponentTransfer` with `type="linear"`: slope `a` and intercept 0.
        Filter::Brightness(a) => rgb(diagonal(a), 0.0),
        // Slope `a` and intercept `0.5 - 0.5 a`.
        Filter::Contrast(a) => rgb(diagonal(a), 0.5 - 0.5 * a),
        // `type="table"` with the values `[a, 1 - a]`.
        Filter::Invert(a) => rgb(diagonal(1.0 - 2.0 * a), a),
        Filter::Opacity(a) => {
            let mut m = rgb(diagonal(1.0), 0.0);
            m[18] = a;
            m
        }
        Filter::Grayscale(a) => {
            let k = 1.0 - a.clamp(0.0, 1.0);
            rgb(
                [
                    0.2126 + 0.7874 * k, 0.7152 - 0.7152 * k, 0.0722 - 0.0722 * k,
                    0.2126 - 0.2126 * k, 0.7152 + 0.2848 * k, 0.0722 - 0.0722 * k,
                    0.2126 - 0.2126 * k, 0.7152 - 0.7152 * k, 0.0722 + 0.9278 * k,
                ],
                0.0,
            )
        }
        Filter::Sepia(a) => {
            let k = 1.0 - a.clamp(0.0, 1.0);
            rgb(
                [
                    0.393 + 0.607 * k, 0.769 - 0.769 * k, 0.189 - 0.189 * k,
                    0.349 - 0.349 * k, 0.686 + 0.314 * k, 0.168 - 0.168 * k,
                    0.272 - 0.272 * k, 0.534 - 0.534 * k, 0.131 + 0.869 * k,
                ],
                0.0,
            )
        }
        // `feColorMatrix` with `type="saturate"`.
        Filter::Saturate(s) => rgb(
            [
                0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s,
                0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s,
                0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s,
            ],
            0.0,
        ),
        // `feColorMatrix` with `type="hueRotate"`.
        Filter::HueRotate(deg) => {
            let (s, c) = deg.to_radians().sin_cos();
            rgb(
                [
                    0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928,
                    0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283,
                    0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072,
                ],
                0.0,
            )
        }
    })
}

/// The standard deviation of a blur in device pixels. `linear` is the linear part `[a, b, c, d]` of the
/// transform from CSS pixels to device pixels.
fn device_std_dev(std_dev: f32, linear: [f32; 4]) -> f32 {
    let scale = (linear[0] * linear[3] - linear[1] * linear[2]).abs().sqrt();
    let s = std_dev * scale;
    if s.is_finite() { s.clamp(0.0, MAX_STD_DEV) } else { 0.0 }
}

/// The offset of a drop shadow in whole device pixels.
fn device_offset(offset: crate::geom::Point, linear: [f32; 4]) -> (i64, i64) {
    let x = linear[0] * offset.x + linear[2] * offset.y;
    let y = linear[1] * offset.x + linear[3] * offset.y;
    let whole = |v: f32| if v.is_finite() { v.clamp(-MAX_OFFSET, MAX_OFFSET).round() as i64 } else { 0 };
    (whole(x), whole(y))
}

/// The distance in device pixels from a pixel of the input to the farthest pixel of the output that it changes.
/// A caller makes the image this much larger than its content, so that a blur or a shadow does not stop at the
/// edge of the image. An SVG filter can change each pixel of the surface: the result is then at least
/// `EVERYWHERE`, and the image is the full surface.
pub fn reach(filters: &[Filter], linear: [f32; 4]) -> f32 {
    filters
        .iter()
        .take(MAX_FILTERS)
        .map(|f| match *f {
            Filter::Blur(s) => 3.0 * device_std_dev(s, linear),
            Filter::DropShadow { offset, std_dev, .. } => {
                let (x, y) = device_offset(offset, linear);
                3.0 * device_std_dev(std_dev, linear) + x.abs().max(y.abs()) as f32
            }
            Filter::Svg { .. } => EVERYWHERE,
            _ => 0.0,
        })
        .sum::<f32>()
        .ceil()
}

/// The work of `apply` for an image of `pixels` pixels, in the units of `canvas::paint::Work`.
pub fn cost(filters: &[Filter], pixels: usize) -> u64 {
    let each: u64 = filters
        .iter()
        .take(MAX_FILTERS)
        .map(|f| match f {
            Filter::Blur(_) => BLUR_WORK,
            Filter::DropShadow { .. } => SHADOW_WORK,
            Filter::Svg { filter, .. } => filter.work(),
            _ => COLOR_WORK,
        })
        .sum();
    (pixels as u64).saturating_mul(CONVERT_WORK + each)
}

/// Applies the filter functions to an image, in order. `rgba` has `width * height` pixels with 8 bits for each
/// channel, with premultiplied alpha if `premultiplied` is true. `matrix` is `[a, b, c, d, e, f]` of `matrix()` of CSS:
/// it maps the coordinates of the `PushEffect` item to the pixels of the image. Only an SVG filter reads `e` and `f`.
/// Only the first `MAX_FILTERS` functions apply.
///
/// Returns false and changes nothing if the image has more than `MAX_PIXELS` pixels or fewer bytes than its size.
pub fn apply(filters: &[Filter], rgba: &mut [u8], width: usize, height: usize, premultiplied: bool, matrix: [f32; 6], edge: Edge) -> bool {
    let linear = [matrix[0], matrix[1], matrix[2], matrix[3]];
    let count = width.saturating_mul(height);
    if count > MAX_PIXELS || rgba.len() < count.saturating_mul(4) {
        return false;
    }
    if filters.is_empty() || count == 0 {
        return true;
    }
    // The buffer has premultiplied values from 0 to 1.
    let mut buf: Vec<[f32; 4]> = rgba[..count * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let c = p.map(|v| v as f32 / 255.0);
            if premultiplied { c } else { [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]] }
        })
        .collect();
    for f in filters.iter().take(MAX_FILTERS) {
        match *f {
            Filter::Blur(s) => blur(&mut buf, width, height, device_std_dev(s, linear), edge),
            Filter::DropShadow { offset, std_dev, color } => {
                let (dx, dy) = device_offset(offset, linear);
                drop_shadow(&mut buf, width, height, device_std_dev(std_dev, linear), dx, dy, color, edge);
            }
            Filter::Opacity(a) => {
                let a = a.clamp(0.0, 1.0);
                buf.iter_mut().for_each(|p| *p = p.map(|v| v * a));
            }
            Filter::Svg { ref filter, origin, zoom } => {
                let [a, b, c, d, e, f] = matrix;
                let user = Tf { a, b, c, d, e, f }.then(&Tf { a: zoom, d: zoom, e: origin.x, f: origin.y, ..Tf::IDENTITY });
                let mut px: Vec<u8> = buf.iter().flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect();
                filter.apply(&mut px, width, height, user);
                buf.iter_mut().zip(px.as_chunks::<4>().0).for_each(|(p, q)| *p = q.map(|v| v as f32 / 255.0));
            }
            ref other => {
                let Some(m) = color_matrix(other) else { continue };
                buf.iter_mut().for_each(|p| *p = matrix_pixel(&m, *p));
            }
        }
    }
    for (out, p) in rgba[..count * 4].as_chunks_mut::<4>().0.iter_mut().zip(&buf) {
        let a = p[3].clamp(0.0, 1.0);
        let c = if premultiplied || a <= 0.0 { *p } else { [p[0] / a, p[1] / a, p[2] / a, a] };
        // A premultiplied channel is not larger than the alpha.
        let top = if premultiplied { a } else { 1.0 };
        *out = [c[0].clamp(0.0, top), c[1].clamp(0.0, top), c[2].clamp(0.0, top), a].map(|v| (v * 255.0 + 0.5) as u8);
    }
    true
}

/// Applies a color matrix to one pixel with premultiplied alpha.
pub(crate) fn matrix_pixel(m: &[f32; 20], p: [f32; 4]) -> [f32; 4] {
    let a = p[3];
    let c = if a > 0.0 { [p[0] / a, p[1] / a, p[2] / a, a] } else { [0.0, 0.0, 0.0, 0.0] };
    let row = |r: usize| (m[r * 5] * c[0] + m[r * 5 + 1] * c[1] + m[r * 5 + 2] * c[2] + m[r * 5 + 3] * c[3] + m[r * 5 + 4]).clamp(0.0, 1.0);
    let out_a = row(3);
    [row(0) * out_a, row(1) * out_a, row(2) * out_a, out_a]
}

/// The sizes of three box filters that together are near to a Gaussian blur with this standard deviation.
/// Each size is an odd number.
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

/// The index of the value at the position `i` of a line of `n` values, or `None` for a transparent pixel.
#[inline]
fn edge_index(i: i64, n: usize, edge: Edge) -> Option<usize> {
    let n = n as i64;
    if (0..n).contains(&i) {
        return Some(i as usize);
    }
    match edge {
        Edge::Transparent => None,
        Edge::Mirror => {
            // The line and its mirror image repeat with a period of two lines.
            let k = i.rem_euclid(2 * n);
            Some(if k < n { k } else { 2 * n - 1 - k } as usize)
        }
    }
}

/// One box filter of `2 r + 1` values along each line of a buffer. `step` is the distance between two values of
/// a line, `stride` the distance between two lines.
#[allow(clippy::too_many_arguments)]
fn box_lines<T: Copy + Default + std::ops::AddAssign + std::ops::SubAssign>(
    values: &mut [T],
    lines: usize,
    length: usize,
    step: usize,
    stride: usize,
    r: usize,
    edge: Edge,
    scale: impl Fn(T) -> T,
) {
    let mut line: Vec<T> = Vec::with_capacity(length);
    let get = |line: &[T], i: i64| edge_index(i, length, edge).map_or(T::default(), |k| line[k]);
    for l in 0..lines {
        line.clear();
        line.extend((0..length).map(|i| values[l * stride + i * step]));
        let r = r as i64;
        let mut sum = T::default();
        for i in -r..=r {
            sum += get(&line, i);
        }
        for i in 0..length as i64 {
            values[l * stride + i as usize * step] = scale(sum);
            sum += get(&line, i + r + 1);
            sum -= get(&line, i - r);
        }
    }
}

/// Four channels that add as one value.
#[derive(Clone, Copy, Default)]
struct Px([f32; 4]);

impl std::ops::AddAssign for Px {
    fn add_assign(&mut self, o: Px) {
        for j in 0..4 {
            self.0[j] += o.0[j];
        }
    }
}

impl std::ops::SubAssign for Px {
    fn sub_assign(&mut self, o: Px) {
        for j in 0..4 {
            self.0[j] -= o.0[j];
        }
    }
}

/// The standard deviation from which three box blurs replace the Gaussian kernel. Below it, the steps of the box
/// sizes are too large (the specification of `feGaussianBlur` permits the box blurs from 2.0).
const BOX_BLUR_FROM: f32 = 2.0;

/// Applies the kernel to each line of `values`. `weigh` multiplies a value by a weight.
#[allow(clippy::too_many_arguments)]
fn kernel_lines<T: Copy + Default + std::ops::AddAssign>(
    values: &mut [T],
    lines: usize,
    length: usize,
    step: usize,
    stride: usize,
    kernel: &[f32],
    edge: Edge,
    weigh: impl Fn(T, f32) -> T,
) {
    let r = (kernel.len() / 2) as i64;
    let mut line: Vec<T> = Vec::with_capacity(length);
    for l in 0..lines {
        line.clear();
        line.extend((0..length).map(|i| values[l * stride + i * step]));
        for i in 0..length as i64 {
            let mut sum = T::default();
            for (j, k) in kernel.iter().enumerate() {
                if let Some(at) = edge_index(i + j as i64 - r, length, edge) {
                    sum += weigh(line[at], *k);
                }
            }
            values[l * stride + i as usize * step] = sum;
        }
    }
}

/// A Gaussian blur of the values of an image with the standard deviation `sigma` in pixels: a Gaussian kernel
/// below `BOX_BLUR_FROM`, and three box blurs in each direction from it.
fn blur_values<T: Copy + Default + std::ops::AddAssign + std::ops::SubAssign>(
    values: &mut [T],
    w: usize,
    h: usize,
    sigma: f32,
    edge: Edge,
    weigh: impl Fn(T, f32) -> T + Copy,
) {
    blur_lines(values, (h, w, 1, w), sigma, edge, weigh);
    blur_lines(values, (w, h, w, 1), sigma, edge, weigh);
}

/// The blur in one direction: the number of lines, the length of a line, the distance of two values of a line, and
/// the distance of two lines.
fn blur_lines<T: Copy + Default + std::ops::AddAssign + std::ops::SubAssign>(
    values: &mut [T],
    (lines, length, step, stride): (usize, usize, usize, usize),
    sigma: f32,
    edge: Edge,
    weigh: impl Fn(T, f32) -> T + Copy,
) {
    if sigma < 0.05 {
        return;
    }
    if sigma < BOX_BLUR_FROM {
        let r = (3.0 * sigma).ceil() as i64;
        let mut kernel: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
        let total: f32 = kernel.iter().sum();
        kernel.iter_mut().for_each(|k| *k /= total);
        kernel_lines(values, lines, length, step, stride, &kernel, edge, weigh);
        return;
    }
    for size in box_sizes(sigma) {
        if size <= 1 {
            continue;
        }
        let k = 1.0 / size as f32;
        box_lines(values, lines, length, step, stride, size / 2, edge, |v| weigh(v, k));
    }
}

/// A Gaussian blur of pixels with 8 bits and premultiplied alpha, with a standard deviation for each axis.
pub(crate) fn blur_pixels(px: &mut [u8], w: usize, h: usize, x: f32, y: f32) {
    let deviation = |v: f32| if v.is_finite() { v.clamp(0.0, MAX_STD_DEV) } else { 0.0 };
    let mut values: Vec<Px> = px.as_chunks::<4>().0.iter().map(|p| Px(p.map(f32::from))).collect();
    let weigh = |p: Px, k: f32| Px(p.0.map(|v| v * k));
    blur_lines(&mut values, (h, w, 1, w), deviation(x), Edge::Transparent, weigh);
    blur_lines(&mut values, (w, h, w, 1), deviation(y), Edge::Transparent, weigh);
    for (out, p) in px.as_chunks_mut::<4>().0.iter_mut().zip(&values) {
        *out = p.0.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8);
    }
}

/// A Gaussian blur with the standard deviation `sigma` in pixels.
fn blur(buf: &mut [[f32; 4]], w: usize, h: usize, sigma: f32, edge: Edge) {
    if sigma < 0.05 {
        return;
    }
    // A slice of `[f32; 4]` and a slice of `Px` have the same values. A copy keeps the code safe.
    let mut values: Vec<Px> = buf.iter().map(|p| Px(*p)).collect();
    blur_values(&mut values, w, h, sigma, edge, |p, k| Px(p.0.map(|v| v * k)));
    for (out, p) in buf.iter_mut().zip(&values) {
        *out = p.0;
    }
}

/// A drop shadow: the alpha of the image, blurred and moved, in the color of the shadow, under the image.
#[allow(clippy::too_many_arguments)]
fn drop_shadow(buf: &mut [[f32; 4]], w: usize, h: usize, sigma: f32, dx: i64, dy: i64, color: crate::geom::Color, edge: Edge) {
    let mut alpha: Vec<f32> = buf.iter().map(|p| p[3]).collect();
    blur_values(&mut alpha, w, h, sigma, edge, |v, k| v * k);
    let ca = color.a as f32 / 255.0;
    let c = [color.r as f32 / 255.0 * ca, color.g as f32 / 255.0 * ca, color.b as f32 / 255.0 * ca, ca];
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x as i64 - dx, y as i64 - dy);
            let a = match (edge_index(sx, w, edge), edge_index(sy, h, edge)) {
                (Some(sx), Some(sy)) => alpha[sy * w + sx],
                _ => 0.0,
            };
            let p = &mut buf[y * w + x];
            let below = 1.0 - p[3];
            for j in 0..4 {
                p[j] += c[j] * a * below;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Color, Point};

    const ID: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    fn one(f: Filter, p: [u8; 4]) -> [u8; 4] {
        let mut px = p.to_vec();
        assert!(apply(&[f], &mut px, 1, 1, false, ID, Edge::Transparent));
        px.try_into().unwrap()
    }

    /// The value of a channel from a matrix row of the specification, rounded as `apply` rounds.
    fn byte(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }

    #[test]
    fn grayscale_uses_the_luminance_coefficients() {
        // grayscale(1) of pure red: each channel is 0.2126.
        let g = byte(0.2126);
        assert_eq!(one(Filter::Grayscale(1.0), [255, 0, 0, 255]), [g, g, g, 255]);
        // grayscale(0.5) of red: R = 0.2126 + 0.7874 * 0.5, G = B = 0.2126 * 0.5.
        let r = one(Filter::Grayscale(0.5), [255, 0, 0, 255]);
        assert_eq!(r, [byte(0.2126 + 0.3937), byte(0.1063), byte(0.1063), 255]);
    }

    #[test]
    fn sepia_saturate_and_hue_rotate_follow_the_matrices() {
        // sepia(1) of white: the sums of the rows, clamped.
        assert_eq!(one(Filter::Sepia(1.0), [255, 255, 255, 255]), [255, byte(0.349 + 0.686 + 0.168), byte(0.272 + 0.534 + 0.131), 255]);
        // saturate(0) of blue: 0.072 in each channel.
        assert_eq!(one(Filter::Saturate(0.0), [0, 0, 255, 255]), [byte(0.072), byte(0.072), byte(0.072), 255]);
        // hue-rotate(180deg) of red: cos = -1, sin = 0.
        assert_eq!(one(Filter::HueRotate(180.0), [255, 0, 0, 255]), [byte(0.213 - 0.787), byte(0.213 + 0.213), byte(0.213 + 0.213), 255]);
        // hue-rotate(360deg) is the identity.
        assert_eq!(one(Filter::HueRotate(360.0), [10, 200, 90, 255]), [10, 200, 90, 255]);
    }

    #[test]
    fn the_transfer_functions() {
        assert_eq!(one(Filter::Invert(1.0), [255, 0, 100, 255]), [0, 255, 155, 255]);
        assert_eq!(one(Filter::Invert(0.5), [255, 0, 100, 255]), [128, 128, 128, 255]);
        assert_eq!(one(Filter::Brightness(0.5), [200, 100, 0, 255]), [100, 50, 0, 255]);
        // Brightness clamps: 2 * 200 is more than 255.
        assert_eq!(one(Filter::Brightness(2.0), [200, 100, 0, 255]), [255, 200, 0, 255]);
        // contrast(0) is middle gray; contrast(2) of 0.25 is 0.
        assert_eq!(one(Filter::Contrast(0.0), [255, 0, 30, 255]), [128, 128, 128, 255]);
        assert_eq!(one(Filter::Contrast(2.0), [64, 191, 128, 255]), [byte(2.0 * 64.0 / 255.0 - 0.5), byte(2.0 * 191.0 / 255.0 - 0.5), byte(2.0 * 128.0 / 255.0 - 0.5), 255]);
        assert_eq!(one(Filter::Opacity(0.5), [10, 20, 30, 200]), [10, 20, 30, 100]);
        // A color function keeps the color of a pixel with alpha (no premultiplied alpha in the matrix).
        assert_eq!(one(Filter::Invert(1.0), [255, 0, 0, 128]), [0, 255, 255, 128]);
    }

    #[test]
    fn a_list_clamps_after_each_function() {
        let mut px = vec![200, 100, 0, 255];
        apply(&[Filter::Brightness(2.0), Filter::Brightness(0.5)], &mut px, 1, 1, false, ID, Edge::Transparent);
        assert_eq!(px, [128, 100, 0, 255]);
    }

    #[test]
    fn premultiplied_pixels_stay_premultiplied() {
        // Half transparent red, premultiplied, and grayscale(1).
        let mut px = vec![128, 0, 0, 128];
        apply(&[Filter::Grayscale(1.0)], &mut px, 1, 1, true, ID, Edge::Transparent);
        assert_eq!(px[3], 128);
        assert!(px[0].abs_diff(byte(0.2126 * 128.0 / 255.0)) <= 1, "{px:?}");
    }

    #[test]
    fn a_blur_spreads_and_keeps_the_sum() {
        let (w, h) = (41, 41);
        let mut px = vec![0u8; w * h * 4];
        for y in 15..26 {
            for x in 15..26 {
                px[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let before: u32 = px.iter().skip(3).step_by(4).map(|a| *a as u32).sum();
        assert!(apply(&[Filter::Blur(3.0)], &mut px, w, h, true, ID, Edge::Transparent));
        let after: u32 = px.iter().skip(3).step_by(4).map(|a| *a as u32).sum();
        assert!(before.abs_diff(after) < before / 50, "{before} {after}");
        let alpha = |x: usize, y: usize| px[(y * w + x) * 4 + 3];
        assert!(alpha(20, 20) > 200);
        // Outside of the square, inside the reach of three standard deviations.
        assert!(alpha(12, 20) > 0 && alpha(12, 20) < 128);
        assert_eq!(alpha(2, 20), 0);
        // The blur is the same in the two directions.
        assert!(alpha(12, 20).abs_diff(alpha(20, 12)) <= 1);
        // The transform scales the blur: two device pixels for each CSS pixel.
        assert_eq!(reach(&[Filter::Blur(3.0)], [2.0, 0.0, 0.0, 2.0]), 18.0);
    }

    #[test]
    fn a_blur_is_near_the_gaussian_function() {
        // The edge of a half plane: the Gaussian function gives 0.5 * erfc(d / (sigma * sqrt 2)) at the distance d.
        // erfc of Abramowitz and Stegun, 7.1.26 (error below 1.5e-7).
        fn erfc(x: f64) -> f64 {
            let t = 1.0 / (1.0 + 0.3275911 * x.abs());
            let poly = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
            let v = poly * (-x * x).exp();
            if x >= 0.0 { v } else { 2.0 - v }
        }
        for sigma in [1.0f32, 2.5, 4.0, 10.0] {
            let (w, h) = (161, 81);
            let mut px = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..80 {
                    px[(y * w + x) * 4 + 3] = 255;
                }
            }
            assert!(apply(&[Filter::Blur(sigma)], &mut px, w, h, true, ID, Edge::Transparent));
            let mut worst = 0.0f64;
            for x in 40..120 {
                let d = x as f64 + 0.5 - 80.0;
                let want = 0.5 * erfc(d / (sigma as f64 * std::f64::consts::SQRT_2));
                let got = px[(40 * w + x) * 4 + 3] as f64 / 255.0;
                worst = worst.max((got - want).abs());
            }
            assert!(worst < 0.03, "sigma {sigma}: {worst}");
        }
    }

    #[test]
    fn a_mirror_edge_keeps_a_uniform_image() {
        let mut px = [40u8, 80, 120, 255].repeat(16);
        apply(&[Filter::Blur(5.0)], &mut px, 4, 4, true, ID, Edge::Mirror);
        assert!(px.as_chunks::<4>().0.iter().all(|p| p == &[40, 80, 120, 255]), "{px:?}");
        // With a transparent edge the corners lose alpha.
        let mut px = [40u8, 80, 120, 255].repeat(16);
        apply(&[Filter::Blur(5.0)], &mut px, 4, 4, true, ID, Edge::Transparent);
        assert!(px[3] < 128);
    }

    #[test]
    fn a_drop_shadow_is_under_the_image_at_its_offset() {
        let (w, h) = (10, 4);
        let mut px = vec![0u8; w * h * 4];
        px[(w + 1) * 4..(w + 1) * 4 + 4].copy_from_slice(&[0, 255, 0, 255]);
        let shadow = Filter::DropShadow { offset: Point::new(3.0, 1.0), std_dev: 0.0, color: Color::rgb(255, 0, 0) };
        assert!(apply(&[shadow.clone()], &mut px, w, h, false, ID, Edge::Transparent));
        assert_eq!(px[(w + 1) * 4..(w + 1) * 4 + 4], [0, 255, 0, 255]);
        assert_eq!(px[(2 * w + 4) * 4..(2 * w + 4) * 4 + 4], [255, 0, 0, 255]);
        assert_eq!(px[(2 * w + 5) * 4 + 3], 0);
        // The transform moves the offset.
        assert_eq!(reach(&[shadow], [0.0, 2.0, -2.0, 0.0]), 6.0);
    }

    #[test]
    fn the_limits() {
        let mut px = vec![1u8; 4];
        assert!(!apply(&[Filter::Invert(1.0)], &mut px, MAX_PIXELS + 1, 1, false, ID, Edge::Transparent));
        assert_eq!(px, [1, 1, 1, 1]);
        const LINEAR: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
        assert_eq!(device_std_dev(1e9, LINEAR), MAX_STD_DEV);
        assert_eq!(device_std_dev(f32::NAN, LINEAR), 0.0);
        assert_eq!(device_offset(Point::new(1e9, -1e9), LINEAR), (4096, -4096));
        let many = vec![Filter::Blur(1.0); 100];
        assert_eq!(cost(&many, 10), 10 * (CONVERT_WORK + MAX_FILTERS as u64 * BLUR_WORK));
    }
}
