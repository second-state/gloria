//! The body of a response in parts while the network sends it: the stream of `response.body`, and the `progress`
//! events of `XMLHttpRequest`.

use gloria::host::{FixedText, ManualClock, Network, NetworkEvent, Request, RequestId, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

const ORIGIN: &str = "http://portal.test";

#[derive(Default)]
struct Slow {
    /// The requests for a URL with `/slow`, in order.
    ids: Vec<(RequestId, Request)>,
    events: VecDeque<(RequestId, NetworkEvent)>,
    canceled: Vec<RequestId>,
}

/// A network whose test gives the events of the requests for a URL with `/slow` one by one. The other requests
/// go to a `ScriptedNetwork`.
#[derive(Clone, Default)]
struct StepNetwork {
    table: ScriptedNetwork,
    slow: Rc<RefCell<Slow>>,
}

impl Network for StepNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        if request.url.contains("/slow") {
            self.slow.borrow_mut().ids.push((id, request));
        } else {
            self.table.start(id, request);
        }
    }
    fn cancel(&mut self, id: RequestId) {
        let mut slow = self.slow.borrow_mut();
        if slow.ids.iter().any(|(i, _)| *i == id) {
            slow.canceled.push(id);
            slow.events.retain(|(i, _)| *i != id);
        } else {
            drop(slow);
            self.table.cancel(id);
        }
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let event = self.slow.borrow_mut().events.pop_front();
        event.or_else(|| self.table.poll())
    }
}

struct Harness {
    page: Page,
    net: StepNetwork,
}

impl Harness {
    fn new() -> Harness {
        let net = StepNetwork::default();
        let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
        let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        page.load_html("<!doctype html><body><script>globalThis.log = []; const text = (c) => new TextDecoder().decode(c);</script></body>", &format!("{ORIGIN}/"));
        let mut h = Harness { page, net };
        h.settle();
        h
    }

    fn settle(&mut self) {
        for _ in 0..8 {
            self.page.pump();
        }
    }

    fn eval(&mut self, code: &str) -> String {
        let out = self.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
        self.settle();
        out
    }

    /// Gives the next event of the last slow request to the page.
    fn push(&mut self, event: NetworkEvent) {
        {
            let mut slow = self.net.slow.borrow_mut();
            let id = slow.ids.last().expect("a slow request").0;
            slow.events.push_back((id, event));
        }
        self.settle();
    }

    fn response(&mut self, headers: &[(&str, &str)]) {
        let headers = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        self.push(NetworkEvent::Response { status: 200, headers, url: String::new() });
    }

    fn data(&mut self, bytes: &[u8]) {
        self.push(NetworkEvent::Data(bytes.to_vec()));
    }

    fn log(&mut self) -> String {
        self.eval("JSON.stringify(log)")
    }

    fn canceled(&self) -> bool {
        let slow = self.net.slow.borrow();
        slow.ids.last().is_some_and(|(id, _)| slow.canceled.contains(id))
    }
}

/// A script that reads the stream of the body of `/slow` and writes each chunk into `log`.
const READ_ALL: &str = "fetch('/slow').then(async (r) => { log.push('response'); const reader = r.body.getReader();
    for (;;) { const { done, value } = await reader.read(); if (done) break; log.push(text(value)); } log.push('end'); }).catch((e) => log.push('error ' + e.name)); 0";

