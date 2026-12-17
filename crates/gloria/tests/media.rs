//! The media elements (HTML Standard, section 4.8.11): the choice of the source, the states, the order of the events,
//! and the commands for the host. The order of the events is the order of Chrome for the same scripts.

mod media_host;

use gloria::host::MediaEvent;
use media_host::{gmed, header, File, Harness, A};

#[test]
fn the_defaults_of_an_element() {
    let mut h = Harness::make(false, "<video id=v></video>", &[]);
    assert_eq!(
        h.eval("return [v.networkState, v.readyState, v.preload, v.currentSrc, v.src, v.crossOrigin, v.error, v.srcObject, v.currentTime, String(v.duration), v.paused, v.ended, v.seeking, v.playbackRate, v.defaultPlaybackRate, v.preservesPitch, v.volume, v.muted, v.defaultMuted, v.autoplay, v.loop, v.controls, v.videoWidth, v.videoHeight, v.width, v.poster, v.playsInline]"),
        r#"[0,0,"metadata","","",null,null,null,0,"NaN",true,false,false,1,1,true,1,false,false,false,false,false,0,0,0,"",false]"#
    );
    assert_eq!(h.eval("return [v instanceof HTMLVideoElement, v instanceof HTMLMediaElement, String(v), String(new Audio()), new Audio() instanceof HTMLAudioElement, Audio.prototype === HTMLAudioElement.prototype, HTMLMediaElement.HAVE_ENOUGH_DATA, v.NETWORK_NO_SOURCE, MediaError.MEDIA_ERR_DECODE]"), r#"[true,true,"[object HTMLVideoElement]","[object HTMLAudioElement]",true,true,4,3,3]"#);
    assert_eq!(h.eval("const a = new Audio('x.mp3'); return [a.src, a.preload, a.outerHTML]"), r#"["http://a.test/x.mp3","auto","<audio preload=\"auto\" src=\"x.mp3\"></audio>"]"#);
    for (code, result) in [
        ("() => Audio()", "throws TypeError"),
        ("() => HTMLVideoElement.prototype.paused", "throws TypeError"),
        ("() => HTMLMediaElement.prototype.load.call(document.body)", "throws TypeError"),
        ("() => new TimeRanges()", "throws TypeError"),
        ("() => new TextTrack()", "throws TypeError"),
        ("() => v.srcObject = {}", "throws TypeError"),
        ("() => v.volume = 2", "throws IndexSizeError"),
        ("() => v.volume = NaN", "throws TypeError"),
        ("() => v.playbackRate = 100", "throws NotSupportedError"),
        ("() => v.playbackRate = -1", "throws NotSupportedError"),
        ("() => v.currentTime = Infinity", "throws TypeError"),
        ("() => v.buffered.length", "0"),
        ("() => v.buffered.start(0)", "throws IndexSizeError"),
        ("() => v.buffered.end()", "throws TypeError"),
        ("() => v.textTracks.length", "0"),
        ("() => v.textTracks === v.textTracks", "true"),
        ("() => v.canPlayType()", "throws TypeError"),
        ("() => v.canPlayType('video/mp4; codecs=\"avc1.42E01E\"')", ""),
    ] {
        assert_eq!(h.eval(&format!("return attempt({code})")), format!("\"{result}\""), "{code}");
    }
}

#[test]
fn a_page_without_a_media_host_supports_no_format() {
    let mut h = Harness::make(false, "", &[("http://a.test/v.gm", File::new("video/gmed", gmed("1", 8, 8, 100)))]);
    h.touch();
    assert_eq!(h.eval("v = watch(document.createElement('video')); v.src = 'v.gm'; const s = st(v); return [s, v.error]"), r#"["n3r0P",null]"#);
    assert_eq!(h.log(), "loadstart(n2r0P) error(n3r0P)");
    assert_eq!(h.eval("return [v.error.code, v.error.message, v.error === v.error, v.error instanceof MediaError, v.currentSrc]"), r#"[4,"MEDIA_ELEMENT_ERROR: Format error",true,true,"http://a.test/v.gm"]"#);
    assert_eq!(h.requests("v.gm").len(), 0, "the page does not load a file that no one plays");
    // `play()` before the failure rejects after it, and `play()` after it rejects at once.
    h.eval("v.src = 'v.gm'; played(v.play())");
    assert_eq!(h.log(), "emptied(n3r0) play(n2r0) waiting(n2r0) loadstart(n2r0) error(n3r0) play-NotSupportedError");
    h.eval("played(v.play())");
    assert_eq!(h.log(), "play-NotSupportedError");
    // The `source` elements fail one after the other, and `video.error` stays null.
    h.eval("v = watch(document.createElement('video')); v.innerHTML = '<source src=1.mp4><source src=2.webm type=video/webm><source>fallback'; for (const s of v.children) s.onerror = (e) => log.push('source' + [...v.children].indexOf(s) + st(v) + e.bubbles + e.cancelable); document.body.append(v)");
    assert_eq!(h.log(), "loadstart(n2r0P) source0n2r0Pfalsetrue source1n2r0Pfalsetrue source2n3r0Pfalsetrue");
    assert_eq!(h.eval("return [v.error, v.currentSrc, getComputedStyle(v).display, v.getBoundingClientRect().height]"), r#"[null,"http://a.test/1.mp4","inline-block",150]"#);
}

#[test]
fn the_load_of_a_file() {
    let mut h = Harness::new("");
    h.eval("v = watch(document.createElement('video')); document.body.append(v); v.src = 'v.gm'");
    assert_eq!(h.log(), "loadstart(n2r0P) progress(n1r0P) suspend(n1r0P) durationchange(n1r1P) resize(n1r1P) loadedmetadata(n1r1P) loadeddata(n1r4P) canplay(n1r4P) canplaythrough(n1r4P)");
    assert_eq!(h.eval("return [v.duration, v.videoWidth, v.videoHeight, v.currentSrc, v.buffered.length, v.buffered.start(0), v.buffered.end(0), v.seekable.end(0), v.played.length]"), r#"[1,64,48,"http://a.test/v.gm",1,0,1,1,0]"#);
    let requests = h.requests("v.gm");
    assert_eq!(requests.len(), 1);
    for (name, value) in [("Range", "bytes=0-"), ("Accept-Encoding", "identity"), ("Accept", "*/*"), ("Referer", "http://a.test/")] {
        assert_eq!(header(&requests[0], name).as_deref(), Some(value), "{name}");
    }
    let source = h.media.state.borrow().players[&1].source.clone().unwrap();
    assert_eq!((source.url.as_str(), source.mime_type.as_str(), source.video), ("http://a.test/v.gm", "video/gmed", true));
    // `load()` starts again.
    assert_eq!(h.eval("v.load(); return st(v)"), "\"n3r0P\"");
    let log = h.log();
    assert!(log.starts_with("abort(n3r0P) emptied(n3r0P) loadstart(n2r0P)"), "{log}");
    assert_eq!(h.open_players(), 1);
    // Without a source, the element is empty.
    h.eval("v.removeAttribute('src'); return 0");
    assert_eq!(h.log(), "");
    h.eval("v.load()");
    assert_eq!((h.log().as_str(), h.eval("return [st(v), String(v.duration), v.videoWidth]").as_str(), h.open_players()), ("abort(n3r0P) emptied(n3r0P)", r#"["n0r0P","NaN",0]"#, 0));
}

#[test]
fn a_file_that_the_host_cannot_play() {
    let mut h = Harness::with("", &[("http://a.test/bad.gm", File::new("video/gmed", b"nothing".to_vec())), ("http://a.test/image.gm", File::new("image/png", gmed("1", 8, 8, 100)))]);
    h.eval("v = watch(document.createElement('video')); v.src = 'bad.gm'");
    assert_eq!(h.log(), "loadstart(n2r0P) progress(n1r0P) suspend(n1r0P) error(n3r0P)");
    for url in ["bad.gm", "image.gm", "404.gm", "data:text/plain,x", "", "http://", "blob:http://a.test/1"] {
        h.eval(&format!("v.src = '{url}'"));
        assert_eq!(h.eval("return [v.error.code, st(v)]"), r#"[4,"n3r0P"]"#, "{url}");
        assert_eq!(h.open_players(), 0);
    }
    assert_eq!(h.eval("return v.error.message"), "\"MEDIA_ELEMENT_ERROR: Media load rejected by URL safety check\"");
    // The first `source` that the host plays.
    h.log();
    h.eval("v = watch(document.createElement('video')); v.innerHTML = '<source src=v.gm media=print><source src=x.mp4 type=video/mp4><source src=404.gm><source src=bad.gm><source src=v.gm type=video/gmed>'; document.body.append(v)");
    assert_eq!(h.eval("return [v.currentSrc, v.readyState, v.error]"), r#"["http://a.test/v.gm",4,null]"#);
    // A failure after the metadata is an error of the decoder.
    h.log();
    h.eval("v.muted = true; v.play()");
    h.log();
    h.player_event(MediaEvent::Error("A bad block".to_string()));
    assert_eq!(h.log(), "error(n1r4)");
    assert_eq!(h.eval("return [v.error.code, v.error.message, v.paused]"), r#"[3,"A bad block",false]"#);
}

#[test]
fn a_source_element_that_comes_later_starts_the_load() {
    let mut h = Harness::new("<video id=v><source src=404.gm></video>");
    assert_eq!(h.eval("return st(v)"), "\"n3r0P\"");
    h.eval("const s = document.createElement('source'); s.src = 'v.gm'; v.append(s)");
    assert_eq!(h.eval("return [st(v), v.currentSrc]"), r#"["n1r4P","http://a.test/v.gm"]"#);
    // Another one does nothing.
    h.eval("v.append(document.createElement('source'))");
    assert_eq!(h.eval("return st(v)"), "\"n1r4P\"");
}

#[test]
fn a_play_to_the_end() {
    let mut h = Harness::new("<video id=v src=v.gm></video>");
    h.touch();
    h.eval("watch(v, ['timeupdate']); played(v.play())");
    assert_eq!(h.log(), "play(n1r4) playing(n1r4) play-ok");
    h.wait(500.0);
    let at: f64 = h.eval("return v.currentTime").parse().unwrap();
    assert!((0.45..=0.55).contains(&at), "{at}");
    h.wait(600.0);
    assert_eq!(h.log(), "pause(n1r4PE) ended(n1r4PE)");
    assert_eq!(h.eval("return [v.currentTime, v.ended, v.played.length, v.played.start(0), v.played.end(0)]"), "[1,true,1,0,1]");
    assert_eq!(h.commands(), "Play Pause");
    // It starts again from the start.
    h.eval("played(v.play())");
    assert_eq!(h.log(), "seeking(n1r1S) play(n1r1S) waiting(n1r1S) seeked(n1r4) canplay(n1r4) playing(n1r4) play-ok canplaythrough(n1r4)");
    // A loop does not end.
    h.eval("v.loop = true");
    h.wait(1100.0);
    assert_eq!(h.eval("return [v.paused, v.ended, v.currentTime < 0.5]"), "[false,false,true]");
    let log = h.log();
    assert!(log.starts_with("seeking(n1r1S) waiting(n1r1S) seeked(n1r4)"), "{log}");
    assert!(!log.contains("ended") && !log.contains("pause"), "{log}");
}

#[test]
fn the_interrupts_of_a_play() {
    let mut h = Harness::new("<video id=v></video>");
    h.touch();
    h.eval("watch(v); played(v.play())");
    assert_eq!(h.log(), "play(n0r0) waiting(n0r0)", "the promise waits for a source");
    h.eval("v.pause()");
    assert_eq!(h.log(), "timeupdate(n0r0P) pause(n0r0P) play-AbortError");
    h.eval("v.src = 'v.gm'; played(v.play()); played(v.play(), 'two'); v.src = 'a.gm'");
    let log = h.log();
    assert!(log.contains("play-AbortError two-AbortError"), "{log}");
    assert!(log.ends_with("canplaythrough(n1r4P)"), "{log}");
    // An element that leaves the document pauses, and a move does not pause it.
    h.eval("played(v.play()); const p = document.createElement('p'); document.body.append(p); p.append(v)");
    assert_eq!(h.eval("return v.paused"), "false");
    h.log();
    h.eval("v.remove()");
    assert_eq!(h.log(), "timeupdate(n1r4P) pause(n1r4P)");
    // An element that never was in the document plays.
    h.eval("a = new Audio('a.gm'); played(a.play(), 'audio')");
    assert_eq!(h.log(), "audio-ok");
    h.wait(200.0);
    assert_eq!(h.eval("return [a.paused, a.currentTime > 0.1]"), "[false,true]");
}

#[test]
fn a_document_without_an_activation_plays_only_muted_media() {
    let mut h = Harness::new("<video id=v src=v.gm></video><video id=w src=v.gm autoplay></video><video id=m src=v.gm autoplay muted></video>");
    h.eval("watch(v); played(v.play()); return 0");
    assert_eq!(h.log(), "play-NotAllowedError");
    assert_eq!(h.eval("return [v.paused, w.paused, m.paused, m.muted, m.defaultMuted]"), "[true,true,false,true,true]");
    h.eval("v.muted = true; played(v.play())");
    assert_eq!(h.log(), "volumechange(n1r4) play(n1r4) playing(n1r4) play-ok");
    // The sound needs an action of the user.
    h.eval("v.muted = false");
    assert_eq!(h.log(), "volumechange(n1r4P) timeupdate(n1r4P) pause(n1r4P)");
    h.touch();
    h.eval("played(v.play())");
    assert_eq!(h.log(), "play(n1r4) playing(n1r4) play-ok");
    // A script that sets the attribute does not mute the element.
    assert_eq!(h.eval("const x = document.createElement('video'); x.setAttribute('muted', ''); const y = x.cloneNode(); return [x.muted, x.defaultMuted, y.muted]"), "[false,true,true]");
}

#[test]
fn the_seeks() {
    let mut h = Harness::new("<video id=v src=v.gm></video>");
    h.eval("watch(v)");
    assert_eq!(h.eval("v.currentTime = 0.5; return [st(v), v.currentTime]"), r#"["n1r1PS",0.5]"#);
    assert_eq!(h.log(), "seeking(n1r1PS) timeupdate(n1r4P) seeked(n1r4P) canplay(n1r4P) canplaythrough(n1r4P)");
    h.eval("v.currentTime = 50; v.currentTime = -3; v.fastSeek(0.25)");
    assert_eq!(h.log().matches("seeked").count(), 1);
    assert_eq!(h.eval("return v.currentTime"), "0.25");
    assert_eq!(h.commands(), "Seek(0.5) Seek(1.0) Seek(0.0) Seek(0.25)");
    // A position before the metadata.
    h.eval("v.src = 'v.gm'; v.currentTime = 0.75");
    assert_eq!(h.eval("return [v.currentTime, v.readyState]"), "[0.75,4]");
    let log = h.log();
    assert!(log.contains("loadedmetadata(n1r1PS) seeking(n1r1PS) timeupdate(n1r2P) seeked(n1r2P) loadeddata(n1r2P) canplay(n1r4P)"), "{log}");
    // A seek to the end while the element plays.
    h.touch();
    h.eval("v.play(); v.currentTime = 9");
    h.wait(50.0);
    assert!(h.log().ends_with("pause(n1r4PE) ended(n1r4PE)"));
}

#[test]
fn the_volume_and_the_rate() {
    let mut h = Harness::new("<video id=v src=v.gm></video>");
    h.eval("watch(v); v.volume = 1; v.volume = 0.5; v.muted = true; v.muted = true; v.muted = false; v.playbackRate = 2; v.defaultPlaybackRate = 4; v.preservesPitch = false");
    assert_eq!(h.log(), "volumechange(n1r4P) volumechange(n1r4P) volumechange(n1r4P) ratechange(n1r4P) ratechange(n1r4P)");
    assert_eq!(h.commands(), "Volume(0.5) Volume(0.0) Volume(0.5) Rate { rate: 2.0, preserves_pitch: true } Rate { rate: 2.0, preserves_pitch: true } Rate { rate: 2.0, preserves_pitch: false }");
    h.touch();
    h.eval("v.play()");
    h.wait(250.0);
    let at: f64 = h.eval("return v.currentTime").parse().unwrap();
    assert!((0.45..=0.6).contains(&at), "{at}");
    // A load takes the default rate, and the new player gets the volume and the rate.
    assert_eq!(h.eval("v.load(); return [v.playbackRate, v.volume]"), "[4,0.5]");
    assert_eq!(h.commands(), "Rate { rate: 4.0, preserves_pitch: false } Volume(0.5)");
}

#[test]
fn preload_none_waits_for_play() {
    let mut h = Harness::new("<video id=v preload=none></video>");
    h.touch();
    h.eval("watch(v); v.src = 'v.gm'");
    assert_eq!(h.log(), "loadstart(n1r0P) suspend(n1r0P)");
    assert_eq!(h.requests("v.gm").len(), 0);
    h.eval("v.currentTime = 0.5; played(v.play())");
    let log = h.log();
    assert!(log.starts_with("play(n2r0) waiting(n2r0) ") && log.contains("play-ok"), "{log}");
    assert_eq!(h.requests("v.gm").len(), 1);
    assert_eq!(h.eval("w = document.createElement('video'); w.preload = 'none'; w.src = 'v.gm'; return 0"), "0");
    h.eval("w.preload = 'auto'");
    assert_eq!(h.eval("return w.readyState"), "4");
}

#[test]
fn the_page_loads_a_large_file_in_parts() {
    let big = 40 << 20;
    let mut h = Harness::with("<video id=v src=big.gm></video>", &[("http://a.test/big.gm", File::new("video/gmed", gmed("100", 64, 48, big)))]);
    let held = h.page.media_memory();
    assert!(held < 2 << 20, "{held} bytes before the play");
    assert_eq!(h.eval("return [st(v), v.duration, v.seekable.end(0), v.buffered.end(0) < 5]"), r#"["n1r4P",100,100,true]"#);
    // A seek asks for the place.
    h.eval("v.currentTime = 50");
    assert_eq!(h.eval("return [v.readyState, v.seeking, v.currentTime]"), "[4,false,50]");
    let requests = h.requests("big.gm");
    assert!(requests.iter().any(|r| header(r, "Range").as_deref() == Some("bytes=20971520-")));
    assert_eq!(h.eval("return v.buffered.length > 1"), "true");
    h.touch();
    h.eval("v.play()");
    h.wait(20_000.0);
    assert!(h.page.media_memory() < 24 << 20, "{}", h.page.media_memory());
    assert_eq!(h.eval("return [v.paused, v.currentTime > 69]"), "[false,true]");
    assert!(h.requests("big.gm").len() < 40, "{}", h.requests("big.gm").len());
}

#[test]
fn a_server_without_ranges_gives_the_whole_file() {
    let file = File { ranges: false, ..File::new("video/gmed", gmed("10", 64, 48, 3 << 20)) };
    let mut h = Harness::with("<video id=v src=w.gm></video>", &[("http://a.test/w.gm", file)]);
    assert_eq!(h.eval("v.currentTime = 8; return v.duration"), "10");
    assert_eq!(h.eval("return [st(v), v.currentTime, v.seekable.length]"), r#"["n1r4P",8,1]"#);
    assert_eq!(h.requests("w.gm").len(), 1);
}

#[test]
fn a_connection_that_stops() {
    let file = File { hold: Some(100_000), ..File::new("video/gmed", gmed("10", 64, 48, 1 << 20)) };
    let mut h = Harness::with("", &[("http://a.test/s.gm", file)]);
    h.touch();
    h.eval("v = watch(document.createElement('video'), ['progress', 'timeupdate']); v.src = 's.gm'; v.play()");
    h.wait(500.0);
    assert!(h.log().ends_with("loadedmetadata(n2r1) loadeddata(n2r2)"));
    h.wait(3500.0);
    assert_eq!(h.log(), "stalled(n2r2)");
    // The host has data for a part of the file: the element waits at its end.
    let (id, _) = h.net.0.borrow().requests.last().cloned().unwrap();
    h.net.0.borrow_mut().events.push_back((id, gloria::host::NetworkEvent::Data(vec![0; 200_000])));
    h.wait(50.0);
    assert_eq!(h.log(), "canplay(n2r4) playing(n2r4) canplaythrough(n2r4)");
    h.wait(4000.0);
    let log = h.log();
    assert!(log.contains("waiting(n2r2)"), "{log}");
    // The connection ends early: the page asks for the rest.
    h.net.0.borrow_mut().files.get_mut(&format!("{A}/s.gm")).unwrap().hold = None;
    h.net.0.borrow_mut().events.push_back((id, gloria::host::NetworkEvent::Done));
    h.wait(50.0);
    assert_eq!(header(h.requests("s.gm").last().unwrap(), "Range").as_deref(), Some("bytes=304087-"), "the place that the host reads");
    assert!(h.log().contains("playing"));
}

#[test]
fn a_data_url_and_a_blob_url() {
    let mut h = Harness::new("");
    let text = "GMED 1 8 8\\n";
    h.eval(&format!("v = watch(document.createElement('video')); v.src = URL.createObjectURL(new Blob(['{text}'], {{ type: 'video/gmed' }}))"));
    assert_eq!(h.eval("return [st(v), v.duration]"), r#"["n1r4P",1]"#);
    assert!(h.log().starts_with("loadstart(n2r0P) progress(n1r0P) suspend(n1r0P) durationchange("));
    // A URL that the script revoked at once has no bytes, as in Chrome.
    h.eval("const u = URL.createObjectURL(new Blob(['GMED 1 8 8'])); v.src = u; URL.revokeObjectURL(u)");
    assert_eq!(h.eval("return [st(v), v.error.code]"), r#"["n3r0P",4]"#);
    h.eval("v.src = 'data:video/gmed,GMED%202%208%208%0A'");
    assert_eq!(h.eval("return [st(v), v.duration]"), r#"["n1r4P",2]"#);
    assert_eq!(h.net.0.borrow().requests.len(), 1);
}

#[test]
fn the_load_event_of_the_document_waits_for_the_first_data() {
    let file = File { hold: Some(0), ..File::new("video/gmed", gmed("10", 64, 48, 1 << 20)) };
    let mut h = Harness::with("<video id=v src=s.gm></video><script>onload = () => log.push('load')</script>", &[("http://a.test/s.gm", file)]);
    assert_eq!((h.log().as_str(), h.eval("return document.readyState").as_str()), ("", "\"interactive\""));
    h.eval("v.src = 'v.gm'");
    assert_eq!((h.log().as_str(), h.eval("return document.readyState").as_str()), ("load", "\"complete\""));
}

#[test]
fn a_rest_costs_no_wake() {
    let mut h = Harness::new("<video id=v src=v.gm controls></video><audio id=a src=a.gm controls></audio>");
    assert_eq!(h.settle().next_timer, None);
    let polls = h.media.state.borrow().polls;
    h.wait(1000.0);
    assert_eq!(h.media.state.borrow().polls, polls);
    // A video that plays wakes for each frame while it shows.
    h.touch();
    h.eval("v.loop = true; v.play()");
    let next = h.settle().next_timer.unwrap() - h.clock_now();
    assert!(next <= 100.0, "{next}");
    let frames = h.media.state.borrow().frames;
    h.wait(1000.0);
    assert!((9..=30).contains(&(h.media.state.borrow().frames - frames)), "{}", h.media.state.borrow().frames - frames);
    // It does not show: there is no frame, and the page wakes only for `timeupdate`.
    h.eval("v.style.position = 'absolute'; v.style.top = '5000px'");
    h.wait(50.0);
    let frames = h.media.state.borrow().frames;
    h.wait(1000.0);
    assert!(h.media.state.borrow().frames - frames <= 4);
    h.eval("v.pause()");
    h.wait(3500.0);
    assert_eq!(h.settle().next_timer, None);
}

#[test]
fn a_stream_without_an_end() {
    let mut h = Harness::with("<video id=v src=live.gm></video>", &[("http://a.test/live.gm", File::new("video/gmed", gmed("inf", 64, 48, 1000)))]);
    h.touch();
    assert_eq!(h.eval("return [v.duration === Infinity, v.seekable.length, v.buffered.length, v.readyState]"), "[true,0,0,4]");
    h.eval("watch(v, ['timeupdate']); v.play()");
    h.wait(300.0);
    h.log();
    h.player_event(MediaEvent::Ended);
    assert_eq!(h.log(), "durationchange(n1r4E) pause(n1r4PE) ended(n1r4PE)");
}

#[test]
fn the_callbacks_for_a_frame() {
    let mut h = Harness::new("<video id=v src=v.gm></video>");
    h.touch();
    assert_eq!(h.eval("const f = (now, m) => { log.push([typeof now, m.width, m.height, m.mediaTime, m.presentedFrames > 0, Object.keys(m).sort().join()].join()); }; const id = v.requestVideoFrameCallback(f); v.cancelVideoFrameCallback(v.requestVideoFrameCallback(() => log.push('no'))); v.play(); return id"), "1");
    h.wait(100.0);
    assert_eq!(h.log(), "number,64,48,0.1,true,expectedDisplayTime,height,mediaTime,presentationTime,presentedFrames,processingDuration,width");
    h.wait(200.0);
    assert_eq!(h.log(), "");
    let quality = h.eval("const q = v.getVideoPlaybackQuality(); return [q.totalVideoFrames, q.droppedVideoFrames, q.creationTime > 0, q instanceof VideoPlaybackQuality]");
    assert_eq!(quality, "[4,0,true,true]");
}
