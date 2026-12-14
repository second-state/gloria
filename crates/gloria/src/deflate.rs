//! DEFLATE (RFC 1951) with the containers of zlib (RFC 1950) and gzip (RFC 1952): a compressor and a
//! decompressor for data that arrives in parts.
//!
//! `CompressionStream`, `DecompressionStream`, and the PNG writer of a canvas use this module.
//!
//! The compressor finds matches with hash chains and one step of lazy evaluation (the method of zlib). It
//! writes each block in the smallest of the three forms: stored, fixed codes, or dynamic codes.
//!
//! The input of the decompressor is not trusted. The decompressor does not panic, and it does not recurse.
//! Its memory is the window of 32 KiB, the tables of two prefix codes, and the input that the caller gave and
//! that it did not read yet. The caller gives a limit for the output and for the input of one call, so the
//! work of one call has a limit also.

/// The container of a DEFLATE stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// No container (`deflate-raw`).
    Raw,
    /// The container of zlib with an Adler-32 checksum (`deflate`).
    Zlib,
    /// The container of gzip with a CRC-32 checksum (`gzip`).
    Gzip,
}

// ---- Checksums ----

/// The tables of the CRC-32 for eight bytes in one step: the table `k` is for a byte that `k` bytes follow.
const CRC_TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut k = 0;
        while k < 8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            k += 1;
        }
        tables[0][i] = crc;
        i += 1;
    }
    let mut t = 1;
    while t < 8 {
        let mut i = 0;
        while i < 256 {
            let before = tables[t - 1][i];
            tables[t][i] = (before >> 8) ^ tables[0][(before & 0xFF) as usize];
            i += 1;
        }
        t += 1;
    }
    tables
};

