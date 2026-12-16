//! Subresource Integrity: the `integrity` attribute of `script` and of `link rel=stylesheet`, the `integrity`
//! option of `fetch`, and the CORS mode of the `crossorigin` attribute.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const SCRIPT: &str = "globalThis.ran = (globalThis.ran || 0) + 1;";
const SCRIPT_256: &str = "sha256-6ak83Kches850XtWueYdQLLKZuripAfJd/UFB1jNJGE=";
const SCRIPT_384: &str = "sha384-HtFdHvdD/0BJrDhS9nUMrN/940BmF+HIXREzPeqiNRNTO7AVPJra/Ncm8B+evIH0";
const SCRIPT_512: &str = "sha512-Ntfx+IMnpNQkGCh4NdN1nxImGUWOR+/VC62MwzeQv8uNE9t8g4xBjNeBufiNLP0pN/R7dZvTYiewuDfdp8ZPEQ==";
const CSS: &str = "#a { color: rgb(1, 2, 3) }";
const CSS_256: &str = "sha256-Bf8/rHDCsFgfLKiOejHahm+TTG1XsYGXXIi08u3P1CI=";
const HELLO_256: &str = "sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ=";
const HELLO_384: &str = "sha384-WeF0h3dEjGnea4ANejO7+5/xtGPkQ1TDVTvNucZm+pASWjx5+QOXvfX2oT3oKGhP";
const HELLO_512: &str = "sha512-m3HSJL1i83hdltRq0+o9czGb+8KJDKra4t/3JRlnPKcjI8PZm6XBHXx6zG4UuMXaDEZjR1wuXDre9G9zvN7AQw==";
/// A digest of other bytes.
const WRONG_256: &str = "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
/// Another origin of the same site: a cookie of the site goes to it.
const OTHER: &str = "http://cdn.portal.test";

fn js() -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", SCRIPT.as_bytes())
}

fn css() -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", CSS.as_bytes())
}

/// A page with the events of the elements in `events`.
fn page() -> Harness {
    let h = harness("<!doctype html><p id=a>text</p><script>globalThis.events = []; globalThis.ran = 0;
        globalThis.add = (tag, attrs) => { const e = document.createElement(tag); for (const k in attrs) e.setAttribute(k, attrs[k]);
          e.onload = () => events.push('load ' + attrs.id); e.onerror = () => events.push('error ' + attrs.id); document.head.append(e); };
        globalThis.color = () => getComputedStyle(document.getElementById('a')).color;</script>");
    h.net.take_requests();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

fn run(h: &mut Harness, body: &str) -> String {
    eval(h, &format!("globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = JSON.stringify(v); }}, (e) => {{ result = 'error ' + (e && e.name); }}); 0"));
    h.page.eval("result").unwrap()
}

fn add_script(h: &mut Harness, id: &str, src: &str, more: &str) {
    eval(h, &format!("add('script', {{ id: '{id}', src: '{src}', {more} }}); 0"));
}

fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|l| l.level == gloria::page::LogLevel::Error).map(|l| l.text).collect()
}

fn header(h: &Harness, url: &str, name: &str) -> Option<String> {
    let requests = h.net.requests();
    let r = requests.iter().rev().find(|r| r.url == url).unwrap_or_else(|| panic!("no request for {url}"));
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

#[test]
fn a_script_runs_only_if_its_bytes_have_the_digest() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), js());
    add_script(&mut h, "good", "/a.js", &format!("integrity: '{SCRIPT_256}'"));
    add_script(&mut h, "bad", "/a.js", &format!("integrity: '{WRONG_256}'"));
    add_script(&mut h, "good384", "/a.js", &format!("integrity: '{SCRIPT_384}'"));
    add_script(&mut h, "good512", "/a.js", &format!("integrity: '  {SCRIPT_512}  '"));
    assert_eq!(eval(&mut h, "JSON.stringify([ran, events])"), r#"[3,["load good","error bad","load good384","load good512"]]"#);
    assert!(errors(&mut h).iter().any(|l| l.contains("integrity")), "the console log names the failed check");
}

