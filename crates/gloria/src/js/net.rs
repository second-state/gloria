//! The functions of the network for scripts: one HTTP exchange through the `Network` interface, URLs, the encodings
//! of text, the encodings of form data, `blob:` URLs, and the cookies of the document.
//!
//! `net.js` makes the interfaces from these functions (`fetch`, `XMLHttpRequest`, `URL`, `Blob`, `FormData`, and the
//! others). The algorithm of the Fetch Standard (CORS, redirects, the filter of a response) is in `net.js`. This file
//! has no rules of its own: it moves bytes, and it calls `crate::net`.

use super::{arg, core, string, R};
use crate::budget::{much_memory, Charge};
use crate::dom::DomTree;
use crate::host::{NetworkEvent, Request, RequestId, ResourceKind};
use crate::navigate::{add_fetch_metadata, no_public_suffix, referrer_with, same_site, ReferrerPolicy};
use crate::csp::Kind;
use crate::net::cache::{CacheMode, CacheUse};
use crate::policy::Ask;
use crate::net::encoding::{self, Encoding, EncodingLookup};
use crate::net::form::{self, Entry, EntryValue};
use crate::net::http;
use crate::net::mime::MimeType;
use crate::net::url::{self, Url};
use crate::keepalive::{Credentials, KeptFetch, Mode, Redirect, Tainting};
use crate::page::{Core, DocOrigin};
use gloria_js::interp::ErrorType;
use gloria_js::{JsResult, ObjId, PropKey, Value, Vm};

/// A request of a script that waits for its events.
pub(crate) struct FetchLoad {
    /// The URL of the request, for the cookies of the response.
    url: String,
    /// The request has the cookies of the page, and the page stores the cookies of the response.
    credentials: bool,
    data: Vec<u8>,
    /// `Some(bytes)` for a `keepalive` request: the bytes of the body that it holds in the limit of the document
    /// (`KEEPALIVE_BYTES`). The request goes on when the document goes away (`Core::end_fetch`).
    pub(crate) keepalive: Option<usize>,
    /// The state of the fetch of a `keepalive` request, for the page when the document went away (`keepalive.rs`).
    pub(crate) fetch: Option<Box<KeptFetch>>,
    /// The bytes of the body of the request in the budget of the messages (`Hub::memory`). The host holds the
    /// body until it sent it, so the bytes go back with the first event of the request or when the request ends.
    body: Option<Charge>,
    /// The bytes of the body in `fetch` in the budget of the messages. They go back when the request ends or when
    /// the document goes away; then `KEPT_BYTES` limits the requests that go on (`Core::end_fetch`).
    _kept: Option<Charge>,
    /// A script asked for the next part of the body (`$.netPull`), and the page had none: the next bytes of
    /// the network go to the script at once.
    want: bool,
    /// A script reads the body in parts. `data` has only the bytes that the script did not take, and they are in
    /// the budget of the messages (`held`): the script decides how long they wait.
    parts: bool,
    held: Option<Charge>,
    /// The global scope of the request is foreign (`worker::foreign`), for the budget.
    foreign: bool,
    /// `Some` for the connection of an `EventSource`: its part of the connections of the page
    /// (`sockets::Sockets::connections`).
    stream: Option<Charge>,
    /// The request has the mode `no-cors`: `Cross-Origin-Resource-Policy` can forbid the response.
    no_cors: bool,
    /// The worker of this global scope whose script the request loads.
    worker: Option<u32>,
    /// The record of the fetch for the performance timeline (`Core::timings`). A preflight has none.
    timing: Option<u32>,
    /// `Some` for a CORS preflight whose response can add entries to the CORS-preflight cache.
    preflight: Option<Box<PreflightLoad>>,
}

/// A CORS preflight of a script, for the CORS-preflight cache (`crate::preflight`). Rust makes the key from `Core`
/// when the preflight starts: a response comes when another document can be the current one.
struct PreflightLoad {
    key: crate::preflight::Key,
    include: bool,
    /// The method and the CORS-unsafe header names (lower case) that the preflight asks for.
    method: String,
    names: Vec<String>,
    status: u16,
    headers: Vec<(String, String)>,
}

/// True if a request of a script is not complete. The connection of an `EventSource` does not count: it stays open.
pub(crate) fn fetching(fetches: &std::collections::HashMap<RequestId, FetchLoad>) -> bool {
    fetches.values().any(|l| l.stream.is_none())
}

/// The largest sum of the bodies of the `keepalive` requests of one document that are not complete (Fetch Standard,
/// "HTTP-network-or-cache fetch"; Beacon API). `sendBeacon` gives false and `fetch` fails above it.
pub(crate) const KEEPALIVE_BYTES: usize = 64 * 1024;

/// What a network event of a script request gives to the script.
pub(crate) enum FetchOut {
    Response { status: u16, headers: Vec<(String, String)>, url: String },
    /// A part of the body for a script that reads the body in parts.
    Data(Vec<u8>),
    Done(Vec<u8>),
    Error(String),
}

impl Core {
    /// Handles a network event of a request of a script. The result is the event for the script, if there is one.
    pub(crate) fn fetch_event(&mut self, id: RequestId, event: NetworkEvent) -> Option<FetchOut> {
        match event {
            NetworkEvent::Response { status, headers, url } => {
                let load = self.fetches.get_mut(&id)?;
                load.body = None;
                // The response of a preflight: the page needs it if the document goes away before the end.
                if let Some(fetch) = load.fetch.as_mut().filter(|f| f.preflight) {
                    fetch.status = status;
                    fetch.response_headers = headers.clone();
                }
                if let Some(p) = load.preflight.as_mut() {
                    p.status = status;
                    p.headers = headers.clone();
                }
                let url = if url.is_empty() { load.url.clone() } else { url };
                let (credentials, no_cors, worker, timing) = (load.credentials, load.no_cors, load.worker, load.timing);
                let (now, cache) = (self.script_clock(), self.hosts.network.cache_answer(id));
                if let Some(t) = self.timings.open(timing) {
                    t.response(status, &headers, &url, cache, now);
                }
                if credentials {
                    self.store_cookies(&url, &headers, false);
                }
                if no_cors && self.resource_policy_blocks(&headers, &url) {
                    self.fetches.remove(&id);
                    self.hosts.network.cancel(id);
                    return Some(FetchOut::Error("The Cross-Origin-Resource-Policy header of the response does not permit this document".to_string()));
                }
                // The policies of the response are the policies of the worker (`Page::start_worker`).
                let owner = self.doc_id;
                if let Some(rec) = worker.and_then(|w| self.workers.owned(w, owner)) {
                    rec.header_csp = Some(crate::csp::Policies::from_headers(&headers, &url));
                }
                Some(FetchOut::Response { status, headers, url })
            }
            NetworkEvent::Data(bytes) => {
                let load = self.fetches.get_mut(&id)?;
                load.body = None;
                if let Some(t) = self.timings.open(load.timing) {
                    t.data(bytes.len());
                }
                load.data.extend_from_slice(&bytes);
                if load.want {
                    load.want = false;
                    load.held = None;
                    return Some(FetchOut::Data(std::mem::take(&mut load.data)));
                }
                if load.parts {
                    // The bytes wait for the script. The host interface cannot stop the network, so a body
                    // that the script does not read fails when the budget has no room.
                    load.held = None;
                    load.held = Charge::take(&self.workers.memory, load.data.len(), load.foreign);
                    if load.held.is_none() {
                        self.fetches.remove(&id);
                        self.hosts.network.cancel(id);
                        return Some(FetchOut::Error("The page has no memory for the body of the response that the script did not read".to_string()));
                    }
                }
                None
            }
            NetworkEvent::Done => {
                let load = self.fetches.remove(&id)?;
                let now = self.script_clock();
                if let Some(t) = self.timings.open(load.timing) {
                    t.finish(now);
                }
                // Rust checks the response of a preflight itself before it adds entries to the cache.
                if let Some(p) = load.preflight {
                    if let Some(allowed) = crate::preflight::check(p.status, &p.headers, &p.key.origin, p.include, &p.method, &p.names) {
                        let now = self.hosts.clock.now();
                        self.preflights.store(&p.key, p.include, &allowed, now);
                    }
                }
                Some(FetchOut::Done(load.data))
            }
            NetworkEvent::Error(message) => {
                self.fetches.remove(&id)?;
                Some(FetchOut::Error(message))
            }
        }
    }

