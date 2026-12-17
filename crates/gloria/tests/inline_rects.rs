//! The rectangles of an inline element that breaks over lines, and the rectangles of a range (CSSOM View,
//! `getClientRects` and `getBoundingClientRect`). Each character of the test font is 10px wide, and a line has
//! a height of 20px.

mod common;

use common::{harness, Harness, PLAIN};

/// The result of a script. `rects(x)` gives the client rectangles of an element or of a range, and `box(x)` gives
/// the bounding rectangle.
fn eval(h: &mut Harness, code: &str) -> String {
    let code = format!(
        "JSON.stringify((() => {{
           const one = (r) => [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100).join(' ');
           const rects = (x) => [...x.getClientRects()].map(one), box = (x) => one(x.getBoundingClientRect());
           const $ = (id) => document.getElementById(id);
           const range = (a, ao, b, bo) => {{ const r = document.createRange(); r.setStart(a, ao); r.setEnd(b, bo); return r; }};
           {code} }})())"
    );
    h.page.eval(&code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Three lines of at most 10 characters: `aaaa bbbb`, `cccc dddd`, and `eeee`. The element `s` goes from `bbbb` to `eeee`.
const LINES: &str = "<div id=d style='width: 100px'>aaaa <span id=s>bbbb cccc dddd eeee</span> f</div>";

#[test]
fn an_inline_element_has_one_rectangle_for_each_line() {
    let mut h = harness(&format!("{PLAIN}{LINES}"));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('s'))]"), r#"[["50 0 40 20","0 20 90 20","0 40 40 20"],"0 0 90 60"]"#);
    assert_eq!(eval(&mut h, "return [rects($('d')), box($('d'))]"), r#"[["0 0 100 60"],"0 0 100 60"]"#);
    // The offsets are the ones of the first box, and the sizes are the sizes of the bounds.
    assert_eq!(eval(&mut h, "const s = $('s'); return [s.offsetLeft, s.offsetTop, s.offsetWidth, s.offsetHeight, s.offsetParent.localName]"), r#"[50,0,90,60,"body"]"#);
    // The client sizes of an inline box are zero.
    assert_eq!(eval(&mut h, "const s = $('s'); return [s.clientWidth, s.clientHeight, s.clientLeft, s.clientTop]"), "[0,0,0,0]");
}

#[test]
fn the_rectangles_have_the_borders_and_the_scroll_offsets() {
    let mut h = harness(&format!(
        "{PLAIN}<div style='height: 30px'></div><div id=c style='position: relative; width: 100px; height: 50px; overflow: scroll; border: 1px solid'>aaaa <b id=s style='border: 2px solid; padding: 0 3px; position: relative; left: 1px'>bbb cccc</b><p style='height: 900px'></p></div><p style='height: 2000px'></p>"
    ));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('s'))]"), r#"[["52 29 35 24","2 49 45 24"],"2 29 85 44"]"#);
    assert_eq!(eval(&mut h, "const s = $('s'); return [s.offsetLeft, s.offsetTop, s.offsetParent.id]"), r#"[51,-2,"c"]"#);
    assert_eq!(eval(&mut h, "$('c').scrollTop = 10; window.scrollTo(0, 5); return [rects($('s')), box($('s')), $('s').offsetTop]"), r#"[["52 14 35 24","2 34 45 24"],"2 14 85 44",-2]"#);
}

#[test]
fn the_transform_applies_to_each_rectangle() {
    // The origin of the transform is the top left corner of the container.
    let mut h = harness(&format!("{PLAIN}<div style='width: 100px; transform: translate(10px, 5px) scale(2); transform-origin: 0 0'>aaaa <span id=s>bbbb cc</span></div>"));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('s')), $('s').offsetWidth, $('s').offsetLeft]"), r#"[["110 5 80 40","10 45 40 40"],"10 5 180 80",90,50]"#);
    assert_eq!(eval(&mut h, "const t = $('s').firstChild; return rects(range(t, 1, t, 6))"), r#"["130 5 60 40","10 45 20 40"]"#);
    // A quarter turn: the width and the height change places.
    let mut h = harness(&format!("{PLAIN}<div style='width: 100px; transform: rotate(90deg); transform-origin: 0 0; margin-left: 100px'>aaaa <span id=s>bbbb cc</span></div>"));
    assert_eq!(eval(&mut h, "return rects($('s'))"), r#"["80 50 20 40","60 0 20 20"]"#);
}

#[test]
fn the_rectangles_of_other_writing_modes() {
    // The lines go from right to left, and the text goes down.
    let mut h = harness(&format!("{PLAIN}<div style='writing-mode: vertical-rl; height: 100px; width: 60px'>aaaa <span id=s>bbbb cc</span></div>"));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('s'))]"), r#"[["40 50 20 40","20 0 20 20"],"20 0 40 90"]"#);
    assert_eq!(eval(&mut h, "const t = $('s').firstChild; return rects(range(t, 1, t, 6))"), r#"["40 60 20 30","20 0 20 10"]"#);
    let mut h = harness(&format!("{PLAIN}<div style='direction: rtl; width: 100px'>aaaa <span id=s>bbbb cc</span></div>"));
    assert_eq!(eval(&mut h, "return rects($('s')).length"), "2");
}

