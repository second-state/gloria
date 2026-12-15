//! The HTTP cache (RFC 9111) and the cache modes of `fetch`. The network of the tests records each request, so a
//! test counts the requests that the cache did not answer.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::net::cache::HttpCache;

/// The origin of another site.
const B: &str = "http://b.test";
/// An origin that the two sites use.
const CDN: &str = "http://cdn.test";
/// The time of the clock of the tests at its start, and 1000 seconds before it.
const NOW: &str = "Thu, 01 Jan 2026 00:00:00 GMT";
const EARLIER: &str = "Wed, 31 Dec 2025 23:43:20 GMT";

fn settle(h: &mut Harness) {
    for _ in 0..4 {
        h.settle();
    }
}

/// A page at `url` with a cache.
fn page_at(cache: &HttpCache, url: &str) -> Harness {
    let mut h = empty();
    h.page.set_http_cache(Some(cache.clone()));
    h.net.respond("GET", url, ScriptedResponse::html("<!doctype html><p id=a>text</p>").header("Cache-Control", "no-store"));
    h.page.navigate(url);
    settle(&mut h);
    h.net.take_requests();
    h.page.take_events();
    h
}

fn page(cache: &HttpCache) -> Harness {
    page_at(cache, &format!("{ORIGIN}/"))
}

fn text(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/plain", body.as_bytes())
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

fn run(h: &mut Harness, body: &str) -> String {
    eval(h, &format!("globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = String(v); }}, (e) => {{ result = 'error ' + (e && e.name); }}); 0"));
    h.page.eval("result").unwrap()
}

/// The text of the response of `fetch(url, init)`.
fn get(h: &mut Harness, url: &str, init: &str) -> String {
    run(h, &format!("const r = await fetch('{url}', {{ {init} }}); return r.status + ' ' + await r.text();"))
}

/// The number of requests for a URL since the last call, and the headers of the last one.
fn sent(h: &Harness, url: &str) -> (usize, Vec<(String, String)>) {
    let all = h.net.take_requests();
    let mine: Vec<_> = all.into_iter().filter(|r| r.url == url).collect();
    (mine.len(), mine.last().map(|r| r.headers.clone()).unwrap_or_default())
}

fn count(h: &Harness, url: &str) -> usize {
    sent(h, url).0
}

fn value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn seconds(h: &Harness, s: f64) {
    h.clock.advance(s * 1000.0);
}

// ---- Freshness ----

#[test]
fn a_page_without_a_cache_sends_each_request() {
    let mut h = empty();
    let url = format!("{ORIGIN}/a");
    h.page.load_html("<p>x</p>", &format!("{ORIGIN}/"));
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=600"));
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 2);
}

#[test]
fn a_fresh_response_needs_no_request() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=60"));
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    h.net.respond("GET", &url, text("two").header("Cache-Control", "max-age=60"));
    seconds(&h, 59.0);
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 1);
    assert!(h.page.take_events().contains(&PageEvent::FromCache { url: url.clone(), validated: false }));
    // The response is stale after 60 seconds. It has no validator, so the next request is a usual request.
    seconds(&h, 2.0);
    assert_eq!(get(&mut h, "/a", ""), "200 two");
    let (n, headers) = sent(&h, &url);
    assert_eq!(n, 1);
    assert_eq!(value(&headers, "if-none-match"), None);
    // A fragment is not a part of the key. A query is.
    assert_eq!(get(&mut h, "/a#x", ""), "200 two");
    assert_eq!(count(&h, &url), 0);
    h.net.respond("GET", &format!("{url}?q"), text("query"));
    assert_eq!(get(&mut h, "/a?q", ""), "200 query");
}

#[test]
fn the_age_of_a_response_counts() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=60").header("Age", "50"));
    get(&mut h, "/a", "");
    seconds(&h, 5.0);
    assert_eq!(run(&mut h, "const r = await fetch('/a'); return r.headers.get('age');"), "55");
    seconds(&h, 6.0);
    get(&mut h, "/a", "");
    assert_eq!(count(&h, &url), 2);
    // The `Date` header: the response was 1000 seconds old when it came.
    let url = format!("{ORIGIN}/d");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=1030").header("Date", EARLIER));
    get(&mut h, "/d", "");
    seconds(&h, 5.0);
    get(&mut h, "/d", "");
    assert_eq!(count(&h, &url), 1);
    seconds(&h, 20.0);
    get(&mut h, "/d", "");
    assert_eq!(count(&h, &url), 1);
}

#[test]
fn expires_and_the_heuristic_of_last_modified() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let expires = format!("{ORIGIN}/e");
    h.net.respond("GET", &expires, text("e").header("Date", NOW).header("Expires", "Thu, 01 Jan 2026 00:01:00 GMT"));
    // One tenth of the 1000 seconds since the last change: 100 seconds.
    let modified = format!("{ORIGIN}/m");
    h.net.respond("GET", &modified, text("m").header("Date", NOW).header("Last-Modified", EARLIER));
    // `max-age` wins over `Expires`, and `s-maxage` is for a shared cache.
    let both = format!("{ORIGIN}/b");
    h.net.respond("GET", &both, text("b").header("Date", NOW).header("Expires", NOW).header("Cache-Control", "s-maxage=1, max-age=1000"));
    let none = format!("{ORIGIN}/n");
    h.net.respond("GET", &none, text("n"));
    for path in ["/e", "/m", "/b", "/n"] {
        get(&mut h, path, "");
    }
    h.net.take_requests();
    seconds(&h, 50.0);
    for path in ["/e", "/m", "/b", "/n"] {
        get(&mut h, path, "");
    }
    let all: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url).collect();
    assert_eq!(all, [none.clone()]);
    seconds(&h, 20.0);
    get(&mut h, "/e", "");
    get(&mut h, "/m", "");
    assert_eq!(count(&h, &expires), 1);
    seconds(&h, 40.0);
    get(&mut h, "/m", "");
    get(&mut h, "/b", "");
    let (n, headers) = sent(&h, &modified);
    assert_eq!(n, 1);
    assert_eq!(value(&headers, "if-modified-since").as_deref(), Some(EARLIER));
}

