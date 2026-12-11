//! Converts a WOFF2 file (W3C WOFF File Format 2.0) to an SFNT file: a TrueType or OpenType font.
//!
//! The input is not trusted. The decoder does not panic, and it does not recurse. The Brotli stream and the
//! result have the same limit: the maximum output size that the caller gives. The file states the number of
//! tables and the number of glyphs; the decoder accepts at most `MAX_TABLES` tables, and a glyph count is a
//! number of 16 bits. Each loop reads bytes of the input for each step, so the size of the input limits the work.
//!
//! Not supported: a font collection (the flavor `ttcf`). The decoder ignores the metadata block and the
//! private data block.

use crate::brotli;
use std::fmt;

/// The largest number of tables that the decoder accepts.
pub const MAX_TABLES: usize = 128;

/// Why the decoder stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The input ends before the data that a length states.
    Truncated,
    /// The file breaks a rule of the format. The text names the rule.
    Corrupt(&'static str),
    /// The Brotli stream or the result is larger than the maximum that the caller gave.
    TooLarge,
    /// The file uses a part of the format that this decoder does not implement.
    Unsupported(&'static str),
    /// The Brotli stream of the file is not valid.
    Brotli(brotli::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated => write!(f, "the WOFF2 file is truncated"),
            Error::Corrupt(why) => write!(f, "the WOFF2 file is not valid: {why}"),
            Error::TooLarge => write!(f, "the font of the WOFF2 file is larger than the limit"),
            Error::Unsupported(what) => write!(f, "the WOFF2 file is {what}, which is not supported"),
            Error::Brotli(error) => write!(f, "the WOFF2 file is not valid: {error}"),
        }
    }
}

impl std::error::Error for Error {}

/// True if the bytes start with the signature of a WOFF2 file.
pub fn is_woff2(input: &[u8]) -> bool {
    input.starts_with(b"wOF2")
}

