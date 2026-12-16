//! The double tap and `dblclick` (docs/browser-design.md, section 7, "Touch", "The double tap").

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::page::{InputEvent, PointerButton, TouchPhase};

const LOG: &str = "<script>var log = []; const log_it = (e) => log.push(e.type + ',' + e.detail);
    for (const k of ['mousedown', 'mouseup', 'click', 'dblclick']) document.addEventListener(k, log_it);
    document.addEventListener('touchend', () => log.push('touchend'));</script>";

fn page(tag: &str, html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.page.load_html(&format!("<!doctype html><meta name=viewport content='{tag}'>{PLAIN}{LOG}{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
fn log(h: &mut Harness) -> String {
    js(h, "log.splice(0).join(' ')")
}
fn send(h: &mut Harness, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id: 1, x, y, phase });
    h.settle();
}
fn tap(h: &mut Harness, x: f32, y: f32) {
    send(h, x, y, TouchPhase::Start);
    send(h, x, y, TouchPhase::End);
}
fn wait(h: &mut Harness, ms: f64) {
    h.clock.advance(ms);
    h.settle();
}
fn view(h: &Harness) -> (f32, f32, f32) {
    let v = h.page.visual_viewport();
    (v.scale, v.offset.x, v.offset.y)
}

/// A layout viewport of 800 by 600 pixels on a screen of 400 by 300: the scale at the start is 0.5.
const WIDE: &str = "width=800";
const COLUMN: &str = "<div id=a style='position:absolute;left:100px;top:200px;width:390px;height:100px'>text <b>bold</b></div>";

#[test]
fn a_double_tap_zooms_to_the_block_and_back() {
    let mut h = page(WIDE, COLUMN);
    assert_eq!(view(&h), (0.5, 0.0, 0.0));
    tap(&mut h, 100.0, 120.0);
    assert_eq!(log(&mut h), "touchend", "the page waits for the second tap");
    wait(&mut h, 100.0);
    tap(&mut h, 110.0, 125.0);
    let (scale, x, y) = view(&h);
    // The block and its margins fill the screen: the margin is 5 pixels of the screen.
    assert!((scale - 400.0 / (390.0 + 2.0 * 5.0 * 390.0 / 400.0)).abs() < 0.01, "{scale}");
    assert!((x - 95.1).abs() < 0.5, "{x}");
    // A low block is in the middle of the screen.
    assert!((y + 300.0 / scale / 2.0 - 250.0).abs() < 1.0, "{y}");
    wait(&mut h, 1000.0);
    assert_eq!(log(&mut h), "touchend", "a double tap gives no click");
    // The second double tap goes back.
    tap(&mut h, 200.0, 150.0);
    wait(&mut h, 100.0);
    tap(&mut h, 200.0, 150.0);
    assert_eq!(view(&h), (0.5, 0.0, 0.0));
}

#[test]
fn a_narrow_block_gets_the_scale_1_and_a_wide_one_a_little_more() {
    let mut h = page(WIDE, "<div style='position:absolute;left:100px;top:100px;width:50px;height:50px'>a</div>");
    tap(&mut h, 60.0, 60.0);
    tap(&mut h, 60.0, 60.0);
    assert_eq!(view(&h).0, 1.0);
    let mut h = page(WIDE, "<div style='height:600px'>a</div>");
    tap(&mut h, 60.0, 60.0);
    tap(&mut h, 60.0, 60.0);
    assert!((view(&h).0 - 0.6).abs() < 0.001, "1.2 times the smallest scale: {:?}", view(&h));
}

#[test]
fn one_tap_gives_its_click_after_the_time_of_a_double_tap() {
    let mut h = page(WIDE, COLUMN);
    tap(&mut h, 100.0, 120.0);
    let next = h.page.pump().next_timer.expect("the page wants a call");
    assert!(next <= 301.0, "{next}");
    wait(&mut h, 299.0);
    assert_eq!(log(&mut h), "touchend");
    wait(&mut h, 2.0);
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1 click,1");
    // A tap at another place gives the first one its click at once.
    tap(&mut h, 20.0, 20.0);
    tap(&mut h, 350.0, 250.0);
    assert_eq!(log(&mut h), "touchend mousedown,1 mouseup,1 click,1 touchend");
    wait(&mut h, 400.0);
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1 click,1");
    // The second finger is a drag: the first tap keeps its click.
    tap(&mut h, 100.0, 120.0);
    send(&mut h, 100.0, 120.0, TouchPhase::Start);
    send(&mut h, 100.0, 160.0, TouchPhase::Move);
    send(&mut h, 100.0, 160.0, TouchPhase::End);
    wait(&mut h, 400.0);
    assert!(log(&mut h).contains("click,1"));
    assert_eq!(view(&h).0, 0.5);
}

#[test]
fn a_page_for_phones_has_no_double_tap_zoom_and_no_delay() {
    for (tag, html) in [
        ("width=device-width", COLUMN.to_string()),
        ("", COLUMN.to_string()),
        ("width=800, user-scalable=no", COLUMN.to_string()),
        (WIDE, format!("<div style='touch-action:manipulation'>{COLUMN}</div>")),
        (WIDE, format!("<style>html{{touch-action:none}}</style>{COLUMN}")),
    ] {
        let mut h = page(tag, &html);
        let before = view(&h);
        tap(&mut h, 100.0, 120.0);
        assert_eq!(log(&mut h), "touchend mousedown,1 mouseup,1 click,1", "{tag}");
        wait(&mut h, 100.0);
        tap(&mut h, 102.0, 121.0);
        assert_eq!(log(&mut h), "touchend mousedown,2 mouseup,2 click,2 dblclick,2", "{tag}");
        assert_eq!(js(&mut h, "String(getSelection())"), "", "a double tap selects no word");
        assert_eq!(view(&h), before);
    }
}

#[test]
fn a_canceled_touch_is_not_a_part_of_a_double_tap() {
    let mut h = page(WIDE, &format!("{COLUMN}<script>document.addEventListener('touchend', (e) => e.preventDefault())</script>"));
    tap(&mut h, 100.0, 120.0);
    tap(&mut h, 100.0, 120.0);
    wait(&mut h, 400.0);
    assert_eq!(log(&mut h), "touchend touchend");
    assert_eq!(view(&h).0, 0.5);
}

#[test]
fn a_tap_that_waits_does_not_go_to_another_document() {
    let mut h = page(WIDE, "<iframe id=f srcdoc='<body onclick=\"parent.log.push(1)\">' style='border:0;width:400px;height:400px'></iframe>");
    tap(&mut h, 60.0, 60.0);
    js(&mut h, "log = []; document.getElementById('f').srcdoc = '<body onclick=\"parent.log.push(2)\" onmousedown=\"parent.log.push(3)\">'");
    h.settle();
    wait(&mut h, 400.0);
    assert_eq!(log(&mut h), "");
    // The frame goes away.
    tap(&mut h, 60.0, 60.0);
    js(&mut h, "document.getElementById('f').remove()");
    wait(&mut h, 400.0);
    assert_eq!(log(&mut h), "");
}

#[test]
fn two_fast_clicks_give_dblclick() {
    let mut h = page("", "<p id=p style='margin:0'>hello world</p><p id=q>other</p>");
    h.click(70.0, 10.0);
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1 click,1");
    h.click(70.0, 10.0);
    assert_eq!(log(&mut h), "mousedown,2 mouseup,2 click,2 dblclick,2");
    h.click(70.0, 10.0);
    h.click(70.0, 10.0);
    assert_eq!(log(&mut h), "mousedown,3 mouseup,3 click,3 mousedown,4 mouseup,4 click,4");
    wait(&mut h, 600.0);
    h.click(70.0, 10.0);
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1 click,1");
    js(&mut h, "var e; document.addEventListener('dblclick', (x) => { e = [x.constructor.name, x.isTrusted, x.bubbles, x.cancelable, x.composed, x.clientX, x.button, x.target.id].join(); })");
    h.click(70.0, 10.0);
    assert_eq!(js(&mut h, "e"), "MouseEvent,true,true,true,true,70,0,p");
    // A canceled `mousedown` counts too, and a listener that removes the target ends the events.
    wait(&mut h, 600.0);
    js(&mut h, "log = []; document.addEventListener('mousedown', (e) => e.preventDefault()); p.addEventListener('click', (e) => { if (e.detail === 2) p.remove(); })");
    h.click(70.0, 10.0);
    h.click(70.0, 10.0);
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1 click,1 mousedown,2 mouseup,2 click,2");
    // The secondary button has one press.
    let button = PointerButton::Secondary;
    h.page.handle_event(InputEvent::PointerDown { x: 5.0, y: 5.0, button });
    h.page.handle_event(InputEvent::PointerUp { x: 5.0, y: 5.0, button });
    assert_eq!(log(&mut h), "mousedown,1 mouseup,1");
}
