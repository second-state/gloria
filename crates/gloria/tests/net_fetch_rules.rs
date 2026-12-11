//! The rules of `fetch`: bodies, redirects, credentials, the CORS protocol, the abort signal, local URLs, and the
//! classes `Headers`, `Request`, and `Response`. The network is a script, so each test names the exact requests.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::{Request, ScriptedResponse};
use gloria::page::LogLevel;

const OTHER: &str = "http://api.test";
const SECURE: &str = "https://api.test";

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

fn methods(h: &mut Harness) -> Vec<String> {
    h.net.take_requests().into_iter().map(|r| r.method).collect()
}

fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|e| e.level == LogLevel::Error).map(|e| e.text).collect()
}

fn fails(h: &mut Harness, body: &str) {
    let out = run(h, body);
    assert!(out.starts_with("ERROR TypeError"), "{body}: {out}");
}

fn json(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "application/json", body.as_bytes())
}

fn page() -> Harness {
    let h = harness("<!doctype html><title>t</title><body></body>");
    h.net.take_requests();
    h
}

#[test]
fn a_post_sends_the_body_and_the_headers() {
    let mut h = page();
    let url = format!("{ORIGIN}/api/login");
    h.net.respond("POST", &url, json(r#"{"ok": true, "redirect": "/welcome"}"#));
    let out = run(
        &mut h,
        "const r = await fetch('/api/login', { method: 'post', headers: { 'Content-Type': 'application/json', 'X-Token': ' abc ' }, body: JSON.stringify({ user: 'li', code: 's3' }) });
         return await r.json();",
    );
    assert_eq!(out, r#"{"ok":true,"redirect":"/welcome"}"#);
    let r = &h.net.take_requests()[0];
    assert_eq!(r.method, "POST");
    assert_eq!(String::from_utf8_lossy(&r.body), r#"{"user":"li","code":"s3"}"#);
    assert_eq!(header(r, "Content-Type").as_deref(), Some("application/json"));
    assert_eq!(header(r, "X-Token").as_deref(), Some("abc"));
    // A POST has the `Origin` header also to its own origin.
    assert_eq!(header(r, "Origin").as_deref(), Some(ORIGIN));

    // The content type comes from the kind of the body.
    let kinds = [
        ("'a=1'", "text/plain;charset=UTF-8", "a=1"),
        ("new URLSearchParams({ a: '1 2', b: '\u{e9}' })", "application/x-www-form-urlencoded;charset=UTF-8", "a=1+2&b=%C3%A9"),
        ("new Blob(['<p>'], { type: 'text/html' })", "text/html", "<p>"),
        ("new Uint8Array([104, 105]).buffer", "", "hi"),
        ("new Uint8Array([120, 104, 105, 120]).subarray(1, 3)", "", "hi"),
    ];
    for (body, content_type, bytes) in kinds {
        assert_eq!(run(&mut h, &format!("return (await fetch('/api/login', {{ method: 'POST', body: {body} }})).status;")), "200", "{body}");
        let r = &h.net.take_requests()[0];
        assert_eq!(header(r, "Content-Type").unwrap_or_default(), content_type, "{body}");
        assert_eq!(String::from_utf8_lossy(&r.body), bytes, "{body}");
    }

    // A FormData body is multipart. A response with the same bytes gives the same entries back.
    let out = run(
        &mut h,
        "const f = new FormData(); f.append('name', 'Li \"x\"'); f.append('file', new Blob(['data'], { type: 'text/plain' }), 'a.txt');
         const q = new Request('/api/login', { method: 'POST', body: f });
         const type = q.headers.get('content-type');
         const back = await new Response(await q.arrayBuffer(), { headers: { 'Content-Type': type } }).formData();
         const file = back.get('file');
         return [type.startsWith('multipart/form-data; boundary='), back.get('name'), file.name, file.type, await file.text(), [...back.keys()]];",
    );
    assert_eq!(out, r#"[true,"Li \"x\"","a.txt","text/plain","data",["name","file"]]"#);
    assert!(h.net.take_requests().is_empty());
    // A GET cannot have a body, and a forbidden method is an error.
    fails(&mut h, "await fetch('/x', { body: 'a' });");
    fails(&mut h, "await fetch('/x', { method: 'TRACE' });");
    fails(&mut h, "await fetch('http://user:pw@portal.test/x');");
}

#[test]
fn the_page_follows_redirects_as_the_mode_says() {
    let mut h = page();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond("POST", &url("/go"), ScriptedResponse::redirect(302, "/next").header("Set-Cookie", "hop=1; Path=/"));
    h.net.respond("GET", &url("/next"), ScriptedResponse::redirect(307, "/end"));
    h.net.respond("GET", &url("/end"), ScriptedResponse::new(200, "text/plain", b"the end"));
    let out = run(&mut h, "const r = await fetch('/go', { method: 'POST', body: 'x', headers: { 'X-Keep': '1' } }); return [r.url, r.redirected, r.status, await r.text()];");
    assert_eq!(out, format!(r#"["{ORIGIN}/end",true,200,"the end"]"#));
    let requests = h.net.take_requests();
    let lines: Vec<String> = requests.iter().map(|r| format!("{} {} {}", r.method, r.url, r.body.len())).collect();
    assert_eq!(lines, [format!("POST {ORIGIN}/go 1"), format!("GET {ORIGIN}/next 0"), format!("GET {ORIGIN}/end 0")]);
    // 302 changes POST to GET: the headers of the body go away, the other headers stay. The cookie of the first hop is sent.
    assert_eq!(header(&requests[1], "Content-Type"), None);
    assert_eq!(header(&requests[1], "X-Keep").as_deref(), Some("1"));
    assert_eq!(header(&requests[1], "Cookie").as_deref(), Some("hop=1"));

    // 307 keeps the method and the body.
    h.net.respond("PUT", &url("/a"), ScriptedResponse::redirect(307, "/b"));
    h.net.respond("PUT", &url("/b"), ScriptedResponse::new(201, "", b""));
    assert_eq!(run(&mut h, "return (await fetch('/a', { method: 'PUT', body: 'pp' })).status;"), "201");
    let requests = h.net.take_requests();
    assert_eq!(String::from_utf8_lossy(&requests[1].body), "pp");

    // The modes `error` and `manual`.
    fails(&mut h, "await fetch('/next', { redirect: 'error' });");
    assert_eq!(h.net.take_requests().len(), 1);
    let out = run(&mut h, "const r = await fetch('/next', { redirect: 'manual' }); return [r.type, r.status, r.url, r.ok, [...r.headers].length, await r.text()];");
    assert_eq!(out, r#"["opaqueredirect",0,"",false,0,""]"#);
    assert_eq!(h.net.take_requests().len(), 1);

    // A loop of redirects ends with an error after 20 redirects.
    h.net.respond("GET", &url("/loop"), ScriptedResponse::redirect(302, "/loop"));
    fails(&mut h, "await fetch('/loop');");
    assert_eq!(h.net.take_requests().len(), 21);
    // A redirect status without a `Location` header is a normal response.
    h.net.respond("GET", &url("/bare"), ScriptedResponse::new(302, "", b""));
    assert_eq!(run(&mut h, "return (await fetch('/bare')).status;"), "302");
}

#[test]
fn the_credentials_mode_selects_the_cookies() {
    let mut h = page();
    h.page.eval("document.cookie = 'own=1'; 0").unwrap();
    // A cookie goes to another site only with `SameSite=None`, and that needs `Secure`: the other origin is HTTPS.
    // The other origin has a cookie in the jar: it set it in a response to a request with `credentials: 'include'`.
    let cors = |r: ScriptedResponse| r.header("Access-Control-Allow-Origin", ORIGIN).header("Access-Control-Allow-Credentials", "true");
    h.net.respond("GET", &format!("{SECURE}/set"), cors(json("{}")).header("Set-Cookie", "theirs=2; Path=/; SameSite=None; Secure"));
    h.net.respond("GET", &format!("{SECURE}/get"), cors(json("{}")));
    h.net.respond("GET", &format!("{ORIGIN}/get"), json("{}"));
    assert_eq!(run(&mut h, &format!("return (await fetch('{SECURE}/set', {{ credentials: 'include' }})).type;")), r#""cors""#);
    h.net.take_requests();
    let cookie = |h: &mut Harness, url: &str, mode: &str| {
        assert_eq!(run(h, &format!("return (await fetch('{url}', {{ credentials: '{mode}' }})).status;")), "200", "{url} {mode}");
        header(&h.net.take_requests()[0], "Cookie")
    };
    let other = format!("{SECURE}/get");
    assert_eq!(cookie(&mut h, "/get", "omit"), None);
    assert_eq!(cookie(&mut h, "/get", "same-origin").as_deref(), Some("own=1"));
    assert_eq!(cookie(&mut h, "/get", "include").as_deref(), Some("own=1"));
    assert_eq!(cookie(&mut h, &other, "omit"), None);
    assert_eq!(cookie(&mut h, &other, "same-origin"), None);
    assert_eq!(cookie(&mut h, &other, "include").as_deref(), Some("theirs=2"));
    // Without `include`, the page does not store the cookie of a response of another origin.
    h.net.respond("GET", &format!("{SECURE}/set2"), json("{}").header("Access-Control-Allow-Origin", "*").header("Set-Cookie", "more=3; Path=/; SameSite=None; Secure"));
    assert_eq!(run(&mut h, &format!("return (await fetch('{SECURE}/set2')).status;")), "200");
    h.net.take_requests();
    assert_eq!(cookie(&mut h, &other, "include").as_deref(), Some("theirs=2"));
}

#[test]
fn a_simple_cross_origin_request_needs_the_allow_origin_header() {
    let mut h = page();
    let url = format!("{OTHER}/data");
    // No header: the script gets a network error, and the console says why.
    h.net.respond("GET", &url, json(r#"{"a":1}"#));
    fails(&mut h, &format!("await fetch('{url}');"));
    let r = &h.net.take_requests()[0];
    assert_eq!(header(r, "Origin").as_deref(), Some(ORIGIN));
    assert_eq!(header(r, "Referer"), Some(format!("{ORIGIN}/")));
    assert!(errors(&mut h).iter().any(|e| e.contains("CORS") && e.contains("Access-Control-Allow-Origin")));

    // `*` permits a request without credentials. The script reads only the safelisted and the exposed headers.
    h.net.respond(
        "GET",
        &url,
        json(r#"{"a":1}"#).header("Access-Control-Allow-Origin", "*").header("X-Secret", "s").header("X-Shown", "v").header("Access-Control-Expose-Headers", "X-Shown, X-None").header("Cache-Control", "no-store"),
    );
    let out = run(&mut h, &format!("const r = await fetch('{url}'); return [r.type, r.status, r.headers.get('x-secret'), r.headers.get('X-Shown'), r.headers.get('cache-control'), r.headers.get('content-type'), (await r.json()).a];"));
    assert_eq!(out, r#"["cors",200,null,"v","no-store","application/json",1]"#);
    // The exact origin also permits it. Another origin does not.
    h.net.respond("GET", &url, json("1").header("Access-Control-Allow-Origin", ORIGIN));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}')).json();")), "1");
    h.net.respond("GET", &url, json("1").header("Access-Control-Allow-Origin", "http://else.test"));
    fails(&mut h, &format!("await fetch('{url}');"));
    // With credentials, `*` is not sufficient, and the response must permit credentials.
    h.net.respond("GET", &url, json("1").header("Access-Control-Allow-Origin", "*"));
    fails(&mut h, &format!("await fetch('{url}', {{ credentials: 'include' }});"));
    h.net.respond("GET", &url, json("1").header("Access-Control-Allow-Origin", ORIGIN));
    fails(&mut h, &format!("await fetch('{url}', {{ credentials: 'include' }});"));
    h.net.respond("GET", &url, json("1").header("Access-Control-Allow-Origin", ORIGIN).header("Access-Control-Allow-Credentials", "true"));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ credentials: 'include' }})).json();")), "1");
    // A simple POST with a safelisted content type has no preflight.
    h.net.take_requests();
    h.net.respond("POST", &url, json("2").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'POST', body: new URLSearchParams('a=1') }})).json();")), "2");
    assert_eq!(methods(&mut h), ["POST"]);

    // The mode `same-origin` fails before the network. The mode `no-cors` gives an opaque response.
    fails(&mut h, &format!("await fetch('{url}', {{ mode: 'same-origin' }});"));
    assert!(h.net.take_requests().is_empty());
    h.net.respond("GET", &url, json("1").header("X-A", "1"));
    let out = run(&mut h, &format!("const r = await fetch('{url}', {{ mode: 'no-cors' }}); return [r.type, r.status, r.ok, r.url, [...r.headers].length, await r.text()];"));
    assert_eq!(out, r#"["opaque",0,false,"",0,""]"#);
    assert_eq!(header(&h.net.take_requests()[0], "Origin"), None);
    // A `no-cors` request keeps only safelisted headers and safelisted methods.
    let out = run(&mut h, &format!("const q = new Request('{url}', {{ mode: 'no-cors', headers: {{ 'X-Custom': '1', 'Accept-Language': 'de' }} }}); return [...q.headers];"));
    assert_eq!(out, r#"[["accept-language","de"]]"#);
    fails(&mut h, &format!("new Request('{url}', {{ mode: 'no-cors', method: 'PUT' }});"));
}

#[test]
fn a_request_that_is_not_simple_has_a_preflight() {
    let mut h = page();
    let url = format!("{OTHER}/items/1");
    let allow = |r: ScriptedResponse| r.header("Access-Control-Allow-Origin", ORIGIN);
    h.net.respond("OPTIONS", &url, allow(ScriptedResponse::new(204, "", b"")).header("Access-Control-Allow-Methods", "PUT, DELETE").header("Access-Control-Allow-Headers", "Content-Type, X-Token"));
    h.net.respond("PUT", &url, allow(json(r#"{"saved":true}"#)));
    let out = run(&mut h, &format!("const r = await fetch('{url}', {{ method: 'PUT', headers: {{ 'Content-Type': 'application/json', 'X-Token': 't' }}, body: '{{}}' }}); return await r.json();"));
    assert_eq!(out, r#"{"saved":true}"#);
    let requests = h.net.take_requests();
    assert_eq!(requests.iter().map(|r| r.method.as_str()).collect::<Vec<_>>(), ["OPTIONS", "PUT"]);
    let preflight = &requests[0];
    assert_eq!(header(preflight, "Access-Control-Request-Method").as_deref(), Some("PUT"));
    assert_eq!(header(preflight, "Access-Control-Request-Headers").as_deref(), Some("content-type,x-token"));
    assert_eq!(header(preflight, "Origin").as_deref(), Some(ORIGIN));
    assert!(preflight.body.is_empty());
    assert_eq!(header(preflight, "Cookie"), None);
    assert_eq!(header(preflight, "X-Token"), None);
    assert_eq!(header(&requests[1], "X-Token").as_deref(), Some("t"));
    assert_eq!(header(&requests[1], "Origin").as_deref(), Some(ORIGIN));

    // The preflight does not permit the method: the request is not sent.
    fails(&mut h, &format!("await fetch('{url}', {{ method: 'PATCH' }});"));
    assert_eq!(methods(&mut h), ["OPTIONS"]);
    assert!(errors(&mut h).iter().any(|e| e.contains("PATCH")));
    // The preflight does not permit the header.
    fails(&mut h, &format!("await fetch('{url}', {{ headers: {{ 'X-Other': '1' }} }});"));
    assert_eq!(methods(&mut h), ["OPTIONS"]);
    // A JSON content type alone makes a preflight (the usual case of an API).
    h.net.respond("POST", &url, allow(json("3")));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'POST', headers: {{ 'Content-Type': 'application/json' }}, body: '1' }})).json();")), "3");
    assert_eq!(methods(&mut h), ["OPTIONS", "POST"]);
    // A preflight with an error status, and a preflight without the CORS header, stop the request.
    h.net.respond("OPTIONS", &url, allow(ScriptedResponse::new(403, "", b"")));
    fails(&mut h, &format!("await fetch('{url}', {{ method: 'DELETE' }});"));
    h.net.respond("OPTIONS", &url, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Methods", "DELETE"));
    fails(&mut h, &format!("await fetch('{url}', {{ method: 'DELETE' }});"));
    // `*` permits each method and each header, but not with credentials.
    h.net.respond("OPTIONS", &url, ScriptedResponse::new(204, "", b"").header("Access-Control-Allow-Origin", "*").header("Access-Control-Allow-Methods", "*").header("Access-Control-Allow-Headers", "*"));
    h.net.respond("DELETE", &url, json("4").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{url}', {{ method: 'DELETE', headers: {{ 'X-Any': '1' }} }})).json();")), "4");
    fails(&mut h, &format!("await fetch('{url}', {{ method: 'DELETE', credentials: 'include' }});"));
    // A same-origin request has no preflight.
    h.net.take_requests();
    h.net.respond("DELETE", &format!("{ORIGIN}/items/1"), json("5"));
    assert_eq!(run(&mut h, "return await (await fetch('/items/1', { method: 'DELETE', headers: { 'X-Any': '1' } })).json();"), "5");
    assert_eq!(methods(&mut h), ["DELETE"]);
}

#[test]
fn a_redirect_to_another_origin_is_a_cors_request() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/out"), ScriptedResponse::redirect(302, &format!("{OTHER}/in")));
    h.net.respond("GET", &format!("{OTHER}/in"), json("1"));
    fails(&mut h, "await fetch('/out');");
    h.net.respond("GET", &format!("{OTHER}/in"), json("1").header("Access-Control-Allow-Origin", ORIGIN));
    h.net.take_requests();
    assert_eq!(run(&mut h, "const r = await fetch('/out', { headers: { Authorization: 'Basic x' } }); return [r.type, r.url, r.redirected];"), format!(r#"["cors","{OTHER}/in",true]"#));
    let requests = h.net.take_requests();
    assert_eq!(header(&requests[0], "Authorization").as_deref(), Some("Basic x"));
    let last = requests.last().unwrap();
    assert_eq!(header(last, "Origin").as_deref(), Some(ORIGIN));
    // The `Authorization` header does not go to another origin.
    assert_eq!(header(last, "Authorization"), None);
    // A redirect from another origin to a third origin: the `Origin` header is `null`.
    h.net.respond("GET", &format!("{OTHER}/hop"), ScriptedResponse::redirect(302, "http://third.test/end").header("Access-Control-Allow-Origin", ORIGIN));
    h.net.respond("GET", "http://third.test/end", json("7").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(run(&mut h, &format!("return await (await fetch('{OTHER}/hop')).json();")), "7");
    assert_eq!(header(h.net.take_requests().last().unwrap(), "Origin").as_deref(), Some("null"));
}

#[test]
fn a_signal_aborts_a_request() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/slow"), json("1"));
    // The signal is aborted before the call: no request starts.
    assert_eq!(run(&mut h, "const c = new AbortController(); c.abort(); try { await fetch('/slow', { signal: c.signal }); } catch (e) { return [e.name, e instanceof DOMException]; }"), r#"["AbortError",true]"#);
    assert!(h.net.take_requests().is_empty());
    // The signal is aborted in the same task as the call: the page cancels the request.
    assert_eq!(run(&mut h, "const c = new AbortController(); const p = fetch('/slow', { signal: c.signal }); c.abort(new Error('mine')); try { await p; } catch (e) { return e.message; }"), r#""mine""#);
    assert_eq!(h.net.take_requests().len(), 1);
    assert!(!h.page.is_loading());
    // A request that fails gives a TypeError.
    h.net.respond("GET", &format!("{ORIGIN}/down"), ScriptedResponse::error("connection refused"));
    assert_eq!(run(&mut h, "try { await fetch('/down'); } catch (e) { return [e.name, e.message.includes('connection refused')]; }"), r#"["TypeError",true]"#);
}

#[test]
fn data_urls_and_blob_urls_need_no_network() {
    let mut h = page();
    let out = run(&mut h, "const r = await fetch('data:text/plain;base64,aGVsbG8='); return [r.status, r.type, r.headers.get('content-type'), await r.text()];");
    assert_eq!(out, r#"[200,"basic","text/plain","hello"]"#);
    let out = run(
        &mut h,
        "const url = URL.createObjectURL(new Blob(['{\"a\":', '2}'], { type: 'application/json' }));
         const r = await fetch(url);
         const value = await r.json();
         URL.revokeObjectURL(url);
         let gone = false;
         try { await fetch(url); } catch { gone = true; }
         return [url.startsWith('blob:http://portal.test/'), r.headers.get('content-type'), r.headers.get('content-length'), value.a, gone];",
    );
    assert_eq!(out, r#"[true,"application/json","7",2,true]"#);
    fails(&mut h, "await fetch('about:blank');");
    assert!(h.net.take_requests().is_empty());
}

#[test]
fn the_classes_of_fetch_follow_the_standard() {
    let mut h = page();
    // Headers: names without case, combined values, the order of the iteration, and the checks.
    let out = run(
        &mut h,
        "const h = new Headers([['B', '2'], ['a', '1']]); h.append('b', '3'); h.append('Set-Cookie', 'x=1'); h.append('set-cookie', 'y=2');
         const first = [h.get('b'), h.has('A'), [...h.keys()], h.getSetCookie()];
         h.set('B', '9'); h.delete('a');
         let bad = 0;
         for (const f of [() => h.append('bad name', '1'), () => h.append('a', 'x\\ny'), () => new Headers([['a']]), () => new Headers(5)]) { try { f(); } catch (e) { if (e instanceof TypeError) bad++; } }
         return [first, [...h], bad, new Headers({ 'X-A': ' padded ' }).get('x-a')];",
    );
    assert_eq!(out, r#"[["2, 3",true,["a","b","set-cookie","set-cookie"],["x=1","y=2"]],[["b","9"],["set-cookie","x=1"],["set-cookie","y=2"]],4,"padded"]"#);
    // A request drops the headers that a script cannot set.
    let out = run(
        &mut h,
        "const q = new Request('/a?b#c', { method: 'post', headers: { Cookie: 'a=1', 'Sec-Fetch-Mode': 'x', Host: 'h', 'X-Ok': '1' }, body: 'text', credentials: 'include', redirect: 'manual' });
         const copy = q.clone();
         const next = new Request(q, { headers: { 'X-New': '2' } });
         return [q.method, q.url, [...q.headers], q.credentials, q.redirect, q.mode, await copy.text(), copy.bodyUsed, next.method, [...next.headers], await next.text(), q.bodyUsed, q.signal.aborted];",
    );
    assert_eq!(
        out,
        format!(r#"["POST","{ORIGIN}/a?b#c",[["content-type","text/plain;charset=UTF-8"],["x-ok","1"]],"include","manual","cors","text",true,"POST",[["x-new","2"]],"text",true,false]"#)
    );
    // Response: the constructor, the static functions, `clone`, and a body that a script reads one time.
    let out = run(
        &mut h,
        "const r = new Response('{\"a\":1}', { status: 201, statusText: 'Made', headers: { 'X-A': '1' } });
         const c = r.clone();
         const j = Response.json({ b: 2 }, { status: 202 });
         const red = Response.redirect('/to', 301);
         let twice = '';
         await r.text();
         try { await r.text(); } catch (e) { twice = e.name; }
         let range = '';
         try { new Response('', { status: 99 }); } catch (e) { range = e.name; }
         let nobody = '';
         try { new Response('x', { status: 204 }); } catch (e) { nobody = e.name; }
         return [r.status, r.ok, r.statusText, r.type, r.headers.get('content-type'), (await c.json()).a, twice, j.status, j.headers.get('content-type'), (await j.json()).b,
                 red.status, red.headers.get('location'), Response.error().type, Response.error().status, range, nobody, r.body instanceof ReadableStream, (await new Response(new Uint8Array([1, 2])).bytes()).length,
                 (await new Response('a=1&b=2', { headers: { 'Content-Type': 'application/x-www-form-urlencoded' } }).formData()).get('b'),
                 (await new Response('hi', { headers: { 'Content-Type': 'Text/Plain; Charset=x' } }).blob()).type];",
    );
    assert_eq!(
        out,
        format!(r#"[201,true,"Made","default","text/plain;charset=UTF-8",1,"TypeError",202,"application/json",2,301,"{ORIGIN}/to","error",0,"RangeError","TypeError",true,2,"2","text/plain;charset=x"]"#)
    );
}
