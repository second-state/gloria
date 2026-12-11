//! Tests of the WOFF2 decoder (`gloria::woff2`).
//!
//! No tool on the development machine writes WOFF2 files, so this file has a small WOFF2 writer. The writer
//! puts the tables into uncompressed Brotli meta-blocks. `tests/fonts/test.woff2` is the font of `test_font`
//! from this writer, with a Brotli stream that the `brotli` command of google/brotli 1.2.1 made. To make it again:
//!
//! ```sh
//! GLORIA_WOFF2_DUMP=/tmp/w cargo test -p gloria --test woff2 dump     # writes /tmp/w/stream
//! brotli -q 11 -o /tmp/w/stream.br /tmp/w/stream
//! GLORIA_WOFF2_DUMP=/tmp/w cargo test -p gloria --test woff2 dump     # writes tests/fonts/test.woff2
//! ```
//!
//! The writer and the decoder have the same author. For a check against files of another encoder, set
//! `GLORIA_WOFF2_SAMPLES` to a directory with `.woff2` files; the test `samples` decodes each one, and it
//! compares the result with the `.ttf` file of the same name if there is one.

use gloria::woff2::{decode, is_woff2, Error};

const MAX: usize = 16 << 20;

// ---------------------------------------------------------------------------------------------------------------
// The model of a font

type Point = (i32, i32, bool);

#[derive(Clone, Debug, PartialEq)]
enum Glyph {
    Empty,
    Simple {
        contours: Vec<Vec<Point>>,
        instructions: Vec<u8>,
        /// A bounding box that the file states. Without it, the decoder calculates the box from the points.
        bbox: Option<[i16; 4]>,
        overlap: bool,
    },
    Composite {
        bbox: [i16; 4],
        /// The component records in the format of the glyf table.
        components: Vec<u8>,
        instructions: Option<Vec<u8>>,
    },
}

impl Glyph {
    fn bbox(&self) -> [i16; 4] {
        match self {
            Glyph::Empty => [0; 4],
            Glyph::Simple { bbox: Some(bbox), .. } | Glyph::Composite { bbox, .. } => *bbox,
            Glyph::Simple { contours, .. } => {
                let points = || contours.iter().flatten();
                [
                    points().map(|p| p.0).min().unwrap_or(0) as i16,
                    points().map(|p| p.1).min().unwrap_or(0) as i16,
                    points().map(|p| p.0).max().unwrap_or(0) as i16,
                    points().map(|p| p.1).max().unwrap_or(0) as i16,
                ]
            }
        }
    }
}

/// Makes the points of a contour from the changes between the points.
fn contour(start: (i32, i32), deltas: &[(i32, i32, bool)]) -> Vec<Point> {
    let (mut x, mut y) = start;
    deltas
        .iter()
        .map(|&(dx, dy, on_curve)| {
            x += dx;
            y += dy;
            (x, y, on_curve)
        })
        .collect()
}

fn simple(contours: Vec<Vec<Point>>) -> Glyph {
    Glyph::Simple { contours, instructions: Vec::new(), bbox: None, overlap: false }
}

/// One component record of a composite glyph.
fn component(flags: u16, glyph: u16, rest: &[u8]) -> Vec<u8> {
    [&flags.to_be_bytes()[..], &glyph.to_be_bytes(), rest].concat()
}

struct Font {
    glyphs: Vec<Glyph>,
    advances: Vec<u16>,
    /// The number of glyphs that have an advance in the hmtx table.
    metrics: usize,
    long_offsets: bool,
}

/// A font with each kind of glyph that the glyf transform has. The glyphs 1 and up have the characters from `A`.
fn test_font() -> Font {
    let triangle = simple(vec![contour((0, 0), &[(100, 0, true), (400, 0, true), (-200, 700, true)])]);
    // Each format of the triplet encoding, with the two signs, on the curve and off the curve.
    let formats = contour(
        (-3000, -2000),
        &[
            (0, 5, true),
            (0, -1279, false),
            (7, 0, true),
            (-1279, 0, false),
            (1279, 1279, true),
            (1, 1, true),
            (-64, 64, false),
            (64, -64, true),
            (-17, -33, true),
            (65, 3, false),
            (-768, 768, true),
            (768, -1, true),
            (-300, -700, false),
            (769, 5, true),
            (-4095, 4095, true),
            (4095, -4095, false),
            (-2000, -3000, true),
            (4096, 1, true),
            (-20000, 12000, false),
            (30000, -9000, true),
            (0, 1280, true),
            (1280, 0, true),
            (0, 0, true),
        ],
    );
    let two_contours = Glyph::Simple {
        contours: vec![
            contour((0, 0), &[(50, 50, true), (500, 0, false), (0, 600, true), (-500, 0, false)]),
            contour((0, 0), &[(200, 200, true), (0, 200, true), (200, 0, true), (0, -200, true)]),
        ],
        instructions: vec![0x00, 0x01, 0x00],
        // The box that the file states is not the box of the points.
        bbox: Some([40, 45, 560, 655]),
        overlap: false,
    };
    // 600 points with the same flag: a repeat count in the glyf table is at most 255.
    let many = simple(vec![contour((0, 0), &[(1, 1, true); 600]), contour((0, 0), &[(10, 0, true), (0, 10, true), (-5, -5, true)])]);
    let overlap = Glyph::Simple {
        contours: vec![contour((0, 0), &[(10, 10, true), (300, 0, true), (0, 300, true)]), contour((0, 0), &[(100, 100, true), (300, 0, true), (0, 300, true)])],
        instructions: Vec::new(),
        bbox: None,
        overlap: true,
    };
    let long_instructions = Glyph::Simple {
        contours: vec![contour((0, 0), &[(0, 0, true), (300, 0, true), (0, 300, false)])],
        instructions: vec![0x00; 700],
        bbox: None,
        overlap: false,
    };
    // Arguments of 8 bits, then arguments of 16 bits with a scale, then the other two forms of a scale.
    const MORE: u16 = 0x0020;
    const XY: u16 = 0x0002;
    let composite = Glyph::Composite {
        bbox: [0, 0, 900, 700],
        components: [
            component(MORE | XY, 1, &[0, 0]),
            component(MORE | XY | 0x0001 | 0x0008, 1, &[1, 144, 0, 0, 0x20, 0x00]),
            component(MORE | XY | 0x0040, 3, &[5, 5, 0x40, 0x00, 0x20, 0x00]),
            component(XY | 0x0080, 3, &[0, 9, 0x40, 0, 0, 0, 0, 0, 0x40, 0]),
        ]
        .concat(),
        instructions: None,
    };
    let composite_with_instructions = Glyph::Composite {
        bbox: [-10, -20, 500, 700],
        components: [component(MORE | XY, 1, &[10, 20]), component(XY | 0x0100, 3, &[246, 236])].concat(),
        instructions: Some(vec![0x01, 0x00]),
    };
    let glyphs = vec![
        Glyph::Empty,
        triangle,
        simple(vec![formats]),
        two_contours,
        many,
        overlap,
        long_instructions,
        composite,
        composite_with_instructions,
        Glyph::Empty,
        simple(vec![contour((0, 0), &[(-30, 0, true), (60, 0, true), (0, 60, true)])]),
        Glyph::Empty,
    ];
    let advances = (0..glyphs.len() as u16).map(|i| 500 + 10 * i).collect();
    Font { glyphs, advances, metrics: 10, long_offsets: false }
}