/// Converts a WOFF2 file to an SFNT file of at most `max_output` bytes. The tables of the result are in the
/// order of the WOFF2 file, each one starts at a multiple of 4 bytes, and the checksums are calculated again.
pub fn decode(input: &[u8], max_output: usize) -> Result<Vec<u8>, Error> {
    let mut reader = Reader { data: input, pos: 0 };
    if reader.u32()? != tag(b"wOF2") {
        return Err(Error::Corrupt("the signature is not wOF2"));
    }
    let flavor = reader.u32()?;
    if flavor == tag(b"ttcf") {
        return Err(Error::Unsupported("a font collection"));
    }
    let _length = reader.u32()?;
    let table_count = reader.u16()? as usize;
    let _reserved = reader.u16()?;
    let _total_sfnt_size = reader.u32()?;
    let compressed_size = reader.u32()? as usize;
    // The version, and the offsets and lengths of the metadata and of the private data.
    reader.bytes(24)?;
    if table_count == 0 {
        return Err(Error::Corrupt("the file has no table"));
    }
    if table_count > MAX_TABLES {
        return Err(Error::Corrupt("the file has too many tables"));
    }

    let mut tables = Vec::with_capacity(table_count);
    let mut stream_size = 0usize;
    for _ in 0..table_count {
        let table = read_entry(&mut reader, stream_size)?;
        if tables.iter().any(|other: &Table| other.tag == table.tag) {
            return Err(Error::Corrupt("two tables have the same tag"));
        }
        // The Brotli stream must make exactly this number of bytes, so this is the earliest check of the limit.
        stream_size = stream_size.checked_add(table.stream_len).filter(|&size| size <= max_output).ok_or(Error::TooLarge)?;
        tables.push(table);
    }
    let find = |name: &[u8; 4]| tables.iter().position(|table| table.tag == tag(name));
    let glyf = find(b"glyf");
    let loca = find(b"loca");
    if glyf.map(|i| tables[i].transformed) != loca.map(|i| tables[i].transformed) {
        return Err(Error::Corrupt("the glyf table and the loca table do not have the same transform"));
    }

    let stream = brotli::decompress(reader.bytes(compressed_size)?, stream_size).map_err(|error| match error {
        brotli::Error::TooLarge => Error::Corrupt("the Brotli stream is longer than the tables"),
        error => Error::Brotli(error),
    })?;
    if stream.len() != stream_size {
        return Err(Error::Corrupt("the Brotli stream is shorter than the tables"));
    }
    let raw = |index: usize| &stream[tables[index].stream_start..tables[index].stream_start + tables[index].stream_len];

    // The data of the tables that the decoder makes again. The other tables are parts of `stream`.
    let mut rebuilt: Vec<Option<Vec<u8>>> = vec![None; table_count];
    let mut glyphs = None;
    if let (Some(glyf), Some(loca)) = (glyf, loca) {
        if tables[glyf].transformed {
            let result = rebuild_glyf(raw(glyf), max_output)?;
            rebuilt[glyf] = Some(result.glyf);
            rebuilt[loca] = Some(result.loca);
            glyphs = Some(result.x_mins);
        }
    }
    if let Some(hmtx) = find(b"hmtx").filter(|&i| tables[i].transformed) {
        let x_mins = match glyphs {
            Some(x_mins) => x_mins,
            None => {
                let (Some(glyf), Some(loca), Some(head), Some(maxp)) = (glyf, loca, find(b"head"), find(b"maxp")) else {
                    return Err(Error::Corrupt("the hmtx transform needs the glyf table"));
                };
                read_x_mins(raw(head), raw(maxp), raw(loca), raw(glyf))?
            }
        };
        let hhea = find(b"hhea").ok_or(Error::Corrupt("the hmtx transform needs the hhea table"))?;
        let metric_count = Reader { data: raw(hhea), pos: 34 }.u16().map_err(|_| Error::Corrupt("the hhea table is too short"))?;
        rebuilt[hmtx] = Some(rebuild_hmtx(raw(hmtx), metric_count as usize, &x_mins)?);
    }

    // Write the SFNT file.
    let data = |index: usize| rebuilt[index].as_deref().unwrap_or_else(|| raw(index));
    let mut size = 12 + 16 * table_count;
    for index in 0..table_count {
        size = size.checked_add(data(index).len().next_multiple_of(4)).filter(|&size| size <= max_output).ok_or(Error::TooLarge)?;
    }
    let mut out = Vec::with_capacity(size);
    let selector = table_count.ilog2();
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(table_count as u16).to_be_bytes());
    out.extend_from_slice(&(16u16 << selector).to_be_bytes());
    out.extend_from_slice(&(selector as u16).to_be_bytes());
    out.extend_from_slice(&((table_count as u16) * 16 - (16 << selector)).to_be_bytes());
    out.resize(12 + 16 * table_count, 0);
    // The records of the directory are in the order of the tags. The data keeps the order of the WOFF2 file.
    let mut order: Vec<usize> = (0..table_count).collect();
    order.sort_by_key(|&index| tables[index].tag);
    let mut adjustment = None;
    for (index, table) in tables.iter().enumerate() {
        let start = out.len();
        out.extend_from_slice(data(index));
        let len = out.len() - start;
        out.resize(start + len.next_multiple_of(4), 0);
        if table.tag == tag(b"head") {
            if len < 12 {
                return Err(Error::Corrupt("the head table is too short"));
            }
            // The checksum of the head table is the one for the value zero in this field.
            out[start + 8..start + 12].fill(0);
            adjustment = Some(start + 8);
        }
        let record = 12 + 16 * order.iter().position(|&other| other == index).unwrap_or(0);
        let sum = checksum(&out[start..]);
        out[record..record + 4].copy_from_slice(&table.tag.to_be_bytes());
        out[record + 4..record + 8].copy_from_slice(&sum.to_be_bytes());
        out[record + 8..record + 12].copy_from_slice(&(start as u32).to_be_bytes());
        out[record + 12..record + 16].copy_from_slice(&(len as u32).to_be_bytes());
    }
    if let Some(at) = adjustment {
        let value = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(out)
}

