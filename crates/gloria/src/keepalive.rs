//! The `keepalive` requests of the documents that went away (`Core::kept`; docs/browser-design.md, section 9,
//! "The keepalive requests").
//!
//! `net.js` runs the fetch algorithm while the document lives. A `keepalive` request goes on after its document
//! went away (Fetch Standard, "keepalive"; a beacon in `pagehide` must reach the server), but the script of the
//! document does not run any more. Thus each `keepalive` exchange has a `KeptFetch`: the state of the fetch that
//! `net.js` gives to `$.netStart`. When the document goes away, the page continues the fetch in Rust with the same
//! rules: the CORS request after a preflight, and the redirects. No document gets an event, and the page stores no
//! cookie of a response.
//!
//! The list has limits: `KEPT_REQUESTS` requests with `KEPT_BYTES` of bodies for a page, one half of each for one
//! origin, and `KEPT_MS` for each fetch. Thus one site does not take the place of the beacons of the next sites.

use crate::csp::Kind;
use crate::host::{NetworkEvent, Request, RequestId, ResourceKind};
use crate::navigate::{add_fetch_metadata, referrer_with, same_site, ReferrerPolicy, Relation};
use crate::net::cookie::RequestContext;
use crate::net::http;
use crate::net::url::Url;
use crate::page::{Core, LogLevel};
use crate::policy::Ask;

/// The `keepalive` requests of the documents that went away: at most this number for a page, with at most
/// `KEPT_BYTES` of bodies. The page cancels a request above the limits. Thus a page that makes and drops documents
/// does not keep requests in the host without a limit.
pub(crate) const KEPT_REQUESTS: usize = 32;
pub(crate) const KEPT_BYTES: usize = 4 * crate::js::net::KEEPALIVE_BYTES;

/// The time in milliseconds of the Clock that a kept fetch has, from the time that its document went away. The
/// page then cancels it and frees its place.
pub(crate) const KEPT_MS: f64 = 30_000.0;

