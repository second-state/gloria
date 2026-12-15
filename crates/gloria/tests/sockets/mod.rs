//! The helpers of the tests of `EventSource` and `WebSocket`: a network whose test plays the server. No test
//! connects to a server.
#![allow(dead_code)]

use gloria::host::{FixedText, ManualClock, Network, NetworkEvent, Request, RequestId, ScriptedNetwork, ScriptedResponse, StreamTarget, TestEntropy};
use gloria::net::websocket::accept_of;
use gloria::page::{Hosts, Page, Pump, Viewport};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

pub const A: &str = "http://a.test";
pub const B: &str = "http://b.test";

pub struct Stream {
    pub id: RequestId,
    pub target: StreamTarget,
    /// The bytes that the page sent and that the test did not read.
    pub sent: Vec<u8>,
    pub closed: bool,
}

#[derive(Default)]
pub struct State {
    /// The requests for a URL with `/stream`, in order.
    pub requests: Vec<(RequestId, Request)>,
    pub canceled: Vec<RequestId>,
    pub streams: Vec<Stream>,
    pub events: VecDeque<(RequestId, NetworkEvent)>,
    /// The number of bytes that the host takes from now. `None`: all bytes.
    pub room: Option<usize>,
    /// True: the host has no network streams.
    pub refuse: bool,
}

/// The requests for a URL with `/stream` and the network streams wait for the test. The other requests go to a
/// `ScriptedNetwork`.
#[derive(Clone, Default)]
pub struct TestNetwork {
    pub table: ScriptedNetwork,
    pub state: Rc<RefCell<State>>,
}

impl Network for TestNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        if request.url.contains("/stream") {
            self.state.borrow_mut().requests.push((id, request));
        } else {
            self.table.start(id, request);
        }
    }
    fn cancel(&mut self, id: RequestId) {
        let mut state = self.state.borrow_mut();
        state.events.retain(|(i, _)| *i != id);
        if let Some(stream) = state.streams.iter_mut().find(|s| s.id == id) {
            assert!(!stream.closed, "the page closes a stream one time");
            stream.closed = true;
        } else if state.requests.iter().any(|(i, _)| *i == id) {
            state.canceled.push(id);
        } else {
            drop(state);
            self.table.cancel(id);
        }
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let event = self.state.borrow_mut().events.pop_front();
        event.or_else(|| self.table.poll())
    }
    fn open_stream(&mut self, id: RequestId, target: &StreamTarget) -> bool {
        let mut state = self.state.borrow_mut();
        if !state.refuse {
            state.streams.push(Stream { id, target: target.clone(), sent: Vec::new(), closed: false });
        }
        !state.refuse
    }
    fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize {
        let mut state = self.state.borrow_mut();
        let n = state.room.unwrap_or(usize::MAX).min(bytes.len());
        if let Some(room) = &mut state.room {
            *room -= n;
        }
        let stream = state.streams.iter_mut().find(|s| s.id == id).expect("a stream");
        assert!(!stream.closed, "the page writes to a stream that it closed");
        stream.sent.extend_from_slice(&bytes[..n]);
        n
    }
}

pub struct Harness {
    pub page: Page,
    pub net: TestNetwork,
    pub clock: ManualClock,
}

/// A frame of the page: the opcode and the payload.
pub type Sent = (u8, Vec<u8>);

impl Harness {
    /// The page at `url` with `body`, and the files of a test.
    pub fn at(url: &str, body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
        let net = TestNetwork::default();
        let clock = ManualClock::new();
        let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
        let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        let mut h = Harness { page, net, clock };
        h.net.table.respond("GET", url, ScriptedResponse::html(&doc(body)));
        for (url, response) in files {
            h.net.table.respond("GET", url, response.clone());
        }
        h.page.navigate(url);
        h.settle();
        h
    }

    pub fn new() -> Harness {
        Harness::at(&format!("{A}/"), "", &[])
    }

    pub fn settle(&mut self) -> Pump {
        for _ in 0..12 {
            self.page.pump();
        }
        self.page.pump()
    }

    /// Moves the clock and runs the page.
    pub fn wait(&mut self, ms: f64) {
        self.clock.advance(ms);
        self.settle();
    }

    /// Runs the statements of a script in the page. The result is the JSON text of its value.
    pub fn eval(&mut self, code: &str) -> String {
        let out = self.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
        self.settle();
        out
    }

    /// The events that the scripts recorded since the last call.
    pub fn log(&mut self) -> String {
        self.eval("return log.splice(0).join(' | ')").trim_matches('"').to_string()
    }

    pub fn streams(&self) -> usize {
        self.net.state.borrow().streams.len()
    }

    pub fn closed(&self, index: usize) -> bool {
        self.net.state.borrow().streams[index].closed
    }

    /// Takes the bytes that the page sent on a stream.
    pub fn take(&self, index: usize) -> Vec<u8> {
        std::mem::take(&mut self.net.state.borrow_mut().streams[index].sent)
    }

    /// An event of the network for a stream.
    pub fn event(&mut self, index: usize, event: NetworkEvent) {
        let id = self.net.state.borrow().streams[index].id;
        self.net.state.borrow_mut().events.push_back((id, event));
        self.settle();
    }

    pub fn data(&mut self, index: usize, bytes: &[u8]) {
        self.event(index, NetworkEvent::Data(bytes.to_vec()));
    }

    /// Reads the request of the handshake and accepts it. `more` has the other headers of the response. The result
    /// is the request.
    pub fn accept(&mut self, index: usize, more: &str) -> String {
        let request = String::from_utf8(self.take(index)).expect("text");
        let response = accept_response(&request, more);
        self.data(index, response.as_bytes());
        request
    }

