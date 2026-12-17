//! Attack tests of the media elements: scripts that change the document in each event, a host that gives wrong values,
//! servers that mix files, frames of other origins, and thousands of elements.

mod media_host;

use gloria::host::{MediaEvent, MediaFrame, MediaReady, NetworkEvent};
use media_host::{doc, gmed, header, File, Harness, A, B, TOOLS};

fn html(body: &str) -> File {
    File::new("text/html", doc(body).into_bytes())
}

const EVENTS: [&str; 22] = [
    "loadstart", "progress", "suspend", "abort", "emptied", "loadedmetadata", "loadeddata", "canplay", "canplaythrough", "playing", "waiting", "seeking", "seeked",
    "ended", "durationchange", "timeupdate", "play", "pause", "ratechange", "resize", "volumechange", "error",
];

/// Makes each event of an element happen.
const LIFE: &str = "v.muted = true; v.src = 'v.gm'; v.play().catch(() => {}); v.volume = 0.5; v.playbackRate = 2";

#[test]
fn a_listener_changes_the_document_in_each_event() {
    // Each thread makes the pages for one action.
    std::thread::scope(|scope| {
        for action in ACTIONS {
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(scope, move || EVENTS.iter().for_each(|event| change_in(event, action))).expect("a thread");
        }
    });
}

const ACTIONS: [&str; 14] = [
    "v.remove()",
    "v.remove(); v = null",
    "document.body.textContent = ''",
    "v.load()",
    "v.src = 'a.gm'",
    "v.removeAttribute('src'); v.load()",
    "v.currentTime = 0.5",
    "v.pause(); v.play().catch(() => {})",
    "document.adoptNode(v)",
    "new DOMParser().parseFromString('<p>', 'text/html').body.append(v)",
    "document.open(); document.write('<p>new'); document.close()",
    "location.href = '/next'",
    "f.contentDocument.body.append(v)",
    "f.remove()",
];

/// A page whose listener of an event does something to the document.
fn change_in(event: &str, action: &str) {
    let mut h = Harness::with("<iframe id=f></iframe><video id=v controls></video>", &[(&format!("{A}/next"), html("next"))]);
    h.eval(&format!("window.v = document.getElementById('v'); let n = 0; v.addEventListener('{event}', () => {{ if (n++ < 3) {{ {action} }} }}); {LIFE}"));
    h.wait(200.0);
    let _ = h.page.eval("if (window.v) { try { v.currentTime = 0; v.src = '404.gm'; v.load(); } catch (e) {} }");
    h.wait(600.0);
    h.page.gc();
    h.wait(50.0);
    h.page.check_incremental().unwrap_or_else(|e| panic!("{event} {action}: {e}"));
}

#[test]
fn a_listener_of_a_cue_or_of_a_source_removes_everything() {
    for target in ["c.onenter", "c.onexit", "t.oncuechange", "v.textTracks.onaddtrack", "v.textTracks.onchange"] {
        for action in ["v.remove(); v = null", "t.mode = 'disabled'", "t.removeCue(c)", "document.body.textContent = ''", "v.load()", "t.addCue(new VTTCue(0, 9, 'x'))", "location.href = '/next'"] {
            let mut h = Harness::with("<video id=v muted src=v.gm></video>", &[(&format!("{A}/next"), html("next"))]);
            h.eval(&format!("window.v = document.getElementById('v'); t = v.addTextTrack('captions'); c = new VTTCue(0.1, 0.3, 'x'); t.addCue(c); t.mode = 'showing'; {target} = () => {{ {action} }}; v.play()"));
            h.wait(800.0);
            h.page.gc();
            h.wait(100.0);
        }
    }
    let mut h = Harness::new("<video id=v><source src=1><source src=2><source src=v.gm></video>");
    h.eval("w = document.createElement('video'); w.innerHTML = v.innerHTML; w.firstChild.onerror = () => { w.children[1].remove(); w.children[1].remove(); }; document.body.append(w)");
    h.wait(100.0);
    assert_eq!(h.eval("return [w.networkState, v.readyState]"), "[3,4]");
}

