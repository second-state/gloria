//! Mixed content, the blocked ports, and the checks of a response (`X-Content-Type-Options`,
//! `Cross-Origin-Resource-Policy`).

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use policies::*;

const SECURE: &str = "https://a.test/";

fn secure(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    open(SECURE, doc(body), files)
}

#[test]
fn a_secure_page_loads_no_code_with_http() {
    for body in [
        "<script src=http://b.test/r></script>",
        "<script type=module src=http://b.test/r></script>",
        "<link rel=stylesheet href=http://b.test/r>",
        "<iframe src=http://b.test/r></iframe>",
        "<style>@font-face { font-family: F; src: url(http://b.test/r) } p { font-family: F }</style><p>text",
        "<script>fetch('http://b.test/r').catch(() => {})</script>",
        "<script>const x = new XMLHttpRequest(); x.open('GET', 'http://b.test/r'); x.send()</script>",
        "<script>new EventSource('http://b.test/r')</script>",
        "<script>navigator.sendBeacon('http://b.test/r')</script>",
        "<script>import('http://b.test/r').catch(() => {})</script>",
        "<img srcset='http://b.test/r 1x'>",
        "<picture><source srcset=http://b.test/r><img></picture>",
        "<img src=http://192.0.2.1/r>",
        "<iframe srcdoc='<script src=http://b.test/r></script>'></iframe>",
        "<video crossorigin><track default src=http://b.test/r></video>",
        "<video src=http://192.0.2.1/r></video>",
        "<script>new Worker('data:text/javascript,fetch(\"http://b.test/r\").catch(() => {})')</script>",
        "<script>new Worker('data:text/javascript,importScripts(\"http://b.test/r\")').onerror = (e) => e.preventDefault()</script>",
    ] {
        let mut h = secure(body, &[]);
        assert_eq!(requests(&h), Vec::<String>::new(), "{body}");
        assert_eq!(console(&mut h).iter().filter(|l| l.contains("mixed content")).count(), 1, "{body}");
        // A page with HTTP has no such rule.
        let h = page("", body, &[]);
        assert_eq!(requests(&h).len(), 1, "{body}");
    }
}

#[test]
fn the_page_upgrades_an_image() {
    for body in ["<img src=http://b.test/i.svg>", "<input type=image src=http://b.test/i.svg>", "<style>body { background: url(http://b.test/i.svg) }</style>", "<video poster=http://b.test/i.svg></video>", "<video src=http://b.test/i.svg></video>", "<audio><source src=http://b.test/i.svg></audio>", "<svg><image href=http://b.test/i.svg /></svg>", "<svg><image xlink:href=http://b.test/i.svg /></svg>"] {
        let mut h = secure(body, &[("https://b.test/i.svg", svg())]);
        assert_eq!(requests(&h), ["https://b.test/i.svg"], "{body}");
        assert_eq!(console(&mut h), Vec::<String>::new(), "{body}");
    }
    // `block-all-mixed-content` takes the upgrade away.
    let h = open(SECURE, with_policy(doc("<img src=http://b.test/i.svg>"), "block-all-mixed-content"), &[]);
    assert_eq!(requests(&h), Vec::<String>::new());
}

#[test]
fn a_redirect_to_http_is_mixed_content() {
    let files = [("https://a.test/go", ScriptedResponse::redirect(302, "http://b.test/r")), ("https://b.test/r", svg()), ("http://b.test/r", js("globalThis.ran = 1").header("Access-Control-Allow-Origin", "*"))];
    for (body, last) in [
        ("<script src=/go></script>", "https://a.test/go"),
        ("<link rel=stylesheet href=/go>", "https://a.test/go"),
        ("<iframe src=/go></iframe>", "https://a.test/go"),
        ("<script>fetch('/go').catch(() => {})</script>", "https://a.test/go"),
        ("<img src=/go>", "https://b.test/r"),
    ] {
        let h = secure(body, &files);
        assert_eq!(requests(&h).last().unwrap(), last, "{body}");
    }
}

#[test]
fn what_is_not_mixed_content() {
    // This device, a navigation of the page, and a form.
    let h = secure("<script src=http://localhost:81/r></script><script src=http://127.0.0.1/r></script>", &[]);
    assert_eq!(requests(&h).len(), 2);
    for body in ["<script>location.href = 'http://b.test/r'</script>", "<form id=f action=http://b.test/r method=post></form><script>document.getElementById('f').submit()</script>", "<meta http-equiv=refresh content='0;url=http://b.test/r'>"] {
        assert_eq!(requests(&secure(body, &[])), ["http://b.test/r"], "{body}");
    }
    // A name that only looks like this device.
    for host in ["localhost.b.test", "127.0.0.1.b.test", "127.b.test"] {
        assert_eq!(requests(&secure(&format!("<script src=http://{host}/r></script>"), &[])), Vec::<String>::new(), "{host}");
    }
}

#[test]
fn a_frame_of_a_secure_page_is_secure_too() {
    // The page is secure, the frame is on this device with HTTP: its requests are mixed content.
    let h = secure("<iframe src=http://localhost/f></iframe>", &[("http://localhost/f", doc("<script src=http://b.test/r></script>"))]);
    assert_eq!(requests(&h), ["http://localhost/f"]);
    // A secure frame of a page with HTTP.
    let h = page("", "<iframe src=https://b.test/f></iframe>", &[("https://b.test/f", doc("<script src=http://b.test/r></script>"))]);
    assert_eq!(requests(&h), ["https://b.test/f"]);
}

