//! The rules in the gaps of a container (CSS Gap Decorations 1), the rows of columns (CSS Multi-column Layout 2),
//! `-webkit-mask-box-image`, and `-webkit-box-reflect`. The rectangles of the rules are the pixels of Chrome. The values and
//! the rectangles of the boxes are compared with Chrome in `crates/gloria-ref/tests/chrome`.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::DisplayItem;

const STYLE: &str = "<style>i { height: 40px; width: 40px }
.c { position: absolute; left: 0; top: 0; width: 150px; gap: 10px; row-rule: 2px solid red; column-rule: 2px solid blue }
.g { display: grid; grid: 40px 40px 40px / 40px 40px 40px }
.f { display: flex; flex-wrap: wrap; align-content: start }
.m { columns: 3; width: 140px; column-fill: auto } .m p { margin: 0; height: 20px }</style>";

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{STYLE}{html}"))
}

/// The rules of the display list with one color: `x,y width x height`.
fn rules(h: &Harness, red: bool) -> String {
    let list = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Border { rect, colors, .. } if (colors[0].r == 255) == red => Some(format!("{},{} {}x{}", rect.x, rect.y, rect.width, rect.height)),
        _ => None,
    });
    list.collect::<Vec<_>>().join("; ")
}

/// Compares the rules between the columns and between the rows.
fn check(class: &str, css: &str, content: &str, columns: &str, rows: &str) {
    let h = page(&format!("<div class='c {class}' style='{css}'>{content}</div>"));
    assert_eq!(rules(&h, false), columns, "{css}");
    assert_eq!(rules(&h, true), rows, "{css}");
}

fn items(n: usize) -> String {
    "<i></i>".repeat(n)
}

#[test]
fn a_grid_has_rules_in_its_gaps() {
    let span = format!("<i style='grid-column: span 2'></i>{}<i style='grid-row: span 2'></i><i></i>", items(3));
    check("g", "", &items(9), "44,0 2x140; 94,0 2x140", "0,44 140x2; 0,94 140x2");
    // An item in a gap cuts the rule, and `none` does not cut it.
    check("g", "", &span, "44,50 2x90; 94,0 2x140", "0,44 140x2; 0,94 90x2");
    check("g", "rule-break: none", &span, "44,0 2x140; 94,0 2x140", "0,44 140x2; 0,94 140x2");
    check("g", "rule-break: intersection", &items(9), "44,0 2x40; 44,50 2x40; 44,100 2x40; 94,0 2x40; 94,50 2x40; 94,100 2x40", "0,44 40x2; 50,44 40x2; 100,44 40x2; 0,94 40x2; 50,94 40x2; 100,94 40x2");
    check("g", "rule-break: intersection; rule-inset: -5px / -3px", &items(4), "44,-5 2x48; 44,47 2x46; 44,97 2x48; 94,-5 2x48; 94,47 2x46; 94,97 2x48", "-5,44 48x2; 47,44 46x2; 97,44 48x2; -5,94 48x2; 47,94 46x2; 97,94 48x2");
    check("g", "rule-visibility-items: between; rule-break: intersection", &items(5), "44,0 2x40; 44,50 2x40; 94,0 2x40", "0,44 40x2; 50,44 40x2");
}

#[test]
fn a_flex_container_has_rules_between_its_items_and_lines() {
    check("f", "", &items(8), "44,0 2x40; 94,0 2x40; 44,50 2x40; 94,50 2x40; 44,100 2x40", "0,44 150x2; 0,94 150x2");
    check("f", "rule-break: intersection", &format!("<i style='width: 60px'></i>{}", items(4)), "64,0 2x40; 44,50 2x40; 94,50 2x40", "0,44 40x2; 50,44 10x2; 70,44 20x2; 100,44 50x2");
}

#[test]
fn columns_have_rules_and_rows() {
    let text = |n: usize| "<p></p>".repeat(n);
    check("m", "column-height: 40px", &text(9), "44,0 2x40; 44,50 2x40; 94,0 2x40", "0,44 90x2");
    // Without `column-height`, the content goes into more columns.
    check("m", "height: 40px", &text(8), "44,0 2x40; 94,0 2x40; 144,0 2x40", "");
}

#[test]
fn the_rules_of_a_container_do_not_show_without_a_style() {
    for css in ["rule-style: none", "rule-width: 0", "gap: 0; display: grid", "visibility: hidden"] {
        check("g", css, &items(9), "", "");
    }
}