impl Font {
    fn hmtx(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, glyph) in self.glyphs.iter().enumerate() {
            if index < self.metrics {
                out.extend_from_slice(&self.advances[index].to_be_bytes());
            }
            out.extend_from_slice(&glyph.bbox()[0].to_be_bytes());
        }
        out
    }

    /// The tables that have no transform, with data that a font reader accepts.
    fn plain_tables(&self) -> Vec<([u8; 4], Vec<u8>)> {
        let count = self.glyphs.len() as u16;
        let be16 = |values: &[i32]| values.iter().flat_map(|&v| (v as u16).to_be_bytes()).collect::<Vec<u8>>();
        let be32 = |values: &[u32]| values.iter().flat_map(|&v| v.to_be_bytes()).collect::<Vec<u8>>();

        // The checksum adjustment is not zero, so that the tests see that the decoder writes it.
        let mut head = be32(&[0x0001_0000, 0x0001_0000, 0xDEAD_BEEF, 0x5F0F_3CF5]);
        head.extend(be16(&[0x080B, 1000]));
        head.extend([0; 16]);
        head.extend(be16(&[-3000, -3300, 32000, 12000, 0, 8, 2, self.long_offsets as i32, 0]));

        let mut hhea = be32(&[0x0001_0000]);
        hhea.extend(be16(&[800, -200, 0, 700, -3000, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, self.metrics as i32]));

        let mut maxp = be32(&[0x0001_0000]);
        maxp.extend(be16(&[count as i32, 700, 4, 100, 8, 2, 0, 0, 0, 0, 0, 700, 4, 1]));

        // One segment maps the characters from `A` to the glyphs from 1.
        let last = b'A' as i32 + count as i32 - 2;
        let mut cmap = be16(&[0, 1, 3, 1, 0, 12]);
        cmap.extend(be16(&[4, 32, 0, 4, 4, 1, 0, last, 0xFFFF, 0, b'A' as i32, 0xFFFF, 1 - b'A' as i32, 1, 0, 0]));

        let names = [(1, "Gloria Test"), (2, "Regular"), (4, "Gloria Test"), (6, "GloriaTest")];
        let mut name = be16(&[0, names.len() as i32, 6 + 12 * names.len() as i32]);
        let mut strings = Vec::new();
        for (id, text) in names {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            name.extend(be16(&[3, 1, 0x409, id, utf16.len() as i32, strings.len() as i32]));
            strings.extend(utf16);
        }
        name.extend(strings);

        let mut os2 = be16(&[0, 550, 400, 5, 0, 650, 600, 0, 75, 650, 600, 0, 350, 50, 300, 0]);
        os2.extend([0; 10 + 16]);
        os2.extend(b"GLOR");
        os2.extend(be16(&[0x40, b'A' as i32, last, 800, -200, 0, 800, 200]));

        let mut post = be32(&[0x0003_0000, 0]);
        post.extend(be16(&[-100, 50]));
        post.extend(be32(&[0, 0, 0, 0, 0]));

        vec![(*b"cmap", cmap), (*b"head", head), (*b"hhea", hhea), (*b"maxp", maxp), (*b"name", name), (*b"OS/2", os2), (*b"post", post)]
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The WOFF2 writer

fn push_255(out: &mut Vec<u8>, value: u16) {
    match value {
        0..=252 => out.push(value as u8),
        253..=505 => out.extend([255, (value - 253) as u8]),
        506..=761 => out.extend([254, (value - 506) as u8]),
        _ => out.extend([253, (value >> 8) as u8, value as u8]),
    }
}

fn push_base128(out: &mut Vec<u8>, value: u32) {
    let groups = (1..5).rev().find(|&i| value >> (7 * i) != 0).unwrap_or(0);
    for i in (0..=groups).rev() {
        out.push(((value >> (7 * i)) & 0x7F) as u8 | if i > 0 { 0x80 } else { 0 });
    }
}

/// Adds one point in the triplet encoding: the flag to `flags`, and the 1 to 4 bytes of the changes to `data`.
fn push_triplet(flags: &mut Vec<u8>, data: &mut Vec<u8>, dx: i32, dy: i32, on_curve: bool) {
    let (x, y) = (dx.unsigned_abs(), dy.unsigned_abs());
    let curve = if on_curve { 0 } else { 0x80 };
    let (x_sign, y_sign) = ((dx >= 0) as u32, (dy >= 0) as u32);
    let signs = x_sign + 2 * y_sign;
    if dx == 0 && y < 1280 {
        flags.push((curve + ((y & 0xF00) >> 7) + y_sign) as u8);
        data.push(y as u8);
    } else if dy == 0 && x < 1280 {
        flags.push((curve + 10 + ((x & 0xF00) >> 7) + x_sign) as u8);
        data.push(x as u8);
    } else if x < 65 && y < 65 {
        flags.push((curve + 20 + ((x - 1) & 0x30) + (((y - 1) & 0x30) >> 2) + signs) as u8);
        data.push(((((x - 1) & 0xF) << 4) | ((y - 1) & 0xF)) as u8);
    } else if x < 769 && y < 769 {
        flags.push((curve + 84 + 12 * (((x - 1) & 0x300) >> 8) + (((y - 1) & 0x300) >> 6) + signs) as u8);
        data.extend([(x - 1) as u8, (y - 1) as u8]);
    } else if x < 4096 && y < 4096 {
        flags.push((curve + 120 + signs) as u8);
        data.extend([(x >> 4) as u8, (((x & 0xF) << 4) | (y >> 8)) as u8, y as u8]);
    } else {
        flags.push((curve + 124 + signs) as u8);
        data.extend([(x >> 8) as u8, x as u8, (y >> 8) as u8, y as u8]);
    }
}

/// Writes the transformed glyf table (section 5.1 of the specification).
fn transform_glyf(font: &Font) -> Vec<u8> {
    let count = font.glyphs.len();
    let (mut contours, mut point_counts, mut flags, mut data) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut composites, mut boxes, mut instructions) = (Vec::new(), Vec::new(), Vec::new());
    let mut box_bitmap = vec![0u8; 4 * count.div_ceil(32)];
    let mut overlap_bitmap = vec![0u8; count.div_ceil(8)];
    for (index, glyph) in font.glyphs.iter().enumerate() {
        match glyph {
            Glyph::Empty => contours.extend([0, 0]),
            Glyph::Simple { contours: list, instructions: code, bbox, overlap } => {
                contours.extend((list.len() as u16).to_be_bytes());
                let (mut x, mut y) = (0, 0);
                for points in list {
                    push_255(&mut point_counts, points.len() as u16);
                    for &(px, py, on_curve) in points {
                        push_triplet(&mut flags, &mut data, px - x, py - y, on_curve);
                        (x, y) = (px, py);
                    }
                }
                push_255(&mut data, code.len() as u16);
                instructions.extend(code);
                if let Some(bbox) = bbox {
                    box_bitmap[index >> 3] |= 0x80 >> (index & 7);
                    boxes.extend(bbox.iter().flat_map(|v| v.to_be_bytes()));
                }
                if *overlap {
                    overlap_bitmap[index >> 3] |= 0x80 >> (index & 7);
                }
            }
            Glyph::Composite { bbox, components, instructions: code } => {
                contours.extend([0xFF, 0xFF]);
                composites.extend(components);
                box_bitmap[index >> 3] |= 0x80 >> (index & 7);
                boxes.extend(bbox.iter().flat_map(|v| v.to_be_bytes()));
                if let Some(code) = code {
                    push_255(&mut data, code.len() as u16);
                    instructions.extend(code);
                }
            }
        }
    }
    let has_overlap = overlap_bitmap.iter().any(|&byte| byte != 0);
    let boxes = [box_bitmap, boxes].concat();
    let mut out = Vec::new();
    out.extend([0, 0, 0, has_overlap as u8]);
    out.extend((count as u16).to_be_bytes());
    out.extend((font.long_offsets as u16).to_be_bytes());
    let streams = [&contours, &point_counts, &flags, &data, &composites, &boxes, &instructions];
    for stream in streams {
        out.extend((stream.len() as u32).to_be_bytes());
    }
    for stream in streams {
        out.extend(stream);
    }
    if has_overlap {
        out.extend(overlap_bitmap);
    }
    out
}

