//! `<meta name=viewport>`: the size of the layout viewport and the limits of the scale (docs/browser-design.md,
//! section 7, "The visual viewport"). The numbers of the tables are the ones of Chrome with the emulation of a phone
//! with a screen of 400 by 300 pixels.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::page::{InputEvent, TouchPhase, Viewport};

fn load(tag: Option<&str>, wide: bool, html: &str) -> Harness {
    load_on(5, tag, wide, html)
}
/// The page on a device whose touch screen sees `points` fingers.
fn load_on(points: u32, tag: Option<&str>, wide: bool, html: &str) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(points);
    h.page.set_wide_fallback(wide);
    let tag = tag.map_or(String::new(), |t| format!("<meta id=m name=viewport content='{t}'>"));
    h.page.load_html(&format!("<!doctype html>{tag}{PLAIN}<script>var log = []; addEventListener('resize', () => log.push('w')); visualViewport.addEventListener('resize', () => log.push('v'));</script>{html}"), &format!("{ORIGIN}/"));
    h.settle();
    h
}
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}
const READ: &str = "[innerWidth, innerHeight, visualViewport.scale.toFixed(3)].join(' ')";

#[test]
fn the_tag_gives_the_layout_viewport_and_the_scale() {
    for (tag, wanted) in [
        ("width=device-width, initial-scale=1", "400 300 1.000"),
        ("width=800", "800 600 0.500"),
        ("width=800, initial-scale=1", "800 600 1.000"),
        ("width=200", "200 150 2.000"),
        ("width=200, initial-scale=1", "400 300 1.000"),
        ("initial-scale=2", "200 150 2.000"),
        ("initial-scale=0.5", "800 600 0.500"),
        ("width=device-width, user-scalable=no", "400 300 1.000"),
        ("width=800, user-scalable=no", "800 600 0.500"),
        ("width=device-width, initial-scale=2", "400 300 2.000"),
        // A semicolon is no separator.
        ("width=device-width; initial-scale=1.5", "266 200 1.504"),
        ("width=640px", "640 480 0.625"),
        ("width=640 initial-scale=0.5", "800 600 0.500"),
        ("width=0", "80 60 5.000"),
        ("initial-scale=0", "1600 1200 0.250"),
        ("initial-scale=yes", "400 300 1.000"),
        ("initial-scale=20", "80 60 5.000"),
        ("WIDTH = Device-Width , USER-SCALABLE = NO", "400 300 1.000"),
        ("width=device-width,width=600", "600 450 0.667"),
        ("width=device-height", "300 225 1.333"),
        ("minimum-scale=0.5,width=device-width", "400 300 1.000"),
        ("width=device-width, initial-scale=0.9", "444 333 0.901"),
        ("initial-scale=1, minimum-scale=3", "133 100 3.008"),
        // Without a width, the fallback of the host counts.
        ("width=abc", "400 300 1.000"),
        ("width=-5", "400 300 1.000"),
        ("width 640", "400 300 1.000"),
        ("", "400 300 1.000"),
    ] {
        let mut h = load(Some(tag), false, "");
        assert_eq!(js(&mut h, READ), wanted, "{tag}");
        assert_eq!(h.page.viewport().width, 400.0);
    }
}

#[test]
fn the_fallback_of_the_host_is_980_pixels() {
    for tag in [None, Some(""), Some("user-scalable=0"), Some("width=abc"), Some("width 640"), Some("initial-scale=-1")] {
        let mut h = load(tag, true, "");
        assert_eq!(js(&mut h, READ), "980 735 0.408", "{tag:?}");
        assert_eq!(js(&mut h, "[screen.width, matchMedia('(width: 980px)').matches].join()"), "400,true");
    }
    let mut h = load(Some("width=device-width"), true, "");
    assert_eq!(js(&mut h, READ), "400 300 1.000");
    let mut h = load(Some("initial-scale=1"), true, "");
    assert_eq!(js(&mut h, READ), "400 300 1.000");
    // The default of the host is off.
    let mut h = load(None, false, "");
    assert_eq!(js(&mut h, READ), "400 300 1.000");
    h.page.set_wide_fallback(true);
    h.settle();
    assert_eq!(js(&mut h, READ), "980 735 0.408");
}

