//! The lossy format of WebP: one key frame of VP8 (RFC 6386).
//!
//! The decoder makes the full Y, U, and V planes without the loop filter, then it filters the planes, then it
//! makes the RGB pixels. The intra prediction of VP8 reads pixels that the loop filter did not change, so this
//! order needs no copy of the edges of the macroblocks.
//!
//! The results are the same as the results of the reference decoder (libwebp) with its default options.

use super::tables::{AC_QUANT, BMODE_PROBS, COEFF_PROBS, COEFF_UPDATE_PROBS, DC_QUANT};

/// The boolean decoder (RFC 6386, section 7). After the end of the data it reads zero bits.
struct Bool<'a> {
    data: &'a [u8],
    at: usize,
    value: u64,
    /// The range minus 1: 127 to 254.
    range: u32,
    /// The number of bits of `value` below the 8 bits that the decoder compares with the split.
    bits: i32,
    /// The number of zero bytes that the reader added after the end of the data.
    padding: usize,
}

impl<'a> Bool<'a> {
    fn new(data: &'a [u8]) -> Bool<'a> {
        Bool { data, at: 0, value: 0, range: 254, bits: -8, padding: 0 }
    }

    #[cold]
    fn load_slow(&mut self) {
        match self.data.get(self.at) {
            Some(byte) => {
                self.value = self.value << 8 | *byte as u64;
                self.at += 1;
            }
            None => {
                self.value <<= 8;
                self.padding = self.padding.saturating_add(1);
            }
        }
        self.bits += 8;
    }

    /// Adds bytes to `value`. Before the call, `value` is less than 256.
    #[inline]
    fn load(&mut self) {
        if let Some(b) = self.data.get(self.at..self.at + 4) {
            self.value = self.value << 32 | u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64;
            self.at += 4;
            self.bits += 32;
        } else {
            self.load_slow();
        }
    }

    /// Reads one bit. `probability / 256` is the probability that the bit is 0.
    #[inline]
    fn bit(&mut self, probability: u8) -> bool {
        if self.bits < 0 {
            self.load();
        }
        let position = self.bits as u32;
        let split = (self.range * probability as u32) >> 8;
        let bit = (self.value >> position) as u32 > split;
        let mut range = if bit {
            self.value -= ((split + 1) as u64) << position;
            self.range - split
        } else {
            split + 1
        };
        // `range` is 1 to 255 here. The shift makes it 128 or more.
        let shift = range.leading_zeros() - 24;
        range <<= shift;
        self.bits -= shift as i32;
        self.range = range - 1;
        bit
    }

    #[inline]
    fn flag(&mut self) -> bool {
        self.bit(128)
    }

    /// Reads a number of `count` bits. The first bit is the highest bit.
    fn literal(&mut self, count: u32) -> i32 {
        (0..count).fold(0, |value, _| value << 1 | self.bit(128) as i32)
    }

    /// Reads a number of `count` bits and its sign.
    fn signed(&mut self, count: u32) -> i32 {
        let value = self.literal(count);
        if self.flag() { -value } else { value }
    }

    /// Reads a flag and, if it is set, a signed number.
    fn optional_signed(&mut self, count: u32) -> i32 {
        if self.flag() { self.signed(count) } else { 0 }
    }

    /// True if the data ended before the decoder had the bits that it needed. A stream that is complete can
    /// make the reader add one byte.
    fn ended(&self) -> bool {
        self.padding > 1
    }
}

// The intra prediction modes. The modes of a macroblock have the numbers of the equal modes of a subblock.
const DC_PRED: u8 = 0;
const TM_PRED: u8 = 1;
const V_PRED: u8 = 2;
const H_PRED: u8 = 3;
const LD_PRED: u8 = 4;
const RD_PRED: u8 = 5;
const VR_PRED: u8 = 6;
const VL_PRED: u8 = 7;
const HD_PRED: u8 = 8;
/// The macroblock predicts each subblock with its own mode.
const B_PRED: u8 = 10;

/// The tree of the mode of a subblock (RFC 6386, section 11.2). A value that is zero or negative is a mode.
const BMODE_TREE: [i8; 18] = [0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9];

/// The position of each coefficient of the stream in a block.
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// The band of each coefficient position. The last entry is for the position after the last coefficient.
const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];

/// The probabilities of the extra bits of the large coefficient categories 3 to 6.
const CATEGORY_3: [u8; 3] = [173, 148, 140];
const CATEGORY_4: [u8; 4] = [176, 155, 140, 135];
const CATEGORY_5: [u8; 5] = [180, 157, 141, 134, 130];
const CATEGORY_6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

/// The steps of the coefficients of one segment.
#[derive(Clone, Copy, Default)]
struct Quant {
    y1: [i32; 2],
    y2: [i32; 2],
    uv: [i32; 2],
}

/// The loop filter values of one macroblock.
#[derive(Clone, Copy, Default)]
struct FilterInfo {
    /// 0: the macroblock has no filter.
    limit: u8,
    inner_limit: u8,
    high_variance: u8,
    /// The filter changes the edges between the subblocks too.
    inner: bool,
}

/// Reads the coefficients of one block from the position `first`. Returns the position after the last
/// coefficient that is not zero (or 16 if zeros go to the end of the block).
fn read_coefficients(br: &mut Bool<'_>, probs: &[u8; 1056], kind: usize, context: usize, steps: [i32; 2], first: usize, out: &mut [i16]) -> usize {
    let at = |n: usize, context: usize| ((kind * 8 + BANDS[n]) * 3 + context) * 11;
    let mut n = first;
    let mut p = at(n, context);
    while n < 16 {
        if !br.bit(probs[p]) {
            return n;
        }
        while !br.bit(probs[p + 1]) {
            n += 1;
            if n == 16 {
                return 16;
            }
            p = at(n, 0);
        }
        let (value, next_context) = if !br.bit(probs[p + 2]) { (1, 1) } else { (large_value(br, &probs[p..p + 11]), 2) };
        let value = if br.flag() { -value } else { value };
        // The reference decoder keeps a coefficient in 16 bits.
        out[ZIGZAG[n]] = (value * steps[(n > 0) as usize]) as i16;
        n += 1;
        p = at(n, next_context);
    }
    16
}