/// Writes the transformed hmtx table. The flags tell which of the two arrays of left side bearings it omits.
fn transform_hmtx(font: &Font, flags: u8) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend(font.advances[..font.metrics].iter().flat_map(|v| v.to_be_bytes()));
    for (index, glyph) in font.glyphs.iter().enumerate() {
        let omitted = if index < font.metrics { flags & 1 != 0 } else { flags & 2 != 0 };
        if !omitted {
            out.extend(glyph.bbox()[0].to_be_bytes());
        }
    }
    out
}

/// One table of a WOFF2 file.
#[derive(Clone)]
struct Entry {
    tag: [u8; 4],
    /// The transform version: the two high bits of the flags.
    version: u8,
    original_len: u32,
    /// The length of the transformed data, for an entry that has this field.
    transform_len: Option<u32>,
    data: Vec<u8>,
    /// Write the tag as 4 bytes also if the tag has a number.
    spell_tag: bool,
}

fn entry(tag: &[u8; 4], data: Vec<u8>) -> Entry {
    let version = if tag == b"glyf" || tag == b"loca" { 3 } else { 0 };
    Entry { tag: *tag, version, original_len: data.len() as u32, transform_len: None, data, spell_tag: false }
}

fn transformed(tag: &[u8; 4], version: u8, original_len: u32, data: Vec<u8>) -> Entry {
    Entry { tag: *tag, version, original_len, transform_len: Some(data.len() as u32), data, spell_tag: false }
}

