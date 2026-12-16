//! Ruby (CSS Ruby Annotation Layout 1), emphasis marks, and `text-underline-position` (CSS Text Decoration 3).
//!
//! The Text interface is `FixedText`: an ideograph and a kana are 1 em wide, and a Latin letter is 0.5 em wide. The
//! font size is 20px and the line height is 20px: the ascent is 16px. An annotation has the font size 10px.
//! The viewport is 400 by 300 pixels.

mod common;

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::{DisplayItem, TextFlow};

const BASE: &str = "<style>html,body{margin:0;font-size:20px;line-height:20px} p{margin:0}</style>";

fn page_with(root: &str, body: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(&format!("<!doctype html><html style='{root}'>{BASE}<body>{body}"), "about:blank");
    page.pump();
    page
}

fn page(body: &str) -> Page {
    page_with("", body)
}

fn js(p: &mut Page, source: &str) -> String {
    let ids = "var [a, b, c, d, r, s, t, u] = ['a', 'b', 'c', 'd', 'r', 's', 't', 'u'].map((i) => document.getElementById(i));";
    p.eval(&format!("{ids}{source}")).unwrap_or_else(|e| panic!("{source}: {e}"))
}

/// The border box of an element in the document.
fn rect(p: &mut Page, id: &str) -> (f32, f32, f32, f32) {
    let text = js(p, &format!("var r = document.getElementById('{id}').getBoundingClientRect(); [r.x + scrollX, r.y + scrollY, r.width, r.height].join()"));
    let n: Vec<f32> = text.split(',').map(|v| v.parse().unwrap()).collect();
    (n[0], n[1], n[2], n[3])
}

/// The text items of the display list: the text and its origin.
fn texts(p: &Page) -> Vec<(String, f32, f32)> {
    let round = |v: f32| (v * 100.0).round() / 100.0;
    p.display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { text, origin, .. } => Some((text.clone(), round(origin.x), round(origin.y))),
            _ => None,
        })
        .collect()
}

fn t(text: &str, x: f32, y: f32) -> (String, f32, f32) {
    (text.to_string(), x, y)
}

/// The decoration lines of the display list: the two ends.
fn lines(p: &Page) -> Vec<(f32, f32, f32, f32)> {
    p.display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Line { from, to, .. } => Some((from.x, from.y, to.x, to.y)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_annotation_is_above_the_middle_of_its_base() {
    let mut p = page("<div id=a><ruby id=r>日<rt id=t>ひ</rt></ruby>本</div>");
    // The line is as high as the annotation and the base: `line-height` has no room for the annotation.
    assert_eq!(rect(&mut p, "a"), (0.0, 0.0, 400.0, 30.0));
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 20.0, 10.0));
    assert_eq!(rect(&mut p, "r"), (0.0, 10.0, 20.0, 20.0));
    assert_eq!(texts(&p), [t("日", 0.0, 26.0), t("ひ", 5.0, 8.0), t("本", 20.0, 26.0)]);
}

#[test]
fn an_annotation_uses_the_room_of_the_line_height() {
    let mut p = page("<div id=a style='line-height:40px'>本<br><ruby>日<rt id=t>ひ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "a").3, 80.0);
    assert_eq!(rect(&mut p, "t"), (0.0, 40.0, 20.0, 10.0));
    // The line has room for a part of the annotation: the other part is in the room of the line before it.
    let mut p = page("<div id=a style='line-height:26px'>本<br><ruby>日<rt id=t>ひ</rt></ruby><br>本</div>");
    assert_eq!(rect(&mut p, "a").3, 26.0 + 30.0 + 26.0);
    assert_eq!(rect(&mut p, "t").1, 23.0);
}

#[test]
fn the_width_of_a_pair_is_the_width_of_the_wider_part() {
    let mut p = page("<ruby id=r>日<rt id=t>ひらが</rt></ruby>本");
    // The annotation goes over the text after the pair, as in Chrome (`ruby-overhang: auto`).
    assert_eq!(rect(&mut p, "r").2, 25.0);
    assert_eq!(texts(&p), [t("日", 5.0, 26.0), t("ひらが", 0.0, 8.0), t("本", 25.0, 26.0)]);
    let mut p = page("<ruby id=r style='ruby-overhang: none'>日<rt id=t>ひらが</rt></ruby>本");
    assert_eq!(rect(&mut p, "r").2, 30.0);
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 30.0, 10.0));
    assert_eq!(texts(&p), [t("日", 5.0, 26.0), t("ひらが", 0.0, 8.0), t("本", 30.0, 26.0)]);
}

