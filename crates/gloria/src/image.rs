//! Image decoding: PNG, JPEG, and BMP with the zune crates, the first frame of a GIF with the decoder of this file,
//! WebP with the decoder of `crate::webp`, and ICO with the decoder of `crate::ico`.
//!
//! The bytes of the image give its format (`sniff`). The URL and the `Content-Type` header do not.
//! An SVG image is not in this file: `crate::svg` draws it at the size that the page shows.
//!
//! `header` gives the size of a picture and the memory that its decoder needs. The page reads it when the file arrives,
//! and it decodes the pixels when the picture shows (`crate::pictures`).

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
    /// An ICO or a CUR file.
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
    let essence = crate::ascii::trim_http(mime.split(';').next().unwrap_or("")).to_ascii_lowercase();
    matches!(essence.as_str(), "image/png" | "image/x-png" | "image/apng" | "image/jpeg" | "image/pjpeg" | "image/gif" | "image/bmp" | "image/x-ms-bmp" | "image/webp" | "image/svg+xml" | "image/x-icon" | "image/vnd.microsoft.icon")
}

/// What the header of an image file says. The page reads it before a decoder allocates memory for the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    /// The size of the picture after the turn of the Exif orientation.
    pub width: u32,
    pub height: u32,
    /// The largest number of bytes that the decoder holds at one time, with the full pixels of the result.
    full: usize,
    /// The same number for a picture with a smaller size, without the result.
    reduced: usize,
}

impl Header {
    pub(crate) fn new(width: usize, height: usize, full: usize, reduced: usize) -> Header {
        Header { width: width as u32, height: height as u32, full, reduced }
    }

    /// The number of bytes of the pixels for a shift (`decode_reduced`).
    pub fn bytes(&self, shift: u8) -> usize {
        reduced_side(self.width, shift) as usize * reduced_side(self.height, shift) as usize * 4
    }

    /// The largest number of bytes that the decoder holds at one time for a shift, with the result.
    pub fn work(&self, shift: u8) -> usize {
        if shift == 0 { self.full.max(self.bytes(0)) } else { self.reduced + self.bytes(shift) }
    }
}

/// The largest shift of `decode_reduced`.
pub(crate) const MAX_SHIFT: u8 = 6;

/// The number of pixels of a side of a picture whose pixels are the means of squares with a side of `1 << shift`. The
/// last pixel can be the mean of fewer pixels.
pub(crate) fn reduced_side(side: u32, shift: u8) -> u32 {
    side.div_ceil(1 << shift)
}

/// Reads the header of an image file. `None`: the engine does not decode the file, or the picture is larger than
/// the limit. The data after the header can still be not valid: then `decode` gives `None`.
pub(crate) fn header(data: &[u8]) -> Option<Header> {
    match sniff(data)? {
        Format::Png => png_header(data),
        Format::Jpeg => {
            let decoder = jpeg_decoder(data, ColorSpace::RGB)?;
            let (width, height, count) = jpeg_size(&decoder)?;
            let out = count * jpeg_output(&decoder).num_components();
            let held = out + jpeg_coefficients(data, count);
            let turned = jpeg_orientation(&decoder) != 1;
            // The pixels become RGBA in a second buffer, if the decoder does not give RGBA. A turn needs one more.
            let full = held.max(if out == count * 4 { out } else { out + count * 4 }).max(if turned { count * 8 } else { 0 });
            let (width, height) = if jpeg_orientation(&decoder) >= 5 { (height, width) } else { (width, height) };
            Some(Header::new(width, height, full, held))
        }
        Format::Gif => {
            let frame = gif_frame(data)?;
            // The compressed data without its block lengths, the indexes, and the picture.
            let work = data.len() + frame.width * frame.height + frame.count * 4;
            Some(Header::new(frame.screen.0, frame.screen.1, work, work))
        }
        Format::Bmp => {
            let mut decoder = zune_bmp::BmpDecoder::new(ZCursor::new(data));
            decoder.decode_headers().ok()?;
            let (width, height) = decoder.dimensions()?;
            let count = pixel_count(width, height)?;
            let out = count * decoder.colorspace()?.num_components();
            Some(Header::new(width, height, out + count * 4, out))
        }
        Format::WebP => {
            let (width, height, work) = crate::webp::size(data)?;
            Some(Header::new(width, height, work, work))
        }
        Format::Ico => crate::ico::header(data, None),
    }
}

