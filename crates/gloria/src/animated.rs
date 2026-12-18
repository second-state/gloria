//! The frames of animated images: GIF (GIF89a specification), WebP (WebP Container Specification, `ANMF`), and APNG
//! (the APNG specification of Mozilla). docs/browser-design.md, section 6, "Animated images", has the rules.
//!
//! A frame is a rectangle of pixels with a delay. The frames go one after the other onto a canvas with the size of the
//! picture. After a frame shows, its disposal changes its rectangle: the pixels stay, they become transparent, or the
//! pixels from before the frame come back. A frame goes over the canvas with alpha, or it replaces the pixels of its
//! rectangle (the blend). Each play starts with a transparent canvas, so the first frame has the pixels that
//! `image::decode` gives.
//!
//! The reader keeps no list of frames: `frame` reads the frame at a place in the file and gives the place of the next
//! frame. Thus a file with many frames needs no memory for them. The data is not trusted: each loop reads the data
//! forward, no function calls itself, and the size of a frame has the limit of `crate::image` before an allocation.

use crate::image::{pixel_count, sniff, Format};
use crate::paint::Image;

/// A frame that states this delay or a shorter one shows for `SHORT_DELAY_MS`, as in Chrome
/// (`DeferredImageDecoder::FrameDurationAtIndex`) and Firefox. The rule is the same for the three formats.
const SHORT_MS: f64 = 10.0;
const SHORT_DELAY_MS: f64 = 100.0;

/// What a frame does to its rectangle after it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dispose {
    /// The pixels stay.
    Keep,
    /// The rectangle becomes transparent.
    Clear,
    /// The pixels from before the frame come back.
    Previous,
}

/// Where the data of a frame is in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Body {
    /// The color table (its place and its length), the transparent index, the interlace flag, the place of the LZW code
    /// size, and the number of bytes of the LZW data.
    Gif { table: Option<(usize, usize)>, transparent: Option<u8>, interlaced: bool, data: usize, bytes: usize },
    /// The chunks of an `ANMF` chunk after its 16 bytes.
    WebP { at: usize, len: usize },
    /// The place of the first data chunk after the `fcTL` chunk, and the number of bytes of the compressed data.
    Png { at: usize, bytes: usize },
}

/// A frame of an animated image. The rectangle is in the pixels of the canvas. A GIF frame can be larger than the
/// canvas: the part outside does not show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    /// The time in milliseconds that the frame shows.
    pub delay: f64,
    pub dispose: Dispose,
    /// The frame replaces the pixels of its rectangle (the blend operation "source" of APNG, "do not blend" of WebP).
    replace: bool,
    /// The place of the next frame in the file.
    pub next: usize,
    body: Body,
}

impl Frame {
    /// The largest number of bytes that `draw` holds at one time.
    pub fn work(&self) -> usize {
        let count = self.width * self.height;
        match self.body {
            // The data without its block lengths, the indexes, the rows, and the tables of the LZW decoder.
            Body::Gif { bytes, .. } => bytes + count + self.height * 8 + 3 * 4096,
            // The picture, and the planes of a lossy picture (`crate::webp`).
            Body::WebP { len, .. } => len + count * 11 / 2,
            // The file of the frame, the copy of the PNG decoder, its rows with 16-bit samples, and the result
            // (`image::png_header`).
            Body::Png { bytes, .. } => 2 * bytes + 1024 + count * 20 + self.height * 4,
        }
    }

    /// The part of the frame in a canvas: the first and the last column and row, the last ones not included.
    fn clip(&self, canvas: &Image) -> (usize, usize, usize, usize) {
        let (w, h) = (canvas.width as usize, canvas.height as usize);
        (self.x.min(w), self.y.min(h), self.x.saturating_add(self.width).min(w), self.y.saturating_add(self.height).min(h))
    }

    /// The number of bytes of `save`.
    pub fn saved_bytes(&self, width: usize, height: usize) -> usize {
        (self.x.saturating_add(self.width).min(width) - self.x.min(width)) * (self.y.saturating_add(self.height).min(height) - self.y.min(height)) * 4
    }
}

