//! The HTTP cache (RFC 9111) and the cache modes of the Fetch Standard.
//!
//! The design is in `docs/browser-design.md`, section 9, "The HTTP cache".
//!
//! [`HttpCache`] is the store: the host makes one and gives it to each page (`Page::set_http_cache`).
//! `Layer` is the part of a page between its requests and the Network interface of the host: it answers a
//! request from the store, adds the headers of a conditional request, and stores the responses of the network.
//! The page gets the events of a stored response as it gets the events of the network, so each check of a
//! response (CORS, integrity, `X-Content-Type-Options`) runs for a stored response too.

use crate::host::{NetworkEvent, Request, RequestId};
use crate::net::cookie::parse_cookie_date;
use crate::net::url::Url;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

/// The default byte limit of a cache.
pub const DEFAULT_CACHE_BYTES: usize = 64 << 20;
/// The default byte limit of one stored response.
pub const DEFAULT_ENTRY_BYTES: usize = 8 << 20;
/// The bytes that each stored response counts in addition to its text and its body.
const ENTRY_OVERHEAD: usize = 256;
/// The longest heuristic freshness lifetime, in seconds.
const MAX_HEURISTIC_SECONDS: i64 = 86_400;
/// The largest number of stored responses for one key (see the design, "The key").
pub const MAX_VARIANTS: usize = 8;

/// One stored response. A host that keeps the cache between runs writes these records and gives them back
/// (`HttpCache::records`, `HttpCache::restore`). The times are seconds since 1970-01-01T00:00:00Z.
#[derive(Clone, Debug, PartialEq)]
pub struct CacheRecord {
    /// The partition: the origin of the document of the top frame, `https://example.com`.
    pub partition: String,
    /// `GET` or `HEAD`.
    pub method: String,
    /// The URL of the request, without its fragment.
    pub url: String,
    /// The request headers that the `Vary` header of the response names, in lowercase, with the value that the
    /// request had. `None`: the request did not have the header.
    pub vary: Vec<(String, Option<String>)>,
    pub status: u16,
    /// The response headers. The `Set-Cookie` headers are not stored.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The time at which the page sent the request.
    pub request_time: i64,
    /// The time at which the response came.
    pub response_time: i64,
    /// True if a foreign document stored the response (see the design, "The limits").
    pub foreign: bool,
}

/// The memory of a cache (`HttpCache::memory`). The numbers are bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheMemory {
    /// The stored responses hold this number of bytes.
    pub bytes: usize,
    /// The part of `bytes` of the responses that foreign documents stored. It is at most one half of `limit`.
    pub foreign_bytes: usize,
    pub limit: usize,
    /// The number of stored responses.
    pub entries: usize,
}

/// The partition, the method (true: `HEAD`), and the URL.
type Key = (String, bool, String);

struct Slot {
    record: Rc<CacheRecord>,
    used: u64,
    size: usize,
}

struct Inner {
    /// The stored responses of a key: one for each set of values of the request headers that `Vary` names.
    entries: HashMap<Key, Vec<Slot>>,
    /// The number of stored responses.
    count: usize,
    /// The keys from the least recently used to the most recently used: the responses of the documents of the
    /// pages, and the responses of the foreign documents.
    order: [BTreeMap<u64, Key>; 2],
    bytes: [usize; 2],
    limit: usize,
    entry_limit: usize,
    tick: u64,
}

/// An HTTP cache in memory. All clones are one cache: the host keeps a clone and gives the others to its pages.
/// The pages of one cache are on one thread.
#[derive(Clone)]
pub struct HttpCache(Rc<RefCell<Inner>>);

impl Default for HttpCache {
    fn default() -> Self {
        Self::new()
    }
}

fn key_of(record: &CacheRecord) -> Key {
    (record.partition.clone(), record.method == "HEAD", record.url.clone())
}

fn size_of(record: &CacheRecord) -> usize {
    let text = |list: &[(String, String)]| list.iter().map(|(n, v)| n.len() + v.len() + 48).sum::<usize>();
    let vary: usize = record.vary.iter().map(|(n, v)| n.len() + v.as_ref().map_or(0, String::len) + 48).sum();
    ENTRY_OVERHEAD + 2 * (record.partition.len() + record.url.len()) + text(&record.headers) + vary + record.body.len()
}

impl Inner {
    /// Removes the stored responses of a key that `pick` selects. The result is the last one.
    fn take(&mut self, key: &Key, pick: &dyn Fn(&Slot) -> bool) -> Option<Rc<CacheRecord>> {
        let list = self.entries.get_mut(key)?;
        let mut out = None;
        let mut i = 0;
        while i < list.len() {
            if pick(&list[i]) {
                let slot = list.swap_remove(i);
                let class = slot.record.foreign as usize;
                self.order[class].remove(&slot.used);
                self.bytes[class] -= slot.size;
                self.count -= 1;
                out = Some(slot.record);
            } else {
                i += 1;
            }
        }
        if list.is_empty() {
            self.entries.remove(key);
        }
        out
    }

    /// Removes each stored response of a key.
    fn remove(&mut self, key: &Key) {
        self.take(key, &|_| true);
    }

    /// Removes the stored responses of a key that a request with these headers can get.
    fn remove_matching(&mut self, key: &Key, request: &[(String, String)]) {
        self.take(key, &|slot| vary_matches(&slot.record, request));
    }