/// Decodes an image to RGBA pixels. Returns `None` for a format that the engine does not decode and for data that
/// is not valid.
pub fn decode(data: &[u8]) -> Option<Image> {
    decode_reduced(data, 0)
}

/// `decode` for a picture that shows smaller than its pixels: each pixel of the result is the mean of a square of the
/// picture with a side of `1 << shift` pixels. The square at (0, 0) starts at the top left corner of the picture.
pub(crate) fn decode_reduced(data: &[u8], shift: u8) -> Option<Image> {
    let shift = shift.min(MAX_SHIFT);
    let small = |image: Image| Some(if shift == 0 { image } else { reduce_image(&image, shift) });
    match sniff(data)? {
        Format::Png => decode_png_reduced(data, shift),
        Format::Jpeg => decode_jpeg(data, shift),
        Format::Gif => small(decode_gif(data)?),
        Format::Bmp => decode_bmp(data, shift),
        Format::WebP => small(crate::webp::decode(data)?),
        Format::Ico => small(crate::ico::decode(data, None)?),
    }
}

/// The number of pixels of an image, or `None` if the image is empty or larger than the limit.
pub(crate) fn pixel_count(width: usize, height: usize) -> Option<usize> {
    let count = width.checked_mul(height)?;
    (width > 0 && height > 0 && width <= u32::MAX as usize && height <= u32::MAX as usize && count <= MAX_PIXELS).then_some(count)
}

/// The picture with fewer pixels, as `decode_reduced` gives it.
pub(crate) fn reduce_image(image: &Image, shift: u8) -> Image {
    if shift == 0 {
        return image.clone();
    }
    reduce::<4>(&image.rgba, image.width as usize, image.height as usize, 1, shift, |p| *p)
}

fn png_decoder(data: &[u8]) -> Option<zune_png::PngDecoder<ZCursor<&[u8]>>> {
    // `finish` adds the alpha channel. With the option `png_set_add_alpha_channel`, zune-png 0.5.2 gives a wrong
    // last row for a grayscale image with fewer than 8 bits for each pixel.
    let options = DecoderOptions::default().png_set_strip_to_8bit(true);
    let mut decoder = zune_png::PngDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    Some(decoder)
}

pub(crate) fn png_header(data: &[u8]) -> Option<Header> {
    let decoder = png_decoder(data)?;
    let (width, height) = decoder.dimensions()?;
    let count = pixel_count(width, height)?;
    let channels = decoder.colorspace()?.num_components();
    let sample = if decoder.depth()? == zune_core::bit_depth::BitDepth::Sixteen { 2 } else { 1 };
    // The decoder has a copy of the compressed data, then the data of the rows and the buffer of the result. The rows
    // have one byte more each. 16-bit samples become 8-bit samples in the buffer of the result.
    let out = count * channels * sample;
    let held = data.len() + 2 * out + 4 * height;
    let full = held.max(if channels == 4 { out } else { out + count * 4 });
    Some(Header::new(width, height, full, held))
}

/// Decodes a PNG image. A palette becomes colors, 16-bit samples become 8-bit samples, and an animated PNG gives
/// its default image.
pub(crate) fn decode_png(data: &[u8]) -> Option<Image> {
    decode_png_reduced(data, 0)
}

fn decode_png_reduced(data: &[u8], shift: u8) -> Option<Image> {
    let mut decoder = png_decoder(data)?;
    let size = decoder.dimensions()?;
    pixel_count(size.0, size.1)?;
    let colorspace = decoder.colorspace()?;
    let mut pixels = decoder.decode_raw().ok()?;
    drop(decoder);
    if pixels.capacity() >= 2 * pixels.len() {
        // The buffer had 16-bit samples.
        pixels.shrink_to_fit();
    }
    finish(pixels, colorspace, size, 1, shift)
}

