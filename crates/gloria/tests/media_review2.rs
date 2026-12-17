//! The attack tests of a second independent review of the media elements: a server that sends a large part at once,
//! a host that reads at each place, text tracks of other origins, a position of the host that does not move, the
//! text of the cues, elements that go to a document that no page shows, and a random test.

mod media_host;

use gloria::host::*;
use gloria::page::{Hosts, Key, Page, Viewport};
use media_host::{gmed, File, Harness, TestMedia, A, B};
use std::cell::RefCell;
use std::rc::Rc;

/// Runs a test on a thread, and fails if it does not end in time: a loop without an end must not stop the run.
fn in_time(seconds: u64, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            f();
            let _ = tx.send(());
        })
        .expect("a thread");
    match rx.recv_timeout(std::time::Duration::from_secs(seconds)) {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the test failed"),
        Err(_) => panic!("the test did not end in {seconds} s"),
    }
}

/// A network that answers the requests for the URLs of `manual` only with the events that a test gives.
struct ManualNet(media_host::FileNetwork, Vec<String>, Rc<RefCell<Vec<(RequestId, Request)>>>);

impl Network for ManualNet {
    fn start(&mut self, id: RequestId, request: Request) {
        if self.1.iter().any(|u| request.url.ends_with(u.as_str())) {
            self.2.borrow_mut().push((id, request));
        } else {
            self.0.start(id, request);
        }
    }
    fn cancel(&mut self, id: RequestId) {
        self.0.cancel(id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.0.poll()
    }
}

type Manual = Rc<RefCell<Vec<(RequestId, Request)>>>;

/// A page with a media host (the one of the harness if `host` is `None`) whose network leaves the requests for the URLs
/// of `manual` to the test.
fn page(body: &str, files: &[(&str, File)], host: Option<Box<dyn MediaHost>>, manual: &[&str], text: Box<dyn TextHost>) -> (Harness, Manual) {
    let net = media_host::FileNetwork::default();
    let clock = ManualClock::new();
    let media = TestMedia::new(&clock);
    let asked = Manual::default();
    let network = ManualNet(net.clone(), manual.iter().map(|s| s.to_string()).collect(), asked.clone());
    let hosts = Hosts { text, network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.set_media_host(host.unwrap_or_else(|| Box::new(media.clone())));
    let mut h = Harness { page, net, clock, media };
    h.file(&format!("{A}/"), File::new("text/html", media_host::doc(body).into_bytes()));
    h.file(&format!("{A}/v.gm"), File::new("video/gmed", gmed("1", 64, 48, 1000)));
    for (url, file) in files {
        h.file(url, file.clone());
    }
    h.page.navigate(&format!("{A}/"));
    h.settle();
    (h, asked)
}

fn answer(h: &Harness, id: RequestId, status: u16, headers: &[(&str, String)], url: &str, body: Vec<u8>, done: bool) {
    let headers = headers.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
    let mut net = h.net.0.borrow_mut();
    net.events.push_back((id, NetworkEvent::Response { status, headers, url: url.to_string() }));
    net.events.push_back((id, NetworkEvent::Data(body)));
    if done {
        net.events.push_back((id, NetworkEvent::Done));
    }
}

/// A server sends a file that is larger than the budget in one part.
#[test]
fn a_large_part_without_room_does_not_stop_the_page() {
    for ranges in [false, true] {
        in_time(60, move || {
            let (mut h, asked) = page("<video id=v muted></video>", &[], None, &["big.gm"], Box::new(FixedText::new()));
            h.page.set_media_limit(1 << 20);
            h.eval("v.src = 'big.gm'");
            let id = asked.borrow().last().unwrap().0;
            let bytes = gmed("10", 8, 8, 3 << 20);
            let mut headers = vec![("Content-Type", "video/gmed".to_string()), ("Content-Length", bytes.len().to_string())];
            if ranges {
                headers.push(("Content-Range", format!("bytes 0-{}/{}", bytes.len() - 1, bytes.len())));
            }
            answer(&h, id, if ranges { 206 } else { 200 }, &headers, &format!("{A}/big.gm"), bytes, false);
            h.wait(200.0);
            assert!(h.page.media_memory() <= 1 << 20);
            // A server with ranges gets a request for the rest later. The page cannot ask another server for a part, so
            // the file fails.
            assert_eq!(h.eval("return [v.readyState, v.error && v.error.code]"), if ranges { "[4,null]" } else { "[0,4]" });
        });
    }
}

/// A media host whose decoder reads at a place that a file gives: each number of a `u64`.
#[derive(Clone)]
struct Reader {
    at: Rc<RefCell<u64>>,
    read: Rc<RefCell<Vec<MediaRead>>>,
}

impl MediaHost for Reader {
    fn can_play(&self, _: &str) -> CanPlay {
        CanPlay::Maybe
    }
    fn open(&mut self, _: PlayerId, _: &MediaSource) -> bool {
        true
    }
    fn poll(&mut self, _: PlayerId, file: &mut MediaFile) -> Option<MediaEvent> {
        let mut buffer = [0; 64];
        let at = *self.at.borrow();
        let result = file.read(at, &mut buffer);
        self.read.borrow_mut().push(result);
        None
    }
    fn command(&mut self, _: PlayerId, _: MediaCommand) {}
    fn position(&mut self, _: PlayerId) -> f64 {
        0.0
    }
    fn close(&mut self, _: PlayerId) {}
}

#[test]
fn a_host_reads_at_each_place() {
    for at in [u64::MAX, u64::MAX - 10, 1 << 63, 1 << 53] {
        let reader = Reader { at: Rc::new(RefCell::new(at)), read: Rc::default() };
        let (mut h, asked) = page("<video id=v muted preload=auto></video>", &[], Some(Box::new(reader.clone())), &["x.gm"], Box::new(FixedText::new()));
        h.eval("v.src = 'x.gm'");
        // The server answers each request with the part that it names, and with more bytes than it states.
        for _ in 0..4 {
            for (id, request) in std::mem::take(&mut *asked.borrow_mut()) {
                let Some(range) = media_host::header(&request, "Range") else { continue };
                let from: u64 = range["bytes=".len()..].trim_end_matches('-').parse().unwrap();
                let headers = [("Content-Range", format!("bytes {from}-{}/*", from.saturating_add(99)))];
                answer(&h, id, 206, &headers, &format!("{A}/x.gm"), vec![7; 300], false);
            }
            h.wait(100.0);
        }
        // A read of a place without bytes waits, or it gives the bytes of that place.
        assert!(reader.read.borrow().iter().all(|r| matches!(r, MediaRead::Wait | MediaRead::End | MediaRead::Bytes(1..=64))), "{at}: {:?}", reader.read.borrow());
    }
}

#[test]
fn a_text_track_of_another_origin_after_a_redirect_of_the_host() {
    // The host followed a redirect: the URL of the response is of another origin.
    let (mut h, asked) = page("<video id=v src=v.gm muted><track id=k default src=t.vtt></video>", &[], None, &["t.vtt"], Box::new(FixedText::new()));
    let id = asked.borrow().last().unwrap().0;
    let secret = b"WEBVTT\n\n00:00.000 --> 00:01.000\nsecret of b".to_vec();
    answer(&h, id, 200, &[("Content-Type", "text/vtt".to_string())], &format!("{B}/secret.vtt"), secret, true);
    h.wait(50.0);
    assert_eq!(h.eval("return [k.readyState, k.track.cues.length]"), "[3,0]");
}

#[test]
fn a_local_text_track_has_the_limit_of_a_file() {
    let mut h = Harness::new("<video id=v src=v.gm muted><track id=k default></video><video id=w src=v.gm muted><track id=j default></video>");
    let big = "'WEBVTT\\n\\n' + '00:00.000 --> 00:01.000\\nabc\\n\\n'.repeat(150000)";
    h.eval(&format!("k.src = URL.createObjectURL(new Blob([{big}])); j.src = 'data:text/vtt,' + encodeURIComponent({big})"));
    h.wait(50.0);
    assert_eq!(h.eval("return [k.readyState, j.readyState]"), "[3,3]");
    // The bytes of a `data:` URL wait in the Blob budget: many tracks do not hold many copies.
    let mut h = Harness::new("<video id=w src=v.gm muted></video>");
    h.page.set_blob_limit(1 << 20);
    h.eval("const text = 'data:text/vtt,' + encodeURIComponent('WEBVTT\\n\\n' + '00:00.000 --> 00:01.000\\nabc\\n\\n'.repeat(30000)); for (let i = 0; i < 4; i++) { const t = document.createElement('track'); t.kind = 'metadata'; t.default = true; t.src = text; w.append(t); }");
    h.wait(50.0);
    assert_eq!(h.eval("return [...w.querySelectorAll('track')].map((t) => t.readyState).join()"), "\"2,3,3,3\"");
}

#[test]
fn a_cue_after_a_position_that_does_not_move() {
    let mut h = Harness::new("<video id=v src=v.gm muted></video>");
    h.eval("t = v.addTextTrack('metadata'); t.mode = 'hidden'; t.addCue(new VTTCue(0.5000001, 0.9, 'x')); v.play()");
    h.media.state.borrow_mut().position = Some(0.5);
    h.wait(300.0);
    let next = h.settle().next_timer.expect("a wake") - h.clock_now();
    assert!(next >= 3.9, "{next}");
}

/// A Text interface that counts the characters that the page measures.
struct Counting(FixedText, Rc<RefCell<usize>>);

impl TextHost for Counting {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        *self.1.borrow_mut() += text.len();
        self.0.measure(font, size, text)
    }
}

#[test]
fn the_text_of_the_cues_has_a_limit_of_work() {
    let count = Rc::new(RefCell::new(0));
    let net = media_host::FileNetwork::default();
    let clock = ManualClock::new();
    let media = TestMedia::new(&clock);
    let hosts = Hosts { text: Box::new(Counting(FixedText::new(), count.clone())), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.set_media_host(Box::new(media.clone()));
    let mut h = Harness { page, net, clock, media };
    h.file(&format!("{A}/"), File::new("text/html", media_host::doc("<video id=v src=v.gm muted style='width: 20000px; height: 100px'></video>").into_bytes()));
    h.file(&format!("{A}/v.gm"), File::new("video/gmed", gmed("1", 64, 48, 1000)));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    // Lines of many short words that fit into the width, and very many empty lines.
    h.eval("t = v.addTextTrack('captions'); t.mode = 'showing'; const line = 'a '.repeat(500); for (let i = 0; i < 32; i++) t.addCue(new VTTCue(0, 1, (line + '\\n').repeat(64))); t.addCue(new VTTCue(0, 1, '\\n'.repeat(4 << 20) + 'end'))");
    h.wait(20.0);
    *count.borrow_mut() = 0;
    let start = std::time::Instant::now();
    h.eval("v.style.height = '101px'");
    let _ = h.page.display_list();
    assert!(*count.borrow() < 1_000_000, "{}", count.borrow());
    if !cfg!(debug_assertions) {
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
    }
}

#[test]
fn an_element_that_goes_to_a_document_that_no_page_shows_stops() {
    for to in [
        "new DOMParser().parseFromString('<p>', 'text/html').body.append(v)",
        "document.implementation.createHTMLDocument('').body.append(v)",
        "document.createElement('template').content.append(v)",
    ] {
        let mut h = Harness::new("<video id=v src=v.gm muted loop></video>");
        h.eval("v.play()");
        h.wait(100.0);
        h.eval(&format!("window.v = v; {to}"));
        h.wait(100.0);
        let commands = h.commands();
        assert!(commands.ends_with("Pause") || h.open_players() == 0, "{to}: {commands}");
    }
}

#[test]
fn the_pixels_of_a_video_of_another_origin_stay_closed() {
    let files = [(&*format!("{B}/v.gm"), File::new("video/gmed", gmed("1", 8, 8, 1000)))];
    let mut h = Harness::with(&format!("<video id=o muted src='{B}/v.gm'></video><video id=s muted src=v.gm></video>"), &files);
    assert_eq!(h.eval("return [o.readyState, s.readyState]"), "[4,4]");
    h.eval(
        "globalThis.out = []; const read = (c) => attempt(() => c.getContext('2d').getImageData(0, 0, 1, 1).data[0]);
        const off = new OffscreenCanvas(8, 8); off.getContext('2d').drawImage(o, 0, 0); out.push('offscreen ' + read(off));
        off.convertToBlob().then(() => out.push('blob ok'), (e) => out.push('blob ' + e.name));
        const moved = off.transferToImageBitmap(); const c = document.createElement('canvas'); c.getContext('2d').drawImage(moved, 0, 0); out.push('moved ' + read(c));
        const r = document.createElement('canvas'); r.getContext('bitmaprenderer').transferFromImageBitmap(off.transferToImageBitmap()); out.push('renderer ' + attempt(() => r.toDataURL().slice(0, 5)));
        createImageBitmap(o).then((b) => {
          out.push('clone ' + attempt(() => structuredClone(b)));
          const w = new OffscreenCanvas(8, 8); w.getContext('2d').drawImage(b, 0, 0); out.push('bitmap ' + read(w));
          return createImageBitmap(b);
        }).then((b) => { const w = document.createElement('canvas'); w.getContext('2d').drawImage(b, 0, 0); out.push('again ' + read(w)); });
        createImageBitmap(s).then((b) => { const w = document.createElement('canvas'); w.getContext('2d').drawImage(b, 0, 0); out.push('own ' + read(w)); });",
    );
    h.wait(50.0);
    let out = h.eval("return out.sort().join('; ')");
    assert_eq!(out, "\"again throws SecurityError; bitmap throws SecurityError; blob SecurityError; clone throws DataCloneError; moved throws SecurityError; offscreen throws SecurityError; own 0; renderer throws SecurityError\"");
}

#[test]
fn a_script_that_changes_the_built_in_objects_does_not_change_the_bindings() {
    let mut h = Harness::new("<video id=v muted src=v.gm></video>");
    // `seen` has the events in their order, and each function of the bindings that calls a changed function adds `BAD`.
    h.eval(
        "const seen = globalThis.seen = [], push = (x) => { seen[seen.length] = x; }, def = Object.defineProperty;
        t = v.addTextTrack('captions'); t.mode = 'showing'; c = new VTTCue(0.1, 0.3, 'x'); t.addCue(c);
        c.onenter = () => push('enter'); c.onexit = () => push('exit'); t.oncuechange = () => push('change'); v.onplaying = () => push('playing');
        const bad = () => { push('BAD'); return () => {}; };
        const each = (list, f) => { for (let i = 0; i < list.length; i++) f(list[i]); };
        each(['startTime', 'endTime', 'id', 'track', 'pauseOnExit'], (name) => def(TextTrackCue.prototype, name, { get: bad, set: bad }));
        each(['text', 'line', 'position', 'size', 'align'], (name) => def(VTTCue.prototype, name, { get: bad, set: bad }));
        def(Object.prototype, 'resolve', { get: bad, set: bad }); def(Object.prototype, 'track', { get: bad, set: bad });
        v.play();
        each(['forEach', 'push', 'sort', 'splice', 'filter', 'includes', 'indexOf', 'map', 'find', 'some', 'every', 'slice', 'unshift', 'at'], (name) => { Array.prototype[name] = bad; });
        Promise.prototype.then = bad; Promise.resolve = bad; Map.prototype.get = bad; Map.prototype.set = bad; Map.prototype.delete = bad;
        WeakMap.prototype.get = bad; Object.assign = bad; Object.defineProperty = bad; Math.max = bad;
        EventTarget.prototype.dispatchEvent = bad; EventTarget.prototype.addEventListener = bad;
        Array.prototype[Symbol.iterator] = function* () { push('BAD iterator'); };
        return 0",
    );
    h.wait(600.0);
    assert_eq!(h.eval("let s = ''; for (let i = 0; i < seen.length; i++) s += seen[i] + ' '; return s"), "\"playing enter change exit change \"");
}

/// Numbers from a seed (xorshift).
#[derive(Clone)]
struct Dice(Rc<RefCell<u64>>);

impl Dice {
    fn next(&self) -> u64 {
        let mut x = *self.0.borrow();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *self.0.borrow_mut() = x;
        x
    }
    fn below(&self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Clone>(&self, list: &[T]) -> T {
        list[self.below(list.len() as u64) as usize].clone()
    }
    /// Each kind of number that a host can give.
    fn number(&self) -> f64 {
        self.pick(&[f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.0, 0.0, 1e-300, 0.25, 0.5, 1.0, 3.0, 1e300, f64::MAX, (self.below(4000) as f64) / 1000.0])
    }
}

/// A media host that gives random events, positions, and frames, and reads random places. It counts the calls of
/// `open`, `poll`, `command`, and `frame`.
struct Chaos(Dice, Rc<RefCell<[usize; 4]>>);

impl MediaHost for Chaos {
    fn can_play(&self, _: &str) -> CanPlay {
        self.0.pick(&[CanPlay::No, CanPlay::Maybe, CanPlay::Probably])
    }
    fn open(&mut self, _: PlayerId, _: &MediaSource) -> bool {
        self.1.borrow_mut()[0] += 1;
        self.0.below(8) != 0
    }
    fn poll(&mut self, _: PlayerId, file: &mut MediaFile) -> Option<MediaEvent> {
        self.1.borrow_mut()[1] += 1;
        let d = &self.0;
        for _ in 0..d.below(3) {
            let at = d.pick(&[0, 1, 63, 1000, 70_000, 300_000, 5 << 20, 1 << 53, u64::MAX, d.next()]);
            let mut buffer = vec![0; d.pick(&[0, 1, 64, 4096])];
            let _ = file.read(at, &mut buffer);
        }
        let size = || d.pick(&[0, 1, 2, 64, 16384, 16385, u32::MAX]);
        match d.below(10) {
            0 => Some(MediaEvent::Metadata { duration: d.number(), width: size(), height: size() }),
            1 => Some(MediaEvent::Ready(d.pick(&[MediaReady::Current, MediaReady::Future, MediaReady::Enough]))),
            2 => Some(MediaEvent::Seeked),
            3 => Some(MediaEvent::Ended),
            4 if d.below(16) == 0 => Some(MediaEvent::Error("x".repeat(d.below(3000) as usize))),
            _ => None,
        }
    }
    fn command(&mut self, _: PlayerId, command: MediaCommand) {
        self.1.borrow_mut()[2] += 1;
        // The page gives only numbers that it checked.
        match command {
            MediaCommand::Seek(t) => assert!(t >= 0.0 && !t.is_nan(), "{command:?}"),
            MediaCommand::Rate { rate, .. } => assert!(rate.is_finite() && rate >= 0.0, "{command:?}"),
            MediaCommand::Volume(v) => assert!((0.0..=1.0).contains(&v), "{command:?}"),
            MediaCommand::Play | MediaCommand::Pause => {}
        }
    }
    fn position(&mut self, _: PlayerId) -> f64 {
        self.0.number()
    }
    fn frame(&mut self, _: PlayerId) -> Option<MediaFrame> {
        self.1.borrow_mut()[3] += 1;
        let d = &self.0;
        if d.below(3) == 0 {
            return None;
        }
        let (width, height) = d.pick(&[(0, 0), (1, 1), (8, 8), (64, 48), (16385, 1), (u32::MAX, 2)]);
        let right = (width as usize).saturating_mul(height as usize).saturating_mul(4).min(1 << 16);
        let len = d.pick(&[right, right + 1, 0]);
        Some(MediaFrame { width, height, rgba: vec![d.below(256) as u8; len], time: d.number(), until: d.number() })
    }
    fn close(&mut self, _: PlayerId) {}
}

/// The scripts of the random test: each one does something to the media elements of the page.
const STEPS: &[&str] = &[
    "v.play().catch(() => {})",
    "v.muted = true; v.play().catch(() => {})",
    "v.muted = true; v.play().catch(() => {})",
    "v.pause()",
    "v.load()",
    "v.currentTime = [0, 0.3, 1e9, 5e-324][n % 4]",
    "v.playbackRate = [0, 0.0625, 16, 1][n % 4]",
    "v.defaultPlaybackRate = [0, 2][n % 2]",
    "v.volume = [0, 0.5, 1][n % 3]",
    "v.muted = !v.muted",
    "v.loop = !v.loop",
    "v.controls = !v.controls",
    "v.preload = ['none', 'metadata', 'auto'][n % 3]",
    "v.autoplay = !v.autoplay",
    "v.src = ['v.gm', 'a.gm', '404.gm', 'http://b.test/v.gm', 'data:video/gmed,GMED%201%208%208%0A', '', 'javascript:1'][n % 7]",
    "v.src = URL.createObjectURL(new Blob(['GMED 1 8 8\\n'])); if (n % 2) URL.revokeObjectURL(v.src)",
    "v.removeAttribute('src')",
    "v.crossOrigin = ['anonymous', 'use-credentials', null][n % 3]",
    "const s = document.createElement('source'); s.src = ['v.gm', 'x', 'http://b.test/v.gm'][n % 3]; s.type = ['', 'video/gmed', 'video/x'][n % 3]; v.append(s)",
    "v.firstElementChild?.remove()",
    "const k = document.createElement('track'); k.default = n % 2 === 0; k.kind = ['subtitles', 'captions', 'metadata', 'chapters'][n % 4]; k.src = ['data:text/vtt,WEBVTT%0A%0A00:00.000 --> 00:00.500 line:-1%0Aa%0A%0A00:00.200 --> 00:09.000%0Ab', 'none.vtt', 'http://b.test/t.vtt'][n % 3]; v.append(k)",
    "const t = v.textTracks[n % Math.max(1, v.textTracks.length)]; if (t) t.mode = ['disabled', 'hidden', 'showing'][n % 3]",
    "const t = v.addTextTrack('captions'); t.mode = 'showing'; for (let i = 0; i < 5; i++) t.addCue(new VTTCue(i / 10, i / 10 + [0, 0.05, 1e9][i % 3], 'cue ' + i + '\\n'.repeat(i)))",
    "for (const t of v.textTracks) for (const c of [...(t.cues || [])]) { c.onenter = () => { c.endTime = c.startTime + 0.01; t.removeCue(c); t.addCue(c); }; c.onexit = () => { c.startTime = Math.max(0, c.startTime - 0.1); }; }",
    "for (const t of v.textTracks) { t.oncuechange = () => { const c = t.activeCues && t.activeCues[0]; if (c) c.text = c.text + 'x'; }; }",
    "for (const t of v.textTracks) for (const c of [...(t.cues || [])]) if (n % 2) t.removeCue(c)",
    "v.requestVideoFrameCallback(() => { v.currentTime = 0.1; })",
    "const c = document.createElement('canvas').getContext('2d'); try { c.drawImage(v, 0, 0); c.getImageData(0, 0, 1, 1); } catch (e) {}",
    "createImageBitmap(v).catch(() => {})",
    "v.remove()",
    "document.body.append(v)",
    "f.contentDocument.body.append(v)",
    "new DOMParser().parseFromString('<p>', 'text/html').body.append(v)",
    "document.adoptNode(v); document.body.append(v)",
    "v = document.createElement(n % 2 ? 'video' : 'audio'); v.muted = n % 3 === 0; v.src = 'v.gm'; document.body.append(v)",
    "v = all[n % all.length]",
    "v.onplaying = v.onseeked = v.onended = v.ontimeupdate = () => { if (n % 5 === 0) v.load(); else if (n % 5 === 1) v.remove(); else if (n % 5 === 2) v.currentTime = 0; }",
    "v.style.width = ['300px', '0', '2px', '20000px'][n % 4]",
    "v.poster = n % 2 ? 'p.png' : ''",
    "document.body.textContent = ''",
    "v.getVideoPlaybackQuality && v.getVideoPlaybackQuality(); v.buffered; v.seekable; v.played; v.error",
];

#[test]
fn a_random_host_and_random_scripts() {
    for seed in [1_u64, 77, 2024, 99991] {
        in_time(300, move || {
            let dice = Dice(Rc::new(RefCell::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)));
            let calls = Rc::new(RefCell::new([0; 4]));
            let files = [(&*format!("{B}/v.gm"), File::new("video/gmed", gmed("1", 8, 8, 1000)))];
            let (mut h, _) = page("<iframe id=f></iframe><video id=v controls src=v.gm style='width: 300px; height: 150px'></video>", &files, Some(Box::new(Chaos(dice.clone(), calls.clone()))), &[], Box::new(FixedText::new()));
            h.file(&format!("{A}/a.gm"), File::new("audio/gmed", gmed("1", 0, 0, 1000)));
            h.eval("window.v = document.getElementById('v'); window.all = [v]; window.n = 0");
            for step in 0..800 {
                let code = STEPS[dice.below(STEPS.len() as u64) as usize];
                let _ = h.page.eval(&format!("n = {}; try {{ all.push(v); {code} }} catch (e) {{}}", dice.below(1000)));
                match dice.below(8) {
                    0 => h.click(dice.below(400) as f32, dice.below(300) as f32),
                    1 => h.key(dice.pick(&[Key::Space, Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End, Key::Character('m'), Key::Tab])),
                    2 => {
                        h.page.gc();
                    }
                    3 => {
                        let _ = h.page.display_list();
                    }
                    _ => {}
                }
                h.clock.advance(dice.pick(&[0.0, 1.0, 16.0, 100.0, 400.0]));
                h.page.pump();
                if step % 50 == 49 {
                    h.page.check_incremental().unwrap_or_else(|e| panic!("seed {seed}, step {step}: {e}"));
                }
            }
            h.eval("document.body.textContent = ''; all = []; v = null");
            h.page.gc();
            h.wait(100.0);
            // The test reaches each function of the host.
            let calls = *calls.borrow();
            assert!(calls.iter().all(|c| *c > 10), "seed {seed}: {calls:?}");
        });
    }
}

#[test]
fn the_bar_of_an_element_that_the_user_cannot_reach() {
    for (setup, plays) in [
        ("", true),
        ("v.inert = true", false),
        ("d.showModal()", false),
        ("v.style.pointerEvents = 'none'", false),
        ("document.body.insertAdjacentHTML('beforeend', '<div style=\"position:fixed;left:0;top:0;width:400px;height:300px\"></div>')", false),
    ] {
        let mut h = Harness::new("<audio id=v src=a.gm controls style='display:block'></audio><dialog id=d>x</dialog>");
        h.eval(setup);
        // The play button, the key, and the mute button.
        h.click(30.0, 27.0);
        h.key(Key::Space);
        h.click(270.0, 27.0);
        assert_eq!(h.eval("return [!v.paused, v.muted]"), if plays { "[false,true]".to_string() } else { "[false,false]".to_string() }, "{setup}");
        if plays {
            assert_eq!(h.eval("return document.activeElement === v"), "true");
        }
    }
    // A click on the bar of a frame of another origin plays the element of that frame: the frame has the activation.
    let frame = format!("<audio id=v src='{B}/a.gm' controls style='display:block'></audio><script>onmessage = () => parent.postMessage(v.paused + ' ' + v.muted, '*')</script>");
    let files = [(&*format!("{B}/f"), File::new("text/html", media_host::doc(&frame).into_bytes())), (&*format!("{B}/a.gm"), File::new("audio/gmed", gmed("1", 0, 0, 1000)))];
    let mut h = Harness::with("<iframe id=f src='http://b.test/f' style='border:0;width:400px;height:100px'></iframe>", &files);
    h.eval("onmessage = (e) => log.push(e.data)");
    h.click(38.0, 35.0);
    h.eval("f.contentWindow.postMessage('', '*')");
    h.wait(10.0);
    assert_eq!(h.log(), "false false");
}

/// A host that puts the first bytes of the file into the text of its error, as many decoders do. With `after`, it gives the
/// metadata first.
struct Echo {
    after: bool,
    met: bool,
}

impl MediaHost for Echo {
    fn can_play(&self, _: &str) -> CanPlay {
        CanPlay::Maybe
    }
    fn open(&mut self, _: PlayerId, _: &MediaSource) -> bool {
        true
    }
    fn poll(&mut self, _: PlayerId, file: &mut MediaFile) -> Option<MediaEvent> {
        let mut head = [0; 12];
        let MediaRead::Bytes(n) = file.read(0, &mut head) else { return None };
        if self.after && !self.met {
            self.met = true;
            return Some(MediaEvent::Metadata { duration: 1.0, width: 8, height: 8 });
        }
        Some(MediaEvent::Error(format!("unknown codec '{}'", String::from_utf8_lossy(&head[..n]))))
    }
    fn command(&mut self, _: PlayerId, _: MediaCommand) {}
    fn position(&mut self, _: PlayerId) -> f64 {
        0.0
    }
    fn close(&mut self, _: PlayerId) {}
}

#[test]
fn the_text_of_an_error_of_the_host_does_not_tell_a_file_of_another_origin() {
    let secret = || File::new("video/gmed", b"secret bytes of b".to_vec());
    let files = [(&*format!("{A}/v.gm"), secret()), (&*format!("{B}/v.gm"), secret()), (&*format!("{B}/c.gm"), secret().header("Access-Control-Allow-Origin", "*"))];
    for after in [false, true] {
        for (src, cors, open) in [("v.gm", "", true), ("http://b.test/v.gm", "", false), ("http://b.test/c.gm", "crossorigin", true)] {
            let (mut h, _) = page(&format!("<video id=v muted preload=auto {cors}></video>"), &files, Some(Box::new(Echo { after, met: false })), &[], Box::new(FixedText::new()));
            h.eval(&format!("v.src = '{src}'"));
            h.wait(50.0);
            let message = h.eval("return v.error && v.error.code + ' ' + v.error.message");
            assert!(message.contains("secret") == open && message != "null", "{src} {after}: {message}");
        }
    }
}

#[test]
fn loads_in_a_loop_hold_nothing() {
    in_time(120, || {
        let mut h = Harness::new("<video id=v muted src=v.gm></video>");
        let start = std::time::Instant::now();
        h.eval(
            "const url = URL.createObjectURL(new Blob(['GMED 1 8 8\\n' + 'x'.repeat(100000)]));
            for (let i = 0; i < 2000; i++) { v.src = i % 2 ? url : 'v.gm'; v.load(); v.play().catch(() => {}); }
            for (let i = 0; i < 2000; i++) { const w = document.createElement('video'); w.src = url; w.muted = true; document.body.append(w); w.play().catch(() => {}); w.remove(); }
            URL.revokeObjectURL(url); v.src = url",
        );
        h.wait(100.0);
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
        assert_eq!(h.eval("return [v.error && v.error.code, v.networkState]"), "[4,3]");
        h.eval("document.body.textContent = ''");
        h.page.gc();
        h.wait(100.0);
        assert_eq!((h.open_players(), h.page.media_memory()), (0, 0));
    });
}