    /// Removes the least recently used response of a class (`None`: of the two classes). False: there is none.
    fn evict(&mut self, class: Option<usize>) -> bool {
        let first = |c: usize| self.order[c].iter().next().map(|(used, key)| (*used, key.clone()));
        let oldest = match class {
            Some(c) => first(c),
            None => [first(0), first(1)].into_iter().flatten().min_by_key(|(used, _)| *used),
        };
        match oldest {
            Some((used, key)) => self.take(&key, &|slot| slot.used == used).is_some(),
            None => false,
        }
    }

    fn store(&mut self, record: Rc<CacheRecord>) -> bool {
        let key = key_of(&record);
        // A response for the same values of the request headers takes the place of the stored one. A response
        // without `Vary` is the response for each request, and it is the newest: no request gets the others.
        self.take(&key, &|slot| record.vary.is_empty() || slot.record.vary == record.vary);
        let size = size_of(&record);
        let class = record.foreign as usize;
        let cap = if record.foreign { self.limit / 2 } else { self.limit };
        if size > self.entry_limit.min(cap) || !matches!(record.method.as_str(), "GET" | "HEAD") {
            return false;
        }
        // A key has a limited number of responses: the least recently used one goes away.
        while let Some(used) = self.entries.get(&key).filter(|list| list.len() >= MAX_VARIANTS).and_then(|list| list.iter().map(|slot| slot.used).min()) {
            self.take(&key, &|slot| slot.used == used);
        }
        while record.foreign && self.bytes[1] + size > cap && self.evict(Some(1)) {}
        while self.bytes[0] + self.bytes[1] + size > self.limit && self.evict(None) {}
        self.tick += 1;
        self.order[class].insert(self.tick, key.clone());
        self.bytes[class] += size;
        self.count += 1;
        self.entries.entry(key).or_default().push(Slot { record, used: self.tick, size });
        true
    }

    /// Removes responses until the cache is in its limits.
    fn trim(&mut self) {
        while self.bytes[1] > self.limit / 2 && self.evict(Some(1)) {}
        while self.bytes[0] + self.bytes[1] > self.limit && self.evict(None) {}
    }
}

impl HttpCache {
    /// A cache with the default limits.
    pub fn new() -> HttpCache {
        HttpCache::with_limit(DEFAULT_CACHE_BYTES)
    }

    /// A cache that holds at most `bytes` bytes.
    pub fn with_limit(bytes: usize) -> HttpCache {
        HttpCache(Rc::new(RefCell::new(Inner { entries: HashMap::new(), count: 0, order: Default::default(), bytes: [0, 0], limit: bytes, entry_limit: DEFAULT_ENTRY_BYTES, tick: 0 })))
    }

    /// Sets the byte limit. The cache removes the least recently used responses above the limit.
    pub fn set_limit(&self, bytes: usize) {
        let mut inner = self.0.borrow_mut();
        inner.limit = bytes;
        inner.trim();
    }

    /// Sets the byte limit of one response. The cache does not store a larger response.
    pub fn set_entry_limit(&self, bytes: usize) {
        self.0.borrow_mut().entry_limit = bytes;
    }

    pub fn memory(&self) -> CacheMemory {
        let inner = self.0.borrow();
        CacheMemory { bytes: inner.bytes[0] + inner.bytes[1], foreign_bytes: inner.bytes[1], limit: inner.limit, entries: inner.count }
    }

    /// Removes all responses.
    pub fn clear(&self) {
        let mut inner = self.0.borrow_mut();
        inner.entries.clear();
        inner.count = 0;
        inner.order = Default::default();
        inner.bytes = [0, 0];
    }

    /// The stored responses, from the least recently used to the most recently used.
    pub fn records(&self) -> Vec<CacheRecord> {
        let inner = self.0.borrow();
        let mut slots: Vec<&Slot> = inner.entries.values().flatten().collect();
        slots.sort_by_key(|s| s.used);
        slots.into_iter().map(|s| (*s.record).clone()).collect()
    }

    /// Stores a record of `records`. The limits apply. False: the cache did not store the record.
    pub fn restore(&self, record: CacheRecord) -> bool {
        self.0.borrow_mut().store(Rc::new(record))
    }

    /// The stored response of a key for a request with these headers (RFC 9111, section 4.1). If more than one
    /// matches, it is the one that came last.
    fn lookup(&self, key: &Key, request: &[(String, String)]) -> Option<Rc<CacheRecord>> {
        let inner = &mut *self.0.borrow_mut();
        inner.tick += 1;
        let tick = inner.tick;
        let slot = inner.entries.get_mut(key)?.iter_mut().filter(|slot| vary_matches(&slot.record, request)).max_by_key(|slot| (slot.record.response_time, slot.used))?;
        let (old, class, record) = (slot.used, slot.record.foreign as usize, slot.record.clone());
        slot.used = tick;
        inner.order[class].remove(&old);
        inner.order[class].insert(tick, key.clone());
        Some(record)
    }

    fn remove(&self, key: &Key) {
        self.0.borrow_mut().remove(key);
    }

    fn remove_matching(&self, key: &Key, request: &[(String, String)]) {
        self.0.borrow_mut().remove_matching(key, request);
    }

    /// Removes the responses for a URL in a partition.
    fn invalidate(&self, partition: &str, url: &str) {
        let url = bare(url);
        for head in [false, true] {
            self.remove(&(partition.to_string(), head, url.clone()));
        }
    }
}

// ---- The rules of RFC 9111 ----

fn bare(url: &str) -> String {
    url.split('#').next().unwrap_or("").to_string()
}

fn values<'a>(headers: &'a [(String, String)], name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    headers.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn first<'a>(headers: &'a [(String, String)], name: &'a str) -> Option<&'a str> {
    values(headers, name).next()
}

