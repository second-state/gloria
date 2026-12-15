//! The parts of DER (ITU-T X.690) that a `SubjectPublicKeyInfo` needs. The reader does not recurse: the caller
//! names each level.

pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const NULL: u8 = 0x05;
pub(crate) const OID: u8 = 0x06;
pub(crate) const SEQUENCE: u8 = 0x30;

/// The content octets of the object identifiers `rsaEncryption`, `id-ecPublicKey`, and `secp256r1`.
pub(crate) const RSA_ENCRYPTION: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
pub(crate) const EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
pub(crate) const SECP256R1: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];

/// Takes the content of the value with this tag from the start of `input`. DER has one form for each length.
pub(crate) fn take<'a>(input: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    let (&first, rest) = input.split_first()?;
    let (&short, mut rest) = rest.split_first()?;
    if first != tag {
        return None;
    }
    let mut len = usize::from(short);
    if short >= 0x80 {
        let (bytes, after) = rest.split_at_checked(usize::from(short & 0x7F))?;
        if bytes.is_empty() || bytes.len() > 4 || bytes[0] == 0 {
            return None;
        }
        len = bytes.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        if len < 0x80 {
            return None;
        }
        rest = after;
    }
    let (content, after) = rest.split_at_checked(len)?;
    *input = after;
    Some(content)
}

/// The same, if nothing follows the value.
pub(crate) fn only(mut input: &[u8], tag: u8) -> Option<&[u8]> {
    take(&mut input, tag).filter(|_| input.is_empty())
}

/// An INTEGER that is not negative, without the zero byte of its sign.
pub(crate) fn unsigned<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    match take(input, INTEGER)? {
        [0, rest @ ..] if rest.first().is_some_and(|b| *b >= 0x80) => Some(rest),
        [0] => Some(&[]),
        [0, ..] | [] | [0x80..=0xFF, ..] => None,
        bytes => Some(bytes),
    }
}

/// The algorithm (the object identifier and the parameters after it) and the key of a `SubjectPublicKeyInfo`.
pub(crate) fn public_key(spki: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let mut body = only(spki, SEQUENCE)?;
    let mut algorithm = take(&mut body, SEQUENCE)?;
    let oid = take(&mut algorithm, OID)?;
    // The first byte of a bit string is the number of bits that the last byte does not use.
    let (&0, key) = only(body, BIT_STRING)?.split_first()? else { return None };
    Some((oid, algorithm, key))
}

/// The value with this tag.
pub(crate) fn value(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let mut out = vec![tag];
    if content.len() < 0x80 {
        out.push(content.len() as u8);
    } else {
        let len = content.len().to_be_bytes();
        let len = super::bignum::strip(&len);
        out.push(0x80 | len.len() as u8);
        out.extend_from_slice(len);
    }
    out.extend_from_slice(&content);
    out
}

/// The INTEGER of a big-endian number without leading zeros.
pub(crate) fn integer(bytes: &[u8]) -> Vec<u8> {
    let sign: &[u8] = if bytes.first().is_none_or(|b| *b >= 0x80) { &[0] } else { &[] };
    value(INTEGER, &[sign, bytes])
}

/// The `SubjectPublicKeyInfo` of a key. `algorithm` has the values of the algorithm.
pub(crate) fn write_public_key(algorithm: &[&[u8]], key: &[u8]) -> Vec<u8> {
    value(SEQUENCE, &[&value(SEQUENCE, algorithm), &value(BIT_STRING, &[&[0], key])])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_has_one_form() {
        assert_eq!(only(&[4, 2, 1, 2], 4), Some(&[1u8, 2][..]));
        for bad in [&[][..], &[4], &[4, 2, 1], &[4, 1, 1, 2], &[5, 1, 1], &[4, 0x81, 1, 1], &[4, 0x80, 1], &[4, 0x82, 0, 0x80], &[4, 0x85, 1, 0, 0, 0, 0], &[4, 0xFF], &[4, 0x84, 0xFF, 0xFF, 0xFF, 0xFF]] {
            assert_eq!(only(bad, 4), None, "{bad:x?}");
        }
        for len in [0, 1, 127, 128, 255, 256, 70000] {
            let content = vec![7; len];
            assert_eq!(only(&value(4, &[&content]), 4), Some(&content[..]));
        }
    }

    #[test]
    fn an_integer_has_one_form_and_no_sign() {
        for good in [&[][..], &[1], &[0x7F], &[0x80], &[0xFF, 0]] {
            assert_eq!(unsigned(&mut &integer(good)[..]), Some(good));
        }
        for bad in [&[2u8, 0][..], &[2, 1, 0x80], &[2, 2, 0, 1], &[2, 2, 0, 0]] {
            assert_eq!(unsigned(&mut &bad[..]), None, "{bad:x?}");
        }
    }
}