/// The facts of an animated image that do not change.
pub(crate) struct Animation {
    /// The number of plays. `None`: the animation plays without an end.
    pub plays: Option<u32>,
    /// The place of the first frame in the file.
    pub first: usize,
}

/// The facts of an image with two frames or more, for a canvas with this size. `None`: the image has one frame, or it
/// is not a GIF, WebP, or PNG file.
pub(crate) fn animation(data: &[u8], width: usize, height: usize) -> Option<Animation> {
    let (plays, first) = match sniff(data)? {
        Format::Gif => {
            let start = gif_start(data)?;
            (gif_plays(data, start.first), start.first)
        }
        Format::WebP => webp_start(data)?,
        Format::Png => {
            let start = png_start(data)?;
            (start.plays, start.first)
        }
        _ => return None,
    };
    let one = frame(data, first, width, height)?;
    frame(data, one.next, width, height)?;
    Some(Animation { plays, first })
}

/// The frame at a place in the file. `None`: the file has no more frames, or the frame is not valid.
pub(crate) fn frame(data: &[u8], at: usize, width: usize, height: usize) -> Option<Frame> {
    match sniff(data)? {
        Format::Gif => gif_frame(data, at, gif_start(data)?.global),
        Format::WebP => webp_frame(data, at, riff_end(data)?, width, height),
        Format::Png => png_frame(data, at, width, height),
        _ => None,
    }
}

/// Decodes a frame and puts it onto the canvas. `before` runs after the decode and before the canvas changes. `None`:
/// the data of the frame is not valid, and the canvas does not change.
pub(crate) fn draw(data: &[u8], frame: &Frame, canvas: &mut Image, before: impl FnOnce(&mut Image)) -> Option<()> {
    match frame.body {
        Body::Gif { table, transparent, interlaced, data: at, .. } => {
            let mut bytes = Bytes { data, at };
            let min_code_size = bytes.u8()?;
            let indexes = lzw(&bytes.sub_blocks(), min_code_size, frame.width * frame.height)?;
            before(canvas);
            // The rows of an interlaced frame come in four passes.
            let mut rows: Vec<usize> = Vec::with_capacity(frame.height);
            if interlaced {
                for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
                    rows.extend((start..frame.height).step_by(step));
                }
            } else {
                rows.extend(0..frame.height);
            }
            let palette = table.map_or(&[][..], |(at, len)| &data[at..at + len]);
            let (width, height) = (canvas.width as usize, canvas.height as usize);
            for (i, index) in indexes.iter().enumerate() {
                let (x, y) = (frame.x + i % frame.width, frame.y + rows[i / frame.width]);
                if x >= width || y >= height || Some(*index) == transparent {
                    continue;
                }
                if let Some(color) = palette.get(*index as usize * 3..*index as usize * 3 + 3) {
                    canvas.rgba[(y * width + x) * 4..][..4].copy_from_slice(&[color[0], color[1], color[2], 255]);
                }
            }
        }
        Body::WebP { at, len } => {
            let picture = crate::webp::frame_picture(&data[at..at + len], (frame.width, frame.height))?;
            before(canvas);
            blend(canvas, frame, &picture);
        }
        Body::Png { at, bytes } => {
            let picture = png_picture(data, frame, at, bytes)?;
            before(canvas);
            blend(canvas, frame, &picture);
        }
    }
    Some(())
}

/// The first frame of an animation on a transparent canvas.
pub(crate) fn first(data: &[u8], first: usize, width: usize, height: usize) -> Option<Image> {
    let frame = frame(data, first, width, height)?;
    let mut canvas = Image { width: width as u32, height: height as u32, rgba: vec![0; pixel_count(width, height)? * 4] };
    draw(data, &frame, &mut canvas, |_| {})?;
    Some(canvas)
}

/// Puts the pixels of a frame onto the canvas. The pixels are not premultiplied.
fn blend(canvas: &mut Image, frame: &Frame, picture: &Image) {
    let (x0, y0, x1, y1) = frame.clip(canvas);
    let width = canvas.width as usize;
    for y in y0..y1 {
        let from = &picture.rgba[((y - frame.y) * frame.width + x0 - frame.x) * 4..][..(x1 - x0) * 4];
        let to = &mut canvas.rgba[(y * width + x0) * 4..(y * width + x1) * 4];
        if frame.replace {
            to.copy_from_slice(from);
            continue;
        }
        for (d, s) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
            *d = over(*d, *s);
        }
    }
}

