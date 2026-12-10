//! Text decoding without a data table: the Encoding Standard (<https://encoding.spec.whatwg.org/>)
//! and the encoding prescan of the HTML Standard.
//!
//! What this file implements:
//!
//! - Encoding Standard, section 4.2: the labels of all encodings ([`encoding_for_label`]).
//! - Encoding Standard, section 6: "decode" with BOM sniffing ([`decode`], [`sniff_bom`]),
//!   "UTF-8 decode", "UTF-8 decode without BOM", and "UTF-8 decode without BOM or fail".
//! - Encoding Standard, section 8.1: the UTF-8 decoder. An invalid sequence gives one U+FFFD
//!   for each maximal subpart, as the standard says.
//! - Encoding Standard, section 9 and 14: the decoder of windows-1252 (also for the labels
//!   `iso-8859-1`, `latin1`, and `ascii`), and the decoders of UTF-16LE and UTF-16BE.
//! - HTML Standard, section 13.2.3.2: "prescan a byte stream to determine its encoding"
//!   ([`prescan_meta_charset`]), with "get an attribute", the algorithm for "extracting a
//!   character encoding from a meta element" ([`extract_charset_from_meta_content`]), and
//!   "get an XML encoding".
//!
//! Known gaps:
//!
//! - This file has its own decoders for UTF-8, UTF-16LE, UTF-16BE, and windows-1252. The other encodings of
//!   the standard (GBK, gb18030, Big5, EUC-JP, ISO-2022-JP, Shift_JIS, EUC-KR, the ISO-8859 family, the other
//!   windows code pages, KOI8, and the others) use the data tables of the crate `encoding_rs`
//!   ([`decode_legacy`], [`encode_legacy`]). [`encoding_for_label`] gives [`EncodingLookup::NotSupported`]
//!   with the name of the encoding for them: give the name to [`decode_legacy`].
//!   `replacement` and `x-user-defined` have no decoder.
//! - The only encoder is [`encode_legacy`], for the submission of a form.
//! - The decoders get all bytes in one call. There is no streaming interface.
//! - The remainder of the "encoding sniffing algorithm" (the transport layer, the parent
//!   document, the frequency analysis, the locale default) is the task of the caller.

/// An encoding that this file can decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Be,
    Utf16Le,
    Windows1252,
}

impl Encoding {
    /// The name of the encoding in the Encoding Standard.
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Be => "UTF-16BE",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Windows1252 => "windows-1252",
        }
    }
}

/// The result of a label lookup for a label that the standard knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodingLookup {
    /// This file has a decoder for the encoding.
    Supported(Encoding),
    /// The label is valid, but this file has no decoder. The value is the name of the encoding.
    NotSupported(&'static str),
}

impl EncodingLookup {
    /// The name of the encoding in the Encoding Standard.
    pub fn name(self) -> &'static str {
        match self {
            EncodingLookup::Supported(encoding) => encoding.name(),
            EncodingLookup::NotSupported(name) => name,
        }
    }
}

const SUPPORTED_LABELS: [(Encoding, &[&str]); 4] = [
    (Encoding::Utf8, &["unicode-1-1-utf-8", "unicode11utf8", "unicode20utf8", "utf-8", "utf8", "x-unicode20utf8"]),
    (
        Encoding::Windows1252,
        &[
            "ansi_x3.4-1968",
            "ascii",
            "cp1252",
            "cp819",
            "csisolatin1",
            "ibm819",
            "iso-8859-1",
            "iso-ir-100",
            "iso8859-1",
            "iso88591",
            "iso_8859-1",
            "iso_8859-1:1987",
            "l1",
            "latin1",
            "us-ascii",
            "windows-1252",
            "x-cp1252",
        ],
    ),
    (Encoding::Utf16Be, &["unicodefffe", "utf-16be"]),
    (
        Encoding::Utf16Le,
        &["csunicode", "iso-10646-ucs-2", "ucs-2", "unicode", "unicodefeff", "utf-16", "utf-16le"],
    ),
];