#[test]
fn a_host_that_gives_wrong_values() {
    for duration in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e300, f64::MIN_POSITIVE] {
        for (width, height) in [(0, 0), (u32::MAX, u32::MAX), (1, 0), (16384, 16384), (64, 48)] {
            let mut h = Harness::new("<video id=v src=v.gm muted controls><track default src='data:text/vtt,WEBVTT%0A%0A00:00.000 --> 00:01.000%0Ax'></video>");
            h.eval("v.loop = true; v.play()");
            h.player_event(MediaEvent::Metadata { duration, width, height });
            h.player_event(MediaEvent::Ready(MediaReady::Enough));
            h.eval("v.currentTime = 0; v.playbackRate = 16");
            for position in [f64::NAN, f64::INFINITY, -5.0, 1e308] {
                h.media.state.borrow_mut().position = Some(position);
                h.wait(300.0);
                let values = h.eval("return [v.currentTime >= 0, v.duration >= 0 || v.duration !== v.duration, v.buffered.length < 2, v.played.length < 1000, v.offsetWidth < 1e5]");
                assert_eq!(values, "[true,true,true,true,true]", "{duration} {width}x{height} {position}");
            }
            h.media.state.borrow_mut().position = None;
            h.player_event(MediaEvent::Ended);
            h.player_event(MediaEvent::Seeked);
        }
    }
}

#[test]
fn a_host_that_gives_wrong_frames() {
    let frame = |width, height, size, time, until| MediaFrame { width, height, rgba: vec![9; size], time, until };
    for wrong in [
        frame(0, 0, 0, 0.0, 1.0),
        frame(u32::MAX, u32::MAX, 4, 0.0, 1.0),
        frame(10, 10, 399, 0.0, 1.0),
        frame(10, 10, 401, 0.0, 1.0),
        frame(40000, 1, 160_000, 0.0, 1.0),
        frame(10, 10, 400, f64::NAN, f64::NAN),
        frame(10, 10, 400, f64::INFINITY, f64::NEG_INFINITY),
        frame(10, 10, 400, 5.0, 1.0),
    ] {
        let mut h = Harness::new("<video id=v muted></video>");
        h.media.state.borrow_mut().frame = Some(wrong);
        h.eval("v.src = 'v.gm'; v.loop = true; v.requestVideoFrameCallback((n, m) => log.push(Number.isFinite(m.mediaTime))); v.play()");
        h.wait(200.0);
        // A frame that is at its end at once does not make the page run without a rest.
        let next = h.settle().next_timer.expect("a wake") - h.clock_now();
        assert!(next >= 3.9, "{next}");
        assert!(!h.log().contains("false"));
        h.eval("const c = document.createElement('canvas').getContext('2d'); c.drawImage(v, 0, 0)");
    }
    // The frames are in the budget of the images.
    let mut h = Harness::new("<video id=v muted></video>");
    h.page.set_image_limit(1 << 20);
    h.media.state.borrow_mut().frame = Some(frame(1000, 1000, 4_000_000, 0.0, 1.0));
    h.eval("v.src = 'v.gm'; v.play()");
    h.wait(200.0);
    assert!(h.page.image_memory().0 <= 1 << 20 && h.page.image_memory().1 <= 1 << 20, "{:?}", h.page.image_memory());
    assert_eq!(h.eval("return v.paused"), "false");
}

#[test]
fn the_text_of_an_error_has_a_limit() {
    let mut h = Harness::new("<video id=v src=v.gm muted></video>");
    h.eval("v.play()");
    h.player_event(MediaEvent::Error("x".repeat(1 << 20)));
    assert_eq!(h.eval("return v.error.message.length"), "1000");
}

