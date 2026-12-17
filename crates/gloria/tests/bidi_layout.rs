//! The layout of bidirectional text (CSS Writing Modes 3, section 2.4) and of boxes with `direction: rtl`.
//!
//! The Text interface is `FixedText`: each character is 0.5 em wide. With `font-size: 20px`, a character is
//! 10 pixels wide. The Hebrew letters are U+05D0 to U+05EA, and the Arabic letters are from U+0627.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::DisplayItem;

fn page(body: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let html = format!("<!doctype html><style>body{{margin:0;font-size:20px;line-height:20px}} p{{margin:0;width:200px}}</style>{body}");
    page.load_html(&html, "about:blank");
    page.pump();
    page
}

/// The text items of the display list: the text, the left end, and the direction.
fn texts(p: &Page) -> Vec<(String, f32, bool)> {
    p.display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { text, origin, rtl, .. } => Some((text.clone(), origin.x, *rtl)),
            _ => None,
        })
        .collect()
}

fn t(text: &str, x: f32, rtl: bool) -> (String, f32, bool) {
    (text.to_string(), x, rtl)
}

/// The lines of the layout dump for the boxes of an element: its fragments.
fn boxes(p: &Page, name: &str) -> Vec<String> {
    p.dump_layout().lines().filter(|l| l.contains(&format!("<{name}>"))).map(|l| l.trim_ascii().to_string()).collect()
}

#[test]
fn a_paragraph_from_right_to_left_starts_at_the_right() {
    let p = page("<p dir=rtl>\u{05D0}\u{05D1}\u{05D2} \u{05D3}\u{05D4}\u{05D5}</p>");
    // One run of 7 characters, 70 pixels wide, at the right end of the line. The text is in logical order.
    assert_eq!(texts(&p), [t("\u{05D0}\u{05D1}\u{05D2} \u{05D3}\u{05D4}\u{05D5}", 130.0, true)]);
}

#[test]
fn english_in_arabic_keeps_its_order() {
    let p = page("<p dir=rtl>\u{0627}\u{0628}\u{062A} abc \u{062B}\u{062C}\u{062D}</p>");
    // The visual order from left to right: the second Arabic word, "abc", the first Arabic word.
    assert_eq!(
        texts(&p),
        [t(" \u{062B}\u{062C}\u{062D}", 90.0, true), t("abc", 130.0, false), t("\u{0627}\u{0628}\u{062A} ", 160.0, true)]
    );
}

#[test]
fn numbers_in_hebrew_go_from_left_to_right() {
    let p = page("<p dir=rtl>\u{05D0}\u{05D1} 123 \u{05D2}\u{05D3}</p>");
    assert_eq!(texts(&p), [t(" \u{05D2}\u{05D3}", 110.0, true), t("123", 140.0, false), t("\u{05D0}\u{05D1} ", 170.0, true)]);
    // Arabic-Indic digits and European digits after an Arabic letter: a number from left to right too.
    let p = page("<p dir=rtl>\u{0627} \u{0661}\u{0662} 34</p>");
    // The space between the two numbers is from right to left; a text of spaces has no item.
    assert_eq!(texts(&p), [t("34", 130.0, false), t("\u{0661}\u{0662}", 160.0, false), t("\u{0627} ", 180.0, true)]);
}

#[test]
fn dir_auto_takes_the_direction_of_the_first_strong_character() {
    let p = page("<p dir=auto>\u{05E9}\u{05DC}\u{05D5}\u{05DD} world</p><p dir=auto>world \u{05E9}\u{05DC}\u{05D5}\u{05DD}</p>");
    let items = texts(&p);
    // The first paragraph is from right to left: "world" is at the left, at the end of the line.
    assert_eq!(items[0..2], [t("world", 100.0, false), t("\u{05E9}\u{05DC}\u{05D5}\u{05DD} ", 150.0, true)]);
    // The second paragraph is from left to right.
    assert_eq!(items[2..4], [t("world ", 0.0, false), t("\u{05E9}\u{05DC}\u{05D5}\u{05DD}", 60.0, true)]);
}

#[test]
fn bdi_isolates_a_name_from_the_text_after_it() {
    // Without isolation, the number after the Hebrew name goes to its left.
    let p = page("<p>\u{05D0}\u{05D1}\u{05D2} 5 posts</p>");
    assert_eq!(texts(&p), [t("5", 0.0, false), t("\u{05D0}\u{05D1}\u{05D2} ", 10.0, true), t(" posts", 50.0, false)]);
    // With `bdi`, the name is a separate paragraph in the line: the number stays after it.
    let p = page("<p><bdi>\u{05D0}\u{05D1}\u{05D2}</bdi> 5 posts</p>");
    assert_eq!(texts(&p), [t("\u{05D0}\u{05D1}\u{05D2}", 0.0, true), t(" 5 posts", 30.0, false)]);
}

#[test]
fn bdo_overrides_the_direction_of_the_characters() {
    let p = page("<p>ab<bdo dir=rtl>cde</bdo>fg</p>");
    // The letters of `bdo` go from right to left: the host draws "edc".
    assert_eq!(texts(&p), [t("ab", 0.0, false), t("cde", 20.0, true), t("fg", 50.0, false)]);
}

