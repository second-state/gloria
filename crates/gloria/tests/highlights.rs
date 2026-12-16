//! The CSS Custom Highlight API: `Highlight`, `CSS.highlights`, and `::highlight()`. The page `highlights.html` of
//! `gloria-ref/tests/chrome` compares the interfaces and the computed values with Chrome.

mod common;

use common::{harness, Harness};
use gloria::geom::{Color, Rect};
use gloria::paint::DisplayItem;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The functions of the pages: a range of one text node, and a highlight of the registry.
const LIB: &str = "<!DOCTYPE html><style>body { margin: 0; font-size: 10px; line-height: 10px } ::highlight(y) { background-color: #ff0 } ::highlight(r) { color: #f00 } ::highlight(g) { color: #0f0; background-color: #0ff }</style>
    <script>const $ = (s) => document.querySelector(s); const R = (n, a, b) => { const r = new Range(); r.setStart(n, a); r.setEnd(n, b); return r };
    const H = (name, ...r) => { const h = new Highlight(...r); CSS.highlights.set(name, h); return h };</script>";

const YELLOW: Color = Color { r: 255, g: 255, b: 0, a: 255 };

/// The rectangles with a color.
fn rects(h: &mut Harness, color: Color) -> Vec<Rect> {
    h.settle();
    let items = &h.page.display_list().items;
    items.iter().filter_map(|i| matches!(i, DisplayItem::Rect { color: c, .. } if *c == color).then(|| rect_of(i))).collect()
}

fn rect_of(i: &DisplayItem) -> Rect {
    match i {
        DisplayItem::Rect { rect, .. } => *rect,
        _ => unreachable!(),
    }
}

/// The text items with their colors and the clips around them.
fn texts(h: &mut Harness) -> Vec<String> {
    h.settle();
    let mut clips = Vec::new();
    let mut out = Vec::new();
    for i in &h.page.display_list().items {
        match i {
            DisplayItem::PushClip { rect, .. } => clips.push(*rect),
            DisplayItem::PopClip => {
                clips.pop();
            }
            DisplayItem::Text { text, color, .. } => {
                let clip = clips.last().map_or(String::new(), |r| format!(" {}..{}", r.x, r.right()));
                out.push(format!("{text} {:02x}{:02x}{:02x}{clip}", color.r, color.g, color.b));
            }
            _ => {}
        }
    }
    out
}

#[test]
fn a_highlight_paints_the_text_of_its_ranges() {
    let mut h = harness(&format!("{LIB}<p>abcdefghij</p>"));
    assert!(rects(&mut h, YELLOW).is_empty());
    js(&mut h, "window.h = H('y', R($('p').firstChild, 2, 5))");
    assert_eq!(rects(&mut h, YELLOW), [Rect::new(10.0, 10.0, 15.0, 10.0)]);
    js(&mut h, "h.add(R($('p').firstChild, 7, 8))");
    assert_eq!(rects(&mut h, YELLOW).len(), 2);
    // Two ranges that overlap are one part.
    js(&mut h, "h.add(R($('p').firstChild, 4, 9))");
    assert_eq!(rects(&mut h, YELLOW), [Rect::new(10.0, 10.0, 35.0, 10.0)]);
    js(&mut h, "CSS.highlights.delete('y')");
    assert!(rects(&mut h, YELLOW).is_empty());
    js(&mut h, "CSS.highlights.set('y', h); h.clear()");
    assert!(rects(&mut h, YELLOW).is_empty());
}

#[test]
fn a_highlight_follows_its_ranges_and_the_styles() {
    let mut h = harness(&format!("{LIB}<p>abcdefghij</p>"));
    js(&mut h, "window.r = R($('p').firstChild, 2, 5); H('y', r); H('later', r)");
    assert_eq!(rects(&mut h, YELLOW)[0].x, 10.0);
    js(&mut h, "r.setStart($('p').firstChild, 1)");
    assert_eq!(rects(&mut h, YELLOW), [Rect::new(5.0, 10.0, 20.0, 10.0)]);
    js(&mut h, "$('p').firstChild.insertData(0, 'xx')");
    assert_eq!(rects(&mut h, YELLOW), [Rect::new(15.0, 10.0, 20.0, 10.0)]);
    js(&mut h, "$('p').className = 'q'; document.head.append(Object.assign(document.createElement('style'), { textContent: '.q::highlight(later) { background-color: #00f }' }))");
    assert_eq!(rects(&mut h, Color::rgb(0, 0, 255)).len(), 1);
    js(&mut h, "$('p').className = ''");
    assert_eq!(rects(&mut h, Color::rgb(0, 0, 255)).len(), 0);
    js(&mut h, "$('p').remove()");
    assert!(rects(&mut h, YELLOW).is_empty());
}

