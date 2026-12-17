//! The text tracks of the media elements: the interfaces, the load of a WebVTT file, the events of the cues, and the
//! cues over the video. The order of the events and the failures are the ones of Chrome.

mod media_host;

use gloria::paint::DisplayItem;
use media_host::{header, File, Harness};

const VTT: &str = "WEBVTT\n\nfirst\n00:00.200 --> 00:00.400 align:start\nHello <b>you</b> &amp; me\n\n00:00.300 --> 00:00.600\nsecond\n\n00:00.700 --> 00:00.700\nno time\n";

fn page(body: &str) -> Harness {
    Harness::with(body, &[("http://a.test/t.vtt", File::new("text/vtt", VTT.as_bytes().to_vec())), ("http://a.test/bad.vtt", File::new("text/vtt", b"no".to_vec())), ("http://b.test/t.vtt", File::new("text/vtt", VTT.as_bytes().to_vec()))])
}

fn texts(h: &Harness) -> Vec<String> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(text.clone()) } else { None }).collect()
}

#[test]
fn the_interfaces() {
    let mut h = page("<video id=v></video>");
    assert_eq!(
        h.eval("const c = new VTTCue(1, 2, 'x'); return [c.id, c.startTime, c.endTime, c.pauseOnExit, c.text, c.vertical, c.snapToLines, c.line, c.position, c.size, c.align, c.track, c instanceof TextTrackCue, String(c)]"),
        r#"["",1,2,false,"x","",true,"auto","auto",100,"center",null,true,"[object VTTCue]"]"#
    );
    assert_eq!(h.eval("const c = new VTTCue(5, Infinity, 'x'); c.align = 'no'; c.vertical = 'rl'; c.line = 3; c.position = 20; c.endTime = 1; c.size = 10; return [c.align, c.vertical, c.line, c.position, c.endTime, c.size]"), r#"["center","rl",3,20,1,10]"#);
    for (code, result) in [
        ("() => new VTTCue(1, 2)", "throws TypeError"),
        ("() => new VTTCue(NaN, 2, '')", "throws TypeError"),
        ("() => new VTTCue(0, NaN, '')", "throws TypeError"),
        ("() => new TextTrackCue()", "throws TypeError"),
        ("() => new VTTCue(0, 1, '').line = 'x'", "throws TypeError"),
        ("() => new VTTCue(0, 1, '').position = 101", "throws IndexSizeError"),
        ("() => new VTTCue(0, 1, '').size = -1", "throws IndexSizeError"),
        ("() => v.addTextTrack('x')", "throws TypeError"),
        ("() => v.addTextTrack()", "throws TypeError"),
        ("() => new TrackEvent('x', { track: {} })", "throws TypeError"),
        ("() => new TrackEvent('x').track", "null"),
        ("() => VTTCue.prototype.text", "throws TypeError"),
        ("() => TextTrack.prototype.mode", "throws TypeError"),
        ("() => document.createElement('track').track", "[object TextTrack]"),
        ("() => HTMLTrackElement.LOADED + document.createElement('track').ERROR", "5"),
        ("() => HTMLTrackElement.prototype.readyState", "throws TypeError"),
    ] {
        assert_eq!(h.eval(&format!("return attempt({code})")), format!("\"{result}\""), "{code}");
    }
}

#[test]
fn a_track_of_a_script() {
    let mut h = page("<video id=v src=v.gm></video>");
    h.eval("for (const t of ['addtrack', 'removetrack', 'change']) v.textTracks.addEventListener(t, (e) => log.push(t + (e.track ? e.track.kind : '')));");
    assert_eq!(h.eval("t = v.addTextTrack('captions', 'L', 'en'); return [t.kind, t.label, t.language, t.mode, t.id, t.cues.length, v.textTracks.length, v.textTracks[0] === t, [...v.textTracks].length, v.textTracks.getTrackById('')]"), r#"["captions","L","en","hidden","",0,1,true,1,{}]"#);
    h.wait(50.0);
    assert_eq!(h.log(), "addtrackcaptions");
    assert_eq!(h.eval("a = new VTTCue(1, 2, 'a'); b = new VTTCue(0, 1, 'b'); c = new VTTCue(0, 3, 'c'); for (const x of [a, b, c]) t.addCue(x); a.id = 'k'; return [[...t.cues].map((x) => x.text).join(''), t.cues === t.cues, t.cues.getCueById('k') === a, t.cues.getCueById(''), a.track === t, t.cues[3]]"), r#"["cba",true,true,null,true,null]"#);
    // A change of the time changes the order.
    assert_eq!(h.eval("a.startTime = -1; t.removeCue(b); return [t.cues[0] === a, t.cues.length, b.track, attempt(() => t.removeCue(b))]"), r#"[true,2,null,"throws NotFoundError"]"#);
    // A cue moves to another track.
    assert_eq!(h.eval("const u = v.addTextTrack('metadata'); u.addCue(a); return [t.cues.length, u.cues.length, a.track === u]"), "[1,1,true]");
    h.wait(50.0);
    h.log();
    h.eval("t.mode = 'disabled'; t.mode = 'disabled'; t.mode = 'x'");
    h.wait(50.0);
    assert_eq!((h.log().as_str(), h.eval("return [t.mode, t.cues, t.activeCues]").as_str()), ("change", r#"["disabled",null,null]"#));
}

#[test]
fn a_track_element_loads_its_file() {
    let mut h = page("<video id=v src=v.gm><track id=k src=t.vtt kind=captions label=Words srclang=en default></video>");
    assert_eq!(h.eval("return [k.readyState, k.track.mode, k.track.cues.length, k.track.label, k.track.id, k.track === v.textTracks[0], v.readyState]"), r#"[2,"showing",3,"Words","k",true,4]"#);
    assert_eq!(h.eval("const c = k.track.cues[0]; return [c.id, c.startTime, c.endTime, c.text, c.align, c.getCueAsHTML().firstChild.data, c.getCueAsHTML().childNodes[1].outerHTML]"), r#"["first",0.2,0.4,"Hello <b>you</b> &amp; me","start","Hello ","<b>you</b>"]"#);
    let request = &h.requests("t.vtt")[0];
    assert_eq!(header(request, "Referer").as_deref(), Some("http://a.test/"));
    // A track without `default` does not load until a script shows it.
    h.eval("w = document.createElement('track'); w.onload = () => log.push('load' + w.readyState); w.onerror = () => log.push('error' + w.readyState); v.onload = v.onerror = () => log.push('bubble'); w.src = 't.vtt'; v.append(w)");
    assert_eq!((h.eval("return [w.readyState, w.track.mode, w.track.cues]").as_str(), h.requests("t.vtt").len()), (r#"[0,"disabled",null]"#, 1));
    h.eval("w.track.mode = 'hidden'");
    assert_eq!((h.log().as_str(), h.eval("return w.track.cues.length").as_str()), ("load2", "3"));
    for src in ["bad.vtt", "404.vtt", "", "http://b.test/t.vtt"] {
        h.eval(&format!("w.src = '{src}'"));
        h.wait(20.0);
        assert_eq!((h.log().as_str(), h.eval("return w.track.cues.length").as_str()), ("error3", "0"), "{src}");
    }
    assert_eq!(h.requests("b.test").len(), 0, "a file of another origin needs CORS");
    h.eval("w.src = 'data:text/vtt,WEBVTT%0A%0A00:00.000 --> 00:01.000%0Ax'");
    assert_eq!((h.log().as_str(), h.eval("return w.track.cues.length").as_str()), ("load2", "1"));
    assert_eq!(h.eval("w.remove(); return v.textTracks.length"), "1");
}

#[test]
fn the_events_of_the_cues() {
    let mut h = page("<video id=v src=v.gm><track id=k src=t.vtt default></video>");
    h.touch();
    h.eval("const t = k.track; [...t.cues].forEach((c, i) => { c.onenter = () => log.push('enter' + i); c.onexit = () => log.push('exit' + i); }); t.oncuechange = () => log.push('track' + t.activeCues.length); k.oncuechange = () => log.push('element'); v.play()");
    h.log();
    h.wait(250.0);
    assert_eq!(h.log(), "enter0 track1 element");
    h.wait(100.0);
    assert_eq!(h.log(), "enter1 track2 element");
    h.wait(300.0);
    assert_eq!(h.log(), "exit0 track1 element exit1 track0 element");
    h.wait(100.0);
    assert_eq!(h.log(), "enter2 exit2 track0 element");
    // A seek gives no event to the cues that it skips.
    h.eval("v.pause(); v.currentTime = 0.35");
    assert_eq!(h.log(), "enter0 enter1 track2 element");
    h.eval("v.currentTime = 0");
    assert_eq!(h.log(), "exit0 exit1 track0 element");
    h.eval("k.track.cues[0].pauseOnExit = true; v.play()");
    h.wait(600.0);
    assert_eq!(h.eval("return [v.paused, v.currentTime < 0.5]"), "[true,true]");
}

#[test]
fn the_cues_show_over_the_video() {
    let mut h = page("<video id=v src=v.gm style='width:300px;height:200px'><track id=k src=t.vtt default></video>");
    assert_eq!(texts(&h), Vec::<String>::new());
    h.eval("v.currentTime = 0.25");
    assert_eq!(texts(&h), ["Hello you & me"]);
    h.eval("v.currentTime = 0.35");
    assert_eq!(texts(&h).len(), 2);
    h.eval("k.track.mode = 'hidden'");
    assert_eq!(texts(&h).len(), 0);
    h.eval("k.track.mode = 'showing'; v.currentTime = 0.65");
    assert_eq!(texts(&h).len(), 0);
    // The track of a script, with a place.
    h.eval("const t = v.addTextTrack('subtitles'); t.mode = 'showing'; const c = new VTTCue(0, 1, 'top'); c.line = 0; t.addCue(c); const d = new VTTCue(0, 1, 'data'); const u = v.addTextTrack('metadata'); u.mode = 'showing'; u.addCue(d)");
    assert_eq!(texts(&h), ["top"]);
    let y = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Text { origin, .. } = i { Some(origin.y) } else { None }).unwrap();
    assert!(y < 20.0, "{y}");
    h.page.check_incremental().expect("the incremental update");
    // A cue of a script before the metadata shows when the element plays.
    let mut h = page("<video id=v muted style='width:300px;height:200px'></video>");
    h.eval("const t = v.addTextTrack('captions'); t.mode = 'showing'; t.addCue(new VTTCue(0, 0.5, 'early')); v.src = 'v.gm'; v.play()");
    h.wait(100.0);
    assert_eq!(texts(&h), ["early"]);
}