const KNOWN_TAGS: [&[u8; 4]; 12] =
    [b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca"];

/// A Brotli stream that has the data in uncompressed meta-blocks.
fn stored(data: &[u8]) -> Vec<u8> {
    // WBITS = 16 is one zero bit. A header is ISLAST = 0, MNIBBLES = 0, MLEN - 1 in 16 bits, ISUNCOMPRESSED = 1.
    let mut out = Vec::new();
    for (index, chunk) in data.chunks(65536).enumerate() {
        let header = ((chunk.len() as u32 - 1) << 3 | 1 << 19) << if index == 0 { 1 } else { 0 };
        out.extend(&header.to_le_bytes()[..3]);
        out.extend(chunk);
    }
    // The last meta-block is empty: ISLAST = 1 and ISLASTEMPTY = 1, after WBITS if there is no other block.
    out.push(if data.is_empty() { 0b110 } else { 0b11 });
    out
}

fn stream_of(entries: &[Entry]) -> Vec<u8> {
    entries.iter().flat_map(|entry| entry.data.iter().copied()).collect()
}

/// Writes a WOFF2 file with the given Brotli stream.
fn container_with(flavor: &[u8; 4], entries: &[Entry], compressed: &[u8]) -> Vec<u8> {
    let mut directory = Vec::new();
    for entry in entries {
        match KNOWN_TAGS.iter().position(|&tag| *tag == entry.tag).filter(|_| !entry.spell_tag) {
            Some(index) => directory.push(index as u8 | entry.version << 6),
            None => {
                directory.push(63 | entry.version << 6);
                directory.extend(entry.tag);
            }
        }
        push_base128(&mut directory, entry.original_len);
        if let Some(len) = entry.transform_len {
            push_base128(&mut directory, len);
        }
    }
    // The decoder does not use this number. A test can state lengths whose sum is not a number of 32 bits.
    let sfnt_size = 12 + entries.iter().map(|entry| 16 + (entry.original_len as u64).next_multiple_of(4)).sum::<u64>();
    let sfnt_size = sfnt_size as u32;
    let length = 48 + directory.len() + compressed.len();
    let mut out = Vec::new();
    out.extend(b"wOF2");
    out.extend(flavor);
    out.extend((length as u32).to_be_bytes());
    out.extend((entries.len() as u16).to_be_bytes());
    out.extend([0, 0]);
    out.extend(sfnt_size.to_be_bytes());
    out.extend((compressed.len() as u32).to_be_bytes());
    out.extend([0, 1, 0, 0]);
    out.extend([0; 20]);
    out.extend(directory);
    out.extend(compressed);
    out
}

fn container(entries: &[Entry]) -> Vec<u8> {
    container_with(&[0, 1, 0, 0], entries, &stored(&stream_of(entries)))
}

/// The entries of a font: the glyf, loca, and hmtx tables have a transform.
fn entries_of(font: &Font, hmtx_flags: u8) -> Vec<Entry> {
    let mut entries: Vec<Entry> = font.plain_tables().iter().map(|(tag, data)| entry(tag, data.clone())).collect();
    let loca_len = (font.glyphs.len() as u32 + 1) * if font.long_offsets { 4 } else { 2 };
    entries.push(transformed(b"glyf", 0, 0, transform_glyf(font)));
    entries.push(transformed(b"loca", 0, loca_len, Vec::new()));
    entries.push(if hmtx_flags == 0 { entry(b"hmtx", font.hmtx()) } else { transformed(b"hmtx", 1, font.hmtx().len() as u32, transform_hmtx(font, hmtx_flags)) });
    entries
}

// ---------------------------------------------------------------------------------------------------------------
// A reader of SFNT files for the tests

fn be16(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

fn checksum(data: &[u8]) -> u32 {
    let mut padded = data.to_vec();
    padded.resize(data.len().next_multiple_of(4), 0);
    padded.chunks(4).fold(0u32, |sum, word| sum.wrapping_add(be32(word, 0)))
}

/// Reads the table directory, and checks the rules of the SFNT format that each result must obey.
fn tables_of(sfnt: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let count = be16(sfnt, 4) as usize;
    let selector = count.ilog2();
    assert_eq!(be16(sfnt, 6), 16 << selector, "searchRange");
    assert_eq!(be16(sfnt, 8) as u32, selector, "entrySelector");
    assert_eq!(be16(sfnt, 10) as usize, 16 * count - (16 << selector), "rangeShift");
    assert_eq!(sfnt.len() % 4, 0);
    assert_eq!(checksum(sfnt), 0xB1B0_AFBA, "the checksum of the file");
    let mut tables = Vec::new();
    let mut ends = vec![12 + 16 * count];
    for index in 0..count {
        let record = 12 + 16 * index;
        let tag: [u8; 4] = sfnt[record..record + 4].try_into().unwrap();
        let (offset, len) = (be32(sfnt, record + 8) as usize, be32(sfnt, record + 12) as usize);
        assert_eq!(offset % 4, 0, "the offset of {tag:?}");
        let mut data = sfnt[offset..offset + len].to_vec();
        assert!(sfnt[offset + len..(offset + len).next_multiple_of(4)].iter().all(|&byte| byte == 0), "the padding of {tag:?}");
        ends.push((offset + len).next_multiple_of(4));
        if &tag == b"head" {
            // The checksum of the head table is the one for the value zero in the checksum adjustment.
            data[8..12].fill(0);
        }
        assert_eq!(be32(sfnt, record + 4), checksum(&data), "the checksum of {:?}", String::from_utf8_lossy(&tag));
        tables.push((tag, sfnt[offset..offset + len].to_vec()));
    }
    assert!(tables.windows(2).all(|pair| pair[0].0 < pair[1].0), "the records are in the order of the tags");
    assert_eq!(ends.iter().max(), Some(&sfnt.len()), "there are no bytes after the last table");
    tables
}

fn table<'a>(tables: &'a [([u8; 4], Vec<u8>)], tag: &[u8; 4]) -> &'a [u8] {
    &tables.iter().find(|(name, _)| name == tag).unwrap_or_else(|| panic!("no table {tag:?}")).1
}

/// Reads the glyphs of a glyf table. A simple glyph always has its bounding box in the result.
fn read_glyf(glyf: &[u8], loca: &[u8], long_offsets: bool) -> Vec<Glyph> {
    let offsets: Vec<usize> = if long_offsets {
        loca.chunks(4).map(|v| be32(v, 0) as usize).collect()
    } else {
        loca.chunks(2).map(|v| be16(v, 0) as usize * 2).collect()
    };
    assert_eq!(*offsets.last().unwrap(), glyf.len());
    offsets.windows(2).map(|range| read_glyph(&glyf[range[0]..range[1]])).collect()
}

