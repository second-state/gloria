//! The events `scroll` and `scrollend` (CSSOM View, section 13.1): one time for each frame and each scroll container,
//! before the animation frame callbacks. The expected lists are the ones of Chrome, except where a test says it.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::page::{InputEvent, TouchPhase, Viewport};

const PAGE: &str = "<style>#s{width:100px;height:100px;overflow:auto}#s div{height:1000px}</style>
<div id=s><div id=in></div></div><div id=big style='height:5000px'></div>
<script>
var log = [];
const name = (t) => t === document ? 'document' : t === window ? 'window' : t.id;
for (const k of ['scroll', 'scrollend']) {
  for (const t of [document, s, window]) t.addEventListener(k, (e) => log.push([name(t), k, name(e.target), e.bubbles, e.cancelable, e.isTrusted].join(':')));
  s['on' + k] = () => log.push('s.on' + k);
  window['on' + k] = () => log.push('on' + k);
}
</script>";

const VIEWPORT: &str = "document:scroll:document:true:false:true window:scroll:document:true:false:true onscroll document:scrollend:document:true:false:true window:scrollend:document:true:false:true onscrollend";
const ELEMENT: &str = "s:scroll:s:false:false:true s.onscroll s:scrollend:s:false:false:true s.onscrollend";

fn page() -> Harness {
    let mut h = harness(&format!("<!doctype html>{PLAIN}{PAGE}"));
    assert_eq!(take(&mut h), "", "the start of a document is not a scroll");
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn take(h: &mut Harness) -> String {
    js(h, "log.splice(0, log.length).join(' ')")
}

/// The events of one frame after a script.
fn frame(h: &mut Harness, code: &str) -> String {
    js(h, code);
    h.page.pump();
    take(h)
}

#[test]
fn a_scroll_of_a_script_gives_one_event_in_the_next_frame() {
    let mut h = page();
    js(&mut h, "scrollTo(0, 100); log.push('sync')");
    assert_eq!(take(&mut h), "sync", "the event does not come in the call");
    h.page.pump();
    assert_eq!(take(&mut h), VIEWPORT);
    assert_eq!(frame(&mut h, ""), "");
    assert_eq!(frame(&mut h, "scrollTo(0, 100)"), "", "no change gives no event");
    for code in ["scrollTo(0, 10); scrollBy(0, 5); document.documentElement.scrollTop = 50", "scrollTo(0, 10); scrollTo(0, 50)", "big.scrollIntoView()", "scrollTo({ top: 7 })", "document.documentElement.scrollTo(0, 8)", "document.documentElement.scrollBy({ top: 1 })"] {
        assert_eq!(frame(&mut h, code), VIEWPORT, "{code}");
    }
    // The body stands for the viewport only in quirks mode.
    assert_eq!(frame(&mut h, "document.body.scroll(0, 10)"), "");
    for code in ["s.scrollTop = 10; s.scrollTop = 20", "s.scrollTo(0, 30)", "s.scrollBy(0, 30)", "s.scroll({ top: 3 })", "s.scrollBy({ top: 4 }); s.scrollBy({ left: 5 })"] {
        assert_eq!(frame(&mut h, code), ELEMENT, "{code}");
    }
    assert_eq!(js(&mut h, "s.scrollTop + ' ' + s.scrollLeft + ' ' + scrollY"), "7 0 9");
    assert_eq!(frame(&mut h, "s.scrollTop = 7; big.scrollTop = 5"), "");
    // The order is the order of the first changes.
    assert_eq!(frame(&mut h, "s.scrollTop = 30; scrollTo(0, 60); s.scrollTop = 31"), format!("{ELEMENT} {VIEWPORT}"));
    assert_eq!(frame(&mut h, "scrollTo(0, 70); s.scrollTop = 40"), format!("{VIEWPORT} {ELEMENT}"));
}

#[test]
fn the_events_come_before_the_animation_frame_callbacks() {
    let mut h = page();
    assert_eq!(frame(&mut h, "requestAnimationFrame(() => log.push('raf')); s.scrollTop = 10"), format!("{ELEMENT} raf"));
    // A scroll in a callback of a frame and a scroll in a listener give their events in the next frame.
    assert_eq!(frame(&mut h, "requestAnimationFrame(() => { log.push('raf'); scrollTo(0, 5) })"), "raf");
    assert_eq!(frame(&mut h, ""), VIEWPORT);
    js(&mut h, "s.addEventListener('scroll', () => { if (s.scrollTop < 60) s.scrollTop += 20 })");
    assert_eq!(frame(&mut h, "s.scrollTop = 30"), ELEMENT);
    assert_eq!(frame(&mut h, ""), ELEMENT);
    assert_eq!(frame(&mut h, ""), ELEMENT);
    assert_eq!(frame(&mut h, ""), "");
}

#[test]
fn the_page_asks_for_the_frame_of_the_event() {
    let mut h = page();
    h.settle();
    let now = gloria::host::Clock::now(&h.clock);
    assert_ne!(h.page.pump().next_timer, Some(now));
    js(&mut h, "requestAnimationFrame(() => { s.scrollTop = 9 })");
    assert_eq!(h.page.pump().next_timer, Some(now));
    assert_ne!(h.page.pump().next_timer, Some(now));
    assert_eq!(take(&mut h), ELEMENT);
}

#[test]
fn a_change_of_the_layout_that_moves_an_offset_is_a_scroll() {
    let mut h = page();
    js(&mut h, "s.scrollTop = 500; scrollTo(0, 3000)");
    h.settle();
    take(&mut h);
    assert_eq!(frame(&mut h, "document.getElementById('in').style.height = '150px'; big.style.height = '700px'"), "");
    assert_eq!(frame(&mut h, ""), format!("{ELEMENT} {VIEWPORT}"));
    assert_eq!(js(&mut h, "s.scrollTop + ' ' + scrollY"), "50 500");
}

#[test]
fn a_scroll_of_the_user_or_of_the_host_gives_one_event() {
    let mut h = page();
    for _ in 0..3 {
        h.page.handle_event(InputEvent::Wheel { x: 5.0, y: 200.0, dx: 0.0, dy: 40.0 });
    }
    assert_eq!(frame(&mut h, ""), VIEWPORT);
    js(&mut h, "scrollTo(0, 0)");
    h.settle();
    take(&mut h);
    h.page.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: 40.0 });
    assert_eq!(frame(&mut h, "s.scrollTop += 1"), ELEMENT);
    h.page.scroll_to(0.0, 90.0);
    h.page.scroll_by(0.0, 10.0);
    assert_eq!(frame(&mut h, ""), VIEWPORT);
}

