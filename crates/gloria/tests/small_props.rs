//! Small properties of CSS: `caret-shape`, `caret-animation`, `reading-flow`, `reading-order`, `overlay`, `color-interpolation`,
//! and `-webkit-user-modify`. The expected values are the values of Chrome 159.

mod common;

use common::*;
use gloria::dom::DomTree;
use gloria::geom::Rect;
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The red rectangles of the display list, and true for each one that is below the first text.
fn red(h: &Harness) -> Vec<(Rect, bool)> {
    let items = &h.page.display_list().items;
    let text = items.iter().position(|i| matches!(i, DisplayItem::Text { .. })).unwrap_or(items.len());
    let red = |c: &gloria::geom::Color| (c.r, c.g, c.b) == (255, 0, 0);
    let rects = items.iter().enumerate().filter_map(|(i, item)| match item {
        DisplayItem::Rect { rect, color, .. } if red(color) => Some((*rect, i < text)),
        _ => None,
    });
    rects.collect()
}

#[test]
fn the_caret_has_a_shape() {
    for body in ["<input id=a value=abc>", "<textarea id=a>abc</textarea>", "<div id=a contenteditable>abc</div>"] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<style>#a {{ caret-color: red }}</style>{body}"));
        h.click_id("a");
        h.steps("Home ArrowRight");
        let shape = |h: &mut Harness, shape: &str| {
            eval(h, &format!("document.getElementById('a').style.caretShape = '{shape}'"));
            h.settle();
            let all = red(h);
            assert_eq!(all.len(), 1, "{body} {shape}");
            all[0]
        };
        let (bar, _) = shape(&mut h, "auto");
        assert_eq!((bar.x, bar.width), (10.0, 1.0), "{body}");
        assert_eq!(shape(&mut h, "bar").0, bar);
        // The block has the width of the next character, and it is behind the text.
        assert_eq!(shape(&mut h, "block"), (Rect::new(10.0, bar.y, 10.0, bar.height), true), "{body}");
        assert_eq!(shape(&mut h, "underscore").0, Rect::new(10.0, bar.bottom() - 1.0, 10.0, 1.0), "{body}");
        // After the last character, it has the width of a space.
        h.key("End");
        assert_eq!(shape(&mut h, "block").0, Rect::new(30.0, bar.y, 10.0, bar.height), "{body}");
        h.page.check_incremental().unwrap();
    }
}

#[test]
fn the_caret_of_text_from_right_to_left_covers_the_next_character() {
    for body in ["<input id=a value=\u{5d0}\u{5d1}\u{5d2}>", "<div id=a contenteditable>\u{5d0}\u{5d1}\u{5d2}</div>"] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<style>#a {{ caret-color: red; caret-shape: block; direction: rtl; width: 100px }}</style>{body}"));
        h.click_id("a");
        h.key("Home");
        let all = red(&h);
        assert_eq!(all.iter().map(|(r, _)| (r.x, r.width)).collect::<Vec<_>>(), [(90.0, 10.0)], "{body}");
    }
}

#[test]
fn an_empty_editing_host_shows_the_shape() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>#a {{ caret-color: red; height: 20px }}</style><div id=a contenteditable></div>"));
    h.click_id("a");
    let bar = red(&h)[0].0;
    eval(&mut h, "document.getElementById('a').style.caretShape = 'block'");
    h.settle();
    assert_eq!(red(&h)[0].0, Rect::new(bar.x, bar.y, 10.0, bar.height));
    eval(&mut h, "document.getElementById('a').style.caretShape = 'underscore'");
    h.settle();
    assert_eq!(red(&h)[0].0, Rect::new(bar.x, bar.bottom() - 1.0, 10.0, 1.0));
}

#[test]
fn a_manual_caret_does_not_blink() {
    for body in ["<input id=a value=abc>", "<div id=a contenteditable>abc</div>"] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<style>#a {{ caret-color: red }}</style>{body}"));
        h.click_id("a");
        let seen = |h: &mut Harness| {
            let mut seen = Vec::new();
            for _ in 0..4 {
                h.clock.advance(500.0);
                h.settle();
                seen.push(red(h).len());
            }
            seen
        };
        assert!(seen(&mut h).contains(&0), "{body}");
        eval(&mut h, "document.getElementById('a').style.caretAnimation = 'manual'");
        h.settle();
        assert_eq!(seen(&mut h), [1, 1, 1, 1], "{body}");
        assert_eq!(h.settle().next_timer, None, "{body}");
    }
}