#[test]
fn a_change_of_the_rules_gives_the_state_of_a_new_page() {
    let mut h = page(&format!("<div id=a class='c g'>{}</div><script>const a = document.getElementById('a');</script>", items(9)));
    for css in ["rule-color: lime", "rule-width: 4px", "rule-style: none", "rule-break: intersection", "column-height: 10px", "display: block; columns: 5; height: 400px; column-fill: auto", "display: block; columns: 5; height: 400px; column-fill: auto; rule-visibility-items: all", "display: flex; rule-style: dotted", "margin-trim: block", "-webkit-box-reflect: below 2px", "-webkit-mask-box-image: linear-gradient(red, blue)", ""] {
        h.page.eval(&format!("a.style.cssText = {css:?}")).expect("the script runs");
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()), "{css}");
    }
}

/// The number of items with the matrix of a mirror image.
fn mirrors(h: &Harness) -> usize {
    h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::PushTransform { matrix } if matrix[0] * matrix[3] < 0.0)).count()
}

#[test]
fn a_reflection_is_the_mirror_image_at_a_side() {
    let matrix = |css: &str| {
        let h = page(&format!("<div style='position: absolute; left: 10px; top: 20px; width: 60px; height: 40px; background: red; -webkit-box-reflect: {css}'></div>"));
        h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushTransform { matrix } = i { Some(*matrix) } else { None })
    };
    assert_eq!(matrix("below 4px"), Some([1.0, 0.0, 0.0, -1.0, 0.0, 124.0]));
    assert_eq!(matrix("above 25%"), Some([1.0, 0.0, 0.0, -1.0, 0.0, 30.0]));
    assert_eq!(matrix("right"), Some([-1.0, 0.0, 0.0, 1.0, 140.0, 0.0]));
    assert_eq!(matrix("left 5px"), Some([-1.0, 0.0, 0.0, 1.0, 15.0, 0.0]));
    // The mirror image takes no events.
    let h = page("<div id=a style='width: 60px; height: 40px; -webkit-box-reflect: below'></div>");
    assert_eq!(h.page.hit_test(10.0, 30.0), Some(h.id("a")));
    assert_ne!(h.page.hit_test(10.0, 50.0), Some(h.id("a")));
}

#[test]
fn reflections_in_reflections_have_a_limit() {
    let nested = |n: usize| page(&format!("{}x{}", "<div style='background: red; -webkit-box-reflect: below'>".repeat(n), "</div>".repeat(n)));
    assert_eq!(mirrors(&nested(3)), 7);
    // 40 levels are 2^40 pictures without the limit.
    let h = nested(40);
    assert!(h.page.display_list().items.len() < 100_000);
    // The box itself shows when its mirror image does not.
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { .. })));
}

#[test]
fn a_mask_box_image_is_a_layer_of_the_mask() {
    let layers = |css: &str| {
        let h = page(&format!("<div style='width: 60px; height: 40px; background: red; {css}'>x</div>"));
        h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushEffect { mask: Some(m), .. } = i { Some(m.layers.iter().map(|l| l.items.len()).collect::<Vec<_>>()) } else { None })
    };
    assert_eq!(layers(""), None);
    assert_eq!(layers("-webkit-mask-box-image: linear-gradient(red, blue)"), Some(vec![1]));
    assert_eq!(layers("-webkit-mask-box-image: linear-gradient(red, blue) 10 / 10px; mask: linear-gradient(red, blue)").map(|l| l.len()), Some(2));
    // An image that is not there hides the box.
    let h = page("<div style='background: red; -webkit-mask-box-image: url(x.png)'>x</div>");
    assert!(!h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { .. })));
}

#[test]
fn large_numbers_in_the_gaps_have_a_limit() {
    // Each of these has many gaps, pieces, or rows.
    for css in ["display: grid; grid: repeat(1000, 1px) / repeat(1000, 1px); gap: 1px", "columns: 1000; column-height: 0.01px", "columns: 1; column-height: 0; row-gap: 0", "columns: 1; column-height: 1e-30px; row-gap: 1e30px", "rule-color: repeat(10000, red, blue), repeat(auto, lime)"] {
        page(&format!("<div class=c style='rule-visibility-items: all; {css}'>{}<p style='height: 30000px'></p><p style='column-span: all'>x</p>y</div>", items(20)));
    }
}