/// The sum of the big-endian words of 32 bits. The length of `data` is a multiple of 4.
fn checksum(data: &[u8]) -> u32 {
    data.as_chunks::<4>().0.iter().fold(0u32, |sum, word| sum.wrapping_add(u32::from_be_bytes(*word)))
}

const fn tag(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

/// The tags that the table directory gives as a number.
const KNOWN_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca", b"prep",
    b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE",
    b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt",
    b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty", b"just", b"lcar",
    b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat", b"Gloc", b"Feat", b"Sill",
];

/// One entry of the table directory.
struct Table {
    tag: u32,
    /// True if the data in the Brotli stream is not the data of the table.
    transformed: bool,
    /// The position and the length of the data of the table in the output of the Brotli stream.
    stream_start: usize,
    stream_len: usize,
}

fn read_entry(reader: &mut Reader, stream_start: usize) -> Result<Table, Error> {
    let flags = reader.u8()?;
    let tag = match KNOWN_TAGS.get((flags & 63) as usize) {
        Some(name) => tag(name),
        None => reader.u32()?,
    };
    let version = flags >> 6;
    // The version 0 is the transform for `glyf` and `loca`, and it is "no transform" for each other table.
    let transformed = if tag == self::tag(b"glyf") || tag == self::tag(b"loca") {
        match version {
            0 => true,
            3 => false,
            _ => return Err(Error::Corrupt("the transform version of glyf or loca is not known")),
        }
    } else {
        match version {
            0 => false,
            1 if tag == self::tag(b"hmtx") => true,
            _ => return Err(Error::Corrupt("the transform version of a table is not known")),
        }
    };
    let original_len = reader.base128()? as usize;
    let stream_len = if transformed { reader.base128()? as usize } else { original_len };
    if transformed && tag == self::tag(b"loca") && stream_len != 0 {
        return Err(Error::Corrupt("the loca table with a transform has data"));
    }
    Ok(Table { tag, transformed, stream_start, stream_len })
}