/// The labels of the encodings that need a data table.
const UNSUPPORTED_LABELS: [(&str, &[&str]); 35] = [
    ("IBM866", &["866", "cp866", "csibm866", "ibm866"]),
    (
        "ISO-8859-2",
        &["csisolatin2", "iso-8859-2", "iso-ir-101", "iso8859-2", "iso88592", "iso_8859-2", "iso_8859-2:1987", "l2", "latin2"],
    ),
    (
        "ISO-8859-3",
        &["csisolatin3", "iso-8859-3", "iso-ir-109", "iso8859-3", "iso88593", "iso_8859-3", "iso_8859-3:1988", "l3", "latin3"],
    ),
    (
        "ISO-8859-4",
        &["csisolatin4", "iso-8859-4", "iso-ir-110", "iso8859-4", "iso88594", "iso_8859-4", "iso_8859-4:1988", "l4", "latin4"],
    ),
    (
        "ISO-8859-5",
        &["csisolatincyrillic", "cyrillic", "iso-8859-5", "iso-ir-144", "iso8859-5", "iso88595", "iso_8859-5", "iso_8859-5:1988"],
    ),
    (
        "ISO-8859-6",
        &[
            "arabic",
            "asmo-708",
            "csiso88596e",
            "csiso88596i",
            "csisolatinarabic",
            "ecma-114",
            "iso-8859-6",
            "iso-8859-6-e",
            "iso-8859-6-i",
            "iso-ir-127",
            "iso8859-6",
            "iso88596",
            "iso_8859-6",
            "iso_8859-6:1987",
        ],
    ),
    (
        "ISO-8859-7",
        &[
            "csisolatingreek",
            "ecma-118",
            "elot_928",
            "greek",
            "greek8",
            "iso-8859-7",
            "iso-ir-126",
            "iso8859-7",
            "iso88597",
            "iso_8859-7",
            "iso_8859-7:1987",
            "sun_eu_greek",
        ],
    ),
    (
        "ISO-8859-8",
        &[
            "csiso88598e",
            "csisolatinhebrew",
            "hebrew",
            "iso-8859-8",
            "iso-8859-8-e",
            "iso-ir-138",
            "iso8859-8",
            "iso88598",
            "iso_8859-8",
            "iso_8859-8:1988",
            "visual",
        ],
    ),
    ("ISO-8859-8-I", &["csiso88598i", "iso-8859-8-i", "logical"]),
    ("ISO-8859-10", &["csisolatin6", "iso-8859-10", "iso-ir-157", "iso8859-10", "iso885910", "l6", "latin6"]),
    ("ISO-8859-13", &["iso-8859-13", "iso8859-13", "iso885913"]),
    ("ISO-8859-14", &["iso-8859-14", "iso8859-14", "iso885914"]),
    ("ISO-8859-15", &["csisolatin9", "iso-8859-15", "iso8859-15", "iso885915", "iso_8859-15", "l9"]),
    ("ISO-8859-16", &["iso-8859-16"]),
    ("KOI8-R", &["cskoi8r", "koi", "koi8", "koi8-r", "koi8_r"]),
    ("KOI8-U", &["koi8-ru", "koi8-u"]),
    ("macintosh", &["csmacintosh", "mac", "macintosh", "x-mac-roman"]),
    ("windows-874", &["dos-874", "iso-8859-11", "iso8859-11", "iso885911", "tis-620", "windows-874"]),
    ("windows-1250", &["cp1250", "windows-1250", "x-cp1250"]),
    ("windows-1251", &["cp1251", "windows-1251", "x-cp1251"]),
    ("windows-1253", &["cp1253", "windows-1253", "x-cp1253"]),
    (
        "windows-1254",
        &[
            "cp1254",
            "csisolatin5",
            "iso-8859-9",
            "iso-ir-148",
            "iso8859-9",
            "iso88599",
            "iso_8859-9",
            "iso_8859-9:1989",
            "l5",
            "latin5",
            "windows-1254",
            "x-cp1254",
        ],
    ),
    ("windows-1255", &["cp1255", "windows-1255", "x-cp1255"]),
    ("windows-1256", &["cp1256", "windows-1256", "x-cp1256"]),
    ("windows-1257", &["cp1257", "windows-1257", "x-cp1257"]),
    ("windows-1258", &["cp1258", "windows-1258", "x-cp1258"]),
    ("x-mac-cyrillic", &["x-mac-cyrillic", "x-mac-ukrainian"]),
    (
        "GBK",
        &["chinese", "csgb2312", "csiso58gb231280", "gb2312", "gb_2312", "gb_2312-80", "gbk", "iso-ir-58", "x-gbk"],
    ),
    ("gb18030", &["gb18030"]),
    ("Big5", &["big5", "big5-hkscs", "cn-big5", "csbig5", "x-x-big5"]),
    ("EUC-JP", &["cseucpkdfmtjapanese", "euc-jp", "x-euc-jp"]),
    ("ISO-2022-JP", &["csiso2022jp", "iso-2022-jp"]),
    ("Shift_JIS", &["csshiftjis", "ms932", "ms_kanji", "shift-jis", "shift_jis", "sjis", "windows-31j", "x-sjis"]),
    (
        "EUC-KR",
        &[
            "cseuckr",
            "csksc56011987",
            "euc-kr",
            "iso-ir-149",
            "korean",
            "ks_c_5601-1987",
            "ks_c_5601-1989",
            "ksc5601",
            "ksc_5601",
            "windows-949",
        ],
    ),
    ("replacement", &["csiso2022kr", "hz-gb-2312", "iso-2022-cn", "iso-2022-cn-ext", "iso-2022-kr", "replacement"]),
];