#[test]
fn the_stream_gives_the_parts_while_the_network_sends_them() {
    let mut h = Harness::new();
    h.eval(READ_ALL);
    assert_eq!(h.log(), "[]");
    h.response(&[]);
    assert_eq!(h.log(), r#"["response"]"#);
    h.data(b"ab");
    assert_eq!(h.log(), r#"["response","ab"]"#);
    h.data(b"cd");
    h.data(b"ef");
    assert_eq!(h.log(), r#"["response","ab","cd","ef"]"#);
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["response","ab","cd","ef","end"]"#);
}

/// The stream asks for a part only when a reader wants one: the bytes wait in the page, not in the queue of
/// the stream.
#[test]
fn the_bytes_wait_until_a_reader_wants_them() {
    let mut h = Harness::new();
    h.eval("fetch('/slow').then((r) => { globalThis.reader = r.body.getReader(); log.push('response'); }); globalThis.next = () => reader.read().then((r) => log.push(r.done ? 'end' : text(r.value))); 0");
    h.response(&[]);
    h.data(b"ab");
    h.data(b"cd");
    assert_eq!(h.log(), r#"["response"]"#);
    h.eval("next(); 0");
    assert_eq!(h.log(), r#"["response","abcd"]"#);
    h.eval("next(); 0");
    assert_eq!(h.log(), r#"["response","abcd"]"#);
    h.data(b"ef");
    assert_eq!(h.log(), r#"["response","abcd","ef"]"#);
    h.data(b"gh");
    h.push(NetworkEvent::Done);
    h.eval("next(); 0");
    h.eval("next(); 0");
    assert_eq!(h.log(), r#"["response","abcd","ef","gh","end"]"#);
}

#[test]
fn the_functions_of_the_body_get_all_parts() {
    let mut h = Harness::new();
    h.eval("fetch('/slow').then((r) => { log.push('response'); return r.text(); }).then((t) => log.push(t)); 0");
    h.response(&[]);
    h.data(b"ab");
    h.data(b"cd");
    assert_eq!(h.log(), r#"["response"]"#);
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["response","abcd"]"#);
    // A stream that a script reads after the end of the network has the whole body.
    h.eval("log.length = 0; fetch('/slow').then((r) => { globalThis.late = r.body; }); 0");
    h.response(&[]);
    h.data(b"ab");
    h.data(b"cd");
    h.push(NetworkEvent::Done);
    h.eval("new Response(late).text().then((t) => log.push(t)); 0");
    assert_eq!(h.log(), r#"["abcd"]"#);
    // A function of the body after a part of the stream gets the other parts.
    h.eval("log.length = 0; fetch('/slow').then(async (r) => { const s = r.body; const reader = s.getReader(); log.push(text((await reader.read()).value)); reader.releaseLock(); log.push(await r.text().catch((e) => e.name)); }); 0");
    h.response(&[]);
    h.data(b"ab");
    h.data(b"cd");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["ab","TypeError"]"#);
}

#[test]
fn a_clone_gets_the_same_parts() {
    let mut h = Harness::new();
    h.eval("fetch('/slow').then(async (r) => { const c = r.clone(); const reader = r.body.getReader(); log.push(text((await reader.read()).value)); log.push(await c.text()); log.push(text((await reader.read()).value)); }); 0");
    h.response(&[]);
    h.data(b"ab");
    assert_eq!(h.log(), r#"["ab"]"#);
    h.data(b"cd");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["ab","abcd","cd"]"#);
}

#[test]
fn an_error_of_the_network_and_an_abort_end_the_stream() {
    let mut h = Harness::new();
    h.eval(READ_ALL);
    h.response(&[]);
    h.data(b"ab");
    h.push(NetworkEvent::Error("the connection closed".to_string()));
    assert_eq!(h.log(), r#"["response","ab","error TypeError"]"#);
    h.eval("log.length = 0; globalThis.ac = new AbortController(); fetch('/slow', { signal: ac.signal }).then(async (r) => { const reader = r.body.getReader(); log.push(text((await reader.read()).value)); await reader.read(); }).catch((e) => log.push('error ' + e.name)); 0");
    h.response(&[]);
    h.data(b"ab");
    h.eval("ac.abort(); 0");
    assert_eq!(h.log(), r#"["ab","error AbortError"]"#);
    assert!(h.canceled(), "the abort stops the request");
    // A cancel of the stream stops the request too.
    h.eval("log.length = 0; fetch('/slow').then(async (r) => { const reader = r.body.getReader(); log.push(text((await reader.read()).value)); await reader.cancel('enough'); log.push('canceled'); }); 0");
    h.response(&[]);
    h.data(b"ab");
    assert_eq!(h.log(), r#"["ab","canceled"]"#);
    assert!(h.canceled(), "the cancel of the stream stops the request");
}

/// An opaque response has no body for a script, also in parts.
#[test]
fn an_opaque_response_gives_no_part() {
    let mut h = Harness::new();
    h.eval("fetch('http://other.test/slow', { mode: 'no-cors' }).then(async (r) => { log.push(r.type); const reader = r.body.getReader(); for (;;) { const { done, value } = await reader.read(); if (done) break; log.push(value.length); } log.push('end'); }); 0");
    h.response(&[]);
    h.data(b"secret");
    assert_eq!(h.log(), r#"["opaque"]"#);
    h.data(b"more");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["opaque","end"]"#);
}

/// The host interface cannot stop the network. The bytes that a reader does not take are in the budget of the
/// messages: above it, the request fails.
#[test]
fn the_bytes_that_wait_for_a_reader_are_in_the_budget_of_the_messages() {
    let mut h = Harness::new();
    h.page.set_message_limit(4096);
    h.eval("fetch('/slow').then(async (r) => { const reader = r.body.getReader(); log.push((await reader.read()).value.length); globalThis.rest = () => reader.read().then((x) => log.push(x.done ? 'end' : x.value.length), (e) => log.push('error ' + e.name)); }); 0");
    h.response(&[]);
    h.data(&[0; 16]);
    h.data(&[0; 3000]);
    assert!(!h.canceled());
    h.data(&[0; 3000]);
    assert!(h.canceled(), "the page stops a request whose bytes do not fit");
    h.eval("rest(); 0");
    assert_eq!(h.log(), r#"[16,"error TypeError"]"#);
    // A body that no script reads in parts is not in this budget: it is as before.
    h.eval("log.length = 0; fetch('/slow').then((r) => r.arrayBuffer()).then((b) => log.push(b.byteLength)); 0");
    h.response(&[]);
    h.data(&[0; 3000]);
    h.data(&[0; 3000]);
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), "[6000]");
}

const XHR: &str = "{ const x = new XMLHttpRequest(); globalThis.x = x; x.open('GET', '/slow');
    x.onreadystatechange = () => log.push('state ' + x.readyState + ' ' + JSON.stringify(x.responseText));
    for (const type of ['loadstart', 'progress', 'load', 'loadend', 'error']) x.addEventListener(type, (e) => log.push(type + ' ' + e.loaded + '/' + e.total + ' ' + e.lengthComputable));
    x.send(); log.length = 0; 0 }";

#[test]
fn xhr_gives_a_progress_event_for_each_part() {
    let mut h = Harness::new();
    h.eval(XHR);
    h.response(&[("Content-Length", "6"), ("Content-Type", "text/plain")]);
    assert_eq!(h.log(), r#"["state 2 \"\""]"#);
    h.data(b"ab");
    assert_eq!(h.log(), r#"["state 2 \"\"","state 3 \"ab\"","progress 2/6 true"]"#);
    h.eval("log.length = 0; 0");
    h.data(b"cdef");
    assert_eq!(h.log(), r#"["state 3 \"abcdef\"","progress 6/6 true"]"#);
    h.eval("log.length = 0; 0");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["state 4 \"abcdef\"","load 6/6 true","loadend 6/6 true"]"#);
    assert_eq!(h.eval("x.response"), "abcdef");
    // Without `Content-Length`, the total is not known until the end.
    h.eval(XHR);
    h.response(&[]);
    h.data(b"ab");
    h.push(NetworkEvent::Error("the connection closed".to_string()));
    assert_eq!(h.log(), r#"["state 2 \"\"","state 3 \"ab\"","progress 2/0 false","state 4 \"\"","error 0/0 false","loadend 0/0 false"]"#);
}

/// A network that gives the whole body at once gives the events as before.
#[test]
fn a_body_in_one_part_gives_one_progress_event() {
    let mut h = Harness::new();
    h.net.table.respond("GET", &format!("{ORIGIN}/fast"), ScriptedResponse::new(200, "text/plain", b"abcdef"));
    h.eval(&XHR.replace("/slow", "/fast"));
    assert_eq!(h.log(), r#"["state 2 \"\"","state 3 \"abcdef\"","progress 6/0 false","state 4 \"abcdef\"","load 6/6 true","loadend 6/6 true"]"#);
}

#[test]
fn a_worker_reads_the_parts_of_a_body() {
    let mut h = Harness::new();
    h.net.table.respond(
        "GET",
        &format!("{ORIGIN}/w.js"),
        ScriptedResponse::new(200, "text/javascript", b"fetch('/slow').then(async (r) => { const reader = r.body.getReader(); for (;;) { const { done, value } = await reader.read(); if (done) break; postMessage(new TextDecoder().decode(value)); } postMessage('end'); });"),
    );
    h.eval("new Worker('/w.js').onmessage = (e) => log.push(e.data); 0");
    h.response(&[]);
    h.data(b"ab");
    assert_eq!(h.log(), r#"["ab"]"#);
    h.data(b"cd");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["ab","cd","end"]"#);
}

/// The stream of the body is a byte stream: a BYOB reader gets the bytes of the parts in its own buffer while
/// the network sends them, and the bytes that it did not read wait in the page.
#[test]
fn a_byob_reader_reads_the_parts() {
    let mut h = Harness::new();
    h.eval(
        "fetch('/slow').then((r) => { globalThis.reader = r.body.getReader({ mode: 'byob' }); log.push('response'); });
         globalThis.next = (size) => reader.read(new Uint8Array(size)).then((r) => log.push(r.done ? 'end' : text(r.value))); 0",
    );
    h.response(&[]);
    h.eval("next(3); 0");
    assert_eq!(h.log(), r#"["response"]"#);
    h.data(b"abcde");
    assert_eq!(h.log(), r#"["response","abc"]"#);
    h.data(b"fg");
    h.eval("next(8); 0");
    assert_eq!(h.log(), r#"["response","abc","de"]"#);
    h.eval("next(8); 0");
    assert_eq!(h.log(), r#"["response","abc","de","fg"]"#);
    h.eval("next(8); 0");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), r#"["response","abc","de","fg","end"]"#);
}
