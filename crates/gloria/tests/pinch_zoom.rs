//! The visual viewport with a scale: the pinch of two fingers, the scale that the host sets, and the coordinates that
//! go through it (docs/browser-design.md, section 7, "The visual viewport").

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::geom::{Point, Rect};
use gloria::host::ScriptedResponse;
use gloria::input::PickerKind;
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, PointerButton, TouchPhase};
use gloria::paint::DisplayItem;

/// A page of 400 by 300 pixels on a device with a touch screen. The document is 1200 by 2000 pixels.
fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.page.load_html(
        &format!("<!doctype html>{PLAIN}<script>var log = []; const $ = (id) => document.getElementById(id);</script><style>#big{{position:absolute;left:0;top:0;width:1200px;height:2000px}}</style><div id=big></div>{html}"),
        &format!("{ORIGIN}/"),
    );
    h.settle();
    h
}

fn send(h: &mut Harness, id: u32, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id, x, y, phase });
    h.settle();
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
/// Two fingers with the middle at a point: their distance goes from 100 to 200 pixels in more than one step.
fn pinch(h: &mut Harness, x: f32, y: f32) {
    send(h, 1, x - 50.0, y, TouchPhase::Start);
    send(h, 2, x + 50.0, y, TouchPhase::Start);
    for d in [70.0, 100.0] {
        send(h, 1, x - d, y, TouchPhase::Move);
        send(h, 2, x + d, y, TouchPhase::Move);
    }
    send(h, 1, x - 100.0, y, TouchPhase::End);
    send(h, 2, x + 100.0, y, TouchPhase::End);
}
fn view(h: &Harness) -> (f32, f32, f32) {
    let v = h.page.visual_viewport();
    (v.scale, v.offset.x, v.offset.y)
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}
const READ: &str = "[visualViewport.scale, visualViewport.offsetLeft, visualViewport.offsetTop, visualViewport.pageLeft, visualViewport.pageTop, visualViewport.width, visualViewport.height].join(' ')";

/// The search scrolls the visual viewport: a match in the layout viewport can be out of the screen.
#[test]
fn a_match_of_the_search_shows_with_a_zoom() {
    let mut h = page("<p style='position:absolute;left:330px;top:250px;margin:0'>needle</p>");
    h.page.set_page_scale(4.0, 0.0, 0.0);
    h.settle();
    assert_eq!(h.page.find("needle", Default::default()).active, Some(1));
    h.settle();
    let v = h.page.visual_viewport();
    assert!(v.scale == 4.0 && v.offset.x <= 330.0 && v.offset.x + v.size.width > 340.0, "{v:?}");
    assert!(v.offset.y <= 250.0 && v.offset.y + v.size.height >= 260.0, "{v:?}");
}

/// An element on the full screen fills the layout viewport. The zoom of the user comes back after it.
#[test]
fn the_full_screen_has_no_zoom() {
    let mut h = page("<div id=a>text</div>");
    h.page.set_fullscreen_supported(true);
    h.page.set_page_scale(2.0, 100.0, 60.0);
    h.settle();
    h.key("a");
    js(&mut h, "$('a').requestFullscreen().catch((e) => log.push(e.name)); 0");
    h.settle();
    assert_eq!(view(&h), (2.0, 50.0, 30.0), "no answer yet");
    h.page.set_fullscreen(true);
    h.settle();
    assert!(h.page.is_fullscreen(), "{}", js(&mut h, "log.join()"));
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
    h.page.set_fullscreen(false);
    h.settle();
    assert_eq!(view(&h), (2.0, 50.0, 30.0));
}

