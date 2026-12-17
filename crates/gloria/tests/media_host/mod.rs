//! The helpers of the tests of the media elements: a media host with a format of its own, and a network that gives the
//! files in parts.
//!
//! A file is the line `GMED duration width height` and padding. The byte at the part `t / duration` of the file is
//! the data of the time `t`. A video has 10 frames for each second, and the red part of a frame is its number.
#![allow(dead_code)]

use gloria::host::*;
use gloria::page::{Hosts, InputEvent, Key, Modifiers, Page, PointerButton, Pump, Viewport};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

pub const A: &str = "http://a.test";
pub const B: &str = "http://b.test";

#[derive(Default)]
pub struct Player {
    pub source: Option<MediaSource>,
    pub commands: Vec<String>,
    /// The events of the test. They go before the events of the host.
    pub events: VecDeque<MediaEvent>,
    meta: Option<(f64, u32, u32)>,
    playing: bool,
    seeking: bool,
    ended: bool,
    ready: Option<MediaReady>,
    position: f64,
    since: f64,
    rate: f64,
    shown: Option<u64>,
    pub closed: bool,
}

#[derive(Default)]
pub struct State {
    pub players: BTreeMap<u64, Player>,
    /// The host gives this position in the place of the right one.
    pub position: Option<f64>,
    /// The host gives this frame in the place of the right one.
    pub frame: Option<MediaFrame>,
    pub polls: usize,
    pub frames: usize,
}

#[derive(Clone)]
pub struct TestMedia {
    pub state: Rc<RefCell<State>>,
    clock: ManualClock,
}

impl TestMedia {
    pub fn new(clock: &ManualClock) -> TestMedia {
        TestMedia { state: Rc::default(), clock: clock.clone() }
    }
}

impl Player {
    fn now(&self, now: f64) -> f64 {
        let end = self.meta.map_or(0.0, |m| m.0);
        let moves = self.playing && !self.seeking && self.ready >= Some(MediaReady::Future);
        (self.position + if moves { (now - self.since) / 1000.0 * self.rate } else { 0.0 }).min(end)
    }

    fn settle(&mut self, now: f64) {
        self.position = self.now(now);
        self.since = now;
    }

    /// The place of the data of a time.
    fn place(&self, time: f64, size: u64) -> u64 {
        let end = self.meta.map_or(1.0, |m| m.0);
        let part = if end.is_finite() { time / end } else { 0.0 };
        ((part * size as f64) as u64).min(size.saturating_sub(1))
    }
}

impl MediaHost for TestMedia {
    fn can_play(&self, mime_type: &str) -> CanPlay {
        match mime_type {
            "video/gmed" | "audio/gmed" => CanPlay::Maybe,
            t if t.contains("gmed") && t.contains("codecs") => CanPlay::Probably,
            _ => CanPlay::No,
        }
    }
    fn open(&mut self, player: PlayerId, source: &MediaSource) -> bool {
        if source.mime_type.starts_with("image/") {
            return false;
        }
        self.state.borrow_mut().players.insert(player.0, Player { source: Some(source.clone()), rate: 1.0, ..Default::default() });
        true
    }
    fn poll(&mut self, player: PlayerId, file: &mut MediaFile) -> Option<MediaEvent> {
        let mut state = self.state.borrow_mut();
        state.polls += 1;
        let p = state.players.get_mut(&player.0).expect("a player");
        assert!(!p.closed);
        if let Some(event) = p.events.pop_front() {
            return Some(event);
        }
        let now = self.clock.now();
        let mut byte = [0; 1];
        if p.meta.is_none() {
            let mut head = [0; 64];
            let MediaRead::Bytes(n) = file.read(0, &mut head) else { return None };
            let text = String::from_utf8_lossy(&head[..n]).to_string();
            let words: Vec<&str> = text.lines().next().unwrap_or("").split(' ').collect();
            let ["GMED", duration, width, height] = words[..] else { return Some(MediaEvent::Error("Format error".to_string())) };
            let meta = (duration.parse().unwrap(), width.parse().unwrap(), height.parse().unwrap());
            p.meta = Some(meta);
            return Some(MediaEvent::Metadata { duration: meta.0, width: meta.1, height: meta.2 });
        }
        let size = file.size().unwrap_or(1);
        p.settle(now);
        if p.seeking {
            if matches!(file.read(p.place(p.position, size), &mut byte), MediaRead::Wait) {
                return None;
            }
            p.seeking = false;
            p.ready = None;
            return Some(MediaEvent::Seeked);
        }
        // The data for the position, and for one second after it.
        let end = p.meta.unwrap().0;
        let ready = match file.read(p.place(p.position, size), &mut byte) {
            MediaRead::Wait => None,
            _ => match file.read(p.place((p.position + 1.0).min(end), size), &mut byte) {
                MediaRead::Wait => Some(MediaReady::Current),
                _ => Some(MediaReady::Enough),
            },
        };
        if let Some(ready) = ready.filter(|r| Some(*r) != p.ready) {
            p.ready = Some(ready);
            return Some(MediaEvent::Ready(ready));
        }
        if p.playing && !p.ended && p.position >= end {
            p.ended = true;
            return Some(MediaEvent::Ended);
        }
        None
    }
    fn command(&mut self, player: PlayerId, command: MediaCommand) {
        let now = self.clock.now();
        let mut state = self.state.borrow_mut();
        let p = state.players.get_mut(&player.0).expect("a player");
        assert!(!p.closed);
        p.settle(now);
        p.commands.push(format!("{command:?}"));
        match command {
            MediaCommand::Play => (p.playing, p.ended) = (true, false),
            MediaCommand::Pause => p.playing = false,
            MediaCommand::Seek(to) => {
                assert!(to >= 0.0 && to <= p.meta.unwrap().0, "{to}");
                (p.position, p.seeking, p.ended, p.shown) = (to, true, false, None);
            }
            MediaCommand::Rate { rate, .. } => p.rate = rate,
            MediaCommand::Volume(v) => assert!((0.0..=1.0).contains(&v)),
        }
    }
    fn position(&mut self, player: PlayerId) -> f64 {
        let state = self.state.borrow();
        state.position.unwrap_or_else(|| state.players[&player.0].now(self.clock.now()))
    }
    fn frame(&mut self, player: PlayerId) -> Option<MediaFrame> {
        let mut state = self.state.borrow_mut();
        state.frames += 1;
        if let Some(frame) = &state.frame {
            return Some(frame.clone());
        }
        let p = state.players.get_mut(&player.0).expect("a player");
        let (_, width, height) = p.meta?;
        let index = (p.now(self.clock.now()) * 10.0 + 1e-6) as u64;
        if width == 0 || p.shown.replace(index) == Some(index) {
            return None;
        }
        let rgba = [index as u8, 100, 200, 255].repeat((width * height) as usize);
        Some(MediaFrame { width, height, rgba, time: index as f64 / 10.0, until: (index + 1) as f64 / 10.0 })
    }
    fn close(&mut self, player: PlayerId) {
        let mut state = self.state.borrow_mut();
        let p = state.players.get_mut(&player.0).expect("a player");
        assert!(!std::mem::replace(&mut p.closed, true), "the page closes a player one time");
    }
}

