//! Fetch Metadata: the request headers `Sec-Fetch-Site`, `Sec-Fetch-Mode`, `Sec-Fetch-Dest`, and `Sec-Fetch-User`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const ORIGIN: &str = "https://portal.test";
/// Another origin of the same site.
const SITE: &str = "https://img.portal.test";
const OTHER: &str = "https://other.test";

fn open() -> ScriptedResponse {
    ScriptedResponse::new(200, "text/plain", b"").header("Access-Control-Allow-Origin", "*")
}

/// A page with the document `https://portal.test/` and the HTML `body`. Each origin answers each path of the tests.
fn page_with(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{body}")));
    for origin in [ORIGIN, SITE, OTHER, "http://plain.test", "http://localhost:8080"] {
        for path in ["/x", "/a.css", "/a.png", "/frame"] {
            h.net.respond("GET", &format!("{origin}{path}"), open());
            h.net.respond("POST", &format!("{origin}{path}"), open());
        }
        for path in ["/a.js", "/m.js"] {
            h.net.respond("GET", &format!("{origin}{path}"), ScriptedResponse::new(200, "text/javascript", b"").header("Access-Control-Allow-Origin", "*"));
        }
    }
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    for _ in 0..6 {
        h.settle();
    }
    out
}

/// The headers of the last request with a method for a URL: the site, the mode, the destination, and the user
/// (`-` for no header).
fn sent(h: &Harness, method: &str, url: &str) -> String {
    let requests = h.net.requests();
    let r = requests.iter().rev().find(|r| r.url == url && r.method == method).unwrap_or_else(|| panic!("no {method} request for {url}"));
    let one = |name: &str| {
        let all: Vec<&str> = r.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
        assert!(all.len() <= 1, "{url} has the header {name} {} times", all.len());
        all.first().map_or("-".to_string(), |v| v.to_string())
    };
    format!("{} {} {} {}", one("Sec-Fetch-Site"), one("Sec-Fetch-Mode"), one("Sec-Fetch-Dest"), one("Sec-Fetch-User"))
}

fn meta(h: &Harness, url: &str) -> String {
    sent(h, "GET", url)
}

#[test]
fn a_navigation_of_the_host_has_the_site_none() {
    let h = page_with("");
    assert_eq!(meta(&h, &format!("{ORIGIN}/")), "none navigate document ?1");
}

#[test]
fn the_requests_of_the_elements_have_their_destination() {
    let h = page_with(&format!(
        "<link rel=stylesheet href='{OTHER}/a.css'><script src='/a.js'></script><img src='{SITE}/a.png'><iframe src='{OTHER}/frame'></iframe>
         <script type=module src='{OTHER}/m.js'></script><script src='{SITE}/a.js' crossorigin></script><link rel=stylesheet href='/a.css' crossorigin=use-credentials>"
    ));
    assert_eq!(meta(&h, &format!("{OTHER}/a.css")), "cross-site no-cors style -");
    assert_eq!(meta(&h, &format!("{ORIGIN}/a.js")), "same-origin no-cors script -");
    assert_eq!(meta(&h, &format!("{SITE}/a.png")), "same-site no-cors image -");
    assert_eq!(meta(&h, &format!("{OTHER}/frame")), "cross-site navigate iframe -");
    assert_eq!(meta(&h, &format!("{OTHER}/m.js")), "cross-site cors script -");
    assert_eq!(meta(&h, &format!("{SITE}/a.js")), "same-site cors script -");
    assert_eq!(meta(&h, &format!("{ORIGIN}/a.css")), "same-origin cors style -");
}

