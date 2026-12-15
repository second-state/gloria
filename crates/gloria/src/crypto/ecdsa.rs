//! The verification of an ECDSA signature with the curve P-256 (FIPS 186-5, section 6.4.2; SP 800-186).
//!
//! Each value of a verification is public, so the module has branches on them. The module has no operation with a
//! private key.

use super::bignum::{self, Modulus, Num};
use super::der;
use crate::js::digest::{digest, Algorithm};

const P: [u64; 4] = [0xFFFF_FFFF_FFFF_FFFF, 0x0000_0000_FFFF_FFFF, 0, 0xFFFF_FFFF_0000_0001];
const N: [u64; 4] = [0xF3B9_CAC2_FC63_2551, 0xBCE6_FAAD_A717_9E84, 0xFFFF_FFFF_FFFF_FFFF, 0xFFFF_FFFF_0000_0000];
const B: [u64; 4] = [0x3BCE_3C3E_27D2_604B, 0x651D_06B0_CC53_B0F6, 0xB3EB_BD55_7698_86BC, 0x5AC6_35D8_AA3A_93E7];
const GX: [u64; 4] = [0xF4A1_3945_D898_C296, 0x7703_7D81_2DEB_33A0, 0xF8BC_E6E5_63A4_40F2, 0x6B17_D1F2_E12C_4247];
const GY: [u64; 4] = [0xCBB6_4068_37BF_51F5, 0x2BCE_3357_6B31_5ECE, 0x8EE7_EB4A_7C0F_9E16, 0x4FE3_42E2_FE1A_7F9B];

/// A point of the curve with the coordinates as 32 big-endian bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

/// A point in Jacobian coordinates (x / z^2, y / z^3), in Montgomery form. `z` is 0 for the point at infinity.
#[derive(Clone)]
struct Point {
    x: Num,
    y: Num,
    z: Num,
}

impl PublicKey {
    /// `None` if the point is not on the curve. The order of the curve is a prime, so each such point is valid.
    pub fn new(x: &[u8], y: &[u8]) -> Option<PublicKey> {
        let key = PublicKey { x: x.try_into().ok()?, y: y.try_into().ok()? };
        let f = Modulus::new(P.to_vec());
        let point = key.point(&f)?;
        // y^2 = x^3 - 3x + b
        let three = f.enter(&[3, 0, 0, 0]);
        let right = f.add(&f.mul(&point.x, &f.sub(&f.mul(&point.x, &point.x), &three)), &f.enter(&B));
        (f.mul(&point.y, &point.y) == right).then_some(key)
    }

    /// The uncompressed point format (SEC 1, section 2.3.4). The compressed format is not implemented.
    pub fn from_raw(bytes: &[u8]) -> Option<PublicKey> {
        match bytes {
            [4, rest @ ..] if rest.len() == 64 => PublicKey::new(&rest[..32], &rest[32..]),
            _ => None,
        }
    }

    pub fn to_raw(&self) -> Vec<u8> {
        [&[4], &self.x[..], &self.y].concat()
    }

    pub fn from_spki(spki: &[u8]) -> Option<PublicKey> {
        let (oid, parameters, key) = der::public_key(spki)?;
        if oid != der::EC_PUBLIC_KEY || der::only(parameters, der::OID) != Some(der::SECP256R1) {
            return None;
        }
        PublicKey::from_raw(key)
    }

    pub fn to_spki(&self) -> Vec<u8> {
        der::write_public_key(&[&der::value(der::OID, &[der::EC_PUBLIC_KEY]), &der::value(der::OID, &[der::SECP256R1])], &self.to_raw())
    }

    fn point(&self, f: &Modulus) -> Option<Point> {
        let number = |bytes: &[u8]| bignum::from_bytes(bytes, 4).filter(|x| bignum::less(x, &P)).map(|x| f.enter(&x));
        Some(Point { x: number(&self.x)?, y: number(&self.y)?, z: f.one.clone() })
    }

    /// `signature` is r and then s, with 32 bytes each.
    pub fn verify(&self, hash: Algorithm, message: &[u8], signature: &[u8]) -> bool {
        self.check(hash, message, signature).unwrap_or(false)
    }

