//! WebP images: the RIFF container (WebP Container Specification), the lossy format (`webp/vp8.rs`, RFC 6386), and
//! the lossless format (`webp/vp8l.rs`, RFC 9649).
//!
//! The decoder gives one picture. For an animation it gives the first frame on a transparent canvas; `crate::animated`
//! reads the other frames. It does not read the color profile, the Exif data, and the XMP data.
//!
//! The data is not trusted. The decoder refuses a size that is larger than the limit of `crate::image` before it
//! allocates. The input bounds each loop and each table. No function calls itself.
//!
//! Working memory at the peak, for a picture of N pixels (the result has 4 N bytes and is a part of each number):
//! - lossless: 4 N bytes, the images of the transforms (about 0.75 N bytes if the file has each of them with the
//!   smallest block), and the prefix codes;
//! - lossy, with an alpha plane or without one: 5.5 N bytes (the Y, U, and V planes have 1.5 N bytes), and for an
//!   alpha plane with lossless compression the images of its transforms and its prefix codes. The decoder of the
//!   alpha plane writes into the buffer of the result.
//!
//! The prefix codes of the lossless format: a code uses 2 bytes for each symbol, and the data must have the length
//! of each symbol, so the data bounds this memory. The fast tables use 2560 bytes for each group of codes, and
//! the decoder makes them only if the picture has 4096 pixels or more for each group (or 16 groups or fewer).

mod tables;
mod vp8;
mod vp8l;

use crate::image::pixel_count;
use crate::paint::Image;

/// The chunks of a RIFF file. A chunk whose stated size is larger than the data gives the bytes that are there.
struct Chunks<'a> {
    data: &'a [u8],
}

impl<'a> Iterator for Chunks<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let header = self.data.get(..8)?;
        let name = [header[0], header[1], header[2], header[3]];
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let body = &self.data[8..];
        let payload = &body[..size.min(body.len())];
        // A chunk with an odd size has one byte after it.
        self.data = size.checked_add(size & 1).and_then(|padded| body.get(padded..)).unwrap_or(&[]);
        Some((name, payload))
    }
}

fn u24(bytes: &[u8]) -> usize {
    bytes[0] as usize | (bytes[1] as usize) << 8 | (bytes[2] as usize) << 16
}

/// The width and the height of the picture of a WebP file, and the largest number of bytes that `decode` holds at one
/// time (the comment of the module has the numbers). `None`: the file is not valid, or the picture is too large.
pub(crate) fn size(data: &[u8]) -> Option<(usize, usize, usize)> {
    let mut chunks = chunks(data)?;
    let (name, payload) = chunks.next()?;
    let (width, height, work) = match &name {
        b"VP8 " => vp8::size(payload).map(|(w, h)| (w, h, 11))?,
        b"VP8L" => vp8l::header(payload).map(|(w, h, _)| (w, h, 10))?,
        b"VP8X" if payload.len() >= 10 => {
            // The frame of an animation can have the size of the canvas and a buffer of its own.
            let work = if chunks.any(|(name, _)| &name == b"ANMF") { 19 } else { 11 };
            (u24(&payload[4..7]) + 1, u24(&payload[7..10]) + 1, work)
        }
        _ => return None,
    };
    // The numbers are halves of a byte for each pixel.
    Some((width, height, pixel_count(width, height)? * work / 2))
}

/// The chunks after the header of a WebP file.
fn chunks(data: &[u8]) -> Option<Chunks<'_>> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let stated = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let end = stated.checked_add(8).map_or(data.len(), |end| end.min(data.len()));
    Some(Chunks { data: data.get(12..end)? })
}

/// Decodes a WebP file to RGBA pixels. Returns `None` for data that is not valid. If the data of the picture ends
/// early, the rows that are not there are transparent.
pub(crate) fn decode(data: &[u8]) -> Option<Image> {
    let mut chunks = chunks(data)?;
    let (name, payload) = chunks.next()?;
    match &name {
        b"VP8 " => lossy(payload, None),
        b"VP8L" => lossless(payload),
        b"VP8X" => extended(payload, chunks),
        _ => None,
    }
}

/// Decodes the extended format: a header with the size of the canvas, then the chunks of a picture or of the
/// frames of an animation, and chunks with other data.
fn extended(header: &[u8], chunks: Chunks<'_>) -> Option<Image> {
    if header.len() < 10 {
        return None;
    }
    let (width, height) = (u24(&header[4..7]) + 1, u24(&header[7..10]) + 1);
    pixel_count(width, height)?;
    let mut alpha = None;
    for (name, body) in chunks {
        match &name {
            b"ALPH" => alpha = Some(body),
            b"VP8 " | b"VP8L" => {
                return picture(&name, body, alpha, (width, height));
            }
            b"ANMF" => return first_frame(body, width, height),
            // `ICCP`, `EXIF`, `XMP `, `ANIM`, and chunks that the decoder does not know.
            _ => {}
        }
    }
    None
}

