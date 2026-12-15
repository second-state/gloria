//! `WebSocket` and `EventSource`: the attack tests of an independent review. The attacker is a server, a page, a
//! frame of another origin, or a worker.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod sockets;

use gloria::host::{NetworkEvent, ScriptedResponse};
use sockets::{doc, script, Harness, A};

const STREAM: [(&str, &str); 1] = [("Content-Type", "text/event-stream")];


fn open_streams(h: &Harness) -> usize {
    h.net.state.borrow().streams.iter().filter(|s| !s.closed).count()
}

fn open_requests(h: &Harness) -> usize {
    h.requests() - h.canceled()
}

#[test]
fn a_global_scope_that_went_away_keeps_no_connection() {
    let inner = format!("{A}/inner");
    // In the task that removes the frame, and in a later task.
    for split in [false, true] {
        let mut h = Harness::at(&format!("{A}/"), "<iframe id=f src=/inner></iframe>", &[(&inner, ScriptedResponse::html(&doc("")))]);
        let (first, second) = ("f = document.getElementById('f'); w = f.contentWindow; f.remove();", "new w.WebSocket('ws://s.test/'); new w.EventSource('http://a.test/stream');");
        if split {
            h.eval(first);
            h.eval(second);
        } else {
            h.eval(&format!("{first} {second}"));
        }
        h.wait(10.0);
        assert_eq!((open_streams(&h), open_requests(&h)), (0, 0), "{split}");
        h.wait(100_000.0);
        assert_eq!((open_streams(&h), open_requests(&h)), (0, 0), "{split}");
    }
    // A worker that closes itself, and a worker that the page ends.
    for (code, act) in [("close(); new WebSocket('ws://s.test/'); new EventSource('/stream');", ""), ("new WebSocket('ws://s.test/'); new EventSource('/stream'); postMessage(1); close();", ""), ("new WebSocket('ws://s.test/'); new EventSource('/stream');", "k.terminate()")] {
        let mut h = Harness::at(&format!("{A}/"), "", &[(&format!("{A}/w.js"), script(code))]);
        h.eval("k = new Worker('/w.js')");
        h.wait(10.0);
        h.eval(act);
        h.wait(10.0);
        assert_eq!((open_streams(&h), open_requests(&h)), (0, 0), "{code}");
        h.wait(100_000.0);
        assert_eq!((open_streams(&h), open_requests(&h)), (0, 0), "{code}");
    }
}

#[test]
fn the_id_of_an_event_does_not_multiply_the_memory() {
    // Each event has the last id of the stream. 1 MB of an id and 12 KB of short events would be 2 GB of text.
    let mut h = Harness::new();
    h.eval("count = 0; same = 0; es = new EventSource('/stream'); es.onmessage = (e) => { count++; same += e.lastEventId.length; }");
    h.response(200, &STREAM);
    h.push(NetworkEvent::Data(format!("id: {}\n", "x".repeat(1 << 20)).into_bytes()));
    let started = std::time::Instant::now();
    h.push(NetworkEvent::Data("data\n\n".repeat(2_000).into_bytes()));
    for _ in 0..100 {
        h.wait(10.0);
    }
    assert_eq!(h.eval("return [count, same === count * (1 << 20)]"), "[2000,true]");
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    // An empty line costs the same for each ID.
    let started = std::time::Instant::now();
    h.push(NetworkEvent::Data("\n".repeat(1 << 20).into_bytes()));
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    // The next connection has the ID.
    h.push(NetworkEvent::Data(b"id: 7\ndata: x\n\nid: 8\n".to_vec()));
    h.push(NetworkEvent::Done);
    h.wait(10.0);
    h.wait(3_000.0);
    assert_eq!(h.request().headers.iter().find(|(n, _)| n == "Last-Event-ID").map(|(_, v)| v.as_str()), Some("7"));
}

#[test]
fn a_server_cannot_hold_the_page_with_small_events() {
    let mut h = Harness::new();
    // The head of the handshake comes byte by byte, and it has no end.
    h.eval("sock('ws://s.test/')");
    h.take(0);
    let started = std::time::Instant::now();
    let head = format!("HTTP/1.1 101 X\r\nX: {}", "y".repeat(70_000));
    for part in head.as_bytes().chunks(7) {
        if h.closed(0) {
            break;
        }
        let id = h.net.state.borrow().streams[0].id;
        h.net.state.borrow_mut().events.push_back((id, NetworkEvent::Data(part.to_vec())));
    }
    h.settle();
    assert!(h.closed(0));
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    // Fragments without data and without an end, and pings without an end.
    h.eval("sock('ws://s.test/')");
    h.accept(1, "");
    h.net.state.borrow_mut().room = Some(0);
    let mut flood = vec![1, 0];
    for _ in 0..200_000 {
        flood.extend_from_slice(&[0x89, 1, b'p', 0, 0]);
    }
    h.data(1, &flood);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    assert!(h.page.message_memory() < 4096, "{}", h.page.message_memory());
}

#[test]
fn a_host_that_takes_no_bytes_does_not_give_a_script_more_memory() {
    let mut h = Harness::new();
    h.page.set_message_limit(1 << 20);
    h.eval("for (let i = 0; i < 3; i++) sock('ws://s.test/' + i)");
    for i in 0..3 {
        h.accept(i, "");
    }
    h.net.state.borrow_mut().room = Some(0);
    h.eval("open = []; sent = 0; const part = 'x'.repeat(1000); watchers = []");
    h.eval("ws = new WebSocket('ws://s.test/x')");
    h.eval("return 0");
    assert!(h.page.message_memory() <= 1 << 20);
    h.net.state.borrow_mut().room = None;
    h.wait(20.0);
    h.accept(3, "");
    h.net.state.borrow_mut().room = Some(0);
    h.eval("const part = 'x'.repeat(1000); for (let i = 0; i < 5000; i++) ws.send(part); ws.send(''); for (let i = 0; i < 100000; i++) ws.send('');");
    assert!(h.page.message_memory() <= 1 << 20, "{}", h.page.message_memory());
    h.wait(10.0);
    assert_eq!(h.eval("return ws.readyState"), "3");
    assert_eq!(h.page.message_memory(), 0);
}