/// A pixel over another one (the "OVER" operation of the PNG specification). Over a transparent pixel, the pixel keeps
/// its color, so the first frame has the pixels of its file.
fn over(d: [u8; 4], s: [u8; 4]) -> [u8; 4] {
    let sa = u32::from(s[3]);
    if sa == 255 || d[3] == 0 {
        return s;
    }
    if sa == 0 {
        return d;
    }
    // The alpha of the result, times 255.
    let da = u32::from(d[3]) * (255 - sa);
    let a = sa * 255 + da;
    let c = |i: usize| ((u32::from(s[i]) * sa * 255 + u32::from(d[i]) * da + a / 2) / a) as u8;
    [c(0), c(1), c(2), ((a + 127) / 255) as u8]
}

/// The pixels of the rectangle of a frame, before the frame (`Dispose::Previous`).
pub(crate) fn save(canvas: &Image, frame: &Frame) -> Vec<u8> {
    let (x0, y0, x1, y1) = frame.clip(canvas);
    let width = canvas.width as usize;
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&canvas.rgba[(y * width + x0) * 4..(y * width + x1) * 4]);
    }
    out
}

/// Changes the rectangle of a frame after it showed. `saved` has the pixels from `save`; without them, `Previous` clears
/// the rectangle, as for the first frame.
pub(crate) fn dispose(canvas: &mut Image, frame: &Frame, saved: Option<&[u8]>) {
    let (x0, y0, x1, y1) = frame.clip(canvas);
    let width = canvas.width as usize;
    let row = (x1 - x0) * 4;
    for (i, y) in (y0..y1).enumerate() {
        let to = &mut canvas.rgba[(y * width + x0) * 4..(y * width + x1) * 4];
        match (frame.dispose, saved) {
            (Dispose::Keep, _) => return,
            (Dispose::Previous, Some(saved)) => to.copy_from_slice(&saved[i * row..(i + 1) * row]),
            _ => to.fill(0),
        }
    }
}

fn delay(ms: f64) -> f64 {
    if ms <= SHORT_MS { SHORT_DELAY_MS } else { ms }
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

    /// Skips data sub-blocks up to the block terminator. Returns the number of bytes of the data.
    fn skip_blocks(&mut self) -> usize {
        let mut count = 0;
        while let Some(length) = self.u8().filter(|l| *l > 0) {
            let length = (length as usize).min(self.data.len() - self.at);
            self.at += length;
            count += length;
        }
        count
    }

    /// A color table, if the flag of `packed` says that there is one: its place and its length.
    fn table(&mut self, packed: u8) -> Option<Option<(usize, usize)>> {
        if packed & 0x80 == 0 {
            return Some(None);
        }
        let (at, len) = (self.at, 3 << ((packed & 7) + 1));
        self.take(len)?;
        Some(Some((at, len)))
    }
}

/// The start of a GIF file.
pub(crate) struct GifStart {
    /// The size of the picture: the logical screen. A file without a logical screen size has the size of its first
    /// frame.
    pub screen: (usize, usize),
    global: Option<(usize, usize)>,
    /// The place after the global color table.
    pub first: usize,
}

pub(crate) fn gif_start(data: &[u8]) -> Option<GifStart> {
    let mut bytes = Bytes { data, at: 6 };
    let (width, height) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let packed = bytes.u8()?;
    bytes.take(2)?;
    let global = bytes.table(packed)?;
    let first = bytes.at;
    let screen = if width == 0 || height == 0 {
        let frame = gif_frame(data, first, global)?;
        (frame.x + frame.width, frame.y + frame.height)
    } else {
        (width, height)
    };
    pixel_count(screen.0, screen.1)?;
    Some(GifStart { screen, global, first })
}

/// The number of plays of a GIF file: one without the NETSCAPE2.0 extension, and the loop count plus one with it, as
/// in Chrome. A loop count of 0 means no end.
fn gif_plays(data: &[u8], first: usize) -> Option<u32> {
    gif_loop_count(data, first).map_or(Some(1), |count| (count != 0).then(|| u32::from(count) + 1))
}

