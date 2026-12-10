//! Image decoding with the zune crates: PNG and JPEG.

use crate::paint::Image;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

/// The largest number of pixels that the decoder accepts. A larger image is refused, so that a page cannot use all memory.
const MAX_PIXELS: usize = 64 * 1024 * 1024;

/// Decodes a PNG or a JPEG image to RGBA pixels. Returns `None` for other formats and for data that is not valid.
pub fn decode(data: &[u8]) -> Option<Image> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        decode_png(data)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(data)
    } else {
        None
    }
}

fn decode_png(data: &[u8]) -> Option<Image> {
    let options = DecoderOptions::default().png_set_strip_to_8bit(true).png_set_add_alpha_channel(true);
    let mut decoder = zune_png::PngDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    if width == 0 || height == 0 || width.checked_mul(height)? > MAX_PIXELS {
        return None;
    }
    let colorspace = decoder.colorspace()?;
    let pixels = decoder.decode_raw().ok()?;
    let rgba = to_rgba(&pixels, colorspace, width * height)?;
    Some(Image { width: width as u32, height: height as u32, rgba })
}

fn decode_jpeg(data: &[u8]) -> Option<Image> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (width, height) = (info.width as usize, info.height as usize);
    if width == 0 || height == 0 || width.checked_mul(height)? > MAX_PIXELS {
        return None;
    }
    let colorspace = decoder.output_colorspace()?;
    let pixels = decoder.decode().ok()?;
    let rgba = to_rgba(&pixels, colorspace, width * height)?;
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