    /// The key of the CORS-preflight cache for a request of the current global scope to a URL. `origin` is the
    /// `Origin` header of the request. `None`: the page keeps no entry, because the origin is opaque or the request
    /// has another origin than its global scope (`null` after a redirect).
    fn preflight_key(&self, url: &str, origin: &str) -> Option<crate::preflight::Key> {
        let DocOrigin::Tuple(own) = &self.origin else { return None };
        (own == origin).then(|| crate::preflight::Key { partition: crate::net::cache::partition_of(&self.top_url), origin: own.clone(), url: url.to_string() })
    }

    /// The requests of scripts that are not complete.
    pub(crate) fn open_fetches(&self) -> Vec<RequestId> {
        self.fetches.keys().copied().collect()
    }

    /// Stops all requests of scripts. The document goes away. A `keepalive` request goes on (`end_fetch`).
    pub(crate) fn cancel_fetches(&mut self) {
        let fetches: Vec<(RequestId, FetchLoad)> = self.fetches.drain().collect();
        for (id, load) in fetches {
            self.end_fetch(id, load.keepalive, load.fetch);
        }
        self.blobs.clear();
        self.revoked_blobs.clear();
    }

    /// A number from the entropy of the host: for the boundary of a multipart body and for the name of a
    /// `blob:` URL. A page must not be able to predict the name of a `blob:` URL of another document.
    pub(crate) fn random(&mut self) -> u32 {
        let mut bytes = [0u8; 4];
        self.hosts.entropy.fill(&mut bytes);
        u32::from_le_bytes(bytes)
    }
}

// ---- Values ----

/// The bytes of an ArrayBuffer. Each other value gives no bytes: `net.js` gives only ArrayBuffer objects.
pub(crate) fn buffer_bytes(vm: &Vm, v: Value) -> Vec<u8> {
    vm.array_buffer_bytes(v).unwrap_or_default()
}

/// The number of bytes that `buffer_bytes` gives, without a copy.
pub(crate) fn buffer_len(vm: &Vm, v: Value) -> usize {
    vm.array_buffer_len(v).unwrap_or(0)
}

pub(crate) fn new_buffer(vm: &mut Vm, bytes: &[u8]) -> R {
    vm.new_array_buffer(bytes).map(Value::obj)
}

/// The elements of an array.
pub(crate) fn list(vm: &mut Vm, v: Value) -> JsResult<Vec<Value>> {
    let Some(o) = v.as_obj() else { return Ok(Vec::new()) };
    let key = vm.key("length");
    let length = vm.get(o, key, v)?;
    let length = vm.to_number(length)?;
    let length = if length.is_finite() && length > 0.0 { length.min(u32::MAX as f64) as u32 } else { 0 };
    // A script can change the lists of the bindings (it can replace `Array.prototype.map`). The task pays for
    // the length before the loop, so a false length ends the task at once and makes no large list.
    vm.tick(length as u64)?;
    (0..length).map(|i| vm.get(o, PropKey::Index(i), v)).collect()
}

/// An array of pairs of strings.
fn pairs(vm: &mut Vm, v: Value) -> JsResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for item in list(vm, v)? {
        let pair = list(vm, item)?;
        out.push((string(vm, arg(&pair, 0))?, string(vm, arg(&pair, 1))?));
    }
    Ok(out)
}

fn strings(vm: &mut Vm, items: &[&str]) -> Value {
    let values = items.iter().map(|s| vm.str(s)).collect();
    Value::obj(vm.new_array(values))
}

fn pair_values(vm: &mut Vm, items: &[(String, String)]) -> Value {
    let values = items.iter().map(|(n, v)| strings(vm, &[n, v])).collect();
    Value::obj(vm.new_array(values))
}

/// The values of an event for `hooks.netEvent` and for the result of `netSync`: the kind, then its data.
pub(crate) fn out_values(vm: &mut Vm, out: FetchOut) -> JsResult<Vec<Value>> {
    Ok(match out {
        FetchOut::Response { status, headers, url } => vec![vm.str("response"), Value::num(status as f64), pair_values(vm, &headers), vm.str(&url)],
        FetchOut::Data(bytes) => vec![vm.str("data"), new_buffer(vm, &bytes)?],
        FetchOut::Done(bytes) => vec![vm.str("done"), new_buffer(vm, &bytes)?],
        FetchOut::Error(message) => vec![vm.str("error"), vm.str(&message)],
    })
}

// ---- One HTTP exchange ----

/// The state of the fetch of a `keepalive` exchange (`fetching` of `net.js`): `[preflight, method, headers, body,
/// mode, credentials, redirect, tainting, taintedOrigin, redirects, unsafeNames]`. The method, the headers, and the
/// body are those of the request, also for its preflight. The page adds the document from `Core`. The body stays
/// empty: `net_start` copies it after its checks.
fn kept_fetch(vm: &mut Vm, parts: &[Value], url: &str) -> JsResult<KeptFetch> {
    let text = |vm: &mut Vm, i: usize| string(vm, arg(parts, i));
    let method = text(vm, 1)?;
    let headers = pairs(vm, arg(parts, 2))?;
    let mode = match text(vm, 4)?.as_str() {
        "same-origin" => Mode::SameOrigin,
        "no-cors" => Mode::NoCors,
        _ => Mode::Cors,
    };
    let credentials = match text(vm, 5)?.as_str() {
        "include" => Credentials::Include,
        "omit" => Credentials::Omit,
        _ => Credentials::SameOrigin,
    };
    let redirect = match text(vm, 6)?.as_str() {
        "error" => Redirect::Error,
        "manual" => Redirect::Manual,
        _ => Redirect::Follow,
    };
    let tainting = match text(vm, 7)?.as_str() {
        "cors" => Tainting::Cors,
        "opaque" => Tainting::Opaque,
        _ => Tainting::Basic,
    };
    let redirects = vm.to_number(arg(parts, 9))?;
    let mut unsafe_names = Vec::new();
    for name in list(vm, arg(parts, 10))? {
        unsafe_names.push(string(vm, name)?);
    }
    Ok(KeptFetch {
        preflight: vm.to_boolean(arg(parts, 0)),
        method,
        url: url.to_string(),
        headers,
        body: Vec::new(),
        mode,
        credentials,
        redirect,
        tainting,
        tainted_origin: vm.to_boolean(arg(parts, 8)),
        redirects: if redirects.is_finite() && redirects > 0.0 { redirects.min(100.0) as u32 } else { 0 },
        unsafe_names,
        referrer: String::new(),
        policy: ReferrerPolicy::default(),
        csp: Default::default(),
        secure: false,
        first: String::new(),
        site: Default::default(),
        origin: String::new(),
        origin_url: String::new(),
        third_party: false,
        status: 0,
        response_headers: Vec::new(),
    })
}

/// What the policies need to know about a request of a script. `dest`: see `net_start`.
fn script_ask<'a>(dest: &str, url: &'a str, first: &'a str, redirects: u32) -> Ask<'a> {
    let kind = match dest {
        "worker" => Kind::Worker,
        "script" => Kind::Script,
        _ => Kind::Connect,
    };
    Ask { first, redirects, ..Ask::new(kind, url) }
}

/// `$.netCheck(url, destination, first, redirects)`: asks the policies of the page about a request of a script
/// before the request, and before each redirect (`Core::admit`). `first` is the URL before the redirects. The result
/// is the URL that the script can request (it can have the scheme `https` now), or `null`.
fn net_check(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (url, dest, first) = (string(vm, arg(args, 0))?, string(vm, arg(args, 1))?, string(vm, arg(args, 2))?);
    let redirects = vm.to_number(arg(args, 3))? as u32;
    let pos = vm.current_pos();
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    Ok(match c.admit(&script_ask(&dest, &url, &first, redirects), pos) {
        Ok(None) => arg(args, 0),
        Ok(Some(changed)) => vm.str(&changed),
        Err(_) => Value::NULL,
    })
}