fn read_glyph(data: &[u8]) -> Glyph {
    if data.is_empty() {
        return Glyph::Empty;
    }
    assert_eq!(data.len() % 4, 0);
    let contour_count = be16(data, 0) as i16;
    let bbox: [i16; 4] = std::array::from_fn(|i| be16(data, 2 + 2 * i) as i16);
    let mut at = 10;
    let end;
    let glyph = if contour_count < 0 {
        assert_eq!(contour_count, -1);
        let start = at;
        let mut has_instructions = false;
        loop {
            let flags = be16(data, at);
            at += 4 + if flags & 1 != 0 { 4 } else { 2 };
            at += if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            has_instructions |= flags & 0x100 != 0;
            if flags & 0x20 == 0 {
                break;
            }
        }
        let components = data[start..at].to_vec();
        let instructions = has_instructions.then(|| {
            let len = be16(data, at) as usize;
            at += 2 + len;
            data[at - len..at].to_vec()
        });
        end = at;
        Glyph::Composite { bbox, components, instructions }
    } else {
        let ends: Vec<usize> = (0..contour_count as usize).map(|i| be16(data, at + 2 * i) as usize + 1).collect();
        at += 2 * ends.len();
        let instruction_len = be16(data, at) as usize;
        let instructions = data[at + 2..at + 2 + instruction_len].to_vec();
        at += 2 + instruction_len;
        let point_count = *ends.last().unwrap();
        let mut flags = Vec::new();
        while flags.len() < point_count {
            let flag = data[at];
            at += 1;
            flags.push(flag);
            if flag & 8 != 0 {
                flags.extend(std::iter::repeat_n(flag, data[at] as usize));
                at += 1;
            }
        }
        assert_eq!(flags.len(), point_count, "a repeat count goes past the last point");
        assert!(flags.iter().all(|flag| flag & 0x80 == 0), "a reserved flag is set");
        let mut read_axis = |short: u8, same: u8| -> Vec<i32> {
            let mut value = 0i32;
            flags
                .iter()
                .map(|&flag| {
                    if flag & short != 0 {
                        value += if flag & same != 0 { data[at] as i32 } else { -(data[at] as i32) };
                        at += 1;
                    } else if flag & same == 0 {
                        value += be16(data, at) as i16 as i32;
                        at += 2;
                    }
                    value
                })
                .collect()
        };
        let xs = read_axis(0x02, 0x10);
        let ys = read_axis(0x04, 0x20);
        let points: Vec<Point> = (0..point_count).map(|i| (xs[i], ys[i], flags[i] & 1 != 0)).collect();
        let mut start = 0;
        let contours = ends
            .iter()
            .map(|&end| {
                let contour = points[start..end].to_vec();
                start = end;
                contour
            })
            .collect();
        // Only the first flag can have the overlap bit.
        assert!(flags[1..].iter().all(|flag| flag & 0x40 == 0));
        end = at;
        Glyph::Simple { contours, instructions, bbox: Some(bbox), overlap: flags[0] & 0x40 != 0 }
    };
    assert!(data.len() - end < 4 && data[end..].iter().all(|&byte| byte == 0), "the glyph has bytes that the format does not use");
    glyph
}

/// The glyph as `read_glyf` gives it: a simple glyph has its bounding box.
fn with_box(glyph: &Glyph) -> Glyph {
    match glyph {
        Glyph::Simple { contours, instructions, overlap, .. } => {
            Glyph::Simple { contours: contours.clone(), instructions: instructions.clone(), bbox: Some(glyph.bbox()), overlap: *overlap }
        }
        other => other.clone(),
    }
}

/// Decodes the file and compares each table with the font.
fn check_font(font: &Font, woff2: &[u8]) -> Vec<u8> {
    let sfnt = decode(woff2, MAX).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(&sfnt[..4], [0, 1, 0, 0]);
    let tables = tables_of(&sfnt);
    assert_eq!(tables.len(), font.plain_tables().len() + 3);
    for (tag, data) in font.plain_tables() {
        if &tag == b"head" {
            assert_eq!(table(&tables, &tag)[..8], data[..8]);
            assert_ne!(table(&tables, &tag)[8..12], data[8..12], "the decoder calculates the checksum adjustment");
            assert_eq!(table(&tables, &tag)[12..], data[12..]);
        } else {
            assert_eq!(table(&tables, &tag), data, "{:?}", String::from_utf8_lossy(&tag));
        }
    }
    assert_eq!(table(&tables, b"hmtx"), font.hmtx());
    let loca = table(&tables, b"loca");
    assert_eq!(loca.len(), (font.glyphs.len() + 1) * if font.long_offsets { 4 } else { 2 });
    let glyphs = read_glyf(table(&tables, b"glyf"), loca, font.long_offsets);
    assert_eq!(glyphs.len(), font.glyphs.len());
    for (index, (glyph, expected)) in glyphs.iter().zip(&font.glyphs).enumerate() {
        assert!(*glyph == with_box(expected), "glyph {index}:\n{glyph:?}\nis not\n{:?}", with_box(expected));
    }
    sfnt
}

// ---------------------------------------------------------------------------------------------------------------
// The tests

#[test]
fn glyf_transform() {
    let font = test_font();
    let woff2 = container(&entries_of(&font, 0));
    assert!(is_woff2(&woff2));
    let sfnt = check_font(&font, &woff2);
    assert!(!is_woff2(&sfnt));
    // The limit is exact.
    assert_eq!(decode(&woff2, sfnt.len()).as_deref(), Ok(&sfnt[..]));
    assert_eq!(decode(&woff2, sfnt.len() - 1), Err(Error::TooLarge));
    assert_eq!(decode(&woff2, 0), Err(Error::TooLarge));

    let font = Font { long_offsets: true, ..test_font() };
    check_font(&font, &container(&entries_of(&font, 0)));
}

/// The 600 points of glyph 4 have one flag. The glyf table has it three times, with the repeat counts 255, 255, and 87.
#[test]
fn repeated_flags() {
    let font = test_font();
    let sfnt = decode(&container(&entries_of(&font, 0)), MAX).unwrap();
    let tables = tables_of(&sfnt);
    let start = be16(table(&tables, b"loca"), 8) as usize * 2;
    let glyph = &table(&tables, b"glyf")[start..];
    // The header, two end points, and the length of the instructions come before the flags.
    assert_eq!(glyph[16..22], [0x3F, 255, 0x3F, 255, 0x3F, 87]);
}