/// A file of the format of the test host with `size` bytes.
pub fn gmed(duration: &str, width: u32, height: u32, size: usize) -> Vec<u8> {
    let mut out = format!("GMED {duration} {width} {height}\n").into_bytes();
    out.resize(size.max(64), b'.');
    out
}

#[derive(Clone)]
pub struct File {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
    /// The server answers a `Range` header with a part.
    pub ranges: bool,
    pub headers: Vec<(String, String)>,
    /// The server stops after this number of bytes of each response, and the connection stays open.
    pub hold: Option<usize>,
}

impl File {
    pub fn new(mime_type: &'static str, bytes: Vec<u8>) -> File {
        File { bytes, mime_type, ranges: true, headers: Vec::new(), hold: None }
    }
    pub fn header(mut self, name: &str, value: &str) -> File {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

#[derive(Default)]
pub struct Net {
    pub files: HashMap<String, File>,
    pub requests: Vec<(RequestId, Request)>,
    pub canceled: Vec<RequestId>,
    pub events: VecDeque<(RequestId, NetworkEvent)>,
}

#[derive(Clone, Default)]
pub struct FileNetwork(pub Rc<RefCell<Net>>);

impl Network for FileNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        let mut net = self.0.borrow_mut();
        let range = request.headers.iter().find(|h| h.0.eq_ignore_ascii_case("range")).map(|h| h.1.clone());
        let file = net.files.get(&request.url).cloned();
        let url = request.url.clone();
        net.requests.push((id, request));
        let Some(file) = file else {
            net.events.push_back((id, NetworkEvent::Response { status: 404, headers: Vec::new(), url }));
            net.events.push_back((id, NetworkEvent::Done));
            return;
        };
        let mut headers = vec![("Content-Type".to_string(), file.mime_type.to_string())];
        headers.extend(file.headers.iter().cloned());
        let total = file.bytes.len();
        let from = range.filter(|_| file.ranges).map(|r| r["bytes=".len()..].trim_end_matches('-').parse::<usize>().unwrap().min(total));
        let body = &file.bytes[from.unwrap_or(0)..];
        headers.push(("Content-Length".to_string(), body.len().to_string()));
        if let Some(from) = from {
            headers.push(("Content-Range".to_string(), format!("bytes {from}-{}/{total}", total.saturating_sub(1))));
        }
        net.events.push_back((id, NetworkEvent::Response { status: if from.is_some() { 206 } else { 200 }, headers, url }));
        let body = body[..file.hold.unwrap_or(usize::MAX).min(body.len())].to_vec();
        for part in body.chunks(64 * 1024) {
            net.events.push_back((id, NetworkEvent::Data(part.to_vec())));
        }
        if file.hold.is_none() {
            net.events.push_back((id, NetworkEvent::Done));
        }
    }
    fn cancel(&mut self, id: RequestId) {
        let mut net = self.0.borrow_mut();
        net.events.retain(|(i, _)| *i != id);
        net.canceled.push(id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.0.borrow_mut().events.pop_front()
    }
}

pub struct Harness {
    pub page: Page,
    pub net: FileNetwork,
    pub clock: ManualClock,
    pub media: TestMedia,
}

/// `watch(element)` records the events of an element in `log`, each with the two states and the letters `P` (paused),
/// `S` (seeking), and `E` (ended).
pub const TOOLS: &str = "var log = [];
var EVENTS = ['loadstart', 'progress', 'suspend', 'abort', 'error', 'emptied', 'stalled', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough', 'playing', 'waiting', 'seeking', 'seeked', 'ended', 'durationchange', 'timeupdate', 'play', 'pause', 'ratechange', 'resize', 'volumechange'];
var st = (v) => 'n' + v.networkState + 'r' + v.readyState + (v.paused ? 'P' : '') + (v.seeking ? 'S' : '') + (v.ended ? 'E' : '');
var watch = (v, skip = []) => { for (const t of EVENTS) if (!skip.includes(t)) v.addEventListener(t, (e) => { if (e.target === v) log.push(t + '(' + st(v) + ')'); }); return v; };
var played = (p, tag = 'play') => { p.then(() => log.push(tag + '-ok'), (e) => log.push(tag + '-' + e.name)); };
var attempt = (f) => { try { return String(f()); } catch (e) { return 'throws ' + e.name; } };";

pub fn doc(body: &str) -> String {
    format!("<!doctype html><title>t</title><script>{TOOLS}</script><body style='margin:0'>{body}</body>")
}

impl Harness {
    /// The page `http://a.test/` with a media host if `host` is true.
    pub fn make(host: bool, body: &str, files: &[(&str, File)]) -> Harness {
        let net = FileNetwork::default();
        let clock = ManualClock::new();
        let media = TestMedia::new(&clock);
        let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
        let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        if host {
            page.set_media_host(Box::new(media.clone()));
        }
        let mut h = Harness { page, net, clock, media };
        h.file(&format!("{A}/"), File::new("text/html", doc(body).into_bytes()));
        for (url, file) in files {
            h.file(url, file.clone());
        }
        h.page.navigate(&format!("{A}/"));
        h.settle();
        h
    }

    /// A page with a media host and the files `v.gm` (1 s, 64x48) and `a.gm` (1 s, sound).
    pub fn new(body: &str) -> Harness {
        Harness::with(body, &[])
    }

    pub fn with(body: &str, files: &[(&str, File)]) -> Harness {
        let mut all = vec![("http://a.test/v.gm", File::new("video/gmed", gmed("1", 64, 48, 1000))), ("http://a.test/a.gm", File::new("audio/gmed", gmed("1", 0, 0, 1000)))];
        all.extend(files.iter().cloned());
        Harness::make(true, body, &all)
    }

    pub fn file(&mut self, url: &str, file: File) {
        self.net.0.borrow_mut().files.insert(url.to_string(), file);
    }

    pub fn settle(&mut self) -> Pump {
        for _ in 0..12 {
            self.page.pump();
        }
        self.page.pump()
    }

    /// Moves the clock in steps and runs the page.
    pub fn wait(&mut self, ms: f64) {
        let mut left = ms;
        while left > 0.0 {
            let step = left.min(50.0);
            self.clock.advance(step);
            self.settle();
            left -= step;
        }
    }

    pub fn eval(&mut self, code: &str) -> String {
        let out = self.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
        self.settle();
        out
    }

    /// The events that the scripts recorded since the last call.
    pub fn log(&mut self) -> String {
        self.eval("return log.splice(0).join(' ')").trim_matches('"').to_string()
    }

    /// The user presses a key: the document has an activation.
    pub fn touch(&mut self) {
        self.click(390.0, 290.0);
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.page.handle_event(InputEvent::PointerMove { x, y });
        self.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
        self.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
        self.settle();
    }

    pub fn key(&mut self, key: Key) {
        self.page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers: Modifiers::default() });
        self.page.handle_event(InputEvent::KeyUp { key, modifiers: Modifiers::default() });
        self.settle();
    }

    /// The commands that the last player got.
    pub fn commands(&self) -> String {
        self.media.state.borrow().players.values().last().map_or(String::new(), |p| p.commands.join(" "))
    }

    pub fn open_players(&self) -> usize {
        self.media.state.borrow().players.values().filter(|p| !p.closed).count()
    }

    /// An event of the last player.
    pub fn player_event(&mut self, event: MediaEvent) {
        self.media.state.borrow_mut().players.values_mut().last().expect("a player").events.push_back(event);
        self.settle();
    }

    pub fn clock_now(&self) -> f64 {
        self.clock.now()
    }

    /// The requests for a URL with `text`.
    pub fn requests(&self, text: &str) -> Vec<Request> {
        self.net.0.borrow().requests.iter().filter(|r| r.1.url.contains(text)).map(|r| r.1.clone()).collect()
    }
}

pub fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.clone())
}
