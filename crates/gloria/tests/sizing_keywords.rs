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

#[test]
fn calc_size_gives_a_width_from_the_width_of_its_basis() {
    // CSS Values 5, section 10: `size` is the width that the basis gives. The body is 400 pixels wide.
    assert_eq!(item("", "width:calc-size(auto, size)"), 400.0);
    assert_eq!(item("", "width:calc-size(auto, size * 0.5)"), 200.0);
    assert_eq!(item("", "width:calc-size(auto, size - 100px)"), 300.0);
    assert_eq!(item("", "width:calc-size(auto, 70px)"), 70.0);
    assert_eq!(item("", "width:calc-size(min-content, size + 10px)"), 40.0);
    assert_eq!(item("", "width:calc-size(min-content, 2 * (size + 10px))"), 80.0);
    assert_eq!(item("", "width:calc-size(max-content, size / 2)"), 55.0);
    assert_eq!(item("", "width:calc-size(fit-content, size)"), 110.0);
    assert_eq!(item("", "width:calc-size(any, 50px)"), 50.0);
    assert_eq!(item("", "width:calc-size(100px, size * 2)"), 200.0);
    assert_eq!(item("", "width:calc-size(50%, size / 2 + 10px)"), 110.0);
    assert_eq!(width(&format!("<div style='width:200px'><div id=m style='width:calc-size(min-content, size + 10%)'>{TEXT}</div></div>")), 50.0);
    // A result below zero is zero.
    assert_eq!(item("", "width:calc-size(min-content, size - 100px)"), 0.0);
    // `size` is the width of the box that `box-sizing` names.
    assert_eq!(item("", "width:calc-size(min-content, size * 2);padding:0 5px"), 70.0);
    assert_eq!(item("", "width:calc-size(min-content, size * 2);padding:0 5px;box-sizing:border-box"), 80.0);
}

#[test]
fn calc_size_gives_a_height_from_the_height_of_the_content() {
    let h = |style: &str| height(&format!("<div id=m style='width:30px;{style}'>{TEXT}</div>"));
    assert_eq!(h("height:calc-size(auto, size)"), 60.0);
    assert_eq!(h("height:calc-size(auto, size * 0.5)"), 30.0);
    assert_eq!(h("height:calc-size(auto, size + 10px)"), 70.0);
    assert_eq!(h("height:calc-size(auto, 0px)"), 0.0);
    // A content keyword is `auto` on the block axis.
    assert_eq!(h("height:calc-size(min-content, size / 2)"), 30.0);
    assert_eq!(h("height:calc-size(auto, size * 0.5);padding:10px 0"), 50.0);
    assert_eq!(h("height:calc-size(auto, size * 0.5);padding:10px 0;box-sizing:border-box"), 40.0);
    assert_eq!(h("height:calc-size(auto, size * 0.5);max-height:20px"), 20.0);
    // The other kinds of container.
    let kinds = ["display:flex", "display:grid", "display:flow-root", "columns:1", "display:flex;flex-direction:column"];
    for kind in kinds {
        let got = height(&format!("<div id=m style='width:30px;{kind};height:calc-size(auto, size * 0.5)'><div>{TEXT}</div></div>"));
        assert_eq!(got, 30.0, "{kind}");
    }
}