#[test]
fn hmtx_transform() {
    let font = test_font();
    for flags in 1..=3 {
        check_font(&font, &container(&entries_of(&font, flags)));
    }
    // A font in which each glyph has an advance: the second array is empty.
    let font = Font { metrics: test_font().glyphs.len(), ..test_font() };
    check_font(&font, &container(&entries_of(&font, 3)));

    // The flags 0 and the flags with a reserved bit are not valid.
    for flags in [0u8, 4, 0x83] {
        let mut entries = entries_of(&font, 1);
        entries.last_mut().unwrap().data[0] = flags;
        assert!(matches!(decode(&container(&entries), MAX), Err(Error::Corrupt(_))), "flags {flags}");
    }
    // The hhea table states more metrics than the font has glyphs.
    let font = Font { metrics: 13, advances: vec![500; 13], ..test_font() };
    let mut entries = entries_of(&Font { metrics: 12, ..test_font() }, 1);
    entries[2] = entry(b"hhea", font.plain_tables()[2].1.clone());
    assert!(matches!(decode(&container(&entries), MAX), Err(Error::Corrupt(_))));
}

/// The glyf and loca tables have no transform, and the hmtx table has one: the decoder reads the xMin of each
/// glyph from the glyf table.
#[test]
fn hmtx_transform_without_glyf_transform() {
    for long_offsets in [false, true] {
        let font = Font { long_offsets, ..test_font() };
        let sfnt = decode(&container(&entries_of(&font, 0)), MAX).unwrap();
        let tables = tables_of(&sfnt);
        let mut entries: Vec<Entry> = font.plain_tables().iter().map(|(tag, data)| entry(tag, data.clone())).collect();
        entries.push(transformed(b"hmtx", 1, 0, transform_hmtx(&font, 3)));
        entries.push(entry(b"loca", table(&tables, b"loca").to_vec()));
        entries.push(entry(b"glyf", table(&tables, b"glyf").to_vec()));
        let again = decode(&container(&entries), MAX).unwrap();
        let again = tables_of(&again);
        assert_eq!(table(&again, b"hmtx"), font.hmtx());
        assert_eq!(table(&again, b"glyf"), table(&tables, b"glyf"));
        assert_eq!(table(&again, b"loca"), table(&tables, b"loca"));
    }
}

#[test]
fn table_directory() {
    // Tags with a number, tags of 4 bytes, and a known tag that the file spells.
    let mut entries = vec![
        entry(b"zzzz", vec![1, 2, 3, 4, 5]),
        entry(b"head", test_font().plain_tables()[1].1.clone()),
        entry(b"AAAA", Vec::new()),
        Entry { spell_tag: true, ..entry(b"cmap", vec![9; 130]) },
        entry(b"DSIG", vec![7; 20000]),
        entry(b"cvt ", vec![1; 3]),
    ];
    let woff2 = container_with(b"OTTO", &entries, &stored(&stream_of(&entries)));
    let sfnt = decode(&woff2, MAX).unwrap();
    assert_eq!(&sfnt[..4], b"OTTO");
    let tables = tables_of(&sfnt);
    let tags: Vec<&[u8; 4]> = tables.iter().map(|(tag, _)| tag).collect();
    assert_eq!(tags, [b"AAAA", b"DSIG", b"cmap", b"cvt ", b"head", b"zzzz"]);
    // The data keeps the order of the WOFF2 file.
    assert_eq!(sfnt[12 + 16 * 6..][..5], [1, 2, 3, 4, 5]);
    for entry in &entries {
        if &entry.tag != b"head" {
            assert_eq!(table(&tables, &entry.tag), entry.data);
        }
    }

    // One table, and a file without a head table.
    let one = [entry(b"name", vec![1, 2, 3])];
    let sfnt = decode(&container(&one), MAX).unwrap();
    assert_eq!(be16(&sfnt, 4), 1);
    assert_eq!(sfnt.len(), 12 + 16 + 4);

    // Two tables with the same tag.
    entries.push(entry(b"zzzz", vec![1]));
    assert_eq!(decode(&container(&entries), MAX), Err(Error::Corrupt("two tables have the same tag")));
}

#[test]
fn header_errors() {
    let entries = entries_of(&test_font(), 3);
    let good = container(&entries);
    assert!(decode(&good, MAX).is_ok());

    let mut bad = good.clone();
    bad[3] = b'F';
    assert!(matches!(decode(&bad, MAX), Err(Error::Corrupt(_))));
    assert!(!is_woff2(&bad));

    // A font collection.
    let collection = container_with(b"ttcf", &entries, &stored(&stream_of(&entries)));
    assert!(matches!(decode(&collection, MAX), Err(Error::Unsupported(_))));

    // The number of tables.
    let mut bad = good.clone();
    bad[12..14].copy_from_slice(&[0, 0]);
    assert!(matches!(decode(&bad, MAX), Err(Error::Corrupt(_))));
    bad[12..14].copy_from_slice(&[0xFF, 0xFF]);
    assert!(matches!(decode(&bad, MAX), Err(Error::Corrupt(_))));
    let many: Vec<Entry> = (0..gloria::woff2::MAX_TABLES as u32 + 1).map(|i| entry(&(0x6161_0000 + i).to_be_bytes(), vec![1])).collect();
    assert!(matches!(decode(&container(&many), MAX), Err(Error::Corrupt(_))));
    assert!(decode(&container(&many[1..]), MAX).is_ok());

    // The Brotli stream is longer or shorter than the tables, or it is not a Brotli stream.
    for stream in [stored(&[stream_of(&entries), vec![0]].concat()), stored(&stream_of(&entries)[1..])] {
        assert!(matches!(decode(&container_with(&[0, 1, 0, 0], &entries, &stream), MAX), Err(Error::Corrupt(_))));
    }
    assert!(matches!(decode(&container_with(&[0, 1, 0, 0], &entries, &[0xFF; 40]), MAX), Err(Error::Brotli(_))));

    // The tables state more bytes than the limit. The decoder stops before it reads the Brotli stream.
    let large = [Entry { original_len: 1 << 30, ..entry(b"name", Vec::new()) }];
    assert_eq!(decode(&container(&large), MAX), Err(Error::TooLarge));
    let large = [Entry { original_len: u32::MAX, ..entry(b"name", Vec::new()) }, Entry { original_len: u32::MAX, ..entry(b"post", Vec::new()) }];
    assert_eq!(decode(&container(&large), usize::MAX), Err(Error::Corrupt("the Brotli stream is shorter than the tables")));
}

