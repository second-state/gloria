//! Animated images: GIF, WebP, and APNG (`src/animated.rs`, `src/pictures.rs`; docs/browser-design.md, section 6,
//! "Animated images"). The tests make the files in code: the frames, the delays, the disposal, the blend, and the
//! number of plays are visible in each file.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::deflate::{compress, crc32, Format};
use gloria::host::{Clock, ScriptedResponse};
use gloria::navigate::PageEvent;
use gloria::paint::{DisplayItem, ImageId};

const MIB: usize = 1 << 20;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GRAY: [u8; 4] = [128, 128, 128, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

/// The global color table of each GIF file: the indexes 0 to 3.
const PALETTE: [[u8; 4]; 4] = [RED, GREEN, BLUE, GRAY];

/// A frame of a GIF file.
struct Gif {
    rect: (u16, u16, u16, u16),
    /// Hundredths of a second.
    delay: u16,
    dispose: u8,
    transparent: Option<u8>,
    indexes: Vec<u8>,
}

/// A frame of one color that covers the rectangle.
fn gif_frame(rect: (u16, u16, u16, u16), delay: u16, dispose: u8, index: u8) -> Gif {
    Gif { rect, delay, dispose, transparent: None, indexes: vec![index; rect.2 as usize * rect.3 as usize] }
}

/// A GIF file. `loops` is the count of the NETSCAPE2.0 extension. The LZW data has a clear code before each index, so
/// each code has 3 bits.
fn gif(screen: (u16, u16), loops: Option<u16>, frames: &[Gif]) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&screen.0.to_le_bytes());
    out.extend_from_slice(&screen.1.to_le_bytes());
    out.extend_from_slice(&[0x81, 0, 0]);
    for color in PALETTE {
        out.extend_from_slice(&color[..3]);
    }
    if let Some(count) = loops {
        out.extend_from_slice(&[0x21, 0xFF, 11]);
        out.extend_from_slice(b"NETSCAPE2.0");
        out.extend_from_slice(&[3, 1]);
        out.extend_from_slice(&count.to_le_bytes());
        out.push(0);
    }
    for frame in frames {
        let packed = (frame.dispose << 2) | u8::from(frame.transparent.is_some());
        out.extend_from_slice(&[0x21, 0xF9, 4, packed]);
        out.extend_from_slice(&frame.delay.to_le_bytes());
        out.extend_from_slice(&[frame.transparent.unwrap_or(0), 0, 0x2C]);
        for v in [frame.rect.0, frame.rect.1, frame.rect.2, frame.rect.3] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&[0, 2]);
        let mut codes: Vec<u8> = frame.indexes.iter().flat_map(|i| [4, *i]).collect();
        codes.push(5);
        let (mut bits, mut count, mut data) = (0u32, 0, Vec::new());
        for code in codes {
            bits |= u32::from(code) << count;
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
        out.push(0);
    }
    out.push(0x3B);
    out
}

/// Writes bits from the lowest bit of each byte, as the lossless format of WebP reads them.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    value: u64,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.value |= u64::from(value) << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.out.push(self.value as u8);
            self.value >>= 8;
            self.count -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.value as u8);
        }
        self.out
    }
}

/// A lossless WebP stream of one color. Each prefix code has one symbol, so a pixel needs no bits.
fn vp8l(width: u32, height: u32, [r, g, b, a]: [u8; 4]) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0x2F, 8);
    bits.put(width - 1, 14);
    bits.put(height - 1, 14);
    // The alpha flag and the version. No transform, no color cache, and no prefix codes for parts of the picture.
    bits.put(1, 1);
    bits.put(0, 3);
    bits.put(0, 3);
    for symbol in [g, r, b, a, 0] {
        // A simple code with one symbol of 8 bits.
        bits.put(1, 1);
        bits.put(0, 1);
        bits.put(1, 1);
        bits.put(u32::from(symbol), 8);
    }
    bits.finish()
}