#[test]
fn no_store_and_no_cache_of_a_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/s");
    h.net.respond("GET", &url, text("s").header("Cache-Control", "no-store, max-age=600"));
    get(&mut h, "/s", "");
    get(&mut h, "/s", "");
    assert_eq!(count(&h, &url), 2);
    assert_eq!(cache.memory().entries, 0);
    // `no-cache`: the cache stores the response and validates it for each use.
    let url = format!("{ORIGIN}/c");
    h.net.respond("GET", &url, text("c").header("Cache-Control", "no-cache, max-age=600").header("ETag", "\"v1\""));
    get(&mut h, "/c", "");
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b""));
    assert_eq!(get(&mut h, "/c", ""), "200 c");
    let (n, headers) = sent(&h, &url);
    assert_eq!(n, 2);
    assert_eq!(value(&headers, "if-none-match").as_deref(), Some("\"v1\""));
    // `private` and `public` do not stop a private cache.
    let url = format!("{ORIGIN}/p");
    h.net.respond("GET", &url, text("p").header("Cache-Control", "private, max-age=600"));
    get(&mut h, "/p", "");
    get(&mut h, "/p", "");
    assert_eq!(count(&h, &url), 1);
}

// ---- Validation ----

#[test]
fn a_304_response_updates_the_stored_headers() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=10").header("ETag", "\"v1\"").header("X-Old", "1"));
    get(&mut h, "/a", "");
    seconds(&h, 11.0);
    h.net.respond("GET", &url, ScriptedResponse::new(304, "text/html", b"").header("Cache-Control", "max-age=100").header("ETag", "\"v2\"").header("X-New", "2").header("Set-Cookie", "from304=1"));
    assert_eq!(run(&mut h, "const r = await fetch('/a'); return [r.status, await r.text(), r.headers.get('x-old'), r.headers.get('x-new'), r.headers.get('content-type')];"), "200,one,1,2,text/plain");
    let (n, headers) = sent(&h, &url);
    assert_eq!(n, 2);
    assert_eq!(value(&headers, "if-none-match").as_deref(), Some("\"v1\""));
    assert_eq!(value(&headers, "referer"), Some(format!("{ORIGIN}/")), "the conditional request has the headers of each request");
    assert!(h.page.take_events().contains(&PageEvent::FromCache { url: url.clone(), validated: true }));
    assert!(eval(&mut h, "document.cookie").contains("from304=1"));
    // The response is fresh for 100 seconds now.
    seconds(&h, 90.0);
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 0);
    // A full response to the conditional request takes the place of the stored response.
    seconds(&h, 20.0);
    h.net.respond("GET", &url, text("three").header("Cache-Control", "max-age=100").header("ETag", "\"v3\""));
    assert_eq!(get(&mut h, "/a", ""), "200 three");
    assert_eq!(value(&sent(&h, &url).1, "if-none-match").as_deref(), Some("\"v2\""));
    assert_eq!(get(&mut h, "/a", ""), "200 three");
    assert_eq!(count(&h, &url), 0);
}

#[test]
fn a_conditional_request_has_the_fetch_metadata_headers() {
    let cache = HttpCache::new();
    let mut h = page_at(&cache, "https://secure.test/");
    let url = "https://secure.test/a";
    h.net.respond("GET", url, text("one").header("Cache-Control", "max-age=1").header("ETag", "\"v1\""));
    get(&mut h, "/a", "");
    seconds(&h, 5.0);
    h.net.respond("GET", url, ScriptedResponse::new(304, "", b""));
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    let (n, headers) = sent(&h, url);
    let of = |name: &str| value(&headers, name).unwrap_or_default();
    assert_eq!((n, of("if-none-match").as_str(), of("sec-fetch-site").as_str(), of("sec-fetch-mode").as_str(), of("sec-fetch-dest").as_str()), (2, "\"v1\"", "same-origin", "cors", "empty"));
}

#[test]
fn the_cache_does_not_give_set_cookie_again() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=600").header("Set-Cookie", "session=1"));
    get(&mut h, "/a", "");
    assert!(eval(&mut h, "document.cookie").contains("session=1"));
    eval(&mut h, "document.cookie = 'session=; Max-Age=0'; 0");
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 1);
    assert_eq!(eval(&mut h, "document.cookie"), "");
}

#[test]
fn vary_selects_the_request_headers_that_must_be_equal() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/v");
    h.net.respond("GET", &url, text("a").header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
    get(&mut h, "/v", "headers: { 'X-Kind': 'a' }");
    assert_eq!(get(&mut h, "/v", "headers: { 'X-Kind': 'a', 'X-Other': '1' }"), "200 a");
    assert_eq!(count(&h, &url), 1);
    h.net.respond("GET", &url, text("b").header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
    assert_eq!(get(&mut h, "/v", "headers: { 'X-Kind': 'b' }"), "200 b");
    assert_eq!(get(&mut h, "/v", ""), "200 b");
    assert_eq!(count(&h, &url), 2);
    // `Vary: *`: no request gets the stored response.
    let url = format!("{ORIGIN}/star");
    h.net.respond("GET", &url, text("s").header("Cache-Control", "max-age=600").header("Vary", "*"));
    get(&mut h, "/star", "");
    get(&mut h, "/star", "");
    assert_eq!(count(&h, &url), 2);
}

fn kind(h: &mut Harness, path: &str, value: &str) -> String {
    get(h, path, &format!("headers: {{ 'X-Kind': '{value}' }}"))
}

#[test]
fn the_cache_keeps_one_response_for_each_value_of_a_vary_header() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/v");
    for value in ["a", "b"] {
        h.net.respond("GET", &url, text(value).header("Cache-Control", "max-age=10").header("Vary", "X-Kind").header("ETag", &format!("\"{value}\"")));
        assert_eq!(kind(&mut h, "/v", value), format!("200 {value}"));
    }
    assert_eq!(count(&h, &url), 2);
    assert_eq!(cache.memory().entries, 2);
    assert_eq!(kind(&mut h, "/v", "a"), "200 a");
    assert_eq!(kind(&mut h, "/v", "b"), "200 b");
    assert_eq!(count(&h, &url), 0);
    // A 304 response is for the stored response that the request selected. The other one does not change.
    seconds(&h, 11.0);
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b"").header("Cache-Control", "max-age=100"));
    assert_eq!(kind(&mut h, "/v", "a"), "200 a");
    assert_eq!(value(&sent(&h, &url).1, "if-none-match").as_deref(), Some("\"a\""));
    seconds(&h, 50.0);
    assert_eq!(kind(&mut h, "/v", "a"), "200 a");
    assert_eq!(count(&h, &url), 0);
    h.net.respond("GET", &url, text("b2").header("Cache-Control", "max-age=100").header("Vary", "X-Kind"));
    assert_eq!(kind(&mut h, "/v", "b"), "200 b2");
    assert_eq!(value(&sent(&h, &url).1, "if-none-match").as_deref(), Some("\"b\""));
    assert_eq!(kind(&mut h, "/v", "a"), "200 a");
    assert_eq!(kind(&mut h, "/v", "b"), "200 b2");
    assert_eq!((count(&h, &url), cache.memory().entries), (0, 2));
    // A response without `Vary` is the response for each request, so the others go away.
    h.net.respond("GET", &url, text("all").header("Cache-Control", "max-age=100"));
    assert_eq!(kind(&mut h, "/v", "c"), "200 all");
    assert_eq!(kind(&mut h, "/v", "a"), "200 all");
    assert_eq!((count(&h, &url), cache.memory().entries), (1, 1));
    // An unsafe request removes each stored response for the URL.
    let url = format!("{ORIGIN}/w");
    for value in ["a", "b"] {
        h.net.respond("GET", &url, text(value).header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
        kind(&mut h, "/w", value);
    }
    h.net.respond("POST", &url, text("ok"));
    get(&mut h, "/w", "method: 'POST', body: 'x'");
    assert_eq!(cache.memory().entries, 1);
}