#[test]
fn directory_errors() {
    let font = test_font();
    let with = |change: &dyn Fn(&mut Vec<Entry>)| {
        let mut entries = entries_of(&font, 1);
        change(&mut entries);
        decode(&container(&entries), MAX)
    };
    let position = |entries: &[Entry], tag: &[u8; 4]| entries.iter().position(|entry| &entry.tag == tag).unwrap();
    // Transform versions that the specification does not define.
    for (tag, version) in [(b"glyf", 1), (b"glyf", 2), (b"loca", 1), (b"hmtx", 2), (b"hmtx", 3), (b"name", 1), (b"head", 3)] {
        let result = with(&|entries| {
            let index = position(entries, tag);
            entries[index].version = version;
        });
        assert!(matches!(result, Err(Error::Corrupt(_))), "{tag:?} {version}");
    }
    // The loca table with a transform has data.
    let result = with(&|entries| {
        let index = position(entries, b"loca");
        entries[index] = transformed(b"loca", 0, 26, vec![0; 26]);
    });
    assert!(matches!(result, Err(Error::Corrupt(_))));
    // Only one of the glyf table and the loca table has the transform, or one of them is not there.
    let result = with(&|entries| {
        let index = position(entries, b"loca");
        entries[index] = entry(b"loca", vec![0; 26]);
    });
    assert!(matches!(result, Err(Error::Corrupt(_))));
    let result = with(&|entries| {
        let index = position(entries, b"loca");
        entries.remove(index);
    });
    assert!(matches!(result, Err(Error::Corrupt(_))));
    // The hmtx transform without the hhea table.
    let result = with(&|entries| {
        let index = position(entries, b"hhea");
        entries.remove(index);
    });
    assert!(matches!(result, Err(Error::Corrupt(_))));

    // A UIntBase128 number that starts with a zero, one of more than 32 bits, and one of 6 bytes.
    for number in [&[0x80, 0x01][..], &[0x90, 0x80, 0x80, 0x80, 0x00], &[0x81, 0x80, 0x80, 0x80, 0x80, 0x00]] {
        let mut file = container(&[entry(b"name", Vec::new())]);
        file.truncate(49);
        file.extend(number);
        file.extend(stored(&[]));
        assert!(matches!(decode(&file, MAX), Err(Error::Corrupt(_))), "{number:?}");
    }
    // The largest number has 5 bytes.
    let mut number = Vec::new();
    push_base128(&mut number, u32::MAX);
    assert_eq!(number, [0x8F, 0xFF, 0xFF, 0xFF, 0x7F]);
}

#[test]
fn glyf_errors() {
    let glyf_with = |glyphs: Vec<Glyph>, change: &dyn Fn(&mut Vec<u8>)| {
        let font = Font { advances: vec![500; glyphs.len()], metrics: 1, glyphs, long_offsets: false };
        let mut entries = entries_of(&font, 0);
        let index = entries.iter().position(|entry| &entry.tag == b"glyf").unwrap();
        change(&mut entries[index].data);
        decode(&container(&entries), MAX)
    };
    let triangle = || test_font().glyphs[1].clone();
    assert!(glyf_with(vec![triangle()], &|_| {}).is_ok());
    // The streams start at byte 36. The first stream has the numbers of contours.
    // A number of contours below -1.
    assert!(matches!(glyf_with(vec![triangle()], &|data| data[36..38].copy_from_slice(&[0xFF, 0xFE])), Err(Error::Corrupt(_))));
    // A composite glyph without a bounding box: the simple glyph becomes a composite glyph.
    assert!(matches!(glyf_with(vec![triangle()], &|data| data[36..38].copy_from_slice(&[0xFF, 0xFF])), Err(Error::Corrupt(_))));
    // A glyph without an outline that has a bounding box.
    let boxed = Glyph::Simple { contours: vec![contour((0, 0), &[(1, 1, true)])], instructions: Vec::new(), bbox: Some([0; 4]), overlap: false };
    assert!(matches!(glyf_with(vec![boxed], &|data| data[36..38].copy_from_slice(&[0, 0])), Err(Error::Corrupt(_))));
    // A contour without points.
    assert!(matches!(glyf_with(vec![simple(vec![Vec::new()])], &|_| {}), Err(Error::Corrupt(_))));
    // More than 65535 points in one glyph.
    let large = simple(vec![contour((0, 0), &[(0, 0, true); 40000]), contour((0, 0), &[(0, 0, true); 30000])]);
    assert!(matches!(glyf_with(vec![large], &|_| {}), Err(Error::Corrupt(_))));
    // The header states more glyphs than the streams have.
    assert_eq!(glyf_with(vec![triangle()], &|data| data[4..6].copy_from_slice(&[0, 2])), Err(Error::Truncated));
    assert_eq!(glyf_with(vec![triangle()], &|data| data[4..6].copy_from_slice(&[0xFF, 0xFF])), Err(Error::Truncated));
    // A stream is longer than the table.
    assert_eq!(glyf_with(vec![triangle()], &|data| data[8..12].copy_from_slice(&[0xFF; 4])), Err(Error::Truncated));
    // Short offsets, and a glyf table of more than 131070 bytes.
    let large: Vec<Glyph> = (0..3).map(|_| simple(vec![contour((0, 0), &[(300, 300, true); 30000])])).collect();
    assert!(matches!(glyf_with(large, &|_| {}), Err(Error::Corrupt(_))));
    // The limit stops a glyf table that is larger than the limit.
    let font = Font { glyphs: (0..40).map(|_| simple(vec![contour((0, 0), &[(300, 300, true); 30000])])).collect(), advances: vec![500; 40], metrics: 1, long_offsets: true };
    let file = container(&entries_of(&font, 0));
    assert!(file.len() < 4_000_000);
    assert_eq!(decode(&file, 4_000_000), Err(Error::TooLarge));
    assert!(decode(&file, 8_000_000).is_ok_and(|sfnt| sfnt.len() > 4_800_000));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }
}

