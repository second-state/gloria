//! CSS Anchor Positioning. The pages `anchor.html` and `anchor-2.html` of `gloria-ref/tests/chrome` compare the
//! rectangles and the computed values with Chrome. These tests have the paint, the scroll offsets, and the limits.

mod common;

use common::{harness, limit, Harness};
use gloria::geom::Color;
use gloria::page::{InputEvent, PointerButton};
use gloria::paint::DisplayItem;
use std::time::Instant;

fn js(h: &mut Harness, code: &str) -> String {
    h.settle();
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The rectangle of an element as text.
fn rect(h: &mut Harness, selector: &str) -> String {
    js(h, &format!("(() => {{ const r = document.querySelector('{selector}').getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join() }})()"))
}

/// The places where the page paints rectangles with a color.
fn painted(h: &mut Harness, color: Color) -> Vec<String> {
    h.settle();
    let rects = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height)),
        _ => None,
    });
    rects.collect()
}

const RED: Color = Color { r: 255, g: 0, b: 0, a: 255 };
const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0; font-size: 10px; line-height: 10px } .a { anchor-name: --a; width: 40px; height: 20px }
    .t { position: absolute; position-anchor: --a; width: 30px; height: 10px; background: #f00 }</style>";

#[test]
fn a_popover_menu_opens_below_its_button() {
    let mut h = harness(&format!(
        "{STYLE}<button id=b popovertarget=m style='position:absolute;left:100px;top:50px;width:60px;height:20px;padding:0;border:0'>menu</button>
         <div id=m popover style='margin:0;border:0;padding:0;width:80px;height:30px;inset:auto;position-area:bottom span-right;position-try-fallbacks:flip-block;background:#f00'></div>"
    ));
    h.page.handle_event(InputEvent::PointerDown { x: 110.0, y: 60.0, button: PointerButton::Primary });
    h.page.handle_event(InputEvent::PointerUp { x: 110.0, y: 60.0, button: PointerButton::Primary });
    assert_eq!(rect(&mut h, "#m"), "100,70,80,30");
    assert_eq!(painted(&mut h, RED), ["100,70,80,30"]);
    h.page.check_incremental().unwrap();
    js(&mut h, "m.hidePopover(); b.style.top = innerHeight - 25 + 'px'; m.showPopover({ source: b })");
    let y = js(&mut h, "innerHeight - 55");
    assert_eq!(rect(&mut h, "#m"), format!("100,{y},80,30"));
    h.page.check_incremental().unwrap();
}

#[test]
fn a_box_follows_the_scroll_container_of_its_anchor() {
    let mut h = harness(&format!(
        "{STYLE}<div id=s style='overflow:scroll;width:200px;height:100px'><div style='height:60px'></div><div class=a></div><div style='height:500px'></div></div>
         <div id=t class=t style='position-area:bottom right'></div><div id=u class=t style='position-area:right;position-visibility:always'></div>"
    ));
    assert_eq!(rect(&mut h, "#t"), "40,80,30,10");
    assert_eq!(painted(&mut h, RED), ["40,80,30,10", "40,65,30,10"]);
    h.page.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy: 30.0 });
    assert_eq!(painted(&mut h, RED), ["40,50,30,10", "40,35,30,10"]);
    h.page.check_incremental().unwrap();
    // The scroll container clips the anchor now: the box does not show, but `position-visibility: always` shows it.
    js(&mut h, "s.scrollTop = 90");
    assert_eq!(painted(&mut h, RED), ["40,-25,30,10"]);
    h.page.check_incremental().unwrap();
}

