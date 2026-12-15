//! `EventSource`: the request, the events, the reconnection, and the failures. The unit tests of the parser are in
//! `crates/gloria/src/net/event_stream.rs`, and the attack tests are in `tests/sockets_security.rs`.

mod sockets;

use gloria::host::NetworkEvent;
use gloria::net::cache::HttpCache;
use sockets::{Harness, A, B};

const STREAM: [(&str, &str); 1] = [("Content-Type", "text/event-stream")];

/// A page with one open source `s` at `/stream`.
fn open() -> Harness {
    let mut h = Harness::new();
    h.eval("s = source('/stream')");
    h.response(200, &STREAM);
    assert_eq!(h.log(), "open 1");
    h
}

fn data(h: &mut Harness, text: &str) {
    h.push(NetworkEvent::Data(text.as_bytes().to_vec()));
}

fn request_header(h: &Harness, name: &str) -> Option<String> {
    h.request().headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

#[test]
fn the_interface() {
    let mut h = Harness::at(&format!("{A}/dir/page"), "", &[]);
    assert_eq!(
        h.eval("const s = new EventSource('stream?x'); return [s.url, s.withCredentials, s.readyState, s.onopen, s.onmessage, s.onerror, s instanceof EventTarget, String(s), EventSource.length, EventSource.CONNECTING, s.OPEN, EventSource.CLOSED, new EventSource('/stream', { withCredentials: 1 }).withCredentials]"),
        r#"["http://a.test/dir/stream?x",false,0,null,null,null,true,"[object EventSource]",1,0,1,2,true]"#
    );
    assert_eq!(h.eval("return [() => new EventSource(), () => EventSource('/x'), () => new EventSource('http://'), () => new EventSource('/x', 5), () => EventSource.prototype.url].map(attempt)"), r#"["throws TypeError","throws TypeError","throws SyntaxError","throws TypeError","throws TypeError"]"#);
    assert_eq!(h.eval("const s = new EventSource('/stream'); s.close(); s.close(); return s.readyState"), "2");
    assert_eq!((h.requests(), h.canceled()), (3, 1));
    assert_eq!(h.log(), "");
}

#[test]
fn the_request_goes_through_the_layers_of_each_request() {
    let mut h = Harness::at(&format!("{A}/page?q"), "<script>document.cookie = 'k=v'</script>", &[]);
    h.page.set_http_cache(Some(HttpCache::new()));
    h.eval("s = source('/stream#f')");
    let request = h.request();
    assert_eq!((request.method.as_str(), request.url.as_str(), request.body.len()), ("GET", "http://a.test/stream#f", 0));
    for (name, value) in [("Accept", "text/event-stream"), ("Cache-Control", "no-cache"), ("Pragma", "no-cache"), ("Cookie", "k=v"), ("Referer", "http://a.test/page?q")] {
        assert_eq!(request_header(&h, name).as_deref(), Some(value), "{name}");
    }
    for name in ["Origin", "Last-Event-ID"] {
        assert_eq!(request_header(&h, name), None, "{name}");
    }
    // A response that a cache can store: the next connection goes to the server also.
    h.response(200, &[STREAM[0], ("Cache-Control", "max-age=1000")]);
    data(&mut h, "data: 1\n\n");
    h.push(NetworkEvent::Done);
    h.eval("source('/stream#f')");
    assert_eq!(h.requests(), 2);
    // The Fetch Metadata headers go only to a URL that is potentially trustworthy.
    h.eval("source('https://a.test/stream')");
    assert_eq!(request_header(&h, "Sec-Fetch-Mode").as_deref(), Some("cors"));
    assert_eq!(request_header(&h, "Sec-Fetch-Dest").as_deref(), Some("empty"));
    assert_eq!(request_header(&h, "Sec-Fetch-Site").as_deref(), Some("cross-site"));
}

#[test]
fn the_events() {
    let mut h = open();
    assert!(!h.settle().loading, "a connection does not keep the page in the state of a load");
    h.eval("s.addEventListener('named', (e) => log.push('named ' + e.data)); s.onmessage = (e) => log.push([e instanceof MessageEvent, e.type, e.data, e.origin, e.lastEventId, e.source, e.bubbles, e.cancelable].join())");
    data(&mut h, "data: one\nda");
    assert_eq!(h.log(), "");
    data(&mut h, "ta: two\n\nevent: named\ndata: \u{4F60}\n\nid: 7\ndata:x\n\nevent: other\ndata: y\n\n");
    assert_eq!(h.log(), "true,message,one\ntwo,http://a.test,,,false,false | named \u{4F60} | true,message,x,http://a.test,7,,false,false".replace('\n', "\\n"));
    // Each event is a task.
    h.eval("s.onmessage = (e) => { log.push('m' + e.data); Promise.resolve().then(() => log.push('p' + e.data)); if (e.data === '2') s.close(); }");
    data(&mut h, "data: 1\n\ndata: 2\n\ndata: 3\n\n");
    assert_eq!(h.log(), "m1 | p1 | m2 | p2");
    assert_eq!(h.canceled(), 1);
    assert_eq!(h.eval("return s.readyState"), "2");
}

#[test]
fn the_source_connects_again() {
    let mut h = open();
    data(&mut h, "id: a\u{e9}\ndata: 1\n\nid: not complete\n");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), "message 1 | error 0");
    assert_eq!(h.requests(), 1);
    h.wait(2_990.0);
    assert_eq!(h.requests(), 1, "the reconnection time is 3 seconds");
    h.wait(20.0);
    assert_eq!(h.requests(), 2);
    assert_eq!(request_header(&h, "Last-Event-ID").as_deref(), Some("a\u{e9}"));
    h.response(200, &STREAM);
    // The stream gives the time; the shortest one is 100 ms. A connection that breaks has the same steps as a stream that ends.
    data(&mut h, "retry: 50\n\ndata: 2\n\nid\n\n");
    h.push(NetworkEvent::Error("reset".to_string()));
    assert_eq!(h.log(), "open 1 | message 2 | error 0");
    h.wait(90.0);
    assert_eq!(h.requests(), 2);
    h.wait(20.0);
    assert_eq!(h.requests(), 3);
    assert_eq!(request_header(&h, "Last-Event-ID"), None, "an empty ID");
    // The time gets longer while the server does not answer.
    let mut waits = Vec::new();
    for _ in 0..14 {
        let before = h.requests();
        h.push(NetworkEvent::Error("refused".to_string()));
        let mut ms = 0;
        while h.requests() == before && ms < 100_000 {
            h.wait(50.0);
            ms += 50;
        }
        waits.push(ms);
    }
    assert!(waits.windows(2).all(|w| w[0] <= w[1]), "{waits:?}");
    assert!(waits[0] <= 100 && (6_000..=60_000).contains(&waits[13]) && waits[9] >= 50_000, "{waits:?}");
    // `close` stops the timer.
    h.push(NetworkEvent::Error("refused".to_string()));
    h.eval("s.close(); log.length = 0");
    let before = h.requests();
    h.wait(100_000.0);
    assert_eq!((h.requests(), h.log()), (before, String::new()));
}

