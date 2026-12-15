//! `WebSocket` (WebSockets Standard, <https://websockets.spec.whatwg.org/>), and the limit for the connections that
//! stay open (`WebSocket` and `EventSource`).
//!
//! The host gives a network stream (`Network::open_stream`), and the page does the protocol (`crate::net::websocket`).
//! A socket is a record of Rust (`Sockets`, in `page::Core::sockets`). The object of a script knows only the number
//! of its record. The origin, the cookies, and the global scope of a socket come from the state of the caller
//! (`page::Core`), never from the bindings.
//!
//! The events of a socket wait in one queue of the page, and `Page::give_socket_events` gives each of them to the
//! global scope of the socket in a task. Each message that waits and each message that the host did not take owns a
//! part of the budget of the messages (`worker::Hub::memory`).
//!
//! The design is in docs/browser-design.md, section 9, "WebSocket and EventSource".

use crate::budget::{Budget, Charge};
use crate::host::{NetworkEvent, RequestId, StreamTarget};
use crate::js;
use crate::navigate::{add_fetch_metadata, potentially_trustworthy};
use crate::net::url::{Host, Url};
use crate::net::websocket::{self, Handshake, Item, Reader};
use crate::page::{Core, LogLevel, Page};
use crate::worker::{Home, Life, MAX_QUEUE_BYTES};
use gloria_js::Value;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// The largest number of connections of the `WebSocket` and `EventSource` objects of a page. The foreign global
/// scopes together get one half.
pub(crate) const MAX_CONNECTIONS: usize = 64;

/// The largest number of tasks of sockets in one `Page::pump`. The other events wait for the next call.
const MAX_TASKS: usize = 1024;

/// The bytes that an event or a frame needs in addition to its payload. Without them, the messages without a
/// payload have no limit.
const ITEM_BYTES: usize = 64;

/// The time in milliseconds for the opening handshake, with the connection.
const OPEN_MS: f64 = 120_000.0;
/// The time in milliseconds for the Close frame of the server after the host took the Close frame of the page.
const CLOSE_MS: f64 = 10_000.0;
/// The time in milliseconds for the end of the stream after the two Close frames.
const END_MS: f64 = 2_000.0;
/// While the host does not take all bytes, the page asks for a `pump` after this number of milliseconds.
const WRITE_RETRY_MS: f64 = 10.0;

/// What a script gets.
pub(crate) enum Event {
    /// The connection is open, with this subprotocol.
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    /// The closing handshake started.
    Closing,
    Closed(End),
}

/// The end of a connection, for the `error` event and for the `CloseEvent`.
pub(crate) struct End {
    error: bool,
    clean: bool,
    code: u16,
    reason: String,
}

/// Bytes that the host did not take.
struct Out {
    bytes: Vec<u8>,
    /// The number of bytes that the host took.
    at: usize,
    /// The number of bytes of the payload that the host did not take, for `bufferedAmount`. The payload is the last
    /// part of `bytes`.
    payload: usize,
    /// The part of the budget. A pong has none: a socket has at most two, with at most 125 bytes each.
    charge: Option<Charge>,
}

struct Socket {
    home: Home,
    foreign: bool,
    /// The URL of the script, for the log.
    url: String,
    /// The same URL with the scheme `http` or `https`, for the cookies.
    http: Url,
    /// `Some` until the response of the opening handshake came. `head` has the bytes of the response.
    handshake: Option<Handshake>,
    head: Vec<u8>,
    reader: Reader,
    out: VecDeque<Out>,
    /// The bytes of `out` that the host did not take, and the bytes of their payloads.
    out_bytes: usize,
    buffered: usize,
    /// The payload of the last ping that got no answer. A server that does not read its pongs gets only one
    /// (RFC 6455, section 5.5.3).
    ping: Option<Vec<u8>>,
    /// The page sent its Close frame, or the frame is in `out`: it sends nothing after it.
    close_sent: bool,
    /// The Close frame of the server.
    received: Option<(Option<u16>, String)>,
    /// The connection fails at this time of the Clock if the next step did not come.
    deadline: f64,
    /// The stream is closed. The record stays until the script has the last event.
    ended: bool,
    /// The bytes of the events of this socket in the queue.
    waiting: usize,
    /// The part of the budget for the message or the response that is not complete.
    held: Option<Charge>,
    /// The part of the connections of the page. It goes back when the stream closes.
    connection: Option<Charge>,
}

