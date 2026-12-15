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

#[test]
fn a_transform_is_the_containing_block_of_fixed_and_absolute_boxes() {
    let html = "<!doctype html><style>html,body{margin:0}</style><div style='height:50px'></div>
        <div id=f style='margin-left:30px;width:200px;height:100px;padding:2px;FORM'>
          <div id=a style='position:absolute;left:5px;top:5px;width:10px;height:10px'></div>
          <div id=x style='position:fixed;left:7px;top:9px;width:10px;height:10px'></div>
        </div><div style='height:2000px'></div>";
    let place = |h: &mut Harness, id: &str| {
        h.page.eval(&format!("var r = document.getElementById('{id}').getBoundingClientRect(); r.left + ' ' + r.top")).unwrap()
    };
    // A transform without an effect makes the containing block too: its value is not `none`.
    for form in ["transform:translateX(0)", "transform:matrix(1,0,0,1,0,0)", "transform:translate(0,0)"] {
        let mut h = harness(&html.replace("FORM", form));
        assert_eq!(place(&mut h, "a"), "35 55", "{form}");
        assert_eq!(place(&mut h, "x"), "37 59", "{form}");
    }
    let mut h = harness(&html.replace("FORM", "transform:none"));
    assert_eq!((place(&mut h, "a"), place(&mut h, "x")), ("5 5".to_string(), "7 9".to_string()));
    // A change from `none` runs layout again, and a change between two transforms does not move the boxes away.
    h.page.eval("document.getElementById('f').style.transform = 'translateX(10px)'").unwrap();
    assert_eq!((place(&mut h, "a"), place(&mut h, "x")), ("45 55".to_string(), "47 59".to_string()));
    h.page.eval("document.getElementById('f').style.transform = 'translateX(20px)'; scrollTo(0, 20)").unwrap();
    assert_eq!((place(&mut h, "a"), place(&mut h, "x")), ("55 35".to_string(), "57 39".to_string()));
    h.page.eval("document.getElementById('f').style.transform = ''").unwrap();
    assert_eq!((place(&mut h, "a"), place(&mut h, "x")), ("5 -15".to_string(), "7 9".to_string()));
}

/// `left top width height` of the bounding rectangle of an element.
fn bounds(h: &mut Harness, id: &str) -> String {
    h.page.eval(&format!("var r = document.getElementById('{id}').getBoundingClientRect(); [r.left, r.top, r.width, r.height].join(' ')")).unwrap()
}

#[test]
fn the_bounding_rectangle_has_the_transforms() {
    let mut h = harness(
        "<!doctype html><style>html,body{margin:0}div{box-sizing:border-box}</style>
         <div id=dialog style='position:absolute;left:50%;top:100px;width:100px;height:40px;transform:translate(-50%,-50%)'>
           <div id=in style='margin:5px;width:20px;height:10px;transform:scale(2);transform-origin:0 0'></div><span id=text style='position:absolute;left:0;top:20px'>ab</span></div>
         <div style='height:3000px'></div>",
    );
    h.settle();
    let left: f64 = h.page.eval("innerWidth / 2 - 50").unwrap().parse().unwrap();
    assert_eq!(bounds(&mut h, "dialog"), format!("{left} 80 100 40"));
    assert_eq!(bounds(&mut h, "in"), format!("{} 85 40 20", left + 5.0));
    h.page.eval("scrollTo(0, 30)").unwrap();
    assert_eq!(bounds(&mut h, "in"), format!("{} 55 40 20", left + 5.0));
    let range = "var t = document.createRange(); t.selectNodeContents(document.getElementById('text')); t.getBoundingClientRect()";
    assert_eq!(h.page.eval(&format!("{range}; var b = t.getBoundingClientRect(); b.left + ' ' + (b.top >= 70 && b.top < 80)")).unwrap(), format!("{left} true"));
    // The values of the layout have no transforms, and the box with the transform is the offset parent.
    assert_eq!(
        h.page.eval("var d = document.getElementById('dialog'), i = document.getElementById('in'); [d.offsetLeft, d.offsetTop, i.offsetLeft, i.offsetTop, i.offsetWidth, i.offsetParent.id].join()").unwrap(),
        format!("{},100,5,5,20,dialog", left + 50.0)
    );
}