/// `$.netStart(method, url, headers, body, credentials, referrer, keepalive, fetch, more)`: starts a request and returns its id.
/// The result is -1 if a `keepalive` request does not fit in `KEEPALIVE_BYTES`, and -2 if the budget of the
/// messages has no room for the body: the page does not send the request. It is -3 if the policies of the page do
/// not permit the request (`$.netCheck`). The connection of an `EventSource` (the sixth item of `more` is true)
/// also gives -4 (the page has too many connections). Such a request never uses the HTTP cache.
/// The seventh item of `more` is the id of the worker whose script the request loads.
/// The ninth item of `more` is `preflight` or `preflight-include` for a CORS preflight: Rust checks its response and
/// adds what it permits to the CORS-preflight cache (`crate::preflight`).
/// `headers` is the list of the script. The page adds `Accept`, `Accept-Language`, and `User-Agent` if the list
/// does not have them, `Referer` (`referrer` is `client` for the URL of the document, a URL of the origin of the
/// document, or empty for none; `more` is `[policy, mode, destination, chain]`: the referrer policy of the
/// request, or empty for the policy of the document; the mode of the request; `worker` or `script` for such a
/// file; and the URLs of the requests before a redirect. Rust calculates the `Referer` header and the
/// `Sec-Fetch-*` headers with the URL and the policy of the document from `Core`; the fifth item of `more` is the cache mode), and
/// `Cookie` (if `credentials` is true). The script gets the events through `hooks.netEvent`.
fn net_start(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let method = string(vm, arg(args, 0))?;
    let target = string(vm, arg(args, 1))?;
    let mut headers = pairs(vm, arg(args, 2))?;
    let body_len = buffer_len(vm, arg(args, 3));
    let credentials = vm.to_boolean(arg(args, 4));
    let referrer = string(vm, arg(args, 5))?;
    // `fetch`: the state of the fetch of a `keepalive` exchange (`kept_fetch`), or null.
    // `keepalive`: false, true (the body of this request counts), or the body of the request that comes after
    // this CORS preflight. Rust counts the bytes itself.
    let keep = arg(args, 6);
    let keepalive = match keep.as_bool() {
        Some(false) => None,
        Some(true) => Some(body_len),
        None if keep.is_nullish() => None,
        None => Some(buffer_len(vm, keep)),
    };
    let parts = match keepalive {
        Some(_) if arg(args, 7).as_obj().is_some() => Some(list(vm, arg(args, 7))?),
        _ => None,
    };
    let mut fetch = match &parts {
        Some(parts) => Some(Box::new(kept_fetch(vm, parts, &target)?)),
        None => None,
    };
    // The page keeps a copy of the body for the fetch after the document went away. The copy counts in the limit
    // of the `keepalive` requests too: Rust does not trust that it has the size of `keep`.
    let kept_body = parts.as_deref().map_or(Value::UNDEFINED, |parts| arg(parts, 3));
    let kept_len = buffer_len(vm, kept_body);
    let keepalive = keepalive.map(|bytes| bytes.max(kept_len));
    // `net.js` makes these checks before the call. Rust makes them again: the host must not get a request line
    // or a header that a script built with a line break, and a document of the web must not read a local file.
    let headers_ok = headers.iter().all(|(n, v)| http::is_header_name(n) && !v.bytes().any(|b| matches!(b, 0 | b'\n' | b'\r')));
    if !http::is_method(&method) || http::is_forbidden_method(&method) || !headers_ok {
        return vm.type_err("The method or a header of the request is not valid");
    }
    let foreign = super::worker::foreign(vm);
    // The referrer policy: the policy of the request, or the policy of the document.
    let more = if arg(args, 8).as_obj().is_some() { list(vm, arg(args, 8))? } else { Vec::new() };
    let policy = string(vm, arg(&more, 0))?;
    let mode = match string(vm, arg(&more, 1))?.as_str() {
        "same-origin" => "same-origin",
        "no-cors" => "no-cors",
        _ => "cors",
    };
    let dest = match string(vm, arg(&more, 2))?.as_str() {
        "worker" => "worker",
        "script" => "script",
        _ => "empty",
    };
    let mut chain = Vec::new();
    if arg(&more, 3).as_obj().is_some() {
        for url in list(vm, arg(&more, 3))? {
            chain.push(string(vm, url)?);
        }
    }
    // The cache mode of the request. Rust reads the partition of the cache from `Core`.
    let cache_mode = CacheMode::from_token(&string(vm, arg(&more, 4))?);
    let event_source = vm.to_boolean(arg(&more, 5));
    let worker = arg(&more, 6).as_num().filter(|_| dest == "worker").map(|n| n as u32);
    let timing = arg(&more, 7).as_num().map(|n| n as u32).filter(|n| *n != 0);
    // The ninth item is `preflight` or `preflight-include` for a CORS preflight.
    let preflight_mark = string(vm, arg(&more, 8))?;
    let in_worker = core(vm).is_none_or(|c| c.worker_id != 0);
    let meta = if in_worker { None } else { crate::page::meta_policy(vm) };
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    let policy = ReferrerPolicy::from_token(&policy).or(meta).unwrap_or(c.referrer_policy);
    // A script names only a URL of its origin as the referrer. `net.js` makes this check; Rust makes it again.
    let own_referrer = |r: &str| match (Url::parse(r, None), Url::parse(c.origin_url(), None)) {
        (Ok(r), Ok(document)) => r.origin().same_origin(&document.origin()),
        _ => false,
    };
    let referrer = if referrer.is_empty() || own_referrer(&referrer) { referrer } else { "client".to_string() };
    let scheme_ok = match Url::parse(&target, None) {
        Ok(u) => matches!(u.scheme(), "http" | "https") || (u.scheme() == "file" && c.origin_url().starts_with("file:")),
        Err(_) => false,
    };
    if !scheme_ok {
        return vm.type_err("The page cannot load this URL");
    }
    // `$.netCheck` made this check and the report before.
    if !c.admits(&script_ask(dest, &target, chain.first().map_or(&target, |u| u), chain.len() as u32)) {
        return Ok(Value::int(-3));
    }
    let mut stream = None;
    if event_source {
        stream = c.sockets.connect(foreign);
        if stream.is_none() {
            return Ok(Value::int(-4));
        }
    }
    if let Some(bytes) = keepalive {
        let open: usize = c.fetches.values().filter_map(|l| l.keepalive).sum();
        if open + bytes > KEEPALIVE_BYTES {
            return Ok(Value::int(-1));
        }
    }
    // The body is a copy in Rust until the host sent it, and the copy for a `keepalive` fetch stays until the
    // request ends. A script can give one large Blob object as the body of many requests, so the page makes all
    // checks and counts the copies before it makes them. The result -2: no room.
    let held = c.workers.memory.clone();
    let take = |bytes: usize| if bytes == 0 { Some(None) } else { Charge::take(&held, bytes, foreign).map(Some) };
    let (Some(charge), Some(kept_charge)) = (take(body_len), take(kept_len)) else { return Ok(Value::int(-2)) };
    let body = buffer_bytes(vm, arg(args, 3));
    if let Some(fetch) = fetch.as_mut() {
        fetch.body = buffer_bytes(vm, kept_body);
    }
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    for (name, value) in c.common_headers("*/*") {
        if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            headers.push((name, value));
        }
    }
    if let Some(fetch) = fetch.as_mut() {
        // The document that starts the fetch, as `net.js` sees it (`documentParts`).
        fetch.origin_url = c.origin_url().to_string();
        fetch.origin = Url::parse(c.origin_url(), None).map(|u| u.origin().serialize()).unwrap_or_else(|_| "null".to_string());
        fetch.third_party = c.third_party;
        fetch.referrer = if referrer == "client" { c.origin_url().to_string() } else { referrer.clone() };
        fetch.policy = policy;
        fetch.csp = c.csp.clone();
        fetch.secure = c.is_secure();
        fetch.first = chain.first().unwrap_or(&target).clone();
        fetch.site = chain.iter().filter_map(|u| Url::parse(u, None).ok()).map(|u| c.site_of(&u)).max().unwrap_or_default();
    }
    if let Ok(parsed) = Url::parse(&target, None) {
        if !referrer.is_empty() {
            let from = if referrer == "client" { c.origin_url().to_string() } else { referrer };
            if let Some(value) = referrer_with(&from, &parsed, policy) {
                headers.push(("Referer".to_string(), value));
            }
        }
        if credentials {
            if let Some(cookie) = c.cookie_header_for(&parsed, &method) {
                headers.push(("Cookie".to_string(), cookie));
            }
        }
        // The largest value of the URLs on the way of the request.
        let site = chain.iter().filter_map(|u| Url::parse(u, None).ok()).map(|u| c.site_of(&u)).chain([c.site_of(&parsed)]).max().unwrap_or_default();
        add_fetch_metadata(&mut headers, &parsed, site, mode, dest, false);
    }
    let preflight = match preflight_mark.as_str() {
        "preflight" | "preflight-include" if method == "OPTIONS" => {
            let header = |name: &str| crate::keepalive::find_header(&headers, name).unwrap_or_default();
            c.preflight_key(&target, &header("origin")).map(|key| {
                let names = header("access-control-request-headers").split(',').filter(|n| !n.is_empty()).map(|n| n.to_ascii_lowercase()).collect();
                let method = header("access-control-request-method");
                Box::new(PreflightLoad { key, include: preflight_mark == "preflight-include", method, names, status: 0, headers: Vec::new() })
            })
        }
        _ => None,
    };
    let id = c.new_request_id();
    c.fetches.insert(id, FetchLoad { url: target.clone(), credentials, data: Vec::new(), keepalive, fetch, body: charge, _kept: kept_charge, want: false, parts: false, held: None, foreign, stream, no_cors: mode == "no-cors", worker, timing, preflight });
    let now = c.script_clock();
    if let Some(t) = c.timings.open(timing) {
        t.request(&target, !chain.is_empty(), now);
    }
    let how = if event_source { CacheUse { partition: None, mode: CacheMode::NoStore, foreign } } else { c.cache_use(cache_mode, foreign) };
    c.hosts.network.start(id, Request { url: target, method, headers, body, kind: ResourceKind::Other }, how);
    Ok(Value::num(id.0 as f64))
}

