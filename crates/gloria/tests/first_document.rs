//! The first empty document of a page gets its bindings only when something uses it (docs/browser-design.md,
//! section 9, "The bindings are trusted code"). A normal load thus installs the bindings one time.

mod common;

use common::{empty, harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::find::FindOptions;
use gloria::page::{ColorScheme, Contrast, InputEvent, Pump, TouchPhase, Viewport};
use gloria::work;

#[test]
fn a_load_installs_the_bindings_one_time() {
    let before = work::installs();
    let mut h = empty();
    h.page.load_html("<!doctype html><p id=p>text</p><script>document.title = 'x'</script>", &format!("{ORIGIN}/"));
    h.settle();
    assert_eq!(work::installs() - before, 1);
    assert_eq!(h.page.eval("document.title").as_deref(), Ok("x"));
}

#[test]
fn a_navigation_installs_the_bindings_one_time() {
    let before = work::installs();
    let mut h = empty();
    h.page.set_online(false);
    h.page.set_touch_points(2);
    h.net.respond("GET", &format!("{ORIGIN}/login"), ScriptedResponse::html("<!doctype html><form><input name=u></form><script>document.title = navigator.onLine</script>"));
    h.page.navigate(&format!("{ORIGIN}/login"));
    // The pumps before the response show the empty document.
    h.page.pump();
    h.page.display_list();
    h.settle();
    assert_eq!(work::installs() - before, 1);
    assert_eq!(h.page.eval("document.title").as_deref(), Ok("false"));
    assert_eq!(h.page.eval("typeof TouchEvent").as_deref(), Ok("function"));
}

#[test]
fn a_slow_response_installs_the_bindings_one_time() {
    let before = work::installs();
    let mut h = empty();
    let url = format!("{ORIGIN}/slow");
    h.net.respond("GET", &url, ScriptedResponse::html("<!doctype html><p>late</p><script>document.title = 'late'</script>"));
    h.net.hold("GET", &url);
    h.page.navigate(&url);
    // The user touches the screen and the host changes the viewport while the response does not come.
    h.page.set_touch_points(1);
    for i in 0..20 {
        let phase = if i % 2 == 0 { TouchPhase::Start } else { TouchPhase::End };
        h.page.handle_event(InputEvent::Touch { id: 1, x: 20.0, y: 20.0, phase });
        if i == 10 {
            h.page.set_viewport(Viewport { width: 400.0, height: 250.0, device_pixel_ratio: 1.0 });
        }
        h.clock.advance(50.0);
        assert!(h.page.pump().loading);
        h.page.display_list();
    }
    assert_eq!(work::installs() - before, 0);
    h.net.release("GET", &url);
    h.settle();
    assert_eq!(work::installs() - before, 1);
    assert_eq!(h.page.eval("document.title").as_deref(), Ok("late"));
}

#[test]
fn a_script_in_the_empty_document_has_the_bindings() {
    let mut h = empty();
    let before = work::installs();
    let out = h.page.eval("[document.nodeName, document instanceof HTMLDocument, window === self, typeof document.createElement, document.childNodes.length].join(' ')");
    assert_eq!(out.as_deref(), Ok("#document true true function 0"));
    assert_eq!(work::installs() - before, 1);
    // The bindings stay: a second script does not install them again.
    let out = h.page.eval("document.appendChild(document.createElement('html')).appendChild(document.createElement('body')).textContent = 'hi'; document.body.textContent");
    assert_eq!(out.as_deref(), Ok("hi"));
    assert_eq!(work::installs() - before, 1);
    h.settle();
    let out = h.page.eval("document.body.getBoundingClientRect().width > 0");
    assert_eq!(out.as_deref(), Ok("true"));
}

#[test]
fn the_empty_document_has_the_settings_of_the_host() {
    let mut h = empty();
    h.page.set_touch_points(1);
    h.page.set_online(false);
    let out = h.page.eval("[typeof TouchEvent, 'ontouchstart' in window, navigator.onLine].join(' ')");
    assert_eq!(out.as_deref(), Ok("function true false"));
}

#[test]
fn the_empty_document_sees_the_events_after_its_first_script() {
    let mut h = empty();
    assert_eq!(h.page.eval("globalThis.seen = []; addEventListener('offline', e => seen.push(e.type)); 1").as_deref(), Ok("1"));
    h.page.set_online(false);
    assert_eq!(h.page.eval("seen.join()").as_deref(), Ok("offline"));
}

#[test]
fn the_host_can_use_the_empty_document_without_a_script() {
    let before = work::installs();
    let mut h = empty();
    let pump: Pump = h.page.pump();
    assert!(!pump.loading);
    h.page.display_list();
    h.page.set_online(false);
    h.page.set_visible(false);
    h.page.set_visible(true);
    h.page.set_reduced_motion(true);
    h.page.set_color_scheme(ColorScheme::Dark);
    h.page.set_contrast(Contrast::More);
    h.page.set_viewport(Viewport { width: 300.0, height: 200.0, device_pixel_ratio: 2.0 });
    h.page.scroll_by(0.0, 50.0);
    h.page.set_page_scale(2.0, 10.0, 10.0);
    h.page.set_keyboard_height(100.0);
    h.page.find("text", FindOptions::default());
    h.page.select_all();
    h.page.copy();
    h.page.paste();
    let _ = h.page.page_info();
    for _ in 0..10 {
        h.clock.advance(100.0);
        h.page.pump();
        h.page.display_list();
    }
    h.page.handle_event(InputEvent::PointerMove { x: 10.0, y: 10.0 });
    h.down(10.0, 10.0);
    h.up(10.0, 10.0);
    h.key("Tab");
    h.text("a");
    h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 100.0 });
    h.settle();
    h.page.display_list();
    assert_eq!(work::installs() - before, 0, "nothing used the bindings");
    // A script after these events sees an ordinary empty document.
    assert_eq!(h.page.eval("document.childNodes.length").as_deref(), Ok("0"));
}

#[test]
fn a_frame_without_a_source_is_an_empty_document_with_bindings() {
    let mut h = harness("<!doctype html><iframe id=f></iframe>");
    let out = h.page.eval("const d = f.contentDocument; [d.URL, d.readyState, d.body !== null, f.contentWindow.document === d, typeof f.contentWindow.HTMLElement].join(' ')");
    assert_eq!(out.as_deref(), Ok("about:blank complete true true function"));
    let out = h.page.eval("f.contentDocument.body.appendChild(f.contentDocument.createElement('b')).textContent = 'x'; f.contentDocument.body.innerHTML");
    assert_eq!(out.as_deref(), Ok("<b>x</b>"));
}