#[test]
fn the_requests_of_a_script_have_the_mode_of_the_request() {
    let mut h = page_with("");
    eval(&mut h, &format!("fetch('/x'); fetch('{SITE}/x', {{ mode: 'no-cors' }}); fetch('{OTHER}/x', {{ method: 'PUT' }}).catch(() => 0); fetch('/a.css', {{ mode: 'same-origin' }}); 0"));
    assert_eq!(meta(&h, &format!("{ORIGIN}/x")), "same-origin cors empty -");
    assert_eq!(meta(&h, &format!("{SITE}/x")), "same-site no-cors empty -");
    assert_eq!(sent(&h, "OPTIONS", &format!("{OTHER}/x")), "cross-site cors empty -");
    assert_eq!(meta(&h, &format!("{ORIGIN}/a.css")), "same-origin same-origin empty -");
    h.net.take_requests();
    eval(&mut h, &format!("const x = new XMLHttpRequest(); x.open('POST', '{OTHER}/x'); x.send('a'); navigator.sendBeacon('/frame', 'b'); 0"));
    assert_eq!(sent(&h, "POST", &format!("{OTHER}/x")), "cross-site cors empty -");
    assert_eq!(sent(&h, "POST", &format!("{ORIGIN}/frame")), "same-origin no-cors empty -");
}

#[test]
fn a_worker_and_its_scripts_have_their_destination() {
    let mut h = page_with("");
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), ScriptedResponse::new(200, "text/javascript", format!("importScripts('{OTHER}/a.js'); fetch('{OTHER}/x');").as_bytes()));
    eval(&mut h, "new Worker('/w.js'); 0");
    assert_eq!(meta(&h, &format!("{ORIGIN}/w.js")), "same-origin same-origin worker -");
    assert_eq!(meta(&h, &format!("{OTHER}/a.js")), "cross-site no-cors script -");
    assert_eq!(meta(&h, &format!("{OTHER}/x")), "cross-site cors empty -");
}

/// A request after a redirect through another site is a request of another site.
#[test]
fn a_redirect_through_another_site_gives_the_site_cross_site() {
    let mut h = page_with("");
    h.net.respond("GET", &format!("{ORIGIN}/go"), ScriptedResponse::redirect(302, &format!("{SITE}/go")));
    h.net.respond("GET", &format!("{SITE}/go"), ScriptedResponse::redirect(302, &format!("{OTHER}/go")).header("Access-Control-Allow-Origin", "*"));
    h.net.respond("GET", &format!("{OTHER}/go"), ScriptedResponse::redirect(302, &format!("{ORIGIN}/x")).header("Access-Control-Allow-Origin", "*"));
    eval(&mut h, "fetch('/go').catch(() => 0); 0");
    assert_eq!(meta(&h, &format!("{ORIGIN}/go")), "same-origin cors empty -");
    assert_eq!(meta(&h, &format!("{SITE}/go")), "same-site cors empty -");
    assert_eq!(meta(&h, &format!("{OTHER}/go")), "cross-site cors empty -");
    assert_eq!(meta(&h, &format!("{ORIGIN}/x")), "cross-site cors empty -");
    // The same for a request of an element.
    h.net.take_requests();
    h.net.respond("GET", &format!("{ORIGIN}/i"), ScriptedResponse::redirect(302, &format!("{OTHER}/i")));
    h.net.respond("GET", &format!("{OTHER}/i"), ScriptedResponse::redirect(302, &format!("{ORIGIN}/a.png")));
    eval(&mut h, "new Image().src = '/i'; 0");
    assert_eq!(meta(&h, &format!("{ORIGIN}/i")), "same-origin no-cors image -");
    assert_eq!(meta(&h, &format!("{OTHER}/i")), "cross-site no-cors image -");
    assert_eq!(meta(&h, &format!("{ORIGIN}/a.png")), "cross-site no-cors image -");
}