/// The sockets of a page and the events that wait for their scripts.
pub(crate) struct Sockets {
    map: BTreeMap<u32, Socket>,
    /// The events, in the order of their tasks: the number of the socket and the event.
    queue: VecDeque<(u32, Event, Option<Charge>)>,
    /// The open connections of the `WebSocket` and `EventSource` objects. Each of them owns a `Charge` of 1.
    connections: Rc<Budget>,
}

impl Default for Sockets {
    fn default() -> Sockets {
        Sockets { map: BTreeMap::new(), queue: VecDeque::new(), connections: Rc::new(Budget::new(MAX_CONNECTIONS, MAX_CONNECTIONS)) }
    }
}

impl Sockets {
    /// The part of a new connection. `None`: the page has too many connections.
    pub(crate) fn connect(&self, foreign: bool) -> Option<Charge> {
        Charge::take(&self.connections, 1, foreign)
    }

    pub(crate) fn contains(&self, id: RequestId) -> bool {
        self.map.contains_key(&id.0)
    }

    /// True if the worker `id` has a socket: its script can get an event.
    pub(crate) fn held_by_worker(&self, id: u32) -> bool {
        self.map.values().any(|s| s.home.worker == id)
    }

    /// `bufferedAmount` of the socket `id` of the global scope `doc`: the bytes of the messages that the host did
    /// not take.
    pub(crate) fn buffered(&self, id: u32, doc: u64) -> usize {
        self.map.get(&id).filter(|s| s.home.doc == doc).map_or(0, |s| s.buffered)
    }

    fn push(&mut self, id: u32, event: Event, charge: Option<Charge>) {
        self.queue.push_back((id, event, charge));
    }
}

impl Socket {
    fn put(&mut self, bytes: Vec<u8>, payload: usize, charge: Charge) {
        self.out_bytes += bytes.len();
        self.buffered += payload;
        self.out.push_back(Out { bytes, at: 0, payload, charge: Some(charge) });
    }
}

impl Core {
    /// True if a request to this URL is mixed content (Mixed Content, "Should fetching request be blocked as mixed
    /// content?"): the URL is not potentially trustworthy, and the document of the caller, or a document around
    /// it, came with HTTPS. The page makes the check only for `WebSocket` and `EventSource`.
    pub(crate) fn is_mixed_content(&mut self, target: &Url) -> bool {
        if potentially_trustworthy(target) {
            return false;
        }
        let secure = |url: &str| url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"));
        // The URL of a document with a sandboxed origin is in `url`, and the URL that gives the origin of an
        // `about:srcdoc` document is `origin_url`.
        if secure(&self.url) || secure(self.origin_url()) || secure(&self.top_url) {
            return true;
        }
        // A worker with a `data:` URL has no URL of its owner.
        let worker = self.worker_id;
        if self.workers.rec(worker).is_some_and(|r| secure(&r.owner_origin_url)) {
            return true;
        }
        let mut around = self.ancestors(self.frame_id);
        around.push(self.frame_id);
        self.frames.iter().any(|f| around.contains(&f.id) && secure(&f.parent_origin_url))
    }

    /// `new WebSocket(url, protocols)`: makes the record and opens the stream. `url` has the scheme `ws` or `wss`.
    /// The result is the number of the socket. A connection that the page or the host refuses fails as each other
    /// connection does: the script gets the events `error` and `close`.
    pub(crate) fn open_socket(&mut self, url: &Url, protocols: Vec<String>, foreign: bool) -> u32 {
        let id = self.new_request_id();
        let mut http = url.clone();
        http.set_protocol(if url.scheme() == "wss" { "https" } else { "http" });
        let home = Home { doc: self.doc_id, frame: self.frame_id, worker: self.worker_id };
        let mut socket = Socket {
            home,
            foreign,
            url: url.href(),
            http,
            handshake: None,
            head: Vec::new(),
            reader: Reader::new(MAX_QUEUE_BYTES),
            out: VecDeque::new(),
            out_bytes: 0,
            buffered: 0,
            ping: None,
            close_sent: false,
            received: None,
            deadline: self.clock_now() + OPEN_MS,
            ended: false,
            waiting: 0,
            held: None,
            connection: None,
        };
        if let Err(reason) = self.start_socket(id, &mut socket, url, protocols) {
            self.fail_socket(id.0, &mut socket, None, reason);
        }
        self.sockets.map.insert(id.0, socket);
        id.0
    }

