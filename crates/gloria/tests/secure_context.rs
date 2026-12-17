//! Secure contexts (Secure Contexts, section 3.1): HTTPS, and HTTP to this device. `clipboard_api.rs` has the tests of the
//! names that only a secure context has.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

fn open(url: &str, html: &str) -> Harness {
    let mut h = empty();
    h.page.load_html(&format!("<!doctype html><body>{html}"), url);
    h.settle();
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn https_and_this_device_are_trustworthy() {
    for (url, secure) in [
        ("https://site.test/", true),
        ("HTTPS://site.test/", true),
        ("http://localhost/", true),
        ("http://LOCALHOST:8080/a", true),
        ("http://localhost./", true),
        ("http://app.localhost/", true),
        ("http://127.0.0.1/", true),
        ("http://127.1:3000/", true),
        ("http://127.8.9.10/", true),
        ("http://[::1]/", true),
        ("http://[::1]:80/", true),
        ("http://site.test/", false),
        ("http://192.168.0.1/", false),
        ("http://128.0.0.1/", false),
        ("http://[::2]/", false),
        ("http://0.0.0.0/", false),
        // A name that only looks like this device.
        ("http://127.evil.test/", false),
        ("http://127.0.0.1.evil.test/", false),
        ("http://localhost.evil.test/", false),
        ("http://notlocalhost/", false),
        ("http://localhost@evil.test/", false),
        ("http://evil.test/?http://localhost/", false),
        ("ftp://localhost/", false),
        ("about:blank", false),
    ] {
        let mut h = open(url, "");
        let want = if secure { "true object" } else { "false undefined" };
        assert_eq!(js(&mut h, "isSecureContext + ' ' + typeof navigator.clipboard"), want, "{url}");
    }
}

#[test]
fn each_document_around_a_frame_counts() {
    let names = "isSecureContext";
    for (top, frame, secure) in [
        ("http://localhost", "http://127.0.0.1/f", "true"),
        ("https://site.test", "http://localhost/f", "true"),
        ("http://localhost", "http://site.test/f", "false"),
        ("http://site.test", "http://localhost/f", "false"),
        ("http://site.test", "https://other.test/f", "false"),
    ] {
        let mut h = empty();
        h.net.respond("GET", frame, ScriptedResponse::html("<!doctype html>x"));
        h.page.load_html(&format!("<!doctype html><iframe src='{frame}'></iframe>"), &format!("{top}/"));
        h.settle();
        assert_eq!(h.page.eval_in_frame(0, names).unwrap(), secure, "{frame} in {top}");
    }
    // A sandboxed document with an opaque origin too, as in Chrome.
    for frame in ["<iframe srcdoc=x></iframe>", "<iframe sandbox=allow-scripts srcdoc=x></iframe>"] {
        for (top, want) in [("http://localhost/", "true"), ("http://site.test/", "false")] {
            let mut h = open(top, frame);
            assert_eq!(h.page.eval_in_frame(0, names).unwrap(), want, "{frame} in {top}");
        }
    }
}

#[test]
fn a_worker_has_the_answer_of_its_owner() {
    let code = "var out; const w = new Worker('data:text/javascript,' + encodeURIComponent(`const inner = new Worker('data:text/javascript,postMessage(isSecureContext)'); inner.onmessage = (e) => postMessage(isSecureContext + ' ' + e.data)`)); w.onmessage = (e) => { out = e.data; }; 0";
    for (url, want) in [("http://localhost/", "true true"), ("https://site.test/", "true true"), ("http://site.test/", "false false")] {
        let mut h = open(url, "");
        js(&mut h, code);
        for _ in 0..6 {
            h.page.pump();
        }
        assert_eq!(js(&mut h, "out"), want, "{url}");
    }
}
