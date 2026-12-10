//! URLs: a small resolver for hierarchical URLs, and the decoder of `data:` URLs.
//!
//! This is not the full URL standard: there is no host parsing, no IDNA, and no percent-encoding of the result.

/// The length of the scheme of an absolute URL with its colon, or `None` if the text has no scheme.
fn scheme_len(url: &str) -> Option<usize> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        Some(colon + 1)
    } else {
        None
    }
}

/// Removes `.` and `..` segments from a path.
fn normalize_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    let last = segments.len() - 1;
    for (i, seg) in segments.iter().enumerate() {
        match *seg {
            "." => {
                if i == last {
                    out.push("");
                }
            }
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                if i == last {
                    out.push("");
                }
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

/// Resolves a URL reference against a base URL. An absolute reference is returned as it is.
pub fn resolve(base: &str, reference: &str) -> String {
    let reference = reference.trim();
    if scheme_len(reference).is_some() {
        return reference.to_string();
    }
    let Some(scheme) = scheme_len(base) else {
        // The base is a plain file path.
        if reference.starts_with('/') || base.is_empty() {
            return reference.to_string();
        }
        let dir = base.rfind('/').map(|i| &base[..=i]).unwrap_or("");
        let cut = reference.find(['?', '#']).unwrap_or(reference.len());
        return format!("{}{}", normalize_path(&format!("{dir}{}", &reference[..cut])), &reference[cut..]);
    };
    let (scheme_part, rest) = base.split_at(scheme);
    // The base without its fragment and (for most references) without its query.
    let no_fragment = rest.split('#').next().unwrap_or("");
    let no_query = no_fragment.split('?').next().unwrap_or("");
    if reference.is_empty() {
        return format!("{scheme_part}{no_fragment}");
    }
    if reference.starts_with('#') {
        return format!("{scheme_part}{no_fragment}{reference}");
    }
    if reference.starts_with('?') {
        return format!("{scheme_part}{no_query}{reference}");
    }
    if let Some(r) = reference.strip_prefix("//") {
        return format!("{scheme_part}//{r}");
    }
    // The authority is the part after `//` up to the next `/`.
    let (authority, base_path) = match no_query.strip_prefix("//") {
        Some(after) => {
            let end = after.find('/').unwrap_or(after.len());
            (&no_query[..2 + end], &after[end..])
        }
        None => ("", no_query),
    };
    let cut = reference.find(['?', '#']).unwrap_or(reference.len());
    let (ref_path, ref_tail) = reference.split_at(cut);
    let path = if ref_path.starts_with('/') {
        normalize_path(ref_path)
    } else {
        let dir = base_path.rfind('/').map(|i| &base_path[..=i]).unwrap_or("/");
        normalize_path(&format!("{dir}{ref_path}"))
    };
    format!("{scheme_part}{authority}{path}{ref_tail}")
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Decodes a `data:` URL. Returns the media type and the bytes.
pub fn decode_data_url(url: &str) -> Option<(String, Vec<u8>)> {
    let rest = url.strip_prefix("data:").or_else(|| url.strip_prefix("DATA:"))?;
    let comma = rest.find(',')?;
    let (meta, data) = (&rest[..comma], &rest[comma + 1..]);
    let base64 = meta.len() >= 7 && meta[meta.len() - 7..].eq_ignore_ascii_case(";base64");
    let media = if base64 { &meta[..meta.len() - 7] } else { meta };
    let bytes = if base64 {
        base64_decode(&String::from_utf8_lossy(&percent_decode(data)))?
    } else {
        percent_decode(data)
    };
    Some((media.to_string(), bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_references() {
        let base = "http://example.test/a/b/c.html?q#f";
        assert_eq!(resolve(base, "d.css"), "http://example.test/a/b/d.css");
        assert_eq!(resolve(base, "../d.css"), "http://example.test/a/d.css");
        assert_eq!(resolve(base, "/d.css?x"), "http://example.test/d.css?x");
        assert_eq!(resolve(base, "//other.test/x"), "http://other.test/x");
        assert_eq!(resolve(base, "https://other.test/x"), "https://other.test/x");
        assert_eq!(resolve(base, "#top"), "http://example.test/a/b/c.html?q#top");
        assert_eq!(resolve(base, "?z"), "http://example.test/a/b/c.html?z");
        assert_eq!(resolve("http://example.test", "x"), "http://example.test/x");
        assert_eq!(resolve("file:///tmp/pages/a.html", "img/b.png"), "file:///tmp/pages/img/b.png");
        assert_eq!(resolve("pages/a.html", "./img/../b.png"), "pages/b.png");
    }

    #[test]
    fn decodes_data_urls() {
        assert_eq!(decode_data_url("data:text/css,p%7Bcolor:red%7D"), Some(("text/css".to_string(), b"p{color:red}".to_vec())));
        assert_eq!(decode_data_url("data:;base64,aGVsbG8="), Some((String::new(), b"hello".to_vec())));
        assert_eq!(decode_data_url("http://x/"), None);
    }
}
