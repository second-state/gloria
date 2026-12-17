//! The CORS-preflight cache (Fetch Standard, section 4.9; `crates/gloria/src/preflight.rs`). The network is a script,
//! so each test names the exact requests. The page is at `http://portal.test`, and the API is at `http://api.test`.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const API: &str = "http://api.test";
const B: &str = "http://b.test";

/// Runs the body of an async function in a document: the page (`None`) or a frame. The result is the JSON text of
/// the value that the function returns, or `ERROR name`.
fn run_in(h: &mut Harness, frame: Option<usize>, body: &str) -> String {
    let code = format!("globalThis.__r = 'pending'; (async () => {{ {body} }})().then((v) => {{ __r = JSON.stringify(v); }}, (e) => {{ __r = 'ERROR ' + (e && e.name); }}); 0");
    match frame {
        None => h.page.eval(&code),
        Some(i) => h.page.eval_in_frame(i, &code),
    }
    .unwrap_or_else(|e| panic!("{body}: {e}"));
    h.settle();
    match frame {
        None => h.page.eval("String(__r)"),
        Some(i) => h.page.eval_in_frame(i, "String(__r)"),
    }
    .unwrap()
}

fn run(h: &mut Harness, body: &str) -> String {
    run_in(h, None, body)
}

/// The methods of the requests since the last call.
fn methods(h: &mut Harness) -> Vec<String> {
    h.net.take_requests().into_iter().map(|r| r.method).collect()
}

fn page() -> Harness {
    let h = harness("<!doctype html><title>t</title><body></body>");
    h.net.take_requests();
    h
}

fn ok(origin: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/plain", b"ok").header("Access-Control-Allow-Origin", origin)
}

/// A preflight response for the page that permits `PUT` and the header `X-Token`.
fn preflight(origin: &str, max_age: Option<&str>) -> ScriptedResponse {
    let r = ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", origin).header("Access-Control-Allow-Methods", "PUT").header("Access-Control-Allow-Headers", "X-Token");
    match max_age {
        Some(age) => r.header("Access-Control-Max-Age", age),
        None => r,
    }
}

/// A `PUT` with the header `X-Token` to the URL. The result is the text of the response or the error.
fn put(h: &mut Harness, url: &str) -> String {
    run(h, &format!("const r = await fetch('{url}', {{ method: 'PUT', headers: {{ 'X-Token': 't' }} }}); return await r.text();"))
}

fn api(path: &str) -> String {
    format!("{API}{path}")
}

#[test]
fn a_preflight_with_a_max_age_is_used_again() {
    let mut h = page();
    let url = api("/items");
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")));
    h.net.respond("PUT", &url, ok(ORIGIN));
    assert_eq!(put(&mut h, &url), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    assert_eq!(put(&mut h, &url), r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT"]);
    // A header name matches without the case. A request with fewer headers needs no preflight.
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'PUT', headers: {{ 'x-TOKEN': 'u' }} }})).text();")), r#""ok""#);
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'PUT' }})).text();")), r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT", "PUT"]);
    // A synchronous `XMLHttpRequest` uses the same cache.
    let out = run(&mut h, &format!("const x = new XMLHttpRequest(); x.open('PUT', '{url}', false); x.setRequestHeader('X-Token', 'v'); x.send(); return x.responseText;"));
    assert_eq!(out, r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT"]);
    // Another URL has its own entries.
    let other = api("/other");
    h.net.respond("OPTIONS", &other, preflight(ORIGIN, Some("600")));
    h.net.respond("PUT", &other, ok(ORIGIN));
    assert_eq!(put(&mut h, &other), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
}

#[test]
fn an_entry_expires_with_the_clock_of_the_page() {
    let mut h = page();
    let url = api("/items");
    h.net.respond("PUT", &url, ok(ORIGIN));
    // Without the header the entry lives 5 seconds.
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, None));
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    h.clock.advance(4_000.0);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["PUT"]);
    h.clock.advance(1_100.0);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // A value that is not valid is 5 seconds too.
    for bad in ["abc", "-1", "10, 20", "1.5"] {
        h.clock.advance(10_000.0);
        h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some(bad)));
        put(&mut h, &url);
        assert_eq!(methods(&mut h), ["OPTIONS", "PUT"], "{bad}");
        h.clock.advance(4_000.0);
        put(&mut h, &url);
        assert_eq!(methods(&mut h), ["PUT"], "{bad}");
        h.clock.advance(1_100.0);
        put(&mut h, &url);
        assert_eq!(methods(&mut h), ["OPTIONS", "PUT"], "{bad}");
    }
    // The page keeps an entry at most 2 hours, as Chrome does.
    h.clock.advance(10_000.0);
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("86400")));
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    h.clock.advance(7_199_000.0);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["PUT"]);
    h.clock.advance(2_000.0);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // The max-age 0 keeps nothing.
    h.clock.advance(7_300_000.0);
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("0")));
    put(&mut h, &url);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT", "OPTIONS", "PUT"]);
}

