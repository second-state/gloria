//! Web fonts in the reference backend: cosmic-text draws text with the font file of an `@font-face` rule.
//!
//! The font is "Gloria Blocks", a font of this repository. `blocks_font` makes its bytes: the glyph of `A` is a
//! rectangle from the baseline to the ascent, and the glyph of `B`
//! is the lower half of it. Thus the pixels of the text do not depend on the fonts of the machine.
//! `pages/blocks.ttf` has the bytes of `blocks_font`. `pages/blocks.woff` is the same font as a WOFF 1 file with
//! the compression of zlib; `python3 crates/gloria-ref/tests/make_woff.py` makes it from `blocks.ttf`.

use gloria::dom::DomTree;
use gloria::host::{FontError, FontFormats, FontQuery, StdClock, TestEntropy, TextHost, WebFontFace};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, render_page, woff, CosmicText, FileNetwork, SharedText};
use std::path::PathBuf;

fn be16(out: &mut Vec<u8>, values: &[i32]) {
    for v in values {
        out.extend_from_slice(&(*v as u16).to_be_bytes());
    }
}

fn be32(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A rectangle from the baseline to `height`, 1000 units wide.
fn block(height: i32) -> Vec<u8> {
    let mut g = Vec::new();
    // One contour, the bounding box, the last point of the contour, and no instructions.
    be16(&mut g, &[1, 0, 0, 1000, height, 3, 0]);
    // Four points on the curve. The coordinates are differences of 16 bits.
    g.extend_from_slice(&[1, 1, 1, 1]);
    be16(&mut g, &[0, 0, 1000, 0]);
    be16(&mut g, &[0, height, 0, -height]);
    g.resize(g.len().next_multiple_of(4), 0);
    g
}

/// The bytes of the TrueType file of "Gloria Blocks". The em is 1000 units, the ascent is 800, and the descent
/// is 200. The glyphs: 0 is `.notdef`, 1 is the space (500 units), 2 is `A`, and 3 is `B` (1000 units each).
fn blocks_font() -> Vec<u8> {
    let (a, b) = (block(800), block(400));
    let mut glyf = a.clone();
    glyf.extend_from_slice(&b);
    let mut loca = Vec::new();
    be16(&mut loca, &[0, 0, 0, (a.len() / 2) as i32, (glyf.len() / 2) as i32]);

    let mut head = Vec::new();
    be32(&mut head, &[0x0001_0000, 0x0001_0000, 0, 0x5F0F_3CF5]);
    be16(&mut head, &[0x0003, 1000]);
    head.extend_from_slice(&[0; 16]);
    // The bounding box, the style, the smallest size, the direction, the format of `loca`, and the format of `glyf`.
    be16(&mut head, &[0, 0, 1000, 800, 0, 8, 2, 0, 0]);

    let mut hhea = Vec::new();
    be32(&mut hhea, &[0x0001_0000]);
    be16(&mut hhea, &[800, -200, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 4]);

    let mut maxp = Vec::new();
    be32(&mut maxp, &[0x0001_0000]);
    be16(&mut maxp, &[4, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);

    let mut hmtx = Vec::new();
    be16(&mut hmtx, &[500, 0, 500, 0, 1000, 0, 1000, 0]);

    // One table of format 4 for Unicode: the space, `A` and `B`, and the last segment.
    let mut cmap = Vec::new();
    be16(&mut cmap, &[0, 1, 3, 1]);
    be32(&mut cmap, &[12]);
    be16(&mut cmap, &[4, 40, 0, 6, 4, 1, 2]);
    be16(&mut cmap, &[0x20, 0x42, 0xFFFF, 0]);
    be16(&mut cmap, &[0x20, 0x41, 0xFFFF]);
    be16(&mut cmap, &[1 - 0x20, 2 - 0x41, 1]);
    be16(&mut cmap, &[0, 0, 0]);

    let names = [(1, "Gloria Blocks"), (2, "Regular"), (4, "Gloria Blocks"), (6, "GloriaBlocks-Regular")];
    let mut name = Vec::new();
    let mut strings = Vec::new();
    be16(&mut name, &[0, names.len() as i32, 6 + 12 * names.len() as i32]);
    for (id, text) in names {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        be16(&mut name, &[3, 1, 0x409, id, utf16.len() as i32, strings.len() as i32]);
        strings.extend_from_slice(&utf16);
    }
    name.extend_from_slice(&strings);

    let mut os2 = Vec::new();
    // The version, the average width, the weight, the width class, and the license bits.
    be16(&mut os2, &[4, 750, 400, 5, 0]);
    os2.extend_from_slice(&[0; 20 + 2 + 10 + 16]);
    os2.extend_from_slice(b"GLOR");
    // Regular, the first and the last character, the ascent, the descent, the line gap, and the Windows metrics.
    be16(&mut os2, &[0x40, 0x20, 0x42, 800, -200, 0, 800, 200]);
    os2.extend_from_slice(&[0; 8]);
    // The x-height, the cap height, the default character, the break character, and the context.
    be16(&mut os2, &[400, 800, 0, 0x20, 0]);

    let mut post = Vec::new();
    be32(&mut post, &[0x0003_0000, 0]);
    be16(&mut post, &[-100, 50]);
    be32(&mut post, &[0, 0, 0, 0, 0]);

    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2), (b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp),
        (b"name", name), (b"post", post),
    ];
    let mut out = Vec::new();
    be32(&mut out, &[0x0001_0000]);
    be16(&mut out, &[10, 128, 3, 32]);
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        be32(&mut out, &[checksum(data), offset as u32, data.len() as u32]);
        if *tag == b"head" {
            head_at = offset;
        }
        offset = (offset + data.len()).next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    out
}

