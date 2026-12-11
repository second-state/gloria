//! The lossless format of WebP (VP8L, RFC 9649).
//!
//! A pixel is the 32-bit number ARGB. The picture buffer has 4 bytes for each pixel, and the bytes are that
//! number in little-endian order (blue, green, red, alpha). So the decoder needs no second buffer for the result.
//!
//! No function of this file calls itself. The format has images in an image (the transform data and the entropy
//! image), but the depth is 1: `sub_image` cannot contain a further image.

use super::tables::DISTANCE_MAP;

/// A reader of bits. The first bit of a byte is its lowest bit. After the end of the data, the reader gives zero
/// bits, and `ended` becomes true.
pub(super) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    value: u64,
    count: u32,
    /// The number of bits in `value` that are not from the data.
    padding: u64,
}

impl<'a> Bits<'a> {
    pub(super) fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, at: 0, value: 0, count: 0, padding: 0 }
    }

    /// Makes sure that `value` has 32 bits or more.
    #[inline]
    fn fill(&mut self) {
        if self.count > 32 {
            return;
        }
        if let Some(chunk) = self.data.get(self.at..self.at + 4) {
            self.value |= (u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as u64) << self.count;
            self.at += 4;
            self.count += 32;
            return;
        }
        while self.count <= 56 {
            match self.data.get(self.at) {
                Some(byte) => {
                    self.value |= (*byte as u64) << self.count;
                    self.at += 1;
                }
                None => self.padding += 8,
            }
            self.count += 8;
        }
    }

    /// Reads `count` bits (at most 32).
    #[inline]
    pub(super) fn read(&mut self, count: u32) -> u32 {
        self.fill();
        let value = (self.value & ((1u64 << count) - 1)) as u32;
        self.value >>= count;
        self.count -= count;
        value
    }

    /// True if the decoder read bits after the end of the data.
    #[inline]
    pub(super) fn ended(&self) -> bool {
        (self.count as u64) < self.padding
    }
}

/// The number of bits that index the fast table of a prefix code.
const FAST_BITS: u32 = 8;

/// A prefix code. The memory of a code without the fast table is 2 bytes for each symbol that the code uses.
struct Code {
    /// The number of symbols for each length.
    counts: [u16; 16],
    /// The symbols in the order of their codes.
    symbols: Vec<u16>,
    /// For each value of the next `FAST_BITS` bits: the symbol and, in the 4 high bits, its length. Zero if the
    /// code is longer. Empty if the code has no fast table.
    fast: Vec<u16>,
}