#[test]
fn attack_a_script_cannot_fill_the_cache_with_the_variants_of_one_url() {
    let cache = HttpCache::with_limit(8000);
    let mut h = page(&cache);
    h.net.respond("GET", &format!("{ORIGIN}/keep"), text("keep").header("Cache-Control", "max-age=600"));
    get(&mut h, "/keep", "");
    let url = format!("{ORIGIN}/v");
    h.net.respond("GET", &url, text("x").header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
    assert_eq!(run(&mut h, "for (let i = 0; i < 40; i++) await (await fetch('/v', { headers: { 'X-Kind': 'k' + i } })).text(); return 'done';"), "done");
    let memory = cache.memory();
    assert!(memory.entries <= 9 && memory.bytes <= 8000, "{memory:?}");
    h.net.take_requests();
    // The last values are there, and the first values went away.
    assert_eq!(kind(&mut h, "/v", "k39"), "200 x");
    assert_eq!(count(&h, &url), 0);
    kind(&mut h, "/v", "k0");
    assert_eq!(count(&h, &url), 1);
    // The variants with a large body obey the byte limit too.
    let url = format!("{ORIGIN}/big");
    h.net.respond("GET", &url, text(&"x".repeat(1500)).header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
    run(&mut h, "for (let i = 0; i < 8; i++) await (await fetch('/big', { headers: { 'X-Kind': 'k' + i } })).text(); return 'done';");
    let memory = cache.memory();
    assert!(memory.bytes <= 8000, "{memory:?}");
}

#[test]
fn attack_the_variants_of_a_foreign_document_stay_in_its_half() {
    let cache = HttpCache::with_limit(8000);
    let mut h = page(&cache);
    let body = "x".repeat(1500);
    for name in ["a", "b"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), text(&body).header("Cache-Control", "max-age=600"));
        get(&mut h, &format!("/{name}"), "");
    }
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html("<!doctype html><p>frame</p>").header("Cache-Control", "no-store"));
    h.net.respond("GET", &format!("{B}/v"), text(&body).header("Cache-Control", "max-age=600").header("Vary", "X-Kind"));
    eval(&mut h, &format!("const f = document.createElement('iframe'); f.src = '{B}/frame'; document.body.append(f); 0"));
    h.page.eval_in_frame(0, "globalThis.result = 'pending'; (async () => { for (let i = 0; i < 6; i++) await (await fetch('/v', { headers: { 'X-Kind': 'k' + i } })).text(); })().then(() => { result = 'done'; }, (e) => { result = String(e); }); 0").unwrap();
    for _ in 0..8 {
        settle(&mut h);
    }
    assert_eq!(h.page.eval_in_frame(0, "result").unwrap(), "done");
    let memory = cache.memory();
    assert!(memory.foreign_bytes > 1500 && memory.foreign_bytes <= 4000, "{memory:?}");
    h.net.take_requests();
    get(&mut h, "/a", "");
    get(&mut h, "/b", "");
    assert_eq!(paths(&h), Vec::<String>::new());
}

// ---- What the cache does not store ----

#[test]
fn authorization_partial_content_and_ranges() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/auth");
    h.net.respond("GET", &url, text("secret").header("Cache-Control", "max-age=600"));
    get(&mut h, "/auth", "headers: { Authorization: 'Basic eDp5' }");
    get(&mut h, "/auth", "headers: { Authorization: 'Basic eDp5' }");
    assert_eq!(count(&h, &url), 2);
    h.net.respond("GET", &url, text("secret").header("Cache-Control", "public, max-age=600"));
    get(&mut h, "/auth", "headers: { Authorization: 'Basic eDp5' }");
    get(&mut h, "/auth", "headers: { Authorization: 'Basic eDp5' }");
    assert_eq!(count(&h, &url), 1);
    let url = format!("{ORIGIN}/part");
    h.net.respond("GET", &url, ScriptedResponse::new(206, "text/plain", b"par").header("Cache-Control", "max-age=600").header("Content-Range", "bytes 0-2/9"));
    get(&mut h, "/part", "");
    get(&mut h, "/part", "");
    assert_eq!(count(&h, &url), 2);
    // A host that follows a redirect gives the response of another URL: the cache does not store it.
    let url = format!("{ORIGIN}/moved");
    h.net.respond("GET", &url, text("there").header("Cache-Control", "max-age=600").at(&format!("{ORIGIN}/there")));
    get(&mut h, "/moved", "");
    get(&mut h, "/moved", "");
    assert_eq!(count(&h, &url), 2);
    // A conditional request of a script is not a request for the cache.
    let url = format!("{ORIGIN}/own");
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b""));
    assert_eq!(run(&mut h, "const r = await fetch('/own', { headers: { 'If-None-Match': '\"x\"' } }); return r.status;"), "304");
}

fn range(h: &mut Harness, path: &str, range: &str) -> String {
    run(h, &format!("const r = await fetch('{path}', {{ headers: {{ Range: '{range}' }} }}); return [r.status, r.headers.get('content-range'), r.headers.get('content-length'), await r.text()];"))
}