#[test]
fn another_method_or_header_needs_a_new_preflight() {
    let mut h = page();
    let url = api("/items");
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")));
    h.net.respond("PUT", &url, ok(ORIGIN));
    h.net.respond("DELETE", &url, ok(ORIGIN));
    h.net.respond("GET", &url, ok(ORIGIN));
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // The entry does not permit `DELETE`: the preflight is sent, and it fails.
    assert_eq!(run(&mut h, &format!("await fetch('{url}', {{ method: 'DELETE' }});")), "ERROR TypeError");
    assert_eq!(methods(&mut h), ["OPTIONS"]);
    // The failure cleared the entries of the URL.
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // The entry does not permit the header `X-Other`.
    assert_eq!(run(&mut h, &format!("await fetch('{url}', {{ headers: {{ 'X-Other': '1' }} }});")), "ERROR TypeError");
    assert_eq!(methods(&mut h), ["OPTIONS"]);
    // A response that permits more methods and headers adds them.
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")).header("Access-Control-Allow-Methods", "DELETE").header("Access-Control-Allow-Headers", "X-Other"));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'DELETE', headers: {{ 'X-Other': '1' }} }})).text();")), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "DELETE"]);
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ headers: {{ 'X-Other': '1', 'X-Token': '2' }} }})).text();")), r#""ok""#);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["GET", "PUT"]);
}