#[test]
fn the_scroll_of_a_finger_ends_when_the_finger_leaves() {
    let mut h = page();
    h.page.set_touch_points(1);
    h.settle();
    let mut touch = |h: &mut Harness, y: f32, phase: TouchPhase| {
        h.page.handle_event(InputEvent::Touch { id: 1, x: 50.0, y, phase });
        h.page.pump();
        take(h)
    };
    touch(&mut h, 90.0, TouchPhase::Start);
    let scroll = ELEMENT.split(" s:scrollend").next().unwrap();
    assert_eq!(touch(&mut h, 50.0, TouchPhase::Move), scroll);
    assert_eq!(touch(&mut h, 40.0, TouchPhase::Move), scroll);
    assert_eq!(touch(&mut h, 40.0, TouchPhase::End), "s:scrollend:s:false:false:true s.onscrollend");
    assert_eq!(touch(&mut h, 40.0, TouchPhase::Start), "");
}

#[test]
fn a_handler_attribute_gets_the_events() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<body onscroll='log.push(\"body \" + (this === window))' onscrollend='log.push(\"not of the window\")'><script>var log = []; onscrollend = () => log.push('end')</script>
         <div id=s style='height:50px;overflow:auto' onscroll='log.push(\"div \" + (this === s))'><div style='height:900px'></div></div><div style='height:3000px'></div>"
    ));
    assert_eq!(frame(&mut h, "scrollTo(0, 9); s.scrollTop = 4"), "body true end div true");
}

#[test]
fn a_frame_gets_the_events_of_its_own_document() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<script>var log = []; addEventListener('scroll', () => log.push('top'))</script>
         <iframe id=f srcdoc=\"<div style='height:3000px'></div><script>addEventListener('scroll', () => parent.log.push('frame ' + scrollY))</script>\"></iframe><div style='height:3000px'></div>"
    ));
    h.settle();
    assert_eq!(frame(&mut h, "f.contentWindow.scrollTo(0, 50)"), "frame 50");
    assert_eq!(frame(&mut h, "scrollTo(0, 50)"), "top");
}

#[test]
fn a_removed_element_and_a_collection_do_no_harm() {
    let mut h = page();
    // No code holds the element: the page keeps it until its events are dispatched.
    js(&mut h, "(() => { const e = document.createElement('div'); e.style.cssText = 'height:10px;overflow:auto'; e.innerHTML = '<p style=\"height:99px\">'; document.body.append(e); e.onscroll = () => log.push('scroll ' + e.isConnected); e.scrollTop = 5; e.remove(); })()");
    h.page.gc();
    assert_eq!(frame(&mut h, ""), "scroll false");
    // A change of the viewport that moves no offset gives no event.
    h.page.set_viewport(Viewport { width: 500.0, height: 300.0, device_pixel_ratio: 1.0 });
    assert_eq!(frame(&mut h, ""), "");
}
