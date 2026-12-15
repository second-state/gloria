//! The sizes of the items of a flex container (CSS Flexbox 1, sections 4.5, 9.2, and 9.9). The expected values
//! are the values of Chrome 159 for the same page.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};

/// The border boxes of the elements in `html`, relative to a container that is 400 by 300 pixels: `x,y wxh`.
/// A character of the text is 10 pixels wide, and a line is 20 pixels high.
fn boxes(html: &str) -> String {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 800.0, height: 600.0, device_pixel_ratio: 1.0 });
    page.load_html(
        &format!("<!doctype html><style>body{{margin:0;font-size:20px;line-height:20px}} #c{{width:400px;height:300px}}</style><div id=c>{html}</div>"),
        "about:blank",
    );
    page.pump();
    page.eval(
        "const r = (v) => Math.round(v * 10) / 10;
         [...document.querySelectorAll('#c *')].map((e) => {
             const b = e.getBoundingClientRect();
             return `${r(b.x)},${r(b.y)} ${r(b.width)}x${r(b.height)}`;
         }).join(' | ')",
    )
    .unwrap()
}

const COLUMN: &str = "display:flex;flex-direction:column";

#[test]
fn a_flex_basis_of_zero_percent_is_content_in_a_column_without_a_height() {
    for overflow in ["hidden", "auto", "visible"] {
        let item = format!("flex:1;overflow:{overflow}");
        assert_eq!(boxes(&format!("<div style='{COLUMN}'><div style='{item}'>a</div></div>")), "0,0 400x20 | 0,0 400x20");
        // Nested columns: the content of the inner one gives each height.
        assert_eq!(
            boxes(&format!("<div style='{COLUMN}'><div style='{COLUMN};{item}'><div style='{item}'>a</div></div></div>")),
            "0,0 400x20 | 0,0 400x20 | 0,0 400x20"
        );
        // `min-height` is larger than the content, and smaller.
        assert_eq!(boxes(&format!("<div style='{COLUMN};min-height:50px'><div style='{item}'>a</div></div>")), "0,0 400x50 | 0,0 400x50");
        assert_eq!(boxes(&format!("<div style='{COLUMN};min-height:5px'><div style='{item}'>a</div></div>")), "0,0 400x20 | 0,0 400x20");
    }
    // With a height, the basis is zero. A basis of `0px` is zero in each container.
    let item = "flex:1;overflow:hidden";
    assert_eq!(
        boxes(&format!("<div style='{COLUMN};height:60px'><div style='{item}'>a</div><div style='{item}'>a b</div></div>")),
        "0,0 400x60 | 0,0 400x30 | 0,30 400x30"
    );
    assert_eq!(boxes(&format!("<div style='{COLUMN}'><div style='flex:1 1 0px;overflow:hidden'>a</div></div>")), "0,0 400x0 | 0,0 400x0");
}

#[test]
fn zero_percent_is_a_percentage_in_each_size() {
    // The height of the containing block is not known: the percentage is `auto`, or `none` for a limit.
    assert_eq!(boxes("<div><div style='height:0%'>a</div></div>"), "0,0 400x20 | 0,0 400x20");
    assert_eq!(boxes("<div><div style='max-height:0%'>a</div></div>"), "0,0 400x20 | 0,0 400x20");
    assert_eq!(boxes("<div style='height:50px'><div style='height:0%'>a</div></div>"), "0,0 400x50 | 0,0 400x0");
    // The product of a length and a negative number is a length.
    assert_eq!(boxes("<div><div style='height:calc(-1 * -30px)'>a</div></div>"), "0,0 400x30 | 0,0 400x30");
}

/// Each replaced box with a ratio of 2: an image, a canvas, a video with a poster, and an `svg` element.
fn replaced(style: &str) -> Vec<String> {
    const IMAGE: &str = "data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 width=%22100%22 height=%2250%22/>";
    vec![
        format!("<img style='{style}' src='{IMAGE}'>"),
        format!("<canvas style='{style}' width=100 height=50></canvas>"),
        format!("<video style='{style}' poster='{IMAGE}'></video>"),
        // The style sheet of the browser gives `overflow: hidden` to an `svg` element. Such an item has no
        // automatic minimum size.
        format!("<svg style='overflow:visible;{style}' viewBox='0 0 100 50'></svg>"),
    ]
}

/// Compares the box of each replaced element in a container with the expected box.
fn check(container: &str, item: &str, expected: &str) {
    for html in replaced(item) {
        let got = boxes(&format!("<div style='display:flex;{container}'>{html}</div>"));
        let got = got.split(" | ").nth(1).unwrap_or_default();
        assert_eq!(got, expected, "{container} / {html}");
    }
}