fn jpeg_decoder(data: &[u8], output: ColorSpace) -> Option<zune_jpeg::JpegDecoder<ZCursor<&[u8]>>> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(output);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    Some(decoder)
}

/// The width, the height, and the number of the pixels of a JPEG file, before the turn of the orientation.
fn jpeg_size(decoder: &zune_jpeg::JpegDecoder<ZCursor<&[u8]>>) -> Option<(usize, usize, usize)> {
    let info = decoder.info()?;
    let (width, height) = (info.width as usize, info.height as usize);
    Some((width, height, pixel_count(width, height)?))
}

fn jpeg_orientation(decoder: &zune_jpeg::JpegDecoder<ZCursor<&[u8]>>) -> u8 {
    decoder.exif().and_then(|e| exif_orientation(e)).unwrap_or(1)
}

/// The color space of the output for full pixels: RGBA for a usual file, so that the pixels need only one buffer. It is
/// RGB for another file: zune-jpeg 0.5.15 writes CMYK data wrongly to an RGBA output.
fn jpeg_output(decoder: &zune_jpeg::JpegDecoder<ZCursor<&[u8]>>) -> ColorSpace {
    if decoder.input_colorspace() == Some(ColorSpace::YCbCr) { ColorSpace::RGBA } else { ColorSpace::RGB }
}

/// The bytes of the coefficients that the decoder keeps for a JPEG file with `count` pixels: zero for a file whose first
/// scan has all components and all coefficients, because the decoder makes its pixels row by row.
fn jpeg_coefficients(data: &[u8], count: usize) -> usize {
    // Without a better number: four components with the size of the picture.
    let most = count * 8;
    let (mut at, mut frame) = (2, None::<(bool, usize, usize)>);
    loop {
        let Some(&[0xFF, marker]) = data.get(at..at + 2) else { return most };
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD8) {
            at += 2;
            continue;
        }
        let Some(&[high, low]) = data.get(at + 2..at + 4) else { return most };
        let length = usize::from(u16::from_be_bytes([high, low]));
        let body = data.get(at + 4..at + 2 + length.max(2)).unwrap_or(&[]);
        match marker {
            0xC0..=0xC2 => {
                let parts = usize::from(body.get(5).copied().unwrap_or(0)).min(4);
                let factors: Vec<usize> = (0..parts).filter_map(|i| body.get(7 + i * 3)).map(|f| usize::from(f >> 4) * usize::from(f & 15)).collect();
                let largest = factors.iter().copied().max().unwrap_or(1).max(1);
                // A component has a part of the samples of the largest one. Each coefficient has two bytes.
                frame = Some((marker == 0xC2, parts, (2 * count * factors.iter().sum::<usize>()).div_ceil(largest)));
            }
            0xDA => {
                let Some((progressive, parts, bytes)) = frame else { return most };
                let whole = !progressive && usize::from(body.first().copied().unwrap_or(0)) == parts;
                return if whole { 0 } else { bytes };
            }
            _ => {}
        }
        at += 2 + length.max(2);
    }
}

/// Decodes a JPEG image. The decoder converts grayscale, CMYK, and YCCK data to RGB. The orientation of the Exif
/// data turns the image.
fn decode_jpeg(data: &[u8], shift: u8) -> Option<Image> {
    let mut decoder = jpeg_decoder(data, ColorSpace::RGB)?;
    let (width, height, _) = jpeg_size(&decoder)?;
    if shift == 0 && jpeg_output(&decoder) == ColorSpace::RGBA {
        // The decoder reads the option before the headers.
        decoder = jpeg_decoder(data, ColorSpace::RGBA)?;
    }
    let colorspace = decoder.output_colorspace()?;
    let orientation = jpeg_orientation(&decoder);
    let pixels = decoder.decode().ok()?;
    drop(decoder);
    finish(pixels, colorspace, (width, height), orientation, shift)
}

