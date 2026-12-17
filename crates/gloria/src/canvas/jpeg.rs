//! The JPEG writer of a canvas (`toDataURL`, `toBlob`, `convertToBlob`): ITU-T T.81, the baseline process, in a JFIF
//! file. No `zune-*` crate writes JPEG.
//!
//! A page makes a picture of the user smaller before it sends the picture: it draws the picture on a canvas and
//! asks for a JPEG file. As in Chrome, the file has one chroma sample for four pixels, and for the quality 1 it has
//! one for each pixel. The tables are the tables of T.81, Annex K, with the scale of the quality of libjpeg.

/// The quality without an argument, as in Chrome.
pub const DEFAULT_QUALITY: f64 = 0.92;

/// The order of the coefficients of a block in the file.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22,
    15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103,
    77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

const CHROMA: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// A Huffman table: the number of codes of each length, and the symbols.
type Table = (&'static [u8; 16], &'static [u8]);

const DC_SYMBOLS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const DC_LUMA: Table = (&[0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &DC_SYMBOLS);
const DC_CHROMA: Table = (&[0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &DC_SYMBOLS);
const AC_LUMA: Table = (&[0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d], &AC_LUMA_SYMBOLS);
const AC_CHROMA: Table = (&[0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77], &AC_CHROMA_SYMBOLS);

#[rustfmt::skip]
const AC_LUMA_SYMBOLS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

#[rustfmt::skip]
const AC_CHROMA_SYMBOLS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// The code and its length for each symbol.
fn codes(table: &Table) -> [(u16, u8); 256] {
    let mut out = [(0, 0); 256];
    let mut symbols = table.1.iter();
    let mut code = 0u16;
    for (i, count) in table.0.iter().enumerate() {
        for symbol in symbols.by_ref().take(*count as usize) {
            out[*symbol as usize] = (code, i as u8 + 1);
            code += 1;
        }
        code <<= 1;
    }
    out
}

/// The quantization table of a quality from 1 to 100, in the order of the rows.
fn quantization(base: &[u8; 64], quality: u32) -> [u8; 64] {
    let scale = if quality < 50 { 5000 / quality } else { 200 - quality * 2 };
    base.map(|v| ((v as u32 * scale + 50) / 100).clamp(1, 255) as u8)
}

struct Bits {
    out: Vec<u8>,
    held: u32,
    count: u32,
}

impl Bits {
    /// Writes the `len` low bits of `value`. `len` is at most 16.
    fn put(&mut self, value: u32, len: u32) {
        self.held = (self.held << len) | (value & ((1 << len) - 1));
        self.count += len;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.held >> self.count) as u8;
            self.out.push(byte);
            // A byte 0xFF in the data has a zero after it: it is not a marker.
            if byte == 0xff {
                self.out.push(0);
            }
        }
    }
}

/// One component: its quantization divisors, its codes, and the last DC value.
struct Component {
    divisors: [f32; 64],
    dc: [(u16, u8); 256],
    ac: [(u16, u8); 256],
    last: i32,
}

impl Component {
    fn new(table: &[u8; 64], dc: &Table, ac: &Table) -> Component {
        // The transform of `transform` gives each coefficient a factor (Arai, Agui, and Nakajima).
        const FACTORS: [f32; 8] = [1.0, 1.387_039_8, 1.306_563, 1.175_875_6, 1.0, 0.785_694_96, 0.541_196_1, 0.275_899_38];
        let divisors = std::array::from_fn(|i| 1.0 / (table[i] as f32 * FACTORS[i / 8] * FACTORS[i % 8] * 8.0));
        Component { divisors, dc: codes(dc), ac: codes(ac), last: 0 }
    }

    /// Writes a block of samples around zero.
    fn block(&mut self, mut data: [f32; 64], bits: &mut Bits) {
        for row in 0..8 {
            transform(&mut data, row * 8, 1);
        }
        for column in 0..8 {
            transform(&mut data, column, 8);
        }
        let value = |k: usize| {
            let i = ZIGZAG[k] as usize;
            (data[i] * self.divisors[i]).round() as i32
        };
        let dc = value(0);
        let (size, extra) = magnitude(dc - self.last);
        self.last = dc;
        let code = self.dc[size as usize];
        bits.put(code.0 as u32, code.1 as u32);
        bits.put(extra, size);
        let mut zeros = 0;
        for k in 1..64 {
            let v = value(k);
            if v == 0 {
                zeros += 1;
                continue;
            }
            while zeros > 15 {
                bits.put(self.ac[0xf0].0 as u32, self.ac[0xf0].1 as u32);
                zeros -= 16;
            }
            // The baseline process has at most 10 bits for a coefficient.
            let (size, extra) = magnitude(v.clamp(-1023, 1023));
            let code = self.ac[zeros << 4 | size as usize];
            bits.put(code.0 as u32, code.1 as u32);
            bits.put(extra, size);
            zeros = 0;
        }
        if zeros > 0 {
            bits.put(self.ac[0].0 as u32, self.ac[0].1 as u32);
        }
    }
}

