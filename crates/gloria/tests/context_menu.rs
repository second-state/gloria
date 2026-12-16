//! The long press, the `contextmenu` event, and the facts that the host gets for its menu (docs/browser-design.md,
//! section 7, "The context menu"), with the attack tests.
//!
//! A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::{Clock, ScriptedResponse};
use gloria::input::{ContextMenu, MenuSource};
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, Key, Modifiers, PointerButton, TouchPhase};

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const LOG: &str = "<style>p{margin:0}</style><script>var log = []; const $ = (id) => document.getElementById(id); const take = () => log.splice(0).join(' ');
    for (const k of ['pointerdown', 'pointerup', 'pointercancel', 'touchstart', 'touchmove', 'touchend', 'touchcancel', 'mousedown', 'click', 'contextmenu', 'dragstart', 'dragover', 'drop', 'dragend'])
      document.addEventListener(k, () => log.push(k));</script>";

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.page.load_html(&format!("<!doctype html>{PLAIN}{LOG}{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h.page.take_events();
    h
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
fn finger(h: &mut Harness, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id: 1, x, y, phase });
    h.settle();
}
fn wait(h: &mut Harness, ms: f64) {
    h.clock.advance(ms);
    h.settle();
}
fn hold(h: &mut Harness, x: f32, y: f32) {
    finger(h, x, y, TouchPhase::Start);
    wait(h, 501.0);
    // The first `pump` after the time waits for an `End` that is late.
    wait(h, 16.0);
}
fn press(h: &mut Harness, x: f32, y: f32) {
    let button = PointerButton::Secondary;
    h.page.handle_event(InputEvent::PointerDown { x, y, button });
    h.page.handle_event(InputEvent::PointerUp { x, y, button });
    h.settle();
}
fn menus(h: &mut Harness) -> Vec<ContextMenu> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::ContextMenu(m) = e { Some(m) } else { None }).collect()
}
fn menu(h: &mut Harness) -> ContextMenu {
    let mut all = menus(h);
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

#[test]
fn a_long_press_selects_a_word_and_gives_the_host_a_menu() {
    let mut h = page("<p id=p>hello world again</p>");
    finger(&mut h, 70.0, 10.0, TouchPhase::Start);
    let next = h.page.pump().next_timer.expect("the page wants a call");
    assert!(next <= 501.0, "{next}");
    wait(&mut h, 499.0);
    assert_eq!(js(&mut h, "take()"), "pointerdown touchstart");
    wait(&mut h, 2.0);
    assert_eq!(js(&mut h, "take()"), "");
    wait(&mut h, 16.0);
    assert_eq!(js(&mut h, "take()"), "contextmenu");
    assert_eq!(js(&mut h, "String(getSelection())"), "world");
    let m = menu(&mut h);
    assert_eq!(m, ContextMenu { source: MenuSource::Touch, x: 70.0, y: 10.0, link_url: None, link_text: String::new(), image_url: None, selected_text: "world".into(), editable: false, password: false });
    finger(&mut h, 70.0, 10.0, TouchPhase::End);
    wait(&mut h, 1000.0);
    assert_eq!(js(&mut h, "take()"), "pointerup touchend", "the release gives no click");
    assert_eq!(js(&mut h, "String(getSelection())"), "world");
    assert!(menus(&mut h).is_empty());
    // The finger can have a small move. The next tap takes the selection away.
    finger(&mut h, 10.0, 10.0, TouchPhase::Start);
    finger(&mut h, 10.0, 10.0, TouchPhase::End);
    assert_eq!(js(&mut h, "String(getSelection())"), "");
}

#[test]
fn the_event_is_a_trusted_pointer_event() {
    let read = "var e; document.addEventListener('contextmenu', (x) => { e = [x.constructor.name, x.type, x.isTrusted, x.bubbles, x.cancelable, x.composed, x.clientX, x.clientY, x.button, x.buttons, x.detail, x.pointerType, x.target.id, active()].join(); })";
    let mut h = page(&format!("<p id=p>hello world again</p><input type=date id=d><script>const active = () => {{ try {{ d.showPicker(); return true; }} catch (e) {{ return e.name; }} }}; {read}</script>"));
    hold(&mut h, 70.0, 10.0);
    assert_eq!(js(&mut h, "e"), "PointerEvent,contextmenu,true,true,true,true,70,10,-1,0,0,touch,p,NotAllowedError");
    finger(&mut h, 70.0, 10.0, TouchPhase::End);
    assert_eq!(js(&mut h, "active()"), "true", "the release is the action of the user");
    press(&mut h, 30.0, 10.0);
    assert_eq!(js(&mut h, "e"), "PointerEvent,contextmenu,true,true,true,true,30,10,2,2,0,mouse,p,true");
}

#[test]
fn a_move_or_a_second_finger_or_a_listener_ends_the_long_press() {
    let mut h = page("<div style='height:1000px'>hello world</div>");
    finger(&mut h, 70.0, 10.0, TouchPhase::Start);
    finger(&mut h, 70.0, 25.0, TouchPhase::Move);
    wait(&mut h, 600.0);
    wait(&mut h, 600.0);
    finger(&mut h, 70.0, 25.0, TouchPhase::End);
    finger(&mut h, 70.0, 10.0, TouchPhase::Start);
    h.page.handle_event(InputEvent::Touch { id: 2, x: 200.0, y: 10.0, phase: TouchPhase::Start });
    wait(&mut h, 600.0);
    wait(&mut h, 600.0);
    h.page.handle_event(InputEvent::Touch { id: 2, x: 200.0, y: 10.0, phase: TouchPhase::End });
    finger(&mut h, 70.0, 10.0, TouchPhase::End);
    js(&mut h, "document.addEventListener('touchstart', (e) => e.preventDefault(), { passive: false })");
    hold(&mut h, 70.0, 10.0);
    finger(&mut h, 70.0, 10.0, TouchPhase::End);
    assert!(!js(&mut h, "take()").contains("contextmenu"));
    assert!(menus(&mut h).is_empty());
}

#[test]
fn a_canceled_event_gives_no_menu_no_selection_and_no_click() {
    let mut h = page("<p>hello world</p><a href=/x>link</a><script>document.addEventListener('contextmenu', (e) => e.preventDefault())</script>");
    for y in [10.0, 30.0] {
        hold(&mut h, 20.0, y);
        finger(&mut h, 20.0, y, TouchPhase::End);
        press(&mut h, 20.0, y);
    }
    assert!(menus(&mut h).is_empty());
    assert_eq!(js(&mut h, "String(getSelection())"), "");
    assert!(!js(&mut h, "take()").contains("click"));
}

#[test]
fn the_facts_of_links_images_and_controls() {
    let mut h = page(
        "<style>a,img,input,textarea{position:absolute;left:0;width:200px;height:20px;border:0;padding:0;font:20px/20px monospace}</style>
         <a href='/a b#c' style='top:0'>link <b>text</b></a>
         <a href=other style='top:20px'><img src='i.png' style='top:0'></a>
         <img src=j.png style='top:40px'>
         <input value='some text' style='top:60px'>
         <input type=password value='secret' style='top:80px'>
         <input readonly value='fixed text' style='top:100px'>
         <div contenteditable style='position:absolute;top:120px;left:0'>rich text</div>
         <div style='position:absolute;top:140px;left:0;width:100px;height:20px'></div>
         <input disabled value='disabled' style='top:160px'>",
    );
    let mut at = |y: f32| {
        hold(&mut h, 60.0, y);
        finger(&mut h, 60.0, y, TouchPhase::End);
        let touch = menus(&mut h).pop();
        wait(&mut h, 1000.0);
        press(&mut h, 60.0, y);
        let mouse = menu(&mut h);
        assert_eq!(mouse.source, MenuSource::Mouse);
        if let Some(t) = &touch {
            assert_eq!((&t.link_url, &t.link_text, &t.image_url, t.editable, t.password), (&mouse.link_url, &mouse.link_text, &mouse.image_url, mouse.editable, mouse.password));
        }
        (touch, mouse)
    };
    let url = |s: &str| Some(format!("{ORIGIN}{s}"));
    let m = at(10.0).0.unwrap();
    assert_eq!((m.link_url, m.link_text.as_str(), m.image_url, m.selected_text.as_str(), m.editable), (url("/a%20b#c"), "link text", None, "", false));
    let m = at(30.0).0.unwrap();
    assert_eq!((m.link_url, m.image_url), (url("/other"), url("/i.png")));
    let m = at(50.0).0.unwrap();
    assert_eq!((m.link_url, m.image_url), (None, url("/j.png")));
    let m = at(70.0).0.unwrap();
    assert_eq!((m.selected_text.as_str(), m.editable, m.password), ("text", true, false));
    let m = at(90.0).0.unwrap();
    assert_eq!((m.selected_text.as_str(), m.editable, m.password), ("", true, true));
    let m = at(110.0).0.unwrap();
    assert_eq!((m.selected_text.as_str(), m.editable), ("text", false));
    let m = at(130.0).0.unwrap();
    assert_eq!((m.selected_text.as_str(), m.editable), ("text", true));
    // Nothing is there: a finger gives no menu, and the mouse gives the menu of the page.
    let (touch, mouse) = at(150.0);
    assert_eq!(touch, None);
    assert_eq!((mouse.link_url, mouse.image_url, mouse.editable), (None, None, false));
    assert_eq!(at(170.0).0, None);
}

#[test]
fn user_select_and_touch_callout_have_their_effect() {
    let mut h = page("<p style='user-select:none'>hello world</p><p style='-webkit-touch-callout:none'><a href=/x>link text</a> and more</p>");
    let mut at = |x: f32, y: f32| {
        hold(&mut h, x, y);
        finger(&mut h, x, y, TouchPhase::End);
        (menus(&mut h).pop(), js(&mut h, "String(getSelection())"))
    };
    assert_eq!(at(20.0, 10.0), (None, String::new()));
    assert_eq!(at(20.0, 30.0), (None, String::new()));
    let (m, text) = at(160.0, 30.0);
    assert_eq!((m.unwrap().selected_text.as_str(), text.as_str()), ("more", "more"), "the property is for links and images");
    // The mouse does not read the property.
    press(&mut h, 20.0, 30.0);
    assert!(menu(&mut h).link_url.is_some());
    assert_eq!(js(&mut h, "[CSS.supports('-webkit-touch-callout', 'none'), CSS.supports('-webkit-touch-callout', 'x'), getComputedStyle(document.querySelector('a')).webkitTouchCallout].join()"), "true,false,none");
}

#[test]
fn a_move_after_the_long_press_extends_the_selection() {
    let mut h = page("<p>hello world again</p><input style='border:0;padding:0' value='one two three'>");
    hold(&mut h, 70.0, 10.0);
    finger(&mut h, 130.0, 10.0, TouchPhase::Move);
    assert_eq!(js(&mut h, "String(getSelection())"), "world again");
    finger(&mut h, 10.0, 10.0, TouchPhase::Move);
    assert_eq!(js(&mut h, "String(getSelection())"), "hello world");
    finger(&mut h, 10.0, 10.0, TouchPhase::End);
    // The release ends the move: the mouse does not change the selection.
    h.moved(130.0, 10.0);
    assert_eq!(js(&mut h, "String(getSelection())"), "hello world");
    assert_eq!(h.page.scroll_offset().y, 0.0);
    hold(&mut h, 50.0, 30.0);
    finger(&mut h, 100.0, 30.0, TouchPhase::Move);
    finger(&mut h, 100.0, 30.0, TouchPhase::End);
    assert_eq!(h.page.selected_text(), "two th");
}

#[test]
fn a_press_on_the_selection_keeps_it() {
    let mut h = page("<p id=p>hello world again</p>");
    js(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 2, p.firstChild, 13)");
    hold(&mut h, 70.0, 10.0);
    finger(&mut h, 70.0, 10.0, TouchPhase::End);
    assert_eq!(menu(&mut h).selected_text, "llo world a");
    press(&mut h, 70.0, 10.0);
    assert_eq!(menu(&mut h).selected_text, "llo world a");
    press(&mut h, 160.0, 10.0);
    assert_eq!(menu(&mut h).selected_text, "", "a press outside of the selection takes it away");
}

#[test]
fn a_right_press_moves_the_caret_into_a_control() {
    let mut h = page("<input id=i style='border:0;padding:0' value='one two three'>");
    press(&mut h, 41.0, 10.0);
    assert_eq!(js(&mut h, "[document.activeElement.id, i.selectionStart, i.selectionEnd].join()"), "i,4,4");
    assert!(menu(&mut h).editable);
    js(&mut h, "i.setSelectionRange(2, 8)");
    press(&mut h, 41.0, 10.0);
    assert_eq!(menu(&mut h).selected_text, "e two ");
}

#[test]
fn the_context_menu_key() {
    let mut h = page("<button id=b style='position:absolute;left:50px;top:60px;width:100px;height:40px'>b</button><input id=i value='some text' style='position:absolute;left:50px;top:110px;width:100px;height:20px;border:0;padding:0'><p id=p>hello world</p><script>document.addEventListener('contextmenu', (e) => log.push([e.target.id, e.clientX, e.clientY, e.button, e.pointerType].join()))</script>");
    let key = |h: &mut Harness, key: &str, shift: bool| {
        js(h, "take()");
        h.page.handle_event(InputEvent::KeyDown { key: Key::Other(key.into()), modifiers: Modifiers { shift, ..Default::default() } });
        h.settle();
        (js(h, "take()"), menus(h))
    };
    js(&mut h, "b.focus()");
    let (log, m) = key(&mut h, "ContextMenu", false);
    assert_eq!(log, "contextmenu b,100,80,-1,mouse");
    assert_eq!((m[0].source, m[0].x, m[0].y), (MenuSource::Keyboard, 100.0, 80.0));
    js(&mut h, "i.focus(); i.setSelectionRange(2, 2)");
    let (log, m) = key(&mut h, "F10", true);
    assert_eq!(log, "contextmenu i,70,120,-1,mouse");
    assert!(m[0].editable);
    js(&mut h, "i.blur(); getSelection().setBaseAndExtent(p.firstChild, 2, p.firstChild, 4)");
    let (log, m) = key(&mut h, "ContextMenu", false);
    assert_eq!(log, "contextmenu p,20,10,-1,mouse");
    assert_eq!(m[0].selected_text, "ll");
    assert_eq!(key(&mut h, "F10", false), (String::new(), vec![]));
    js(&mut h, "document.addEventListener('keydown', (e) => e.preventDefault())");
    assert_eq!(key(&mut h, "ContextMenu", false), (String::new(), vec![]));
}

#[test]
fn a_long_press_drags_a_draggable_element() {
    let mut h = page("<div id=a draggable=true style='width:100px;height:40px'>drag</div><div id=z style='width:100px;height:40px'></div><div style='height:1000px'></div><script>
        a.addEventListener('dragstart', (e) => e.dataTransfer.setData('text/plain', 'x')); z.addEventListener('dragover', (e) => e.preventDefault()); z.addEventListener('drop', (e) => log.push(e.dataTransfer.getData('text/plain')))</script>");
    hold(&mut h, 20.0, 10.0);
    assert_eq!(js(&mut h, "take()"), "pointerdown touchstart contextmenu");
    assert!(menus(&mut h).is_empty());
    finger(&mut h, 20.0, 60.0, TouchPhase::Move);
    assert_eq!(js(&mut h, "take()"), "touchmove dragstart pointercancel touchcancel dragover");
    finger(&mut h, 22.0, 61.0, TouchPhase::End);
    assert_eq!(js(&mut h, "take()"), "dragover x drop dragend");
    assert_eq!(h.page.scroll_offset().y, 0.0);
    // Without the move, nothing happens. Without the long press, the finger scrolls.
    hold(&mut h, 20.0, 10.0);
    finger(&mut h, 20.0, 10.0, TouchPhase::End);
    h.moved(20.0, 60.0);
    assert!(!js(&mut h, "take()").contains("drag"));
    finger(&mut h, 20.0, 35.0, TouchPhase::Start);
    finger(&mut h, 20.0, 5.0, TouchPhase::Move);
    finger(&mut h, 20.0, 5.0, TouchPhase::End);
    assert!(!js(&mut h, "take()").contains("drag"));
    // The system takes the finger: the operation ends.
    h.page.scroll_by(0.0, -1000.0);
    h.settle();
    hold(&mut h, 20.0, 10.0);
    finger(&mut h, 20.0, 60.0, TouchPhase::Move);
    js(&mut h, "take()");
    finger(&mut h, 20.0, 60.0, TouchPhase::Cancel);
    assert_eq!(js(&mut h, "take()"), "dragend");
}

#[test]
fn a_slider_keeps_the_finger() {
    let mut h = page("<input id=r type=range value=0 style='width:200px;margin:0'>");
    hold(&mut h, 10.0, 8.0);
    finger(&mut h, 150.0, 8.0, TouchPhase::Move);
    finger(&mut h, 150.0, 8.0, TouchPhase::End);
    assert_ne!(js(&mut h, "r.value"), "0");
    assert!(menus(&mut h).is_empty());
}

#[test]
fn the_places_go_through_the_zoom() {
    let mut h = page("<p>hello world again</p><a href=/x>link text</a>");
    h.page.set_page_scale(2.0, 0.0, 0.0);
    h.settle();
    hold(&mut h, 140.0, 20.0);
    finger(&mut h, 140.0, 20.0, TouchPhase::End);
    let m = menu(&mut h);
    assert_eq!((m.x, m.y, m.selected_text.as_str()), (140.0, 20.0, "world"));
}

// ---- Attacks ----

#[test]
fn a_listener_that_removes_or_moves_the_target_gives_no_menu() {
    for attack in [
        "e.target.remove()",
        "document.body.innerHTML = ''",
        "document.body.textContent = 'other text here'",
        "document.documentElement.remove()",
        "e.target.style.display = 'none'",
        // Another link comes below the finger.
        "{ const a = document.createElement('a'); a.href = '/victim'; a.textContent = 'victim'; a.style = 'position:absolute;left:0;top:0;width:400px;height:300px'; document.body.append(a); }",
    ] {
        let mut h = page(&format!("<a id=a href=/x>link text</a><p>hello world</p><script>document.addEventListener('contextmenu', (e) => {{ {attack}; }})</script>"));
        for y in [10.0, 30.0] {
            hold(&mut h, 20.0, y);
            finger(&mut h, 25.0, y, TouchPhase::Move);
            finger(&mut h, 20.0, y, TouchPhase::End);
            press(&mut h, 20.0, y);
            for m in menus(&mut h) {
                assert!(m.link_url.is_none() && m.selected_text.is_empty(), "{attack}: {m:?}");
            }
        }
    }
}

#[test]
fn a_listener_that_navigates_ends_the_gesture() {
    for go in ["location.href = '/next'", "location.reload()", "history.pushState(1, '', '/p')"] {
        let mut h = empty();
        h.page.set_touch_points(5);
        h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<p>hello world</p><script>document.addEventListener('contextmenu', () => {{ {go}; }})</script>")));
        h.net.respond("GET", &format!("{ORIGIN}/next"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}<p draggable=true onclick='log.push(1)'>other text</p>")));
        h.page.navigate(&format!("{ORIGIN}/"));
        h.settle();
        h.settle();
        hold(&mut h, 20.0, 10.0);
        for _ in 0..4 {
            h.settle();
        }
        finger(&mut h, 25.0, 12.0, TouchPhase::Move);
        finger(&mut h, 20.0, 10.0, TouchPhase::End);
        wait(&mut h, 1000.0);
        if go.contains("next") {
            assert_eq!(js(&mut h, "take() + String(getSelection())"), "", "the new document gets nothing of the old gesture");
        }
        h.page.check_incremental().unwrap();
    }
}

#[test]
fn a_listener_of_the_selection_or_of_the_focus_removes_the_target() {
    for (kind, target) in [("selectstart", "<p id=t>hello world</p>"), ("focus", "<input id=t value='hello world' style='border:0'>"), ("focusin", "<div id=t contenteditable>hello world</div>"), ("blur", "<p id=t>hello world</p>")] {
        let mut h = page(&format!("{target}<input id=other style='position:absolute;top:100px'><script>other.focus(); document.addEventListener('{kind}', () => $('t') && $('t').remove(), true)</script>"));
        hold(&mut h, 20.0, 10.0);
        finger(&mut h, 60.0, 10.0, TouchPhase::Move);
        finger(&mut h, 60.0, 10.0, TouchPhase::End);
        assert!(menus(&mut h).iter().all(|m| m.selected_text.is_empty()), "{kind}");
        assert_eq!(js(&mut h, "String(getSelection())"), "", "{kind}");
    }
}

fn two_origins(top: &str, inner: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}<iframe id=f src='{B}/' style='position:absolute;left:100px;top:100px;width:200px;height:100px;border:0'></iframe>{top}")));
    h.net.respond("GET", &format!("{B}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{LOG}{inner}")));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.settle();
    }
    h.page.take_events();
    h
}

