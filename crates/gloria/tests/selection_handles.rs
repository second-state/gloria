//! The two ends of a selection for the handles of the host (docs/browser-design.md, section 7, "The handles of a
//! selection"). A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::geom::Rect;
use gloria::host::ScriptedResponse;
use gloria::input::SelectionEnd::{End, Start};

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.load_html(&format!("<!doctype html>{PLAIN}<style>p{{margin:0}}input,textarea{{border:0;padding:0;font:20px/20px monospace}}</style>{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
fn ends(h: &mut Harness) -> Option<[(f32, f32, f32); 2]> {
    let of = |r: Rect| (r.x, r.y, r.height);
    h.page.selection_ends().map(|e| [of(e.start), of(e.end)])
}
const SELECT: &str = "getSelection().setBaseAndExtent(p.firstChild, 6, p.firstChild, 11)";

#[test]
fn the_ends_of_a_document_selection() {
    let mut h = page("<p id=p>hello world again</p>");
    assert_eq!(ends(&mut h), None);
    js(&mut h, SELECT);
    assert_eq!(ends(&mut h), Some([(60.0, 0.0, 20.0), (110.0, 0.0, 20.0)]));
    // The direction of the selection does not matter.
    js(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 11, p.firstChild, 6)");
    assert_eq!(ends(&mut h), Some([(60.0, 0.0, 20.0), (110.0, 0.0, 20.0)]));
    js(&mut h, "getSelection().collapse(p.firstChild, 2)");
    assert_eq!(ends(&mut h), None);
}

#[test]
fn an_end_at_the_break_of_a_line_is_on_the_line_of_the_text() {
    let mut h = page("<p id=p style='width:50px;word-break:break-all'>abcdefghij</p>");
    js(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 5, p.firstChild, 7)");
    assert_eq!(ends(&mut h).unwrap()[0], (0.0, 20.0, 20.0));
    js(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 2, p.firstChild, 5)");
    assert_eq!(ends(&mut h).unwrap()[1], (50.0, 0.0, 20.0));
}

#[test]
fn the_host_moves_one_end() {
    let mut h = page("<p id=p>hello world again</p><p>second</p>");
    js(&mut h, &format!("{SELECT}; var n = 0; document.addEventListener('selectionchange', () => n++)"));
    h.settle();
    js(&mut h, "n = 0");
    assert_eq!(h.page.move_selection_end(End, 141.0, 10.0), Some(End));
    assert_eq!(js(&mut h, "String(getSelection())"), "world ag");
    assert_eq!(h.page.move_selection_end(Start, 21.0, 10.0), Some(Start));
    assert_eq!(js(&mut h, "String(getSelection())"), "llo world ag");
    h.settle();
    assert_eq!(js(&mut h, "n"), "1");
    assert_eq!(h.page.move_selection_end(End, 31.0, 30.0), Some(End));
    assert_eq!(h.page.selected_text(), "llo world again\n\nsec");
    // An end that goes over the other one becomes the other one.
    js(&mut h, SELECT);
    assert_eq!(h.page.move_selection_end(Start, 141.0, 10.0), Some(End));
    assert_eq!(js(&mut h, "String(getSelection())"), " ag");
    // The selection does not become empty.
    assert_eq!(h.page.move_selection_end(End, 111.0, 10.0), Some(End));
    assert_eq!(js(&mut h, "String(getSelection())"), " ag");
    h.page.clear_selection();
    assert_eq!(h.page.move_selection_end(End, 111.0, 10.0), None);
}

#[test]
fn a_text_control_has_ends_too() {
    let mut h = page("<input id=i style='position:absolute;left:20px;top:40px;width:300px' value='one two three'><p id=p>text</p>");
    js(&mut h, "i.focus(); i.setSelectionRange(4, 7)");
    assert_eq!(ends(&mut h), Some([(60.0, 40.0, 20.0), (90.0, 40.0, 20.0)]));
    assert_eq!(h.page.move_selection_end(End, 151.0, 50.0), Some(End));
    assert_eq!(js(&mut h, "[i.selectionStart, i.selectionEnd].join()"), "4,13");
    assert_eq!(h.page.move_selection_end(End, 41.0, 50.0), Some(Start));
    assert_eq!(js(&mut h, "[i.selectionStart, i.selectionEnd].join()"), "2,4");
    js(&mut h, "i.setSelectionRange(4, 4)");
    assert_eq!(ends(&mut h), None);
}

#[test]
fn the_ends_go_through_the_zoom_and_the_frames() {
    let mut h = page("<p id=p>hello world again</p>");
    js(&mut h, SELECT);
    h.page.set_page_scale(2.0, 100.0, 0.0);
    h.settle();
    // The offset of the visual viewport is 50.
    assert_eq!(ends(&mut h), Some([(20.0, 0.0, 40.0), (120.0, 0.0, 40.0)]));
    h.page.move_selection_end(End, 182.0, 20.0);
    assert_eq!(h.page.selected_text(), "world ag");
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<iframe id=f src=http://other.test/ style='position:absolute;left:100px;top:100px;width:250px;height:100px;border:0'></iframe>")));
    h.net.respond("GET", "http://other.test/", ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<p id=p style='margin:0'>hello world again</p>")));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..6 {
        h.settle();
    }
    h.click(105.0, 105.0);
    h.page.eval_in_frame(0, SELECT).unwrap();
    assert_eq!(ends(&mut h), Some([(160.0, 100.0, 20.0), (210.0, 100.0, 20.0)]));
    h.page.move_selection_end(End, 241.0, 110.0);
    assert_eq!(h.page.selected_text(), "world ag");
}

#[test]
fn an_end_stays_in_the_root_of_its_selection() {
    let mut h = page("<div id=e contenteditable>hello world</div><p style='user-select:none'>not this</p><p>after</p>");
    js(&mut h, "e.focus(); getSelection().setBaseAndExtent(e.firstChild, 6, e.firstChild, 8)");
    h.page.move_selection_end(End, 41.0, 50.0);
    assert!(!h.page.selected_text().contains("after"), "{}", h.page.selected_text());
    js(&mut h, "e.remove()");
    assert_eq!(h.page.move_selection_end(End, 41.0, 10.0), None);
}
