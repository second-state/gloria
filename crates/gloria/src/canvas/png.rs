//! The PNG writer of a canvas (`toDataURL`, `toBlob`).
//!
//! The encoder of `zune-png` stores the pixels without compression: a canvas of 300 by 150 pixels then gives a
//! string of 240 000 characters, and a script that reads each character of that string needs too many steps.
//! This writer compresses with DEFLATE: matches of LZ77 and the fixed Huffman codes (RFC 1951, section 3.2.6).
//! Each row has the filter `Up`, so the rows of an area with one color are zeros.

/// The bits of a DEFLATE stream.
struct Bits {
    out: Vec<u8>,
    hold: u64,
    count: u32,
}

impl Bits {
    /// Writes `count` bits, the lowest bit first.
    fn put(&mut self, value: u32, count: u32) {
        self.hold |= (value as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.hold as u8);
            self.hold >>= 8;
            self.count -= 8;
        }
    }

    /// Writes a Huffman code: its highest bit first.
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }

    /// A literal or a length symbol with its fixed code.
    fn symbol(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xC0 + s - 280, 8),
        }
    }
}

const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

const WINDOW: usize = 32768;
const HASH_BITS: u32 = 15;
/// The number of older places with the same hash that the search tries.
const CHAIN: usize = 8;
const NONE: u32 = u32::MAX;

/// Compresses data to a zlib stream.
fn deflate(data: &[u8]) -> Vec<u8> {
    let mut bits = Bits { out: vec![0x78, 0x01], hold: 0, count: 0 };
    // One block, the last one, with the fixed codes.
    bits.put(1, 1);
    bits.put(1, 2);
    let hash = |i: usize| ((u32::from(data[i]) << 16 | u32::from(data[i + 1]) << 8 | u32::from(data[i + 2])).wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize;
    // The last place of each hash, and for each place of the window the place before it with the same hash.
    let mut head = vec![NONE; 1 << HASH_BITS];
    let mut before = vec![NONE; WINDOW];
    let mut i = 0;
    while i < data.len() {
        let (mut best, mut distance) = (0, 0);
        if i + 3 <= data.len() {
            let limit = (data.len() - i).min(258);
            let mut at = head[hash(i)];
            for _ in 0..CHAIN {
                if at == NONE || i - at as usize > WINDOW {
                    break;
                }
                let from = at as usize;
                let length = (0..limit).take_while(|k| data[from + k] == data[i + k]).count();
                if length > best {
                    (best, distance) = (length, i - from);
                    if length == limit {
                        break;
                    }
                }
                at = before[from % WINDOW];
            }
        }
        let step = if best >= 3 {
            let l = LENGTH_BASE.iter().rposition(|b| usize::from(*b) <= best).unwrap_or(0);
            bits.symbol(257 + l as u32);
            bits.put((best - usize::from(LENGTH_BASE[l])) as u32, u32::from(LENGTH_EXTRA[l]));
            let d = DIST_BASE.iter().rposition(|b| usize::from(*b) <= distance).unwrap_or(0);
            bits.code(d as u32, 5);
            bits.put((distance - usize::from(DIST_BASE[d])) as u32, u32::from(DIST_EXTRA[d]));
            best
        } else {
            bits.symbol(u32::from(data[i]));
            1
        };
        // A long match of one byte value gives the same hash at each place: the first places are enough.
        for k in i..(i + step.min(16)).min(data.len().saturating_sub(2)) {
            let h = hash(k);
            before[k % WINDOW] = head[h];
            head[h] = k as u32;
        }
        i += step;
    }
    bits.symbol(256);
    bits.put(0, 7);
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    bits.out.extend_from_slice(&(b << 16 | a).to_be_bytes());
    bits.out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encodes RGBA pixels without premultiplied alpha as a PNG file. `None`: the size is zero, the data does not
/// have the size, or the data is too long for the positions of the encoder.
pub fn encode(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if width == 0 || height == 0 || rgba.len() != row * height as usize || rgba.len() >= NONE as usize - height as usize {
        return None;
    }
    let mut raw = Vec::with_capacity(rgba.len() + height as usize);
    for y in 0..height as usize {
        let line = &rgba[y * row..(y + 1) * row];
        // The filter `Up`: each byte minus the byte above it.
        raw.push(2);
        if y == 0 {
            raw.extend_from_slice(line);
        } else {
            raw.extend(line.iter().zip(&rgba[(y - 1) * row..y * row]).map(|(a, b)| a.wrapping_sub(*b)));
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // 8 bits for each channel, RGBA, and no interlace.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &deflate(&raw));
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(rgba: &[u8], w: u32, h: u32) -> usize {
        let png = encode(rgba, w, h).expect("a file");
        let image = crate::image::decode(&png).expect("the decoder of the page reads the file");
        assert_eq!((image.width, image.height), (w, h));
        assert_eq!(image.rgba, rgba);
        png.len()
    }

    #[test]
    fn the_decoder_of_the_page_reads_each_file() {
        // One pixel, a flat area, a gradient, and bytes without a pattern.
        round_trip(&[1, 2, 3, 4], 1, 1);
        assert!(round_trip(&[200, 40, 40, 255].repeat(300 * 150), 300, 150) < 4000);
        assert!(round_trip(&vec![0; 1000 * 700 * 4], 1000, 700) < 30000);
        let ramp: Vec<u8> = (0..64 * 64).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 4) as u8, 128, 255]).collect();
        assert!(round_trip(&ramp, 64, 64) < ramp.len() / 4);
        let mut seed = 1u32;
        let noise: Vec<u8> = (0..97 * 31 * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        round_trip(&noise, 97, 31);
        // Rows that repeat at a distance longer than the window.
        let wide: Vec<u8> = (0..9000 * 3).flat_map(|i| [(i % 9000 % 251) as u8, (i % 7) as u8, 0, 255]).collect();
        round_trip(&wide, 9000, 3);
    }

    #[test]
    fn a_wrong_size_gives_no_file() {
        assert!(encode(&[0; 4], 0, 1).is_none());
        assert!(encode(&[0; 7], 1, 2).is_none());
    }
}