/// Reads big-endian numbers from a slice.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(count).ok_or(Error::Truncated)?;
        let bytes = self.data.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let bytes = self.bytes(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn i16(&mut self) -> Result<i16, Error> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.bytes(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Reads a number of the type UIntBase128.
    fn base128(&mut self) -> Result<u32, Error> {
        let mut value = 0u32;
        for i in 0..5 {
            let byte = self.u8()?;
            if i == 0 && byte == 0x80 {
                return Err(Error::Corrupt("a UIntBase128 number starts with a zero"));
            }
            if value & 0xFE00_0000 != 0 {
                return Err(Error::Corrupt("a UIntBase128 number is larger than 32 bits"));
            }
            value = (value << 7) | (byte & 0x7F) as u32;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Error::Corrupt("a UIntBase128 number has more than 5 bytes"))
    }

    /// Reads a number of the type 255UInt16.
    fn u255(&mut self) -> Result<u16, Error> {
        Ok(match self.u8()? {
            253 => self.u16()?,
            254 => self.u8()? as u16 + 506,
            255 => self.u8()? as u16 + 253,
            byte => byte as u16,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The glyf and loca transform (section 5.1 of the specification)

struct Glyphs {
    glyf: Vec<u8>,
    loca: Vec<u8>,
    /// The xMin of each glyph. It is zero for a glyph without an outline.
    x_mins: Vec<i16>,
}

// The flags of a point of a simple glyph in the glyf table.
const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const REPEAT: u8 = 0x08;
const X_SAME_OR_POSITIVE: u8 = 0x10;
const Y_SAME_OR_POSITIVE: u8 = 0x20;
const OVERLAP_SIMPLE: u8 = 0x40;

// The flags of a component of a composite glyph.
const ARGS_ARE_WORDS: u16 = 0x0001;
const HAS_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const HAS_XY_SCALE: u16 = 0x0040;
const HAS_2X2: u16 = 0x0080;
const HAS_INSTRUCTIONS: u16 = 0x0100;

/// Makes the glyf table and the loca table from the transformed glyf table. The glyf table has at most
/// `limit` bytes.
fn rebuild_glyf(data: &[u8], limit: usize) -> Result<Glyphs, Error> {
    let mut header = Reader { data, pos: 0 };
    let _reserved = header.u16()?;
    let options = header.u16()?;
    let glyph_count = header.u16()? as usize;
    let long_offsets = header.u16()? != 0;
    let mut sizes = [0usize; 7];
    for size in &mut sizes {
        *size = header.u32()? as usize;
    }
    let mut stream = |size: usize| header.bytes(size).map(|data| Reader { data, pos: 0 });
    let mut contours = stream(sizes[0])?;
    let mut point_counts = stream(sizes[1])?;
    let mut flags = stream(sizes[2])?;
    let mut glyph_data = stream(sizes[3])?;
    let mut composites = stream(sizes[4])?;
    let mut boxes = stream(sizes[5])?;
    let mut instructions = stream(sizes[6])?;
    let overlap_bitmap = if options & 1 != 0 { Some(header.bytes(glyph_count.div_ceil(8))?) } else { None };
    let box_bitmap = boxes.bytes(4 * glyph_count.div_ceil(32))?;
    let bit = |bitmap: &[u8], index: usize| bitmap[index >> 3] & (0x80 >> (index & 7)) != 0;

    let mut glyf: Vec<u8> = Vec::new();
    let mut offsets = Vec::with_capacity(glyph_count + 1);
    let mut x_mins = Vec::with_capacity(glyph_count);
    let mut points: Vec<(i32, i32, bool)> = Vec::new();
    for glyph in 0..glyph_count {
        offsets.push(glyf.len() as u32);
        let contour_count = contours.i16()?;
        let has_box = bit(box_bitmap, glyph);
        if contour_count == 0 {
            if has_box {
                return Err(Error::Corrupt("a glyph without an outline has a bounding box"));
            }
            x_mins.push(0);
            continue;
        }
        glyf.extend_from_slice(&contour_count.to_be_bytes());
        if contour_count == -1 {
            // A composite glyph. Its bounding box is always in the file.
            if !has_box {
                return Err(Error::Corrupt("a composite glyph has no bounding box"));
            }
            let bounds = boxes.bytes(8)?;
            x_mins.push(i16::from_be_bytes([bounds[0], bounds[1]]));
            glyf.extend_from_slice(bounds);
            let mut has_instructions = false;
            loop {
                let component = composites.u16()?;
                let mut size = if component & ARGS_ARE_WORDS != 0 { 6 } else { 4 };
                if component & HAS_SCALE != 0 {
                    size += 2;
                } else if component & HAS_XY_SCALE != 0 {
                    size += 4;
                } else if component & HAS_2X2 != 0 {
                    size += 8;
                }
                glyf.extend_from_slice(&component.to_be_bytes());
                glyf.extend_from_slice(composites.bytes(size)?);
                has_instructions |= component & HAS_INSTRUCTIONS != 0;
                if component & MORE_COMPONENTS == 0 {
                    break;
                }
            }
            if has_instructions {
                let len = glyph_data.u255()?;
                glyf.extend_from_slice(&len.to_be_bytes());
                glyf.extend_from_slice(instructions.bytes(len as usize)?);
            }
        } else if contour_count > 0 {
            // A simple glyph.
            let header_at = glyf.len();
            glyf.extend_from_slice(&[0; 8]);
            let mut point_count = 0usize;
            for _ in 0..contour_count {
                point_count += point_counts.u255()? as usize;
                if point_count == 0 || point_count > 0xFFFF {
                    return Err(Error::Corrupt("the number of points of a glyph is not valid"));
                }
                glyf.extend_from_slice(&((point_count - 1) as u16).to_be_bytes());
            }
            points.clear();
            let (mut x, mut y) = (0i32, 0i32);
            for &flag in flags.bytes(point_count)? {
                let (dx, dy) = read_triplet(flag, &mut glyph_data)?;
                x += dx;
                y += dy;
                points.push((x, y, flag & 0x80 == 0));
            }
            let len = glyph_data.u255()?;
            glyf.extend_from_slice(&len.to_be_bytes());
            glyf.extend_from_slice(instructions.bytes(len as usize)?);
            let overlap = overlap_bitmap.is_some_and(|bitmap| bit(bitmap, glyph));
            write_points(&mut glyf, &points, overlap);
            let bounds: [i16; 4] = if has_box {
                [boxes.i16()?, boxes.i16()?, boxes.i16()?, boxes.i16()?]
            } else {
                let mut bounds = [points[0].0, points[0].1, points[0].0, points[0].1];
                for &(x, y, _) in &points {
                    bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x), bounds[3].max(y)];
                }
                bounds.map(|value| value as i16)
            };
            x_mins.push(bounds[0]);
            for (i, value) in bounds.iter().enumerate() {
                glyf[header_at + 2 * i..header_at + 2 * i + 2].copy_from_slice(&value.to_be_bytes());
            }
        } else {
            return Err(Error::Corrupt("the number of contours of a glyph is not valid"));
        }
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        if glyf.len() > limit {
            return Err(Error::TooLarge);
        }
    }
    offsets.push(glyf.len() as u32);

    let mut loca = Vec::with_capacity(offsets.len() * 4);
    if long_offsets {
        for offset in offsets {
            loca.extend_from_slice(&offset.to_be_bytes());
        }
    } else {
        if glyf.len() > 2 * 0xFFFF {
            return Err(Error::Corrupt("the glyf table is too large for a loca table with short offsets"));
        }
        for offset in offsets {
            loca.extend_from_slice(&((offset / 2) as u16).to_be_bytes());
        }
    }
    Ok(Glyphs { glyf, loca, x_mins })
}

/// Reads the change of the position of one point: the flag byte selects one of 128 formats of 1 to 4 bytes.
/// A glyph has at most 65535 points and a change is less than 65536, so the sums of the caller fit in `i32`.
fn read_triplet(flag: u8, data: &mut Reader) -> Result<(i32, i32), Error> {
    let sign = |bit: u8, value: i32| if bit & 1 != 0 { value } else { -value };
    let format = (flag & 0x7F) as i32;
    Ok(if format < 10 {
        (0, sign(flag, ((format & 14) << 7) + data.u8()? as i32))
    } else if format < 20 {
        (sign(flag, (((format - 10) & 14) << 7) + data.u8()? as i32), 0)
    } else if format < 84 {
        let b0 = format - 20;
        let b1 = data.u8()? as i32;
        (sign(flag, 1 + (b0 & 0x30) + (b1 >> 4)), sign(flag >> 1, 1 + ((b0 & 0x0C) << 2) + (b1 & 0x0F)))
    } else if format < 120 {
        let b0 = format - 84;
        let bytes = data.bytes(2)?;
        (sign(flag, 1 + ((b0 / 12) << 8) + bytes[0] as i32), sign(flag >> 1, 1 + (((b0 % 12) >> 2) << 8) + bytes[1] as i32))
    } else if format < 124 {
        let bytes = data.bytes(3)?;
        let middle = bytes[1] as i32;
        (sign(flag, ((bytes[0] as i32) << 4) + (middle >> 4)), sign(flag >> 1, ((middle & 0x0F) << 8) + bytes[2] as i32))
    } else {
        let bytes = data.bytes(4)?;
        (sign(flag, ((bytes[0] as i32) << 8) + bytes[1] as i32), sign(flag >> 1, ((bytes[2] as i32) << 8) + bytes[3] as i32))
    })
}

/// Writes the flags and the coordinates of a simple glyph in the format of the glyf table.
fn write_points(glyf: &mut Vec<u8>, points: &[(i32, i32, bool)], overlap: bool) {
    let mut deltas = Vec::with_capacity(points.len());
    let mut last_flag = None;
    let mut repeats = 0u8;
    let (mut last_x, mut last_y) = (0, 0);
    for (index, &(x, y, on_curve)) in points.iter().enumerate() {
        let (dx, dy) = (x - last_x, y - last_y);
        (last_x, last_y) = (x, y);
        deltas.push((dx, dy));
        let mut flag = if on_curve { ON_CURVE } else { 0 };
        if overlap && index == 0 {
            flag |= OVERLAP_SIMPLE;
        }
        if dx == 0 {
            flag |= X_SAME_OR_POSITIVE;
        } else if dx > -256 && dx < 256 {
            flag |= X_SHORT | if dx > 0 { X_SAME_OR_POSITIVE } else { 0 };
        }
        if dy == 0 {
            flag |= Y_SAME_OR_POSITIVE;
        } else if dy > -256 && dy < 256 {
            flag |= Y_SHORT | if dy > 0 { Y_SAME_OR_POSITIVE } else { 0 };
        }
        if last_flag == Some(flag) && repeats != 255 {
            repeats += 1;
        } else {
            if repeats != 0 {
                glyf.push(repeats);
                repeats = 0;
            }
            glyf.push(flag);
        }
        if repeats == 1 {
            if let Some(byte) = glyf.last_mut() {
                *byte |= REPEAT;
            }
        }
        last_flag = Some(flag);
    }
    if repeats != 0 {
        glyf.push(repeats);
    }
    for &(dx, _) in &deltas {
        if dx == 0 {
        } else if dx > -256 && dx < 256 {
            glyf.push(dx.unsigned_abs() as u8);
        } else {
            glyf.extend_from_slice(&(dx as i16).to_be_bytes());
        }
    }
    for &(_, dy) in &deltas {
        if dy == 0 {
        } else if dy > -256 && dy < 256 {
            glyf.push(dy.unsigned_abs() as u8);
        } else {
            glyf.extend_from_slice(&(dy as i16).to_be_bytes());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The hmtx transform (section 5.4 of the specification)

/// Makes the hmtx table. A left side bearing that the file does not have is the xMin of the glyph.
fn rebuild_hmtx(data: &[u8], metric_count: usize, x_mins: &[i16]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader { data, pos: 0 };
    let flags = reader.u8()?;
    if flags & !3 != 0 || flags & 3 == 0 {
        return Err(Error::Corrupt("the flags of the hmtx transform are not valid"));
    }
    if metric_count == 0 || metric_count > x_mins.len() {
        return Err(Error::Corrupt("the number of metrics in the hhea table is not valid"));
    }
    let advances = reader.bytes(2 * metric_count)?;
    let mut out = Vec::with_capacity(2 * (metric_count + x_mins.len()));
    for (index, advance) in advances.as_chunks::<2>().0.iter().enumerate() {
        out.extend_from_slice(advance);
        let bearing = if flags & 1 == 0 { reader.i16()? } else { x_mins[index] };
        out.extend_from_slice(&bearing.to_be_bytes());
    }
    for &x_min in &x_mins[metric_count..] {
        let bearing = if flags & 2 == 0 { reader.i16()? } else { x_min };
        out.extend_from_slice(&bearing.to_be_bytes());
    }
    Ok(out)
}

/// Reads the xMin of each glyph from a glyf table that has no transform.
fn read_x_mins(head: &[u8], maxp: &[u8], loca: &[u8], glyf: &[u8]) -> Result<Vec<i16>, Error> {
    let short = |_| Error::Corrupt("a table that the hmtx transform needs is too short");
    let long_offsets = Reader { data: head, pos: 50 }.u16().map_err(short)? != 0;
    let glyph_count = Reader { data: maxp, pos: 4 }.u16().map_err(short)? as usize;
    let mut offsets = Reader { data: loca, pos: 0 };
    let mut offset = || if long_offsets { offsets.u32().map(|v| v as usize) } else { offsets.u16().map(|v| v as usize * 2) };
    let mut x_mins = Vec::with_capacity(glyph_count);
    let mut start = offset().map_err(short)?;
    for _ in 0..glyph_count {
        let end = offset().map_err(short)?;
        // A glyph with no bytes has no outline.
        let x_min = if end > start { Reader { data: glyf, pos: start.saturating_add(2) }.i16().map_err(short)? } else { 0 };
        x_mins.push(x_min);
        start = end;
    }
    Ok(x_mins)
}