#[test]
fn a_range_request_gets_a_part_of_a_full_stored_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/full");
    h.net.respond("GET", &url, text("full body").header("Cache-Control", "max-age=600").header("Content-Length", "9"));
    get(&mut h, "/full", "");
    assert_eq!(range(&mut h, "/full", "bytes=0-3"), "206,bytes 0-3/9,4,full");
    assert_eq!(range(&mut h, "/full", "bytes=5-"), "206,bytes 5-8/9,4,body");
    assert_eq!(range(&mut h, "/full", "bytes=-4"), "206,bytes 5-8/9,4,body");
    assert_eq!(range(&mut h, "/full", "Bytes = 2-100".replace(' ', "").as_str()), "206,bytes 2-8/9,7,ll body");
    assert_eq!(range(&mut h, "/full", "bytes=-100"), "206,bytes 0-8/9,9,full body");
    assert_eq!(count(&h, &url), 1);
    assert!(h.page.take_events().contains(&PageEvent::FromCache { url: url.clone(), validated: false }));
    // The cache does not answer these ranges: the server gets the request, and the cache stores nothing.
    h.net.respond("GET", &url, ScriptedResponse::new(206, "text/plain", b"net").header("Cache-Control", "max-age=600").header("Content-Range", "bytes 0-2/9"));
    for value in ["bytes=0-1,4-5", "bytes=9-", "bytes=4-2", "bytes=-0", "lines=0-2", "bytes=a-b", "bytes=-", "bytes=1-2-3"] {
        assert_eq!(range(&mut h, "/full", value), "206,bytes 0-2/9,,net", "{value}");
        assert_eq!(count(&h, &url), 1, "{value}");
    }
    // A request with `If-Range` is a conditional request of the script.
    run(&mut h, "const r = await fetch('/full', { headers: { Range: 'bytes=0-3', 'If-Range': '\"x\"' } }); return r.status;");
    assert_eq!(count(&h, &url), 1);
    // A `HEAD` request with a range, and the cache modes that need the server.
    run(&mut h, "const r = await fetch('/full', { method: 'HEAD', headers: { Range: 'bytes=0-3' } }); return r.status;");
    run(&mut h, "const r = await fetch('/full', { cache: 'no-cache', headers: { Range: 'bytes=0-3' } }); return r.status;");
    run(&mut h, "const r = await fetch('/full', { cache: 'reload', headers: { Range: 'bytes=0-3' } }); return r.status;");
    assert_eq!(h.net.take_requests().len(), 3);
    // The full response is there after all of that.
    assert_eq!(get(&mut h, "/full", ""), "200 full body");
    assert_eq!(count(&h, &url), 0);
    // A stale response gives no part: the server gets the request with the range.
    seconds(&h, 601.0);
    assert_eq!(range(&mut h, "/full", "bytes=0-3"), "206,bytes 0-2/9,,net");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "range").as_deref()), (1, Some("bytes=0-3")));
}

#[test]
fn attack_a_206_response_is_not_a_full_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let part = || ScriptedResponse::new(206, "text/plain", b"par").header("Cache-Control", "max-age=600").header("Content-Range", "bytes 0-2/9").header("ETag", "\"v1\"");
    // The answer to a request with a range does not become the answer to a request without one.
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, part());
    assert_eq!(range(&mut h, "/a", "bytes=0-2"), "206,bytes 0-2/9,,par");
    assert_eq!(cache.memory().entries, 0);
    h.net.respond("GET", &url, text("the whole").header("Cache-Control", "max-age=10").header("ETag", "\"v1\""));
    assert_eq!(get(&mut h, "/a", ""), "200 the whole");
    assert_eq!(count(&h, &url), 2);
    // A server that answers 206 to a request without a range does not remove the stored full response, and
    // the 206 response is not stored. The page gets what the server sent.
    h.net.respond("GET", &url, part());
    assert_eq!(get(&mut h, "/a", "cache: 'reload'"), "206 par");
    assert_eq!(get(&mut h, "/a", ""), "200 the whole");
    assert_eq!(count(&h, &url), 1);
    // The same for the answer to a validation.
    seconds(&h, 11.0);
    assert_eq!(get(&mut h, "/a", ""), "206 par");
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b"").header("Cache-Control", "max-age=600"));
    assert_eq!(get(&mut h, "/a", ""), "200 the whole");
    assert_eq!(cache.memory().entries, 1);
    // A 304 response cannot make a part from the full response: `Content-Range` and the status stay.
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b"").header("Content-Range", "bytes 0-2/9").header("Cache-Control", "max-age=600"));
    assert_eq!(run(&mut h, "const r = await fetch('/a', { cache: 'no-cache' }); return [r.status, r.headers.get('content-range'), await r.text()];"), "200,,the whole");
}

#[test]
fn attack_a_range_request_cannot_read_the_stored_response_of_another_site() {
    let cache = HttpCache::new();
    let url = format!("{CDN}/lib");
    let mut a = page(&cache);
    a.net.respond("GET", &url, text("library").header("Cache-Control", "max-age=600").header("Access-Control-Allow-Origin", "*"));
    get(&mut a, &url, "");
    assert_eq!(count(&a, &url), 1);
    let mut b = page_at(&cache, &format!("{B}/"));
    b.net.respond("GET", &url, ScriptedResponse::new(206, "text/plain", b"net").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Headers", "range"));
    b.net.respond("OPTIONS", &url, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Headers", "range"));
    assert_eq!(run(&mut b, &format!("const r = await fetch('{url}', {{ headers: {{ Range: 'bytes=0-2' }} }}); return await r.text();")), "net");
    assert_eq!(b.net.take_requests().iter().filter(|r| r.url == url && r.method == "GET").count(), 1);
}

#[test]
fn a_stored_redirect_needs_no_request() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let from = format!("{ORIGIN}/old");
    let to = format!("{ORIGIN}/new");
    h.net.respond("GET", &from, ScriptedResponse::redirect(301, "/new").header("Cache-Control", "max-age=600"));
    h.net.respond("GET", &to, text("new"));
    assert_eq!(get(&mut h, "/old", ""), "200 new");
    assert_eq!(run(&mut h, "const r = await fetch('/old'); return [r.url, r.redirected, await r.text()];"), format!("{to},true,new"));
    let all: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url).collect();
    assert_eq!(all, [from, to.clone(), to]);
}