#[test]
fn ruby_align_distributes_the_free_space() {
    let of = |align: &str, body: &str| {
        let p = page(&format!("<ruby style='ruby-align:{align}'>{body}</ruby>"));
        texts(&p).into_iter().map(|t| (t.0, t.1)).collect::<Vec<_>>()
    };
    let s = |text: &str, x: f32| (text.to_string(), x);
    let kana = "日本語<rt>ひら</rt>";
    assert_eq!(of("start", kana), [s("日本語", 0.0), s("ひら", 0.0)]);
    assert_eq!(of("center", kana), [s("日本語", 0.0), s("ひら", 20.0)]);
    assert_eq!(of("space-between", kana), [s("日本語", 0.0), s("ひ", 0.0), s("ら", 50.0)]);
    assert_eq!(of("space-around", kana), [s("日本語", 0.0), s("ひ", 10.0), s("ら", 40.0)]);
    // The base is the narrower part.
    let latin = "日本<rt>abcdefghijkl</rt>";
    assert_eq!(of("space-around", latin), [s("日", 5.0), s("本", 35.0), s("abcdefghijkl", 0.0)]);
    // Latin letters have no place for a gap; a space is one.
    assert_eq!(of("space-between", "日本語<rt>abcd</rt>"), [s("日本語", 0.0), s("abcd", 20.0)]);
    assert_eq!(of("space-between", "日本語<rt>ab cd</rt>"), [s("日本語", 0.0), s("ab ", 0.0), s("cd", 50.0)]);
}

#[test]
fn each_base_has_its_annotation() {
    let mut p = page("<ruby id=r>日<rt id=a>ひ</rt>本<rt id=b>ほん</rt></ruby>");
    assert_eq!(rect(&mut p, "a"), (0.0, 0.0, 20.0, 10.0));
    assert_eq!(rect(&mut p, "b"), (20.0, 0.0, 20.0, 10.0));
    // The bases before a row of annotations.
    let mut p = page("<ruby id=r><rb id=c>日</rb><rb id=d>本</rb><rt id=a>ひ</rt><rt id=b>ほ</rt></ruby>");
    assert_eq!((rect(&mut p, "a").0, rect(&mut p, "b").0), (0.0, 20.0));
    assert_eq!((rect(&mut p, "c").0, rect(&mut p, "d").0), (0.0, 20.0));
    // An annotation without a base has an empty base, and a base can have no annotation.
    let mut p = page("<ruby><rb id=c>日</rb><rt id=a>ひ</rt><rt id=b>ほ</rt></ruby>");
    assert_eq!(rect(&mut p, "b"), (20.0, 0.0, 10.0, 10.0));
    let mut p = page("<ruby id=r><rb>日</rb><rb id=d>本</rb><rt id=a>ひ</rt></ruby>");
    assert_eq!((rect(&mut p, "r").2, rect(&mut p, "d").0), (40.0, 20.0));
    let mut p = page("<ruby id=r><rt id=a>ひ</rt></ruby>");
    assert_eq!(rect(&mut p, "a"), (0.0, 0.0, 10.0, 10.0));
}

#[test]
fn rp_is_not_shown() {
    let p = page("<ruby>日<rp>(</rp><rt>ひ</rt><rp>)</rp></ruby>");
    assert_eq!(texts(&p), [t("日", 0.0, 26.0), t("ひ", 5.0, 8.0)]);
}