/// The loop count of the NETSCAPE2.0 extension of a GIF file. The extension can be at each place in the file.
fn gif_loop_count(data: &[u8], first: usize) -> Option<u16> {
    let mut bytes = Bytes { data, at: first };
    loop {
        match bytes.u8()? {
            0x21 => {
                // The first sub-block of an application extension has its name.
                let (label, mut first, mut netscape) = (bytes.u8()?, true, false);
                while let Some(length) = bytes.u8().filter(|l| *l > 0) {
                    let block = bytes.take(length as usize)?;
                    if label == 0xFF && first {
                        netscape = matches!(block, b"NETSCAPE2.0" | b"ANIMEXTS1.0");
                    } else if let (true, &[1, low, high]) = (netscape, block) {
                        return Some(u16::from_le_bytes([low, high]));
                    }
                    first = false;
                }
            }
            0x2C => {
                bytes.take(8)?;
                let packed = bytes.u8()?;
                bytes.table(packed)?;
                bytes.u8()?;
                bytes.skip_blocks();
            }
            _ => return None,
        }
    }
}

/// Reads the GIF frame at a place: the extensions before it, its image descriptor, and its data.
fn gif_frame(data: &[u8], at: usize, global: Option<(usize, usize)>) -> Option<Frame> {
    let mut bytes = Bytes { data, at };
    // The graphic control extension has the delay, the disposal, and the transparent color of the next frame.
    let (mut control, mut transparent) = ([0u8; 3], None);
    loop {
        match bytes.u8()? {
            0x21 => {
                let label = bytes.u8()?;
                if label == 0xF9 {
                    let length = bytes.u8()?;
                    let block = bytes.take((length as usize).min(data.len() - bytes.at))?;
                    if let &[packed, low, high, index, ..] = block {
                        control = [packed, low, high];
                        transparent = (packed & 1 != 0).then_some(index);
                    }
                }
                bytes.skip_blocks();
            }
            0x2C => break,
            // The trailer, or data that is not valid.
            _ => return None,
        }
    }
    let (x, y) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let (width, height) = (bytes.u16()? as usize, bytes.u16()? as usize);
    let packed = bytes.u8()?;
    let table = bytes.table(packed)?.or(global);
    pixel_count(width, height)?;
    let start = bytes.at;
    bytes.u8()?;
    let count = bytes.skip_blocks();
    // The disposal 4 is the disposal 3 in other decoders too.
    let dispose = match (control[0] >> 2) & 7 {
        2 => Dispose::Clear,
        3 | 4 => Dispose::Previous,
        _ => Dispose::Keep,
    };
    let ms = f64::from(u16::from_le_bytes([control[1], control[2]])) * 10.0;
    let body = Body::Gif { table, transparent, interlaced: packed & 0x40 != 0, data: start, bytes: count };
    Some(Frame { x, y, width, height, delay: delay(ms), dispose, replace: false, next: bytes.at, body })
}

/// Decodes the LZW data of a GIF frame to at most `limit` color indexes. Data that ends early gives the indexes
/// that are there.
pub(crate) fn lzw(data: &[u8], min_code_size: u8, limit: usize) -> Option<Vec<u8>> {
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

fn u24(bytes: &[u8]) -> usize {
    bytes[0] as usize | (bytes[1] as usize) << 8 | (bytes[2] as usize) << 16
}

/// The end of the chunks of a RIFF file: the stated size, or the end of the data.
fn riff_end(data: &[u8]) -> Option<usize> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let stated = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    Some(stated.checked_add(8).map_or(data.len(), |end| end.min(data.len())))
}

/// The chunk of a RIFF file at a place: its name, the place and the length of its payload, and the place of the next
/// chunk. A chunk whose stated size is larger than the data gives the bytes that are there, as in `crate::webp`.
fn riff_chunk(data: &[u8], at: usize, end: usize) -> Option<([u8; 4], usize, usize, usize)> {
    let header = data.get(at..at.checked_add(8)?).filter(|_| at + 8 <= end)?;
    let name = [header[0], header[1], header[2], header[3]];
    let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let body = at + 8;
    let next = size.checked_add(size & 1).and_then(|padded| body.checked_add(padded)).filter(|n| *n <= end).unwrap_or(end);
    Some((name, body, size.min(end - body), next))
}