#[test]
fn the_host_sets_the_scale_and_the_layout_stays() {
    let mut h = page("<div id=a style='position:absolute;left:100px;top:50px;width:40px;height:20px'></div>");
    let before = h.page.dump_layout();
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
    assert!(!h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::PushTransform { .. })), "no transform without a zoom");
    h.page.set_page_scale(2.0, 100.0, 60.0);
    h.settle();
    // The point below (100, 60) stays there.
    assert_eq!(view(&h), (2.0, 50.0, 30.0));
    assert_eq!(h.page.visual_viewport().size.width, 200.0);
    assert_eq!(h.page.dump_layout(), before);
    assert_eq!(js(&mut h, READ), "2 50 30 50 30 200 150");
    assert_eq!(js(&mut h, "[innerWidth, innerHeight, scrollX, scrollY, devicePixelRatio, matchMedia('(width: 400px)').matches, $('a').getBoundingClientRect().x].join(' ')"), "400 300 0 0 1 true 100");
    // The list is one transform around the items.
    let items = &h.page.display_list().items;
    assert_eq!(items.first(), Some(&DisplayItem::PushTransform { matrix: [2.0, 0.0, 0.0, 2.0, -100.0, -60.0] }));
    assert_eq!(items.last(), Some(&DisplayItem::PopTransform));
    // The limits of the page: 1 (the layout viewport fills the screen) and 5.
    h.page.set_page_scale(0.2, 0.0, 0.0);
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
    h.page.set_page_scale(50.0, 0.0, 0.0);
    assert_eq!(view(&h).0, 5.0);
    h.page.set_page_scale(f32::NAN, 0.0, 0.0);
    h.page.set_page_scale(2.0, f32::NAN, f32::INFINITY);
    assert!(view(&h).1.is_finite() && view(&h).2.is_finite());
    h.settle();
}

#[test]
fn two_fingers_zoom_around_their_middle() {
    let mut h = page("<script>for (const k of ['pointerdown', 'pointercancel', 'pointerup', 'touchcancel', 'touchend', 'click']) addEventListener(k, (e) => log.push(k));</script>");
    pinch(&mut h, 200.0, 100.0);
    let (scale, x, y) = view(&h);
    // The part before the gesture starts does not count: the fingers move more than 10 pixels first.
    assert!(scale > 1.3 && scale <= 2.0, "{scale}");
    // The point below the middle stays. The middle was at 190 when the first finger left its slop.
    assert!(near(x + 200.0 / scale, 190.0) && near(y + 100.0 / scale, 100.0), "{x} {y}");
    // The page takes the fingers: the document gets no end and no click.
    assert_eq!(js(&mut h, "log.join(' ')"), "pointerdown pointerdown pointercancel touchcancel pointercancel touchcancel");
}

#[test]
fn a_pinch_stops_at_the_limits_and_goes_back() {
    let mut h = page("");
    h.page.set_page_scale(3.0, 200.0, 100.0);
    send(&mut h, 1, 100.0, 100.0, TouchPhase::Start);
    send(&mut h, 2, 300.0, 100.0, TouchPhase::Start);
    for x in [120.0, 180.0, 195.0] {
        send(&mut h, 1, x, 100.0, TouchPhase::Move);
    }
    for x in [250.0, 205.0] {
        send(&mut h, 2, x, 100.0, TouchPhase::Move);
    }
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
    send(&mut h, 1, 195.0, 100.0, TouchPhase::End);
    send(&mut h, 2, 205.0, 100.0, TouchPhase::End);
    // Two fingers at the same point do nothing that is not finite.
    send(&mut h, 1, 100.0, 100.0, TouchPhase::Start);
    send(&mut h, 2, 130.0, 100.0, TouchPhase::Start);
    send(&mut h, 1, 130.0, 100.0, TouchPhase::Move);
    send(&mut h, 1, 100.0, 100.0, TouchPhase::Move);
    assert!(view(&h).0.is_finite());
}

#[test]
fn a_scroll_moves_the_visual_viewport_first_and_then_the_layout_viewport() {
    let mut h = page("<div id=f style='position:fixed;left:0;top:0;width:400px;height:20px'></div><script>for (const [n, t] of [['window', window], ['visual', visualViewport]]) for (const k of ['resize', 'scroll']) t.addEventListener(k, () => log.push(n + ' ' + k));</script>");
    h.page.set_page_scale(2.0, 0.0, 0.0);
    h.settle();
    assert_eq!(js(&mut h, "log.splice(0).join()"), "visual resize");
    // The visual viewport has room for 150 pixels. A wheel distance is in pixels of the screen.
    h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 200.0 });
    h.settle();
    assert_eq!((view(&h), h.page.scroll_offset()), ((2.0, 0.0, 100.0), Point::new(0.0, 0.0)));
    assert_eq!(js(&mut h, "log.splice(0).join()"), "visual scroll");
    h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 200.0 });
    h.settle();
    assert_eq!((view(&h), h.page.scroll_offset()), ((2.0, 0.0, 150.0), Point::new(0.0, 50.0)));
    assert_eq!(js(&mut h, READ), "2 0 150 0 200 200 150");
    // A fixed box is at its place in the layout viewport.
    assert_eq!(js(&mut h, "$('f').getBoundingClientRect().top"), "0");
    // The way back: the visual viewport is first again.
    h.page.scroll_by(0.0, -340.0);
    h.settle();
    assert_eq!((view(&h), h.page.scroll_offset()), ((2.0, 0.0, 0.0), Point::new(0.0, 30.0)));
    // A scroll of a script moves the layout viewport only.
    h.page.scroll_by(0.0, 60.0);
    js(&mut h, "scrollTo(0, 500)");
    assert_eq!((view(&h), h.page.scroll_offset()), ((2.0, 0.0, 30.0), Point::new(0.0, 500.0)));
}