/// The directives of the `Cache-Control` headers of a message.
#[derive(Default, Debug, PartialEq)]
struct Directives {
    max_age: Option<i64>,
    no_cache: bool,
    no_store: bool,
    must_revalidate: bool,
    private: bool,
    public: bool,
    immutable: bool,
    stale_while_revalidate: Option<i64>,
    stale_if_error: Option<i64>,
    /// Of a request. `max-stale` without a number is the largest number.
    max_stale: Option<i64>,
    min_fresh: Option<i64>,
}

fn directives(headers: &[(String, String)]) -> Directives {
    let mut d = Directives::default();
    for value in values(headers, "cache-control") {
        for part in value.split(',') {
            let (name, argument) = match part.split_once('=') {
                Some((n, a)) => (n, Some(a.trim_ascii().trim_matches('"'))),
                None => (part, None),
            };
            let seconds = argument.and_then(|a| a.parse::<i64>().ok()).filter(|s| *s >= 0);
            match name.trim_ascii().to_ascii_lowercase().as_str() {
                // A value that is not a number makes the response stale (RFC 9111, section 4.2.1).
                "max-age" => d.max_age = Some(seconds.unwrap_or(0).min(d.max_age.unwrap_or(i64::MAX))),
                "no-cache" => d.no_cache = true,
                "no-store" => d.no_store = true,
                "must-revalidate" => d.must_revalidate = true,
                "private" => d.private = true,
                "public" => d.public = true,
                "immutable" => d.immutable = true,
                "stale-while-revalidate" => d.stale_while_revalidate = seconds,
                "stale-if-error" => d.stale_if_error = seconds,
                "max-stale" => d.max_stale = Some(if argument.is_some() { seconds.unwrap_or(0) } else { i64::MAX }),
                "min-fresh" => d.min_fresh = seconds,
                // `s-maxage` and `proxy-revalidate` are for a shared cache.
                _ => {}
            }
        }
    }
    d
}

fn date(headers: &[(String, String)], name: &str) -> Option<i64> {
    first(headers, name).and_then(parse_cookie_date)
}

/// The current age of a stored response (RFC 9111, section 4.2.3).
fn current_age(record: &CacheRecord, now: i64) -> i64 {
    let apparent = date(&record.headers, "date").map_or(0, |d| (record.response_time - d).max(0));
    let age = first(&record.headers, "age").and_then(|a| a.trim_ascii().parse::<i64>().ok()).unwrap_or(0).max(0);
    let delay = (record.response_time - record.request_time).max(0);
    let resident = (now - record.response_time).max(0);
    apparent.max(age.saturating_add(delay)).saturating_add(resident)
}

/// True for a status whose response a cache can reuse without explicit freshness (RFC 9110, section 15.1).
fn heuristic_status(status: u16) -> bool {
    matches!(status, 200 | 203 | 204 | 300 | 301 | 308 | 404 | 405 | 410 | 414 | 501)
}

/// The freshness lifetime of a stored response (RFC 9111, section 4.2.1), in seconds.
fn lifetime(record: &CacheRecord) -> i64 {
    let d = directives(&record.headers);
    if let Some(seconds) = d.max_age {
        return seconds;
    }
    let sent = date(&record.headers, "date").unwrap_or(record.response_time);
    if first(&record.headers, "expires").is_some() {
        // A value that is not a date is a time in the past.
        return date(&record.headers, "expires").map_or(0, |e| (e - sent).max(0));
    }
    match date(&record.headers, "last-modified") {
        Some(modified) if heuristic_status(record.status) => ((sent - modified) / 10).clamp(0, MAX_HEURISTIC_SECONDS),
        _ => 0,
    }
}

/// True if a cache can store the response of a GET or HEAD request (RFC 9111, section 3).
fn storable(status: u16, request: &[(String, String)], response: &[(String, String)]) -> bool {
    let d = directives(response);
    let explicit = d.max_age.is_some() || first(response, "expires").is_some();
    if d.no_store || directives(request).no_store || status < 200 || matches!(status, 206 | 304) {
        return false;
    }
    if first(request, "authorization").is_some() && !d.public && !d.private {
        return false;
    }
    if values(response, "vary").any(|v| v.split(',').any(|n| n.trim_ascii() == "*")) {
        return false;
    }
    heuristic_status(status) || explicit
}

/// The request headers that the `Vary` header of a response names, with their values in a request.
fn vary_of(response: &[(String, String)], request: &[(String, String)]) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for value in values(response, "vary") {
        for name in value.split(',') {
            let name = name.trim_ascii().to_ascii_lowercase();
            if !name.is_empty() && !out.iter().any(|(n, _)| *n == name) {
                let value = request_value(request, &name);
                out.push((name, value));
            }
        }
    }
    out
}

/// The value of a request header: the values of all headers with the name, with commas between them.
fn request_value(request: &[(String, String)], name: &str) -> Option<String> {
    let all: Vec<&str> = values(request, name).map(|v| v.trim_ascii()).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

fn vary_matches(record: &CacheRecord, request: &[(String, String)]) -> bool {
    record.vary.iter().all(|(name, value)| request_value(request, name) == *value)
}

/// The headers of a conditional request for a stored response. Empty: the response has no validator.
fn validators(record: &CacheRecord) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(tag) = first(&record.headers, "etag") {
        out.push(("If-None-Match".to_string(), tag.to_string()));
    }
    if let Some(modified) = first(&record.headers, "last-modified") {
        out.push(("If-Modified-Since".to_string(), modified.to_string()));
    }
    out
}