/// `$.preflightCached(url, origin, method, names, include)`: true if the CORS-preflight cache permits a CORS request
/// of the current global scope without a preflight. `origin` is the `Origin` header of the request, `names` are its
/// CORS-unsafe header names, and `include` is true for the credentials mode `include`. The key comes from `Core`.
fn preflight_cached(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (url, origin, method) = (string(vm, arg(args, 0))?, string(vm, arg(args, 1))?, string(vm, arg(args, 2))?);
    let mut names = Vec::new();
    for name in list(vm, arg(args, 3))? {
        names.push(string(vm, name)?);
    }
    let include = vm.to_boolean(arg(args, 4));
    let Some(c) = core(vm) else { return Ok(Value::FALSE) };
    let Some(key) = c.preflight_key(&url, &origin) else { return Ok(Value::FALSE) };
    let now = c.hosts.clock.now();
    Ok(Value::bool(c.preflights.covers(&key, include, &method, &names, now)))
}

/// `$.preflightClear(url, origin)`: removes the entries of the CORS-preflight cache for a URL after a network error of
/// a CORS request with a preflight (Fetch Standard, "clear cache entries"). It removes only entries of the key of the
/// current global scope.
fn preflight_clear(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (url, origin) = (string(vm, arg(args, 0))?, string(vm, arg(args, 1))?);
    if let Some(c) = core(vm) {
        if let Some(key) = c.preflight_key(&url, &origin) {
            c.preflights.clear(&key);
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.netPull(id)`: the bytes of the body of a response that the network sent and that the script did not take,
/// or `null` if there are none. After `null`, the next bytes come as the event `data`. After the first call, the
/// event `done` has only the bytes that the script did not take. The requests are the requests of the global
/// scope of the caller, so a script does not read the body of a request of another document.
fn net_pull(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = RequestId(vm.to_number(arg(args, 0))? as u32);
    let Some(load) = core(vm).and_then(|c| c.fetches.get_mut(&id)) else { return Ok(Value::NULL) };
    load.parts = true;
    if load.data.is_empty() {
        load.want = true;
        return Ok(Value::NULL);
    }
    load.held = None;
    let bytes = std::mem::take(&mut load.data);
    new_buffer(vm, &bytes)
}

fn net_cancel(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = RequestId(vm.to_number(arg(args, 0))? as u32);
    if let Some(c) = core(vm) {
        if c.fetches.remove(&id).is_some() {
            c.hosts.network.cancel(id);
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.netSync(…, limit)`: starts a request (the arguments of `$.netStart`) and waits for its end. The result is the
/// list of the events, or the number of `$.netStart` for a request that did not start. It is one native function: a
/// worker suspends between two calls, and the page gives the events of the request to the next task then.
fn net_sync(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let id = net_start(vm, this, &args[..args.len().min(9)])?;
    if id.as_num().is_some_and(|n| n > 0.0) { net_wait(vm, id, arg(args, 9)) } else { Ok(id) }
}

/// Waits for the end of a request, for a synchronous `XMLHttpRequest`. The function polls
/// the network until the request is complete or `limit` milliseconds passed (0: the limit of the settings).
/// The result is the list of the events. After the time limit the last event is `["timeout"]`.
///
/// The events of other requests stay in the page: `pump` handles them later.
fn net_wait(vm: &mut Vm, id: Value, limit: Value) -> R {
    let id = RequestId(vm.to_number(id)? as u32);
    let limit = vm.to_number(limit)?;
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    let mut timed_out = false;
    while let Some(c) = core(vm) {
        if !c.fetches.contains_key(&id) {
            break;
        }
        let limit = if limit > 0.0 { limit } else { c.settings.sync_request_limit_ms as f64 };
        match c.hosts.network.poll_fresh() {
            Some((got, event)) if got == id => {
                if let Some(event) = c.fetch_event(id, event) {
                    out.push(event);
                }
            }
            Some((got, event)) => c.hosts.network.keep(got, event),
            None if start.elapsed().as_secs_f64() * 1000.0 >= limit => {
                c.fetches.remove(&id);
                c.hosts.network.cancel(id);
                timed_out = true;
                break;
            }
            // The host reads its sockets in `poll`, or on another thread.
            None => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
    let mut events = Vec::new();
    for event in out {
        let values = out_values(vm, event)?;
        events.push(Value::obj(vm.new_array(values)));
    }
    if timed_out {
        events.push(strings(vm, &["timeout"]));
    }
    Ok(Value::obj(vm.new_array(events)))
}

// ---- URLs ----

fn url_parts(vm: &mut Vm, u: &Url) -> Value {
    let parts = [u.href(), u.protocol(), u.username().to_string(), u.password().to_string(), u.host(), u.hostname(), u.port(), u.pathname(), u.search(), u.hash(), u.origin().serialize()];
    let values = parts.iter().map(|p| vm.str(p)).collect();
    Value::obj(vm.new_array(values))
}

/// `$.urlParse(input, base)`: the parts of a URL, or `null`. The parts are `href`, `protocol`, `username`,
/// `password`, `host`, `hostname`, `port`, `pathname`, `search`, `hash`, and `origin`.
fn url_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let input = string(vm, arg(args, 0))?;
    let parsed = if arg(args, 1).is_undefined() {
        Url::parse(&input, None)
    } else {
        let base = string(vm, arg(args, 1))?;
        match Url::parse(&base, None) {
            Ok(base) => Url::parse(&input, Some(&base)),
            Err(e) => Err(e),
        }
    };
    Ok(match parsed {
        Ok(u) => url_parts(vm, &u),
        Err(_) => Value::NULL,
    })
}

/// `$.urlSet(href, part, value)`: the parts of a URL after the setter of one part.
fn url_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let href = string(vm, arg(args, 0))?;
    let part = string(vm, arg(args, 1))?;
    let value = string(vm, arg(args, 2))?;
    let Ok(mut u) = Url::parse(&href, None) else { return Ok(Value::NULL) };
    set_part(&mut u, &part, &value);
    Ok(url_parts(vm, &u))
}

/// The setter of one part of a URL.
fn set_part(u: &mut Url, part: &str, value: &str) {
    match part {
        "protocol" => u.set_protocol(value),
        "username" => u.set_username(value),
        "password" => u.set_password(value),
        "host" => u.set_host(value),
        "hostname" => u.set_hostname(value),
        "port" => u.set_port(value),
        "pathname" => u.set_pathname(value),
        "search" => u.set_search(value),
        "hash" => u.set_hash(value),
        _ => {}
    }
}

/// The URL of the `href` attribute of an `a` or `area` element, and the text of the attribute.
fn link_url(vm: &mut Vm, el: Value) -> gloria_js::JsResult<(Option<Url>, String)> {
    let el = super::this_el(vm, el)?;
    let Some(text) = vm.attr(el, "href").map(str::to_string) else { return Ok((None, String::new())) };
    let base = core(vm).and_then(|c| Url::parse(&c.base_url, None).ok());
    Ok((Url::parse(&text, base.as_ref()).ok(), text))
}

/// `$.linkPart(el, part)`: a part of the URL of a link (HTML, 4.6.3). Without a URL, the protocol is `:`, `href` is the
/// text of the attribute, and each other part is empty.
fn link_part(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let part = string(vm, arg(args, 1))?;
    let text = match link_url(vm, arg(args, 0))? {
        (None, text) => match part.as_str() {
            "protocol" => ":".to_string(),
            "href" => text,
            _ => String::new(),
        },
        (Some(u), _) => match part.as_str() {
            "href" => u.href(),
            "protocol" => u.protocol(),
            "username" => u.username().to_string(),
            "password" => u.password().to_string(),
            "host" => u.host(),
            "hostname" => u.hostname(),
            "port" => u.port(),
            "pathname" => u.pathname(),
            "search" => u.search(),
            "hash" => u.hash(),
            _ => u.origin().serialize(),
        },
    };
    Ok(vm.str(&text))
}

/// `$.setLinkPart(el, part, value)`: change a part of the URL of a link, and write the URL into the attribute. A link
/// without a URL does not change.
fn set_link_part(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    let (part, value) = (string(vm, arg(args, 1))?, string(vm, arg(args, 2))?);
    if let (Some(mut u), _) = link_url(vm, arg(args, 0))? {
        set_part(&mut u, &part, &value);
        super::node::set_attribute(vm, el, "href", &u.href())?;
    }
    Ok(Value::UNDEFINED)
}

/// `$.formDecode(text)`: the pairs of an `application/x-www-form-urlencoded` text.
fn form_decode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let list = url::parse_urlencoded(text.as_bytes());
    Ok(pair_values(vm, &list))
}

fn form_encode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let list = pairs(vm, arg(args, 0))?;
    Ok(vm.str(&url::serialize_urlencoded(&list)))
}

/// `$.dataUrl(url)`: the MIME type and the bytes of a `data:` URL, or `null`.
fn data_url(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let Some(data) = Url::parse(&text, None).ok().and_then(|u| http::process_data_url(&u)) else { return Ok(Value::NULL) };
    let mime = vm.str(&data.mime_type.serialize());
    let bytes = new_buffer(vm, &data.body)?;
    Ok(Value::obj(vm.new_array(vec![mime, bytes])))
}

/// `$.integrity(metadata, buffer)`: true if the bytes have a digest of the integrity metadata
/// (`crate::net::integrity`).
fn integrity(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let metadata = string(vm, arg(args, 0))?;
    let bytes = buffer_bytes(vm, arg(args, 1));
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    Ok(Value::bool(crate::net::integrity::matches(&metadata, &bytes)))
}

// ---- Text ----

fn utf8_encode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    new_buffer(vm, text.as_bytes())
}