    /// The frames that the page sent on a stream. Each frame is masked.
    pub fn frames(&self, index: usize) -> Vec<Sent> {
        client_frames(&self.take(index))
    }

    /// An event for the last request of an `EventSource`.
    pub fn push(&mut self, event: NetworkEvent) {
        let id = self.net.state.borrow().requests.last().expect("a request").0;
        self.net.state.borrow_mut().events.push_back((id, event));
        self.settle();
    }

    pub fn response(&mut self, status: u16, headers: &[(&str, &str)]) {
        let request = self.request();
        let headers = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        self.push(NetworkEvent::Response { status, headers, url: request.url });
    }

    /// The last request of an `EventSource`.
    pub fn request(&self) -> Request {
        self.net.state.borrow().requests.last().expect("a request").1.clone()
    }

    pub fn requests(&self) -> usize {
        self.net.state.borrow().requests.len()
    }

    pub fn canceled(&self) -> usize {
        self.net.state.borrow().canceled.len()
    }

    /// The error lines of the console.
    pub fn console(&mut self) -> String {
        self.page.take_log().into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")
    }
}

/// `sock(url, protocols)` and `source(url, init)` make an object that records its events in `log`.
pub const TOOLS: &str = "var log = [];
var attempt = (f) => { try { return String(f()); } catch (e) { return 'throws ' + e.name; } };
var watch = (o, tag) => {
  o.onopen = () => log.push(tag + 'open ' + o.readyState);
  o.onerror = () => log.push(tag + 'error ' + o.readyState);
  o.onmessage = (e) => log.push(tag + 'message ' + (typeof e.data === 'string' ? e.data : e.data.constructor.name));
  o.onclose = (e) => log.push(tag + 'close ' + e.wasClean + ' ' + e.code + ' ' + e.reason);
  return o;
};
var sock = (url, protocols, tag = '') => watch(new WebSocket(url, protocols), tag);
var source = (url, init, tag = '') => watch(new EventSource(url, init), tag);";

pub fn doc(body: &str) -> String {
    format!("<!doctype html><title>t</title><script>{TOOLS}</script><body>{body}</body>")
}

pub fn script(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", body.as_bytes())
}

/// A correct response for the request of a handshake.
pub fn accept_response(request: &str, more: &str) -> String {
    let key = header(request, "Sec-WebSocket-Key").expect("a key");
    format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n{more}\r\n", accept_of(&key))
}

pub fn header(request: &str, name: &str) -> Option<String> {
    request.lines().skip(1).filter_map(|l| l.split_once(": ")).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string())
}

/// A frame of the server.
pub fn frame(first: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    match payload.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= 0xFFFF => {
            out.push(126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}

pub fn client_frames(mut bytes: &[u8]) -> Vec<Sent> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        assert_eq!(bytes[0] & 0x70, 0, "a reserved bit");
        assert_ne!(bytes[0] & 0x80, 0, "a fragment");
        assert_ne!(bytes[1] & 0x80, 0, "a frame without a mask");
        let opcode = bytes[0] & 15;
        let (size, at) = match bytes[1] & 0x7F {
            126 => (u16::from_be_bytes([bytes[2], bytes[3]]) as usize, 4),
            127 => (u64::from_be_bytes(bytes[2..10].try_into().unwrap()) as usize, 10),
            n => (n as usize, 2),
        };
        let mask: [u8; 4] = bytes[at..at + 4].try_into().unwrap();
        let data = &bytes[at + 4..at + 4 + size];
        out.push((opcode, data.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m).collect()));
        bytes = &bytes[at + 4 + size..];
    }
    out
}

pub fn text(opcode: u8, data: &str) -> Sent {
    (opcode, data.as_bytes().to_vec())
}

pub fn close(code: u16, reason: &str) -> Sent {
    let mut data = code.to_be_bytes().to_vec();
    data.extend_from_slice(reason.as_bytes());
    (8, data)
}

/// A network whose servers accept each network stream with its first subprotocol, and send each message and each
/// Close frame back. The host `refused.test` takes no stream. The requests go to the table.
struct EchoNetwork {
    table: ScriptedNetwork,
    events: VecDeque<(RequestId, NetworkEvent)>,
    open: Vec<RequestId>,
}

impl Network for EchoNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        self.table.start(id, request);
    }
    fn cancel(&mut self, id: RequestId) {
        self.events.retain(|(i, _)| *i != id);
        self.table.cancel(id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.events.pop_front().or_else(|| self.table.poll())
    }
    fn open_stream(&mut self, _: RequestId, target: &StreamTarget) -> bool {
        target.host != "refused.test"
    }
    fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize {
        // The page writes one request or one frame in a call.
        if !self.open.contains(&id) {
            self.open.push(id);
            let request = std::str::from_utf8(bytes).expect("text");
            let protocol = header(request, "Sec-WebSocket-Protocol").map(|p| format!("Sec-WebSocket-Protocol: {}\r\n", p.split(", ").next().unwrap()));
            self.events.push_back((id, NetworkEvent::Data(accept_response(request, &protocol.unwrap_or_default()).into_bytes())));
            return bytes.len();
        }
        for (opcode, payload) in client_frames(bytes) {
            self.events.push_back((id, NetworkEvent::Data(frame(0x80 | opcode, &payload))));
            if opcode == 8 {
                self.events.push_back((id, NetworkEvent::Done));
            }
        }
        bytes.len()
    }
}

/// A page without a document that has the network `EchoNetwork`.
pub fn echo_page(table: &ScriptedNetwork, clock: &ManualClock) -> Page {
    let network = EchoNetwork { table: table.clone(), events: VecDeque::new(), open: Vec::new() };
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 })
}
