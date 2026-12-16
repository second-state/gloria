//! Form submission data: the HTML Standard, section 4.10.21 ("Form submission").
//!
//! What this file implements:
//!
//! - The entry list: a list of names with a string value or a file value ([`Entry`]).
//! - Section 4.10.21.4, "converting an entry list to a list of name-value pairs"
//!   ([`name_value_pairs`]), with the newline normalization.
//! - Section 4.10.21.6: the `application/x-www-form-urlencoded` encoding ([`encode_urlencoded`]).
//! - Section 4.10.21.7: the `multipart/form-data` encoding ([`encode_multipart`]), with the
//!   escapes of names and filenames, and a boundary generator ([`generate_boundary`]).
//! - Section 4.10.21.8: the `text/plain` encoding ([`encode_text_plain`]).
//! - Section 4.10.21.3, the table of schemes and methods at the end of the form submission
//!   algorithm: "mutate action URL", "submit as entity body", "get action URL", "mail with
//!   headers", and "mail as body" ([`build_submission`]).
//!
//! Known gaps:
//!
//! - The DOM builds the entry list ("constructing the entry list"). This file does not.
//! - The encoding is always UTF-8. The `accept-charset` attribute and the `_charset_` entry are
//!   the task of the caller.
//! - The `dialog` method makes no request. The caller handles it.
//! - For a scheme that is not in the table of the standard (for example `file`), `GET` changes
//!   the query, and `POST` navigates to the action URL without a body.

use super::url::{percent_encode, serialize_urlencoded, EncodeSet, Url};

/// A file in an entry list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormFile {
    /// The name of the file.
    pub name: String,
    /// The MIME type of the file. If it is empty, the encoder writes `application/octet-stream`.
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// The file is a `File` object of the heap: the object, and the ArrayBuffer with its bytes. Then `bytes` is empty,
    /// so that the entry list makes no copy of a large file.
    pub(crate) selected: Option<(gloria_js::ObjId, gloria_js::ObjId)>,
}

/// The value of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryValue {
    Text(String),
    File(FormFile),
}

/// One entry of an entry list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub value: EntryValue,
}

impl Entry {
    /// Makes an entry with a string value.
    pub fn text(name: &str, value: &str) -> Entry {
        Entry { name: name.to_string(), value: EntryValue::Text(value.to_string()) }
    }

    /// Makes an entry with a file value.
    pub fn file(name: &str, file_name: &str, content_type: &str, bytes: &[u8]) -> Entry {
        let file = FormFile { name: file_name.to_string(), content_type: content_type.to_string(), bytes: bytes.to_vec(), selected: None };
        Entry { name: name.to_string(), value: EntryValue::File(file) }
    }
}

/// Replaces each CR that LF does not follow, and each LF that CR does not precede, by CR LF.
pub fn normalize_newlines(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                out.push_str("\r\n");
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '\n' => out.push_str("\r\n"),
            _ => out.push(c),
        }
    }
    out
}

/// Converts an entry list to a list of name-value pairs. A file gives its name.
pub fn name_value_pairs(entries: &[Entry]) -> Vec<(String, String)> {
    entries
        .iter()
        .map(|entry| {
            let value = match &entry.value {
                EntryValue::Text(text) => text,
                EntryValue::File(file) => &file.name,
            };
            (normalize_newlines(&entry.name), normalize_newlines(value))
        })
        .collect()
}

/// The `application/x-www-form-urlencoded` encoding of an entry list.
pub fn encode_urlencoded(entries: &[Entry]) -> String {
    serialize_urlencoded(&name_value_pairs(entries))
}

/// The `text/plain` encoding of an entry list: `name=value` and CR LF for each entry.
pub fn encode_text_plain(entries: &[Entry]) -> String {
    let mut out = String::new();
    for (name, value) in name_value_pairs(entries) {
        out.push_str(&name);
        out.push('=');
        out.push_str(&value);
        out.push_str("\r\n");
    }
    out
}

/// Escapes a field name or a filename for a `multipart/form-data` header:
/// LF gives `%0A`, CR gives `%0D`, and `"` gives `%22`. There are no other escapes.
pub fn escape_multipart_name(input: &str) -> String {
    input.replace('\n', "%0A").replace('\r', "%0D").replace('"', "%22")
}

/// The `multipart/form-data` encoding of an entry list. The caller gives the boundary.
/// The boundary must not occur in the data.
pub fn encode_multipart(entries: &[Entry], boundary: &str) -> Vec<u8> {
    encode_multipart_with(entries, boundary, &|file| &file.bytes)
}

