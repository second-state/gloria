//! Files that the page gives to the host: the `download` attribute of a link, a response with
//! `Content-Disposition: attachment`, and a response that the page cannot show.
//!
//! The page writes no file. `PageEvent::Download` has the name, the type, and the bytes or the request that gets
//! them. `docs/browser-design.md`, section 12, "Downloads", has the rules.

use crate::ascii::trim_http_tab_space;
use crate::budget::Charge;
use crate::host::Request;
use crate::net::encoding;
use crate::net::url::percent_decode;
use crate::page::{Core, DocOrigin, LogLevel, Page};
use gloria_js::unicode::{in_category, lowercase_text};
use std::rc::Rc;

/// The default of `Page::set_download_limit`.
pub(crate) const DEFAULT_LIMIT: u32 = 10;
/// The longest name of a file in bytes. File systems have a limit of 255 bytes, and the host can add a number.
const MAX_NAME_BYTES: usize = 200;
/// The longest end of a name that stays when the name becomes shorter.
const MAX_EXTENSION_BYTES: usize = 16;
/// The longest URL in `PageEvent::DownloadBlocked`, in characters.
pub(crate) const MAX_SHOWN_URL: usize = 2048;
/// The number of actions of a script above which a click does not keep the file of a `blob:` URL.
pub(crate) const MAX_WAITING: usize = 256;
/// The part of a header that the page reads, in characters.
const MAX_HEADER_CHARS: usize = 4096;
/// The largest response of a request that is not a GET request: the page keeps its bytes for the host.
pub(crate) const MAX_RESPONSE_BYTES: usize = 64 << 20;

/// The bytes of a file. A clone shares them. The bytes count in the Blob budget of the page (`Page::set_blob_limit`)
/// until the host drops the last clone.
#[derive(Clone)]
pub struct FileData(Rc<(Vec<u8>, Option<Charge>)>);

impl FileData {
    pub(crate) fn new(bytes: Vec<u8>, charge: Option<Charge>) -> FileData {
        FileData(Rc::new((bytes, charge)))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0 .0
    }

    /// True if the bytes belong to a foreign document.
    pub(crate) fn foreign(&self) -> bool {
        self.0 .1.as_ref().is_some_and(Charge::foreign)
    }
}

impl std::fmt::Debug for FileData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FileData({} bytes)", self.bytes().len())
    }
}

impl PartialEq for FileData {
    fn eq(&self, other: &FileData) -> bool {
        self.bytes() == other.bytes()
    }
}

/// A file that the page asks the host to save (`PageEvent::Download`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Download {
    pub url: String,
    /// A name without a path, without control characters, and without characters that change the direction of the
    /// text. It is never empty. The page or the server selects it: the host decides about the type of the file.
    pub file_name: String,
    /// The MIME type without parameters, or empty if the page does not know it.
    pub mime_type: String,
    /// The size of the file, if the page knows it.
    pub length: Option<u64>,
    /// The origin of the document that asked: `null` for an opaque origin, and empty if the host asked
    /// (`Page::navigate` without a document).
    pub origin: String,
    /// True if the user did something in the document in the last 5 seconds.
    pub user_action: bool,
    /// The bytes: for a `blob:` URL, for a `data:` URL, and for the response of a request that is not a GET request.
    pub data: Option<FileData>,
    /// The request that gets the file, with its cookies. `None` for a `blob:` URL and for a `data:` URL.
    pub request: Option<Request>,
}

impl Download {
    /// The name of the file when the host has the headers of the response: a name of `Content-Disposition` replaces
    /// `file_name`, and a name without an extension gets the one of `Content-Type`.
    pub fn name_of_response(&self, headers: &[(String, String)]) -> String {
        let name = crate::navigate::header(headers, "content-disposition").and_then(|h| Disposition::parse(h).file_name);
        let mime = crate::navigate::header(headers, "content-type").map_or("", |v| v.split(';').next().unwrap_or(""));
        clean_name(name.as_deref().unwrap_or(&self.file_name), trim_http_tab_space(mime))
    }
}

/// The file of a `blob:` URL at the time of the click: a script can revoke the URL in the next line.
#[derive(Debug)]
pub(crate) struct BlobFile {
    url: String,
    name: String,
    mime_type: String,
    data: FileData,
}

/// The value of a `Content-Disposition` header (RFC 6266).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Disposition {
    pub(crate) attachment: bool,
    /// The name as the server gave it: `clean_name` makes the name of the file.
    pub(crate) file_name: Option<String>,
}