    fn check(&self, hash: Algorithm, message: &[u8], signature: &[u8]) -> Option<bool> {
        if signature.len() != 64 {
            return None;
        }
        let number = |bytes: &[u8]| bignum::from_bytes(bytes, 4).filter(|x| bignum::less(x, &N) && !bignum::is_zero(x));
        let (r, s) = (number(&signature[..32])?, number(&signature[32..])?);
        let n = Modulus::new(N.to_vec());
        let f = Modulus::new(P.to_vec());
        // The digest, or its first 256 bits. It can be more than n.
        let e = digest(hash, message);
        let e = n.enter(&bignum::from_bytes(&e[..e.len().min(32)], 4)?);
        // The inverse of s: s to the power n - 2.
        let mut exponent = N;
        exponent[0] -= 2;
        let w = n.pow(&n.enter(&s), &exponent);
        let (u1, u2) = (n.leave(&n.mul(&e, &w)), n.mul(&r, &w));
        // u1 * G + u2 * Q with one chain of doublings.
        let g = Point { x: f.enter(&GX), y: f.enter(&GY), z: f.one.clone() };
        let q = self.point(&f)?;
        let both = add(&f, &g, &q);
        let mut sum = Point { x: f.one.clone(), y: f.one.clone(), z: vec![0; 4] };
        for bit in (0..256).rev() {
            sum = double(&f, &sum);
            let on = |u: &Num| u[bit / 64] >> (bit % 64) & 1 == 1;
            match (on(&u1), on(&u2)) {
                (true, true) => sum = add(&f, &sum, &both),
                (true, false) => sum = add(&f, &sum, &g),
                (false, true) => sum = add(&f, &sum, &q),
                (false, false) => {}
            }
        }
        if bignum::is_zero(&sum.z) {
            return None;
        }
        // The affine x modulo n is r, if x is r or r + n. Compare without an inversion: x = r * z^2.
        let zz = f.mul(&sum.z, &sum.z);
        if f.mul(&f.enter(&r), &zz) == sum.x {
            return Some(true);
        }
        let mut carry = 0;
        let larger: Num = r.iter().zip(N).map(|(a, b)| {
            let t = u128::from(*a) + u128::from(b) + carry;
            carry = t >> 64;
            t as u64
        }).collect();
        Some(carry == 0 && bignum::less(&larger, &P) && f.mul(&f.enter(&larger), &zz) == sum.x)
    }
}

/// The formulas of Bernstein and Lange for a = -3 ("dbl-2001-b"). They are correct for the point at infinity.
fn double(f: &Modulus, p: &Point) -> Point {
    let delta = f.mul(&p.z, &p.z);
    let gamma = f.mul(&p.y, &p.y);
    let beta = f.mul(&p.x, &gamma);
    let alpha = f.mul(&f.sub(&p.x, &delta), &f.add(&p.x, &delta));
    let alpha = f.add(&f.add(&alpha, &alpha), &alpha);
    let beta2 = f.add(&beta, &beta);
    let beta4 = f.add(&beta2, &beta2);
    let x = f.sub(&f.mul(&alpha, &alpha), &f.add(&beta4, &beta4));
    let yz = f.add(&p.y, &p.z);
    let z = f.sub(&f.sub(&f.mul(&yz, &yz), &gamma), &delta);
    let gamma2 = f.mul(&gamma, &gamma);
    let gamma2 = f.add(&gamma2, &gamma2);
    let gamma4 = f.add(&gamma2, &gamma2);
    let y = f.sub(&f.mul(&alpha, &f.sub(&beta4, &x)), &f.add(&gamma4, &gamma4));
    Point { x, y, z }
}

fn add(f: &Modulus, p: &Point, q: &Point) -> Point {
    if bignum::is_zero(&p.z) {
        return q.clone();
    }
    if bignum::is_zero(&q.z) {
        return p.clone();
    }
    let (zz1, zz2) = (f.mul(&p.z, &p.z), f.mul(&q.z, &q.z));
    let (u1, u2) = (f.mul(&p.x, &zz2), f.mul(&q.x, &zz1));
    let (s1, s2) = (f.mul(&p.y, &f.mul(&q.z, &zz2)), f.mul(&q.y, &f.mul(&p.z, &zz1)));
    if u1 == u2 {
        // The same point, or a point and its negative.
        return if s1 == s2 { double(f, p) } else { Point { x: f.one.clone(), y: f.one.clone(), z: vec![0; 4] } };
    }
    let (h, r) = (f.sub(&u2, &u1), f.sub(&s2, &s1));
    let hh = f.mul(&h, &h);
    let hhh = f.mul(&h, &hh);
    let v = f.mul(&u1, &hh);
    let x = f.sub(&f.sub(&f.mul(&r, &r), &hhh), &f.add(&v, &v));
    let y = f.sub(&f.mul(&r, &f.sub(&v, &x)), &f.mul(&s1, &hhh));
    Point { x, y, z: f.mul(&h, &f.mul(&p.z, &q.z)) }
}