#[test]
fn the_link_of_a_frame_of_another_origin_goes_only_to_the_host() {
    let mut h = two_origins(
        "<script>for (const k of ['contextmenu', 'selectstart']) addEventListener(k, (e) => log.push('top'), true)</script>",
        "<a href='/secret?token=1'>secret link</a><p>hello world</p><script>var at; addEventListener('contextmenu', (e) => { at = [e.clientX, e.clientY].join(); })</script>",
    );
    hold(&mut h, 120.0, 110.0);
    finger(&mut h, 120.0, 110.0, TouchPhase::End);
    let m = menu(&mut h);
    assert_eq!((m.link_url.as_deref(), m.x, m.y), (Some("http://b.test/secret?token=1"), 120.0, 110.0));
    assert_eq!(h.page.eval_in_frame(0, "at").unwrap(), "20,10", "the frame sees its own coordinates");
    assert_eq!(js(&mut h, "take()"), "", "the page sees nothing");
    press(&mut h, 120.0, 110.0);
    assert!(menu(&mut h).link_url.is_some());
    // The word in the frame: the commands of the host work in the frame.
    hold(&mut h, 180.0, 130.0);
    finger(&mut h, 180.0, 130.0, TouchPhase::End);
    assert_eq!(menu(&mut h).selected_text, "world");
    assert_eq!(h.page.selected_text(), "world");
    assert_eq!(js(&mut h, "take() + String(getSelection()) + document.activeElement.id"), "f");
}