fn riff_chunk(out: &mut Vec<u8>, name: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// A frame of an animated WebP file: the rectangle, the duration in milliseconds, the disposal to the background, the
/// blend, and the color.
struct WebP {
    rect: (u32, u32, u32, u32),
    duration: u32,
    clear: bool,
    blend: bool,
    color: [u8; 4],
}

fn webp_frame(rect: (u32, u32, u32, u32), duration: u32, color: [u8; 4]) -> WebP {
    WebP { rect, duration, clear: false, blend: true, color }
}

/// An animated WebP file. `loops` is the loop count of the `ANIM` chunk.
fn webp(canvas: (u32, u32), loops: u16, frames: &[WebP]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    let mut header = vec![0x12, 0, 0, 0];
    header.extend_from_slice(&u24(canvas.0 - 1));
    header.extend_from_slice(&u24(canvas.1 - 1));
    riff_chunk(&mut body, b"VP8X", &header);
    let mut anim = vec![255, 255, 255, 255];
    anim.extend_from_slice(&loops.to_le_bytes());
    riff_chunk(&mut body, b"ANIM", &anim);
    for frame in frames {
        let (x, y, w, h) = frame.rect;
        let mut payload = Vec::new();
        for v in [x / 2, y / 2, w - 1, h - 1, frame.duration] {
            payload.extend_from_slice(&u24(v));
        }
        payload.push(u8::from(frame.clear) | (u8::from(!frame.blend) << 1));
        riff_chunk(&mut payload, b"VP8L", &vp8l(w, h, frame.color));
        riff_chunk(&mut body, b"ANMF", &payload);
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn png_chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// A frame of an APNG file: the rectangle, the delay as a fraction of a second, the disposal, the blend, and the color.
struct Apng {
    rect: (u32, u32, u32, u32),
    delay: (u16, u16),
    dispose: u8,
    blend: u8,
    color: [u8; 4],
}

fn apng_frame(rect: (u32, u32, u32, u32), delay: (u16, u16), color: [u8; 4]) -> Apng {
    Apng { rect, delay, dispose: 0, blend: 0, color }
}

/// The compressed rows of a picture of one color with RGBA samples.
fn rgba_rows(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let row: Vec<u8> = std::iter::once(0).chain(color.iter().copied().cycle().take(width as usize * 4)).collect();
    compress(Format::Zlib, &row.repeat(height as usize))
}

/// An APNG file with RGBA samples. `default` is the color of an `IDAT` picture that is not a frame; without it, the
/// first frame is the `IDAT` picture.
fn apng(canvas: (u32, u32), plays: u32, default: Option<[u8; 4]>, frames: &[Apng]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [canvas.0.to_be_bytes(), canvas.1.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &header);
    png_chunk(&mut out, b"acTL", &[(frames.len() as u32).to_be_bytes(), plays.to_be_bytes()].concat());
    if let Some(color) = default {
        png_chunk(&mut out, b"IDAT", &rgba_rows(canvas.0, canvas.1, color));
    }
    let mut sequence = 0u32;
    for (i, frame) in frames.iter().enumerate() {
        let (x, y, w, h) = frame.rect;
        let mut control = sequence.to_be_bytes().to_vec();
        sequence += 1;
        for v in [w, h, x, y] {
            control.extend_from_slice(&v.to_be_bytes());
        }
        control.extend_from_slice(&frame.delay.0.to_be_bytes());
        control.extend_from_slice(&frame.delay.1.to_be_bytes());
        control.extend_from_slice(&[frame.dispose, frame.blend]);
        png_chunk(&mut out, b"fcTL", &control);
        let rows = rgba_rows(w, h, frame.color);
        if i == 0 && default.is_none() {
            png_chunk(&mut out, b"IDAT", &rows);
        } else {
            let mut data = sequence.to_be_bytes().to_vec();
            sequence += 1;
            data.extend_from_slice(&rows);
            png_chunk(&mut out, b"fdAT", &data);
        }
    }
    png_chunk(&mut out, b"IEND", &[]);
    out
}

/// A page with an image of the file at `/a` and this body. The image shows at 100 by 100 pixels.
fn page(file: &[u8], body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/a"), ScriptedResponse::new(200, "image/gif", file));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><style>html,body{{margin:0}} img{{display:block;width:100px;height:100px}}</style><body>{body}</body>")));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..4 {
        h.settle();
    }
    h
}

fn img(file: &[u8]) -> Harness {
    page(file, "<img src=/a>")
}

/// The ids of the images of the display list.
fn images(h: &Harness) -> Vec<ImageId> {
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).collect()
}

/// The id of the one image of the display list and its pixels.
fn shown(h: &Harness) -> (ImageId, Vec<[u8; 4]>) {
    let ids = images(h);
    assert_eq!(ids.len(), 1, "{ids:?}");
    let image = h.page.image(ids[0]).unwrap_or_else(|| panic!("the image {:?} shows and has no pixels", ids[0]));
    (ids[0], image.rgba.as_chunks::<4>().0.to_vec())
}

