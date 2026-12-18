//! `loading="lazy"` of `img` and `iframe` (HTML Standard, "lazy loading attributes"): the page loads such an element
//! when its box is within 1250 px of the viewport and of each scroll container around it, as Chrome does on a fast
//! connection. The viewport of these tests is 400 by 300 pixels.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

/// A GIF image of 10 by 10 pixels.
fn gif() -> ScriptedResponse {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&[10, 0, 10, 0, 0, 0, 0, 0x2C, 0, 0, 0, 0, 10, 0, 10, 0, 0, 2, 1, 0x2C, 0, 0x3B]);
    ScriptedResponse::new(200, "image/gif", &out)
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

/// Loads a document at `/page`. Each path that starts with `/i` is an image, and each other path is a document.
fn load(html: &str, files: &[&str]) -> Harness {
    let mut h = empty();
    for path in files {
        let response = if path.starts_with("/i") { gif() } else { ScriptedResponse::html("<p>frame</p>") };
        h.net.respond("GET", &url(path), response);
    }
    let script = "<script>window.log = []; addEventListener('load', () => log.push('window'));</script>";
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{script}{html}")));
    h.page.navigate(&url("/page"));
    h.settle();
    h
}

/// The paths that the page asked for since the last call, in order.
fn asked(h: &Harness) -> Vec<String> {
    h.net.take_requests().into_iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).filter(|u| u != "/page").collect()
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// An image with a `load` listener that writes its id into `log`.
fn img(id: &str, top: u32) -> String {
    format!("<img id={id} loading=lazy src='/i{id}.gif' style='position:absolute;left:0;top:{top}px;width:10px;height:10px' onload='log.push(this.id)'>")
}

const NONE: [&str; 0] = [];