    fn start_socket(&mut self, id: RequestId, socket: &mut Socket, url: &Url, protocols: Vec<String>) -> Result<(), &'static str> {
        if self.is_mixed_content(&socket.http) {
            return Err("a document that came with HTTPS does not open a connection without TLS");
        }
        let host = match url.host_record() {
            Some(Host::Ipv6(_)) => url.hostname().trim_matches(['[', ']']).to_string(),
            Some(_) => url.hostname(),
            None => return Err("the URL has no host"),
        };
        socket.connection = Some(self.sockets.connect(socket.foreign).ok_or("the page has too many open connections")?);
        let mut nonce = [0u8; 16];
        self.hosts.entropy.fill(&mut nonce);
        // The headers of the standard. The request has no `Referer` header, and it does not use the cache.
        let mut headers = vec![("Pragma".to_string(), "no-cache".to_string()), ("Cache-Control".to_string(), "no-cache".to_string())];
        headers.extend(self.common_headers("").into_iter().filter(|(name, _)| name != "Accept"));
        headers.push(("Origin".to_string(), self.origin.serialize()));
        if let Some(cookie) = self.cookie_header_for(&socket.http, "GET") {
            headers.push(("Cookie".to_string(), cookie));
        }
        let site = self.site_of(&socket.http);
        add_fetch_metadata(&mut headers, &socket.http, site, "websocket", "empty", false);
        let (handshake, request) = Handshake::new(&socket.http, &headers, protocols, nonce);
        let charge = Charge::take(&self.workers.memory, request.len(), socket.foreign).ok_or("the page has no memory for the connection")?;
        let target = StreamTarget { host, port: socket.http.port_or_default().unwrap_or(80), tls: url.scheme() == "wss" };
        if !self.hosts.network.open_stream(id, &target) {
            socket.connection = None;
            return Err("the host does not support the connection");
        }
        socket.handshake = Some(handshake);
        socket.put(request, 0, charge);
        Ok(())
    }

    /// Puts a frame after the bytes that wait. False: the page has no memory for it.
    fn queue_frame(&mut self, socket: &mut Socket, opcode: u8, payload: &[u8]) -> bool {
        if socket.out_bytes + payload.len() > MAX_QUEUE_BYTES {
            return false;
        }
        // A payload of a script goes into the budget before the copy.
        let Some(charge) = Charge::take(&self.workers.memory, payload.len() + ITEM_BYTES, socket.foreign) else { return false };
        // Each frame has a new mask that the script cannot predict (RFC 6455, section 5.3).
        let bytes = websocket::frame(opcode, payload, self.random().to_be_bytes());
        let data = matches!(opcode, websocket::TEXT | websocket::BINARY);
        socket.put(bytes, if data { payload.len() } else { 0 }, charge);
        true
    }

    /// `send()` of the socket `id` of the global scope of the caller. False: the socket is not open, and the bytes
    /// go nowhere. A message for which the page has no memory closes the connection, as the standard says.
    pub(crate) fn send_socket(&mut self, id: u32, opcode: u8, payload: &[u8]) -> bool {
        let doc = self.doc_id;
        let Some(mut s) = self.take_socket(id, |s| s.home.doc == doc) else { return false };
        let open = !s.ended && !s.close_sent && s.handshake.is_none();
        let sent = open && self.queue_frame(&mut s, opcode, payload);
        if open && !sent {
            self.fail_socket(id, &mut s, Some(1001), "the page has no memory for the message");
        }
        self.sockets.map.insert(id, s);
        sent
    }

    /// `close()` of the socket `id` of the global scope of the caller. `fail`: the connection fails, because the
    /// script did not get the `open` event or the page has no memory for a message.
    pub(crate) fn close_socket(&mut self, id: u32, fail: bool, code: Option<u16>, reason: &str) {
        let doc = self.doc_id;
        let Some(mut s) = self.take_socket(id, |s| s.home.doc == doc) else { return };
        if !s.ended {
            if fail || s.handshake.is_some() {
                self.fail_socket(id, &mut s, Some(1001), "the page closed the WebSocket before the connection was open, or it has no memory");
            } else if !s.close_sent {
                self.start_close(id, &mut s, code, reason);
            }
        }
        self.sockets.map.insert(id, s);
    }

    /// Sends the Close frame. No frame goes after it.
    fn start_close(&mut self, id: u32, s: &mut Socket, code: Option<u16>, reason: &str) {
        if !self.queue_frame(s, websocket::CLOSE, &websocket::close_payload(code, reason)) {
            return self.fail_socket(id, s, None, "the page has no memory for the message");
        }
        s.close_sent = true;
        // The time limit starts when the host has the frame: the messages before it can need more time.
        s.deadline = f64::INFINITY;
    }

    /// Takes a socket out of the map for a change. The caller puts it back.
    fn take_socket(&mut self, id: u32, belongs: impl Fn(&Socket) -> bool) -> Option<Socket> {
        self.sockets.map.get(&id).filter(|s| belongs(s))?;
        self.sockets.map.remove(&id)
    }

    /// "Fail the WebSocket connection". With `code`, the server gets a Close frame, if the stream takes it.
    fn fail_socket(&mut self, id: u32, s: &mut Socket, code: Option<u16>, reason: &str) {
        self.log(LogLevel::Error, format!("The WebSocket connection to '{}' failed: {reason}", s.url));
        if let Some(code) = code {
            self.say_goodbye(id, s, code);
        }
        self.end_socket(id, s, End { error: true, clean: false, code: 1006, reason: String::new() });
    }

    /// Gives the host a Close frame, if no other bytes wait. The page does not wait for an answer.
    fn say_goodbye(&mut self, id: u32, s: &Socket, code: u16) {
        if s.handshake.is_none() && !s.close_sent && s.out.is_empty() {
            let frame = websocket::frame(websocket::CLOSE, &websocket::close_payload(Some(code), ""), self.random().to_be_bytes());
            self.hosts.network.write_stream(RequestId(id), &frame);
        }
    }

    /// Closes the stream and gives the script its last events.
    fn end_socket(&mut self, id: u32, s: &mut Socket, end: End) {
        if s.connection.is_some() {
            self.hosts.network.cancel(RequestId(id));
        }
        s.ended = true;
        s.connection = None;
        s.handshake = None;
        s.held = None;
        s.head = Vec::new();
        s.reader = Reader::new(0);
        self.sockets.push(id, Event::Closed(end), None);
    }

    /// The stream of a socket ended, or the page waits no longer for its end.
    fn finish_socket(&mut self, id: u32, s: &mut Socket, reason: &str) {
        match s.received.take() {
            Some((code, text)) => {
                // The page queued its Close frame when it got the one of the server.
                let clean = s.close_sent;
                self.end_socket(id, s, End { error: false, clean, code: code.unwrap_or(1005), reason: text });
            }
            // RFC 6455, section 7.2.1: a stream that ends without a Close frame fails the connection.
            None => self.fail_socket(id, s, None, reason),
        }
    }

    /// Handles a network event of a network stream.
    pub(crate) fn socket_event(&mut self, id: RequestId, event: NetworkEvent) {
        let id = id.0;
        let Some(mut s) = self.take_socket(id, |s| !s.ended) else { return };
        match event {
            NetworkEvent::Data(bytes) => self.socket_data(id, &mut s, &bytes),
            NetworkEvent::Done => self.finish_socket(id, &mut s, "the server closed the stream"),
            NetworkEvent::Error(message) => self.finish_socket(id, &mut s, &message),
            // A network stream has no response.
            NetworkEvent::Response { .. } => {}
        }
        self.sockets.map.insert(id, s);
    }

    fn socket_data(&mut self, id: u32, s: &mut Socket, bytes: &[u8]) {
        let mut head = Vec::new();
        let mut rest = bytes;
        if s.handshake.is_some() {
            s.head.extend_from_slice(bytes);
            match websocket::parse_head(&s.head) {
                Ok(None) => return,
                Err(reason) => return self.fail_socket(id, s, None, reason),
                Ok(Some(start)) => {
                    let url = s.http.href();
                    self.store_cookies(&url, &start.headers, false);
                    match s.handshake.take().map(|h| h.check(&start)) {
                        Some(Ok(protocol)) => self.sockets.push(id, Event::Open(protocol), None),
                        Some(Err(reason)) => return self.fail_socket(id, s, None, &reason),
                        None => return,
                    }
                    s.deadline = f64::INFINITY;
                    head = std::mem::take(&mut s.head);
                    rest = &head[start.size..];
                }
            }
        }
        // The server sends nothing after its Close frame.
        while s.received.is_none() && !s.ended {
            match s.reader.next(&mut rest) {
                Ok(None) => break,
                Ok(Some(item)) => self.socket_item(id, s, item),
                Err(v) => return self.fail_socket(id, s, Some(v.code), v.reason),
            }
        }
        drop(head);
        // The message that is not complete.
        s.held = None;
        if !s.ended && s.reader.held() > 0 {
            s.held = Charge::take(&self.workers.memory, s.reader.held(), s.foreign);
            if s.held.is_none() {
                self.fail_socket(id, s, Some(1009), "the page has no memory for the message of the server");
            }
        }
    }

    fn socket_item(&mut self, id: u32, s: &mut Socket, item: Item) {
        let (event, bytes) = match item {
            Item::Ping(data) => {
                s.ping = Some(data);
                return;
            }
            Item::Close(code, reason) => {
                if !s.close_sent {
                    self.sockets.push(id, Event::Closing, None);
                    self.start_close(id, s, code, "");
                }
                if !s.ended {
                    s.received = Some((code, reason));
                    s.deadline = self.clock_now() + END_MS;
                }
                return;
            }
            // The script called `close()`: it gets no message after that.
            Item::Text(_) | Item::Binary(_) if s.close_sent => return,
            Item::Text(text) => {
                let bytes = text.len();
                (Event::Text(text), bytes)
            }
            Item::Binary(data) => {
                let bytes = data.len();
                (Event::Binary(data), bytes)
            }
        };
        // The bytes of the message were in `held`.
        s.held = None;
        let bytes = bytes + ITEM_BYTES;
        let charge = if s.waiting + bytes > MAX_QUEUE_BYTES + ITEM_BYTES { None } else { Charge::take(&self.workers.memory, bytes, s.foreign) };
        let Some(charge) = charge else {
            return self.fail_socket(id, s, Some(1009), "the page has no memory for the messages that wait for the script");
        };
        s.waiting += bytes;
        self.sockets.push(id, event, Some(charge));
    }

    /// Gives the bytes that wait to the host, and ends the sockets whose time is over.
    pub(crate) fn drive_sockets(&mut self) {
        let now = self.clock_now();
        let ids: Vec<u32> = self.sockets.map.iter().filter(|(_, s)| !s.ended && (!s.out.is_empty() || s.ping.is_some() || s.deadline <= now)).map(|(id, _)| *id).collect();
        for id in ids {
            let Some(mut s) = self.take_socket(id, |_| true) else { continue };
            loop {
                // A pong goes between two frames, and nothing goes after the Close frame.
                if s.out.front().is_none_or(|o| o.at == 0) {
                    if let Some(data) = s.ping.take().filter(|_| !s.close_sent) {
                        // The pong of an earlier ping that the host did not take.
                        if s.out.front().is_some_and(|o| o.charge.is_none()) {
                            s.out_bytes -= s.out.pop_front().map_or(0, |o| o.bytes.len());
                        }
                        let bytes = websocket::frame(websocket::PONG, &data, self.random().to_be_bytes());
                        s.out_bytes += bytes.len();
                        s.out.push_front(Out { bytes, at: 0, payload: 0, charge: None });
                    }
                }
                let Some(out) = s.out.front_mut() else { break };
                let taken = self.hosts.network.write_stream(RequestId(id), &out.bytes[out.at..]);
                out.at += taken;
                s.out_bytes -= taken;
                let left = out.payload.min(out.bytes.len() - out.at);
                s.buffered -= out.payload - left;
                out.payload = left;
                if out.at < out.bytes.len() {
                    break;
                }
                s.out.pop_front();
            }
            if s.close_sent && s.out.is_empty() && s.deadline == f64::INFINITY {
                s.deadline = now + CLOSE_MS;
            }
            if s.deadline <= now {
                self.finish_socket(id, &mut s, "the server did not answer in time");
            }
            self.sockets.map.insert(id, s);
        }
    }

    /// The time at which the sockets need the next `pump`.
    pub(crate) fn sockets_next_timer(&self) -> Option<f64> {
        let now = self.clock_now();
        if !self.sockets.queue.is_empty() {
            return Some(now);
        }
        let open = self.sockets.map.values().filter(|s| !s.ended);
        // After `drive_sockets`, only a host that did not take all bytes leaves something in `out`.
        open.map(|s| if s.out.is_empty() { s.deadline } else { s.deadline.min(now + WRITE_RETRY_MS) }).filter(|t| t.is_finite()).reduce(f64::min)
    }

    /// Closes the sockets of the global scope `doc` that went away, or all sockets of the page (`None`). The
    /// server gets the code 1001 ("going away"), and the script gets no event.
    pub(crate) fn close_sockets(&mut self, doc: Option<u64>) {
        let gone: Vec<u32> = self.sockets.map.iter().filter(|(_, s)| doc.is_none_or(|doc| s.home.doc == doc)).map(|(id, _)| *id).collect();
        if gone.is_empty() {
            return;
        }
        for id in &gone {
            let Some(s) = self.sockets.map.remove(id) else { continue };
            if !s.ended {
                self.say_goodbye(*id, &s, 1001);
                self.hosts.network.cancel(RequestId(*id));
            }
        }
        // The map has the order of the numbers, so `gone` is sorted.
        self.sockets.queue.retain(|(id, ..)| gone.binary_search(id).is_err());
    }
}