#[test]
fn an_element_that_is_not_inline_has_one_rectangle() {
    let mut h = harness(&format!(
        "{PLAIN}<style>#b::before, #i::after {{ content: 'xx' }}</style><div id=b>a<br>b</div><span id=i>c</span><span id=e></span><ul><li id=l>x</ul><div id=n style='display: none'>a</div><div id=z style='height: 0'></div><table id=t><tr id=r><td id=k>x</table><input id=f><img id=g style='width: 10px; height: 10px'>"
    ));
    assert_eq!(eval(&mut h, "return 'b i e l n z t r k f g'.split(' ').map((id) => id + rects($(id)).length).join(' ')"), r#""b1 i1 e1 l1 n0 z1 t1 r1 k1 f1 g1""#);
    // An empty inline element has a rectangle without a width, and a box without a height has a rectangle too.
    assert_eq!(eval(&mut h, "return [$('e').getClientRects()[0].width, $('z').getClientRects()[0].height]"), "[0,0]");
}

#[test]
fn a_block_in_an_inline_element_is_one_of_its_rectangles() {
    let mut h = harness(&format!("{PLAIN}<div style='width: 100px'><span id=s>aa<div style='height: 30px'></div>bbb</span></div>"));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('s'))]"), r#"[["0 0 20 20","0 20 100 30","0 50 30 20"],"0 0 100 70"]"#);
    // An inline element that has only a float and a block, in another inline element. The part before the block is empty.
    // A float is not one of the rectangles.
    let mut h = harness(&format!("{PLAIN}<div style='width: 100px'><b id=o><a id=s href=x><i style='float: left'>f</i><div style='height: 30px'></div></a></b></div>"));
    assert_eq!(eval(&mut h, "return [rects($('s')), box($('o')), $('s').offsetWidth, $('s').offsetHeight, $('s').offsetParent.localName, $('s').clientWidth]"), r#"[["0 0 0 0","0 0 100 30"],"0 0 100 30",100,30,"body",0]"#);
}

#[test]
fn a_point_between_the_lines_is_not_in_the_element() {
    let mut h = harness(&format!("{PLAIN}{LINES}"));
    // The text before the element, the element on the three lines, and the text after it.
    assert_eq!(
        eval(&mut h, "return [[5, 5], [55, 5], [5, 25], [85, 25], [95, 25], [35, 45], [55, 45]].map((p) => document.elementFromPoint(...p).id)"),
        r#"["d","s","s","s","d","s","d"]"#
    );
}

#[test]
fn a_range_has_the_rectangles_of_the_part_of_its_text() {
    let mut h = harness(&format!("{PLAIN}{LINES}"));
    for (code, want) in [
        // A part of one line, and a part that goes over a line break.
        ("const t = $('s').firstChild; return rects(range(t, 1, t, 3))", r#"["60 0 20 20"]"#),
        ("const t = $('s').firstChild; return rects(range(t, 2, t, 7))", r#"["70 0 20 20","0 20 20 20"]"#),
        ("const t = $('s').firstChild; const r = range(t, 2, t, 7); return [box(r)]", r#"["0 0 90 40"]"#),
        // From a text node into an element: the element is not in the range in full.
        ("return rects(range($('d').firstChild, 2, $('s').firstChild, 2))", r#"["20 0 30 20","50 0 20 20"]"#),
        // An element that is in the range in full gives its boxes, and its text gives the boxes of the text.
        (
            "return rects(range($('d'), 1, $('d'), 2))",
            r#"["50 0 40 20","0 20 90 20","0 40 40 20","50 0 40 20","0 20 90 20","0 40 40 20"]"#,
        ),
        // A collapsed range in a text has a rectangle without a width. In an element it has none.
        ("const t = $('s').firstChild; const r = range(t, 2, t, 2); return [rects(r), box(r)]", r#"[["70 0 0 20"],"70 0 0 20"]"#),
        ("const r = range($('d'), 1, $('d'), 1); return [rects(r), box(r)]", r#"[[],"0 0 0 0"]"#),
    ] {
        assert_eq!(eval(&mut h, code), want, "{code}");
    }
    // The boxes of an element in an element that the range has come only one time.
    let mut h = harness(&format!("{PLAIN}<div id=o><div id=p style='width: 50px'><b id=q style='display: block; height: 5px'></b></div></div>"));
    assert_eq!(eval(&mut h, "return rects(range($('o'), 0, $('o'), 1))"), r#"["0 0 50 5"]"#);
    // A range that is not in the page has no rectangles.
    assert_eq!(eval(&mut h, "const p = document.createElement('p'); p.append('abc'); return rects(range(p.firstChild, 0, p.firstChild, 2))"), "[]");
}

#[test]
fn the_rectangles_of_a_range_have_the_scroll_offsets() {
    let mut h = harness(&format!("{PLAIN}<div id=c style='width: 100px; height: 40px; overflow: scroll'>aaaa bbbb cccc<p style='height: 900px'></p></div>"));
    assert_eq!(
        eval(&mut h, "$('c').scrollTop = 10; const t = $('c').firstChild; return [rects(range(t, 5, t, 12)), rects(range(t, 0, t, 14))]"),
        r#"[["50 -10 40 20","0 10 20 20"],["0 -10 90 20","0 10 40 20"]]"#
    );
}
