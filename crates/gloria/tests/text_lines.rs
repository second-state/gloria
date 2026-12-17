//! `initial-letter`, `text-autospace`, `ruby-overhang`, `baseline-source`, and `text-decoration-inset`. The values and the
//! rectangles are compared with Chrome in `crates/gloria-ref/tests/chrome` (`initial-letter.html`, `text-spaces.html`).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::navigate::PageEvent;
use gloria::paint::DisplayItem;

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{html}"))
}

/// The texts of the display list with their places and their font sizes.
fn texts(h: &Harness) -> String {
    let list = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Text { text, origin, size, .. } => Some(format!("{text} {},{} {size}", origin.x, origin.y)),
        _ => None,
    });
    list.collect::<Vec<_>>().join("; ")
}

/// The lines of the decorations: `left..right`.
fn lines(h: &Harness) -> String {
    let list = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Line { from, to, .. } => Some(format!("{}..{}", from.x, to.x)),
        _ => None,
    });
    list.collect::<Vec<_>>().join("; ")
}

const LETTER: &str = "<style>p { margin: 0; width: 200px; line-height: 30px } p::first-letter { initial-letter: 3 }</style>";

#[test]
fn an_initial_letter_has_the_height_of_its_lines() {
    let check = |css: &str, expected: &str| {
        assert_eq!(texts(&page(&format!("{LETTER}<style>p::first-letter {{ {css} }}</style><p>A bb cc</p>"))), expected, "{css}");
    };
    // The baseline of the letter is the one of the third line, and the capital has the height from there to the first line.
    check("", "A 0,81 95; bb cc 47.5,21 20");
    check("initial-letter: 2 raise", "A 0,51 57.5; bb cc 28.75,51 20");
    check("initial-letter: 3 2", "A 0,81 95; bb cc 47.5,51 20");
    check("initial-letter: normal", "A 0,21 20;  bb cc 10,21 20");
    check("font-size: 5px; line-height: 900px; float: right", "A 152.5,81 95; bb cc 0,21 20");
}

#[test]
fn numbers_of_an_initial_letter_have_limits() {
    for value in ["1e30", "1e30 1", "1 2147483647", "3 raise", "1000000 drop"] {
        for css in ["", "writing-mode: vertical-rl", "direction: rtl", "zoom: 100", "font-size: 0", "columns: 3"] {
            let mut h = page(&format!("{LETTER}<style>p::first-letter {{ initial-letter: {value} }}</style><p style='{css}'>A bb cc</p>x"));
            h.settle();
        }
    }
}

#[test]
fn a_space_is_between_the_scripts() {
    let check = |css: &str, expected: &str| {
        assert_eq!(texts(&page(&format!("<p style='margin: 0; {css}'>\u{6c34}a\u{6c34}1 \u{6c34}</p>"))), expected, "{css}");
    };
    check("text-autospace: normal", "\u{6c34} 0,16 20; a 22.5,16 20; \u{6c34} 35,16 20; 1 \u{6c34} 57.5,16 20");
    check("text-autospace: no-autospace", "\u{6c34}a\u{6c34}1 \u{6c34} 0,16 20");
    check("text-autospace: normal; zoom: 2", "\u{6c34} 0,32 40; a 45,32 40; \u{6c34} 70,32 40; 1 \u{6c34} 115,32 40");
}

#[test]
fn an_annotation_goes_over_the_text_next_to_it() {
    let check = |css: &str, expected: &str| {
        assert_eq!(texts(&page(&format!("<p style='margin: 0; {css}'>aa<ruby>b<rt>cccccc</rt></ruby>dd</p>"))), expected, "{css}");
    };
    check("", "aa 0,26 20; b 25,26 20; cccccc 15,8 10; dd 40,26 20");
    check("ruby-overhang: none", "aa 0,26 20; b 30,26 20; cccccc 20,8 10; dd 50,26 20");
}

#[test]
fn a_box_selects_its_baseline() {
    let check = |css: &str, expected: &str| {
        assert_eq!(texts(&page(&format!("<p style='margin: 0'>a<b style='display: inline-block; {css}'>b<br>c</b></p>"))), expected, "{css}");
    };
    check("", "a 0,36 20; b 10,16 20; c 10,36 20");
    check("baseline-source: first", "a 0,16 20; b 10,16 20; c 10,36 20");
    // `vertical-align` is a shorthand that sets the source.
    check("baseline-source: first; vertical-align: baseline", "a 0,36 20; b 10,16 20; c 10,36 20");
}

#[test]
fn the_lines_of_a_decoration_have_insets() {
    let check = |css: &str, expected: &str| {
        let html = format!("<p style='margin: 0; width: 100px'><u style='text-decoration-inset: {css}'>aaaa<b>b</b> cccccccc</u></p>");
        assert_eq!(lines(&page(&html)), expected, "{css}");
    };
    check("0px", "0..40; 40..50; 0..80");
    check("4px", "4..40; 40..50; 0..76");
    check("auto", "1..40; 40..50; 0..79");
    // A percentage is a part of the width of all pieces.
    check("-4px 10%", "-4..40; 40..50; 0..67");
    check("1e30px", "");
    check("-1e30px", "-33554432..40; 40..50; 0..33554510");
}

#[test]
fn a_change_gives_the_state_of_a_new_page() {
    let mut h = page(&format!("{LETTER}<p id=a>\u{6c34}a b <ruby>b<rt>cccccc</rt></ruby>dd <u>e <b style='display: inline-block'>b<br>c</b></u></p><script>const a = document.getElementById('a');</script>"));
    let changes = ["text-autospace: no-autospace", "ruby-overhang: none", "font-size: 30px", "line-height: 50px", "direction: rtl", "writing-mode: vertical-rl", "zoom: 1.5", ""];
    for css in changes {
        h.page.eval(&format!("a.style.cssText = {css:?}")).expect("the script runs");
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()), "{css}");
    }
    for css in ["text-decoration-inset: 3px", "text-decoration-inset: auto", "text-decoration-inset: 0px", "text-decoration-line: none"] {
        h.page.eval(&format!("a.querySelector('u').style.cssText = {css:?}")).expect("the script runs");
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()), "{css}");
    }
    for css in ["baseline-source: first", "baseline-source: last", "vertical-align: 2px"] {
        h.page.eval(&format!("a.querySelector('b').style.cssText = 'display: inline-block;' + {css:?}")).expect("the script runs");
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()), "{css}");
    }
    h.page.eval("document.styleSheets[1].insertRule('p::first-letter { initial-letter: 2 raise }', 2)").expect("the script runs");
    h.settle();
    assert_eq!(h.page.check_incremental(), Ok(()));
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. })));
}
