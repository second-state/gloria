//! The hash functions of the Web Cryptography API: SHA-1, SHA-256, SHA-384, and SHA-512 (FIPS 180-4).
//!
//! The functions are written for Gloria, because the list of third-party crates has no hash crate.
//! `digest` takes the full message, and a `Hasher` takes it in parts. The time of a function does not depend on
//! the bytes of the message.

/// The hash algorithms of the Web Cryptography API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Algorithm {
    /// The algorithm for a name of the Web Cryptography API. The comparison ignores the case of ASCII letters.
    pub fn from_name(name: &str) -> Option<Algorithm> {
        match name.to_ascii_uppercase().as_str() {
            "SHA-1" => Some(Algorithm::Sha1),
            "SHA-256" => Some(Algorithm::Sha256),
            "SHA-384" => Some(Algorithm::Sha384),
            "SHA-512" => Some(Algorithm::Sha512),
            _ => None,
        }
    }

    /// The name of the algorithm in the Web Cryptography API.
    pub fn name(self) -> &'static str {
        match self {
            Algorithm::Sha1 => "SHA-1",
            Algorithm::Sha256 => "SHA-256",
            Algorithm::Sha384 => "SHA-384",
            Algorithm::Sha512 => "SHA-512",
        }
    }

    /// The bytes of a digest.
    pub fn output_len(self) -> usize {
        match self {
            Algorithm::Sha1 => 20,
            Algorithm::Sha256 => 32,
            Algorithm::Sha384 => 48,
            Algorithm::Sha512 => 64,
        }
    }

    /// The bytes of a block. HMAC fills its key to this size.
    pub fn block_len(self) -> usize {
        match self {
            Algorithm::Sha1 | Algorithm::Sha256 => 64,
            Algorithm::Sha384 | Algorithm::Sha512 => 128,
        }
    }
}

/// The digest of `message`.
pub fn digest(algorithm: Algorithm, message: &[u8]) -> Vec<u8> {
    let mut h = Hasher::new(algorithm);
    h.update(message);
    h.finish()[..algorithm.output_len()].to_vec()
}

#[derive(Clone)]
enum State {
    Sha1([u32; 5]),
    Sha256([u32; 8]),
    /// SHA-512, and SHA-384 with its own initial value.
    Sha512([u64; 8]),
}

impl State {
    /// `block` has the block size of the algorithm.
    fn compress(&mut self, block: &[u8]) {
        match self {
            State::Sha1(h) => sha1_block(h, block),
            State::Sha256(h) => sha256_block(h, block),
            State::Sha512(h) => sha512_block(h, block),
        }
    }
}

/// A hash of a message that comes in parts. A copy of a hasher continues from the same state: HMAC and PBKDF2
/// keep the state after the block of the key.
#[derive(Clone)]
pub struct Hasher {
    algorithm: Algorithm,
    state: State,
    /// The bytes that do not fill a block. `used` is their number.
    rest: [u8; 128],
    used: usize,
    total: u128,
}

impl Hasher {
    pub fn new(algorithm: Algorithm) -> Hasher {
        let state = match algorithm {
            Algorithm::Sha1 => State::Sha1(SHA1_INIT),
            Algorithm::Sha256 => State::Sha256(SHA256_INIT),
            Algorithm::Sha384 => State::Sha512(SHA384_INIT),
            Algorithm::Sha512 => State::Sha512(SHA512_INIT),
        };
        Hasher { algorithm, state, rest: [0; 128], used: 0, total: 0 }
    }

    pub fn update(&mut self, mut bytes: &[u8]) {
        let size = self.algorithm.block_len();
        self.total += bytes.len() as u128;
        if self.used != 0 {
            let n = bytes.len().min(size - self.used);
            self.rest[self.used..self.used + n].copy_from_slice(&bytes[..n]);
            self.used += n;
            bytes = &bytes[n..];
            if self.used < size {
                return;
            }
            self.state.compress(&self.rest[..size]);
            self.used = 0;
        }
        let mut blocks = bytes.chunks_exact(size);
        for block in &mut blocks {
            self.state.compress(block);
        }
        let rest = blocks.remainder();
        self.rest[..rest.len()].copy_from_slice(rest);
        self.used = rest.len();
    }

