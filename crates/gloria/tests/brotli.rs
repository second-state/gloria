//! Tests of the Brotli decompressor (`gloria::brotli`).
//!
//! The files in `tests/brotli/` are streams that the `brotli` command of google/brotli 1.2.1 made from the
//! inputs that the functions of this file make. To make them again:
//!
//! ```sh
//! GLORIA_BROTLI_DUMP=/tmp/in cargo test -p gloria --test brotli dump
//! brotli -q 11 -w 24 -o crates/gloria/tests/brotli/far.q11.w24.br /tmp/in/far      # see `VECTORS` for the options
//! brotli -d -o crates/gloria/tests/brotli/transforms.txt /tmp/in/transforms.br
//! ```
//!
//! `transforms.txt` is the output of `brotli -d` for the stream that `transforms_stream` builds. Thus the test
//! `each_transform` compares the transforms of this decoder with the transforms of the reference decoder.

use gloria::brotli::{decompress, Error};

const MAX: usize = 16 << 20;

/// A generator of numbers that gives the same numbers in each run.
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

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

/// Sentences of English words. Most of the words are in the static dictionary.
fn english(len: usize, seed: u64) -> Vec<u8> {
    const WORDS: [&str; 48] = [
        "the", "time", "people", "which", "their", "would", "about", "there", "other", "first", "world", "school",
        "between", "because", "different", "important", "government", "information", "development", "international",
        "of", "and", "to", "in", "that", "with", "from", "this", "have", "were", "university", "language", "example",
        "system", "history", "browser", "engine", "window", "number", "account", "password", "network", "station",
        "Britain", "American", "Internet", "JavaScript", "available",
    ];
    let mut rng = Rng(seed);
    let mut out = Vec::new();
    while out.len() < len {
        let count = 4 + rng.below(12);
        for i in 0..count {
            let word = WORDS[rng.below(WORDS.len())];
            if i == 0 {
                out.push(word.as_bytes()[0].to_ascii_uppercase());
                out.extend_from_slice(&word.as_bytes()[1..]);
            } else {
                out.extend_from_slice(word.as_bytes());
            }
            match rng.below(12) {
                _ if i + 1 == count => out.extend_from_slice(b". "),
                0 => out.extend_from_slice(b", "),
                1 => out.extend_from_slice(b"=\""),
                _ => out.push(b' '),
            }
        }
        if rng.below(5) == 0 {
            out.push(b'\n');
        }
    }
    out.truncate(len);
    out
}

/// Chinese text in UTF-8, so that the literals have the contexts of bytes above 127.
fn chinese(len: usize, seed: u64) -> Vec<u8> {
    let chars: Vec<char> = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定行学法所民得经".chars().collect();
    let mut rng = Rng(seed);
    let mut out = String::new();
    while out.len() < len {
        out.push(chars[rng.below(chars.len())]);
        match rng.below(16) {
            0 => out.push('，'),
            1 => out.push_str("。\n"),
            2 => out.push_str(" abc "),
            _ => {}
        }
    }
    out.into_bytes()
}

/// Parts of different kinds, so that the encoder uses more than one block type.
fn mixed() -> Vec<u8> {
    let mut rng = Rng(77);
    let mut out = Vec::new();
    for round in 0..2 {
        out.extend(english(7_000, 3 + round));
        for _ in 0..5_000 {
            out.push(b"0123456789abcdef\n"[rng.below(17)]);
        }
        out.extend(chinese(6_000, 5 + round));
        out.extend(rng.bytes(700));
        for i in 0..1_500u32 {
            out.extend_from_slice(&(i * i).to_le_bytes()[..3]);
        }
    }
    out
}

/// A block of bytes, 3 MB of zeros, and the block again. The second block is a copy with a distance of 3 MB.
fn far() -> Vec<u8> {
    let block = Rng(9).bytes(300);
    let mut out = block.clone();
    out.resize(3_000_000, 0);
    out.extend(block);
    out
}