/// True for a header of a 304 response that does not change the stored headers. The headers that describe the
/// body, the headers of one connection, and the headers that decide what a document can do stay as the full
/// response gave them.
fn kept_on_304(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("content-")
        || name.starts_with("x-content-")
        || matches!(name.as_str(), "set-cookie" | "connection" | "keep-alive" | "proxy-authenticate" | "proxy-connection" | "trailer" | "transfer-encoding" | "upgrade" | "www-authenticate" | "x-frame-options")
}

/// The stored headers after a 304 response (RFC 9111, section 3.2).
fn merge_304(stored: &mut Vec<(String, String)>, fresh: &[(String, String)]) {
    let update: Vec<&(String, String)> = fresh.iter().filter(|(n, _)| !kept_on_304(n)).collect();
    stored.retain(|(n, _)| !update.iter().any(|(u, _)| u.eq_ignore_ascii_case(n)));
    stored.extend(update.into_iter().cloned());
}

/// The first and the last byte of the one range of a `Range` header in a body of `len` bytes (RFC 9110, section
/// 14.1.2). `None`: the header has more than one range, it has another unit, it is not correct, or the body has
/// no byte of the range.
fn byte_range(value: &str, len: usize) -> Option<(usize, usize)> {
    let (unit, set) = value.split_once('=')?;
    if !unit.trim_ascii().eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (first, last) = set.trim_ascii().split_once('-')?;
    let number = |text: &str| (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse::<usize>().unwrap_or(usize::MAX));
    let (first, last) = match (first.is_empty(), last.is_empty()) {
        (true, true) => return None,
        // The last bytes of the body.
        (true, false) => (len.saturating_sub(number(last).filter(|n| *n > 0)?), len.checked_sub(1)?),
        (false, true) => (number(first)?, len.checked_sub(1)?),
        (false, false) => (number(first)?, number(last)?.min(len.checked_sub(1)?)),
    };
    (first <= last && first < len).then_some((first, last))
}

/// The partition of the requests of a page: the origin of the document of its top frame. `None`: the document
/// has no HTTP origin, and its requests do not use the cache.
pub(crate) fn partition_of(top_url: &str) -> Option<String> {
    let url = Url::parse(top_url, None).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().serialize())
}

// ---- The layer of a page ----

/// The cache mode of a request (Fetch Standard, section 2.2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CacheMode {
    Default,
    NoStore,
    Reload,
    NoCache,
    ForceCache,
    OnlyIfCached,
    /// The mode of the resources of a document that a reload shows: `NoCache`, but a fresh response with
    /// `immutable` needs no request.
    Revalidate,
}

impl CacheMode {
    pub(crate) fn from_token(token: &str) -> CacheMode {
        match token {
            "no-store" => CacheMode::NoStore,
            "reload" => CacheMode::Reload,
            "no-cache" => CacheMode::NoCache,
            "force-cache" => CacheMode::ForceCache,
            "only-if-cached" => CacheMode::OnlyIfCached,
            _ => CacheMode::Default,
        }
    }
}

/// How a request uses the cache.
#[derive(Clone, Debug)]
pub(crate) struct CacheUse {
    /// `None`: the request does not use the cache.
    pub(crate) partition: Option<String>,
    pub(crate) mode: CacheMode,
    /// True if a foreign document sends the request.
    pub(crate) foreign: bool,
}

impl CacheUse {
    /// A request that does not use the cache.
    pub(crate) fn bypass() -> CacheUse {
        CacheUse { partition: None, mode: CacheMode::Default, foreign: false }
    }
}

/// A request to the network whose response the layer reads.
struct Sent {
    key: Key,
    request_headers: Vec<(String, String)>,
    request_time: i64,
    foreign: bool,
    /// The stored response that the request validates.
    old: Option<Rc<CacheRecord>>,
    /// The stale stored response that is the answer if the server fails (`stale-if-error`).
    spare: Option<Rc<CacheRecord>>,
}

enum State {
    /// The layer waits for the start of the response.
    Wait(Sent),
    /// The layer collects the body of a response that it stores: the record, the entry limit, and the headers
    /// of the request.
    Body(CacheRecord, usize, Vec<(String, String)>),
    /// The rest of the response: the page gets no event.
    Hide,
    /// A request with an unsafe method: its response removes the stored responses for the URL.
    Invalidate(String, String),
}

struct Active {
    state: State,
    silent: bool,
}

/// What `Layer::start` did with a request.
pub(crate) enum Start {
    /// The request goes to the network.
    Send,
    /// The cache answered. The events are in the queue.
    Served,
    /// The cache answered, and this request goes to the network with a new id (`Layer::refresh`).
    ServedStale(Box<Request>),
}

type Events = VecDeque<(RequestId, NetworkEvent)>;

#[derive(Default)]
pub(crate) struct Layer {
    pub(crate) cache: Option<HttpCache>,
    active: HashMap<RequestId, Active>,
    /// The request after a stale response, until `refresh` gives it an id.
    refresh: Option<Sent>,
    /// The requests and the URLs of the responses that came from the cache. True: after a 304 response.
    pub(crate) hits: Vec<(RequestId, String, bool)>,
}

fn has(headers: &[(String, String)], name: &str) -> bool {
    first(headers, name).is_some()
}

