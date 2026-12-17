//! The spaces at the end of a line of `white-space: pre-wrap` hang (CSS Text 4, section 4.3.2, phase II): they do
//! not make the line overflow, they do not move the alignment, and a line break of the engine gives them no
//! width in the size of the content.
//!
//! The Text interface is `FixedText`. With `font-size: 20px`, a Latin character and a space are 10 pixels wide.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::paint::DisplayItem;

fn page(body: &str) -> Harness {
    harness(&format!(
        "{PLAIN}<style>p{{margin:0;white-space:pre-wrap;width:60px}} .f{{float:left;width:auto}}</style>{body}\
         <script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e;\
         </script>"
    ))
}

fn eval(body: &str, script: &str) -> String {
    page(body).page.eval(script).unwrap()
}

const HIGHLIGHT: Color = Color { r: 0xb3, g: 0xd4, b: 0xfc, a: 0xff };

/// The rectangle of the highlight when the characters from `a` to `b` of the first text of the element `m` are
/// selected. A part without a width has no rectangle.
fn highlight(body: &str, a: usize, b: usize) -> Option<Rect> {
    let mut h = page(body);
    h.page.eval(&format!("getSelection().setBaseAndExtent(m.firstChild, {a}, m.firstChild, {b}); 0")).unwrap();
    h.settle();
    let rects = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Rect { rect, color, .. } if *color == HIGHLIGHT && rect.width > 0.0 && rect.height > 0.0 => Some(*rect),
        _ => None,
    });
    rects.reduce(|a, b| a.union(&b))
}

/// The left end and the right end of the highlight.
fn ends(body: &str, a: usize, b: usize) -> String {
    highlight(body, a, b).map_or("none".to_string(), |r| format!("{} {}", r.x, r.right()))
}

#[test]
fn the_spaces_do_not_move_the_alignment() {
    // The line is 60 pixels wide. The spaces are in `aa`, and the next word does not fit.
    let text = "aa  bbbbb";
    assert_eq!(ends(&format!("<p id=m>{text}</p>"), 0, 2), "0 20");
    assert_eq!(ends(&format!("<p id=m style='text-align:right'>{text}</p>"), 0, 2), "40 60");
    assert_eq!(ends(&format!("<p id=m style='text-align:center'>{text}</p>"), 0, 2), "20 40");
    assert_eq!(ends(&format!("<p id=m style='text-align:end'>{text}</p>"), 0, 2), "40 60");
    // The spaces of a justified line take none of the free space.
    let justified = format!("<p id=m style='text-align:justify'>a b  cccc</p>");
    assert_eq!(ends(&justified, 0, 1), "0 10");
    assert_eq!(ends(&justified, 2, 3), "50 60");
    assert_eq!(ends(&justified, 3, 5), "none");
    // The last line and a line before a forced line break: the spaces hang only if they do not fit.
    assert_eq!(ends("<p id=m style='text-align:right'>aa  </p>", 0, 2), "20 40");
    assert_eq!(ends("<p id=m style='text-align:right'>aa  \nb</p>", 0, 2), "20 40");
    assert_eq!(ends("<p id=m style='text-align:right'>aaaaa   \nb</p>", 0, 5), "0 50");
    // The spaces of `break-spaces` take room, and the spaces of `pre` too.
    assert_eq!(ends("<p id=m style='text-align:right;white-space:break-spaces'>aa  bbbbb</p>", 0, 2), "20 40");
    assert_eq!(ends("<p id=m style='text-align:right;white-space:pre'>aa  </p>", 0, 2), "20 40");
}