/// The order of the Tab key is the order of Chrome for the same page.
#[test]
fn the_tab_key_follows_the_reading_flow() {
    let mut h = harness(READING);
    h.page.focus_element(None, false);
    let mut order = Vec::new();
    for _ in 0..33 {
        h.key("Tab");
        let n = h.page.focused().expect("a focus");
        order.push(h.page.dom().attr(n, "id").unwrap_or("?").to_string());
    }
    assert_eq!(order.join(" "), "first a3 a2 a1 b3 b1 b2 c3 c2 c1 d2 d1 d3 e2 e3 e1 f3 f1 f2 g4 g3 g1 g2 h3 h4 h2 h1 j1 j2 k2 k1 k3 last");
    let mut back = Vec::new();
    for _ in 0..32 {
        h.key("Shift+Tab");
        back.push(h.page.dom().attr(h.page.focused().unwrap(), "id").unwrap_or("?").to_string());
    }
    back.reverse();
    assert_eq!(back, order[..32]);
    // A change of the property changes the order, also without another layout.
    eval(&mut h, "document.querySelector('.g').style.readingFlow = 'normal'; document.getElementById('first').focus()");
    h.settle();
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("a1")));
    eval(&mut h, "document.querySelector('.g').style.readingFlow = 'source-order'; document.getElementById('a3').style.readingOrder = -1; document.getElementById('first').focus()");
    h.settle();
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("a3")));
    h.page.check_incremental().unwrap();
}

const READING: &str = "<!doctype html><style>html,body{margin:0;font-size:20px}</style><style>.g { display: grid; grid-template-columns: repeat(3, 60px) } .f { display: flex; width: 130px } i { display: block; width: 50px; height: 20px }</style>
<button id=first>.</button>
<div class=g style='reading-flow: grid-rows'><i id=a1 tabindex=0 style='grid-area: 2 / 1'></i><i id=a2 tabindex=0 style='grid-area: 1 / 3'></i><i id=a3 tabindex=0 style='grid-area: 1 / 1'></i></div>
<div class=g style='reading-flow: grid-columns'><i id=b1 tabindex=0 style='grid-area: 2 / 1'></i><i id=b2 tabindex=0 style='grid-area: 1 / 3'></i><i id=b3 tabindex=0 style='grid-area: 1 / 1'></i></div>
<div class=g style='reading-flow: grid-order'><i id=c1 tabindex=0 style='order: 2'></i><i id=c2 tabindex=0 style='order: 1'></i><i id=c3 tabindex=5></i></div>
<div class=f style='reading-flow: flex-visual; flex-flow: row-reverse wrap'><i id=d1 tabindex=0></i><i id=d2 tabindex=0></i><i id=d3 tabindex=0></i></div>
<div class=f style='reading-flow: flex-flow; flex-flow: row-reverse wrap'><i id=e1 tabindex=0 style='order: 1'></i><i id=e2 tabindex=0></i><i id=e3 tabindex=0></i></div>
<div class=f style='reading-flow: flex-visual; flex-flow: wrap-reverse'><i id=f1 tabindex=0></i><i id=f2 tabindex=0></i><i id=f3 tabindex=0></i></div>
<div style='reading-flow: source-order'><i id=g1 tabindex=0 style='reading-order: 2'><button id=g2>.</button></i><i id=g3 tabindex=0></i><i id=g4 tabindex=0 style='reading-order: -1'></i></div>
<div class=f style='reading-flow: flex-visual; flex-direction: row-reverse'><div style='display: contents'><i id=h1 tabindex=0></i><i id=h2 tabindex=0></i></div><i id=h3 tabindex=0><button id=h4>.</button></i></div>
<div class=f style='reading-flow: grid-order'><i id=j1 tabindex=0 style='order: 1'></i><i id=j2 tabindex=0></i></div>
<div class=f style='reading-flow: flex-visual; flex-direction: row-reverse; writing-mode: vertical-rl; width: auto; height: 120px'><i id=k1 tabindex=0 style='writing-mode: horizontal-tb'></i><i id=k2 tabindex=0></i><i id=k3 tabindex=0 style='position: absolute'></i></div>
<button id=last>.</button>";

