//! The attack tests of an independent review of the touch features: the visual viewport, the viewport tag, the double
//! tap, the long press, the context menu, and the handles of a selection. `host_review.rs` has the random test.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::input::{ContextMenu, DragContent, SelectionEnd};
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, PointerButton, TouchPhase, Viewport};
use std::time::{Duration, Instant};

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.page.load_html(&format!("<!doctype html>{PLAIN}<script>var log = []; const $ = (id) => document.getElementById(id);</script>{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h.page.take_events();
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn limit(seconds: u64) -> Duration {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return Duration::MAX;
    }
    Duration::from_secs(seconds * if cfg!(debug_assertions) { 20 } else { 1 })
}

fn finger(h: &mut Harness, id: u32, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id, x, y, phase });
    h.settle();
}

fn hold(h: &mut Harness, x: f32, y: f32) {
    finger(h, 1, x, y, TouchPhase::Start);
    for ms in [501.0, 16.0] {
        h.clock.advance(ms);
        h.settle();
    }
}

fn menus(h: &mut Harness) -> Vec<ContextMenu> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::ContextMenu(m) = e { Some(m) } else { None }).collect()
}

fn check(h: &Harness, what: &str) {
    let v = h.page.visual_viewport();
    let at = [v.scale, v.offset.x, v.offset.y, v.size.width, v.size.height, v.layout_size.width, v.layout_size.height, v.min_scale, v.max_scale];
    assert!(at.iter().all(|n| n.is_finite() && *n >= 0.0) && v.scale >= v.min_scale && v.scale <= v.max_scale, "{what}: {v:?}");
    assert!(v.offset.x <= v.layout_size.width && v.offset.y <= v.layout_size.height, "{what}: {v:?}");
    let s = h.page.scroll_offset();
    assert!(s.x.is_finite() && s.y.is_finite(), "{what}: {s:?}");
}

/// A number that is not finite, that is negative, or that is very large stays in no state of the page.
#[test]
fn odd_numbers_of_the_host_do_not_stop_the_page() {
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e-38, 3.4e38, -3.4e38];
    for a in odd {
        for b in odd {
            let mut h = page("<meta name=viewport content='width=800'><div style='width:2000px;height:3000px'>some text</div>");
            let what = format!("{a} {b}");
            h.page.set_page_scale(3.0, 100.0, 100.0);
            h.page.set_page_scale(a, b, b);
            h.page.set_page_scale(2.0, a, b);
            check(&h, &what);
            h.page.set_keyboard_height(a);
            check(&h, &what);
            for phase in [TouchPhase::Start, TouchPhase::Move, TouchPhase::End] {
                finger(&mut h, 1, 100.0, 100.0, TouchPhase::Start);
                finger(&mut h, 2, a, b, phase);
                finger(&mut h, 1, a, b, TouchPhase::Move);
                finger(&mut h, 1, 10.0, 200.0, TouchPhase::Move);
                finger(&mut h, 2, b, a, TouchPhase::End);
                finger(&mut h, 1, a, b, TouchPhase::End);
                check(&h, &what);
            }
            h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: a, dy: b });
            h.page.handle_event(InputEvent::PointerDown { x: a, y: b, button: PointerButton::Secondary });
            h.page.handle_event(InputEvent::PointerDown { x: a, y: b, button: PointerButton::Primary });
            h.page.handle_event(InputEvent::PointerMove { x: b, y: a });
            h.page.handle_event(InputEvent::PointerUp { x: b, y: a, button: PointerButton::Primary });
            h.page.scroll_by(a, b);
            h.page.scroll_to(a, b);
            h.page.select_all();
            h.page.selection_ends();
            h.page.move_selection_end(SelectionEnd::Start, a, b);
            h.page.drag_over(a, b, &DragContent::default());
            h.page.drop_content(b, a, DragContent::default());
            h.page.hit_test(a, b);
            h.settle();
            check(&h, &what);
            h.page.set_viewport(Viewport { width: a, height: b, device_pixel_ratio: a });
            h.page.set_keyboard_height(100.0);
            h.settle();
            h.page.set_keyboard_height(b);
            h.page.set_page_scale(2.0, 5.0, 5.0);
            h.settle();
            check(&h, &what);
            h.page.check_incremental().unwrap_or_else(|e| panic!("{what}: {e}"));
            // A good viewport makes a good page again.
            h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
            h.page.set_keyboard_height(0.0);
            h.settle();
            check(&h, &what);
            assert_eq!(h.page.visual_viewport().layout_size.width, 800.0, "{what}");
        }
    }
}

