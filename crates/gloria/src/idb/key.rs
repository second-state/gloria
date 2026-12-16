//! The keys of IndexedDB (Indexed Database API 3.0, section 2.4, "Keys").
//!
//! A key is a string of bytes. The order of the bytes is the order of the keys of the standard, so a comparison
//! is one comparison of bytes and needs no recursion. The first byte of each value is its type, and the types
//! have the order of the standard: array > binary > string > date > number.
//!
//! - A number and a date: 8 bytes, the bits of the double in an order that keeps the order of the values.
//! - A string: each code unit with 1 to 3 bytes that are not 0, and a 0 byte at the end.
//! - A binary: its bytes, with `00 FF` for a 0 byte, and `00 00` at the end.
//! - An array: its values, and a 0 byte at the end.

use std::rc::Rc;

const NUMBER: u8 = 0x10;
const DATE: u8 = 0x20;
const STRING: u8 = 0x30;
const BINARY: u8 = 0x40;
const ARRAY: u8 = 0x50;

/// The largest number of bytes of a key. A value of a script with a larger key is not a valid key.
pub(crate) const MAX_KEY_BYTES: usize = 4 << 20;
/// The largest number of arrays around a value of a key.
pub(crate) const MAX_KEY_DEPTH: usize = 2000;

/// A key. A clone shares the bytes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Key(Rc<[u8]>);

impl Key {
    /// A value that is smaller than each key. It is not a key.
    pub(crate) fn least() -> Key {
        Key(Rc::from([0u8].as_slice()))
    }

    /// A value that is larger than each key. It is not a key.
    pub(crate) fn most() -> Key {
        Key(Rc::from([0xFFu8].as_slice()))
    }

    pub(crate) fn number(n: f64) -> Key {
        let mut b = KeyBuilder::default();
        b.number(n);
        Key(Rc::from(b.0))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The value of a key that is a number.
    pub(crate) fn as_number(&self) -> Option<f64> {
        match Tokens::new(&self.0).next() {
            Some(Ok(Token::Number(n))) => Some(n),
            _ => None,
        }
    }

    /// The key with these bytes. `None`: the bytes are not a key. The bytes can come from a host.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Key> {
        if bytes.len() > MAX_KEY_BYTES {
            return None;
        }
        let mut tokens = Tokens::new(bytes);
        let mut depth = 0usize;
        loop {
            match tokens.next()?.ok()? {
                Token::Open => depth += 1,
                Token::Close => depth = depth.checked_sub(1)?,
                _ => {}
            }
            if depth > MAX_KEY_DEPTH {
                return None;
            }
            if depth == 0 {
                break;
            }
        }
        (tokens.at == bytes.len()).then(|| Key(Rc::from(bytes)))
    }
}

/// Makes the bytes of a key.
#[derive(Default)]
pub(crate) struct KeyBuilder(Vec<u8>);

impl KeyBuilder {
    fn double(&mut self, tag: u8, n: f64) {
        // -0 and 0 are the same key.
        let bits = if n == 0.0 { 0 } else { n.to_bits() };
        let ordered = if bits >> 63 == 1 { !bits } else { bits | 1 << 63 };
        self.0.push(tag);
        self.0.extend_from_slice(&ordered.to_be_bytes());
    }

    /// `n` is not NaN.
    pub(crate) fn number(&mut self, n: f64) {
        self.double(NUMBER, n);
    }

    /// `t` is not NaN.
    pub(crate) fn date(&mut self, t: f64) {
        self.double(DATE, t);
    }

    pub(crate) fn string(&mut self, units: &[u16]) {
        self.0.push(STRING);
        for unit in units {
            match *unit as u32 + 1 {
                v @ 0..=0x7F => self.0.push(v as u8),
                v if v < 0x4080 => {
                    let v = v - 0x80;
                    self.0.extend_from_slice(&[0x80 | (v >> 8) as u8, v as u8]);
                }
                v => {
                    let v = v - 0x4080;
                    self.0.extend_from_slice(&[0xC0 | (v >> 16) as u8, (v >> 8) as u8, v as u8]);
                }
            }
        }
        self.0.push(0);
    }

    pub(crate) fn binary(&mut self, bytes: &[u8]) {
        self.0.push(BINARY);
        for b in bytes {
            self.0.push(*b);
            if *b == 0 {
                self.0.push(0xFF);
            }
        }
        self.0.extend_from_slice(&[0, 0]);
    }

    pub(crate) fn open(&mut self) {
        self.0.push(ARRAY);
    }

    pub(crate) fn close(&mut self) {
        self.0.push(0);
    }

    /// True if the key can take `more` bytes of a string or of a buffer.
    pub(crate) fn has_room(&self, more: usize) -> bool {
        self.0.len().saturating_add(more) <= MAX_KEY_BYTES
    }

    /// The key, if it is not too large.
    pub(crate) fn finish(self) -> Option<Key> {
        self.has_room(0).then(|| Key(Rc::from(self.0)))
    }
}

/// One part of a key.
pub(crate) enum Token {
    Number(f64),
    Date(f64),
    String(Vec<u16>),
    Binary(Vec<u8>),
    Open,
    Close,
}