#[test]
fn one_finger_moves_a_page_with_a_zoom_on_both_axes() {
    let mut h = page("");
    h.page.set_page_scale(2.0, 0.0, 0.0);
    send(&mut h, 1, 300.0, 200.0, TouchPhase::Start);
    send(&mut h, 1, 280.0, 160.0, TouchPhase::Move);
    let before = view(&h);
    send(&mut h, 1, 240.0, 130.0, TouchPhase::Move);
    let after = view(&h);
    assert!(near(after.1 - before.1, 20.0) && near(after.2 - before.2, 15.0), "{before:?} {after:?}");
    send(&mut h, 1, 240.0, 130.0, TouchPhase::End);
}

#[test]
fn the_places_of_the_host_go_through_the_zoom() {
    let mut h = page("<input id=i style='position:absolute;left:100px;top:100px;width:60px;height:20px;border:0;padding:0'><button id=b style='position:absolute;left:200px;top:100px;width:20px;height:20px' onclick='log.push([event.clientX, event.clientY, event.pageX])'></button><input type=date id=d style='position:absolute;left:100px;top:140px;width:60px;height:20px;border:0;padding:0'>");
    h.page.set_page_scale(2.0, 160.0, 160.0);
    h.settle();
    assert_eq!(view(&h), (2.0, 80.0, 80.0));
    let i = h.id("i");
    assert_eq!(h.page.hit_test(50.0, 50.0), Some(i));
    assert_eq!(h.page.cursor_at(50.0, 50.0), gloria::style::Cursor::Text);
    h.click(250.0, 50.0);
    assert_eq!(js(&mut h, "log.join(' ')"), "205,105,205");
    h.click(50.0, 50.0);
    let state = h.page.text_input_state().expect("the control has the focus").clone();
    assert_eq!(state.rect, Rect::new(40.0, 40.0, 120.0, 40.0));
    assert!(state.caret.height > 20.0 && state.caret.x < 160.0, "{:?}", state.caret);
    h.page.take_events();
    h.click(50.0, 130.0);
    let rect = h.page.take_events().into_iter().find_map(|e| match e {
        PageEvent::PickerRequested { kind: PickerKind::Date, rect, .. } => Some(rect),
        _ => None,
    });
    assert_eq!(rect, Some(Rect::new(40.0, 120.0, 120.0, 40.0)));
}

#[test]
fn the_focus_comes_into_the_visual_viewport() {
    let mut h = page("<input id=i style='position:absolute;left:300px;top:260px;width:60px;height:20px'>");
    h.page.set_page_scale(2.0, 0.0, 0.0);
    h.settle();
    js(&mut h, "$('i').focus(); $('i').scrollIntoView({block: 'nearest', inline: 'nearest'})");
    h.settle();
    let v = h.page.visual_viewport();
    let r = h.rect("i");
    assert!(v.offset.x <= r.x && r.right() <= v.offset.x + v.size.width, "{v:?} {r:?}");
    assert!(v.offset.y <= r.y && r.bottom() <= v.offset.y + v.size.height, "{v:?} {r:?}");
}