#[test]
fn the_tag_limits_the_scale() {
    for (tag, min, max) in [
        ("width=device-width", 1.0, 5.0),
        ("width=800", 0.5, 5.0),
        ("width=device-width, user-scalable=no", 1.0, 1.0),
        ("width=device-width, user-scalable=0.5", 1.0, 1.0),
        ("width=device-width, user-scalable=2", 1.0, 5.0),
        ("width=800, user-scalable=no", 0.5, 0.5),
        ("width=device-width, maximum-scale=1", 1.0, 1.0),
        ("width=device-width, maximum-scale=3", 1.0, 3.0),
        ("width=device-width, maximum-scale=10", 1.0, 10.0),
        ("width=2000, maximum-scale=20", 0.25, 10.0),
        ("width=device-width, minimum-scale=10", 5.0, 5.0),
        ("width=device-width, minimum-scale=10, maximum-scale=2", 10.0, 10.0),
        ("width=device-width, minimum-scale=2, maximum-scale=1", 2.0, 2.0),
        // A text without a number is the number 0, which is 0.1 after the limits.
        ("width=800, maximum-scale=x", 0.25, 0.25),
        ("minimum-scale=x, initial-scale=no", 0.1, 5.0),
    ] {
        let h = load(Some(tag), false, "");
        let v = h.page.visual_viewport();
        assert_eq!((v.min_scale, v.max_scale), (min, max), "{tag}");
    }
}

#[test]
fn a_page_without_zoom_keeps_the_fingers() {
    let mut h = load(Some("width=device-width, user-scalable=no"), false, "<div style='height:300px'></div><script>addEventListener('touchmove', () => log.push('m'))</script>");
    for (id, x, phase) in [(1, 100.0, TouchPhase::Start), (2, 200.0, TouchPhase::Start), (2, 300.0, TouchPhase::Move), (2, 350.0, TouchPhase::Move)] {
        h.page.handle_event(InputEvent::Touch { id, x, y: 50.0, phase });
    }
    h.settle();
    assert_eq!(js(&mut h, "log.join('')"), "mm");
    assert_eq!(h.page.visual_viewport().scale, 1.0);
}

#[test]
fn a_script_changes_the_tag() {
    let mut h = load(Some("width=device-width, initial-scale=1"), false, "");
    js(&mut h, "var m = document.querySelector('meta')");
    let step = |h: &mut Harness, code: &str| {
        // A script reads the new size in the same task.
        let now = js(h, &format!("{code}; {READ}"));
        h.settle();
        let later = js(h, READ);
        assert_eq!(now, later, "{code}");
        (later, js(h, "log.splice(0).join('')"))
    };
    let wanted = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(step(&mut h, "m.content = 'width=800'"), wanted("800 600 0.500", "wv"));
    assert_eq!(step(&mut h, "m.content = 'width=device-width'"), wanted("400 300 1.000", "wv"));
    assert_eq!(step(&mut h, "m.content = 'width=device-width, initial-scale=2'"), wanted("400 300 2.000", "v"));
    assert_eq!(step(&mut h, "m.content = 'width=device-width, initial-scale=1'"), wanted("400 300 1.000", "v"));
    // The last tag counts. Without a tag, the page keeps the viewport that it has.
    assert_eq!(step(&mut h, "var n = document.createElement('meta'); n.name = 'viewport'; n.content = 'width=600'; document.head.append(n)"), wanted("600 450 0.667", "wv"));
    assert_eq!(step(&mut h, "m.remove(); n.remove()"), wanted("600 450 0.667", ""));
    // The zoom of the user stays, if the new tag does not give another initial scale.
    let mut h = load(Some("width=device-width, initial-scale=1"), false, "");
    js(&mut h, "var m = document.querySelector('meta')");
    h.page.set_page_scale(2.0, 200.0, 150.0);
    h.settle();
    js(&mut h, "log = []");
    assert_eq!(step(&mut h, "m.content = 'width=800'").0, "800 600 2.000");
    assert_eq!(step(&mut h, "m.content = 'width=800, initial-scale=1'").0, "800 600 1.000");
    assert_eq!(step(&mut h, "m.content = 'width=device-width, user-scalable=no'").0, "400 300 1.000");
}

#[test]
fn the_display_list_of_a_wide_page_fits_the_screen() {
    use gloria::paint::DisplayItem;
    let h = load(Some("width=800"), false, "<div style='height:100px;background:red'></div>");
    assert_eq!(h.page.display_list().items.first(), Some(&DisplayItem::PushTransform { matrix: [0.5, 0.0, 0.0, 0.5, 0.0, 0.0] }));
    let mut h = load(Some("width=800"), false, "<button id=b style='position:absolute;left:600px;top:400px;width:100px;height:100px' onclick=log.push(event.clientX)></button>");
    js(&mut h, "log = []");
    h.click(325.0, 225.0);
    assert_eq!(js(&mut h, "log.join()"), "650");
}