fn page_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join(name)
}

fn face(family: &str) -> WebFontFace<'_> {
    WebFontFace { family, weight: (400, 400), italic: false, unicode_ranges: &[(0, 0x10FFFF)] }
}

#[test]
fn the_font_files_of_the_pages_are_the_font_of_this_test() {
    let font = blocks_font();
    // `GLORIA_WRITE_FONT=1 cargo test -p gloria-ref --test web_fonts` writes the file again.
    if std::env::var_os("GLORIA_WRITE_FONT").is_some() {
        std::fs::write(page_file("blocks.ttf"), &font).expect("the font file");
    }
    assert!(std::fs::read(page_file("blocks.ttf")).expect("blocks.ttf") == font, "pages/blocks.ttf is not the font of blocks_font");
    // The WOFF file has the same tables with the compression of zlib.
    let woff_file = std::fs::read(page_file("blocks.woff")).expect("blocks.woff");
    assert!(woff_file.len() < font.len());
    assert!(woff::woff_to_sfnt(&woff_file).expect("a WOFF file") == font, "pages/blocks.woff does not contain blocks.ttf");
}

#[test]
fn the_host_measures_text_with_a_font_of_the_page() {
    let mut text = CosmicText::new();
    assert_eq!(text.font_formats(), FontFormats::SFNT.with(FontFormats::WOFF));
    let families = ["Blocks".to_string(), "sans-serif".to_string()];
    fn query<'a>(families: &'a [String], web: &'a [gloria::host::WebFontId]) -> FontQuery<'a> {
        FontQuery { families, weight: 400, italic: false, web_fonts: web }
    }
    let system = text.font(&query(&families, &[]));
    let fallback_width = text.measure(system, 20.0, "AB A");
    for file in ["blocks.ttf", "blocks.woff"] {
        let id = text.add_font(&face("Blocks"), &std::fs::read(page_file(file)).expect("the file")).expect(file);
        let ids = [id];
        let font = text.font(&query(&families, &ids));
        assert_ne!(font, system);
        // `A` and `B` are 1 em wide, and the space is 0.5 em wide.
        assert_eq!(text.measure(font, 20.0, "AB A"), 70.0, "{file}");
        let metrics = text.metrics(font, 20.0);
        assert_eq!((metrics.ascent, metrics.descent, metrics.x_height), (16.0, 4.0, 8.0), "{file}");
        // A character that the file does not have comes from a font of the system.
        let mixed = text.measure(font, 20.0, "AxB");
        assert!(mixed > 40.0 && mixed < 60.0, "{mixed}");
        // After `remove_font` the query selects the font of the system.
        text.remove_font(id);
        let font = text.font(&query(&families, &[]));
        assert_eq!(text.measure(font, 20.0, "AB A"), fallback_width);
    }
    // A range limits the characters that the font draws.
    let only_b = WebFontFace { unicode_ranges: &[(0x42, 0x42)], ..face("Blocks") };
    let id = text.add_font(&only_b, &blocks_font()).expect("the font");
    let ids = [id];
    let font = text.font(&query(&families, &ids));
    let a_width = text.measure(system, 20.0, "A");
    assert_eq!(text.measure(font, 20.0, "AB"), a_width + 20.0);
    // The name in the file is not a family that a page can select.
    let by_file_name = ["Gloria Blocks".to_string()];
    let other = text.font(&FontQuery { families: &by_file_name, weight: 400, italic: false, web_fonts: &[] });
    assert_eq!(text.measure(other, 20.0, "A"), text.measure(system, 20.0, "A"));
}

