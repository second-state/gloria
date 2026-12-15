//! Tests of positioned boxes: their paint order (CSS 2.2, appendix E; boxes with the same `z-index` paint in tree
//! order, and the hit test finds the last one), and their containing blocks.

mod common;

use common::*;
use gloria::geom::Color;
use gloria::paint::DisplayItem;

const BASE: &str = "<!doctype html><style>
    html, body { margin: 0 }
    .w { position: relative; width: 300px; height: 40px }
    .abs { position: absolute; left: 0; top: 0; width: 300px; height: 40px; background: rgb(1, 0, 0) }
    .rel { position: relative; width: 100px; height: 40px; background: rgb(2, 0, 0) }
    </style>";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The red parts of the rectangles of the display list, in paint order. Each box of a test has its own red part.
fn reds(h: &Harness) -> Vec<u8> {
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Rect { color: Color { r, g: 0, b: 0, .. }, .. } => Some(*r),
            _ => None,
        })
        .collect()
}

#[test]
fn an_absolute_box_is_below_the_positioned_boxes_after_it() {
    for display in ["block", "flex", "grid"] {
        let mut h = harness(&format!("{BASE}<div class=w style='display: {display}'><div class=abs></div><div class=rel id=r></div></div>"));
        assert_eq!(reds(&h), [1, 2], "{display}");
        assert_eq!(eval(&mut h, "document.elementFromPoint(10, 10).id"), "r", "{display}");
    }
    // The containing block is not the parent: the box goes to an ancestor in the layout.
    let h = harness(&format!("{BASE}<div class=w><div><div class=abs></div></div><p style='margin: 0'><b class=rel>text</b></p></div>"));
    assert_eq!(reds(&h), [1, 2]);
    // An absolute box after the other one is above it.
    let h = harness(&format!("{BASE}<div class=w><div class=rel></div><div class=abs></div></div>"));
    assert_eq!(reds(&h), [2, 1]);
}

#[test]
fn a_positioned_table_cell_is_above_an_absolute_box_before_it() {
    let h = harness(&format!(
        "{BASE}<div class=w><div class=abs></div><table><tr style='position: relative; background: rgb(3, 0, 0)'><td class=rel></table></div>"
    ));
    assert_eq!(reds(&h), [1, 3, 2]);
}

#[test]
fn the_z_index_comes_before_the_tree_order() {
    let h = harness(&format!("{BASE}<div class=w><div class=abs style='z-index: 1'></div><div class=rel></div></div>"));
    assert_eq!(reds(&h), [2, 1]);
    let h = harness(&format!("{BASE}<div class=w><div class=rel></div><div class=abs style='z-index: -1'></div></div>"));
    assert_eq!(reds(&h), [1, 2]);
}

#[test]
fn the_order_property_changes_the_paint_order_of_the_items() {
    // An absolute child of a flex container has the order 0.
    for display in ["flex", "grid"] {
        let h = harness(&format!(
            "{BASE}<div class=w style='display: {display}'><div class=rel style='order: 1; background: rgb(3, 0, 0)'></div>\
             <div class=abs></div><div class=rel style='order: -1'></div></div>"
        ));
        assert_eq!(reds(&h), [2, 1, 3], "{display}");
    }
}