#[test]
fn close_in_the_error_event_stops_the_reconnection() {
    let mut h = open();
    h.eval("s.onerror = () => { log.push('error ' + s.readyState); s.close(); }");
    h.push(NetworkEvent::Done);
    assert_eq!(h.log(), "error 0");
    h.wait(10_000.0);
    assert_eq!((h.requests(), h.eval("return s.readyState").as_str()), (1, "2"));
}

#[test]
fn a_response_that_is_not_an_event_stream_fails() {
    for (status, kind) in [(404, "text/event-stream"), (204, "text/event-stream"), (201, "text/event-stream"), (200, "text/html"), (200, "")] {
        let mut h = Harness::new();
        h.eval("s = source('/stream')");
        h.response(status, &[("Content-Type", kind)]);
        assert_eq!(h.log(), "error 2", "{status} {kind}");
        assert_eq!(h.canceled(), 1);
        assert!(h.console().contains("/stream"));
        h.wait(10_000.0);
        assert_eq!(h.requests(), 1);
    }
    let mut h = Harness::new();
    h.eval("s = source('/stream')");
    h.response(200, &[("Content-Type", "Text/Event-Stream;charset=x")]);
    assert_eq!(h.log(), "open 1");
}

#[test]
fn cors_and_credentials() {
    let mut h = Harness::new();
    let url = format!("{B}/stream");
    h.eval(&format!("document.cookie = 'k=v'; s = source('{url}')"));
    assert_eq!(request_header(&h, "Origin").as_deref(), Some(A));
    h.response(200, &[STREAM[0], ("Access-Control-Allow-Origin", "*")]);
    h.eval("s.onmessage = (e) => log.push(e.origin)");
    data(&mut h, "id: 1\ndata: x\n\n");
    assert_eq!(h.log(), "open 1 | http://b.test");
    // The connection with the header `Last-Event-ID` has no preflight.
    h.push(NetworkEvent::Done);
    h.wait(3_000.0);
    assert_eq!((h.requests(), h.request().method.as_str()), (2, "GET"));
    assert_eq!(request_header(&h, "Last-Event-ID").as_deref(), Some("1"));
    // A response without the permission, and `*` for a request with credentials.
    for (init, allow) in [("undefined", None), ("{ withCredentials: true }", Some("*"))] {
        let mut h = Harness::new();
        h.eval(&format!("s = source('{url}', {init})"));
        let mut headers = STREAM.to_vec();
        headers.extend(allow.map(|v| ("Access-Control-Allow-Origin", v)));
        h.response(200, &headers);
        assert_eq!(h.log(), "error 2");
        h.wait(10_000.0);
        assert_eq!(h.requests(), 1);
    }
    let mut h = Harness::new();
    h.eval(&format!("s = source('{url}', {{ withCredentials: true }})"));
    h.response(200, &[STREAM[0], ("Access-Control-Allow-Origin", A), ("Access-Control-Allow-Credentials", "true"), ("Set-Cookie", "c=1; SameSite=None")]);
    assert_eq!(h.log(), "open 1");
}

#[test]
fn a_redirect_gives_the_origin_of_the_events() {
    let mut h = Harness::new();
    h.eval("s = source('/stream')");
    h.response(302, &[("Location", "http://b.test/stream2")]);
    assert_eq!(h.request().url, "http://b.test/stream2");
    assert_eq!(request_header(&h, "Origin").as_deref(), Some(A));
    h.response(200, &[STREAM[0], ("Access-Control-Allow-Origin", A)]);
    h.eval("s.onmessage = (e) => log.push(e.origin + ' ' + s.url)");
    data(&mut h, "data: x\n\n");
    assert_eq!(h.log(), "open 1 | http://b.test http://a.test/stream");
    // The next connection starts at the URL of the script.
    h.push(NetworkEvent::Done);
    h.wait(3_000.0);
    assert_eq!(h.request().url, "http://a.test/stream");
}

#[test]
fn a_stream_without_references_stays_open() {
    let mut h = Harness::new();
    h.eval("new EventSource('/stream').onmessage = (e) => log.push(e.data)");
    h.response(200, &STREAM);
    h.page.gc();
    data(&mut h, "data: x\n\n");
    assert_eq!(h.log(), "x");
}