/// The encoding of a label for `TextDecoder` (Encoding Standard, "get an encoding"). `replacement` has no
/// decoder for a script.
fn decoder_encoding(label: &str) -> Option<&'static encoding_rs::Encoding> {
    encoding_rs::Encoding::for_label(label.as_bytes()).filter(|e| *e != encoding_rs::REPLACEMENT)
}

/// `$.encodingName(label)`: the name of the encoding of a label in lower case, or `null` if `TextDecoder` has no
/// decoder for it.
fn encoding_name(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let label = string(vm, arg(args, 0))?;
    Ok(match decoder_encoding(&label) {
        Some(e) => vm.str(&e.name().to_ascii_lowercase()),
        None => Value::NULL,
    })
}

/// The state of a `TextDecoder`: a host object that only `net.js` holds. The decoder of `encoding_rs` keeps at
/// most the bytes of one character and the state of the byte order mark, so its size has a fixed limit.
struct TextState {
    encoding: &'static encoding_rs::Encoding,
    /// The decoder of the stream. `None` before the first bytes and after the end of a stream.
    decoder: Option<encoding_rs::Decoder>,
}

impl gloria_js::heap::HostObject for TextState {
    fn trace(&self, _: &mut gloria_js::heap::Tracer) {}
}

/// `$.textDecoder(label)`: the state of a new `TextDecoder`, or `null` for a label without a decoder.
fn text_decoder(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let label = string(vm, arg(args, 0))?;
    let Some(encoding) = decoder_encoding(&label) else { return Ok(Value::NULL) };
    let proto = vm.realm.object_proto;
    Ok(Value::obj(vm.new_host_object(proto, Box::new(TextState { encoding, decoder: None }))))
}

/// `$.textDecoderRun(state, buffer, stream, fatal, ignoreBOM)`: the text of the next bytes of a stream
/// (Encoding Standard, `TextDecoder.decode`). Without `stream`, the bytes are the last bytes, and the next call
/// starts a new stream. With `fatal`, bytes that are not valid give `null`, and the next call starts a new stream.
fn text_decoder_run(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let bytes = buffer_bytes(vm, arg(args, 1));
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    let (stream, fatal, keep_bom) = (vm.to_boolean(arg(args, 2)), vm.to_boolean(arg(args, 3)), vm.to_boolean(arg(args, 4)));
    let Some(encoding) = vm.host_data::<TextState>(arg(args, 0)).map(|s| s.encoding) else { return vm.type_err("Illegal invocation") };
    // One byte gives at most one UTF-16 code unit, and the decoder holds less than one character.
    vm.check_str_len(bytes.len() + 4)?;
    let state = vm.host_data_mut::<TextState>(arg(args, 0)).expect("the value is a state");
    let decoder = state.decoder.get_or_insert_with(|| if keep_bom { encoding.new_decoder_without_bom_handling() } else { encoding.new_decoder_with_bom_removal() });
    let mut text = String::new();
    let mut valid = true;
    if fatal {
        text.reserve(decoder.max_utf8_buffer_length_without_replacement(bytes.len()).unwrap_or(0));
        let (result, _) = decoder.decode_to_string_without_replacement(&bytes, &mut text, !stream);
        valid = result == encoding_rs::DecoderResult::InputEmpty;
    } else {
        text.reserve(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(0));
        let _ = decoder.decode_to_string(&bytes, &mut text, !stream);
    }
    if !stream || !valid {
        state.decoder = None;
    }
    Ok(if valid { vm.str(&text) } else { Value::NULL })
}

/// `$.decoderName(label)`: as `$.encodingName`, and also the encodings that have a data table. `$.textDecode`
/// decodes them.
fn decoder_name(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let label = string(vm, arg(args, 0))?;
    Ok(match encoding::encoding_for_label(&label) {
        Some(EncodingLookup::Supported(e)) => vm.str(&e.name().to_ascii_lowercase()),
        Some(EncodingLookup::NotSupported(name)) if encoding::decode_legacy(&[], name).is_some() => vm.str(&name.to_ascii_lowercase()),
        _ => Value::NULL,
    })
}

/// `$.textDecode(bytes, label, fatal, ignoreBOM)`: the text of bytes. With `fatal`, bytes that are not valid UTF-8
/// give `null`.
fn text_decode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let bytes = buffer_bytes(vm, arg(args, 0));
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    let label = string(vm, arg(args, 1))?;
    let (fatal, keep_bom) = (vm.to_boolean(arg(args, 2)), vm.to_boolean(arg(args, 3)));
    let found = match encoding::encoding_for_label(&label) {
        Some(EncodingLookup::Supported(e)) => e,
        Some(EncodingLookup::NotSupported(name)) => match encoding::decode_legacy(&bytes, name) {
            Some(text) => return Ok(vm.str(&text)),
            None => Encoding::Utf8,
        },
        None => Encoding::Utf8,
    };
    let bom: &[u8] = match found {
        Encoding::Utf8 => &[0xEF, 0xBB, 0xBF],
        Encoding::Utf16Be => &[0xFE, 0xFF],
        Encoding::Utf16Le => &[0xFF, 0xFE],
        Encoding::Windows1252 => &[],
    };
    let body = if !keep_bom && !bom.is_empty() && bytes.starts_with(bom) { &bytes[bom.len()..] } else { &bytes[..] };
    let text = if fatal && found == Encoding::Utf8 {
        match encoding::utf8_decode_without_bom_or_fail(body) {
            Some(text) => text,
            None => return Ok(Value::NULL),
        }
    } else {
        encoding::decode_without_bom_handling(body, found)
    };
    Ok(vm.str(&text))
}

// ---- The rules of HTTP ----

