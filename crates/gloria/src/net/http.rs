//! HTTP data rules that `fetch` and navigation need.
//!
//! What this file implements:
//!
//! - Fetch Standard (<https://fetch.spec.whatwg.org/>), section 2.2.1: methods (forbidden
//!   methods, method normalization, CORS-safelisted methods).
//! - Fetch Standard, section 2.2.2: header names and values (validation, normalization,
//!   "get, decode, and split", combination), forbidden request-headers, forbidden
//!   response-header names, CORS-safelisted request-headers, CORS-safelisted response-header
//!   names, request-body-header names, "extract a MIME type", and "extract a length".
//! - Fetch Standard, section 2.2.3: null body statuses, ok statuses, and redirect statuses,
//!   and the rule of "HTTP-redirect fetch" that changes the method to `GET`.
//! - Fetch Standard, section 6 ("data: URLs"): the `data:` URL processor ([`process_data_url`]).
//! - Infra Standard, section 4.6 and 7: isomorphic decode and encode, and forgiving-base64.
//! - Fetch Standard, section 3.5 (in part): the location URL of a response ([`parse_location`]).
//! - HTML Standard, section 4.2.5.3, "shared declarative refresh steps": the value of the
//!   `Refresh` header and of `<meta http-equiv=refresh>` ([`parse_refresh`]).
//!
//! Known gaps:
//!
//! - There is no parser for a full HTTP message. The host does the I/O and gives header
//!   names and values.
//! - The CORS check, the CORS preflight, and the cache rules are not in this file.
//! - [`parse_location`] gets a string. The standard does an isomorphic decode of the header bytes
//!   first; the caller does it.
//! - Structured fields (RFC 9651) are not implemented.

use super::mime::{collect_http_quoted_string, is_http_token, MimeType};
use super::url::{percent_decode, ParseError, Url};

// ---------------------------------------------------------------------------------------------
// Bytes and strings
// ---------------------------------------------------------------------------------------------

/// Isomorphic decode: each byte gives the code point with the same value.
pub fn isomorphic_decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Isomorphic encode. The result is `None` if a code point is larger than U+00FF.
pub fn isomorphic_encode(s: &str) -> Option<Vec<u8>> {
    s.chars().map(|c| u8::try_from(c as u32).ok()).collect()
}

/// Forgiving-base64 decode (Infra Standard, section 7). The result is `None` on failure.
pub fn forgiving_base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut data: Vec<u8> =
        input.bytes().filter(|b| !matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ')).collect();
    if data.len().is_multiple_of(4) {
        if data.ends_with(b"==") {
            data.truncate(data.len() - 2);
        } else if data.ends_with(b"=") {
            data.truncate(data.len() - 1);
        }
    }
    if data.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3 + 2);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for b in data {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Forgiving-base64 encode: base64 with padding (RFC 4648, section 4).
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Methods
// ---------------------------------------------------------------------------------------------

/// Tells whether a string is a method (an HTTP token).
pub fn is_method(method: &str) -> bool {
    is_http_token(method)
}

/// Tells whether a method is a forbidden method: `CONNECT`, `TRACE`, or `TRACK`.
pub fn is_forbidden_method(method: &str) -> bool {
    ["CONNECT", "TRACE", "TRACK"].iter().any(|m| method.eq_ignore_ascii_case(m))
}

/// Normalizes a method: `DELETE`, `GET`, `HEAD`, `OPTIONS`, `POST`, and `PUT` become uppercase.
pub fn normalize_method(method: &str) -> String {
    match ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"].iter().find(|m| method.eq_ignore_ascii_case(m)) {
        Some(normalized) => (*normalized).to_string(),
        None => method.to_string(),
    }
}

/// Tells whether a method is a CORS-safelisted method: `GET`, `HEAD`, or `POST`.
/// The method must be normalized.
pub fn is_cors_safelisted_method(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "POST")
}