impl Disposition {
    /// A type that is not known is an attachment (RFC 6266, section 4.2). A header without a type is not.
    pub(crate) fn parse(header: &str) -> Disposition {
        let header: String = header.chars().take(MAX_HEADER_CHARS).collect();
        let mut parts = split_parameters(&header).into_iter();
        let mut out = Disposition::default();
        let first = parts.next().unwrap_or_default();
        let mut parameters: Vec<&str> = parts.collect();
        if first.contains('=') {
            parameters.insert(0, first);
        } else {
            let kind = trim_http_tab_space(first);
            out.attachment = !kind.is_empty() && !kind.eq_ignore_ascii_case("inline");
        }
        let (mut plain, mut extended) = (None, None);
        for part in parameters {
            let Some((key, value)) = part.split_once('=') else { continue };
            let (key, value) = (trim_http_tab_space(key), trim_http_tab_space(value));
            if key.eq_ignore_ascii_case("filename") {
                plain = plain.or_else(|| Some(plain_name(&unquote(value))));
            } else if key.eq_ignore_ascii_case("filename*") {
                extended = extended.or_else(|| extended_value(value));
            }
        }
        out.file_name = extended.or(plain).filter(|n| !n.is_empty());
        out
    }
}

/// Splits a header at each `;` that is not in a quoted string.
fn split_parameters(header: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (i, b) in header.bytes().enumerate() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b';' if !quoted => {
                out.push(&header[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&header[start..]);
    out
}

/// The text of a quoted string or of a token.
fn unquote(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"') else { return value.to_string() };
    let (mut out, mut escaped) = (String::new(), false);
    for c in inner.chars() {
        match c {
            _ if escaped => {
                out.push(c);
                escaped = false;
            }
            '\\' => escaped = true,
            '"' => break,
            _ => out.push(c),
        }
    }
    out
}

/// The value of `filename`. Servers write UTF-8 bytes (a host gives each byte as one character, or it decodes them),
/// or they write the escapes of a URL. Chrome reads both.
fn plain_name(value: &str) -> String {
    let bytes: Option<Vec<u8>> = value.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    let text = bytes.filter(|b| !b.is_ascii()).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| value.to_string());
    if !text.contains('%') {
        return text;
    }
    String::from_utf8(percent_decode(text.as_bytes())).unwrap_or(text)
}

/// The value of `filename*` (RFC 8187): the encoding, the language, and the text with escapes.
fn extended_value(value: &str) -> Option<String> {
    let mut parts = value.splitn(3, '\'');
    let (charset, _language, text) = (parts.next()?, parts.next()?, parts.next()?);
    // Each character is an `attr-char` or a part of an escape. A quote or a character that is not ASCII is an error.
    if !text.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'\'')) {
        return None;
    }
    let bytes = percent_decode(text.as_bytes());
    if charset.eq_ignore_ascii_case("utf-8") {
        String::from_utf8(bytes).ok()
    } else {
        match encoding::encoding_for_label(charset)? {
            encoding::EncodingLookup::Supported(found) => Some(encoding::decode_without_bom_handling(&bytes, found)),
            _ => encoding::decode_legacy(&bytes, charset),
        }
    }
}

/// The start and the end of a long name: the parts that `clean_name` reads. A script selects the length of a name, and
/// it can ask for many files.
pub(crate) fn short_name(name: &str) -> String {
    let Some((start, _)) = name.char_indices().nth(MAX_NAME_BYTES) else { return name.to_string() };
    let end = name[start..].char_indices().rev().nth(MAX_NAME_BYTES - 1).map_or(start, |(i, _)| start + i);
    format!("{}{}", &name[..start], &name[end..])
}

/// Makes a name that is safe for a file of the host.
fn clean_name(name: &str, mime_type: &str) -> String {
    let mut out = String::new();
    for c in short_name(name).chars() {
        match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            // Many spaces hide the end of a name.
            _ if gloria_js::unicode::is_white_space(c) => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            // The joiners have a meaning in some scripts and in emoji. Each other character that does not show goes
            // away: the controls, the marks of the direction, and the private and not assigned characters.
            '\u{200C}' | '\u{200D}' => out.push(c),
            _ if in_category("C", c) => {}
            _ => out.push(c),
        }
    }
    // A name with a dot at the start is a hidden file, and Windows removes a dot and a space at the end.
    let kept = out.trim_end_matches(['.', ' ']).len();
    out.truncate(kept);
    if out.starts_with('.') {
        out.replace_range(..1, "_");
    }
    if out.is_empty() {
        out.push_str("download");
    }
    let stem = out.split('.').next().unwrap_or("");
    if is_device(stem) {
        out.insert(0, '_');
    }
    if !out.contains('.') {
        if let Some(extension) = extension_of(mime_type) {
            out.push('.');
            out.push_str(extension);
        }
    }
    if out.len() > MAX_NAME_BYTES {
        let end = out.rfind('.').map(|i| out[i..].to_string()).filter(|e| e.len() <= MAX_EXTENSION_BYTES).unwrap_or_default();
        let cut = out.floor_char_boundary(MAX_NAME_BYTES - end.len());
        out.truncate(cut);
        out.push_str(&end);
        // The cut can be after a dot or a space.
        out.truncate(out.trim_end_matches(['.', ' ']).len());
    }
    out
}

