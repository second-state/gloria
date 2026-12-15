//! The operations of RSA with a public key (RFC 8017): the encryption of RSAES-OAEP, and the verification of
//! RSASSA-PKCS1-v1_5 and of RSASSA-PSS.
//!
//! The module has no operation with a private key.

use super::bignum::{self, Modulus};
use super::der;
use crate::js::digest::{digest, Algorithm};

/// The limits for a key of a script. The time of an operation grows with the square of the size of the modulus and
/// with the size of the exponent.
pub const MIN_BITS: usize = 512;
pub const MAX_BITS: usize = 16384;
/// The exponent has at most this number of bits. Each usual key has the exponent 3 or 65537.
pub const MAX_EXPONENT_BITS: usize = 33;

/// The modulus and the exponent, big-endian, without leading zeros.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
}

impl PublicKey {
    /// `None` if the numbers are not a public key, or if they are outside of the limits.
    pub fn new(n: &[u8], e: &[u8]) -> Option<PublicKey> {
        let (n, e) = (bignum::strip(n), bignum::strip(e));
        let odd = |x: &[u8]| x.last().is_some_and(|b| b & 1 == 1);
        let ok = (MIN_BITS..=MAX_BITS).contains(&bignum::bit_len(n)) && (2..=MAX_EXPONENT_BITS).contains(&bignum::bit_len(e)) && odd(n) && odd(e);
        ok.then(|| PublicKey { n: n.to_vec(), e: e.to_vec() })
    }

    pub fn from_spki(spki: &[u8]) -> Option<PublicKey> {
        let (oid, parameters, key) = der::public_key(spki)?;
        if oid != der::RSA_ENCRYPTION || der::only(parameters, der::NULL) != Some(&[]) {
            return None;
        }
        let mut numbers = der::only(key, der::SEQUENCE)?;
        let (n, e) = (der::unsigned(&mut numbers)?, der::unsigned(&mut numbers)?);
        if !numbers.is_empty() {
            return None;
        }
        PublicKey::new(n, e)
    }

    pub fn to_spki(&self) -> Vec<u8> {
        let key = der::value(der::SEQUENCE, &[&der::integer(&self.n), &der::integer(&self.e)]);
        der::write_public_key(&[&der::value(der::OID, &[der::RSA_ENCRYPTION]), &der::value(der::NULL, &[])], &key)
    }

    pub fn bits(&self) -> usize {
        bignum::bit_len(&self.n)
    }

    /// `x` to the power `e` modulo `n`, with the length of the modulus. `None` if `x` is not less than `n`.
    fn raise(&self, x: &[u8]) -> Option<Vec<u8>> {
        let limbs = self.n.len().div_ceil(8);
        let x = bignum::from_bytes(x, limbs)?;
        let m = Modulus::new(bignum::from_bytes(&self.n, limbs)?);
        if !bignum::less(&x, &m.n) {
            return None;
        }
        let e = bignum::from_bytes(&self.e, 1)?;
        Some(bignum::to_bytes(&m.leave(&m.pow(&m.enter(&x), &e)), self.n.len()))
    }

    /// RSAES-OAEP (RFC 8017, section 7.1.1). The mask function is MGF1 with the same hash. `seed` has the length
    /// of the digest, and it must be random. `None` if the message is too long for the key.
    pub fn oaep_encrypt(&self, hash: Algorithm, label: &[u8], seed: &[u8], message: &[u8]) -> Option<Vec<u8>> {
        let size = hash.output_len();
        let room = self.n.len().checked_sub(2 * size + 2)?;
        if message.len() > room || seed.len() != size {
            return None;
        }
        let mut db = digest(hash, label);
        db.resize(size + room - message.len(), 0);
        db.push(1);
        db.extend_from_slice(message);
        mask(hash, seed, &mut db);
        let mut seed = seed.to_vec();
        mask(hash, &db, &mut seed);
        self.raise(&[&[0], &seed[..], &db].concat())
    }

