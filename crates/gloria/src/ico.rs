//! The decoder of the ICO and CUR formats. The file has a directory of images. An entry is a PNG file, or a BMP image
//! without its file header: the color rows, and then a mask with 1 bit for each pixel.
//!
//! The data is not trusted. Each read has a check, and the numbers of the entries that the decoder sorts and tries have
//! limits.

use crate::image::{decode_png, pixel_count, png_header, sniff, Format, Header};
use crate::paint::Image;

/// The largest number of entries that the decoder reads, and that it tries to decode.
const MAX_ENTRIES: usize = 256;
const MAX_TRIES: usize = 4;

struct Entry<'a> {
    width: u32,
    height: u32,
    bits: u16,
    data: &'a [u8],
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Decodes one image of the file. `size`: the smallest image that has this width and height at least, or the largest
/// image. `None`: the largest image, as Chrome does for an `img` element. Of two images with one size, the one with
/// more bits for each pixel is better.
pub(crate) fn decode(data: &[u8], size: Option<u32>) -> Option<Image> {
    entries(data, size)?.iter().take(MAX_TRIES).find_map(|e| if sniff(e.data) == Some(Format::Png) { decode_png(e.data) } else { decode_dib(e.data) })
}

/// The size of the picture that `decode` gives, and the memory that it needs. If the data of the best
/// entry is not valid after its header, `decode` can give a picture with another size.
pub(crate) fn header(data: &[u8], size: Option<u32>) -> Option<Header> {
    let read = |e: &Entry| if sniff(e.data) == Some(Format::Png) { png_header(e.data) } else { dib_header(e.data) };
    let tried: Vec<Header> = entries(data, size)?.iter().take(MAX_TRIES).filter_map(read).collect();
    let best = tried.first()?;
    // Another entry can need more memory than the best one.
    let work = tried.iter().map(|h| h.work(0)).max()?;
    Some(Header::new(best.width as usize, best.height as usize, work, work))
}

/// The header of a BMP image without its file header.
fn dib_header(data: &[u8]) -> Option<Header> {
    let Dib { width, height, count, .. } = dib(data)?;
    Some(Header::new(width, height, count * 4, count * 4))
}

/// The entries of the file, the best one first.
fn entries(data: &[u8], size: Option<u32>) -> Option<Vec<Entry<'_>>> {
    let count = usize::from(u16_at(data, 4)?).min(MAX_ENTRIES);
    // In a CUR file, the field of the bits has a coordinate of the hot spot.
    let cursor = data.get(2) == Some(&2);
    let mut entries: Vec<Entry> = (0..count)
        .filter_map(|i| {
            let e = data.get(6 + i * 16..22 + i * 16)?;
            let (length, offset) = (u32_at(e, 8)? as usize, u32_at(e, 12)? as usize);
            // A file that is too short gives the bytes that it has.
            let data = data.get(offset..)?;
            let data = &data[..data.len().min(length)];
            let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
            Some(Entry { width: side(e[0]), height: side(e[1]), bits: if cursor { 0 } else { u16_at(e, 6)? }, data })
        })
        .collect();
    let area = |e: &Entry| e.width * e.height;
    entries.sort_by_key(|e| {
        let enough = size.is_none_or(|s| e.width >= s && e.height >= s);
        let order = if enough && size.is_some() { u32::MAX - area(e) } else { area(e) };
        std::cmp::Reverse((enough, order, e.bits))
    });
    Some(entries)
}

/// The header of a BMP image without its file header.
struct Dib {
    width: usize,
    height: usize,
    count: usize,
    top_down: bool,
    bits: usize,
    colors: usize,
    masks: [u32; 3],
    /// The place of the palette or of the pixels.
    at: usize,
}

/// Reads the header of a BMP image without its file header. The height in the header is the height of the colors and of
/// the mask.
fn dib(data: &[u8]) -> Option<Dib> {
    let header = u32_at(data, 0)? as usize;
    if header < 40 {
        return None;
    }
    let width = i32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    let double = i32::from_le_bytes(data.get(8..12)?.try_into().ok()?);
    let (width, height, top_down) = (usize::try_from(width).ok()?, (double.unsigned_abs() / 2) as usize, double < 0);
    let count = pixel_count(width, height)?;
    let (bits, compression) = (usize::from(u16_at(data, 14)?), u32_at(data, 16)?);
    let colors = u32_at(data, 32)? as usize;
    let mut at = header;
    // The masks of `BI_BITFIELDS` come after the header of 40 bytes. Only the usual places of the channels are read.
    let mut masks = [0x7C00, 0x03E0, 0x001F];
    match (compression, bits) {
        (0, 1 | 4 | 8 | 16 | 24 | 32) => {}
        (3, 16 | 32) => {
            for (i, mask) in masks.iter_mut().enumerate() {
                *mask = u32_at(data, 40 + i * 4)?;
            }
            if header == 40 {
                at += 12;
            }
            if bits == 32 && masks != [0x00FF_0000, 0xFF00, 0xFF] {
                return None;
            }
        }
        _ => return None,
    }
    Some(Dib { width, height, count, top_down, bits, colors, masks, at })
}

/// Decodes a BMP image without its file header.
fn decode_dib(data: &[u8]) -> Option<Image> {
    let Dib { width, height, count, top_down, bits, colors, masks, mut at } = dib(data)?;
    let palette = if bits <= 8 {
        let most = 1 << bits;
        let n = if colors == 0 { most } else { colors.min(most) };
        let table = data.get(at..at.checked_add(n * 4)?)?;
        at += n * 4;
        table
    } else {
        at = at.checked_add(colors.min(256) * 4)?;
        &[]
    };
    let stride = (width * bits).div_ceil(32) * 4;
    let rows = data.get(at..at.checked_add(stride.checked_mul(height)?)?)?;
    let mask_stride = width.div_ceil(32) * 4;
    let mask = data.get(at + rows.len()..).unwrap_or(&[]);
    let place = |y: usize| if top_down { y } else { height - 1 - y };
    let channel = |v: u32, mask: u32| if mask == 0 { 0 } else { ((u64::from(v & mask) * 255 + u64::from(mask) / 2) / u64::from(mask)) as u8 };
    let mut rgba = Vec::with_capacity(count * 4);
    for y in 0..height {
        let row = &rows[place(y) * stride..][..stride];
        for x in 0..width {
            let p = match bits {
                32 => [row[x * 4 + 2], row[x * 4 + 1], row[x * 4], row[x * 4 + 3]],
                24 => [row[x * 3 + 2], row[x * 3 + 1], row[x * 3], 255],
                16 => {
                    let v = u32::from(u16_at(row, x * 2)?);
                    [channel(v, masks[0]), channel(v, masks[1]), channel(v, masks[2]), 255]
                }
                _ => {
                    let index = usize::from(row[x * bits / 8] >> (8 - bits - x * bits % 8)) & ((1 << bits) - 1);
                    // An index after the end of the palette is black.
                    palette.get(index * 4..index * 4 + 3).map_or([0, 0, 0, 255], |c| [c[2], c[1], c[0], 255])
                }
            };
            rgba.extend_from_slice(&p);
        }
    }
    // An image with 32 bits and without alpha uses the mask, as an image with fewer bits does.
    if bits < 32 || rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        for y in 0..height {
            for x in 0..width {
                let hidden = mask.get(place(y) * mask_stride + x / 8).is_some_and(|b| b >> (7 - x % 8) & 1 == 1);
                rgba[(y * width + x) * 4 + 3] = if hidden { 0 } else { 255 };
            }
        }
    }
    Some(Image { width: width as u32, height: height as u32, rgba })
}