#[test]
fn an_unsafe_method_removes_the_stored_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/item");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=600"));
    get(&mut h, "/item", "");
    // A request that failed at the server changes nothing.
    h.net.respond("POST", &url, ScriptedResponse::new(500, "text/plain", b"no"));
    get(&mut h, "/item", "method: 'POST', body: 'x'");
    get(&mut h, "/item", "");
    assert_eq!(count(&h, &url), 2);
    h.net.respond("POST", &url, ScriptedResponse::new(200, "text/plain", b"ok"));
    h.net.respond("GET", &url, text("two").header("Cache-Control", "max-age=600"));
    assert_eq!(get(&mut h, "/item", "method: 'POST', body: 'x'"), "200 ok");
    assert_eq!(get(&mut h, "/item", ""), "200 two");
    assert_eq!(count(&h, &url), 2);
    // The response names another URL of the origin in `Location`.
    let other = format!("{ORIGIN}/list");
    h.net.respond("GET", &other, text("list").header("Cache-Control", "max-age=600"));
    get(&mut h, "/list", "");
    h.net.respond("DELETE", &url, ScriptedResponse::new(200, "text/plain", b"ok").header("Content-Location", "/list"));
    get(&mut h, "/item", "method: 'DELETE'");
    get(&mut h, "/list", "");
    assert_eq!(count(&h, &other), 2);
}

// ---- The cache modes ----

#[test]
fn the_cache_modes_of_fetch() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    let respond = |h: &Harness, body: &str| h.net.respond("GET", &url, text(body).header("Cache-Control", "max-age=60").header("ETag", "\"v\""));
    respond(&h, "one");
    // `no-store`: the cache does not answer, and it does not store.
    assert_eq!(get(&mut h, "/a", "cache: 'no-store'"), "200 one");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "cache-control").as_deref(), value(&headers, "pragma").as_deref()), (1, Some("no-cache"), Some("no-cache")));
    assert_eq!(cache.memory().entries, 0);
    assert_eq!(get(&mut h, "/a", "cache: 'only-if-cached', mode: 'same-origin'"), "error TypeError");
    assert_eq!(count(&h, &url), 0);
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(get(&mut h, "/a", "cache: 'only-if-cached', mode: 'same-origin'"), "200 one");
    assert_eq!(count(&h, &url), 1);
    // `reload`: a request without conditions. The cache stores the response.
    respond(&h, "two");
    assert_eq!(get(&mut h, "/a", "cache: 'reload'"), "200 two");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "if-none-match"), value(&headers, "pragma").as_deref()), (1, None, Some("no-cache")));
    assert_eq!(get(&mut h, "/a", ""), "200 two");
    assert_eq!(count(&h, &url), 0);
    // `no-cache`: a conditional request also for a fresh response.
    h.net.respond("GET", &url, ScriptedResponse::new(304, "", b""));
    assert_eq!(get(&mut h, "/a", "cache: 'no-cache'"), "200 two");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "if-none-match").as_deref(), value(&headers, "cache-control").as_deref()), (1, Some("\"v\""), Some("max-age=0")));
    // `force-cache` and `only-if-cached` take a stale response.
    seconds(&h, 1000.0);
    assert_eq!(get(&mut h, "/a", "cache: 'force-cache'"), "200 two");
    assert_eq!(get(&mut h, "/a", "cache: 'only-if-cached', mode: 'same-origin'"), "200 two");
    assert_eq!(count(&h, &url), 0);
    // `force-cache` without a stored response is a usual request.
    let other = format!("{ORIGIN}/other");
    h.net.respond("GET", &other, text("other"));
    assert_eq!(get(&mut h, "/other", "cache: 'force-cache'"), "200 other");
    assert_eq!(get(&mut h, "/other", "cache: 'force-cache'"), "200 other");
    assert_eq!(count(&h, &other), 1);
    // The property of a request, and the rule for `only-if-cached`.
    assert_eq!(eval(&mut h, "new Request('/a', { cache: 'reload' }).cache + ' ' + new Request('/a').cache"), "reload default");
    assert_eq!(eval(&mut h, "try { new Request('/a', { cache: 'only-if-cached' }); 'made' } catch (e) { e.name }"), "TypeError");
    assert_eq!(eval(&mut h, "try { new Request('/a', { cache: 'sometimes' }); 'made' } catch (e) { e.name }"), "TypeError");
}

#[test]
fn only_if_cached_fails_without_a_cache() {
    let mut h = empty();
    h.page.load_html("<p>x</p>", &format!("{ORIGIN}/"));
    h.net.respond("GET", &format!("{ORIGIN}/a"), text("one"));
    assert_eq!(get(&mut h, "/a", "cache: 'only-if-cached', mode: 'same-origin'"), "error TypeError");
    assert!(h.net.requests().is_empty());
}

#[test]
fn stale_while_revalidate_gives_the_stale_response_and_asks_the_server() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=10, stale-while-revalidate=30").header("ETag", "\"v1\""));
    get(&mut h, "/a", "");
    seconds(&h, 20.0);
    h.net.respond("GET", &url, text("two").header("Cache-Control", "max-age=10, stale-while-revalidate=30").header("ETag", "\"v2\""));
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "if-none-match").as_deref()), (2, Some("\"v1\"")));
    assert_eq!(get(&mut h, "/a", ""), "200 two");
    assert_eq!(count(&h, &url), 0);
    // After the time of `stale-while-revalidate`, the page waits for the server.
    seconds(&h, 50.0);
    h.net.respond("GET", &url, text("three"));
    assert_eq!(get(&mut h, "/a", ""), "200 three");
    // `must-revalidate` forbids the use of a stale response.
    let url = format!("{ORIGIN}/m");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=10, stale-while-revalidate=30, must-revalidate"));
    get(&mut h, "/m", "");
    seconds(&h, 20.0);
    h.net.respond("GET", &url, text("two"));
    assert_eq!(get(&mut h, "/m", ""), "200 two");
}

#[test]
fn stale_if_error_gives_the_stale_response_when_the_server_fails() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=10, stale-if-error=30").header("ETag", "\"v1\""));
    get(&mut h, "/a", "");
    seconds(&h, 20.0);
    for status in [500, 502, 503, 504] {
        h.net.respond("GET", &url, ScriptedResponse::new(status, "text/plain", b"broken").header("Set-Cookie", "bad=1"));
        assert_eq!(get(&mut h, "/a", ""), "200 one", "{status}");
    }
    h.net.respond("GET", &url, ScriptedResponse::error("no route"));
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 6);
    assert_eq!(eval(&mut h, "document.cookie"), "", "the page does not get the headers of the error");
    assert!(h.page.take_events().contains(&PageEvent::FromCache { url: url.clone(), validated: false }));
    // Each other status of the server is the answer.
    h.net.respond("GET", &url, ScriptedResponse::new(501, "text/plain", b"no"));
    assert_eq!(get(&mut h, "/a", "cache: 'no-store'"), "501 no");
    // A script that asks for the server gets the error.
    h.net.respond("GET", &url, ScriptedResponse::new(503, "text/plain", b"broken"));
    assert_eq!(get(&mut h, "/a", "cache: 'no-cache'"), "503 broken");
    assert_eq!(get(&mut h, "/a", "cache: 'reload'"), "503 broken");
    // After the time of `stale-if-error`, the page gets the error.
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    seconds(&h, 21.0);
    assert_eq!(get(&mut h, "/a", ""), "503 broken");
    h.net.respond("GET", &url, ScriptedResponse::error("no route"));
    assert_eq!(get(&mut h, "/a", ""), "error TypeError");
    // `must-revalidate` and `no-cache` forbid the use of a stale response.
    for (path, control) in [("/m", "max-age=10, stale-if-error=30, must-revalidate"), ("/n", "max-age=10, stale-if-error=30, no-cache")] {
        let url = format!("{ORIGIN}{path}");
        h.net.respond("GET", &url, text("one").header("Cache-Control", control));
        get(&mut h, path, "");
        seconds(&h, 20.0);
        h.net.respond("GET", &url, ScriptedResponse::new(503, "text/plain", b"broken"));
        assert_eq!(get(&mut h, path, ""), "503 broken", "{control}");
    }
}