/// Moves the clock and pumps the page. Returns the time of the next timer.
fn after(h: &mut Harness, ms: f64) -> Option<f64> {
    h.clock.advance(ms);
    h.page.pump().next_timer
}

fn now(h: &Harness) -> f64 {
    h.clock.now()
}

#[test]
fn the_frames_of_a_gif_come_in_order_with_their_delays() {
    // Three frames: 100 ms, 200 ms, and 0 ms, which is 100 ms in Chrome.
    let file = gif((2, 1), Some(0), &[gif_frame((0, 0, 2, 1), 10, 1, 0), gif_frame((0, 0, 2, 1), 20, 1, 1), gif_frame((0, 0, 2, 1), 0, 1, 2)]);
    let mut h = img(&file);
    let (first, pixels) = shown(&h);
    assert_eq!(pixels, [RED, RED]);
    assert_eq!(h.page.pump().next_timer, Some(now(&h) + 100.0));
    // Before its time, the frame stays.
    assert_eq!(after(&mut h, 99.0), Some(now(&h) + 1.0));
    assert_eq!(shown(&h).0, first);
    assert_eq!(after(&mut h, 1.0), Some(now(&h) + 200.0));
    let (second, pixels) = shown(&h);
    assert_eq!(pixels, [GREEN, GREEN]);
    assert_ne!(second, first);
    assert_eq!(after(&mut h, 200.0), Some(now(&h) + 100.0));
    let (third, pixels) = shown(&h);
    assert_eq!(pixels, [BLUE, BLUE]);
    assert!(third != first && third != second);
    // The pixels of a frame that does not show go away: an id never names other pixels.
    assert!(h.page.image(second).is_none());
    // The animation starts again. The first frame has the id of the file each time.
    assert_eq!(after(&mut h, 100.0), Some(now(&h) + 100.0));
    assert_eq!(shown(&h), (first, vec![RED, RED]));
    after(&mut h, 100.0);
    let (again, pixels) = shown(&h);
    assert_eq!(pixels, [GREEN, GREEN]);
    assert!(again != second && again != third);
}

#[test]
fn the_disposal_methods_of_gif() {
    let mut cleared = gif_frame((1, 0, 1, 1), 10, 2, 1);
    cleared.dispose = 2;
    let mut transparent = gif_frame((0, 0, 2, 1), 10, 1, 3);
    transparent.indexes = vec![0, 3];
    transparent.transparent = Some(0);
    let frames = [
        gif_frame((0, 0, 2, 1), 10, 1, 0),
        // Cleared to transparent after it shows.
        cleared,
        // The pixels before it come back after it shows.
        gif_frame((0, 0, 1, 1), 10, 3, 2),
        // The transparent index keeps the pixel under it.
        transparent,
        // A frame larger than the screen is cut.
        gif_frame((1, 0, 5, 5), 10, 1, 1),
    ];
    let mut h = img(&gif((2, 1), Some(0), &frames));
    let mut seen = vec![shown(&h).1];
    for _ in 0..4 {
        after(&mut h, 100.0);
        seen.push(shown(&h).1);
    }
    assert_eq!(seen, [vec![RED, RED], vec![RED, GREEN], vec![BLUE, CLEAR], vec![RED, GRAY], vec![RED, GREEN]]);
}