fn decode_bmp(data: &[u8], shift: u8) -> Option<Image> {
    let mut decoder = zune_bmp::BmpDecoder::new(ZCursor::new(data));
    decoder.decode_headers().ok()?;
    let size = decoder.dimensions()?;
    pixel_count(size.0, size.1)?;
    let colorspace = decoder.colorspace()?;
    let pixels = decoder.decode().ok()?;
    finish(pixels, colorspace, size, 1, shift)
}

/// Makes the image from the pixels of a decoder: RGBA, with the turn of the Exif orientation, and with the size for the
/// shift (`decode_reduced`).
fn finish(mut pixels: Vec<u8>, colorspace: ColorSpace, (width, height): (usize, usize), orientation: u8, shift: u8) -> Option<Image> {
    let count = width * height;
    if pixels.len() < count.checked_mul(colorspace.num_components())? {
        return None;
    }
    if shift > 0 {
        return match colorspace {
            ColorSpace::RGBA => Some(reduce::<4>(&pixels, width, height, orientation, shift, |p| *p)),
            ColorSpace::RGB => Some(reduce::<3>(&pixels, width, height, orientation, shift, |p| [p[0], p[1], p[2], 255])),
            ColorSpace::Luma => Some(reduce::<1>(&pixels, width, height, orientation, shift, |p| [p[0], p[0], p[0], 255])),
            ColorSpace::LumaA => Some(reduce::<2>(&pixels, width, height, orientation, shift, |p| [p[0], p[0], p[0], p[1]])),
            _ => None,
        };
    }
    let rgba = if colorspace == ColorSpace::RGBA {
        pixels.truncate(count * 4);
        pixels
    } else {
        to_rgba(&pixels, colorspace, count)?
    };
    Some(orient(Image { width: width as u32, height: height as u32, rgba }, orientation))
}

/// Makes a picture smaller: a pixel of the result is the mean of a square of pixels. The color of a pixel counts with
/// its alpha value, as in a filter for premultiplied pixels. `color` gives the RGBA value of a pixel with `N` channels.
fn reduce<const N: usize>(pixels: &[u8], width: usize, height: usize, orientation: u8, shift: u8, color: impl Fn(&[u8; N]) -> [u8; 4]) -> Image {
    let (turned_w, turned_h) = if orientation >= 5 { (height, width) } else { (width, height) };
    let (out_w, out_h) = (reduced_side(turned_w as u32, shift) as usize, reduced_side(turned_h as u32, shift) as usize);
    let pixels = pixels.as_chunks::<N>().0;
    let mut rgba = Vec::with_capacity(out_w * out_h * 4);
    let mut sums = vec![[0u32; 5]; out_w];
    for row in 0..out_h {
        sums.fill([0; 5]);
        for y in (row << shift)..((row + 1) << shift).min(turned_h) {
            // The pixels of a row of the turned picture are in the file at a constant distance.
            let (first, step) = turned_row(width, height, orientation, y);
            let mut at = first as isize;
            for (cell, sum) in sums.iter_mut().enumerate() {
                for _ in 0..(1usize << shift).min(turned_w - (cell << shift)) {
                    let [r, g, b, a] = color(&pixels[at as usize]).map(u32::from);
                    *sum = [sum[0] + r * a, sum[1] + g * a, sum[2] + b * a, sum[3] + a, sum[4] + 1];
                    at += step;
                }
            }
        }
        for [r, g, b, a, n] in &sums {
            let mean = |v: &u32| if *a == 0 { 0 } else { ((v + a / 2) / a) as u8 };
            rgba.extend_from_slice(&[mean(r), mean(g), mean(b), ((a + n / 2) / n) as u8]);
        }
    }
    Image { width: out_w as u32, height: out_h as u32, rgba }
}

