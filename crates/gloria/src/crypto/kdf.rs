//! The key derivation functions HKDF (RFC 5869) and PBKDF2 (RFC 8018, section 5.2).

use super::mac::{hmac, Hmac};
use crate::js::digest::Algorithm;

/// HKDF. `None` if the result needs more than 255 blocks.
pub fn hkdf(algorithm: Algorithm, secret: &[u8], salt: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    if len > 255 * algorithm.output_len() {
        return None;
    }
    let key = hmac(algorithm, salt, &[secret]);
    let mut out = Vec::new();
    let mut last = Vec::new();
    for n in 1..=len.div_ceil(algorithm.output_len()) {
        last = hmac(algorithm, &key, &[&last, info, &[n as u8]]);
        out.extend_from_slice(&last);
    }
    out.truncate(len);
    Some(out)
}

/// A run of PBKDF2 with HMAC that can stop after a number of iterations and continue.
pub struct Pbkdf2 {
    algorithm: Algorithm,
    mac: Hmac,
    /// The MAC with the salt as its input. The salt does not count again for each block: it can be long.
    salted: Hmac,
    iterations: u32,
    len: usize,
    out: Vec<u8>,
    /// The state of the current block: the iterations that are done, the last MAC, and the sum.
    done: u32,
    last: [u8; 64],
    sum: [u8; 64],
}

impl Pbkdf2 {
    /// `iterations` is 1 or more, and `len` is at most (2^32 - 1) blocks.
    pub fn new(algorithm: Algorithm, password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Pbkdf2 {
        let mac = Hmac::new(algorithm, password);
        let mut salted = mac.clone();
        salted.update(salt);
        Pbkdf2 { algorithm, mac, salted, iterations, len, out: Vec::new(), done: 0, last: [0; 64], sum: [0; 64] }
    }

    /// Calculates at most `budget` iterations. The result is the number of iterations that it calculated.
    pub fn run(&mut self, budget: u32) -> u32 {
        let size = self.algorithm.output_len();
        let mut left = budget;
        while left > 0 && self.out.len() < self.len {
            if self.done == 0 {
                let mut mac = self.salted.clone();
                mac.update(&((self.out.len() / size) as u32 + 1).to_be_bytes());
                self.last = mac.finish();
                self.sum = self.last;
                self.done = 1;
                left -= 1;
            }
            let n = left.min(self.iterations - self.done);
            for _ in 0..n {
                let mut mac = self.mac.clone();
                mac.update(&self.last[..size]);
                self.last = mac.finish();
                for (x, y) in self.sum.iter_mut().zip(&self.last) {
                    *x ^= y;
                }
            }
            left -= n;
            self.done += n;
            if self.done == self.iterations {
                self.out.extend_from_slice(&self.sum[..size.min(self.len - self.out.len())]);
                self.done = 0;
            }
        }
        budget - left
    }

    /// The derived bytes, if the run is at its end.
    pub fn result(&self) -> Option<&[u8]> {
        (self.out.len() == self.len).then_some(&self.out)
    }

    /// The bytes of memory that the run holds.
    pub fn size(&self) -> usize {
        std::mem::size_of::<Pbkdf2>() + self.out.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::super::unhex;
    use super::*;

    fn pbkdf2(algorithm: Algorithm, password: &[u8], salt: &[u8], iterations: u32, len: usize, part: u32) -> Vec<u8> {
        let mut run = Pbkdf2::new(algorithm, password, salt, iterations, len);
        while run.result().is_none() {
            assert!(run.run(part) > 0);
        }
        run.result().unwrap().to_vec()
    }

    // RFC 6070, section 2. The vector with 16777216 iterations is not here: it needs too much time.
    #[test]
    fn pbkdf2_gives_the_vectors_of_rfc_6070() {
        for (password, salt, iterations, expected) in [
            (&b"password"[..], &b"salt"[..], 1, "0c60c80f961f0e71f3a9b524af6012062fe037a6"),
            (b"password", b"salt", 2, "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"),
            (b"password", b"salt", 4096, "4b007901b765489abead49d926f721d065a429c1"),
            (b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"),
            (b"pass\0word", b"sa\0lt", 4096, "56fa6aa75548099dcc37d7f03425e0c3"),
        ] {
            let expected = unhex(expected);
            for part in [1, 7, 1000, u32::MAX] {
                assert_eq!(pbkdf2(Algorithm::Sha1, password, salt, iterations, expected.len(), part), expected);
            }
        }
    }

    // RFC 7914, section 11.
    #[test]
    fn pbkdf2_gives_the_vectors_of_rfc_7914() {
        assert_eq!(
            pbkdf2(Algorithm::Sha256, b"passwd", b"salt", 1, 64, 1),
            unhex("55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783")
        );
        assert_eq!(
            pbkdf2(Algorithm::Sha256, b"Password", b"NaCl", 80000, 64, 9999),
            unhex("4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56a1d425a1225833549adb841b51c9b3176a272bdebba1d078478f62b397f33c8d")
        );
    }

    // RFC 5869, appendix A: the test cases 1, 2, 3, 4, and 7.
    #[test]
    fn hkdf_gives_the_vectors_of_rfc_5869() {
        let range = |a: u8, b: u8| (a..=b).collect::<Vec<u8>>();
        let cases: &[(Algorithm, Vec<u8>, Vec<u8>, Vec<u8>, &str)] = &[
            (Algorithm::Sha256, vec![0x0B; 22], range(0, 12), range(0xF0, 0xF9), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"),
            (
                Algorithm::Sha256,
                range(0, 0x4F),
                range(0x60, 0xAF),
                range(0xB0, 0xFF),
                "b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71cc30c58179ec3e87c14c01d5c1f3434f1d87",
            ),
            (Algorithm::Sha256, vec![0x0B; 22], vec![], vec![], "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"),
            (Algorithm::Sha1, vec![0x0B; 11], range(0, 12), range(0xF0, 0xF9), "085a01ea1b10f36933068b56efa5ad81a4f14b822f5b091568a9cdd4f155fda2c22e422478d305f3f896"),
            (Algorithm::Sha1, vec![0x0C; 22], vec![], vec![], "2c91117204d745f3500d636a62f64f0ab3bae548aa53d423b0d1f27ebba6f5e5673a081d70cce7acfc48"),
        ];
        for (algorithm, secret, salt, info, expected) in cases {
            let expected = unhex(expected);
            assert_eq!(hkdf(*algorithm, secret, salt, info, expected.len()).unwrap(), expected);
        }
        assert!(hkdf(Algorithm::Sha256, b"", b"", b"", 255 * 32).is_some());
        assert!(hkdf(Algorithm::Sha256, b"", b"", b"", 255 * 32 + 1).is_none());
    }
}
