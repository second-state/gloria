//! The content keywords of the size properties (CSS Sizing 3): `min-content`, `max-content`, `fit-content`, and
//! `fit-content(<length-percentage>)` for `width`, `min-width`, `max-width`, `height`, and `flex-basis`.
//!
//! The Text interface is `FixedText`. With `font-size: 20px`, a Latin character is 10 pixels wide. The text
//! `aaa bbb ccc` has a min-content width of 30 pixels and a max-content width of 110 pixels.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};

const TEXT: &str = "aaa bbb ccc";

fn page(body: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let html = format!(
        "<!doctype html><style>body{{margin:0;font-size:20px;line-height:20px}} .flex{{display:flex;width:300px}} \
         .narrow{{display:flex;width:50px}} .grid{{display:grid;grid-template-columns:300px}} \
         .col{{display:flex;flex-direction:column;width:300px}}</style>{body}"
    );
    page.load_html(&html, "about:blank");
    page.pump();
    page
}

fn number(p: &mut Page, script: &str) -> f32 {
    p.eval(script).unwrap().parse().unwrap()
}

/// The width of the border box of the element with the id `m`.
fn width(body: &str) -> f32 {
    number(&mut page(body), "document.getElementById('m').getBoundingClientRect().width")
}

/// The height of the border box of the element with the id `m`.
fn height(body: &str) -> f32 {
    number(&mut page(body), "document.getElementById('m').getBoundingClientRect().height")
}

/// The width of an element with the style `style` and the text `TEXT` in a container with the class `class`.
fn item(class: &str, style: &str) -> f32 {
    width(&format!("<div class={class}><div id=m style='{style}'>{TEXT}</div></div>"))
}

#[test]
fn a_block_has_the_width_of_its_keyword() {
    assert_eq!(item("", "width:min-content"), 30.0);
    assert_eq!(item("", "width:max-content"), 110.0);
    assert_eq!(item("", "width:fit-content"), 110.0);
    // `fit-content` is not more than the available width, and not less than the min-content width.
    assert_eq!(width(&format!("<div style='width:50px'><div id=m style='width:fit-content'>{TEXT}</div></div>")), 50.0);
    assert_eq!(width(&format!("<div style='width:10px'><div id=m style='width:fit-content'>{TEXT}</div></div>")), 30.0);
}

#[test]
fn fit_content_with_a_length_has_the_limit_in_the_place_of_the_available_width() {
    assert_eq!(item("", "width:fit-content(60px)"), 60.0);
    assert_eq!(item("", "width:fit-content(10px)"), 30.0);
    assert_eq!(item("", "width:fit-content(500px)"), 110.0);
    // A percentage is a part of the width of the containing block.
    assert_eq!(width(&format!("<div style='width:200px'><div id=m style='width:fit-content(25%)'>{TEXT}</div></div>")), 50.0);
    // The limit is a width of the box that `box-sizing` names.
    assert_eq!(item("", "width:fit-content(60px);padding:0 5px"), 70.0);
    assert_eq!(item("", "width:fit-content(60px);padding:0 5px;box-sizing:border-box"), 60.0);
    assert_eq!(item("", "width:200px;max-width:fit-content(60px)"), 60.0);
    assert_eq!(item("", "width:0;min-width:fit-content(60px)"), 60.0);
    // A limit that is negative is not valid.
    assert_eq!(item("", "width:200px;width:fit-content(-1px)"), 200.0);
    let mut p = page("<div id=m style='min-width:fit-content(3em);max-width:fit-content(50%)'></div>");
    assert_eq!(p.eval("var s = getComputedStyle(document.getElementById('m')); s.minWidth + ' ' + s.maxWidth").unwrap(), "fit-content(60px) fit-content(50%)");
    assert_eq!(p.eval("CSS.supports('width', 'fit-content(10px)') + ' ' + CSS.supports('width', 'fit-content()')").unwrap(), "true false");
}

#[test]
fn the_minimum_and_the_maximum_of_a_block_read_the_keywords() {
    assert_eq!(item("", "width:0;min-width:min-content"), 30.0);
    assert_eq!(item("", "width:0;min-width:max-content"), 110.0);
    assert_eq!(item("", "width:200px;max-width:min-content"), 30.0);
    assert_eq!(item("", "width:200px;max-width:max-content"), 110.0);
}

#[test]
fn a_flex_item_has_the_width_of_its_keyword() {
    // The defect: the flex base size of an item with a keyword was the max-content width.
    assert_eq!(item("flex", "width:min-content"), 30.0);
    assert_eq!(item("flex", "width:max-content"), 110.0);
    assert_eq!(item("flex", "width:fit-content"), 110.0);
    assert_eq!(item("flex", "width:fit-content(60px)"), 60.0);
    // The item does not shrink below its min-content width, and it does not grow from its keyword without `flex-grow`.
    assert_eq!(item("narrow", "width:min-content"), 30.0);
    assert_eq!(item("narrow", "width:fit-content;flex-shrink:0"), 50.0);
    assert_eq!(item("narrow", "width:max-content;flex-shrink:0"), 110.0);
    // The padding is not in the keyword.
    assert_eq!(item("flex", "width:min-content;padding:0 5px"), 40.0);
    assert_eq!(item("flex", "width:min-content;padding:0 5px;box-sizing:border-box"), 40.0);
}

