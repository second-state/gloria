//! Scroll snapping (CSS Scroll Snap 1), smooth scrolling (CSSOM View, section 12), and `overscroll-behavior`.
//! The expected numbers are the ones of Chrome, except where a test says it.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::page::{InputEvent, TouchPhase};

/// The functions of the tests: `at(css, items, offsets, row)` gives the offset after each `scrollTo`.
const START: &str = "<style>.s{width:200px;height:100px;overflow:auto;position:relative}.i{height:80px}
.row{display:flex}.row .i{flex:none;width:150px}</style><div id=root></div><script>
function mk(css, items, row) {
  const d = document.createElement('div');
  d.className = 's' + (row ? ' row' : '');
  d.style.cssText = css;
  d.innerHTML = items.map((c) => `<div class=i style=\"${c}\"></div>`).join('') + '<div style=\"height:60px;flex:none;width:60px\"></div>';
  root.append(d);
  return d;
}
const a = (n) => Array(n).fill('scroll-snap-align:start');
function at(css, items, offsets, row) {
  const d = mk(css, items, row);
  return offsets.map((t) => { d.scrollTo(row ? t : 0, row ? 0 : t); return row ? d.scrollLeft : d.scrollTop; });
}
</script>";

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{START}{html}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[track_caller]
fn same(h: &mut Harness, code: &str, expected: &str) {
    assert_eq!(js(h, &format!("JSON.stringify({code})")), expected, "{code}");
}

/// Goes `ms` milliseconds forward in steps of 10 ms, with a frame for each.
fn run(h: &mut Harness, ms: u32) {
    for _ in 0..ms / 10 {
        h.clock.advance(10.0);
        h.page.pump();
    }
}