    /// RSASSA-PKCS1-v1_5 (RFC 8017, section 8.2.2). The function makes the only valid text and compares it.
    pub fn verify_pkcs1(&self, hash: Algorithm, message: &[u8], signature: &[u8]) -> bool {
        // The DigestInfo before the digest (section 9.2, note 1).
        let prefix: &[u8] = match hash {
            Algorithm::Sha1 => &[0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2B, 0x0E, 0x03, 0x02, 0x1A, 0x05, 0x00, 0x04, 0x14],
            Algorithm::Sha256 => &[0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20],
            Algorithm::Sha384 => &[0x30, 0x41, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30],
            Algorithm::Sha512 => &[0x30, 0x51, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40],
        };
        let k = self.n.len();
        let end = [&[0], prefix, &digest(hash, message)].concat();
        // The padding has 8 bytes or more.
        if signature.len() != k || k < end.len() + 10 {
            return false;
        }
        let mut expected = vec![0xFF; k - end.len()];
        expected[..2].copy_from_slice(&[0, 1]);
        expected.extend_from_slice(&end);
        self.raise(signature).is_some_and(|text| text == expected)
    }

    /// RSASSA-PSS (RFC 8017, section 8.1.2) with MGF1 and the same hash.
    pub fn verify_pss(&self, hash: Algorithm, salt_len: usize, message: &[u8], signature: &[u8]) -> bool {
        if signature.len() != self.n.len() {
            return false;
        }
        let Some(text) = self.raise(signature) else { return false };
        // The encoded message has one bit less than the modulus.
        let bits = self.bits() - 1;
        let (high, text) = text.split_at(text.len() - bits.div_ceil(8));
        let size = hash.output_len();
        let Some(room) = text.len().checked_sub(size + 2).and_then(|r| r.checked_sub(salt_len)) else { return false };
        let [middle @ .., 0xBC] = text else { return false };
        let (masked, h) = middle.split_at(middle.len() - size);
        let unused = 0xFFu8.checked_shl(8 - (8 * text.len() - bits) as u32).unwrap_or(0);
        if high.iter().any(|b| *b != 0) || masked[0] & unused != 0 {
            return false;
        }
        let mut db = masked.to_vec();
        mask(hash, h, &mut db);
        db[0] &= !unused;
        if db[..room].iter().any(|b| *b != 0) || db[room] != 1 {
            return false;
        }
        digest(hash, &[&[0; 8], &digest(hash, message)[..], &db[room + 1..]].concat()) == h
    }
}

