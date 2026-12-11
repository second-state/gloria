//! The WebP decoder (`src/webp.rs`). The files are in `tests/webp/`; `tests/webp/make.py` made them, and the PNG
//! file of each has the pixels that the reference decoder (`dwebp` of libwebp) gives.

use gloria::image::decode;
use gloria::paint::Image;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/webp")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(directory().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The names of the WebP files, without the extension.
fn names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory())
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().to_str().and_then(|n| n.strip_suffix(".webp")).map(str::to_string))
        .collect();
    names.sort();
    names
}

/// Compares two images. Returns the number of bytes that are not equal and the largest difference.
fn difference(a: &Image, b: &Image) -> (usize, u8) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let different = a.rgba.iter().zip(&b.rgba).filter(|(x, y)| x != y).count();
    let largest = a.rgba.iter().zip(&b.rgba).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    (different, largest)
}

/// Each picture has the same pixels as the reference decoder gives: the lossless pictures and the lossy ones.
/// The lossy decoder uses the integer formulas of the reference decoder for the inverse transforms, the loop
/// filters, the chroma upsampling, and the color conversion, so no tolerance is necessary.
#[test]
fn each_picture_is_equal_to_the_reference() {
    let mut count = 0;
    for name in names().iter().filter(|n| !n.starts_with("animation-")) {
        let image = decode(&read(&format!("{name}.webp"))).unwrap_or_else(|| panic!("{name} does not decode"));
        let expected = decode(&read(&format!("{name}.png"))).unwrap();
        assert_eq!(difference(&image, &expected), (0, 0), "{name}");
        count += 1;
    }
    // The script makes 56 pictures (and 3 animations).
    assert_eq!(count, 56);
}