    /// The digest. The first `output_len` bytes are the digest, and the other bytes have no meaning.
    pub fn finish(mut self) -> [u8; 64] {
        // The padding: a 1 bit, zero bits, and the length in bits as a big-endian integer of 8 or 16 bytes.
        let size = self.algorithm.block_len();
        self.rest[self.used] = 0x80;
        self.rest[self.used + 1..size].fill(0);
        if self.used + 1 + size / 8 > size {
            self.state.compress(&self.rest[..size]);
            self.rest.fill(0);
        }
        self.rest[size - size / 8..size].copy_from_slice(&(self.total * 8).to_be_bytes()[16 - size / 8..]);
        self.state.compress(&self.rest[..size]);
        let mut out = [0u8; 64];
        match self.state {
            State::Sha1(h) => words(&mut out, h.map(u32::to_be_bytes)),
            State::Sha256(h) => words(&mut out, h.map(u32::to_be_bytes)),
            State::Sha512(h) => words(&mut out, h.map(u64::to_be_bytes)),
        }
        out
    }
}

fn words<const W: usize, const N: usize>(out: &mut [u8; 64], words: [[u8; W]; N]) {
    for (to, from) in out.chunks_exact_mut(W).zip(words) {
        to.copy_from_slice(&from);
    }
}

const SHA1_INIT: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];

fn sha1_block(h: &mut [u32; 5], block: &[u8]) {
    let mut w = [0u32; 80];
    for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*word);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *h;
    for (i, word) in w.iter().enumerate() {
        let (f, k) = match i / 20 {
            0 => ((b & c) | (!b & d), 0x5A827999),
            1 => (b ^ c ^ d, 0x6ED9EBA1),
            2 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
            _ => (b ^ c ^ d, 0xCA62C1D6u32),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*word);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = t;
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
        *x = x.wrapping_add(y);
    }
}

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_INIT: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

fn sha256_block(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*word);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..64 {
        let [a, b, c, d, e, f, g, hh] = v;
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
    }
    for (x, y) in h.iter_mut().zip(v) {
        *x = x.wrapping_add(y);
    }
}

const K512: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc, 0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2, 0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65, 0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4, 0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df, 0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30, 0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8, 0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec, 0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178, 0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c, 0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

const SHA512_INIT: [u64; 8] =
    [0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1, 0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179];
const SHA384_INIT: [u64; 8] =
    [0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939, 0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4];