/// Adds the mask MGF1 of `seed` to `data` (RFC 8017, appendix B.2.1).
fn mask(hash: Algorithm, seed: &[u8], data: &mut [u8]) {
    for (i, part) in data.chunks_mut(hash.output_len()).enumerate() {
        let block = digest(hash, &[seed, &(i as u32).to_be_bytes()].concat());
        for (x, m) in part.iter_mut().zip(block) {
            *x ^= m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::unhex;
    use super::*;

    const MESSAGE: &[u8] = b"The message of Gloria";
    /// Two keys that OpenSSL 4.1.1 made for this test: 1025 bits with the exponent 65537, and 2048 bits with the
    /// exponent 3. The encoded message of PSS has one byte less than the modulus of the first key.
    const KEY_1025: &str = "30819f300d06092a864886f70d010101050003818d003081890281810191f8727fc4979dc466404c73441577f2381b941dbd773031439db05d16fe6f6828f044e8b85fead345a02a2e32d04377e74c2b5e0fde9b0b8f685016306eac3ed2c65787fa606f330ae15d6be2204cbb36b5b4d687cde78e154a70d6b6798eb3d93d47d044067e9088e6599116631abecae457a2eb1556752dc7dc788e37f6510203010001";
    const KEY_2048: &str = "30820120300d06092a864886f70d01010105000382010d00308201080282010100aefcdd1eebe694dc511f3e2e78e42261b5c7a60b5f7e22ae2f70fb08ad20d569b351a7c8fa183ea93e4c6b91abce34a094797fa2e377aba8b55f55c89c8afe604a6631d633ab81632c754d05f0f8d2132d26989320fbbd4bbffe26de7e6eed8613db6e648cf9dc8296fc826fc6a4ebf8c8583ae790f474eedbe11a9c600e012229a544fd849e401d920994fda7709df7175dbd8ac4a77a2811e85dc808d3f992dfa5358e341eb693ae6af0f78d489d3ab0d8d5f196305e670fd5d0ab987760b7891c9800dd052ee418c76bbc40e775392aada351fc7c7fb54a2d66b32574bf6a318f6e6ec0d6d02eeb4ec48326e5624c6ee5d1a29731930fedb76493b88aaaa5020103";

    fn key(spki: &str) -> PublicKey {
        PublicKey::from_spki(&unhex(spki)).unwrap()
    }

    /// A change of each byte of the signature, and of the message, makes the signature false.
    fn check(verify: impl Fn(&[u8], &[u8]) -> bool, message: &[u8], signature: &[u8]) {
        assert!(verify(message, signature));
        assert!(!verify(&[message, b"x"].concat(), signature));
        assert!(!verify(message, &signature[1..]));
        assert!(!verify(message, &[&[0], signature].concat()));
        for i in (0..signature.len()).step_by(7) {
            let mut bad = signature.to_vec();
            bad[i] ^= 1;
            assert!(!verify(message, &bad));
        }
        assert!(!verify(message, &vec![0; signature.len()]));
        assert!(!verify(message, &vec![0xFF; signature.len()]));
    }

    // The test vectors of PKCS #1 v2.1 of RSA Laboratories, `oaep-vect.txt`, examples 1.1 and 1.2.
    #[test]
    fn oaep_gives_the_vectors_of_rsa_laboratories() {
        let n = "a8b3b284af8eb50b387034a860f146c4919f318763cd6c5598c8ae4811a1e0abc4c7e0b082d693a5e7fced675cf4668512772c0cbc64a742c6c630f533c8cc72f62ae833c40bf25842e984bb78bdbf97c0107d55bdb662f5c4e0fab9845cb5148ef7392dd3aaff93ae1e6b667bb3d4247616d4f5ba10d4cfd226de88d39f16fb";
        let key = PublicKey::new(&unhex(n), &[1, 0, 1]).unwrap();
        for (message, seed, cipher) in [
            (
                "6628194e12073db03ba94cda9ef9532397d50dba79b987004afefe34",
                "18b776ea21069d69776a33e96bad48e1dda0a5ef",
                "354fe67b4a126d5d35fe36c777791a3f7ba13def484e2d3908aff722fad468fb21696de95d0be911c2d3174f8afcc201035f7b6d8e69402de5451618c21a535fa9d7bfc5b8dd9fc243f8cf927db31322d6e881eaa91a996170e657a05a266426d98c88003f8477c1227094a0d9fa1e8c4024309ce1ecccb5210035d47ac72e8a",
            ),
            (
                "750c4047f547e8e41411856523298ac9bae245efaf1397fbe56f9dd5",
                "0cc742ce4a9b7f32f951bcb251efd925fe4fe35f",
                "640db1acc58e0568fe5407e5f9b701dff8c3c91e716c536fc7fcec6cb5b71c1165988d4a279e1577d730fc7a29932e3f00c81515236d8d8e31017a7a09df4352d904cdeb79aa583adcc31ea698a4c05283daba9089be5491f67c1a4ee48dc74bbbe6643aef846679b4cb395a352d5ed115912df696ffe0702932946d71492b44",
            ),
        ] {
            assert_eq!(key.oaep_encrypt(Algorithm::Sha1, b"", &unhex(seed), &unhex(message)).unwrap(), unhex(cipher));
        }
        // The key has room for 128 - 2 * 20 - 2 bytes.
        assert!(key.oaep_encrypt(Algorithm::Sha1, b"", &[0; 20], &[0; 86]).is_some());
        assert!(key.oaep_encrypt(Algorithm::Sha1, b"", &[0; 20], &[0; 87]).is_none());
        assert!(key.oaep_encrypt(Algorithm::Sha512, b"", &[0; 64], &[]).is_none());
    }

    // RFC 7515, appendix A.2: a JSON Web Signature with RS256. The numbers are the base64url texts of the RFC.
    #[test]
    fn pkcs1_accepts_the_signature_of_rfc_7515() {
        let n = "a1f8160ae2e3c9b465ce8d2d656263362b927dbe29e1f02477fc1625cc90a136e38bd93497c5b6ea63dd7711e67c7429f956b0fb8a8f089adc4b69893cc1333f53edd019b87784252fec914fe4857769594bea4280d32c0f55bf62944f130396bc6e9bdf6ebdd2bda3678eeca0c668f701b38dbffb38c8342ce2fe6d27fade4a5a4874979dd4b9cf9adec4c75b05852c2c0f5ef8a5c1750392f944e8ed64c110c6b647609aa4783aeb9c6c9ad755313050638b83665c6f6f7a82a396702a1f641b82d3ebf2392219491fb686872c5716f50af8358d9a8b9d17c340728f7f87d89a18d8fcab67ad84590c2ecf759339363c07034d6f606f9e21e05456cae5e9a1";
        let signature = "702e218943e88fd11eb5d82dbf7845f34106ae1b81fff7731116add1717d83656d420afd3c96eedd73a2663e5166687b000b87226e0187ed1073f945e582adfcef16d85a798ee8c66ddb3db8975b17d09402beedd5d9d97007108db28160d5f8040ca7445762b81fbe7ff9d92e0ae76f24f25b33bbe6f44ae61eb1040acb20044d3ef9128ed40130795bd4bd3b41eecad066ab651981fde48df77f372dc38b9fafdd3befb18b5da3cc3c2eb02f9e3a41d612caad15911273a05f23b9e838faaf849d698429ef5a1e88798236c3d40e604522a544c8f27a7a2db80663d16cf7caea56de405cb2215a45b2c25566b55ac1a748a070dfc8a32a469543d019eefb47";
        let key = PublicKey::new(&unhex(n), &[1, 0, 1]).unwrap();
        let text = b"eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
        check(|m, s| key.verify_pkcs1(Algorithm::Sha256, m, s), text, &unhex(signature));
    }

    // The signatures that OpenSSL 4.1.1 made with the keys above (`openssl dgst -sign`).
    #[test]
    fn pkcs1_accepts_the_signatures_of_openssl() {
        for (spki, hash, signature) in [
            (KEY_1025, Algorithm::Sha1, "0116713df9901277400c3e6f2c319cb4f681f3a0666b2c26e5c8cf62b8598af5ab7069fab89d1a4948219d307133bb3f4f1ec8fbed23901decd5c93a0b3f98611c1e7e40982ce75b802eb1f159f32dd33ea856854d77c70bdf2fd92168ce10a1c591c5ae82140efa5cd8166223950074c22a1854368acbae57b7ed4561aa0044bf"),
            (KEY_1025, Algorithm::Sha256, "007a83a6cded8aa4c88393296e7a088163adecec35f73d6daa9fa7b84f2cac2b18f4b966d75afde34c6a570a0604b2d8f94e73c6ef9d49e901cd31f73527c6d4f5f0232c960af39e178a6c287f7a7055b9fff98939ac7925e8f178fe4db6cdec386713240717a56f5be2f7861d77b30910c52f3fd4c23225eefa8cfa48d35d3a08"),
            (KEY_1025, Algorithm::Sha384, "014a629077e296552bb8e158e9c965bc372b500b7c5d1d283544ecee7569d4c60ad828101d6e45c135b14efc3740dc1752ec7a293b0498a5125b26f362fb14036585def77279f329473361d03762a955b70cabb98d24a8ce40e76deaf182e01f3dc993e47eb2753b243f339cb32d20940b89705970295c048d91c76f52baa58272"),
            (KEY_1025, Algorithm::Sha512, "00dfdc428ab68aba77e97f6b01cfc07573eca1cb3a64d8e139a9a266ba5a662da0d755532bb1b37d4a64b118b0db6e374f78445c42fcdde9ec3f0e8721c16fc0852ce869aadd55c50984e9d6c58b049ea0d040ebe0caecbe229fc53e852171ceeded640e74e99845b320164400ef2e791744282d9ecf3c3969381e8015a11184e3"),
            (KEY_2048, Algorithm::Sha512, "222bffa71d779165a02b1f82ff72b5806e5a07d2bd8bdad711f0a5f5220a1b79eff336881a7d26c4c8fd444ffc5249ad33e32d0111c9c6842fbc11a14fd1ac1d9c85af9793d91706860ba25f766136f13f84033feb0470b2140b073c803ddbcc296c82fae12a8b40cf72386c9bab75904e1b6f4cd64ae3f9ca51e653f873158552dc3f498a33707a9a424bf9bd089553179518a7df2bc8f7ccd87be455da296d1fb9510196275fe507e33629065ed2565a07f013fe9c3c8e62ed99ab4933146c0aa5e390ab98fd99495b0dab4c520065debb39f43a5cb264e01dd9b3f62ee40acf5725ed208a15cbbe3265793c3763bb1e65663b67fc0a81d8ce9dd03bd6e097"),
        ] {
            let key = key(spki);
            check(|m, s| key.verify_pkcs1(hash, m, s), MESSAGE, &unhex(signature));
            let other = if hash == Algorithm::Sha256 { Algorithm::Sha1 } else { Algorithm::Sha256 };
            assert!(!key.verify_pkcs1(other, MESSAGE, &unhex(signature)));
        }
    }

    // The test vectors of PKCS #1 v2.1 of RSA Laboratories, `pss-vect.txt`, example 1.1.
    #[test]
    fn pss_accepts_the_signature_of_rsa_laboratories() {
        let n = "a56e4a0e701017589a5187dc7ea841d156f2ec0e36ad52a44dfeb1e61f7ad991d8c51056ffedb162b4c0f283a12a88a394dff526ab7291cbb307ceabfce0b1dfd5cd9508096d5b2b8b6df5d671ef6377c0921cb23c270a70e2598e6ff89d19f105acc2d3f0cb35f29280e1386b6f64c4ef22e1e1f20d0ce8cffb2249bd9a2137";
        let message = "cdc87da223d786df3b45e0bbbc721326d1ee2af806cc315475cc6f0d9c66e1b62371d45ce2392e1ac92844c310102f156a0d8d52c1f4c40ba3aa65095786cb769757a6563ba958fed0bcc984e8b517a3d5f515b23b8a41e74aa867693f90dfb061a6e86dfaaee64472c00e5f20945729cbebe77f06ce78e08f4098fba41f9d6193c0317e8b60d4b6084acb42d29e3808a3bc372d85e331170fcbf7cc72d0b71c296648b3a4d10f416295d0807aa625cab2744fd9ea8fd223c42537029828bd16be02546f130fd2e33b936d2676e08aed1b73318b750a0167d0";
        let signature = "9074308fb598e9701b2294388e52f971faac2b60a5145af185df5287b5ed2887e57ce7fd44dc8634e407c8e0e4360bc226f3ec227f9d9e54638e8d31f5051215df6ebb9c2f9579aa77598a38f914b5b9c1bd83c4e2f9f382a0d0aa3542ffee65984a601bc69eb28deb27dca12c82c2d4c3f66cd500f1ff2b994d8a4e30cbb33c";
        let key = PublicKey::new(&unhex(n), &[1, 0, 1]).unwrap();
        check(|m, s| key.verify_pss(Algorithm::Sha1, 20, m, s), &unhex(message), &unhex(signature));
        for salt in [0, 19, 21, 106, 107, u32::MAX as usize] {
            assert!(!key.verify_pss(Algorithm::Sha1, salt, &unhex(message), &unhex(signature)));
        }
    }

    // The signatures that OpenSSL 4.1.1 made with the keys above.
    #[test]
    fn pss_accepts_the_signatures_of_openssl() {
        for (spki, hash, salt, signature) in [
            (KEY_1025, Algorithm::Sha256, 32, "013ea92ff4a9a8278ceb920d2e69f13f84c7e52fdbd5d63ef910b5704f7a717fac0d680516638e6946a45e2a3bb55766c6d8b2185092af90f0329d259bdfbf43d600fdd56d0ca040c2b68437154b68fe3d017c1424fa0060546820f3c0bb2356f8e803b33e9a672e8dd7a25a00a21d018b14d49751ab8c7fbfae7686381ecf9ea9"),
            (KEY_2048, Algorithm::Sha384, 0, "505e3b4fd4713aa986f15fe3d055336d20b73fe20cab17d6ce068964f435b89db97120f28276da7930f5eb7c49bb1306d2ab0a1d76456366bf5e77557cf1b5496f7cade7dcc1d4073408f551a3d5a4e685b41e567042fe42061181769ebd67f51a0d33a6eda954cc2a7f997aa33a7e5a5f6be6c908df5450e22cbe14c107cdf4b91afe43f2d99c53efbe441615fdd9b998212f898108ac99d5a55af99a5bda322cb95b2d65ffb0b7e0683a60e669188a4a44bffdac1fa2170eb36d0a48f68afcb3a072eef23abf1cc10471222544a6306abfd278d01f58bbc575129d985e02de81853a5b039b608a6ad632e5b5a53552dd490ac6740cd1df8cea970f34c83e98"),
        ] {
            let key = key(spki);
            check(|m, s| key.verify_pss(hash, salt, m, s), MESSAGE, &unhex(signature));
        }
    }

    #[test]
    fn a_key_goes_into_a_spki_and_comes_back() {
        for spki in [KEY_1025, KEY_2048] {
            assert_eq!(key(spki).to_spki(), unhex(spki));
        }
        assert_eq!((key(KEY_1025).bits(), key(KEY_2048).bits()), (1025, 2048));
        // A text with a bad byte is not a key, or it is another key. No text stops the reader.
        let good = unhex(KEY_1025);
        for i in 0..good.len() {
            assert!(PublicKey::from_spki(&good[..i]).is_none());
            for x in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut bad = good.clone();
                bad[i] = x;
                let _ = PublicKey::from_spki(&bad);
            }
        }
        assert!(PublicKey::from_spki(&[good, vec![0]].concat()).is_none());
    }

    #[test]
    fn a_key_has_limits() {
        let n = |bits: usize| {
            let mut n = vec![0xFF; bits.div_ceil(8)];
            n[0] >>= n.len() * 8 - bits;
            n
        };
        for (bits, e, ok) in [
            (MIN_BITS, &[3][..], true),
            (MIN_BITS - 1, &[3], false),
            (MAX_BITS, &[3], true),
            (MAX_BITS + 1, &[3], false),
            (1024, &[1], false),
            (1024, &[0], false),
            (1024, &[], false),
            (1024, &[4], false),
            (1024, &[0, 0, 1, 0, 1], true),
            (1024, &[1, 0xFF, 0xFF, 0xFF, 0xFF], true),
            (1024, &[2, 0, 0, 0, 1], false),
        ] {
            assert_eq!(PublicKey::new(&n(bits), e).is_some(), ok, "{bits} bits, the exponent {e:?}");
        }
        let mut even = n(1024);
        even[127] = 0xFE;
        assert!(PublicKey::new(&even, &[3]).is_none());
        // The largest key works.
        let largest = PublicKey::new(&n(MAX_BITS), &[1, 0, 0, 0, 1]).unwrap();
        assert!(!largest.verify_pkcs1(Algorithm::Sha256, MESSAGE, &vec![1; MAX_BITS / 8]));
    }
}