#[test]
fn a_page_does_not_steal_the_press_of_a_frame() {
    // The page moves the frame below the finger, or the frame away from it, before the time is over.
    for code in ["f.style.left = '0px'", "f.remove()", "f.style.display = 'none'", "f.src = 'about:blank'"] {
        let mut h = two_origins("<p>hello world</p>", "<a href=/secret>secret</a>");
        let (x, y) = if code.contains("left") { (20.0, 110.0) } else { (120.0, 110.0) };
        finger(&mut h, x, y, TouchPhase::Start);
        js(&mut h, code);
        for _ in 0..4 {
            wait(&mut h, 200.0);
        }
        finger(&mut h, x, y, TouchPhase::End);
        assert!(menus(&mut h).iter().all(|m| m.link_url.is_none()), "{code}");
        if code.contains("left") {
            assert_eq!(h.page.eval_in_frame(0, "take()").unwrap(), "");
        }
    }
    // The focus of the frame runs a listener of the page: it removes the frame.
    let mut h = two_origins("<input id=i style='position:absolute;top:250px'><script>i.focus(); i.addEventListener('blur', () => f.remove())</script>", "<p>hello world</p>");
    hold(&mut h, 120.0, 110.0);
    finger(&mut h, 120.0, 110.0, TouchPhase::End);
    assert!(menus(&mut h).is_empty());
}