#[test]
fn calc_size_works_for_the_items_of_the_containers() {
    assert_eq!(item("flex", "width:calc-size(auto, size * 0.5)"), 55.0);
    assert_eq!(item("flex", "width:calc-size(min-content, size * 2)"), 60.0);
    // A grid item with `calc-size()` does not stretch: `auto` is the `fit-content` width in its area.
    assert_eq!(item("grid", "width:calc-size(auto, size * 0.5)"), 55.0);
    assert_eq!(item("grid", "width:calc-size(max-content, size * 0.5)"), 55.0);
    // An item that stretches has the width or the height of the stretch as its `auto` size.
    assert_eq!(item("col", "width:calc-size(auto, size * 0.5)"), 150.0);
    assert_eq!(height(&format!("<div class=flex style='height:100px'><div id=m style='height:calc-size(auto, size * 0.5)'>{TEXT}</div></div>")), 50.0);
    assert_eq!(height(&format!("<div class=grid style='height:100px'><div id=m style='height:calc-size(auto, size * 0.5)'>{TEXT}</div></div>")), 10.0);
    // In a container without a definite height, the line has its height from the item: the item does not stretch.
    assert_eq!(height(&format!("<div class=flex><div id=m style='width:30px;height:calc-size(auto, size * 0.5)'>{TEXT}</div></div>")), 30.0);
    // The main size of an item in a column. The automatic minimum is the height of the content.
    let col = |style: &str| height(&format!("<div class=col><div id=m style='width:30px;{style}'>{TEXT}</div></div>"));
    assert_eq!(col("height:calc-size(auto, size * 0.5);min-height:0"), 30.0);
    assert_eq!(col("height:calc-size(auto, size * 0.5)"), 60.0);
    assert_eq!(col("height:calc-size(auto, size * 2)"), 120.0);
    // Boxes out of flow.
    assert_eq!(item("", "position:absolute;width:calc-size(auto, size * 0.5)"), 55.0);
    assert_eq!(item("", "position:absolute;left:0;right:0;width:calc-size(auto, size * 0.5)"), 200.0);
    assert_eq!(height(&format!("<div id=m style='position:absolute;top:0;bottom:0;height:calc-size(auto, size * 0.5)'>{TEXT}</div>")), 150.0);
    assert_eq!(item("", "float:left;width:calc-size(auto, size * 0.5)"), 55.0);
    assert_eq!(item("", "display:inline-block;width:calc-size(min-content, size * 2)"), 60.0);
    // The contribution to a container.
    let inside = |style: &str| width(&format!("<div id=m style='float:left'><div style='{style}'>{TEXT}</div></div>"));
    assert_eq!(inside("width:calc-size(min-content, size * 2)"), 60.0);
    assert_eq!(inside("width:calc-size(auto, size + 10px)"), 120.0);
}

#[test]
fn calc_size_parses_only_the_forms_that_are_implemented() {
    for bad in [
        "calc-size(auto)",
        "calc-size(auto, size * size)",
        "calc-size(auto, 10px / size)",
        "calc-size(auto, 5)",
        "calc-size(auto, size, size)",
        "calc-size(none, size)",
        "calc(size + 1px)",
        // The limits of the implementation: `size` in `min()`, `max()`, or `clamp()`, and `calc-size()` as a basis.
        "calc-size(auto, min(size, 10px))",
        "calc-size(calc-size(auto, size), size)",
    ] {
        assert_eq!(item("", &format!("width:200px;width:{bad}")), 200.0, "{bad}");
    }
    let mut p = page(
        "<div id=m style='display:none;width:calc-size(auto, size);height:calc-size(min-content, size * 0.5 + 1em)'></div>\
         <div id=n style='display:none;width:calc-size(any, 5em);height:calc-size(auto, size - 10%)'></div>",
    );
    let read = "var s = getComputedStyle(document.getElementById('m')), t = getComputedStyle(document.getElementById('n')); \
                [s.width, s.height, t.width, t.height].join('|')";
    assert_eq!(p.eval(read).unwrap(), "calc-size(auto, size)|calc-size(min-content, size * 0.5 + 20px)|100px|calc-size(auto, size - 10%)");
    let supports = "[CSS.supports('width', 'calc-size(auto, size)'), CSS.supports('height', 'calc-size(min-content, size + 1px)'), \
                    CSS.supports('min-height', 'calc-size(auto, size)'), CSS.supports('flex-basis', 'calc-size(auto, size)'), \
                    CSS.supports('interpolate-size', 'allow-keywords'), CSS.supports('interpolate-size', 'numeric-only')].join()";
    assert_eq!(p.eval(supports).unwrap(), "true,true,false,false,true,true");
}