/// The largest number of redirects of a fetch (Fetch Standard, "HTTP-redirect fetch").
const MAX_REDIRECTS: u32 = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    SameOrigin,
    NoCors,
    Cors,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Redirect {
    Follow,
    Error,
    Manual,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tainting {
    Basic,
    Cors,
    Opaque,
}

/// The state of the fetch of a `keepalive` exchange: what `fetching` of `net.js` knows when it starts the
/// exchange, and the document that started it.
#[derive(Clone, Debug)]
pub(crate) struct KeptFetch {
    /// The exchange is the CORS preflight. The request after it has `method`, `headers`, and `body`.
    pub(crate) preflight: bool,
    pub(crate) method: String,
    /// The URL of the exchange.
    pub(crate) url: String,
    /// The headers of the script, without `Origin` and without the headers that the page adds.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    pub(crate) mode: Mode,
    pub(crate) credentials: Credentials,
    pub(crate) redirect: Redirect,
    pub(crate) tainting: Tainting,
    /// A redirect from another origin to a third one happened: the `Origin` header is `null`.
    pub(crate) tainted_origin: bool,
    pub(crate) redirects: u32,
    /// The names of the headers that the preflight asks for, in lower case.
    pub(crate) unsafe_names: Vec<String>,
    /// The URL for the `Referer` header, or empty for none.
    pub(crate) referrer: String,
    /// The referrer policy of the request.
    pub(crate) policy: ReferrerPolicy,
    /// The policies of the document, and true if it came with HTTPS (`Core::is_secure`). They decide about each
    /// redirect. The document went away, so a violation gives no event.
    pub(crate) csp: std::rc::Rc<crate::csp::Policies>,
    pub(crate) secure: bool,
    /// The URL of the fetch before its redirects.
    pub(crate) first: String,
    /// The value of `Sec-Fetch-Site` of the requests of the fetch until now.
    pub(crate) site: Relation,
    /// The origin of the document (`null` for an opaque origin), the URL that gives it, and its context.
    pub(crate) origin: String,
    pub(crate) origin_url: String,
    pub(crate) third_party: bool,
    /// The status and the headers of the response of the exchange, when it came.
    pub(crate) status: u16,
    pub(crate) response_headers: Vec<(String, String)>,
}

/// A request in `Core::kept`.
pub(crate) struct Kept {
    /// The bytes of the body that the request holds in `KEPT_BYTES`.
    pub(crate) bytes: usize,
    /// The origin of the document that made the request, for the half of the limits.
    pub(crate) origin: String,
    /// The time of the Clock at which the page cancels the fetch.
    pub(crate) deadline: f64,
    pub(crate) fetch: Option<Box<KeptFetch>>,
}

/// What a response of a request of a kept fetch gives.
enum Next {
    /// The response is the last one: the page waits for its end.
    Wait,
    /// The fetch stops here.
    Stop,
    /// The fetch goes to the next URL.
    Redirect(String),
}

/// The values of a header, joined as `findHeader` of `net.js` joins them.
pub(crate) fn find_header(headers: &[(String, String)], name: &str) -> Option<String> {
    let values: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

/// The parts of a list of the CORS headers (`splitList` of `net.js`).
fn split_list(value: Option<String>) -> Vec<String> {
    value.map(|v| v.split(',').map(|p| crate::ascii::trim_http_tab_space(p).to_string()).filter(|p| !p.is_empty()).collect()).unwrap_or_default()
}

impl KeptFetch {
    fn include(&self) -> bool {
        self.credentials == Credentials::Include
    }

    fn request_origin(&self) -> &str {
        if self.tainted_origin {
            "null"
        } else {
            &self.origin
        }
    }

    fn same_origin(&self, u: &Url) -> bool {
        if self.origin != "null" {
            u.origin().serialize() == self.origin
        } else {
            self.origin_url.starts_with("file:") && u.scheme() == "file"
        }
    }

    /// The CORS check of a response (`corsCheck` of `net.js`).
    fn cors_check(&self, headers: &[(String, String)]) -> bool {
        let Some(allowed) = find_header(headers, "access-control-allow-origin") else { return false };
        if !self.include() && allowed == "*" {
            return true;
        }
        if allowed != self.request_origin() {
            return false;
        }
        !self.include() || find_header(headers, "access-control-allow-credentials").as_deref() == Some("true")
    }

    /// The checks of the response of the preflight. True if the request can go.
    fn preflight_ok(&self) -> bool {
        if !self.cors_check(&self.response_headers) || !(200..=299).contains(&self.status) {
            return false;
        }
        let methods = split_list(find_header(&self.response_headers, "access-control-allow-methods"));
        let names: Vec<String> = split_list(find_header(&self.response_headers, "access-control-allow-headers")).iter().map(|n| n.to_ascii_lowercase()).collect();
        let star = |list: &[String]| list.iter().any(|m| m == "*") && !self.include();
        if !methods.contains(&self.method) && !http::is_cors_safelisted_method(&self.method) && !star(&methods) {
            return false;
        }
        self.unsafe_names.iter().all(|name| names.contains(name) || (star(&names) && name != "authorization"))
    }

    /// The response of the request (not the preflight): `onResponse` of `net.js`.
    fn response(&mut self, status: u16, headers: &[(String, String)], response_url: &str) -> Next {
        let response_url = if response_url.is_empty() { self.url.clone() } else { response_url.to_string() };
        if self.tainting == Tainting::Cors && !self.cors_check(headers) {
            return Next::Stop;
        }
        // A redirect that the host followed: the checks of a redirect to the last URL.
        if self.tainting == Tainting::Basic {
            if let Ok(last) = Url::parse(&response_url, None) {
                if !self.same_origin(&last) {
                    match self.mode {
                        Mode::SameOrigin => return Next::Stop,
                        Mode::NoCors => self.tainting = Tainting::Opaque,
                        Mode::Cors if self.cors_check(headers) => self.tainting = Tainting::Cors,
                        Mode::Cors => return Next::Stop,
                    }
                }
            }
        }
        if !http::is_redirect_status(status) {
            return Next::Wait;
        }
        let Some(location) = find_header(headers, "location") else { return Next::Wait };
        if self.redirect != Redirect::Follow {
            return Next::Stop;
        }
        let (Ok(from), Ok(base)) = (Url::parse(&self.url, None), Url::parse(&response_url, None)) else { return Next::Stop };
        let Ok(to) = Url::parse(&location, Some(&base)) else { return Next::Stop };
        if !matches!(to.scheme(), "http" | "https") {
            return Next::Stop;
        }
        self.redirects += 1;
        if self.redirects > MAX_REDIRECTS {
            return Next::Stop;
        }
        let cors = self.tainting == Tainting::Cors;
        if cors && (!to.username().is_empty() || !to.password().is_empty()) {
            return Next::Stop;
        }
        let other_origin = to.origin().serialize() != from.origin().serialize();
        if cors && other_origin && !self.same_origin(&from) {
            self.tainted_origin = true;
        }
        let get_or_head = self.method == "GET" || self.method == "HEAD";
        if ((status == 301 || status == 302) && self.method == "POST") || (status == 303 && !get_or_head) {
            self.method = "GET".to_string();
            self.body.clear();
            self.headers.retain(|(n, _)| !http::is_request_body_header_name(n));
        }
        if other_origin {
            self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case("authorization"));
        }
        Next::Redirect(to.href())
    }
}

impl Core {
    /// A request of a script of a document that goes away. The page cancels it, but a `keepalive` request goes on
    /// in `kept`. Above the limits the page cancels the request: `KEPT_REQUESTS` and `KEPT_BYTES` for the page, and
    /// one half of each for the documents of one origin.
    pub(crate) fn end_fetch(&mut self, id: RequestId, keepalive: Option<usize>, fetch: Option<Box<KeptFetch>>) {
        self.expire_kept();
        let Some(bytes) = keepalive else { return self.hosts.network.cancel(id) };
        let origin = fetch.as_ref().map(|f| f.origin.clone()).unwrap_or_else(|| "null".to_string());
        let held: usize = self.kept.values().map(|k| k.bytes).sum();
        let mine: Vec<&Kept> = self.kept.values().filter(|k| k.origin == origin).collect();
        let mine_bytes: usize = mine.iter().map(|k| k.bytes).sum();
        let room = self.kept.len() < KEPT_REQUESTS && held + bytes <= KEPT_BYTES && mine.len() < KEPT_REQUESTS / 2 && mine_bytes + bytes <= KEPT_BYTES / 2;
        if !room {
            return self.hosts.network.cancel(id);
        }
        let deadline = self.hosts.clock.now() + KEPT_MS;
        self.kept.insert(id, Kept { bytes, origin, deadline, fetch });
    }

    /// Cancels each kept fetch whose time is over (`KEPT_MS`).
    pub(crate) fn expire_kept(&mut self) {
        if self.kept.is_empty() {
            return;
        }
        let now = self.hosts.clock.now();
        let over: Vec<RequestId> = self.kept.iter().filter(|(_, k)| now >= k.deadline).map(|(id, _)| *id).collect();
        for id in over {
            self.kept.remove(&id);
            self.hosts.network.cancel(id);
        }
    }

    /// An event of a request in `kept`. The fetch goes on after a preflight and after a redirect; it leaves the
    /// list at its end.
    pub(crate) fn kept_event(&mut self, id: RequestId, event: NetworkEvent) {
        let Some(mut kept) = self.kept.remove(&id) else { return };
        let Some(fetch) = kept.fetch.as_mut() else {
            if !matches!(event, NetworkEvent::Done | NetworkEvent::Error(_)) {
                self.kept.insert(id, kept);
            }
            return;
        };
        match event {
            NetworkEvent::Response { status, headers, url } => {
                if fetch.preflight {
                    fetch.status = status;
                    fetch.response_headers = headers;
                    self.kept.insert(id, kept);
                    return;
                }
                match fetch.response(status, &headers, &url) {
                    Next::Wait => {
                        self.kept.insert(id, kept);
                    }
                    Next::Stop => self.hosts.network.cancel(id),
                    Next::Redirect(to) => {
                        self.hosts.network.cancel(id);
                        self.kept_step(kept, to);
                    }
                }
            }
            NetworkEvent::Data(_) => {
                self.kept.insert(id, kept);
            }
            NetworkEvent::Done if fetch.preflight => {
                if fetch.preflight_ok() {
                    fetch.preflight = false;
                    let url = fetch.url.clone();
                    self.kept_send(kept, url);
                }
            }
            NetworkEvent::Done | NetworkEvent::Error(_) => {}
        }
    }

    /// The fetch goes to a URL: `step` of `net.js` after a redirect. The response tainting, the credentials, and
    /// the preflight follow from the origin of the URL.
    fn kept_step(&mut self, mut kept: Kept, url: String) {
        let Some(fetch) = kept.fetch.as_mut() else { return };
        let ask = Ask { first: &fetch.first, redirects: fetch.redirects, ..Ask::new(Kind::Connect, &url) };
        let url = match crate::policy::check(&fetch.csp, &ask, |_| fetch.secure).result {
            Ok(changed) => changed.unwrap_or(url),
            Err(reason) => return self.log(LogLevel::Error, format!("The page did not follow the redirect of a keepalive request to {url}: {reason}.")),
        };
        let Ok(u) = Url::parse(&url, None) else { return };
        if fetch.same_origin(&u) && fetch.tainting == Tainting::Basic {
            // A basic response.
        } else if fetch.mode == Mode::SameOrigin {
            return;
        } else if fetch.mode == Mode::NoCors {
            fetch.tainting = Tainting::Opaque;
        } else {
            fetch.tainting = Tainting::Cors;
        }
        let cors = fetch.tainting == Tainting::Cors;
        let mut unsafe_names: Vec<String> = Vec::new();
        if cors {
            for (n, v) in &fetch.headers {
                let safe = http::isomorphic_encode(v).is_some_and(|b| http::is_cors_safelisted_request_header(n, &b));
                if !safe {
                    unsafe_names.push(n.to_ascii_lowercase());
                }
            }
            unsafe_names.sort();
            unsafe_names.dedup();
        }
        fetch.preflight = cors && !(http::is_cors_safelisted_method(&fetch.method) && unsafe_names.is_empty());
        fetch.unsafe_names = unsafe_names;
        self.kept_send(kept, url);
    }

    /// Starts the next exchange of a kept fetch: the preflight, or the request. The request has the headers that
    /// `$.netStart` adds.
    fn kept_send(&mut self, mut kept: Kept, url: String) {
        let Some(fetch) = kept.fetch.as_mut() else { return };
        let Ok(target) = Url::parse(&url, None) else { return };
        fetch.url = url.clone();
        fetch.status = 0;
        fetch.response_headers.clear();
        let cors = fetch.tainting == Tainting::Cors;
        let (method, mut headers, body, credentials) = if fetch.preflight {
            let mut list = vec![("Accept".to_string(), "*/*".to_string()), ("Access-Control-Request-Method".to_string(), fetch.method.clone())];
            if !fetch.unsafe_names.is_empty() {
                list.push(("Access-Control-Request-Headers".to_string(), fetch.unsafe_names.join(",")));
            }
            list.push(("Origin".to_string(), fetch.request_origin().to_string()));
            ("OPTIONS".to_string(), list, Vec::new(), false)
        } else {
            let mut list = fetch.headers.clone();
            if cors {
                list.push(("Origin".to_string(), fetch.request_origin().to_string()));
            } else if fetch.method != "GET" && fetch.method != "HEAD" {
                let downgrade = fetch.origin_url.starts_with("https:") && target.scheme() != "https";
                let origin = if fetch.mode != Mode::Cors && downgrade { "null" } else { fetch.request_origin() };
                list.push(("Origin".to_string(), origin.to_string()));
            }
            let credentials = fetch.include() || (fetch.credentials == Credentials::SameOrigin && fetch.tainting == Tainting::Basic);
            (fetch.method.clone(), list, fetch.body.clone(), credentials)
        };
        for (name, value) in self.common_headers("*/*") {
            if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                headers.push((name, value));
            }
        }
        if !fetch.referrer.is_empty() {
            if let Some(value) = referrer_with(&fetch.referrer, &target, fetch.policy) {
                headers.push(("Referer".to_string(), value));
            }
        }
        fetch.site = fetch.site.max(if fetch.origin == "null" { Relation::CrossSite } else { Relation::between(&fetch.origin_url, &target) });
        let mode = match fetch.mode {
            _ if fetch.preflight => "cors",
            Mode::SameOrigin => "same-origin",
            Mode::NoCors => "no-cors",
            Mode::Cors => "cors",
        };
        add_fetch_metadata(&mut headers, &target, fetch.site, mode, "empty", false);
        if credentials {
            let same = !fetch.third_party && Url::parse(&fetch.origin_url, None).is_ok_and(|d| same_site(&d, &target));
            let context = RequestContext { same_site: same, top_level_navigation: false, method: &method };
            let now = self.hosts.clock.unix_time();
            if let Some(cookie) = self.cookies.cookie_header(&target, &context, now) {
                headers.push(("Cookie".to_string(), cookie));
            }
        }
        let id = self.new_request_id();
        // The document went away: the request does not use the HTTP cache.
        self.hosts.network.start(id, Request { url, method, headers, body, kind: ResourceKind::Other }, crate::net::cache::CacheUse::bypass());
        self.kept.insert(id, kept);
    }
}
