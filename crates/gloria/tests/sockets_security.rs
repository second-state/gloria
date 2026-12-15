//! `WebSocket` and `EventSource`: the attack tests. Each test is one way to reach a server with the identity of
//! another document, to keep a connection after its document, or to use more memory than the page has. It must
//! fail.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod sockets;

use gloria::host::{NetworkEvent, ScriptedResponse};
use sockets::{close, doc, frame, header, script, text, Harness, A, B, TOOLS};

const STREAM: [(&str, &str); 1] = [("Content-Type", "text/event-stream")];

/// Runs statements in the document of the frame `index`.
fn in_frame(h: &mut Harness, index: usize, code: &str) -> String {
    let out = h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// A page with a frame of the other origin. Each document has a cookie.
fn with_frame(attributes: &str) -> Harness {
    Harness::at(
        &format!("{A}/"),
        &format!("<script>document.cookie = 'a=1'</script><iframe id=f {attributes} src='{B}/frame'></iframe>"),
        &[(&format!("{B}/frame"), ScriptedResponse::html(&doc("")).header("Set-Cookie", "lax=1")), (&format!("{B}/next"), ScriptedResponse::html(&doc("next")))],
    )
}

#[test]
fn a_connection_has_the_origin_and_the_cookies_of_its_own_document() {
    let mut h = with_frame("");
    // The frame opens a connection to the server of the page: the server sees the origin of the frame, and the
    // cookie of the page (its default is `SameSite=Lax`) does not go with a connection of another site.
    in_frame(&mut h, 0, "sock('ws://a.test/')");
    let request = h.accept(0, "");
    assert_eq!(header(&request, "Origin").as_deref(), Some(B));
    assert_eq!(header(&request, "Cookie"), None);
    in_frame(&mut h, 0, &format!("source('{A}/stream', {{ withCredentials: true }})"));
    let request = h.request();
    let value = |name: &str| request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert_eq!((value("Origin"), value("Cookie")), (Some(B), None));
    // The same connections of the page have the cookie.
    h.eval("sock('ws://a.test/')");
    let request = h.accept(1, "");
    assert_eq!((header(&request, "Origin").as_deref(), header(&request, "Cookie").as_deref()), (Some(A), Some("a=1")));
}

#[test]
fn a_sandboxed_document_has_the_origin_null_and_no_cookie() {
    let mut h = with_frame("sandbox='allow-scripts'");
    in_frame(&mut h, 0, "sock('ws://b.test/'); source('/stream', { withCredentials: true })");
    let request = h.accept(0, "");
    assert_eq!(header(&request, "Origin").as_deref(), Some("null"));
    assert_eq!(header(&request, "Cookie"), None);
    let request = h.request();
    let value = |name: &str| request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert_eq!((value("Origin"), value("Cookie")), (Some("null"), None));
    // The URL of the document has the origin of the server, but the document has not: the stream needs CORS.
    h.response(200, &STREAM);
    assert_eq!(in_frame(&mut h, 0, "return log"), r#"["open 1","error 2"]"#);
}

#[test]
fn the_connections_close_when_their_document_goes_away() {
    // Each way to take the document of a frame away, and the navigation of the page.
    for act in ["f.remove()", "f.src = 'http://b.test/next'", "location.href = '/next'"] {
        let mut h = with_frame("");
        h.net.table.respond("GET", &format!("{A}/next"), ScriptedResponse::html(&doc("<p>next</p>")));
        in_frame(&mut h, 0, "sock('ws://s.test/one'); source('http://b.test/stream')");
        h.accept(0, "");
        h.response(200, &STREAM);
        h.eval("sock('ws://s.test/two')");
        h.accept(1, "");
        h.frames(0);
        // Events wait for the document at the time of the change.
        h.eval(act);
        h.wait(10.0);
        assert_eq!(h.frames(0), [close(1001, "")], "{act}: the server learns that the document went away");
        assert!(h.closed(0), "{act}");
        assert_eq!(h.canceled(), 1, "{act}");
        assert_eq!(h.closed(1), act.starts_with("location"), "{act}");
        // A late event of the host reaches no script.
        h.data(0, &frame(0x81, b"late"));
        h.push(NetworkEvent::Data(b"data: late\n\n".to_vec()));
        h.wait(10_000.0);
        assert_eq!(h.requests(), 1, "{act}: the source does not connect again");
        if act.starts_with("location") {
            assert_eq!(h.eval("return [document.body.textContent, log.length]"), r#"["next",0]"#);
        }
        assert_eq!(h.page.message_memory(), 0, "{act}");
    }
}

#[test]
fn an_event_does_not_go_to_a_worker_that_a_task_of_the_same_pump_ended() {
    let worker = "const w = new WebSocket('/two'); w.onmessage = () => postMessage('after'); postMessage('started');";
    let mut h = Harness::at(&format!("{A}/"), "", &[(&format!("{A}/w.js"), script(worker))]);
    h.eval("w = sock('ws://s.test/'); w.onmessage = () => { log.push('ended'); k.terminate(); }; k = new Worker('/w.js'); k.onmessage = (e) => log.push(e.data)");
    h.accept(0, "");
    h.accept(1, "");
    h.log();
    let ids: Vec<_> = h.net.state.borrow().streams.iter().map(|s| s.id).collect();
    for id in ids {
        h.net.state.borrow_mut().events.push_back((id, NetworkEvent::Data(frame(0x81, b"x"))));
    }
    h.settle();
    assert_eq!(h.log(), "ended");
    assert!(h.closed(1) && !h.closed(0));
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn a_page_with_https_opens_no_connection_without_tls() {
    let page = "https://a.test/";
    let mut h = Harness::at(page, "<iframe srcdoc='x'></iframe><iframe sandbox='allow-scripts' src='/frame'></iframe>", &[("https://a.test/frame", ScriptedResponse::html(&doc(""))), ("https://a.test/w.js", script(&format!("{TOOLS}; onmessage = (e) => {{ (0, eval)(e.data); setTimeout(() => postMessage(log.join()), 0); }};")))]);
    let attack = "sock('ws://s.test/'); source('http://s.test/stream'); sock('http://s.test/')";
    h.eval(attack);
    assert_eq!(h.log(), "error 2 | error 3 | close false 1006  | error 3 | close false 1006 ");
    in_frame(&mut h, 0, &format!("(0, eval)({:?}); {attack}", TOOLS));
    in_frame(&mut h, 1, attack);
    h.eval(&format!("k = new Worker('/w.js'); k.onmessage = (e) => log.push(e.data); k.postMessage({attack:?})"));
    h.wait(10.0);
    assert_eq!((h.streams(), h.requests()), (0, 0), "no byte goes to the network");
    // A redirect to a URL without TLS.
    h.eval("log.length = 0; source('/stream')");
    h.response(302, &[("Location", "http://s.test/stream2")]);
    assert_eq!(h.log(), "error 2");
    assert_eq!(h.requests(), 1);
    // TLS and the machine itself are permitted.
    h.eval("sock('wss://s.test/'); sock('ws://127.0.0.1:8080/'); sock('ws://localhost/')");
    assert_eq!(h.streams(), 3);
    // A document with HTTP has no such rule.
    let mut h = Harness::new();
    h.eval("sock('ws://s.test/'); sock('wss://s.test/')");
    assert_eq!(h.streams(), 2);
}

#[test]
fn a_connection_needs_the_permission_of_the_policy() {
    let with = |policy: &str| {
        let mut h = Harness::new();
        h.net.table.respond("GET", &format!("{A}/p"), ScriptedResponse::html(&doc("")).header("Content-Security-Policy", policy));
        h.page.navigate(&format!("{A}/p"));
        h.settle();
        h
    };
    for (policy, url, streams) in [
        ("connect-src 'none'", "ws://a.test/", 0),
        ("connect-src 'self'", "ws://a.test/", 1),
        ("connect-src 'self'", "ws://s.test/", 0),
        ("connect-src ws://s.test", "ws://s.test/", 1),
        ("connect-src ws:", "wss://s.test/", 1),
        ("connect-src wss:", "ws://s.test/", 0),
        ("connect-src wss://s.test/chat", "wss://s.test/chat", 1),
        ("connect-src wss://s.test/chat", "wss://s.test/other", 0),
        ("default-src 'self' 'unsafe-inline'", "wss://s.test/", 0),
    ] {
        let mut h = with(policy);
        h.eval(&format!("globalThis.seen = []; document.addEventListener('securitypolicyviolation', (e) => seen.push(e.effectiveDirective + ' ' + e.blockedURI)); sock('{url}')"));
        h.wait(10.0);
        assert_eq!(h.streams(), streams, "{policy} {url}");
        let seen = h.eval("return [seen, log]");
        assert_eq!(seen, if streams == 1 { "[[],[]]".to_string() } else { format!(r#"[["connect-src {url}"],["error 3","close false 1006 "]]"#) }, "{policy} {url}");
    }
    // `upgrade-insecure-requests` gives the connection TLS.
    let mut h = with("upgrade-insecure-requests");
    h.eval("sock('ws://s.test/')");
    let state = h.net.state.borrow();
    assert_eq!((state.streams[0].target.port, state.streams[0].target.tls), (443, true));
}

#[test]
fn a_connection_to_a_blocked_port_fails() {
    let mut h = Harness::new();
    h.eval("sock('ws://s.test:25/'); sock('wss://s.test:6667/')");
    assert_eq!(h.streams(), 0);
    assert_eq!(h.log(), "error 3 | close false 1006  | error 3 | close false 1006 ");
}

#[test]
fn a_page_has_a_limit_for_its_connections() {
    let mut h = with_frame("");
    in_frame(&mut h, 0, "for (let i = 0; i < 50; i++) { sock('ws://s.test/'); source('/stream'); }");
    let counts = (h.streams(), h.requests());
    assert_eq!(counts.0 + counts.1, 32, "the foreign documents have one half");
    h.eval("list = []; for (let i = 0; i < 100; i++) list.push(sock('ws://s.test/'))");
    assert_eq!(h.streams() + h.requests(), 64);
    assert_eq!(h.eval("return [log.filter((l) => l.startsWith('close')).length, list[99].readyState]"), "[68,3]");
    // A connection that ends gives its place back.
    h.eval("list[0].close(); log.length = 0");
    h.eval("sock('ws://s.test/'); sock('ws://s.test/')");
    assert_eq!(h.streams() + h.requests(), 65);
    // So does a document that goes away.
    h.eval("f.remove()");
    h.eval("for (let i = 0; i < 100; i++) sock('ws://s.test/')");
    assert_eq!(h.streams() + h.requests(), 65 + 32);
}

#[test]
fn the_messages_of_a_server_are_in_the_budget_of_the_messages() {
    const LIMIT: usize = 1 << 20;
    let open = || {
        let mut h = Harness::new();
        h.page.set_message_limit(LIMIT);
        h.eval("w = sock('ws://s.test/')");
        h.accept(0, "");
        h.log();
        h
    };
    // A message that does not end.
    let mut h = open();
    h.data(0, &frame(0x02, &vec![7; 900_000]));
    assert!((900_000..LIMIT).contains(&h.page.message_memory()));
    h.data(0, &frame(0x00, &vec![7; 900_000]));
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert_eq!(h.frames(0), [close(1009, "")]);
    assert_eq!(h.page.message_memory(), 0);
    // Many messages for a script that does not run: the page handles the events of one call in one queue.
    let mut h = open();
    let flood: Vec<u8> = [0x82, 0x00].repeat(100_000);
    h.data(0, &flood);
    h.settle();
    assert!(h.log().ends_with("error 3 | close false 1006 "));
    assert_eq!(h.page.message_memory(), 0);
    // A server that does not read: the messages of the script stay in the budget.
    let mut h = open();
    h.net.state.borrow_mut().room = Some(0);
    assert_eq!(h.eval("const b = new Uint8Array(400000); for (let i = 0; i < 100; i++) w.send(b); return w.bufferedAmount"), "40000000");
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert_eq!(h.page.message_memory(), 0);
    // A line of an event stream that does not end.
    let mut h = Harness::new();
    h.page.set_message_limit(LIMIT);
    h.eval("source('/stream')");
    h.response(200, &STREAM);
    h.push(NetworkEvent::Data(vec![b'x'; 900_000]));
    assert!((900_000..LIMIT).contains(&h.page.message_memory()));
    h.push(NetworkEvent::Data(vec![b'x'; 900_000]));
    assert_eq!(h.log(), "open 1 | error 2");
    assert_eq!(h.canceled(), 1);
    assert_eq!(h.page.message_memory(), 0);
    // Each other end of a stream also gives the bytes back without a collection.
    for (close, event) in [("s.close()", None), ("0", Some(NetworkEvent::Done)), ("0", Some(NetworkEvent::Error("reset".to_string())))] {
        h.eval("s = source('/stream')");
        h.response(200, &STREAM);
        h.push(NetworkEvent::Data(vec![b'x'; 900_000]));
        assert!(h.page.message_memory() >= 900_000);
        h.eval(close);
        if let Some(event) = event {
            h.push(event);
        }
        assert_eq!(h.page.message_memory(), 0);
        h.eval("s.close()");
    }
}

#[test]
fn a_frame_of_another_origin_cannot_use_the_messages_of_the_page() {
    let mut h = with_frame("");
    h.page.set_message_limit(2 << 20);
    in_frame(&mut h, 0, "w = sock('ws://s.test/')");
    h.accept(0, "");
    h.net.state.borrow_mut().room = Some(0);
    in_frame(&mut h, 0, "const b = new Uint8Array(400000); for (let i = 0; i < 100; i++) w.send(b)");
    assert_eq!(in_frame(&mut h, 0, "return log"), r#"["open 1","error 3","close false 1006 "]"#);
    h.net.state.borrow_mut().room = None;
    h.eval("w = sock('ws://s.test/')");
    h.accept(1, "");
    h.eval("w.send(new Uint8Array(1500000))");
    assert_eq!(h.frames(1).len(), 1);
}

#[test]
fn a_script_cannot_put_a_header_into_the_handshake() {
    let mut h = Harness::new();
    // The URL parser removes or encodes the line breaks, and a protocol has none.
    h.eval("sock('ws://s.test/a\\r\\nX-Evil: 1?b\\r\\nc')");
    let request = String::from_utf8(h.take(0)).unwrap();
    assert!(request.starts_with("GET /aX-Evil:%201?bc HTTP/1.1\r\n"), "{request}");
    assert_eq!(header(&request, "X-Evil"), None);
}

#[test]
fn a_server_cannot_give_a_script_an_event_of_another_socket() {
    // The frames after a Close frame, and the bytes after a failure, have no effect.
    let mut h = Harness::new();
    h.eval("sock('ws://s.test/', undefined, '1'); sock('ws://s.test/', undefined, '2')");
    h.accept(0, "");
    h.accept(1, "");
    h.log();
    h.data(0, &[frame(0x88, &[]), frame(0x81, b"late")].concat());
    h.data(0, &frame(0x81, b"late"));
    h.event(0, NetworkEvent::Response { status: 200, headers: Vec::new(), url: "http://a.test/".to_string() });
    h.event(0, NetworkEvent::Done);
    h.data(0, &frame(0x81, b"late"));
    assert_eq!(h.log(), "1close true 1005 ");
    h.data(1, &frame(0x81, b"x"));
    assert_eq!(h.log(), "2message x");
}

#[test]
fn the_bindings_do_not_use_what_a_script_changed() {
    let mut h = Harness::new();
    h.eval(
        "const bad = () => { log.push('stolen'); };
         Map.prototype.get = Map.prototype.set = bad; Array.prototype[Symbol.iterator] = bad; String.prototype.toLowerCase = bad;
         Object.defineProperty(Object.prototype, 'origin', { get: bad, set: bad, configurable: true });
         Object.defineProperty(Object.prototype, 'withCredentials', { value: true, configurable: true });
         CloseEvent = MessageEvent = Event = setTimeout = bad; WebSocket.prototype.url = 1;
         w = sock('ws://s.test/'); w.id = 0; w.state = 3; s = source('http://b.test/stream')",
    );
    h.accept(0, "");
    h.response(200, &[STREAM[0], ("Access-Control-Allow-Origin", "*")]);
    h.push(NetworkEvent::Data(b"data: 1\n\n".to_vec()));
    h.eval("w.send('x')");
    h.data(0, &frame(0x81, b"2"));
    assert_eq!(h.frames(0), [text(1, "x")]);
    h.event(0, NetworkEvent::Done);
    // `withCredentials` has no effect: the source did not give an object.
    assert_eq!(h.eval("return log"), r#"["open 1","open 1","message 1","message 2","error 3","close false 1006 "]"#);
}
