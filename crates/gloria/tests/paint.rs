//! Tests of the display list and of the hit test. The Text interface is `FixedText`.

use gloria::dom::DomTree;
use gloria::geom::{Color, Rect};
use gloria::host::{FixedText, NoNetwork, StdClock};
use gloria::page::{Hosts, InputEvent, Page, Viewport};
use gloria::paint::DisplayItem;

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(html, "about:blank");
    page.pump();
    page
}

/// The `id` of the element that the hit test gives for a point. An element without an `id` gives its name.
fn id_at(p: &Page, x: f32, y: f32) -> String {
    match p.hit_test(x, y) {
        Some(n) => p.dom().attr(n, "id").or(p.dom().local_name(n).map(|v| &**v)).unwrap_or("?").to_string(),
        None => "none".to_string(),
    }
}

/// The first rectangle of one color in the display list.
#[allow(dead_code)]
fn rect_of(p: &Page, color: Color) -> Option<Rect> {
    p.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
        _ => None,
    })
}

const BASE: &str = "<style>html,body{margin:0} div{width:100px;height:100px}</style>";

#[test]
fn the_hit_test_follows_z_index() {
    let p = page(&format!(
        "{BASE}<style>#a,#b,#c{{position:absolute;left:0;top:0}} #a{{z-index:2}} #b{{z-index:1;left:50px}}
         #c{{z-index:-1;left:150px;top:50px}} #flow{{width:300px}}</style>
         <div id=a></div><div id=b></div><div id=c></div><div id=flow></div>"
    ));
    // `a` is first in the tree, and it has the larger `z-index`.
    assert_eq!(id_at(&p, 75.0, 50.0), "a");
    assert_eq!(id_at(&p, 120.0, 50.0), "b");
    // A box with a negative `z-index` is below the boxes in flow.
    assert_eq!(id_at(&p, 200.0, 75.0), "flow");
    assert_eq!(id_at(&p, 200.0, 125.0), "c");
    // A script gets the same answer.
    let mut p = p;
    assert_eq!(p.eval("document.elementFromPoint(75, 50).id + document.elementFromPoint(200, 75).id"), Ok("aflow".to_string()));
}

#[test]
fn the_hit_test_puts_positioned_boxes_and_floats_above_blocks() {
    let p = page(&format!(
        "{BASE}<style>#rel{{position:relative}} #over{{margin-top:-50px}} #f{{float:left;width:50px}} #next{{width:200px}}
         #deep{{position:absolute;left:300px;top:0;width:50px;height:50px}}</style>
         <div id=rel></div><div id=over><p id=deep></p></div><div id=f></div><div id=next></div>"
    ));
    // The positioned box is above the block that comes later in the tree.
    assert_eq!(id_at(&p, 50.0, 75.0), "rel");
    assert_eq!(id_at(&p, 50.0, 125.0), "over");
    // A float is above the background of the block next to it.
    assert_eq!(id_at(&p, 25.0, 175.0), "f");
    assert_eq!(id_at(&p, 75.0, 175.0), "next");
    // A positioned box is hit outside of the box of its parent.
    assert_eq!(id_at(&p, 310.0, 30.0), "deep");
}

#[test]
fn the_hit_test_uses_the_inverse_of_a_transform() {
    let p = page(&format!(
        "{BASE}<style>#t{{margin:50px;transform:rotate(45deg)}} #m{{position:absolute;left:250px;top:0;transform:translate(0,150px) scale(0.5)}}
         #zero{{position:absolute;left:0;top:200px;transform:scale(0)}}</style>
         <div id=t></div><div id=m></div><div id=zero></div>"
    ));
    // The box is a diamond around (100, 100). Its old corner is outside, and the point above its old top edge is inside.
    assert_eq!(id_at(&p, 100.0, 100.0), "t");
    assert_eq!(id_at(&p, 55.0, 55.0), "body");
    assert_eq!(id_at(&p, 100.0, 35.0), "t");
    assert_eq!(id_at(&p, 100.0, 25.0), "html");
    // The box moved down, and it has half of its size around (300, 200).
    assert_eq!(id_at(&p, 300.0, 20.0), "html");
    assert_eq!(id_at(&p, 300.0, 200.0), "m");
    assert_eq!(id_at(&p, 280.0, 180.0), "m");
    assert_eq!(id_at(&p, 270.0, 170.0), "html");
    // A matrix without an inverse hits nothing.
    assert_eq!(id_at(&p, 50.0, 250.0), "html");
}