/// `$.http(what, a, b)`: the predicates of `crate::net::http`.
fn http_rule(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    if matches!(what.as_str(), "nullBody" | "redirect") {
        let status = vm.to_number(arg(args, 1))? as u16;
        return Ok(Value::bool(if what == "nullBody" { http::is_null_body_status(status) } else { http::is_redirect_status(status) }));
    }
    let a = string(vm, arg(args, 1))?;
    // A header value is a byte string: one character is one byte.
    let bytes = |s: &str| http::isomorphic_encode(s);
    Ok(match what.as_str() {
        // The method in its normal form, `null` for a text that is not a method, and `false` for a forbidden method.
        "method" => {
            if !http::is_method(&a) {
                Value::NULL
            } else if http::is_forbidden_method(&a) {
                Value::FALSE
            } else {
                vm.str(&http::normalize_method(&a))
            }
        }
        "safelistedMethod" => Value::bool(http::is_cors_safelisted_method(&a)),
        "headerName" => Value::bool(http::is_header_name(&a)),
        // The value without the white space at its two ends, or `null` for a text that is not a header value.
        "headerValue" => match bytes(&a) {
            Some(b) => {
                let normal = http::normalize_header_value(&b);
                if http::is_header_value(normal) {
                    vm.str(&http::isomorphic_decode(normal))
                } else {
                    Value::NULL
                }
            }
            None => Value::NULL,
        },
        "forbiddenRequest" => {
            let b = string(vm, arg(args, 2))?;
            Value::bool(http::is_forbidden_request_header(&a, &b))
        }
        "forbiddenResponse" => Value::bool(http::is_forbidden_response_header_name(&a)),
        "bodyHeader" => Value::bool(http::is_request_body_header_name(&a)),
        "safelistedRequest" => {
            let b = string(vm, arg(args, 2))?;
            Value::bool(bytes(&b).is_some_and(|b| http::is_cors_safelisted_request_header(&a, &b)))
        }
        // True if a script can read this response header of a CORS response. `b` is the list of the names
        // that the response exposes.
        "exposed" => {
            let exposed = pairs_or_strings(vm, arg(args, 2))?;
            let exposed: Vec<&str> = exposed.iter().map(String::as_str).collect();
            Value::bool(http::is_cors_safelisted_response_header_name(&a, &exposed))
        }
        "split" => {
            let parts = http::split_header_value(&a);
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            strings(vm, &parts)
        }
        _ => Value::UNDEFINED,
    })
}

fn pairs_or_strings(vm: &mut Vm, v: Value) -> JsResult<Vec<String>> {
    let mut out = Vec::new();
    for item in list(vm, v)? {
        out.push(string(vm, item)?);
    }
    Ok(out)
}

/// `$.mime(text)`: `[essence, charset, serialized, kind, boundary]` of a MIME type, or `null`. `kind` is `json`,
/// `html`, `xml`, `text`, or an empty string. `boundary` is the `boundary` parameter, or `null`.
fn mime(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let Some(m) = MimeType::parse(&text) else { return Ok(Value::NULL) };
    let kind = if m.is_json() {
        "json"
    } else if m.is_html() {
        "html"
    } else if m.is_xml() {
        "xml"
    } else if m.type_() == "text" {
        "text"
    } else {
        ""
    };
    let charset = match m.charset() {
        Some(c) => vm.str(c),
        None => Value::NULL,
    };
    let boundary = match m.parameter("boundary") {
        Some(b) => vm.str(b),
        None => Value::NULL,
    };
    let values = vec![vm.str(&m.essence()), charset, vm.str(&m.serialize()), vm.str(kind), boundary];
    Ok(Value::obj(vm.new_array(values)))
}

// ---- Form data ----

/// The entries of a script: `[name, text]` or `[name, fileName, type, bytes]`.
///
/// The bytes of the entries go into the heap: the body of `multipartEncode`, or the value of a form-associated
/// custom element. One File object or one string can be the value of many entries of a FormData, so the entries
/// can be much larger than the heap. The function checks the room of the heap before it copies each entry
/// (a `RangeError`).
pub(crate) fn entries_of(vm: &mut Vm, v: Value) -> JsResult<Vec<Entry>> {
    const NO_MEMORY: &str = "The page has no memory for the entries of the form data";
    let mut out = Vec::new();
    let mut size = 0usize;
    for item in list(vm, v)? {
        let parts = list(vm, item)?;
        let name = string(vm, arg(&parts, 0))?;
        if let (true, Some(buffer), Some(file)) = (parts.len() == 5, arg(&parts, 3).as_obj(), arg(&parts, 4).as_obj()) {
            // The submission of a form reads the bytes of a `File` object from the heap.
            let (file_name, content_type) = (string(vm, parts[1])?, string(vm, parts[2])?);
            size = size.saturating_add(name.len() + file_name.len() + content_type.len());
            vm.heap_room(size, NO_MEMORY)?;
            let file = form::FormFile { name: file_name, content_type, bytes: Vec::new(), selected: Some((file, buffer)) };
            out.push(Entry { name, value: EntryValue::File(file) });
        } else if parts.len() >= 4 {
            let (file_name, content_type) = (string(vm, parts[1])?, string(vm, parts[2])?);
            size = size.saturating_add(name.len() + file_name.len() + content_type.len()).saturating_add(buffer_len(vm, parts[3]));
            vm.heap_room(size, NO_MEMORY)?;
            out.push(Entry::file(&name, &file_name, &content_type, &buffer_bytes(vm, parts[3])));
        } else {
            let text = string(vm, arg(&parts, 1))?;
            size = size.saturating_add(name.len() + text.len());
            vm.heap_room(size, NO_MEMORY)?;
            out.push(Entry::text(&name, &text));
        }
    }
    Ok(out)
}