// ---------------------------------------------------------------------------------------------
// Header names and values
// ---------------------------------------------------------------------------------------------

/// Tells whether a string is a header name (an HTTP token).
pub fn is_header_name(name: &str) -> bool {
    is_http_token(name)
}

fn is_http_whitespace_byte(b: u8) -> bool {
    matches!(b, b'\n' | b'\r' | b'\t' | b' ')
}

/// Tells whether a byte sequence is a header value: it has no leading or trailing HTTP tab or
/// space, and it has no NUL, LF, or CR.
pub fn is_header_value(value: &[u8]) -> bool {
    let edge = |b: Option<&u8>| matches!(b, Some(b'\t' | b' '));
    !edge(value.first()) && !edge(value.last()) && !value.iter().any(|b| matches!(b, 0 | b'\n' | b'\r'))
}

/// Normalizes a potential header value: removes leading and trailing HTTP whitespace bytes.
pub fn normalize_header_value(value: &[u8]) -> &[u8] {
    let start = value.iter().position(|&b| !is_http_whitespace_byte(b)).unwrap_or(value.len());
    let end = value.iter().rposition(|&b| !is_http_whitespace_byte(b)).map_or(start, |i| i + 1);
    &value[start..end]
}

/// Combines the values of headers with the same name: the values with `, ` between them.
/// The result is `None` if there is no value.
pub fn combine_header_values<S: AsRef<str>>(values: &[S]) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    Some(values.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(", "))
}

/// The split step of "get, decode, and split": splits a combined header value on commas that
/// are not in a quoted string. Each result has no leading or trailing HTTP tab or space.
pub fn split_header_value(value: &str) -> Vec<String> {
    let input: Vec<char> = value.chars().collect();
    let mut position = 0;
    let mut values = Vec::new();
    let mut temporary = String::new();
    loop {
        while position < input.len() && input[position] != '"' && input[position] != ',' {
            temporary.push(input[position]);
            position += 1;
        }
        if position < input.len() && input[position] == '"' {
            temporary.push_str(&collect_http_quoted_string(&input, &mut position, false));
            if position < input.len() {
                continue;
            }
        }
        values.push(temporary.trim_matches(|c| c == '\t' || c == ' ').to_string());
        temporary.clear();
        if position >= input.len() {
            return values;
        }
        position += 1;
    }
}

fn name_is(name: &str, list: &[&str]) -> bool {
    list.iter().any(|n| name.eq_ignore_ascii_case(n))
}

fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Tells whether a header is a forbidden request-header. A script cannot set such a header.
pub fn is_forbidden_request_header(name: &str, value: &str) -> bool {
    const FORBIDDEN: [&str; 21] = [
        "Accept-Charset",
        "Accept-Encoding",
        "Access-Control-Request-Headers",
        "Access-Control-Request-Method",
        "Connection",
        "Content-Length",
        "Cookie",
        "Cookie2",
        "Date",
        "DNT",
        "Expect",
        "Host",
        "Keep-Alive",
        "Origin",
        "Referer",
        "Set-Cookie",
        "TE",
        "Trailer",
        "Transfer-Encoding",
        "Upgrade",
        "Via",
    ];
    if name_is(name, &FORBIDDEN) || starts_with_ignore_case(name, "proxy-") || starts_with_ignore_case(name, "sec-") {
        return true;
    }
    if name_is(name, &["X-HTTP-Method", "X-HTTP-Method-Override", "X-Method-Override"]) {
        return split_header_value(value).iter().any(|method| is_forbidden_method(method));
    }
    false
}

/// Tells whether a name is a forbidden response-header name: `Set-Cookie` or `Set-Cookie2`.
pub fn is_forbidden_response_header_name(name: &str) -> bool {
    name_is(name, &["Set-Cookie", "Set-Cookie2"])
}