#[test]
fn the_flex_basis_reads_the_keywords() {
    assert_eq!(item("flex", "flex-basis:min-content"), 30.0);
    assert_eq!(item("flex", "flex-basis:max-content;width:20px"), 110.0);
    assert_eq!(item("flex", "flex-basis:fit-content(60px)"), 60.0);
    assert_eq!(item("flex", "flex:0 0 min-content"), 30.0);
    // `flex-basis: content` is not implemented: the declaration has no effect.
    assert_eq!(page("").eval("CSS.supports('flex-basis', 'min-content') + ' ' + CSS.supports('flex-basis', 'content')").unwrap(), "true false");
}

#[test]
fn the_minimum_and_the_maximum_of_a_flex_item_read_the_keywords() {
    assert_eq!(item("flex", "width:0;min-width:max-content"), 110.0);
    assert_eq!(item("flex", "width:0;min-width:min-content"), 30.0);
    assert_eq!(item("flex", "width:0;min-width:fit-content(60px)"), 60.0);
    assert_eq!(item("flex", "width:200px;max-width:min-content"), 30.0);
    assert_eq!(item("flex", "flex:1;max-width:max-content"), 110.0);
    assert_eq!(item("flex", "flex:1;max-width:fit-content(60px)"), 60.0);
    // An item that clips its content has no automatic minimum, but a keyword is a minimum.
    assert_eq!(item("narrow", "overflow:hidden;width:0;min-width:min-content"), 30.0);
}

#[test]
fn a_grid_item_has_the_width_of_its_keyword() {
    assert_eq!(item("grid", "width:min-content"), 30.0);
    assert_eq!(item("grid", "width:max-content"), 110.0);
    assert_eq!(item("grid", "width:fit-content(60px)"), 60.0);
    assert_eq!(item("grid", "max-width:min-content"), 30.0);
    assert_eq!(item("grid", "width:0;min-width:max-content"), 110.0);
    // The track gets the contribution of the keyword.
    let w = width(&format!("<div id=m style='display:inline-grid;grid-template-columns:auto'><div style='width:min-content'>{TEXT}</div></div>"));
    assert_eq!(w, 30.0);
}

#[test]
fn a_container_gets_the_contribution_of_a_keyword() {
    let inside = |style: &str| width(&format!("<div id=m style='float:left'><div style='{style}'>{TEXT}</div></div>"));
    assert_eq!(inside("width:min-content"), 30.0);
    assert_eq!(inside("width:max-content"), 110.0);
    assert_eq!(inside("width:fit-content(60px)"), 60.0);
    assert_eq!(inside("max-width:min-content"), 30.0);
    assert_eq!(inside("width:0;min-width:max-content"), 110.0);
    assert_eq!(inside("width:0;min-width:fit-content(60px)"), 60.0);
    // The same for the items of a flex container.
    let flex = |style: &str| width(&format!("<div id=m style='display:inline-flex'><div style='{style}'>{TEXT}</div></div>"));
    assert_eq!(flex("width:min-content"), 30.0);
    assert_eq!(flex("flex-basis:min-content;flex-shrink:0"), 30.0);
}

#[test]
fn other_boxes_have_the_width_of_their_keyword() {
    assert_eq!(item("", "position:absolute;width:min-content"), 30.0);
    assert_eq!(item("", "position:absolute;width:fit-content(60px)"), 60.0);
    assert_eq!(item("", "float:left;width:min-content"), 30.0);
    assert_eq!(item("", "display:inline-block;width:min-content"), 30.0);
    assert_eq!(item("", "display:inline-block;width:fit-content(60px)"), 60.0);
}

#[test]
fn a_keyword_on_the_block_axis_is_the_initial_value() {
    // CSS Sizing 3, section 3.2: a content keyword is for the inline axis. For a height it is `auto` or `none`.
    for kw in ["min-content", "max-content", "fit-content", "fit-content(5px)"] {
        assert_eq!(height(&format!("<div id=m style='width:30px;height:{kw}'>{TEXT}</div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div id=m style='width:30px;height:10px;min-height:{kw}'>{TEXT}</div>")), 10.0, "{kw}");
        assert_eq!(height(&format!("<div id=m style='width:30px;max-height:{kw}'>{TEXT}</div>")), 60.0, "{kw}");
        // The main axis of a column is the block axis.
        assert_eq!(height(&format!("<div class=col><div id=m style='width:30px;height:{kw}'>{TEXT}</div></div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div class=col><div id=m style='width:30px;flex-basis:{kw}'>{TEXT}</div></div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div class=col style='height:200px'><div id=m style='flex:1;max-height:{kw}'>{TEXT}</div></div>")), 200.0, "{kw}");
    }
    // An item with a keyword for its height does not stretch: its height is not `auto`.
    assert_eq!(height(&format!("<div class=flex style='height:100px'><div id=m style='height:min-content'>{TEXT}</div></div>")), 20.0);
}