impl Code {
    /// Makes the canonical code from the lengths of the symbols. A code with one symbol uses no bits. Each other
    /// code must be complete.
    fn new(lengths: &[u8], fast: bool) -> Option<Code> {
        let mut counts = [0u16; 16];
        for length in lengths {
            counts[(*length & 15) as usize] += 1;
        }
        counts[0] = 0;
        let used: usize = counts.iter().map(|c| *c as usize).sum();
        if used == 0 {
            return None;
        }
        if used > 1 {
            let mut open = 1i32;
            for count in &counts[1..] {
                open = open * 2 - *count as i32;
                if open < 0 {
                    return None;
                }
            }
            if open != 0 {
                return None;
            }
        }
        let mut offsets = [0usize; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length] as usize;
        }
        let mut symbols = vec![0u16; used];
        for (symbol, length) in lengths.iter().enumerate() {
            let length = (*length & 15) as usize;
            if length > 0 {
                symbols[offsets[length]] = symbol as u16;
                offsets[length] += 1;
            }
        }
        let mut table = Vec::new();
        if fast && used > 1 {
            table = vec![0u16; 1 << FAST_BITS];
            let (mut code, mut index) = (0u32, 0usize);
            for length in 1..=FAST_BITS {
                for _ in 0..counts[length as usize] {
                    // The stream has the first bit of a code in its lowest bit.
                    let reversed = (code.reverse_bits() >> (32 - length)) as usize;
                    let entry = symbols[index] | ((length as u16) << 12);
                    for slot in (reversed..1 << FAST_BITS).step_by(1 << length) {
                        table[slot] = entry;
                    }
                    code += 1;
                    index += 1;
                }
                code <<= 1;
            }
        }
        Some(Code { counts, symbols, fast: table })
    }

    /// Reads one symbol.
    #[inline]
    fn read(&self, bits: &mut Bits<'_>) -> Option<usize> {
        bits.fill();
        if !self.fast.is_empty() {
            let entry = self.fast[(bits.value & ((1 << FAST_BITS) - 1)) as usize];
            if entry != 0 {
                let length = (entry >> 12) as u32;
                bits.value >>= length;
                bits.count -= length;
                return Some((entry & 0xFFF) as usize);
            }
        }
        if self.symbols.len() == 1 {
            return Some(self.symbols[0] as usize);
        }
        let mut window = bits.value;
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for length in 1..=15u32 {
            code |= (window & 1) as u32;
            window >>= 1;
            let count = self.counts[length as usize] as u32;
            if code < first + count {
                bits.value >>= length;
                bits.count -= length;
                return self.symbols.get((index + code - first) as usize).map(|s| *s as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// The order of the lengths of the code that gives the code lengths.
const LENGTH_ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// Reads a prefix code for `alphabet` symbols. `lengths` is working memory.
fn read_code(bits: &mut Bits<'_>, alphabet: usize, lengths: &mut Vec<u8>, fast: bool) -> Option<Code> {
    lengths.clear();
    lengths.resize(alphabet, 0);
    if bits.read(1) == 1 {
        // A simple code: one or two symbols.
        let two = bits.read(1) == 1;
        let first = if bits.read(1) == 0 { bits.read(1) } else { bits.read(8) } as usize;
        if first < alphabet {
            lengths[first] = 1;
        }
        if two {
            let second = bits.read(8) as usize;
            if second < alphabet {
                lengths[second] = 1;
            }
        }
    } else {
        let mut code_lengths = [0u8; 19];
        let count = 4 + bits.read(4) as usize;
        for position in LENGTH_ORDER.iter().take(count) {
            code_lengths[*position] = bits.read(3) as u8;
        }
        let code = Code::new(&code_lengths, false)?;
        let mut tokens = alphabet;
        if bits.read(1) == 1 {
            let width = 2 + 2 * bits.read(3);
            tokens = 2 + bits.read(width) as usize;
            if tokens > alphabet {
                return None;
            }
        }
        let (mut symbol, mut previous) = (0usize, 8u8);
        while symbol < alphabet && tokens > 0 {
            tokens -= 1;
            let token = code.read(bits)?;
            if token < 16 {
                lengths[symbol] = token as u8;
                symbol += 1;
                if token != 0 {
                    previous = token as u8;
                }
            } else {
                let (extra, base, value) = match token {
                    16 => (2, 3, previous),
                    17 => (3, 3, 0),
                    _ => (7, 11, 0),
                };
                let repeat = base + bits.read(extra) as usize;
                if repeat > alphabet - symbol {
                    return None;
                }
                lengths[symbol..symbol + repeat].fill(value);
                symbol += repeat;
            }
            if bits.ended() {
                return None;
            }
        }
    }
    if bits.ended() {
        return None;
    }
    Code::new(lengths, fast)
}

/// The five prefix codes that decode the pixels of one part of an image.
struct Group {
    green: Code,
    red: Code,
    blue: Code,
    alpha: Code,
    distance: Code,
}

/// The entropy image: it gives the group for each block of pixels.
struct Meta {
    bits: u32,
    width: usize,
    groups: Vec<u16>,
}

/// The value of a length symbol or a distance symbol, with its extra bits.
#[inline]
fn prefix_value(bits: &mut Bits<'_>, symbol: usize) -> usize {
    if symbol < 4 {
        return symbol + 1;
    }
    let extra = ((symbol - 2) >> 1) as u32;
    let offset = (2 + (symbol & 1)) << extra;
    offset + bits.read(extra) as usize + 1
}

/// The distance in pixels for a distance code. The first 120 codes are pixels near the current pixel.
#[inline]
fn distance(code: usize, width: usize) -> usize {
    if code > 120 {
        return code - 120;
    }
    let (dx, dy) = (DISTANCE_MAP[(code - 1) * 2] as isize, DISTANCE_MAP[(code - 1) * 2 + 1] as isize);
    (dx + dy * width as isize).max(1) as usize
}

#[inline]
fn px(buffer: &[u8], index: usize) -> u32 {
    let b = &buffer[index * 4..index * 4 + 4];
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[inline]
fn set(buffer: &mut [u8], index: usize, value: u32) {
    buffer[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
}

fn sub_size(size: usize, bits: u32) -> usize {
    (size + (1 << bits) - 1) >> bits
}

/// Reads the number of bits of the color cache: 0 if the image has no cache.
fn read_cache_bits(bits: &mut Bits<'_>) -> Option<u32> {
    if bits.read(1) == 0 {
        return Some(0);
    }
    let count = bits.read(4);
    (1..=11).contains(&count).then_some(count)
}

/// Decodes the image of a transform or the entropy image. Such an image has no entropy image of its own.
fn sub_image(bits: &mut Bits<'_>, width: usize, height: usize) -> Option<Vec<u8>> {
    let cache = read_cache_bits(bits)?;
    let mut out = vec![0u8; width * height * 4];
    let done = pixels(bits, width, height, cache, None, &mut out)?;
    (done == width * height).then_some(out)
}

/// Decodes the image that has the pixels. Returns the number of pixels that the data has.
fn main_image(bits: &mut Bits<'_>, width: usize, height: usize, out: &mut [u8]) -> Option<usize> {
    let cache = read_cache_bits(bits)?;
    let mut meta = None;
    if bits.read(1) == 1 {
        let block = bits.read(3) + 2;
        let (meta_width, meta_height) = (sub_size(width, block), sub_size(height, block));
        let image = sub_image(bits, meta_width, meta_height)?;
        // The red and the green component give the group.
        let groups = (0..meta_width * meta_height).map(|i| (px(&image, i) >> 8) as u16).collect();
        meta = Some(Meta { bits: block, width: meta_width, groups });
    }
    pixels(bits, width, height, cache, meta, out)
}

/// Reads the prefix codes and decodes the pixels of an image into `out`. Returns the number of pixels that the
/// data has: it is less than `width * height` if the data ends early. Data that is not valid gives `None`.
fn pixels(bits: &mut Bits<'_>, width: usize, height: usize, cache_bits: u32, meta: Option<Meta>, out: &mut [u8]) -> Option<usize> {
    let total = width * height;
    let group_count = meta.as_ref().map_or(1, |m| m.groups.iter().copied().max().unwrap_or(0) as usize + 1);
    // The fast tables use at most 2560 bytes for each group. This rule keeps them small against the picture.
    let fast = group_count <= (total >> 12).max(16);
    let cache_size = if cache_bits > 0 { 1usize << cache_bits } else { 0 };
    let mut lengths = Vec::new();
    let mut groups = Vec::with_capacity(group_count);
    for _ in 0..group_count {
        groups.push(Group {
            green: read_code(bits, 256 + 24 + cache_size, &mut lengths, fast)?,
            red: read_code(bits, 256, &mut lengths, fast)?,
            blue: read_code(bits, 256, &mut lengths, fast)?,
            alpha: read_code(bits, 256, &mut lengths, fast)?,
            distance: read_code(bits, 40, &mut lengths, fast)?,
        });
    }
    drop(lengths);
    let mut cache = vec![0u32; cache_size];
    let hash = |argb: u32| (argb.wrapping_mul(0x1E35_A7BD) >> (32 - cache_bits)) as usize;
    let (mut at, mut x, mut y) = (0usize, 0usize, 0usize);
    while at < total {
        let group = match &meta {
            Some(m) => &groups[m.groups[(y >> m.bits) * m.width + (x >> m.bits)] as usize],
            None => &groups[0],
        };
        let symbol = group.green.read(bits)?;
        let count = if symbol < 256 {
            let red = group.red.read(bits)?;
            let blue = group.blue.read(bits)?;
            let alpha = group.alpha.read(bits)?;
            if bits.ended() {
                break;
            }
            let argb = (alpha as u32) << 24 | (red as u32) << 16 | (symbol as u32) << 8 | blue as u32;
            set(out, at, argb);
            if cache_size > 0 {
                cache[hash(argb)] = argb;
            }
            1
        } else if symbol < 256 + 24 {
            let length = prefix_value(bits, symbol - 256);
            let code = group.distance.read(bits)?;
            let back = distance(prefix_value(bits, code), width);
            if bits.ended() {
                break;
            }
            if back > at || length > total - at {
                return None;
            }
            if back >= length {
                out.copy_within((at - back) * 4..(at - back + length) * 4, at * 4);
            } else {
                // The source and the target overlap: the copy repeats the last `back` pixels.
                for i in at * 4..(at + length) * 4 {
                    out[i] = out[i - back * 4];
                }
            }
            if cache_size > 0 {
                for i in at..at + length {
                    let argb = px(out, i);
                    cache[hash(argb)] = argb;
                }
            }
            length
        } else {
            if bits.ended() {
                break;
            }
            set(out, at, *cache.get(symbol - 280)?);
            1
        };
        at += count;
        x += count;
        while x >= width {
            x -= width;
            y += 1;
        }
    }
    Some(at)
}

/// A transform of the image. `width` is the width of the image that the transform gives.
enum Transform {
    Predictor { width: usize, bits: u32, data: Vec<u8> },
    Color { width: usize, bits: u32, data: Vec<u8> },
    SubtractGreen,
    /// The pixels are indexes into `table`. One pixel of the data has `1 << bits` indexes.
    Palette { width: usize, bits: u32, table: Vec<u32> },
}

/// Adds the components of two pixels. Each sum is modulo 256.
#[inline]
fn add(a: u32, b: u32) -> u32 {
    let high = (a & 0xFF00_FF00).wrapping_add(b & 0xFF00_FF00) & 0xFF00_FF00;
    let low = ((a & 0x00FF_00FF) + (b & 0x00FF_00FF)) & 0x00FF_00FF;
    high | low
}

/// The average of each component of two pixels.
#[inline]
fn average(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xFEFE_FEFE) >> 1) + (a & b)
}

/// The four components of a pixel.
#[inline]
fn parts(p: u32) -> [i32; 4] {
    [(p >> 24) as i32, (p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32]
}

#[inline]
fn join(parts: [i32; 4]) -> u32 {
    (parts[0].clamp(0, 255) as u32) << 24 | (parts[1].clamp(0, 255) as u32) << 16 | (parts[2].clamp(0, 255) as u32) << 8 | parts[3].clamp(0, 255) as u32
}

/// The predictor 11: the left pixel or the top pixel, the one that is nearer to `left + top - top_left`.
#[inline]
fn select(left: u32, top: u32, top_left: u32) -> u32 {
    let (l, t, c) = (parts(left), parts(top), parts(top_left));
    let to_left: i32 = (0..4).map(|i| (t[i] - c[i]).abs()).sum();
    let to_top: i32 = (0..4).map(|i| (l[i] - c[i]).abs()).sum();
    if to_left < to_top { left } else { top }
}

/// Adds the prediction to each pixel from `from` to `to`. The function `f` gets the pixels at the left, at the
/// top, at the top left, and at the top right.
#[inline(always)]
fn predict(buffer: &mut [u8], from: usize, to: usize, width: usize, f: impl Fn(u32, u32, u32, u32) -> u32) {
    for i in from..to {
        let (left, top) = (px(buffer, i - 1), px(buffer, i - width));
        let (top_left, top_right) = (px(buffer, i - width - 1), px(buffer, i - width + 1));
        let value = add(px(buffer, i), f(left, top, top_left, top_right));
        set(buffer, i, value);
    }
}

/// The inverse of the predictor transform for the first `rows` rows.
fn inverse_predictor(buffer: &mut [u8], width: usize, rows: usize, bits: u32, data: &[u8]) {
    if rows == 0 {
        return;
    }
    let data_width = sub_size(width, bits);
    set(buffer, 0, add(px(buffer, 0), 0xFF00_0000));
    for x in 1..width {
        set(buffer, x, add(px(buffer, x), px(buffer, x - 1)));
    }
    for y in 1..rows {
        let row = y * width;
        set(buffer, row, add(px(buffer, row), px(buffer, row - width)));
        let data_row = (y >> bits) * data_width;
        let mut x = 1;
        while x < width {
            let end = (((x >> bits) + 1) << bits).min(width);
            let (from, to) = (row + x, row + end);
            match (px(data, data_row + (x >> bits)) >> 8) & 15 {
                1 => predict(buffer, from, to, width, |l, _, _, _| l),
                2 => predict(buffer, from, to, width, |_, t, _, _| t),
                3 => predict(buffer, from, to, width, |_, _, _, tr| tr),
                4 => predict(buffer, from, to, width, |_, _, tl, _| tl),
                5 => predict(buffer, from, to, width, |l, t, _, tr| average(average(l, tr), t)),
                6 => predict(buffer, from, to, width, |l, _, tl, _| average(l, tl)),
                7 => predict(buffer, from, to, width, |l, t, _, _| average(l, t)),
                8 => predict(buffer, from, to, width, |_, t, tl, _| average(tl, t)),
                9 => predict(buffer, from, to, width, |_, t, _, tr| average(t, tr)),
                10 => predict(buffer, from, to, width, |l, t, tl, tr| average(average(l, tl), average(t, tr))),
                11 => predict(buffer, from, to, width, |l, t, tl, _| select(l, t, tl)),
                12 => predict(buffer, from, to, width, |l, t, tl, _| {
                    let (l, t, c) = (parts(l), parts(t), parts(tl));
                    join([l[0] + t[0] - c[0], l[1] + t[1] - c[1], l[2] + t[2] - c[2], l[3] + t[3] - c[3]])
                }),
                13 => predict(buffer, from, to, width, |l, t, tl, _| {
                    let (a, c) = (parts(average(l, t)), parts(tl));
                    join([a[0] + (a[0] - c[0]) / 2, a[1] + (a[1] - c[1]) / 2, a[2] + (a[2] - c[2]) / 2, a[3] + (a[3] - c[3]) / 2])
                }),
                // The modes 14 and 15 have no definition. The reference decoder uses the mode 0 for them.
                _ => predict(buffer, from, to, width, |_, _, _, _| 0xFF00_0000),
            }
            x = end;
        }
    }
}

#[inline]
fn color_delta(multiplier: u32, color: u32) -> u32 {
    ((multiplier as u8 as i8 as i32 * color as u8 as i8 as i32) >> 5) as u32
}

/// The inverse of the color transform for the first `rows` rows.
fn inverse_color(buffer: &mut [u8], width: usize, rows: usize, bits: u32, data: &[u8]) {
    let data_width = sub_size(width, bits);
    for y in 0..rows {
        let data_row = (y >> bits) * data_width;
        for x in 0..width {
            let element = px(data, data_row + (x >> bits));
            let (green_to_red, green_to_blue, red_to_blue) = (element, element >> 8, element >> 16);
            let pixel = px(buffer, y * width + x);
            let green = pixel >> 8;
            let red = (pixel >> 16).wrapping_add(color_delta(green_to_red, green)) & 255;
            let blue = pixel.wrapping_add(color_delta(green_to_blue, green)).wrapping_add(color_delta(red_to_blue, red)) & 255;
            set(buffer, y * width + x, (pixel & 0xFF00_FF00) | red << 16 | blue);
        }
    }
}

fn add_green(buffer: &mut [u8], count: usize) {
    for pixel in buffer.as_chunks_mut::<4>().0.iter_mut().take(count) {
        pixel[0] = pixel[0].wrapping_add(pixel[1]);
        pixel[2] = pixel[2].wrapping_add(pixel[1]);
    }
}

/// Replaces the indexes by the colors of the table. The rows of the data have `sub_size(width, bits)` pixels,
/// and the rows of the result have `width` pixels. The function goes from the last pixel to the first one: a
/// target pixel is never before its source pixel, so the result can be in the same buffer.
fn inverse_palette(buffer: &mut [u8], width: usize, rows: usize, bits: u32, table: &[u32]) {
    let packed = sub_size(width, bits);
    let index_bits = 8 >> bits;
    let mask = (1u32 << index_bits) - 1;
    for y in (0..rows).rev() {
        for x in (0..width).rev() {
            let source = px(buffer, y * packed + (x >> bits)) >> 8 & 255;
            let index = source >> ((x & ((1 << bits) - 1)) as u32 * index_bits) & mask;
            // An index after the end of the table is transparent black.
            set(buffer, y * width + x, table.get(index as usize).copied().unwrap_or(0));
        }
    }
}

/// A decoded picture.
pub(super) struct Picture {
    /// 4 bytes for each pixel: blue, green, red, alpha.
    pub(super) pixels: Vec<u8>,
    /// The number of rows that the data has. It is less than the height if the data ends early.
    pub(super) rows: usize,
}

/// Reads the header of a VP8L stream: the width, the height, and the flag that says that the alpha values are used.
pub(super) fn header(data: &[u8]) -> Option<(usize, usize, bool)> {
    if data.len() < 5 || data[0] != 0x2F {
        return None;
    }
    let value = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
    // The 3 high bits are the version. It is 0.
    if value >> 29 != 0 {
        return None;
    }
    Some(((value & 0x3FFF) as usize + 1, (value >> 14 & 0x3FFF) as usize + 1, value >> 28 & 1 == 1))
}

/// Decodes the data after the header of a VP8L stream. The caller made sure that `width * height` is in the limit.
pub(super) fn decode(data: &[u8], width: usize, height: usize) -> Option<Picture> {
    let mut bits = Bits::new(data);
    let mut transforms: Vec<Transform> = Vec::new();
    let mut seen = [false; 4];
    // The width of the image that the next transform or the pixel data has.
    let mut current = width;
    while bits.read(1) == 1 {
        let kind = bits.read(2) as usize;
        if std::mem::replace(&mut seen[kind], true) {
            return None;
        }
        transforms.push(match kind {
            0 | 1 => {
                let block = bits.read(3) + 2;
                let data = sub_image(&mut bits, sub_size(current, block), sub_size(height, block))?;
                if kind == 0 {
                    Transform::Predictor { width: current, bits: block, data }
                } else {
                    Transform::Color { width: current, bits: block, data }
                }
            }
            2 => Transform::SubtractGreen,
            _ => {
                let colors = bits.read(8) as usize + 1;
                let data = sub_image(&mut bits, colors, 1)?;
                // Each color of the file is the difference from the color before it.
                let mut table = Vec::with_capacity(colors);
                let mut color = 0u32;
                for i in 0..colors {
                    color = add(color, px(&data, i));
                    table.push(color);
                }
                let pack = match colors {
                    0..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                let transform = Transform::Palette { width: current, bits: pack, table };
                current = sub_size(current, pack);
                transform
            }
        });
    }
    if bits.ended() {
        return None;
    }
    let mut pixels = vec![0u8; width * height * 4];
    let done = main_image(&mut bits, current, height, &mut pixels[..current * height * 4])?;
    let rows = done / current;
    if rows == 0 {
        return None;
    }
    for transform in transforms.iter().rev() {
        match transform {
            Transform::Predictor { width, bits, data } => inverse_predictor(&mut pixels, *width, rows, *bits, data),
            Transform::Color { width, bits, data } => inverse_color(&mut pixels, *width, rows, *bits, data),
            Transform::SubtractGreen => add_green(&mut pixels, current * rows),
            Transform::Palette { width, bits, table } => {
                inverse_palette(&mut pixels, *width, rows, *bits, table);
                current = *width;
            }
        }
    }
    // The rows that the data does not have are transparent. The decoder wrote less than one row after the last
    // full row; the buffer is zero after it.
    let end = ((rows + 1) * width * 4).min(pixels.len());
    pixels[rows * width * 4..end].fill(0);
    Some(Picture { pixels, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u64);

    impl Random {
        fn next(&mut self, bound: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % bound
        }
    }

    /// The lengths of a random complete code: the test splits a leaf of the code tree until the code has
    /// `symbols` symbols.
    fn random_lengths(random: &mut Random, symbols: usize, alphabet: usize) -> Vec<u8> {
        let mut leaves = vec![1u8, 1];
        while leaves.len() < symbols {
            let at = random.next(leaves.len() as u64) as usize;
            if leaves[at] < 15 {
                leaves[at] += 1;
                leaves.push(leaves[at]);
            }
        }
        let mut lengths = vec![0u8; alphabet];
        for length in leaves {
            loop {
                let at = random.next(alphabet as u64) as usize;
                if lengths[at] == 0 {
                    lengths[at] = length;
                    break;
                }
            }
        }
        lengths
    }

    /// A code gives the same symbols and uses the same bits with the fast table and without it.
    #[test]
    fn the_fast_table_and_the_slow_search_agree() {
        let mut random = Random(5);
        for round in 0..200 {
            let symbols = 2 + random.next(if round % 2 == 0 { 20 } else { 600 }) as usize;
            let lengths = random_lengths(&mut random, symbols, 700);
            let (fast, slow) = (Code::new(&lengths, true).unwrap(), Code::new(&lengths, false).unwrap());
            assert!(!fast.fast.is_empty() && slow.fast.is_empty());
            let data: Vec<u8> = (0..300).map(|_| random.next(256) as u8).collect();
            let (mut a, mut b) = (Bits::new(&data), Bits::new(&data));
            while !a.ended() {
                let (x, y) = (fast.read(&mut a).unwrap(), slow.read(&mut b).unwrap());
                assert_eq!((x, a.count, a.at), (y, b.count, b.at));
                assert!(lengths[x] > 0);
            }
        }
    }

    #[test]
    fn a_code_must_be_complete() {
        // One symbol: the code uses no bits.
        let one = Code::new(&[0, 0, 3, 0], false).unwrap();
        let mut bits = Bits::new(&[0xFF]);
        assert_eq!((one.read(&mut bits), bits.read(8)), (Some(2), 0xFF));
        // No symbol, too few codes, and too many codes.
        assert!(Code::new(&[0, 0, 0], true).is_none());
        assert!(Code::new(&[1, 2, 0], true).is_none());
        assert!(Code::new(&[1, 1, 1], true).is_none());
        assert!(Code::new(&[1, 2, 2], true).is_some());
    }

    #[test]
    fn the_reader_gives_zeros_after_the_end() {
        let mut bits = Bits::new(&[0b1010_0101, 0xFF]);
        assert_eq!((bits.read(4), bits.read(4), bits.ended()), (0b0101, 0b1010, false));
        assert_eq!((bits.read(8), bits.ended()), (0xFF, false));
        assert_eq!((bits.read(1), bits.ended()), (0, true));
        assert_eq!((bits.read(32), bits.read(32), bits.ended()), (0, 0, true));
    }
}