#[test]
fn a_rotation_of_the_device_keeps_the_page_in_the_screen() {
    let mut h = load(Some("width=800"), false, "");
    h.page.set_viewport(Viewport { width: 300.0, height: 400.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!(js(&mut h, READ), "800 1066 0.375");
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!(js(&mut h, READ), "800 600 0.500");
}

#[test]
fn interactive_widget_says_what_the_keyboard_changes() {
    let read = "[innerHeight, visualViewport.height, log.splice(0).join('')].join(' ')";
    for (tag, wanted) in [
        ("width=device-width", "300 100 v"),
        ("width=device-width, interactive-widget=resizes-visual", "300 100 v"),
        ("width=device-width, interactive-widget=resizes-content", "100 100 wv"),
        ("width=device-width, interactive-widget=overlays-content", "300 300 "),
        ("width=device-width, interactive-widget=x", "300 100 v"),
    ] {
        let mut h = load(Some(tag), false, "");
        h.page.set_keyboard_height(200.0);
        h.settle();
        assert_eq!(js(&mut h, read), wanted, "{tag}");
        h.page.set_keyboard_height(0.0);
        h.settle();
        assert_eq!(js(&mut h, "[innerHeight, visualViewport.height].join(' ')"), "300 300");
    }
}

#[test]
fn the_tag_of_a_frame_and_of_a_shadow_tree_do_nothing() {
    let mut h = load(None, false, "<iframe srcdoc=\"<meta name=viewport content='width=800'><p>x\" width=200 height=100 style='border:0'></iframe><div id=d></div><script>document.getElementById('d').attachShadow({ mode: 'open' }).innerHTML = '<meta name=viewport content=\"width=800\">'</script>");
    h.settle();
    assert_eq!(js(&mut h, READ), "400 300 1.000");
    assert_eq!(js(&mut h, "[frames[0].innerWidth, frames[0].visualViewport.scale].join()"), "200,1");
}

#[test]
fn a_device_without_a_touch_screen_ignores_the_tag() {
    for tag in [None, Some("width=800"), Some("width=200"), Some("initial-scale=2"), Some("width=device-width, user-scalable=no"), Some("width=device-width, minimum-scale=2, maximum-scale=3")] {
        let mut h = load_on(0, tag, true, "");
        assert_eq!(js(&mut h, READ), "400 300 1.000", "{tag:?}");
        assert_eq!(js(&mut h, "log.join('')"), "", "{tag:?}");
        let v = h.page.visual_viewport();
        assert_eq!((v.scale, v.min_scale, v.max_scale), (1.0, 1.0, 5.0), "{tag:?}");
        // A host with a trackpad zooms the page itself.
        h.page.set_page_scale(9.0, 0.0, 0.0);
        h.settle();
        assert_eq!(js(&mut h, READ), "400 300 5.000", "{tag:?}");
        h.page.set_page_scale(0.1, 0.0, 0.0);
        h.settle();
        assert_eq!(js(&mut h, READ), "400 300 1.000", "{tag:?}");
    }
    assert_eq!(js(&mut load_on(1, Some("width=800"), true, ""), READ), "800 600 0.500", "one point is sufficient");
    assert_eq!(js(&mut load_on(1, None, true, ""), READ), "980 735 0.408");
    // The keyboard of such a device makes only the visual viewport lower.
    let mut h = load_on(0, Some("interactive-widget=resizes-content"), true, "");
    h.page.set_keyboard_height(200.0);
    h.settle();
    assert_eq!(js(&mut h, "[innerHeight, visualViewport.height].join()"), "300,100");
}

#[test]
fn a_change_of_the_touch_points_applies_the_tag_again() {
    let mut h = load_on(0, Some("width=800"), true, "");
    let set = |h: &mut Harness, points: u32| {
        h.page.set_touch_points(points);
        h.settle();
        (js(h, READ), js(h, "log.splice(0).join('')"))
    };
    let wanted = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(set(&mut h, 5), wanted("800 600 0.500", "wv"));
    assert_eq!(set(&mut h, 2), wanted("800 600 0.500", ""));
    assert_eq!(set(&mut h, 0), wanted("400 300 1.000", "wv"));
    // The page keeps the tag that a script writes while the device has no touch screen. The zoom of the user stays.
    h.page.set_page_scale(2.0, 0.0, 0.0);
    h.settle();
    js(&mut h, "document.querySelector('meta').content = 'width=600, initial-scale=1'");
    h.settle();
    assert_eq!(js(&mut h, READ), "400 300 2.000");
    h.page.set_page_scale(1.0, 0.0, 0.0);
    h.settle();
    js(&mut h, "log = []");
    assert_eq!(set(&mut h, 1), wanted("600 450 1.000", "w"));
}