#[test]
fn the_hit_test_reads_clips_and_the_properties_of_the_box() {
    let p = page(&format!(
        "{BASE}<style>#clip{{overflow:hidden}} #big{{width:300px}} #row{{position:relative;height:100px;width:400px}}
         #row div{{position:absolute;top:0}} #pe{{pointer-events:none;left:0}} #pe span{{pointer-events:auto;display:block;width:20px;height:20px}}
         #hid{{visibility:hidden;left:100px}} #hid span{{visibility:visible;display:block;width:20px;height:20px}}
         #op{{opacity:0;left:200px}} #round{{border-radius:50px;left:300px}}</style>
         <div id=clip><div id=big></div></div>
         <div id=row><div id=pe><span id=pes></span></div><div id=hid><span id=hids></span></div><div id=op></div><div id=round></div></div>"
    ));
    // The clip of `overflow` cuts the child.
    assert_eq!(id_at(&p, 50.0, 50.0), "big");
    assert_eq!(id_at(&p, 150.0, 50.0), "body");
    // `pointer-events: none` and `visibility: hidden` let the point through; a child can turn them on again.
    assert_eq!(id_at(&p, 50.0, 150.0), "row");
    assert_eq!(id_at(&p, 10.0, 110.0), "pes");
    assert_eq!(id_at(&p, 150.0, 150.0), "row");
    assert_eq!(id_at(&p, 110.0, 110.0), "hids");
    // A box with an opacity of zero takes the point.
    assert_eq!(id_at(&p, 250.0, 150.0), "op");
    // The corner of a box with a border radius is outside of the box.
    assert_eq!(id_at(&p, 350.0, 150.0), "round");
    assert_eq!(id_at(&p, 303.0, 103.0), "row");
}

#[test]
fn the_wheel_scrolls_the_scroll_container_of_the_box_that_is_hit() {
    let mut p = page(&format!(
        "{BASE}<style>#s{{overflow:auto;height:100px;width:200px}} #in{{height:400px}} #tall{{height:1000px}}
         #top{{position:fixed;left:0;top:0;width:50px;height:50px}}</style>
         <div id=s><div id=in></div></div><div id=tall></div><div id=top></div>"
    ));
    assert_eq!(id_at(&p, 50.0, 50.0), "in");
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy: 30.0 });
    assert_eq!(p.scroll_offset().y, 0.0);
    // The fixed box is above the scroll container, and it is not in the container: the viewport scrolls.
    assert_eq!(id_at(&p, 25.0, 25.0), "top");
    p.handle_event(InputEvent::Wheel { x: 25.0, y: 25.0, dx: 0.0, dy: 40.0 });
    assert_eq!(p.scroll_offset().y, 40.0);
    p.pump();
    assert_eq!(id_at(&p, 25.0, 25.0), "top");
    assert_eq!(id_at(&p, 50.0, 80.0), "tall");
}

/// The matrix of the first transform in the display list of a page with one box `#t` of 100 by 100 pixels at (0, 0).
fn matrix_of(style: &str) -> [f32; 6] {
    let p = page(&format!("{BASE}<div id=t style='{style}'></div>"));
    let m = p.display_list().items.iter().find_map(|i| match i {
        DisplayItem::PushTransform { matrix } => Some(*matrix),
        _ => None,
    });
    m.unwrap_or_else(|| panic!("no transform for {style}")).map(|v| (v * 1000.0).round() / 1000.0)
}