/// A finger can come two times, end without a start, or stay when the document goes away.
#[test]
fn odd_orders_of_the_fingers() {
    use TouchPhase::*;
    let phases = [Start, Move, End, Cancel];
    for a in phases {
        for b in phases {
            for c in phases {
                let mut h = page("<meta name=viewport content='width=800'><p>some text</p><div style='height:3000px'></div>");
                for (id, phase) in [(1, a), (1, b), (2, c), (1, c), (u32::MAX, a), (2, b), (1, a)] {
                    finger(&mut h, id, 30.0 * id as f32, 10.0, phase);
                }
                h.page.load_html("<p>next</p>", "http://portal.test/2");
                for (id, phase) in [(1, b), (2, a), (1, End), (2, End), (u32::MAX, Cancel)] {
                    finger(&mut h, id, 30.0, 10.0, phase);
                }
                h.clock.advance(600.0);
                h.settle();
                check(&h, "order");
                // No finger stays: the next tap is a tap.
                h.page.eval("var n = 0; document.documentElement.onclick = () => n++; 0").unwrap();
                finger(&mut h, 7, 5.0, 5.0, Start);
                finger(&mut h, 7, 5.0, 5.0, End);
                h.clock.advance(400.0);
                h.settle();
                assert_eq!(js(&mut h, "n"), "1", "{a:?} {b:?} {c:?}");
            }
        }
    }
}

/// A script reads the sizes of the window in a loop, and it changes the tag in the loop.
#[test]
fn the_sizes_of_the_window_are_cheap_in_a_loop() {
    let mut h = page("<meta id=m name=viewport content='width=800'><body></body>");
    js(&mut h, "const b = document.createElement('div'); b.innerHTML = '<p>x</p>'.repeat(20000); document.body.append(b); 0");
    h.settle();
    let start = Instant::now();
    let _ = h.page.eval("let s = 0; for (let i = 0; i < 400; i++) document.body.setAttribute('x', i); for (let i = 0; i < 2000000; i++) s += innerWidth; s");
    assert!(start.elapsed() < limit(10), "read: {:?}", start.elapsed());
    h.settle();
    let start = Instant::now();
    let _ = h.page.eval("for (let i = 0; i < 1000000; i++) { $('m').content = 'width=' + (700 + i % 100); innerWidth; } 0");
    assert!(start.elapsed() < limit(30), "change: {:?}", start.elapsed());
}

/// The page has the layout and the list in one update, and a frame gets its `resize` event between the two. Its listener
/// changes the tree: the text of the controls stayed away after it.
#[test]
fn a_frame_changes_the_tree_in_its_resize_event() {
    for code in ["document.body.append(1)", "parent.document.body.append(1)", "parent.document.querySelector('p').remove(); for (let i = 0; i < 3e3; i++) document.createElement('b').append(1)"] {
        let mut h = page(&format!(
            "<style>iframe{{width:50%}}</style><textarea>abc</textarea><p>{}</p><iframe srcdoc=\"<p>q</p><script>onresize = () => {{ {code} }}</script>\"></iframe>",
            "<b style=opacity:.5>a<input value=q></b>".repeat(20)
        ));
        h.page.set_viewport(Viewport { width: 300.0, height: 300.0, device_pixel_ratio: 2.0 });
        h.page.pump();
        assert!(format!("{:?}", h.page.display_list()).contains("text: \"abc\""), "{code}");
        h.page.check_incremental().unwrap_or_else(|e| panic!("{code}: {e}"));
    }
}