impl Layer {
    /// Decides what answers a request. `now` is the time of the Clock in seconds. The function adds the headers
    /// of the cache mode and of a conditional request.
    pub(crate) fn start(&mut self, id: RequestId, request: &mut Request, how: CacheUse, now: i64, out: &mut Events) -> Start {
        let mut mode = how.mode;
        let get = matches!(request.method.as_str(), "GET" | "HEAD");
        // The times of `max-stale` and `min-fresh` of the request.
        let mut wanted = (None, 0);
        // A script that sends a conditional request, or a `Cache-Control` header, handles the response itself.
        if mode == CacheMode::Default && get {
            let own = directives(&request.headers);
            wanted = (own.max_stale, own.min_fresh.unwrap_or(0));
            let conditional = ["if-modified-since", "if-none-match", "if-unmodified-since", "if-match", "if-range"].iter().any(|n| has(&request.headers, n));
            if conditional || own.no_store {
                mode = CacheMode::NoStore;
            } else if own.no_cache || own.max_age == Some(0) || values(&request.headers, "pragma").any(|v| v.eq_ignore_ascii_case("no-cache")) {
                mode = CacheMode::NoCache;
            }
        }
        // The headers of the cache mode (Fetch Standard, "HTTP-network-or-cache fetch"). A cache of the host or
        // of the network reads them.
        match how.mode {
            CacheMode::NoCache | CacheMode::Revalidate if !has(&request.headers, "cache-control") => request.headers.push(("Cache-Control".to_string(), "max-age=0".to_string())),
            CacheMode::NoStore | CacheMode::Reload => {
                for name in ["Pragma", "Cache-Control"] {
                    if !has(&request.headers, name) {
                        request.headers.push((name.to_string(), "no-cache".to_string()));
                    }
                }
            }
            _ => {}
        }
        let http = request.url.starts_with("http:") || request.url.starts_with("https:");
        let (Some(cache), Some(partition), true) = (self.cache.clone(), how.partition, http) else {
            return self.without_cache(id, mode, out);
        };
        if !get {
            if !matches!(request.method.as_str(), "OPTIONS" | "TRACE") {
                self.active.insert(id, Active { state: State::Invalidate(partition, request.url.clone()), silent: false });
            }
            return Start::Send;
        }
        if mode == CacheMode::NoStore {
            return self.without_cache(id, mode, out);
        }
        let key: Key = (partition, request.method == "HEAD", bare(&request.url));
        if has(&request.headers, "range") {
            // The cache answers one range from a full response that is fresh. For each other request with a
            // range, the server answers, and the cache does not read the response: a part is not stored.
            let mut ranges = values(&request.headers, "range");
            let range = ranges.next().filter(|_| ranges.next().is_none() && mode == CacheMode::Default && !key.1);
            let record = range.and_then(|_| cache.lookup(&key, &request.headers)).filter(|r| {
                r.status == 200 && !has(&r.headers, "content-encoding") && !directives(&r.headers).no_cache && current_age(r, now) < lifetime(r)
            });
            if let Some((record, (first, last))) = record.and_then(|r| Some((r.clone(), byte_range(range?, r.body.len())?))) {
                self.serve_part(id, &record, first, last, now, out);
                return Start::Served;
            }
            return self.without_cache(id, mode, out);
        }
        let mut stored = cache.lookup(&key, &request.headers);
        // A `HEAD` request without a stored response of its own gets the headers of the stored response of
        // `GET` (RFC 9111, section 4), but only when the cache answers without the server.
        let borrowed = stored.is_none() && key.1;
        if borrowed {
            stored = cache.lookup(&(key.0.clone(), false, key.2.clone()), &request.headers);
        }
        let sent = |old: Option<Rc<CacheRecord>>, spare: Option<Rc<CacheRecord>>| Sent { key: key.clone(), request_headers: request.headers.clone(), request_time: now, foreign: how.foreign, old, spare };
        let (record, serve) = match stored.filter(|_| mode != CacheMode::Reload) {
            Some(record) => {
                let d = directives(&record.headers);
                let stale_for = current_age(&record, now) - lifetime(&record);
                let fresh = stale_for < 0 && !d.no_cache;
                let serve = match mode {
                    CacheMode::ForceCache | CacheMode::OnlyIfCached => true,
                    CacheMode::Revalidate => fresh && d.immutable,
                    // The request can ask for more time (`min-fresh`), and it can accept a stale response
                    // (`max-stale`) if the response does not forbid that.
                    CacheMode::Default => !d.no_cache && (stale_for < -wanted.1 || (!d.must_revalidate && wanted.0.is_some_and(|most| stale_for >= 0 && stale_for < most))),
                    _ => false,
                };
                (Some((record, d, stale_for)), serve)
            }
            None => (None, false),
        };
        let Some((record, d, stale_for)) = record.filter(|_| serve || !borrowed) else {
            if mode == CacheMode::OnlyIfCached {
                return self.without_cache(id, mode, out);
            }
            self.active.insert(id, Active { state: State::Wait(sent(None, None)), silent: false });
            return Start::Send;
        };
        if serve {
            self.serve(id, &record, &[], now, false, !borrowed, out);
            return Start::Served;
        }
        let conditional = validators(&record);
        let old = (!conditional.is_empty()).then(|| record.clone());
        let usable = mode == CacheMode::Default && !d.no_cache && !d.must_revalidate;
        let spare = d.stale_if_error.filter(|w| usable && stale_for < *w).map(|_| record.clone());
        if d.stale_while_revalidate.is_some_and(|w| usable && stale_for < w) {
            // A stale response in its `stale-while-revalidate` time: the page uses it, and a request without
            // an event for the page brings the next response.
            self.serve(id, &record, &[], now, false, true, out);
            self.refresh = Some(sent(old, None));
            let mut again = request.clone();
            again.headers.extend(conditional);
            return Start::ServedStale(Box::new(again));
        }
        self.active.insert(id, Active { state: State::Wait(sent(old, spare)), silent: false });
        request.headers.extend(conditional);
        Start::Send
    }