/// The parts of a key, in their order. An error is a string of bytes that is not a key.
pub(crate) struct Tokens<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Tokens<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Tokens<'a> {
        Tokens { bytes, at: 0 }
    }

    fn byte(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    fn token(&mut self) -> Option<Token> {
        match self.byte()? {
            0 => Some(Token::Close),
            ARRAY => Some(Token::Open),
            tag @ (NUMBER | DATE) => {
                let part: [u8; 8] = self.bytes.get(self.at..self.at + 8)?.try_into().ok()?;
                self.at += 8;
                let ordered = u64::from_be_bytes(part);
                let n = f64::from_bits(if ordered >> 63 == 1 { ordered & !(1 << 63) } else { !ordered });
                // -0 is not in a key: its bytes are the bytes of 0.
                if n.is_nan() || (n == 0.0 && n.is_sign_negative()) {
                    return None;
                }
                Some(if tag == NUMBER { Token::Number(n) } else { Token::Date(n) })
            }
            STRING => {
                let mut out = Vec::new();
                loop {
                    let v = match self.byte()? {
                        0 => return Some(Token::String(out)),
                        b @ 1..=0x7F => b as u32,
                        b @ 0x80..=0xBF => ((b as u32 & 0x3F) << 8 | self.byte()? as u32) + 0x80,
                        b => ((b as u32 & 0x3F) << 16 | (self.byte()? as u32) << 8 | self.byte()? as u32) + 0x4080,
                    };
                    out.push(u16::try_from(v - 1).ok()?);
                }
            }
            BINARY => {
                let mut out = Vec::new();
                loop {
                    let b = self.byte()?;
                    if b == 0 {
                        match self.byte()? {
                            0 => return Some(Token::Binary(out)),
                            0xFF => {}
                            _ => return None,
                        }
                    }
                    out.push(b);
                }
            }
            _ => None,
        }
    }
}

impl Iterator for Tokens<'_> {
    type Item = Result<Token, ()>;

    fn next(&mut self) -> Option<Result<Token, ()>> {
        if self.at >= self.bytes.len() {
            return None;
        }
        Some(self.token().ok_or(()))
    }
}

/// A range of keys. `true` with a bound: the bound is not in the range (`lowerOpen`, `upperOpen`).
#[derive(Clone, Default)]
pub(crate) struct Range {
    pub(crate) lower: Option<(Key, bool)>,
    pub(crate) upper: Option<(Key, bool)>,
}

impl Range {
    /// True if the range has at most one key.
    pub(crate) fn is_one(&self) -> bool {
        matches!((&self.lower, &self.upper), (Some((a, _)), Some((b, _))) if a == b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(f: impl FnOnce(&mut KeyBuilder)) -> Key {
        let mut b = KeyBuilder::default();
        f(&mut b);
        b.finish().expect("a key")
    }

    #[test]
    fn the_order_of_the_bytes_is_the_order_of_the_keys() {
        let mut keys = Vec::new();
        for n in [f64::NEG_INFINITY, -1.5, -5e-324, 0.0, 5e-324, 1.0, 2.0, f64::INFINITY] {
            keys.push(Key::number(n));
        }
        keys.push(key(|b| b.date(-1.0)));
        keys.push(key(|b| b.date(3.0)));
        for s in [&[][..], &[0], &[0, 0], &[0x7E], &[0x7F], &[0x80], &[0x407E], &[0x407F], &[0xD800], &[0xFFFF], &[0xFFFF, 0]] {
            keys.push(key(|b| b.string(s)));
        }
        for s in [&[][..], &[0], &[0, 0], &[0, 1], &[0, 0xFF], &[1], &[0xFF]] {
            keys.push(key(|b| b.binary(s)));
        }
        keys.push(key(|b| {
            b.open();
            b.close();
        }));
        keys.push(key(|b| {
            b.open();
            b.number(1.0);
            b.close();
        }));
        keys.push(key(|b| {
            b.open();
            b.number(1.0);
            b.number(0.0);
            b.close();
        }));
        for pair in keys.windows(2) {
            assert!(pair[0] < pair[1], "{pair:?}");
        }
        for k in &keys {
            assert_eq!(Key::parse(k.bytes()).as_ref(), Some(k));
            assert!(Key::least() < *k && *k < Key::most());
        }
        assert_eq!(Key::number(-0.0), Key::number(0.0));
    }

    /// The bytes can come from a host: no string of bytes makes the parser panic.
    #[test]
    fn bytes_that_are_not_a_key_are_refused() {
        for bytes in [&[][..], &[0], &[0x50], &[0x50, 0, 0], &[0x10, 1], &[0x30, 0x80], &[0x30, 0xFF, 0xFF, 0xFF, 0], &[0x40, 0, 1], &[0x40, 0], &[0x99], &[0x10, 0xFF, 0xF8, 0, 0, 0, 0, 0, 0, 1]] {
            assert!(Key::parse(bytes).is_none(), "{bytes:?}");
        }
        let mut deep = vec![ARRAY; MAX_KEY_DEPTH + 1];
        deep.extend(vec![0; MAX_KEY_DEPTH + 1]);
        assert!(Key::parse(&deep).is_none());
        assert!(Key::parse(&deep[1..deep.len() - 1]).is_some());
        let mut seed = 7u32;
        for _ in 0..20000 {
            let bytes: Vec<u8> = (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    [0, 0x10, 0x30, 0x40, 0x50, 0xFF, (seed >> 24) as u8][(seed >> 16) as usize % 7]
                })
                .collect();
            if let Some(k) = Key::parse(&bytes) {
                assert_eq!(k.bytes(), bytes);
            }
        }
    }
}