#[test]
fn the_spaces_do_not_make_the_box_overflow() {
    let width = |body: &str| eval(body, "String(m.scrollWidth)");
    assert_eq!(width("<p id=m style='overflow:hidden'>aaaaa    bbb</p>"), "60");
    assert_eq!(width("<p id=m style='overflow:auto'>aaaaaa    </p>"), "60");
    assert_eq!(width("<p id=m style='overflow:auto'>aaaaa    \nb</p>"), "60");
    assert_eq!(width("<p id=m style='overflow:auto;direction:rtl'>aaaaa    bbb</p>"), "60");
    // An inline box around the spaces and after them does not change this.
    assert_eq!(width("<p id=m style='overflow:auto'><b>aaaaa  <i>  </i></b>  <u>bbb</u></p>"), "60");
    // A border between the spaces and the end of the line: the spaces do not hang.
    assert_eq!(width("<p id=m style='overflow:auto'><b style='border-right:5px solid'>aaaaa    </b>bbb</p>"), "95");
    assert_eq!(width("<p id=m style='overflow:auto;white-space:pre'>aaaaa    \nb</p>"), "90");
    // An ellipsis does not replace text because of the spaces.
    let h = page("<p style='overflow:hidden;text-overflow:ellipsis'>aaaaaa    bbb</p>");
    assert_eq!(h.texts(), ["aaaaaa", "bbb"]);
}

#[test]
fn the_size_of_the_content_reads_the_spaces_before_a_forced_break() {
    let width = |style: &str, text: &str| eval(&format!("<p class=f id=m style='{style}'>{text}</p>"), "String(m.offsetWidth)");
    // Without a limit of the width the spaces fit, so they do not hang.
    assert_eq!(width("", "aa  "), "40");
    assert_eq!(width("", "aa  \nbb"), "40");
    assert_eq!(width("", "aa   bb"), "70");
    // In the min-content width they do not fit, and they hang.
    assert_eq!(width("width:min-content", "aa  "), "20");
    assert_eq!(width("width:min-content", "aa   \nb"), "20");
    assert_eq!(width("width:min-content", "aa   bbb"), "30");
    assert_eq!(width("width:min-content", "   "), "0");
}

#[test]
fn the_rectangles_of_the_spaces_stay_in_the_line() {
    // Two of the four spaces have room.
    let line = "<p id=m>aaaa    bbb</p>";
    assert_eq!(ends(line, 4, 5), "40 50");
    assert_eq!(ends(line, 5, 6), "50 60");
    assert_eq!(ends(line, 6, 8), "none");
    // The letters keep their places.
    assert_eq!(ends(line, 2, 3), "20 30");
    // The free space of the alignment has room for the spaces too.
    assert_eq!(ends("<p id=m style='text-align:center'>aa   bbbbb</p>", 2, 5), "40 60");
    // A line from right to left: the spaces are at its left end.
    let rtl = "<p id=m dir=rtl>\u{05D0}\u{05D1}\u{05D2}\u{05D3}    \u{05D4}\u{05D5}\u{05D6}</p>";
    assert_eq!(ends(rtl, 0, 4), "20 60");
    assert_eq!(ends(rtl, 4, 5), "10 20");
    assert_eq!(ends(rtl, 6, 8), "none");
    assert_eq!(ends("<p id=m dir=rtl style='text-align:left'>\u{05D0}\u{05D1}  \u{05D2}\u{05D3}\u{05D4}\u{05D5}\u{05D6}</p>", 0, 2), "0 20");
    // A vertical line.
    let vertical = "<p id=m style='writing-mode:vertical-rl;width:auto;height:60px;text-align:ALIGN'>aaaa    bbb</p>";
    let part = |align: &str, a: usize, b: usize| {
        highlight(&vertical.replace("ALIGN", align), a, b).map(|r| (r.y, r.bottom()))
    };
    assert_eq!(part("start", 0, 4), Some((0.0, 40.0)));
    assert_eq!(part("start", 5, 8), Some((50.0, 60.0)));
    assert_eq!(part("end", 0, 4), Some((20.0, 60.0)));
}