impl Page {
    /// Gives the events of the sockets to their global scopes: one task for each event, in the order of the queue.
    /// A worker in a task that runs in slices gets its events after the task.
    pub(crate) fn give_socket_events(&mut self) {
        if self.c.sockets.queue.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.c.sockets.queue);
        let long = self.long_workers();
        let mut waiting = VecDeque::new();
        let mut tasks = 0;
        while tasks < MAX_TASKS {
            let Some((id, event, charge)) = pending.pop_front() else { break };
            // A task of this call can close the global scope of the socket.
            let Some(s) = self.c.sockets.map.get_mut(&id) else { continue };
            let home = s.home;
            if home.worker != 0 && long.contains(&home.worker) {
                waiting.push_back((id, event, charge));
                continue;
            }
            s.waiting -= charge.as_ref().map_or(0, Charge::bytes);
            let left = s.buffered;
            if let Event::Closed(_) = event {
                self.c.sockets.map.remove(&id);
            }
            // A worker that called `close()` or that ended runs no more tasks.
            if home.worker != 0 && self.c.workers.rec(home.worker).is_none_or(|r| r.life != Life::Running) {
                continue;
            }
            tasks += 1;
            let run = move |page: &mut Page| {
                if page.c.doc_id != home.doc || page.c.dead {
                    return;
                }
                page.task(move |vm| {
                    let mut args = vec![Value::num(id as f64)];
                    match event {
                        Event::Open(protocol) => args.extend([vm.str("open"), vm.str(&protocol)]),
                        Event::Text(text) => args.extend([vm.str("message"), vm.str(&text)]),
                        Event::Binary(bytes) => args.extend([vm.str("message"), js::net::new_buffer(vm, &bytes)?]),
                        Event::Closing => args.push(vm.str("closing")),
                        Event::Closed(end) => args.extend([vm.str("closed"), Value::num(left as f64), Value::bool(end.error), Value::bool(end.clean), Value::num(end.code as f64), vm.str(&end.reason)]),
                    }
                    drop(charge);
                    js::hook(vm, "socketEvent", &args)?;
                    Ok(())
                });
            };
            if home.worker != 0 {
                self.in_worker(home.worker, run);
            } else {
                self.in_frame(home.frame, run);
            }
        }
        // The events that came in the tasks are after the events that wait. The loop skips the events of a socket
        // that a task closed.
        while let Some(event) = waiting.pop_back() {
            pending.push_front(event);
        }
        pending.append(&mut self.c.sockets.queue);
        self.c.sockets.queue = pending;
    }
}