#[test]
fn ruby_position_gives_the_side() {
    let mut p = page("<div id=a><ruby style='ruby-position:under'>日<rt id=t>ひ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "a").3, 30.0);
    assert_eq!(rect(&mut p, "t"), (0.0, 20.0, 20.0, 10.0));
    // The second level of `alternate` is at the other side.
    let levels = |style: &str| {
        let mut p = page(&format!("<div id=a><ruby style='ruby-position:{style}'><rb id=r>日</rb><rt id=t>ひ</rt><rtc><rt id=u>に</rt></rtc></ruby></div>"));
        (rect(&mut p, "a").3, rect(&mut p, "r").1, rect(&mut p, "t").1, rect(&mut p, "u").1)
    };
    assert_eq!(levels("alternate"), (40.0, 10.0, 0.0, 30.0));
    assert_eq!(levels("alternate under"), (40.0, 10.0, 30.0, 0.0));
    // Two levels at one side: the first level is next to the base.
    assert_eq!(levels("over"), (40.0, 20.0, 10.0, 0.0));
    assert_eq!(levels("under"), (40.0, 0.0, 20.0, 30.0));
}

#[test]
fn text_in_an_annotation_container_spans_the_bases() {
    let mut p = page("<ruby id=r><rb>日</rb><rb id=b>本</rb><rt id=a>ひ</rt><rt>ほ</rt><rtc id=c>ab</rtc></ruby>");
    assert_eq!(rect(&mut p, "r").2, 40.0);
    assert_eq!(rect(&mut p, "b"), (20.0, 10.0, 20.0, 20.0));
    assert!(texts(&p).contains(&t("ab", 15.0, 38.0)), "{:?}", texts(&p));
    // An annotation that is wider than the two bases: the space is around the bases.
    let mut p = page("<ruby id=r><rb id=a>日</rb><rb id=b>本</rb><rtc>abcdefghijkl</rtc></ruby>");
    assert_eq!(rect(&mut p, "r").2, 60.0);
    assert_eq!((rect(&mut p, "a").0, rect(&mut p, "b").0), (5.0, 35.0));
}

#[test]
fn a_line_breaks_between_pairs_and_not_in_a_pair() {
    let pair = |id: &str| format!("<ruby>日本<rt id={id}>にほ</rt></ruby>");
    let mut p = page(&format!("<div id=r style='width:90px'>{}{}{}</div>", pair("a"), pair("b"), pair("c")));
    assert_eq!(rect(&mut p, "a"), (0.0, 0.0, 40.0, 10.0));
    assert_eq!(rect(&mut p, "b"), (40.0, 0.0, 40.0, 10.0));
    assert_eq!(rect(&mut p, "c"), (0.0, 30.0, 40.0, 10.0));
    // The pairs of one `ruby` element, with `rb` elements that have `white-space: nowrap`.
    let mut p = page("<div style='width:50px'><ruby><rb>日</rb><rb>本</rb><rb id=r>語</rb><rt>ひ</rt><rt>ほ</rt><rt id=t>ご</rt></ruby></div>");
    assert_eq!(rect(&mut p, "r"), (0.0, 40.0, 20.0, 20.0));
    assert_eq!(rect(&mut p, "t"), (0.0, 30.0, 20.0, 10.0));
    // A line does not start with a full stop, also after a pair.
    let mut p = page("<div style='width:40px'>語<ruby>日<rt id=t>ひ</rt></ruby>。</div>");
    assert_eq!(rect(&mut p, "t").0, 0.0);
    // No break in a pair that is wider than its line, and none with `nowrap`.
    let mut p = page("<div id=r style='width:50px'><ruby>日本語文<rt id=t>ひ</rt></ruby></div>");
    assert_eq!((rect(&mut p, "r").3, rect(&mut p, "t").2), (30.0, 80.0));
    let mut p = page("<div style='width:50px;white-space:nowrap'>日本<ruby>語<rt id=t>ひ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "t").0, 40.0);
}

#[test]
fn the_intrinsic_widths_have_the_width_of_the_pairs() {
    let mut p = page("<div id=a style='width:min-content'><ruby>日本<rt>ひ</rt></ruby>語</div><div id=b style='width:max-content'><ruby>日<rt>ひらが</rt></ruby>語</div>");
    assert_eq!(rect(&mut p, "a").2, 40.0);
    // The annotation goes over a part of the text after it.
    assert_eq!(rect(&mut p, "b").2, 45.0);
}

#[test]
fn the_white_space_around_the_parts_goes_away() {
    let mut p = page("<ruby id=r>\n  <rb id=a> 日 </rb>\n  <rt id=t> ひ </rt>\n</ruby>本");
    assert_eq!(rect(&mut p, "r"), (0.0, 10.0, 20.0, 20.0));
    assert_eq!(texts(&p), [t("日", 0.0, 26.0), t("ひ", 5.0, 8.0), t("本", 20.0, 26.0)]);
    // The white space between two segments stays.
    let mut p = page("<ruby id=r><rb>a</rb><rt>b</rt> <rb id=c>c</rb><rt>d</rt></ruby>");
    assert_eq!((rect(&mut p, "r").2, rect(&mut p, "c").0), (30.0, 20.0));
    // The white space around the `ruby` element stays.
    let mut p = page("a <ruby id=r>日<rt>ひ</rt></ruby> b");
    assert_eq!(rect(&mut p, "r").0, 20.0);
    assert_eq!(texts(&p).last(), Some(&t(" b", 40.0, 26.0)));
}

#[test]
fn ruby_parts_without_a_ruby_element_get_one() {
    let mut p = page("a<span><rb id=r>日</rb><rt id=t>ひ</rt></span>b");
    assert_eq!(rect(&mut p, "t"), (10.0, 0.0, 20.0, 10.0));
    assert_eq!(rect(&mut p, "r"), (10.0, 10.0, 20.0, 20.0));
    let mut p = page("<div><rt id=t>ひ</rt></div>");
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 10.0, 10.0));
}