    fn without_cache(&mut self, id: RequestId, mode: CacheMode, out: &mut Events) -> Start {
        if mode != CacheMode::OnlyIfCached {
            return Start::Send;
        }
        out.push_back((id, NetworkEvent::Error("the cache has no response for the request with the cache mode only-if-cached".to_string())));
        Start::Served
    }

    /// Gives the request of `Start::ServedStale` its id.
    pub(crate) fn refresh(&mut self, id: RequestId) {
        if let Some(sent) = self.refresh.take() {
            self.active.insert(id, Active { state: State::Wait(sent), silent: true });
        }
    }

    /// Puts the events of a stored response into the queue. `more`: headers of this answer only. `body`: false
    /// for the answer to a `HEAD` request from a response of `GET`.
    #[allow(clippy::too_many_arguments)]
    fn serve(&mut self, id: RequestId, record: &CacheRecord, more: &[(String, String)], now: i64, validated: bool, body: bool, out: &mut Events) {
        let mut headers: Vec<(String, String)> = record.headers.iter().filter(|(n, _)| !n.eq_ignore_ascii_case("age")).cloned().collect();
        headers.push(("Age".to_string(), current_age(record, now).to_string()));
        headers.extend(more.iter().cloned());
        out.push_back((id, NetworkEvent::Response { status: record.status, headers, url: record.url.clone() }));
        if body && !record.body.is_empty() {
            out.push_back((id, NetworkEvent::Data(record.body.clone())));
        }
        out.push_back((id, NetworkEvent::Done));
        self.hits.push((id, record.url.clone(), validated));
    }

    /// Puts the events of a 206 response with the bytes `first` to `last` of a full stored response into the
    /// queue (RFC 9111, section 3.3; RFC 9110, section 15.3.7).
    fn serve_part(&mut self, id: RequestId, record: &CacheRecord, first: usize, last: usize, now: i64, out: &mut Events) {
        let mut headers: Vec<(String, String)> = record.headers.iter().filter(|(n, _)| !["age", "content-length", "content-range"].iter().any(|skip| n.eq_ignore_ascii_case(skip))).cloned().collect();
        headers.push(("Age".to_string(), current_age(record, now).to_string()));
        headers.push(("Content-Range".to_string(), format!("bytes {first}-{last}/{}", record.body.len())));
        headers.push(("Content-Length".to_string(), (last - first + 1).to_string()));
        out.push_back((id, NetworkEvent::Response { status: 206, headers, url: record.url.clone() }));
        out.push_back((id, NetworkEvent::Data(record.body[first..=last].to_vec())));
        out.push_back((id, NetworkEvent::Done));
        self.hits.push((id, record.url.clone(), false));
    }

    /// Stops the work for a request. True: the network has the request.
    pub(crate) fn cancel(&mut self, id: RequestId) -> bool {
        self.active.remove(&id).is_some()
    }