/// The CRC-32 of `data` after the bytes that gave `crc`. The CRC-32 of no bytes is 0.
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let t = &CRC_TABLES;
    let mut crc = !crc;
    let (groups, rest) = data.as_chunks::<8>();
    for g in groups {
        let low = crc ^ u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        crc = t[7][(low & 0xFF) as usize] ^ t[6][(low >> 8 & 0xFF) as usize] ^ t[5][(low >> 16 & 0xFF) as usize] ^ t[4][(low >> 24) as usize]
            ^ t[3][usize::from(g[4])] ^ t[2][usize::from(g[5])] ^ t[1][usize::from(g[6])] ^ t[0][usize::from(g[7])];
    }
    for &byte in rest {
        crc = t[0][((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// The CRC-32 of `data` (the polynomial of gzip and PNG).
pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

/// The Adler-32 of `data` after the bytes that gave `adler`. The Adler-32 of no bytes is 1.
pub fn adler32_update(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xFFFF, adler >> 16);
    // 5552 is the largest number of bytes for which the sums stay below 2^32.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

/// The checksum of the data of one stream, for its container.
#[derive(Clone, Copy)]
struct Check {
    format: Format,
    value: u32,
    /// The number of bytes, modulo 2^32 (the `ISIZE` field of gzip).
    size: u32,
}

impl Check {
    fn new(format: Format) -> Check {
        Check { format, value: if format == Format::Zlib { 1 } else { 0 }, size: 0 }
    }

    fn update(&mut self, data: &[u8]) {
        match self.format {
            Format::Raw => {}
            Format::Zlib => self.value = adler32_update(self.value, data),
            Format::Gzip => self.value = crc32_update(self.value, data),
        }
        self.size = self.size.wrapping_add(data.len() as u32);
    }
}

// ---- The tables of RFC 1951, section 3.2.5 ----

const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
/// The order of the lengths of the code length code in the header of a dynamic block.
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

const WINDOW: usize = 32768;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;

/// For each match length minus 3: the index of its length code.
const LENGTH_CODE: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut code = 0;
    while code < 29 {
        let mut k = 0;
        while k < (1usize << LENGTH_EXTRA[code]) && LENGTH_BASE[code] as usize - 3 + k < 256 {
            table[LENGTH_BASE[code] as usize - 3 + k] = code as u8;
            k += 1;
        }
        code += 1;
    }
    table
};

/// The distance codes: for a distance `d` of at most 256 the entry `d - 1`, and for a longer distance the entry
/// `256 + ((d - 1) >> 7)`.
const DIST_CODE: [u8; 512] = {
    let mut table = [0u8; 512];
    let mut code = 0;
    while code < 30 {
        let mut d = DIST_BASE[code] as usize;
        let end = d + (1usize << DIST_EXTRA[code]);
        while d < end {
            if d <= 256 {
                table[d - 1] = code as u8;
            } else {
                table[256 + ((d - 1) >> 7)] = code as u8;
            }
            // A code of a long distance has a multiple of 128 distances: one entry for each 128.
            d += if d <= 256 { 1 } else { 128 };
        }
        code += 1;
    }
    table
};

fn dist_code(distance: usize) -> usize {
    usize::from(if distance <= 256 { DIST_CODE[distance - 1] } else { DIST_CODE[256 + ((distance - 1) >> 7)] })
}

/// The length of the fixed code of a literal or of a length symbol.
fn fixed_length(symbol: usize) -> u8 {
    match symbol {
        0..=143 => 8,
        144..=255 => 9,
        256..=279 => 7,
        _ => 8,
    }
}

// ---- The compressor ----

/// The matcher needs this number of bytes after the position, or the end of the data.
const MIN_LOOKAHEAD: usize = MAX_MATCH + MIN_MATCH + 1;
const MAX_DIST: usize = WINDOW - MIN_LOOKAHEAD;
const HASH_BITS: u32 = 15;
/// The size of the buffer of the compressor: the window, and the bytes of the block that it did not write yet.
const BUFFER: usize = 8 * WINDOW;
/// A block ends when it has this number of symbols.
const BLOCK_SYMBOLS: usize = 16384;
/// The effort of the search (the numbers of level 6 of zlib). The search follows at most `MAX_CHAIN` older
/// places. It stops at a match of `NICE_LENGTH`. A match of `GOOD_LENGTH` makes the next search four times
/// shorter. After a match of `MAX_LAZY`, the compressor does not try the next position.
const MAX_CHAIN: usize = 128;
const NICE_LENGTH: usize = 128;
const GOOD_LENGTH: usize = 8;
const MAX_LAZY: usize = 16;
/// A match of the minimum length is not used if its distance is longer than this.
const TOO_FAR: usize = 4096;

struct BitWriter {
    hold: u64,
    count: u32,
}

impl BitWriter {
    /// Writes `count` bits (at most 32), the lowest bit first.
    #[inline]
    fn put(&mut self, out: &mut Vec<u8>, value: u32, count: u32) {
        self.hold |= u64::from(value) << self.count;
        self.count += count;
        if self.count >= 32 {
            out.extend_from_slice(&(self.hold as u32).to_le_bytes());
            self.hold >>= 32;
            self.count -= 32;
        }
    }

    /// Fills the last byte with zero bits.
    fn align(&mut self, out: &mut Vec<u8>) {
        while self.count > 0 {
            out.push(self.hold as u8);
            self.hold >>= 8;
            self.count = self.count.saturating_sub(8);
        }
        self.hold = 0;
    }
}

/// The lengths of an optimal prefix code for the frequencies, with a limit for the length. A symbol with the
/// frequency 0 gets the length 0. The code is complete: if fewer than two symbols occur, a symbol that does not
/// occur gets a code also (old decoders need this).
fn code_lengths(freq: &[u32], limit: usize, lengths: &mut [u8]) {
    let n = freq.len();
    lengths[..n].fill(0);
    // The symbols that occur, in the order of their frequencies.
    let mut used: Vec<(u32, u16)> = (0..n).filter(|s| freq[*s] != 0).map(|s| (freq[s], s as u16)).collect();
    let mut extra = 0u16;
    while used.len() < 2 {
        if !used.iter().any(|u| u.1 == extra) {
            used.push((1, extra));
        }
        extra += 1;
    }
    used.sort_unstable();
    let count = used.len();
    // The tree of Huffman. The nodes 0 to `count - 1` are the symbols, and the others are their parents in the
    // order in which the algorithm makes them. Thus the weights of the parents do not decrease.
    let mut weight: Vec<u64> = used.iter().map(|u| u64::from(u.0)).collect();
    let mut parent = vec![0usize; 2 * count - 1];
    let (mut leaf, mut inner) = (0, count);
    for node in count..2 * count - 1 {
        let mut sum = 0;
        for _ in 0..2 {
            let take_leaf = leaf < count && (inner >= node || weight[leaf] <= weight[inner]);
            let from = if take_leaf { &mut leaf } else { &mut inner };
            sum += weight[*from];
            parent[*from] = node;
            *from += 1;
        }
        weight.push(sum);
    }
    // The depth of each node, from the root. Then the number of symbols for each depth.
    let mut depth = vec![0usize; 2 * count - 1];
    for node in (0..2 * count - 2).rev() {
        depth[node] = depth[parent[node]] + 1;
    }
    let mut counts = vec![0usize; limit + 1];
    for d in &depth[..count] {
        counts[(*d).min(limit)] += 1;
    }
    // The symbols that were deeper than the limit make the code too large. Move symbols to longer codes until the
    // sum of Kraft is 1 again.
    let mut total: usize = (1..=limit).map(|l| counts[l] << (limit - l)).sum();
    while total > 1 << limit {
        counts[limit] -= 1;
        for l in (1..limit).rev() {
            if counts[l] != 0 {
                counts[l] -= 1;
                counts[l + 1] += 2;
                break;
            }
        }
        total -= 1;
    }
    // The symbols with the smallest frequencies get the longest codes.
    let mut next = 0;
    for l in (1..=limit).rev() {
        for u in &used[next..next + counts[l]] {
            lengths[usize::from(u.1)] = l as u8;
        }
        next += counts[l];
    }
}

/// The canonical codes for the lengths (RFC 1951, section 3.2.2), with the bits in the order of the stream.
fn canonical_codes(lengths: &[u8], codes: &mut [u16]) {
    let mut counts = [0u16; 16];
    for l in lengths {
        counts[usize::from(*l)] += 1;
    }
    counts[0] = 0;
    let mut next = [0u16; 16];
    let mut code = 0u16;
    for l in 1..16 {
        code = (code + counts[l - 1]) << 1;
        next[l] = code;
    }
    for (s, l) in lengths.iter().enumerate() {
        let l = usize::from(*l);
        if l != 0 {
            codes[s] = next[l].reverse_bits() >> (16 - l);
            next[l] += 1;
        }
    }
}

/// A compressor for data that arrives in parts.
///
/// The memory is constant: 256 KiB for the buffer, 256 KiB for the hash chains, and the symbols of one block.
pub struct Compressor {
    format: Format,
    bits: BitWriter,
    check: Check,
    started: bool,
    finished: bool,
    /// The last bytes of the data: the window before `pos`, and the bytes that the matcher did not read yet.
    buf: Vec<u8>,
    /// The position in the data of `buf[0]`, modulo 2^32.
    base: u32,
    /// The index in `buf` of the next byte for the matcher.
    pos: usize,
    /// The index in `buf` of the first byte of the block that is not written.
    block_start: usize,
    /// For each hash: the last position with it. For each position modulo the window: the position before it
    /// with the same hash. An entry can be old or not set: the search compares the bytes at each place.
    head: Vec<u32>,
    prev: Vec<u32>,
    /// The symbols of the block: a literal (`dists` has 0), or a length minus 3 and a distance.
    lits: Vec<u8>,
    dists: Vec<u16>,
    /// The match at the position before `pos`, while the compressor examines `pos` (lazy evaluation).
    prev_length: usize,
    prev_distance: usize,
    /// True if the byte before `pos` has no symbol yet.
    pending: bool,
}

impl Compressor {
    pub fn new(format: Format) -> Compressor {
        Compressor {
            format,
            bits: BitWriter { hold: 0, count: 0 },
            check: Check::new(format),
            started: false,
            finished: false,
            buf: Vec::with_capacity(BUFFER),
            base: 0,
            pos: 0,
            block_start: 0,
            // A position that is far from the start: an entry that is not set gives a distance that is not valid.
            head: vec![0x8000_0000; 1 << HASH_BITS],
            prev: vec![0x8000_0000; WINDOW],
            lits: Vec::with_capacity(BLOCK_SYMBOLS),
            dists: Vec::with_capacity(BLOCK_SYMBOLS),
            prev_length: 0,
            prev_distance: 0,
            pending: false,
        }
    }

    /// Compresses the next part of the data. The function appends the bytes that are complete to `out`.
    /// It does nothing after `finish`.
    pub fn write(&mut self, mut data: &[u8], out: &mut Vec<u8>) {
        if self.finished {
            return;
        }
        self.start(out);
        self.check.update(data);
        while !data.is_empty() {
            if self.buf.len() == BUFFER {
                self.slide(out);
            }
            let take = data.len().min(BUFFER - self.buf.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            self.run(false, out);
        }
    }

    /// Ends the stream: appends the last block and the end of the container to `out`.
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        if self.finished {
            return;
        }
        self.start(out);
        self.run(true, out);
        self.block(true, out);
        self.bits.align(out);
        match self.format {
            Format::Raw => {}
            Format::Zlib => out.extend_from_slice(&self.check.value.to_be_bytes()),
            Format::Gzip => {
                out.extend_from_slice(&self.check.value.to_le_bytes());
                out.extend_from_slice(&self.check.size.to_le_bytes());
            }
        }
        self.finished = true;
        self.buf = Vec::new();
    }

    fn start(&mut self, out: &mut Vec<u8>) {
        if self.started {
            return;
        }
        self.started = true;
        match self.format {
            Format::Raw => {}
            // A window of 32 KiB, and the default level.
            Format::Zlib => out.extend_from_slice(&[0x78, 0x9C]),
            // DEFLATE, no flags, no time, and an operating system that is not known.
            Format::Gzip => out.extend_from_slice(&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF]),
        }
    }

    /// Makes room in the buffer: keeps the window before `pos` and the bytes after it.
    fn slide(&mut self, out: &mut Vec<u8>) {
        let cut = self.pos.saturating_sub(WINDOW);
        if self.block_start < cut {
            self.block(false, out);
        }
        let cut = cut.min(self.block_start);
        self.buf.copy_within(cut.., 0);
        self.buf.truncate(self.buf.len() - cut);
        self.pos -= cut;
        self.block_start -= cut;
        self.base = self.base.wrapping_add(cut as u32);
    }

    #[inline]
    fn hash(&self, at: usize) -> usize {
        let b = &self.buf[at..at + 3];
        ((u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16).wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    /// Records the position `at` for its hash. The result is the position before it with the same hash.
    #[inline]
    fn insert(&mut self, at: usize) -> u32 {
        let h = self.hash(at);
        let position = self.base.wrapping_add(at as u32);
        let before = self.head[h];
        self.prev[position as usize & (WINDOW - 1)] = before;
        self.head[h] = position;
        before
    }

    /// The longest match for the bytes at `pos` that is longer than `floor`: its length and its distance, or
    /// zeros. `candidate` is the first older position.
    fn longest(&self, mut candidate: u32, limit: usize, floor: usize) -> (usize, usize) {
        let (buf, pos) = (&self.buf, self.pos);
        let position = self.base.wrapping_add(pos as u32);
        let (mut best, mut best_distance) = (floor, 0);
        let mut chain = if floor >= GOOD_LENGTH { MAX_CHAIN / 4 } else { MAX_CHAIN };
        let nice = NICE_LENGTH.min(limit);
        let mut last = 0;
        while best < limit {
            let distance = position.wrapping_sub(candidate) as usize;
            // The chain goes to older positions only. An entry that does not do so is old.
            if distance <= last || distance > MAX_DIST || distance > pos {
                break;
            }
            last = distance;
            let from = pos - distance;
            if buf[from + best] == buf[pos + best] && buf[from] == buf[pos] {
                let (a, b) = (&buf[from..from + limit], &buf[pos..pos + limit]);
                let mut length = 0;
                while length + 8 <= limit {
                    let x = u64::from_le_bytes(a[length..length + 8].try_into().unwrap_or_default()) ^ u64::from_le_bytes(b[length..length + 8].try_into().unwrap_or_default());
                    if x != 0 {
                        length += (x.trailing_zeros() / 8) as usize;
                        break;
                    }
                    length += 8;
                }
                if length + 8 > limit {
                    while length < limit && a[length] == b[length] {
                        length += 1;
                    }
                }
                if length > best {
                    (best, best_distance) = (length, distance);
                    if length >= nice {
                        break;
                    }
                }
            }
            chain -= 1;
            if chain == 0 {
                break;
            }
            candidate = self.prev[candidate as usize & (WINDOW - 1)];
        }
        if best_distance == 0 {
            (0, 0)
        } else {
            (best, best_distance)
        }
    }

    fn symbol(&mut self, literal_or_length: u8, distance: usize, out: &mut Vec<u8>) {
        self.lits.push(literal_or_length);
        self.dists.push(distance as u16);
        if self.lits.len() == BLOCK_SYMBOLS {
            self.block(false, out);
        }
    }

    /// Makes symbols for the bytes of the buffer. Without `all`, the function stops when the matcher does not
    /// have enough bytes after the position.
    fn run(&mut self, all: bool, out: &mut Vec<u8>) {
        loop {
            let left = self.buf.len() - self.pos;
            if left == 0 || (left < MIN_LOOKAHEAD && !all) {
                break;
            }
            let (mut length, mut distance) = (0, 0);
            if left >= MIN_MATCH {
                let candidate = self.insert(self.pos);
                if self.prev_length < MAX_LAZY {
                    (length, distance) = self.longest(candidate, left.min(MAX_MATCH), self.prev_length.max(MIN_MATCH - 1));
                    if length == MIN_MATCH && distance > TOO_FAR {
                        length = 0;
                    }
                }
            }
            if self.prev_length >= MIN_MATCH && length <= self.prev_length {
                // The match at the position before this one is the better one.
                let (l, d) = (self.prev_length, self.prev_distance);
                // The match starts one byte before `pos`. Record the other positions of the match.
                let end = self.pos + l - 1;
                for at in self.pos + 1..end {
                    if at + MIN_MATCH <= self.buf.len() {
                        self.insert(at);
                    }
                }
                self.pos = end;
                self.prev_length = 0;
                self.pending = false;
                self.symbol((l - MIN_MATCH) as u8, d, out);
            } else {
                if self.pending {
                    // The byte before `pos` is a literal. If its symbol ends the block, the block ends at `pos`.
                    let byte = self.buf[self.pos - 1];
                    self.pending = false;
                    self.symbol(byte, 0, out);
                }
                self.pending = true;
                (self.prev_length, self.prev_distance) = (length, distance);
                self.pos += 1;
            }
        }
        if all && self.pending {
            let byte = self.buf[self.pos - 1];
            self.pending = false;
            self.symbol(byte, 0, out);
            self.prev_length = 0;
        }
    }

    /// Writes the symbols as one block. The bytes of the block are `buf[block_start..pos]`.
    fn block(&mut self, last: bool, out: &mut Vec<u8>) {
        let end = self.pos - usize::from(self.pending);
        let raw = self.block_start..end;
        self.block_start = end;
        let mut lit_freq = [0u32; 286];
        let mut dist_freq = [0u32; 30];
        // The extra bits of the lengths and of the distances.
        let mut extra = 0u64;
        for (l, d) in self.lits.iter().zip(&self.dists) {
            if *d == 0 {
                lit_freq[usize::from(*l)] += 1;
            } else {
                let lc = usize::from(LENGTH_CODE[usize::from(*l)]);
                let dc = dist_code(usize::from(*d));
                lit_freq[257 + lc] += 1;
                dist_freq[dc] += 1;
                extra += u64::from(LENGTH_EXTRA[lc]) + u64::from(DIST_EXTRA[dc]);
            }
        }
        lit_freq[256] = 1;
        let mut lit_len = [0u8; 286];
        let mut dist_len = [0u8; 30];
        code_lengths(&lit_freq, 15, &mut lit_len);
        code_lengths(&dist_freq, 15, &mut dist_len);
        let lit_count = (257..=286).rev().find(|n| lit_len[n - 1] != 0).unwrap_or(257);
        let dist_count = (1..=30).rev().find(|n| dist_len[n - 1] != 0).unwrap_or(1);

        // The lengths of the two codes with the run symbols 16, 17, and 18: the symbol and the value of its
        // extra bits.
        let mut all = [0u8; 316];
        all[..lit_count].copy_from_slice(&lit_len[..lit_count]);
        all[lit_count..lit_count + dist_count].copy_from_slice(&dist_len[..dist_count]);
        let all = &all[..lit_count + dist_count];
        let mut runs: Vec<(u8, u8)> = Vec::with_capacity(all.len());
        let mut i = 0;
        while i < all.len() {
            let value = all[i];
            let mut run = all[i..].iter().take_while(|l| **l == value).count();
            i += run;
            if value == 0 {
                while run >= 11 {
                    let n = run.min(138);
                    runs.push((18, (n - 11) as u8));
                    run -= n;
                }
                if run >= 3 {
                    runs.push((17, (run - 3) as u8));
                    run = 0;
                }
            } else if run >= 4 {
                runs.push((value, 0));
                run -= 1;
                while run >= 3 {
                    let n = run.min(6);
                    runs.push((16, (n - 3) as u8));
                    run -= n;
                }
            }
            for _ in 0..run {
                runs.push((value, 0));
            }
        }
        let mut cl_freq = [0u32; 19];
        for r in &runs {
            cl_freq[usize::from(r.0)] += 1;
        }
        let mut cl_len = [0u8; 19];
        code_lengths(&cl_freq, 7, &mut cl_len);
        let cl_count = (4..=19).rev().find(|n| cl_len[ORDER[n - 1]] != 0).unwrap_or(4);

        // The size of the block in each form, in bits.
        let cost = |lit: &dyn Fn(usize) -> u8, dist: &dyn Fn(usize) -> u8| -> u64 {
            let l: u64 = lit_freq.iter().enumerate().map(|(s, f)| u64::from(*f) * u64::from(lit(s))).sum();
            let d: u64 = dist_freq.iter().enumerate().map(|(s, f)| u64::from(*f) * u64::from(dist(s))).sum();
            3 + l + d + extra
        };
        let fixed_bits = cost(&fixed_length, &|_| 5);
        let header: u64 = 14 + 3 * cl_count as u64 + runs.iter().map(|r| u64::from(cl_len[usize::from(r.0)]) + [2u64, 3, 7].get(usize::from(r.0).wrapping_sub(16)).copied().unwrap_or(0)).sum::<u64>();
        let dynamic_bits = header + cost(&|s| lit_len[s], &|s| dist_len[s]);
        // A stored block has at most 65535 bytes, and it starts at a byte.
        let stored_bits = (raw.len() as u64) * 8 + (raw.len().div_ceil(65535).max(1) as u64) * 42;

        if stored_bits < fixed_bits.min(dynamic_bits) {
            // The block has bytes: an empty block is smaller with the fixed codes.
            let count = raw.len().div_ceil(65535);
            for (i, part) in raw.clone().step_by(65535).enumerate() {
                let end = (part + 65535).min(raw.end);
                self.bits.put(out, u32::from(last && i + 1 == count), 3);
                self.bits.align(out);
                out.extend_from_slice(&((end - part) as u16).to_le_bytes());
                out.extend_from_slice(&(!((end - part) as u16)).to_le_bytes());
                out.extend_from_slice(&self.buf[part..end]);
            }
        } else {
            let mut lit_code = [0u16; 286];
            let mut dist_codes = [0u16; 30];
            if fixed_bits <= dynamic_bits {
                self.bits.put(out, u32::from(last) | 1 << 1, 3);
                for (s, l) in lit_len.iter_mut().enumerate() {
                    *l = fixed_length(s);
                }
                // The fixed code has 288 symbols: the codes of the first 286 are the same without the last two.
                let mut full = [0u8; 288];
                let mut full_codes = [0u16; 288];
                for (s, l) in full.iter_mut().enumerate() {
                    *l = fixed_length(s);
                }
                canonical_codes(&full, &mut full_codes);
                lit_code.copy_from_slice(&full_codes[..286]);
                dist_len = [5; 30];
                canonical_codes(&dist_len, &mut dist_codes);
            } else {
                self.bits.put(out, u32::from(last) | 2 << 1, 3);
                self.bits.put(out, (lit_count - 257) as u32, 5);
                self.bits.put(out, (dist_count - 1) as u32, 5);
                self.bits.put(out, (cl_count - 4) as u32, 4);
                for s in &ORDER[..cl_count] {
                    self.bits.put(out, u32::from(cl_len[*s]), 3);
                }
                let mut cl_code = [0u16; 19];
                canonical_codes(&cl_len, &mut cl_code);
                for (s, value) in &runs {
                    let s = usize::from(*s);
                    self.bits.put(out, u32::from(cl_code[s]), u32::from(cl_len[s]));
                    if s >= 16 {
                        self.bits.put(out, u32::from(*value), [2, 3, 7][s - 16]);
                    }
                }
                canonical_codes(&lit_len, &mut lit_code);
                canonical_codes(&dist_len, &mut dist_codes);
            }
            for (l, d) in self.lits.iter().zip(&self.dists) {
                if *d == 0 {
                    let s = usize::from(*l);
                    self.bits.put(out, u32::from(lit_code[s]), u32::from(lit_len[s]));
                } else {
                    let (length, distance) = (usize::from(*l) + MIN_MATCH, usize::from(*d));
                    let lc = usize::from(LENGTH_CODE[usize::from(*l)]);
                    self.bits.put(out, u32::from(lit_code[257 + lc]), u32::from(lit_len[257 + lc]));
                    self.bits.put(out, (length - usize::from(LENGTH_BASE[lc])) as u32, u32::from(LENGTH_EXTRA[lc]));
                    let dc = dist_code(distance);
                    self.bits.put(out, u32::from(dist_codes[dc]), u32::from(dist_len[dc]));
                    self.bits.put(out, (distance - usize::from(DIST_BASE[dc])) as u32, u32::from(DIST_EXTRA[dc]));
                }
            }
            self.bits.put(out, u32::from(lit_code[256]), u32::from(lit_len[256]));
        }
        self.lits.clear();
        self.dists.clear();
    }
}

/// Compresses data that is complete.
pub fn compress(format: Format, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut c = Compressor::new(format);
    c.write(data, &mut out);
    c.finish(&mut out);
    out
}

// ---- The decompressor ----

/// Why a stream is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// Why a step of the decompressor stops.
enum Stop {
    /// The input that the decompressor has does not contain the full step.
    Input,
    Bad(&'static str),
}

fn bad<T>(what: &'static str) -> Result<T, Stop> {
    Err(Stop::Bad(what))
}

/// The number of bits of the table for short codes.
const FAST_BITS: u32 = 10;

/// A prefix code for the decoder: a table for the codes of at most `FAST_BITS` bits, and for the longer codes
/// the count of each length and the symbols in the order of their codes.
struct Prefix {
    /// For each value of the next bits: the length of the code in the bits above the bit 9, and the symbol.
    /// 0: the code is longer than the table.
    fast: [u16; 1 << FAST_BITS],
    counts: [u16; 16],
    symbols: [u16; 288],
}

impl Prefix {
    fn new() -> Prefix {
        Prefix { fast: [0; 1 << FAST_BITS], counts: [0; 16], symbols: [0; 288] }
    }

    /// Makes the code for the lengths. An error: the lengths are not the lengths of a prefix code, or the code
    /// is not complete. Without `complete`, a code with one symbol of one bit and a code with no symbol are
    /// permitted (zlib permits them for the two codes of a block).
    fn build(&mut self, lengths: &[u8], complete: bool) -> Result<(), Stop> {
        self.counts = [0; 16];
        for l in lengths {
            self.counts[usize::from(*l)] += 1;
        }
        self.counts[0] = 0;
        let total: u32 = self.counts.iter().map(|c| u32::from(*c)).sum();
        let mut left = 1i32;
        for &count in &self.counts[1..16] {
            left = (left << 1) - i32::from(count);
            if left < 0 {
                return bad("a prefix code has too many codes");
            }
        }
        if left > 0 && (complete || !(total == 0 || (total == 1 && self.counts[1] == 1))) {
            return bad("a prefix code is not complete");
        }
        // The first index in `symbols` and the first code of each length.
        let mut offsets = [0u16; 16];
        let mut first = [0u16; 16];
        let mut code = 0u16;
        for l in 1..16 {
            offsets[l] = offsets[l - 1] + self.counts[l - 1];
            code = (code + self.counts[l - 1]) << 1;
            first[l] = code;
        }
        self.fast.fill(0);
        for (s, l) in lengths.iter().enumerate() {
            let l = usize::from(*l);
            if l == 0 {
                continue;
            }
            self.symbols[usize::from(offsets[l])] = s as u16;
            offsets[l] += 1;
            if l <= FAST_BITS as usize {
                let entry = (l as u16) << 9 | s as u16;
                let mut at = usize::from(first[l].reverse_bits() >> (16 - l));
                while at < 1 << FAST_BITS {
                    self.fast[at] = entry;
                    at += 1 << l;
                }
            }
            first[l] += 1;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// The header of zlib.
    Zlib,
    /// The first ten bytes of the header of gzip.
    Gzip,
    /// The fields of the header of gzip that its flags select.
    GzipExtraLength,
    GzipExtra(u16),
    GzipName,
    GzipComment,
    GzipHeaderCheck,
    /// The header of a block.
    Block,
    /// The bytes of a stored block: the number of bytes that are left.
    Stored(u16),
    /// The symbols of a block with prefix codes.
    Codes,
    /// The checksum after the last block.
    Trailer,
    Done,
    Failed(&'static str),
}

/// What `Decompressor::pull` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    /// The call reached a limit. Call again.
    More,
    /// The decompressor read all its input, or the stream is at its end. Give more input, or call `finish`.
    Input,
}

/// A decompressor for data that arrives in parts.
pub struct Decompressor {
    format: Format,
    state: State,
    /// The input that is not read, from `at`.
    input: Vec<u8>,
    at: usize,
    hold: u64,
    count: u32,
    /// The last output: at most the window between two calls.
    window: Vec<u8>,
    /// The index in `window` of the first byte that the checksum does not have.
    checked: usize,
    check: Check,
    last_block: bool,
    lit: Box<Prefix>,
    dist: Box<Prefix>,
    /// The flags of the header of gzip, and the CRC-32 of the header.
    flags: u8,
    header_check: u32,
}

impl Decompressor {
    pub fn new(format: Format) -> Decompressor {
        Decompressor {
            format,
            state: match format {
                Format::Raw => State::Block,
                Format::Zlib => State::Zlib,
                Format::Gzip => State::Gzip,
            },
            input: Vec::new(),
            at: 0,
            hold: 0,
            count: 0,
            window: Vec::new(),
            checked: 0,
            check: Check::new(format),
            last_block: false,
            lit: Box::new(Prefix::new()),
            dist: Box::new(Prefix::new()),
            flags: 0,
            header_check: 0,
        }
    }

    /// Gives the next part of the stream. The decompressor keeps a copy until `pull` read it.
    pub fn push(&mut self, data: &[u8]) {
        self.input.drain(..self.at);
        self.at = 0;
        self.input.extend_from_slice(data);
    }

    /// The number of bytes of the input that `pull` did not read.
    pub fn unread(&self) -> usize {
        self.input.len() - self.at
    }

    /// True if the stream is at its end and the checksum was correct.
    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// Ends the stream. An error: the stream was not valid, or it is not complete.
    pub fn finish(&self) -> Result<(), Error> {
        match self.state {
            State::Done => Ok(()),
            State::Failed(what) => Err(Error(what)),
            _ => Err(Error("the compressed data ends before the end of the stream")),
        }
    }

    /// Decompresses input and appends the result to `out`. The call stops after approximately `max_out` bytes
    /// of output (at most 258 more) or `max_in` bytes of input (at most 600 more). An error: the stream is not
    /// valid, the checksum is wrong, or data follows the end of the stream. `out` then has the output before
    /// the error. Each later call gives the same error.
    pub fn pull(&mut self, out: &mut Vec<u8>, max_out: usize, max_in: usize) -> Result<Pull, Error> {
        if let State::Failed(what) = self.state {
            return Err(Error(what));
        }
        let start = self.window.len();
        let out_limit = start.saturating_add(max_out);
        let in_limit = self.at.saturating_add(max_in);
        self.window.reserve(max_out.min(1 << 16) + MAX_MATCH);
        let result = loop {
            if self.window.len() >= out_limit || self.at >= in_limit {
                break Ok(Pull::More);
            }
            let save = (self.hold, self.count, self.at);
            match self.step(out_limit, in_limit) {
                Ok(()) => {}
                Err(Stop::Input) => {
                    (self.hold, self.count, self.at) = save;
                    break Ok(Pull::Input);
                }
                Err(Stop::Bad(what)) => {
                    self.state = State::Failed(what);
                    break Err(Error(what));
                }
            }
        };
        self.sum();
        out.extend_from_slice(&self.window[start..]);
        if self.window.len() > WINDOW {
            let cut = self.window.len() - WINDOW;
            self.window.copy_within(cut.., 0);
            self.window.truncate(WINDOW);
        }
        self.checked = self.window.len();
        if self.at == self.input.len() {
            self.input.clear();
            self.at = 0;
        }
        result
    }

    /// Adds the new output to the checksum.
    fn sum(&mut self) {
        self.check.update(&self.window[self.checked..]);
        self.checked = self.window.len();
    }

    #[inline]
    fn fill(&mut self) {
        if let Some(bytes) = self.input.get(self.at..self.at + 8) {
            // The bits above `count` are bits of the bytes from `at`: a later call writes the same bits again.
            self.hold |= u64::from_le_bytes(bytes.try_into().unwrap_or_default()) << self.count;
            let n = (63 - self.count) >> 3;
            self.at += n as usize;
            self.count += n * 8;
        } else {
            while self.count <= 56 && self.at < self.input.len() {
                self.hold |= u64::from(self.input[self.at]) << self.count;
                self.at += 1;
                self.count += 8;
            }
        }
    }

    /// Reads `n` bits (at most 32).
    #[inline]
    fn bits(&mut self, n: u32) -> Result<u32, Stop> {
        if self.count < n {
            self.fill();
            if self.count < n {
                return Err(Stop::Input);
            }
        }
        let value = (self.hold & ((1u64 << n) - 1)) as u32;
        self.hold >>= n;
        self.count -= n;
        Ok(value)
    }

    /// Reads one symbol of a prefix code.
    #[inline]
    fn symbol(&mut self, lit: bool) -> Result<usize, Stop> {
        if self.count < 15 {
            self.fill();
        }
        let code = if lit { &self.lit } else { &self.dist };
        let entry = code.fast[(self.hold & ((1 << FAST_BITS) - 1)) as usize];
        let (length, symbol) = if entry != 0 {
            (u32::from(entry >> 9), usize::from(entry & 0x1FF))
        } else {
            // The bits of a code come with the highest bit first.
            let (mut value, mut first, mut index) = (0i32, 0i32, 0i32);
            let mut found = None;
            for length in 1..16u32 {
                value |= (self.hold >> (length - 1) & 1) as i32;
                let count = i32::from(code.counts[length as usize]);
                if value - count < first {
                    found = Some((length, usize::from(code.symbols[(index + value - first) as usize])));
                    break;
                }
                index += count;
                first = (first + count) << 1;
                value <<= 1;
            }
            match found {
                Some(f) => f,
                None if self.count < 15 => return Err(Stop::Input),
                None => return bad("the bits are not a code of the prefix code"),
            }
        };
        if length > self.count {
            return Err(Stop::Input);
        }
        self.hold >>= length;
        self.count -= length;
        Ok(symbol)
    }

    /// Reads one byte of the header of gzip.
    fn header_byte(&mut self, bytes: &mut Vec<u8>) -> Result<u8, Stop> {
        let b = self.bits(8)? as u8;
        bytes.push(b);
        Ok(b)
    }

    /// The state after one field of the header of gzip.
    fn gzip_next(&mut self, after: u8) -> State {
        // The fields in their order: the extra field, the name, the comment, and the CRC of the header.
        for (order, flag, state) in [(1, 4, State::GzipExtraLength), (2, 8, State::GzipName), (3, 16, State::GzipComment), (4, 2, State::GzipHeaderCheck)] {
            if order > after && self.flags & flag != 0 {
                return state;
            }
        }
        State::Block
    }

    /// Does one step. The step is complete, or it returns `Stop::Input` and the caller puts the bits back.
    /// A step changes the state only after its last read.
    fn step(&mut self, out_limit: usize, in_limit: usize) -> Result<(), Stop> {
        match self.state {
            State::Zlib => {
                let (cmf, flg) = (self.bits(8)?, self.bits(8)?);
                if cmf & 15 != 8 || cmf >> 4 > 7 {
                    return bad("the header of zlib does not have the method DEFLATE with a window of at most 32 KiB");
                }
                if (cmf << 8 | flg) % 31 != 0 {
                    return bad("the check bits of the header of zlib are wrong");
                }
                if flg & 0x20 != 0 {
                    return bad("the stream needs a preset dictionary");
                }
                self.state = State::Block;
            }
            State::Gzip => {
                let mut bytes = Vec::with_capacity(10);
                for _ in 0..10 {
                    self.header_byte(&mut bytes)?;
                }
                if bytes[0] != 0x1F || bytes[1] != 0x8B {
                    return bad("the data does not start with the magic number of gzip");
                }
                if bytes[2] != 8 {
                    return bad("the method of the gzip data is not DEFLATE");
                }
                if bytes[3] & 0xE0 != 0 {
                    return bad("the header of gzip has flags that are reserved");
                }
                self.flags = bytes[3];
                self.header_check = crc32(&bytes);
                self.state = self.gzip_next(0);
            }
            State::GzipExtraLength => {
                let mut bytes = Vec::with_capacity(2);
                let length = u16::from(self.header_byte(&mut bytes)?) | u16::from(self.header_byte(&mut bytes)?) << 8;
                self.header_check = crc32_update(self.header_check, &bytes);
                self.state = if length == 0 { self.gzip_next(1) } else { State::GzipExtra(length) };
            }
            State::GzipExtra(left) => {
                let b = self.bits(8)? as u8;
                self.header_check = crc32_update(self.header_check, &[b]);
                self.state = if left == 1 { self.gzip_next(1) } else { State::GzipExtra(left - 1) };
            }
            State::GzipName | State::GzipComment => {
                let b = self.bits(8)? as u8;
                self.header_check = crc32_update(self.header_check, &[b]);
                if b == 0 {
                    self.state = self.gzip_next(if self.state == State::GzipName { 2 } else { 3 });
                }
            }
            State::GzipHeaderCheck => {
                if self.bits(16)? != self.header_check & 0xFFFF {
                    return bad("the CRC of the header of gzip is wrong");
                }
                self.state = State::Block;
            }
            State::Block => {
                let last = self.bits(1)? == 1;
                let next = match self.bits(2)? {
                    0 => {
                        // The bits to the end of the byte have no meaning. The bit buffer has whole bytes of the
                        // input and the rest of one byte, so the count modulo 8 is the number of these bits.
                        self.bits(self.count % 8)?;
                        let (length, check) = (self.bits(16)?, self.bits(16)?);
                        if length != !check & 0xFFFF {
                            return bad("the length of a stored block and its complement are different");
                        }
                        State::Stored(length as u16)
                    }
                    1 => {
                        let mut lengths = [0u8; 288];
                        for (s, l) in lengths.iter_mut().enumerate() {
                            *l = fixed_length(s);
                        }
                        self.lit.build(&lengths, true)?;
                        // The fixed distance code has 32 codes. The last two are not valid distances.
                        self.dist.build(&[5; 32], true)?;
                        State::Codes
                    }
                    2 => {
                        self.dynamic()?;
                        State::Codes
                    }
                    _ => return bad("the type of a block is 3"),
                };
                self.last_block = last;
                self.state = next;
            }
            State::Stored(left) => {
                let mut left = usize::from(left);
                if left == 0 {
                    self.state = self.after_block();
                    return Ok(());
                }
                let before = left;
                // The bit buffer has whole bytes. Use them first.
                while left > 0 && self.count >= 8 {
                    self.window.push(self.hold as u8);
                    self.hold >>= 8;
                    self.count -= 8;
                    left -= 1;
                }
                if left > 0 {
                    // The buffer is empty now: the bits above `count` must go.
                    (self.hold, self.count) = (0, 0);
                    let take = left.min(self.input.len() - self.at).min(out_limit.saturating_sub(self.window.len()).max(1)).min(in_limit.saturating_sub(self.at).max(1));
                    self.window.extend_from_slice(&self.input[self.at..self.at + take]);
                    self.at += take;
                    left -= take;
                }
                if left == before {
                    return Err(Stop::Input);
                }
                self.state = State::Stored(left as u16);
            }
            State::Codes => return self.codes(out_limit, in_limit),
            State::Trailer => {
                self.bits(self.count % 8)?;
                match self.format {
                    Format::Raw => {}
                    Format::Zlib => {
                        let value = self.bits(16)?.swap_bytes() & 0xFFFF_0000 | self.bits(16)?.swap_bytes() >> 16;
                        self.sum();
                        if value != self.check.value {
                            return bad("the Adler-32 checksum of the data is wrong");
                        }
                    }
                    Format::Gzip => {
                        let (value, size) = (self.bits(32)?, self.bits(32)?);
                        self.sum();
                        if value != self.check.value {
                            return bad("the CRC-32 checksum of the data is wrong");
                        }
                        if size != self.check.size {
                            return bad("the length of the data in the gzip stream is wrong");
                        }
                    }
                }
                self.state = State::Done;
            }
            State::Done => {
                if self.count >= 8 || self.at < self.input.len() {
                    return bad("data follows the end of the compressed stream");
                }
                return Err(Stop::Input);
            }
            State::Failed(what) => return bad(what),
        }
        Ok(())
    }

    fn after_block(&self) -> State {
        if self.last_block {
            State::Trailer
        } else {
            State::Block
        }
    }

    /// Reads the two prefix codes of a dynamic block (RFC 1951, section 3.2.7).
    fn dynamic(&mut self) -> Result<(), Stop> {
        let lit_count = self.bits(5)? as usize + 257;
        let dist_count = self.bits(5)? as usize + 1;
        let cl_count = self.bits(4)? as usize + 4;
        if lit_count > 286 || dist_count > 30 {
            return bad("a dynamic block has too many length or distance codes");
        }
        let mut cl = [0u8; 19];
        for s in &ORDER[..cl_count] {
            cl[*s] = self.bits(3)? as u8;
        }
        // The code length code is in the place of the distance code until the lengths are read. If the input
        // ends before that, the step starts again: the codes of the block before this one are not necessary.
        self.dist.build(&cl, true)?;
        let mut lengths = [0u8; 316];
        let total = lit_count + dist_count;
        let mut i = 0;
        while i < total {
            let s = self.symbol(false)?;
            let (value, run) = match s {
                0..=15 => (s as u8, 1),
                16 => {
                    if i == 0 {
                        return bad("a dynamic block repeats a length before the first length");
                    }
                    (lengths[i - 1], 3 + self.bits(2)? as usize)
                }
                17 => (0, 3 + self.bits(3)? as usize),
                _ => (0, 11 + self.bits(7)? as usize),
            };
            if i + run > total {
                return bad("a dynamic block has more lengths than its codes");
            }
            lengths[i..i + run].fill(value);
            i += run;
        }
        if lengths[256] == 0 {
            return bad("a dynamic block has no code for the end of the block");
        }
        self.lit.build(&lengths[..lit_count], false)?;
        self.dist.build(&lengths[lit_count..total], false)
    }

    /// Decodes symbols until the end of the block, a limit, or the end of the input.
    fn codes(&mut self, out_limit: usize, in_limit: usize) -> Result<(), Stop> {
        let mut any = false;
        loop {
            if self.window.len() >= out_limit || self.at >= in_limit {
                return Ok(());
            }
            let save = (self.hold, self.count, self.at);
            let step = self.one();
            match step {
                Ok(true) => any = true,
                Ok(false) => {
                    self.state = self.after_block();
                    return Ok(());
                }
                // The caller puts the bits back to the place before the symbol that is not complete.
                Err(Stop::Input) if any => {
                    (self.hold, self.count, self.at) = save;
                    return Ok(());
                }
                Err(stop) => return Err(stop),
            }
        }
    }

    /// Decodes one literal or one match. False: the symbol was the end of the block.
    #[inline]
    fn one(&mut self) -> Result<bool, Stop> {
        let s = self.symbol(true)?;
        if s < 256 {
            self.window.push(s as u8);
            return Ok(true);
        }
        if s == 256 {
            return Ok(false);
        }
        if s > 285 {
            return bad("a length symbol is not valid");
        }
        let length = usize::from(LENGTH_BASE[s - 257]) + self.bits(u32::from(LENGTH_EXTRA[s - 257]))? as usize;
        let d = self.symbol(false)?;
        if d > 29 {
            return bad("a distance symbol is not valid");
        }
        let distance = usize::from(DIST_BASE[d]) + self.bits(u32::from(DIST_EXTRA[d]))? as usize;
        let end = self.window.len();
        if distance > end {
            return bad("a distance is longer than the data before it");
        }
        if distance >= length {
            self.window.extend_from_within(end - distance..end - distance + length);
        } else {
            for i in 0..length {
                let b = self.window[end - distance + i];
                self.window.push(b);
            }
        }
        Ok(true)
    }
}

/// Decompresses a stream that is complete. An error: the stream is not valid, or the output is longer than
/// `max_output`.
pub fn decompress(format: Format, data: &[u8], max_output: usize) -> Result<Vec<u8>, Error> {
    let mut d = Decompressor::new(format);
    d.push(data);
    let mut out = Vec::new();
    while d.pull(&mut out, 65536, usize::MAX)? == Pull::More {
        if out.len() > max_output {
            return Err(Error("the data is longer than the limit"));
        }
    }
    d.finish()?;
    if out.len() > max_output {
        return Err(Error("the data is longer than the limit"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes without a pattern.
    fn noise(count: usize, mut seed: u32) -> Vec<u8> {
        (0..count)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect()
    }

    /// Text with words that repeat.
    fn text(count: usize) -> Vec<u8> {
        let words = ["the ", "window ", "of ", "a ", "stream ", "has ", "32768 ", "bytes, ", "and ", "each ", "block ", "ends.\n"];
        let mut seed = 7u32;
        let mut out = Vec::new();
        while out.len() < count {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            out.extend_from_slice(words[(seed >> 20) as usize % words.len()].as_bytes());
        }
        out.truncate(count);
        out
    }

    fn samples() -> Vec<Vec<u8>> {
        let mut far = noise(70000, 3);
        let copy = far[..40000].to_vec();
        far.extend_from_slice(&copy);
        vec![Vec::new(), vec![0], b"a".to_vec(), b"abcabcabcabc".to_vec(), text(300), text(200_000), noise(1, 1), noise(70000, 2), vec![0; 300_000], [7u8, 8].repeat(50_000), far, [text(5000), noise(5000, 9), vec![b'x'; 5000]].concat().repeat(30)]
    }

    #[test]
    fn checksums_have_the_values_of_the_standards() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_update(crc32(b"1234"), b"56789"), 0xCBF4_3926);
        // Each length and each split: the steps of eight bytes and the steps of one byte give the same value.
        let data = noise(100, 4);
        let slow = |bytes: &[u8]| !bytes.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())));
        for end in 0..data.len() {
            assert_eq!(crc32(&data[..end]), slow(&data[..end]), "{end} bytes");
            assert_eq!(crc32_update(crc32(&data[..end / 3]), &data[end / 3..end]), slow(&data[..end]));
        }
        assert_eq!(adler32_update(1, b""), 1);
        assert_eq!(adler32_update(1, b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32_update(adler32_update(1, b"Wiki"), b"pedia"), 0x11E6_0398);
        assert_eq!(adler32_update(1, &vec![255; 100_000]), {
            let (mut a, mut b) = (1u64, 0u64);
            for _ in 0..100_000 {
                a = (a + 255) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16 | a) as u32
        });
    }

    #[test]
    fn each_format_goes_there_and_back() {
        for format in [Format::Raw, Format::Zlib, Format::Gzip] {
            for (i, data) in samples().iter().enumerate() {
                let packed = compress(format, data);
                assert_eq!(decompress(format, &packed, usize::MAX).as_deref(), Ok(&data[..]), "{format:?}, sample {i}");
            }
        }
    }

    #[test]
    fn the_parts_of_the_input_do_not_change_the_output() {
        for data in samples() {
            let whole = compress(Format::Gzip, &data);
            for size in [1, 7, 4096, 100_000] {
                if data.len() / size > 50_000 {
                    continue;
                }
                let mut out = Vec::new();
                let mut c = Compressor::new(Format::Gzip);
                for part in data.chunks(size) {
                    c.write(part, &mut out);
                }
                c.finish(&mut out);
                assert_eq!(out, whole, "parts of {size}");
            }
        }
    }

    #[test]
    fn the_decompressor_reads_input_in_parts_and_gives_output_in_parts() {
        for (i, data) in samples().iter().enumerate() {
            let packed = compress(Format::Zlib, data);
            for (size, max_out) in [(1, 65536), (3, 100), (1000, 1), (usize::MAX, 4096)] {
                if packed.len() / size.min(packed.len().max(1)) > 20_000 {
                    continue;
                }
                let mut d = Decompressor::new(Format::Zlib);
                let mut out = Vec::new();
                for part in packed.chunks(size.min(packed.len().max(1))) {
                    d.push(part);
                    loop {
                        let before = out.len();
                        let pull = d.pull(&mut out, max_out, 512).expect("a valid stream");
                        assert!(out.len() - before <= max_out + MAX_MATCH, "one call gives at most the limit and one match");
                        if pull == Pull::Input {
                            break;
                        }
                    }
                }
                assert!(d.is_done(), "sample {i}, parts of {size}");
                assert_eq!(d.finish(), Ok(()));
                assert_eq!(&out, data, "sample {i}, parts of {size}");
            }
        }
    }

    #[test]
    fn the_compressor_selects_the_form_of_a_block() {
        // Bytes without a pattern are stored: 5 bytes for each block, and a block has 16384 symbols.
        let data = noise(200_000, 5);
        assert!(compress(Format::Raw, &data).len() <= data.len() + 5 * 13 + 2);
        // A run is one block with a few symbols.
        assert!(compress(Format::Raw, &vec![0; 1 << 20]).len() < 1200);
        // The empty stream is one block with the fixed codes.
        assert_eq!(compress(Format::Raw, &[]), [3, 0]);
        assert_eq!(compress(Format::Zlib, &[]), [0x78, 0x9C, 3, 0, 0, 0, 0, 1]);
        assert_eq!(compress(Format::Gzip, &[]).len(), 20);
        // Text is smaller than one half with dynamic codes.
        let words = text(100_000);
        assert!(compress(Format::Raw, &words).len() < words.len() / 3);
    }

    #[test]
    fn the_lengths_of_a_code_obey_the_limit() {
        // The frequencies of Fibonacci give the deepest tree.
        let mut freq = [0u32; 40];
        let (mut a, mut b) = (1u32, 1u32);
        for f in &mut freq {
            *f = a;
            (a, b) = (b, a + b);
        }
        for limit in [7, 15] {
            let mut lengths = [0u8; 40];
            code_lengths(&freq, limit, &mut lengths);
            assert!(lengths.iter().all(|l| *l >= 1 && usize::from(*l) <= limit));
            let kraft: u32 = lengths.iter().map(|l| 1 << (limit - usize::from(*l))).sum();
            assert_eq!(kraft, 1 << limit, "the code is complete");
        }
        // One symbol: a second symbol gets a code.
        let mut lengths = [9u8; 5];
        code_lengths(&[0, 0, 4, 0, 0], 15, &mut lengths);
        assert_eq!(lengths, [1, 0, 1, 0, 0]);
    }

    /// Streams of zlib 1.2.12 (`python3 -c "import zlib; ..."`), in the three forms of a block.
    #[test]
    fn streams_of_zlib_decompress() {
        // zlib.compress(b'hello hello hello hello', 9): fixed codes.
        let fixed = [0x78, 0xDA, 0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08, 0xB1];
        assert_eq!(decompress(Format::Zlib, &fixed, 100).as_deref(), Ok(&b"hello hello hello hello"[..]));
        // zlib.compress(b'abc', 0): a stored block.
        let stored = [0x78, 0x01, 0x01, 0x03, 0x00, 0xFC, 0xFF, 0x61, 0x62, 0x63, 0x02, 0x4D, 0x01, 0x27];
        assert_eq!(decompress(Format::Zlib, &stored, 100).as_deref(), Ok(&b"abc"[..]));
        // The limit of `decompress`.
        assert!(decompress(Format::Zlib, &fixed, 5).is_err());
    }

    fn error(format: Format, data: &[u8]) -> &'static str {
        decompress(format, data, 1 << 20).expect_err("the stream is not valid").0
    }

    #[test]
    fn a_stream_that_is_not_valid_is_an_error() {
        let good = compress(Format::Raw, b"some data, some data, some data");
        assert!(error(Format::Raw, &good[..good.len() - 1]).contains("ends before"));
        assert!(error(Format::Raw, &[good.clone(), vec![0]].concat()).contains("follows the end"));
        assert!(error(Format::Raw, &[7]).contains("type of a block"));
        // A stored block with a wrong complement.
        assert!(error(Format::Raw, &[1, 1, 0, 0, 0, 65]).contains("complement"));
        // A match before the start of the data: the fixed codes, the length 3, the distance 1.
        assert!(error(Format::Raw, &[0x03, 0x02, 0x00]).contains("longer than the data"));
        // The containers.
        let z = compress(Format::Zlib, b"data");
        let mut wrong = z.clone();
        *wrong.last_mut().unwrap() ^= 1;
        assert!(error(Format::Zlib, &wrong).contains("Adler-32"));
        assert!(error(Format::Zlib, &[0x78, 0x9D]).contains("check bits"));
        assert!(error(Format::Zlib, &[0x78, 0xBB]).contains("dictionary"));
        assert!(error(Format::Zlib, &[0x88, 0x1C]).contains("window"));
        let g = compress(Format::Gzip, b"data");
        for (at, what) in [(0, "magic"), (2, "method"), (g.len() - 1, "length"), (g.len() - 5, "CRC-32")] {
            let mut wrong = g.clone();
            wrong[at] ^= 1;
            assert!(error(Format::Gzip, &wrong).contains(what), "{at}");
        }
        let mut wrong = g.clone();
        wrong[3] = 0x80;
        assert!(error(Format::Gzip, &wrong).contains("reserved"));
        // A second member is data after the end.
        assert!(error(Format::Gzip, &[g.clone(), g.clone()].concat()).contains("follows the end"));
        // A wrong format.
        assert!(decompress(Format::Gzip, &z, 100).is_err());
        assert!(decompress(Format::Zlib, &g, 100).is_err());
    }

    #[test]
    fn the_header_of_gzip_can_have_each_field() {
        let body = compress(Format::Raw, b"data");
        let trailer = [crc32(b"data").to_le_bytes(), 4u32.to_le_bytes()].concat();
        // The flags FHCRC, FEXTRA, FNAME, and FCOMMENT.
        let mut header = vec![0x1F, 0x8B, 8, 2 | 4 | 8 | 16, 1, 2, 3, 4, 0, 3, 3, 0, b'x', b'y', b'z'];
        header.extend_from_slice(b"name\0comment\0");
        let check = crc32(&header) as u16;
        let stream = [header.clone(), check.to_le_bytes().to_vec(), body.clone(), trailer.clone()].concat();
        assert_eq!(decompress(Format::Gzip, &stream, 100).as_deref(), Ok(&b"data"[..]));
        // The same in parts of one byte.
        let mut d = Decompressor::new(Format::Gzip);
        let mut out = Vec::new();
        for b in &stream {
            d.push(&[*b]);
            while d.pull(&mut out, 100, 100).expect("valid") == Pull::More {}
        }
        assert_eq!((d.finish(), &out[..]), (Ok(()), &b"data"[..]));
        let wrong = [header, (check ^ 1).to_le_bytes().to_vec(), body, trailer].concat();
        assert!(error(Format::Gzip, &wrong).contains("CRC of the header"));
    }

    #[test]
    fn each_change_of_a_stream_is_an_error_or_other_data() {
        let data = text(600);
        for format in [Format::Raw, Format::Zlib, Format::Gzip] {
            let packed = compress(format, &data);
            for cut in 0..packed.len() {
                assert!(decompress(format, &packed[..cut], 1 << 20).is_err(), "{format:?}: the first {cut} bytes");
            }
            for at in 0..packed.len() {
                for bit in 0..8 {
                    let mut wrong = packed.clone();
                    wrong[at] ^= 1 << bit;
                    match decompress(format, &wrong, 1 << 20) {
                        Err(_) => {}
                        // The data stays the same only for the fields of a header that have no meaning for
                        // the data, and for the bits after the last block that fill its byte.
                        Ok(out) => {
                            let fill = packed.len() - [1, 5, 9][format as usize];
                            assert!(out != data || at == fill || (format == Format::Gzip && (3..10).contains(&at)) || (format == Format::Zlib && at < 2), "{format:?}: byte {at}, bit {bit}")
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_run_of_zeros_comes_in_parts() {
        let packed = compress(Format::Raw, &vec![0; 8 << 20]);
        assert!(packed.len() < 10_000);
        let mut d = Decompressor::new(Format::Raw);
        d.push(&packed);
        let (mut total, mut calls) = (0, 0);
        let mut out = Vec::new();
        loop {
            out.clear();
            let pull = d.pull(&mut out, 65536, 65536).expect("valid");
            assert!(out.len() <= 65536 + MAX_MATCH && out.iter().all(|b| *b == 0));
            assert!(d.window.capacity() <= 4 * 65536, "the window does not grow");
            total += out.len();
            calls += 1;
            if pull == Pull::Input {
                break;
            }
        }
        assert_eq!((total, d.finish()), (8 << 20, Ok(())));
        assert!(calls >= 128);
    }
}
