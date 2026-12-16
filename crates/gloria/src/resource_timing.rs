//! The resource entries of the performance timeline (Resource Timing; docs/browser-design.md, section 9, "Resource
//! timing"). A `Record` follows one request of a document or of a worker through its redirects, and it decides which facts
//! the scripts get. The bindings (`js/common.js`) have the buffer and the observers.
//!
//! The decision is here, with the origin of the document from `page::Core` and the headers that the network gave. A
//! script gives no fact.

use crate::page::DocOrigin;
use std::collections::HashMap;

/// The number of entries that wait for the bindings before the page gives them without a question. The buffer of a
/// document has this size first, so the page does no work for a document that does not read its entries.
const WAITING: usize = 250;
/// The bytes of the names of these entries. The memory of the entries of the bindings counts in the heap.
const WAITING_BYTES: usize = 1 << 20;

/// One request. All times are times of `Core::script_clock`.
pub(crate) struct Record {
    /// The URL of the first request.
    name: String,
    /// `initiatorType`.
    initiator: &'static str,
    blocking: bool,
    /// The document or the worker that gets the entry.
    origin: DocOrigin,
    /// `Some` for a request in CORS mode. True: with credentials.
    cors: Option<bool>,
    start: f64,
    /// The start of the last request. The redirects end at this time.
    fetch_start: f64,
    response_start: f64,
    redirected: bool,
    /// The origin of the last request, and its URL without the fragment.
    last: (DocOrigin, String),
    /// A request went to another origin. It stays true after a redirect back.
    foreign: bool,
    /// A redirect went from another origin to a third one: the origin of the request is then opaque (Fetch Standard,
    /// "redirect-taint").
    tainted: bool,
    /// Each response passed the check of `Timing-Allow-Origin`.
    allowed: bool,
    /// A check of the page refused the response. Then the request is a network error for the scripts.
    refused: bool,
    status: u16,
    content_type: String,
    /// `Content-Length` of a response with `Content-Encoding`: the host gives the decoded bytes.
    encoded: Option<usize>,
    decoded: usize,
    cache: Option<bool>,
    /// The last byte, or the error of the network.
    end: Option<f64>,
}

/// The facts that a script gets. A time of 0 is hidden or not there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub name: String,
    pub initiator: &'static str,
    pub blocking: bool,
    pub start: f64,
    pub redirect_start: f64,
    pub redirect_end: f64,
    pub fetch_start: f64,
    pub request_start: f64,
    pub secure_start: f64,
    pub response_start: f64,
    pub response_end: f64,
    pub transfer: usize,
    pub encoded: usize,
    pub decoded: usize,
    pub status: u16,
    pub content_type: String,
    pub cached: bool,
}

/// The size of the headers in `transferSize` (Resource Timing, section 4.3). The real size could tell a secret.
const HEADER_BYTES: usize = 300;

fn bare(url: &str) -> &str {
    url.split('#').next().unwrap_or("")
}

/// Fetch Standard, "get, decode, and split": the values of a header that is a list. A quoted string is in one value.
fn values(headers: &[(String, String)], name: &str) -> Vec<String> {
    let lines: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| &**v).collect();
    crate::net::http::combine_header_values(&lines).map_or_else(Vec::new, |v| crate::net::http::split_header_value(&v))
}

impl Record {
    /// `None` if the URL is not an HTTP URL: only such a resource has an entry.
    pub(crate) fn new(origin: &DocOrigin, url: &str, initiator: &'static str, cors: Option<bool>, blocking: bool, now: f64) -> Option<Record> {
        let scheme = url.get(..5)?;
        if !scheme.eq_ignore_ascii_case("http:") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        let to = DocOrigin::of_url(url, 0);
        Some(Record {
            name: url.to_string(),
            initiator,
            blocking,
            cors,
            start: now,
            fetch_start: now,
            response_start: now,
            redirected: false,
            foreign: !to.same(origin),
            last: (to, bare(url).to_string()),
            origin: origin.clone(),
            tainted: false,
            allowed: true,
            refused: false,
            status: 0,
            content_type: String::new(),
            encoded: None,
            decoded: 0,
            cache: None,
            end: None,
        })
    }

    /// The policies of the page changed the URL of the request (`http` to `https`), or the request follows a redirect.
    pub(crate) fn request(&mut self, url: &str, redirect: bool, now: f64) {
        let to = DocOrigin::of_url(url, 0);
        if redirect {
            self.redirected = true;
            self.fetch_start = now;
            self.end = None;
            self.tainted |= !to.same(&self.last.0) && !self.last.0.same(&self.origin);
        }
        self.foreign |= !to.same(&self.origin);
        self.last = (to, bare(url).to_string());
        self.decoded = 0;
    }