#[test]
fn the_number_of_plays_stops_the_animation() {
    // A GIF file with the loop count 1 plays two times in Chrome.
    let frames = [gif_frame((0, 0, 1, 1), 10, 1, 0), gif_frame((0, 0, 1, 1), 10, 1, 1)];
    let mut h = img(&gif((1, 1), Some(1), &frames));
    let mut seen = vec![shown(&h).1[0]];
    let mut last = None;
    for _ in 0..5 {
        last = after(&mut h, 100.0);
        seen.push(shown(&h).1[0]);
    }
    assert_eq!(seen, [RED, GREEN, RED, GREEN, GREEN, GREEN]);
    assert_eq!(last, None, "an animation at its end does not wake the host");
    // Without the extension, the file plays one time.
    let mut h = img(&gif((1, 1), None, &frames));
    after(&mut h, 100.0);
    assert_eq!(after(&mut h, 100.0), None);
    assert_eq!(shown(&h).1, [GREEN]);
    // WebP and APNG state the number of plays.
    let frames = [webp_frame((0, 0, 2, 2), 100, RED), webp_frame((0, 0, 2, 2), 100, GREEN)];
    let mut h = img(&webp((2, 2), 2, &frames));
    let mut seen = vec![shown(&h).1[0]];
    for _ in 0..5 {
        last = after(&mut h, 100.0);
        seen.push(shown(&h).1[0]);
    }
    assert_eq!((seen, last), (vec![RED, GREEN, RED, GREEN, GREEN, GREEN], None));
    let frames = [apng_frame((0, 0, 1, 1), (1, 10), RED), apng_frame((0, 0, 1, 1), (1, 10), GREEN)];
    let mut h = img(&apng((1, 1), 1, None, &frames));
    let mut seen = vec![shown(&h).1[0]];
    for _ in 0..3 {
        last = after(&mut h, 100.0);
        seen.push(shown(&h).1[0]);
    }
    assert_eq!((seen, last), (vec![RED, GREEN, GREEN, GREEN], None));
}

#[test]
fn webp_frames_blend_and_dispose() {
    let half_blue = [0, 0, 255, 128];
    let frames = [
        webp_frame((0, 0, 4, 2), 100, RED),
        WebP { rect: (2, 0, 2, 2), duration: 100, clear: true, blend: true, color: half_blue },
        WebP { rect: (0, 0, 2, 2), duration: 100, clear: false, blend: false, color: [0, 255, 0, 0] },
        webp_frame((2, 0, 2, 2), 100, half_blue),
    ];
    let mut h = img(&webp((4, 2), 0, &frames));
    assert_eq!(shown(&h).1[..4], [RED; 4]);
    after(&mut h, 100.0);
    // The frame goes over the canvas.
    let mixed = shown(&h).1[3];
    assert!(mixed[0].abs_diff(127) <= 1 && mixed[1] == 0 && mixed[2].abs_diff(128) <= 1 && mixed[3] == 255, "{mixed:?}");
    assert_eq!(shown(&h).1[..2], [RED, RED]);
    after(&mut h, 100.0);
    // The second frame went away, and the third one replaces the pixels without the blend.
    assert_eq!(shown(&h).1[..4], [[0, 255, 0, 0], [0, 255, 0, 0], CLEAR, CLEAR]);
    after(&mut h, 100.0);
    // Over a transparent pixel, a frame keeps its own color and alpha.
    assert_eq!(shown(&h).1[..4], [[0, 255, 0, 0], [0, 255, 0, 0], half_blue, half_blue]);
}

#[test]
fn apng_frames_blend_and_dispose() {
    let frames = [
        apng_frame((0, 0, 2, 1), (1, 10), RED),
        Apng { rect: (1, 0, 1, 1), delay: (1, 10), dispose: 2, blend: 0, color: GREEN },
        Apng { rect: (0, 0, 1, 1), delay: (1, 10), dispose: 1, blend: 1, color: [0, 0, 255, 0] },
        apng_frame((1, 0, 1, 1), (1, 10), GRAY),
    ];
    let mut h = img(&apng((2, 1), 0, None, &frames));
    let mut seen = vec![shown(&h).1];
    for _ in 0..3 {
        after(&mut h, 100.0);
        seen.push(shown(&h).1);
    }
    // The second frame: its pixels go and the ones before it come back. The third: a transparent pixel over the canvas
    // keeps the canvas, and its rectangle is cleared after it.
    assert_eq!(seen, [vec![RED, RED], vec![RED, GREEN], vec![RED, RED], vec![CLEAR, GRAY]]);
    // The default image is not a frame: the page does not show it.
    let frames = [apng_frame((0, 0, 1, 1), (1, 10), GREEN), apng_frame((0, 0, 1, 1), (1, 10), BLUE)];
    let mut h = img(&apng((1, 1), 0, Some(RED), &frames));
    assert_eq!(shown(&h).1, [GREEN]);
    after(&mut h, 100.0);
    assert_eq!(shown(&h).1, [BLUE]);
    after(&mut h, 100.0);
    assert_eq!(shown(&h).1, [GREEN]);
}

