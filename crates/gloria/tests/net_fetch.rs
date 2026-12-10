//! `fetch` and the interfaces around it: `Request`, `Response`, `Headers`, the body functions, the abort signal,
//! redirects, credentials with the cookie jar of the page, `Referer` and `Origin`, the CORS protocol, and `data:`
//! and `blob:` URLs. The network is a script, so each test names the exact requests.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::{Request, ScriptedResponse};
use gloria::page::LogLevel;

const OTHER: &str = "http://api.test";

/// Runs the body of an async function in the page. The result is the JSON text of the value that the function
/// returns, or `ERROR name: message`.
fn run(h: &mut Harness, body: &str) -> String {
    let code = format!(
        "globalThis.__r = 'pending'; (async () => {{ {body} }})().then((v) => {{ __r = JSON.stringify(v); }}, (e) => {{ __r = 'ERROR ' + (e && e.name) + ': ' + (e && e.message); }}); 0"
    );
    h.page.eval(&code).unwrap_or_else(|e| panic!("{body}: {e}"));
    h.settle();
    h.page.eval("String(__r)").unwrap()
}

fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|e| e.level == LogLevel::Error).map(|e| e.text).collect()
}

fn json(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "application/json", body.as_bytes())
}

fn page() -> Harness {
    let mut h = harness("<!doctype html><title>t</title><body></body>");
    h.net.take_requests();
    h
}

#[test]
fn a_same_origin_fetch_reads_text_and_json() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/api/status"), json(r#"{"online": false, "n": 3}"#).header("Set-Cookie", "seen=1; Path=/").header("X-Mark", "a"));
    let out = run(
        &mut h,
        "const r = await fetch('/api/status');
         const j = await r.json();
         return [r.ok, r.status, r.type, r.url, r.redirected, r.headers.get('content-type'), r.headers.get('x-mark'), r.headers.get('set-cookie'), j.online, j.n, r.bodyUsed];",
    );
    assert_eq!(out, format!(r#"[true,200,"basic","{ORIGIN}/api/status",false,"application/json","a",null,false,3,true]"#));
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    let r = &requests[0];
    assert_eq!((r.method.as_str(), r.url.as_str()), ("GET", format!("{ORIGIN}/api/status").as_str()));
    assert_eq!(header(r, "Accept").as_deref(), Some("*/*"));
    assert_eq!(header(r, "Referer"), Some(format!("{ORIGIN}/")));
    // A same-origin GET has no `Origin` header.
    assert_eq!(header(r, "Origin"), None);
    assert!(header(r, "User-Agent").is_some());
    // The response set a cookie: the next request has it, and `document.cookie` shows it.
    assert_eq!(run(&mut h, "const r = await fetch('/api/status'); return [await r.text(), document.cookie];"), r#"["{\"online\": false, \"n\": 3}","seen=1"]"#);
    assert_eq!(header(&h.net.take_requests()[0], "Cookie").as_deref(), Some("seen=1"));
}