#[test]
fn a_word_with_two_directions_is_two_runs() {
    let p = page("<p>abc\u{05D0}\u{05D1}def</p>");
    assert_eq!(texts(&p), [t("abc", 0.0, false), t("\u{05D0}\u{05D1}", 30.0, true), t("def", 50.0, false)]);
}

#[test]
fn brackets_take_the_direction_of_their_content() {
    // Rule N0: the brackets around Hebrew text after a Hebrew word are from right to left. Without rule N0,
    // the closing bracket is between Hebrew and English: it would go from left to right.
    let p = page("<p>\u{05D0} (\u{05D1}\u{05D2}) b</p>");
    assert_eq!(texts(&p), [t("\u{05D0} (\u{05D1}\u{05D2})", 0.0, true), t(" b", 60.0, false)]);
    // After an English word, the brackets go from left to right.
    let p = page("<p>a (\u{05D0}\u{05D1}) b</p>");
    assert_eq!(texts(&p), [t("a (", 0.0, false), t("\u{05D0}\u{05D1}", 30.0, true), t(") b", 50.0, false)]);
}

#[test]
fn an_inline_box_that_reordering_splits_has_its_edges_on_the_logical_ends() {
    // Logical order: "abc " (level 2), then the span with "def" (level 2), " " and the Hebrew word (level 1).
    // Visual order from left to right: the Hebrew word, the space, "abc ", "def". The span has two fragments.
    let p = page(
        "<p dir=rtl style='width:300px'>abc <span id=s style='border-left:2px solid;border-right:4px solid'>def \u{05D0}\u{05D1}\u{05D2}</span></p>",
    );
    let frags = boxes(&p, "span#s");
    // The start edge of a box from right to left is its right edge: it is on the fragment with "def", the first
    // content in logical order. The end edge (the left edge) is on the fragment with the Hebrew word.
    assert_eq!(frags, ["inline <span#s> 184,0 42x20", "inline <span#s> 266,0 34x20"]);
    assert_eq!(
        texts(&p),
        [t(" \u{05D0}\u{05D1}\u{05D2}", 186.0, true), t("abc ", 226.0, false), t("def", 266.0, false)]
    );
}

#[test]
fn an_inline_box_broken_across_lines_has_its_start_edge_on_the_first_line() {
    let p = page(
        "<p dir=rtl style='width:80px'><span id=s style='border-left:2px solid;border-right:4px solid'>\u{05D0}\u{05D1}\u{05D2}\u{05D3} \u{05D4}\u{05D5}\u{05D6}\u{05D7}</span></p>",
    );
    // The first line has the right edge (the start of a box from right to left), the second line the left edge.
    assert_eq!(boxes(&p, "span#s"), ["inline <span#s> 36,0 44x20", "inline <span#s> 38,20 42x20"]);
}

#[test]
fn text_align_start_and_end_follow_the_direction() {
    let p = page(
        "<div dir=rtl><p>abc</p><p style='text-align:end'>abc</p><p style='text-align:left'>abc</p><p style='text-align:right'>abc</p>
         <p style='text-align:justify'>abc</p></div>",
    );
    // Each paragraph is 200 pixels wide, at the right of the `div` (its margins are over-constrained).
    let xs: Vec<f32> = texts(&p).iter().map(|i| i.1).collect();
    assert_eq!(xs, [370.0, 200.0, 200.0, 370.0, 370.0]);
}

#[test]
fn text_indent_is_at_the_start_of_the_line() {
    let p = page("<p dir=rtl style='text-indent:20px'>\u{05D0}\u{05D1}</p>");
    assert_eq!(texts(&p), [t("\u{05D0}\u{05D1}", 160.0, true)]);
}

#[test]
fn unicode_bidi_plaintext_takes_the_direction_of_each_paragraph() {
    let p = page("<p style='unicode-bidi:plaintext;white-space:pre'>\u{05D0}\u{05D1} a\nb \u{05D2}</p>");
    let items = texts(&p);
    // The first paragraph is from right to left and starts at the right. The second is from left to right.
    assert_eq!(items, [t("a", 160.0, false), t("\u{05D0}\u{05D1} ", 170.0, true), t("b ", 0.0, false), t("\u{05D2}", 20.0, true)]);
}

#[test]
fn a_flex_row_goes_from_right_to_left() {
    let p = page(
        "<div dir=rtl style='display:flex;width:300px'><div id=a style='width:50px;height:10px'></div><div id=b style='width:60px;height:10px'></div></div>",
    );
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 250,0 50x10"]);
    assert_eq!(boxes(&p, "div#b"), ["block <div#b> 190,0 60x10"]);
}