/// The source pictures of the script, for the properties that do not need the reference decoder.
#[test]
fn the_pictures_have_the_expected_properties() {
    let size = |name: &str| decode(&read(name)).map(|i| (i.width, i.height));
    assert_eq!(size("lossy-q50.webp"), Some((97, 61)));
    assert_eq!(size("lossy-1x1.webp"), Some((1, 1)));
    assert_eq!(size("lossy-203x5.webp"), Some((203, 5)));
    assert_eq!(size("lossless-1x64.webp"), Some((1, 64)));
    assert_eq!(size("lossless-300x1.webp"), Some((300, 1)));
    // A lossy picture without an alpha plane is opaque.
    assert!(decode(&read("lossy-q50.webp")).unwrap().rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    // The alpha plane of the scene: a ramp from 0 to 255 in the lower part, and a hole.
    for name in ["alpha-raw", "alpha-coded", "alpha-raw-filter3", "alpha-coded-filter2", "lossless-alpha"] {
        let image = decode(&read(&format!("{name}.webp"))).unwrap();
        let alpha = |x: u32, y: u32| image.rgba[((y * image.width + x) * 4 + 3) as usize];
        assert_eq!((alpha(0, 60), alpha(96, 60), alpha(40, 5), alpha(60, 30)), (0, 255, 255, 0), "{name}");
        assert_eq!(alpha(30, 50), (30 * 255 / 96) as u8, "{name}");
    }
    // The flat pictures: lossless gives the color; lossy gives a color near it.
    let flat = decode(&read("lossless-flat.webp")).unwrap();
    assert!(flat.rgba.as_chunks::<4>().0.iter().all(|p| *p == [30, 160, 90, 255]));
    let flat = decode(&read("lossy-flat.webp")).unwrap();
    assert!(flat.rgba.as_chunks::<4>().0.iter().all(|p| p.iter().zip([30, 160, 90, 255]).all(|(a, b)| a.abs_diff(b) <= 3)), "{:?}", &flat.rgba[..4]);
}

/// An animation gives its first frame on a transparent canvas, as a GIF does.
#[test]
fn an_animation_gives_its_first_frame() {
    let full = decode(&read("animation-full.webp")).unwrap();
    assert_eq!(difference(&full, &decode(&read("lossy-q50.png")).unwrap()), (0, 0));
    for (name, frame, left, top) in [("animation-offset", "frame-small", 20, 10), ("animation-offset-alpha", "frame-small-lossy", 64, 40)] {
        let image = decode(&read(&format!("{name}.webp"))).unwrap();
        let frame = decode(&read(&format!("{frame}.png"))).unwrap();
        assert_eq!((image.width, image.height, frame.width, frame.height), (97, 61, 33, 21), "{name}");
        for y in 0..61u32 {
            for x in 0..97u32 {
                let at = ((y * 97 + x) * 4) as usize;
                let inside = x >= left && x < left + 33 && y >= top && y < top + 21;
                let expected = if inside { &frame.rgba[(((y - top) * 33 + x - left) * 4) as usize..][..4] } else { &[0u8; 4][..] };
                assert_eq!(&image.rgba[at..at + 4], expected, "{name} {x},{y}");
            }
        }
    }
}

/// Wraps chunks into a WebP file.
fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (name, payload) in chunks {
        body.extend_from_slice(*name);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// The payload of the first chunk with this name.
fn chunk<'a>(file: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
    let mut at = 12;
    while at + 8 <= file.len() {
        let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
        if &file[at..at + 4] == name {
            return &file[at + 8..at + 8 + size];
        }
        at += 8 + size + size % 2;
    }
    panic!("no chunk {name:?}");
}

fn extended_header(flags: u8, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = ((width - 1).to_le_bytes(), (height - 1).to_le_bytes());
    vec![flags, 0, 0, 0, w[0], w[1], w[2], h[0], h[1], h[2]]
}

#[test]
fn the_container_skips_the_chunks_that_it_does_not_read() {
    let plain = read("lossless-z3.webp");
    let expected = decode(&plain).unwrap();
    let stream = chunk(&plain, b"VP8L");
    // A color profile, Exif data, XMP data, and a chunk without a meaning, with odd and even sizes.
    let header = extended_header(0x2C, 97, 61);
    let file = riff(&[(b"VP8X", &header), (b"ICCP", b"profile"), (b"what", b""), (b"VP8L", stream), (b"EXIF", b"II*\0"), (b"XMP ", b"<x/>")]);
    assert_eq!(difference(&decode(&file).unwrap(), &expected), (0, 0));
    // The size of the canvas is not the size of the picture: the file is not valid.
    let header = extended_header(0, 98, 61);
    assert!(decode(&riff(&[(b"VP8X", &header), (b"VP8L", stream)])).is_none());
    // An extended file without a picture.
    assert!(decode(&riff(&[(b"VP8X", &extended_header(0, 97, 61)), (b"EXIF", b"II*\0")])).is_none());
    // A frame of an animation that is not in the canvas.
    let mut frame = vec![2, 0, 0, 0, 0, 0, 96, 0, 0, 60, 0, 0, 0, 0, 0, 0];
    frame.extend_from_slice(&riff(&[(b"VP8L", stream)])[12..]);
    assert!(decode(&riff(&[(b"VP8X", &extended_header(2, 97, 61)), (b"ANMF", &frame)])).is_none());
    frame[0] = 0;
    assert_eq!(difference(&decode(&riff(&[(b"VP8X", &extended_header(2, 97, 61)), (b"ANMF", &frame)])).unwrap(), &expected), (0, 0));
    // The size of the RIFF file is smaller than the data: the decoder does not read after it.
    let mut short = plain.clone();
    short[4..8].copy_from_slice(&20u32.to_le_bytes());
    assert!(decode(&short).is_none());
    // The size of the RIFF file and the size of a chunk are larger than the data.
    let mut long = plain.clone();
    long[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    long[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(difference(&decode(&long).unwrap(), &expected), (0, 0));
}

#[test]
fn a_size_that_is_too_large_is_refused_before_the_decoder_allocates() {
    let start = Instant::now();
    // A lossless header with 16384 by 16384 pixels: more than the limit of 64 * 1024 * 1024 pixels.
    let stream = [0x2F, 0xFF, 0xFF, 0xFF, 0x0F, 0, 0, 0, 0, 0, 0, 0];
    assert!(decode(&riff(&[(b"VP8L", &stream)])).is_none());
    // A lossy header with 16383 by 16383 pixels.
    let mut frame = vec![0x10, 0x02, 0x00, 0x9D, 0x01, 0x2A, 0xFF, 0x3F, 0xFF, 0x3F];
    frame.extend_from_slice(&[0; 32]);
    assert!(decode(&riff(&[(b"VP8 ", &frame)])).is_none());
    // An extended header with a canvas of 16777216 by 16777216 pixels, and a frame with this size.
    let header = extended_header(2, 1 << 24, 1 << 24);
    let frame = [0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    assert!(decode(&riff(&[(b"VP8X", &header), (b"ANMF", &frame)])).is_none());
    assert!(decode(&riff(&[(b"VP8X", &header), (b"VP8L", chunk(&read("lossless-1x1.webp"), b"VP8L"))])).is_none());
    // A size in the limit with data that ends at once: the decoder gives no picture.
    let stream = [0x2F, 0xFF, 0x07, 0xFF, 0x01, 0];
    assert!(decode(&riff(&[(b"VP8L", &stream)])).is_none());
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// A tiny random number generator for the tests.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

/// A decoded image has the size that it states.
fn check(image: Option<Image>) -> bool {
    if let Some(image) = &image {
        assert_eq!(image.rgba.len(), image.width as usize * image.height as usize * 4);
    }
    image.is_some()
}

/// The debug build is slow, so it tests a part of the cases. The release build tests each case.
const THOROUGH: bool = !cfg!(debug_assertions);

#[test]
fn a_file_that_ends_early_does_not_panic() {
    let start = Instant::now();
    let always = ["lossy-q10", "synthetic-parts8", "frame-small", "alpha-coded", "lossless-colors16"];
    let mut total = 0;
    for name in names() {
        let file = read(&format!("{name}.webp"));
        let full = decode(&file).unwrap();
        // Each length, or 100 lengths for a file that is not small.
        let each = if THOROUGH { file.len() < 10_000 } else { file.len() <= 700 || always.contains(&name.as_str()) };
        let step = if each { 1 } else { file.len() / 100 };
        let mut decoded = 0;
        for length in (0..file.len()).step_by(step) {
            if let Some(image) = decode(&file[..length]) {
                assert_eq!((image.width, image.height, image.rgba.len()), (full.width, full.height, full.rgba.len()), "{name} {length}");
                decoded += 1;
            }
            total += 1;
        }
        // A part of a picture shows: the rows that the data has. (A lossy picture with one row of macroblocks
        // has no part.)
        if file.len() > 600 && full.height > 16 {
            assert!(decoded > 0, "{name}");
        }
    }
    assert!(total > 10_000, "{total}");
    assert!(start.elapsed() < Duration::from_secs(300), "{:?}", start.elapsed());
}

#[test]
fn the_rows_that_a_short_file_does_not_have_are_transparent() {
    for name in ["lossy-large", "lossless-large-fast", "lossy-segments"] {
        let file = read(&format!("{name}.webp"));
        let full = decode(&file).unwrap();
        let half = decode(&file[..file.len() / 2]).unwrap_or_else(|| panic!("{name}"));
        let row = |image: &Image, y: u32| image.rgba[(y * image.width * 4) as usize..((y + 1) * image.width * 4) as usize].to_vec();
        // The first rows are the rows of the full picture, and the last row is transparent.
        assert_eq!(row(&half, 0), row(&full, 0), "{name}");
        assert_eq!(row(&half, 8), row(&full, 8), "{name}");
        assert!(row(&half, full.height - 1).iter().all(|b| *b == 0), "{name}");
        // The rows of the picture are the first rows: each row after a transparent row is transparent.
        let transparent: Vec<bool> = (0..full.height).map(|y| row(&half, y).iter().all(|b| *b == 0)).collect();
        let first = transparent.iter().position(|t| *t).unwrap();
        assert!(first > 8 && transparent[first..].iter().all(|t| *t), "{name}: {first}");
    }
}

#[test]
fn each_change_of_one_byte_does_not_panic() {
    let start = Instant::now();
    let mut decodes = 0u32;
    for name in names() {
        let file = read(&format!("{name}.webp"));
        let mut changed = file.clone();
        let mut random = Random(file.len() as u64);
        let mut places = |first: usize, more: usize| -> Vec<usize> {
            let first = first.min(file.len());
            (0..first).chain((0..more).map(|_| (random.next() % file.len() as u64) as usize)).collect()
        };
        if file.len() <= if THOROUGH { 450 } else { 100 } || name == "lossy-16x16" {
            // Each value of each byte.
            for at in 0..file.len() {
                for value in 0..=255u8 {
                    changed[at] = value;
                    check(decode(&changed));
                    decodes += 1;
                }
                changed[at] = file[at];
            }
        } else {
            // Each bit of each byte of a file with less than 1500 bytes. For a larger file and in the debug
            // build: each bit of the first bytes and of bytes at random places.
            let places = match (THOROUGH, file.len() < 1500) {
                (true, true) => places(file.len(), 0),
                (true, false) => places(300, 300),
                (false, _) => places(48, 24),
            };
            for at in places {
                for bit in 0..8 {
                    changed[at] = file[at] ^ 1 << bit;
                    check(decode(&changed));
                    decodes += 1;
                }
                changed[at] = file[at];
            }
        }
    }
    assert!(decodes > 100_000, "{decodes}");
    assert!(start.elapsed() < Duration::from_secs(600), "{:?}", start.elapsed());
}

#[test]
fn random_bytes_do_not_panic() {
    let start = Instant::now();
    let mut random = Random(42);
    // Random data after each kind of valid header.
    let lossless = read("lossless-z6.webp");
    let lossy = read("lossy-q50.webp");
    let alpha = read("alpha-coded.webp");
    let headers: [&[u8]; 6] = [
        b"RIFF\xF0\xFF\0\0WEBPVP8L\xE0\xFF\0\0\x2F\x1F\xC0\x07\0",
        b"RIFF\xF0\xFF\0\0WEBPVP8 \xE0\xFF\0\0\x10\x02\0\x9D\x01\x2A\x40\0\x40\0",
        b"RIFF\xF0\xFF\0\0WEBPVP8 \xE0\xFF\0\0\x90\x01\0\x9D\x01\x2A\x21\0\x11\0",
        &lossless[..30],
        &lossy[..40],
        &alpha[..60],
    ];
    let mut decoded = 0;
    for round in 0..3000 {
        let mut data = headers[round % headers.len()].to_vec();
        let length = (random.next() % 600) as usize;
        data.extend((0..length).map(|_| random.next() as u8));
        decoded += check(decode(&data)) as u32;
    }
    // Random data without a header.
    for _ in 0..2000 {
        let length = (random.next() % 64) as usize;
        let mut data = b"RIFF".to_vec();
        data.extend((0..length).map(|_| random.next() as u8));
        if data.len() >= 16 && random.next() % 2 == 0 {
            data[8..16].copy_from_slice(if random.next() % 2 == 0 { b"WEBPVP8X" } else { b"WEBPVP8L" });
        }
        check(decode(&data));
    }
    // The boolean decoder of the lossy format reads zeros after the end, so random lossy data gives pictures.
    assert!(decoded > 0);
    assert!(start.elapsed() < Duration::from_secs(300), "{:?}", start.elapsed());
}

/// Makes a lossless stream from bits. The first bit of a byte is its lowest bit.
struct BitWriter {
    out: Vec<u8>,
    count: usize,
}

impl BitWriter {
    fn put(&mut self, value: u32, bits: usize) {
        for i in 0..bits {
            if self.count % 8 == 0 {
                self.out.push(0);
            }
            *self.out.last_mut().unwrap() |= ((value >> i & 1) as u8) << (self.count % 8);
            self.count += 1;
        }
    }
}

/// The header of a lossless stream.
fn lossless_header(width: u32, height: u32) -> BitWriter {
    let mut writer = BitWriter { out: vec![0x2F], count: 8 };
    writer.put(width - 1, 14);
    writer.put(height - 1, 14);
    writer.put(1, 1);
    writer.put(0, 3);
    writer
}

/// A prefix code with one symbol: it uses no bits in the pixel data.
fn one_symbol(writer: &mut BitWriter, symbol: u32) {
    writer.put(1, 1);
    writer.put(0, 1);
    writer.put(1, 1);
    writer.put(symbol, 8);
}

#[test]
fn a_lossless_stream_from_the_test() {
    // 4 by 3 pixels, no transform, no color cache, no entropy image. Each code has one symbol, so the stream
    // has no pixel data: each pixel is the color (alpha 0x80, red 0x10, green 0x20, blue 0x30).
    let mut writer = lossless_header(4, 3);
    writer.put(0, 1);
    writer.put(0, 1);
    writer.put(0, 1);
    for symbol in [0x20, 0x10, 0x30, 0x80, 0] {
        one_symbol(&mut writer, symbol);
    }
    let image = decode(&riff(&[(b"VP8L", &writer.out)])).unwrap();
    assert_eq!((image.width, image.height), (4, 3));
    assert!(image.rgba.as_chunks::<4>().0.iter().all(|p| *p == [0x10, 0x20, 0x30, 0x80]));
    // The same with the transform "subtract green": red and blue get the green value.
    let mut writer = lossless_header(4, 3);
    writer.put(1, 1);
    writer.put(2, 2);
    writer.put(0, 1);
    writer.put(0, 1);
    writer.put(0, 1);
    for symbol in [0x20, 0x10, 0x30, 0x80, 0] {
        one_symbol(&mut writer, symbol);
    }
    let image = decode(&riff(&[(b"VP8L", &writer.out)])).unwrap();
    assert!(image.rgba.as_chunks::<4>().0.iter().all(|p| *p == [0x30, 0x20, 0x50, 0x80]));
    // The same transform two times is not valid.
    let mut writer = lossless_header(4, 3);
    for _ in 0..2 {
        writer.put(1, 1);
        writer.put(2, 2);
    }
    writer.put(0, 3);
    for symbol in [0x20, 0x10, 0x30, 0x80, 0] {
        one_symbol(&mut writer, symbol);
    }
    assert!(decode(&riff(&[(b"VP8L", &writer.out)])).is_none());
    // A color cache with 12 bits is not valid.
    let mut writer = lossless_header(4, 3);
    writer.put(0, 1);
    writer.put(1, 1);
    writer.put(12, 4);
    writer.put(0, 1);
    for symbol in [0x20, 0x10, 0x30, 0x80, 0] {
        one_symbol(&mut writer, symbol);
    }
    assert!(decode(&riff(&[(b"VP8L", &writer.out)])).is_none());
}

/// An entropy image that names 65536 groups, and data that ends after it: the decoder stops, and it does not
/// allocate tables for the groups that the data does not have.
#[test]
fn many_groups_without_data() {
    let start = Instant::now();
    let mut writer = lossless_header(64, 64);
    writer.put(0, 1); // no transform
    writer.put(0, 1); // no color cache
    writer.put(1, 1); // an entropy image
    writer.put(7, 3); // with blocks of 512 pixels: one pixel
    writer.put(0, 1); // the entropy image has no color cache
    // The pixel of the entropy image: red 0xFF and green 0xFF give the group 65535.
    for symbol in [0xFF, 0xFF, 0, 0, 0] {
        one_symbol(&mut writer, symbol);
    }
    // The codes of 1000 groups, then the data ends.
    for _ in 0..1000 {
        for symbol in [1, 2, 3, 4, 0] {
            one_symbol(&mut writer, symbol);
        }
    }
    assert!(decode(&riff(&[(b"VP8L", &writer.out)])).is_none());
    assert!(start.elapsed() < Duration::from_secs(5));
}