const X_USER_DEFINED: &str = "x-user-defined";

fn is_ascii_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{C}' | '\r' | ' ')
}

/// "Get an encoding" from a label (Encoding Standard, section 4.2).
/// The result is `None` if the standard does not have the label.
pub fn encoding_for_label(label: &str) -> Option<EncodingLookup> {
    let label = label.trim_matches(is_ascii_whitespace).to_ascii_lowercase();
    let label = label.as_str();
    if let Some((encoding, _)) = SUPPORTED_LABELS.iter().find(|(_, labels)| labels.contains(&label)) {
        return Some(EncodingLookup::Supported(*encoding));
    }
    if let Some((name, _)) = UNSUPPORTED_LABELS.iter().find(|(_, labels)| labels.contains(&label)) {
        return Some(EncodingLookup::NotSupported(name));
    }
    (label == X_USER_DEFINED).then_some(EncodingLookup::NotSupported(X_USER_DEFINED))
}

/// BOM sniff: gives the encoding of a byte order mark and the length of the mark.
pub fn sniff_bom(bytes: &[u8]) -> Option<(Encoding, usize)> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some((Encoding::Utf8, 3))
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some((Encoding::Utf16Be, 2))
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some((Encoding::Utf16Le, 2))
    } else {
        None
    }
}

/// "Decode" (Encoding Standard, section 6): a byte order mark selects the encoding and is
/// removed. Without a mark, the function uses `fallback`. The second result is the encoding
/// that the function used.
pub fn decode(bytes: &[u8], fallback: Encoding) -> (String, Encoding) {
    match sniff_bom(bytes) {
        Some((encoding, length)) => (decode_without_bom_handling(&bytes[length..], encoding), encoding),
        None => (decode_without_bom_handling(bytes, fallback), fallback),
    }
}

/// Runs the decoder of an encoding. A byte order mark is not special: it stays in the result.
/// An error gives U+FFFD.
pub fn decode_without_bom_handling(bytes: &[u8], encoding: Encoding) -> String {
    match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Utf16Be => decode_utf16(bytes, true),
        Encoding::Utf16Le => decode_utf16(bytes, false),
        Encoding::Windows1252 => bytes.iter().map(|&b| windows_1252_code_point(b)).collect(),
    }
}