#[test]
fn an_inline_block_is_one_unit_in_the_order() {
    let p = page("<p dir=rtl>\u{05D0} <span id=i style='display:inline-block;width:30px;height:10px'></span> b</p>");
    // Visual order from left to right: "b", the space, the inline-block, the space, the Hebrew letter. A text
    // of spaces has no item.
    assert_eq!(texts(&p), [t("b", 130.0, false), t("\u{05D0} ", 180.0, true)]);
    assert_eq!(boxes(&p, "span#i").len(), 1);
    assert!(boxes(&p, "span#i")[0].contains(" 150,"), "{:?}", boxes(&p, "span#i"));
}

#[test]
fn a_text_control_from_right_to_left_has_its_text_at_the_right() {
    let p = page("<input dir=rtl id=i style='width:200px;padding:0;border:0;font-size:20px' value='\u{05D0}\u{05D1} ab'>");
    // The content box is 200 pixels wide. The value is 5 characters: 50 pixels at the right end.
    assert_eq!(texts(&p), [t("ab", 150.0, false), t("\u{05D0}\u{05D1} ", 170.0, true)]);
}

#[test]
fn a_column_flex_container_from_right_to_left_aligns_its_items_at_the_right() {
    let p = page("<div dir=rtl style='display:flex;flex-direction:column;align-items:flex-start;width:300px'><div id=a style='width:50px;height:10px'></div></div>");
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 250,0 50x10"]);
}

#[test]
fn a_grid_from_right_to_left_has_its_first_column_at_the_right() {
    let p = page(
        "<div dir=rtl style='display:grid;grid-template-columns:100px 50px;width:300px'><div id=a style='height:10px'></div><div id=b style='height:10px'></div>
         <div id=c style='height:10px;width:20px;justify-self:start'></div></div>",
    );
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 200,0 100x10"]);
    assert_eq!(boxes(&p, "div#b"), ["block <div#b> 150,0 50x10"]);
    // `justify-self: start` is the right side of the area.
    assert_eq!(boxes(&p, "div#c"), ["block <div#c> 280,10 20x10"]);
}

#[test]
fn a_table_from_right_to_left_has_its_first_column_at_the_right() {
    let p = page(
        "<table dir=rtl style='border-spacing:0'><tr><td id=a style='width:40px;padding:0'>x</td><td id=b style='width:60px;padding:0'>y</td></tr></table>",
    );
    let a = boxes(&p, "td#a");
    let b = boxes(&p, "td#b");
    assert!(a[0].starts_with("cell <td#a> 60,"), "{a:?}");
    assert!(b[0].starts_with("cell <td#b> 0,"), "{b:?}");
}

#[test]
fn a_block_with_too_much_width_overflows_to_the_left_from_right_to_left() {
    // The margins are over-constrained: the left margin (the end margin) changes.
    let p = page("<div dir=rtl style='width:300px'><div id=a style='width:100px;height:10px;margin-right:20px'></div></div>");
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 180,0 100x10"]);
}

#[test]
fn the_properties_of_the_inline_axis_follow_the_direction() {
    let p = page(
        "<div dir=rtl style='width:300px'><div id=a style='height:10px;margin-inline-start:20px;padding-inline-end:5px;width:50px'></div></div>",
    );
    // `margin-inline-start` is the right margin; `padding-inline-end` is the left padding.
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 225,0 55x10"]);
    let p = page("<div style='width:300px'><div id=a style='height:10px;margin-inline-start:20px;width:50px'></div></div>");
    assert_eq!(boxes(&p, "div#a"), ["block <div#a> 20,0 50x10"]);
}

#[test]
fn a_list_from_right_to_left_has_its_markers_at_the_right() {
    let p = page("<ol dir=rtl style='margin:0;width:200px'><li id=i>\u{05D0}</li></ol>");
    // The padding at the start of the list (40 pixels) is at the right of the item.
    assert_eq!(boxes(&p, "li#i"), ["block <li#i> 0,0 200x20"]);
    // The marker "1." is in that padding, after the right edge of the item. Its period and its space are at the left of its
    // number: they have the direction of the list, and the number goes from left to right.
    assert_eq!(texts(&p), [t(". ", 200.0, true), t("1", 220.0, false), t("\u{05D0}", 190.0, true)]);
    // A marker in the line is the first content of the line, at the right, with a space after it.
    let p = page("<ol dir=rtl style='margin:0;padding:0;width:200px;list-style-position:inside'><li>\u{05D0}</li></ol>");
    assert_eq!(texts(&p), [t("\u{05D0}", 160.0, true), t(". ", 170.0, true), t("1", 190.0, false)]);
    // A bullet and a string are at the right too.
    let p = page("<ul dir=rtl style='margin:0;width:200px;list-style-type:\"ab\"'><li>\u{05D0}</li></ul>");
    assert_eq!(texts(&p), [t("ab", 200.0, false), t("\u{05D0}", 190.0, true)]);
    // A marker with letters from right to left in a list from left to right keeps its visual order.
    let p = page("<ul style='margin:0;width:200px;list-style-type:\"\u{05D0}1\"'><li>a</li></ul>");
    assert_eq!(texts(&p), [t("1", 14.0, false), t("\u{05D0}", 24.0, true), t("a", 40.0, false)]);
}
