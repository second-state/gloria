//! URLs: the WHATWG URL Standard (<https://url.spec.whatwg.org/>).
//!
//! What this file implements:
//!
//! - Section 1.3: the percent-encode sets, percent-encoding, and percent-decoding ([`EncodeSet`]).
//! - Section 3: hosts. The host parser, the IPv4 parser with the hexadecimal and octal number
//!   forms, the IPv6 parser, the opaque-host parser, the forbidden code points, and the host
//!   serializer ([`Host`]).
//! - Section 3.3: IDNA, in part. See "Known gaps".
//! - Section 4: the URL record, the basic URL parser as the state machine of the standard, the
//!   URL serializer, and the origin of a URL ([`Url`], [`Origin`]).
//! - Section 5: `application/x-www-form-urlencoded` parsing and serialization
//!   ([`parse_urlencoded`], [`serialize_urlencoded`]).
//! - Section 6.1: the getters and the setters of the `URL` interface (`Url::set_href`,
//!   `Url::set_protocol`, and the others).
//! - HTML Standard, section 7.1.1: "same origin", "schemelessly same site", and "same site".
//! - RFC 3492: Punycode ([`punycode_encode`], [`punycode_decode`]).
//!
//! Known gaps:
//!
//! - IDNA (UTS 46) needs a Unicode table. This file has no such table. [`domain_to_ascii`] gives
//!   the correct result for these inputs only:
//!   - ASCII domains. A label that starts with `xn--` must decode to code points in the list below.
//!   - Non-ASCII labels that contain only these code points: Latin-1 letters (U+00C0 to U+00FF),
//!     Latin Extended-A (without the code points that UTS 46 maps to other letters), Greek
//!     (U+0386 to U+03CE), Cyrillic (U+0400 to U+045F), Hiragana, Katakana, the CJK ideographs
//!     of the basic block and of Extension A, U+3005 to U+3007, and Hangul syllables.
//!     These code points are stable in NFC when no combining mark is present, and
//!     the lowercase mapping of Unicode (`gloria_js::unicode::lowercase`) gives the UTS 46 mapping for them.
//!   - The full-width forms of ASCII (U+FF01 to U+FF5E), the three ideographic full stops, and
//!     a small number of code points that UTS 46 ignores (U+00AD, U+200B, U+2060, U+FEFF,
//!     U+FE00 to U+FE0F).
//!
//!   For all other non-ASCII code points (combining marks, right-to-left scripts, joiners, and
//!   the remainder of Unicode) the result is [`ParseError::IdnaNotSupported`]. The parser never
//!   gives a host that it cannot verify.
//! - The parser does not report validation errors. It reports only failure.
//! - A URL that is longer than [`MAX_URL_LEN`] is failure ([`ParseError::TooLong`]). The standard has no
//!   limit. A `data:` URL has no limit.
//! - The parser always uses UTF-8 for the query. Other document encodings are not implemented.
//! - The origin of a `blob:` URL comes from its path. There is no blob URL store.
//! - An opaque origin has no identity here. Two opaque origins are never the same origin.
//!   The caller must compare the identity of the documents.
//! - The opaque path state follows the standard of 2025: it keeps a space, and it writes
//!   `%20` for a space that is immediately before `?` or `#`.

use std::fmt::Write as _;

// ---------------------------------------------------------------------------------------------
// Percent-encoding
// ---------------------------------------------------------------------------------------------

/// A percent-encode set of the URL Standard, section 1.3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeSet {
    C0Control,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    Userinfo,
    Component,
    FormUrlencoded,
}

impl EncodeSet {
    /// Tells whether the set contains the code point.
    pub fn contains(self, c: char) -> bool {
        if !(' '..='~').contains(&c) {
            return true;
        }
        let query = matches!(c, ' ' | '"' | '#' | '<' | '>');
        let path = query || matches!(c, '?' | '^' | '`' | '{' | '}');
        let userinfo = path || matches!(c, '/' | ':' | ';' | '=' | '@' | '[' | '\\' | ']' | '|');
        let component = userinfo || matches!(c, '$' | '%' | '&' | '+' | ',');
        match self {
            EncodeSet::C0Control => false,
            EncodeSet::Fragment => matches!(c, ' ' | '"' | '<' | '>' | '`'),
            EncodeSet::Query => query,
            EncodeSet::SpecialQuery => query || c == '\'',
            EncodeSet::Path => path,
            EncodeSet::Userinfo => userinfo,
            EncodeSet::Component => component,
            EncodeSet::FormUrlencoded => component || matches!(c, '!' | '\'' | '(' | ')' | '~'),
        }
    }
}

fn push_percent_byte(out: &mut String, byte: u8) {
    let _ = write!(out, "%{byte:02X}");
}

fn encode_char(c: char, set: EncodeSet, out: &mut String) {
    if set.contains(c) {
        let mut buf = [0u8; 4];
        for &b in c.encode_utf8(&mut buf).as_bytes() {
            push_percent_byte(out, b);
        }
    } else {
        out.push(c);
    }
}

/// UTF-8 percent-encodes a string with the given set.
pub fn percent_encode(input: &str, set: EncodeSet) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        encode_char(c, set, &mut out);
    }
    out
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Percent-decodes a byte sequence. A `%` that two hexadecimal digits do not follow stays.
pub fn percent_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if b == b'%' && i + 2 < input.len() {
            if let (Some(h), Some(l)) = (hex_value(input[i + 1]), hex_value(input[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Percent-decodes a string and decodes the bytes as UTF-8. Bytes that are not UTF-8 become U+FFFD.
pub fn percent_decode_to_string(input: &str) -> String {
    String::from_utf8_lossy(&percent_decode(input.as_bytes())).into_owned()
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// The reason for which the URL parser or the host parser gives failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The input has no scheme, and there is no base URL (or the base URL has an opaque path).
    RelativeWithoutBase,
    /// A setter got a value that is not a scheme.
    InvalidScheme,
    /// The input has credentials or a special scheme, but no host.
    HostMissing,
    /// The host is not valid.
    InvalidHost,
    /// The port is not a number, or it is larger than 65535.
    InvalidPort,
    /// The host is a non-ASCII domain that needs the UTS 46 table. This file has no table.
    /// This is not a statement that the domain is invalid.
    IdnaNotSupported,
    /// The serialization of the URL is longer than [`MAX_URL_LEN`].
    TooLong,
}

/// The largest number of bytes of a URL that the parser gives: 2 MiB, the limit of Chromium. A page keeps the
/// URL of each document and of each history entry, and a script controls their length. A `data:` URL has no
/// limit: an image can be a long `data:` URL (`HTMLCanvasElement.toDataURL`).
pub const MAX_URL_LEN: usize = 2 << 20;

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ParseError::RelativeWithoutBase => "relative URL without a base URL",
            ParseError::InvalidScheme => "invalid scheme",
            ParseError::HostMissing => "missing host",
            ParseError::InvalidHost => "invalid host",
            ParseError::InvalidPort => "invalid port",
            ParseError::IdnaNotSupported => "internationalized domain name is not supported",
            ParseError::TooLong => "the URL is longer than 2 MiB",
        })
    }
}