#[test]
fn the_values_parse_and_have_the_texts_of_the_standard() {
    let mut h = page("<div id=e></div>");
    for (name, value, specified, computed) in [
        ("scroll-snap-type", "none", "none", "none"),
        ("scroll-snap-type", "x", "x", "x"),
        ("scroll-snap-type", "y mandatory", "y mandatory", "y mandatory"),
        ("scroll-snap-type", "both proximity", "both", "both"),
        ("scroll-snap-type", "inline proximity", "inline", "inline"),
        ("scroll-snap-align", "start start", "start", "start"),
        ("scroll-snap-align", "start end", "start end", "start end"),
        ("scroll-snap-align", "center none", "center none", "center none"),
        ("scroll-snap-stop", "always", "always", "always"),
        ("scroll-padding", "auto", "auto", "auto"),
        ("scroll-padding", "5px 10%", "5px 10%", "5px 10%"),
        ("scroll-padding", "1px 2px 3px 4px", "1px 2px 3px 4px", "1px 2px 3px 4px"),
        ("scroll-padding-inline", "5px auto", "5px auto", "5px auto"),
        ("scroll-padding-block-start", "7px", "7px", "7px"),
        ("scroll-margin", "-5px 2em", "-5px 2em", "-5px 40px"),
        ("scroll-margin-block", "1px 2px", "1px 2px", "1px 2px"),
        ("scroll-margin-inline-end", "3px", "3px", "3px"),
        ("scroll-behavior", "smooth", "smooth", "smooth"),
        ("overscroll-behavior", "none contain", "none contain", "none contain"),
        ("overscroll-behavior", "none none", "none", "none"),
        ("overscroll-behavior-x", "none", "none", "none"),
        ("overscroll-behavior-block", "contain", "contain", "contain"),
    ] {
        same(&mut h, &format!("(e.style.cssText = '', e.style.setProperty('{name}', '{value}'), [e.style.cssText, CSS.supports('{name}', '{value}'), getComputedStyle(e).getPropertyValue('{name}')])"), &format!("[\"{name}: {specified};\",true,\"{computed}\"]"));
    }
    for (name, value) in [
        ("scroll-snap-type", "mandatory"),
        ("scroll-snap-type", "x y"),
        ("scroll-snap-align", "left"),
        ("scroll-padding", "-1px"),
        ("scroll-margin", "10%"),
        ("scroll-margin", "auto"),
        ("scroll-behavior", "instant"),
        ("overscroll-behavior", "smooth"),
    ] {
        same(&mut h, &format!("CSS.supports('{name}', '{value}')"), "false");
    }
    same(&mut h, "(e.style.cssText = 'scroll-padding:1px 2px 3px 4px', [getComputedStyle(e).scrollPaddingTop, getComputedStyle(e).scrollPaddingInlineStart])", r#"["1px","4px"]"#);
}

#[test]
fn a_scroll_ends_at_a_snap_position() {
    let mut h = page("");
    for (code, expected) in [
        ("at('scroll-snap-type:y mandatory', a(5), [0, 10, 39, 40, 41, 100, 300, 1000])", "[0,0,0,0,80,80,320,320]"),
        ("at('scroll-snap-type:y proximity', a(5), [0, 10, 30, 39, 40, 41, 50, 60, 70, 100, 300, 1000])", "[0,0,0,39,40,41,80,80,80,80,320,360]"),
        ("at('scroll-snap-type:y mandatory', Array(5).fill('scroll-snap-align:center'), [0, 10, 60, 100, 110, 1000])", "[0,0,70,70,70,310]"),
        ("at('scroll-snap-type:y mandatory', Array(5).fill('scroll-snap-align:end'), [0, 10, 60, 100, 110, 1000])", "[0,0,60,60,140,300]"),
        ("at('scroll-snap-type:y mandatory;scroll-padding:10px 0 0 0', a(5), [0, 10, 60, 100, 110, 1000])", "[0,0,70,70,70,310]"),
        ("at('scroll-snap-type:y mandatory;scroll-padding:10%', a(5), [0, 10, 60, 100, 110, 1000])", "[0,0,70,70,70,310]"),
        ("at('scroll-snap-type:y mandatory', Array(5).fill('scroll-snap-align:start;scroll-margin:5px'), [0, 10, 60, 100, 110, 1000])", "[0,0,75,75,75,315]"),
        ("at('scroll-snap-type:y mandatory', Array(5).fill('scroll-snap-align:start;scroll-margin-top:-5px'), [0, 10, 60, 100, 110, 1000])", "[5,5,85,85,85,325]"),
        // The axis without snapping, and the axis of the writing mode.
        ("at('scroll-snap-type:x mandatory', a(5), [0, 10, 60])", "[0,10,60]"),
        ("at('scroll-snap-type:block mandatory', a(5), [0, 10, 60])", "[0,0,80]"),
        ("at('scroll-snap-type:x mandatory', a(5), [0, 10, 74, 75, 76, 160, 1000], true)", "[0,0,0,0,150,150,600]"),
        ("at('scroll-snap-type:x mandatory;direction:rtl', a(5), [0, -10, -80, -200, -1000], true)", "[0,0,-150,-150,-600]"),
        // An area that is larger than the view: each offset in it is valid.
        (
            "at('scroll-snap-type:y mandatory', ['scroll-snap-align:start;height:300px', 'scroll-snap-align:start;height:300px', 'scroll-snap-align:start'], [0, 50, 150, 199, 201, 220, 249, 251, 290, 310, 450, 600])",
            "[0,50,150,199,200,200,200,300,300,310,450,600]",
        ),
        (
            "at('scroll-snap-type:y proximity', ['scroll-snap-align:start;height:300px', 'scroll-snap-align:start;height:300px', 'scroll-snap-align:start'], [0, 50, 150, 199, 201, 220, 249, 251, 290, 310, 450, 600])",
            "[0,50,150,199,200,200,249,251,300,310,450,600]",
        ),
        // The transform of the area counts, and a container without areas does not snap.
        ("at('scroll-snap-type:y mandatory', ['', 'scroll-snap-align:start;transform:translateY(20px)', '', '', ''], [0, 10, 60])", "[100,100,100]"),
        ("at('scroll-snap-type:y mandatory', ['', '', '', ''], [0, 10, 60])", "[0,10,60]"),
    ] {
        same(&mut h, code, expected);
    }
}

#[test]
fn the_areas_belong_to_the_nearest_scroll_container() {
    let mut h = page("");
    same(
        &mut h,
        "(() => { const d = mk('scroll-snap-type:y mandatory', []);
        d.innerHTML = '<div style=\"height:80px\"></div><div style=\"overflow:hidden;height:100px\"><div style=\"height:80px;scroll-snap-align:start\"></div></div><div style=\"display:contents\"><div class=i style=\"scroll-snap-align:start\"></div></div><div style=\"height:100px\"></div>';
        d.scrollTo(0, 90); const r = [d.scrollTop]; d.scrollTo(0, 170); r.push(d.scrollTop); return r; })()",
        "[180,180]",
    );
}