#[test]
fn the_strongest_algorithm_of_the_metadata_decides() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), js());
    // One of two digests of the strongest algorithm is sufficient. A weaker digest that is correct does not help.
    add_script(&mut h, "two", "/a.js", &format!("integrity: '{WRONG_256} {SCRIPT_256}'"));
    add_script(&mut h, "weak", "/a.js", &format!("integrity: '{SCRIPT_256} sha512-AAAA'"));
    add_script(&mut h, "strong", "/a.js", &format!("integrity: '{WRONG_256} {SCRIPT_512}'"));
    // Metadata without a known algorithm is no metadata. An option after `?` is not a part of the digest.
    add_script(&mut h, "unknown", "/a.js", "integrity: 'md5-AAAA sha1-BBBB nothing'");
    add_script(&mut h, "option", "/a.js", &format!("integrity: '{SCRIPT_256}?ct=text'"));
    add_script(&mut h, "case", "/a.js", &format!("integrity: 'SHA256{}'", &SCRIPT_256[6..]));
    assert_eq!(eval(&mut h, "JSON.stringify([ran, events])"), r#"[5,["load two","error weak","load strong","load unknown","load option","load case"]]"#);
}

#[test]
fn a_script_of_another_origin_needs_cors_for_integrity() {
    let mut h = page();
    h.net.respond("GET", &format!("{OTHER}/plain.js"), js());
    h.net.respond("GET", &format!("{OTHER}/open.js"), js().header("Access-Control-Allow-Origin", "*"));
    h.net.respond("GET", &format!("{OTHER}/mine.js"), js().header("Access-Control-Allow-Origin", ORIGIN).header("Access-Control-Allow-Credentials", "true"));
    h.net.respond("GET", &format!("{OTHER}/theirs.js"), js().header("Access-Control-Allow-Origin", "http://else.test"));
    eval(&mut h, "document.cookie = 'c=1; Domain=portal.test'; 0");
    let integrity = format!("integrity: '{SCRIPT_256}'");
    // No `crossorigin` attribute: the response is opaque, and an opaque response has no integrity.
    add_script(&mut h, "opaque", &format!("{OTHER}/plain.js"), &integrity);
    assert_eq!(header(&h, &format!("{OTHER}/plain.js"), "Origin"), None);
    assert_eq!(header(&h, &format!("{OTHER}/plain.js"), "Cookie").as_deref(), Some("c=1"));
    add_script(&mut h, "nocors", &format!("{OTHER}/plain.js"), &format!("{integrity}, crossorigin: ''"));
    add_script(&mut h, "open", &format!("{OTHER}/open.js"), &format!("{integrity}, crossorigin: 'anonymous'"));
    assert_eq!(header(&h, &format!("{OTHER}/open.js"), "Origin").as_deref(), Some(ORIGIN));
    assert_eq!(header(&h, &format!("{OTHER}/open.js"), "Cookie"), None, "the mode anonymous sends no cookie to another origin");
    add_script(&mut h, "theirs", &format!("{OTHER}/theirs.js"), &format!("{integrity}, crossorigin: 'anonymous'"));
    add_script(&mut h, "mine", &format!("{OTHER}/mine.js"), &format!("{integrity}, crossorigin: 'use-credentials'"));
    assert_eq!(header(&h, &format!("{OTHER}/mine.js"), "Cookie").as_deref(), Some("c=1"));
    // With credentials, `*` is not sufficient.
    add_script(&mut h, "star", &format!("{OTHER}/open.js"), &format!("{integrity}, crossorigin: 'use-credentials'"));
    // Without `integrity`, a script of another origin runs as before; with `crossorigin`, it needs the CORS check.
    add_script(&mut h, "classic", &format!("{OTHER}/plain.js"), "async: ''");
    add_script(&mut h, "checked", &format!("{OTHER}/plain.js"), "crossorigin: ''");
    assert_eq!(
        eval(&mut h, "JSON.stringify([ran, events])"),
        r#"[3,["error opaque","error nocors","load open","error theirs","load mine","error star","load classic","error checked"]]"#
    );
}

