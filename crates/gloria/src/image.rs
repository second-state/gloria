//! Image decoding: PNG, JPEG, and BMP with the zune crates, the first frame of a GIF with the decoder of this file,
//! and WebP with the decoder of `crate::webp`.
//!
//! The bytes of the image give its format (`sniff`). The URL and the `Content-Type` header do not.
//! An SVG image is not in this file: `crate::svg` draws it at the size that the page shows.

use crate::paint::Image;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

/// The largest number of pixels that the decoder accepts. A larger image is refused, so that a page cannot use all memory.
const MAX_PIXELS: usize = 64 * 1024 * 1024;

/// The format of an image, from its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    Bmp,
    WebP,
    /// The engine does not decode the ICO format.
    Ico,
}

/// Finds the format of an image from its first bytes. The patterns are the image patterns of the MIME Sniffing
/// standard (section 6.1).
pub fn sniff(data: &[u8]) -> Option<Format> {
    if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Format::Png)
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else if data.starts_with(b"BM") {
        Some(Format::Bmp)
    } else if data.len() >= 14 && data.starts_with(b"RIFF") && &data[8..14] == b"WEBPVP" {
        Some(Format::WebP)
    } else if data.starts_with(&[0, 0, 1, 0]) || data.starts_with(&[0, 0, 2, 0]) {
        Some(Format::Ico)
    } else {
        None
    }
}

/// True if the engine decodes images of this MIME type. A `source` element with another `type` is skipped.
pub fn decodes_type(mime: &str) -> bool {
    let essence = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(essence.as_str(), "image/png" | "image/x-png" | "image/apng" | "image/jpeg" | "image/pjpeg" | "image/gif" | "image/bmp" | "image/x-ms-bmp" | "image/webp" | "image/svg+xml")
}

/// Decodes an image to RGBA pixels. Returns `None` for a format that the engine does not decode and for data that
/// is not valid.
pub fn decode(data: &[u8]) -> Option<Image> {
    match sniff(data)? {
        Format::Png => decode_png(data),
        Format::Jpeg => decode_jpeg(data),
        Format::Gif => decode_gif(data),
        Format::Bmp => decode_bmp(data),
        Format::WebP => crate::webp::decode(data),
        Format::Ico => None,
    }
}

/// The number of pixels of an image, or `None` if the image is empty or larger than the limit.
pub(crate) fn pixel_count(width: usize, height: usize) -> Option<usize> {
    let count = width.checked_mul(height)?;
    (width > 0 && height > 0 && width <= u32::MAX as usize && height <= u32::MAX as usize && count <= MAX_PIXELS).then_some(count)
}

/// Decodes a PNG image. A palette becomes colors, 16-bit samples become 8-bit samples, and an animated PNG gives
/// its default image.
fn decode_png(data: &[u8]) -> Option<Image> {
    // `to_rgba` adds the alpha channel. With the option `png_set_add_alpha_channel`, zune-png 0.5.2 gives a wrong
    // last row for a grayscale image with fewer than 8 bits for each pixel.
    let options = DecoderOptions::default().png_set_strip_to_8bit(true);
    let mut decoder = zune_png::PngDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    let count = pixel_count(width, height)?;
    let colorspace = decoder.colorspace()?;
    let pixels = decoder.decode_raw().ok()?;
    let rgba = to_rgba(&pixels, colorspace, count)?;
    Some(Image { width: width as u32, height: height as u32, rgba })
}

/// Decodes a JPEG image. The decoder converts grayscale, CMYK, and YCCK data to RGB. The orientation of the Exif
/// data turns the image.
fn decode_jpeg(data: &[u8]) -> Option<Image> {
    // The output is RGB: zune-jpeg 0.5.15 writes CMYK data wrongly to an RGBA output.
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (width, height) = (info.width as usize, info.height as usize);
    let count = pixel_count(width, height)?;
    let colorspace = decoder.output_colorspace()?;
    let orientation = decoder.exif().and_then(|e| exif_orientation(e)).unwrap_or(1);
    let pixels = decoder.decode().ok()?;
    let rgba = to_rgba(&pixels, colorspace, count)?;
    Some(orient(Image { width: width as u32, height: height as u32, rgba }, orientation))
}

fn decode_bmp(data: &[u8]) -> Option<Image> {
    let mut decoder = zune_bmp::BmpDecoder::new(ZCursor::new(data));
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    let count = pixel_count(width, height)?;
    let colorspace = decoder.colorspace()?;
    let pixels = decoder.decode().ok()?;
    let rgba = to_rgba(&pixels, colorspace, count)?;
    Some(Image { width: width as u32, height: height as u32, rgba })
}

