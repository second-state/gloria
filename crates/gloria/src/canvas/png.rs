//! The PNG writer of a canvas (`toDataURL`, `toBlob`).
//!
//! The encoder of `zune-png` stores the pixels without compression: a canvas of 300 by 150 pixels then gives a
//! string of 240 000 characters, and a script that reads each character of that string needs too many steps.
//! This writer compresses with the DEFLATE compressor of the page (`crate::deflate`).
//! Each row has the filter `Up`, so the rows of an area with one color are zeros.

use crate::deflate::{compress, crc32, Format};

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encodes RGBA pixels without premultiplied alpha as a PNG file. `None`: the size is zero, the data does not
/// have the size, or the data is too long for the length field of a chunk.
pub fn encode(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if width == 0 || height == 0 || rgba.len() != row * height as usize || rgba.len() >= (1 << 30) {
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
    chunk(&mut out, b"IDAT", &compress(Format::Zlib, &raw));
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