#[test]
fn thousands_of_elements() {
    let mut h = Harness::new("");
    h.eval("all = []; for (let i = 0; i < 5000; i++) { const v = document.createElement(i % 2 ? 'video' : 'audio'); v.muted = true; v.src = 'v.gm'; if (i % 3) document.body.append(v); all.push(v); }");
    h.wait(200.0);
    assert_eq!(h.open_players(), gloria::media::MAX_PLAYERS);
    // The others wait as with `preload=none`, and a `play()` without a free player fails.
    assert_eq!(h.eval("w = all.filter((v) => v.readyState === 0); const n = w[0].networkState; w[0].play().catch((e) => log.push(e.name)); return [w.length, n]"), format!("[{},1]", 5000 - gloria::media::MAX_PLAYERS));
    h.wait(100.0);
    assert_eq!(h.log(), "NotSupportedError");
    // The players of dead elements are free again.
    h.eval("document.body.textContent = ''; all = []");
    h.page.gc();
    h.wait(100.0);
    assert_eq!(h.open_players(), 0);
    assert_eq!(h.page.media_memory(), 0);
    h.eval("v = new Audio('a.gm')");
    assert_eq!(h.eval("return v.readyState"), "4");
}

#[test]
fn the_bytes_have_a_limit() {
    let mut h = Harness::new("");
    // The limit is smaller than the part that the page reads ahead.
    for ranges in [false, true] {
        let file = File { ranges, ..File::new("video/gmed", gmed("10", 64, 48, 4 << 20)) };
        h = Harness::with("", &[(&format!("{A}/big.gm"), file)]);
        h.page.set_media_limit(1 << 20);
        h.eval("v = document.createElement('video'); v.muted = true; v.src = 'big.gm'; v.play().catch(() => {}); w = document.createElement('video'); w.src = 'big.gm'");
        for _ in 0..40 {
            h.wait(500.0);
            assert!(h.page.media_memory() <= 1 << 20, "{}", h.page.media_memory());
        }
        let requests = h.requests("big.gm").len();
        assert!(requests < 40, "ranges {ranges}: {requests}");
        // A server that gives parts plays the file to its end.
        assert_eq!(h.eval("return [v.ended, v.error === null]"), if ranges { "[true,true]" } else { "[false,false]" });
    }
    // The `data:` URL of a script.
    h.eval("x = document.createElement('video'); x.src = 'data:video/gmed,GMED%201%208%208%0A' + 'x'.repeat(2 << 20)");
    h.wait(50.0);
    assert_eq!(h.eval("return x.error.code"), "4");
}

#[test]
fn a_server_that_sends_another_part_or_another_file() {
    for headers in [vec![("Content-Range", "bytes 5-999/1000")], vec![("Content-Range", "nonsense")], vec![], vec![("Content-Range", "bytes 0-99999999999999999999/18446744073709551616")]] {
        let file = File { hold: Some(0), ..File::new("video/gmed", Vec::new()) };
        let mut h = Harness::with("<video id=v muted></video>", &[(&format!("{A}/x.gm"), file)]);
        h.eval("v.src = 'x.gm'");
        let id = h.net.0.borrow().requests.last().unwrap().0;
        h.net.0.borrow_mut().events.clear();
        let headers: Vec<_> = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        h.net.0.borrow_mut().events.push_back((id, NetworkEvent::Response { status: 206, headers, url: format!("{A}/x.gm") }));
        h.net.0.borrow_mut().events.push_back((id, NetworkEvent::Data(gmed("1", 8, 8, 100))));
        h.wait(100.0);
        assert_eq!(h.eval("return v.readyState"), "0");
        assert!(h.requests("x.gm").len() < 40);
    }
    // The second part comes from another origin: the server of the first part could read the file of the other one.
    let mut h = Harness::with("<video id=v muted></video>", &[(&format!("{A}/big.gm"), File::new("video/gmed", gmed("100", 8, 8, 8 << 20))), (&format!("{B}/secret"), File::new("video/gmed", gmed("100", 8, 8, 8 << 20)))]);
    h.eval("v.src = 'big.gm'");
    assert_eq!(h.eval("return v.readyState"), "4");
    h.net.0.borrow_mut().files.get_mut(&format!("{A}/big.gm")).unwrap().hold = Some(0);
    h.net.0.borrow_mut().events.clear();
    h.page.eval("v.currentTime = 80").unwrap();
    h.page.pump();
    let last = h.net.0.borrow().requests.last().unwrap().clone();
    let from = header(&last.1, "Range").unwrap();
    h.net.0.borrow_mut().events.clear();
    h.net.0.borrow_mut().events.push_back((last.0, NetworkEvent::Response { status: 302, headers: vec![("Location".into(), format!("{B}/secret"))], url: format!("{A}/big.gm") }));
    h.wait(100.0);
    assert!(from.starts_with("bytes=") && from != "bytes=0-", "{from}");
    assert_eq!(h.eval("return v.error && v.error.code"), "2");
}

