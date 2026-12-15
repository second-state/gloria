//! Subresource Integrity: the check of the bytes of a resource against integrity metadata
//! (<https://w3c.github.io/webappsec-subresource-integrity/>).

use crate::js::digest::{digest, Algorithm};

/// The digests of the strongest algorithm of integrity metadata: the algorithm and the base64 text of each digest.
/// The result is `None` if the metadata has no item with an algorithm that the page knows (SHA-256, SHA-384,
/// SHA-512): such metadata asks for no check.
fn strongest(metadata: &str) -> Option<(Algorithm, Vec<&str>)> {
    let strength = |a: Algorithm| match a {
        Algorithm::Sha512 => 3,
        Algorithm::Sha384 => 2,
        _ => 1,
    };
    let mut best: Option<(Algorithm, Vec<&str>)> = None;
    for item in metadata.split_ascii_whitespace() {
        let Some((name, rest)) = item.split_once('-') else { continue };
        let algorithm = match name.to_ascii_lowercase().as_str() {
            "sha256" => Algorithm::Sha256,
            "sha384" => Algorithm::Sha384,
            "sha512" => Algorithm::Sha512,
            _ => continue,
        };
        // The options after `?` have no meaning now.
        let value = rest.split('?').next().unwrap_or("");
        match &mut best {
            Some((a, values)) if *a == algorithm => values.push(value),
            Some((a, _)) if strength(*a) > strength(algorithm) => {}
            _ => best = Some((algorithm, vec![value])),
        }
    }
    best
}

/// "Do bytes match metadataList": true if the metadata asks for no check, or if one digest of its strongest
/// algorithm is the digest of the bytes.
pub fn matches(metadata: &str, bytes: &[u8]) -> bool {
    let Some((algorithm, values)) = strongest(metadata) else { return true };
    let actual = super::http::base64_encode(&digest(algorithm, bytes));
    // A digest in the base64url alphabet is the same digest.
    values.iter().any(|v| v.len() == actual.len() && v.bytes().zip(actual.bytes()).all(|(a, b)| a == b || (a == b'-' && b == b'+') || (a == b'_' && b == b'/')))
}

#[cfg(test)]
mod tests {
    use super::matches;

    const HELLO: &str = "sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ=";

    #[test]
    fn the_strongest_algorithm_decides() {
        assert!(matches(HELLO, b"hello"));
        assert!(!matches(HELLO, b"hello "));
        assert!(matches("sha256-LPJNul-wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ=", b"hello"));
        assert!(matches(&format!("sha256-AAAA {HELLO}"), b"hello"));
        assert!(!matches(&format!("{HELLO} sha384-AAAA"), b"hello"));
        assert!(matches("", b"hello"));
        assert!(matches("md5-AAAA sha1-AAAA text", b"hello"));
        assert!(matches(&format!("{HELLO}?a=b"), b"hello"));
        assert!(!matches("sha256-", b"hello"));
    }
}