fn entry_values(vm: &mut Vm, entries: &[Entry]) -> R {
    let mut out = Vec::new();
    for entry in entries {
        let name = vm.str(&entry.name);
        let parts = match &entry.value {
            EntryValue::Text(text) => vec![name, vm.str(text)],
            // The script gets the `File` object of the control.
            EntryValue::File(form::FormFile { selected: Some((file, _)), .. }) => vec![name, Value::obj(*file)],
            EntryValue::File(file) => vec![name, vm.str(&file.name), vm.str(&file.content_type), new_buffer(vm, &file.bytes)?],
        };
        out.push(Value::obj(vm.new_array(parts)));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.multipartEncode(entries)`: `[boundary, bytes]` of a `multipart/form-data` body.
fn multipart_encode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let entries = entries_of(vm, arg(args, 0))?;
    let boundary = match core(vm) {
        Some(c) => form::generate_boundary(&mut || c.random()),
        None => form::generate_boundary(&mut || 0),
    };
    let bytes = form::encode_multipart(&entries, &boundary);
    let values = vec![vm.str(&boundary), new_buffer(vm, &bytes)?];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.setFiles(control, files)`: the selected files of a file control. A file is `[object, name, type, buffer]`.
fn set_files(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    let mut files = Vec::new();
    for item in list(vm, arg(args, 1))? {
        let parts = list(vm, item)?;
        let (name, content_type) = (string(vm, arg(&parts, 1))?, string(vm, arg(&parts, 2))?);
        files.push(crate::dom::ControlFile { object: arg(&parts, 0), name, content_type, buffer: arg(&parts, 3) });
    }
    crate::dom::set_files(vm, el, files);
    Ok(Value::UNDEFINED)
}

/// `$.files(control)`: the `File` objects of the selected files.
fn files(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    let list = crate::dom::files(vm, el).iter().map(|f| f.object).collect();
    Ok(Value::obj(vm.new_array(list)))
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let at = (from..=haystack.len() - needle.len()).find(|i| &haystack[*i..*i + needle.len()] == needle);
    // Each position compares at most the full needle.
    crate::work::items((at.unwrap_or(haystack.len()).saturating_sub(from) * needle.len()) as u64);
    at
}

/// The value of a parameter of a `Content-Disposition` header.
fn disposition_parameter(header: &str, name: &str) -> Option<String> {
    for part in header.split(';').skip(1) {
        let (key, value) = crate::ascii::trim_http_tab_space(part).split_once('=')?;
        if crate::ascii::trim_http_tab_space(key).eq_ignore_ascii_case(name) {
            let value = crate::ascii::trim_http_tab_space(value);
            let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
            // The escapes of `crate::net::form::escape_multipart_name`.
            return Some(value.replace("%0A", "\n").replace("%0D", "\r").replace("%22", "\""));
        }
    }
    None
}

/// Reads a `multipart/form-data` body (RFC 7578). The result is `None` for a body that has no end mark.
pub(crate) fn decode_multipart(body: &[u8], boundary: &str) -> Option<Vec<Entry>> {
    // RFC 2046, section 5.1.1: a boundary has 1 to 70 characters. The limit keeps the search linear.
    if boundary.is_empty() || boundary.len() > 70 {
        return None;
    }
    let mark = format!("--{boundary}").into_bytes();
    let mut entries = Vec::new();
    let mut at = find(body, &mark, 0)? + mark.len();
    loop {
        if body[at..].starts_with(b"--") {
            return Some(entries);
        }
        at += body[at..].iter().take_while(|b| **b == b' ' || **b == b'\t').count();
        at += if body[at..].starts_with(b"\r\n") { 2 } else { return None };
        let head_end = find(body, b"\r\n\r\n", at)?;
        let head = String::from_utf8_lossy(&body[at..head_end]).into_owned();
        let start = head_end + 4;
        let mut end_mark = b"\r\n".to_vec();
        end_mark.extend_from_slice(&mark);
        let end = find(body, &end_mark, start)?;
        let (mut name, mut file_name, mut content_type) = (None, None, String::new());
        for line in head.split("\r\n") {
            let Some((key, value)) = line.split_once(':') else { continue };
            if crate::ascii::trim_http_tab_space(key).eq_ignore_ascii_case("content-disposition") {
                name = disposition_parameter(value, "name");
                file_name = disposition_parameter(value, "filename");
            } else if crate::ascii::trim_http_tab_space(key).eq_ignore_ascii_case("content-type") {
                content_type = crate::ascii::trim_http_tab_space(value).to_string();
            }
        }
        let content = &body[start..end];
        match (name, file_name) {
            (Some(name), Some(file_name)) => entries.push(Entry::file(&name, &file_name, &content_type, content)),
            (Some(name), None) => entries.push(Entry::text(&name, &String::from_utf8_lossy(content))),
            (None, _) => return None,
        }
        at = end + end_mark.len();
    }
}

/// `$.multipartDecode(bytes, boundary)`: the entries of a `multipart/form-data` body, or `null`.
fn multipart_decode(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let body = buffer_bytes(vm, arg(args, 0));
    let boundary = string(vm, arg(args, 1))?;
    vm.tick(body.len() as u64 / super::BYTES_PER_STEP)?;
    match decode_multipart(&body, &boundary) {
        Some(entries) => entry_values(vm, &entries),
        None => Ok(Value::NULL),
    }
}

/// `$.formEntries(form, submitter, x, y)`: the entry list of a form, or null if the form constructs a list now (HTML
/// Standard, "constructing the entry list"). The form is in this state until `$.formEntriesDone(form)`.
fn form_entries(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let form = super::this_el(vm, arg(args, 0))?;
    let submitter = super::opt_node_arg(vm, arg(args, 1))?;
    let point = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 3))?);
    if constructing(vm, form) {
        return Ok(Value::NULL);
    }
    let entries = crate::forms::entry_list(vm, form, submitter, (point.0 as i32, point.1 as i32));
    let out = entry_values(vm, &entries)?;
    if let Some(c) = core(vm) {
        let task = c.task_number;
        c.constructing.retain(|(_, t)| *t == task);
        c.constructing.push((form, task));
    }
    Ok(out)
}

fn form_entries_done(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let form = super::this_el(vm, arg(args, 0))?;
    if let Some(c) = core(vm) {
        c.constructing.retain(|(f, _)| *f != form);
    }
    Ok(Value::UNDEFINED)
}

/// True if the event `formdata` of the form runs now. The state ends with its task: the page can stop a listener, and then
/// no code of the bindings runs after it.
pub(crate) fn constructing(vm: &mut Vm, form: crate::dom::NodeId) -> bool {
    core(vm).is_some_and(|c| c.constructing.contains(&(form, c.task_number)))
}

/// Constructs the entry list of a form that the page submits, with the event `formdata`. `None`: the form constructs a
/// list already. The buffers of the files are roots until the page made the request (`Page::submit_now`).
pub(crate) fn construct_entries(vm: &mut Vm, form: crate::dom::NodeId, submitter: Option<crate::dom::NodeId>, point: (i32, i32)) -> JsResult<Option<Vec<Entry>>> {
    let args = [form.value(), super::nv(submitter), Value::num(point.0 as f64), Value::num(point.1 as f64)];
    let list = super::hook(vm, "formEntries", &args)?;
    if list.as_obj().is_none() {
        return Ok(None);
    }
    let entries = entries_of(vm, list)?;
    let files = entries.iter().filter_map(|e| match &e.value {
        EntryValue::File(f) => f.selected.map(|(_, buffer)| buffer),
        EntryValue::Text(_) => None,
    });
    crate::dom::DomTree::document_data_mut(vm).form_files = files.collect();
    Ok(Some(entries))
}

// ---- Blob objects and `blob:` URLs ----

/// The text of the `RangeError` of a script that needs more memory for Blob objects and `blob:` URLs than the
/// page has (`Page::set_blob_limit`). An ArrayBuffer that the engine cannot make gives a `RangeError` also.
const NO_BLOB_MEMORY: &str = "The page has no memory for the Blob";

/// One `blob:` URL: a copy of the bytes of its Blob object.
pub(crate) struct BlobUrl {
    pub(crate) data: crate::download::FileData,
    pub(crate) content_type: String,
    /// Only a global scope with this origin reads the bytes and removes the URL.
    pub(crate) origin: DocOrigin,
    /// The identity of the document, or of the global scope of the worker, that made the URL. The URL goes away
    /// with it (`Core::release`).
    pub(crate) doc: u64,
}

impl BlobUrl {
    /// A copy of the bytes for a request, the type, and the part of the budget for the copy. `None`: the page has no
    /// memory for the copy.
    pub(crate) fn copy(&self, held: &std::rc::Rc<crate::budget::Budget>) -> Option<(Vec<u8>, String, Charge)> {
        let charge = Charge::take(held, self.data.bytes().len(), self.data.foreign())?;
        Some((self.data.bytes().to_vec(), self.content_type.clone(), charge))
    }
}

/// The host data of the object that a Blob object keeps: the part of the budget of the page for the bytes of
/// the Blob object. The part goes back when the collector frees the Blob object.
struct BlobHold {
    _charge: Charge,
}

impl gloria_js::HostObject for BlobHold {
    fn trace(&self, _: &mut gloria_js::Tracer) {}
}

/// Asks the collector to run when the Blob objects of the page hold much memory (`crate::budget::much_memory`).
pub(crate) fn collect_if_many_blobs(vm: &mut Vm, foreign: bool) {
    let Some(c) = core(vm) else { return };
    let held = c.blob_held.clone();
    let mut much = much_memory(held.get(), held.limit(), &mut c.blob_collect_over.0);
    much |= foreign && much_memory(held.foreign(), held.foreign_limit(), &mut c.blob_collect_over.1);
    if much {
        vm.request_gc();
    }
}

/// `$.blobHold(size)`: takes the bytes of a new Blob object from the budget of the page. The result is an
/// object that the Blob object keeps. A `RangeError`: the page has no memory for the bytes.
fn blob_hold(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let size = vm.to_number(arg(args, 0))?;
    let size = if size.is_finite() && size > 0.0 { size as usize } else { 0 };
    let foreign = super::worker::foreign(vm);
    let Some(held) = core(vm).map(|c| c.blob_held.clone()) else { return Ok(Value::NULL) };
    let Some(charge) = Charge::take(&held, size, foreign) else {
        // The bytes of the Blob objects that the script dropped come back with the next collection.
        vm.request_gc();
        return vm.throw(ErrorType::Range, NO_BLOB_MEMORY);
    };
    // No script gets the object, so its prototype has no effect.
    let proto = match this.as_obj() {
        Some(o) => o,
        None => vm.new_object(),
    };
    let hold = vm.new_host_object(proto, Box::new(BlobHold { _charge: charge }));
    collect_if_many_blobs(vm, foreign);
    Ok(Value::obj(hold))
}