/// The number of bits of a value, and the bits that the file has for it.
fn magnitude(v: i32) -> (u32, u32) {
    let size = 32 - v.unsigned_abs().leading_zeros();
    (size, if v < 0 { (v - 1) as u32 } else { v as u32 })
}

/// The forward cosine transform of 8 values.
fn transform(d: &mut [f32; 64], at: usize, step: usize) {
    let v: [f32; 8] = std::array::from_fn(|i| d[at + i * step]);
    let (s0, s1, s2, s3) = (v[0] + v[7], v[1] + v[6], v[2] + v[5], v[3] + v[4]);
    let (d0, d1, d2, d3) = (v[0] - v[7], v[1] - v[6], v[2] - v[5], v[3] - v[4]);
    // The even part.
    let (a, b, c, e) = (s0 + s3, s1 + s2, s1 - s2, s0 - s3);
    let z = (c + e) * std::f32::consts::FRAC_1_SQRT_2;
    d[at] = a + b;
    d[at + 4 * step] = a - b;
    d[at + 2 * step] = e + z;
    d[at + 6 * step] = e - z;
    // The odd part.
    let (a, b, c) = (d3 + d2, d2 + d1, d1 + d0);
    let z5 = (a - c) * 0.382_683_43;
    let z2 = a * 0.541_196_1 + z5;
    let z4 = c * 1.306_563 + z5;
    let z3 = b * std::f32::consts::FRAC_1_SQRT_2;
    let (high, low) = (d0 + z3, d0 - z3);
    d[at + 5 * step] = low + z2;
    d[at + 3 * step] = low - z2;
    d[at + step] = high + z4;
    d[at + 7 * step] = high - z4;
}

fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&(data.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(data);
}