#[test]
fn an_area_must_show_after_the_snap() {
    let mut h = page("");
    same(
        &mut h,
        "(() => { const d = mk('scroll-snap-type:both mandatory', []);
        d.innerHTML = '<div style=\"width:600px;height:400px\"><div style=\"position:absolute;left:150px;top:120px;width:50px;height:30px;scroll-snap-align:start\"></div><div style=\"position:absolute;left:300px;top:200px;width:50px;height:30px;scroll-snap-align:start none\"></div></div>';
        return [[0, 0], [100, 180], [290, 190], [400, 300]].map((p) => { d.scrollTo(...p); return [d.scrollLeft, d.scrollTop]; }); })()",
        "[[150,120],[100,200],[290,200],[150,120]]",
    );
}

#[test]
fn a_relative_scroll_snaps_in_its_direction() {
    let mut h = page("");
    same(
        &mut h,
        "(() => { const d = mk('scroll-snap-type:y mandatory', a(5)), r = []; d.scrollTop = 90; r.push(d.scrollTop);
        for (const by of [10, 50, -10, -1, 170]) { d.scrollBy(0, by); r.push(d.scrollTop); } return r; })()",
        "[80,160,240,160,80,240]",
    );
    // `scroll-snap-stop: always` stops a relative scroll, and not a scroll to a position.
    same(
        &mut h,
        "(() => { const stop = 'scroll-snap-align:start;scroll-snap-stop:always', i = 'scroll-snap-align:start';
        const d = mk('scroll-snap-type:y mandatory', [i, i, stop, i, i]), r = [];
        d.scrollBy(0, 290); r.push(d.scrollTop); d.scrollTo(0, 0); r.push(d.scrollTop); d.scrollTo(0, 300); r.push(d.scrollTop); return r; })()",
        "[160,0,320]",
    );
}

#[test]
fn a_change_of_the_layout_keeps_the_area() {
    let mut h = page("");
    js(&mut h, "var d = mk('scroll-snap-type:y mandatory', a(5)); d.scrollTop = 160");
    same(&mut h, "d.scrollTop", "160");
    same(&mut h, "(d.children[0].style.height = '100px', d.scrollTop)", "180");
    // The area goes away: the nearest area follows.
    same(&mut h, "(d.children[2].remove(), d.scrollTop)", "180");
    // The container snaps also without a scroll.
    js(&mut h, "var e = mk('scroll-snap-type:y mandatory', ['', 'scroll-snap-align:start', ''])");
    h.settle();
    same(&mut h, "e.scrollTop", "80");
    h.page.check_incremental().unwrap();
}