/// The number of plays of an animated WebP file and the place of its first frame. A still picture before the first frame
/// makes the file a still image (`crate::webp`).
fn webp_start(data: &[u8]) -> Option<(Option<u32>, usize)> {
    let end = riff_end(data)?;
    let (name, ..) = riff_chunk(data, 12, end)?;
    if &name != b"VP8X" {
        return None;
    }
    let mut at = 12;
    let mut plays = None;
    while let Some((name, body, len, next)) = riff_chunk(data, at, end) {
        match &name {
            b"ANIM" if len >= 6 => {
                let count = u16::from_le_bytes([data[body + 4], data[body + 5]]);
                plays = (count != 0).then_some(u32::from(count));
            }
            b"ANMF" => return Some((plays, at)),
            b"VP8 " | b"VP8L" => return None,
            _ => {}
        }
        if next <= at {
            return None;
        }
        at = next;
    }
    None
}

/// Reads the `ANMF` chunk at a place, or the first one after it. A frame that is not in the canvas is not valid.
fn webp_frame(data: &[u8], mut at: usize, end: usize, width: usize, height: usize) -> Option<Frame> {
    loop {
        let (name, body, len, next) = riff_chunk(data, at, end)?;
        if &name == b"ANMF" {
            let f = data.get(body..body + len).filter(|f| f.len() >= 16)?;
            // The file has the half of each offset.
            let (x, y) = (u24(&f[0..3]) * 2, u24(&f[3..6]) * 2);
            let (w, h) = (u24(&f[6..9]) + 1, u24(&f[9..12]) + 1);
            if x + w > width || y + h > height {
                return None;
            }
            pixel_count(w, h)?;
            let flags = f[15];
            let dispose = if flags & 1 != 0 { Dispose::Clear } else { Dispose::Keep };
            let body = Body::WebP { at: body + 16, len: len - 16 };
            return Some(Frame { x, y, width: w, height: h, delay: delay(u24(&f[12..15]) as f64), dispose, replace: flags & 2 != 0, next, body });
        }
        if next <= at {
            return None;
        }
        at = next;
    }
}

/// The chunk of a PNG file at a place: its name, the place and the length of its data, and the place of the next chunk.
fn png_chunk(data: &[u8], at: usize) -> Option<([u8; 4], usize, usize, usize)> {
    let header = data.get(at..at.checked_add(8)?)?;
    let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let name = [header[4], header[5], header[6], header[7]];
    let body = at + 8;
    let next = body.checked_add(len)?.checked_add(4)?;
    (next <= data.len()).then_some((name, body, len, next))
}

/// The start of an APNG file.
pub(crate) struct PngStart {
    plays: Option<u32>,
    /// The place of the first `fcTL` chunk.
    pub first: usize,
    /// The `IDAT` picture is not a frame.
    pub hidden: bool,
}

/// Reads the chunks of an APNG file up to the first frame. `None`: the file is not an APNG file: it has no `acTL` chunk
/// before its `IDAT` chunk.
pub(crate) fn png_start(data: &[u8]) -> Option<PngStart> {
    let mut at = 8;
    let (mut plays, mut animated, mut picture) = (None, false, false);
    loop {
        let (name, body, len, next) = png_chunk(data, at)?;
        match &name {
            b"acTL" if len >= 8 && !picture => {
                let count = u32::from_be_bytes([data[body + 4], data[body + 5], data[body + 6], data[body + 7]]);
                (plays, animated) = ((count != 0).then_some(count), true);
            }
            b"IDAT" if !animated => return None,
            b"IDAT" => picture = true,
            b"fcTL" if animated => return Some(PngStart { plays, first: at, hidden: picture }),
            b"IEND" => return None,
            _ => {}
        }
        at = next;
    }
}