    /// Handles an event of the network. The result is the event for the page, if there is one.
    pub(crate) fn event(&mut self, id: RequestId, event: NetworkEvent, now: i64, out: &mut Events) -> Option<NetworkEvent> {
        let Some(cache) = self.cache.clone() else { return Some(event) };
        let Some(Active { state, silent }) = self.active.remove(&id) else { return Some(event) };
        let show = |event: NetworkEvent| (!silent).then_some(event);
        // `stale-if-error` (RFC 5861, section 4): the server failed, and the page gets the stale response.
        let failed = matches!(&event, NetworkEvent::Error(_) | NetworkEvent::Response { status: 500 | 502 | 503 | 504, .. });
        let state = match state {
            State::Wait(Sent { spare: Some(record), .. }) if failed && !silent => {
                self.serve(id, &record, &[], now, false, true, out);
                if !matches!(event, NetworkEvent::Error(_)) {
                    self.active.insert(id, Active { state: State::Hide, silent });
                }
                return None;
            }
            other => other,
        };
        match (state, event) {
            (_, event @ NetworkEvent::Error(_)) => show(event),
            (State::Invalidate(partition, url), event) => {
                if let NetworkEvent::Response { status: 200..=399, headers, .. } = &event {
                    cache.invalidate(&partition, &url);
                    // The URLs of `Location` and `Content-Location`, if they have the origin of the request.
                    let base = Url::parse(&url, None).ok();
                    for name in ["location", "content-location"] {
                        let other = first(headers, name).and_then(|v| Url::parse(v.trim_ascii(), base.as_ref()).ok());
                        if let (Some(base), Some(other)) = (&base, other) {
                            if base.origin().same_origin(&other.origin()) {
                                cache.invalidate(&partition, &other.href());
                            }
                        }
                    }
                }
                Some(event)
            }
            (State::Hide, NetworkEvent::Done) => None,
            (State::Hide, _) => {
                self.active.insert(id, Active { state: State::Hide, silent });
                None
            }
            (State::Wait(sent), NetworkEvent::Response { status: 304, headers, .. }) if sent.old.is_some() => {
                let Sent { key, request_time, old, spare, .. } = sent;
                // The record has one reference again.
                drop(spare);
                // The slot of the cache gives its reference away, so the body has no copy if no other request
                // validates the same response.
                let old = old?;
                let had = cache.0.borrow_mut().take(&key, &|slot| Rc::ptr_eq(&slot.record, &old)).is_some();
                // Another request stored a newer response for the same request headers in the time of this
                // one: that response stays.
                let newer = !had && cache.0.borrow().entries.get(&key).is_some_and(|list| list.iter().any(|slot| slot.record.vary == old.vary));
                let mut record = Rc::try_unwrap(old).unwrap_or_else(|shared| (*shared).clone());
                merge_304(&mut record.headers, &headers);
                record.request_time = request_time;
                record.response_time = now;
                let record = Rc::new(record);
                if !newer {
                    cache.0.borrow_mut().store(record.clone());
                }
                if !silent {
                    // The cookies of the 304 response are for this answer. The cache does not store them.
                    let cookies: Vec<(String, String)> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("set-cookie")).cloned().collect();
                    self.serve(id, &record, &cookies, now, true, true, out);
                }
                self.active.insert(id, Active { state: State::Hide, silent });
                None
            }
            (State::Wait(sent), NetworkEvent::Response { status, headers, url }) => {
                let same_url = url.is_empty() || bare(&url) == sent.key.2;
                let length = first(&headers, "content-length").and_then(|v| v.trim_ascii().parse::<usize>().ok()).unwrap_or(0);
                let limit = cache.0.borrow().entry_limit;
                if same_url && length <= limit && storable(status, &sent.request_headers, &headers) {
                    let record = CacheRecord {
                        partition: sent.key.0.clone(),
                        method: if sent.key.1 { "HEAD" } else { "GET" }.to_string(),
                        url: sent.key.2.clone(),
                        vary: vary_of(&headers, &sent.request_headers),
                        status,
                        headers: headers.iter().filter(|(n, _)| !n.eq_ignore_ascii_case("set-cookie")).cloned().collect(),
                        body: Vec::new(),
                        request_time: sent.request_time,
                        response_time: now,
                        foreign: sent.foreign,
                    };
                    if crate::net::http::is_redirect_status(status) && has(&headers, "location") {
                        // The page follows a redirect at the start of the response, and it stops the request.
                        // A redirect has no body that a document reads.
                        cache.remove_matching(&sent.key, &sent.request_headers);
                        cache.0.borrow_mut().store(Rc::new(record));
                        if silent {
                            self.active.insert(id, Active { state: State::Hide, silent });
                        }
                    } else {
                        self.active.insert(id, Active { state: State::Body(record, limit, sent.request_headers), silent });
                    }
                } else {
                    // The stored response is not the response of the server any more. An error of the server
                    // (5xx) says nothing about it, and a part (206) is not a full response.
                    if status < 500 && status != 206 {
                        cache.remove_matching(&sent.key, &sent.request_headers);
                    }
                    if silent {
                        self.active.insert(id, Active { state: State::Hide, silent });
                    }
                }
                show(NetworkEvent::Response { status, headers, url })
            }
            (State::Wait(sent), event) => {
                self.active.insert(id, Active { state: State::Wait(sent), silent });
                show(event)
            }
            (State::Body(mut record, limit, request), NetworkEvent::Data(bytes)) => {
                if record.body.len() + bytes.len() > limit {
                    cache.remove_matching(&key_of(&record), &request);
                    if silent {
                        self.active.insert(id, Active { state: State::Hide, silent });
                    }
                } else {
                    record.body.extend_from_slice(&bytes);
                    self.active.insert(id, Active { state: State::Body(record, limit, request), silent });
                }
                show(NetworkEvent::Data(bytes))
            }
            (State::Body(record, _, request), NetworkEvent::Done) => {
                // The new response is the response of the server for this request: each stored response that
                // the request can get goes away.
                cache.remove_matching(&key_of(&record), &request);
                cache.0.borrow_mut().store(Rc::new(record));
                show(NetworkEvent::Done)
            }
            (State::Body(record, limit, request), event) => {
                self.active.insert(id, Active { state: State::Body(record, limit, request), silent });
                show(event)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    fn record(headers: &[(&str, &str)], body: usize) -> CacheRecord {
        CacheRecord { partition: "https://a.test".into(), method: "GET".into(), url: "https://a.test/x".into(), vary: Vec::new(), status: 200, headers: h(headers), body: vec![0; body], request_time: 1000, response_time: 1000, foreign: false }
    }

    #[test]
    fn directives_of_cache_control() {
        let d = directives(&h(&[("Cache-Control", "max-age=60, No-Cache"), ("cache-control", "stale-while-revalidate=\"30\", s-maxage=5, immutable")]));
        assert_eq!(d.max_age, Some(60));
        assert!(d.no_cache && d.immutable && !d.no_store);
        assert_eq!(d.stale_while_revalidate, Some(30));
        assert_eq!(directives(&h(&[("Cache-Control", "max-age=abc")])).max_age, Some(0));
    }

    #[test]
    fn age_and_lifetime() {
        // The date of the response is 100 s before it came, and the cache has it for 50 s.
        let r = record(&[("Date", "Thu, 01 Jan 1970 00:15:00 GMT"), ("Cache-Control", "max-age=200")], 0);
        assert_eq!(current_age(&r, 1050), 150);
        assert_eq!(lifetime(&r), 200);
        let r = record(&[("Age", "500")], 0);
        assert_eq!(current_age(&r, 1000), 500);
        let r = record(&[("Date", "Thu, 01 Jan 1970 00:16:40 GMT"), ("Expires", "Thu, 01 Jan 1970 00:17:40 GMT")], 0);
        assert_eq!(lifetime(&r), 60);
        assert_eq!(lifetime(&record(&[("Expires", "0")], 0)), 0);
        // The heuristic: one tenth of the time since the last change, and at most one day.
        let r = record(&[("Date", "Thu, 01 Jan 1970 00:16:40 GMT"), ("Last-Modified", "Thu, 01 Jan 1970 00:00:00 GMT")], 0);
        assert_eq!(lifetime(&r), 100);
        assert_eq!(lifetime(&record(&[], 0)), 0);
    }

    #[test]
    fn what_is_storable() {
        assert!(storable(200, &[], &[]));
        assert!(!storable(200, &[], &h(&[("Cache-Control", "no-store")])));
        assert!(!storable(206, &[], &h(&[("Cache-Control", "max-age=9")])));
        assert!(!storable(302, &[], &[]));
        assert!(storable(302, &[], &h(&[("Cache-Control", "max-age=9")])));
        assert!(!storable(200, &h(&[("Authorization", "x")]), &[]));
        assert!(storable(200, &h(&[("Authorization", "x")]), &h(&[("Cache-Control", "public")])));
        assert!(!storable(200, &[], &h(&[("Vary", "Accept, *")])));
    }

    #[test]
    fn a_304_keeps_the_headers_of_the_body_and_of_security() {
        let mut stored = h(&[("Content-Type", "text/css"), ("ETag", "\"1\""), ("X-Content-Type-Options", "nosniff"), ("Cache-Control", "max-age=1")]);
        merge_304(&mut stored, &h(&[("Content-Type", "text/html"), ("ETag", "\"2\""), ("X-Content-Type-Options", "none"), ("cache-control", "max-age=9"), ("Set-Cookie", "a=b")]));
        assert_eq!(stored, h(&[("Content-Type", "text/css"), ("X-Content-Type-Options", "nosniff"), ("ETag", "\"2\""), ("cache-control", "max-age=9")]));
    }

    #[test]
    fn the_limits_remove_the_least_recently_used_response() {
        let cache = HttpCache::with_limit(4000);
        let put = |name: &str, foreign: bool| {
            let mut r = record(&[], 600);
            r.url = format!("https://a.test/{name}");
            r.foreign = foreign;
            cache.restore(r)
        };
        let urls = || cache.records().iter().map(|r| r.url.rsplit('/').next().unwrap_or("").to_string()).collect::<Vec<_>>().join(",");
        assert!(put("a", false) && put("b", false) && put("c", false));
        assert!(cache.lookup(&("https://a.test".into(), false, "https://a.test/a".into()), &[]).is_some());
        assert!(put("d", false) && put("e", false));
        assert_eq!(urls(), "c,a,d,e");
        // The foreign documents have one half: a third response of them removes their first one.
        assert!(put("f", true) && put("g", true) && put("h", true));
        assert_eq!(urls(), "d,e,g,h");
        assert!(cache.memory().foreign_bytes <= 2000 && cache.memory().bytes <= 4000);
        cache.set_entry_limit(100);
        assert!(!put("i", false));
        // The foreign responses are above their half of the new limit, so they go away first.
        cache.set_limit(1000);
        assert_eq!(urls(), "e");
        cache.clear();
        assert_eq!(cache.memory().entries, 0);
    }

    #[test]
    fn the_one_range_of_a_range_header() {
        assert_eq!(byte_range("bytes=0-0", 9), Some((0, 0)));
        assert_eq!(byte_range("bytes=8-", 9), Some((8, 8)));
        assert_eq!(byte_range("bytes=-1", 9), Some((8, 8)));
        assert_eq!(byte_range("bytes=3-99999999999999999999999999", 9), Some((3, 8)));
        assert_eq!(byte_range("bytes=-99999999999999999999999999", 9), Some((0, 8)));
        for (value, len) in [("bytes=0-0", 0), ("bytes=-1", 0), ("bytes=9-", 9), ("bytes=99999999999999999999999999-", 9), ("bytes=+1-2", 9), ("bytes=1 - 2", 9), ("bytes=0-1, 2-3", 9), ("bytes", 9), ("=0-1", 9)] {
            assert_eq!(byte_range(value, len), None, "{value}");
        }
    }

    #[test]
    fn a_key_has_a_limited_number_of_variants() {
        let cache = HttpCache::new();
        let key: Key = ("https://a.test".into(), false, "https://a.test/x".into());
        let put = |value: &str| {
            let mut r = record(&[("Vary", "X-Kind")], 10);
            r.vary = vec![("x-kind".to_string(), Some(value.to_string()))];
            cache.restore(r)
        };
        for i in 0..MAX_VARIANTS {
            assert!(put(&i.to_string()));
        }
        // The first variant is the most recently used one now, so the next store removes the second one.
        assert!(cache.lookup(&key, &h(&[("X-Kind", "0")])).is_some());
        assert!(put("new") && put("new"));
        assert_eq!(cache.memory().entries, MAX_VARIANTS);
        assert!(cache.lookup(&key, &h(&[("X-Kind", "0")])).is_some());
        assert!(cache.lookup(&key, &h(&[("X-Kind", "1")])).is_none());
        assert!(cache.lookup(&key, &h(&[("x-kind", "new")])).is_some());
        assert!(cache.lookup(&key, &[]).is_none());
        let bytes = cache.memory().bytes;
        cache.invalidate("https://a.test", "https://a.test/x#f");
        assert_eq!((cache.memory().entries, cache.memory().bytes), (0, 0), "{bytes}");
    }
}