/// A tap is one action of the user. Its touch events, its pointer events, its mouse events, and its click are one action
/// together, also if the click comes later because of the double tap.
#[test]
fn a_tap_is_one_action_of_the_user() {
    for wide in [false, true] {
        for (code, what) in [
            ("document.documentElement.requestFullscreen().then(() => log.push('ok'), () => log.push('no'))", "full screen"),
            ("try { $('d').showPicker(); log.push('ok') } catch (e) { log.push('no') }", "picker"),
            ("for (let i = 0; i < 10; i++) $('a').click()", "download"),
            ("print()", "print"),
        ] {
            let mut h = page(&format!(
                "{}<input type=date id=d><a id=a download href='data:,x'>a</a><p id=p style='height:100px'>text</p><script>
                 for (const k of ['touchstart', 'touchend', 'pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click']) $('p').addEventListener(k, () => {{ {code} }});</script>",
                if wide { "<meta name=viewport content='width=800'>" } else { "" }
            ));
            h.page.set_fullscreen_supported(true);
            // A page can print one time without an action of the user. `touchstart` comes before the action.
            js(&mut h, "print(); 0");
            h.settle();
            h.page.take_events();
            finger(&mut h, 1, 20.0, 40.0, TouchPhase::Start);
            finger(&mut h, 1, 20.0, 40.0, TouchPhase::End);
            h.clock.advance(400.0);
            h.settle();
            let events = h.page.take_events();
            let count = |f: fn(&PageEvent) -> bool| events.iter().filter(|e| f(e)).count();
            let got = match what {
                "full screen" => {
                    h.page.set_fullscreen(true);
                    h.settle();
                    js(&mut h, "log.filter(l => l === 'ok').length").parse().unwrap()
                }
                "picker" => js(&mut h, "log.filter(l => l === 'ok').length").parse().unwrap(),
                "download" => count(|e| matches!(e, PageEvent::Download(_))) / 10,
                _ => count(|e| matches!(e, PageEvent::PrintRequested { .. })),
            };
            assert_eq!(got, 1, "{what}, wide: {wide}");
        }
    }
}

/// The smallest scale shows the full element, also when the device turns or the tag changes while the page is on the
/// full screen. A new document does not get the scale of the old one.
#[test]
fn the_full_screen_shows_all_of_the_element() {
    let start = || {
        let mut h = page("<meta id=m name=viewport content='width=800, initial-scale=1'><div id=e style='height:2000px'>text</div>");
        h.page.set_fullscreen_supported(true);
        h.page.set_page_scale(3.0, 100.0, 100.0);
        finger(&mut h, 1, 20.0, 40.0, TouchPhase::Start);
        finger(&mut h, 1, 20.0, 40.0, TouchPhase::End);
        h.clock.advance(400.0);
        h.settle();
        js(&mut h, "$('e').requestFullscreen(); 0");
        h.settle();
        h.page.set_fullscreen(true);
        h.settle();
        assert!(h.page.is_fullscreen());
        h
    };
    let full = |h: &Harness, what: &str| {
        let v = h.page.visual_viewport();
        assert!(v.size.width >= v.layout_size.width - 0.1, "{what}: {v:?}");
    };
    let mut h = start();
    full(&h, "start");
    h.page.set_viewport(Viewport { width: 300.0, height: 400.0, device_pixel_ratio: 1.0 });
    h.settle();
    full(&h, "a small screen");
    h.page.set_viewport(Viewport { width: 900.0, height: 400.0, device_pixel_ratio: 1.0 });
    h.settle();
    full(&h, "a large screen");
    h.page.set_viewport(Viewport { width: 300.0, height: 400.0, device_pixel_ratio: 1.0 });
    js(&mut h, "$('m').content = 'width=1000, initial-scale=2'; 0");
    h.settle();
    full(&h, "a new tag");
    h.page.set_touch_points(0);
    h.settle();
    full(&h, "no touch screen");
    h.page.set_fullscreen(false);
    h.settle();
    check(&h, "the end");

    let mut h = start();
    h.page.load_html("<!doctype html><meta name=viewport content='width=800'><p>next</p>", "http://portal.test/2");
    h.settle();
    assert!(!h.page.is_fullscreen());
    let v = h.page.visual_viewport();
    assert_eq!((v.scale, v.offset.x), (v.min_scale, 0.0), "{v:?}");
}