/// Tells whether a name is a request-body-header name. A redirect that changes the method to
/// `GET` removes these headers.
pub fn is_request_body_header_name(name: &str) -> bool {
    name_is(name, &["Content-Encoding", "Content-Language", "Content-Location", "Content-Type"])
}

/// Tells whether a name is a CORS-safelisted response-header name. `exposed` is the list of
/// the `Access-Control-Expose-Headers` header.
pub fn is_cors_safelisted_response_header_name(name: &str, exposed: &[&str]) -> bool {
    const SAFE: [&str; 7] =
        ["Cache-Control", "Content-Language", "Content-Length", "Content-Type", "Expires", "Last-Modified", "Pragma"];
    name_is(name, &SAFE) || (name_is(name, exposed) && !is_forbidden_response_header_name(name))
}

fn is_cors_unsafe_request_header_byte(b: u8) -> bool {
    (b < 0x20 && b != 0x09)
        || matches!(b, b'"' | b'(' | b')' | b':' | b'<' | b'>' | b'?' | b'@' | b'[' | b'\\' | b']' | b'{' | b'}' | 0x7F)
}

/// Parses a single range header value (`bytes=start-end`) without whitespace.
fn is_simple_range_with_start(value: &[u8]) -> bool {
    let Some(rest) = value.strip_prefix(b"bytes=") else { return false };
    let digits = |s: &[u8]| s.iter().take_while(|b| b.is_ascii_digit()).count();
    let start_len = digits(rest);
    let (start, rest) = rest.split_at(start_len);
    let Some(rest) = rest.strip_prefix(b"-") else { return false };
    let end_len = digits(rest);
    if end_len != rest.len() || start.is_empty() {
        return false;
    }
    if rest.is_empty() {
        return true;
    }
    // Compare the numbers as strings without leading zeros, because they can be long.
    let trim = |s: &[u8]| {
        let zeros = s.iter().take_while(|&&b| b == b'0').count();
        s[zeros.min(s.len().saturating_sub(1))..].to_vec()
    };
    let (start, end) = (trim(start), trim(rest));
    (start.len(), &start) <= (end.len(), &end)
}

/// Tells whether a header is a CORS-safelisted request-header.
pub fn is_cors_safelisted_request_header(name: &str, value: &[u8]) -> bool {
    if value.len() > 128 {
        return false;
    }
    match name.to_ascii_lowercase().as_str() {
        "accept" => !value.iter().any(|&b| is_cors_unsafe_request_header_byte(b)),
        "accept-language" | "content-language" => {
            value.iter().all(|&b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'*' | b',' | b'-' | b'.' | b';' | b'='))
        }
        "content-type" => {
            if value.iter().any(|&b| is_cors_unsafe_request_header_byte(b)) {
                return false;
            }
            match MimeType::parse(&isomorphic_decode(value)) {
                Some(mime) => matches!(
                    mime.essence().as_str(),
                    "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
                ),
                None => false,
            }
        }
        "range" => is_simple_range_with_start(value),
        _ => false,
    }
}

/// "Extract a MIME type" from the values of the `Content-Type` headers (Fetch Standard,
/// section 2.2.2). The result is `None` on failure.
pub fn extract_mime_type<S: AsRef<str>>(values: &[S]) -> Option<MimeType> {
    let combined = combine_header_values(values)?;
    let mut charset: Option<String> = None;
    let mut essence: Option<String> = None;
    let mut mime_type: Option<MimeType> = None;
    for value in split_header_value(&combined) {
        let Some(mut temporary) = MimeType::parse(&value) else { continue };
        if temporary.essence() == "*/*" {
            continue;
        }
        if essence.as_deref() != Some(&temporary.essence()) {
            charset = temporary.charset().map(str::to_string);
            essence = Some(temporary.essence());
        } else if temporary.charset().is_none() {
            if let Some(charset) = &charset {
                temporary.set_parameter("charset", charset);
            }
        }
        mime_type = Some(temporary);
    }
    mime_type
}