impl std::error::Error for ParseError {}

// ---------------------------------------------------------------------------------------------
// Punycode (RFC 3492)
// ---------------------------------------------------------------------------------------------

const PUNY_BASE: u32 = 36;
const PUNY_TMIN: u32 = 1;
const PUNY_TMAX: u32 = 26;
const PUNY_SKEW: u32 = 38;
const PUNY_DAMP: u32 = 700;
const PUNY_INITIAL_BIAS: u32 = 72;
const PUNY_INITIAL_N: u32 = 128;

fn puny_adapt(mut delta: u32, num_points: u32, first: bool) -> u32 {
    delta = if first { delta / PUNY_DAMP } else { delta / 2 };
    delta += delta / num_points;
    let mut k = 0;
    while delta > ((PUNY_BASE - PUNY_TMIN) * PUNY_TMAX) / 2 {
        delta /= PUNY_BASE - PUNY_TMIN;
        k += PUNY_BASE;
    }
    k + (((PUNY_BASE - PUNY_TMIN + 1) * delta) / (delta + PUNY_SKEW))
}

fn puny_digit(d: u32) -> char {
    if d < 26 {
        (b'a' + d as u8) as char
    } else {
        (b'0' + (d as u8 - 26)) as char
    }
}

fn puny_threshold(k: u32, bias: u32) -> u32 {
    if k <= bias {
        PUNY_TMIN
    } else if k >= bias + PUNY_TMAX {
        PUNY_TMAX
    } else {
        k - bias
    }
}

/// Encodes a string of code points as Punycode (RFC 3492, section 6.3). The result has no
/// `xn--` prefix. The result is `None` on overflow.
pub fn punycode_encode(input: &str) -> Option<String> {
    let chars: Vec<u32> = input.chars().map(|c| c as u32).collect();
    let mut out: String = input.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    let mut handled = basic;
    if basic > 0 {
        out.push('-');
    }
    let mut n = PUNY_INITIAL_N;
    let mut delta: u32 = 0;
    let mut bias = PUNY_INITIAL_BIAS;
    while (handled as usize) < chars.len() {
        let m = chars.iter().copied().filter(|&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
        n = m;
        for &c in &chars {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = PUNY_BASE;
                loop {
                    let t = puny_threshold(k, bias);
                    if q < t {
                        break;
                    }
                    out.push(puny_digit(t + (q - t) % (PUNY_BASE - t)));
                    q = (q - t) / (PUNY_BASE - t);
                    k += PUNY_BASE;
                }
                out.push(puny_digit(q));
                bias = puny_adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(out)
}

/// Decodes Punycode (RFC 3492, section 6.2). The input has no `xn--` prefix.
/// The result is `None` if the input is not valid Punycode.
pub fn punycode_decode(input: &str) -> Option<String> {
    if !input.is_ascii() {
        return None;
    }
    let (basic, rest) = match input.rfind('-') {
        Some(pos) => (&input[..pos], &input[pos + 1..]),
        None => ("", input),
    };
    let mut out: Vec<char> = basic.chars().collect();
    let mut n = PUNY_INITIAL_N;
    let mut i: u32 = 0;
    let mut bias = PUNY_INITIAL_BIAS;
    let mut bytes = rest.bytes();
    while let Some(first) = bytes.next() {
        let old_i = i;
        let mut w: u32 = 1;
        let mut k = PUNY_BASE;
        let mut byte = first;
        loop {
            let digit = match byte {
                b'a'..=b'z' => u32::from(byte - b'a'),
                b'A'..=b'Z' => u32::from(byte - b'A'),
                b'0'..=b'9' => u32::from(byte - b'0') + 26,
                _ => return None,
            };
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = puny_threshold(k, bias);
            if digit < t {
                break;
            }
            w = w.checked_mul(PUNY_BASE - t)?;
            k += PUNY_BASE;
            byte = bytes.next()?;
        }
        let len = out.len() as u32 + 1;
        bias = puny_adapt(i - old_i, len, old_i == 0);
        n = n.checked_add(i / len)?;
        i %= len;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out.into_iter().collect())
}

// ---------------------------------------------------------------------------------------------
// IDNA (in part)
// ---------------------------------------------------------------------------------------------

/// Tells whether a non-ASCII code point is valid in UTS 46 without a mapping, and is in the
/// list of code points that this file can decide (see the module documentation).
fn idna_known_valid(c: char) -> bool {
    match c {
        '\u{DF}'..='\u{FF}' => true,
        '\u{100}'..='\u{17E}' => {
            // UTS 46 maps these code points to other letters.
            !matches!(c, '\u{132}' | '\u{133}' | '\u{13F}' | '\u{140}' | '\u{149}')
                && gloria_js::unicode::lowercase(c).eq(std::iter::once(c))
        }
        '\u{3AC}'..='\u{3CE}' => true,
        '\u{430}'..='\u{45F}' => true,
        '\u{3005}'..='\u{3007}' => true,
        '\u{3041}'..='\u{3096}' => true,
        '\u{30A1}'..='\u{30FA}' | '\u{30FC}' => true,
        '\u{3400}'..='\u{4DBF}' => true,
        '\u{4E00}'..='\u{9FFF}' => true,
        '\u{AC00}'..='\u{D7A3}' => true,
        _ => false,
    }
}

/// Validates a label that starts with `xn--`. `label` is in lowercase.
fn check_punycode_label(label: &str) -> Result<(), ParseError> {
    let decoded = punycode_decode(&label[4..]).ok_or(ParseError::InvalidHost)?;
    if decoded.is_ascii() {
        return Err(ParseError::InvalidHost);
    }
    for c in decoded.chars() {
        if c.is_ascii() {
            if c.is_ascii_uppercase() || c == '.' {
                return Err(ParseError::InvalidHost);
            }
        } else if !idna_known_valid(c) {
            return Err(ParseError::IdnaNotSupported);
        }
    }
    if punycode_encode(&decoded).as_deref() != Some(&label[4..]) {
        return Err(ParseError::InvalidHost);
    }
    Ok(())
}

/// The "domain to ASCII" operation of the URL Standard, section 3.3, with `beStrict` false.
///
/// This function does not have the UTS 46 table. For a domain that it cannot decide, the result
/// is [`ParseError::IdnaNotSupported`]. See the module documentation for the list of inputs
/// that it can decide.
pub fn domain_to_ascii(domain: &str) -> Result<String, ParseError> {
    let mut mapped = String::with_capacity(domain.len());
    for c in domain.chars() {
        if c.is_ascii() {
            mapped.push(c.to_ascii_lowercase());
            continue;
        }
        match c {
            '\u{AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}' | '\u{FE00}'..='\u{FE0F}' => {}
            '\u{3002}' | '\u{FF0E}' | '\u{FF61}' => mapped.push('.'),
            '\u{FF01}'..='\u{FF5E}' => {
                let ascii = char::from_u32(c as u32 - 0xFEE0).ok_or(ParseError::InvalidHost)?;
                mapped.push(ascii.to_ascii_lowercase());
            }
            '\u{FFFD}' => return Err(ParseError::InvalidHost),
            _ => {
                let mut lower = gloria_js::unicode::lowercase(c);
                match (lower.next(), lower.next()) {
                    (Some(l), None) if idna_known_valid(l) => mapped.push(l),
                    _ => return Err(ParseError::IdnaNotSupported),
                }
            }
        }
    }
    let mut result = String::with_capacity(mapped.len());
    for (index, label) in mapped.split('.').enumerate() {
        if index > 0 {
            result.push('.');
        }
        if label.starts_with("xn--") {
            check_punycode_label(label)?;
            result.push_str(label);
        } else if label.is_ascii() {
            result.push_str(label);
        } else {
            result.push_str("xn--");
            result.push_str(&punycode_encode(label).ok_or(ParseError::InvalidHost)?);
        }
    }
    if result.is_empty() || result.chars().any(is_forbidden_domain_code_point) {
        return Err(ParseError::InvalidHost);
    }
    Ok(result)
}

/// The "domain to Unicode" operation for display: it decodes each `xn--` label.
/// A label that is not valid Punycode stays as it is.
pub fn domain_to_unicode(domain: &str) -> String {
    let labels: Vec<String> = domain
        .split('.')
        .map(|label| match label.strip_prefix("xn--").and_then(punycode_decode) {
            Some(decoded) => decoded,
            None => label.to_string(),
        })
        .collect();
    labels.join(".")
}

// ---------------------------------------------------------------------------------------------
// Hosts
// ---------------------------------------------------------------------------------------------

/// Tells whether a code point is a forbidden host code point (URL Standard, section 3.1).
pub fn is_forbidden_host_code_point(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t' | '\n' | '\r' | ' ' | '#' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|'
    )
}

/// Tells whether a code point is a forbidden domain code point (URL Standard, section 3.1).
pub fn is_forbidden_domain_code_point(c: char) -> bool {
    is_forbidden_host_code_point(c) || c <= '\u{1F}' || c == '%' || c == '\u{7F}'
}

/// A host of the URL Standard, section 3.1.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    /// A domain in ASCII (lowercase, with Punycode labels).
    Domain(String),
    /// An IPv4 address.
    Ipv4(u32),
    /// An IPv6 address as eight 16-bit pieces.
    Ipv6([u16; 8]),
    /// An opaque host. Only a URL that is not special has an opaque host.
    Opaque(String),
    /// The empty host.
    Empty,
}

impl Host {
    /// The host parser (URL Standard, section 3.5).
    /// `is_opaque` is true for a URL that is not special.
    pub fn parse(input: &str, is_opaque: bool) -> Result<Host, ParseError> {
        if let Some(rest) = input.strip_prefix('[') {
            let inner = rest.strip_suffix(']').ok_or(ParseError::InvalidHost)?;
            return parse_ipv6(inner).map(Host::Ipv6).ok_or(ParseError::InvalidHost);
        }
        if is_opaque {
            if input.chars().any(is_forbidden_host_code_point) {
                return Err(ParseError::InvalidHost);
            }
            if input.is_empty() {
                return Ok(Host::Empty);
            }
            return Ok(Host::Opaque(percent_encode(input, EncodeSet::C0Control)));
        }
        let domain = percent_decode_to_string(input);
        let ascii = domain_to_ascii(&domain)?;
        if ends_in_a_number(&ascii) {
            return parse_ipv4(&ascii).map(Host::Ipv4).ok_or(ParseError::InvalidHost);
        }
        Ok(Host::Domain(ascii))
    }

    /// The host serializer (URL Standard, section 3.6).
    pub fn serialize(&self) -> String {
        match self {
            Host::Domain(s) | Host::Opaque(s) => s.clone(),
            Host::Ipv4(n) => format!("{}.{}.{}.{}", n >> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255),
            Host::Ipv6(pieces) => format!("[{}]", serialize_ipv6(pieces)),
            Host::Empty => String::new(),
        }
    }

    /// Tells whether the host is an IPv4 address or an IPv6 address.
    pub fn is_ip_address(&self) -> bool {
        matches!(self, Host::Ipv4(_) | Host::Ipv6(_))
    }
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.serialize())
    }
}