/// The same actions at the same places of the page, with a zoom and without one: the scripts get the same events with the
/// same places, and the host gets its rectangles at the places on the screen.
#[test]
fn a_zoom_changes_no_event_of_a_script() {
    let run = |scale: f32, frame: bool| {
        let body = "<style>*{margin:0}input,select,textarea{display:block;margin-left:15px}</style><div id=fix style='position:fixed;top:0;left:100px;width:60px;height:20px'>fix</div>
            <p>some words here</p><input type=date id=d><select id=s><option>one<option>two<option>three</select><div id=drag draggable=true>drag me</div><div id=cap style='height:20px'>capture</div>
            <div id=drop style='height:20px'>drop</div><div style='overflow:auto;height:30px;width:100px' id=o><div id=st style='position:sticky;top:0;height:10px'></div><div style='height:100px'></div></div>
            <div id=an style='anchor-name:--a;width:30px;height:10px'></div><div id=by style='position:absolute;position-anchor:--a;left:anchor(right);top:anchor(top);width:40px;height:10px'>b</div><a href=/x download=y>link</a><div style='height:900px'></div>
            <script>var log = []; const top_ = top;
            for (const k of ['pointerdown', 'pointermove', 'pointerup', 'mousedown', 'mousemove', 'mouseup', 'click', 'contextmenu', 'dragstart', 'dragenter', 'dragover', 'dragleave', 'drop', 'dragend', 'touchstart', 'touchmove', 'touchend', 'wheel', 'change', 'selectionchange', 'gotpointercapture'])
              document.addEventListener(k, (e) => { const p = e.changedTouches?.[0] ?? e; log.push(`${k} ${e.target.id ?? ''} ${Math.round(p.clientX)},${Math.round(p.clientY)} ${e.deltaY | 0}`); });
            document.getElementById('cap').onpointerdown = (e) => e.target.setPointerCapture(e.pointerId);
            for (const k of ['dragover', 'drop']) document.getElementById('drop').addEventListener(k, (e) => e.preventDefault());</script>";
        let html = if frame { format!("<style>*{{margin:0}}</style><iframe style='border:0;width:390px;height:290px' srcdoc=\"{}\"></iframe><p style=height:900px></p>", format!("{PLAIN}{body}").replace('"', "&quot;")) } else { body.to_string() };
        let mut h = page(&html);
        // The visual viewport shows all of each control: the focus moves nothing.
        h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        h.settle();
        h.page.set_page_scale(scale, 13.0, 9.0);
        h.settle();
        let offset = h.page.visual_viewport().offset;
        // The events of the mouse have whole numbers: a small part of a pixel keeps a place away from the next one.
        let at = |x: f32, y: f32| ((x + 0.3 - offset.x) * scale, (y + 0.3 - offset.y) * scale);
        let mut places = Vec::new();
        let b = PointerButton::Primary;
        // A press, a capture, a drag of the page, a drag from outside, a select, a picker, a menu.
        for (from, to) in [((20.0, 10.0), (90.0, 12.0)), ((20.0, 90.0), (150.0, 30.0)), ((20.0, 70.0), (30.0, 110.0)), ((20.0, 30.0), (20.0, 30.0)), ((20.0, 50.0), (20.0, 50.0)), ((20.0, 90.0), (20.0, 90.0)), ((110.0, 5.0), (110.0, 5.0))] {
            let ((x, y), (u, v)) = (at(from.0, from.1), at(to.0, to.1));
            h.page.handle_event(InputEvent::PointerMove { x, y });
            h.page.handle_event(InputEvent::PointerDown { x, y, button: b });
            h.settle();
            for part in [0.5, 1.0] {
                h.page.handle_event(InputEvent::PointerMove { x: x + (u - x) * part, y: y + (v - y) * part });
                h.settle();
            }
            h.page.handle_event(InputEvent::PointerUp { x: u, y: v, button: b });
            h.settle();
            h.clock.advance(1000.0);
            h.key("Escape");
            assert_eq!(h.page.visual_viewport().offset, offset, "{from:?}");
        }
        let (x, y) = at(15.0, 108.0);
        let text = DragContent { data: vec![("text/plain".to_string(), "x".to_string())], files: Vec::new() };
        h.page.drag_over(x, y, &text);
        h.page.drop_content(x, y, text.clone());
        h.page.drag_over(x, y, &text);
        h.page.drag_leave();
        h.settle();
        for phase in [TouchPhase::Start, TouchPhase::End] {
            finger(&mut h, 1, x, y, phase);
        }
        h.clock.advance(1000.0);
        h.settle();
        hold(&mut h, at(30.0, 10.0).0, at(30.0, 10.0).1);
        finger(&mut h, 1, at(30.0, 10.0).0, at(30.0, 10.0).1, TouchPhase::End);
        h.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Secondary });
        h.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Secondary });
        let (x, y) = at(10.0, 130.0);
        h.page.handle_event(InputEvent::Wheel { x, y, dx: 0.0, dy: 7.0 * scale });
        h.settle();
        for e in h.page.take_events() {
            let (what, x, y, width) = match e {
                PageEvent::PickerRequested { rect, .. } => ("picker", rect.x, rect.y, rect.width),
                PageEvent::ContextMenu(m) => ("menu", m.x, m.y, 0.0),
                _ => continue,
            };
            places.push(format!("{what} {} {} {}", (x / scale + offset.x).round(), (y / scale + offset.y).round(), (width / scale).round()));
        }
        let read = "log.join('\\n') + ['d', 'fix', 'st', 'by', 'o'].map((i) => JSON.stringify(document.getElementById(i).getBoundingClientRect())).join('\\n')";
        let log = if frame { h.page.eval_in_frame(0, read) } else { h.page.eval(read) }.unwrap();
        assert!(places.len() >= 3 && log.contains("drop drop") && log.contains("gotpointercapture") && log.contains("contextmenu"), "{places:?} {log}");
        (places, log)
    };
    for frame in [false, true] {
        let (places, log) = run(1.0, frame);
        for scale in [1.1, 1.25, 1.5] {
            let (p, l) = run(scale, frame);
            assert_eq!(p, places, "scale {scale}, frame: {frame}");
            for (a, b) in l.lines().zip(log.lines()) {
                assert_eq!(a, b, "scale {scale}, frame: {frame}\n{l}");
            }
            assert_eq!(l.lines().count(), log.lines().count());
        }
    }
}