/// Two headers with one name are one value, and that value is no origin.
#[test]
fn two_headers_of_cors_permit_nothing() {
    let mut h = page();
    let allow = "Access-Control-Allow-Origin";
    h.net.respond("GET", &format!("{OTHER}/two.js"), js().header(allow, ORIGIN).header(allow, "http://else.test"));
    h.net.respond("GET", &format!("{OTHER}/star.js"), js().header(allow, "*").header(allow, "*"));
    let credentials = "Access-Control-Allow-Credentials";
    h.net.respond("GET", &format!("{OTHER}/both.js"), js().header(allow, ORIGIN).header(credentials, "true").header(credentials, "true"));
    add_script(&mut h, "two", &format!("{OTHER}/two.js"), "crossorigin: ''");
    add_script(&mut h, "star", &format!("{OTHER}/star.js"), "crossorigin: ''");
    add_script(&mut h, "both", &format!("{OTHER}/both.js"), "crossorigin: 'use-credentials'");
    assert_eq!(eval(&mut h, "JSON.stringify([ran, events])"), r#"[0,["error two","error star","error both"]]"#);
}

#[test]
fn a_redirect_to_another_origin_needs_cors_for_integrity() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/moved.js"), ScriptedResponse::redirect(302, &format!("{OTHER}/plain.js")));
    h.net.respond("GET", &format!("{OTHER}/plain.js"), js());
    add_script(&mut h, "moved", "/moved.js", &format!("integrity: '{SCRIPT_256}'"));
    assert_eq!(eval(&mut h, "JSON.stringify([ran, events])"), r#"[0,["error moved"]]"#);
}

#[test]
fn a_script_in_the_text_of_the_document_has_the_check() {
    let mut h = common::empty();
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), js());
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/"),
        ScriptedResponse::html(&format!(
            "<!doctype html><script>globalThis.events = []; globalThis.ran = 0;</script>
             <script src='/a.js' integrity='{SCRIPT_256}' onload=\"events.push('load 1')\" onerror=\"events.push('error 1')\"></script>
             <script src='/a.js' integrity='{WRONG_256}' onload=\"events.push('load 2')\" onerror=\"events.push('error 2')\"></script>
             <script src='data:text/javascript,globalThis.ran += 10;' integrity='{WRONG_256}' onerror=\"events.push('error 3')\"></script>
             <script type=module src='/a.js' integrity='{WRONG_256}' onerror=\"events.push('error 4')\"></script>
             <script type=module src='/a.js' integrity='{SCRIPT_256}' onload=\"events.push('load 5')\"></script>"
        )),
    );
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    assert_eq!(eval(&mut h, "JSON.stringify([ran, events])"), r#"[2,["load 1","error 2","error 3","error 4","load 5"]]"#);
}

