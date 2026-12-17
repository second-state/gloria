//! The attack tests of a second independent review of the media elements: a server that sends a large part at once,
//! a host that reads at each place, text tracks of other origins, a position of the host that does not move, the
//! text of the cues, elements that go to a document that no page shows, and a random test.

mod media_host;

use gloria::host::*;
use gloria::page::{Hosts, Page, Viewport};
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