/// The name of the stream, its input, and the options of the `brotli` command.
#[allow(clippy::type_complexity)]
const VECTORS: [(&str, fn() -> Vec<u8>, &str); 11] = [
    ("empty", Vec::new, "-q 11"),
    ("small", || english(600, 1), "-q 11"),
    ("text", || english(12_000, 2), "-q 1"),
    ("text", || english(12_000, 2), "-q 5"),
    ("text", || english(12_000, 2), "-q 11"),
    ("text", || english(12_000, 2), "-q 11 -w 10"),
    ("chinese", || chinese(20_000, 4), "-q 11"),
    ("mixed", mixed, "-q 9 -w 16"),
    ("mixed", mixed, "-q 11"),
    ("far", far, "-q 11 -w 24"),
    ("random", || Rng(6).bytes(3_000), "-q 11"),
];

fn vector_file(name: &str, options: &str) -> String {
    // The options `-q 11 -w 24` become `q11.w24`.
    let options = options.replace(" -", ".").replace(['-', ' '], "");
    format!("{}/tests/brotli/{name}.{options}.br", env!("CARGO_MANIFEST_DIR"))
}

fn read_vector(name: &str, options: &str) -> Vec<u8> {
    let path = vector_file(name, options);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Writes the inputs of the vectors, and a script that makes the vectors, if `GLORIA_BROTLI_DUMP` names a directory.
#[test]
fn dump() {
    let Ok(dir) = std::env::var("GLORIA_BROTLI_DUMP") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let mut script = String::new();
    for (name, input, options) in VECTORS {
        std::fs::write(format!("{dir}/{name}"), input()).unwrap();
        script += &format!("brotli -f {options} -o {} {dir}/{name}\n", vector_file(name, options));
    }
    std::fs::write(format!("{dir}/transforms.br"), transforms_stream().0).unwrap();
    std::fs::write(format!("{dir}/make.sh"), script).unwrap();
}

#[test]
fn vectors() {
    for (name, input, options) in VECTORS {
        let stream = read_vector(name, options);
        let expected = input();
        let result = decompress(&stream, MAX).unwrap_or_else(|error| panic!("{name} {options}: {error}"));
        assert!(result == expected, "{name} {options}: the output is not the input of the encoder");
        // The decoder does not allocate more than the limit for the output.
        assert!(result.capacity() <= MAX);
        let near = decompress(&stream, expected.len() + 100).unwrap();
        assert!(near.capacity() <= expected.len() + 100, "{name} {options}: a capacity of {}", near.capacity());
        // The limit is exact.
        assert_eq!(decompress(&stream, expected.len()).map(|out| out.len()), Ok(expected.len()));
        if !expected.is_empty() {
            assert_eq!(decompress(&stream, expected.len() - 1), Err(Error::TooLarge), "{name} {options}");
        }
    }
}

/// The stream of `far` is small and makes 3 MB. A small limit stops it before the decoder makes the bytes.
#[test]
fn limit_stops_a_large_output() {
    let stream = read_vector("far", "-q 11 -w 24");
    assert!(stream.len() < 1000, "the encoder did not use the far copy: {} bytes", stream.len());
    assert_eq!(decompress(&stream, 1000), Err(Error::TooLarge));
    assert_eq!(decompress(&stream, 0), Err(Error::TooLarge));
}

#[test]
fn truncated_at_each_byte() {
    for (name, options) in [("small", "-q 11"), ("random", "-q 11"), ("chinese", "-q 11")] {
        let stream = read_vector(name, options);
        for len in 0..stream.len() {
            assert_eq!(decompress(&stream[..len], MAX), Err(Error::Truncated), "{name}: {len} of {} bytes", stream.len());
        }
    }
}

#[test]
fn bytes_after_the_stream() {
    let mut stream = read_vector("small", "-q 11");
    stream.push(0);
    assert!(matches!(decompress(&stream, MAX), Err(Error::Corrupt(_))));
}

/// Random bytes, and valid streams with some changed bytes. The decoder must return, and it must obey the limit.
#[test]
fn random_bytes_do_not_panic() {
    let mut rng = Rng(12345);
    let limit = 1 << 20;
    let mut accepted = 0;
    for _ in 0..200_000 {
        let len = rng.below(64);
        let input = rng.bytes(len);
        if let Ok(out) = decompress(&input, limit) {
            assert!(out.len() <= limit);
            accepted += 1;
        }
    }
    // A stream with an empty last meta-block needs only some bits, so some random inputs are valid.
    assert!(accepted > 0);
    for (name, options) in [("small", "-q 11"), ("text", "-q 5"), ("chinese", "-q 11"), ("mixed", "-q 11"), ("far", "-q 11 -w 24")] {
        let stream = read_vector(name, options);
        let rounds = if stream.len() > 10_000 { 300 } else { 3000 };
        for _ in 0..rounds {
            let mut changed = stream.clone();
            for _ in 0..1 + rng.below(3) {
                let at = rng.below(changed.len());
                match rng.below(3) {
                    0 => changed[at] ^= 1 << rng.below(8),
                    1 => changed[at] = rng.next() as u8,
                    _ => changed.truncate(at.max(1)),
                }
            }
            if let Ok(out) = decompress(&changed, limit) {
                assert!(out.len() <= limit);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Streams that the test builds

/// Writes bits from the least significant bit of each byte.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    used: u32,
}

impl BitWriter {
    fn bits(&mut self, count: u32, value: u32) -> &mut Self {
        for i in 0..count {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= ((value >> i & 1) as u8) << (self.used % 8);
            self.used += 1;
        }
        self
    }

    fn align(&mut self) -> &mut Self {
        self.used = self.bytes.len() as u32 * 8;
        self
    }

    fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.align();
        self.bytes.extend_from_slice(bytes);
        self.used = self.bytes.len() as u32 * 8;
        self
    }

    /// The window size, WBITS.
    fn window(&mut self, wbits: u32) -> &mut Self {
        match wbits {
            16 => self.bits(1, 0),
            17 => self.bits(7, 1),
            18..=24 => self.bits(1, 1).bits(3, wbits - 17),
            _ => self.bits(4, 1).bits(3, wbits - 8),
        }
    }

    /// The header of a meta-block that is not the last one: ISLAST, MNIBBLES, MLEN, and ISUNCOMPRESSED.
    fn header(&mut self, len: usize, uncompressed: bool) -> &mut Self {
        self.bits(1, 0).bits(2, 0).bits(16, len as u32 - 1).bits(1, uncompressed as u32)
    }

    /// The last meta-block, which is empty.
    fn end(&mut self) -> Vec<u8> {
        self.bits(2, 3);
        std::mem::take(&mut self.bytes)
    }
}

#[test]
fn empty_stream_with_each_window() {
    for wbits in 10..=24 {
        let stream = BitWriter::default().window(wbits).end();
        assert_eq!(decompress(&stream, 0), Ok(Vec::new()), "WBITS {wbits}");
    }
    assert_eq!(decompress(&[], MAX), Err(Error::Truncated));
}

#[test]
fn large_window_is_not_supported() {
    // The bits 1000100: the code that RFC 7932 reserves and that the large window of Brotli uses.
    let stream = BitWriter::default().bits(7, 0b0010001).bits(6, 30).end();
    assert!(matches!(decompress(&stream, MAX), Err(Error::Unsupported(_))));
}

#[test]
fn uncompressed_meta_blocks() {
    let first: Vec<u8> = (0..=255).collect();
    let second = b"second block".to_vec();
    let mut writer = BitWriter::default();
    writer.window(22).header(first.len(), true).raw(&first).header(second.len(), true).raw(&second);
    let stream = writer.end();
    assert_eq!(decompress(&stream, MAX), Ok([first.clone(), second].concat()));
    assert_eq!(decompress(&stream, 256), Err(Error::TooLarge));
    assert_eq!(decompress(&stream[..100], MAX), Err(Error::Truncated));

    // The bits before the bytes must be zero.
    let mut writer = BitWriter::default();
    writer.window(16).header(3, true).bits(1, 1).raw(b"abc");
    assert!(matches!(decompress(&writer.end(), MAX), Err(Error::Corrupt(_))));
}

#[test]
fn metadata_blocks() {
    // ISLAST = 0, MNIBBLES = 3 (metadata), the reserved bit, MSKIPBYTES, MSKIPLEN - 1.
    let mut writer = BitWriter::default();
    writer.window(16).header(2, true).raw(b"ab");
    writer.bits(1, 0).bits(2, 3).bits(1, 0).bits(2, 1).bits(8, 4).raw(b"12345");
    writer.bits(1, 0).bits(2, 3).bits(1, 0).bits(2, 0).align();
    writer.bits(1, 0).bits(2, 3).bits(1, 0).bits(2, 2).bits(16, 299).raw(&[7; 300]);
    writer.align().header(2, true).raw(b"cd");
    let stream = writer.end();
    assert_eq!(decompress(&stream, MAX), Ok(b"abcd".to_vec()));
    // The metadata is not output, so the limit does not count it.
    assert_eq!(decompress(&stream, 4), Ok(b"abcd".to_vec()));

    // A metadata block can be the last meta-block.
    let mut writer = BitWriter::default();
    writer.window(16).bits(1, 1).bits(1, 0).bits(2, 3).bits(1, 0).bits(2, 1).bits(8, 1).raw(b"xy");
    let stream = std::mem::take(&mut writer.bytes);
    assert_eq!(decompress(&stream, MAX), Ok(Vec::new()));
    assert_eq!(decompress(&stream[..stream.len() - 1], MAX), Err(Error::Truncated));

    // The reserved bit is set.
    let stream = BitWriter::default().window(16).bits(1, 0).bits(2, 3).bits(1, 1).bits(2, 0).end();
    assert!(matches!(decompress(&stream, MAX), Err(Error::Corrupt(_))));
    // The last byte of MSKIPLEN is zero.
    let mut writer = BitWriter::default();
    writer.window(16).bits(1, 0).bits(2, 3).bits(1, 0).bits(2, 2).bits(16, 5).raw(&[0; 6]);
    assert!(matches!(decompress(&writer.end(), MAX), Err(Error::Corrupt(_))));
}

#[test]
fn length_with_a_zero_last_nibble() {
    // MNIBBLES = 1 means 5 nibbles. The value 0x0FFFF fits in 4 nibbles, so the stream is not valid.
    let mut writer = BitWriter::default();
    writer.window(16).bits(1, 0).bits(2, 1).bits(20, 0xFFFF).bits(1, 1).raw(&[0; 65536]);
    assert!(matches!(decompress(&writer.end(), MAX), Err(Error::Corrupt(_))));
    let mut writer = BitWriter::default();
    writer.window(16).bits(1, 0).bits(2, 1).bits(20, 0x10000).bits(1, 1).raw(&[1; 65537]);
    assert_eq!(decompress(&writer.end(), MAX).map(|out| out.len()), Ok(65537));
}

/// The byte before each word in the stream of the transforms. No word of the dictionary has this byte.
const SEPARATOR: u8 = 0xFE;

/// The number of bits of the index of a word for each word length (RFC 7932, section 8).
const NDBITS: [u32; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

/// A stream that uses each of the 121 transforms on words of some lengths. Each meta-block has one command:
/// the literal 0xFE, then a word of the dictionary. The second result is the number of words.
///
/// The function needs the length of each transformed word for the header of its meta-block. It reads the
/// lengths from `transforms.txt`, which the reference decoder made. The first run, without that file, used
/// the lengths that this decoder gave; the reference decoder refuses a stream with a wrong length.
fn transforms_stream() -> (Vec<u8>, usize) {
    let expected = std::fs::read(format!("{}/tests/brotli/transforms.txt", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut words = expected.split(|&byte| byte == SEPARATOR).skip(1);
    let mut rng = Rng(42);
    let mut writer = BitWriter::default();
    writer.window(16);
    let mut position = 0usize;
    let mut count = 0;
    for transform in 0..121u32 {
        for len in [4usize, 6, 9, 13, 18, 24] {
            for last in [false, true] {
                let index = if last { (1 << NDBITS[len]) - 1 } else { rng.below(1 << NDBITS[len]) as u32 };
                let word_len = words.next().expect("transforms.txt has too few words").len();
                writer.header(1 + word_len, false);
                // One block type for each of the three categories, NPOSTFIX, NDIRECT, the context mode, NTREES.
                writer.bits(3, 0).bits(2, 0).bits(4, 0).bits(2, 0).bits(2, 0);
                // The literal code: a simple code with the one symbol 0xFE.
                writer.bits(2, 1).bits(2, 0).bits(8, SEPARATOR as u32);
                // The insert-and-copy code: one symbol. Insert length 1, and the copy length code of `len`.
                let (copy_code, extra_bits, extra) = match len {
                    4..=9 => (len as u32 - 2, 0, 0),
                    10..=13 => (8 + (len as u32 - 10) / 2, 1, len as u32 % 2),
                    14..=21 => (10 + (len as u32 - 14) / 4, 2, (len as u32 - 14) % 4),
                    _ => (12, 3, len as u32 - 22),
                };
                let symbol = if copy_code < 8 { 128 + 8 + copy_code } else { 192 + 8 + (copy_code - 8) };
                writer.bits(2, 1).bits(2, 0).bits(10, symbol);
                // The distance code: one symbol with extra bits. The distance is past the output, so it
                // selects a word: the output has `position + 1` bytes when the decoder reads the distance.
                let distance = (position + 1) as u32 + 1 + index + (transform << NDBITS[len]);
                let value = distance + 3;
                let bits = value.ilog2() - 1;
                let code = 2 * (bits - 1) + (value >> bits & 1);
                writer.bits(2, 1).bits(2, 0).bits(6, 16 + code);
                // The command: the extra bits of the copy length, and the extra bits of the distance. The
                // meta-block ends after the literal if the transformed word is empty.
                writer.bits(extra_bits, extra);
                if word_len > 0 {
                    writer.bits(bits, value & ((1 << bits) - 1));
                }
                position += 1 + word_len;
                count += 1;
            }
        }
    }
    (writer.end(), count)
}

#[test]
fn each_transform() {
    let expected = std::fs::read(format!("{}/tests/brotli/transforms.txt", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (stream, count) = transforms_stream();
    assert_eq!(count, 121 * 12);
    assert_eq!(expected.iter().filter(|&&byte| byte == SEPARATOR).count(), count);
    let out = decompress(&stream, MAX).unwrap();
    assert!(out == expected, "the transformed words are not the words of the reference decoder");
    // The words have characters of 1, 2, and 3 bytes, so the uppercase transforms use each case.
    assert!(expected.iter().any(|&byte| (0xC0..0xE0).contains(&byte)));
    assert!(expected.iter().any(|&byte| byte >= 0xE0));
}

/// A distance that is not in the output and not in the dictionary is an error.
#[test]
fn dictionary_reference_out_of_range() {
    let mut writer = BitWriter::default();
    writer.window(16).header(5, false);
    writer.bits(3, 0).bits(2, 0).bits(4, 0).bits(2, 0).bits(2, 0);
    writer.bits(2, 1).bits(2, 0).bits(8, SEPARATOR as u32);
    writer.bits(2, 1).bits(2, 0).bits(10, 128 + 8 + 2);
    // The distance code 63 has 24 extra bits: the transform number is far above 120.
    writer.bits(2, 1).bits(2, 0).bits(6, 63).bits(24, 0xFF_FFFF);
    assert!(matches!(decompress(&writer.end(), MAX), Err(Error::Corrupt(_))));
}

// ---------------------------------------------------------------------------------------------------------------
// The working memory of the decoder

/// A prefix code that the test writes into a stream.
struct Code {
    lengths: Vec<u8>,
    codes: Vec<u16>,
}

impl Code {
    /// `histogram[i]` is the number of symbols whose code has `i + 1` bits. The symbol `first` gets the first
    /// length, the symbols after it get the next lengths, and the symbol after the last one is the symbol 0.
    fn new(alphabet: usize, histogram: &[usize; 15], first: usize) -> Code {
        let mut lengths = vec![0u8; alphabet];
        let mut symbol = first;
        for (index, &count) in histogram.iter().enumerate() {
            for _ in 0..count {
                lengths[symbol % alphabet] = index as u8 + 1;
                symbol += 1;
            }
        }
        // The codes of RFC 7932, section 3.1.
        let mut next = [0u16; 16];
        let mut code = 0;
        for len in 1..16 {
            code = (code + if len > 1 { histogram[len - 2] as u16 } else { 0 }) << 1;
            next[len] = code;
        }
        let codes = lengths
            .iter()
            .map(|&len| {
                let code = next[len as usize];
                next[len as usize] += 1;
                code
            })
            .collect();
        Code { lengths, codes }
    }

    /// Writes the description of the code as a complex prefix code (RFC 7932, section 3.5).
    fn describe(&self, writer: &mut BitWriter) {
        // HSKIP is 0. The code of the code lengths: the lengths 0 to 15 have 4 bits each, and the symbols 16 and
        // 17 have no code. The stream has the bits 10 for the value 4 and the bits 00 for the value 0.
        writer.bits(2, 0);
        for symbol in [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15] {
            writer.bits(2, (symbol < 16) as u32);
        }
        // The decoder stops when the code is full.
        let mut space = 32768;
        for &len in &self.lengths {
            if space == 0 {
                break;
            }
            writer.bits(4, (len.reverse_bits() >> 4) as u32);
            if len != 0 {
                space -= 32768 >> len;
            }
        }
        assert_eq!(space, 0, "the code is not full");
    }

    fn symbol(&self, writer: &mut BitWriter, symbol: usize) {
        let len = self.lengths[symbol] as u32;
        assert!(len != 0, "the symbol {symbol} has no code");
        writer.bits(len, (self.codes[symbol].reverse_bits() >> (16 - len)) as u32);
    }
}

/// The lengths of the full code that has the largest lookup tables in the decoder, for each size of alphabet
/// that a meta-block has. The ignored unit test `largest_tables` of `brotli.rs` makes this list.
const WORST_26: [usize; 15] = [1, 1, 1, 1, 1, 0, 0, 1, 13, 1, 1, 1, 1, 1, 2];
const WORST_256: [usize; 15] = [1, 0, 0, 0, 0, 1, 0, 0, 247, 1, 1, 1, 1, 1, 2];
const WORST_258: [usize; 15] = [1, 0, 0, 0, 0, 1, 0, 0, 245, 5, 1, 1, 1, 1, 2];
const WORST_272: [usize; 15] = [0, 2, 0, 0, 0, 0, 0, 0, 247, 17, 1, 1, 1, 1, 2];
const WORST_520: [usize; 15] = [0, 0, 0, 0, 0, 0, 0, 0, 509, 5, 1, 1, 1, 1, 2];
const WORST_704: [usize; 15] = [0, 0, 0, 0, 0, 0, 0, 0, 325, 373, 1, 1, 1, 1, 2];

/// Writes NBLTYPES or NTREES with the value 256.
fn count_256(writer: &mut BitWriter) {
    writer.bits(1, 1).bits(3, 7).bits(7, 127);
}

/// Writes a context map with 256 trees. The code of the map has the largest alphabet (RLEMAX is 16), and the
/// last 16 entries are one run of zeros.
fn write_context_map(writer: &mut BitWriter, map: &[u8]) {
    writer.bits(1, 1).bits(4, 15);
    let code = Code::new(272, &WORST_272, 3);
    code.describe(writer);
    let (head, tail) = map.split_at(map.len() - 16);
    assert!(tail.iter().all(|&tree| tree == 0));
    for &tree in head {
        code.symbol(writer, if tree == 0 { 0 } else { tree as usize + 16 });
    }
    code.symbol(writer, 4);
    writer.bits(4, 0);
    // No inverse move-to-front transform.
    writer.bits(1, 0);
}

/// A valid stream that makes the decoder allocate as much working memory as one meta-block can ask for: 256
/// block types in each category, 256 literal codes, 256 insert-and-copy codes, 256 distance codes with the
/// largest alphabet, context maps with the largest code, and each code has the lengths that give the largest
/// tables. The second result is the output of the stream.
fn hostile_stream() -> (Vec<u8>, Vec<u8>) {
    let literals = *b"Glor";
    let mut writer = BitWriter::default();
    writer.window(24).header(8, false);

    // The block types. The first block of literals has 2 literals; the other first blocks have 4 symbols.
    let type_codes: Vec<Code> = (0..3).map(|category| Code::new(258, &WORST_258, 50 * category)).collect();
    let count_codes: Vec<Code> = (0..3).map(|category| Code::new(26, &WORST_26, category)).collect();
    for category in 0..3 {
        count_256(&mut writer);
        type_codes[category].describe(&mut writer);
        count_codes[category].describe(&mut writer);
        count_codes[category].symbol(&mut writer, 0);
        writer.bits(2, if category == 0 { 1 } else { 3 });
    }
    // NPOSTFIX is 3 and NDIRECT is 120: the distance alphabet has 520 symbols.
    writer.bits(2, 3).bits(4, 15);
    // The context mode of each block type of the literals is LSB6.
    for _ in 0..256 {
        writer.bits(2, 0);
    }
    let mut literal_map: Vec<u8> = (0..64 * 256).map(|index| (index * 37 + 11) as u8).collect();
    literal_map[64 * 256 - 16..].fill(0);
    count_256(&mut writer);
    write_context_map(&mut writer, &literal_map);
    let mut distance_map: Vec<u8> = (0..4 * 256).map(|index| (index * 29 + 5) as u8).collect();
    distance_map[4 * 256 - 16..].fill(0);
    count_256(&mut writer);
    write_context_map(&mut writer, &distance_map);

    // The codes. Each code of a group gives its lengths to other symbols, so a symbol has a different code in
    // each tree: a decoder that selects a wrong tree makes a wrong output.
    let literal_codes: Vec<Code> = (0..256).map(|tree| Code::new(256, &WORST_256, tree)).collect();
    let command_codes: Vec<Code> = (0..256).map(|tree| Code::new(704, &WORST_704, 3 * tree)).collect();
    let distance_codes: Vec<Code> = (0..256).map(|tree| Code::new(520, &WORST_520, 2 * tree)).collect();
    for code in literal_codes.iter().chain(&command_codes).chain(&distance_codes) {
        code.describe(&mut writer);
    }

    // One command: 4 literals, then a copy of 4 bytes with the distance 4. The symbol 162 is in the cell that
    // has the insert length codes 0 to 7 and the copy length codes 0 to 7 with a distance in the stream.
    command_codes[0].symbol(&mut writer, 128 + (4 << 3) + 2);
    let mut block = 0;
    let mut last = 0u8;
    for (index, &byte) in literals.iter().enumerate() {
        if index == 2 {
            // A block switch to the block type 200 with 4 literals.
            block = 200;
            type_codes[0].symbol(&mut writer, block + 2);
            count_codes[0].symbol(&mut writer, 0);
            writer.bits(2, 3);
        }
        let tree = literal_map[block * 64 + (last & 63) as usize];
        literal_codes[tree as usize].symbol(&mut writer, byte as usize);
        last = byte;
    }
    // The distance context of a copy of 4 bytes is 2. The symbol 19 is the direct distance 4.
    distance_codes[distance_map[2] as usize].symbol(&mut writer, 19);
    (writer.end(), [literals, literals].concat())
}

/// The working memory of the decoder is less than this number of bytes for each input (`Scratch` in `brotli.rs`
/// has the sum).
const WORKING_MEMORY_LIMIT: usize = 1_400_000;

#[test]
fn hostile_stream_needs_little_memory() {
    let (stream, expected) = hostile_stream();
    let (result, memory) = gloria::brotli::decompress_counted(&stream, MAX);
    assert_eq!(result, Ok(expected));
    println!("the stream has {} bytes; the working memory is {memory} bytes", stream.len());
    assert!(memory < WORKING_MEMORY_LIMIT, "{memory} bytes");
    // The stream reaches the largest size of the tables: 256 codes for each of the three alphabets, 16 bits for
    // each entry, and 630, 1080, and 896 entries for a code.
    assert!(memory >= 2 * 256 * (630 + 1080 + 896), "{memory} bytes");
    // A part of the stream is not a reason for more memory.
    for len in (0..stream.len()).step_by(997) {
        let (result, part) = gloria::brotli::decompress_counted(&stream[..len], MAX);
        assert_eq!(result, Err(Error::Truncated));
        assert!(part <= memory, "{len} bytes of the stream: {part} bytes");
    }
}