/// `$.realmBlob(value)`: the parts of a Blob object of another realm of the heap for the structured clone, or
/// `null`. Each realm has its own `Blob` class, so the brand check of the bindings finds only the Blob objects of
/// its own realm. A script has the objects of another realm only if the two documents have the same origin; this
/// function also checks the origin, and it asks only a realm with bindings (`hooks.blobParts` of `net.js`).
fn realm_blob(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let Some(o) = v.as_obj() else { return Ok(Value::NULL) };
    let realm = vm.object_realm(o);
    if realm == vm.current_realm() {
        return Ok(Value::NULL);
    }
    let Some(origin) = core(vm).map(|c| c.origin.clone()) else { return Ok(Value::NULL) };
    let from = vm.enter_realm(realm);
    let state = crate::dom::state(vm);
    let ready = state.current == realm && state.js.is_some() && core(vm).is_some_and(|c| c.origin.same(&origin));
    let parts = if ready { super::hook(vm, "blobParts", &[v]) } else { Ok(Value::NULL) };
    vm.leave_realm(from);
    parts
}

/// `$.blob(what, ...)`: `create(bytes, type)` gives a new `blob:` URL, `revoke(url)` removes it, and `get(url)`
/// gives `[type, bytes]` or `null`.
fn blob(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    match what.as_str() {
        "create" => {
            let bytes = buffer_bytes(vm, arg(args, 1));
            let content_type = string(vm, arg(args, 2))?;
            let foreign = super::worker::foreign(vm);
            let Some(c) = core(vm) else { return Ok(Value::NULL) };
            let origin = Url::parse(c.origin_url(), None).map(|u| u.origin().serialize()).unwrap_or_else(|_| "null".to_string());
            let id: Vec<String> = (0..4).map(|_| format!("{:08x}", c.random())).collect();
            let target = format!("blob:{origin}/{}", id.join("-"));
            // The URL has a copy of the bytes. The text of the URL and of the type count also, so a script
            // cannot make URLs without an end.
            let Some(charge) = Charge::take(&c.blob_held, bytes.len() + target.len() + content_type.len(), foreign) else {
                return vm.throw(ErrorType::Range, NO_BLOB_MEMORY);
            };
            let url = BlobUrl { data: crate::download::FileData::new(bytes, Some(charge)), content_type, origin: c.origin.clone(), doc: c.doc_id };
            c.blobs.insert(target.clone(), url);
            Ok(vm.str(&target))
        }
        "revoke" => {
            let target = string(vm, arg(args, 1))?;
            if let Some(c) = core(vm) {
                if c.blobs.get(&target).is_some_and(|b| b.origin.same(&c.origin)) {
                    if let Some(blob) = c.blobs.remove(&target) {
                        c.keep_revoked(target, blob);
                    }
                }
            }
            Ok(Value::UNDEFINED)
        }
        "get" => {
            let target = string(vm, arg(args, 1))?;
            let target = target.split('#').next().unwrap_or("").to_string();
            // Only a document with the origin of the document that made the URL reads the bytes.
            let found = core(vm).and_then(|c| c.blobs.get(&target).filter(|b| b.origin.same(&c.origin)).map(|b| (b.data.bytes().to_vec(), b.content_type.clone())));
            let Some((bytes, content_type)) = found else { return Ok(Value::NULL) };
            let values = vec![vm.str(&content_type), new_buffer(vm, &bytes)?];
            Ok(Value::obj(vm.new_array(values)))
        }
        _ => Ok(Value::UNDEFINED),
    }
}

// ---- The document ----

/// `$.env()`: `[userAgent, acceptLanguage, online]`.
fn env(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let (agent, language, online) = core(vm).map(|c| (c.settings.user_agent.clone(), c.settings.accept_language.clone(), c.online)).unwrap_or_default();
    let values = vec![vm.str(&agent), vm.str(&language), Value::bool(online)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.cookie()`: the value of `document.cookie`. A document that is not an HTTP document has no cookies.
fn cookie(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let text = core(vm)
        .and_then(|c| {
            let target = c.document_cookie_url()?;
            let now = c.hosts.clock.unix_time();
            let same_site = !c.third_party;
            Some(c.cookies.document_cookie(&target, same_site, now))
        })
        .unwrap_or_default();
    Ok(vm.str(&text))
}

fn set_cookie(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let value = string(vm, arg(args, 0))?;
    let steps = core(vm).map_or(0, |c| c.cookie_steps());
    vm.tick(steps)?;
    if let Some(c) = core(vm) {
        if let Some(target) = c.document_cookie_url() {
            let now = c.hosts.clock.unix_time();
            let same_site = !c.third_party;
            c.cookies.set_document_cookie(&value, &target, same_site, now, &no_public_suffix);
            c.cookies_changed();
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.sameSite(a, b)`: true if two URLs are of the same site.
fn same_site_urls(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (a, b) = (string(vm, arg(args, 0))?, string(vm, arg(args, 1))?);
    let same = matches!((Url::parse(&a, None), Url::parse(&b, None)), (Ok(a), Ok(b)) if same_site(&a, &b));
    Ok(Value::bool(same))
}

/// `moduleResolve(specifier, referrer)`: the URL that the module loader of the document gives for a specifier
/// (`import.meta.resolve`). A specifier that does not resolve is a TypeError.
fn module_resolve(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (specifier, referrer) = (string(vm, arg(args, 0))?, string(vm, arg(args, 1))?);
    let result = match core(vm) {
        Some(c) => c.module_files.borrow_mut().resolve(c.doc_id, &referrer, &specifier),
        None => Err("the document is not active".to_string()),
    };
    match result {
        Ok(url) => Ok(vm.str(&url)),
        Err(reason) => vm.type_err(&format!("Cannot resolve the module specifier '{specifier}': {reason}")),
    }
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("netCheck", 4, net_check),
        ("netStart", 8, net_start),
        ("netCancel", 1, net_cancel),
        ("netPull", 1, net_pull),
        ("netSync", 10, net_sync),
        ("preflightCached", 5, preflight_cached),
        ("preflightClear", 2, preflight_clear),
        ("urlParse", 2, url_parse),
        ("urlSet", 3, url_set),
        ("urlPattern", 3, super::url_pattern::make),
        ("urlPatternExec", 3, super::url_pattern::exec),
        ("linkPart", 2, link_part),
        ("setLinkPart", 3, set_link_part),
        ("formDecode", 1, form_decode),
        ("formEncode", 1, form_encode),
        ("dataUrl", 1, data_url),
        ("utf8Encode", 1, utf8_encode),
        ("encodingName", 1, encoding_name),
        ("decoderName", 1, decoder_name),
        ("textDecoder", 1, text_decoder),
        ("textDecoderRun", 5, text_decoder_run),
        ("textDecode", 4, text_decode),
        ("integrity", 2, integrity),
        ("http", 3, http_rule),
        ("mime", 1, mime),
        ("multipartEncode", 1, multipart_encode),
        ("multipartDecode", 2, multipart_decode),
        ("formEntries", 4, form_entries),
        ("formEntriesDone", 1, form_entries_done),
        ("setFiles", 2, set_files),
        ("files", 1, files),
        ("blob", 3, blob),
        ("blobHold", 1, blob_hold),
        ("realmBlob", 1, realm_blob),
        ("env", 0, env),
        ("cookie", 0, cookie),
        ("setCookie", 1, set_cookie),
        ("sameSite", 2, same_site_urls),
        ("moduleResolve", 2, module_resolve),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}

#[cfg(test)]
mod tests {
    use super::list;
    use gloria_js::{Engine, EngineError};

    /// A list of the bindings with a false length of 4294967295 reaches a native function. The bindings are
    /// trusted code, so a script of a page cannot make such a list any more; the native function still does
    /// not trust the length. The task ends at the step budget, before the loop, and Rust makes no list.
    #[test]
    fn a_list_with_a_false_length_ends_at_the_step_budget() {
        let mut e = Engine::new();
        e.set_step_limit(1_000_000);
        let start = std::time::Instant::now();
        let vm = e.vm();
        let v = vm.eval_trusted_script("({ 0: 1, 1: 2, length: 4294967295 })", "").map_err(|_| "the script failed").unwrap();
        let steps = vm.steps;
        let result = list(vm, v);
        assert!(result.is_err());
        assert!(matches!(vm.fatal, Some(EngineError::StepLimit)), "the task did not end at the step budget");
        // The length is paid in one step count: no element was read.
        assert_eq!(vm.steps, steps + 4294967295);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        // A list with a true length gives its elements.
        let mut e = Engine::new();
        e.set_step_limit(1_000_000);
        let vm = e.vm();
        let v = vm.eval_trusted_script("[1, 2, 3]", "").map_err(|_| "the script failed").unwrap();
        assert_eq!(list(vm, v).map(|l| l.len()).map_err(|_| "the list failed"), Ok(3));
    }
}