#[test]
fn scroll_into_view_uses_the_margins_the_padding_and_the_areas() {
    let mut h = page("");
    same(
        &mut h,
        "(() => { const d = mk('scroll-snap-type:y mandatory', a(5)), r = []; d.children[2].scrollIntoView(); r.push(d.scrollTop);
        d.children[1].scrollIntoView({ block: 'end' }); r.push(d.scrollTop); d.children[4].scrollIntoView({ block: 'nearest' }); r.push(d.scrollTop); return r; })()",
        "[160,80,320]",
    );
    same(
        &mut h,
        "(() => { const d = mk('scroll-padding:10px', Array(5).fill('scroll-margin:3px 0 7px')), r = [];
        for (const b of ['start', 'center', 'end', 'nearest']) { d.scrollTop = 0; d.children[2].scrollIntoView({ block: b }); r.push(d.scrollTop); }
        d.scrollTop = 300; d.children[1].scrollIntoView({ block: 'nearest' }); r.push(d.scrollTop); return r; })()",
        "[147,152,157,147,77]",
    );
    // The fragment of a URL uses the padding of the root element and the margin of the target.
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>html{{scroll-padding-top:50px}}</style><div style='height:1000px'></div><div id=t style='scroll-margin-top:7px;height:2000px'></div>"));
    js(&mut h, "location.hash = 't'");
    h.settle();
    assert_eq!(h.page.scroll_offset().y, 943.0);
}