/// Only a URL that is potentially trustworthy gets the headers: HTTPS, and HTTP to this device.
#[test]
fn a_url_without_tls_gets_no_header() {
    // The document has no TLS: a document with TLS does not send a request without TLS (mixed content).
    let mut h = page_with("");
    h.net.respond("GET", "http://plain.org/", ScriptedResponse::html("<!doctype html><img src='http://plain.test/a.png'><img src='http://localhost:8080/a.png'>"));
    h.page.navigate("http://plain.org/");
    eval(&mut h, "0");
    eval(&mut h, "fetch('http://plain.test/x').catch(() => 0); fetch('http://localhost:8080/x').catch(() => 0); 0");
    assert_eq!(meta(&h, "http://plain.test/a.png"), "- - - -");
    assert_eq!(meta(&h, "http://plain.test/x"), "- - - -");
    assert_eq!(meta(&h, "http://localhost:8080/a.png"), "cross-site no-cors image -");
    assert_eq!(meta(&h, "http://localhost:8080/x"), "cross-site cors empty -");
}

#[test]
fn a_navigation_of_a_document_has_its_site_and_the_user_flag() {
    // A script navigates without an action of the user.
    let mut h = page_with("");
    h.net.respond("GET", &format!("{OTHER}/next"), ScriptedResponse::html("<!doctype html><p>next</p>"));
    eval(&mut h, &format!("location.href = '{OTHER}/next'; 0"));
    assert_eq!(meta(&h, &format!("{OTHER}/next")), "cross-site navigate document -");
    // The user clicks a link.
    let mut h = page_with("<a id=a href='/next' style='display:block;width:100px;height:20px'>next</a>");
    h.net.respond("GET", &format!("{ORIGIN}/next"), ScriptedResponse::html("<!doctype html><p>next</p>"));
    h.click_id("a");
    h.settle();
    assert_eq!(meta(&h, &format!("{ORIGIN}/next")), "same-origin navigate document ?1");
    // A form with POST to another origin of the site.
    let mut h = page_with(&format!("<form id=f method=post action='{SITE}/frame'><input name=a value=1></form>"));
    h.net.respond("POST", &format!("{SITE}/frame"), ScriptedResponse::html("<!doctype html><p>next</p>"));
    eval(&mut h, "document.getElementById('f').submit(); 0");
    assert_eq!(sent(&h, "POST", &format!("{SITE}/frame")), "same-site navigate document -");
}

/// The font file of a `FontFace` object goes through the request path of the page: CORS mode, the destination
/// `font`, an `Origin` header and no cookie for another origin, and the referrer of the policy of the document.
#[test]
fn a_font_of_a_font_face_object_has_the_destination_font() {
    // A host that takes web fonts: without one, the page starts no request for a font.
    let net = gloria::host::ScriptedNetwork::new();
    let clock = gloria::host::ManualClock::new();
    let hosts = gloria::page::Hosts {
        text: Box::new(gloria::host::FixedText::with_web_fonts()),
        network: Box::new(net.clone()),
        clock: Box::new(clock.clone()),
        entropy: Box::new(gloria::host::TestEntropy::new()),
    };
    let page = gloria::page::Page::new(hosts, gloria::page::Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let mut h = Harness { page, net, clock };
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<!doctype html><meta name=referrer content=origin>"));
    for origin in [ORIGIN, OTHER] {
        h.net.respond("GET", &format!("{origin}/f.ttf"), open());
    }
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    eval(&mut h, &format!("document.cookie = 'a=1'; new FontFace('A', 'url(/f.ttf)').load().catch(() => 0); new FontFace('B', 'url({OTHER}/f.ttf)').load().catch(() => 0); 0"));
    assert_eq!(meta(&h, &format!("{ORIGIN}/f.ttf")), "same-origin cors font -");
    assert_eq!(meta(&h, &format!("{OTHER}/f.ttf")), "cross-site cors font -");
    let requests = h.net.requests();
    let header = |url: &str, name: &str| {
        let r = requests.iter().find(|r| r.url == url).unwrap();
        r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("-".to_string(), |(_, v)| v.clone())
    };
    let other = format!("{OTHER}/f.ttf");
    assert_eq!(header(&other, "Origin"), ORIGIN);
    assert_eq!(header(&other, "Cookie"), "-");
    assert_eq!(header(&other, "Referer"), format!("{ORIGIN}/"));
    assert_eq!(header(&format!("{ORIGIN}/f.ttf"), "Referer"), format!("{ORIGIN}/"));
}