/// `encode_multipart` with the function that gives the bytes of a file.
pub(crate) fn encode_multipart_with<'a>(entries: &'a [Entry], boundary: &str, read: &dyn Fn(&'a FormFile) -> &'a [u8]) -> Vec<u8> {
    let files = entries.iter().map(|e| if let EntryValue::File(f) = &e.value { read(f).len() } else { 0 });
    let mut out = Vec::with_capacity(files.sum());
    for entry in entries {
        let name = escape_multipart_name(&normalize_newlines(&entry.name));
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"").as_bytes());
        match &entry.value {
            EntryValue::Text(text) => {
                out.extend_from_slice(b"\r\n\r\n");
                out.extend_from_slice(normalize_newlines(text).as_bytes());
            }
            EntryValue::File(file) => {
                let file_name = escape_multipart_name(&file.name);
                let content_type =
                    if file.content_type.is_empty() { "application/octet-stream" } else { &file.content_type };
                out.extend_from_slice(
                    format!("; filename=\"{file_name}\"\r\nContent-Type: {content_type}\r\n\r\n").as_bytes(),
                );
                out.extend_from_slice(read(file));
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

/// Makes a boundary for `multipart/form-data`: a fixed prefix and 16 letters or digits.
/// `random` is the random source of the caller. This file has no random source.
pub fn generate_boundary(random: &mut dyn FnMut() -> u32) -> String {
    const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = String::from("----GloriaFormBoundary");
    for _ in 0..16 {
        out.push(ALPHABET[(random() % 62) as usize] as char);
    }
    out
}

/// The method of a form submission that makes a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormMethod {
    Get,
    Post,
}

impl FormMethod {
    /// Reads the `method` attribute. The result is `None` for `dialog`.
    /// A missing value or an invalid value gives `Get`.
    pub fn from_attribute(value: &str) -> Option<FormMethod> {
        if value.eq_ignore_ascii_case("dialog") {
            None
        } else if value.eq_ignore_ascii_case("post") {
            Some(FormMethod::Post)
        } else {
            Some(FormMethod::Get)
        }
    }
}

/// The encoding type of a form submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormEnctype {
    Urlencoded,
    Multipart,
    TextPlain,
}

impl FormEnctype {
    /// Reads the `enctype` attribute. A missing value or an invalid value gives `Urlencoded`.
    pub fn from_attribute(value: &str) -> FormEnctype {
        if value.eq_ignore_ascii_case("multipart/form-data") {
            FormEnctype::Multipart
        } else if value.eq_ignore_ascii_case("text/plain") {
            FormEnctype::TextPlain
        } else {
            FormEnctype::Urlencoded
        }
    }
}

/// The body of a `POST` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormBody {
    /// The value of the `Content-Type` header.
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// The request that a form submission makes: the navigation to `url`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormSubmission {
    pub url: Url,
    /// The method of the request. It is `Post` only if `body` is present.
    pub method: FormMethod,
    pub body: Option<FormBody>,
}

/// Builds the request of a form submission from the action URL, the method, the encoding type,
/// and the entry list. `boundary` is used only for `multipart/form-data`.
pub fn build_submission(
    action: &Url,
    method: FormMethod,
    enctype: FormEnctype,
    entries: &[Entry],
    boundary: &str,
) -> FormSubmission {
    build_submission_with(action, method, enctype, entries, boundary, &|file| &file.bytes)
}

/// `build_submission` with the function that gives the bytes of a file.
pub(crate) fn build_submission_with<'a>(
    action: &Url,
    method: FormMethod,
    enctype: FormEnctype,
    entries: &'a [Entry],
    boundary: &str,
    read: &dyn Fn(&'a FormFile) -> &'a [u8],
) -> FormSubmission {
    let mut url = action.clone();
    let get = |url: Url| FormSubmission { url, method: FormMethod::Get, body: None };
    match (action.scheme(), method) {
        // Submit as entity body.
        ("http" | "https", FormMethod::Post) => {
            let (content_type, bytes) = match enctype {
                FormEnctype::Urlencoded => {
                    ("application/x-www-form-urlencoded".to_string(), encode_urlencoded(entries).into_bytes())
                }
                FormEnctype::Multipart => {
                    (format!("multipart/form-data; boundary={boundary}"), encode_multipart_with(entries, boundary, read))
                }
                FormEnctype::TextPlain => ("text/plain".to_string(), encode_text_plain(entries).into_bytes()),
            };
            FormSubmission { url, method: FormMethod::Post, body: Some(FormBody { content_type, bytes }) }
        }
        // Mail with headers.
        ("mailto", FormMethod::Get) => {
            let headers = encode_urlencoded(entries).replace('+', "%20");
            url.set_query(Some(&headers));
            get(url)
        }
        // Mail as body.
        ("mailto", FormMethod::Post) => {
            let body = match enctype {
                FormEnctype::TextPlain => percent_encode(&encode_text_plain(entries), EncodeSet::Path),
                _ => encode_urlencoded(entries),
            };
            let mut query = url.query().unwrap_or_default().to_string();
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str("body=");
            query.push_str(&body);
            url.set_query(Some(&query));
            get(url)
        }
        // Get action URL.
        ("ftp" | "javascript", _) | (_, FormMethod::Post) => get(url),
        // Mutate action URL.
        (_, FormMethod::Get) => {
            url.set_query(Some(&encode_urlencoded(entries)));
            get(url)
        }
    }
}