/// The result of "extract a length".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentLength {
    /// There is no `Content-Length` header, or its value is not a number.
    None,
    /// The headers have different values. The response is a network error.
    Failure,
    /// The length.
    Length(u64),
}

/// "Extract a length" from the values of the `Content-Length` headers (Fetch Standard,
/// section 2.2.2).
pub fn extract_content_length<S: AsRef<str>>(values: &[S]) -> ContentLength {
    let Some(combined) = combine_header_values(values) else { return ContentLength::None };
    let mut candidate: Option<String> = None;
    for value in split_header_value(&combined) {
        match &candidate {
            None => candidate = Some(value),
            Some(c) if *c != value => return ContentLength::Failure,
            Some(_) => {}
        }
    }
    match candidate {
        Some(c) if !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()) => match c.parse() {
            Ok(length) => ContentLength::Length(length),
            Err(_) => ContentLength::None,
        },
        _ => ContentLength::None,
    }
}

/// Gives the location URL of a redirect response (Fetch Standard, section 3.5): the value of
/// the `Location` header, relative to the URL of the response. If the result has no fragment,
/// it gets the fragment of the request URL.
pub fn parse_location(value: &str, response_url: &Url, request_fragment: Option<&str>) -> Result<Url, ParseError> {
    let mut location = Url::parse(value, Some(response_url))?;
    if location.fragment().is_none() {
        location.set_fragment(request_fragment);
    }
    Ok(location)
}

// ---------------------------------------------------------------------------------------------
// Refresh
// ---------------------------------------------------------------------------------------------

/// The result of the declarative refresh steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refresh {
    /// The time in seconds. A fraction is not used. A very large number saturates.
    pub delay_seconds: u64,
    /// The URL string, or `None` if the value has only a time (refresh the same document).
    /// The string is relative to the URL of the document.
    pub url: Option<String>,
}

impl Refresh {
    /// Gives the target of the refresh. Without a URL string, the target is the document.
    pub fn target(&self, document_url: &Url) -> Result<Url, ParseError> {
        match &self.url {
            Some(url) => Url::parse(url, Some(document_url)),
            None => Ok(document_url.clone()),
        }
    }
}

/// The "shared declarative refresh steps" of the HTML Standard for the value of a `Refresh`
/// header or of the `content` attribute of `<meta http-equiv=refresh>`.
/// The result is `None` if the value is not valid; then there is no refresh.
pub fn parse_refresh(input: &str) -> Option<Refresh> {
    let s: Vec<char> = input.chars().collect();
    let is_whitespace = |c: char| matches!(c, '\t' | '\n' | '\u{C}' | '\r' | ' ');
    let skip_whitespace = |p: &mut usize| {
        while *p < s.len() && is_whitespace(s[*p]) {
            *p += 1;
        }
    };
    let mut p = 0;
    skip_whitespace(&mut p);
    let start = p;
    while p < s.len() && s[p].is_ascii_digit() {
        p += 1;
    }
    let mut delay_seconds: u64 = 0;
    if p == start {
        if s.get(p) != Some(&'.') {
            return None;
        }
    } else {
        for c in &s[start..p] {
            delay_seconds = delay_seconds.saturating_mul(10).saturating_add(u64::from(c.to_digit(10)?));
        }
    }
    while p < s.len() && (s[p].is_ascii_digit() || s[p] == '.') {
        p += 1;
    }
    if p < s.len() {
        if s[p] != ';' && s[p] != ',' && !is_whitespace(s[p]) {
            return None;
        }
        skip_whitespace(&mut p);
        if p < s.len() && (s[p] == ';' || s[p] == ',') {
            p += 1;
        }
        skip_whitespace(&mut p);
    }
    if p >= s.len() {
        return Some(Refresh { delay_seconds, url: None });
    }
    // The URL string is the remainder, unless a `url=` prefix or a quote is present.
    let whole: String = s[p..].iter().collect();
    let prefix_end = (|| {
        let mut q = p;
        if !matches!(s[q], 'U' | 'u') {
            return Some(q);
        }
        q += 1;
        for letters in [['R', 'r'], ['L', 'l']] {
            if !s.get(q).is_some_and(|c| letters.contains(c)) {
                return None;
            }
            q += 1;
        }
        skip_whitespace(&mut q);
        if s.get(q) != Some(&'=') {
            return None;
        }
        q += 1;
        skip_whitespace(&mut q);
        Some(q)
    })();
    let url = match prefix_end {
        None => whole,
        Some(mut q) => {
            let quote = s.get(q).copied().filter(|c| *c == '\'' || *c == '"');
            if quote.is_some() {
                q += 1;
            }
            let rest = &s[q..];
            let end = quote.and_then(|quote| rest.iter().position(|&c| c == quote)).unwrap_or(rest.len());
            rest[..end].iter().collect()
        }
    };
    Some(Refresh { delay_seconds, url: Some(url) })
}

