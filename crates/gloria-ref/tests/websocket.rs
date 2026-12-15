//! `WebSocket` over a true TCP connection: a server in a thread of this test, at an address of this machine.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use gloria::host::{Clock, FixedText, TestEntropy};
use gloria::net::websocket::{accept_of, parse_head};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::FileNetwork;

/// Accepts one connection, answers the handshake, sends each message back, and closes after the Close frame. The
/// messages of the test are shorter than 65536 bytes.
fn serve(listener: TcpListener) {
    let (mut stream, _) = listener.accept().expect("a connection");
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(byte(&mut stream));
    }
    let text = String::from_utf8(head).unwrap();
    let key = text.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).expect("a key");
    let response = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_of(key));
    assert!(parse_head(response.as_bytes()).unwrap().is_some());
    stream.write_all(response.as_bytes()).unwrap();
    loop {
        let first = byte(&mut stream);
        let short = byte(&mut stream) & 0x7F;
        let mut size = vec![short];
        let mut length = usize::from(short);
        if short == 126 {
            size.extend([byte(&mut stream), byte(&mut stream)]);
            length = usize::from(u16::from_be_bytes([size[1], size[2]]));
        }
        let mut mask = [0; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut data = vec![0; length];
        stream.read_exact(&mut data).unwrap();
        data.iter_mut().zip(mask.iter().cycle()).for_each(|(b, m)| *b ^= m);
        stream.write_all(&[&[first][..], &size, &data].concat()).unwrap();
        if first & 15 == 8 {
            stream.shutdown(Shutdown::Write).unwrap();
            return;
        }
    }
}

fn byte(stream: &mut TcpStream) -> u8 {
    let mut b = [0];
    stream.read_exact(&mut b).expect("a byte");
    b[0]
}

struct SystemClock(Instant);

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// Runs a script until its log has the word `close`. The result is the log.
fn page(script: &str) -> String {
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(FileNetwork::new()), clock: Box::new(SystemClock(Instant::now())), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(&format!("<!doctype html><script>var log = []; {script}</script>"), "http://a.test/");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        page.pump();
        let log = page.eval("log.join(' | ')").unwrap();
        if log.contains("close") {
            return log;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the connection did not end");
}

#[test]
fn a_page_and_a_server_send_messages() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || serve(listener));
    let log = page(&format!(
        "const w = new WebSocket('ws://127.0.0.1:{port}/x'); w.binaryType = 'arraybuffer';
         w.onopen = () => {{ log.push('open'); w.send('h\\u00e9'); w.send(new Uint8Array(60000).fill(7)); }};
         w.onmessage = (e) => {{ log.push(typeof e.data === 'string' ? e.data : e.data.byteLength + ' ' + new Uint8Array(e.data)[59999]); if (log.length === 3) w.close(3000, 'bye'); }};
         w.onclose = (e) => log.push('close ' + e.wasClean + ' ' + e.code + ' ' + e.reason);"
    ));
    assert_eq!(log, "open | h\u{e9} | 60000 7 | close true 3000 bye");
    server.join().unwrap();
}

#[test]
fn a_connection_that_the_backend_cannot_make_fails() {
    // A port of this machine that no server has, and TLS, which the backend does not have.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    for url in [format!("ws://127.0.0.1:{port}/"), format!("wss://127.0.0.1:{port}/")] {
        assert_eq!(page(&format!("const w = new WebSocket('{url}'); w.onerror = () => log.push('error'); w.onclose = (e) => log.push('close ' + e.code);")), "error | close 1006");
    }
}
