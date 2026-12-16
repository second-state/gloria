//! `::first-line` (CSS Pseudo-Elements 4, section 2.1). The pages `first-line*.html` of `gloria-ref/tests/chrome` compare
//! the lines with the lines of Chrome.

mod common;

use common::{harness, Harness};

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The text of each text item of the display list with its color.
fn texts(h: &mut Harness) -> Vec<(String, String)> {
    h.settle();
    let list = h.page.display_list();
    list.items
        .iter()
        .filter_map(|i| match i {
            gloria::paint::DisplayItem::Text { text, color, .. } => Some((text.to_string(), format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b))),
            _ => None,
        })
        .collect()
}

fn joined(h: &mut Harness, color: &str) -> String {
    texts(h).iter().filter(|t| t.1 == color).map(|t| t.0.as_str()).collect::<Vec<_>>().join("|")
}

#[test]
fn a_first_line_with_another_text_keeps_each_letter() {
    // The upper case of "\u{df}" has two letters: the offsets of the two lines are different.
    for (text, all) in [("a\u{df}b \u{df}\u{df} cd \u{df}e fg hi", true), ("\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}\u{df}abcdef", true), ("ab cd", false)] {
        let mut h = harness(&format!(
            "<!DOCTYPE html><style>p {{ width: 60px; font-size: 10px; color: #00f; overflow-wrap: anywhere }} p::first-line {{ text-transform: uppercase; color: #f00 }}</style><p>{text}</p>"
        ));
        let (first, rest) = (joined(&mut h, "ff0000"), joined(&mut h, "0000ff"));
        assert!(!first.is_empty() && rest.is_empty() != all, "{text}: {first} / {rest}");
        let rest: String = rest.split(['|', ' ']).collect();
        let upper = |s: &str| s.replace(['|', ' '], "").replace('\u{df}', "SS").to_uppercase();
        assert_eq!(upper(&first) + &upper(&rest), upper(text), "{text}");
    }
}

#[test]
fn the_styles_of_the_first_line() {
    let mut h = harness(
        "<!DOCTYPE html><style>div { color: #00f; width: 400px } div::first-line { color: #f00; --c: #0f0; margin: 50px; display: none; position: absolute }
         .v { color: var(--c, #00f) } div::before { content: 'before' } .w::before { color: #123456 } .w::first-letter { color: #654321 }</style>
         <div>one <span class=v>var</span> <span>span</span><br>two <span class=v>var</span></div><div class=w>letter</div><p>",
    );
    assert_eq!(joined(&mut h, "ff0000"), "before|one |span|letter");
    assert_eq!(joined(&mut h, "00ff00"), "var");
    assert_eq!(joined(&mut h, "0000ff"), "two |var");
    assert_eq!(joined(&mut h, "123456"), "efore");
    assert_eq!(joined(&mut h, "654321"), "b");
    let read = "(s => [s.color, s.marginLeft, s.display, s.position].join())(getComputedStyle(document.querySelector('div'), '::first-line'))";
    assert_eq!(js(&mut h, read), "rgb(255, 0, 0),0px,inline,static");
    assert_eq!(js(&mut h, "CSS.supports('selector(p::first-line)')"), "true");
}

#[test]
fn a_change_of_paint_needs_no_layout() {
    let mut h = harness(
        "<!DOCTYPE html><style>p { width: 100px } p::first-line { color: #f00 } .on::first-line { color: #0f0 } b:hover { color: #00f }</style><p>one two three four <b>five</b> six seven</p>",
    );
    h.settle();
    let before = js(&mut h, "document.querySelector('p').getBoundingClientRect().height");
    js(&mut h, "document.querySelector('p').className = 'on'");
    assert!(!joined(&mut h, "00ff00").is_empty());
    h.page.check_incremental().unwrap();
    js(&mut h, "document.styleSheets[0].deleteRule(1); document.styleSheets[0].deleteRule(1)");
    assert!(joined(&mut h, "00ff00").is_empty() && joined(&mut h, "ff0000").is_empty());
    h.page.check_incremental().unwrap();
    assert_eq!(js(&mut h, "document.querySelector('p').getBoundingClientRect().height"), before);
}

/// The boxes out of flow in an annotation of ruby are in the tree one time, also if the paragraph has two passes.
#[test]
fn the_positioned_boxes_of_annotations() {
    let ruby = "<ruby>ba<rt>n<i style='position:absolute;width:5px;height:5px;background:#0f0'></i></rt></ruby> ";
    for count in [1, 6] {
        let mut h = harness(&format!(
            "<!DOCTYPE html><style>p {{ width: 60px; font-size: 10px }} p::first-line {{ color: red }}</style><p>{}<ruby><ruby>a<rt>b<s style='position:absolute'>c</s></rt></ruby><rt>d<u style='position:absolute'>e</u></rt></ruby> end</p>",
            ruby.repeat(count)
        ));
        h.settle();
        let squares = h.page.display_list().items.iter().filter(|i| matches!(i, gloria::paint::DisplayItem::Rect { color, .. } if color.g == 255 && color.r == 0)).count();
        assert_eq!(squares, count);
        for text in ["c", "e"] {
            assert_eq!(texts(&mut h).iter().filter(|t| t.0 == text).count(), 1, "{text}");
        }
    }
}

/// A long paragraph has at most two sets of units, and the boxes of the second line do not read the first one again.
#[test]
fn a_long_paragraph() {
    let work = |n: usize, css: &str| {
        let html = format!("<!DOCTYPE html><style>{css}</style><p>{}</p>", "word <b>bold</b> ".repeat(n));
        let before = gloria::work::items_done();
        let mut h = harness(&html);
        h.settle();
        gloria::work::items_done() - before
    };
    let (small, large) = (work(1000, "p::first-line { color: red }"), work(10000, "p::first-line { color: red }"));
    assert!(large <= small * 12, "{small} {large}");
    let plain = work(10000, "");
    assert!(large <= plain * 3, "{plain} {large}");
}

/// The style of the second paragraph has the values of the line style of its parent, but it is a style of its own.
#[test]
fn a_block_gets_a_first_line_with_the_values_of_its_parent() {
    let mut h = harness("<!DOCTYPE html><style>div::first-line, .on::first-line { color: #0f0 }</style><div><p>one</p><p id=p>two</p></div>");
    assert_eq!(joined(&mut h, "00ff00"), "one");
    js(&mut h, "p.className = 'on'");
    assert_eq!(joined(&mut h, "00ff00"), "one|two");
    h.page.check_incremental().unwrap();
    js(&mut h, "p.className = ''");
    assert_eq!(joined(&mut h, "00ff00"), "one");
    h.page.check_incremental().unwrap();
}