const LAYER: &str = "<style>dialog, [popover] { width: 100px; height: 40px; border: 0; padding: 0; margin: 50px; inset: 0 auto auto 0; background: red }
.exit { transition: display 100ms allow-discrete, overlay 100ms allow-discrete }
::backdrop { background: rgb(0 0 255 / .5) }</style>
<button id=under style='position: absolute; inset: 0; width: 400px; height: 300px'></button>";

/// The number of rectangles of the backdrop that the page shows.
fn backdrops(h: &Harness) -> usize {
    h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Rect { color, .. } if color.b == 255 && color.r == 0)).count()
}

#[test]
fn a_transition_of_overlay_keeps_a_dialog_in_the_top_layer() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}{LAYER}<div style='width: 60px; height: 60px; overflow: hidden; position: relative; opacity: .9'><dialog id=d class=exit>a</dialog></div>"));
    eval(&mut h, "document.getElementById('d').showModal()");
    h.settle();
    assert_eq!(h.page.hit_test(100.0, 70.0), Some(h.id("d")));
    eval(&mut h, "document.getElementById('d').close()");
    h.settle();
    // It shows above all, with its backdrop, and the user cannot hit it.
    assert_eq!((red(&h).len(), backdrops(&h)), (1, 1));
    assert_eq!(red(&h)[0].0, Rect::new(50.0, 50.0, 100.0, 40.0));
    assert_eq!(h.page.hit_test(100.0, 70.0), Some(h.id("under")));
    assert_eq!(h.page.hit_test(300.0, 200.0), Some(h.id("under")));
    assert_eq!(eval(&mut h, "const d = document.getElementById('d'); String([getComputedStyle(d).overlay, d.matches(':modal'), d.open])"), "auto,false,false");
    // The rest of the document is not inert.
    h.click_id("under");
    assert_eq!(h.page.focused(), Some(h.id("under")));
    h.page.check_incremental().unwrap();
    h.clock.advance(150.0);
    h.settle();
    assert_eq!((red(&h).len(), backdrops(&h)), (0, 0));
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('d')).overlay"), "none");
    // The removal of the node ends all at once.
    eval(&mut h, "{ const d = document.getElementById('d'); d.showModal(); document.body.offsetWidth; d.close(); document.body.offsetWidth; d.remove() }");
    h.settle();
    assert_eq!((red(&h).len(), backdrops(&h)), (0, 0));
    h.page.check_incremental().unwrap();
}

#[test]
fn a_popover_leaves_the_top_layer_after_its_transition() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}{LAYER}<div popover id=p>a</div><div popover=manual id=q class=exit>a</div>"));
    eval(&mut h, "document.getElementById('p').showPopover(); document.getElementById('q').showPopover()");
    h.settle();
    assert_eq!(red(&h).len(), 2);
    eval(&mut h, "document.getElementById('p').hidePopover(); document.getElementById('q').hidePopover()");
    h.settle();
    assert_eq!((red(&h).len(), backdrops(&h)), (1, 1));
    assert_eq!(h.page.hit_test(100.0, 70.0), Some(h.id("under")));
    // It opens again while it leaves, and the old transition does not take it away.
    eval(&mut h, "document.getElementById('q').showPopover()");
    h.settle();
    assert_eq!(h.page.hit_test(100.0, 70.0), Some(h.id("q")));
    h.clock.advance(500.0);
    h.settle();
    assert_eq!(h.page.hit_test(100.0, 70.0), Some(h.id("q")));
    eval(&mut h, "document.getElementById('q').hidePopover()");
    h.settle();
    h.clock.advance(150.0);
    h.settle();
    assert_eq!((red(&h).len(), backdrops(&h)), (0, 0));
    h.page.check_incremental().unwrap();
}

#[test]
fn the_user_edits_an_element_whose_style_permits_it() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<style>#a {{ -webkit-user-modify: read-write }} #b {{ -webkit-user-modify: read-only }}</style><div id=a>abc</div><div contenteditable><p id=b>abc</p></div>"));
    h.click_id("a");
    h.steps("End type:d");
    assert_eq!(eval(&mut h, "document.getElementById('a').textContent"), "abcd");
    h.click_id("b");
    h.text("d");
    assert_eq!(eval(&mut h, "document.getElementById('b').textContent"), "abc");
    eval(&mut h, "document.querySelector('style:last-of-type').remove(); document.querySelectorAll('style').forEach((s) => s.remove())");
    h.settle();
    h.click_id("a");
    h.text("e");
    assert_eq!(eval(&mut h, "document.getElementById('a').textContent"), "abcd");
}