#[test]
fn the_caret_of_an_editing_host_stays_in_the_line() {
    let mut h = page("<p id=m contenteditable style='text-align:right'>aaaa    bbb</p>");
    let mut caret = |offset: usize| {
        h.page.eval(&format!("m.focus(); getSelection().collapse(m.firstChild, {offset}); 0")).unwrap();
        h.settle();
        h.caret().map(|r| (r.x, r.y))
    };
    assert_eq!(caret(4), Some((60.0, 0.0)));
    assert_eq!(caret(6), Some((60.0, 0.0)));
    assert_eq!(caret(9), Some((40.0, 20.0)));
    // A click at the right of the line goes after the last space.
    let mut h = page("<p id=m contenteditable>aaaaa    \nb</p>");
    h.click(200.0, 10.0);
    assert_eq!(h.page.eval("String(getSelection().focusOffset)").unwrap(), "9");
    h.click(59.0, 10.0);
    assert!(h.page.eval("getSelection().focusOffset >= 6").unwrap() == "true");
    // Text after the last space goes to the next line when it does not fit.
    h.page.eval("getSelection().collapse(m.firstChild, 9); 0").unwrap();
    h.text("cc");
    assert_eq!(h.texts(), ["aaaaa", "cc", "b"]);
}

/// The left end of each text of a text area that is 100 pixels wide.
fn area(style: &str, value: &str) -> Vec<(String, f32)> {
    let h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px;{style}'>{value}</textarea>"));
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { text, origin, .. } => Some((text.trim_ascii().to_string(), origin.x)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_spaces_of_a_text_area_hang() {
    let t = |text: &str, x: f32| (text.to_string(), x);
    assert_eq!(area("text-align:right", "aaaaaa   bbbbb"), [t("aaaaaa", 40.0), t("bbbbb", 50.0)]);
    assert_eq!(area("text-align:center", "aaaaaa   bbbbb"), [t("aaaaaa", 20.0), t("bbbbb", 25.0)]);
    assert_eq!(area("text-align:right", "aaaaaa  \nbbbbb  "), [t("aaaaaa", 20.0), t("bbbbb", 30.0)]);
    assert_eq!(area("text-align:right", "aaaaaaaaa     \nb"), [t("aaaaaaaaa", 0.0), t("b", 90.0)]);
    let rtl = area("direction:rtl", "\u{05D0}\u{05D1}\u{05D2}\u{05D3}\u{05D4}\u{05D5}   \u{05D0}\u{05D1}\u{05D2}\u{05D3}\u{05D4}");
    // The text of the first line has its spaces: the letters go from 40 to 100, and the spaces are at the left of them.
    assert_eq!(rtl.iter().map(|t| t.1).collect::<Vec<_>>(), [10.0, 50.0]);
}

#[test]
fn the_text_of_a_text_area_does_not_scroll_for_the_spaces() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px'>aaaaaaaa</textarea>"));
    h.click(5.0, 10.0);
    h.key("End");
    h.text("     ");
    // The caret is at the right edge of the box.
    assert!(h.caret().is_some_and(|r| (99.0..=100.0).contains(&r.x) && r.y < 20.0));
    let x = |h: &Harness| h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Text { origin, .. } => Some(origin.x),
        _ => None,
    });
    // One pixel is the place of the caret.
    assert!(x(&h).is_some_and(|x| x >= -1.0), "{:?}", x(&h));
    h.text("b");
    assert_eq!(h.marked("t"), "aaaaaaaa     b|");
    assert!(h.caret().is_some_and(|r| (9.0..=10.0).contains(&r.x) && r.y >= 20.0));
    // The selection of the spaces stays in the box.
    h.page.eval("document.getElementById('t').setSelectionRange(8, 13); 0").unwrap();
    h.settle();
    let right = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Rect { rect, color, .. } if *color == HIGHLIGHT => Some(rect.right()),
        _ => None,
    });
    assert!(right.fold(0.0, f32::max) <= 106.0);
    // A press after the end of the line goes to its last place.
    let mut h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px'>aaaaaaaa     \nb</textarea>"));
    h.click(99.0, 10.0);
    assert_eq!(h.marked("t"), "aaaaaaaa  |   \nb");
    h.key("End");
    assert_eq!(h.marked("t"), "aaaaaaaa     |\nb");
}
