//! `window.print()` and the events `beforeprint` and `afterprint`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const SCRIPT: &str = "<script>var log = [];
    for (const t of ['beforeprint', 'afterprint']) addEventListener(t, (e) => log.push(t + ':' + (e.target === window) + e.isTrusted + e.bubbles + e.cancelable));
    const take = () => { const l = log.join(); log = []; return l; };</script>";

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.load_html(&format!("<!DOCTYPE html>{SCRIPT}{html}"), "http://portal.test/");
    h.settle();
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The origins of the requests.
fn asked(h: &mut Harness) -> Vec<String> {
    h.settle();
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::PrintRequested { origin } = e { Some(origin) } else { None }).collect()
}

#[test]
fn the_host_gets_the_request_and_tells_the_page() {
    let mut h = page("<p>x");
    assert_eq!(js(&mut h, "String(print())"), "undefined");
    assert_eq!(asked(&mut h), ["http://portal.test"]);
    // The host did not print: no event.
    assert_eq!(js(&mut h, "take()"), "");
    h.page.begin_print();
    h.page.begin_print();
    assert_eq!(js(&mut h, "take()"), "beforeprint:truetruefalsefalse");
    h.page.end_print();
    h.page.end_print();
    assert_eq!(js(&mut h, "take()"), "afterprint:truetruefalsefalse");
    // The handlers.
    js(&mut h, "onbeforeprint = () => log.push('b'); document.body.onafterprint = () => log.push('a')");
    h.page.begin_print();
    h.page.end_print();
    assert_eq!(js(&mut h, "take()"), "beforeprint:truetruefalsefalse,b,afterprint:truetruefalsefalse,a");
}

#[test]
fn a_call_during_the_load_waits_for_the_load_event() {
    let mut h = empty();
    h.net.hold("GET", "http://portal.test/a.png");
    h.page.load_html("<!DOCTYPE html><img src=a.png><script>print(); print()</script>", "http://portal.test/");
    h.page.pump();
    assert!(h.page.take_events().iter().all(|e| !matches!(e, PageEvent::PrintRequested { .. })));
    h.net.release("GET", "http://portal.test/a.png");
    assert_eq!(asked(&mut h).len(), 1);
}

/// A page cannot open the print window again and again.
#[test]
fn one_action_of_the_user_permits_one_request() {
    let mut h = page("<script>onafterprint = () => print()</script>");
    js(&mut h, "for (let i = 0; i < 100000; i++) print(); 0");
    assert_eq!(asked(&mut h).len(), 1);
    js(&mut h, "print()");
    h.page.begin_print();
    h.page.end_print();
    assert!(asked(&mut h).is_empty());
    h.key("a");
    js(&mut h, "print(); print()");
    js(&mut h, "print()");
    assert_eq!(asked(&mut h).len(), 1);
    // A new document of the same page does not start the count again.
    js(&mut h, "location.href = 'about:blank'");
    js(&mut h, "print()");
    assert!(asked(&mut h).is_empty());
}

/// A call in `beforeunload` does nothing. If the document stays, the next call works.
#[test]
fn a_call_in_an_unload_event_does_not_stop_the_next_call() {
    let mut h = page("<script>onbeforeunload = (e) => { print(); e.preventDefault() }</script>");
    h.page.set_dialogs(Box::new(Stay));
    h.key("a");
    js(&mut h, "location.href = '/next'");
    assert!(asked(&mut h).is_empty());
    assert_eq!(js(&mut h, "location.pathname"), "/");
    js(&mut h, "print()");
    assert_eq!(asked(&mut h).len(), 1);
}

struct Stay;
impl gloria::page::Dialogs for Stay {
    fn alert(&mut self, _: &str) {}
    fn confirm(&mut self, _: &str) -> bool {
        false
    }
    fn prompt(&mut self, _: &str, _: &str) -> Option<String> {
        None
    }
}

#[test]
fn a_frame_needs_allow_modals() {
    for (attributes, want) in [("", 1), ("sandbox='allow-scripts'", 0), ("sandbox='allow-scripts allow-modals'", 1)] {
        let mut h = empty();
        h.net.respond("GET", "http://other.test/f", ScriptedResponse::html("<script>onbeforeprint = () => parent.postMessage('before', '*'); print()</script>"));
        h.page.load_html(&format!("<!DOCTYPE html><script>var got = ''; onmessage = (e) => got += e.data</script><iframe {attributes} src='http://other.test/f'></iframe>"), "http://portal.test/");
        let origins = asked(&mut h);
        assert_eq!(origins.len(), want, "{attributes}");
        if attributes.is_empty() {
            assert_eq!(origins, ["http://other.test"]);
        }
        // Each document gets the event.
        h.page.begin_print();
        h.settle();
        assert_eq!(js(&mut h, "got"), "before", "{attributes}");
    }
}