#[test]
fn max_stale_and_min_fresh_of_a_request() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=100"));
    get(&mut h, "/a", "");
    h.net.respond("GET", &url, text("two").header("Cache-Control", "max-age=100"));
    seconds(&h, 50.0);
    // The response is fresh for 50 seconds more.
    assert_eq!(get(&mut h, "/a", "headers: { 'Cache-Control': 'min-fresh=40' }"), "200 one");
    assert_eq!(count(&h, &url), 1);
    assert_eq!(get(&mut h, "/a", "headers: { 'Cache-Control': 'min-fresh=60' }"), "200 two");
    assert_eq!(count(&h, &url), 1);
    seconds(&h, 120.0);
    h.net.respond("GET", &url, text("three").header("Cache-Control", "max-age=100"));
    // The response is stale for 20 seconds.
    assert_eq!(get(&mut h, "/a", "headers: { 'Cache-Control': 'max-stale=30' }"), "200 two");
    assert_eq!(get(&mut h, "/a", "headers: { 'Cache-Control': 'max-stale' }"), "200 two");
    assert_eq!(count(&h, &url), 0);
    assert_eq!(get(&mut h, "/a", "headers: { 'Cache-Control': 'max-stale=10' }"), "200 three");
    // The response says that a cache must not use it when it is stale.
    for (path, control) in [("/m", "max-age=10, must-revalidate"), ("/n", "max-age=10, no-cache")] {
        let url = format!("{ORIGIN}{path}");
        h.net.respond("GET", &url, text("one").header("Cache-Control", control));
        get(&mut h, path, "");
        seconds(&h, 20.0);
        h.net.respond("GET", &url, text("two").header("Cache-Control", control));
        assert_eq!(get(&mut h, path, "headers: { 'Cache-Control': 'max-stale' }"), "200 two", "{control}");
    }
}

#[test]
fn a_head_request_gets_the_headers_of_a_stored_get_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    let head = "const r = await fetch('/a', { method: 'HEAD' }); return [r.status, r.headers.get('x-mark'), r.headers.get('content-length'), (await r.text()).length];";
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=10").header("X-Mark", "get").header("Content-Length", "3").header("ETag", "\"v1\""));
    h.net.respond("HEAD", &url, ScriptedResponse::new(200, "text/plain", b"").header("Cache-Control", "max-age=600").header("X-Mark", "head"));
    get(&mut h, "/a", "");
    assert_eq!(run(&mut h, head), "200,get,3,0");
    assert_eq!(count(&h, &url), 1);
    // A stale response of `GET` is not the start of a validation with `HEAD`.
    seconds(&h, 11.0);
    assert_eq!(run(&mut h, head), "200,head,,0");
    let (n, headers) = sent(&h, &url);
    assert_eq!((n, value(&headers, "if-none-match")), (1, None));
    // The stored response of `HEAD` is the first choice, and it is never the answer to `GET`.
    h.net.respond("GET", &url, text("two").header("Cache-Control", "max-age=600").header("X-Mark", "get2"));
    assert_eq!(get(&mut h, "/a", ""), "200 two");
    assert_eq!(run(&mut h, head), "200,head,,0");
    assert_eq!(count(&h, &url), 1);
}

#[test]
fn xml_http_request_uses_the_cache() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=60"));
    get(&mut h, "/a", "");
    // A synchronous request waits for the events of the cache as it waits for the network.
    assert_eq!(eval(&mut h, "const x = new XMLHttpRequest(); x.open('GET', '/a', false); x.send(); x.status + ' ' + x.responseText"), "200 one");
    assert_eq!(run(&mut h, "return await new Promise((done) => { const x = new XMLHttpRequest(); x.open('GET', '/a'); x.onload = () => done(x.responseText); x.send(); });"), "one");
    assert_eq!(count(&h, &url), 1);
}

// ---- The loads of a document ----

const DOCUMENT: &str = "<!doctype html><link rel=stylesheet href=/s.css><script src=/a.js></script><img id=i src=/i.png><p id=a>text</p>";

fn site(h: &Harness, document_control: &str) {
    h.net.respond("GET", &format!("{ORIGIN}/doc"), ScriptedResponse::html(DOCUMENT).header("Cache-Control", document_control).header("ETag", "\"d\""));
    h.net.respond("GET", &format!("{ORIGIN}/s.css"), ScriptedResponse::new(200, "text/css", b"#a { color: rgb(1, 2, 3) }").header("Cache-Control", "max-age=600").header("ETag", "\"s\""));
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), ScriptedResponse::new(200, "text/javascript", b"globalThis.ran = 1;").header("Cache-Control", "max-age=600, immutable").header("ETag", "\"j\""));
    h.net.respond("GET", &format!("{ORIGIN}/i.png"), ScriptedResponse::new(200, "image/png", b"not a picture").header("Cache-Control", "max-age=600"));
}

fn state(h: &mut Harness) -> String {
    eval(h, "ran + ' ' + getComputedStyle(document.getElementById('a')).color")
}

fn paths(h: &Harness) -> Vec<String> {
    let mut all: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url.replace(ORIGIN, "")).collect();
    all.sort();
    all
}