#[test]
fn a_delay_of_10_ms_or_less_is_100_ms() {
    // GIF: hundredths of a second.
    for (delay, ms) in [(0, 100.0), (1, 100.0), (2, 20.0), (50, 500.0)] {
        let file = gif((1, 1), Some(0), &[gif_frame((0, 0, 1, 1), delay, 1, 0), gif_frame((0, 0, 1, 1), delay, 1, 1)]);
        let mut h = img(&file);
        assert_eq!(h.page.pump().next_timer, Some(now(&h) + ms), "GIF {delay}");
    }
    // WebP: milliseconds.
    for (delay, ms) in [(0, 100.0), (10, 100.0), (11, 11.0)] {
        let mut h = img(&webp((2, 2), 0, &[webp_frame((0, 0, 2, 2), delay, RED), webp_frame((0, 0, 2, 2), delay, GREEN)]));
        assert_eq!(h.page.pump().next_timer, Some(now(&h) + ms), "WebP {delay}");
    }
    // APNG: a fraction of a second. A denominator of 0 means 100.
    for (delay, ms) in [((1, 100), 100.0), ((11, 1000), 11.0), ((3, 0), 30.0), ((0, 1), 100.0)] {
        let mut h = img(&apng((1, 1), 0, None, &[apng_frame((0, 0, 1, 1), delay, RED), apng_frame((0, 0, 1, 1), delay, GREEN)]));
        assert_eq!(h.page.pump().next_timer, Some(now(&h) + ms), "APNG {delay:?}");
    }
}

fn two_frames() -> Vec<u8> {
    gif((1, 1), Some(0), &[gif_frame((0, 0, 1, 1), 10, 1, 0), gif_frame((0, 0, 1, 1), 10, 1, 1)])
}