// ---------------------------------------------------------------------------------------------
// data: URLs
// ---------------------------------------------------------------------------------------------

/// The result of the `data:` URL processor: a MIME type and a body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataUrl {
    pub mime_type: MimeType,
    pub body: Vec<u8>,
}

/// The `data:` URL processor (Fetch Standard, section 6). The result is `None` on failure,
/// or if the scheme of the URL is not `data`.
pub fn process_data_url(url: &Url) -> Option<DataUrl> {
    if url.scheme() != "data" {
        return None;
    }
    let serialized = url.serialize(true);
    let input = serialized.strip_prefix("data:")?;
    let (mime_part, encoded_body) = input.split_once(',')?;
    let is_ascii_whitespace = |c: char| matches!(c, '\t' | '\n' | '\u{C}' | '\r' | ' ');
    let mut mime_string = mime_part.trim_matches(is_ascii_whitespace);
    let mut body = percent_decode(encoded_body.as_bytes());
    let base64_start = mime_string.len().checked_sub(6).filter(|&i| mime_string.is_char_boundary(i));
    if let Some(i) = base64_start {
        if mime_string[i..].eq_ignore_ascii_case("base64") {
            if let Some(rest) = mime_string[..i].trim_end_matches(' ').strip_suffix(';') {
                body = forgiving_base64_decode(&isomorphic_decode(&body))?;
                mime_string = rest;
            }
        }
    }
    let mime_string =
        if mime_string.starts_with(';') { format!("text/plain{mime_string}") } else { mime_string.to_string() };
    let mime_type = MimeType::parse(&mime_string).unwrap_or_else(|| {
        let mut default = MimeType::new("text", "plain");
        default.set_parameter("charset", "US-ASCII");
        default
    });
    Some(DataUrl { mime_type, body })
}

// ---------------------------------------------------------------------------------------------
// Statuses
// ---------------------------------------------------------------------------------------------

/// Tells whether a status is a null body status: 101, 103, 204, 205, or 304.
pub fn is_null_body_status(status: u16) -> bool {
    matches!(status, 101 | 103 | 204 | 205 | 304)
}

/// Tells whether a status is an ok status: 200 to 299.
pub fn is_ok_status(status: u16) -> bool {
    (200..=299).contains(&status)
}

/// Tells whether a status is a redirect status: 301, 302, 303, 307, or 308.
pub fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Tells whether a redirect changes the method to `GET` and removes the body (Fetch Standard,
/// "HTTP-redirect fetch"): 301 or 302 with `POST`, or 303 with a method that is not `GET` or `HEAD`.
pub fn redirect_changes_method_to_get(status: u16, method: &str) -> bool {
    match status {
        301 | 302 => method == "POST",
        303 => method != "GET" && method != "HEAD",
        _ => false,
    }
}
