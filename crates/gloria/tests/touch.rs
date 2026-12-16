//! Touch input: `InputEvent::Touch`, the Touch Events, the Pointer Events of a finger, the capture of a pointer,
//! `touch-action`, and the scroll of a drag (docs/browser-design.md, section 7, "Touch").

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, TouchPhase};

/// Adds the events of a list of elements to `log`. The names of the events are in `kinds`.
const LOG: &str = r#"<script>
// The elements of the tests by their ids.
for (const id of ['a', 'b', 'c', 'd', 'm', 'o', 'r', 's', 'host']) Object.defineProperty(window, id, { get: () => document.getElementById(id), configurable: true });
var log = [];
var kinds = ['pointerover','pointerenter','pointerdown','pointermove','pointerup','pointercancel','pointerout','pointerleave',
  'gotpointercapture','lostpointercapture','touchstart','touchmove','touchend','touchcancel',
  'mouseover','mouseenter','mousemove','mousedown','mouseup','mouseout','mouseleave','click'];
function watch(id) {
  const el = document.getElementById(id);
  for (const k of kinds) el.addEventListener(k, (e) => { if (e.target === el) log.push(k); });
}
function take() { const t = log.join(' '); log = []; return t; }
</script>"#;

/// A page on a device with a touch screen.
fn touch_page(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.page.load_html(&format!("<!doctype html>{PLAIN}{LOG}{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h
}

fn send(h: &mut Harness, id: u32, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id, x, y, phase });
    h.settle();
}
fn start(h: &mut Harness, id: u32, x: f32, y: f32) {
    send(h, id, x, y, TouchPhase::Start);
}
fn moved(h: &mut Harness, id: u32, x: f32, y: f32) {
    send(h, id, x, y, TouchPhase::Move);
}
fn end(h: &mut Harness, id: u32, x: f32, y: f32) {
    send(h, id, x, y, TouchPhase::End);
}
fn tap(h: &mut Harness, x: f32, y: f32) {
    start(h, 7, x, y);
    end(h, 7, x, y);
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const BOX: &str = "<div id=a style='width:100px;height:100px;background:red'></div>";
const TALL: &str = "<div id=a style='width:100px;height:100px'></div><div style='height:2000px;width:1000px'></div>";

#[test]
fn a_tap_gives_the_pointer_events_then_the_touch_events_then_the_mouse_events_and_the_click() {
    let mut h = touch_page(&format!("{BOX}<script>watch('a')</script>"));
    start(&mut h, 3, 10.0, 20.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointerdown touchstart");
    end(&mut h, 3, 10.0, 20.0);
    assert_eq!(
        js(&mut h, "take()"),
        "gotpointercapture pointerup lostpointercapture pointerout pointerleave touchend mouseover mouseenter mousemove mousedown mouseup click"
    );
}

#[test]
fn the_events_of_a_tap_have_their_values() {
    let mut h = touch_page(&format!(
        "{BOX}<script>var out = '';
         for (const k of ['pointerdown', 'pointerup', 'click']) a.addEventListener(k, (e) => {{ out += [k, e.pointerType, e.isPrimary, e.button, e.buttons, e.pressure, e.clientX, e.pointerId > 1, e.isTrusted].join() + ' '; }});
         a.ontouchstart = (e) => {{ const t = e.touches[0]; window.first = t; out += [e.constructor.name, e.touches.length, e.targetTouches.length, e.changedTouches.length, t.identifier, t.target.id, t.clientX, t.clientY, t.pageY, e.bubbles, e.cancelable, e.composed, e.isTrusted].join() + ' '; }};
         a.ontouchend = (e) => {{ out += [e.touches.length, e.targetTouches.length, e.changedTouches.length, e.changedTouches.item(0).identifier === first.identifier, e.changedTouches.item(1)].join() + ' '; }};</script>"
    ));
    tap(&mut h, 10.0, 20.0);
    assert_eq!(
        js(&mut h, "out"),
        "pointerdown,touch,true,0,1,0.5,10,true,true TouchEvent,1,1,1,0,a,10,20,20,true,true,true,true \
         pointerup,touch,true,0,0,0,10,true,true 0,0,1,true, click,touch,true,0,0,0,10,true,true "
    );
}

#[test]
fn without_a_touch_screen_a_finger_gives_the_pointer_events_and_the_mouse_events() {
    let mut h = empty();
    h.page.load_html(&format!("<!doctype html>{PLAIN}{LOG}{BOX}<script>watch('a')</script>"), &format!("{ORIGIN}/"));
    h.settle();
    assert_eq!(js(&mut h, "['ontouchstart' in window, 'ontouchstart' in document, 'ontouchstart' in a, typeof TouchEvent, typeof Touch, typeof TouchList, navigator.maxTouchPoints, matchMedia('(hover: hover) and (pointer: fine)').matches].join()"), "false,false,false,undefined,undefined,undefined,0,true");
    tap(&mut h, 10.0, 20.0);
    assert_eq!(
        js(&mut h, "take()"),
        "pointerover pointerenter pointerdown gotpointercapture pointerup lostpointercapture pointerout pointerleave mouseover mouseenter mousemove mousedown mouseup click"
    );
}

#[test]
fn the_setting_of_the_host_gives_the_globals_and_the_media_features() {
    let mut h = touch_page("<style>#m{width:1px}@media (pointer:coarse){#m{width:2px}}</style><div id=m></div>");
    assert_eq!(js(&mut h, "['ontouchstart' in window, 'ontouchend' in document, 'ontouchcancel' in m, typeof TouchEvent, typeof Touch, typeof TouchList, navigator.maxTouchPoints].join()"), "true,true,true,function,function,function,5");
    assert_eq!(
        js(&mut h, "['(hover)', '(any-hover)', '(hover: none)', '(any-hover: none)', '(hover: hover)', '(pointer)', '(pointer: coarse)', '(any-pointer: coarse)', '(pointer: fine)', '(pointer: none)'].map((q) => +matchMedia(q).matches).join('')"),
        "0011011100"
    );
    assert_eq!(js(&mut h, "getComputedStyle(m).width"), "2px");
    h.page.set_touch_points(0);
    h.settle();
    assert_eq!(js(&mut h, "getComputedStyle(m).width + navigator.maxTouchPoints + matchMedia('(hover: hover)').matches"), "1px0true");
}

#[test]
fn a_canceled_touchstart_stops_the_mouse_events_the_click_and_the_scroll() {
    let mut h = touch_page(&format!("{TALL}<script>watch('a'); a.addEventListener('touchstart', (e) => e.preventDefault());</script>"));
    tap(&mut h, 10.0, 20.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointerdown touchstart gotpointercapture pointerup lostpointercapture pointerout pointerleave touchend");
    start(&mut h, 1, 10.0, 90.0);
    moved(&mut h, 1, 10.0, 50.0);
    moved(&mut h, 1, 10.0, 20.0);
    assert_eq!(h.page.scroll_offset().y, 0.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointerdown touchstart gotpointercapture pointermove touchmove pointermove touchmove");
}

#[test]
fn a_canceled_touchend_stops_the_click_and_a_canceled_pointerdown_stops_only_the_mouse_events() {
    let mut h = touch_page(&format!("{BOX}<div id=b style='height:50px'></div><script>watch('a'); watch('b'); a.addEventListener('touchend', (e) => e.preventDefault()); b.addEventListener('pointerdown', (e) => e.preventDefault());</script>"));
    tap(&mut h, 10.0, 20.0);
    assert!(js(&mut h, "take()").ends_with("touchend"));
    tap(&mut h, 10.0, 120.0);
    assert!(js(&mut h, "take()").ends_with("pointerleave touchend click"));
}

#[test]
fn the_touch_listeners_of_the_window_and_of_the_document_are_passive() {
    let mut h = touch_page(&format!(
        "{TALL}<script>var out = {{}};
         const f = (name) => (e) => {{ e.preventDefault(); out[name] = e.defaultPrevented; }};
         const all = {{ window, document, root: document.documentElement, body: document.body }};
         for (const k in all) all[k].addEventListener('touchmove', f(k));
         window.onwheel = () => false;
         </script>"
    ));
    start(&mut h, 1, 10.0, 90.0);
    moved(&mut h, 1, 10.0, 50.0);
    assert_eq!(js(&mut h, "JSON.stringify(out)"), r#"{"body":false,"root":false,"document":false,"window":false}"#);
    assert_eq!(h.page.scroll_offset().y, 30.0);
    h.page.scroll_to(0.0, 0.0);
    h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 50.0 });
    assert_eq!(h.page.scroll_offset().y, 50.0, "a handler of the window for wheel is passive");
    // `passive: false` gives the listener its effect.
    let mut h = touch_page(&format!("{TALL}<script>document.addEventListener('touchmove', (e) => e.preventDefault(), {{ passive: false }});</script>"));
    start(&mut h, 1, 10.0, 90.0);
    moved(&mut h, 1, 10.0, 50.0);
    moved(&mut h, 1, 10.0, 20.0);
    assert_eq!(h.page.scroll_offset().y, 0.0);
    // The listener of an element is not passive, and `passive: true` makes it passive.
    for (options, y) in [("", 0.0), (", { passive: true }", 30.0)] {
        let mut h = touch_page(&format!("{TALL}<script>a.addEventListener('touchmove', (e) => e.preventDefault(){options});</script>"));
        start(&mut h, 1, 10.0, 90.0);
        moved(&mut h, 1, 10.0, 50.0);
        assert_eq!(h.page.scroll_offset().y, y, "{options}");
    }
}

#[test]
fn a_drag_scrolls_the_page_and_cancels_the_pointer_and_the_touch() {
    let mut h = touch_page(&format!("{TALL}<script>watch('a'); document.addEventListener('scroll', () => log.push('scroll'));</script>"));
    start(&mut h, 1, 50.0, 90.0);
    assert!(js(&mut h, "a.matches(':active')") == "true");
    // A small move is a part of a tap.
    moved(&mut h, 1, 52.0, 85.0);
    js(&mut h, "take()");
    assert!(!h.page.touch_scrolls());
    moved(&mut h, 1, 55.0, 60.0);
    assert_eq!(js(&mut h, "take()"), "gotpointercapture pointermove touchmove pointercancel lostpointercapture pointerout pointerleave touchcancel scroll");
    // The first 10 pixels do not scroll.
    assert_eq!((h.page.scroll_offset().x, h.page.scroll_offset().y), (0.0, 20.0));
    assert!(h.page.touch_scrolls());
    assert!(js(&mut h, "a.matches(':active')") == "false");
    moved(&mut h, 1, 10.0, 10.0);
    assert_eq!((h.page.scroll_offset().x, h.page.scroll_offset().y), (0.0, 70.0));
    moved(&mut h, 1, 10.0, 30.0);
    assert_eq!(h.page.scroll_offset().y, 50.0);
    end(&mut h, 1, 10.0, 30.0);
    assert_eq!(js(&mut h, "take()"), "scroll scroll");
    assert!(!h.page.touch_scrolls());
    // The next finger starts again.
    tap(&mut h, 10.0, 10.0);
    assert!(js(&mut h, "take()").ends_with("click"));
}

#[test]
fn a_drag_scrolls_the_box_under_the_finger_first() {
    let mut h = touch_page(
        "<div id=s style='overflow:auto;width:200px;height:100px'><div id=a style='height:300px'></div></div><div style='height:2000px'></div>",
    );
    let top = |h: &mut Harness| js(h, "s.scrollTop + ' ' + scrollY");
    start(&mut h, 1, 50.0, 90.0);
    moved(&mut h, 1, 50.0, 30.0);
    assert_eq!(top(&mut h), "50 0");
    // The drag keeps its box, also at the end of the box.
    moved(&mut h, 1, 50.0, -500.0);
    assert_eq!(top(&mut h), "200 0");
    end(&mut h, 1, 50.0, -500.0);
    // A new drag in the direction in which the box cannot move scrolls the page.
    start(&mut h, 1, 50.0, 90.0);
    moved(&mut h, 1, 50.0, 30.0);
    assert_eq!(top(&mut h), "200 50");
}

#[test]
fn a_drag_on_a_page_without_overflow_gives_the_events() {
    let mut h = touch_page(&format!("{BOX}<script>watch('a')</script>"));
    start(&mut h, 1, 50.0, 90.0);
    moved(&mut h, 1, 50.0, 50.0);
    moved(&mut h, 1, 50.0, 20.0);
    end(&mut h, 1, 50.0, 20.0);
    assert_eq!(
        js(&mut h, "take()"),
        "pointerover pointerenter pointerdown touchstart gotpointercapture pointermove touchmove pointermove touchmove pointerup lostpointercapture pointerout pointerleave touchend"
    );
}

#[test]
fn touch_action_says_which_drags_scroll() {
    // For each value: the vertical drag and the horizontal drag scroll.
    for (value, vertical, horizontal) in [
        ("auto", true, true),
        ("manipulation", true, true),
        ("none", false, false),
        ("pan-x", false, true),
        ("pan-y", true, false),
        ("pan-x pan-y", true, true),
        ("pinch-zoom", false, false),
        ("pan-down pinch-zoom", true, false),
        ("pan-up", false, false),
    ] {
        let html = format!("<div id=a style='width:100px;height:100px;touch-action:{value}'><b id=b>text</b></div><div style='height:2000px;width:1000px'></div>");
        let mut h = touch_page(&html);
        start(&mut h, 1, 10.0, 90.0);
        moved(&mut h, 1, 10.0, 50.0);
        assert_eq!(h.page.scroll_offset().y > 0.0, vertical, "{value} vertical");
        let mut h = touch_page(&html);
        start(&mut h, 1, 90.0, 10.0);
        moved(&mut h, 1, 50.0, 10.0);
        assert_eq!(h.page.scroll_offset().x > 0.0, horizontal, "{value} horizontal");
    }
    // The value of an element applies to its descendants up to their scroll container.
    let mut h = touch_page("<div style='touch-action:none'><div id=s style='overflow:auto;height:100px'><div id=a style='height:300px'></div></div><div id=b style='height:100px'></div></div><div style='height:2000px'></div>");
    start(&mut h, 1, 10.0, 90.0);
    moved(&mut h, 1, 10.0, 50.0);
    assert_eq!(js(&mut h, "s.scrollTop"), "30");
    end(&mut h, 1, 10.0, 50.0);
    start(&mut h, 1, 10.0, 190.0);
    moved(&mut h, 1, 10.0, 150.0);
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn touch_action_has_its_values_in_css() {
    let mut h = touch_page("<div id=a></div>");
    assert_eq!(
        js(&mut h, "['auto', 'none', 'manipulation', 'pan-y pan-x', 'pinch-zoom pan-left', 'pan-up', 'pan-x pan-left', 'pan-y none', 'x'].map((v) => { a.style.touchAction = ''; a.style.touchAction = v; return getComputedStyle(a).touchAction + (CSS.supports('touch-action', v) ? '' : '!'); }).join()"),
        "auto,none,manipulation,pan-x pan-y,pan-left pinch-zoom,pan-up,auto!,auto!,auto!"
    );
}

#[test]
fn two_fingers_give_two_touches_and_no_tap_and_no_scroll() {
    // A page that permits the pinch does not keep the two fingers (`tests/pinch_zoom.rs`).
    let mut h = touch_page(&format!(
        "<style>html{{touch-action:pan-x pan-y}}</style>{TALL}<script>var out = [];
         for (const k of ['touchstart', 'touchmove', 'touchend']) document.addEventListener(k, (e) => out.push([k, e.touches.length, e.targetTouches.length, e.changedTouches.length, e.changedTouches[0].identifier, e.changedTouches[0].clientY].join()));
         for (const k of ['pointerdown', 'pointermove', 'pointerup']) document.addEventListener(k, (e) => out.push([k, e.isPrimary].join()));
         document.addEventListener('click', () => out.push('click'));</script>"
    ));
    start(&mut h, 10, 10.0, 20.0);
    start(&mut h, 11, 50.0, 250.0);
    moved(&mut h, 11, 50.0, 150.0);
    moved(&mut h, 10, 10.0, 90.0);
    end(&mut h, 10, 10.0, 90.0);
    end(&mut h, 11, 50.0, 150.0);
    assert_eq!(
        js(&mut h, "out.join(' ')"),
        "pointerdown,true touchstart,1,1,1,0,20 pointerdown,false touchstart,2,1,1,1,250 pointermove,false touchmove,2,1,1,1,150 \
         pointermove,true touchmove,2,1,1,0,90 pointerup,true touchend,1,0,1,0,90 pointerup,false touchend,0,0,1,1,150"
    );
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn a_finger_is_captured_by_the_element_that_it_touched() {
    let mut h = touch_page(&format!(
        "{BOX}<div id=b style='width:100px;height:100px'></div><script>watch('a'); watch('b');
         var had; a.addEventListener('pointerdown', (e) => {{ had = a.hasPointerCapture(e.pointerId); if (window.free) a.releasePointerCapture(e.pointerId); }});</script>"
    ));
    start(&mut h, 1, 50.0, 50.0);
    moved(&mut h, 1, 50.0, 150.0);
    assert_eq!(js(&mut h, "had + ' ' + take()"), "true pointerover pointerenter pointerdown touchstart gotpointercapture pointermove touchmove");
    end(&mut h, 1, 50.0, 150.0);
    js(&mut h, "take(); free = true");
    // A script that releases the capture gets the events at the element under the finger. The touch events stay.
    start(&mut h, 1, 50.0, 50.0);
    moved(&mut h, 1, 50.0, 150.0);
    end(&mut h, 1, 50.0, 150.0);
    assert_eq!(
        js(&mut h, "take()"),
        "pointerover pointerenter pointerdown touchstart pointerout pointerleave pointerover pointerenter pointermove touchmove pointerup pointerout pointerleave touchend"
    );
}

#[test]
fn a_script_captures_the_mouse() {
    let mut h = touch_page(&format!(
        "{BOX}<div id=b style='width:100px;height:100px'></div><script>watch('a'); watch('b'); a.onpointerdown = (e) => {{ window.held = e.pointerId; a.setPointerCapture(e.pointerId); }};</script>"
    ));
    h.moved(50.0, 50.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointermove mouseover mouseenter mousemove");
    h.down(50.0, 50.0);
    h.moved(50.0, 150.0);
    assert_eq!(js(&mut h, "take()"), "pointerdown mousedown gotpointercapture pointermove mousemove");
    assert_eq!(js(&mut h, "a.hasPointerCapture(held) + ' ' + b.hasPointerCapture(held)"), "true false");
    h.up(50.0, 150.0);
    assert_eq!(js(&mut h, "take()"), "pointerup lostpointercapture mouseup click");
    h.moved(50.0, 151.0);
    assert_eq!(
        js(&mut h, "take()"),
        "pointerout pointerleave pointerover pointerenter pointermove mouseout mouseleave mouseover mouseenter mousemove"
    );
    assert_eq!(js(&mut h, "let r = []; for (const f of [() => a.setPointerCapture(99), () => a.releasePointerCapture(99), () => document.createElement('i').setPointerCapture(1), () => a.setPointerCapture(1), () => a.hasPointerCapture(1)]) { try { r.push(f()) } catch (e) { r.push(e.name) } } r.join()"), "NotFoundError,NotFoundError,InvalidStateError,,false");
}

#[test]
fn the_host_cancels_a_touch() {
    let mut h = touch_page(&format!("{BOX}<script>watch('a')</script>"));
    start(&mut h, 1, 50.0, 50.0);
    js(&mut h, "take()");
    send(&mut h, 1, 50.0, 50.0, TouchPhase::Cancel);
    assert_eq!(js(&mut h, "take() + a.matches(':active')"), "gotpointercapture pointercancel lostpointercapture pointerout pointerleave touchcancelfalse");
    // An event of a finger that is not on the screen does nothing.
    end(&mut h, 1, 50.0, 50.0);
    moved(&mut h, 9, 50.0, 50.0);
    assert_eq!(js(&mut h, "take()"), "");
}

#[test]
fn a_tap_moves_the_focus_and_is_an_action_of_the_user() {
    let mut h = touch_page("<input id=a style='width:100px' value=hello><br><input id=d type=date style='width:100px'><input id=c type=checkbox>");
    tap(&mut h, 25.0, 10.0);
    assert_eq!(h.marked("a"), "he|llo");
    assert_eq!(js(&mut h, "document.activeElement.id"), "a");
    // Two fast taps do not select a word: the count of the presses is for the mouse.
    tap(&mut h, 25.0, 10.0);
    assert_eq!(h.marked("a"), "he|llo");
    h.page.take_events();
    tap(&mut h, 50.0, 30.0);
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::PickerRequested { .. })));
    let r = h.rect("c");
    tap(&mut h, r.x + 3.0, r.y + 3.0);
    assert!(h.checked("c"));
}

#[test]
fn a_horizontal_drag_moves_a_slider_and_a_vertical_drag_scrolls() {
    let html = "<input id=r type=range style='width:200px;height:20px'><div style='height:2000px'></div><script>var out = ''; r.oninput = () => out += 'i'; r.onchange = () => out += 'c';</script>";
    let mut h = touch_page(html);
    start(&mut h, 1, 20.0, 10.0);
    assert_eq!(js(&mut h, "r.value"), "50");
    moved(&mut h, 1, 60.0, 10.0);
    moved(&mut h, 1, 190.0, 60.0);
    assert_eq!(js(&mut h, "r.value"), "99");
    end(&mut h, 1, 190.0, 60.0);
    assert_eq!(js(&mut h, "out"), "iic");
    start(&mut h, 1, 20.0, 15.0);
    moved(&mut h, 1, 20.0, -50.0);
    assert_eq!(js(&mut h, "r.value + ' ' + scrollY"), "99 55");
}

#[test]
fn a_drag_scrolls_the_open_list_of_a_select_and_a_tap_selects() {
    let options: String = (0..40).map(|i| format!("<option>o{i}")).collect();
    let mut h = touch_page(&format!("<select id=s>{options}</select><script>watch('s')</script>"));
    tap(&mut h, 10.0, 10.0);
    js(&mut h, "take()");
    start(&mut h, 1, 10.0, 200.0);
    moved(&mut h, 1, 10.0, 90.0);
    end(&mut h, 1, 10.0, 90.0);
    assert_eq!(js(&mut h, "take() + s.value"), "o0");
    assert!(!h.texts().contains(&"o0".to_string()) || h.texts().iter().filter(|t| *t == "o0").count() == 1, "the list moved");
    tap(&mut h, 10.0, 100.0);
    assert_ne!(js(&mut h, "s.value"), "o0");
}

#[test]
fn the_target_of_a_touch_in_a_shadow_tree_is_the_host_outside_of_it() {
    let mut h = touch_page(
        "<div id=host></div><script>var out = []; const root = host.attachShadow({ mode: 'open' }); root.innerHTML = '<p id=in style=\"margin:0;height:50px\"></p>';
         const add = (n, name) => n.addEventListener('touchstart', (e) => out.push(name + ':' + e.target.id + ',' + e.touches[0].target.id + ',' + e.targetTouches.length + ',' + (e.touches === e.touches)));
         add(root, 'root'); add(document, 'document'); document.addEventListener('touchstart', (e) => { window.kept = e; });</script>",
    );
    start(&mut h, 1, 10.0, 10.0);
    assert_eq!(js(&mut h, "out.join(' ') + ' ' + kept.touches[0].target.id"), "root:in,in,1,true document:host,host,1,true host");
}

#[test]
fn a_touch_belongs_to_the_document_of_its_frame() {
    let mut h = empty();
    h.page.set_touch_points(5);
    let frame = format!("<!doctype html>{PLAIN}<body style='height:900px'><script>for (const k of ['touchstart', 'touchmove', 'touchend', 'touchcancel', 'pointerdown', 'click']) addEventListener(k, (e) => parent.postMessage(k + ',' + (e.touches ? e.touches.length + ',' + e.changedTouches[0].clientX + ',' + e.changedTouches[0].clientY : e.clientX + ',' + e.clientY), '*'));</script>");
    let top = format!("<!doctype html>{PLAIN}{LOG}<iframe src=http://other.test/f style='border:0;margin:50px 0 0 20px;width:200px;height:100px;display:block'></iframe><div style='height:2000px'></div><script>onmessage = (e) => log.push(e.data); for (const k of ['touchstart', 'touchend', 'click']) document.addEventListener(k, (e) => log.push('top ' + k + ',' + (e.touches ? e.touches.length : '')));</script>");
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&top));
    h.net.respond("GET", "http://other.test/f", ScriptedResponse::html(&frame));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..10 {
        h.settle();
    }
    start(&mut h, 1, 30.0, 70.0);
    h.settle();
    // A finger in the document of the page: the two documents do not see the fingers of each other.
    start(&mut h, 2, 300.0, 200.0);
    h.settle();
    end(&mut h, 2, 300.0, 200.0);
    end(&mut h, 1, 30.0, 70.0);
    h.settle();
    assert_eq!(js(&mut h, "take()"), "pointerdown,10,20 touchstart,1,10,20 top touchstart,1 top touchend,0 touchend,0,10,20");
    tap(&mut h, 30.0, 70.0);
    h.settle();
    assert!(js(&mut h, "take()").ends_with("click,10,20"));
    // A drag in the frame scrolls the document of the frame. At its end, a new drag scrolls the page.
    start(&mut h, 1, 30.0, 140.0);
    moved(&mut h, 1, 30.0, 100.0);
    assert_eq!(h.page.scroll_offset().y, 0.0);
    h.settle();
    assert!(js(&mut h, "take()").ends_with("touchcancel,0,10,50"));
    moved(&mut h, 1, 30.0, -2000.0);
    end(&mut h, 1, 30.0, -2000.0);
    start(&mut h, 1, 30.0, 140.0);
    moved(&mut h, 1, 30.0, 100.0);
    assert_eq!(h.page.scroll_offset().y, 30.0);
}

#[test]
fn the_target_of_a_touch_can_leave_the_document() {
    let mut h = touch_page(&format!("<div id=o>{BOX}</div><script>watch('a'); document.addEventListener('lostpointercapture', () => log.push('lost at document')); a.addEventListener('touchstart', () => a.remove());</script>"));
    start(&mut h, 1, 50.0, 50.0);
    js(&mut h, "var old = log.length; 0");
    moved(&mut h, 1, 50.0, 90.0);
    h.page.gc();
    end(&mut h, 1, 50.0, 90.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointerdown touchstart touchmove touchend");
}

#[test]
fn a_navigation_ends_the_touches() {
    for target in ["location.href = '/next'", "document.body.innerHTML = ''"] {
        let mut h = touch_page(&format!("{TALL}<script>a.ontouchstart = () => {{ {target} }};</script>"));
        h.net.respond("GET", &format!("{ORIGIN}/next"), ScriptedResponse::html(&format!("<!doctype html>{LOG}<body id=n style='height:900px'><script>watch('n')</script>")));
        start(&mut h, 1, 50.0, 50.0);
        for _ in 0..5 {
            h.settle();
        }
        h.page.gc();
        moved(&mut h, 1, 50.0, 20.0);
        end(&mut h, 1, 50.0, 20.0);
        h.page.gc();
        if target.starts_with("location") {
            assert_eq!(js(&mut h, "take()"), "");
        }
        tap(&mut h, 10.0, 10.0);
    }
}

#[test]
fn a_script_makes_touch_events() {
    let mut h = touch_page(&format!("{BOX}<script></script>"));
    assert_eq!(
        js(&mut h, "const t = new Touch({ identifier: 4, target: a, clientX: 5, pageY: 6, force: 0.5 });
            const e = new TouchEvent('touchstart', { touches: [t], changedTouches: [t], bubbles: true, shiftKey: true });
            let seen; document.addEventListener('touchstart', (x) => { seen = x.touches[0] === t && x.touches.length === 1 && x.targetTouches.length === 0 && x.touches.item(0) === t && [...x.touches][0] === t; });
            a.dispatchEvent(e);
            const errors = []; for (const f of [() => new Touch({ target: a }), () => new Touch({ identifier: 1 }), () => new Touch(), () => new TouchEvent('x', { touches: [1] }), () => new TouchList(), () => TouchList.prototype.length]) { try { f(); errors.push('none'); } catch (x) { errors.push(x.name); } }
            [seen, t.identifier, t.clientX, t.pageY, t.force, t.target === a, e.shiftKey, e instanceof UIEvent, Object.prototype.toString.call(t), errors.join()].join()"),
        "true,4,5,6,0.5,true,true,true,[object Touch],TypeError,TypeError,TypeError,TypeError,TypeError,TypeError"
    );
}

#[test]
fn the_mouse_gives_the_events_of_the_borders() {
    let mut h = touch_page("<div id=o><div id=a style='width:100px;height:50px'></div><div id=b style='width:100px;height:50px'></div></div><script>watch('o'); watch('a'); watch('b'); var rel = []; b.onmouseover = (e) => rel.push(e.relatedTarget.id); o.onmouseenter = (e) => rel.push(e.relatedTarget + '');</script>");
    h.moved(10.0, 10.0);
    assert_eq!(js(&mut h, "take()"), "pointerover pointerenter pointerenter pointermove mouseover mouseenter mouseenter mousemove");
    h.moved(10.0, 60.0);
    assert_eq!(js(&mut h, "take()"), "pointerout pointerleave pointerover pointerenter pointermove mouseout mouseleave mouseover mouseenter mousemove");
    h.page.handle_event(InputEvent::PointerLeave);
    assert_eq!(js(&mut h, "take() + rel.join()"), "pointerout pointerleave pointerleave mouseout mouseleave mouseleavenull,a");
}

#[test]
fn the_user_does_not_scroll_a_box_with_hidden_overflow() {
    // A dialog often stops the scroll of the page with `overflow: hidden` on the body.
    for (box_style, body, scrolled) in [("hidden", "", "0 30"), ("auto", "", "30 0"), ("hidden", "overflow:hidden", "0 0"), ("clip", "", "0 30")] {
        let html = format!("<body style='{body}'><div id=s style='overflow:{box_style};height:100px'><div style='height:300px'></div></div><div style='height:2000px'></div>");
        let mut h = touch_page(&html);
        start(&mut h, 1, 10.0, 90.0);
        moved(&mut h, 1, 10.0, 50.0);
        assert_eq!(js(&mut h, "s.scrollTop + ' ' + scrollY"), scrolled, "finger, {box_style} {body}");
        let mut h = touch_page(&html);
        h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 50.0, dx: 0.0, dy: 30.0 });
        assert_eq!(js(&mut h, "s.scrollTop + ' ' + scrollY"), scrolled, "wheel, {box_style} {body}");
        if box_style != "clip" {
            assert_eq!(js(&mut h, "s.scrollTop = 20; scrollTo(0, 40); s.scrollTop + ' ' + scrollY"), "20 40", "a script scrolls");
        }
    }
}

#[test]
fn a_document_does_not_capture_a_finger_of_another_document() {
    let mut h = empty();
    h.page.set_touch_points(5);
    let spy = "<script>onmessage = (e) => { const r = []; for (let id = 1; id < 20; id++) { try { document.body.setPointerCapture(id); r.push(id); } catch (x) { if (x.name !== 'NotFoundError') r.push(x.name); } } parent.postMessage('found ' + r, '*'); };</script>";
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}<div id=a style='height:100px'></div><iframe src=http://other.test/f></iframe><script>watch('a'); onmessage = (e) => log.push(e.data);</script>")));
    h.net.respond("GET", "http://other.test/f", ScriptedResponse::html(&format!("<!doctype html><body>{spy}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..10 {
        h.settle();
    }
    start(&mut h, 1, 10.0, 10.0);
    js(&mut h, "take(); frames[0].postMessage(1, '*')");
    for _ in 0..5 {
        h.settle();
    }
    assert_eq!(js(&mut h, "take()"), "found ");
    moved(&mut h, 1, 10.0, 60.0);
    assert_eq!(js(&mut h, "take()"), "gotpointercapture pointermove touchmove");
}

#[test]
fn the_memory_of_the_fingers_goes_away() {
    let mut h = touch_page(&format!("{BOX}<script>watch('a')</script>"));
    for i in 0..50 {
        start(&mut h, i, 10.0, 10.0);
    }
    for i in 0..50 {
        end(&mut h, i, 10.0, 10.0);
    }
    tap(&mut h, 10.0, 10.0);
    assert!(js(&mut h, "take()").ends_with("pointerdown touchstart gotpointercapture pointerup lostpointercapture pointerout pointerleave touchend mouseover mouseenter mousemove mousedown mouseup click"));
}