#[test]
fn an_image_that_does_not_show_does_not_wake_the_host() {
    // The image is not rendered.
    let mut h = page(&two_frames(), "<img src=/a style=display:none>");
    assert_eq!(h.page.pump().next_timer, None);
    // The image is below the viewport. It moves when it shows.
    let mut h = page(&two_frames(), "<div style=height:1000px></div><img src=/a>");
    assert_eq!(h.page.pump().next_timer, None);
    assert_eq!(after(&mut h, 500.0), None);
    h.page.scroll_to(0.0, 900.0);
    h.settle();
    assert_eq!(h.page.pump().next_timer, Some(now(&h) + 100.0));
    assert_eq!(shown(&h).1, [RED]);
    after(&mut h, 100.0);
    assert_eq!(shown(&h).1, [GREEN]);
    // A hidden page does not move its images.
    let mut h = img(&two_frames());
    h.page.set_visible(false);
    assert_eq!(h.page.pump().next_timer, None);
    assert_eq!(after(&mut h, 300.0), None);
    assert_eq!(shown(&h).1, [RED]);
    h.page.set_visible(true);
    assert_eq!(h.page.pump().next_timer, Some(now(&h) + 100.0));
    assert_eq!(shown(&h).1, [GREEN]);
    // An image with one frame does not move.
    let mut h = img(&gif((1, 1), Some(0), &[gif_frame((0, 0, 1, 1), 10, 1, 0)]));
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn a_new_frame_needs_no_layout_and_no_style() {
    let mut h = img(&two_frames());
    let (boxes, styles) = (gloria::work::boxes(), gloria::work::styles());
    let pump = {
        h.clock.advance(100.0);
        h.page.pump()
    };
    assert!(pump.needs_paint);
    assert_eq!(shown(&h).1, [GREEN]);
    assert_eq!((gloria::work::boxes(), gloria::work::styles()), (boxes, styles));
}

#[test]
fn backgrounds_markers_and_canvases_use_the_current_frame() {
    let body = "<div id=b style='width:1px;height:1px;background:url(/a)'></div>
        <ul><li style='list-style-image:url(/a)'>x</li></ul><img id=i src=/a style=width:1px;height:1px>";
    let mut h = page(&two_frames(), body);
    let colors = |h: &Harness| images(h).iter().map(|id| h.page.image(*id).expect("pixels").rgba[..4].to_vec()).collect::<Vec<_>>();
    assert_eq!(colors(&h), vec![RED.to_vec(); 3]);
    after(&mut h, 100.0);
    assert_eq!(colors(&h), vec![GREEN.to_vec(); 3]);
    // `drawImage` draws the frame that shows, as in Chrome.
    let script = "(() => { const c = document.createElement('canvas').getContext('2d'); c.drawImage(document.getElementById('i'), 0, 0); return c.getImageData(0, 0, 1, 1).data.join(); })()";
    assert_eq!(h.page.eval(script).unwrap(), "0,255,0,255");
    after(&mut h, 100.0);
    assert_eq!(h.page.eval(script).unwrap(), "255,0,0,255");
}

#[test]
fn a_canvas_draws_the_first_frame_of_an_image_that_did_not_show() {
    let mut h = page(&two_frames(), "<img id=i src=/a style=display:none>");
    after(&mut h, 500.0);
    let script = "(() => { const c = document.createElement('canvas').getContext('2d'); c.drawImage(document.getElementById('i'), 0, 0); return c.getImageData(0, 0, 1, 1).data.join(); })()";
    assert_eq!(h.page.eval(script).unwrap(), "255,0,0,255");
}

/// A GIF file with a canvas of 4000 by 4000 pixels and frames of one pixel.
fn many_frames(count: usize) -> Vec<u8> {
    let frames: Vec<Gif> = (0..count).map(|i| gif_frame(((i % 4000) as u16, (i / 4000) as u16, 1, 1), 10, 1, (i % 4) as u8)).collect();
    gif((4000, 4000), Some(0), &frames)
}

#[test]
fn the_frames_of_a_large_animation_stay_in_the_budget() {
    // The canvas has 64 MB of pixels. The page keeps the file and the frame that shows, not all frames.
    let file = many_frames(10_000);
    let limit = 96 * MIB;
    let mut h = empty();
    h.page.set_image_limit(limit);
    h.net.respond("GET", &format!("{ORIGIN}/a"), ScriptedResponse::new(200, "image/gif", &file));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<!doctype html><img src=/a style=width:100px;height:100px>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..4 {
        h.settle();
    }
    let canvas = 4000 * 4000 * 4;
    let mut last = shown(&h).0;
    for i in 1..10_000 {
        after(&mut h, 100.0);
        let id = images(&h)[0];
        assert_ne!(id, last, "frame {i}");
        last = id;
        let (held, peak) = h.page.image_memory();
        assert!(peak <= limit && held <= file.len() + canvas + MIB, "frame {i}: {held} {peak}");
    }
    // The last frame has the pixels of each frame before it, because no frame disposes.
    let image = h.page.image(last).expect("pixels");
    assert_eq!(&image.rgba[..8], &[RED, GREEN].concat());
    assert_eq!(&image.rgba[(2 * 4000 + 9_999 % 4000) * 4..][..4], &PALETTE[9_999 % 4]);
    // A limit that is smaller than the canvas: the image does not show, and the page allocates nothing for its pixels.
    let limit = 32 * MIB;
    let mut h = empty();
    h.page.set_image_limit(limit);
    h.net.respond("GET", &format!("{ORIGIN}/a"), ScriptedResponse::new(200, "image/gif", &file));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<!doctype html><img src=/a style=width:100px;height:100px>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..4 {
        h.settle();
    }
    after(&mut h, 100.0);
    let (_, peak) = h.page.image_memory();
    assert!(peak <= limit, "{peak}");
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::ImageOutOfMemory { .. })));
}

#[test]
fn a_frame_that_is_not_valid_stops_the_animation() {
    let mut file = two_frames();
    // The code size of the LZW data of the second frame is 0. The file ends with the code size, a block of 2 bytes, the
    // block terminator, and the trailer.
    let at = file.len() - 6;
    assert_eq!(file[at], 2);
    file[at] = 0;
    let mut h = img(&file);
    assert_eq!(shown(&h).1, [RED]);
    assert_eq!(after(&mut h, 100.0), None);
    assert_eq!(shown(&h).1, [RED]);
}

/// A file of `webpmux` (`tests/webp/make.py`): the first frame is small, and the second one replaces the canvas without
/// the blend.
#[test]
fn the_frames_of_a_file_of_webpmux() {
    let read = |name: &str| std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/webp").join(name)).unwrap();
    let file = read("animation-offset-alpha.webp");
    let pixels = |data: &[u8]| gloria::image::decode(data).expect("a picture").rgba.as_chunks::<4>().0.to_vec();
    let mut h = img(&file);
    assert_eq!(shown(&h).1, pixels(&file));
    after(&mut h, 100.0);
    assert_eq!(shown(&h).1, pixels(&read("lossy-q50.webp")));
}