#[cfg(test)]
mod tests {
    use super::super::unhex;
    use super::*;

    /// The key of RFC 6979, appendix A.2.5.
    fn rfc_key() -> PublicKey {
        PublicKey::new(&unhex("60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6"), &unhex("7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299")).unwrap()
    }

    // RFC 6979, appendix A.2.5.
    #[test]
    fn the_signatures_of_rfc_6979_are_valid() {
        let key = rfc_key();
        for (hash, message, signature) in [
            (Algorithm::Sha1, b"sample", "61340C88C3AAEBEB4F6D667F672CA9759A6CCAA9FA8811313039EE4A35471D326D7F147DAC089441BB2E2FE8F7A3FA264B9C475098FDCF6E00D7C996E1B8B7EB"),
            (Algorithm::Sha256, b"sample", "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8"),
            (Algorithm::Sha384, b"sample", "0EAFEA039B20E9B42309FB1D89E213057CBF973DC0CFC8F129EDDDC800EF77194861F0491E6998B9455193E34E7B0D284DDD7149A74B95B9261F13ABDE940954"),
            (Algorithm::Sha512, b"sample", "8496A60B5E9B47C825488827E0495B0E3FA109EC4568FD3F8D1097678EB97F002362AB1ADBE2B8ADF9CB9EDAB740EA6049C028114F2460F96554F61FAE3302FE"),
        ] {
            let signature = unhex(signature);
            assert!(key.verify(hash, message, &signature), "{hash:?}");
            assert!(!key.verify(hash, b"simple", &signature));
            for i in 0..64 {
                let mut bad = signature.clone();
                bad[i] ^= 1;
                assert!(!key.verify(hash, message, &bad));
            }
        }
        let test = "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083";
        assert!(key.verify(Algorithm::Sha256, b"test", &unhex(test)));
    }

    #[test]
    fn a_signature_outside_of_the_range_is_false() {
        let key = rfc_key();
        let n: Vec<u8> = N.iter().rev().flat_map(|x| x.to_be_bytes()).collect();
        let one = [&[0; 31][..], &[1]].concat();
        for (r, s) in [(&[0; 32][..], &one[..]), (&one, &[0; 32]), (&n, &one), (&one, &n), (&[0xFF; 32], &[0xFF; 32])] {
            assert!(!key.verify(Algorithm::Sha256, b"sample", &[r, s].concat()));
        }
        assert!(!key.verify(Algorithm::Sha256, b"sample", &[1; 63]));
        assert!(!key.verify(Algorithm::Sha256, b"sample", &[]));
    }

    /// The key and the signature are from OpenSSL 4.1.1.
    #[test]
    fn a_key_of_openssl_goes_into_a_spki_and_comes_back() {
        let spki = unhex("3059301306072a8648ce3d020106082a8648ce3d03010703420004d669ee7304f3c0d7e22ace3e859c8821af09029fe510eb8a8d8b1e7be2bb9962de86fe48bad4dfc498093b7d8016bcdeb76da8099de805a4265f0dcec0e3cc5f");
        let key = PublicKey::from_spki(&spki).unwrap();
        assert_eq!(key.to_spki(), spki);
        assert_eq!(PublicKey::from_raw(&key.to_raw()), Some(key.clone()));
        let signature = "4b1e04aac6f7d1a690b1ed71ea74c4da48cbb13b51acb09976c08718c3b43671cff5938f09ece0990f457ed1a7bdb73a72a95226606b711900728aa4dc46ea30";
        assert!(key.verify(Algorithm::Sha256, b"The message of Gloria", &unhex(signature)));
    }

    #[test]
    fn a_point_that_is_not_on_the_curve_is_not_a_key() {
        let key = rfc_key();
        let mut y = key.y;
        y[31] ^= 1;
        assert!(PublicKey::new(&key.x, &y).is_none());
        assert!(PublicKey::new(&[0; 32], &[0; 32]).is_none());
        assert!(PublicKey::new(&key.x, &[0xFF; 32]).is_none());
        assert!(PublicKey::new(&key.x[..31], &key.y).is_none());
        assert!(PublicKey::from_raw(&[&[2], &key.x[..]].concat()).is_none(), "the compressed format");
    }
}
