//! The algorithms of the Web Cryptography API (docs/browser-design.md, section 12, "`crypto.subtle`").
//!
//! The functions are written for Gloria, because the list of third-party crates has no crate for cryptography.
//! The modules have no state of the page and no JavaScript value: `js/crypto.rs` connects them to the bindings.
//!
//! The time of a function that reads a secret key does not depend on the bits of the key and of the data: no
//! table access and no branch uses them. The module has no operation with the private key of an asymmetric
//! algorithm. The arithmetic of RSA and ECDSA (`bignum.rs`) is for public values, and it is not constant time.

pub mod aes;
pub(crate) mod bignum;
pub(crate) mod der;
pub mod ecdsa;
pub mod kdf;
pub mod mac;
pub mod rsa;

/// Compares two values without a branch on their bytes. The length is not a secret.
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    let differences = a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y));
    a.len() == b.len() && std::hint::black_box(differences) == 0
}

#[cfg(test)]
pub(crate) fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| (b as char).to_digit(16).unwrap() as u8).collect();
    digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::digest::{digest, Algorithm};

    #[test]
    fn equal_compares_each_byte_and_the_length() {
        assert!(equal(b"", b"") && equal(b"abc", b"abc"));
        assert!(!equal(b"abc", b"abd") && !equal(b"abc", b"ab") && !equal(b"", b"a"));
    }

    /// Prints the times that the costs in `js/crypto.rs` come from:
    /// `cargo test --release -p gloria --lib -- --ignored --nocapture crypto::tests::times`
    #[test]
    #[ignore = "it measures the time"]
    fn times() {
        let time = |name: &str, count: usize, f: &mut dyn FnMut()| {
            let best = (0..10).map(|_| {
                let start = std::time::Instant::now();
                f();
                start.elapsed()
            });
            println!("{name}: {:.1} ns", best.min().unwrap().as_nanos() as f64 / count as f64);
        };
        let data = vec![7; 1 << 20];
        for hash in [Algorithm::Sha1, Algorithm::Sha256, Algorithm::Sha512] {
            time(&format!("{hash:?}, a block"), data.len() / hash.block_len(), &mut || drop(digest(hash, &data)));
            time(&format!("PBKDF2 with {hash:?}, an iteration"), 10000, &mut || {
                kdf::Pbkdf2::new(hash, b"password", b"salt", 10000, 8).run(10000);
            });
        }
        for size in [16, 32] {
            let aes = aes::Aes::new(&vec![1; size]).unwrap();
            let blocks = data.len() / 16;
            time(&format!("AES-{}-CBC encryption, a block", size * 8), blocks, &mut || drop(aes.cbc_encrypt(&[0; 16], &data)));
            time(&format!("AES-{}-CBC decryption, a block", size * 8), blocks, &mut || drop(aes.cbc_decrypt(&[0; 16], &data)));
            time(&format!("AES-{}-CTR, a block", size * 8), blocks, &mut || drop(aes.ctr(&[0; 16], 64, &data)));
            time(&format!("AES-{}-GCM, a block", size * 8), blocks, &mut || drop(aes.gcm_encrypt(&[0; 12], &[], 16, &data)));
        }
        for bits in [1024, 2048, 4096, 16384] {
            let key = rsa::PublicKey::new(&vec![0xFF; bits / 8], &[1, 0, 1]).unwrap();
            time(&format!("RSA with {bits} bits, the exponent 65537"), 1, &mut || assert!(!key.verify_pkcs1(Algorithm::Sha256, b"", &vec![1; bits / 8])));
        }
        let key = ecdsa::PublicKey::from_raw(&unhex("0460FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB67903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299")).unwrap();
        time("ECDSA with P-256", 1, &mut || assert!(!key.verify(Algorithm::Sha256, b"", &[1; 64])));
    }
}