#[test]
fn images_below_the_fold_wait_for_a_scroll() {
    // The bottom of the viewport is at 300: the margin reaches 1550.
    let html = [img("a", 0), img("b", 1500), img("c", 2000), img("d", 5000), "<div style='height:8000px'></div>".to_string()].concat();
    let mut h = load(&html, &["/ia.gif", "/ib.gif", "/ic.gif", "/id.gif"]);
    assert_eq!(asked(&h), ["/ia.gif", "/ib.gif"]);
    assert_eq!(eval(&mut h, "return log"), r#"["window","a","b"]"#);
    // An image that waits is not complete, and it has no current source (as in Chrome).
    let facts = "const c = document.getElementById('c'); return [c.loading, c.complete, c.naturalWidth, c.currentSrc];";
    assert_eq!(eval(&mut h, facts), r#"["lazy",false,0,""]"#);
    // A scroll of the user moves the margin to 2050.
    h.page.scroll_to(0.0, 500.0);
    h.settle();
    assert_eq!(asked(&h), ["/ic.gif"]);
    assert_eq!(eval(&mut h, facts), r#"["lazy",true,10,"http://portal.test/ic.gif"]"#);
    // A scroll of a script.
    eval(&mut h, "scrollTo(0, 3500); return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/id.gif"]);
    assert_eq!(eval(&mut h, "return log"), r#"["window","a","b","c","d"]"#);
}

#[test]
fn a_scroll_back_and_a_small_scroll_load_nothing_again() {
    let html = [img("a", 0), img("b", 3000), "<div style='height:8000px'></div>".to_string()].concat();
    let mut h = load(&html, &["/ia.gif", "/ib.gif"]);
    assert_eq!(asked(&h), ["/ia.gif"]);
    for y in [10.0, 20.0, 400.0, 0.0] {
        h.page.scroll_to(0.0, y);
        h.settle();
    }
    assert_eq!(asked(&h), NONE);
    h.page.scroll_to(0.0, 1500.0);
    h.settle();
    h.page.scroll_to(0.0, 0.0);
    h.settle();
    assert_eq!(asked(&h), ["/ib.gif"]);
}

#[test]
fn the_load_event_of_the_document_does_not_wait_for_a_lazy_image() {
    let mut h = empty();
    h.net.respond("GET", &url("/ia.gif"), gif());
    h.net.respond("GET", &url("/ie.gif"), gif());
    h.net.hold("GET", &url("/ia.gif"));
    let html = format!("<!doctype html>{PLAIN}<script>window.log = []; addEventListener('load', () => log.push('window'));</script>{}{}<img id=e src='/ie.gif' onload='log.push(this.id)'>", img("a", 0), img("far", 9000));
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&html));
    h.page.navigate(&url("/page"));
    h.settle();
    // The lazy image in the viewport loads, and the document does not wait for it (as in Chrome). The far image does not load.
    assert_eq!(asked(&h), ["/ie.gif", "/ia.gif"]);
    assert_eq!(eval(&mut h, "return [document.readyState, log]"), r#"["complete",["e","window"]]"#);
    h.net.release("GET", &url("/ia.gif"));
    h.settle();
    assert_eq!(eval(&mut h, "return log"), r#"["e","window","a"]"#);
}

#[test]
fn a_change_to_eager_starts_the_load() {
    let html = [img("a", 4000), "<div style='height:8000px'></div>".to_string()].concat();
    let mut h = load(&html, &["/ia.gif", "/inew.gif"]);
    assert_eq!(asked(&h), NONE);
    // `decode()` waits for the load, as in Chrome: it does not start the load.
    eval(&mut h, "const a = document.getElementById('a'); a.decode().then(() => log.push('decoded')); return 0;");
    h.settle();
    assert_eq!(asked(&h), NONE);
    assert_eq!(eval(&mut h, "const a = document.getElementById('a'); a.loading = 'eager'; return [a.loading, a.getAttribute('loading')]"), r#"["eager","eager"]"#);
    h.settle();
    assert_eq!(asked(&h), ["/ia.gif"]);
    assert_eq!(eval(&mut h, "return [log, document.getElementById('a').complete]"), r#"[["window","a","decoded"],true]"#);
    // An invalid value is the eager state.
    assert_eq!(eval(&mut h, "const a = document.getElementById('a'); a.setAttribute('loading', 'soon'); return a.loading"), r#""eager""#);
    // An element without a box never loads while it is lazy, also outside of the document (as in Chrome).
    eval(&mut h, "window.n = new Image(); n.loading = 'lazy'; n.onload = () => log.push('new'); n.src = '/inew.gif'; return 0;");
    h.settle();
    assert_eq!(asked(&h), NONE);
    eval(&mut h, "n.loading = 'eager'; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/inew.gif"]);
    assert_eq!(eval(&mut h, "return log"), r#"["window","a","decoded","new"]"#);
}

#[test]
fn an_element_without_a_box_does_not_load() {
    let html = "<img id=a loading=lazy src='/ia.gif' style='display:none' onload='log.push(this.id)'>\
        <div id=box style='display:none'><img id=b loading=lazy src='/ib.gif' onload='log.push(this.id)'></div>\
        <img id=c loading=lazy src='/ic.gif' style='visibility:hidden' onload='log.push(this.id)'>";
    let mut h = load(html, &["/ia.gif", "/ib.gif", "/ic.gif"]);
    // A box that does not show still has a place.
    assert_eq!(asked(&h), ["/ic.gif"]);
    eval(&mut h, "document.getElementById('a').style.display = 'inline'; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/ia.gif"]);
    eval(&mut h, "document.getElementById('box').style.display = 'block'; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/ib.gif"]);
}

#[test]
fn a_new_source_of_a_lazy_image_waits_too() {
    let html = [img("a", 0), img("b", 4000), "<div style='height:8000px'></div>".to_string()].concat();
    let mut h = load(&html, &["/ia.gif", "/ib.gif", "/ia2.gif", "/ib2.gif"]);
    assert_eq!(asked(&h), ["/ia.gif"]);
    eval(&mut h, "document.getElementById('a').src = '/ia2.gif'; document.getElementById('b').src = '/ib2.gif'; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/ia2.gif"]);
    // An image that the page has shows at once, also far below.
    eval(&mut h, "document.getElementById('b').src = '/ia.gif'; return 0;");
    h.settle();
    assert_eq!(asked(&h), NONE);
    assert_eq!(eval(&mut h, "return [document.getElementById('b').complete, log]"), r#"[true,["window","a","a","b"]]"#);
}

#[test]
fn a_scroll_container_has_a_margin_too() {
    let html = "<div id=s style='overflow:auto;height:100px;width:100px'>\
        <div style='height:1200px'></div><img id=a loading=lazy src='/ia.gif' style='display:block;width:10px;height:10px'>\
        <div style='height:3000px'></div><img id=b loading=lazy src='/ib.gif' style='display:block;width:10px;height:10px'></div>\
        <div style='overflow:hidden;height:100px;width:100px'>\
        <img id=c loading=lazy src='/ic.gif' style='display:block;margin-left:1500px;width:10px;height:10px'></div>";
    let mut h = load(html, &["/ia.gif", "/ib.gif", "/ic.gif"]);
    // `a` is at 1200 in a box of 100 pixels. `b` is at 4210. `c` is within the margin of the viewport, but not
    // within the margin of the box that clips it.
    assert_eq!(asked(&h), ["/ia.gif"]);
    eval(&mut h, "document.getElementById('s').scrollTop = 3000; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/ib.gif"]);
}

#[test]
fn a_scroll_container_in_a_scroll_container() {
    let html = "<div id=o style='overflow:auto;height:100px;width:100px'><div style='height:3000px'></div>\
        <div id=i style='overflow:auto;height:100px'><div style='height:2000px'></div>\
        <img id=a loading=lazy src='/ia.gif' style='display:block;width:10px;height:10px'><div style='height:3000px'></div></div>\
        <div style='height:3000px'></div></div>";
    let mut h = load(html, &["/ia.gif"]);
    // The image is at 50 in the inner box, and the inner box is at 3000 in the outer box.
    eval(&mut h, "document.getElementById('i').scrollTop = 1950; return 0;");
    h.settle();
    assert_eq!(asked(&h), NONE);
    eval(&mut h, "document.getElementById('o').scrollTop = 2900; return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/ia.gif"]);
}

#[test]
fn frames_load_near_the_viewport() {
    let html = "<iframe id=f loading=lazy src='/f' style='position:absolute;top:5000px' onload='log.push(this.id)'></iframe>\
        <iframe id=g loading=lazy src='/g' onload='log.push(this.id)'></iframe>\
        <iframe id=h src='/h' onload='log.push(this.id)'></iframe><div style='height:8000px'></div>\
        <iframe id=s loading=lazy srcdoc='<p>text' style='position:absolute;top:5000px'></iframe>";
    let mut h = load(html, &["/f", "/g", "/h"]);
    let mut first = asked(&h);
    first.sort();
    assert_eq!(first, ["/g", "/h"]);
    // The frame that waits has its first document, and its element gets no `load` event (as in Chrome).
    let state = "const f = document.getElementById('f'); return [f.loading, f.contentDocument.URL, document.readyState, log.includes('f')]";
    assert_eq!(eval(&mut h, state), r#"["lazy","about:blank","complete",false]"#);
    // A frame with `srcdoc` does not wait (as in Chrome).
    assert_eq!(eval(&mut h, "return document.getElementById('s').contentDocument.body.textContent"), r#""text""#);
    assert_eq!(eval(&mut h, "const h = document.getElementById('h'); return [h.loading, (h.loading = 'bad', h.loading)]"), r#"["auto","auto"]"#);
    h.page.scroll_to(0.0, 4000.0);
    h.settle();
    assert_eq!(asked(&h), ["/f"]);
    assert_eq!(eval(&mut h, "return [log.at(-1), document.getElementById('f').contentDocument.URL]"), r#"["f","http://portal.test/f"]"#);
}

#[test]
fn a_frame_that_goes_away_before_its_load_does_not_load() {
    let html = "<iframe id=f loading=lazy src='/f' style='position:absolute;top:5000px'></iframe>\
        <iframe id=g loading=lazy src='/g' style='position:absolute;top:5000px'></iframe><div style='height:8000px'></div>";
    let mut h = load(html, &["/f", "/g"]);
    assert_eq!(asked(&h), NONE);
    eval(&mut h, "document.getElementById('f').remove(); return 0;");
    h.settle();
    h.page.scroll_to(0.0, 4000.0);
    h.settle();
    assert_eq!(asked(&h), ["/g"]);
    // An element that comes back near the viewport loads.
    eval(&mut h, "window.f = document.createElement('iframe'); f.loading = 'lazy'; f.src = '/f'; document.body.prepend(f); return 0;");
    h.settle();
    assert_eq!(asked(&h), NONE);
    eval(&mut h, "scrollTo(0, 0); return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/f"]);
}

#[test]
fn a_frame_keeps_its_checks_when_its_load_starts_later() {
    let html = "<iframe id=f loading=lazy src='file:///etc/hosts' style='position:absolute;top:5000px'></iframe><div style='height:8000px'></div>";
    let mut h = load(html, &[]);
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::FrameBlocked { .. })));
    h.page.scroll_to(0.0, 4000.0);
    h.settle();
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::FrameBlocked { url, .. } if url == "file:///etc/hosts")));
    assert_eq!(asked(&h), NONE);
}