#[test]
fn a_hidden_box_gets_no_pointer_event() {
    let mut h = harness(&format!(
        "{STYLE}<div id=s style='overflow:hidden;width:200px;height:50px'><div style='height:60px'></div><div class=a></div></div>
         <div id=t class=t style='position-area:top right;height:60px;pointer-events:auto'></div>"
    ));
    // The anchor is below the clip of its container.
    assert_eq!(rect(&mut h, "#t"), "40,0,30,60");
    assert_eq!(js(&mut h, "document.elementFromPoint(50, 10).parentNode.id"), "s");
    js(&mut h, "s.scrollTop = 30");
    assert_eq!(js(&mut h, "document.elementFromPoint(50, 10).id"), "t");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_change_of_a_position_try_rule_moves_the_box() {
    let mut h = harness(&format!(
        "{STYLE}<style id=r></style><div class=a style='margin-left:100px'></div><div id=t class=t style='position-area:top;position-try-fallbacks:--low'></div>"
    ));
    let top = "105,-10,30,10";
    js(&mut h, "r.sheet.insertRule('@position-try --low { position-area: bottom left }')");
    assert_eq!(rect(&mut h, "#t"), "70,20,30,10");
    assert_eq!(js(&mut h, "getComputedStyle(t).positionArea"), "left bottom");
    h.page.check_incremental().unwrap();
    js(&mut h, "r.sheet.cssRules[0].style.positionArea = 'bottom right'");
    assert_eq!(rect(&mut h, "#t"), "140,20,30,10");
    h.page.check_incremental().unwrap();
    js(&mut h, "r.sheet.deleteRule(0)");
    let now = rect(&mut h, "#t");
    assert!(now == top || now == "105,0,30,10", "{now}");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_transition_moves_a_box_to_another_anchor() {
    let mut h = harness(&format!(
        "{STYLE}<div class=a></div><div class=a style='anchor-name:--b;margin-left:100px'></div>
         <div id=t class=t style='left:anchor(--a left);top:anchor(--a bottom);transition:left 100ms linear, top 100ms linear'></div>"
    ));
    assert_eq!(rect(&mut h, "#t"), "0,20,30,10");
    js(&mut h, "t.style.left = 'anchor(--b left)'; t.style.top = 'anchor(--b bottom)'");
    h.settle();
    h.clock.advance(50.0);
    assert_eq!(rect(&mut h, "#t"), "50,30,30,10");
    h.page.check_incremental().unwrap();
    h.clock.advance(100.0);
    assert_eq!(rect(&mut h, "#t"), "100,40,30,10");
}

#[test]
fn a_page_without_anchors_reads_the_values() {
    let mut h = harness("<!DOCTYPE html><div id=t style='position:absolute;top:anchor(top, 7px);left:anchor(left);width:anchor-size(width, 9px)'></div>");
    assert_eq!(js(&mut h, "(() => { const s = getComputedStyle(t); return [s.top, s.width, s.anchorName, s.positionVisibility].join() })()"), "7px,9px,none,anchor-visible");
    for (name, good) in [("position-area: top left", true), ("top: anchor(top)", true), ("padding: anchor-size(width)", false), ("position-try-fallbacks: --x flip-block", true)] {
        assert_eq!(js(&mut h, &format!("CSS.supports('{name}')")), good.to_string(), "{name}");
    }
}

/// The work of the position options and of the search for the anchors has a limit.
#[test]
fn many_anchors_and_many_options_have_a_limit() {
    let start = Instant::now();
    // Each box is an anchor of the next box.
    let chain: String = (0..1500).map(|i| format!("<div class=t style='anchor-name:--c{};position-anchor:--c{i};position-area:right;position-try-fallbacks:flip-inline,flip-block'></div>", i + 1)).collect();
    let mut h = harness(&format!("{STYLE}<div class=a style='anchor-name:--c0'></div>{chain}"));
    assert_eq!(rect(&mut h, "div:nth-of-type(2)"), "40,5,30,10");
    // Boxes in boxes: each level has options that do not fit.
    let depth = 40;
    let open = "<div class=t style='position-area:top left;width:500px;height:500px;anchor-name:--a;position-try-fallbacks:flip-block,flip-inline,flip-start,flip-block flip-inline'>".repeat(depth);
    let mut h = harness(&format!("{STYLE}<div class=a></div>{open}{}", "</div>".repeat(depth)));
    h.settle();
    let fallbacks = vec!["flip-block"; 5000].join(",");
    let mut h = harness(&format!("{STYLE}<div class=a></div><div id=t class=t style='position-area:top;position-try-fallbacks:{fallbacks}'><p>{}</p></div>", "a <b>b</b> ".repeat(3000)));
    h.settle();
    h.page.check_incremental().unwrap();
    assert!(start.elapsed() < limit(60), "{:?}", start.elapsed());
}

/// A box takes its second position option. A script replaces the content, the collector frees the old nodes, and the
/// script reads the new layout in one task.
#[test]
fn the_nodes_of_an_old_layout_can_be_collected() {
    let h = harness(
        "<!doctype html><body></body><script>
        const content = `<div style='position:relative;width:200px;height:100px'><div style='position:absolute;left:60px;top:80px;width:50px;height:20px;anchor-name:--a'></div>
            <div id=p style='position:absolute;position-anchor:--a;width:30px;height:10px;position-area:bottom;position-try-fallbacks:flip-block'></div></div>`;
        const places = new Set();
        for (let i = 0; i < 10; i++) {
            document.body.innerHTML = content;
            let junk;
            for (let k = 0; k < 20000; k++) junk = { k };
            const r = p.getBoundingClientRect();
            places.add(r.x + ' ' + r.y);
        }
        document.title = [...places].join();
        </script>",
    );
    assert_eq!(h.page.title(), "78 78");
}