#[test]
fn a_style_sheet_applies_only_if_its_bytes_have_the_digest() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/a.css"), css());
    h.net.respond("GET", &format!("{OTHER}/a.css"), css());
    h.net.respond("GET", &format!("{OTHER}/open.css"), css().header("Access-Control-Allow-Origin", "*"));
    eval(&mut h, &format!("add('link', {{ id: 'bad', rel: 'stylesheet', href: '/a.css', integrity: '{WRONG_256}' }}); 0"));
    eval(&mut h, &format!("add('link', {{ id: 'opaque', rel: 'stylesheet', href: '{OTHER}/a.css', integrity: '{CSS_256}' }}); 0"));
    assert_eq!(eval(&mut h, "JSON.stringify([color(), events])"), r#"["rgb(0, 0, 0)",["error bad","error opaque"]]"#);
    eval(&mut h, &format!("events.length = 0; add('link', {{ id: 'open', rel: 'stylesheet', href: '{OTHER}/open.css', integrity: '{CSS_256}', crossorigin: '' }}); 0"));
    assert_eq!(eval(&mut h, "JSON.stringify([color(), events])"), r#"["rgb(1, 2, 3)",["load open"]]"#);
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/a.css"), css());
    eval(&mut h, &format!("add('link', {{ id: 'good', rel: 'stylesheet', href: '/a.css', integrity: '{CSS_256}' }}); 0"));
    assert_eq!(eval(&mut h, "JSON.stringify([color(), events])"), r#"["rgb(1, 2, 3)",["load good"]]"#);
}

#[test]
fn fetch_rejects_a_body_without_the_digest() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/hello"), ScriptedResponse::new(200, "text/plain", b"hello"));
    h.net.respond("GET", &format!("{OTHER}/hello"), ScriptedResponse::new(200, "text/plain", b"hello"));
    h.net.respond("GET", &format!("{OTHER}/open"), ScriptedResponse::new(200, "text/plain", b"hello").header("Access-Control-Allow-Origin", "*"));
    let got = run(
        &mut h,
        &format!(
            "const get = (url, init) => fetch(url, init).then((r) => r.text(), (e) => e.name);
             return [await get('/hello', {{ integrity: '{HELLO_256}' }}), await get('/hello', {{ integrity: '{HELLO_384}' }}), await get('/hello', {{ integrity: '{HELLO_512}' }}),
               await get('/hello', {{ integrity: '{WRONG_256}' }}), await get('/hello', {{ integrity: '{WRONG_256} {HELLO_256}' }}), await get('/hello', {{ integrity: '{HELLO_256} sha512-AAAA' }}),
               await get('/hello', {{ integrity: 'md5-AAAA' }}), await get(new Request('/hello', {{ integrity: '{WRONG_256}' }})), new Request('/hello', {{ integrity: 'x' }}).integrity,
               await get('{OTHER}/open', {{ integrity: '{HELLO_256}' }}), await get('{OTHER}/open', {{ integrity: '{WRONG_256}' }}),
               await fetch('{OTHER}/hello', {{ mode: 'no-cors', integrity: '{HELLO_256}' }}).then((r) => r.type, (e) => e.name),
               await get('data:text/plain,hello', {{ integrity: '{HELLO_256}' }}), await get('data:text/plain,hello', {{ integrity: '{WRONG_256}' }})];"
        ),
    );
    assert_eq!(got, r#"["hello","hello","hello","TypeError","hello","TypeError","hello","TypeError","x","hello","TypeError","TypeError","hello","TypeError"]"#);
}

/// With `integrity`, the promise of `fetch` waits for the body: a script must not get the response, its status,
/// or its headers of a body that fails the check.
#[test]
fn fetch_with_integrity_gives_no_response_before_the_check() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/hello"), ScriptedResponse::new(200, "text/plain", b"hello").header("X-Secret", "1"));
    let got = run(&mut h, &format!("let seen = 'none'; const p = fetch('/hello', {{ integrity: '{WRONG_256}' }}).then((r) => {{ seen = r.headers.get('x-secret'); }}, (e) => e.name); return [await p, seen];"));
    assert_eq!(got, r#"["TypeError","none"]"#);
}

/// A worker has the same check.
#[test]
fn a_worker_has_the_check_of_fetch() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/hello"), ScriptedResponse::new(200, "text/plain", b"hello"));
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/w.js"),
        ScriptedResponse::new(
            200,
            "text/javascript",
            format!("(async () => {{ const get = (i) => fetch('/hello', {{ integrity: i }}).then((r) => r.text(), (e) => e.name); postMessage([await get('{HELLO_256}'), await get('{WRONG_256}')]); }})();").as_bytes(),
        ),
    );
    eval(&mut h, "globalThis.answer = null; new Worker('/w.js').onmessage = (e) => { answer = e.data; }; 0");
    for _ in 0..20 {
        h.settle();
    }
    assert_eq!(eval(&mut h, "JSON.stringify(answer)"), r#"["hello","TypeError"]"#);
}