/// The place in the file of the first pixel of the row `y` of a turned picture, and the distance to the next pixel of the
/// row. `w` and `h` are the size of the picture in the file.
fn turned_row(w: usize, h: usize, orientation: u8, y: usize) -> (usize, isize) {
    let row = w as isize;
    match orientation {
        2 => (y * w + w - 1, -1),
        3 => ((h - 1 - y) * w + w - 1, -1),
        4 => ((h - 1 - y) * w, 1),
        5 => (y, row),
        6 => ((h - 1) * w + y, -row),
        7 => ((h - 1) * w + w - 1 - y, -row),
        8 => (w - 1 - y, row),
        _ => (y * w, 1),
    }
}

/// `pixels` has at least `count` pixels.
fn to_rgba(pixels: &[u8], colorspace: ColorSpace, count: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(count * 4);
    match colorspace {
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
    let pixels = image.rgba.as_chunks::<4>().0;
    let mut rgba = Vec::with_capacity(image.rgba.len());
    for y in 0..out_h {
        let (first, step) = turned_row(w, h, orientation, y);
        for x in 0..out_w {
            rgba.extend_from_slice(&pixels[(first as isize + x as isize * step) as usize]);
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

/// The first frame of a GIF file, from the bytes before its data.
struct GifFrame {
    /// The size of the picture, and the number of its pixels.
    screen: (usize, usize),
    count: usize,
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    interlaced: bool,
    transparent: Option<u8>,
    palette: Vec<u8>,
    /// The place of the data of the frame in the file.
    data: usize,
}

/// Reads a GIF file (GIF89a specification) to the data of its first frame. The size of the picture is the size of the
/// logical screen.
fn gif_frame(data: &[u8]) -> Option<GifFrame> {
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
    let (width, height) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let packed = bytes.u8()?;
    let local = if packed & 0x80 != 0 { Some(table(&mut bytes, packed)?) } else { None };
    // A file without a logical screen size has the size of its frame.
    let screen = if screen_w == 0 || screen_h == 0 { (left + width, top + height) } else { (screen_w, screen_h) };
    let count = pixel_count(screen.0, screen.1)?;
    pixel_count(width, height)?;
    let palette = local.or(global).unwrap_or_default();
    Some(GifFrame { screen, count, left, top, width, height, interlaced: packed & 0x40 != 0, transparent, palette, data: bytes.at })
}

/// Decodes the first frame of a GIF image. The pixels that the frame does not cover are transparent.
fn decode_gif(data: &[u8]) -> Option<Image> {
    let GifFrame { screen: (width, height), count, left, top, width: frame_w, height: frame_h, interlaced, transparent, palette, data: at } = gif_frame(data)?;
    let mut bytes = Bytes { data, at };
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
    use crate::deflate::crc32;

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
        assert!(decodes_type("image/x-icon") && !decodes_type("image/avif") && !decodes_type(""));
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

    /// A picture with a color and an alpha value for each pixel that a formula gives.
    fn pattern(width: usize, height: usize) -> Vec<u8> {
        (0..width * height).flat_map(|i| [(i * 7) as u8, (i * 13 + 5) as u8, (i / width * 31) as u8, (i * 29 + 100) as u8]).collect()
    }

    #[test]
    fn a_header_gives_the_size_and_the_memory() {
        let files: [(&[u8], (u32, u32)); 6] = [
            (&png(3, 2, 8, 2, &[], &[&[0; 9], &[0; 9]]), (3, 2)),
            (include_bytes!("../tests/images/halves.jpg"), (16, 8)),
            (include_bytes!("../tests/images/halves-cmyk.jpg"), (16, 8)),
            (&gif((7, 5), (0, 0, 2, 2), false, None, &[[0; 3]; 4], &[0, 1, 2, 3]), (7, 5)),
            (&bmp(2, &[&[[0; 3], [0; 3]], &[[0; 3], [0; 3]]]), (2, 2)),
            (include_bytes!("../tests/webp/lossy-16x16.webp"), (16, 16)),
        ];
        for (data, size) in files {
            let h = header(data).unwrap_or_else(|| panic!("{:?} has no header", sniff(data)));
            assert_eq!((h.width, h.height), size, "{:?}", sniff(data));
            assert_eq!(h.bytes(0), (size.0 * size.1 * 4) as usize);
            // The result is a part of the work, and a smaller result does not need more.
            assert!(h.work(0) >= h.bytes(0) && h.work(2) <= h.work(0) + h.bytes(2), "{:?} {h:?}", sniff(data));
            let image = decode(data).expect("an image");
            assert_eq!((image.width, image.height), size);
            let small = decode_reduced(data, 1).expect("a small image");
            assert_eq!((small.width, small.height, small.rgba.len()), (size.0.div_ceil(2), size.1.div_ceil(2), h.bytes(1)));
        }
        // A picture above the limit has no header, so nothing allocates.
        assert_eq!(header(&gif((65535, 65535), (0, 0, 1, 1), false, None, &[[0; 3]; 4], &[0])), None);
        assert_eq!(header(&png(100_000, 100_000, 8, 2, &[], &[])), None);
    }

    #[test]
    fn a_reduced_picture_has_the_means_of_squares() {
        let px = [[255, 0, 0, 255], [0, 0, 255, 255], [9, 9, 9, 0], [9, 9, 9, 0], [0, 255, 0, 255]].concat();
        let image = finish(px, ColorSpace::RGBA, (5, 1), 1, 1).expect("an image");
        // The mean of two opaque pixels, two transparent pixels, and a square with one pixel.
        assert_eq!((image.width, image.height), (3, 1));
        assert_eq!(image.rgba, [128, 0, 128, 255, 0, 0, 0, 0, 0, 255, 0, 255]);
        // A transparent pixel has no part in the color.
        let image = finish([[200, 0, 0, 255], [0, 90, 0, 0]].concat(), ColorSpace::RGBA, (2, 1), 1, 1).expect("an image");
        assert_eq!(image.rgba, [200, 0, 0, 128]);
        assert_eq!(finish(vec![10, 20, 30, 40], ColorSpace::Luma, (2, 2), 1, 1).expect("an image").rgba, [25, 25, 25, 255]);
        // The turn is before the reduction.
        for orientation in 1..=8 {
            let full = finish(pattern(13, 6), ColorSpace::RGBA, (13, 6), orientation, 0).expect("an image");
            let (w, h) = (full.width as usize, full.height as usize);
            let after = finish(full.rgba, ColorSpace::RGBA, (w, h), 1, 2);
            assert_eq!(finish(pattern(13, 6), ColorSpace::RGBA, (13, 6), orientation, 2), after, "{orientation}");
        }
    }

    /// A usual JPEG file decodes to RGBA in one buffer: the colors are the ones of the RGB output.
    #[test]
    fn the_rgba_output_of_jpeg_has_the_colors_of_the_rgb_output() {
        let data = include_bytes!("../tests/images/halves.jpg");
        let mut rgb = jpeg_decoder(data, ColorSpace::RGB).expect("a decoder");
        assert_eq!(jpeg_output(&rgb), ColorSpace::RGBA);
        let expected = to_rgba(&rgb.decode().expect("the pixels"), ColorSpace::RGB, 128);
        assert_eq!(decode(data).map(|i| i.rgba), expected);
    }

    /// The decoder keeps the coefficients of a progressive file only.
    #[test]
    fn the_coefficients_of_a_jpeg_count() {
        let file = |marker: u8, scan: u8| {
            let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, marker, 0, 17, 8, 0, 8, 0, 16, 3];
            out.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xDA, 0, 12, scan]);
            out.resize(out.len() + 9, 0);
            out
        };
        assert_eq!(jpeg_coefficients(&file(0xC0, 3), 128), 0);
        // 4:2:0 has 1.5 samples for each pixel.
        assert_eq!(jpeg_coefficients(&file(0xC0, 1), 128), 384);
        assert_eq!(jpeg_coefficients(&file(0xC2, 3), 128), 384);
        assert_eq!(jpeg_coefficients(&[0xFF, 0xD8, 0xFF], 128), 1024);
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