/// Reads a coefficient that is 2 or more.
fn large_value(br: &mut Bool<'_>, p: &[u8]) -> i32 {
    if !br.bit(p[3]) {
        if !br.bit(p[4]) {
            return 2;
        }
        return 3 + br.bit(p[5]) as i32;
    }
    if !br.bit(p[6]) {
        if !br.bit(p[7]) {
            return 5 + br.bit(159) as i32;
        }
        let high = br.bit(165) as i32;
        return 7 + 2 * high + br.bit(145) as i32;
    }
    let bit1 = br.bit(p[8]) as usize;
    let bit0 = br.bit(p[9 + bit1]) as usize;
    let category = 2 * bit1 + bit0;
    let table: &[u8] = match category {
        0 => &CATEGORY_3,
        1 => &CATEGORY_4,
        2 => &CATEGORY_5,
        _ => &CATEGORY_6,
    };
    let extra = table.iter().fold(0, |value, probability| value << 1 | br.bit(*probability) as i32);
    extra + 3 + (8 << category)
}

/// The inverse Walsh-Hadamard transform: it gives the DC coefficient of each of the 16 luma blocks.
fn inverse_wht(input: &[i16; 16], coefficients: &mut [i16; 384]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let (a0, a1) = (input[i] as i32 + input[12 + i] as i32, input[4 + i] as i32 + input[8 + i] as i32);
        let (a2, a3) = (input[4 + i] as i32 - input[8 + i] as i32, input[i] as i32 - input[12 + i] as i32);
        tmp[i] = a0 + a1;
        tmp[8 + i] = a0 - a1;
        tmp[4 + i] = a3 + a2;
        tmp[12 + i] = a3 - a2;
    }
    for i in 0..4 {
        let dc = tmp[i * 4] + 3;
        let (a0, a1) = (dc + tmp[3 + i * 4], tmp[1 + i * 4] + tmp[2 + i * 4]);
        let (a2, a3) = (tmp[1 + i * 4] - tmp[2 + i * 4], dc - tmp[3 + i * 4]);
        coefficients[i * 64] = ((a0 + a1) >> 3) as i16;
        coefficients[i * 64 + 16] = ((a3 + a2) >> 3) as i16;
        coefficients[i * 64 + 32] = ((a0 - a1) >> 3) as i16;
        coefficients[i * 64 + 48] = ((a3 - a2) >> 3) as i16;
    }
}

#[inline]
fn mul1(a: i32) -> i32 {
    ((a as i64 * 20091) >> 16) as i32 + a
}

#[inline]
fn mul2(a: i32) -> i32 {
    ((a as i64 * 35468) >> 16) as i32
}

/// The inverse DCT of one block. It adds the result to the 4 by 4 pixels at `at`.
fn inverse_dct_add(input: &[i16], buffer: &mut [u8], at: usize, stride: usize) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let (in0, in1, in2, in3) = (input[i] as i32, input[4 + i] as i32, input[8 + i] as i32, input[12 + i] as i32);
        let (a, b) = (in0 + in2, in0 - in2);
        let (c, d) = (mul2(in1) - mul1(in3), mul1(in1) + mul2(in3));
        tmp[i * 4] = a + d;
        tmp[i * 4 + 1] = b + c;
        tmp[i * 4 + 2] = b - c;
        tmp[i * 4 + 3] = a - d;
    }
    for i in 0..4 {
        let dc = tmp[i] + 4;
        let (a, b) = (dc + tmp[8 + i], dc - tmp[8 + i]);
        let (c, d) = (mul2(tmp[4 + i]) - mul1(tmp[12 + i]), mul1(tmp[4 + i]) + mul2(tmp[12 + i]));
        let row = &mut buffer[at + i * stride..at + i * stride + 4];
        for (pixel, value) in row.iter_mut().zip([a + d, b + c, b - c, a - d]) {
            *pixel = (*pixel as i32 + (value >> 3)).clamp(0, 255) as u8;
        }
    }
}

#[inline]
fn avg2(a: u8, b: u8) -> u8 {
    ((a as u32 + b as u32 + 1) >> 1) as u8
}

#[inline]
fn avg3(a: u8, b: u8, c: u8) -> u8 {
    ((a as u32 + 2 * b as u32 + c as u32 + 2) >> 2) as u8
}