#[test]
fn a_blocked_port_gets_no_request() {
    for body in [
        "<script src=http://b.test:25/r></script>",
        "<link rel=stylesheet href=http://b.test:25/r>",
        "<img src=http://b.test:25/r>",
        "<iframe src=http://b.test:25/r></iframe>",
        "<script>fetch('http://b.test:25/r').catch(() => {})</script>",
        "<script>navigator.sendBeacon('http://b.test:25/r')</script>",
        "<script>new EventSource('http://b.test:25/r')</script>",
        "<script>location.href = 'http://b.test:25/r'</script>",
        "<form id=f action=http://b.test:25/r method=post></form><script>document.getElementById('f').submit()</script>",
        "<img src=/go>",
        "<script>fetch('/go').catch(() => {})</script>",
        "<iframe src=/go></iframe>",
    ] {
        let h = page("", body, &[(&format!("{A}/go"), ScriptedResponse::redirect(302, "http://b.test:25/r"))]);
        assert!(!requests(&h).iter().any(|u| u.contains(":25")), "{body}: {:?}", requests(&h));
    }
    let h = page("", "<img src=http://b.test:8080/r>", &[]);
    assert_eq!(requests(&h), ["http://b.test:8080/r"]);
}

#[test]
fn nosniff_needs_the_type_of_the_resource() {
    let sent = |mime: &str, option: &str, text: &str| {
        let r = ScriptedResponse::new(200, mime, text.as_bytes());
        if option.is_empty() { r } else { r.header("X-Content-Type-Options", option) }
    };
    for (mime, option, ok) in [("text/plain", "", true), ("text/plain", "nosniff", false), ("text/javascript", "nosniff", true), ("text/plain", "none", true), ("text/html", "NOSNIFF", false)] {
        let mut h = page("", "<script src=/a.js></script>", &[(&format!("{A}/a.js"), sent(mime, option, "globalThis.ran = 1"))]);
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), if ok { "1" } else { "null" }, "{mime} {option}");
        assert_eq!(console(&mut h).iter().any(|l| l.contains("nosniff")), !ok, "{mime} {option}");
    }
    for (mime, option, ok) in [("text/css", "nosniff", true), ("text/plain", "nosniff", false)] {
        let mut h = page("", "<link rel=stylesheet href=/a.css onload='globalThis.e = 1' onerror='globalThis.e = 2'>", &[(&format!("{A}/a.css"), sent(mime, option, "body { color: rgb(1, 2, 3) }"))]);
        assert_eq!(eval(&mut h, "return getComputedStyle(document.body).color === 'rgb(1, 2, 3)'"), ok.to_string(), "{mime} {option}");
        assert_eq!(eval(&mut h, "return e"), if ok { "1" } else { "2" });
    }
    // An image has no check, and a worker needs the type always.
    let mut h = page("", "<img id=i src=/i>", &[(&format!("{A}/i"), svg().header("X-Content-Type-Options", "nosniff"))]);
    assert_eq!(eval(&mut h, "return document.getElementById('i').naturalWidth"), "10");
    let mut h = page("", "<script>globalThis.out = []; new Worker('/w').onerror = () => out.push('error')</script>", &[(&format!("{A}/w"), sent("text/plain", "nosniff", "1"))]);
    assert_eq!(eval(&mut h, "return out"), r#"["error"]"#);
}

#[test]
fn cross_origin_resource_policy() {
    let image = |value: &str| svg().header("Cross-Origin-Resource-Policy", value);
    for (value, ok) in [("same-origin", false), ("same-site", false), ("cross-origin", true), ("x", true)] {
        let mut h = page("", "<img id=i src=http://b.test/i.svg>", &[(&format!("{B}/i.svg"), image(value))]);
        assert_eq!(eval(&mut h, "return document.getElementById('i').naturalWidth"), if ok { "10" } else { "0" }, "{value}");
        let mut h = page("", "", &[(&format!("{B}/r"), doc("").header("Cross-Origin-Resource-Policy", value))]);
        eval(&mut h, "globalThis.out = ''; fetch('http://b.test/r', { mode: 'no-cors' }).then((r) => { out = r.type; }, (e) => { out = e.name; })");
        assert_eq!(eval(&mut h, "return out"), if ok { r#""opaque""# } else { r#""TypeError""# }, "{value}");
        let mut h = page("", "<script src=http://b.test/a.js></script>", &[(&format!("{B}/a.js"), js("globalThis.ran = 1").header("Cross-Origin-Resource-Policy", value))]);
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), if ok { "1" } else { "null" }, "{value}");
    }
    let mut h = page("", "<img id=i src=/i.svg>", &[(&format!("{A}/i.svg"), image("same-origin"))]);
    assert_eq!(eval(&mut h, "return document.getElementById('i').naturalWidth"), "10");
    // A redirect has the check too.
    let go = ScriptedResponse::redirect(302, "http://a.test/i.svg").header("Cross-Origin-Resource-Policy", "same-origin");
    let mut h = page("", "<img id=i src=http://b.test/go>", &[(&format!("{B}/go"), go), (&format!("{A}/i.svg"), svg())]);
    assert_eq!(eval(&mut h, "return document.getElementById('i').naturalWidth"), "0");
    // A response with CORS has no check.
    let mut h = page("", "", &[(&format!("{B}/r"), doc("").header("Cross-Origin-Resource-Policy", "same-origin").header("Access-Control-Allow-Origin", "*"))]);
    eval(&mut h, "globalThis.out = ''; fetch('http://b.test/r').then((r) => { out = r.type; }, (e) => { out = e.name; })");
    assert_eq!(eval(&mut h, "return out"), r#""cors""#);
}