#[test]
fn a_foreign_frame() {
    let body = "<video id=v muted src=/v.gm></video><script>parent.postMessage('here', '*')</script>";
    let mut h = Harness::with(
        "<iframe id=f src='http://b.test/f'></iframe><iframe id=g src='/same'></iframe>",
        &[(&format!("{B}/f"), html(body)), (&format!("{A}/same"), html(body)), (&format!("{B}/v.gm"), File::new("video/gmed", gmed("1", 8, 8, 1000)))],
    );
    h.wait(50.0);
    // A document of another origin does not give its elements.
    assert_eq!(h.eval("return [attempt(() => f.contentWindow.document), f.contentDocument]"), r#"["throws SecurityError",null]"#);
    // The methods of one realm work for an element of another document of the same origin.
    assert_eq!(h.eval("w = g.contentDocument.getElementById('v'); const get = (n) => Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, n).get.call(w); HTMLMediaElement.prototype.play.call(w); return [get('readyState'), get('paused'), get('duration')]"), "[4,false,1]");
    assert_eq!(h.open_players(), 2);
    // The element of a frame that went away has no media.
    h.eval("g.remove(); f.remove()");
    h.wait(50.0);
    assert_eq!(h.open_players(), 0);
    assert_eq!(h.eval("return st(w)"), "\"n0r0P\"");
    h.eval("w.src = 'v.gm'; w.load(); w.currentTime = 1; played(w.play()); document.body.append(w)");
    h.wait(100.0);
    assert_eq!(h.eval("return w.readyState"), "4");
}

#[test]
fn the_foreign_documents_have_one_half() {
    let many = "<script>for (let i = 0; i < 100; i++) { const v = document.createElement('video'); v.src = '/v.gm'; document.body.append(v); }</script>";
    let mut h = Harness::with("<iframe src='http://b.test/f'></iframe>", &[(&format!("{B}/f"), html(many)), (&format!("{B}/v.gm"), File::new("video/gmed", gmed("1", 8, 8, 1000)))]);
    h.wait(100.0);
    assert_eq!(h.open_players(), gloria::media::MAX_PLAYERS / 2);
    h.eval("v = new Audio('a.gm')");
    assert_eq!(h.eval("return v.readyState"), "4");
}

#[test]
fn a_sandbox_without_scripts_plays_nothing() {
    let mut h = Harness::with("<iframe sandbox src='/f'></iframe>", &[(&format!("{A}/f"), File::new("text/html", format!("<script>{TOOLS}</script><video muted autoplay src=v.gm></video>").into_bytes()))]);
    h.wait(200.0);
    assert_eq!(h.commands(), "Volume(0.0)");
}

#[test]
fn a_script_that_makes_many_tasks() {
    let mut h = Harness::new("<video id=v src=v.gm muted></video>");
    // Each event makes a new one: the page still answers.
    h.eval("v.onvolumechange = () => { v.volume = v.volume === 1 ? 0.5 : 1; }; v.volume = 0.5; v.onseeked = () => { v.currentTime = Math.random(); }; v.currentTime = 0.1");
    h.wait(200.0);
    h.eval("v.onvolumechange = v.onseeked = null; ps = 0; for (let i = 0; i < 20000; i++) v.play().then(() => ps++)");
    h.wait(50.0);
    assert_eq!(h.eval("return ps"), "20000");
}

#[test]
fn a_large_file_of_cues() {
    let mut text = String::from("WEBVTT\n\n");
    for i in 0..30_000 {
        text.push_str(&format!("00:00.000 --> 00:01.000\n<b>cue {i}\n\n"));
    }
    let mut h = Harness::with("<video id=v src=v.gm muted><track id=k default src=big.vtt></video>", &[(&format!("{A}/big.vtt"), File::new("text/vtt", text.into_bytes())), (&format!("{A}/huge.vtt"), File::new("text/vtt", vec![b'a'; 5 << 20]))]);
    assert_eq!(h.eval("return [k.readyState, k.track.cues.length, v.readyState]"), "[2,20000,4]");
    assert!(h.page.display_list().items.len() < 500);
    h.eval("k.src = 'huge.vtt'");
    h.wait(50.0);
    assert_eq!(h.eval("return k.readyState"), "3");
    h.eval("const t = v.addTextTrack('captions'); t.mode = 'showing'; for (const s of ['<'.repeat(100000), '&'.repeat(100000), 'a'.repeat(100000), '\\n'.repeat(10000), '<ruby>'.repeat(20000)]) { const c = new VTTCue(0, 1, s); t.addCue(c); c.getCueAsHTML(); }");
    h.wait(50.0);
}

#[test]
fn the_policies_apply_to_the_files() {
    // `media-src` stops the request, and a `track` uses it too.
    let page = html("<video id=v src=v.gm><track id=k default src=t.vtt></video>").header("Content-Security-Policy", "media-src http://b.test");
    let mut h = Harness::with("", &[(&format!("{A}/"), page)]);
    assert_eq!(h.eval("return [v.error.code, k.readyState]"), "[4,3]");
    assert_eq!((h.requests("v.gm").len(), h.requests("t.vtt").len()), (0, 0));
    h.eval("v.src = 'data:video/gmed,GMED%201%208%208%0A'");
    h.wait(50.0);
    assert_eq!(h.eval("return v.error.code"), "4");
}

struct Board(String);

impl gloria::host::Clipboard for Board {
    fn read_text(&mut self) -> Option<String> {
        Some("x".to_string())
    }
    fn write_text(&mut self, _: &str) {}
    fn read_html(&mut self) -> Option<String> {
        Some(self.0.clone())
    }
    fn write_html(&mut self, _: &str) {}
}

#[test]
fn an_element_that_a_sanitizer_removed_loads_nothing() {
    let mut h = Harness::with("<div id=e contenteditable>ab</div><div id=d></div>", &[(&format!("{A}/s.gm"), File::new("video/gmed", gmed("1", 8, 8, 100)))]);
    h.eval("d.setHTML('<video src=v.gm></video><audio src=a.gm></audio>', { sanitizer: { removeElements: ['video'] } }); s = document.createElement('div'); s.setHTMLUnsafe('<div><template shadowrootmode=open><video src=s.gm></video></template></div>'); e.focus(); getSelection().collapse(e.firstChild, 1)");
    // A paste removes an `object` element with its content: the `error` event of the video would run the script.
    h.page.set_clipboard(Box::new(Board("<object><video src=x.gm onloadstart='ran = 1'></video></object><video src=404.gm></video>".to_string())));
    assert!(h.page.paste());
    h.wait(100.0);
    assert_eq!((h.requests("v.gm").len(), h.requests("a.gm").len(), h.requests("s.gm").len(), h.requests("x.gm").len(), h.requests("404.gm").len()), (0, 1, 1, 0, 1));
    assert_eq!(h.eval("return [typeof ran, d.innerHTML, e.querySelectorAll('video').length]"), r#"["undefined","<audio src=\"a.gm\"></audio>",1]"#);
}
