//! The control bar of the media elements: its box, the mouse, a finger, and the keyboard; the frames of a video in the
//! paint and in a canvas.

mod media_host;

use gloria::geom::Rect;
use gloria::page::{InputEvent, Key, TouchPhase};
use gloria::paint::DisplayItem;
use media_host::Harness;

fn rect(h: &mut Harness, id: &str) -> Rect {
    let text = h.eval(&format!("const r = document.getElementById('{id}').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]"));
    let v: Vec<f32> = text.trim_matches(['[', ']']).split(',').map(|n| n.parse().unwrap()).collect();
    Rect::new(v[0], v[1], v[2], v[3])
}

fn texts(h: &Harness) -> Vec<String> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(text.clone()) } else { None }).collect()
}

fn images(h: &Harness) -> Vec<Rect> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { rect, .. } = i { Some(*rect) } else { None }).collect()
}

#[test]
fn the_boxes_are_the_boxes_of_chrome() {
    let mut h = Harness::new("<audio id=a controls></audio><audio id=b style='display:block'></audio><audio id=c controls style='width:200px'></audio><audio id=d controls style='width:30px;height:20px'></audio><video id=v></video><video id=w width=128></video><video id=x src=v.gm></video><video id=y src=v.gm width=128></video><video id=z src=v.gm style='width:100px;height:100px'></video>");
    for (id, width, height) in [("a", 300.0, 54.0), ("b", 0.0, 0.0), ("c", 200.0, 54.0), ("d", 30.0, 20.0), ("v", 300.0, 150.0), ("w", 128.0, 150.0), ("x", 64.0, 48.0), ("y", 128.0, 96.0), ("z", 100.0, 100.0)] {
        let r = rect(&mut h, id);
        assert_eq!((r.width, r.height), (width, height), "{id}");
    }
    assert_eq!(h.eval("return [getComputedStyle(a).display, getComputedStyle(b).display]"), r#"["inline-block","none"]"#);
    // The attribute shows the element.
    h.eval("b.controls = true");
    assert_eq!(rect(&mut h, "b").height, 54.0);
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_mouse() {
    let mut h = Harness::new("<audio id=a src=a.gm controls style='display:block'></audio>");
    assert_eq!(texts(&h), ["0:00 / 0:01"]);
    h.eval("watch(a, ['timeupdate']); a.onclick = () => log.push('click')");
    h.log();
    h.click(30.0, 27.0);
    assert_eq!(h.log(), "click play(n1r4) playing(n1r4)");
    h.click(30.0, 27.0);
    assert_eq!(h.log(), "click pause(n1r4P)");
    // The button at the right end.
    h.click(270.0, 27.0);
    assert_eq!((h.log().as_str(), h.eval("return a.muted").as_str()), ("click volumechange(n1r4P)", "true"));
    h.click(270.0, 27.0);
    assert_eq!(h.eval("return a.muted"), "false");
    // The time line: a press moves the position, and a drag moves it again.
    use gloria::page::PointerButton::Primary;
    h.page.handle_event(InputEvent::PointerDown { x: 200.0, y: 27.0, button: Primary });
    h.settle();
    let first: f64 = h.eval("return a.currentTime").parse().unwrap();
    assert!((0.3..0.9).contains(&first), "{first}");
    h.page.handle_event(InputEvent::PointerMove { x: 390.0, y: 100.0 });
    h.settle();
    assert_eq!(h.eval("return a.currentTime"), "1");
    h.page.handle_event(InputEvent::PointerUp { x: 390.0, y: 100.0, button: Primary });
    h.page.handle_event(InputEvent::PointerMove { x: 10.0, y: 27.0 });
    h.settle();
    assert_eq!(h.eval("return a.currentTime"), "1");
    assert_eq!(texts(&h), ["0:01 / 0:01"]);
    // A listener that cancels the click keeps the action away.
    h.eval("a.addEventListener('click', (e) => e.preventDefault()); a.currentTime = 0");
    h.click(30.0, 27.0);
    assert_eq!(h.eval("return a.paused"), "true");
}

#[test]
fn the_keyboard() {
    let mut h = Harness::with("<video id=v src=long.gm controls></video><video id=w src=v.gm></video>", &[("http://a.test/long.gm", media_host::File::new("video/gmed", media_host::gmed("60", 64, 48, 1000)))]);
    assert_eq!(h.eval("w.focus(); const a = document.activeElement.id; v.focus(); return [a, document.activeElement.id, v.tabIndex]"), r#"["","v",0]"#);
    h.key(Key::Space);
    assert_eq!(h.eval("return v.paused"), "false");
    h.key(Key::Enter);
    assert_eq!(h.eval("return v.paused"), "true");
    for (key, code, result) in [
        (Key::ArrowRight, "v.currentTime", "5"),
        (Key::End, "v.currentTime", "60"),
        (Key::ArrowLeft, "v.currentTime", "55"),
        (Key::Home, "v.currentTime", "0"),
        (Key::ArrowLeft, "v.currentTime", "0"),
        (Key::ArrowDown, "v.volume", "0.9"),
        (Key::ArrowDown, "v.volume", "0.8"),
        (Key::ArrowUp, "v.volume", "0.9"),
        (Key::Character('m'), "v.muted", "true"),
    ] {
        h.key(key.clone());
        assert_eq!(h.eval(&format!("return {code}")), result, "{key:?}");
    }
    h.eval("v.onkeydown = (e) => e.preventDefault()");
    h.key(Key::Space);
    assert_eq!(h.eval("return v.paused"), "true");
}

#[test]
fn a_finger() {
    let mut h = Harness::new("<video id=v src=v.gm controls style='display:block;width:300px;height:200px'></video>");
    h.page.set_touch_points(5);
    let touch = |h: &mut Harness, phase: TouchPhase, x: f32, y: f32| {
        h.page.handle_event(InputEvent::Touch { id: 1, phase, x, y });
        h.settle();
    };
    touch(&mut h, TouchPhase::Start, 22.0, 180.0);
    touch(&mut h, TouchPhase::End, 22.0, 180.0);
    h.wait(400.0);
    assert_eq!(h.eval("return v.paused"), "false");
    h.eval("v.pause(); v.currentTime = 0");
    // A drag along the time line.
    touch(&mut h, TouchPhase::Start, 160.0, 180.0);
    touch(&mut h, TouchPhase::Move, 190.0, 180.0);
    touch(&mut h, TouchPhase::Move, 380.0, 180.0);
    touch(&mut h, TouchPhase::End, 380.0, 180.0);
    assert_eq!(h.eval("return v.currentTime"), "1");
    // The first tap on a video whose bar went away shows the bar, and the second one pauses.
    h.eval("v.loop = true; v.currentTime = 0; v.play()");
    h.wait(3500.0);
    assert_eq!(texts(&h).len(), 0);
    touch(&mut h, TouchPhase::Start, 100.0, 50.0);
    touch(&mut h, TouchPhase::End, 100.0, 50.0);
    h.wait(400.0);
    assert_eq!((texts(&h).len(), h.eval("return v.paused").as_str()), (1, "false"));
    touch(&mut h, TouchPhase::Start, 100.0, 50.0);
    touch(&mut h, TouchPhase::End, 100.0, 50.0);
    h.wait(400.0);
    assert_eq!(h.eval("return v.paused"), "true");
}

#[test]
fn the_frames_show_with_object_fit() {
    let mut h = Harness::new("<video id=v src=v.gm muted style='display:block;width:200px;height:48px'></video>");
    assert_eq!(images(&h), [Rect::new(68.0, 0.0, 64.0, 48.0)]);
    h.eval("v.style.objectFit = 'fill'");
    assert_eq!(images(&h), [Rect::new(0.0, 0.0, 200.0, 48.0)]);
    let before = h.page.image_memory().0;
    h.eval("v.loop = true; v.play()");
    h.wait(2000.0);
    assert_eq!(images(&h).len(), 1);
    assert_eq!(h.page.image_memory().0, before, "the old frames go away");
    h.eval("v.remove(); v = null");
    h.wait(50.0);
    assert_eq!(images(&h).len(), 0);
}

#[test]
fn a_canvas_reads_the_frame() {
    let mut h = Harness::with("<video id=v src=v.gm></video><video id=w></video>", &[("http://b.test/v.gm", media_host::File::new("video/gmed", media_host::gmed("1", 64, 48, 1000))), ("http://b.test/c.gm", media_host::File::new("video/gmed", media_host::gmed("1", 64, 48, 1000)).header("Access-Control-Allow-Origin", "*"))]);
    h.eval("pixel = (v) => { const c = document.createElement('canvas'); c.width = 64; c.height = 48; const x = c.getContext('2d'); x.drawImage(v, 0, 0); return attempt(() => [...x.getImageData(5, 5, 1, 1).data].join()); }");
    assert_eq!(h.eval("return [pixel(v), pixel(w)]"), r#"["0,100,200,255","0,0,0,0"]"#);
    h.eval("v.currentTime = 0.5; createImageBitmap(v).then((b) => log.push(b.width + 'x' + b.height)); createImageBitmap(w).catch((e) => log.push(e.name))");
    assert_eq!((h.log().as_str(), h.eval("return pixel(v)").as_str()), ("64x48 InvalidStateError", "\"5,100,200,255\""));
    // The frames of another origin taint the canvas, if the server does not permit the read.
    h.eval("w.src = 'http://b.test/v.gm'");
    assert_eq!(h.eval("return [w.readyState, pixel(w)]"), r#"[4,"throws SecurityError"]"#);
    h.eval("w.crossOrigin = 'anonymous'; w.src = 'http://b.test/c.gm'");
    assert_eq!(h.eval("return [w.readyState, pixel(w)]"), r#"[4,"0,100,200,255"]"#);
    h.eval("w.src = 'http://b.test/v.gm'");
    assert_eq!(h.eval("return [w.readyState, w.error.code]"), "[0,4]");
}