fn ends_in_a_number(input: &str) -> bool {
    let mut parts: Vec<&str> = input.split('.').collect();
    if parts.last() == Some(&"") {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let Some(last) = parts.last() else { return false };
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    parse_ipv4_number(last).is_some()
}

/// The IPv4 number parser. An overflow gives `u64::MAX`, which is larger than each limit.
fn parse_ipv4_number(input: &str) -> Option<u64> {
    if input.is_empty() {
        return None;
    }
    let (digits, radix) = if let Some(rest) = input.strip_prefix("0x").or_else(|| input.strip_prefix("0X")) {
        (rest, 16)
    } else if input.len() >= 2 && input.starts_with('0') {
        (&input[1..], 8)
    } else {
        (input, 10)
    };
    if digits.is_empty() {
        return Some(0);
    }
    let mut value: u64 = 0;
    for c in digits.chars() {
        let digit = u64::from(c.to_digit(radix)?);
        value = value.saturating_mul(u64::from(radix)).saturating_add(digit);
    }
    Some(value)
}

fn parse_ipv4(input: &str) -> Option<u32> {
    let mut parts: Vec<&str> = input.split('.').collect();
    if parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(4);
    for part in &parts {
        numbers.push(parse_ipv4_number(part)?);
    }
    let last = numbers.pop()?;
    if numbers.iter().any(|&n| n > 255) {
        return None;
    }
    if last >= 256u64.pow(4 - numbers.len() as u32) {
        return None;
    }
    let mut ipv4 = last;
    for (counter, n) in numbers.iter().enumerate() {
        ipv4 += n * 256u64.pow(3 - counter as u32);
    }
    u32::try_from(ipv4).ok()
}

fn parse_ipv6(input: &str) -> Option<[u16; 8]> {
    let chars: Vec<char> = input.chars().collect();
    let at = |p: usize| chars.get(p).copied();
    let mut address = [0u16; 8];
    let mut piece_index = 0usize;
    let mut compress: Option<usize> = None;
    let mut p = 0usize;
    if at(p) == Some(':') {
        if at(p + 1) != Some(':') {
            return None;
        }
        p += 2;
        piece_index += 1;
        compress = Some(piece_index);
    }
    while at(p).is_some() {
        if piece_index == 8 {
            return None;
        }
        if at(p) == Some(':') {
            if compress.is_some() {
                return None;
            }
            p += 1;
            piece_index += 1;
            compress = Some(piece_index);
            continue;
        }
        let mut value: u32 = 0;
        let mut length = 0;
        while length < 4 {
            let Some(digit) = at(p).and_then(|c| c.to_digit(16)) else { break };
            value = value * 16 + digit;
            p += 1;
            length += 1;
        }
        if at(p) == Some('.') {
            if length == 0 {
                return None;
            }
            p -= length;
            if piece_index > 6 {
                return None;
            }
            let mut numbers_seen = 0;
            while at(p).is_some() {
                let mut ipv4_piece: Option<u32> = None;
                if numbers_seen > 0 {
                    if at(p) == Some('.') && numbers_seen < 4 {
                        p += 1;
                    } else {
                        return None;
                    }
                }
                at(p).filter(char::is_ascii_digit)?;
                while let Some(number) = at(p).and_then(|c| c.to_digit(10)) {
                    ipv4_piece = match ipv4_piece {
                        None => Some(number),
                        Some(0) => return None,
                        Some(piece) => Some(piece * 10 + number),
                    };
                    if ipv4_piece > Some(255) {
                        return None;
                    }
                    p += 1;
                }
                address[piece_index] = address[piece_index] * 0x100 + ipv4_piece? as u16;
                numbers_seen += 1;
                if numbers_seen == 2 || numbers_seen == 4 {
                    piece_index += 1;
                }
            }
            if numbers_seen != 4 {
                return None;
            }
            break;
        } else if at(p) == Some(':') {
            p += 1;
            at(p)?;
        } else if at(p).is_some() {
            return None;
        }
        address[piece_index] = value as u16;
        piece_index += 1;
    }
    if let Some(compress) = compress {
        let mut swaps = piece_index - compress;
        piece_index = 7;
        while piece_index != 0 && swaps > 0 {
            address.swap(piece_index, compress + swaps - 1);
            piece_index -= 1;
            swaps -= 1;
        }
    } else if piece_index != 8 {
        return None;
    }
    Some(address)
}

fn serialize_ipv6(pieces: &[u16; 8]) -> String {
    // Find the first longest sequence of zero pieces. Its length must be larger than 1.
    let mut compress: Option<usize> = None;
    let mut best_len = 1;
    let mut i = 0;
    while i < 8 {
        if pieces[i] == 0 {
            let start = i;
            while i < 8 && pieces[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                best_len = i - start;
                compress = Some(start);
            }
        } else {
            i += 1;
        }
    }
    let mut out = String::new();
    let mut ignore0 = false;
    for (index, piece) in pieces.iter().enumerate() {
        if ignore0 && *piece == 0 {
            continue;
        }
        ignore0 = false;
        if compress == Some(index) {
            out.push_str(if index == 0 { "::" } else { ":" });
            ignore0 = true;
            continue;
        }
        let _ = write!(out, "{piece:x}");
        if index != 7 {
            out.push(':');
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The URL record
// ---------------------------------------------------------------------------------------------

/// The path of a URL: an opaque string or a list of segments.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Path {
    Opaque(String),
    List(Vec<String>),
}

/// A URL record (URL Standard, section 4.1).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Url {
    scheme: String,
    username: String,
    password: String,
    host: Option<Host>,
    port: Option<u16>,
    path: Path,
    query: Option<String>,
    fragment: Option<String>,
}

/// Tells whether a scheme is a special scheme.
pub fn is_special_scheme(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "file" | "http" | "https" | "ws" | "wss")
}

/// Gives the default port of a special scheme.
pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "ftp" => Some(21),
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Hostname,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

fn is_windows_drive_letter(s: &[char]) -> bool {
    s.len() == 2 && s[0].is_ascii_alphabetic() && (s[1] == ':' || s[1] == '|')
}

fn is_normalized_windows_drive_letter(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn starts_with_windows_drive_letter(s: &[char]) -> bool {
    s.len() >= 2 && is_windows_drive_letter(&s[..2]) && (s.len() == 2 || matches!(s[2], '/' | '\\' | '?' | '#'))
}

fn is_single_dot(s: &str) -> bool {
    s == "." || s.eq_ignore_ascii_case("%2e")
}

fn is_double_dot(s: &str) -> bool {
    s == ".." || s.eq_ignore_ascii_case(".%2e") || s.eq_ignore_ascii_case("%2e.") || s.eq_ignore_ascii_case("%2e%2e")
}

fn strip_tab_and_newline(input: &str) -> Vec<char> {
    input.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect()
}

impl Url {
    fn blank() -> Url {
        Url {
            scheme: String::new(),
            username: String::new(),
            password: String::new(),
            host: None,
            port: None,
            path: Path::List(Vec::new()),
            query: None,
            fragment: None,
        }
    }

    /// The URL parser (URL Standard, section 4.4), with UTF-8 as the encoding. A URL that is longer than
    /// [`MAX_URL_LEN`] is failure, except a `data:` URL.
    pub fn parse(input: &str, base: Option<&Url>) -> Result<Url, ParseError> {
        let trimmed = input.trim_matches(|c: char| c <= ' ');
        let chars = strip_tab_and_newline(trimmed);
        let mut url = Url::blank();
        url.run(&chars, base, None)?;
        if url.serialized_len() > MAX_URL_LEN && url.scheme != "data" {
            return Err(ParseError::TooLong);
        }
        Ok(url)
    }

    /// The number of bytes of `href`, or a little more. The function does not make the string.
    fn serialized_len(&self) -> usize {
        let host = match &self.host {
            Some(Host::Domain(s) | Host::Opaque(s)) => s.len(),
            Some(Host::Ipv4(_) | Host::Ipv6(_)) => 41,
            Some(Host::Empty) | None => 0,
        };
        let path = match &self.path {
            Path::Opaque(s) => s.len(),
            Path::List(list) => list.iter().map(|s| s.len() + 1).sum(),
        };
        // The separators, the port, and the "/." before a path that starts with an empty segment.
        let other = 16;
        self.scheme.len() + self.username.len() + self.password.len() + host + path + self.query.as_ref().map_or(0, String::len) + self.fragment.as_ref().map_or(0, String::len) + other
    }

    /// Tells whether the input parses (the `URL.canParse()` function).
    pub fn can_parse(input: &str, base: Option<&Url>) -> bool {
        Url::parse(input, base).is_ok()
    }

    // --- The record ---

    /// The scheme, without the colon.
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// The host of the record. `None` is the null host.
    pub fn host_record(&self) -> Option<&Host> {
        self.host.as_ref()
    }

    /// The port of the record. `None` is the null port (also for the default port).
    pub fn port_number(&self) -> Option<u16> {
        self.port
    }

    /// The port, or the default port of the scheme if the port is null.
    pub fn port_or_default(&self) -> Option<u16> {
        self.port.or_else(|| default_port(&self.scheme))
    }

    /// The path of the record.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The query of the record, without the question mark.
    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    /// The fragment of the record, without the number sign.
    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    /// Sets the fragment of the record. The caller gives a string that is already encoded.
    pub fn set_fragment(&mut self, fragment: Option<&str>) {
        self.fragment = fragment.map(str::to_string);
    }

    /// Sets the query of the record. The caller gives a string that is already encoded.
    /// Form submission and `URLSearchParams` use this.
    pub fn set_query(&mut self, query: Option<&str>) {
        self.query = query.map(str::to_string);
    }

    /// Tells whether the scheme is a special scheme.
    pub fn is_special(&self) -> bool {
        is_special_scheme(&self.scheme)
    }

    /// Tells whether the path is opaque.
    pub fn has_opaque_path(&self) -> bool {
        matches!(self.path, Path::Opaque(_))
    }

    /// Tells whether the username or the password is not empty.
    pub fn includes_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    fn cannot_have_username_password_port(&self) -> bool {
        matches!(self.host, None | Some(Host::Empty)) || self.scheme == "file"
    }

    fn segments(&mut self) -> &mut Vec<String> {
        if let Path::Opaque(_) = self.path {
            self.path = Path::List(Vec::new());
        }
        match &mut self.path {
            Path::List(list) => list,
            Path::Opaque(_) => unreachable!("the path is a list after the assignment above"),
        }
    }

    fn shorten_path(&mut self) {
        let is_file = self.scheme == "file";
        let path = self.segments();
        if is_file && path.len() == 1 && is_normalized_windows_drive_letter(&path[0]) {
            return;
        }
        path.pop();
    }

    // --- Serialization ---

    /// The URL serializer (URL Standard, section 4.5).
    pub fn serialize(&self, exclude_fragment: bool) -> String {
        let mut out = String::new();
        out.push_str(&self.scheme);
        out.push(':');
        if let Some(host) = &self.host {
            out.push_str("//");
            if self.includes_credentials() {
                out.push_str(&self.username);
                if !self.password.is_empty() {
                    out.push(':');
                    out.push_str(&self.password);
                }
                out.push('@');
            }
            out.push_str(&host.serialize());
            if let Some(port) = self.port {
                let _ = write!(out, ":{port}");
            }
        } else if let Path::List(list) = &self.path {
            if list.len() > 1 && list[0].is_empty() {
                out.push_str("/.");
            }
        }
        out.push_str(&self.pathname());
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        if !exclude_fragment {
            if let Some(fragment) = &self.fragment {
                out.push('#');
                out.push_str(fragment);
            }
        }
        out
    }

    // --- The getters of the URL interface (section 6.1) ---

    /// The `href` getter: the serialization of the URL.
    pub fn href(&self) -> String {
        self.serialize(false)
    }

    /// The `protocol` getter: the scheme and a colon.
    pub fn protocol(&self) -> String {
        format!("{}:", self.scheme)
    }

    /// The `username` getter.
    pub fn username(&self) -> &str {
        &self.username
    }

    /// The `password` getter.
    pub fn password(&self) -> &str {
        &self.password
    }

    /// The `host` getter: the host, and the port if it is not null.
    pub fn host(&self) -> String {
        match (&self.host, self.port) {
            (None, _) => String::new(),
            (Some(host), None) => host.serialize(),
            (Some(host), Some(port)) => format!("{}:{port}", host.serialize()),
        }
    }

    /// The `hostname` getter.
    pub fn hostname(&self) -> String {
        self.host.as_ref().map(Host::serialize).unwrap_or_default()
    }

    /// The `port` getter: the empty string if the port is null.
    pub fn port(&self) -> String {
        self.port.map(|p| p.to_string()).unwrap_or_default()
    }

    /// The `pathname` getter: the URL path serializer.
    pub fn pathname(&self) -> String {
        match &self.path {
            Path::Opaque(s) => s.clone(),
            Path::List(list) => {
                let mut out = String::new();
                for segment in list {
                    out.push('/');
                    out.push_str(segment);
                }
                out
            }
        }
    }

    /// The `search` getter: the empty string, or a question mark and the query.
    pub fn search(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => format!("?{q}"),
            _ => String::new(),
        }
    }

    /// The `hash` getter: the empty string, or a number sign and the fragment.
    pub fn hash(&self) -> String {
        match &self.fragment {
            Some(f) if !f.is_empty() => format!("#{f}"),
            _ => String::new(),
        }
    }

    /// The origin of the URL (URL Standard, section 4.7).
    pub fn origin(&self) -> Origin {
        match self.scheme.as_str() {
            "blob" => match Url::parse(&self.pathname(), None) {
                Ok(inner) if inner.scheme == "http" || inner.scheme == "https" => inner.origin(),
                _ => Origin::Opaque,
            },
            "ftp" | "http" | "https" | "ws" | "wss" => match &self.host {
                Some(host) => Origin::Tuple { scheme: self.scheme.clone(), host: host.clone(), port: self.port },
                None => Origin::Opaque,
            },
            _ => Origin::Opaque,
        }
    }

    // --- The setters of the URL interface (section 6.1) ---

    /// The `href` setter. On failure the URL does not change.
    pub fn set_href(&mut self, value: &str) -> Result<(), ParseError> {
        *self = Url::parse(value, None)?;
        Ok(())
    }

    /// The `protocol` setter.
    pub fn set_protocol(&mut self, value: &str) {
        let mut chars = strip_tab_and_newline(value);
        chars.push(':');
        let _ = self.run(&chars, None, Some(State::SchemeStart));
    }

    /// The `username` setter.
    pub fn set_username(&mut self, value: &str) {
        if !self.cannot_have_username_password_port() {
            self.username = percent_encode(value, EncodeSet::Userinfo);
        }
    }

    /// The `password` setter.
    pub fn set_password(&mut self, value: &str) {
        if !self.cannot_have_username_password_port() {
            self.password = percent_encode(value, EncodeSet::Userinfo);
        }
    }

    /// The `host` setter.
    pub fn set_host(&mut self, value: &str) {
        if !self.has_opaque_path() {
            let _ = self.run(&strip_tab_and_newline(value), None, Some(State::Host));
        }
    }

    /// The `hostname` setter.
    pub fn set_hostname(&mut self, value: &str) {
        if !self.has_opaque_path() {
            let _ = self.run(&strip_tab_and_newline(value), None, Some(State::Hostname));
        }
    }

    /// The `port` setter.
    pub fn set_port(&mut self, value: &str) {
        if self.cannot_have_username_password_port() {
            return;
        }
        if value.is_empty() {
            self.port = None;
        } else {
            let _ = self.run(&strip_tab_and_newline(value), None, Some(State::Port));
        }
    }

    /// The `pathname` setter.
    pub fn set_pathname(&mut self, value: &str) {
        if self.has_opaque_path() {
            return;
        }
        self.path = Path::List(Vec::new());
        let _ = self.run(&strip_tab_and_newline(value), None, Some(State::PathStart));
    }

    /// The `search` setter.
    pub fn set_search(&mut self, value: &str) {
        if value.is_empty() {
            self.query = None;
            return;
        }
        let input = value.strip_prefix('?').unwrap_or(value);
        self.query = Some(String::new());
        let _ = self.run(&strip_tab_and_newline(input), None, Some(State::Query));
    }

    /// The `hash` setter.
    pub fn set_hash(&mut self, value: &str) {
        if value.is_empty() {
            self.fragment = None;
            return;
        }
        let input = value.strip_prefix('#').unwrap_or(value);
        self.fragment = Some(String::new());
        let _ = self.run(&strip_tab_and_newline(input), None, Some(State::Fragment));
    }

    // --- The basic URL parser (section 4.4) ---

    /// Runs the state machine on `self`. `over` is the state override.
    fn run(&mut self, input: &[char], base: Option<&Url>, over: Option<State>) -> Result<(), ParseError> {
        let mut state = over.unwrap_or(State::SchemeStart);
        let mut buffer = String::new();
        let mut at_sign_seen = false;
        let mut inside_brackets = false;
        let mut password_token_seen = false;
        let len = input.len() as isize;
        let at = |i: isize| if i >= 0 && i < len { Some(input[i as usize]) } else { None };
        let mut p: isize = 0;
        loop {
            let c = at(p);
            let special = self.is_special();
            let is_slash = c == Some('/') || (special && c == Some('\\'));
            match state {
                State::SchemeStart => match c {
                    Some(ch) if ch.is_ascii_alphabetic() => {
                        buffer.push(ch.to_ascii_lowercase());
                        state = State::Scheme;
                    }
                    _ if over.is_none() => {
                        state = State::NoScheme;
                        p -= 1;
                    }
                    _ => return Err(ParseError::InvalidScheme),
                },
                State::Scheme => match c {
                    Some(ch) if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.') => {
                        buffer.push(ch.to_ascii_lowercase());
                    }
                    Some(':') => {
                        if over.is_some() {
                            if special != is_special_scheme(&buffer) {
                                return Ok(());
                            }
                            if (self.includes_credentials() || self.port.is_some()) && buffer == "file" {
                                return Ok(());
                            }
                            if self.scheme == "file" && self.host == Some(Host::Empty) {
                                return Ok(());
                            }
                        }
                        self.scheme = std::mem::take(&mut buffer);
                        if over.is_some() {
                            if self.port == default_port(&self.scheme) {
                                self.port = None;
                            }
                            return Ok(());
                        }
                        if self.scheme == "file" {
                            state = State::File;
                        } else if self.is_special() && base.is_some_and(|b| b.scheme == self.scheme) {
                            state = State::SpecialRelativeOrAuthority;
                        } else if self.is_special() {
                            state = State::SpecialAuthoritySlashes;
                        } else if at(p + 1) == Some('/') {
                            state = State::PathOrAuthority;
                            p += 1;
                        } else {
                            self.path = Path::Opaque(String::new());
                            state = State::OpaquePath;
                        }
                    }
                    _ if over.is_none() => {
                        buffer.clear();
                        state = State::NoScheme;
                        p = -1;
                    }
                    _ => return Err(ParseError::InvalidScheme),
                },
                State::NoScheme => {
                    let Some(base) = base else { return Err(ParseError::RelativeWithoutBase) };
                    if base.has_opaque_path() {
                        if c != Some('#') {
                            return Err(ParseError::RelativeWithoutBase);
                        }
                        self.scheme = base.scheme.clone();
                        self.path = base.path.clone();
                        self.query = base.query.clone();
                        self.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if base.scheme != "file" {
                        state = State::Relative;
                        p -= 1;
                    } else {
                        state = State::File;
                        p -= 1;
                    }
                }
                State::SpecialRelativeOrAuthority => {
                    if c == Some('/') && at(p + 1) == Some('/') {
                        state = State::SpecialAuthorityIgnoreSlashes;
                        p += 1;
                    } else {
                        state = State::Relative;
                        p -= 1;
                    }
                }
                State::PathOrAuthority => {
                    if c == Some('/') {
                        state = State::Authority;
                    } else {
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::Relative => {
                    let Some(base) = base else { return Err(ParseError::RelativeWithoutBase) };
                    self.scheme = base.scheme.clone();
                    if c == Some('/') || (self.is_special() && c == Some('\\')) {
                        state = State::RelativeSlash;
                    } else {
                        self.username = base.username.clone();
                        self.password = base.password.clone();
                        self.host = base.host.clone();
                        self.port = base.port;
                        self.path = base.path.clone();
                        self.query = base.query.clone();
                        match c {
                            Some('?') => {
                                self.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.query = None;
                                self.shorten_path();
                                state = State::Path;
                                p -= 1;
                            }
                            None => {}
                        }
                    }
                }
                State::RelativeSlash => {
                    if special && (c == Some('/') || c == Some('\\')) {
                        state = State::SpecialAuthorityIgnoreSlashes;
                    } else if c == Some('/') {
                        state = State::Authority;
                    } else {
                        if let Some(base) = base {
                            self.username = base.username.clone();
                            self.password = base.password.clone();
                            self.host = base.host.clone();
                            self.port = base.port;
                        }
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::SpecialAuthoritySlashes => {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    if c == Some('/') && at(p + 1) == Some('/') {
                        p += 1;
                    } else {
                        p -= 1;
                    }
                }
                State::SpecialAuthorityIgnoreSlashes => {
                    if c != Some('/') && c != Some('\\') {
                        state = State::Authority;
                        p -= 1;
                    }
                }
                State::Authority => {
                    if c == Some('@') {
                        if at_sign_seen {
                            buffer.insert_str(0, "%40");
                        }
                        at_sign_seen = true;
                        for cp in buffer.chars() {
                            if cp == ':' && !password_token_seen {
                                password_token_seen = true;
                                continue;
                            }
                            let target = if password_token_seen { &mut self.password } else { &mut self.username };
                            encode_char(cp, EncodeSet::Userinfo, target);
                        }
                        buffer.clear();
                    } else if matches!(c, None | Some('/' | '?' | '#')) || is_slash {
                        if at_sign_seen && buffer.is_empty() {
                            return Err(ParseError::HostMissing);
                        }
                        p -= buffer.chars().count() as isize + 1;
                        buffer.clear();
                        state = State::Host;
                    } else if let Some(ch) = c {
                        buffer.push(ch);
                    }
                }
                State::Host | State::Hostname => {
                    if over.is_some() && self.scheme == "file" {
                        p -= 1;
                        state = State::FileHost;
                    } else if c == Some(':') && !inside_brackets {
                        if buffer.is_empty() {
                            return Err(ParseError::HostMissing);
                        }
                        if over == Some(State::Hostname) {
                            return Err(ParseError::InvalidHost);
                        }
                        self.host = Some(Host::parse(&buffer, !special)?);
                        buffer.clear();
                        state = State::Port;
                    } else if matches!(c, None | Some('/' | '?' | '#')) || is_slash {
                        p -= 1;
                        if special && buffer.is_empty() {
                            return Err(ParseError::HostMissing);
                        }
                        if over.is_some() && buffer.is_empty() && (self.includes_credentials() || self.port.is_some())
                        {
                            return Err(ParseError::HostMissing);
                        }
                        self.host = Some(Host::parse(&buffer, !special)?);
                        buffer.clear();
                        state = State::PathStart;
                        if over.is_some() {
                            return Ok(());
                        }
                    } else if let Some(ch) = c {
                        if ch == '[' {
                            inside_brackets = true;
                        }
                        if ch == ']' {
                            inside_brackets = false;
                        }
                        buffer.push(ch);
                    }
                }
                State::Port => match c {
                    Some(ch) if ch.is_ascii_digit() => buffer.push(ch),
                    _ if matches!(c, None | Some('/' | '?' | '#')) || is_slash || over.is_some() => {
                        if !buffer.is_empty() {
                            // More than five digits can be a valid port only with leading zeros.
                            let digits = buffer.trim_start_matches('0');
                            let port: u16 = if digits.is_empty() {
                                0
                            } else {
                                digits.parse().map_err(|_| ParseError::InvalidPort)?
                            };
                            self.port = if default_port(&self.scheme) == Some(port) { None } else { Some(port) };
                            buffer.clear();
                            if over.is_some() {
                                return Ok(());
                            }
                        }
                        if over.is_some() {
                            return Err(ParseError::InvalidPort);
                        }
                        state = State::PathStart;
                        p -= 1;
                    }
                    _ => return Err(ParseError::InvalidPort),
                },
                State::File => {
                    self.scheme = "file".to_string();
                    self.host = Some(Host::Empty);
                    if c == Some('/') || c == Some('\\') {
                        state = State::FileSlash;
                    } else if let Some(base) = base.filter(|b| b.scheme == "file") {
                        self.host = base.host.clone();
                        self.path = base.path.clone();
                        self.query = base.query.clone();
                        match c {
                            Some('?') => {
                                self.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.query = None;
                                if starts_with_windows_drive_letter(&input[p as usize..]) {
                                    self.path = Path::List(Vec::new());
                                } else {
                                    self.shorten_path();
                                }
                                state = State::Path;
                                p -= 1;
                            }
                            None => {}
                        }
                    } else {
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::FileSlash => {
                    if c == Some('/') || c == Some('\\') {
                        state = State::FileHost;
                    } else {
                        if let Some(base) = base.filter(|b| b.scheme == "file") {
                            self.host = base.host.clone();
                            let rest = &input[(p.min(len)) as usize..];
                            if !starts_with_windows_drive_letter(rest) {
                                if let Path::List(list) = &base.path {
                                    if let Some(first) = list.first() {
                                        if is_normalized_windows_drive_letter(first) {
                                            self.segments().push(first.clone());
                                        }
                                    }
                                }
                            }
                        }
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::FileHost => {
                    if matches!(c, None | Some('/' | '\\' | '?' | '#')) {
                        p -= 1;
                        let buffer_chars: Vec<char> = buffer.chars().collect();
                        if over.is_none() && is_windows_drive_letter(&buffer_chars) {
                            state = State::Path;
                        } else if buffer.is_empty() {
                            self.host = Some(Host::Empty);
                            if over.is_some() {
                                return Ok(());
                            }
                            state = State::PathStart;
                        } else {
                            let mut host = Host::parse(&buffer, !special)?;
                            if host == Host::Domain("localhost".to_string()) {
                                host = Host::Empty;
                            }
                            self.host = Some(host);
                            if over.is_some() {
                                return Ok(());
                            }
                            buffer.clear();
                            state = State::PathStart;
                        }
                    } else if let Some(ch) = c {
                        buffer.push(ch);
                    }
                }
                State::PathStart => {
                    if special {
                        state = State::Path;
                        if c != Some('/') && c != Some('\\') {
                            p -= 1;
                        }
                    } else if over.is_none() && c == Some('?') {
                        self.query = Some(String::new());
                        state = State::Query;
                    } else if over.is_none() && c == Some('#') {
                        self.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        state = State::Path;
                        if c != Some('/') {
                            p -= 1;
                        }
                    } else if over.is_some() && self.host.is_none() {
                        self.segments().push(String::new());
                    }
                }
                State::Path => {
                    if c.is_none() || is_slash || (over.is_none() && matches!(c, Some('?' | '#'))) {
                        if is_double_dot(&buffer) {
                            self.shorten_path();
                            if !is_slash {
                                self.segments().push(String::new());
                            }
                        } else if is_single_dot(&buffer) {
                            if !is_slash {
                                self.segments().push(String::new());
                            }
                        } else {
                            if self.scheme == "file" && self.segments().is_empty() {
                                let buffer_chars: Vec<char> = buffer.chars().collect();
                                if is_windows_drive_letter(&buffer_chars) {
                                    buffer.replace_range(1..2, ":");
                                }
                            }
                            let segment = std::mem::take(&mut buffer);
                            self.segments().push(segment);
                        }
                        buffer.clear();
                        if c == Some('?') {
                            self.query = Some(String::new());
                            state = State::Query;
                        }
                        if c == Some('#') {
                            self.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                    } else if let Some(ch) = c {
                        encode_char(ch, EncodeSet::Path, &mut buffer);
                    }
                }
                State::OpaquePath => {
                    let Path::Opaque(path) = &mut self.path else {
                        unreachable!("the opaque path state has an opaque path")
                    };
                    match c {
                        Some('?') => {
                            self.query = Some(String::new());
                            state = State::Query;
                        }
                        Some('#') => {
                            self.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                        Some(' ') => {
                            if matches!(at(p + 1), Some('?' | '#')) {
                                path.push_str("%20");
                            } else {
                                path.push(' ');
                            }
                        }
                        Some(ch) => encode_char(ch, EncodeSet::C0Control, path),
                        None => {}
                    }
                }
                State::Query => {
                    if (over.is_none() && c == Some('#')) || c.is_none() {
                        let set = if special { EncodeSet::SpecialQuery } else { EncodeSet::Query };
                        let query = self.query.get_or_insert_with(String::new);
                        for ch in buffer.chars() {
                            encode_char(ch, set, query);
                        }
                        buffer.clear();
                        if c == Some('#') {
                            self.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                    } else if let Some(ch) = c {
                        buffer.push(ch);
                    }
                }
                State::Fragment => {
                    if let Some(ch) = c {
                        encode_char(ch, EncodeSet::Fragment, self.fragment.get_or_insert_with(String::new));
                    }
                }
            }
            if c.is_none() && p >= len {
                break;
            }
            p += 1;
        }
        Ok(())
    }
}

/// The host of a special URL that has this text as its host, for a URL pattern. The text ends at the first `/`, `?`, or `#`.
pub(crate) fn canonical_hostname(text: &str) -> Result<String, ParseError> {
    let mut url = Url::parse("https://dummy.invalid/", None)?;
    url.run(&strip_tab_and_newline(text), None, Some(State::Hostname))?;
    Ok(url.hostname())
}

/// The port of a URL with this scheme (an empty text: no scheme), for a URL pattern.
pub(crate) fn canonical_port(text: &str, scheme: &str) -> Result<String, ParseError> {
    let mut url = Url::parse("dummy://dummy.invalid/", None)?;
    url.scheme = scheme.to_string();
    url.run(&strip_tab_and_newline(text), None, Some(State::Port))?;
    Ok(url.port())
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.href())
    }
}

impl std::str::FromStr for Url {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Url, ParseError> {
        Url::parse(s, None)
    }
}

// ---------------------------------------------------------------------------------------------
// Origins
// ---------------------------------------------------------------------------------------------

/// An origin (HTML Standard, section 7.1.1).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// An opaque origin. This type does not keep its identity.
    Opaque,
    /// A tuple origin. `port` is `None` for the default port of the scheme.
    Tuple { scheme: String, host: Host, port: Option<u16> },
}

impl Origin {
    /// The serialization of the origin. An opaque origin gives `null`.
    pub fn serialize(&self) -> String {
        match self {
            Origin::Opaque => "null".to_string(),
            Origin::Tuple { scheme, host, port } => match port {
                Some(port) => format!("{scheme}://{}:{port}", host.serialize()),
                None => format!("{scheme}://{}", host.serialize()),
            },
        }
    }

    /// Tells whether the origin is opaque.
    pub fn is_opaque(&self) -> bool {
        matches!(self, Origin::Opaque)
    }

    /// The "same origin" check. Two opaque origins are not the same origin here, because
    /// this type does not keep the identity of an opaque origin.
    pub fn same_origin(&self, other: &Origin) -> bool {
        !self.is_opaque() && self == other
    }

    /// The "schemelessly same site" check. `is_public_suffix` tells whether a domain is a
    /// public suffix. The caller supplies it; this file does not have the public suffix list.
    pub fn schemelessly_same_site(&self, other: &Origin, is_public_suffix: &dyn Fn(&str) -> bool) -> bool {
        match (self, other) {
            (Origin::Tuple { host: a, .. }, Origin::Tuple { host: b, .. }) => {
                match (registrable_domain(a, is_public_suffix), registrable_domain(b, is_public_suffix)) {
                    (Some(x), Some(y)) => x == y,
                    (None, None) => a == b,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The "same site" check: schemelessly same site, and the schemes are equal.
    pub fn same_site(&self, other: &Origin, is_public_suffix: &dyn Fn(&str) -> bool) -> bool {
        match (self, other) {
            (Origin::Tuple { scheme: a, .. }, Origin::Tuple { scheme: b, .. }) => {
                a == b && self.schemelessly_same_site(other, is_public_suffix)
            }
            _ => false,
        }
    }
}

/// Gives the registrable domain of a host (URL Standard, section 3.2): the public suffix and
/// the label before it. The result is `None` if the host is not a domain or is a public suffix.
///
/// `is_public_suffix` gets a domain in lowercase without a trailing dot. If it gives `false`
/// for each suffix of the domain, the last label is the public suffix (the `*` rule of the
/// public suffix list).
pub fn registrable_domain(host: &Host, is_public_suffix: &dyn Fn(&str) -> bool) -> Option<String> {
    let Host::Domain(domain) = host else { return None };
    let (name, trailing_dot) = match domain.strip_suffix('.') {
        Some(name) => (name, "."),
        None => (domain.as_str(), ""),
    };
    if name.is_empty() {
        return None;
    }
    // The start index of each suffix, from the longest suffix to the shortest suffix.
    let mut starts = vec![0];
    starts.extend(name.match_indices('.').map(|(i, _)| i + 1));
    let last = starts.len() - 1;
    let suffix_index = starts.iter().position(|&s| is_public_suffix(&name[s..])).unwrap_or(last);
    if suffix_index == 0 {
        return None;
    }
    Some(format!("{}{trailing_dot}", &name[starts[suffix_index - 1]..]))
}

// ---------------------------------------------------------------------------------------------
// application/x-www-form-urlencoded (section 5)
// ---------------------------------------------------------------------------------------------

/// The `application/x-www-form-urlencoded` parser (URL Standard, section 5.1).
pub fn parse_urlencoded(input: &[u8]) -> Vec<(String, String)> {
    let decode = |bytes: &[u8]| {
        let replaced: Vec<u8> = bytes.iter().map(|&b| if b == b'+' { b' ' } else { b }).collect();
        String::from_utf8_lossy(&percent_decode(&replaced)).into_owned()
    };
    input
        .split(|&b| b == b'&')
        .filter(|sequence| !sequence.is_empty())
        .map(|sequence| match sequence.iter().position(|&b| b == b'=') {
            Some(pos) => (decode(&sequence[..pos]), decode(&sequence[pos + 1..])),
            None => (decode(sequence), String::new()),
        })
        .collect()
}

/// The `application/x-www-form-urlencoded` byte serializer for one string.
pub fn urlencoded_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if c == ' ' {
            out.push('+');
        } else {
            encode_char(c, EncodeSet::FormUrlencoded, &mut out);
        }
    }
    out
}

/// The `application/x-www-form-urlencoded` serializer (URL Standard, section 5.2).
pub fn serialize_urlencoded<N: AsRef<str>, V: AsRef<str>>(tuples: &[(N, V)]) -> String {
    let mut out = String::new();
    for (index, (name, value)) in tuples.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        out.push_str(&urlencoded_encode(name.as_ref()));
        out.push('=');
        out.push_str(&urlencoded_encode(value.as_ref()));
    }
    out
}
