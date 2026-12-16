//! `window.visualViewport` (CSSOM View, section 11) of a page without a zoom: the visual viewport is the layout viewport
//! (docs/browser-design.md, section 12, the notes on the global object). `pinch_zoom.rs` has the page with a zoom.

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::{InputEvent, Viewport};

const READ: &str = "(() => { const v = visualViewport; return [v.offsetLeft, v.offsetTop, v.pageLeft, v.pageTop, v.width, v.height, v.scale].join(' '); })()";
const LOG: &str = "<script>var log = []; for (const [name, t] of [['window', window], ['visual', visualViewport]]) for (const k of ['resize', 'scroll']) t.addEventListener(k, (e) => log.push(name + ' ' + k + ' ' + (e.target === t) + ' ' + e.isTrusted + ' ' + e.bubbles)); visualViewport.onresize = () => log.push('handler ' + visualViewport.height);</script>";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn take(h: &mut Harness) -> String {
    h.settle();
    js(h, "log.splice(0, log.length).join(', ')")
}

#[test]
fn the_visual_viewport_has_the_values_of_the_layout_viewport() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<div style='width:3000px;height:3000px'></div>"));
    let v = h.page.viewport();
    assert_eq!(js(&mut h, READ), format!("0 0 0 0 {} {} 1", v.width, v.height));
    h.page.scroll_to(30.0, 70.0);
    assert_eq!(js(&mut h, READ), format!("0 0 30 70 {} {} 1", v.width, v.height));
    let shape = "[visualViewport === visualViewport, visualViewport instanceof VisualViewport, visualViewport instanceof EventTarget, String(visualViewport), visualViewport.onscroll, (() => { try { new VisualViewport(); } catch (e) { return e.name; } })(), (() => { try { Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'width').get.call({}); } catch (e) { return e.name; } })()].join(' ')";
    assert_eq!(js(&mut h, shape), "true true true [object VisualViewport]  TypeError TypeError");
    // A page can put its own value in the place of the object, as it can with `innerWidth`.
    assert_eq!(js(&mut h, "var visualViewport = 5; visualViewport"), "5");
}

#[test]
fn the_keyboard_of_the_host_makes_the_visual_viewport_smaller() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}{LOG}<input id=i><div style='height:3000px'></div>"));
    assert_eq!(take(&mut h), "", "the start of a document is not a change");
    let v = h.page.viewport();
    h.page.set_viewport(Viewport { height: 250.0, ..v });
    assert_eq!(take(&mut h), "window resize true true false, visual resize true true false, handler 250");
    assert_eq!(take(&mut h), "", "one change gives one event");
    h.page.set_viewport(v);
    assert_eq!(take(&mut h), format!("window resize true true false, visual resize true true false, handler {}", v.height));
    // A new pixel ratio is a `resize` of the window only: the size in CSS pixels is the same.
    h.page.set_viewport(Viewport { device_pixel_ratio: 3.0, ..v });
    assert_eq!(take(&mut h), "window resize true true false");
}

#[test]
fn a_scroll_of_the_page_moves_the_visual_viewport() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}{LOG}<div style='height:3000px'></div>"));
    take(&mut h);
    h.page.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: 40.0 });
    h.page.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: 40.0 });
    assert!(take(&mut h).ends_with("visual scroll true true false"));
    js(&mut h, "scrollTo(0, 500)");
    assert!(take(&mut h).ends_with("visual scroll true true false"), "a scroll of a script counts");
    assert_eq!(js(&mut h, "visualViewport.pageTop"), "500");
}

#[test]
fn a_frame_has_its_own_visual_viewport() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}<iframe id=f src=/f width=200 height=100 style='border:0'></iframe>")));
    h.net.respond("GET", &format!("{ORIGIN}/f"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}<div style='height:900px'></div>")));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..6 {
        h.settle();
    }
    take(&mut h);
    assert_eq!(js(&mut h, "const w = frames[0]; w.log.length = 0; [w.visualViewport.width, w.visualViewport.height, w.visualViewport === visualViewport].join(' ')"), "200 100 false");
    js(&mut h, "document.getElementById('f').height = 60");
    h.settle();
    assert_eq!(js(&mut h, "frames[0].log.join(', ')"), "window resize true true false, visual resize true true false, handler 60");
    assert_eq!(take(&mut h), "");
}