fn to_rgba(pixels: &[u8], colorspace: ColorSpace, count: usize) -> Option<Vec<u8>> {
    let channels = colorspace.num_components();
    if pixels.len() < count.checked_mul(channels)? {
        return None;
    }
    let mut out = Vec::with_capacity(count * 4);
    match colorspace {
        ColorSpace::RGBA => out.extend_from_slice(&pixels[..count * 4]),
        ColorSpace::RGB => {
            for p in pixels.as_chunks::<3>().0.iter().take(count) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        ColorSpace::Luma => {
            for p in pixels.iter().take(count) {
                out.extend_from_slice(&[*p, *p, *p, 255]);
            }
        }
        ColorSpace::LumaA => {
            for p in pixels.as_chunks::<2>().0.iter().take(count) {
                out.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Reads the orientation (1 to 8) from Exif data. The data starts at the TIFF header.
fn exif_orientation(exif: &[u8]) -> Option<u8> {
    let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let little = match exif.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let b = exif.get(at..at.checked_add(2)?)?;
        Some(if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |at: usize| {
        let b = exif.get(at..at.checked_add(4)?)?;
        Some(if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
    };
    if u16_at(2)? != 42 {
        return None;
    }
    let directory = u32_at(4)? as usize;
    let entries = u16_at(directory)? as usize;
    for i in 0..entries {
        // An entry has 12 bytes: the tag, the type, the count, and the value.
        let entry = directory.checked_add(2 + i * 12)?;
        if u16_at(entry)? == 0x0112 {
            let value = u16_at(entry + 8)?;
            return (1..=8).contains(&value).then_some(value as u8);
        }
    }
    None
}

/// Turns an image as an Exif orientation says.
fn orient(image: Image, orientation: u8) -> Image {
    if !(2..=8).contains(&orientation) {
        return image;
    }
    let (w, h) = (image.width as usize, image.height as usize);
    // The orientations 5 to 8 exchange the width and the height.
    let (out_w, out_h) = if orientation >= 5 { (h, w) } else { (w, h) };
    let mut rgba = Vec::with_capacity(image.rgba.len());
    for y in 0..out_h {
        for x in 0..out_w {
            let (sx, sy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let at = (sy * w + sx) * 4;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image { width: out_w as u32, height: out_h as u32, rgba }
}

/// A reader of the bytes of a GIF file.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.at)?;
        self.at += 1;
        Some(b)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let part = self.data.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(part)
    }
    /// Reads data sub-blocks up to the block terminator. Data that ends early gives the bytes that are there.
    fn sub_blocks(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(length) = self.u8().filter(|l| *l > 0) {
            let length = (length as usize).min(self.data.len() - self.at);
            out.extend_from_slice(&self.data[self.at..self.at + length]);
            self.at += length;
        }
        out
    }
}

/// Decodes the first frame of a GIF image (GIF89a specification). The size of the result is the size of the
/// logical screen. The pixels that the frame does not cover are transparent.
fn decode_gif(data: &[u8]) -> Option<Image> {
    let mut bytes = Bytes { data, at: 6 };
    let (screen_w, screen_h) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let packed = bytes.u8()?;
    bytes.take(2)?;
    let table = |bytes: &mut Bytes<'_>, packed: u8| bytes.take(3 << ((packed & 7) + 1)).map(<[u8]>::to_vec);
    let global = if packed & 0x80 != 0 { Some(table(&mut bytes, packed)?) } else { None };
    let mut transparent = None;
    loop {
        match bytes.u8()? {
            // An extension. The graphic control extension has the transparent color of the next frame.
            0x21 => {
                let label = bytes.u8()?;
                let block = bytes.sub_blocks();
                if label == 0xF9 && block.len() >= 4 {
                    transparent = (block[0] & 1 != 0).then_some(block[3]);
                }
            }
            0x2C => break,
            _ => return None,
        }
    }
    let (left, top) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let (frame_w, frame_h) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let packed = bytes.u8()?;
    let local = if packed & 0x80 != 0 { Some(table(&mut bytes, packed)?) } else { None };
    let palette = local.or(global).unwrap_or_default();
    let interlaced = packed & 0x40 != 0;
    // A file without a logical screen size has the size of its frame.
    let (width, height) = if screen_w == 0 || screen_h == 0 { (left + frame_w, top + frame_h) } else { (screen_w, screen_h) };
    let count = pixel_count(width, height)?;
    pixel_count(frame_w, frame_h)?;
    let min_code_size = bytes.u8()?;
    let indexes = lzw(&bytes.sub_blocks(), min_code_size, frame_w * frame_h)?;
    // The rows of an interlaced frame come in four passes.
    let mut rows: Vec<usize> = Vec::with_capacity(frame_h);
    if interlaced {
        for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
            rows.extend((start..frame_h).step_by(step));
        }
    } else {
        rows.extend(0..frame_h);
    }
    let mut rgba = vec![0u8; count * 4];
    for (i, index) in indexes.iter().enumerate() {
        let (x, y) = (left + i % frame_w, top + rows[i / frame_w]);
        if x >= width || y >= height || Some(*index) == transparent {
            continue;
        }
        if let Some(color) = palette.get(*index as usize * 3..*index as usize * 3 + 3) {
            rgba[(y * width + x) * 4..][..4].copy_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    Some(Image { width: width as u32, height: height as u32, rgba })
}

/// Decodes the LZW data of a GIF frame to at most `limit` color indexes. Data that ends early gives the indexes
/// that are there.
fn lzw(data: &[u8], min_code_size: u8, limit: usize) -> Option<Vec<u8>> {
    if !(1..=11).contains(&min_code_size) {
        return None;
    }
    let clear = 1usize << min_code_size;
    let end = clear + 1;
    // Each code of the table is a code before it and one more index.
    let mut prefix = vec![0u16; 4096];
    let mut suffix = vec![0u8; 4096];
    for (i, s) in suffix.iter_mut().enumerate().take(clear) {
        *s = i as u8;
    }
    let mut out = Vec::with_capacity(limit);
    let mut stack = Vec::new();
    let (mut size, mut next, mut previous) = (min_code_size as u32 + 1, end + 1, None::<usize>);
    let (mut bits, mut bit_count) = (0u32, 0u32);
    let mut first = 0u8;
    for byte in data {
        bits |= (*byte as u32) << bit_count;
        bit_count += 8;
        while bit_count >= size {
            let code = (bits & ((1 << size) - 1)) as usize;
            bits >>= size;
            bit_count -= size;
            if code == clear {
                (size, next, previous) = (min_code_size as u32 + 1, end + 1, None);
                continue;
            }
            if code == end || out.len() >= limit {
                return Some(out);
            }
            let Some(before) = previous else {
                // The first code after a clear code is one index.
                if code >= clear {
                    return Some(out);
                }
                first = code as u8;
                out.push(first);
                previous = Some(code);
                continue;
            };
            // A code that is not in the table yet is the code before it and the first index of that code.
            let mut current = code;
            if code >= next {
                if code > next {
                    return Some(out);
                }
                stack.push(first);
                current = before;
            }
            while current >= clear {
                stack.push(suffix[current]);
                current = prefix[current] as usize;
            }
            first = current as u8;
            stack.push(first);
            while let Some(index) = stack.pop() {
                if out.len() < limit {
                    out.push(index);
                }
            }
            if next < 4096 {
                prefix[next] = before as u16;
                suffix[next] = first;
                next += 1;
                if next == 1 << size && size < 12 {
                    size += 1;
                }
            }
            previous = Some(code);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in data {
            crc ^= *byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = name.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }

    /// A PNG file. `rows` has the bytes of each row without the filter byte. The data is not compressed.
    /// `chunks` are the chunks between `IHDR` and `IDAT`.
    fn png(width: u32, height: u32, depth: u8, color_type: u8, chunks: &[(&[u8; 4], &[u8])], rows: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut header = Vec::new();
        header.extend_from_slice(&width.to_be_bytes());
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[depth, color_type, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &header);
        for (name, data) in chunks {
            chunk(&mut out, name, data);
        }
        let mut raw = Vec::new();
        for row in rows {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        // A zlib stream with one stored block.
        let mut zlib = vec![0x78, 0x01, 0x01];
        zlib.extend_from_slice(&(raw.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw);
        let (mut a, mut b) = (1u32, 0u32);
        for byte in &raw {
            a = (a + *byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
        chunk(&mut out, b"IDAT", &zlib);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// A GIF file with one frame. The LZW data has a clear code before each index, so each code has the same size.
    fn gif(screen: (u16, u16), frame: (u16, u16, u16, u16), interlaced: bool, transparent: Option<u8>, palette: &[[u8; 3]; 4], indexes: &[u8]) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&screen.0.to_le_bytes());
        out.extend_from_slice(&screen.1.to_le_bytes());
        // A global color table with 4 colors.
        out.extend_from_slice(&[0x81, 0, 0]);
        for color in palette {
            out.extend_from_slice(color);
        }
        if let Some(index) = transparent {
            out.extend_from_slice(&[0x21, 0xF9, 4, 1, 0, 0, index, 0]);
        }
        out.push(0x2C);
        for v in [frame.0, frame.1, frame.2, frame.3] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.push(if interlaced { 0x40 } else { 0 });
        // The smallest code size is 2: the clear code is 4, the end code is 5, and each code has 3 bits.
        out.push(2);
        let mut codes = Vec::new();
        for index in indexes {
            codes.extend_from_slice(&[4, *index]);
        }
        codes.push(5);
        let (mut bits, mut count, mut data) = (0u32, 0, Vec::new());
        for code in codes {
            bits |= (code as u32) << count;
            count += 3;
            while count >= 8 {
                data.push(bits as u8);
                bits >>= 8;
                count -= 8;
            }
        }
        if count > 0 {
            data.push(bits as u8);
        }
        for part in data.chunks(255) {
            out.push(part.len() as u8);
            out.extend_from_slice(part);
        }
        out.extend_from_slice(&[0, 0x3B]);
        out
    }

    /// A BMP file with 24 bits for each pixel. `rows` are from top to bottom.
    fn bmp(width: u32, rows: &[&[[u8; 3]]]) -> Vec<u8> {
        let row_length = (width as usize * 3).div_ceil(4) * 4;
        let size = 54 + row_length * rows.len();
        let mut out = b"BM".to_vec();
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        out.extend_from_slice(&[1, 0, 24, 0]);
        out.extend_from_slice(&[0; 24]);
        // The rows of the file are from bottom to top, and a pixel is blue, green, red.
        for row in rows.iter().rev() {
            let mut line: Vec<u8> = row.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
            line.resize(row_length, 0);
            out.extend_from_slice(&line);
        }
        out
    }

    fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * image.width + x) * 4) as usize;
        [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2], image.rgba[at + 3]]
    }

    fn near(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
    }

    #[test]
    fn the_bytes_give_the_format() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Some(Format::Png));
        assert_eq!(sniff(b"\x89PNG"), None);
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(Format::Jpeg));
        assert_eq!(sniff(b"GIF89a.."), Some(Format::Gif));
        assert_eq!(sniff(b"GIF87a.."), Some(Format::Gif));
        assert_eq!(sniff(b"BM......"), Some(Format::Bmp));
        assert_eq!(sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Some(Format::WebP));
        assert_eq!(sniff(&[0, 0, 1, 0, 1, 0]), Some(Format::Ico));
        assert_eq!(sniff(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
        assert_eq!(sniff(b""), None);
        // Data that is not valid, and a format that this file does not decode.
        assert!(decode(b"RIFF\x10\0\0\0WEBPVP8 ........").is_none());
        assert!(decode(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none());
        assert!(decodes_type("image/png") && decodes_type("IMAGE/JPEG; q=1") && decodes_type("image/gif") && decodes_type("image/bmp"));
        // An SVG image is not a raster format: `crate::svg` draws it.
        assert!(decodes_type("image/svg+xml") && decodes_type("image/webp"));
        assert!(!decodes_type("image/avif") && !decodes_type("image/x-icon") && !decodes_type(""));
    }

    #[test]
    fn png_color_types_become_rgba() {
        // RGB with 8 bits.
        let image = decode(&png(2, 1, 8, 2, &[], &[&[255, 0, 0, 0, 0, 255]])).expect("an RGB image");
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 0, 255, 255]);
        // RGB with 16 bits: the decoder keeps the high byte of each sample.
        let image = decode(&png(1, 1, 16, 2, &[], &[&[0x12, 0x34, 0xAB, 0xCD, 0xFF, 0xFF]])).expect("a 16-bit image");
        assert_eq!(image.rgba, [0x12, 0xAB, 0xFF, 255]);
        // Gray with alpha, 16 bits.
        let image = decode(&png(1, 1, 16, 4, &[], &[&[0x80, 0x00, 0x40, 0x00]])).expect("a 16-bit gray image");
        assert_eq!(image.rgba, [0x80, 0x80, 0x80, 0x40]);
        // A palette with 2 bits for each pixel, and a `tRNS` chunk that makes the second color transparent.
        let palette: &[u8] = &[10, 20, 30, 40, 50, 60, 70, 80, 90];
        let image = decode(&png(3, 1, 2, 3, &[(b"PLTE", palette), (b"tRNS", &[255, 0])], &[&[0b00_01_10_00]])).expect("a palette image");
        assert_eq!(image.rgba, [10, 20, 30, 255, 40, 50, 60, 0, 70, 80, 90, 255]);
        // A palette without transparency.
        let image = decode(&png(2, 1, 8, 3, &[(b"PLTE", palette)], &[&[2, 0]])).expect("a palette image");
        assert_eq!(image.rgba, [70, 80, 90, 255, 10, 20, 30, 255]);
        // Gray with 1 bit for each pixel.
        let image = decode(&png(2, 2, 1, 0, &[], &[&[0b1000_0000], &[0b0100_0000]])).expect("a 1-bit image");
        assert_eq!(image.rgba, [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255]);
        // Data that is not valid.
        assert!(decode(b"\x89PNG\r\n\x1a\nnot a png").is_none());
    }

    #[test]
    fn an_animated_png_gives_its_default_image() {
        // The animation control chunk, and the frame control chunk of a frame that is the default image.
        let actl: &[u8] = &[0, 0, 0, 1, 0, 0, 0, 0];
        let mut fctl = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1];
        fctl.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 10, 0, 0]);
        let image = decode(&png(1, 1, 8, 2, &[(b"acTL", actl), (b"fcTL", &fctl)], &[&[1, 2, 3]])).expect("the default image");
        assert_eq!(image.rgba, [1, 2, 3, 255]);
    }

    #[test]
    fn gif_first_frame() {
        let palette = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [9, 9, 9]];
        let image = decode(&gif((2, 2), (0, 0, 2, 2), false, None, &palette, &[0, 1, 2, 3])).expect("a GIF image");
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 9, 9, 9, 255]);
        // A transparent color, and a frame that is smaller than the logical screen.
        let image = decode(&gif((3, 2), (1, 1, 2, 1), false, Some(1), &palette, &[0, 1])).expect("a GIF image");
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&image, 1, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&image, 2, 1), [0, 0, 0, 0]);
        // An interlaced frame with 5 rows: the file has the rows 0, 4, 2, 1, 3.
        let image = decode(&gif((1, 5), (0, 0, 1, 5), true, None, &palette, &[0, 1, 2, 0, 1])).expect("an interlaced image");
        let column: Vec<usize> = (0..5).map(|y| pixel(&image, 0, y)[..3].iter().position(|c| *c != 0).unwrap_or(3)).collect();
        assert_eq!(column, [0, 0, 2, 1, 1]);
        // Data that stops early is not an error: the rest is transparent.
        let mut short = gif((2, 2), (0, 0, 2, 2), false, None, &palette, &[0, 1, 2, 3]);
        short.truncate(short.len() - 4);
        assert!(decode(&short).is_some());
        assert!(decode(b"GIF89a").is_none());
    }

    #[test]
    fn gif_lzw_codes_grow() {
        // The codes of the string "0 0 0 0 0 0 0" with a table that grows: clear, 0, 6 (= 0 0), 7 (= 0 0 0), 0, end.
        let codes: [(u32, u32); 6] = [(4, 3), (0, 3), (6, 3), (7, 3), (0, 4), (5, 4)];
        let (mut bits, mut count, mut data) = (0u32, 0, Vec::new());
        for (code, size) in codes {
            bits |= code << count;
            count += size;
            while count >= 8 {
                data.push(bits as u8);
                bits >>= 8;
                count -= 8;
            }
        }
        data.push(bits as u8);
        assert_eq!(lzw(&data, 2, 100), Some(vec![0; 7]));
        assert_eq!(lzw(&data, 2, 3), Some(vec![0; 3]));
        assert_eq!(lzw(&data, 0, 3), None);
    }

    #[test]
    fn bmp_becomes_rgba() {
        let image = decode(&bmp(2, &[&[[255, 0, 0], [0, 255, 0]], &[[0, 0, 255], [1, 2, 3]]])).expect("a BMP image");
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 1, 2, 3, 255]);
        assert!(decode(b"BM not a bitmap").is_none());
    }

    /// The tests of the WebP decoder are in `tests/webp.rs`.
    #[test]
    fn webp_becomes_rgba() {
        let image = decode(include_bytes!("../tests/webp/lossless-1x1.webp")).expect("a WebP image");
        assert_eq!((image.width, image.height, image.rgba), (1, 1, vec![200, 100, 50, 255]));
        let image = decode(include_bytes!("../tests/webp/lossy-16x16.webp")).expect("a WebP image");
        assert_eq!((image.width, image.height, image.rgba.len()), (16, 16, 1024));
    }

    /// The JPEG files have 16 by 8 pixels: the left half is red, the right half is blue.
    #[test]
    fn jpeg_color_spaces_become_rgba() {
        let rgb = decode(include_bytes!("../tests/images/halves.jpg")).expect("an RGB JPEG image");
        assert_eq!((rgb.width, rgb.height), (16, 8));
        assert!(near(pixel(&rgb, 2, 4), [255, 0, 0, 255], 40), "{:?}", pixel(&rgb, 2, 4));
        assert!(near(pixel(&rgb, 13, 4), [0, 0, 255, 255], 40), "{:?}", pixel(&rgb, 13, 4));
        // A grayscale file: the two halves are gray, and the red half is lighter than the blue half.
        let gray = decode(include_bytes!("../tests/images/halves-gray.jpg")).expect("a grayscale JPEG image");
        let (left, right) = (pixel(&gray, 2, 4), pixel(&gray, 13, 4));
        assert!(left[0] == left[1] && left[1] == left[2] && left[3] == 255, "{left:?}");
        assert!(left[0] > right[0] + 20, "{left:?} {right:?}");
        // A CMYK file.
        let cmyk = decode(include_bytes!("../tests/images/halves-cmyk.jpg")).expect("a CMYK JPEG image");
        assert_eq!((cmyk.width, cmyk.height), (16, 8));
        let (left, right) = (pixel(&cmyk, 2, 4), pixel(&cmyk, 13, 4));
        assert!(left[0] > 180 && left[2] < 90 && left[3] == 255, "{left:?}");
        assert!(right[2] > 120 && right[0] < 90, "{right:?}");
    }

    #[test]
    fn jpeg_exif_orientation_turns_the_image() {
        let plain = include_bytes!("../tests/images/halves.jpg");
        // An Exif segment with one entry: the orientation.
        let with = |orientation: u8| {
            let mut tiff = b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01".to_vec();
            tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, orientation, 0, 0, 0, 0, 0, 0]);
            let mut out = plain[..2].to_vec();
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&(tiff.len() as u16 + 2).to_be_bytes());
            out.extend_from_slice(&tiff);
            out.extend_from_slice(&plain[2..]);
            out
        };
        let red = |image: &Image, x: u32, y: u32| pixel(image, x, y)[0] > 150;
        // 1: no change.
        let image = decode(&with(1)).expect("a JPEG image");
        assert_eq!((image.width, image.height), (16, 8));
        assert!(red(&image, 2, 4) && !red(&image, 13, 4));
        // 3: a half turn. The red half is at the right.
        let image = decode(&with(3)).expect("a JPEG image");
        assert_eq!((image.width, image.height), (16, 8));
        assert!(!red(&image, 2, 4) && red(&image, 13, 4));
        // 6: a quarter turn clockwise. The left side becomes the top side.
        let image = decode(&with(6)).expect("a JPEG image");
        assert_eq!((image.width, image.height), (8, 16));
        assert!(red(&image, 4, 2) && !red(&image, 4, 13));
        // 8: a quarter turn counterclockwise. The left side becomes the bottom side.
        let image = decode(&with(8)).expect("a JPEG image");
        assert_eq!((image.width, image.height), (8, 16));
        assert!(!red(&image, 4, 2) && red(&image, 4, 13));
    }

    #[test]
    fn orientations_move_the_pixels() {
        // A 2 by 1 image with the pixels A and B.
        let (a, b) = ([1, 1, 1, 255], [2, 2, 2, 255]);
        let image = || Image { width: 2, height: 1, rgba: [a, b].concat() };
        let turned = |o: u8| {
            let i = orient(image(), o);
            (i.width, i.height, i.rgba.as_chunks::<4>().0.to_vec())
        };
        assert_eq!(turned(1), (2, 1, vec![a, b]));
        assert_eq!(turned(2), (2, 1, vec![b, a]));
        assert_eq!(turned(3), (2, 1, vec![b, a]));
        assert_eq!(turned(4), (2, 1, vec![a, b]));
        assert_eq!(turned(5), (1, 2, vec![a, b]));
        assert_eq!(turned(6), (1, 2, vec![a, b]));
        assert_eq!(turned(7), (1, 2, vec![b, a]));
        assert_eq!(turned(8), (1, 2, vec![b, a]));
    }
}