#[test]
fn transforms_make_the_matrix_of_css() {
    // A positive angle turns clockwise: the top left corner (0, 0) goes to the top right corner (100, 0).
    let quarter = [0.0, 1.0, -1.0, 0.0, 100.0, 0.0];
    for angle in ["90deg", "0.25turn", "100grad", "1.5707964rad"] {
        assert_eq!(matrix_of(&format!("transform:rotate({angle})")), quarter, "{angle}");
    }
    assert_eq!(matrix_of("transform:rotateZ(90deg)"), quarter);
    assert_eq!(matrix_of("transform:rotate3d(0, 0, 1, 90deg)"), quarter);
    assert_eq!(matrix_of("rotate:90deg"), quarter);
    assert_eq!(matrix_of("rotate:z 90deg"), quarter);
    // A percentage of `translate` is a part of the border box.
    assert_eq!(matrix_of("transform:translate(50%, 10px)"), [1.0, 0.0, 0.0, 1.0, 50.0, 10.0]);
    assert_eq!(matrix_of("transform:translateX(-20px) translateY(25%)"), [1.0, 0.0, 0.0, 1.0, -20.0, 25.0]);
    assert_eq!(matrix_of("transform:translate3d(5px, 6px, 7px) translateZ(9px)"), [1.0, 0.0, 0.0, 1.0, 5.0, 6.0]);
    assert_eq!(matrix_of("translate:10% 20px"), [1.0, 0.0, 0.0, 1.0, 10.0, 20.0]);
    // The origin is the center of the box, or the value of `transform-origin`.
    assert_eq!(matrix_of("transform:scale(2)"), [2.0, 0.0, 0.0, 2.0, -50.0, -50.0]);
    assert_eq!(matrix_of("transform:scale(2);transform-origin:top left"), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    assert_eq!(matrix_of("transform:scale(2);transform-origin:100% 20px"), [2.0, 0.0, 0.0, 2.0, -100.0, -20.0]);
    assert_eq!(matrix_of("transform:scale(2);transform-origin:10px bottom 5px"), [2.0, 0.0, 0.0, 2.0, -10.0, -100.0]);
    assert_eq!(matrix_of("transform:scaleX(3) scaleY(50%);transform-origin:0 0"), [3.0, 0.0, 0.0, 0.5, 0.0, 0.0]);
    assert_eq!(matrix_of("transform:scale3d(2, 3, 4);transform-origin:0 0"), [2.0, 0.0, 0.0, 3.0, 0.0, 0.0]);
    assert_eq!(matrix_of("scale:2 3;transform-origin:0 0"), [2.0, 0.0, 0.0, 3.0, 0.0, 0.0]);
    assert_eq!(matrix_of("transform:skewX(45deg);transform-origin:0 0"), [1.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    assert_eq!(matrix_of("transform:skew(0deg, 45deg);transform-origin:0 0"), [1.0, 1.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(matrix_of("transform:matrix(1, 2, 3, 4, 5, 6);transform-origin:0 0"), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(
        matrix_of("transform:matrix3d(1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 1, 0, 5, 6, 0, 1);transform-origin:0 0"),
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
    // The functions apply from left to right: the scale is in the coordinates that the translation moved.
    assert_eq!(matrix_of("transform:translate(10px, 0) scale(2);transform-origin:0 0"), [2.0, 0.0, 0.0, 2.0, 10.0, 0.0]);
    assert_eq!(matrix_of("transform:scale(2) translate(10px, 0);transform-origin:0 0"), [2.0, 0.0, 0.0, 2.0, 20.0, 0.0]);
    // `translate`, then `rotate`, then `scale`, then `transform`.
    assert_eq!(
        matrix_of("transform:translate(10px, 0);scale:2;rotate:90deg;translate:0 5px;transform-origin:0 0"),
        [0.0, 2.0, -2.0, 0.0, 0.0, 25.0]
    );
}

#[test]
fn transforms_of_three_dimensions_do_not_parse() {
    use gloria::css::sheet::supports_declaration;
    for value in ["rotate(45deg)", "translate3d(1px, 2px, 3px)", "scale3d(1, 2, 3)", "rotate3d(0, 0, 1, 45deg)", "scaleZ(2)"] {
        assert!(supports_declaration("transform", value), "{value}");
    }
    for value in [
        "rotateX(45deg)",
        "rotateY(45deg)",
        "rotate3d(1, 0, 0, 45deg)",
        "perspective(100px)",
        "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0.5, 0, 0, 0, 1)",
        "translate(1px, 2px, 3px)",
        "rotate(45)",
    ] {
        assert!(!supports_declaration("transform", value), "{value}");
    }
    assert!(supports_declaration("rotate", "45deg"));
    assert!(!supports_declaration("rotate", "x 45deg"));
    assert!(supports_declaration("translate", "10px 20%"));
    assert!(supports_declaration("scale", "1.5"));
    assert!(supports_declaration("transform-origin", "left 20px"));
    for name in ["perspective", "transform-style", "backface-visibility"] {
        assert!(!supports_declaration(name, "initial"), "{name}");
    }
}