/// Reads the `fcTL` chunk at a place, or the first one after it, and the data chunks after it.
fn png_frame(data: &[u8], mut at: usize, width: usize, height: usize) -> Option<Frame> {
    loop {
        let (name, body, len, next) = png_chunk(data, at)?;
        at = next;
        match &name {
            b"fcTL" if len >= 26 => {
                let c = &data[body..body + 26];
                let u32_at = |i: usize| u32::from_be_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]) as usize;
                let (w, h, x, y) = (u32_at(4), u32_at(8), u32_at(12), u32_at(16));
                let (numerator, denominator) = (u16::from_be_bytes([c[20], c[21]]), u16::from_be_bytes([c[22], c[23]]));
                if x.checked_add(w)? > width || y.checked_add(h)? > height || c[24] > 2 || c[25] > 1 {
                    return None;
                }
                pixel_count(w, h)?;
                // The data chunks of the frame: `IDAT` for the first frame, `fdAT` with a sequence number for the others.
                let (start, mut bytes) = (at, 0usize);
                while let Some((name, _, len, next)) = png_chunk(data, at) {
                    match &name {
                        b"IDAT" => bytes += len,
                        b"fdAT" if len >= 4 => bytes += len - 4,
                        _ => break,
                    }
                    at = next;
                }
                if bytes == 0 {
                    return None;
                }
                // A denominator of 0 means 100.
                let ms = f64::from(numerator) * 1000.0 / f64::from(if denominator == 0 { 100 } else { denominator });
                let dispose = [Dispose::Keep, Dispose::Clear, Dispose::Previous][c[24] as usize];
                return Some(Frame { x, y, width: w, height: h, delay: delay(ms), dispose, replace: c[25] == 0, next: at, body: Body::Png { at: start, bytes } });
            }
            b"IEND" => return None,
            _ => {}
        }
    }
}

/// Decodes an APNG frame: a PNG file with the header of the file, the size of the frame, the palette and the
/// transparency of the file, and the data of the frame. zune-png decodes it.
fn png_picture(data: &[u8], frame: &Frame, mut at: usize, bytes: usize) -> Option<Image> {
    let mut out = Vec::with_capacity(bytes + 1024);
    out.extend_from_slice(&data[..8]);
    let (_, body, len, mut next) = png_chunk(data, 8)?;
    let mut header = data.get(body..body + len).filter(|h| h.len() >= 13)?.to_vec();
    header[0..4].copy_from_slice(&(frame.width as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(frame.height as u32).to_be_bytes());
    write_png_chunk(&mut out, b"IHDR", |out| out.extend_from_slice(&header));
    // The chunks between the header and the picture that the decoder reads.
    while let Some((name, _, _, after)) = png_chunk(data, next) {
        match &name {
            b"PLTE" | b"tRNS" => out.extend_from_slice(&data[next..after]),
            b"IDAT" | b"fcTL" | b"fdAT" | b"IEND" => break,
            _ => {}
        }
        next = after;
    }
    write_png_chunk(&mut out, b"IDAT", |out| {
        while let Some((name, body, len, next)) = png_chunk(data, at) {
            match &name {
                b"IDAT" => out.extend_from_slice(&data[body..body + len]),
                b"fdAT" if len >= 4 => out.extend_from_slice(&data[body + 4..body + len]),
                _ => break,
            }
            at = next;
        }
    });
    write_png_chunk(&mut out, b"IEND", |_| {});
    let picture = crate::image::decode_png(&out)?;
    ((picture.width as usize, picture.height as usize) == (frame.width, frame.height)).then_some(picture)
}

fn write_png_chunk(out: &mut Vec<u8>, name: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(name);
    body(out);
    let len = (out.len() - at - 8) as u32;
    out[at..at + 4].copy_from_slice(&len.to_be_bytes());
    let crc = crate::deflate::crc32(&out[at + 4..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_pixel_goes_over_another_one() {
        assert_eq!(over([1, 2, 3, 255], [9, 9, 9, 255]), [9, 9, 9, 255]);
        assert_eq!(over([1, 2, 3, 255], [9, 9, 9, 0]), [1, 2, 3, 255]);
        assert_eq!(over([0, 0, 0, 0], [9, 9, 9, 7]), [9, 9, 9, 7]);
        // One half of blue over red.
        assert_eq!(over([255, 0, 0, 255], [0, 0, 255, 128]), [127, 0, 128, 255]);
        // Two halves.
        assert_eq!(over([255, 0, 0, 128], [0, 0, 255, 128]), [85, 0, 170, 192]);
    }
}