#[test]
fn the_scroll_bars_of_the_page_show_the_visual_viewport() {
    let mut h = page("");
    let bars = |h: &Harness| -> Vec<Rect> {
        h.page.display_list().items.iter().filter_map(|i| match i { DisplayItem::Rect { rect, color, .. } if color.a == 170 => Some(*rect), _ => None }).collect()
    };
    let normal = bars(&h);
    h.page.set_page_scale(2.0, 400.0, 300.0);
    h.settle();
    let zoomed = bars(&h);
    assert_eq!((normal.len(), zoomed.len()), (2, 2));
    let screen = |r: &Rect| Rect::new((r.x - 200.0) * 2.0, (r.y - 150.0) * 2.0, r.width * 2.0, r.height * 2.0);
    let (a, b) = (normal[0], screen(&zoomed[0]));
    // The bar has the same place and the same thickness on the screen.
    assert!(near(a.x, b.x) && near(a.width, b.width), "{a:?} {b:?}");
    assert!(b.height < a.height && b.y > a.y, "{a:?} {b:?}");
    // The user drags it.
    h.page.handle_event(InputEvent::PointerDown { x: b.x + 2.0, y: b.y + 5.0, button: PointerButton::Primary });
    h.page.handle_event(InputEvent::PointerMove { x: b.x + 2.0, y: 299.0 });
    h.page.handle_event(InputEvent::PointerUp { x: b.x + 2.0, y: 299.0, button: PointerButton::Primary });
    h.settle();
    assert!(near(h.page.scroll_offset().y, 1700.0), "{:?}", h.page.scroll_offset());
}

#[test]
fn touch_action_and_a_listener_stop_the_pinch() {
    for (style, zooms) in [("none", false), ("pan-x pan-y", false), ("pan-y", false), ("manipulation", true), ("pinch-zoom", true), ("auto", true)] {
        let mut h = page(&format!("<div style='position:absolute;width:400px;height:300px;touch-action:{style}'><div style='overflow:auto;height:300px'></div></div>"));
        pinch(&mut h, 200.0, 100.0);
        assert_eq!(view(&h).0 > 1.0, zooms, "{style}");
    }
    let mut h = page("<script>document.addEventListener('touchstart', (e) => { if (e.touches.length === 2) e.preventDefault(); }, { passive: false });</script>");
    pinch(&mut h, 200.0, 100.0);
    assert_eq!(view(&h).0, 1.0);
    let mut h = page("<script>document.addEventListener('touchmove', (e) => e.preventDefault(), { passive: false });</script>");
    pinch(&mut h, 200.0, 100.0);
    assert_eq!(view(&h).0, 1.0);
}

#[test]
fn the_fingers_after_a_pinch() {
    let mut h = page("<script>addEventListener('click', () => log.push('click'))</script>");
    send(&mut h, 1, 150.0, 100.0, TouchPhase::Start);
    send(&mut h, 2, 250.0, 100.0, TouchPhase::Start);
    send(&mut h, 2, 350.0, 100.0, TouchPhase::Move);
    send(&mut h, 2, 390.0, 100.0, TouchPhase::Move);
    send(&mut h, 1, 150.0, 100.0, TouchPhase::End);
    // The finger that stays moves the page.
    let before = view(&h);
    send(&mut h, 2, 370.0, 80.0, TouchPhase::Move);
    let after = view(&h);
    assert!(after.1 > before.1 && after.2 > before.2, "{before:?} {after:?}");
    send(&mut h, 2, 370.0, 80.0, TouchPhase::End);
    // The next tap is a tap.
    send(&mut h, 3, 100.0, 100.0, TouchPhase::Start);
    send(&mut h, 3, 100.0, 100.0, TouchPhase::End);
    assert_eq!(js(&mut h, "log.join(' ')"), "click");
}

#[test]
fn a_scroll_of_one_finger_becomes_a_pinch_with_the_second_finger() {
    let mut h = page("");
    send(&mut h, 1, 150.0, 200.0, TouchPhase::Start);
    send(&mut h, 1, 150.0, 150.0, TouchPhase::Move);
    assert!(h.page.touch_scrolls());
    let scroll = h.page.scroll_offset().y;
    assert!(scroll > 0.0);
    send(&mut h, 2, 250.0, 150.0, TouchPhase::Start);
    send(&mut h, 2, 350.0, 150.0, TouchPhase::Move);
    assert_eq!(view(&h).0, 2.0);
    send(&mut h, 1, 150.0, 150.0, TouchPhase::Cancel);
    send(&mut h, 2, 350.0, 150.0, TouchPhase::Cancel);
}

#[test]
fn a_new_document_has_no_zoom() {
    let mut h = page("");
    h.page.set_page_scale(3.0, 100.0, 100.0);
    h.page.load_html("<!doctype html><p>x", &format!("{ORIGIN}/2"));
    h.settle();
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
}