/// True for the name of a device of Windows (`CON`, `LPT1`). Windows reads a superscript digit as a digit.
fn is_device(stem: &str) -> bool {
    let name = lowercase_text(stem.trim_end_matches(' '));
    matches!(name.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || name.strip_prefix("com").or_else(|| name.strip_prefix("lpt")).is_some_and(|n| n.chars().eq(n.chars().take(1)) && n.starts_with(|c| matches!(c, '0'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}')))
}

/// The extension for a name that has none.
fn extension_of(mime_type: &str) -> Option<&'static str> {
    const TYPES: [(&str, &str); 22] = [
        ("application/gzip", "gz"),
        ("application/json", "json"),
        ("application/pdf", "pdf"),
        ("application/xhtml+xml", "xhtml"),
        ("application/xml", "xml"),
        ("application/zip", "zip"),
        ("audio/mpeg", "mp3"),
        ("audio/wav", "wav"),
        ("image/bmp", "bmp"),
        ("image/gif", "gif"),
        ("image/jpeg", "jpg"),
        ("image/png", "png"),
        ("image/svg+xml", "svg"),
        ("image/webp", "webp"),
        ("image/x-icon", "ico"),
        ("text/calendar", "ics"),
        ("text/css", "css"),
        ("text/csv", "csv"),
        ("text/html", "html"),
        ("text/javascript", "js"),
        ("text/plain", "txt"),
        ("video/mp4", "mp4"),
    ];
    TYPES.iter().find(|(t, _)| t.eq_ignore_ascii_case(mime_type)).map(|(_, e)| *e)
}

/// The last segment of the path of a URL with the scheme `http:` or `https:`. Another URL has no name.
fn url_name(url: &str) -> String {
    let Ok(parsed) = crate::net::url::Url::parse(url, None) else { return String::new() };
    if !matches!(parsed.scheme(), "http" | "https" | "file") {
        return String::new();
    }
    let path = parsed.pathname();
    let last = path.rsplit('/').next().unwrap_or("");
    String::from_utf8(percent_decode(last.as_bytes())).unwrap_or_else(|_| last.to_string())
}

/// The name of a file: the name that the server or the link gives, or the name in the URL.
pub(crate) fn name_for(given: Option<&str>, url: &str, mime_type: &str) -> String {
    match given.filter(|n| !n.is_empty()) {
        Some(name) => clean_name(name, mime_type),
        None => clean_name(&url_name(url), mime_type),
    }
}

impl Core {
    /// The bytes and the type of a `blob:` URL, if a document with this origin made it.
    pub(crate) fn blob_of(&self, url: &str, origin: &DocOrigin) -> Option<&crate::js::net::BlobUrl> {
        if !crate::page::is_blob_url(url) {
            return None;
        }
        let key = crate::frames::without_fragment(url);
        self.blobs.get(key).or_else(|| self.revoked_blobs.get(key)).filter(|b| b.origin.same(origin))
    }

    /// Keeps the bytes of a URL that a script revoked until the end of the task, if they are few.
    pub(crate) fn keep_revoked(&mut self, url: String, blob: crate::js::net::BlobUrl) {
        let held: usize = self.revoked_blobs.values().map(|b| b.data.bytes().len()).sum();
        if self.revoked_blobs.len() < 100 && held + blob.data.bytes().len() <= 8 << 20 {
            self.revoked_blobs.insert(url, blob);
        }
    }

    /// The file of a `blob:` URL of this origin for a link with a `download` attribute.
    pub(crate) fn blob_file(&self, href: &str, name: &str) -> Option<BlobFile> {
        let url = crate::navigate::resolve(&self.base_url, crate::ascii::trim_c0_space(href));
        let blob = self.blob_of(&url, &self.origin)?;
        Some(BlobFile { name: short_name(name), mime_type: blob.content_type.clone(), data: blob.data.clone(), url })
    }

    /// The origin of the document as text, for the host.
    pub(crate) fn origin_text(&self) -> String {
        match &self.origin {
            DocOrigin::Tuple(text) => text.clone(),
            DocOrigin::Opaque(_) => "null".to_string(),
        }
    }
}

impl Page {
    /// The largest number of downloads for one action of the user. The default is 10. Without an action of the user
    /// in the last 5 seconds, the page gives one download, and the next one needs an action. 0: the page gives no
    /// `PageEvent::Download`.
    pub fn set_download_limit(&mut self, limit: u32) {
        self.download_limit = limit;
    }

    /// True if the user did something in the document in the last 5 seconds.
    pub(crate) fn user_active(&self) -> bool {
        self.c.hosts.clock.now() - self.c.activated <= crate::page::ACTIVATION_MS
    }

    /// Gives a file to the host, or says why not. `allowed`: the sandbox permits it.
    pub(crate) fn give_download(&mut self, download: Download, allowed: bool) {
        if let Some(reason) = self.refusal(download.user_action, allowed) {
            return self.block_download(&download.url, reason);
        }
        self.downloads += 1;
        self.events.push(crate::navigate::PageEvent::Download(Box::new(download)));
    }

    /// Why the page gives no file now.
    fn refusal(&self, user_action: bool, allowed: bool) -> Option<&'static str> {
        let limit = if user_action { self.download_limit } else { self.download_limit.min(1) };
        match () {
            _ if !allowed => Some("the sandbox attribute of the frame does not allow a download"),
            _ if self.downloads >= limit => Some("the page asked for too many downloads after one action of the user"),
            _ => None,
        }
    }

    /// True if the current document gets no file now: the host gets the reason.
    pub(crate) fn download_refused(&mut self, url: &str) -> bool {
        let reason = self.refusal(self.user_active(), !self.c.sandbox.downloads);
        if let Some(reason) = reason {
            self.block_download(url, reason);
        }
        reason.is_some()
    }

    /// A script can ask in a loop, and a `data:` URL can be very long: the host gets the start of the URL.
    fn block_download(&mut self, url: &str, reason: &str) {
        let shown: String = url.chars().take(200).collect();
        self.c.log(LogLevel::Warn, format!("The page did not download {shown}: {reason}."));
        self.events.push(crate::navigate::PageEvent::DownloadBlocked { url: url.chars().take(MAX_SHOWN_URL).collect(), reason: reason.to_string() });
    }

    /// Gives the file of a `blob:` URL to the host.
    pub(crate) fn save_blob(&mut self, file: BlobFile) {
        let mime_type = file.mime_type.split(';').next().unwrap_or("").trim_ascii().to_string();
        let download = Download {
            file_name: name_for(Some(&file.name), &file.url, &mime_type),
            mime_type,
            length: Some(file.data.bytes().len() as u64),
            origin: self.c.origin_text(),
            user_action: self.user_active(),
            data: Some(file.data),
            request: None,
            url: file.url,
        };
        self.give_download(download, !self.c.sandbox.downloads);
    }

    /// Follows a link with a `download` attribute (HTML Standard, "downloading hyperlinks"). False: the URL has
    /// another origin, so the attribute has no effect and the link navigates, as in Chrome. The server can still
    /// ask for a download with `Content-Disposition`.
    pub(crate) fn download_link(&mut self, url: &str, name: &str, policy: Option<crate::navigate::ReferrerPolicy>) -> bool {
        let Ok(target) = crate::net::url::Url::parse(url, None) else { return false };
        let download = match target.scheme() {
            "blob" => {
                match self.c.blob_file(url, name) {
                    Some(file) => self.save_blob(file),
                    None => self.c.log(LogLevel::Warn, format!("The page did not download {url}: no document of this origin has the URL.")),
                }
                return true;
            }
            "data" => {
                let Some(data) = crate::net::http::process_data_url(&target) else { return true };
                let Some(charge) = Charge::take(&self.c.blob_held, data.body.len(), crate::frames::foreign_core(&self.dom, &self.c)) else {
                    self.block_download(url, "the page has no memory for the file");
                    return true;
                };
                let mime_type = data.mime_type.essence();
                Download {
                    url: url.to_string(),
                    file_name: name_for(Some(name), url, &mime_type),
                    mime_type,
                    length: Some(data.body.len() as u64),
                    origin: self.c.origin_text(),
                    user_action: self.user_active(),
                    data: Some(FileData::new(data.body, Some(charge))),
                    request: None,
                }
            }
            "http" | "https" if DocOrigin::of_url(url, 0).same(&self.c.origin) => Download {
                url: url.to_string(),
                file_name: name_for(Some(name), url, ""),
                mime_type: String::new(),
                length: None,
                origin: self.c.origin_text(),
                user_action: self.user_active(),
                data: None,
                request: Some(self.subresource_request(url, crate::host::ResourceKind::Other, None, policy, false, Default::default())),
            },
            _ => return false,
        };
        self.give_download(download, !self.c.sandbox.downloads);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_gives_the_type_and_the_name() {
        let parse = |h: &str| {
            let d = Disposition::parse(h);
            (d.attachment, d.file_name.unwrap_or_default())
        };
        let cases = [
            ("attachment", true, ""),
            ("ATTACHMENT; filename=a.txt", true, "a.txt"),
            ("inline; filename=\"a b.txt\"", false, "a b.txt"),
            ("inline", false, ""),
            ("", false, ""),
            ("filename=a.txt", false, "a.txt"),
            // A type that is not known is an attachment.
            ("something; filename=x", true, "x"),
            ("attachment; filename=\"a;b\\\"c.txt\"; x=y", true, "a;b\"c.txt"),
            ("attachment; filename=\"open", true, "open"),
            ("attachment ; FileName = \"a.txt\" ", true, "a.txt"),
            ("attachment; filename=first; filename=second", true, "first"),
            // The extended form is better, in each order.
            ("attachment; filename=\"EURO.txt\"; filename*=utf-8''%e2%82%ac%20rates.txt", true, "\u{20ac} rates.txt"),
            ("attachment; filename*=UTF-8'en'na%C3%AFve.txt; filename=x", true, "na\u{ef}ve.txt"),
            ("attachment; filename*=iso-8859-1''%A3.txt", true, "\u{a3}.txt"),
            // An extended form with an error does not count.
            ("attachment; filename*=utf-8''%ff%fe; filename=ok.txt", true, "ok.txt"),
            ("attachment; filename*=\"utf-8''a.txt\"; filename=ok.txt", true, "ok.txt"),
            ("attachment; filename*=nothing''a; filename=ok.txt", true, "ok.txt"),
            ("attachment; filename*=a.txt", true, ""),
            // UTF-8 bytes as Latin-1 characters, decoded UTF-8, and the escapes of a URL.
            ("attachment; filename=\"\u{e4}\u{bd}\u{a0}.txt\"", true, "\u{4f60}.txt"),
            ("attachment; filename=\"\u{4f60}.txt\"", true, "\u{4f60}.txt"),
            ("attachment; filename=\"\u{e9}.txt\"", true, "\u{e9}.txt"),
            ("attachment; filename=%E4%BD%A0.txt", true, "\u{4f60}.txt"),
            ("attachment; filename=\"100%.txt\"", true, "100%.txt"),
        ];
        for (header, attachment, name) in cases {
            assert_eq!(parse(header), (attachment, name.to_string()), "{header}");
        }
    }

    #[test]
    fn a_name_is_safe() {
        let cases = [
            ("a.txt", "", "a.txt"),
            ("../../etc/passwd", "", "_._.._etc_passwd"),
            ("C:\\Windows\\x.exe", "", "C__Windows_x.exe"),
            ("..", "", "download"),
            ("", "image/png", "download.png"),
            (".bashrc", "", "_bashrc"),
            ("a\u{0}b\n\tc\u{7f}.txt", "", "ab c.txt"),
            ("gpj.\u{202e}txt.exe\u{2066}\u{200f}", "", "gpj.txt.exe"),
            ("report.pdf          \u{a0}\u{3000} .exe", "", "report.pdf .exe"),
            ("name. . .", "text/csv", "name.csv"),
            ("report", "application/pdf", "report.pdf"),
            ("report.v1", "application/pdf", "report.v1"),
            ("con", "", "_con"),
            ("LPT1.txt", "", "_LPT1.txt"),
            ("console.txt", "", "console.txt"),
            ("\u{6587}\u{4ef6}.txt", "", "\u{6587}\u{4ef6}.txt"),
            ("a<b>|?*\".txt", "", "a_b_____.txt"),
        ];
        for (name, mime, want) in cases {
            assert_eq!(clean_name(name, mime), want, "{name:?}");
        }
        let long = clean_name(&format!("{}.tar", "\u{6587}".repeat(5000)), "");
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with("\u{6587}.tar"), "{long}");
        let long = clean_name(&format!("a.{}", "b".repeat(5000)), "");
        assert_eq!(long.len(), MAX_NAME_BYTES);
        assert_eq!(name_for(None, "http://a.test/x/%E4%BD%A0%2F..%2Fb?c=/d.exe#e", ""), "\u{4f60}_.._b");
        assert_eq!(name_for(Some(""), "blob:http://a.test/123-456", "image/png"), "download.png");
    }
}