#[test]
fn a_script_cannot_make_a_menu() {
    let mut h = page("<a id=a href=/x>link</a>");
    js(&mut h, "a.dispatchEvent(new PointerEvent('contextmenu', { bubbles: true, cancelable: true })); a.dispatchEvent(new KeyboardEvent('keydown', { key: 'ContextMenu', bubbles: true })); a.dispatchEvent(new MouseEvent('mousedown', { button: 2, bubbles: true }))");
    h.settle();
    assert!(menus(&mut h).is_empty());
}

#[test]
fn a_late_end_is_a_tap_and_not_a_long_press() {
    let html = "<a id=a href=/next style='position:absolute;left:0;top:0;width:100px;height:40px'>link</a><script>a.onclick = (e) => e.preventDefault()</script>";
    // The frame of the host is slow: it pumps after 700 ms, and then it gives the page the `End` that waited.
    for late in [501.0, 700.0, 5000.0] {
        let mut h = page(html);
        finger(&mut h, 50.0, 20.0, TouchPhase::Start);
        h.clock.advance(late);
        let next = h.page.pump().next_timer.expect("the page wants a call");
        assert!(next > h.clock.now() && next <= h.clock.now() + 16.0, "{next}");
        // More calls at the same time change nothing.
        h.settle();
        finger(&mut h, 50.0, 20.0, TouchPhase::End);
        wait(&mut h, 1000.0);
        assert!(js(&mut h, "take()").ends_with("click"), "{late}");
        assert!(menus(&mut h).is_empty(), "{late}");
    }
    // The `End` comes before the first `pump`.
    let mut h = page(html);
    finger(&mut h, 50.0, 20.0, TouchPhase::Start);
    h.clock.advance(700.0);
    finger(&mut h, 50.0, 20.0, TouchPhase::End);
    wait(&mut h, 1000.0);
    assert!(js(&mut h, "take()").ends_with("click"));
    assert!(menus(&mut h).is_empty());
    // A late `Move` is no long press.
    let mut h = page(html);
    finger(&mut h, 50.0, 20.0, TouchPhase::Start);
    wait(&mut h, 700.0);
    finger(&mut h, 80.0, 20.0, TouchPhase::Move);
    wait(&mut h, 1000.0);
    assert!(menus(&mut h).is_empty());
    // A finger that stays is one, and the mark of one finger does not count for the next one.
    let mut h = page(html);
    for _ in 0..2 {
        finger(&mut h, 50.0, 20.0, TouchPhase::Start);
        wait(&mut h, 700.0);
        assert!(menus(&mut h).is_empty());
        wait(&mut h, 16.0);
        assert_eq!(menu(&mut h).link_url.as_deref(), Some("http://portal.test/next"));
        finger(&mut h, 50.0, 20.0, TouchPhase::End);
        wait(&mut h, 1000.0);
        assert!(!js(&mut h, "take()").contains("click"));
        assert!(menus(&mut h).is_empty());
    }
}