#[test]
fn a_ruby_container_that_is_not_inline_keeps_its_pairs() {
    let mut p = page("<div style='display:flex'><ruby id=r>日<rt id=t>ひ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "r"), (0.0, 0.0, 20.0, 30.0));
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 20.0, 10.0));
    assert_eq!(js(&mut p, "getComputedStyle(r).display"), "block ruby");
    // A block in a base is an inline-block.
    let mut p = page("<ruby><div id=a>日</div><rt id=t>ひ</rt></ruby>");
    assert_eq!(js(&mut p, "getComputedStyle(a).display"), "inline-block");
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 20.0, 10.0));
}

#[test]
fn a_forced_line_break_in_a_pair_does_nothing() {
    let mut p = page("<div id=a><ruby>日<br>本<rt id=t>ひ<br>ほ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "a").3, 30.0);
    assert_eq!(rect(&mut p, "t"), (0.0, 0.0, 40.0, 10.0));
}

#[test]
fn ruby_in_ruby() {
    let mut p = page("<div id=r><ruby><ruby>日<rt id=a>ひ</rt></ruby><rt id=b>に</rt></ruby></div>");
    assert_eq!(rect(&mut p, "r").3, 40.0);
    assert_eq!(rect(&mut p, "a"), (0.0, 10.0, 20.0, 10.0));
    assert_eq!(rect(&mut p, "b"), (0.0, 0.0, 20.0, 10.0));
}

#[test]
fn positioned_boxes_and_atoms_in_a_pair() {
    let mut p = page(
        "本<ruby><span style='display:inline-block;width:40px;height:30px'></span><rt id=t>ひ<i id=a style='position:absolute'>x</i></rt></ruby>",
    );
    assert_eq!(rect(&mut p, "t"), (20.0, 0.0, 40.0, 10.0));
    assert_eq!((rect(&mut p, "a").0, rect(&mut p, "a").1), (45.0, 0.0));
}

#[test]
fn justification_does_not_change_a_pair() {
    let mut p = page("<div style='width:100px;text-align:justify'><ruby id=r>a b<rt id=t>c</rt></ruby> <span id=s>cc</span> dddddddddd</div>");
    assert_eq!(rect(&mut p, "r").2, 30.0);
    assert_eq!(rect(&mut p, "s").0, 80.0);
}

#[test]
fn an_ellipsis_removes_the_pairs_that_do_not_fit() {
    let p = page("<div style='width:70px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis'><ruby>日<rt>ひ</rt></ruby><ruby>本<rt>ほ</rt></ruby><ruby>語語<rt>ご</rt></ruby></div>");
    let all: String = texts(&p).into_iter().map(|t| t.0).collect();
    assert_eq!(all, "日ひ本ほ語\u{2026}");
}

#[test]
fn text_from_right_to_left() {
    let mut p = page("<div dir=rtl>א<ruby>日<rt id=a>ひ</rt>本<rt id=b>ほん</rt></ruby></div>");
    // The second pair is at the left of the first one.
    assert_eq!(rect(&mut p, "a").0, 370.0);
    assert_eq!(rect(&mut p, "b").0, 350.0);
}

#[test]
fn ruby_in_vertical_text() {
    let mut p = page_with("writing-mode:vertical-rl", "<div id=d><ruby id=r>日<rt id=t>ひ</rt></ruby>本</div>");
    // The over side is the right side.
    assert_eq!(rect(&mut p, "d"), (370.0, 0.0, 30.0, 300.0));
    assert_eq!(rect(&mut p, "t"), (390.0, 0.0, 10.0, 20.0));
    assert_eq!(rect(&mut p, "r"), (370.0, 0.0, 20.0, 20.0));
    assert_eq!(texts(&p), [t("日", 380.0, 0.0), t("ひ", 395.0, 5.0), t("本", 380.0, 20.0)]);
    // The over side of `vertical-lr` is the right side too.
    let mut p = page_with("writing-mode:vertical-lr", "<div id=d><ruby id=r>日<rt id=t>ひ</rt></ruby></div>");
    assert_eq!(rect(&mut p, "t"), (20.0, 0.0, 10.0, 20.0));
    let mut p = page_with("writing-mode:vertical-rl", "<ruby style='ruby-position:under'>日<rt id=t>ひ</rt></ruby>");
    assert_eq!(rect(&mut p, "t"), (370.0, 0.0, 10.0, 20.0));
}

#[test]
fn the_pointer_selects_the_text_of_a_base_and_of_an_annotation() {
    let mut h = common::harness(&format!("<!doctype html>{BASE}<p id=a>語<ruby id=r>日本<rt id=t>ひら</rt></ruby>語</p>"));
    let mut select = |from: (f32, f32), to: (f32, f32)| {
        h.clock.advance(1000.0);
        h.down(from.0, from.1);
        h.moved(to.0, to.1);
        h.up(to.0, to.1);
        h.page.eval("getSelection().toString()").unwrap()
    };
    assert_eq!(select((41.0, 20.0), (59.0, 20.0)), "本");
    // The gaps of the annotation: each character has its place.
    assert_eq!(select((45.0, 5.0), (56.0, 5.0)), "ら");
    assert_eq!(select((1.0, 20.0), (79.0, 20.0)), "語日本ひら語");
    let at = |h: &mut common::Harness, x: f32, y: f32| h.page.eval(&format!("document.elementFromPoint({x}, {y}).id")).unwrap();
    assert_eq!((at(&mut h, 45.0, 5.0), at(&mut h, 45.0, 20.0)), ("t".to_string(), "r".to_string()));
}

#[test]
fn the_caret_goes_through_a_pair() {
    let mut h = common::harness(&format!("<!doctype html>{BASE}<p id=a contenteditable>語<ruby id=r>日<rt id=t>ひ</rt></ruby>語</p>"));
    h.click(1.0, 20.0);
    let mut seen = Vec::new();
    for _ in 0..5 {
        let c = h.caret().expect("a caret");
        seen.push((c.x, c.y, c.height));
        h.key("ArrowRight");
    }
    // The caret goes along the line of the base. The move to the end of the line does not go to the annotation.
    let place = |x: f32| (x, 10.0, 20.0);
    assert_eq!(seen, [place(0.0), place(20.0), place(40.0), place(60.0), place(60.0)]);
    // The pointer puts it into the annotation, and the keys take it out.
    h.click(26.0, 5.0);
    assert_eq!(h.caret().map(|c| (c.x, c.y, c.height)), Some((25.0, 0.0, 10.0)));
    h.text("x");
    assert_eq!(h.page.eval("document.getElementById('t').textContent").unwrap(), "xひ");
    h.key("ArrowRight");
    h.key("ArrowRight");
    assert_eq!(h.caret().map(|c| c.height), Some(20.0));
}

#[test]
fn a_decoration_of_the_base_is_not_on_the_annotation() {
    let p = page("<u><ruby>日<rt>ひ</rt></ruby></u>");
    assert_eq!(lines(&p).len(), 1);
}

#[test]
fn emphasis_marks_are_above_the_characters() {
    let mut p = page("<p id=a style='text-emphasis:dot'>日a。 本</p>");
    // The mark has one half of the font size, and the room of a ruby annotation. `•` has the width of a Latin letter.
    assert_eq!(rect(&mut p, "a").3, 30.0);
    assert_eq!(texts(&p), [t("日a。 本", 0.0, 26.0), t("\u{2022}", 7.5, 8.0), t("\u{2022}", 22.5, 8.0), t("\u{2022}", 67.5, 8.0)]);
    let mut p = page("<p id=a style='text-emphasis:\"xy\";text-emphasis-position:under'>日</p>");
    assert_eq!(rect(&mut p, "a").3, 30.0);
    assert_eq!(texts(&p), [t("日", 0.0, 16.0), t("x", 7.5, 28.0)]);
    let mut p = page("<p id=a style='text-emphasis:open circle;line-height:40px'>日</p>");
    assert_eq!(rect(&mut p, "a").3, 40.0);
    assert_eq!(texts(&p)[1], t("\u{25CB}", 7.5, 8.0));
}

#[test]
fn the_characters_with_a_mark() {
    let marks = |text: &str| texts(&page(&format!("<p style='text-emphasis:\"*\"'>{text}</p>"))).len() - 1;
    assert_eq!(marks("a1+$"), 4);
    assert_eq!(marks("#%@§¶"), 5);
    assert_eq!(marks("＃％"), 2);
    assert_eq!(marks(".,!?-()「」、。"), 0);
    assert_eq!(marks("e\u{301}"), 1);
    assert_eq!(marks("\u{1F468}\u{200D}\u{1F469}"), 1);
}

#[test]
fn the_color_of_the_marks() {
    let colors = |style: &str| {
        let p = page(&format!("<p style='color:#00f;{style}'>日</p>"));
        p.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { color, .. } = i { Some((color.r, color.g, color.b)) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(colors("text-emphasis:dot"), [(0, 0, 255), (0, 0, 255)]);
    assert_eq!(colors("text-emphasis:dot #f00"), [(0, 0, 255), (255, 0, 0)]);
}

#[test]
fn the_marks_of_vertical_text() {
    let p = page_with("writing-mode:vertical-rl", "<p style='text-emphasis:filled'>日a</p>");
    let flows: Vec<_> = p.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, origin, flow, .. } = i { Some((text.clone(), origin.x, origin.y, *flow)) } else { None }).collect();
    let item = |text: &str, x: f32, y: f32, flow| (text.to_string(), x, y, flow);
    assert_eq!(
        flows,
        [
            item("日", 380.0, 0.0, TextFlow::Upright),
            item("\u{FE45}", 395.0, 5.0, TextFlow::Upright),
            item("a", 374.0, 20.0, TextFlow::Sideways),
            item("\u{FE45}", 395.0, 20.0, TextFlow::Upright),
        ]
    );
    // The left side.
    let p = page_with("writing-mode:vertical-rl", "<p style='text-emphasis:dot;text-emphasis-position:over left'>日</p>");
    assert_eq!(texts(&p), [t("日", 390.0, 0.0), t("\u{2022}", 375.0, 5.0)]);
    let p = page_with("writing-mode:vertical-lr", "<p style='text-emphasis:dot'>日</p>");
    assert_eq!(texts(&p), [t("日", 10.0, 0.0), t("\u{2022}", 25.0, 5.0)]);
    // The cell of `text-combine-upright` is one character.
    let p = page_with("writing-mode:vertical-rl", "<p style='text-emphasis:dot'>日<span style='text-combine-upright:all'>12</span></p>");
    assert_eq!(texts(&p).iter().filter(|t| t.0 == "\u{2022}").map(|t| (t.1, t.2)).collect::<Vec<_>>(), [(395.0, 5.0), (395.0, 25.0)]);
}

#[test]
fn marks_and_ruby_at_one_side() {
    // The annotation is between the base and the mark.
    let mut p = page("<p id=a style='text-emphasis:dot'><ruby>日<rt id=t>ひ</rt></ruby></p>");
    assert_eq!(rect(&mut p, "a").3, 40.0);
    assert_eq!(rect(&mut p, "t").1, 10.0);
    assert!(texts(&p).contains(&t("\u{2022}", 7.5, 8.0)), "{:?}", texts(&p));
}

#[test]
fn an_ellipsis_removes_the_marks_of_the_text_that_goes_away() {
    let p = page("<p style='text-emphasis:dot;width:50px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis'>日本語文</p>");
    assert_eq!(texts(&p).iter().filter(|t| t.0 == "\u{2022}").count(), 2);
}

#[test]
fn text_underline_position_gives_the_place_of_the_underline() {
    let at = |root: &str, style: &str| {
        let p = page_with(root, &format!("<p><u style='{style}'>日</u></p>"));
        let l = lines(&p)[0];
        if root.is_empty() { l.1 } else { l.0 }
    };
    assert_eq!(at("", "text-underline-position:auto"), 18.0);
    assert_eq!(at("", "text-underline-position:under"), 21.0);
    assert_eq!(at("", "text-underline-position:right"), 18.0);
    let vertical = "writing-mode:vertical-rl";
    assert_eq!(at(vertical, "text-underline-position:auto"), 381.0);
    assert_eq!(at(vertical, "text-underline-position:left"), 381.0);
    assert_eq!(at(vertical, "text-underline-position:under right"), 399.0);
}

#[test]
fn the_computed_values() {
    let mut p = page("<div id=a></div><ruby id=r>日<rt id=t>ひ</rt><rtc id=c></rtc></ruby><rb id=b></rb>");
    let mut value = |css: &str, name: &str| js(&mut p, &format!("a.style.cssText = '{css}'; getComputedStyle(a).getPropertyValue('{name}')"));
    assert_eq!(value("", "ruby-position"), "alternate");
    assert_eq!(value("ruby-position: under alternate", "ruby-position"), "alternate under");
    assert_eq!(value("ruby-position: over", "ruby-position"), "over");
    assert_eq!(value("", "ruby-align"), "space-around");
    assert_eq!(value("", "text-emphasis-style"), "none");
    assert_eq!(value("text-emphasis-style: open", "text-emphasis-style"), "open dot");
    assert_eq!(value("text-emphasis-style: triangle filled", "text-emphasis-style"), "triangle");
    assert_eq!(value("text-emphasis: \"x\" red", "text-emphasis-style"), "\"x\"");
    assert_eq!(value("text-emphasis: \"x\" red", "text-emphasis-color"), "rgb(255, 0, 0)");
    assert_eq!(value("", "text-emphasis-position"), "over");
    assert_eq!(value("text-emphasis-position: left under", "text-emphasis-position"), "under left");
    assert_eq!(value("text-underline-position: right under", "text-underline-position"), "under right");
    assert_eq!(value("-webkit-text-emphasis: dot", "text-emphasis-style"), "dot");
    assert_eq!(js(&mut p, "[r, t, c, b].map((e) => getComputedStyle(e).display).join()"), "ruby,ruby-text,ruby-text-container,ruby-base");
}

#[test]
fn css_supports() {
    let mut p = page("");
    for (name, value) in [
        ("display", "ruby"),
        ("display", "ruby-text"),
        ("ruby-position", "alternate under"),
        ("ruby-align", "start"),
        ("ruby-overhang", "none"),
        ("text-emphasis", "open dot red"),
        ("text-emphasis-position", "over right"),
        ("text-underline-position", "under left"),
    ] {
        assert_eq!(js(&mut p, &format!("CSS.supports('{name}', '{value}')")), "true", "{name}: {value}");
    }
    for (name, value) in [
        ("ruby-position", "inter-character"),
        ("ruby-position", "over under"),
        ("ruby-merge", "merge"),
        ("text-emphasis-style", "dot circle"),
        ("text-emphasis-position", "right"),
        ("text-underline-position", "left right"),
        ("text-underline-position", "from-font"),
    ] {
        assert_eq!(js(&mut p, &format!("CSS.supports('{name}', '{value}')")), "false", "{name}: {value}");
    }
}

#[test]
fn a_change_gives_the_same_page_as_a_new_layout() {
    let mut p = page("<p id=a><ruby id=r>日本<rt id=t>ひ</rt></ruby>語</p>");
    for change in [
        "t.textContent = 'ひらがな'",
        "a.style.textEmphasis = 'dot red'",
        "a.style.color = 'blue'",
        "a.style.textEmphasisColor = 'green'",
        "r.style.rubyPosition = 'under'",
        "t.style.color = 'red'",
        "a.style.textDecoration = 'underline'",
        "a.style.textUnderlinePosition = 'under'",
        "r.style.display = 'inline'",
        "r.style.display = ''",
        "t.style.display = 'none'",
        "a.style.writingMode = 'vertical-rl'",
    ] {
        js(&mut p, change);
        p.pump();
        p.check_incremental().unwrap_or_else(|e| panic!("{change}: {e}"));
    }
}

#[test]
fn an_annotation_container_can_have_text_and_elements() {
    let mut p = page("<p id=a><ruby><rb>日</rb><rb>本</rb><rtc>a<rt id=t>b</rt></rtc></ruby></p>");
    // The text is an anonymous annotation of the first base, and the element is the annotation of the second one.
    assert_eq!(texts(&p), [t("日", 0.0, 26.0), t("a", 7.5, 8.0), t("本", 20.0, 26.0), t("b", 27.5, 8.0)]);
    assert_eq!(rect(&mut p, "t").0, 20.0);
}

#[test]
fn a_replaced_element_with_a_ruby_display_is_usual_content() {
    for display in ["ruby", "ruby-base", "ruby-text", "ruby-base-container", "ruby-text-container"] {
        let mut p = page(&format!(
            "<p id=a>x<input id=i style='display:{display};width:30px;height:10px;padding:0;border:0;margin:0'>y</p>"
        ));
        assert_eq!((rect(&mut p, "i").0, rect(&mut p, "i").2), (10.0, 30.0), "{display}");
        assert_eq!(texts(&p).last().map(|t| t.1), Some(40.0), "{display}");
        let mut p = page(&format!(
            "<p id=a><ruby>日<input id=i style='display:{display};width:30px;height:10px;padding:0;border:0;margin:0'><rt>a</rt></ruby></p>"
        ));
        assert_eq!((rect(&mut p, "i").0, rect(&mut p, "i").2), (20.0, 30.0), "{display} in a base");
    }
}

#[test]
fn balance_keeps_a_ruby_pair_in_one_piece() {
    // Five pairs, each with a base of 1 em and an annotation of four kana of 10px: each pair has a width of 40px.
    let pair = "<ruby>\u{65E5}<rt>\u{306B}\u{306B}\u{306B}\u{306B}</rt></ruby>";
    let tops = |wrap: &str| {
        let mut p = page(&format!("<p id=a style='width:170px;text-wrap:{wrap}'>{}</p>", pair.repeat(5)));
        js(&mut p, "var t0 = a.getBoundingClientRect().top; [...a.querySelectorAll('ruby')].map((r) => r.getBoundingClientRect().top - t0).map((v, i, l) => l.indexOf(v)).join()")
    };
    // `auto` has four pairs and one pair. `balance` has three pairs and two pairs.
    assert_eq!(tops("wrap"), "0,0,0,0,4");
    assert_eq!(tops("balance"), "0,0,0,3,3");
}
