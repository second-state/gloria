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
