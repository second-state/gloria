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
    assert_eq!(item("flex", "flex-basis:content;width:20px"), 110.0);
    assert_eq!(page("").eval("CSS.supports('flex-basis', 'min-content') + ' ' + CSS.supports('flex-basis', 'content')").unwrap(), "true true");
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
fn a_keyword_on_the_block_axis_is_the_height_of_the_content() {
    // `fit-content()` is for the inline axis only: here it is the initial value.
    for kw in ["min-content", "max-content", "fit-content", "fit-content(5px)"] {
        assert_eq!(height(&format!("<div id=m style='width:30px;height:{kw}'>{TEXT}</div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div id=m style='width:30px;height:10px;min-height:{kw}'>{TEXT}</div>")), if kw == "fit-content(5px)" { 10.0 } else { 60.0 }, "{kw}");
        assert_eq!(height(&format!("<div id=m style='width:30px;max-height:{kw}'>{TEXT}</div>")), 60.0, "{kw}");
        // The main axis of a column is the block axis.
        assert_eq!(height(&format!("<div class=col><div id=m style='width:30px;height:{kw}'>{TEXT}</div></div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div class=col><div id=m style='width:30px;flex-basis:{kw}'>{TEXT}</div></div>")), 60.0, "{kw}");
        assert_eq!(height(&format!("<div class=col style='height:200px'><div id=m style='flex:1;width:30px;max-height:{kw}'>{TEXT}</div></div>")), if kw == "fit-content(5px)" { 200.0 } else { 60.0 }, "{kw}");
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
        "calc-size(any, size)",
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
    assert_eq!(p.eval(read).unwrap(), "calc-size(auto, size)|calc-size(min-content, 20px + (0.5 * size))|100px|calc-size(auto, -10% + size)");
    let supports = "[CSS.supports('width', 'calc-size(auto, size)'), CSS.supports('height', 'calc-size(min-content, size + 1px)'), \
                    CSS.supports('min-height', 'calc-size(auto, size)'), CSS.supports('flex-basis', 'calc-size(auto, size)'), \
                    CSS.supports('interpolate-size', 'allow-keywords'), CSS.supports('interpolate-size', 'numeric-only')].join()";
    assert_eq!(p.eval(supports).unwrap(), "true,true,true,true,true,true");
}

// ---- `stretch` (CSS Sizing 4) ----

/// The border box of the element with the id `m`: its width and its height.
fn both(body: &str) -> (f32, f32) {
    let mut p = page(body);
    let mut side = |name: &str| number(&mut p, &format!("document.getElementById('m').getBoundingClientRect().{name}"));
    (side("width"), side("height"))
}

#[test]
fn stretch_fits_the_margin_box_of_a_block_into_its_containing_block() {
    assert_eq!(item("", "width:stretch"), 400.0);
    // The margin box has the size of the containing block for each value of `box-sizing`.
    for sizing in ["content-box", "border-box"] {
        let style = format!("box-sizing:{sizing};margin:10px 20px 30px 40px;padding:3px 5px;border:1px solid");
        assert_eq!(item("", &format!("width:stretch;{style}")), 340.0);
        assert_eq!(both(&format!("<div style='height:200px;overflow:hidden'><div id=m style='height:stretch;{style}'></div></div>")), (340.0, 160.0));
    }
    // An `auto` margin is zero.
    assert_eq!(item("", "width:stretch;margin:0 auto"), 400.0);
    // A size that is larger than the containing block without the margins is not negative.
    assert_eq!(item("", "width:stretch;margin:0 300px"), 0.0);
    // The old name is an alias.
    assert_eq!(both("<div style='height:200px'><div id=m style='width:-webkit-fill-available;height:-webkit-fill-available;margin:5px'></div></div>"), (390.0, 190.0));
    // The height of the viewport goes down through `html`.
    assert_eq!(both("<style>html{height:-webkit-fill-available} body{height:stretch}</style><div id=m style='height:50%'></div>"), (400.0, 150.0));
}

#[test]
fn stretch_without_a_definite_containing_block_is_the_initial_value() {
    assert_eq!(both(&format!("<div id=m style='height:stretch'>{TEXT}</div>")), (400.0, 20.0));
    assert_eq!(both(&format!("<div id=m style='min-height:stretch;max-height:stretch'>{TEXT}</div>")), (400.0, 20.0));
    assert_eq!(both("<div id=m style='max-height:stretch;height:500px'></div>"), (400.0, 500.0));
}

#[test]
fn the_minimum_and_the_maximum_read_stretch() {
    assert_eq!(item("", "width:0;min-width:stretch;margin:0 10px"), 380.0);
    assert_eq!(item("", "width:900px;max-width:stretch;margin:0 10px"), 380.0);
    let tall = |style: &str| both(&format!("<div style='height:200px;overflow:hidden'><div id=m style='{style}'></div></div>")).1;
    assert_eq!(tall("min-height:stretch;margin:10px"), 180.0);
    assert_eq!(tall("height:500px;max-height:stretch;margin:10px;padding:5px;box-sizing:border-box"), 180.0);
    assert_eq!(tall("height:500px;max-height:stretch;margin:10px;padding:5px"), 180.0);
}

#[test]
fn boxes_that_shrink_to_fit_read_stretch() {
    assert_eq!(item("", "float:left;width:stretch;margin:0 10px"), 380.0);
    assert_eq!(item("", "display:inline-block;width:stretch;margin:0 10px"), 380.0);
    assert_eq!(item("", "display:table;width:stretch;margin:0 10px"), 380.0);
    // A block that does not share the floats goes next to a float, as with `auto`.
    assert_eq!(width("<div style='float:left;width:100px;height:50px'></div><div id=m style='display:flow-root;width:stretch'>a</div>"), 300.0);
    // A replaced element.
    assert_eq!(both("<div style='height:100px'><canvas id=m width=40 height=20 style='display:block;width:stretch;margin:0 10px'></canvas></div>"), (380.0, 190.0));
    assert_eq!(both("<div style='height:100px'><canvas id=m width=40 height=20 style='display:block;height:stretch;margin:10px'></canvas></div>"), (160.0, 80.0));
    assert_eq!(both("<canvas id=m width=800 height=400 style='display:block;max-width:stretch;margin:0 10px'></canvas>"), (380.0, 190.0));
    // For the width of a container that has the width of its content, `stretch` is `auto`.
    assert_eq!(width(&format!("<div id=m style='float:left'><div style='width:stretch;margin:0 10px'>{TEXT}</div></div>")), 130.0);
    assert_eq!(width(&format!("<div id=m style='float:left'><div style='width:stretch;max-width:stretch;min-width:stretch'>{TEXT}</div></div>")), 110.0);
    assert_eq!(width(&format!("<div id=m style='float:left'><span style='display:inline-block;width:stretch;max-width:stretch;min-width:stretch'>{TEXT}</span></div>")), 110.0);
    assert_eq!(width("<div id=m style='float:left'><canvas width=40 height=20 style='width:stretch'></canvas></div>"), 40.0);
}

#[test]
fn a_flex_item_reads_stretch() {
    // The main axis of a row: `stretch` is the flex base size, and the item can shrink.
    assert_eq!(item("flex", "width:stretch;margin:0 10px"), 280.0);
    assert_eq!(item("flex", "flex-basis:stretch;margin:0 10px;padding:5px"), 280.0);
    assert_eq!(item("flex", "flex:0 0 -webkit-fill-available"), 300.0);
    assert_eq!(item("flex", "width:0;min-width:stretch"), 300.0);
    assert_eq!(item("flex", "flex:0 0 900px;max-width:stretch"), 300.0);
    assert_eq!(width("<div class=flex><div id=m style='flex-basis:stretch;min-width:0'></div><div style='flex:0 0 100px'></div></div>"), 200.0);
    // The cross axis of a row.
    let cross = |container: &str, style: &str| both(&format!("<div class=flex style='align-items:center;{container}'><div id=m style='{style}'>a</div><div style='height:60px'></div></div>")).1;
    assert_eq!(cross("height:100px", "height:stretch;margin:10px 0"), 80.0);
    assert_eq!(cross("height:100px", "min-height:stretch"), 100.0);
    assert_eq!(cross("height:100px", "height:200px;max-height:stretch"), 100.0);
    // A container without a definite height: the size is `auto`, so `align-self` decides.
    assert_eq!(cross("", "height:stretch"), 20.0);
    assert_eq!(cross("", "height:stretch;align-self:stretch"), 60.0);
    // The main axis of a column.
    let column = |container: &str, style: &str| both(&format!("<div class=col style='{container}'><div id=m style='{style}'>a</div></div>"));
    assert_eq!(column("height:200px", "height:stretch;margin:10px"), (280.0, 180.0));
    assert_eq!(column("height:200px", "flex-basis:stretch"), (300.0, 200.0));
    assert_eq!(column("height:200px", "min-height:stretch"), (300.0, 200.0));
    assert_eq!(column("height:200px", "flex:0 0 900px;max-height:stretch"), (300.0, 200.0));
    assert_eq!(column("", "height:stretch"), (300.0, 20.0));
    assert_eq!(column("", "flex-basis:stretch;min-height:stretch;max-height:stretch"), (300.0, 20.0));
    // The cross axis of a column.
    assert_eq!(column("align-items:center", "width:stretch;margin:0 10px"), (280.0, 20.0));
    // The width of a container that has the width of its content.
    assert_eq!(width(&format!("<div id=m style='display:inline-flex'><div style='flex-basis:stretch;max-width:stretch'>{TEXT}</div></div>")), 110.0);
}

#[test]
fn a_grid_item_reads_stretch() {
    let grid = |style: &str| both(&format!("<div class=grid style='grid-template-rows:100px;justify-items:start;align-items:start'><div id=m style='{style}'>{TEXT}</div></div>"));
    assert_eq!(grid("width:stretch;margin:10px"), (280.0, 20.0));
    assert_eq!(grid("height:stretch;margin:10px"), (110.0, 80.0));
    assert_eq!(grid("min-width:stretch;min-height:stretch"), (300.0, 100.0));
    assert_eq!(grid("width:900px;height:900px;max-width:stretch;max-height:stretch"), (300.0, 100.0));
    // A row that has the height of its content: the content gives the height of the row, then the item fills it.
    assert_eq!(both("<div class=grid style='grid-template-columns:100px 100px;align-items:start'><div id=m style='height:stretch'>a</div><div style='height:60px'></div></div>"), (100.0, 60.0));
}

#[test]
fn an_absolutely_positioned_box_reads_stretch() {
    let abs = |style: &str| both(&format!("<div style='position:relative;width:300px;height:200px'><div id=m style='position:absolute;{style}'>{TEXT}</div></div>"));
    assert_eq!(abs("width:stretch;height:stretch"), (300.0, 200.0));
    // The offsets that are not `auto` make the space smaller.
    assert_eq!(abs("width:stretch;height:stretch;left:10px;top:20px;margin:5px"), (280.0, 170.0));
    assert_eq!(abs("width:stretch;height:stretch;inset:10px 20px 30px 40px;padding:1px"), (240.0, 160.0));
    assert_eq!(abs("min-width:stretch;min-height:stretch;left:10px;top:20px"), (290.0, 180.0));
    assert_eq!(abs("width:900px;height:900px;max-width:stretch;max-height:stretch;left:10px;top:20px"), (290.0, 180.0));
    // Two offsets and an `auto` size: the minimum and the maximum read the same space.
    assert_eq!(abs("inset:10px;max-width:stretch;max-height:stretch"), (280.0, 180.0));
}

#[test]
fn stretch_reads_the_axes_of_the_writing_mode() {
    // The width is the block axis of a vertical flow: the containing block has a definite width.
    assert_eq!(both(&format!("<div style='writing-mode:vertical-rl;width:200px;height:100px'><div id=m style='width:stretch;margin:10px'>{TEXT}</div></div>")), (180.0, 80.0));
    assert_eq!(both(&format!("<div style='writing-mode:vertical-rl;width:200px;height:100px'><div id=m style='height:stretch;margin:10px'>{TEXT}</div></div>")), (40.0, 80.0));
    // A vertical flow in a horizontal one.
    assert_eq!(both(&format!("<div style='height:100px'><div id=m style='writing-mode:vertical-rl;width:stretch;margin:0 10px'>{TEXT}</div></div>")).0, 380.0);
    assert_eq!(both(&format!("<div style='height:100px'><div id=m style='writing-mode:vertical-rl;height:stretch;margin:10px 0'>{TEXT}</div></div>")).1, 80.0);
}

#[test]
fn css_supports_stretch() {
    let mut p = page("<div id=m style='min-width:-webkit-fill-available;max-height:stretch'></div>");
    for property in ["width", "height", "min-width", "min-height", "max-width", "max-height"] {
        for value in ["stretch", "-webkit-fill-available"] {
            assert_eq!(p.eval(&format!("CSS.supports('{property}', '{value}')")).unwrap(), "true", "{property}: {value}");
        }
    }
    assert_eq!(p.eval("CSS.supports('flex-basis', 'stretch') + ' ' + CSS.supports('flex-basis', '-webkit-fill-available')").unwrap(), "true false");
    assert_eq!(p.eval("var s = getComputedStyle(document.getElementById('m')); s.minWidth + ' ' + s.maxHeight").unwrap(), "stretch stretch");
}