#[test]
fn a_frame_of_another_origin_does_not_see_the_zoom() {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<iframe src=http://other.test/ style='position:absolute;left:100px;top:100px;width:200px;height:100px;border:0'></iframe>")));
    h.net.respond("GET", "http://other.test/", ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<button id=b style='position:absolute;left:10px;top:20px;width:30px;height:20px'></button><script>var log = []; for (const k of ['touchstart', 'click']) addEventListener(k, (e) => {{ const p = e.touches ? e.touches[0] : e; log.push(k + ' ' + p.clientX + ' ' + p.clientY); }});</script>")));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..6 {
        h.settle();
    }
    h.page.set_page_scale(2.0, 200.0, 200.0);
    h.settle();
    // The point (20, 60) of the screen is (110, 130) of the page and (10, 30) of the frame.
    send(&mut h, 1, 20.0, 60.0, TouchPhase::Start);
    send(&mut h, 1, 20.0, 60.0, TouchPhase::End);
    let read = "log.join() + ' ' + [visualViewport.scale, visualViewport.offsetLeft, visualViewport.width].join()";
    assert_eq!(h.page.eval_in_frame(0, read).unwrap(), "touchstart 10 30,click 10 30 1,0,200");
    // Two fingers in the frame zoom the page. `touch-action` of the elements around the frame counts.
    h.page.set_page_scale(1.0, 0.0, 0.0);
    pinch(&mut h, 200.0, 150.0);
    assert!(view(&h).0 > 1.0);
    h.page.set_page_scale(1.0, 0.0, 0.0);
    js(&mut h, "document.body.style.touchAction = 'none'; document.body.style.height = '300px'");
    h.settle();
    pinch(&mut h, 200.0, 150.0);
    assert_eq!(view(&h).0, 1.0);
}

#[test]
fn the_list_of_a_select_is_in_the_visual_viewport() {
    let mut h = page("<select id=s style='position:absolute;left:220px;top:240px;width:60px'><option>one<option>two<option>three</select>");
    h.page.set_page_scale(2.0, 400.0, 300.0);
    h.settle();
    let r = h.rect("s");
    h.click((r.x - 200.0) * 2.0 + 10.0, (r.y - 150.0) * 2.0 + 10.0);
    let clip = h.page.display_list().items.iter().rev().find_map(|i| match i { DisplayItem::Border { rect, .. } => Some(*rect), _ => None }).expect("the list shows");
    assert!(clip.x >= 200.0 && clip.y >= 150.0 && clip.right() <= 400.0 && clip.bottom() <= 300.0, "{clip:?}");
}

#[test]
fn the_keyboard_of_the_host_covers_the_visual_viewport() {
    let mut h = page("<input id=i style='position:absolute;left:10px;top:250px;width:60px;height:20px'><script>for (const [n, t] of [['window', window], ['visual', visualViewport]]) t.addEventListener('resize', () => log.push(n));</script>");
    js(&mut h, "$('i').focus()");
    h.settle();
    h.page.set_keyboard_height(150.0);
    h.settle();
    assert_eq!(js(&mut h, "[innerHeight, visualViewport.height, log].join(' ')"), "300 150 visual");
    // The control with the focus shows above the keyboard.
    let v = h.page.visual_viewport();
    assert!(v.offset.y + h.page.scroll_offset().y > 100.0, "{v:?}");
    h.page.set_keyboard_height(0.0);
    h.settle();
    assert_eq!(view(&h), (1.0, 0.0, 0.0));
}

#[test]
fn two_fingers_zoom_only_on_a_touch_screen() {
    let mut h = page("");
    h.page.set_touch_points(0);
    h.settle();
    pinch(&mut h, 200.0, 150.0);
    assert_eq!(view(&h).0, 1.0);
    h.page.set_page_scale(2.0, 200.0, 150.0);
    h.settle();
    assert_eq!(view(&h), (2.0, 100.0, 75.0), "the host zooms");
    pinch(&mut h, 200.0, 150.0);
    assert_eq!(view(&h).0, 2.0);
    h.page.set_page_scale(1.0, 0.0, 0.0);
    h.page.set_touch_points(2);
    h.settle();
    pinch(&mut h, 200.0, 150.0);
    assert!(view(&h).0 > 1.5, "{:?}", view(&h));
}
