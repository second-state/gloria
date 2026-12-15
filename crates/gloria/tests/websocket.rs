//! `WebSocket`: the handshake, the messages, the close, and the failures. The host gives a network stream
//! (`Network::open_stream`), and the page does the protocol. The attack tests are in `tests/sockets_security.rs`.

mod sockets;

use gloria::host::NetworkEvent;
use sockets::{client_frames, close, frame, header, script, text, Harness, A};

/// A page with one open socket `w` at `ws://s.test/`.
fn open() -> Harness {
    let mut h = Harness::new();
    h.eval("w = sock('ws://s.test/')");
    h.accept(0, "");
    assert_eq!(h.log(), "open 1");
    h
}

#[test]
fn the_interfaces() {
    let mut h = Harness::new();
    h.net.state.borrow_mut().refuse = true;
    assert_eq!(
        h.eval("const w = new WebSocket('ws://s.test/a?b'); return [w.url, w.readyState, w.bufferedAmount, w.extensions, w.protocol, w.binaryType, w.onopen, w instanceof EventTarget, String(w), WebSocket.length, WebSocket.prototype.close.length, WebSocket.prototype.send.length, WebSocket.CONNECTING, w.OPEN, WebSocket.CLOSING, w.CLOSED]"),
        r#"["ws://s.test/a?b",0,0,"","","blob",null,true,"[object WebSocket]",1,0,1,0,1,2,3]"#
    );
    assert_eq!(
        h.eval("const c = new CloseEvent('close', { wasClean: 1, code: 65537, reason: 'r', bubbles: true }), d = new CloseEvent('x'); return [c.wasClean, c.code, c.reason, c.bubbles, c instanceof Event, String(c), d.wasClean, d.code, d.reason, attempt(() => new CloseEvent())]"),
        r#"[true,1,"r",true,true,"[object CloseEvent]",false,0,"","throws TypeError"]"#
    );
    assert_eq!(h.eval("const w = new WebSocket('ws://s.test/'); const out = []; for (const v of ['arraybuffer', 'x', 'blob', 'arraybuffer']) { w.binaryType = v; out.push(w.binaryType); } return out"), r#"["arraybuffer","arraybuffer","blob","arraybuffer"]"#);
    assert_eq!(h.eval("return [attempt(() => WebSocket('ws://s.test/')), attempt(() => WebSocket.prototype.url), attempt(() => WebSocket.prototype.send.call({}, 'x'))]"), r#"["throws TypeError","throws TypeError","throws TypeError"]"#);
}

#[test]
fn the_constructor_checks_the_url_and_the_protocols() {
    let mut h = Harness::at(&format!("{A}/dir/page"), "", &[]);
    assert_eq!(
        h.eval("return ['x?y', '//b.test:81', 'http://c.test/', 'HTTPS://D.test', 'wss://e.test:443/'].map((u) => new WebSocket(u).url)"),
        r#"["ws://a.test/dir/x?y","ws://b.test:81/","ws://c.test/","wss://d.test/","wss://e.test/"]"#
    );
    assert_eq!(
        h.eval("return [() => new WebSocket(), ...['ftp://a.test/', 'ws://', 'ws://a b/', 'ws://a.test/#f', 'ws://a.test/#', 'data:,x', 'blob:http://a.test/1'].map((u) => () => new WebSocket(u))].map(attempt)"),
        r#"["throws TypeError","throws SyntaxError","throws SyntaxError","throws SyntaxError","throws SyntaxError","throws SyntaxError","throws SyntaxError","throws SyntaxError"]"#
    );
    assert_eq!(
        h.eval("return ['', 'a b', 'a,b', 'a\\r\\nX: 1', '\\u00e9', ['a', 'A'], ['ok', '']].map((p) => attempt(() => new WebSocket('ws://a.test/', p)))"),
        format!("[{}]", [r#""throws SyntaxError""#; 7].join(","))
    );
    assert_eq!(h.streams(), 5, "a constructor that throws opens no connection");
}

#[test]
fn the_handshake_has_the_headers_of_the_standard() {
    let mut h = Harness::at(&format!("{A}/dir/page"), "<script>document.cookie = 'k=v; path=/'; document.cookie = 'strict=1; path=/; samesite=strict'; document.cookie = 'dir=no; path=/dir'</script>", &[]);
    h.eval("w = sock('ws://user:pass@a.test:8080/chat?x=1', ['one', 'two'])");
    {
        let state = h.net.state.borrow();
        let t = &state.streams[0].target;
        assert_eq!((t.host.as_str(), t.port, t.tls), ("a.test", 8080, false));
    }
    let request = h.accept(0, "Sec-WebSocket-Protocol: two\r\nSet-Cookie: from=socket\r\n");
    assert!(request.starts_with("GET /chat?x=1 HTTP/1.1\r\nHost: a.test:8080\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n"), "{request}");
    assert!(request.ends_with("\r\n\r\n"));
    for (name, value) in [
        ("Origin", A),
        ("Cookie", "k=v; strict=1"),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Protocol", "one, two"),
        ("Cache-Control", "no-cache"),
        ("Pragma", "no-cache"),
    ] {
        assert_eq!(header(&request, name).as_deref(), Some(value), "{name}");
    }
    assert!(header(&request, "User-Agent").is_some());
    for name in ["Referer", "Authorization", "Accept", "Sec-WebSocket-Extensions"] {
        assert_eq!(header(&request, name), None, "{name}");
    }
    assert_eq!(h.log(), "open 1");
    assert_eq!(h.eval("return [w.protocol, document.cookie.includes('from=socket')]"), r#"["two",true]"#);
    // The target of TLS, of an IPv6 address, and of a default port. Each connection has a new key.
    h.eval("sock('wss://s.test/'); sock('ws://[::1]:90/')");
    let requests = [1, 2].map(|i| String::from_utf8(h.take(i)).unwrap());
    // The Fetch Metadata headers go only to a URL that is potentially trustworthy.
    for (name, value) in [("Sec-Fetch-Mode", "websocket"), ("Sec-Fetch-Dest", "empty"), ("Sec-Fetch-Site", "cross-site")] {
        assert_eq!(header(&requests[0], name).as_deref(), Some(value), "{name}");
    }
    let keys = requests.map(|r| header(&r, "Sec-WebSocket-Key"));
    assert_ne!(keys[0], keys[1]);
    let state = h.net.state.borrow();
    let targets: Vec<_> = state.streams[1..].iter().map(|s| (s.target.host.as_str(), s.target.port, s.target.tls)).collect();
    assert_eq!(targets, [("s.test", 443, true), ("::1", 90, false)]);
}

#[test]
fn messages_go_in_each_direction() {
    let mut h = open();
    h.eval("w.send('h\\u00e9'); w.send(new Uint8Array([1, 2, 3]).subarray(1)); w.send(new Uint8Array([4]).buffer); w.send(new Blob(['b'])); w.send(5); w.send('')");
    assert_eq!(h.frames(0), [text(1, "h\u{e9}"), (2, vec![2, 3]), (2, vec![4]), (2, b"b".to_vec()), text(1, "5"), text(1, "")]);
    h.data(0, &[frame(0x81, "t\u{e9}".as_bytes()), frame(0x82, &[1, 2])].concat());
    assert_eq!(h.log(), "message t\u{e9} | message Blob");
    h.eval("w.binaryType = 'arraybuffer'; w.onmessage = (e) => log.push([e instanceof MessageEvent, e.origin, e.lastEventId, e.source, e.ports.length, new Uint8Array(e.data).join()].join())");
    // A message in fragments with a ping between them.
    h.data(0, &[frame(0x02, &[1]), frame(0x89, b"hi"), frame(0x00, &[2]), frame(0x80, &[3])].concat());
    assert_eq!(h.log(), "true,ws://s.test,,,0,1,2,3");
    assert_eq!(h.frames(0), [text(10, "hi")]);
    // Frames that come with the response of the handshake.
    h.eval("sock('ws://s.test/two', undefined, '2 ')");
    let request = String::from_utf8(h.take(1)).unwrap();
    h.data(1, &[sockets::accept_response(&request, "").as_bytes(), &frame(0x81, b"early")].concat());
    assert_eq!(h.log(), "2 open 1 | 2 message early");
}

#[test]
fn each_event_is_a_task() {
    let mut h = open();
    h.eval("w.onmessage = (e) => { log.push('m' + e.data); Promise.resolve().then(() => log.push('p' + e.data)); }");
    h.data(0, &[frame(0x81, b"1"), frame(0x81, b"2")].concat());
    assert_eq!(h.log(), "m1 | p1 | m2 | p2");
}

#[test]
fn the_script_closes_the_connection() {
    let mut h = open();
    assert_eq!(h.eval("return [w.close(3000, 'by\\u00e9'), w.readyState, w.close(), w.send('late'), w.bufferedAmount]"), "[null,2,null,null,4]");
    assert_eq!(h.frames(0), [close(3000, "by\u{e9}")]);
    // A message that comes before the Close frame of the server has no event.
    h.data(0, &[frame(0x81, b"late"), frame(0x88, &close(3001, "ok").1)].concat());
    assert_eq!(h.log(), "");
    h.event(0, NetworkEvent::Done);
    assert_eq!(h.log(), "close true 3001 ok");
    assert!(h.closed(0));
    assert_eq!(h.eval("w.send('x'); return [w.readyState, w.bufferedAmount]"), "[3,5]");
    // Without a code, the frame has no payload.
    let mut h = open();
    h.eval("w.close()");
    assert_eq!(h.frames(0), [(8, Vec::new())]);
    h.data(0, &frame(0x88, &[]));
    // A server that does not close the stream: the page closes it.
    assert_eq!(h.log(), "");
    h.wait(2500.0);
    assert_eq!(h.log(), "close true 1005 ");
    assert!(h.closed(0));
}

#[test]
fn the_server_closes_the_connection() {
    let mut h = open();
    h.eval("w.onclose = (e) => log.push([e.type, e instanceof CloseEvent, e.wasClean, e.code, e.reason, e.bubbles, e.cancelable].join())");
    h.data(0, &[frame(0x81, b"last"), frame(0x88, &close(1001, "bye").1), b"garbage".to_vec()].concat());
    assert_eq!(h.frames(0), [close(1001, "")]);
    assert_eq!(h.eval("return w.readyState"), "2");
    h.event(0, NetworkEvent::Done);
    assert_eq!(h.log(), "message last | close,true,true,1001,bye,false,false");
    // The Close frame and the end of the stream come at the same time.
    let mut h = open();
    let id = h.net.state.borrow().streams[0].id;
    h.net.state.borrow_mut().events.extend([(id, NetworkEvent::Data(frame(0x88, &close(1000, "").1))), (id, NetworkEvent::Done)]);
    h.settle();
    assert_eq!(h.log(), "close true 1000 ");
}

#[test]
fn close_checks_its_arguments() {
    let mut h = open();
    assert_eq!(
        h.eval("const long = '\\u00e9'.repeat(62); return [999, 1001, 2999, 5000, 0, NaN, -1, 'x', 1e9].map((c) => attempt(() => w.close(c))).concat(attempt(() => w.close(1000, long)), attempt(() => w.close(undefined, long)), w.readyState)"),
        format!("[{},{},1]", [r#""throws InvalidAccessError""#; 9].join(","), [r#""throws SyntaxError""#; 2].join(","))
    );
    // `[Clamp]` rounds to the nearest even number.
    h.eval("w.close(999.6)");
    assert_eq!(h.frames(0), [close(1000, "")]);
}

#[test]
fn send_before_the_connection_is_open() {
    let mut h = Harness::new();
    assert_eq!(h.eval("w = sock('ws://s.test/'); return [attempt(() => w.send('x')), attempt(() => w.send()), w.bufferedAmount]"), r#"["throws InvalidStateError","throws TypeError",0]"#);
    // `close` before the connection is open: the connection fails.
    assert_eq!(h.eval("w.close(); return w.readyState"), "2");
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert!(h.closed(0));
}

#[test]
fn buffered_amount_has_the_bytes_that_the_host_did_not_take() {
    let mut h = open();
    h.net.state.borrow_mut().room = Some(9);
    // The number does not go down in a task.
    assert_eq!(h.eval("w.send('h\\u00e9llo'); w.send(new Uint8Array(10)); w.send(new Blob(['xyz'])); return w.bufferedAmount"), "19");
    // Six bytes are the header of the first frame.
    assert_eq!(h.eval("return w.bufferedAmount"), "16");
    let pump = h.settle();
    assert!(pump.next_timer.is_some_and(|t| t <= gloria::host::Clock::now(&h.clock) + 10.0), "the page asks for the next pump while bytes wait");
    h.net.state.borrow_mut().room = None;
    h.settle();
    assert_eq!(h.eval("return w.bufferedAmount"), "0");
    assert_eq!(h.frames(0), [text(1, "h\u{e9}llo"), (2, vec![0; 10]), (2, b"xyz".to_vec())]);
    // The bytes that did not go away stay in the number after the end.
    h.net.state.borrow_mut().room = Some(0);
    h.eval("w.send('abc')");
    h.event(0, NetworkEvent::Error("reset".to_string()));
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert_eq!(h.eval("w.send('de'); return w.bufferedAmount"), "5");
}

#[test]
fn the_host_takes_the_bytes_in_parts() {
    let mut h = Harness::new();
    h.net.state.borrow_mut().room = Some(0);
    h.eval("w = sock('ws://s.test/')");
    for _ in 0..500 {
        h.net.state.borrow_mut().room = Some(1);
        h.page.pump();
    }
    h.net.state.borrow_mut().room = None;
    h.settle();
    h.accept(0, "");
    h.eval("w.send('a'.repeat(300)); w.close()");
    assert_eq!(client_frames(&h.take(0)), [text(1, &"a".repeat(300)), (8, Vec::new())]);
}

#[test]
fn a_server_that_sends_pings_gets_the_last_pong() {
    let mut h = open();
    h.net.state.borrow_mut().room = Some(0);
    h.eval("w.send('m')");
    for i in 0..100u8 {
        h.data(0, &frame(0x89, &[i]));
    }
    h.net.state.borrow_mut().room = None;
    h.settle();
    // The host took nothing until now: the first pong waits in the queue, and the last ping replaced the others.
    let frames = h.frames(0);
    assert!(frames.len() <= 3, "{frames:?}");
    assert!(frames.contains(&(10, vec![99])) && frames.contains(&text(1, "m")), "{frames:?}");
}

#[test]
fn a_connection_that_fails_gives_error_and_close() {
    // The host has no network streams (the default of `Network::open_stream`).
    let mut h = Harness::new();
    h.net.state.borrow_mut().refuse = true;
    assert_eq!(h.eval("w = sock('ws://s.test/'); return w.readyState"), "0");
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert!(h.console().contains("ws://s.test/"));
    // The host cannot connect.
    let mut h = Harness::new();
    h.eval("w = sock('ws://s.test/')");
    h.event(0, NetworkEvent::Error("refused".to_string()));
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    // The server does not accept the handshake. The script does not learn why.
    for response in ["HTTP/1.1 404 Not Found\r\n\r\n", "HTTP/1.1 101 x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n", "SSH-2.0-x\r\n"] {
        let mut h = Harness::new();
        h.eval("w = sock('ws://s.test/')");
        h.data(0, response.as_bytes());
        assert_eq!(h.log(), "error 3 | close false 1006 ", "{response}");
        assert!(h.closed(0));
    }
    // A subprotocol that the page did not offer, and no subprotocol where the page offered one.
    for (protocols, more) in [("undefined", "Sec-WebSocket-Protocol: a\r\n"), ("'a'", "Sec-WebSocket-Protocol: b\r\n"), ("'a'", "")] {
        let mut h = Harness::new();
        h.eval(&format!("w = sock('ws://s.test/', {protocols})"));
        h.accept(0, more);
        assert_eq!(h.log(), "error 3 | close false 1006 ");
    }
    // The stream ends without a Close frame.
    let mut h = open();
    h.event(0, NetworkEvent::Done);
    assert_eq!(h.log(), "error 3 | close false 1006 ");
}

#[test]
fn a_frame_that_is_not_valid_closes_the_connection() {
    for (bytes, code) in [(&b"\xC1\x00"[..], 1002), (b"\x81\x01\xFF", 1007), (b"\x82\x7F\x00\x00\x00\x01\x00\x00\x00\x00", 1009), (b"\x88\x02\x03\xEE", 1002)] {
        let mut h = open();
        h.data(0, &[&frame(0x81, b"good"), bytes].concat());
        assert_eq!(h.frames(0), [close(code, "")]);
        assert_eq!(h.log(), "message good | error 3 | close false 1006 ");
        assert!(h.closed(0));
    }
}

#[test]
fn a_server_that_does_not_answer_has_a_time_limit() {
    let mut h = Harness::new();
    h.eval("w = sock('ws://s.test/')");
    let pump = h.settle();
    assert!(pump.next_timer.is_some(), "the page asks the host for a pump at the time limit");
    assert!(!pump.loading, "a connection does not keep the page in the state of a load");
    h.wait(119_000.0);
    assert_eq!(h.log(), "");
    h.wait(2_000.0);
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    // The closing handshake. Its time starts when the host has all messages and the Close frame.
    let mut h = open();
    h.net.state.borrow_mut().room = Some(3);
    h.eval("w.send('a long message'); w.close()");
    h.wait(60_000.0);
    assert_eq!(h.log(), "");
    h.net.state.borrow_mut().room = None;
    h.settle();
    assert_eq!(h.frames(0), [text(1, "a long message"), (8, Vec::new())]);
    h.wait(9_000.0);
    assert_eq!(h.log(), "");
    h.wait(2_000.0);
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    let mut h = open();
    assert_eq!(h.settle().next_timer, None, "an open connection needs no timer");
    h.eval("w.close()");
    h.wait(11_000.0);
    assert_eq!(h.log(), "error 3 | close false 1006 ");
    assert!(h.closed(0));
}

#[test]
fn a_worker_has_the_two_interfaces() {
    let worker = format!("{}; onmessage = async (e) => {{ try {{ postMessage(await (0, eval)(e.data)); }} catch (x) {{ postMessage('throws ' + x); }} }};", sockets::TOOLS);
    let mut h = Harness::at(&format!("{A}/"), "", &[(&format!("{A}/w.js"), script(&worker))]);
    h.eval("k = new Worker('/w.js'); k.onmessage = (e) => log.push(e.data); k.postMessage(\"w = sock('/live'); 'w ' + w.url\")");
    assert_eq!(h.log(), "w ws://a.test/live");
    let request = h.accept(0, "");
    assert_eq!(header(&request, "Origin").as_deref(), Some(A));
    h.data(0, &frame(0x81, b"hello"));
    h.eval("k.postMessage(\"w.send('back'); log.join()\")");
    assert_eq!(h.log(), "open 1,message hello");
    assert_eq!(h.frames(0), [text(1, "back")]);
    h.eval("k.postMessage(\"s = source('/stream'); log = []; s.url\")");
    h.response(200, &[("Content-Type", "text/event-stream")]);
    h.push(NetworkEvent::Data(b"data: 1\n\n".to_vec()));
    h.eval("k.postMessage('log.join()')");
    assert_eq!(h.log(), "http://a.test/stream | open 1,message 1");
    // The end of the worker closes its connections.
    h.eval("k.terminate()");
    assert!(h.closed(0));
    assert_eq!(h.frames(0), [close(1001, "")]);
    assert_eq!(h.canceled(), 1);
    // `close()` of the worker also.
    h.eval("k = new Worker('/w.js'); k.postMessage(\"sock('/live'); source('/stream'); setTimeout(close, 5)\")");
    h.wait(10.0);
    assert!(h.closed(1));
    assert_eq!(h.canceled(), 2);
}

#[test]
fn a_worker_without_references_lives_while_its_socket_is_open() {
    let mut h = Harness::at(&format!("{A}/"), "", &[(&format!("{A}/w.js"), script("const w = new WebSocket('/live'); w.onmessage = (e) => postMessage(e.data);"))]);
    h.eval("new Worker('/w.js').onmessage = (e) => log.push(e.data)");
    h.accept(0, "");
    h.page.gc();
    h.wait(100.0);
    h.data(0, &frame(0x81, b"still here"));
    assert_eq!(h.log(), "still here");
}