#[test]
fn the_order_of_the_highlights() {
    let mut h = harness(&format!("{LIB}<p>abcdefghij</p>"));
    js(&mut h, "const t = $('p').firstChild; window.r = H('r', R(t, 2, 6)); window.g = H('g', R(t, 4, 8))");
    let text = |color: &str, clip: &str| format!("abcdefghij {color} {clip}");
    // The highlight that the script set later is on top.
    let later = [text("000000", "-20..10"), text("ff0000", "10..20"), text("00ff00", "20..40"), text("000000", "40..70")];
    assert_eq!(texts(&mut h), later);
    js(&mut h, "r.priority = 1");
    assert_eq!(texts(&mut h), [text("000000", "-20..10"), text("ff0000", "10..30"), text("00ff00", "30..40"), text("000000", "40..70")]);
    js(&mut h, "g.priority = 1");
    assert_eq!(texts(&mut h), later);
}

#[test]
fn a_range_crosses_elements_and_frames() {
    let mut h = harness(&format!("{LIB}<p>ab<b>cd</b></p><div hidden>zz</div><p>ef<i>g\u{1F600}h</i></p>"));
    js(&mut h, "const r = new Range(); r.setStart($('p').firstChild, 1); r.setEnd($('i').firstChild, 3); H('y', r)");
    let found: Vec<f32> = rects(&mut h, YELLOW).iter().map(|r| r.width).collect();
    // The test host gives the emoji the width of two letters.
    assert_eq!(found, [5.0, 10.0, 10.0, 15.0]);
    // A range of another document, of a tree outside of the document, and of nodes without boxes.
    js(
        &mut h,
        "const d = document.implementation.createHTMLDocument(); d.body.append('abc'); const e = document.createElement('p'); e.append('abc');
         CSS.highlights.clear(); H('y', R(d.body.firstChild, 0, 2), R(e.firstChild, 0, 2), R($('div').firstChild, 0, 2), R($('p').firstChild, 1, 1))",
    );
    assert!(rects(&mut h, YELLOW).is_empty());
}

#[test]
fn many_highlights_have_a_limit() {
    let mut h = harness(&format!("{LIB}<div></div>"));
    h.page.set_step_budget(u64::MAX);
    let start = std::time::Instant::now();
    js(
        &mut h,
        "const d = $('div'); d.append('word '.repeat(4000)); for (let i = 0; i < 300; i++) { const b = document.createElement('b'); b.append('x'); d.append(b) }
         const t = d.firstChild; const ranges = []; for (let i = 0; i < 3000; i++) { const r = new Range(); r.setStart(t, i); r.setEnd(d, 250); ranges.push(r) }
         const one = new Highlight(...ranges); for (let i = 0; i < 3000; i++) CSS.highlights.set('n' + i, one); CSS.highlights.set('y', one); CSS.highlights.set('y'.repeat(5000), one)",
    );
    h.settle();
    let time = start.elapsed();
    assert!(time.as_secs() < 20, "{time:?}");
}

#[test]
fn the_highlights_of_a_page_stay_in_a_collection() {
    let mut h = harness(&format!("{LIB}<p>abcdefghij</p>"));
    js(&mut h, "H('y', R($('p').firstChild, 2, 5))");
    h.settle();
    for _ in 0..3 {
        js(&mut h, "{ let s = []; for (let i = 0; i < 200000; i++) s.push({ i }); s.length }");
        h.settle();
    }
    js(&mut h, "$('p').style.color = 'blue'");
    assert_eq!(rects(&mut h, YELLOW).len(), 1);
}