#[test]
fn a_smooth_scroll_follows_the_clock() {
    let mut h = page("");
    js(&mut h, "var ev = [], d = mk('scroll-behavior:smooth', Array(5).fill('')); d.onscroll = () => ev.push('s'); d.onscrollend = () => ev.push('end ' + d.scrollTop)");
    // `auto` and `scrollTop` use the property; `instant` does not.
    same(&mut h, "(() => { const r = []; d.scrollTo(0, 200); r.push(d.scrollTop); d.scrollTo({ top: 100, behavior: 'instant' }); r.push(d.scrollTop); d.scrollTop = 50; r.push(d.scrollTop); d.scrollBy({ top: 20, behavior: 'auto' }); r.push(d.scrollTop); return r; })()", "[0,100,100,100]");
    assert!(h.page.pump().next_timer.is_some());
    run(&mut h, 60);
    let middle: f64 = js(&mut h, "d.scrollTop").parse().unwrap();
    assert!(middle > 100.0 && middle < 120.0, "{middle}");
    run(&mut h, 600);
    same(&mut h, "[d.scrollTop, ev.filter((x) => x !== 's')]", r#"[120,["end 120"]]"#);
    assert_eq!(h.page.pump().next_timer, None);
    // A container without the property, with the option.
    js(&mut h, "ev = []; var e = mk('', ['height:2000px']); e.onscrollend = () => ev.push('end ' + e.scrollTop); e.scrollTo({ top: 500, behavior: 'smooth' })");
    same(&mut h, "e.scrollTop", "0");
    run(&mut h, 100);
    same(&mut h, "e.scrollTop > 0 && e.scrollTop < 500", "true");
    // Another scroll ends the smooth one.
    js(&mut h, "e.scrollTop = 20");
    run(&mut h, 600);
    same(&mut h, "[e.scrollTop, ev]", r#"[20,["end 20"]]"#);
    // A smooth scroll to the place of now gives no event.
    js(&mut h, "ev = []; e.scrollTo({ top: 20, behavior: 'smooth' })");
    run(&mut h, 300);
    same(&mut h, "ev", "[]");
    // The end of a smooth scroll is a snap position.
    js(&mut h, "var f = mk('scroll-snap-type:y mandatory', a(5)); f.scrollTo({ top: 130, behavior: 'smooth' })");
    run(&mut h, 600);
    same(&mut h, "f.scrollTop", "160");
    // `scrollIntoView` and an element that went away.
    js(&mut h, "var g = mk('scroll-behavior:smooth', Array(5).fill('')); g.children[3].scrollIntoView()");
    same(&mut h, "g.scrollTop", "0");
    run(&mut h, 600);
    same(&mut h, "g.scrollTop", "240");
    js(&mut h, "g.scrollTo(0, 0); g.remove(); g = null");
    h.page.gc();
    run(&mut h, 600);
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn the_viewport_scrolls_smoothly_and_snaps() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>html{{scroll-behavior:smooth;scroll-snap-type:y mandatory}}section{{height:300px;scroll-snap-align:start}}</style><section></section><section></section><section id=t></section><script>var ends = 0; onscrollend = () => ends++</script>"));
    js(&mut h, "scrollTo(0, 200)");
    assert_eq!(js(&mut h, "scrollY"), "0");
    run(&mut h, 800);
    assert_eq!(js(&mut h, "scrollY + ' ' + ends"), "300 1");
    js(&mut h, "location.hash = 't'");
    run(&mut h, 50);
    let y = h.page.scroll_offset().y;
    assert!(y > 300.0 && y < 600.0, "{y}");
    run(&mut h, 800);
    assert_eq!(js(&mut h, "scrollY + ' ' + ends"), "600 2");
}

#[test]
fn the_wheel_and_the_finger_snap_after_the_scroll() {
    let mut h = page("");
    h.page.set_touch_points(1);
    js(&mut h, "var ev = [], d = mk('scroll-snap-type:y mandatory', a(5)); d.onscrollend = () => ev.push(d.scrollTop)");
    h.settle();
    let wheel = |h: &mut Harness, dy: f32| h.page.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy });
    // The container follows the wheel; it snaps in the direction of the wheel when the wheel rests.
    wheel(&mut h, 10.0);
    run(&mut h, 50);
    wheel(&mut h, 10.0);
    same(&mut h, "d.scrollTop", "20");
    run(&mut h, 1000);
    same(&mut h, "[d.scrollTop, ev]", "[80,[80]]");
    wheel(&mut h, -5.0);
    run(&mut h, 1000);
    same(&mut h, "d.scrollTop", "0");
    let touch = |h: &mut Harness, y: f32, phase: TouchPhase| {
        h.page.handle_event(InputEvent::Touch { id: 1, x: 50.0, y, phase });
        run(h, 300);
    };
    js(&mut h, "ev = []");
    touch(&mut h, 90.0, TouchPhase::Start);
    touch(&mut h, 25.0, TouchPhase::Move);
    same(&mut h, "d.scrollTop > 40 && d.scrollTop < 80", "true");
    touch(&mut h, 25.0, TouchPhase::End);
    run(&mut h, 1000);
    same(&mut h, "[d.scrollTop, ev]", "[80,[80]]");
    // The keys scroll the viewport, which has no areas here, and the host moves the viewport of a page with areas.
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>html{{scroll-snap-type:y mandatory}}section{{height:300px;scroll-snap-align:start}}</style><section></section><section></section><section></section>"));
    h.page.scroll_to(0.0, 200.0);
    run(&mut h, 1000);
    assert_eq!(h.page.scroll_offset().y, 300.0);
    h.key("ArrowDown");
    run(&mut h, 1000);
    assert_eq!(h.page.scroll_offset().y, 600.0);
}

#[test]
fn overscroll_behavior_stops_the_chain() {
    let html = |css: &str| format!("<!doctype html>{PLAIN}<div id=o style='width:200px;height:100px;overflow:auto;{css}'><div style='height:150px'></div></div><div style='height:2000px'></div>");
    for (css, dy, moved) in [("", 30.0, 30.0), ("overscroll-behavior:contain", 30.0, 0.0), ("overscroll-behavior-y:none", 30.0, 0.0), ("overscroll-behavior-x:contain", 30.0, 30.0)] {
        let mut h = harness(&html(css));
        h.page.set_touch_points(1);
        h.settle();
        js(&mut h, "o.scrollTop = 50");
        h.page.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy });
        assert_eq!(h.page.scroll_offset().y, moved, "{css}");
        h.page.scroll_to(0.0, 0.0);
        let mut touch = |y: f32, phase: TouchPhase| h.page.handle_event(InputEvent::Touch { id: 1, x: 50.0, y, phase });
        touch(90.0, TouchPhase::Start);
        touch(60.0, TouchPhase::Move);
        touch(40.0, TouchPhase::Move);
        touch(40.0, TouchPhase::End);
        assert_eq!(h.page.scroll_offset().y > 0.0, moved > 0.0, "{css}");
    }
}