/// The place that the user pressed is on the screen. The focus of the press does not move the page away from it, also if
/// the element is larger than the screen.
#[test]
fn a_press_in_a_tall_element_does_not_move_the_page() {
    for tall in ["<iframe style='width:390px;height:2000px' srcdoc='<p style=height:1900px>text</p>'></iframe>", "<div tabindex=0 style='height:2000px'>text</div>", "<div contenteditable style='height:2000px'>text</div>"] {
        for (scale, touch) in [(1.0, false), (2.0, false), (1.0, true), (2.0, true)] {
            let mut h = page(&format!("{tall}<p style='height:900px'></p>"));
            h.page.scroll_to(0.0, 700.0);
            h.page.set_page_scale(scale, 200.0, 100.0);
            h.settle();
            let place = |h: &Harness| (h.page.scroll_offset(), h.page.visual_viewport().offset);
            let before = place(&h);
            if touch {
                finger(&mut h, 1, 150.0, 150.0, TouchPhase::Start);
                finger(&mut h, 1, 150.0, 150.0, TouchPhase::End);
                h.clock.advance(400.0);
            } else {
                h.page.handle_event(InputEvent::PointerDown { x: 150.0, y: 150.0, button: PointerButton::Primary });
                h.page.handle_event(InputEvent::PointerUp { x: 150.0, y: 150.0, button: PointerButton::Primary });
            }
            h.settle();
            assert_ne!(js(&mut h, "document.activeElement.localName"), "body", "{tall}");
            if tall.contains("contenteditable") {
                // The page shows the caret, which is at the end of the text.
                continue;
            }
            assert_eq!(place(&h), before, "{tall} {scale} {touch}");
        }
    }
}

/// A selection that a late listener of a `pump` makes shows: the page asks the host for one more `pump`.
#[test]
fn a_selection_in_a_late_listener_shows() {
    for code in [
        "addEventListener('load', () => getSelection().selectAllChildren(document.querySelector('p')))",
        "new ResizeObserver(() => getSelection().selectAllChildren(document.querySelector('p'))).observe(document.querySelector('p'))",
        "requestAnimationFrame(() => getSelection().selectAllChildren(document.querySelector('p')))",
        "const i = new Image(); i.onerror = () => getSelection().selectAllChildren(document.querySelector('p')); i.src = 'x:'",
    ] {
        let mut h = common::empty();
        h.page.load_html(&format!("<!doctype html><p>text</p><script>{code}</script>"), "http://a.test/");
        for _ in 0..20 {
            let now = gloria::host::Clock::now(&h.clock);
            if h.page.pump().next_timer.is_none_or(|t| t > now) {
                break;
            }
        }
        let marked = format!("{:?}", h.page.display_list()).contains("r: 179, g: 212, b: 252");
        assert!(marked, "{code}");
    }
}