#[test]
fn a_replaced_item_that_stretches_in_a_row_keeps_its_ratio() {
    check("height:30px", "", "0,0 60x30");
    check("height:30px", "max-width:100%", "0,0 60x30");
    check("height:30px", "margin:5px;border:1px solid;padding:2px", "5,5 34x20");
    // The limits of the cross size and of the main size.
    check("height:100px", "max-height:60px", "0,0 120x60");
    check("height:30px", "min-height:40px", "0,0 80x40");
    check("height:30px", "max-width:40px", "0,0 40x30");
    check("height:30px", "min-width:80px", "0,0 80x30");
    // The automatic minimum size is the transferred size, so the item does not shrink below it.
    check("height:30px;width:40px", "", "0,0 60x30");
    check("height:30px;width:40px", "min-width:0", "0,0 40x30");
    check("height:30px", "flex-basis:20px", "0,0 60x30");
    check("height:30px", "flex-basis:200px", "0,0 200x30");
    check("height:30px", "width:80px", "0,0 80x30");
    // A definite height gives the width, also without the stretch.
    check("height:30px;align-items:center", "height:50%", "0,7.5 30x15");
    // `aspect-ratio` replaces the natural ratio.
    check("height:30px", "aspect-ratio:1", "0,0 30x30");
}

#[test]
fn a_replaced_item_that_stretches_in_a_column_keeps_its_ratio() {
    check("flex-direction:column;width:60px", "", "0,0 60x30");
    check("flex-direction:column;width:200px", "", "0,0 200x100");
    check("flex-direction:column;width:200px;height:30px", "", "0,0 200x100");
    check("flex-direction:column;width:200px;height:30px", "min-height:0", "0,0 200x30");
    check("flex-direction:column;width:200px", "max-height:30px", "0,0 200x30");
}

#[test]
fn a_replaced_item_without_a_definite_cross_size_has_its_own_size() {
    for item in &replaced("")[..3] {
        assert_eq!(boxes(&format!("<div style='display:flex;align-items:center;height:80px'>{item}</div>")), "0,0 400x80 | 0,15 100x50");
        assert_eq!(boxes(&format!("<div style='display:flex;align-items:flex-start;height:80px'>{item}</div>")), "0,0 400x80 | 0,0 100x50");
        // The line gets its height from the items, and the width of the image is known then.
        assert_eq!(boxes(&format!("<div style='display:flex'>{item}<div style='height:80px;width:10px'></div></div>")), "0,0 400x80 | 0,0 100x80 | 100,0 10x80");
        assert_eq!(boxes(&format!("<div style='display:flex;flex-wrap:wrap;height:80px'>{item}</div>")), "0,0 400x80 | 0,0 100x80");
    }
}

#[test]
fn a_box_with_aspect_ratio_gets_its_width_from_the_stretch() {
    assert_eq!(boxes("<div style='display:flex;height:30px'><div style='aspect-ratio:2'></div></div>"), "0,0 400x30 | 0,0 60x30");
    // `box-sizing` names the box with the ratio. With `auto`, it is the content box.
    let item = "box-sizing:border-box;padding:0 5px";
    assert_eq!(boxes(&format!("<div style='display:flex;height:30px'><div style='{item};aspect-ratio:2'></div></div>")), "0,0 400x30 | 0,0 60x30");
    assert_eq!(boxes(&format!("<div style='display:flex;height:30px'><div style='{item};aspect-ratio:auto 2'></div></div>")), "0,0 400x30 | 0,0 70x30");
}

#[test]
fn a_container_that_shrinks_to_fit_uses_the_flex_basis_of_its_items() {
    // `a a a` has a min-content width of 10 and a max-content width of 50.
    let width = |available: u32, item: &str| {
        let b = boxes(&format!("<div style='width:{available}px'><div style='float:left;display:flex'><div style='{item}'>a a a</div></div></div>"));
        b.split(" | ").nth(1).unwrap().to_string()
    };
    for (available, item, expected) in [
        // The item can neither grow nor shrink: its hypothetical size.
        (400, "flex:0 0 20px", "0,0 20x60"),
        (400, "flex:0 0 60px", "0,0 60x20"),
        (0, "flex:0 0 60px", "0,0 60x20"),
        (0, "flex:0 0 5px;overflow:hidden", "0,0 5x60"),
        // It can shrink only: not more than the basis. It can grow only: not less.
        (400, "flex:0 1 20px", "0,0 20x60"),
        (400, "flex:0 1 60px", "0,0 50x20"),
        (400, "flex:1 0 60px", "0,0 60x20"),
        (0, "flex:1 0 20px", "0,0 20x60"),
        // It can do the two, or its basis is a percentage: the contributions.
        (400, "flex:1", "0,0 50x20"),
        (400, "flex:1 1 20px", "0,0 50x20"),
        (400, "flex:1 1 60px", "0,0 50x20"),
        (400, "width:60px;flex:0 1 20px", "0,0 20x60"),
        (0, "flex:1 1 5px;overflow:hidden", "0,0 10x60"),
    ] {
        assert_eq!(width(available, item), expected, "{available} {item}");
    }
}