#[test]
fn the_host_refuses_bytes_that_are_not_a_font() {
    let mut text = CosmicText::new();
    let font = blocks_font();
    let woff_file = std::fs::read(page_file("blocks.woff")).expect("blocks.woff");
    assert_eq!(text.add_font(&face("X"), b"wOF2 and more"), Err(FontError::NotSupported));
    assert_eq!(text.add_font(&face("X"), b""), Err(FontError::Invalid));
    assert_eq!(text.add_font(&face("X"), b"<!doctype html><title>404</title>"), Err(FontError::Invalid));
    // Each start of the two files is refused or is a font; no start makes the host panic.
    for file in [&font, &woff_file] {
        for end in 0..file.len() {
            if let Ok(id) = text.add_font(&face("X"), &file[..end]) {
                text.remove_font(id);
            }
        }
    }
    // A WOFF file that states a table larger than the limit.
    let mut large = woff_file.clone();
    large[44 + 12..44 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(woff::woff_to_sfnt(&large).is_none());
    // A table whose bytes are not a zlib stream, and a table that is longer than it states.
    let mut broken = woff_file.clone();
    let from = u32::from_be_bytes(broken[44 + 4..44 + 8].try_into().unwrap()) as usize;
    broken[from..from + 4].copy_from_slice(&[0xFF; 4]);
    assert!(woff::woff_to_sfnt(&broken).is_none());
    let mut short = woff_file.clone();
    short[44 + 15] -= 1;
    assert!(woff::woff_to_sfnt(&short).is_none());
}

fn pixel(pixmap: &tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let c = pixmap.pixel(x, y).expect("a pixel in the picture");
    (c.red(), c.green(), c.blue())
}

#[test]
fn fonts_page() {
    let path = page_file("fonts.html");
    let html = std::fs::read_to_string(&path).expect("the page");
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    load_page(&mut page, &html, path.to_str().expect("a path in UTF-8"));
    assert!(!page.is_loading());
    let log = gloria_ref::log_lines(&mut page);
    // The file `blocks.woff2` is not there. The first family then gets its TrueType file. The third family has
    // a second file that is not there too: the page says for each of the three files that it failed.
    assert_eq!(log.iter().filter(|l| l.contains("did not load")).count(), 3, "{log:?}");
    let pixmap = render_page(&page, &text);
    let rect = |id: &str| {
        let dom = page.dom();
        let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
        dom.layout_rect(node).expect("a box")
    };
    const RED: (u8, u8, u8) = (0xc0, 0x39, 0x2b);
    const BLUE: (u8, u8, u8) = (0x1f, 0x5f, 0xbf);
    const WHITE: (u8, u8, u8) = (255, 255, 255);
    // The TrueType file: four blocks of 40px. Each glyph of `A` is a rectangle from the baseline up to 0.8 em.
    let ttf = rect("ttf");
    assert_eq!(ttf.width, 160.0);
    let (x, y) = (ttf.x as u32, ttf.y as u32);
    for (dx, dy) in [(2, 8), (80, 20), (158, 30)] {
        assert_eq!(pixel(&pixmap, x + dx, y + dy), RED, "ttf {dx},{dy}");
    }
    // The WOFF file: `ABAB` at 40px. `B` has the lower half only.
    let woff_rect = rect("woff");
    assert_eq!(woff_rect.width, 160.0);
    let (x, y) = (woff_rect.x as u32, woff_rect.y as u32);
    let line = (woff_rect.height - 40.0) / 2.0;
    let top = y + line as u32;
    assert_eq!(pixel(&pixmap, x + 20, top + 6), BLUE);
    assert_eq!(pixel(&pixmap, x + 60, top + 6), WHITE);
    assert_eq!(pixel(&pixmap, x + 60, top + 26), BLUE);
    assert_eq!(pixel(&pixmap, x + 100, top + 6), BLUE);
    // The range of the rule has only `B`: the font of the system draws `A`, and the block is the last glyph.
    let range = rect("range");
    let (x, y) = ((range.x + range.width) as u32, range.y as u32 + ((range.height - 40.0) / 2.0) as u32);
    assert_eq!(pixel(&pixmap, x - 20, y + 26), RED);
    assert_eq!(pixel(&pixmap, x - 20, y + 6), WHITE);
    assert!(range.width > 40.0 && range.width < 80.0, "{}", range.width);
    // The font that failed: the text has the font of the system, and its width is not the width of two blocks.
    assert_ne!(rect("failed").width, 80.0);
}
