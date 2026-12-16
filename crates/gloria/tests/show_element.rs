//! The scroll that shows an element: the focus, a fragment, the caret, and `scrollIntoView` scroll each container
//! around the element, and the documents around its frame (docs/browser-design.md, section 6, "Overflow and
//! scrolling"). The values without a frame are in `crates/gloria-ref/tests/chrome/show-element.html`.

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::{InputEvent, TouchPhase};

const A: &str = "http://a.test";
const B: &str = "http://b.test";
/// A document with a control 700 pixels below its start.
const INNER: &str = "<!doctype html><style>body{margin:0}input{display:block;width:100px;height:20px;box-sizing:border-box}</style><div style='height:700px'></div><input id=k><div style='height:700px'></div>";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
fn js_in(h: &mut Harness, code: &str) -> String {
    h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
fn frames(h: &mut Harness) {
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
}
/// A page of 400 by 300 pixels with a frame of 300 by 150 pixels, 1000 pixels below the start of the page.
fn framed(inner_url: &str, inner: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    let outer = format!("<!doctype html><meta name=viewport content='width=device-width'>{PLAIN}<style>body{{margin:0}}iframe{{display:block;border:0;width:300px;height:150px}}</style><div style='height:1000px'></div><iframe src='{inner_url}'></iframe><div style='height:2000px'></div>");
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&outer));
    h.net.respond("GET", inner_url, ScriptedResponse::html(inner));
    h.page.navigate(&format!("{A}/"));
    frames(&mut h);
    h
}
/// The scroll offsets of the page and of the frame.
fn offsets(h: &mut Harness) -> (f32, String) {
    frames(h);
    (h.page.scroll_offset().y, js_in(h, "scrollY"))
}

#[test]
fn a_script_of_a_frame_scrolls_the_page_with_the_same_origin() {
    // The control is at 1000 + 700 - 635 in the page, and its middle is in the middle of the view.
    for code in ["k.focus()", "k.scrollIntoView({block:'center'})"] {
        let mut h = framed(&format!("{A}/in"), INNER);
        js_in(&mut h, code);
        assert_eq!(offsets(&mut h), (925.0, "635".to_string()), "{code}");
    }
    let mut h = framed(&format!("{A}/in"), INNER);
    js_in(&mut h, "k.focus({preventScroll:true})");
    assert_eq!(offsets(&mut h), (0.0, "0".to_string()));
}

#[test]
fn a_script_of_another_origin_does_not_scroll_the_page() {
    for code in ["k.focus()", "k.scrollIntoView()", "k.scrollIntoView({behavior:'smooth'})", "location.hash='k'"] {
        let mut h = framed(&format!("{B}/in"), INNER);
        js_in(&mut h, code);
        let (page, frame) = offsets(&mut h);
        assert!(page == 0.0 && frame != "0", "{code}: {page} {frame}");
    }
    let mut h = framed(&format!("{B}/in"), &INNER.replace("id=k", "id=k autofocus"));
    assert_eq!(offsets(&mut h), (0.0, "635".to_string()));
}

#[test]
fn the_tab_key_shows_a_control_in_a_frame() {
    for origin in [A, B] {
        let mut h = framed(&format!("{origin}/in"), INNER);
        h.key("Tab");
        h.key("Tab");
        let (page, frame) = offsets(&mut h);
        assert_eq!(js_in(&mut h, "document.activeElement.id"), "k");
        let top = 1000.0 + 700.0 - frame.parse::<f32>().unwrap() - page;
        assert!((0.0..=280.0).contains(&top), "{origin}: the control is at {top}");
    }
}

#[test]
fn a_control_in_a_frame_comes_above_the_keyboard() {
    for origin in [A, B] {
        let mut h = framed(&format!("{origin}/in"), &INNER.replace("height:700px", "height:110px"));
        h.page.scroll_to(0.0, 850.0);
        frames(&mut h);
        // The control is at 260 in the view. The keyboard covers the lower half.
        for phase in [TouchPhase::Start, TouchPhase::End] {
            h.page.handle_event(InputEvent::Touch { id: 1, x: 20.0, y: 270.0, phase });
            h.settle();
        }
        assert_eq!(js_in(&mut h, "document.activeElement.id"), "k");
        h.page.set_keyboard_height(150.0);
        frames(&mut h);
        let rect = h.page.text_input_state().expect("the control has the focus").rect;
        assert!(rect.y >= -0.5 && rect.bottom() <= 150.5, "{origin}: {rect:?}");
    }
}

#[test]
fn a_fragment_scrolls_the_container_of_its_target() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>body{{margin:0}}#s{{height:200px;overflow:auto}}</style><div id=s><div style='height:500px'></div><h2 id=t style='margin:0;height:30px'>t</h2><div style='height:900px'></div></div>"));
    js(&mut h, "location.hash = 't'");
    frames(&mut h);
    assert_eq!(js(&mut h, "s.scrollTop + ' ' + scrollY"), "500 0");
}

#[test]
fn the_caret_scrolls_the_container_of_its_editing_host() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>body{{margin:0}}#s{{height:100px;overflow:auto}}</style><div id=s><div id=e contenteditable style='white-space:pre'>x</div></div>"));
    h.click(5.0, 5.0);
    for _ in 0..12 {
        h.key("Enter");
    }
    frames(&mut h);
    let end = js(&mut h, "s.scrollTop === s.scrollHeight - s.clientHeight && s.scrollTop > 0");
    assert_eq!(end, "true", "{}", js(&mut h, "s.scrollTop + ' ' + s.scrollHeight"));
}

/// The focus that the user moves scrolls again after a script moved the focus and took it back.
#[test]
fn a_focus_of_a_script_does_not_stop_the_scroll_of_the_next_one() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>body{{margin:0}}</style><button id=a>a</button><div style='height:2000px'></div><button id=b>b</button>"));
    js(&mut h, "a.focus({preventScroll:true}); a.blur()");
    h.settle();
    js(&mut h, "b.focus({preventScroll:true}); b.blur(); a.focus(); a.blur()");
    h.settle();
    h.key("Tab");
    h.key("Tab");
    frames(&mut h);
    assert!(h.page.scroll_offset().y > 1000.0);
}

/// The frame goes away between its scroll and the scroll of the page.
#[test]
fn a_frame_that_goes_away_scrolls_nothing() {
    let mut h = framed(&format!("{A}/in"), INNER);
    js(&mut h, "const f = document.querySelector('iframe'); f.contentDocument.getElementById('k').focus(); f.remove()");
    frames(&mut h);
    assert_eq!(h.page.scroll_offset().y, 0.0);
}
