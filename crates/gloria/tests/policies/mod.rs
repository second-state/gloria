//! The harness of the tests of the security policies: a page with a policy in its header, and what the page
//! requested and wrote to the console.

#![allow(dead_code)]

#[path = "../media_host/mod.rs"]
pub mod media_host;

pub use crate::common::Harness;
use gloria::host::{Clock, FixedText, ManualClock, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, LogLevel, Page, Viewport};

pub const A: &str = "http://a.test";
pub const B: &str = "http://b.test";

/// The bytes of a file that `FixedText` takes as a TrueType font.
pub const TTF: &[u8] = &[0, 1, 0, 0, 0xAA, 0xBB];
/// An image with one pixel.
pub const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='red'/></svg>";

pub fn js(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", text.as_bytes())
}

pub fn css(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", text.as_bytes())
}

pub fn svg() -> ScriptedResponse {
    ScriptedResponse::new(200, "image/svg+xml", SVG.as_bytes())
}

pub fn doc(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>"))
}

/// A response with a policy.
pub fn with_policy(response: ScriptedResponse, policy: &str) -> ScriptedResponse {
    if policy.is_empty() { response } else { response.header("Content-Security-Policy", policy) }
}

/// The page at `url` with the files of a test.
pub fn open(url: &str, response: ScriptedResponse, files: &[(&str, ScriptedResponse)]) -> Harness {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(FixedText::with_web_fonts()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.set_media_host(Box::new(media_host::TestMedia::new(&clock)));
    let mut h = Harness { page, net, clock };
    h.net.respond("GET", url, response);
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(url);
    settle(&mut h);
    h
}

/// The page at `http://a.test/` with a policy.
pub fn page(policy: &str, body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    open(&format!("{A}/"), with_policy(doc(body), policy), files)
}

/// Runs the page until no request is open and no event and no task of a worker waits.
pub fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        for _ in 0..200 {
            let pump = h.page.pump();
            if !pump.loading && !pump.needs_paint && !pump.next_timer.is_some_and(|t| t <= h.clock.now()) {
                break;
            }
        }
    }
}

/// Runs the statements of a script of the host in the page. The result is the JSON text of the value.
pub fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

pub fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    let out = h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

/// The URLs of the requests, without the document of the page.
pub fn requests(h: &Harness) -> Vec<String> {
    h.net.requests().into_iter().map(|r| r.url).filter(|u| u != "http://a.test/" && u != "https://a.test/").collect()
}

/// The errors and the warnings of the console since the last call.
pub fn console(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|l| matches!(l.level, LogLevel::Error | LogLevel::Warn)).map(|l| l.text).collect()
}

/// The directives of the violations in the console since the last call.
pub fn violations(h: &mut Harness) -> Vec<String> {
    console(h).into_iter().filter_map(|l| Some(l.split_once("Content Security Policy directive \"")?.1.split_once("\" does not permit it")?.0.to_string())).collect()
}

/// Records the `securitypolicyviolation` events of the page in `seen`. The host runs the script, so no policy
/// forbids it.
pub const WATCH: &str = "globalThis.seen = []; document.addEventListener('securitypolicyviolation', (e) => seen.push([e.effectiveDirective, e.blockedURI, e.disposition, e.target === document ? 'document' : e.target.localName]));";