#[test]
fn each_kind_of_load_uses_the_cache() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    site(&h, "max-age=600");
    h.page.navigate(&format!("{ORIGIN}/doc"));
    settle(&mut h);
    assert_eq!(state(&mut h), "1 rgb(1, 2, 3)");
    assert_eq!(paths(&h), ["/a.js", "/doc", "/i.png", "/s.css"]);
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    h.net.take_requests();
    h.page.navigate(&format!("{ORIGIN}/doc"));
    settle(&mut h);
    assert_eq!(state(&mut h), "1 rgb(1, 2, 3)");
    assert_eq!(paths(&h), Vec::<String>::new());
    // Another page of the host with the same cache.
    let mut other = page(&cache);
    other.page.navigate(&format!("{ORIGIN}/doc"));
    settle(&mut other);
    assert_eq!(state(&mut other), "1 rgb(1, 2, 3)");
    assert_eq!(paths(&other), Vec::<String>::new());
}

#[test]
fn a_reload_validates_the_stored_responses() {
    for by_script in [false, true] {
        let cache = HttpCache::new();
        let mut h = page(&cache);
        site(&h, "max-age=600");
        h.page.navigate(&format!("{ORIGIN}/doc"));
        settle(&mut h);
        h.net.take_requests();
        for path in ["/doc", "/s.css"] {
            h.net.respond("GET", &format!("{ORIGIN}{path}"), ScriptedResponse::new(304, "", b""));
        }
        if by_script {
            eval(&mut h, "location.reload(); 0");
        } else {
            h.page.reload();
        }
        settle(&mut h);
        assert_eq!(state(&mut h), "1 rgb(1, 2, 3)");
        let all = h.net.take_requests();
        let tag = |path: &str| all.iter().find(|r| r.url == format!("{ORIGIN}{path}")).map(|r| value(&r.headers, "if-none-match"));
        assert_eq!(tag("/doc"), Some(Some("\"d\"".to_string())), "by_script: {by_script}");
        assert_eq!(tag("/s.css"), Some(Some("\"s\"".to_string())));
        // The image has no validator: the page asks for it again. The script is fresh and `immutable`.
        assert_eq!(tag("/i.png"), Some(None));
        assert_eq!(tag("/a.js"), None);
    }
}

#[test]
fn a_step_in_the_session_history_takes_a_stale_document() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    site(&h, "max-age=1");
    h.page.navigate(&format!("{ORIGIN}/doc"));
    settle(&mut h);
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    seconds(&h, 100.0);
    h.net.take_requests();
    h.page.go_back();
    settle(&mut h);
    assert_eq!(state(&mut h), "1 rgb(1, 2, 3)");
    assert_eq!(paths(&h), Vec::<String>::new());
    // A usual navigation asks the server about the stale document.
    h.page.navigate(&format!("{ORIGIN}/doc"));
    settle(&mut h);
    assert_eq!(paths(&h), ["/doc"]);
}

// ---- The checks of a stored response ----

#[test]
fn integrity_applies_to_a_stored_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a.js");
    h.net.respond("GET", &url, ScriptedResponse::new(200, "text/javascript", b"globalThis.ran = (globalThis.ran || 0) + 1;").header("Cache-Control", "max-age=600"));
    eval(&mut h, "globalThis.events = []; globalThis.add = (id, integrity) => { const e = document.createElement('script'); e.src = '/a.js'; if (integrity) e.integrity = integrity;
        e.onload = () => events.push('load ' + id); e.onerror = () => events.push('error ' + id); document.head.append(e); }; add('first', ''); 0");
    eval(&mut h, "add('wrong', 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='); 0");
    eval(&mut h, "add('good', 'sha256-6ak83Kches850XtWueYdQLLKZuripAfJd/UFB1jNJGE='); 0");
    assert_eq!(eval(&mut h, "ran + ' ' + events"), "2 load first,error wrong,load good");
    assert_eq!(count(&h, &url), 1);
    assert_eq!(get(&mut h, "/a.js", "integrity: 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='"), "error TypeError");
    assert_eq!(count(&h, &url), 0);
}

#[test]
fn the_cors_check_applies_to_a_stored_response() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    // The response has no `Access-Control-Allow-Origin` header. A request in the mode `no-cors` stores it.
    let url = format!("{CDN}/data");
    h.net.respond("GET", &url, text("the data").header("Cache-Control", "max-age=600"));
    assert_eq!(run(&mut h, &format!("const r = await fetch('{url}', {{ mode: 'no-cors' }}); return r.type + ' ' + (await r.text()).length;")), "opaque 0");
    assert_eq!(get(&mut h, &url, ""), "error TypeError");
    assert_eq!(run(&mut h, &format!("const r = await fetch('{url}', {{ mode: 'no-cors' }}); return r.type + ' ' + (await r.text()).length;")), "opaque 0");
    assert_eq!(count(&h, &url), 1);
    // The header names one origin. The stored response does not pass the check of a document of another origin
    // in the same partition.
    let url = format!("{CDN}/mine");
    h.net.respond("GET", &url, text("mine").header("Cache-Control", "max-age=600").header("Access-Control-Allow-Origin", ORIGIN));
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html("<!doctype html><p>frame</p>"));
    assert_eq!(get(&mut h, &url, ""), "200 mine");
    eval(&mut h, &format!("const f = document.createElement('iframe'); f.src = '{B}/frame'; document.body.append(f); 0"));
    h.net.take_requests();
    let result = h.page.eval_in_frame(0, &format!("globalThis.result = 'pending'; fetch('{url}').then((r) => r.text()).then((t) => {{ result = t; }}, (e) => {{ result = 'error ' + e.name; }}); 0"));
    assert!(result.is_ok(), "{result:?}");
    settle(&mut h);
    assert_eq!(h.page.eval_in_frame(0, "result").unwrap(), "error TypeError");
    assert_eq!(count(&h, &url), 0, "the response came from the cache, and the check refused it");
}

// ---- The partition ----