#[test]
fn the_credentials_mode_is_in_the_key() {
    let mut h = page();
    let url = api("/items");
    let with_credentials = |r: ScriptedResponse| r.header("Access-Control-Allow-Credentials", "true");
    h.net.respond("PUT", &url, with_credentials(ok(ORIGIN)));
    // An entry without credentials does not permit a request with credentials.
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")));
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    let include = format!("return await (await fetch('{url}', {{ method: 'PUT', credentials: 'include', headers: {{ 'X-Token': 't' }} }})).text();");
    h.net.respond("OPTIONS", &url, with_credentials(preflight(ORIGIN, Some("600"))));
    assert_eq!(run(&mut h, &include), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // Now the entry with credentials is there.
    assert_eq!(run(&mut h, &include), r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT"]);

    // An entry with credentials permits a request without credentials (Fetch Standard, "cache entry match").
    let other = api("/other");
    h.net.respond("PUT", &other, with_credentials(ok(ORIGIN)));
    h.net.respond("OPTIONS", &other, with_credentials(preflight(ORIGIN, Some("600"))));
    assert_eq!(run(&mut h, &include.replace("/items", "/other")), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    put(&mut h, &other);
    assert_eq!(methods(&mut h), ["PUT"]);

    // `*` permits each method and header only without credentials, also from the cache.
    let star = api("/star");
    h.net.respond("OPTIONS", &star, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Methods", "*").header("Access-Control-Allow-Headers", "*").header("Access-Control-Max-Age", "600"));
    h.net.respond("PUT", &star, ok("*"));
    put(&mut h, &star);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    put(&mut h, &star);
    assert_eq!(methods(&mut h), ["PUT"]);
    assert_eq!(run(&mut h, &include.replace("/items", "/star")), "ERROR TypeError");
    assert_eq!(methods(&mut h), ["OPTIONS"]);
}

/// Loads a page at `top` with a frame of `http://b.test/f`.
fn page_with_frame(top: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{top}/"), ScriptedResponse::html(&format!("<!doctype html><iframe src='{B}/f'></iframe>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<!doctype html><p>frame</p>"));
    h.page.navigate(&format!("{top}/"));
    h.settle();
    h.settle();
    h.net.take_requests();
    h
}

#[test]
fn a_document_of_another_top_origin_does_not_share_the_entries() {
    // The document of `b.test` is the top document. Its entry has the partition `b.test`.
    let mut h = empty();
    h.net.respond("GET", &format!("{B}/"), ScriptedResponse::html("<!doctype html><p>b</p>"));
    h.page.navigate(&format!("{B}/"));
    h.settle();
    let url = api("/items");
    h.net.respond("OPTIONS", &url, preflight(B, Some("600")));
    h.net.respond("PUT", &url, ok(B));
    h.net.take_requests();
    put(&mut h, &url);
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT", "PUT"]);
    // The same page shows `portal.test` with a frame of `b.test`. The frame has the partition `portal.test`.
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><iframe src='{B}/f'></iframe>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<!doctype html><p>frame</p>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    h.settle();
    h.net.take_requests();
    let body = format!("const r = await fetch('{url}', {{ method: 'PUT', headers: {{ 'X-Token': 't' }} }}); return await r.text();");
    assert_eq!(run_in(&mut h, Some(0), &body), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    assert_eq!(run_in(&mut h, Some(0), &body), r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT"]);
}

#[test]
fn the_cache_has_a_limit() {
    let mut h = page();
    let url = api("/items");
    // One response permits the method `PUT` and 300 headers: 301 entries. The page keeps the last 256.
    let names: Vec<String> = (0..300).map(|i| format!("x-h{i}")).collect();
    h.net.respond("OPTIONS", &url, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", ORIGIN).header("Access-Control-Allow-Methods", "PUT").header("Access-Control-Allow-Headers", &names.join(", ")).header("Access-Control-Max-Age", "600"));
    h.net.respond("POST", &url, ok(ORIGIN));
    h.net.respond("PUT", &url, ok(ORIGIN));
    let post = |name: &str| format!("return await (await fetch('{url}', {{ method: 'POST', headers: {{ '{name}': '1' }} }})).text();");
    assert_eq!(run(&mut h, &post("x-h299")), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "POST"]);
    assert_eq!(run(&mut h, &post("x-h299")), r#""ok""#);
    assert_eq!(run(&mut h, &post("x-h45")), r#""ok""#);
    assert_eq!(methods(&mut h), ["POST", "POST"]);
    // The oldest entries went away: the method and the first 44 headers.
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'PUT' }})).text();")), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    assert_eq!(run(&mut h, &post("x-h43")), "ERROR TypeError");
    assert_eq!(methods(&mut h), ["OPTIONS"]);
}

#[test]
fn only_a_preflight_response_adds_entries() {
    let mut h = page();
    let url = api("/items");
    // A simple request whose response has the headers of a preflight response adds no entry.
    h.net.respond("POST", &url, preflight(ORIGIN, Some("600")));
    h.net.respond("PUT", &url, ok(ORIGIN));
    run(&mut h, &format!("await fetch('{url}', {{ method: 'POST' }});"));
    assert_eq!(methods(&mut h), ["POST"]);
    h.net.respond("OPTIONS", &url, preflight(ORIGIN, Some("600")));
    put(&mut h, &url);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
    // A preflight response that fails the CORS check adds no entry.
    let other = api("/other");
    h.net.respond("OPTIONS", &other, preflight("http://else.test", Some("600")));
    h.net.respond("PUT", &other, ok(ORIGIN));
    assert_eq!(put(&mut h, &other), "ERROR TypeError");
    h.net.respond("OPTIONS", &other, preflight(ORIGIN, Some("600")));
    put(&mut h, &other);
    assert_eq!(methods(&mut h), ["OPTIONS", "OPTIONS", "PUT"]);
    // A request whose `Origin` is `null` after a redirect across two origins: the page keeps no entry for `null`.
    let hop = api("/hop");
    let end = "http://third.test/end";
    h.net.respond("PUT", &hop, ScriptedResponse::redirect(307, end).header("Access-Control-Allow-Origin", ORIGIN));
    h.net.respond("OPTIONS", &hop, preflight(ORIGIN, Some("600")));
    h.net.respond("OPTIONS", end, preflight("null", Some("600")));
    h.net.respond("PUT", end, ok("null"));
    assert_eq!(put(&mut h, &hop), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT", "OPTIONS", "PUT"]);
    assert_eq!(put(&mut h, &hop), r#""ok""#);
    assert_eq!(methods(&mut h), ["PUT", "OPTIONS", "PUT"]);
}

/// Attack: a script of origin A fills the cache for a URL. A document of origin B in the same page must still send
/// its preflight, and a script cannot write an entry for another origin.
#[test]
fn a_script_of_one_origin_cannot_make_another_origin_skip_a_preflight() {
    let mut h = page_with_frame(ORIGIN);
    let url = api("/items");
    h.net.respond("OPTIONS", &url, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Methods", "*").header("Access-Control-Allow-Headers", "*").header("Access-Control-Max-Age", "7200"));
    h.net.respond("PUT", &url, ok("*"));
    assert_eq!(put(&mut h, &url), r#""ok""#);
    assert_eq!(put(&mut h, &url), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT", "PUT"]);
    // The frame of `b.test` sends its own preflight with its own origin.
    let body = format!("const r = await fetch('{url}', {{ method: 'PUT', headers: {{ 'X-Token': 't' }} }}); return await r.text();");
    assert_eq!(run_in(&mut h, Some(0), &body), r#""ok""#);
    let requests = h.net.take_requests();
    assert_eq!(requests.iter().map(|r| r.method.as_str()).collect::<Vec<_>>(), ["OPTIONS", "PUT"]);
    let origin = requests[0].headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("origin")).map(|(_, v)| v.as_str());
    assert_eq!(origin, Some(B));

    // The script of A cannot reach the internal functions, and the forbidden headers of a preflight do not go out.
    assert_eq!(run(&mut h, "return [typeof $, typeof preflightCached, typeof globalThis.$];"), r#"["undefined","undefined","undefined"]"#);
    let forged = api("/forged");
    h.net.respond("OPTIONS", &forged, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Methods", "OPTIONS, PUT").header("Access-Control-Allow-Headers", "X-Token").header("Access-Control-Max-Age", "600"));
    h.net.respond("PUT", &forged, ok("*"));
    // A's own `OPTIONS` request (with its preflight) caches only for A.
    run(&mut h, &format!("await fetch('{forged}', {{ method: 'OPTIONS', headers: {{ 'Access-Control-Request-Method': 'PUT', 'Access-Control-Request-Headers': 'x-token', Origin: '{B}' }} }});"));
    let requests = h.net.take_requests();
    assert!(requests.iter().all(|r| r.headers.iter().all(|(n, v)| !(n.eq_ignore_ascii_case("origin") && v == B))), "a script set the Origin header");
    assert_eq!(run_in(&mut h, Some(0), &body.replace("/items", "/forged")), r#""ok""#);
    assert_eq!(methods(&mut h), ["OPTIONS", "PUT"]);
}
