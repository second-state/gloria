//! Referrer Policy: the `Referrer-Policy` header of a document, `<meta name=referrer>`, the `referrerpolicy`
//! attribute, and the `referrerPolicy` option of `fetch`.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const OTHER: &str = "http://other.test";
/// The URL of the document of the tests.
const DOC: &str = "http://portal.test/dir/page?q=1";

/// A page whose document has the header `Referrer-Policy: policy` (no header for an empty text) and the HTML `body`.
fn page_with(policy: &str, body: &str) -> Harness {
    let mut h = empty();
    let mut response = ScriptedResponse::html(&format!("<!doctype html>{body}"));
    if !policy.is_empty() {
        response = response.header("Referrer-Policy", policy);
    }
    h.net.respond("GET", DOC, response);
    for path in ["/same", "/a.js", "/a.css", "/a.png", "/next", "/frame"] {
        for origin in [ORIGIN, OTHER] {
            h.net.respond("GET", &format!("{origin}{path}"), ScriptedResponse::new(200, "text/plain", b"").header("Access-Control-Allow-Origin", "*"));
        }
    }
    h.page.navigate(&format!("{DOC}#frag"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The `Referer` header of the last request for a URL: `-` for no header.
fn referer(h: &Harness, url: &str) -> String {
    let requests = h.net.requests();
    let r = requests.iter().rev().find(|r| r.url == url).unwrap_or_else(|| panic!("no request for {url}"));
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("referer")).map_or("-".to_string(), |(_, v)| v.clone())
}

/// The `Referer` headers of a `fetch` to the same origin and to another origin.
fn fetched(h: &mut Harness, init: &str) -> (String, String) {
    h.net.take_requests();
    eval(h, &format!("fetch('/same', {init}); fetch('{OTHER}/same', {init}); 0"));
    (referer(h, &format!("{ORIGIN}/same")), referer(h, &format!("{OTHER}/same")))
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[test]
fn the_default_policy_gives_the_origin_to_another_origin() {
    let mut h = page_with("", "");
    assert_eq!(fetched(&mut h, "{}"), pair(DOC, "http://portal.test/"));
    assert_eq!(eval(&mut h, "new Request('/same').referrerPolicy"), "");
}

#[test]
fn the_header_of_the_document_sets_the_policy() {
    for (policy, same, other) in [
        ("no-referrer", "-", "-"),
        ("no-referrer-when-downgrade", DOC, DOC),
        ("same-origin", DOC, "-"),
        ("origin", "http://portal.test/", "http://portal.test/"),
        ("strict-origin", "http://portal.test/", "http://portal.test/"),
        ("origin-when-cross-origin", DOC, "http://portal.test/"),
        ("strict-origin-when-cross-origin", DOC, "http://portal.test/"),
        ("unsafe-url", DOC, DOC),
        // The last token that the page knows decides. A value without a known token changes nothing.
        ("no-referrer, unsafe-url", DOC, DOC),
        ("unsafe-url, no-such-policy", DOC, DOC),
        ("Unsafe-URL ,", DOC, DOC),
        ("never", DOC, "http://portal.test/"),
    ] {
        let mut h = page_with(policy, "");
        assert_eq!(fetched(&mut h, "{}"), pair(same, other), "the policy {policy}");
    }
}

#[test]
fn a_meta_element_sets_the_policy() {
    let mut h = page_with("unsafe-url", "<meta name=referrer content=origin>");
    assert_eq!(fetched(&mut h, "{}"), pair("http://portal.test/", "http://portal.test/"));
    // The legacy values of the element, and a value that is not a policy.
    let mut h = page_with("", "<meta name=referrer content=never>");
    assert_eq!(fetched(&mut h, "{}"), pair("-", "-"));
    let mut h = page_with("", "<meta name=referrer content=always>");
    assert_eq!(fetched(&mut h, "{}"), pair(DOC, DOC));
    let mut h = page_with("origin", "<meta name=referrer content=no-such-policy>");
    assert_eq!(fetched(&mut h, "{}"), pair("http://portal.test/", "http://portal.test/"));
    // A script adds the element.
    let mut h = page_with("", "");
    eval(&mut h, "const m = document.createElement('meta'); m.name = 'referrer'; m.content = 'same-origin'; document.head.append(m); 0");
    assert_eq!(fetched(&mut h, "{}"), pair(DOC, "-"));
}

#[test]
fn the_option_of_fetch_sets_the_policy_of_one_request() {
    let mut h = page_with("no-referrer", "");
    assert_eq!(fetched(&mut h, "{ referrerPolicy: 'unsafe-url' }"), pair(DOC, DOC));
    assert_eq!(fetched(&mut h, "{ referrerPolicy: 'origin' }"), pair("http://portal.test/", "http://portal.test/"));
    assert_eq!(fetched(&mut h, "{ referrerPolicy: '' }"), pair("-", "-"));
    let mut h = page_with("", "");
    assert_eq!(fetched(&mut h, "{ referrerPolicy: 'same-origin' }"), pair(DOC, "-"));
    assert_eq!(fetched(&mut h, "{ referrerPolicy: 'no-referrer' }"), pair("-", "-"));
    assert_eq!(fetched(&mut h, "{ referrer: '' }"), pair("-", "-"));
    // A referrer of the script: a URL of the origin of the document.
    assert_eq!(fetched(&mut h, "{ referrer: '/else?x#f' }"), pair("http://portal.test/else?x", "http://portal.test/"));
    assert_eq!(fetched(&mut h, "{ referrer: '/else?x', referrerPolicy: 'unsafe-url' }"), pair("http://portal.test/else?x", "http://portal.test/else?x"));
    assert_eq!(eval(&mut h, "(() => { try { new Request('/same', { referrerPolicy: 'never' }); return 'no error'; } catch (e) { return e.name; } })()"), "TypeError");
    // `XMLHttpRequest` and a beacon have the policy of the document.
    let mut h = page_with("origin", "");
    eval(&mut h, &format!("const x = new XMLHttpRequest(); x.open('GET', '/same'); x.send(); navigator.sendBeacon('{OTHER}/same', 'b'); 0"));
    assert_eq!(referer(&h, &format!("{ORIGIN}/same")), "http://portal.test/");
    assert_eq!(referer(&h, &format!("{OTHER}/same")), "http://portal.test/");
}

#[test]
fn the_requests_of_the_elements_have_the_policy_of_the_document() {
    let h = page_with(
        "no-referrer",
        &format!("<link rel=stylesheet href='{OTHER}/a.css'><script src='{OTHER}/a.js'></script><img src='{OTHER}/a.png'><iframe src='{OTHER}/frame'></iframe>"),
    );
    for path in ["/a.css", "/a.js", "/a.png", "/frame"] {
        assert_eq!(referer(&h, &format!("{OTHER}{path}")), "-", "{path}");
    }
    let h = page_with(
        "unsafe-url",
        &format!("<link rel=stylesheet href='{OTHER}/a.css'><script src='{OTHER}/a.js'></script><img src='{OTHER}/a.png'><iframe src='{OTHER}/frame'></iframe>"),
    );
    for path in ["/a.css", "/a.js", "/a.png", "/frame"] {
        assert_eq!(referer(&h, &format!("{OTHER}{path}")), DOC, "{path}");
    }
}

#[test]
fn the_referrerpolicy_attribute_sets_the_policy_of_one_element() {
    let mut h = page_with(
        "no-referrer",
        &format!(
            "<link rel=stylesheet href='{OTHER}/a.css' referrerpolicy=origin><script src='{OTHER}/a.js' referrerpolicy=unsafe-url></script>
             <img src='{OTHER}/a.png' referrerpolicy=origin><iframe src='{OTHER}/frame' referrerpolicy=unsafe-url></iframe><img id=i referrerpolicy=bad>"
        ),
    );
    assert_eq!(referer(&h, &format!("{OTHER}/a.css")), "http://portal.test/");
    assert_eq!(referer(&h, &format!("{OTHER}/a.js")), DOC);
    assert_eq!(referer(&h, &format!("{OTHER}/a.png")), "http://portal.test/");
    assert_eq!(referer(&h, &format!("{OTHER}/frame")), DOC);
    // The IDL attribute gives only a known policy.
    assert_eq!(
        eval(&mut h, "const i = document.getElementById('i'); const was = i.referrerPolicy; i.referrerPolicy = 'ORIGIN'; JSON.stringify([was, i.referrerPolicy, i.getAttribute('referrerpolicy'), document.querySelector('script[src]').referrerPolicy, 'referrerPolicy' in document.createElement('a')])"),
        r#"["","origin","ORIGIN","unsafe-url",true]"#
    );
}

#[test]
fn a_navigation_has_the_policy_of_the_document_or_of_the_link() {
    for (policy, link, want_header, want_referrer) in [
        ("", "", "http://portal.test/", "http://portal.test/"),
        ("unsafe-url", "", DOC, DOC),
        ("no-referrer", "", "-", ""),
        ("no-referrer", "referrerpolicy=unsafe-url", DOC, DOC),
        ("unsafe-url", "rel='nofollow NoReferrer'", "-", ""),
        ("unsafe-url", "referrerpolicy=origin", "http://portal.test/", "http://portal.test/"),
    ] {
        let mut h = page_with(policy, &format!("<a id=a href='{OTHER}/next' {link}>next</a>"));
        h.net.respond("GET", &format!("{OTHER}/next"), ScriptedResponse::html("<!doctype html><p>next</p>"));
        eval(&mut h, "document.getElementById('a').click(); 0");
        assert_eq!(referer(&h, &format!("{OTHER}/next")), want_header, "the policy '{policy}' and the link '{link}'");
        assert_eq!(eval(&mut h, "location.origin + ' ' + document.referrer"), format!("{OTHER} {want_referrer}"), "the policy '{policy}' and the link '{link}'");
    }
    // `location.href` of a script.
    let mut h = page_with("same-origin", "");
    h.net.respond("GET", &format!("{OTHER}/next"), ScriptedResponse::html("<!doctype html><p>next</p>"));
    eval(&mut h, &format!("location.href = '{OTHER}/next'; 0"));
    assert_eq!(referer(&h, &format!("{OTHER}/next")), "-");
}

/// The policy of a document is not the policy of the next document.
#[test]
fn a_new_document_starts_with_the_default_policy() {
    let mut h = page_with("no-referrer", "<meta name=referrer content=no-referrer>");
    h.net.respond("GET", &format!("{ORIGIN}/next"), ScriptedResponse::html("<!doctype html><p>next</p>"));
    eval(&mut h, "location.href = '/next'; 0");
    assert_eq!(eval(&mut h, "location.pathname"), "/next");
    h.net.take_requests();
    eval(&mut h, &format!("fetch('{OTHER}/same'); fetch('/same'); 0"));
    assert_eq!(referer(&h, &format!("{OTHER}/same")), "http://portal.test/");
    assert_eq!(referer(&h, &format!("{ORIGIN}/same")), "http://portal.test/next");
}

/// A worker sends the URL of its script as the referrer, with the default policy.
#[test]
fn a_worker_has_the_default_policy() {
    let mut h = page_with("no-referrer", "");
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), ScriptedResponse::new(200, "text/javascript", format!("fetch('/same'); fetch('{OTHER}/same');").as_bytes()));
    h.net.take_requests();
    eval(&mut h, "new Worker('/w.js'); 0");
    for _ in 0..10 {
        h.settle();
    }
    assert_eq!(referer(&h, &format!("{ORIGIN}/same")), "http://portal.test/w.js");
    assert_eq!(referer(&h, &format!("{OTHER}/same")), "http://portal.test/");
}