#[test]
fn attack_a_site_cannot_see_the_stored_response_of_another_site() {
    let cache = HttpCache::new();
    let mut a = page(&cache);
    let url = format!("{CDN}/lib.js");
    let lib = || text("lib").header("Cache-Control", "max-age=600").header("Access-Control-Allow-Origin", "*");
    a.net.respond("GET", &url, lib());
    assert_eq!(get(&mut a, &url, ""), "200 lib");
    assert_eq!(get(&mut a, &url, ""), "200 lib");
    assert_eq!(count(&a, &url), 1);
    // The page of site B has the same cache. Its network has no response for the URL, so only the cache can
    // answer: an answer tells B that the user was at a page with this resource.
    let mut b = page_at(&cache, &format!("{B}/"));
    assert_eq!(get(&mut b, &url, ""), "error TypeError");
    assert_eq!(get(&mut b, &url, "cache: 'force-cache'"), "error TypeError");
    assert_eq!(count(&b, &url), 2);
    assert!(b.page.take_events().iter().all(|e| !matches!(e, PageEvent::FromCache { .. })));
    // B stores its own copy. The copy of A stays.
    b.net.respond("GET", &url, text("lib of b").header("Cache-Control", "max-age=600").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(get(&mut b, &url, ""), "200 lib of b");
    assert_eq!(get(&mut a, &url, ""), "200 lib");
    // A frame of site A in the page of B is in the partition of B: it does not get the responses that the
    // page of A stored, and the page of A does not get what the frame stores.
    let own = format!("{ORIGIN}/own");
    a.net.respond("GET", &own, text("own of a").header("Cache-Control", "max-age=600"));
    assert_eq!(get(&mut a, "/own", ""), "200 own of a");
    b.net.respond("GET", &format!("{ORIGIN}/frame"), ScriptedResponse::html("<!doctype html><p>frame</p>"));
    eval(&mut b, &format!("const f = document.createElement('iframe'); f.src = '{ORIGIN}/frame'; document.body.append(f); 0"));
    b.net.take_requests();
    b.page.eval_in_frame(0, "globalThis.result = 'pending'; fetch('/own').then((r) => r.text()).then((t) => { result = t; }, (e) => { result = 'error ' + e.name; }); 0").unwrap();
    settle(&mut b);
    assert_eq!(b.page.eval_in_frame(0, "result").unwrap(), "error TypeError");
    assert_eq!(count(&b, &own), 1);
    // The document of a navigation is in the partition of its own origin.
    let keys: Vec<(String, String)> = cache.records().into_iter().map(|r| (r.partition, r.url)).collect();
    assert!(keys.contains(&(ORIGIN.to_string(), url.clone())) && keys.contains(&(B.to_string(), url.clone())), "{keys:?}");
}

#[test]
fn an_unsafe_request_of_another_site_does_not_remove_a_stored_response() {
    let cache = HttpCache::new();
    let mut a = page(&cache);
    let url = format!("{CDN}/item");
    a.net.respond("GET", &url, text("item").header("Cache-Control", "max-age=600").header("Access-Control-Allow-Origin", "*"));
    get(&mut a, &url, "");
    let mut b = page_at(&cache, &format!("{B}/"));
    b.net.respond("POST", &url, text("ok").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(get(&mut b, &url, "method: 'POST', body: 'x'"), "200 ok");
    assert_eq!(get(&mut a, &url, ""), "200 item");
    assert_eq!(count(&a, &url), 1);
}

// ---- The limits ----

#[test]
fn the_cache_has_a_byte_limit_and_an_entry_limit() {
    let cache = HttpCache::with_limit(8000);
    let mut h = page(&cache);
    let body = "x".repeat(1500);
    for name in ["a", "b", "c", "d"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), text(&body).header("Cache-Control", "max-age=600"));
        get(&mut h, &format!("/{name}"), "");
    }
    // The page used `a` after `b`, so the fifth response removes `b`.
    get(&mut h, "/a", "");
    h.net.respond("GET", &format!("{ORIGIN}/e"), text(&body).header("Cache-Control", "max-age=600"));
    get(&mut h, "/e", "");
    get(&mut h, "/f", "");
    let memory = cache.memory();
    assert!(memory.bytes <= 8000 && memory.entries == 4, "{memory:?}");
    h.net.take_requests();
    for name in ["a", "c", "d", "e", "b"] {
        get(&mut h, &format!("/{name}"), "");
    }
    assert_eq!(paths(&h), ["/b"]);
    // A response above the entry limit is not stored. The script gets it.
    cache.set_entry_limit(1000);
    cache.clear();
    assert_eq!(run(&mut h, "const r = await fetch('/a'); return (await r.text()).length;"), "1500");
    assert_eq!(cache.memory().entries, 0);
    // The same without a `Content-Length` header and with a body in parts: the size shows only at the end.
    cache.set_entry_limit(3000);
    get(&mut h, "/a", "");
    assert_eq!(cache.memory().entries, 1);
}

#[test]
fn the_foreign_documents_get_one_half_of_the_cache() {
    let cache = HttpCache::with_limit(8000);
    let mut h = page(&cache);
    let body = "x".repeat(1500);
    for name in ["a", "b"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), text(&body).header("Cache-Control", "max-age=600"));
        get(&mut h, &format!("/{name}"), "");
    }
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html("<!doctype html><p>frame</p>").header("Cache-Control", "no-store"));
    for i in 0..6 {
        h.net.respond("GET", &format!("{B}/f{i}"), text(&body).header("Cache-Control", "max-age=600"));
    }
    eval(&mut h, &format!("const f = document.createElement('iframe'); f.src = '{B}/frame'; document.body.append(f); 0"));
    h.page.eval_in_frame(0, "globalThis.result = 'pending'; (async () => { for (let i = 0; i < 6; i++) await (await fetch('/f' + i)).text(); })().then(() => { result = 'done'; }); 0").unwrap();
    for _ in 0..8 {
        settle(&mut h);
    }
    assert_eq!(h.page.eval_in_frame(0, "result").unwrap(), "done");
    let memory = cache.memory();
    assert!(memory.foreign_bytes > 0 && memory.foreign_bytes <= 4000, "{memory:?}");
    // The responses of the document of the page stay.
    h.net.take_requests();
    get(&mut h, "/a", "");
    get(&mut h, "/b", "");
    assert_eq!(paths(&h), Vec::<String>::new());
}

// ---- The records of the host ----

#[test]
fn a_host_keeps_the_records_and_gives_them_back() {
    let cache = HttpCache::new();
    let mut h = page(&cache);
    let url = format!("{ORIGIN}/a");
    h.net.respond("GET", &url, text("one").header("Cache-Control", "max-age=600"));
    get(&mut h, "/a", "");
    let records = cache.records();
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].partition.as_str(), records[0].method.as_str(), records[0].url.as_str(), records[0].body.as_slice()), (ORIGIN, "GET", url.as_str(), &b"one"[..]));
    // The next run of the host: a new cache and a new page.
    let next = HttpCache::new();
    for record in records {
        assert!(next.restore(record));
    }
    let mut h = page(&next);
    assert_eq!(get(&mut h, "/a", ""), "200 one");
    assert_eq!(count(&h, &url), 0);
    // The time of the record counts: the response is stale 600 seconds after the first run stored it.
    seconds(&h, 601.0);
    get(&mut h, "/a", "");
    assert_eq!(count(&h, &url), 1);
}
