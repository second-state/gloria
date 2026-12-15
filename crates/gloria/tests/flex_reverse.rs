//! The margins and the baselines of the items of a flex container whose main axis or cross axis is reversed
//! (CSS Flexbox 1, section 9): the start margin of an item is on the side where the axis starts.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};

/// The `offsetLeft,offsetTop` of each item in a container of 100 by 100 pixels. An item is 20 by 20 pixels.
fn places(container: &str, items: &[&str]) -> String {
    eval(container, items, "items.map((i) => i.offsetLeft + ',' + i.offsetTop).join(' ')")
}

fn eval(container: &str, items: &[&str], script: &str) -> String {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let items: String = items.iter().map(|s| format!("<div style='{s}'>a</div>")).collect();
    page.load_html(
        &format!(
            "<!doctype html><style>body{{margin:0;font-size:20px;line-height:20px}} #f{{display:flex;position:relative;width:100px;height:100px}} #f>div{{width:20px}}</style>\
             <div id=f style='{container}'>{items}</div>"
        ),
        "about:blank",
    );
    page.pump();
    page.eval(&format!("const items = [...document.getElementById('f').children]; {script}")).unwrap()
}

#[test]
fn the_main_start_margin_of_a_reversed_column_is_the_bottom_margin() {
    assert_eq!(places("flex-direction:column-reverse", &["margin-top:10px", ""]), "0,80 0,50");
    assert_eq!(places("flex-direction:column-reverse", &["margin-bottom:10px", ""]), "0,70 0,50");
    assert_eq!(places("flex-direction:column", &["margin-top:10px", ""]), "0,10 0,30");
    assert_eq!(places("flex-direction:row-reverse", &["margin-left:10px", ""]), "80,0 50,0");
}

#[test]
fn the_cross_start_margin_of_wrap_reverse_is_on_the_side_of_the_cross_start() {
    let row = "flex-wrap:wrap-reverse;align-content:flex-start";
    assert_eq!(places(row, &["margin-top:10px"]), "0,80");
    assert_eq!(places(row, &["margin-bottom:10px"]), "0,70");
    let column = "flex-direction:column;flex-wrap:wrap-reverse;align-content:flex-start";
    assert_eq!(places(column, &["margin-left:10px"]), "80,0");
    assert_eq!(places(column, &["margin-right:10px"]), "70,0");
    // With `direction: rtl`, the two changes of the cross axis cancel.
    assert_eq!(places(&format!("direction:rtl;{column}"), &["margin-left:10px"]), "10,0");
    assert_eq!(places("direction:rtl;flex-direction:column;align-items:flex-start", &["margin-right:10px"]), "70,0");
}

#[test]
fn an_auto_margin_of_a_reversed_axis_takes_the_space_on_its_own_side() {
    let script = "items.map((i) => i.offsetTop + ' ' + getComputedStyle(i).marginTop + ' ' + getComputedStyle(i).marginBottom).join()";
    assert_eq!(eval("flex-direction:column-reverse", &["margin-top:auto"], script), "80 80px 0px");
    assert_eq!(eval("flex-direction:column-reverse", &["margin-bottom:auto"], script), "0 0px 80px");
    assert_eq!(eval("flex-wrap:wrap-reverse", &["margin-top:auto"], script), "80 80px 0px");
    assert_eq!(eval("flex-wrap:wrap-reverse", &["margin-bottom:auto"], script), "0 0px 80px");
}

#[test]
fn the_baselines_align_in_wrap_reverse() {
    // The line starts at the bottom. The last item has the largest distance from its baseline to its bottom edge,
    // so it touches the edge of the line, and the other baselines follow it.
    let tops = places("flex-wrap:wrap-reverse;align-content:flex-start;align-items:baseline", &["", "padding-top:10px", "padding-bottom:10px"]);
    assert_eq!(tops, "0,70 20,60 40,70");
}