#[test]
fn a_transform_has_no_effect_on_an_inline_box() {
    let html = "<!doctype html><style>html,body{margin:0}</style><span id=s style='transform:VALUE;background:rgb(2,0,0)'>ab\
         <b id=f style='position:fixed;left:3px;top:4px;width:1px;height:1px'></b></span> <img id=i width=10 height=10 style='transform:VALUE'>";
    let (mut plain, mut moved) = (harness(&html.replace("VALUE", "none")), harness(&html.replace("VALUE", "translate(30px, 40px)")));
    assert_eq!(bounds(&mut plain, "s"), bounds(&mut moved, "s"));
    assert_eq!(bounds(&mut moved, "f"), "3 4 1 1");
    let rects = |h: &Harness| h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::PushTransform { .. })).count();
    // Only the image, which is an atomic inline, has the transform.
    assert_eq!((rects(&plain), rects(&moved)), (0, 1));
    let x = |h: &mut Harness| h.page.eval("document.getElementById('i').getBoundingClientRect().left").unwrap().parse::<f64>().unwrap();
    assert_eq!(x(&mut plain) + 30.0, x(&mut moved));
}

#[test]
fn the_bounding_rectangle_follows_the_containing_blocks() {
    // The scroll of a container moves only the boxes that it contains, and the content of a fixed box does not
    // scroll with the page.
    let mut h = harness(
        "<!doctype html><style>html,body{margin:0}</style>
         <div style='position:fixed;top:10px;left:10px'><div id=c style='width:20px;height:20px'></div></div>
         <div id=s style='overflow:auto;height:50px;width:100px'><div style='height:300px'></div>
           <div id=a style='position:absolute;top:140px;left:30px;width:1px;height:1px'></div>
           <div id=x style='position:fixed;top:30px;left:30px;width:1px;height:1px'></div></div>
         <div style='height:3000px'></div>",
    );
    h.page.eval("document.getElementById('s').scrollTop = 20; scrollTo(0, 50)").unwrap();
    assert_eq!([bounds(&mut h, "c"), bounds(&mut h, "a"), bounds(&mut h, "x")], ["10 10 20 20", "30 90 1 1", "30 30 1 1"]);
}

#[test]
fn a_press_in_a_text_field_with_a_transform_sets_the_caret() {
    let html = "<!doctype html><style>html,body{margin:0}input{border:0;padding:0;width:200px;font-size:20px}</style>
         <div style='transform:MOVE'><input id=t value=abcdefgh></div>";
    let caret = |h: &mut Harness, x: f32, y: f32| {
        h.click(x, y);
        h.page.eval("document.getElementById('t').selectionStart").unwrap()
    };
    let mut plain = harness(&html.replace("MOVE", "none"));
    let mut moved = harness(&html.replace("MOVE", "translate(100px, 50px)"));
    let at = caret(&mut plain, 45.0, 5.0);
    assert_ne!(at, "8");
    assert_eq!(caret(&mut moved, 145.0, 55.0), at);
    let (a, b) = (plain.page.text_input_state().unwrap().rect, moved.page.text_input_state().unwrap().rect);
    assert_eq!((a.x + 100.0, a.y + 50.0), (b.x, b.y));
}

#[test]
fn a_transform_that_starts_or_ends_moves_the_fixed_boxes() {
    let mut h = harness(
        "<!doctype html><style>html,body{margin:0} b{position:fixed;left:3px;top:4px;width:1px;height:1px}</style>
         <div id=d style='margin:20px;height:50px'><p><b id=f></b></p></div>
         <div id=r style='position:relative;height:50px'><p><i id=a style='position:absolute;left:1px;top:2px;width:1px;height:1px'></i></p></div>",
    );
    assert_eq!(bounds(&mut h, "f"), "3 4 1 1");
    h.page.eval("document.getElementById('d').style.transform = 'translate(1px, 1px)'").unwrap();
    assert_eq!(bounds(&mut h, "f"), "24 25 1 1");
    h.page.eval("document.getElementById('r').style.rotate = '360deg'").unwrap();
    assert!(h.page.check_incremental().is_ok());
    h.page.eval("document.getElementById('d').style.transform = ''").unwrap();
    assert_eq!(bounds(&mut h, "f"), "3 4 1 1");
    assert!(h.page.check_incremental().is_ok());
}
