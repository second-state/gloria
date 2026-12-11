//! WOFF 1 to SFNT: the reference backend reads a WOFF file as the TrueType or OpenType file that it contains.
//!
//! A WOFF file has the tables of a font file, each one stored or with the compression of zlib (W3C, "WOFF File
//! Format 1.0"). The bytes come from the network and are not trusted: each length is checked, and the result has
//! a size limit.

use zune_inflate::{DeflateDecoder, DeflateOptions};

/// The largest size of the font file that a WOFF file can contain, in bytes. The limit stops a small file that
/// has the compression of a very large one.
pub const MAX_SFNT_BYTES: usize = 8 * 1024 * 1024;
/// The largest number of tables. A font has less than 40 tables.
const MAX_TABLES: usize = 128;

/// True if the bytes start as a WOFF 1 file.
pub fn is_woff(bytes: &[u8]) -> bool {
    bytes.starts_with(b"wOFF")
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Makes the font file that a WOFF 1 file contains. `None`: the bytes are not a correct WOFF 1 file, or the
/// font file is larger than `MAX_SFNT_BYTES`.
pub fn woff_to_sfnt(woff: &[u8]) -> Option<Vec<u8>> {
    if !is_woff(woff) {
        return None;
    }
    let flavor = u32_at(woff, 4)?;
    let count = usize::from(u16_at(woff, 12)?);
    if count == 0 || count > MAX_TABLES {
        return None;
    }
    // The header of the font file and its table directory.
    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    let entry_selector = (count as u16).ilog2() as u16;
    let search_range = 16u16 << entry_selector;
    for value in [count as u16, search_range, entry_selector, (count as u16) * 16 - search_range] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    let mut offset = 12 + 16 * count;
    out.resize(offset, 0);
    for index in 0..count {
        let entry = 44 + 20 * index;
        let tag = woff.get(entry..entry + 4)?;
        let from = u32_at(woff, entry + 4)? as usize;
        let stored = u32_at(woff, entry + 8)? as usize;
        let length = u32_at(woff, entry + 12)? as usize;
        let checksum = u32_at(woff, entry + 16)?;
        if length > MAX_SFNT_BYTES || offset + length > MAX_SFNT_BYTES {
            return None;
        }
        let data = woff.get(from..from.checked_add(stored)?)?;
        let record = 12 + 16 * index;
        out[record..record + 4].copy_from_slice(tag);
        out[record + 4..record + 8].copy_from_slice(&checksum.to_be_bytes());
        out[record + 8..record + 12].copy_from_slice(&(offset as u32).to_be_bytes());
        out[record + 12..record + 16].copy_from_slice(&(length as u32).to_be_bytes());
        if stored == length {
            out.extend_from_slice(data);
        } else {
            let options = DeflateOptions::default().set_limit(length).set_size_hint(length);
            let table = DeflateDecoder::new_with_options(data, options).decode_zlib().ok()?;
            if table.len() != length {
                return None;
            }
            out.extend_from_slice(&table);
        }
        // Each table starts at a multiple of four bytes.
        offset = (offset + length + 3) & !3;
        out.resize(offset, 0);
    }
    Some(out)
}
