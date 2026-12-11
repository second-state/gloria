//! A Brotli decompressor (RFC 7932). It does not compress.
//!
//! The input is not trusted. The decoder does not panic, and it does not recurse. It writes the output into one
//! vector that grows with the bytes that the stream makes: a window size or a length in a header is not a reason
//! to allocate. The output is the window, so a copy reads from the vector. The capacity of the vector is never
//! more than the limit of the caller.
//!
//! The working memory is all that the decoder allocates and that is not the output. It is less than 1.4 MB for
//! each input (`Scratch`): the largest part is the tables of the prefix codes of one meta-block, which has at
//! most three groups of 256 codes. A usual stream needs 5 to 50 kilobytes.
//!
//! Not supported: the large window of Brotli (a window of more than 16 MB; it is not in RFC 7932), a shared
//! dictionary, and a stream that arrives in parts.

use std::fmt;

/// The static dictionary of RFC 7932, Appendix A: 122784 bytes.
static DICTIONARY: &[u8; 122784] = include_bytes!("brotli/dictionary.bin");

/// Why the decoder stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The input ends before the stream ends.
    Truncated,
    /// The stream breaks a rule of RFC 7932. The text names the rule.
    Corrupt(&'static str),
    /// The output is longer than the maximum that the caller gave.
    TooLarge,
    /// The stream uses a format that this decoder does not implement.
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated => write!(f, "the Brotli stream is truncated"),
            Error::Corrupt(why) => write!(f, "the Brotli stream is not valid: {why}"),
            Error::TooLarge => write!(f, "the output of the Brotli stream is larger than the limit"),
            Error::Unsupported(what) => write!(f, "the Brotli stream uses {what}, which is not supported"),
        }
    }
}

impl std::error::Error for Error {}

/// Decompresses one full Brotli stream. The result has at most `max_output` bytes: a stream that makes more
/// gives `Error::TooLarge`. Bytes after the end of the stream are an error.
pub fn decompress(input: &[u8], max_output: usize) -> Result<Vec<u8>, Error> {
    decode(input, max_output, &mut Scratch::default())
}

/// Does the work of `decompress`, and gives also the working memory of the decoder in bytes: the largest sum of
/// the sizes of all buffers that the decoder allocated, without the output. The tests use it.
#[doc(hidden)]
pub fn decompress_counted(input: &[u8], max_output: usize) -> (Result<Vec<u8>, Error>, usize) {
    let mut scratch = Scratch::default();
    let result = decode(input, max_output, &mut scratch);
    (result, scratch.bytes())
}

fn decode(input: &[u8], max_output: usize, scratch: &mut Scratch) -> Result<Vec<u8>, Error> {
    let mut bits = Bits { data: input, pos: 0, acc: 0, n: 0 };
    let mut out = Vec::new();
    let window = read_window(&mut bits)?;
    let mut ring = [4usize, 11, 15, 16];
    loop {
        let last = bits.take(1)? == 1;
        if last && bits.take(1)? == 1 {
            break;
        }
        let nibbles = bits.take(2)?;
        if nibbles == 3 {
            skip_metadata(&mut bits)?;
            if last {
                break;
            }
            continue;
        }
        let nibbles = nibbles + 4;
        let mut len = 0usize;
        for i in 0..nibbles {
            let nibble = bits.take(4)?;
            if i + 1 == nibbles && nibbles > 4 && nibble == 0 {
                return Err(Error::Corrupt("the last nibble of MLEN is zero"));
            }
            len |= (nibble as usize) << (4 * i);
        }
        len += 1;
        let uncompressed = !last && bits.take(1)? == 1;
        // A meta-block makes exactly `len` bytes, or it is an error. Thus this is the earliest check of the limit.
        if len > max_output - out.len() {
            return Err(Error::TooLarge);
        }
        if uncompressed {
            bits.align()?;
            bits.copy_bytes(len, &mut out, max_output)?;
        } else {
            meta_block(&mut bits, &mut out, len, max_output, window, &mut ring, scratch)?;
        }
        if last {
            break;
        }
    }
    if bits.pos < input.len() || bits.n >= 8 {
        return Err(Error::Corrupt("there are bytes after the end of the stream"));
    }
    Ok(out)
}

/// Makes sure that `out` has room for `need` more bytes. The caller made sure that the limit of the output
/// permits them: `need` is at most `max - out.len()`. Each byte that the decoder appends has its room from this
/// function. Thus the capacity is at most two times the bytes that the stream made plus `need`, and it is never
/// more than `max`.
#[inline(always)]
fn make_room(out: &mut Vec<u8>, need: usize, max: usize) {
    if out.capacity() - out.len() < need {
        grow(out, need, max);
    }
}

#[cold]
fn grow(out: &mut Vec<u8>, need: usize, max: usize) {
    let target = out.capacity().saturating_mul(2).max(out.len() + need).min(max);
    out.reserve_exact(target - out.len());
}

/// Reads WBITS and gives the size of the window in bytes.
fn read_window(bits: &mut Bits) -> Result<usize, Error> {
    let wbits = if bits.take(1)? == 0 {
        16
    } else {
        match bits.take(3)? {
            0 => match bits.take(3)? {
                0 => 17,
                1 => return Err(Error::Unsupported("a large window")),
                n => 8 + n,
            },
            n => 17 + n,
        }
    };
    Ok((1usize << wbits) - 16)
}

/// Skips a meta-block that has only metadata. The two bits of MNIBBLES are read.
fn skip_metadata(bits: &mut Bits) -> Result<(), Error> {
    if bits.take(1)? != 0 {
        return Err(Error::Corrupt("the reserved bit of a metadata block is set"));
    }
    let count = bits.take(2)?;
    let mut skip = 0usize;
    for i in 0..count {
        let byte = bits.take(8)?;
        if i + 1 == count && count > 1 && byte == 0 {
            return Err(Error::Corrupt("the last byte of MSKIPLEN is zero"));
        }
        skip |= (byte as usize) << (8 * i);
    }
    if count > 0 {
        skip += 1;
    }
    bits.align()?;
    bits.skip_bytes(skip)
}

// ---------------------------------------------------------------------------------------------------------------
// The bit reader