/// Predicts the 4 by 4 pixels at `at` from the row above (with 4 more pixels at the right) and the column at the left.
fn predict_subblock(buffer: &mut [u8], at: usize, stride: usize, mode: u8) {
    let top = at - stride;
    let x = buffer[top - 1];
    let [a, b, c, d, e, f, g, h] = [buffer[top], buffer[top + 1], buffer[top + 2], buffer[top + 3], buffer[top + 4], buffer[top + 5], buffer[top + 6], buffer[top + 7]];
    let [i, j, k, l] = [buffer[at - 1], buffer[at + stride - 1], buffer[at + 2 * stride - 1], buffer[at + 3 * stride - 1]];
    // `out[row][column]`.
    let out: [[u8; 4]; 4] = match mode {
        DC_PRED => {
            let sum: u32 = [a, b, c, d, i, j, k, l].iter().map(|v| *v as u32).sum();
            [[((sum + 4) >> 3) as u8; 4]; 4]
        }
        TM_PRED => {
            let pixel = |left: u8, above: u8| (left as i32 + above as i32 - x as i32).clamp(0, 255) as u8;
            [i, j, k, l].map(|left| [a, b, c, d].map(|above| pixel(left, above)))
        }
        V_PRED => [[avg3(x, a, b), avg3(a, b, c), avg3(b, c, d), avg3(c, d, e)]; 4],
        H_PRED => [[avg3(x, i, j); 4], [avg3(i, j, k); 4], [avg3(j, k, l); 4], [avg3(k, l, l); 4]],
        LD_PRED => {
            let v = [avg3(a, b, c), avg3(b, c, d), avg3(c, d, e), avg3(d, e, f), avg3(e, f, g), avg3(f, g, h), avg3(g, h, h)];
            [[v[0], v[1], v[2], v[3]], [v[1], v[2], v[3], v[4]], [v[2], v[3], v[4], v[5]], [v[3], v[4], v[5], v[6]]]
        }
        RD_PRED => {
            let v = [avg3(j, k, l), avg3(i, j, k), avg3(x, i, j), avg3(a, x, i), avg3(b, a, x), avg3(c, b, a), avg3(d, c, b)];
            [[v[3], v[4], v[5], v[6]], [v[2], v[3], v[4], v[5]], [v[1], v[2], v[3], v[4]], [v[0], v[1], v[2], v[3]]]
        }
        VR_PRED => [
            [avg2(x, a), avg2(a, b), avg2(b, c), avg2(c, d)],
            [avg3(i, x, a), avg3(x, a, b), avg3(a, b, c), avg3(b, c, d)],
            [avg3(j, i, x), avg2(x, a), avg2(a, b), avg2(b, c)],
            [avg3(k, j, i), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
        ],
        VL_PRED => [
            [avg2(a, b), avg2(b, c), avg2(c, d), avg2(d, e)],
            [avg3(a, b, c), avg3(b, c, d), avg3(c, d, e), avg3(d, e, f)],
            [avg2(b, c), avg2(c, d), avg2(d, e), avg3(e, f, g)],
            [avg3(b, c, d), avg3(c, d, e), avg3(d, e, f), avg3(f, g, h)],
        ],
        HD_PRED => [
            [avg2(i, x), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
            [avg2(j, i), avg3(j, i, x), avg2(i, x), avg3(i, x, a)],
            [avg2(k, j), avg3(k, j, i), avg2(j, i), avg3(j, i, x)],
            [avg2(l, k), avg3(l, k, j), avg2(k, j), avg3(k, j, i)],
        ],
        // The mode "horizontal up".
        _ => [
            [avg2(i, j), avg3(i, j, k), avg2(j, k), avg3(j, k, l)],
            [avg2(j, k), avg3(j, k, l), avg2(k, l), avg3(k, l, l)],
            [avg2(k, l), avg3(k, l, l), l, l],
            [l, l, l, l],
        ],
    };
    for (row, values) in out.iter().enumerate() {
        buffer[at + row * stride..at + row * stride + 4].copy_from_slice(values);
    }
}

/// Predicts the square of `size` pixels at `at` (a luma macroblock or a chroma block).
fn predict_block(buffer: &mut [u8], at: usize, stride: usize, size: usize, mode: u8, has_top: bool, has_left: bool) {
    let top = at - stride;
    match mode {
        DC_PRED => {
            let above: u32 = buffer[top..top + size].iter().map(|v| *v as u32).sum();
            let left: u32 = (0..size).map(|row| buffer[at + row * stride - 1] as u32).sum();
            let shift = size.trailing_zeros();
            let value = match (has_top, has_left) {
                (true, true) => (above + left + size as u32) >> (shift + 1),
                (true, false) => (above + size as u32 / 2) >> shift,
                (false, true) => (left + size as u32 / 2) >> shift,
                (false, false) => 128,
            };
            for row in 0..size {
                buffer[at + row * stride..at + row * stride + size].fill(value as u8);
            }
        }
        V_PRED => {
            for row in 0..size {
                buffer.copy_within(top..top + size, at + row * stride);
            }
        }
        H_PRED => {
            for row in 0..size {
                let left = buffer[at + row * stride - 1];
                buffer[at + row * stride..at + row * stride + size].fill(left);
            }
        }
        _ => {
            let corner = buffer[top - 1] as i32;
            for row in 0..size {
                let left = buffer[at + row * stride - 1] as i32;
                for column in 0..size {
                    buffer[at + row * stride + column] = (left + buffer[top + column] as i32 - corner).clamp(0, 255) as u8;
                }
            }
        }
    }
}

/// The pixels of one edge for the loop filter: `q0` is at `at`, and `step` is the distance to the next pixel
/// across the edge.
#[inline]
fn simple_threshold(p: &[u8], at: usize, step: usize, threshold: i32) -> bool {
    let (p1, p0, q0, q1) = (p[at - 2 * step] as i32, p[at - step] as i32, p[at] as i32, p[at + step] as i32);
    4 * (p0 - q0).abs() + (p1 - q1).abs() <= threshold
}

#[inline]
fn normal_threshold(p: &[u8], at: usize, step: usize, threshold: i32, inner: i32) -> bool {
    let (p3, p2, p1, p0) = (p[at - 4 * step] as i32, p[at - 3 * step] as i32, p[at - 2 * step] as i32, p[at - step] as i32);
    let (q0, q1, q2, q3) = (p[at] as i32, p[at + step] as i32, p[at + 2 * step] as i32, p[at + 3 * step] as i32);
    4 * (p0 - q0).abs() + (p1 - q1).abs() <= threshold
        && (p3 - p2).abs() <= inner
        && (p2 - p1).abs() <= inner
        && (p1 - p0).abs() <= inner
        && (q3 - q2).abs() <= inner
        && (q2 - q1).abs() <= inner
        && (q1 - q0).abs() <= inner
}

#[inline]
fn high_variance(p: &[u8], at: usize, step: usize, threshold: i32) -> bool {
    let (p1, p0, q0, q1) = (p[at - 2 * step] as i32, p[at - step] as i32, p[at] as i32, p[at + step] as i32);
    (p1 - p0).abs() > threshold || (q1 - q0).abs() > threshold
}

#[inline]
fn clamp8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

/// The filter that changes 2 pixels and reads 4 pixels.
#[inline]
fn filter2(p: &mut [u8], at: usize, step: usize) {
    let (p1, p0, q0, q1) = (p[at - 2 * step] as i32, p[at - step] as i32, p[at] as i32, p[at + step] as i32);
    let a = 3 * (q0 - p0) + (p1 - q1).clamp(-128, 127);
    let a1 = ((a + 4) >> 3).clamp(-16, 15);
    let a2 = ((a + 3) >> 3).clamp(-16, 15);
    p[at - step] = clamp8(p0 + a2);
    p[at] = clamp8(q0 - a1);
}

/// The filter that changes 4 pixels.
#[inline]
fn filter4(p: &mut [u8], at: usize, step: usize) {
    let (p1, p0, q0, q1) = (p[at - 2 * step] as i32, p[at - step] as i32, p[at] as i32, p[at + step] as i32);
    let a = 3 * (q0 - p0);
    let a1 = ((a + 4) >> 3).clamp(-16, 15);
    let a2 = ((a + 3) >> 3).clamp(-16, 15);
    let a3 = (a1 + 1) >> 1;
    p[at - 2 * step] = clamp8(p1 + a3);
    p[at - step] = clamp8(p0 + a2);
    p[at] = clamp8(q0 - a1);
    p[at + step] = clamp8(q1 - a3);
}

/// The filter that changes 6 pixels.
#[inline]
fn filter6(p: &mut [u8], at: usize, step: usize) {
    let (p2, p1, p0) = (p[at - 3 * step] as i32, p[at - 2 * step] as i32, p[at - step] as i32);
    let (q0, q1, q2) = (p[at] as i32, p[at + step] as i32, p[at + 2 * step] as i32);
    let a = (3 * (q0 - p0) + (p1 - q1).clamp(-128, 127)).clamp(-128, 127);
    let a1 = (27 * a + 63) >> 7;
    let a2 = (18 * a + 63) >> 7;
    let a3 = (9 * a + 63) >> 7;
    p[at - 3 * step] = clamp8(p2 + a3);
    p[at - 2 * step] = clamp8(p1 + a2);
    p[at - step] = clamp8(p0 + a1);
    p[at] = clamp8(q0 - a1);
    p[at + step] = clamp8(q1 - a2);
    p[at + 2 * step] = clamp8(q2 - a3);
}

/// The simple filter for one edge of `count` pixels. `along` is the distance between two pixels of the edge.
fn simple_edge(p: &mut [u8], at: usize, step: usize, along: usize, count: usize, limit: i32) {
    let threshold = 2 * limit + 1;
    for i in 0..count {
        let at = at + i * along;
        if simple_threshold(p, at, step, threshold) {
            filter2(p, at, step);
        }
    }
}

/// The normal filter for one edge. `macroblock` is true for an edge between two macroblocks.
#[allow(clippy::too_many_arguments)]
fn normal_edge(p: &mut [u8], at: usize, step: usize, along: usize, count: usize, limit: i32, info: &FilterInfo, macroblock: bool) {
    let threshold = 2 * limit + 1;
    for i in 0..count {
        let at = at + i * along;
        if normal_threshold(p, at, step, threshold, info.inner_limit as i32) {
            if high_variance(p, at, step, info.high_variance as i32) {
                filter2(p, at, step);
            } else if macroblock {
                filter6(p, at, step);
            } else {
                filter4(p, at, step);
            }
        }
    }
}

/// The planes of a decoded frame.
pub(super) struct Frame {
    pub(super) width: usize,
    /// The number of pixel rows that the data has. It is less than the height if the data ends early.
    pub(super) rows: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    /// The width of the luma plane: a multiple of 16. The chroma planes have half of it.
    stride: usize,
}

/// Reads the width and the height from the header of a VP8 key frame.
pub(super) fn size(data: &[u8]) -> Option<(usize, usize)> {
    if data.len() < 10 || data[0] & 1 != 0 || data[3..6] != [0x9D, 0x01, 0x2A] {
        return None;
    }
    let width = (u16::from_le_bytes([data[6], data[7]]) & 0x3FFF) as usize;
    let height = (u16::from_le_bytes([data[8], data[9]]) & 0x3FFF) as usize;
    (width > 0 && height > 0).then_some((width, height))
}

/// The state of the decoder that the macroblocks of a frame share.
struct Decoder {
    /// Each macroblock has the number of its segment. Without it, each macroblock is in the segment 0.
    update_map: bool,
    segment_probs: [u8; 3],
    quant: [Quant; 4],
    /// The filter values for each segment, for a macroblock with one mode and for one with subblock modes.
    filters: [[FilterInfo; 2]; 4],
    simple_filter: bool,
    filter_on: bool,
    coefficient_probs: [u8; 1056],
    skip_prob: Option<u8>,
    /// The modes of the bottom subblocks of the macroblocks above.
    top_modes: Vec<u8>,
    left_modes: [u8; 4],
    /// For each macroblock above: 1 if the bottom block of a column has a coefficient (4 luma columns, 2 U, 2 V),
    /// and the same for the Y2 block.
    top_nonzero: Vec<[u8; 9]>,
    left_nonzero: [u8; 9],
    filter_info: Vec<FilterInfo>,
}

/// The values of one macroblock.
struct Macroblock {
    /// The luma mode, or `B_PRED`.
    luma: u8,
    sub_modes: [u8; 16],
    chroma: u8,
    segment: usize,
    skip: bool,
    coefficients: [i16; 384],
    /// One bit for each of the 24 blocks: the block has a coefficient that is not zero.
    nonzero: u32,
}

/// The stride of the work buffers of a macroblock. A buffer has one row above the block and one column at the
/// left; the luma buffer has 4 more pixels at the right of the row above.
const WORK: usize = 32;

/// Decodes a VP8 key frame. The caller made sure that the size is in the limit.
pub(super) fn decode(data: &[u8]) -> Option<Frame> {
    let (width, height) = size(data)?;
    let tag = data[0] as usize | (data[1] as usize) << 8 | (data[2] as usize) << 16;
    // The bits 1 to 3 are the version. The versions 0 to 3 are valid; a key frame has the same data in each.
    if (tag >> 1) & 7 > 3 {
        return None;
    }
    let rest = &data[10..];
    let first_size = tag >> 5;
    let first = rest.get(..first_size)?;
    let rest = &rest[first_size..];
    let mut br = Bool::new(first);
    // The color space and the clamping type: the reference decoder does not use them.
    br.literal(2);
    let segments_enabled = br.flag();
    let (mut update_map, mut absolute) = (false, false);
    let (mut segment_quant, mut segment_filter, mut segment_probs) = ([0i32; 4], [0i32; 4], [255u8; 3]);
    if segments_enabled {
        update_map = br.flag();
        if br.flag() {
            absolute = br.flag();
            for value in &mut segment_quant {
                *value = br.optional_signed(7);
            }
            for value in &mut segment_filter {
                *value = br.optional_signed(6);
            }
        }
        if update_map {
            for probability in &mut segment_probs {
                *probability = if br.flag() { br.literal(8) as u8 } else { 255 };
            }
        }
    }
    let simple_filter = br.flag();
    let filter_level = br.literal(6);
    let sharpness = br.literal(3);
    let (mut use_delta, mut ref_delta, mut mode_delta) = (false, [0i32; 4], [0i32; 4]);
    if br.flag() {
        use_delta = true;
        if br.flag() {
            for value in ref_delta.iter_mut().chain(mode_delta.iter_mut()) {
                if br.flag() {
                    *value = br.signed(6);
                }
            }
        }
    }
    let partition_count = 1usize << br.literal(2);
    let base_quant = br.literal(7);
    let y1_dc = br.optional_signed(4);
    let y2_dc = br.optional_signed(4);
    let y2_ac = br.optional_signed(4);
    let uv_dc = br.optional_signed(4);
    let uv_ac = br.optional_signed(4);
    let mut quant = [Quant::default(); 4];
    for (segment, q) in quant.iter_mut().enumerate() {
        let base = match (segments_enabled, absolute) {
            (false, _) => base_quant,
            (true, true) => segment_quant[segment],
            (true, false) => segment_quant[segment] + base_quant,
        };
        let dc = |delta: i32, max: i32| DC_QUANT[(base + delta).clamp(0, max) as usize] as i32;
        let ac = |delta: i32| AC_QUANT[(base + delta).clamp(0, 127) as usize] as i32;
        q.y1 = [dc(y1_dc, 127), ac(0)];
        q.y2 = [dc(y2_dc, 127) * 2, (ac(y2_ac) * 155 / 100).max(8)];
        q.uv = [dc(uv_dc, 117), ac(uv_ac)];
    }
    let mut filters = [[FilterInfo::default(); 2]; 4];
    for (segment, pair) in filters.iter_mut().enumerate() {
        let base = match (segments_enabled, absolute) {
            (false, _) => filter_level,
            (true, true) => segment_filter[segment],
            (true, false) => segment_filter[segment] + filter_level,
        };
        for (sub_modes, info) in pair.iter_mut().enumerate() {
            let mut level = base;
            if use_delta {
                level += ref_delta[0];
                if sub_modes == 1 {
                    level += mode_delta[0];
                }
            }
            let level = level.clamp(0, 63);
            if level > 0 {
                let mut inner = level;
                if sharpness > 0 {
                    inner >>= if sharpness > 4 { 2 } else { 1 };
                    inner = inner.min(9 - sharpness);
                }
                let inner = inner.max(1);
                *info = FilterInfo {
                    limit: (2 * level + inner) as u8,
                    inner_limit: inner as u8,
                    high_variance: if level >= 40 { 2 } else if level >= 15 { 1 } else { 0 },
                    inner: sub_modes == 1,
                };
            }
        }
    }
    // The flag that says that the probabilities stay for the next frame. A picture has one frame.
    br.flag();
    let mut coefficient_probs = COEFF_PROBS;
    for (probability, update) in coefficient_probs.iter_mut().zip(COEFF_UPDATE_PROBS) {
        if br.bit(update) {
            *probability = br.literal(8) as u8;
        }
    }
    let skip_prob = if br.flag() { Some(br.literal(8) as u8) } else { None };
    if br.ended() {
        return None;
    }
    // The sizes of the token partitions, 3 bytes each. The last partition has the rest of the data.
    let sizes = rest.get(..3 * (partition_count - 1))?;
    let mut rest = &rest[sizes.len()..];
    let mut partitions = Vec::with_capacity(partition_count);
    for size in sizes.as_chunks::<3>().0 {
        let size = (size[0] as usize | (size[1] as usize) << 8 | (size[2] as usize) << 16).min(rest.len());
        partitions.push(Bool::new(&rest[..size]));
        rest = &rest[size..];
    }
    partitions.push(Bool::new(rest));

    let (mb_width, mb_height) = (width.div_ceil(16), height.div_ceil(16));
    let stride = mb_width * 16;
    let mut frame = Frame {
        width,
        rows: 0,
        y: vec![0; stride * mb_height * 16],
        u: vec![0; stride / 2 * mb_height * 8],
        v: vec![0; stride / 2 * mb_height * 8],
        stride,
    };
    let mut decoder = Decoder {
        update_map,
        segment_probs,
        quant,
        filters,
        simple_filter,
        filter_on: filter_level > 0,
        coefficient_probs,
        skip_prob,
        top_modes: vec![DC_PRED; mb_width * 4],
        left_modes: [DC_PRED; 4],
        top_nonzero: vec![[0; 9]; mb_width],
        left_nonzero: [0; 9],
        filter_info: vec![FilterInfo::default(); mb_width * mb_height],
    };
    let mut mb = Macroblock { luma: DC_PRED, sub_modes: [DC_PRED; 16], chroma: DC_PRED, segment: 0, skip: false, coefficients: [0; 384], nonzero: 0 };
    let mut done = 0;
    for mb_y in 0..mb_height {
        let tokens = &mut partitions[mb_y & (partition_count - 1)];
        decoder.left_modes = [DC_PRED; 4];
        decoder.left_nonzero = [0; 9];
        for mb_x in 0..mb_width {
            decoder.read_modes(&mut br, mb_x, &mut mb);
            decoder.read_residual(tokens, mb_x, &mut mb);
            reconstruct(&mut frame, mb_x, mb_y, mb_width, &mb);
            let mut info = decoder.filters[mb.segment][(mb.luma == B_PRED) as usize];
            info.inner |= mb.nonzero != 0;
            decoder.filter_info[mb_y * mb_width + mb_x] = info;
        }
        // A row whose data ended early is not a part of the picture.
        if br.ended() || tokens.ended() {
            break;
        }
        done = mb_y + 1;
    }
    if done == 0 {
        return None;
    }
    if decoder.filter_on {
        for mb_y in 0..done {
            for mb_x in 0..mb_width {
                loop_filter(&mut frame, mb_x, mb_y, &decoder.filter_info[mb_y * mb_width + mb_x], decoder.simple_filter);
            }
        }
    }
    frame.rows = (done * 16).min(height);
    Some(frame)
}

impl Decoder {
    /// Reads the segment, the skip flag, and the prediction modes of a macroblock (RFC 6386, sections 9.3, 9.11, 11).
    fn read_modes(&mut self, br: &mut Bool<'_>, mb_x: usize, mb: &mut Macroblock) {
        mb.segment = 0;
        if self.update_map {
            let p = self.segment_probs;
            mb.segment = if !br.bit(p[0]) { br.bit(p[1]) as usize } else { 2 + br.bit(p[2]) as usize };
        }
        mb.skip = self.skip_prob.is_some_and(|p| br.bit(p));
        let top = &mut self.top_modes[mb_x * 4..mb_x * 4 + 4];
        if br.bit(145) {
            mb.luma = if br.bit(156) {
                if br.bit(128) { TM_PRED } else { H_PRED }
            } else if br.bit(163) {
                V_PRED
            } else {
                DC_PRED
            };
            top.fill(mb.luma);
            self.left_modes = [mb.luma; 4];
        } else {
            mb.luma = B_PRED;
            for (row, left_mode) in self.left_modes.iter_mut().enumerate() {
                let mut left = *left_mode;
                for (column, above) in top.iter_mut().enumerate() {
                    let probs = &BMODE_PROBS[(*above as usize * 10 + left as usize) * 9..][..9];
                    let mut node = 0usize;
                    let mode = loop {
                        let next = BMODE_TREE[node + br.bit(probs[node >> 1]) as usize];
                        if next <= 0 {
                            break (-next) as u8;
                        }
                        node = next as usize;
                    };
                    mb.sub_modes[row * 4 + column] = mode;
                    *above = mode;
                    left = mode;
                }
                *left_mode = left;
            }
        }
        mb.chroma = if !br.bit(142) {
            DC_PRED
        } else if !br.bit(114) {
            V_PRED
        } else if br.bit(183) {
            TM_PRED
        } else {
            H_PRED
        };
    }

    /// Reads the coefficients of a macroblock (RFC 6386, section 13).
    fn read_residual(&mut self, br: &mut Bool<'_>, mb_x: usize, mb: &mut Macroblock) {
        mb.nonzero = 0;
        let top = &mut self.top_nonzero[mb_x];
        let left = &mut self.left_nonzero;
        if mb.skip {
            // The context of the Y2 block stays if the macroblock has no Y2 block.
            let (top_y2, left_y2) = (top[8], left[8]);
            *top = [0; 9];
            *left = [0; 9];
            if mb.luma == B_PRED {
                (top[8], left[8]) = (top_y2, left_y2);
            }
            return;
        }
        mb.coefficients = [0; 384];
        let quant = self.quant[mb.segment];
        let probs = &self.coefficient_probs;
        let (first, kind) = if mb.luma != B_PRED {
            let mut y2 = [0i16; 16];
            let end = read_coefficients(br, probs, 1, (top[8] + left[8]) as usize, quant.y2, 0, &mut y2);
            top[8] = (end > 0) as u8;
            left[8] = top[8];
            inverse_wht(&y2, &mut mb.coefficients);
            (1, 0)
        } else {
            (0, 3)
        };
        for (row, left_flag) in left[..4].iter_mut().enumerate() {
            for (column, top_flag) in top[..4].iter_mut().enumerate() {
                let block = row * 4 + column;
                let out = &mut mb.coefficients[block * 16..block * 16 + 16];
                let end = read_coefficients(br, probs, kind, (*top_flag + *left_flag) as usize, quant.y1, first, out);
                *top_flag = (end > first) as u8;
                *left_flag = *top_flag;
                if out.iter().any(|c| *c != 0) {
                    mb.nonzero |= 1 << block;
                }
            }
        }
        // The blocks 16 to 19 are U, and the blocks 20 to 23 are V.
        for plane in 0..2 {
            for row in 0..2 {
                for column in 0..2 {
                    let block = 16 + plane * 4 + row * 2 + column;
                    let (t, l) = (4 + plane * 2 + column, 4 + plane * 2 + row);
                    let out = &mut mb.coefficients[block * 16..block * 16 + 16];
                    let end = read_coefficients(br, probs, 2, (top[t] + left[l]) as usize, quant.uv, 0, out);
                    top[t] = (end > 0) as u8;
                    left[l] = top[t];
                    if out.iter().any(|c| *c != 0) {
                        mb.nonzero |= 1 << block;
                    }
                }
            }
        }
    }
}

/// Predicts a macroblock, adds the residual, and writes the pixels into the planes (RFC 6386, sections 12 and 14).
fn reconstruct(frame: &mut Frame, mb_x: usize, mb_y: usize, mb_width: usize, mb: &Macroblock) {
    let stride = frame.stride;
    let (has_top, has_left) = (mb_y > 0, mb_x > 0);
    // The luma buffer: the pixel (row, column) of the macroblock is at `(row + 1) * WORK + column + 1`.
    let mut luma = [0u8; WORK * 17];
    let origin = mb_y * 16 * stride + mb_x * 16;
    if has_top {
        let above = origin - stride;
        luma[1..17].copy_from_slice(&frame.y[above..above + 16]);
        // The 4 pixels at the right of the row above. The last macroblock of a row repeats its last pixel.
        if mb_x + 1 < mb_width {
            luma[17..21].copy_from_slice(&frame.y[above + 16..above + 20]);
        } else {
            luma[17..21].fill(frame.y[above + 15]);
        }
        luma[0] = if has_left { frame.y[above - 1] } else { 129 };
    } else {
        luma[..21].fill(127);
    }
    for row in 0..16 {
        luma[(row + 1) * WORK] = if has_left { frame.y[origin + row * stride - 1] } else { 129 };
    }
    let at = WORK + 1;
    if mb.luma == B_PRED {
        // The subblocks at the right side of the rows 1 to 3 read the same 4 pixels as the first row.
        for row in [4, 8, 12] {
            luma.copy_within(17..21, row * WORK + 17);
        }
        for block in 0..16 {
            let block_at = at + (block / 4) * 4 * WORK + (block % 4) * 4;
            predict_subblock(&mut luma, block_at, WORK, mb.sub_modes[block]);
            if mb.nonzero & 1 << block != 0 {
                inverse_dct_add(&mb.coefficients[block * 16..block * 16 + 16], &mut luma, block_at, WORK);
            }
        }
    } else {
        predict_block(&mut luma, at, WORK, 16, mb.luma, has_top, has_left);
        for block in 0..16 {
            if mb.nonzero & 1 << block != 0 {
                let block_at = at + (block / 4) * 4 * WORK + (block % 4) * 4;
                inverse_dct_add(&mb.coefficients[block * 16..block * 16 + 16], &mut luma, block_at, WORK);
            }
        }
    }
    for row in 0..16 {
        frame.y[origin + row * stride..origin + row * stride + 16].copy_from_slice(&luma[(row + 1) * WORK + 1..(row + 1) * WORK + 17]);
    }
    let stride = stride / 2;
    let origin = mb_y * 8 * stride + mb_x * 8;
    for (plane, first_block) in [(&mut frame.u, 16), (&mut frame.v, 20)] {
        let mut chroma = [0u8; WORK * 9];
        if has_top {
            let above = origin - stride;
            chroma[1..9].copy_from_slice(&plane[above..above + 8]);
            chroma[0] = if has_left { plane[above - 1] } else { 129 };
        } else {
            chroma[..9].fill(127);
        }
        for row in 0..8 {
            chroma[(row + 1) * WORK] = if has_left { plane[origin + row * stride - 1] } else { 129 };
        }
        predict_block(&mut chroma, at, WORK, 8, mb.chroma, has_top, has_left);
        for block in 0..4 {
            if mb.nonzero & 1 << (first_block + block) != 0 {
                let block_at = at + (block / 2) * 4 * WORK + (block % 2) * 4;
                let coefficients = &mb.coefficients[(first_block + block) * 16..(first_block + block) * 16 + 16];
                inverse_dct_add(coefficients, &mut chroma, block_at, WORK);
            }
        }
        for row in 0..8 {
            plane[origin + row * stride..origin + row * stride + 8].copy_from_slice(&chroma[(row + 1) * WORK + 1..(row + 1) * WORK + 9]);
        }
    }
}

/// Filters the edges of one macroblock (RFC 6386, section 15): the left edge, the edges between its subblocks,
/// the top edge, and the edges between the rows of its subblocks.
fn loop_filter(frame: &mut Frame, mb_x: usize, mb_y: usize, info: &FilterInfo, simple: bool) {
    let limit = info.limit as i32;
    if limit == 0 {
        return;
    }
    let stride = frame.stride;
    let origin = mb_y * 16 * stride + mb_x * 16;
    if simple {
        if mb_x > 0 {
            simple_edge(&mut frame.y, origin, 1, stride, 16, limit + 4);
        }
        if info.inner {
            for column in [4, 8, 12] {
                simple_edge(&mut frame.y, origin + column, 1, stride, 16, limit);
            }
        }
        if mb_y > 0 {
            simple_edge(&mut frame.y, origin, stride, 1, 16, limit + 4);
        }
        if info.inner {
            for row in [4, 8, 12] {
                simple_edge(&mut frame.y, origin + row * stride, stride, 1, 16, limit);
            }
        }
        return;
    }
    let chroma_stride = stride / 2;
    let chroma_origin = mb_y * 8 * chroma_stride + mb_x * 8;
    if mb_x > 0 {
        normal_edge(&mut frame.y, origin, 1, stride, 16, limit + 4, info, true);
        normal_edge(&mut frame.u, chroma_origin, 1, chroma_stride, 8, limit + 4, info, true);
        normal_edge(&mut frame.v, chroma_origin, 1, chroma_stride, 8, limit + 4, info, true);
    }
    if info.inner {
        for column in [4, 8, 12] {
            normal_edge(&mut frame.y, origin + column, 1, stride, 16, limit, info, false);
        }
        normal_edge(&mut frame.u, chroma_origin + 4, 1, chroma_stride, 8, limit, info, false);
        normal_edge(&mut frame.v, chroma_origin + 4, 1, chroma_stride, 8, limit, info, false);
    }
    if mb_y > 0 {
        normal_edge(&mut frame.y, origin, stride, 1, 16, limit + 4, info, true);
        normal_edge(&mut frame.u, chroma_origin, chroma_stride, 1, 8, limit + 4, info, true);
        normal_edge(&mut frame.v, chroma_origin, chroma_stride, 1, 8, limit + 4, info, true);
    }
    if info.inner {
        for row in [4, 8, 12] {
            normal_edge(&mut frame.y, origin + row * stride, stride, 1, 16, limit, info, false);
        }
        normal_edge(&mut frame.u, chroma_origin + 4 * chroma_stride, chroma_stride, 1, 8, limit, info, false);
        normal_edge(&mut frame.v, chroma_origin + 4 * chroma_stride, chroma_stride, 1, 8, limit, info, false);
    }
}

#[inline]
fn mult_hi(value: i32, coefficient: i32) -> i32 {
    (value * coefficient) >> 8
}

/// Clips a color value that has 6 bits after the point.
#[inline]
fn clip8(value: i32) -> u8 {
    (value >> 6).clamp(0, 255) as u8
}

/// Converts one pixel from YUV (BT.601, limited range) to RGB with the integer formulas of the reference decoder.
#[inline]
fn yuv_to_rgb(y: u8, u: i32, v: i32, out: &mut [u8]) {
    let y = mult_hi(y as i32, 19077);
    out[0] = clip8(y + mult_hi(v, 26149) - 14234);
    out[1] = clip8(y - mult_hi(u, 6419) - mult_hi(v, 13320) + 8708);
    out[2] = clip8(y + mult_hi(u, 33050) - 17685);
}

/// Converts one or two rows of luma to RGB. `near` is the chroma row of the first luma row, and `far` is the
/// next chroma row at the other side of it (the "fancy" upsampling of the reference decoder: each chroma value
/// is 9/16 of the nearest sample, 3/16 of the two next ones, and 1/16 of the sample at the diagonal).
/// For the second luma row, the two chroma rows exchange their roles.
#[allow(clippy::too_many_arguments)]
fn upsample_rows(y1: &[u8], y2: Option<&[u8]>, near: (&[u8], &[u8]), far: (&[u8], &[u8]), out1: &mut [u8], mut out2: Option<&mut [u8]>, width: usize) {
    // The U value is in the low half and the V value is in the high half, so one operation mixes the two.
    let load = |row: (&[u8], &[u8]), x: usize| row.0[x] as u32 | (row.1[x] as u32) << 16;
    let put = |y: u8, uv: u32, out: &mut [u8], x: usize| yuv_to_rgb(y, (uv & 0xFF) as i32, (uv >> 16 & 0xFF) as i32, &mut out[x * 4..x * 4 + 3]);
    let last_pair = (width - 1) >> 1;
    let (mut near_left, mut far_left) = (load(near, 0), load(far, 0));
    put(y1[0], (3 * near_left + far_left + 0x0002_0002) >> 2, out1, 0);
    if let (Some(y2), Some(out2)) = (y2, out2.as_deref_mut()) {
        put(y2[0], (3 * far_left + near_left + 0x0002_0002) >> 2, out2, 0);
    }
    for x in 1..=last_pair {
        let (near_right, far_right) = (load(near, x), load(far, x));
        let sum = near_left + near_right + far_left + far_right + 0x0008_0008;
        let diagonal_12 = (sum + 2 * (near_right + far_left)) >> 3;
        let diagonal_03 = (sum + 2 * (near_left + far_right)) >> 3;
        put(y1[2 * x - 1], (diagonal_12 + near_left) >> 1, out1, 2 * x - 1);
        put(y1[2 * x], (diagonal_03 + near_right) >> 1, out1, 2 * x);
        if let (Some(y2), Some(out2)) = (y2, out2.as_deref_mut()) {
            put(y2[2 * x - 1], (diagonal_03 + far_left) >> 1, out2, 2 * x - 1);
            put(y2[2 * x], (diagonal_12 + far_right) >> 1, out2, 2 * x);
        }
        (near_left, far_left) = (near_right, far_right);
    }
    if width & 1 == 0 {
        put(y1[width - 1], (3 * near_left + far_left + 0x0002_0002) >> 2, out1, width - 1);
        if let (Some(y2), Some(out2)) = (y2, out2) {
            put(y2[width - 1], (3 * far_left + near_left + 0x0002_0002) >> 2, out2, width - 1);
        }
    }
}

impl Frame {
    /// Writes the red, green, and blue bytes of the decoded rows into `rgba` (4 bytes for each pixel). It does not
    /// change the alpha bytes.
    pub(super) fn write_rgb(&self, rgba: &mut [u8]) {
        let (width, rows) = (self.width, self.rows);
        let luma = |row: usize| &self.y[row * self.stride..row * self.stride + width];
        let chroma_width = width.div_ceil(2);
        let chroma = |row: usize| {
            let at = row * (self.stride / 2);
            (&self.u[at..at + chroma_width], &self.v[at..at + chroma_width])
        };
        let mut lines = rgba.chunks_exact_mut(width * 4);
        // The first row has no chroma row above it: it uses its own chroma row two times.
        let Some(first) = lines.next() else { return };
        upsample_rows(luma(0), None, chroma(0), chroma(0), first, None, width);
        // Each next pair of rows is between two chroma rows.
        let mut row = 1;
        while row + 1 < rows {
            let (Some(upper), Some(lower)) = (lines.next(), lines.next()) else { return };
            upsample_rows(luma(row), Some(luma(row + 1)), chroma(row / 2), chroma(row / 2 + 1), upper, Some(lower), width);
            row += 2;
        }
        // The last row of an even number of rows has no chroma row below it.
        if row < rows {
            if let Some(last) = lines.next() {
                upsample_rows(luma(row), None, chroma(row / 2), chroma(row / 2), last, None, width);
            }
        }
    }
}
