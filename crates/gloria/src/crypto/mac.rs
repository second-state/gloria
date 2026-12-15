//! HMAC (RFC 2104, FIPS 198-1).

use crate::js::digest::{digest, Algorithm, Hasher};

/// A copy of an HMAC keeps the state after the two blocks of the key: PBKDF2 copies it for each iteration.
#[derive(Clone)]
pub struct Hmac {
    inner: Hasher,
    outer: Hasher,
    len: usize,
}

impl Hmac {
    pub fn new(algorithm: Algorithm, key: &[u8]) -> Hmac {
        let size = algorithm.block_len();
        let mut block = [0u8; 128];
        if key.len() > size {
            block[..algorithm.output_len()].copy_from_slice(&digest(algorithm, key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let start = |pad: u8| {
            let mut h = Hasher::new(algorithm);
            h.update(&block.map(|b| b ^ pad)[..size]);
            h
        };
        Hmac { inner: start(0x36), outer: start(0x5C), len: algorithm.output_len() }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    /// The MAC. The first bytes are the MAC (`Algorithm::output_len`), and the other bytes have no meaning.
    pub fn finish(mut self) -> [u8; 64] {
        self.outer.update(&self.inner.finish()[..self.len]);
        self.outer.finish()
    }
}

/// The MAC of a message.
pub fn hmac(algorithm: Algorithm, key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut h = Hmac::new(algorithm, key);
    parts.iter().for_each(|p| h.update(p));
    h.finish()[..algorithm.output_len()].to_vec()
}

#[cfg(test)]
mod tests {
    use super::super::unhex;
    use super::*;

    // RFC 4231, section 4: the test cases 1, 2, 3, 4, 6, and 7, and the test case 5 with its short MAC.
    #[test]
    fn hmac_gives_the_vectors_of_rfc_4231() {
        let long = [0xAA; 131];
        let counting: Vec<u8> = (1..=25).collect();
        let larger = b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.";
        let cases: &[(&[u8], &[u8], &str, &str, &str)] = &[
            (
                &[0x0B; 20],
                b"Hi There",
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
                "afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59cfaea9ea9076ede7f4af152e8b2fa9cb6",
                "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
                "af45d2e376484031617f78d2b58a6b1b9c7ef464f5a01b47e42ec3736322445e8e2240ca5e69e2c78b3239ecfab21649",
                "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737",
            ),
            (
                &[0xAA; 20],
                &[0xDD; 50],
                "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
                "88062608d3e6ad8a0aa2ace014c8a86f0aa635d947ac9febe83ef4e55966144b2a5ab39dc13814b94e3ab6e101a34f27",
                "fa73b0089d56a284efb0f0756c890be9b1b5dbdd8ee81a3655f83e33b2279d39bf3e848279a722c806b485a47e67c807b946a337bee8942674278859e13292fb",
            ),
            (
                &counting,
                &[0xCD; 50],
                "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
                "3e8a69b7783c25851933ab6290af6ca77a9981480850009cc5577c6e1f573b4e6801dd23c4a7d679ccf8a386c674cffb",
                "b0ba465637458c6990e5a8c5f61d4af7e576d97ff94b872de76f8050361ee3dba91ca5c11aa25eb4d679275cc5788063a5f19741120c4f2de2adebeb10a298dd",
            ),
            (&[0x0C; 20], b"Test With Truncation", "a3b6167473100ee06e0c796c2955552b", "3abf34c3503b2a23a46efc619baef897", "415fad6271580a531d4179bc891d87a6"),
            (
                &long,
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
                "4ece084485813e9088d2c63a041bc5b44f9ef1012a2b588f3cd11f05033ac4c60c2ef6ab4030fe8296248df163f44952",
                "80b24263c7c1a3ebb71493c1dd7be8b49b46d1f41b4aeec1121b013783f8f3526b56d037e05f2598bd0fd2215d6a1e5295e64f73f63f0aec8b915a985d786598",
            ),
            (
                &long,
                larger,
                "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
                "6617178e941f020d351e2f254e8fd32c602420feb0b8fb9adccebb82461e99c5a678cc31e799176d3860e6110c46523e",
                "e37b6a775dc87dbaa4dfa9f96e5e3ffddebd71f8867289865df5a32d20cdc944b6022cac3c4982b10d5eeb55c3e4de15134676fb6de0446065c97440fa8c6a58",
            ),
        ];
        for (key, data, sha256, sha384, sha512) in cases {
            for (algorithm, expected) in [(Algorithm::Sha256, sha256), (Algorithm::Sha384, sha384), (Algorithm::Sha512, sha512)] {
                let expected = unhex(expected);
                assert_eq!(hmac(algorithm, key, &[data])[..expected.len()], expected[..], "{algorithm:?}");
            }
        }
    }

    // RFC 2202, section 3, test cases 2 and 6.
    #[test]
    fn hmac_with_sha_1_gives_the_vectors_of_rfc_2202() {
        assert_eq!(hmac(Algorithm::Sha1, b"Jefe", &[b"what do ya want ", b"for nothing?"]), unhex("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"));
        assert_eq!(hmac(Algorithm::Sha1, &[0xAA; 80], &[b"Test Using Larger Than Block-Size Key - Hash Key First"]), unhex("aa4ae5e15272d00e95705637ce8a3b55ed402112"));
    }
}