    /// The response of the last request. `cache`: the response came from the HTTP cache, after a 304 response if true.
    pub(crate) fn response(&mut self, status: u16, headers: &[(String, String)], url: &str, cache: Option<bool>, now: f64) {
        if !url.is_empty() && bare(url) != self.last.1 {
            // The host followed redirects. The page did not see the responses on the way, so it cannot check them.
            self.foreign |= !DocOrigin::of_url(url, 0).same(&self.origin);
            self.allowed = false;
        }
        let origin = if self.tainted { "null".to_string() } else { self.origin.serialize() };
        if self.foreign {
            self.allowed &= values(headers, "timing-allow-origin").iter().any(|v| v == "*" || *v == origin);
            if let Some(credentials) = self.cors {
                // Two headers are one value that is no origin.
                let allowed: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("access-control-allow-origin")).map(|(_, v)| crate::ascii::trim_http(v)).collect();
                let ok = matches!(allowed[..], [v] if v == origin || (v == "*" && !credentials));
                self.refused |= !ok || (credentials && !values(headers, "access-control-allow-credentials").iter().any(|v| v == "true"));
            }
        }
        self.response_start = now;
        self.status = status;
        self.cache = cache;
        let types: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("content-type")).map(|(_, v)| &**v).collect();
        self.content_type = crate::net::http::extract_mime_type(&types).map(|m| m.essence().to_string()).unwrap_or_default();
        let coded = values(headers, "content-encoding").iter().any(|v| !v.is_empty() && !v.eq_ignore_ascii_case("identity"));
        self.encoded = values(headers, "content-length").first().filter(|_| coded).and_then(|v| v.parse().ok());
    }

    pub(crate) fn data(&mut self, bytes: usize) {
        self.decoded += bytes;
    }

    /// The request is the request of a module script: it has CORS mode without an attribute.
    pub(crate) fn module(&mut self) {
        self.cors.get_or_insert(false);
    }

    /// The network gave the last byte (or an error).
    pub(crate) fn finish(&mut self, now: f64) {
        self.end = Some(now);
    }

    /// A check of the page refused the response.
    pub(crate) fn refuse(&mut self) {
        self.refused = true;
    }

    /// The entry of a request that ended. `failed`: the script or the element got a network error.
    pub(crate) fn entry(self, failed: bool, time_origin: f64, now: f64) -> Entry {
        let at = |t: f64| crate::script_time::whole_steps(t - time_origin);
        let failed = failed || self.refused;
        let allowed = self.allowed && !failed;
        // A response of another origin without CORS is opaque: a script does not learn its status.
        let readable = !failed && (!self.foreign || self.cors.is_some());
        let shown = |t: f64| if allowed { at(t) } else { 0.0 };
        let encoded = self.encoded.unwrap_or(self.decoded);
        let secure = self.last.1.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"));
        Entry {
            start: at(self.start),
            redirect_start: if self.redirected { shown(self.start) } else { 0.0 },
            redirect_end: if self.redirected { shown(self.fetch_start) } else { 0.0 },
            // Without the permission, the redirects are part of the fetch.
            fetch_start: if allowed { at(self.fetch_start) } else { at(self.start) },
            request_start: shown(self.fetch_start),
            secure_start: if secure { shown(self.fetch_start) } else { 0.0 },
            response_start: shown(self.response_start),
            response_end: at(self.end.unwrap_or(now)),
            transfer: match self.cache {
                _ if !allowed => 0,
                Some(false) => 0,
                Some(true) => HEADER_BYTES,
                None => encoded.saturating_add(HEADER_BYTES),
            },
            encoded: if allowed { encoded } else { 0 },
            decoded: if allowed { self.decoded } else { 0 },
            status: if readable { self.status } else { 0 },
            content_type: if readable { self.content_type } else { String::new() },
            cached: allowed && self.cache == Some(false),
            blocking: self.blocking,
            name: self.name,
            initiator: self.initiator,
        }
    }
}

/// The files that the sheets of other origins name. The document must not learn their names (the origin-clean flag of
/// CSSOM), so they have no entry.
#[derive(Default)]
pub(crate) struct HiddenFiles {
    /// The hashes of the URLs. Two URLs with one hash hide an entry more.
    urls: std::collections::HashSet<u64>,
    /// The page does not know each URL: no file of a sheet has an entry.
    all: bool,
}

/// The largest number of URLs. Above it, no file of a sheet has an entry.
const HIDDEN_FILES: usize = 10_000;

fn hash(url: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(url)
}

impl HiddenFiles {
    /// `None`: a text that can have a URL.
    pub(crate) fn add(&mut self, url: Option<&str>) {
        self.all |= url.is_none() || self.urls.len() >= HIDDEN_FILES;
        if let Some(url) = url.filter(|_| !self.all) {
            self.urls.insert(hash(url));
        }
    }

    pub(crate) fn has(&self, url: &str) -> bool {
        self.all || (!self.urls.is_empty() && self.urls.contains(&hash(url)))
    }
}

/// The entries of one document or of one worker.
#[derive(Default)]
pub(crate) struct Timings {
    /// The fetches of scripts that did not end. `js/net.js` has the number of a record.
    open: HashMap<u32, Record>,
    next: u32,
    /// The entries that the bindings did not get.
    done: Vec<Entry>,
    bytes: usize,
    /// The bindings want each entry at once: a script read the entries, or there are many.
    live: bool,
}

impl Timings {
    /// Keeps the record of a fetch of a script and gives its number.
    pub(crate) fn begin(&mut self, record: Record) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.open.insert(self.next, record);
        self.next
    }

    pub(crate) fn open(&mut self, number: Option<u32>) -> Option<&mut Record> {
        self.open.get_mut(&number?)
    }

    pub(crate) fn close(&mut self, number: u32) -> Option<Record> {
        self.open.remove(&number)
    }

    pub(crate) fn push(&mut self, entry: Entry) {
        self.bytes += entry.name.len() + entry.content_type.len();
        self.done.push(entry);
        self.live |= self.done.len() > WAITING || self.full();
    }

    /// The names of the waiting entries hold much memory.
    pub(crate) fn full(&self) -> bool {
        self.bytes > WAITING_BYTES
    }

    /// The page gives the entries to the bindings in a task (`hooks.resourceEntries`).
    pub(crate) fn due(&self) -> bool {
        self.live && !self.done.is_empty()
    }

    pub(crate) fn take(&mut self) -> Vec<Entry> {
        self.live = true;
        self.bytes = 0;
        std::mem::take(&mut self.done)
    }
}