/// Decodes one frame of an animation and puts it on a transparent canvas.
fn first_frame(frame: &[u8], width: usize, height: usize) -> Option<Image> {
    if frame.len() < 16 {
        return None;
    }
    // The file has the half of each offset. The last 4 bytes are the duration and the flags for the next frames.
    let (left, top) = (u24(&frame[0..3]) * 2, u24(&frame[3..6]) * 2);
    let (frame_width, frame_height) = (u24(&frame[6..9]) + 1, u24(&frame[9..12]) + 1);
    if left + frame_width > width || top + frame_height > height {
        return None;
    }
    let image = frame_picture(&frame[16..], (frame_width, frame_height))?;
    if frame_width == width && frame_height == height {
        return Some(image);
    }
    let mut rgba = vec![0u8; width * height * 4];
    for (row, source) in image.rgba.chunks_exact(frame_width * 4).enumerate() {
        let at = ((top + row) * width + left) * 4;
        rgba[at..at + frame_width * 4].copy_from_slice(source);
    }
    Some(Image { width: width as u32, height: height as u32, rgba })
}

/// Decodes the picture of a frame of an animation: the chunks of an `ANMF` chunk after its 16 bytes. The picture must
/// have the size of the frame (`crate::animated`).
pub(crate) fn frame_picture(chunks: &[u8], size: (usize, usize)) -> Option<Image> {
    let mut alpha = None;
    for (name, body) in (Chunks { data: chunks }) {
        match &name {
            b"ALPH" => alpha = Some(body),
            b"VP8 " | b"VP8L" => return picture(&name, body, alpha, size),
            _ => {}
        }
    }
    None
}

/// Decodes the chunk of a picture that must have this size. The check is before the decoder allocates.
fn picture(name: &[u8; 4], data: &[u8], alpha: Option<&[u8]>, size: (usize, usize)) -> Option<Image> {
    if name == b"VP8L" {
        vp8l::header(data).filter(|(w, h, _)| (*w, *h) == size)?;
        lossless(data)
    } else {
        vp8::size(data).filter(|s| *s == size)?;
        lossy(data, alpha)
    }
}

fn lossless(data: &[u8]) -> Option<Image> {
    let (width, height, has_alpha) = vp8l::header(data)?;
    pixel_count(width, height)?;
    let picture = vp8l::decode(&data[5..], width, height)?;
    let mut rgba = picture.pixels;
    // The decoder gives blue, green, red, alpha. Without the alpha flag of the header, each pixel is opaque.
    for pixel in rgba.as_chunks_mut::<4>().0.iter_mut().take(picture.rows * width) {
        pixel.swap(0, 2);
        if !has_alpha {
            pixel[3] = 255;
        }
    }
    Some(Image { width: width as u32, height: height as u32, rgba })
}

fn lossy(data: &[u8], alpha: Option<&[u8]>) -> Option<Image> {
    let (width, height) = vp8::size(data)?;
    pixel_count(width, height)?;
    let Some(chunk) = alpha else {
        let frame = vp8::decode(data)?;
        // The allocator gives zero bytes: the rows that the data does not have are transparent, and the decoder
        // does not write them.
        let mut rgba = vec![0u8; width * height * 4];
        frame.write_rgb(&mut rgba);
        rgba.as_chunks_mut::<4>().0.iter_mut().take(frame.rows * width).for_each(|pixel| pixel[3] = 255);
        return Some(Image { width: width as u32, height: height as u32, rgba });
    };
    // The alpha plane is first: the buffer of its decoder becomes the buffer of the result.
    let mut rgba = read_alpha(chunk, width, height)?;
    let frame = vp8::decode(data)?;
    frame.write_rgb(&mut rgba);
    rgba[frame.rows * width * 4..].fill(0);
    Some(Image { width: width as u32, height: height as u32, rgba })
}

/// Decodes an `ALPH` chunk. Returns a buffer with 4 bytes for each pixel: the last byte is the alpha value, and
/// the other bytes have no meaning.
fn read_alpha(chunk: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let (head, data) = chunk.split_first()?;
    // The bits from the lowest: the compression, the filter, the pre-processing (the decoder does not need it),
    // and 2 bits that are zero.
    let (compression, filter, processing, reserved) = (head & 3, head >> 2 & 3, head >> 4 & 3, head >> 6);
    if processing > 1 || reserved > 1 {
        return None;
    }
    let mut rgba = match compression {
        0 => {
            let values = data.get(..width * height)?;
            let mut rgba = vec![0u8; width * height * 4];
            for (pixel, value) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                pixel[3] = *value;
            }
            rgba
        }
        1 => {
            // A lossless image without its header. The green component is the alpha value.
            let picture = vp8l::decode(data, width, height)?;
            if picture.rows < height {
                return None;
            }
            let mut rgba = picture.pixels;
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel[3] = pixel[1];
            }
            rgba
        }
        _ => return None,
    };
    if filter == 0 {
        return Some(rgba);
    }
    // Each value of a filtered plane is the difference from a prediction. The first row predicts from the left.
    let at = |index: usize| index * 4 + 3;
    for x in 1..width {
        rgba[at(x)] = rgba[at(x)].wrapping_add(rgba[at(x - 1)]);
    }
    for y in 1..height {
        let row = y * width;
        // The first value of a row predicts from the value above it.
        rgba[at(row)] = rgba[at(row)].wrapping_add(rgba[at(row - width)]);
        for i in row + 1..row + width {
            let (left, above, corner) = (rgba[at(i - 1)], rgba[at(i - width)], rgba[at(i - width - 1)]);
            let prediction = match filter {
                1 => left,
                2 => above,
                _ => (left as i32 + above as i32 - corner as i32).clamp(0, 255) as u8,
            };
            rgba[at(i)] = rgba[at(i)].wrapping_add(prediction);
        }
    }
    Some(rgba)
}