/// Encodes RGBA pixels without premultiplied alpha as a JPEG file. A transparent pixel is black (HTML Standard,
/// "serializing bitmaps to a file"). `quality`: from 0 to 1; each other value is the default quality. `None`: the size is zero or too
/// large for a JPEG file, or the data does not have the size.
pub fn encode(rgba: &[u8], width: u32, height: u32, quality: f64) -> Option<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || w > 0xffff || h > 0xffff || rgba.len() != w * h * 4 {
        return None;
    }
    let quality = if (0.0..=1.0).contains(&quality) { quality } else { DEFAULT_QUALITY };
    let quality = ((quality * 100.0).round() as u32).clamp(1, 100);
    let (luma, chroma) = (quantization(&LUMA, quality), quantization(&CHROMA, quality));
    // The number of luma blocks at each side of a unit of the file.
    let blocks = if quality == 100 { 1 } else { 2 };

    let mut out = vec![0xff, 0xd8];
    segment(&mut out, 0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    for (id, table) in [(0u8, &luma), (1, &chroma)] {
        let data: Vec<u8> = std::iter::once(id).chain(ZIGZAG.iter().map(|i| table[*i as usize])).collect();
        segment(&mut out, 0xdb, &data);
    }
    let (size_h, size_w) = ((h as u16).to_be_bytes(), (w as u16).to_be_bytes());
    let sampling = (blocks << 4 | blocks) as u8;
    segment(&mut out, 0xc0, &[8, size_h[0], size_h[1], size_w[0], size_w[1], 3, 1, sampling, 0, 2, 0x11, 1, 3, 0x11, 1]);
    for (id, table) in [(0x00u8, &DC_LUMA), (0x10, &AC_LUMA), (0x01, &DC_CHROMA), (0x11, &AC_CHROMA)] {
        let data: Vec<u8> = std::iter::once(id).chain(*table.0).chain(table.1.iter().copied()).collect();
        segment(&mut out, 0xc4, &data);
    }
    segment(&mut out, 0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    let mut bits = Bits { out, held: 0, count: 0 };
    let mut y = Component::new(&luma, &DC_LUMA, &AC_LUMA);
    let mut cb = Component::new(&chroma, &DC_CHROMA, &AC_CHROMA);
    let mut cr = Component::new(&chroma, &DC_CHROMA, &AC_CHROMA);
    let side = blocks * 8;
    // The samples of one unit. The pixels at the edges repeat.
    let mut unit = [[0f32; 3]; 256];
    for top in (0..h).step_by(side) {
        for left in (0..w).step_by(side) {
            for (i, sample) in unit[..side * side].iter_mut().enumerate() {
                let at = ((top + i / side).min(h - 1) * w + (left + i % side).min(w - 1)) * 4;
                let alpha = rgba[at + 3] as f32 / 255.0;
                let [r, g, b] = [0, 1, 2].map(|c| rgba[at + c] as f32 * alpha);
                *sample = [
                    0.299 * r + 0.587 * g + 0.114 * b - 128.0,
                    -0.168_736 * r - 0.331_264 * g + 0.5 * b,
                    0.5 * r - 0.418_688 * g - 0.081_312 * b,
                ];
            }
            for block in 0..blocks * blocks {
                let (x0, y0) = (block % blocks * 8, block / blocks * 8);
                y.block(std::array::from_fn(|i| unit[(y0 + i / 8) * side + x0 + i % 8][0]), &mut bits);
            }
            for (channel, component) in [(1, &mut cb), (2, &mut cr)] {
                let data = std::array::from_fn(|i| {
                    let at = i / 8 * blocks * side + i % 8 * blocks;
                    let sum: f32 = (0..blocks * blocks).map(|k| unit[at + k / blocks * side + k % blocks][channel]).sum();
                    sum / (blocks * blocks) as f32
                });
                component.block(data, &mut bits);
            }
        }
    }
    // The last byte has ones at its end.
    bits.put(0x7f, 7);
    let mut out = bits.out;
    out.extend_from_slice(&[0xff, 0xd9]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with slow changes, an edge, and some noise.
    fn picture(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let edge = if x > w / 2 { 90 } else { 0 };
                let noise = (x * 7919 + y * 104_729) % 9;
                out.extend([(x * 255 / w) as u8, (y * 200 / h + noise) as u8, (40 + edge) as u8, 255]);
            }
        }
        out
    }

    /// The mean of the squared differences of the decoded file.
    fn error(px: &[u8], w: u32, h: u32, quality: f64) -> (usize, f64) {
        let file = encode(px, w, h, quality).unwrap();
        let back = crate::image::decode(&file).unwrap();
        assert_eq!((back.width, back.height), (w, h));
        let sum: f64 = px.iter().zip(&back.rgba[..]).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum();
        (file.len(), sum / px.len() as f64)
    }

    #[test]
    fn a_file_decodes_to_almost_the_same_pixels() {
        for (w, h) in [(1, 1), (7, 9), (16, 16), (33, 17), (200, 120)] {
            let px = picture(w, h);
            let (_, best) = error(&px, w, h, 1.0);
            assert!(best < 3.0, "{w}x{h}: {best}");
            let (_, usual) = error(&px, w, h, 0.92);
            assert!(usual < 60.0, "{w}x{h}: {usual}");
        }
    }

    #[test]
    fn the_quality_changes_the_size_of_the_file() {
        let px = picture(200, 120);
        let sizes: Vec<usize> = [0.0, 0.3, 0.8, 1.0].iter().map(|q| error(&px, 200, 120, *q).0).collect();
        assert!(sizes.is_sorted() && sizes[0] * 4 < sizes[3], "{sizes:?}");
        // A quality that is not in the range is the default.
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert_eq!(encode(&px, 200, 120, bad), encode(&px, 200, 120, DEFAULT_QUALITY));
        }
    }

    #[test]
    fn the_extremes_of_the_samples_do_not_break_the_codes() {
        // Black and white pixels next to each other give the largest coefficients.
        let px: Vec<u8> = (0..64 * 64).flat_map(|i| [if (i + i / 64) % 2 == 0 { 255 } else { 0 }; 3].into_iter().chain([255])).collect();
        assert!(error(&px, 64, 64, 1.0).1 < 3.0);
        let px: Vec<u8> = (0..64 * 64).flat_map(|i| [if i % 64 / 8 % 2 == 0 { 255 } else { 0 }, 0, 255, 255]).collect();
        assert!(error(&px, 64, 64, 1.0).1 < 3.0);
    }

    #[test]
    fn a_transparent_pixel_is_black() {
        let back = crate::image::decode(&encode(&[255, 255, 255, 0].repeat(64), 8, 8, 1.0).unwrap()).unwrap();
        assert!(back.rgba.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
    }

    #[test]
    fn sizes_that_have_no_file() {
        assert!(encode(&[], 0, 1, 0.5).is_none());
        assert!(encode(&[0; 4], 2, 1, 0.5).is_none());
        assert!(encode(&vec![0; 65_536 * 4], 65_536, 1, 0.5).is_none());
    }
}