/// "UTF-8 decode": removes a UTF-8 byte order mark, then decodes. An error gives U+FFFD.
pub fn utf8_decode(bytes: &[u8]) -> String {
    utf8_decode_without_bom(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes))
}

/// "UTF-8 decode without BOM". An error gives U+FFFD.
pub fn utf8_decode_without_bom(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// "UTF-8 decode without BOM or fail". The result is `None` if the bytes are not UTF-8.
pub fn utf8_decode_without_bom_or_fail(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().map(str::to_string)
}

/// The code points of the bytes 0x80 to 0x9F in windows-1252.
const WINDOWS_1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D,
    0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0x009D, 0x017E, 0x0178,
];

fn windows_1252_code_point(byte: u8) -> char {
    match byte {
        0x80..=0x9F => char::from_u32(u32::from(WINDOWS_1252_HIGH[usize::from(byte - 0x80)])).unwrap_or('\u{FFFD}'),
        _ => byte as char,
    }
}

/// The shared UTF-16 decoder (Encoding Standard, section 14.2).
fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| if big_endian { u16::from_be_bytes(*pair) } else { u16::from_le_bytes(*pair) })
        .collect();
    let mut out = String::with_capacity(units.len());
    let mut pending_lead_at_end = false;
    let mut i = 0;
    while i < units.len() {
        let unit = units[i];
        i += 1;
        match unit {
            0xD800..=0xDBFF => match units.get(i) {
                Some(&trail @ 0xDC00..=0xDFFF) => {
                    let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(trail) - 0xDC00);
                    out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    i += 1;
                }
                Some(_) => out.push('\u{FFFD}'),
                None => {
                    out.push('\u{FFFD}');
                    pending_lead_at_end = true;
                }
            },
            0xDC00..=0xDFFF => out.push('\u{FFFD}'),
            _ => out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}')),
        }
    }
    // A lead surrogate and one more byte at the end give only one error.
    if bytes.len() % 2 == 1 && !pending_lead_at_end {
        out.push('\u{FFFD}');
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The prescan of the HTML Standard
// ---------------------------------------------------------------------------------------------

fn is_prescan_whitespace(b: u8) -> bool {
    matches!(b, 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

/// The algorithm for "extracting a character encoding from a meta element" (HTML Standard,
/// section 2.4.5 "Extracting character encodings from meta elements"), without the label
/// lookup. `content` is the value of the `content` attribute. The result is the label.
pub fn extract_charset_from_meta_content(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let skip_whitespace = |p: &mut usize| {
        while bytes.get(*p).is_some_and(|&b| is_prescan_whitespace(b)) {
            *p += 1;
        }
    };
    let mut p = 0;
    loop {
        p += lower.get(p..)?.find("charset")? + "charset".len();
        skip_whitespace(&mut p);
        if bytes.get(p) != Some(&b'=') {
            continue;
        }
        p += 1;
        skip_whitespace(&mut p);
        return match *bytes.get(p)? {
            quote @ (b'"' | b'\'') => {
                let end = bytes[p + 1..].iter().position(|&b| b == quote)?;
                Some(content[p + 1..p + 1 + end].to_string())
            }
            _ => {
                let length = bytes[p..].iter().position(|&b| is_prescan_whitespace(b) || b == b';');
                Some(content[p..p + length.unwrap_or(bytes.len() - p)].to_string())
            }
        };
    }
}

/// "Get an attribute" of the prescan. The outer `None` means the end of the bytes.
/// The inner `None` means that there is no attribute.
fn prescan_get_attribute(b: &[u8], p: &mut usize) -> Option<Option<(String, String)>> {
    while is_prescan_whitespace(*b.get(*p)?) || b[*p] == b'/' {
        *p += 1;
    }
    if b[*p] == b'>' {
        return Some(None);
    }
    let mut name = String::new();
    let mut value = String::new();
    let lower = |byte: u8| byte.to_ascii_lowercase() as char;
    loop {
        let c = *b.get(*p)?;
        if c == b'=' && !name.is_empty() {
            *p += 1;
            break;
        }
        if is_prescan_whitespace(c) {
            while is_prescan_whitespace(*b.get(*p)?) {
                *p += 1;
            }
            if b[*p] != b'=' {
                return Some(Some((name, value)));
            }
            *p += 1;
            break;
        }
        if c == b'/' || c == b'>' {
            return Some(Some((name, value)));
        }
        name.push(lower(c));
        *p += 1;
    }
    while is_prescan_whitespace(*b.get(*p)?) {
        *p += 1;
    }
    let c = b[*p];
    if c == b'"' || c == b'\'' {
        loop {
            *p += 1;
            let d = *b.get(*p)?;
            if d == c {
                *p += 1;
                return Some(Some((name, value)));
            }
            value.push(lower(d));
        }
    }
    if c == b'>' {
        return Some(Some((name, value)));
    }
    value.push(lower(c));
    *p += 1;
    loop {
        let d = *b.get(*p)?;
        if is_prescan_whitespace(d) || d == b'>' {
            return Some(Some((name, value)));
        }
        value.push(lower(d));
        *p += 1;
    }
}

/// The loop of the prescan. The result is `None` if the bytes end before a `meta` element
/// declares an encoding.
fn prescan_loop(b: &[u8]) -> Option<EncodingLookup> {
    let mut p = 0;
    loop {
        let rest = b.get(p..).filter(|rest| !rest.is_empty())?;
        if rest.starts_with(b"<!--") {
            // The two dashes of `<!--` can be the dashes of `-->`.
            let end = (p + 4..b.len()).find(|&i| b[i] == b'>' && b[i - 1] == b'-' && b[i - 2] == b'-')?;
            p = end;
        } else if rest.len() >= 6
            && rest[..5].eq_ignore_ascii_case(b"<meta")
            && (is_prescan_whitespace(rest[5]) || rest[5] == b'/')
        {
            p += 5;
            let mut names: Vec<String> = Vec::new();
            let mut got_pragma = false;
            let mut need_pragma: Option<bool> = None;
            // `None`: no encoding. `Some(None)`: the label is not valid.
            let mut charset: Option<Option<EncodingLookup>> = None;
            while let Some((name, value)) = prescan_get_attribute(b, &mut p)? {
                if names.contains(&name) {
                    continue;
                }
                match name.as_str() {
                    "http-equiv" => {
                        if value == "content-type" {
                            got_pragma = true;
                        }
                    }
                    "content" => {
                        let found = extract_charset_from_meta_content(&value).and_then(|l| encoding_for_label(&l));
                        if found.is_some() && charset.is_none() {
                            charset = Some(found);
                            need_pragma = Some(true);
                        }
                    }
                    "charset" => {
                        charset = Some(encoding_for_label(&value));
                        need_pragma = Some(false);
                    }
                    _ => {}
                }
                names.push(name);
            }
            let usable = match need_pragma {
                None => false,
                Some(true) => got_pragma,
                Some(false) => true,
            };
            if let (true, Some(Some(found))) = (usable, charset) {
                return Some(match found.name() {
                    "UTF-16BE" | "UTF-16LE" => EncodingLookup::Supported(Encoding::Utf8),
                    X_USER_DEFINED => EncodingLookup::Supported(Encoding::Windows1252),
                    _ => found,
                });
            }
        } else if rest[0] == b'<'
            && (rest.get(1).is_some_and(u8::is_ascii_alphabetic)
                || (rest.get(1) == Some(&b'/') && rest.get(2).is_some_and(u8::is_ascii_alphabetic)))
        {
            p += rest.iter().position(|&c| is_prescan_whitespace(c) || c == b'>')?;
            while prescan_get_attribute(b, &mut p)?.is_some() {}
        } else if rest.starts_with(b"<!") || rest.starts_with(b"</") || rest.starts_with(b"<?") {
            p += rest.iter().position(|&c| c == b'>')?;
        }
        p += 1;
    }
}

/// "Get an XML encoding" (HTML Standard, section 13.2.3.2): reads the `encoding` of an XML
/// declaration at the start of the bytes.
fn get_xml_encoding(b: &[u8]) -> Option<EncodingLookup> {
    if !b.starts_with(b"<?xml") {
        return None;
    }
    b.iter().position(|&c| c == b'>')?;
    let mut p = b.windows(8).position(|w| w == b"encoding")? + 8;
    while *b.get(p)? <= 0x20 {
        p += 1;
    }
    if b[p] != b'=' {
        return None;
    }
    p += 1;
    while *b.get(p)? <= 0x20 {
        p += 1;
    }
    let quote = b[p];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    p += 1;
    let end = b[p..].iter().position(|&c| c == quote)?;
    let label: String = b[p..p + end].iter().map(|&c| c as char).collect();
    let found = encoding_for_label(&label)?;
    Some(match found.name() {
        "UTF-16BE" | "UTF-16LE" => EncodingLookup::Supported(Encoding::Utf8),
        _ => found,
    })
}

/// "Prescan a byte stream to determine its encoding" (HTML Standard, section 13.2.3.2).
/// The caller gives the first bytes of the document (the standard recommends 1024 bytes).
/// The result is the encoding that the label of a `meta` element or of an XML declaration
/// names, or `None`.
pub fn prescan_meta_charset(bytes: &[u8]) -> Option<EncodingLookup> {
    // An XML declaration in UTF-16 (`<?x`).
    if bytes.starts_with(&[0x3C, 0x00, 0x3F, 0x00, 0x78, 0x00]) {
        return Some(EncodingLookup::Supported(Encoding::Utf16Le));
    }
    if bytes.starts_with(&[0x00, 0x3C, 0x00, 0x3F, 0x00, 0x78]) {
        return Some(EncodingLookup::Supported(Encoding::Utf16Be));
    }
    prescan_loop(bytes).or_else(|| get_xml_encoding(bytes))
}

/// Decodes bytes in an encoding that has a data table. `name` is a name or a label of the Encoding Standard.
/// An error gives U+FFFD. A byte order mark is not special. The result is `None` for a name without a decoder
/// (`replacement`, `x-user-defined`, an unknown name).
pub fn decode_legacy(bytes: &[u8], name: &str) -> Option<String> {
    let encoding = legacy(name)?;
    Some(encoding.decode_without_bom_handling(bytes).0.into_owned())
}

/// Encodes text in an encoding that has a data table. A character that the encoding does not have gives
/// `&#N;` with its code point in decimal, as the submission of a form needs. The result is `None` for a name
/// without an encoder.
pub fn encode_legacy(text: &str, name: &str) -> Option<Vec<u8>> {
    let encoding = legacy(name)?;
    Some(encoding.encode(text).0.into_owned())
}

fn legacy(name: &str) -> Option<&'static encoding_rs::Encoding> {
    let encoding = encoding_rs::Encoding::for_label(name.as_bytes())?;
    let own = [encoding_rs::UTF_8, encoding_rs::UTF_16LE, encoding_rs::UTF_16BE, encoding_rs::REPLACEMENT, encoding_rs::X_USER_DEFINED];
    (!own.contains(&encoding)).then_some(encoding)
}

/// The `application/x-www-form-urlencoded` serialization of name-value pairs in a legacy encoding
/// (URL Standard, section 5.2, with an encoding that is not UTF-8).
pub fn urlencoded_legacy(pairs: &[(String, String)], name: &str) -> Option<String> {
    let mut out = String::new();
    for (i, (n, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        for (part, last) in [(n, false), (v, true)] {
            for b in encode_legacy(part, name)? {
                match b {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b as char),
                    b' ' => out.push('+'),
                    _ => out.push_str(&format!("%{b:02X}")),
                }
            }
            if !last {
                out.push('=');
            }
        }
    }
    Some(out)
}