/// Each start of the file is an error, and no change of some bytes makes the decoder panic or pass the limit.
#[test]
fn truncated_and_changed_files() {
    let file = container(&entries_of(&test_font(), 3));
    let limit = 1 << 20;
    for len in 0..file.len() {
        assert!(decode(&file[..len], limit).is_err(), "{len} of {} bytes", file.len());
    }
    let mut rng = Rng(2024);
    let mut accepted = 0;
    for _ in 0..40_000 {
        let mut changed = file.clone();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(changed.len());
            match rng.below(4) {
                0 => changed[at] ^= 1 << rng.below(8),
                1 => changed[at] = rng.next() as u8,
                2 => changed[at] = [0, 0xFF, 0x80, 0x7F][rng.below(4)],
                _ => changed[at] = changed[at].wrapping_add(1),
            }
        }
        if let Ok(sfnt) = decode(&changed, limit) {
            assert!(sfnt.len() <= limit);
            accepted += 1;
        }
    }
    // A change of a coordinate gives a font that is valid.
    assert!(accepted > 0);
    for _ in 0..20_000 {
        let len = rng.below(200);
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if bytes.len() >= 4 && rng.below(2) == 0 {
            bytes[..4].copy_from_slice(b"wOF2");
        }
        let _ = decode(&bytes, limit);
    }
}

fn fixture() -> String {
    format!("{}/tests/fonts/test.woff2", env!("CARGO_MANIFEST_DIR"))
}

/// Writes the table stream of the test font, and the file `tests/fonts/test.woff2` if the stream is compressed
/// (see the top of this file).
#[test]
fn dump() {
    let Ok(dir) = std::env::var("GLORIA_WOFF2_DUMP") else { return };
    let entries = entries_of(&test_font(), 3);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!("{dir}/stream"), stream_of(&entries)).unwrap();
    if let Ok(compressed) = std::fs::read(format!("{dir}/stream.br")) {
        std::fs::write(fixture(), container_with(&[0, 1, 0, 0], &entries, &compressed)).unwrap();
    }
}

/// The file with a stream from the reference encoder gives the same font as the file from the writer of the tests.
#[test]
fn compressed_file() {
    let font = test_font();
    let file = std::fs::read(fixture()).unwrap();
    let stored = container(&entries_of(&font, 3));
    assert!(file.len() < stored.len() / 2, "the stream of the file is compressed");
    let sfnt = check_font(&font, &file);
    assert_eq!(decode(&stored, MAX).unwrap(), sfnt);
}

/// Decodes the WOFF2 files of a directory that `GLORIA_WOFF2_SAMPLES` names. If the directory has a `.ttf` or
/// `.otf` file with the same name, the tables must be the same: each table but `glyf`, `loca`, and `head` byte
/// for byte, and the glyphs with the same points, instructions, and components.
#[test]
fn samples() {
    let Ok(dir) = std::env::var("GLORIA_WOFF2_SAMPLES") else { return };
    let (mut files, mut compared, mut glyph_count) = (0, 0, 0);
    for item in std::fs::read_dir(&dir).unwrap() {
        let path = item.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "woff2") {
            continue;
        }
        let sfnt = decode(&std::fs::read(&path).unwrap(), 64 << 20).unwrap_or_else(|error| panic!("{path:?}: {error}"));
        let tables = tables_of(&sfnt);
        files += 1;
        let Some(original) = ["ttf", "otf"].iter().find_map(|extension| std::fs::read(path.with_extension(extension)).ok()) else { continue };
        compared += 1;
        let count = be16(&original, 4) as usize;
        assert_eq!(count, tables.len(), "{path:?}");
        let original_table = |tag: &[u8; 4]| {
            let record = (0..count).map(|i| 12 + 16 * i).find(|&record| &original[record..record + 4] == tag).unwrap_or_else(|| panic!("{path:?}: no {tag:?}"));
            &original[be32(&original, record + 8) as usize..][..be32(&original, record + 12) as usize]
        };
        for (tag, data) in &tables {
            let name = String::from_utf8_lossy(tag);
            match tag {
                b"glyf" | b"loca" => {}
                b"head" => {
                    // The checksum adjustment, the flags (bit 11 says that the font had a lossless transform), and
                    // the two dates can differ.
                    assert_eq!(data[..8], original_table(tag)[..8], "{path:?} head");
                    assert_eq!(data[18..20], original_table(tag)[18..20], "{path:?} head");
                    assert_eq!(data[36..], original_table(tag)[36..], "{path:?} head");
                }
                _ => assert!(data == original_table(tag), "{path:?}: the table {name} is not the same"),
            }
        }
        if tables.iter().any(|(tag, _)| tag == b"glyf") {
            let long = |head: &[u8]| be16(head, 50) != 0;
            let glyphs = read_glyf(table(&tables, b"glyf"), table(&tables, b"loca"), long(table(&tables, b"head")));
            let mut loca = original_table(b"loca").to_vec();
            let glyf = original_table(b"glyf");
            // Some fonts have a glyf table that is longer than the last offset. The reader of the tests needs the two to agree.
            let last = loca.len() - if long(original_table(b"head")) { 4 } else { 2 };
            let glyf_len = if long(original_table(b"head")) { be32(&loca, last) as usize } else { be16(&loca, last) as usize * 2 };
            loca.truncate(last + if long(original_table(b"head")) { 4 } else { 2 });
            let originals = read_original_glyf(&glyf[..glyf_len], &loca, long(original_table(b"head")));
            assert_eq!(glyphs.len(), originals.len(), "{path:?}");
            for (index, (glyph, original)) in glyphs.iter().zip(&originals).enumerate() {
                assert!(glyph == original, "{path:?}: glyph {index}:\n{glyph:?}\nis not\n{original:?}");
            }
            glyph_count += glyphs.len();
        }
    }
    println!("{files} WOFF2 files decoded, {compared} compared with the original font, {glyph_count} glyphs compared");
    assert!(files > 0);
}

/// Reads a glyf table of a font from another tool: a glyph can have a length that is not a multiple of 4.
fn read_original_glyf(glyf: &[u8], loca: &[u8], long_offsets: bool) -> Vec<Glyph> {
    let offsets: Vec<usize> = if long_offsets {
        loca.chunks(4).map(|v| be32(v, 0) as usize).collect()
    } else {
        loca.chunks(2).map(|v| be16(v, 0) as usize * 2).collect()
    };
    offsets
        .windows(2)
        .map(|range| {
            let mut data = glyf[range[0]..range[1]].to_vec();
            data.resize(data.len().next_multiple_of(4), 0);
            read_glyph(&data)
        })
        .collect()
}