fn sha512_block(h: &mut [u64; 8], block: &[u8]) {
    let mut w = [0u64; 80];
    for (i, word) in block.as_chunks::<8>().0.iter().enumerate() {
        w[i] = u64::from_be_bytes(*word);
    }
    for i in 16..80 {
        let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
        let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..80 {
        let [a, b, c, d, e, f, g, hh] = v;
        let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K512[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
    }
    for (x, y) in h.iter_mut().zip(v) {
        *x = x.wrapping_add(y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn check(algorithm: Algorithm, message: &[u8], expected: &str) {
        assert_eq!(hex(&digest(algorithm, message)), expected.replace([' ', '\n'], ""), "{algorithm:?}");
    }

    // The messages of the examples of FIPS 180: "abc", the empty message, the message of 448 bits (896 bits for
    // the 64-bit functions), and one million times "a".
    const TWO_BLOCKS_32: &[u8] = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    const TWO_BLOCKS_64: &[u8] = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";

    #[test]
    fn sha1_gives_the_standard_vectors() {
        check(Algorithm::Sha1, b"abc", "a9993e36 4706816a ba3e2571 7850c26c 9cd0d89d");
        check(Algorithm::Sha1, b"", "da39a3ee 5e6b4b0d 3255bfef 95601890 afd80709");
        check(Algorithm::Sha1, TWO_BLOCKS_32, "84983e44 1c3bd26e baae4aa1 f95129e5 e54670f1");
        check(Algorithm::Sha1, &vec![b'a'; 1_000_000], "34aa973c d4c4daa4 f61eeb2b dbad2731 6534016f");
    }

    #[test]
    fn sha256_gives_the_standard_vectors() {
        check(Algorithm::Sha256, b"abc", "ba7816bf 8f01cfea 414140de 5dae2223 b00361a3 96177a9c b410ff61 f20015ad");
        check(Algorithm::Sha256, b"", "e3b0c442 98fc1c14 9afbf4c8 996fb924 27ae41e4 649b934c a495991b 7852b855");
        check(Algorithm::Sha256, TWO_BLOCKS_32, "248d6a61 d20638b8 e5c02693 0c3e6039 a33ce459 64ff2167 f6ecedd4 19db06c1");
        check(Algorithm::Sha256, &vec![b'a'; 1_000_000], "cdc76e5c 9914fb92 81a1c7e2 84d73e67 f1809a48 a497200e 046d39cc c7112cd0");
    }

    #[test]
    fn sha384_gives_the_standard_vectors() {
        check(Algorithm::Sha384, b"abc", "cb00753f45a35e8b b5a03d699ac65007 272c32ab0eded163 1a8b605a43ff5bed 8086072ba1e7cc23 58baeca134c825a7");
        check(Algorithm::Sha384, b"", "38b060a751ac9638 4cd9327eb1b1e36a 21fdb71114be0743 4c0cc7bf63f6e1da 274edebfe76f65fb d51ad2f14898b95b");
        check(
            Algorithm::Sha384,
            TWO_BLOCKS_64,
            "09330c33f71147e8 3d192fc782cd1b47 53111b173b3b05d2 2fa08086e3b0f712 fcc7c71a557e2db9 66c3e9fa91746039",
        );
        check(
            Algorithm::Sha384,
            &vec![b'a'; 1_000_000],
            "9d0e1809716474cb 086e834e310a4a1c ed149e9c00f24852 7972cec5704c2a5b 07b8b3dc38ecc4eb ae97ddd87f3d8985",
        );
    }

    #[test]
    fn sha512_gives_the_standard_vectors() {
        check(
            Algorithm::Sha512,
            b"abc",
            "ddaf35a193617aba cc417349ae204131 12e6fa4e89a97ea2 0a9eeee64b55d39a 2192992a274fc1a8 36ba3c23a3feebbd 454d4423643ce80e 2a9ac94fa54ca49f",
        );
        check(
            Algorithm::Sha512,
            b"",
            "cf83e1357eefb8bd f1542850d66d8007 d620e4050b5715dc 83f4a921d36ce9ce 47d0d13c5d85f2b0 ff8318d2877eec2f 63b931bd47417a81 a538327af927da3e",
        );
        check(
            Algorithm::Sha512,
            TWO_BLOCKS_64,
            "8e959b75dae313da 8cf4f72814fc143f 8f7779c6eb9f7fa1 7299aeadb6889018 501d289e4900f7e4 331b99dec4b5433a c7d329eeb6dd2654 5e96e55b874be909",
        );
        check(
            Algorithm::Sha512,
            &vec![b'a'; 1_000_000],
            "e718483d0ce76964 4e2e42c7bc15b463 8e1f98b13b204428 5632a803afa973eb de0ff244877ea60a 4cb0432ce577c31b eb009c5c2c49aa2e 4eadb217ad8cc09b",
        );
    }

    #[test]
    fn the_padding_is_correct_at_each_block_edge() {
        // 55, 56, 63, and 64 bytes: the length field fits, does not fit, and the message fills a block.
        check(Algorithm::Sha256, &[b'a'; 55], "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318");
        check(Algorithm::Sha256, &[b'a'; 56], "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a");
        check(Algorithm::Sha256, &[b'a'; 64], "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb");
        check(Algorithm::Sha1, &[b'a'; 64], "0098ba824b5c16427bd7a1122a5a442a25ec644d");
    }

    #[test]
    fn a_message_in_parts_has_the_same_digest() {
        let message: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        for algorithm in [Algorithm::Sha1, Algorithm::Sha256, Algorithm::Sha384, Algorithm::Sha512] {
            for part in [1, 3, 63, 64, 65, 127, 128, 129, 500] {
                let mut h = Hasher::new(algorithm);
                message.chunks(part).for_each(|c| h.update(c));
                assert_eq!(h.finish()[..algorithm.output_len()], digest(algorithm, &message)[..], "{algorithm:?} in parts of {part}");
            }
        }
    }
}