/// Reads the input from the least significant bit of each byte.
struct Bits<'a> {
    data: &'a [u8],
    /// The index of the first byte that is not in `acc`.
    pos: usize,
    /// The bits that are read from `data` and not used. The bits above `n` are zero.
    acc: u64,
    n: u32,
}

impl Bits<'_> {
    /// Makes `acc` hold at least 33 bits, or all bits that the input has left.
    #[inline(always)]
    fn fill(&mut self) {
        if self.n <= 32 {
            if let Some(chunk) = self.data.get(self.pos..self.pos + 4) {
                let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                self.acc |= (word as u64) << self.n;
                self.n += 32;
                self.pos += 4;
            } else {
                while self.pos < self.data.len() {
                    self.acc |= (self.data[self.pos] as u64) << self.n;
                    self.n += 8;
                    self.pos += 1;
                }
            }
        }
    }

    /// Reads `count` bits, at most 32.
    #[inline(always)]
    fn take(&mut self, count: u32) -> Result<u32, Error> {
        self.fill();
        if count > self.n {
            return Err(Error::Truncated);
        }
        let value = (self.acc & ((1u64 << count) - 1)) as u32;
        self.acc >>= count;
        self.n -= count;
        Ok(value)
    }

    /// Reads one symbol of a prefix code. `table` starts at the root table of the code.
    #[inline(always)]
    fn symbol(&mut self, table: &[u16]) -> Result<u32, Error> {
        self.fill();
        let peek = self.acc as u32;
        let mut entry = table[(peek & ROOT_MASK) as usize] as u32;
        let mut len = entry >> LEN_SHIFT;
        if len > ROOT_BITS {
            let mask = (1u32 << (len - ROOT_BITS)) - 1;
            entry = table[(entry & VALUE_MASK) as usize + ((peek >> ROOT_BITS) & mask) as usize] as u32;
            len = entry >> LEN_SHIFT;
        }
        if len > self.n {
            return Err(Error::Truncated);
        }
        self.acc >>= len;
        self.n -= len;
        Ok(entry & VALUE_MASK)
    }

    /// Goes to the next byte boundary. The bits that it drops must be zero.
    fn align(&mut self) -> Result<(), Error> {
        let pad = self.n % 8;
        if self.take(pad)? != 0 {
            return Err(Error::Corrupt("the padding bits are not zero"));
        }
        Ok(())
    }

    /// Copies `count` bytes to `out`. The reader must be at a byte boundary. `max` is the limit of the output;
    /// the caller made sure that it permits `count` more bytes.
    fn copy_bytes(&mut self, mut count: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        // The room is for bytes that the input has.
        if count > (self.n / 8) as usize + (self.data.len() - self.pos) {
            return Err(Error::Truncated);
        }
        make_room(out, count, max);
        while count > 0 && self.n >= 8 {
            out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
            count -= 1;
        }
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        if count > rest.len() {
            return Err(Error::Truncated);
        }
        out.extend_from_slice(&rest[..count]);
        self.pos += count;
        Ok(())
    }

    /// Skips `count` bytes. The reader must be at a byte boundary.
    fn skip_bytes(&mut self, mut count: usize) -> Result<(), Error> {
        let held = ((self.n / 8) as usize).min(count);
        self.acc = self.acc.checked_shr(8 * held as u32).unwrap_or(0);
        self.n -= 8 * held as u32;
        count -= held;
        if count > self.data.len() - self.pos {
            return Err(Error::Truncated);
        }
        self.pos += count;
        Ok(())
    }

    /// A number that changes when the reader uses a bit.
    fn used(&self) -> usize {
        self.pos * 8 - self.n as usize
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Prefix codes

/// The number of bits that index the first table of a prefix code.
const ROOT_BITS: u32 = 8;
const ROOT_MASK: u32 = (1 << ROOT_BITS) - 1;
const ROOT_SIZE: usize = 1 << ROOT_BITS;
/// The longest code.
const MAX_LEN: usize = 15;
/// An entry of a table has the code length above this bit and a value below it.
const LEN_SHIFT: u32 = 12;
const VALUE_MASK: u32 = (1 << LEN_SHIFT) - 1;
/// The largest alphabet: the insert-and-copy lengths.
const MAX_ALPHABET: usize = 704;

/// The largest number of entries of the tables of one prefix code with an alphabet of this size. The test
/// `largest_tables` calculates the number for each size from 2 to 704: it examines each full code. The largest
/// difference between the number and the size of the alphabet is 376.
const fn max_entries(alphabet: usize) -> usize {
    alphabet + 376
}

// The value of an entry is a symbol or the offset of a second table.
const _: () = assert!(max_entries(MAX_ALPHABET) <= 1 << LEN_SHIFT);

/// Adds the lookup tables of one prefix code to `table`. The index of a symbol is its code length; zero means
/// that the symbol has no code. The lengths must make a full code, or only one length is not zero.
///
/// An entry has 16 bits: the symbol in its low 12 bits and the code length above them. The first 256 entries
/// are the root table: the next 8 bits of the input select the entry. If the length of a root entry is more
/// than 8, the low 12 bits are the offset of a second table, and the length minus 8 is the number of bits that
/// index it. A second table has the size that the longest code below its root entry needs, so the function adds
/// at most `max_entries` entries. The caller reserves the entries, so the vector does not grow here.
fn build_table(lengths: &[u8], table: &mut Vec<u16>) {
    let start = table.len();
    table.resize(start + ROOT_SIZE, 0);
    let mut count = [0u32; MAX_LEN + 1];
    let mut only = 0;
    for (symbol, &len) in lengths.iter().enumerate() {
        if len != 0 {
            count[len as usize & MAX_LEN] += 1;
            only = symbol as u16;
        }
    }
    if count.iter().sum::<u32>() <= 1 {
        // A code with one symbol uses no bits.
        table[start..].fill(only);
        return;
    }
    let mut first = [0u32; MAX_LEN + 1];
    let mut code = 0u32;
    for len in 1..=MAX_LEN {
        code = (code + count[len - 1]) << 1;
        first[len] = code;
    }
    // The first pass finds the size of each second table. The second pass writes the entries.
    let mut sub_bits = [0u8; ROOT_SIZE];
    let mut next = first;
    for &len in lengths {
        let len = len as usize & MAX_LEN;
        if len > ROOT_BITS as usize {
            let reversed = reverse(next[len], len);
            let root = (reversed & ROOT_MASK) as usize;
            sub_bits[root] = sub_bits[root].max((len - ROOT_BITS as usize) as u8);
        }
        next[len] += 1;
    }
    for root in 0..ROOT_SIZE {
        if sub_bits[root] != 0 {
            let offset = (table.len() - start) as u32;
            table[start + root] = (((ROOT_BITS + sub_bits[root] as u32) << LEN_SHIFT) | offset) as u16;
            table.resize(table.len() + (1 << sub_bits[root]), 0);
        }
    }
    let mut next = first;
    for (symbol, &len) in lengths.iter().enumerate() {
        let len = len as usize & MAX_LEN;
        if len == 0 {
            continue;
        }
        let reversed = reverse(next[len], len) as usize;
        next[len] += 1;
        let entry = (((len as u32) << LEN_SHIFT) | symbol as u32) as u16;
        if len <= ROOT_BITS as usize {
            let mut index = reversed;
            while index < ROOT_SIZE {
                table[start + index] = entry;
                index += 1 << len;
            }
        } else {
            let root = reversed & ROOT_MASK as usize;
            let base = start + (table[start + root] as u32 & VALUE_MASK) as usize;
            let size = 1usize << sub_bits[root];
            let mut index = reversed >> ROOT_BITS;
            while index < size {
                table[base + index] = entry;
                index += 1 << (len - ROOT_BITS as usize);
            }
        }
    }
}

/// Reverses the low `len` bits of a code, because the stream has the first bit of a code in its lowest bit.
fn reverse(code: u32, len: usize) -> u32 {
    ((code as u16).reverse_bits() >> (16 - len)) as u32
}

/// The working memory: the buffers that the decoder uses again for each meta-block. The sizes for the largest
/// meta-block, in bytes:
///
/// - `literals`, `commands`, `distances`: 256 codes each, with alphabets of 256, 704, and at most 520 symbols.
///   The tables are 2 * 256 * (`max_entries(256)` + `max_entries(704)` + `max_entries(520)`) = 1335296, and the
///   starts are 3 * 256 * 4 = 3072.
/// - `blocks`: three codes of at most 258 symbols and three codes of 26 symbols, 6216.
/// - `map_code` (at most 272 symbols) and `length_code`: 1296 and 512.
/// - `literal_map`, `distance_map`, `modes`, `lengths`: 16384, 1024, 256, and 704. A vector can have two times
///   that capacity, because these four grow as a vector does.
///
/// The sum is less than 1.4 MB. Each table of a code is as large as the code needs; the decoder reserves the
/// largest size before it reads a code, so a vector of tables never moves while it has tables.
#[derive(Default)]
struct Scratch {
    lengths: Vec<u8>,
    length_code: Vec<u16>,
    /// The codes of the block types and of the block counts.
    blocks: Vec<u16>,
    literals: Group,
    commands: Group,
    distances: Group,
    map_code: Vec<u16>,
    literal_map: Vec<u8>,
    distance_map: Vec<u8>,
    modes: Vec<u8>,
}

impl Scratch {
    /// The bytes that the buffers hold. No buffer gets smaller, so the number at the end is the largest one.
    fn bytes(&self) -> usize {
        let tables = [&self.length_code, &self.blocks, &self.map_code, &self.literals.table, &self.commands.table, &self.distances.table];
        let starts = [&self.literals.starts, &self.commands.starts, &self.distances.starts];
        let bytes = [&self.lengths, &self.literal_map, &self.distance_map, &self.modes];
        tables.iter().map(|table| table.capacity() * 2).sum::<usize>()
            + starts.iter().map(|starts| starts.capacity() * 4).sum::<usize>()
            + bytes.iter().map(|bytes| bytes.capacity()).sum::<usize>()
    }
}

/// Some prefix codes with the same alphabet. `starts[i]` is the index of the root table of code `i`.
#[derive(Default)]
struct Group {
    table: Vec<u16>,
    starts: Vec<u32>,
}

impl Group {
    fn read(&mut self, bits: &mut Bits, count: usize, alphabet: usize, scratch: (&mut Vec<u8>, &mut Vec<u16>)) -> Result<(), Error> {
        self.table.clear();
        self.starts.clear();
        self.table.reserve_exact(count * max_entries(alphabet));
        self.starts.reserve_exact(count);
        for _ in 0..count {
            self.starts.push(self.table.len() as u32);
            read_code(bits, alphabet, &mut self.table, scratch.0, scratch.1)?;
        }
        Ok(())
    }
}

/// The order of the lengths of the code length code in the stream.
const LENGTH_ORDER: [u8; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// Reads the description of one prefix code (RFC 7932, section 3) and adds its tables to `table`.
fn read_code(bits: &mut Bits, alphabet: usize, table: &mut Vec<u16>, lengths: &mut Vec<u8>, length_code: &mut Vec<u16>) -> Result<(), Error> {
    lengths.clear();
    lengths.resize(alphabet, 0);
    let skip = bits.take(2)? as usize;
    if skip == 1 {
        // A simple code: one to four symbols.
        let symbol_bits = usize::BITS - (alphabet - 1).leading_zeros();
        let count = bits.take(2)? as usize + 1;
        let mut symbols = [0usize; 4];
        for i in 0..count {
            let symbol = bits.take(symbol_bits)? as usize;
            if symbol >= alphabet {
                return Err(Error::Corrupt("a symbol of a simple code is not in the alphabet"));
            }
            if symbols[..i].contains(&symbol) {
                return Err(Error::Corrupt("a simple code has one symbol two times"));
            }
            symbols[i] = symbol;
        }
        let shape: [u8; 4] = match count {
            1 => [1, 0, 0, 0],
            2 => [1, 1, 0, 0],
            3 => [1, 2, 2, 0],
            _ if bits.take(1)? == 0 => [2, 2, 2, 2],
            _ => [1, 2, 3, 3],
        };
        for i in 0..count {
            lengths[symbols[i]] = shape[i];
        }
        build_table(lengths, table);
        return Ok(());
    }
    // A complex code. First the code that the stream uses for the code lengths.
    let mut code_lengths = [0u8; 18];
    let mut space = 32i32;
    let mut used = 0;
    for &index in &LENGTH_ORDER[skip..] {
        bits.fill();
        let (len, value) = match bits.acc & 15 {
            0 | 4 | 8 | 12 => (2, 0),
            1 | 5 | 9 | 13 => (2, 4),
            2 | 6 | 10 | 14 => (2, 3),
            3 | 11 => (3, 2),
            7 => (4, 1),
            _ => (4, 5),
        };
        bits.take(len)?;
        code_lengths[index as usize] = value;
        if value != 0 {
            space -= 32 >> value;
            used += 1;
            if space <= 0 {
                break;
            }
        }
    }
    if used != 1 && space != 0 {
        return Err(Error::Corrupt("the code of the code lengths is not full"));
    }
    length_code.clear();
    build_table(&code_lengths, length_code);

    let mut symbol = 0usize;
    let mut previous = 8u8;
    let mut repeat = 0usize;
    let mut repeat_len = 0u8;
    let mut space = 32768i32;
    while symbol < alphabet && space > 0 {
        let code = bits.symbol(length_code)?;
        if code < 16 {
            repeat = 0;
            lengths[symbol] = code as u8;
            symbol += 1;
            if code != 0 {
                previous = code as u8;
                space -= 32768 >> code;
            }
        } else {
            let extra = code - 14;
            let new_len = if code == 16 { previous } else { 0 };
            if repeat_len != new_len {
                repeat = 0;
                repeat_len = new_len;
            }
            let old = repeat;
            if repeat > 0 {
                repeat = (repeat - 2) << extra;
            }
            repeat += bits.take(extra)? as usize + 3;
            let delta = repeat - old;
            if delta > alphabet - symbol {
                return Err(Error::Corrupt("a run of code lengths is longer than the alphabet"));
            }
            lengths[symbol..symbol + delta].fill(repeat_len);
            symbol += delta;
            if repeat_len != 0 {
                space -= (delta as i32) << (15 - repeat_len);
            }
        }
    }
    if space != 0 {
        return Err(Error::Corrupt("a prefix code is not full"));
    }
    build_table(lengths, table);
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The header of a meta-block

/// Reads a number from 1 to 256 (RFC 7932, section 9.2, NBLTYPES and NTREES).
fn read_count(bits: &mut Bits) -> Result<usize, Error> {
    if bits.take(1)? == 0 {
        return Ok(1);
    }
    let n = bits.take(3)?;
    Ok((1 << n) + bits.take(n)? as usize + 1)
}

const BLOCK_COUNT_BASE: [u32; 26] = [
    1, 5, 9, 13, 17, 25, 33, 41, 49, 65, 81, 97, 113, 145, 177, 209, 241, 305, 369, 497, 753, 1265, 2289, 4337, 8433,
    16625,
];
const BLOCK_COUNT_EXTRA: [u8; 26] = [2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12, 13, 24];

fn read_block_count(bits: &mut Bits, code: &[u16]) -> Result<u32, Error> {
    let symbol = bits.symbol(code)? as usize % 26;
    Ok(BLOCK_COUNT_BASE[symbol] + bits.take(BLOCK_COUNT_EXTRA[symbol] as u32)?)
}

/// The block types of one category (literals, insert-and-copy lengths, or distances).
#[derive(Clone, Copy, Default)]
struct Blocks {
    types: u32,
    /// The index of the code of the block types in `Scratch::blocks`, and the index of the code of the counts.
    type_code: usize,
    count_code: usize,
    current: u32,
    previous: u32,
    /// The number of symbols that the current block has left.
    left: u32,
}

impl Blocks {
    fn read(bits: &mut Bits, scratch: &mut Scratch) -> Result<Blocks, Error> {
        let types = read_count(bits)?;
        let mut blocks = Blocks { types: types as u32, previous: 1, left: u32::MAX, ..Blocks::default() };
        if types >= 2 {
            scratch.blocks.reserve_exact(max_entries(types + 2) + max_entries(26));
            blocks.type_code = scratch.blocks.len();
            read_code(bits, types + 2, &mut scratch.blocks, &mut scratch.lengths, &mut scratch.length_code)?;
            blocks.count_code = scratch.blocks.len();
            read_code(bits, 26, &mut scratch.blocks, &mut scratch.lengths, &mut scratch.length_code)?;
            blocks.left = read_block_count(bits, &scratch.blocks[blocks.count_code..])?;
        }
        Ok(blocks)
    }

    /// Reads a block switch command. A category with one block type never comes here: its count is `u32::MAX`,
    /// and a meta-block has less symbols than that.
    #[cold]
    fn switch(&mut self, bits: &mut Bits, codes: &[u16]) -> Result<(), Error> {
        if self.types < 2 {
            self.left = u32::MAX;
            return Ok(());
        }
        let symbol = bits.symbol(&codes[self.type_code..])?;
        let mut next = match symbol {
            0 => self.previous,
            1 => self.current + 1,
            _ => symbol - 2,
        };
        if next >= self.types {
            next -= self.types;
        }
        self.previous = self.current;
        self.current = next;
        self.left = read_block_count(bits, &codes[self.count_code..])?;
        Ok(())
    }
}

/// Reads a context map with `size` entries (RFC 7932, section 7.3).
fn read_context_map(bits: &mut Bits, size: usize, trees: usize, map: &mut Vec<u8>, scratch: (&mut Vec<u16>, &mut Vec<u8>, &mut Vec<u16>)) -> Result<(), Error> {
    map.clear();
    map.resize(size, 0);
    if trees < 2 {
        return Ok(());
    }
    let max_run = if bits.take(1)? == 1 { bits.take(4)? + 1 } else { 0 };
    let (code, lengths, length_code) = scratch;
    code.clear();
    code.reserve_exact(max_entries(trees + max_run as usize));
    read_code(bits, trees + max_run as usize, code, lengths, length_code)?;
    let mut index = 0;
    while index < size {
        let symbol = bits.symbol(code)?;
        if symbol == 0 {
            index += 1;
        } else if symbol <= max_run {
            let run = (1usize << symbol) + bits.take(symbol)? as usize;
            if run > size - index {
                return Err(Error::Corrupt("a run of zeros is longer than the context map"));
            }
            index += run;
        } else {
            map[index] = (symbol - max_run) as u8;
            index += 1;
        }
    }
    if bits.take(1)? == 1 {
        // The inverse of the move-to-front transform.
        let mut order = [0u8; 256];
        for (i, slot) in order.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for entry in map.iter_mut() {
            let position = *entry as usize;
            let value = order[position];
            order.copy_within(0..position, 1);
            order[0] = value;
            *entry = value;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The commands of a meta-block

/// The first insert length code and the first copy length code of each group of 64 insert-and-copy symbols.
const INSERT_BASE_CODE: [u8; 11] = [0, 0, 0, 0, 8, 8, 0, 16, 8, 16, 16];
const COPY_BASE_CODE: [u8; 11] = [0, 8, 0, 8, 0, 8, 16, 0, 16, 8, 16];

const INSERT_BASE: [u32; 24] = [
    0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210, 22594,
];
const INSERT_EXTRA: [u8; 24] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24];
const COPY_BASE: [u32; 24] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118,
];
const COPY_EXTRA: [u8; 24] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24];

/// For the distance symbols 0 to 15: the index of the last distance that the symbol uses, and the number to add.
const RING_INDEX: [u8; 16] = [0, 1, 2, 3, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1];
const RING_OFFSET: [i8; 16] = [0, 0, 0, 0, -1, 1, -2, 2, -3, 3, -1, 1, -2, 2, -3, 3];

/// The decoder makes room in the output for this number of literals at a time. Thus the insert length of a
/// command is not a reason to allocate before the stream has the literals.
const LITERAL_ROOM: usize = 4096;

/// Decodes one compressed meta-block that makes `len` bytes. `max` is the limit of the output; the caller made
/// sure that it permits `len` more bytes.
fn meta_block(bits: &mut Bits, out: &mut Vec<u8>, len: usize, max: usize, window: usize, ring: &mut [usize; 4], scratch: &mut Scratch) -> Result<(), Error> {
    scratch.blocks.clear();
    let mut literal_blocks = Blocks::read(bits, scratch)?;
    let mut command_blocks = Blocks::read(bits, scratch)?;
    let mut distance_blocks = Blocks::read(bits, scratch)?;
    let postfix = bits.take(2)?;
    let direct = bits.take(4)? << postfix;
    scratch.modes.clear();
    for _ in 0..literal_blocks.types {
        scratch.modes.push(bits.take(2)? as u8);
    }
    let literal_trees = read_count(bits)?;
    read_context_map(
        bits,
        64 * literal_blocks.types as usize,
        literal_trees,
        &mut scratch.literal_map,
        (&mut scratch.map_code, &mut scratch.lengths, &mut scratch.length_code),
    )?;
    let distance_trees = read_count(bits)?;
    read_context_map(
        bits,
        4 * distance_blocks.types as usize,
        distance_trees,
        &mut scratch.distance_map,
        (&mut scratch.map_code, &mut scratch.lengths, &mut scratch.length_code),
    )?;
    let Scratch { lengths, length_code, literals, commands, distances, .. } = &mut *scratch;
    literals.read(bits, literal_trees, 256, (lengths, length_code))?;
    commands.read(bits, command_blocks.types as usize, 704, (lengths, length_code))?;
    let distance_alphabet = 16 + direct as usize + (48 << postfix);
    distances.read(bits, distance_trees, distance_alphabet, (lengths, length_code))?;
    let Scratch { blocks, literals, commands, distances, literal_map, distance_map, modes, .. } = &*scratch;

    let end = out.len() + len;
    let mut mode = modes[0] as usize * 512;
    let mut map = &literal_map[..64];
    let one_literal_code = literal_trees == 1;
    while out.len() < end {
        if command_blocks.left == 0 {
            command_blocks.switch(bits, blocks)?;
        }
        command_blocks.left -= 1;
        let command = bits.symbol(&commands.table[commands.starts[command_blocks.current as usize] as usize..])? as usize;
        let cell = (command >> 6) % 11;
        let insert_code = (INSERT_BASE_CODE[cell] as usize + ((command >> 3) & 7)) % 24;
        let copy_code = (COPY_BASE_CODE[cell] as usize + (command & 7)) % 24;
        let insert = (INSERT_BASE[insert_code] + bits.take(INSERT_EXTRA[insert_code] as u32)?) as usize;
        let copy = (COPY_BASE[copy_code] + bits.take(COPY_EXTRA[copy_code] as u32)?) as usize;
        if insert > end - out.len() {
            return Err(Error::Corrupt("the literals of a command are longer than the meta-block"));
        }
        let mut left = insert;
        while left > 0 {
            let insert = left.min(LITERAL_ROOM);
            left -= insert;
            make_room(out, insert, max);
            if one_literal_code && literal_blocks.left as usize >= insert {
                // The usual case of a simple stream: no context and no block switch.
                literal_blocks.left -= insert as u32;
                let code = &literals.table[..];
                for _ in 0..insert {
                    out.push(bits.symbol(code)? as u8);
                }
            } else {
                for _ in 0..insert {
                    if literal_blocks.left == 0 {
                        literal_blocks.switch(bits, blocks)?;
                        let block = literal_blocks.current as usize;
                        mode = modes[block] as usize * 512;
                        map = &literal_map[block * 64..block * 64 + 64];
                    }
                    literal_blocks.left -= 1;
                    let (p1, p2) = match out[..] {
                        [.., p2, p1] => (p1, p2),
                        [p1] => (p1, 0),
                        [] => (0, 0),
                    };
                    let context = CONTEXT[mode + p1 as usize] | CONTEXT[mode + 256 + p2 as usize];
                    let tree = map[context as usize] as usize;
                    let code = &literals.table[literals.starts[tree] as usize..];
                    out.push(bits.symbol(code)? as u8);
                }
            }
        }
        if out.len() == end {
            break;
        }

        let before = bits.used();
        let mut push = false;
        let distance;
        if command < 128 {
            distance = ring[0];
        } else {
            if distance_blocks.left == 0 {
                distance_blocks.switch(bits, blocks)?;
            }
            distance_blocks.left -= 1;
            let context = if copy > 4 { 3 } else { copy - 2 };
            let tree = distance_map[distance_blocks.current as usize * 4 + context] as usize;
            let symbol = bits.symbol(&distances.table[distances.starts[tree] as usize..])?;
            if symbol < 16 {
                let value = ring[RING_INDEX[symbol as usize] as usize] as i64 + RING_OFFSET[symbol as usize] as i64;
                if value <= 0 {
                    return Err(Error::Corrupt("a distance is zero or negative"));
                }
                distance = value as usize;
                push = symbol != 0;
            } else if symbol < 16 + direct {
                distance = (symbol - 15) as usize;
                push = true;
            } else {
                let code = symbol - direct - 16;
                let extra_bits = 1 + (code >> (postfix + 1));
                let high = code >> postfix;
                let low = code & ((1 << postfix) - 1);
                let offset = ((2 + (high as u64 & 1)) << extra_bits) - 4;
                let extra = bits.take(extra_bits)? as u64;
                distance = (((offset + extra) << postfix) + low as u64 + direct as u64 + 1) as usize;
                push = true;
            }
        }
        let max_distance = window.min(out.len());
        if distance <= max_distance {
            if push {
                *ring = [distance, ring[0], ring[1], ring[2]];
            }
            if copy > end - out.len() {
                return Err(Error::Corrupt("a copy is longer than the meta-block"));
            }
            make_room(out, copy, max);
            copy_within(out, distance, copy);
        } else {
            // A reference to the static dictionary.
            if !(4..=24).contains(&copy) {
                return Err(Error::Corrupt("the dictionary has no word of this length"));
            }
            let id = distance - max_distance - 1;
            let shift = DICTIONARY_BITS[copy];
            let transform = id >> shift;
            if transform >= TRANSFORMS.len() {
                return Err(Error::Corrupt("the transform of a dictionary word does not exist"));
            }
            let offset = DICTIONARY_OFFSET[copy] + (id & ((1 << shift) - 1)) * copy;
            let made = apply_transform(out, &DICTIONARY[offset..offset + copy], transform, end - out.len(), max)?;
            // Each command must make output or use input. If not, a stream could keep the decoder in this loop.
            if made == 0 && insert == 0 && bits.used() == before {
                return Err(Error::Corrupt("a command makes no output"));
            }
        }
    }
    Ok(())
}

/// Appends `len` bytes that start `distance` bytes before the end of `out`. The source can overlap the new bytes.
#[inline(always)]
fn copy_within(out: &mut Vec<u8>, distance: usize, len: usize) {
    let start = out.len() - distance;
    if distance >= len {
        out.extend_from_within(start..start + len);
    } else if distance == 1 {
        let byte = out[start];
        out.resize(out.len() + len, byte);
    } else {
        // The bytes repeat with the period `distance`. Each step copies all that is there, so the steps double.
        let mut left = len;
        while left > 0 {
            let step = left.min(out.len() - start);
            out.extend_from_within(start..start + step);
            left -= step;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The literal contexts (RFC 7932, section 7.1)

/// For each context mode, 256 values for the last byte and 256 values for the byte before it. The context of a
/// literal is the bitwise OR of the two values. The modes are LSB6, MSB6, UTF8, and Signed.
static CONTEXT: [u8; 2048] = context_table();

const fn context_table() -> [u8; 2048] {
    // The values of Lut0 for the bytes 0 to 127.
    const ASCII: [u8; 128] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 12, 16, 12,
        12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12, 44, 44, 44, 44, 44, 44, 44, 44, 44, 44, 32, 32, 24, 40, 28,
        12, 12, 48, 52, 52, 52, 48, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48, 52, 52, 52, 52,
        52, 24, 12, 28, 12, 12, 12, 56, 60, 60, 60, 56, 60, 60, 60, 56, 60, 60, 60, 60, 60, 56, 60, 60, 60, 60, 60,
        56, 60, 60, 60, 60, 60, 24, 12, 28, 12, 0,
    ];
    let mut table = [0u8; 2048];
    let mut i = 0;
    while i < 256 {
        let byte = i as u8;
        // LSB6 and MSB6: only the last byte counts.
        table[i] = byte & 0x3F;
        table[512 + i] = byte >> 2;
        // UTF8: Lut0 for the last byte, Lut1 for the byte before it.
        table[1024 + i] = if i < 128 {
            ASCII[i]
        } else if i < 192 {
            byte & 1
        } else {
            2 + (byte & 1)
        };
        table[1024 + 256 + i] = match byte {
            b'0'..=b'9' | b'A'..=b'Z' => 2,
            b'a'..=b'z' => 3,
            0x21..=0x7E => 1,
            0xE0..=0xFF => 2,
            _ => 0,
        };
        // Signed: Lut2 for the two bytes.
        let signed = match byte {
            0 => 0,
            1..=15 => 1,
            16..=63 => 2,
            64..=127 => 3,
            128..=191 => 4,
            192..=239 => 5,
            240..=254 => 6,
            255 => 7,
        };
        table[1536 + i] = signed << 3;
        table[1536 + 256 + i] = signed;
        i += 1;
    }
    table
}

// ---------------------------------------------------------------------------------------------------------------
// The static dictionary and the transforms (RFC 7932, section 8 and the appendixes A and B)

/// The number of bits of the index of a word, for each word length. The dictionary has no word of a length
/// whose number is zero.
const DICTIONARY_BITS: [u8; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

/// The offset in the dictionary of the first word of each length.
const DICTIONARY_OFFSET: [usize; 25] = {
    let mut offsets = [0; 25];
    let mut len = 4;
    let mut offset = 0;
    while len < 25 {
        offsets[len] = offset;
        offset += len << DICTIONARY_BITS[len];
        len += 1;
    }
    assert!(offset == 122784);
    offsets
};

/// What a transform does to the word.
#[derive(Clone, Copy)]
enum Op {
    Identity,
    /// Removes this number of bytes from the start of the word.
    OmitFirst(u8),
    /// Removes this number of bytes from the end of the word.
    OmitLast(u8),
    UppercaseFirst,
    UppercaseAll,
}

use Op::{Identity as Id, OmitFirst as First, OmitLast as Last, UppercaseAll as All, UppercaseFirst as Upper};

/// The 121 transforms: the prefix, the operation on the word, and the suffix.
static TRANSFORMS: [(&[u8], Op, &[u8]); 121] = [
    (b"", Id, b""),
    (b"", Id, b" "),
    (b" ", Id, b" "),
    (b"", First(1), b""),
    (b"", Upper, b" "),
    (b"", Id, b" the "),
    (b" ", Id, b""),
    (b"s ", Id, b" "),
    (b"", Id, b" of "),
    (b"", Upper, b""),
    (b"", Id, b" and "),
    (b"", First(2), b""),
    (b"", Last(1), b""),
    (b", ", Id, b" "),
    (b"", Id, b", "),
    (b" ", Upper, b" "),
    (b"", Id, b" in "),
    (b"", Id, b" to "),
    (b"e ", Id, b" "),
    (b"", Id, b"\""),
    (b"", Id, b"."),
    (b"", Id, b"\">"),
    (b"", Id, b"\n"),
    (b"", Last(3), b""),
    (b"", Id, b"]"),
    (b"", Id, b" for "),
    (b"", First(3), b""),
    (b"", Last(2), b""),
    (b"", Id, b" a "),
    (b"", Id, b" that "),
    (b" ", Upper, b""),
    (b"", Id, b". "),
    (b".", Id, b""),
    (b" ", Id, b", "),
    (b"", First(4), b""),
    (b"", Id, b" with "),
    (b"", Id, b"'"),
    (b"", Id, b" from "),
    (b"", Id, b" by "),
    (b"", First(5), b""),
    (b"", First(6), b""),
    (b" the ", Id, b""),
    (b"", Last(4), b""),
    (b"", Id, b". The "),
    (b"", All, b""),
    (b"", Id, b" on "),
    (b"", Id, b" as "),
    (b"", Id, b" is "),
    (b"", Last(7), b""),
    (b"", Last(1), b"ing "),
    (b"", Id, b"\n\t"),
    (b"", Id, b":"),
    (b" ", Id, b". "),
    (b"", Id, b"ed "),
    (b"", First(9), b""),
    (b"", First(7), b""),
    (b"", Last(6), b""),
    (b"", Id, b"("),
    (b"", Upper, b", "),
    (b"", Last(8), b""),
    (b"", Id, b" at "),
    (b"", Id, b"ly "),
    (b" the ", Id, b" of "),
    (b"", Last(5), b""),
    (b"", Last(9), b""),
    (b" ", Upper, b", "),
    (b"", Upper, b"\""),
    (b".", Id, b"("),
    (b"", All, b" "),
    (b"", Upper, b"\">"),
    (b"", Id, b"=\""),
    (b" ", Id, b"."),
    (b".com/", Id, b""),
    (b" the ", Id, b" of the "),
    (b"", Upper, b"'"),
    (b"", Id, b". This "),
    (b"", Id, b","),
    (b".", Id, b" "),
    (b"", Upper, b"("),
    (b"", Upper, b"."),
    (b"", Id, b" not "),
    (b" ", Id, b"=\""),
    (b"", Id, b"er "),
    (b" ", All, b" "),
    (b"", Id, b"al "),
    (b" ", All, b""),
    (b"", Id, b"='"),
    (b"", All, b"\""),
    (b"", Upper, b". "),
    (b" ", Id, b"("),
    (b"", Id, b"ful "),
    (b" ", Upper, b". "),
    (b"", Id, b"ive "),
    (b"", Id, b"less "),
    (b"", All, b"'"),
    (b"", Id, b"est "),
    (b" ", Upper, b"."),
    (b"", All, b"\">"),
    (b" ", Id, b"='"),
    (b"", Upper, b","),
    (b"", Id, b"ize "),
    (b"", All, b"."),
    (b"\xC2\xA0", Id, b""),
    (b" ", Id, b","),
    (b"", Upper, b"=\""),
    (b"", All, b"=\""),
    (b"", Id, b"ous "),
    (b"", All, b", "),
    (b"", Upper, b"='"),
    (b" ", Upper, b","),
    (b" ", All, b"=\""),
    (b" ", All, b", "),
    (b"", All, b","),
    (b"", All, b"("),
    (b"", All, b". "),
    (b" ", All, b"."),
    (b"", All, b"='"),
    (b" ", All, b". "),
    (b" ", Upper, b"=\""),
    (b" ", All, b"='"),
    (b" ", Upper, b"='"),
];

/// Appends a word of the dictionary with a transform. `room` is the number of bytes that the meta-block has
/// left, and `max` is the limit of the output. The result is the number of bytes that the function appended.
fn apply_transform(out: &mut Vec<u8>, word: &[u8], transform: usize, room: usize, max: usize) -> Result<usize, Error> {
    let (prefix, op, suffix) = TRANSFORMS[transform];
    let word = match op {
        Op::OmitFirst(n) => &word[(n as usize).min(word.len())..],
        Op::OmitLast(n) => &word[..word.len().saturating_sub(n as usize)],
        _ => word,
    };
    let len = prefix.len() + word.len() + suffix.len();
    if len > room {
        return Err(Error::Corrupt("a dictionary word is longer than the meta-block"));
    }
    make_room(out, len, max);
    out.extend_from_slice(prefix);
    let start = out.len();
    out.extend_from_slice(word);
    let word = &mut out[start..];
    match op {
        Op::UppercaseFirst => {
            uppercase(word, 0);
        }
        Op::UppercaseAll => {
            let mut index = 0;
            while index < word.len() {
                index += uppercase(word, index);
            }
        }
        _ => {}
    }
    out.extend_from_slice(suffix);
    Ok(len)
}

/// Changes the character at `index` to its uppercase form, with the simple model of UTF-8 of RFC 7932. The
/// result is the number of bytes of the character.
fn uppercase(word: &mut [u8], index: usize) -> usize {
    let Some(&first) = word.get(index) else { return 1 };
    if first < 0xC0 {
        if first.is_ascii_lowercase() {
            word[index] ^= 32;
        }
        1
    } else if first < 0xE0 {
        if let Some(byte) = word.get_mut(index + 1) {
            *byte ^= 32;
        }
        2
    } else {
        if let Some(byte) = word.get_mut(index + 2) {
            *byte ^= 5;
        }
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CRC-32 of the dictionary that RFC 7932, Appendix A states.
    #[test]
    fn dictionary_crc() {
        let mut table = [0u32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        let mut crc = !0u32;
        for &byte in DICTIONARY.iter() {
            crc = table[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
        }
        assert_eq!(!crc, 0x5136_CB04);
    }

    /// The lengths of a code whose histogram is `histogram`: `histogram[i]` symbols have `i + 1` bits.
    fn lengths_of(histogram: &[usize]) -> Vec<u8> {
        let mut lengths = Vec::new();
        for (index, &count) in histogram.iter().enumerate() {
            lengths.resize(lengths.len() + count, index as u8 + 1);
        }
        lengths
    }

    /// Full codes that the test makes from random numbers do not need more entries than `max_entries` states.
    #[test]
    fn tables_of_random_codes() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as usize % limit
        };
        let mut table = Vec::new();
        for round in 0..3000 {
            let alphabet = [26, 256, 258, 272, 520, 704][round % 6];
            let symbols = 2 + random(alphabet - 1);
            // Start with the code that has two symbols of one bit. Each step gives two longer codes to one symbol.
            let mut histogram = [0usize; MAX_LEN];
            histogram[0] = 2;
            let mut count = 2;
            while count < symbols {
                let len = random(MAX_LEN - 1);
                if histogram[len] > 0 {
                    histogram[len] -= 1;
                    histogram[len + 1] += 2;
                    count += 1;
                }
            }
            table.clear();
            build_table(&lengths_of(&histogram), &mut table);
            assert!(table.len() <= max_entries(symbols), "{histogram:?}: {} entries", table.len());
        }
    }

    /// Calculates the largest tables that a full code with `n` symbols can have, for each `n` from 2 to 704,
    /// and compares the result with `max_entries`. It examines each histogram of code lengths: the size of the
    /// tables is a function of the histogram only. The test needs 30 MB and some seconds, so it does not run
    /// by default:
    ///
    ///   cargo test --release -p gloria --lib largest_tables -- --ignored --nocapture
    ///
    /// It prints the histogram of the largest tables for each alphabet that a meta-block has. The test
    /// `hostile_stream_needs_little_memory` of `tests/brotli.rs` has a copy of these histograms.
    #[test]
    #[ignore]
    fn largest_tables() {
        const N: usize = MAX_ALPHABET;
        const W: usize = N + 1;
        // The entries that the codes of `len` bits add to the second tables, if `left` codes of that length are
        // free and `used` of them get a symbol. A second table is complete when the codes reach its end, and
        // its size is then 2^(len - 8).
        let gain = |len: usize, left: usize, used: usize| -> i32 {
            if len <= ROOT_BITS as usize {
                return 0;
            }
            let position = (1usize << len) - left;
            let shift = len - ROOT_BITS as usize;
            ((((position + used) >> shift) - (position >> shift)) << shift) as i32
        };
        // `best[len][left * W + n]`: the largest number of entries of second tables, if `left` codes of `len`
        // bits are free and `n` symbols have no code. It is -1 if no full code exists.
        let mut best = vec![vec![-1i32; W * W]; MAX_LEN + 2];
        let mut choice = vec![vec![0u16; W * W]; MAX_LEN + 2];
        for len in (1..=MAX_LEN).rev() {
            for n in 1..=N {
                for left in 1..=n.min(1 << len) {
                    for used in 0..=left {
                        let mut entries = gain(len, left, used);
                        if used < left {
                            let (next_left, next_n) = (2 * (left - used), n - used);
                            if len == MAX_LEN || next_left > next_n || best[len + 1][next_left * W + next_n] < 0 {
                                continue;
                            }
                            entries += best[len + 1][next_left * W + next_n];
                        }
                        if entries > best[len][left * W + n] {
                            best[len][left * W + n] = entries;
                            choice[len][left * W + n] = used as u16;
                        }
                    }
                }
            }
        }
        let mut largest_difference = 0;
        for n in 2..=N {
            let entries = ROOT_SIZE + best[1][2 * W + n] as usize;
            assert!(entries <= max_entries(n), "{n} symbols: {entries} entries");
            largest_difference = largest_difference.max(entries - n);
        }
        assert_eq!(largest_difference, max_entries(0));
        // The function `build_table` gives the size that this test calculated.
        let mut table = Vec::new();
        for n in [26, 256, 258, 272, 520, 704] {
            let mut histogram = Vec::new();
            let (mut len, mut left, mut symbols) = (1, 2, n);
            loop {
                let used = choice[len][left * W + symbols] as usize;
                histogram.push(used);
                if used == left {
                    break;
                }
                left = 2 * (left - used);
                symbols -= used;
                len += 1;
            }
            let entries = ROOT_SIZE + best[1][2 * W + n] as usize;
            println!("{n} symbols: {entries} entries, histogram {histogram:?}");
            table.clear();
            build_table(&lengths_of(&histogram), &mut table);
            assert_eq!(table.len(), entries);
        }
    }

    /// The codes with the largest tables that the test `largest_tables` found.
    #[test]
    fn tables_of_the_worst_codes() {
        let worst: [(usize, [usize; MAX_LEN]); 3] = [
            (256, [1, 0, 0, 0, 0, 1, 0, 0, 247, 1, 1, 1, 1, 1, 2]),
            (520, [0, 0, 0, 0, 0, 0, 0, 0, 509, 5, 1, 1, 1, 1, 2]),
            (704, [0, 0, 0, 0, 0, 0, 0, 0, 325, 373, 1, 1, 1, 1, 2]),
        ];
        for (alphabet, histogram) in worst {
            let mut table = Vec::new();
            build_table(&lengths_of(&histogram), &mut table);
            assert_eq!(histogram.iter().sum::<usize>(), alphabet);
            assert!(table.len() <= max_entries(alphabet));
            assert!(table.len() >= max_entries(alphabet) - 2, "{alphabet}: {}", table.len());
        }
    }

    #[test]
    fn transform_examples() {
        let apply = |word: &[u8], transform| {
            let mut out = Vec::new();
            apply_transform(&mut out, word, transform, 64, 64).unwrap();
            out
        };
        assert_eq!(apply(b"time", 0), b"time");
        assert_eq!(apply(b"time", 9), b"Time");
        assert_eq!(apply(b"time", 44), b"TIME");
        assert_eq!(apply(b"time", 73), b" the time of the ");
        assert_eq!(apply(b"time", 34), b"");
        assert_eq!(apply(b"time", 64), b"");
        assert_eq!(apply(b"time", 49), b"timing ");
        // The simple model of UTF-8: a character of two bytes changes its second byte.
        assert_eq!(apply("éa".as_bytes(), 44), [0xC3, 0x89, b'A']);
        // The last character has less bytes than its first byte states.
        assert_eq!(apply(&[b'a', 0xE4], 44), [b'A', 0xE4]);
    }
}
