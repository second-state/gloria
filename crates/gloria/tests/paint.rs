//! Tests of the display list and of the hit test. The Text interface is `FixedText`.

use gloria::dom::DomTree;
use gloria::geom::{Color, Rect};
use gloria::host::{FixedText, NoNetwork, StdClock};
use gloria::page::{Hosts, InputEvent, Page, Viewport};
use gloria::paint::DisplayItem;

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(gloria::host::TestEntropy::new()));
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

fn rect_of(p: &Page, color: Color) -> Option<Rect> {
    p.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
        _ => None,
    })
}

const BASE: &str = "<!doctype html><style>html,body{margin:0} div{width:100px;height:100px}</style>";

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
fn the_values_of_the_transforms_parse() {
    use gloria::css::sheet::supports_declaration;
    for value in [
        "rotate(45deg)",
        "translate3d(1px, 2px, 3px)",
        "scale3d(1, 2, 3)",
        "rotate3d(0, 0, 1, 45deg)",
        "scaleZ(2)",
        "rotateX(45deg)",
        "rotateY(45deg)",
        "rotate3d(1, 0, 0, 45deg)",
        "perspective(100px)",
        "perspective(none)",
        "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0.5, 0, 0, 0, 1)",
    ] {
        assert!(supports_declaration("transform", value), "{value}");
    }
    for value in ["translate(1px, 2px, 3px)", "rotate(45)", "perspective(-1px)", "perspective(10%)", "translateZ(10%)", "translate3d(1px, 2px)", "rotate3d(1, 0, 45deg)"] {
        assert!(!supports_declaration("transform", value), "{value}");
    }
    assert!(supports_declaration("rotate", "45deg"));
    assert!(supports_declaration("rotate", "x 45deg"));
    assert!(!supports_declaration("rotate", "x"));
    assert!(!supports_declaration("rotate", "1 0 45deg"));
    assert!(supports_declaration("translate", "10px 20%"));
    assert!(supports_declaration("scale", "1.5"));
    assert!(supports_declaration("transform-origin", "left 20px"));
    for name in ["perspective", "transform-style", "backface-visibility"] {
        assert!(supports_declaration(name, "initial"), "{name}");
    }
}

const THUMB: Color = Color::rgba(96, 96, 96, 170);
const TRACK: Color = Color::rgba(128, 128, 128, 40);

/// The rectangles of one color in the display list.
fn rects_of(p: &Page, color: Color) -> Vec<Rect> {
    let items = p.display_list().items.iter();
    items.filter_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
        _ => None,
    })
    .collect()
}

#[test]
fn a_scroll_container_has_a_scroll_bar_that_shows_the_scroll_offset() {
    let mut p = page(&format!(
        "{BASE}<style>#s{{overflow:auto;height:100px;width:200px}} #in{{height:400px}}</style><div id=s><div id=in></div></div>"
    ));
    // The track is 96 pixels long. One quarter of the content shows, so the thumb is 24 pixels long.
    assert_eq!(rects_of(&p, THUMB), [Rect::new(192.0, 2.0, 6.0, 24.0)]);
    assert_eq!(rects_of(&p, TRACK), []);
    // The scroll bar takes no space: the content has the full width.
    assert!(p.dump_layout().contains("block <div#s> 0,0 200x100"));
    // Half of the scroll range moves the thumb to the middle of the free part of the track.
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy: 150.0 });
    p.pump();
    assert_eq!(rects_of(&p, THUMB), [Rect::new(192.0, 38.0, 6.0, 24.0)]);
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy: 1000.0 });
    p.pump();
    assert_eq!(rects_of(&p, THUMB), [Rect::new(192.0, 74.0, 6.0, 24.0)]);
    // A host that draws its own scroll bars turns them off.
    p.set_scrollbars(false);
    p.pump();
    assert_eq!(rects_of(&p, THUMB), []);
}

#[test]
fn the_overflow_values_select_the_scroll_bars() {
    let bars = |style: &str, extra: &str| {
        let p = page(&format!(
            "{BASE}<style>#s{{height:100px;width:200px;{style}}} #in{{height:400px;width:500px}} {extra}</style><div id=s><div id=in></div></div>"
        ));
        (rects_of(&p, THUMB), rects_of(&p, TRACK))
    };
    // Two bars leave the corner free: each track is 8 pixels shorter.
    let (thumbs, tracks) = bars("overflow:auto", "");
    assert_eq!(thumbs, [Rect::new(192.0, 2.0, 6.0, 22.0), Rect::new(2.0, 92.0, 75.2, 6.0)]);
    assert_eq!(tracks, []);
    // `scroll` always shows the track, also without content that overflows.
    let (thumbs, tracks) = bars("overflow-y:scroll", "#in{height:10px;width:10px}");
    assert_eq!(tracks, [Rect::new(192.0, 2.0, 6.0, 96.0)]);
    assert_eq!(thumbs, [Rect::new(192.0, 2.0, 6.0, 96.0)]);
    // `hidden` scrolls without a bar. One axis can have a bar and the other not.
    assert_eq!(bars("overflow:hidden", "").0, []);
    assert_eq!(bars("overflow-x:hidden;overflow-y:auto", "").0, [Rect::new(192.0, 2.0, 6.0, 24.0)]);
    // A page hides the bars with `scrollbar-width` or with `::-webkit-scrollbar`.
    assert_eq!(bars("overflow:auto;scrollbar-width:none", "").0, []);
    assert_eq!(bars("overflow:auto", "#s::-webkit-scrollbar{display:none}").0, []);
    assert_eq!(bars("overflow:auto", "::-webkit-scrollbar{width:0;height:0}").0, []);
    assert_eq!(bars("overflow:auto;scrollbar-width:thin", "").0[0], Rect::new(194.0, 2.0, 4.0, 22.5));
    // A border moves the bar to the padding box.
    assert_eq!(bars("overflow-y:auto;border:10px solid", "#in{width:10px}").0, [Rect::new(202.0, 12.0, 6.0, 24.0)]);
}

#[test]
fn the_viewport_has_a_scroll_bar() {
    let mut p = page(&format!("{BASE}<div style='height:1000px'></div>"));
    // The viewport is 400 by 300 pixels. The track is 296 pixels long, and 30 % of the page shows.
    assert_eq!(rects_of(&p, THUMB), [Rect::new(392.0, 2.0, 6.0, 88.8)]);
    p.scroll_to(0.0, 350.0);
    p.pump();
    assert_eq!(rects_of(&p, THUMB), [Rect::new(392.0, 105.6, 6.0, 88.8)]);
    // A page that fits has no bar.
    assert_eq!(rects_of(&page(&format!("{BASE}<div></div>")), THUMB), []);
    // The root element and `body` give the properties of the viewport.
    for style in ["html{overflow:hidden}", "body{overflow-y:hidden}", "html{scrollbar-width:none}", "body::-webkit-scrollbar{display:none}"] {
        let p = page(&format!("{BASE}<style>{style}</style><div style='height:1000px'></div>"));
        assert_eq!(rects_of(&p, THUMB), [], "{style}");
    }
    let p = page(&format!("{BASE}<style>html{{overflow-y:scroll}}</style><div></div>"));
    assert_eq!(rects_of(&p, TRACK), [Rect::new(392.0, 2.0, 6.0, 296.0)]);
}

use gloria::geom::Point;
use gloria::paint::{Gradient, GradientShape};

/// The gradient items of a page with one box `#g` of 200 by 100 pixels at (0, 0).
fn gradients(style: &str) -> Vec<(Rect, Gradient)> {
    let p = page(&format!("{BASE}<div id=g style='width:200px;height:100px;{style}'></div>"));
    let items = p.display_list().items.iter();
    items.filter_map(|i| match i {
        DisplayItem::Gradient { rect, gradient, .. } => Some((*rect, gradient.clone())),
        _ => None,
    })
    .collect()
}

fn rects(style: &str) -> Vec<Rect> {
    gradients(style).into_iter().map(|g| g.0).collect()
}

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

#[test]
fn the_oldest_gradient_function_has_points_and_circles() {
    let g = gradients("background:-webkit-gradient(linear, left top, 50 bottom, to(blue), from(red), color-stop(50%, red))");
    assert_eq!(g[0].1.shape, GradientShape::Linear { start: Point::new(0.0, 0.0), end: Point::new(50.0, 100.0) });
    assert_eq!(g[0].1.stops, [(0.0, RED), (0.5, RED), (1.0, BLUE)]);
    // The position 0 is on the first circle.
    let g = gradients("background:-webkit-gradient(radial, center center, 10, center center, 40, from(red), to(blue))");
    assert_eq!(g[0].1.shape, GradientShape::Radial { center: Point::new(100.0, 50.0), radius_x: 40.0, radius_y: 40.0 });
    assert_eq!(g[0].1.stops, [(0.25, RED), (1.0, BLUE)]);
    let g = gradients("background:-webkit-gradient(radial, 0 0, 40, 0 0, 0, from(red), to(blue))");
    assert_eq!(g[0].1.stops, [(0.0, BLUE), (1.0, RED)]);
    // The numbers have the zoom of the box.
    let g = gradients("zoom:2;background:-webkit-gradient(linear, 0 0, 50 0, from(red), to(blue))");
    assert_eq!(g[0].1.shape, GradientShape::Linear { start: Point::new(0.0, 0.0), end: Point::new(100.0, 0.0) });
    // Without a stop, or without a distance, the gradient shows nothing.
    for nothing in ["linear, 0 0, 50 0", "linear, 5 5, 5 5, from(red), to(blue)", "radial, 5 5, 3, 5 5, 3, from(red)"] {
        for g in gradients(&format!("background:-webkit-gradient({nothing})")) {
            assert!(g.1.stops.iter().all(|s| s.1.a == 0), "{nothing}");
        }
    }
}

#[test]
fn a_linear_gradient_has_its_line_and_its_stops() {
    let g = gradients("background:linear-gradient(to right, red, blue)");
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].0, Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(g[0].1.shape, GradientShape::Linear { start: Point::new(0.0, 50.0), end: Point::new(200.0, 50.0) });
    assert_eq!(g[0].1.stops, [(0.0, RED), (1.0, BLUE)]);
    assert!(!g[0].1.repeating);
    // The default direction is down. A length is a part of the line. Two positions make two stops.
    let g = gradients("background:repeating-linear-gradient(red 0 10px, blue 10px 25%)");
    assert_eq!(g[0].1.shape, GradientShape::Linear { start: Point::new(100.0, 0.0), end: Point::new(100.0, 100.0) });
    assert_eq!(g[0].1.stops, [(0.0, RED), (0.1, RED), (0.1, BLUE), (0.25, BLUE)]);
    assert!(g[0].1.repeating);
    // A stop without a position is in the middle of its neighbors. A stop is not before the stop that precedes it.
    let g = gradients("background:linear-gradient(90deg, red 20%, blue, red, blue 80%, red 10%)");
    let positions: Vec<f32> = g[0].1.stops.iter().map(|s| (s.0 * 100.0).round()).collect();
    assert_eq!(positions, [20.0, 40.0, 60.0, 80.0, 80.0]);
    // A color hint becomes stops on its curve: at the hint the color is the middle of the two colors.
    let g = gradients("background:linear-gradient(90deg, red, 25%, blue)");
    let stops = &g[0].1.stops;
    assert_eq!(stops.len(), 9);
    assert_eq!((stops[0], stops[8]), ((0.0, RED), (1.0, BLUE)));
    assert_eq!(stops[2], (0.25, Color::rgb(128, 0, 128)));
}

#[test]
fn a_radial_gradient_has_its_center_and_its_radii() {
    let shape = |style: &str| gradients(&format!("background:{style}"))[0].1.shape;
    let round = |s: GradientShape| match s {
        GradientShape::Radial { center, radius_x, radius_y } => (center.x, center.y, radius_x.round(), radius_y.round()),
        _ => panic!("not a radial gradient"),
    };
    // The default is an ellipse to the farthest corner, around the center of the box.
    assert_eq!(round(shape("radial-gradient(red, blue)")), (100.0, 50.0, 141.0, 71.0));
    assert_eq!(round(shape("radial-gradient(circle, red, blue)")), (100.0, 50.0, 112.0, 112.0));
    assert_eq!(round(shape("radial-gradient(circle closest-side at 25% 50%, red, blue)")), (50.0, 50.0, 50.0, 50.0));
    assert_eq!(round(shape("radial-gradient(closest-side at 20px 30px, red, blue)")), (20.0, 30.0, 20.0, 30.0));
    assert_eq!(round(shape("radial-gradient(farthest-side at 20px 30px, red, blue)")), (20.0, 30.0, 180.0, 70.0));
    assert_eq!(round(shape("radial-gradient(circle farthest-side at 20px 30px, red, blue)")), (20.0, 30.0, 180.0, 180.0));
    assert_eq!(round(shape("radial-gradient(circle closest-corner at 30px 40px, red, blue)")), (30.0, 40.0, 50.0, 50.0));
    assert_eq!(round(shape("radial-gradient(40px at right 10px bottom 20px, red, blue)")), (190.0, 80.0, 40.0, 40.0));
    assert_eq!(round(shape("radial-gradient(25% 50% at left top, red, blue)")), (0.0, 0.0, 50.0, 50.0));
    // A length of a stop is a part of the horizontal radius.
    let g = gradients("background:repeating-radial-gradient(circle 50px, red, blue 10px)");
    assert_eq!(g[0].1.stops, [(0.0, RED), (0.2, BLUE)]);
    assert!(g[0].1.repeating);
}

#[test]
fn a_conic_gradient_has_its_center_and_its_angle() {
    let g = gradients("background:conic-gradient(from 45deg at 25% 100%, red 90deg, blue 50% 0.75turn)");
    assert_eq!(g[0].1.shape, GradientShape::Conic { center: Point::new(50.0, 100.0), angle: 45.0 });
    assert_eq!(g[0].1.stops, [(0.25, RED), (0.5, BLUE), (0.75, BLUE)]);
    let g = gradients("background:repeating-conic-gradient(red 0 25%, blue 0 50%)");
    assert_eq!(g[0].1.shape, GradientShape::Conic { center: Point::new(100.0, 50.0), angle: 0.0 });
    assert_eq!(g[0].1.stops, [(0.0, RED), (0.25, RED), (0.25, BLUE), (0.5, BLUE)]);
    assert!(g[0].1.repeating);
}

#[test]
fn background_tiles_follow_size_position_and_repeat() {
    let image = "linear-gradient(red, blue)";
    // One tile at a place from the right edge and from the bottom edge.
    assert_eq!(rects(&format!("background:{image} right 10px bottom 5px / 50px 20px no-repeat")), [Rect::new(140.0, 75.0, 50.0, 20.0)]);
    // A percentage is a part of the space that the tile does not use.
    assert_eq!(rects(&format!("background:{image} 50% 100% / 50px 20px no-repeat")), [Rect::new(75.0, 80.0, 50.0, 20.0)]);
    // The tiles repeat from the place of the first tile to the edges of the box.
    let row = rects(&format!("background:{image} 25px 0 / 100px 100px repeat-x"));
    assert_eq!(row, [Rect::new(-75.0, 0.0, 100.0, 100.0), Rect::new(25.0, 0.0, 100.0, 100.0), Rect::new(125.0, 0.0, 100.0, 100.0)]);
    assert_eq!(rects(&format!("background:{image} 0 0 / 100px 50px")).len(), 4);
    assert_eq!(rects(&format!("background:{image} 0 0 / 100px 50px repeat-y")), [Rect::new(0.0, 0.0, 100.0, 50.0), Rect::new(0.0, 50.0, 100.0, 50.0)]);
    // `space`: three tiles of 60 pixels fit, with 10 pixels between them.
    let xs = |style: &str| rects(style).iter().map(|r| (r.x, r.width)).collect::<Vec<_>>();
    assert_eq!(xs(&format!("background:{image} 0 0 / 60px 100px space no-repeat")), [(0.0, 60.0), (70.0, 60.0), (140.0, 60.0)]);
    // `round`: 200 / 60 is near 3, so each of the three tiles is 66.67 pixels wide.
    let round = xs(&format!("background:{image} 0 0 / 60px 100px round no-repeat"));
    assert_eq!(round.len(), 3);
    assert!((round[1].0 - 66.667).abs() < 0.01 && (round[1].1 - 66.667).abs() < 0.01, "{round:?}");
    // A size with one `auto` or with `cover` gives the full area to a gradient.
    assert_eq!(rects(&format!("background:{image} 0 0 / 50px auto no-repeat")), [Rect::new(0.0, 0.0, 50.0, 100.0)]);
    assert_eq!(rects(&format!("background:{image} 0 0 / cover no-repeat")), [Rect::new(0.0, 0.0, 200.0, 100.0)]);
}

#[test]
fn background_boxes_and_layers() {
    let boxed = "padding:10px;border:5px solid transparent;width:170px;height:70px;";
    let image = "linear-gradient(red, blue)";
    // The color has the clip of `background-clip`.
    let color = |style: &str| {
        let p = page(&format!("{BASE}<div style='{boxed}background-color:#0f0;{style}'></div>"));
        rect_of(&p, Color::rgb(0, 255, 0))
    };
    assert_eq!(color(""), Some(Rect::new(0.0, 0.0, 200.0, 100.0)));
    assert_eq!(color("background-clip:padding-box"), Some(Rect::new(5.0, 5.0, 190.0, 90.0)));
    assert_eq!(color("background-clip:content-box"), Some(Rect::new(15.0, 15.0, 170.0, 70.0)));
    // `background-origin` gives the box of the position and of the size.
    let tile = |origin: &str| gradients(&format!("{boxed}background:{image} no-repeat;background-size:100% 100%;background-origin:{origin}"))[0].0;
    assert_eq!(tile("border-box"), Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(tile("padding-box"), Rect::new(5.0, 5.0, 190.0, 90.0));
    assert_eq!(tile("content-box"), Rect::new(15.0, 15.0, 170.0, 70.0));
    // The image repeats below the border, and the clip cuts it at the border box.
    let p = page(&format!("{BASE}<div style='{boxed}background:{image}'></div>"));
    let clips: Vec<Rect> = p.display_list().items.iter().filter_map(|i| if let DisplayItem::PushClip { rect, .. } = i { Some(*rect) } else { None }).collect();
    assert_eq!(clips, [Rect::new(0.0, 0.0, 200.0, 100.0)]);
    assert_eq!(gradients(&format!("{boxed}background:{image}")).len(), 9);
    // One tile that covers the clip has the shape of the clip.
    assert_eq!(rects(&format!("{boxed}background:{image};background-clip:content-box")), [Rect::new(15.0, 15.0, 170.0, 70.0)]);

    // The first layer of the list is the top layer: it is the last item.
    let g = gradients("background:linear-gradient(red, red) 0 0 / 10px 10px no-repeat, conic-gradient(red, blue), radial-gradient(blue, red)");
    assert_eq!(g.len(), 3);
    assert!(matches!(g[0].1.shape, GradientShape::Radial { .. }));
    assert!(matches!(g[1].1.shape, GradientShape::Conic { .. }));
    assert_eq!(g[2].0, Rect::new(0.0, 0.0, 10.0, 10.0));
}

#[test]
fn a_fixed_background_stays_in_the_viewport() {
    let mut p = page(&format!(
        "{BASE}<div id=g style='margin-top:50px;width:200px;height:100px;background:linear-gradient(red, blue) fixed'></div><div style='height:1000px'></div>"
    ));
    let gradient = |p: &Page| {
        p.display_list().items.iter().find_map(|i| match i {
            DisplayItem::Gradient { rect, gradient, .. } => Some((*rect, gradient.shape)),
            _ => None,
        })
    };
    // The line of the gradient is the height of the viewport (300 pixels). The box shows the part behind it.
    let line = GradientShape::Linear { start: Point::new(200.0, 0.0), end: Point::new(200.0, 300.0) };
    assert_eq!(gradient(&p), Some((Rect::new(0.0, 50.0, 200.0, 100.0), line)));
    p.scroll_to(0.0, 30.0);
    p.pump();
    assert_eq!(gradient(&p), Some((Rect::new(0.0, 20.0, 200.0, 100.0), line)));

    // A `local` background moves with the content of a scroll container.
    let mut p = page(&format!(
        "{BASE}<div id=s style='width:200px;height:100px;overflow:auto;background:linear-gradient(red, blue) local no-repeat'><div style='height:300px'></div></div>"
    ));
    assert_eq!(gradient(&p).map(|g| g.1), Some(GradientShape::Linear { start: Point::new(100.0, 0.0), end: Point::new(100.0, 300.0) }));
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 50.0, dx: 0.0, dy: 40.0 });
    p.pump();
    assert_eq!(gradient(&p).map(|g| g.1), Some(GradientShape::Linear { start: Point::new(100.0, -40.0), end: Point::new(100.0, 260.0) }));
}

#[test]
fn a_text_shadow_is_a_copy_of_the_text_below_the_text() {
    let p = page(&format!(
        "{BASE}<p style='margin:0;color:#010203;text-decoration:underline;text-shadow:2px 3px #ff0000, 0 0 4px #0000ff'>ab</p>"
    ));
    let items: Vec<String> = p
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { origin, color, .. } => Some(format!("text {} {} {:02x}{:02x}{:02x}", origin.x, origin.y, color.r, color.g, color.b)),
            DisplayItem::Line { color, .. } => Some(format!("line {:02x}{:02x}{:02x}", color.r, color.g, color.b)),
            DisplayItem::PushBlur { radius, bounds } => Some(format!("blur {radius} {} {}", bounds.x, bounds.y)),
            DisplayItem::PopBlur => Some("end".to_string()),
            _ => None,
        })
        .collect();
    let base = p.display_list().items.iter().find_map(|i| if let DisplayItem::Text { origin, .. } = i { Some(origin.y) } else { None }).expect("a text item");
    // The last shadow of the list is first. A shadow with a blur is a group. The text is last, and an underline is below its text.
    let expected = [
        "blur 4 0 0".to_string(),
        "line 0000ff".to_string(),
        format!("text 0 {base} 0000ff"),
        "end".to_string(),
        "line ff0000".to_string(),
        format!("text 2 {} ff0000", base + 3.0),
        "line 010203".to_string(),
        format!("text 0 {base} 010203"),
    ];
    assert_eq!(items, expected);
}

#[test]
fn clip_path_makes_a_clip_and_the_hit_test_reads_it() {
    let clip = |shape: &str| {
        let p = page(&format!("{BASE}<div id=a style='width:200px;height:100px;background:red;clip-path:{shape}'></div>"));
        let items = &p.display_list().items;
        let clip = items.iter().find_map(|i| match i {
            DisplayItem::PushClip { rect, radii } => Some((*rect, radii.0[0], radii.0[1])),
            _ => None,
        });
        assert!(matches!(items.last(), Some(DisplayItem::PopClip)), "{items:?}");
        (p, clip)
    };
    let (p, c) = clip("inset(10px 20% 30px 5px round 4px 8px)");
    assert_eq!(c, Some((Rect::new(5.0, 10.0, 155.0, 60.0), (4.0, 4.0), (8.0, 8.0))));
    assert_eq!((id_at(&p, 50.0, 50.0), id_at(&p, 2.0, 50.0), id_at(&p, 50.0, 85.0)), ("a".to_string(), "body".to_string(), "body".to_string()));
    // A circle is a rounded rectangle with radii of half its size. The default radius goes to the closest side.
    let (p, c) = clip("circle()");
    assert_eq!(c, Some((Rect::new(50.0, 0.0, 100.0, 100.0), (50.0, 50.0), (50.0, 50.0))));
    assert_eq!((id_at(&p, 100.0, 50.0), id_at(&p, 55.0, 5.0), id_at(&p, 20.0, 50.0)), ("a".to_string(), "body".to_string(), "body".to_string()));
    let (_, c) = clip("circle(20px at 30px 40px)");
    assert_eq!(c, Some((Rect::new(10.0, 20.0, 40.0, 40.0), (20.0, 20.0), (20.0, 20.0))));
    let (_, c) = clip("ellipse(farthest-side closest-side at 50px 20px)");
    assert_eq!(c, Some((Rect::new(-100.0, 0.0, 300.0, 40.0), (150.0, 20.0), (150.0, 20.0))));

    // A polygon has its own item.
    let p = page(&format!("{BASE}<div id=a style='width:200px;height:100px;background:red;clip-path:polygon(50% 0, 100% 100%, 0 100%)'><p id=in style='margin:0;height:100px'></p></div>"));
    let polygon = p.display_list().items.iter().find_map(|i| match i {
        DisplayItem::PushClipPolygon { points, even_odd } => Some((points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), *even_odd)),
        _ => None,
    });
    assert_eq!(polygon, Some((vec![(100.0, 0.0), (200.0, 100.0), (0.0, 100.0)], false)));
    // The clip applies to the descendants too.
    assert_eq!((id_at(&p, 100.0, 60.0), id_at(&p, 20.0, 20.0), id_at(&p, 180.0, 20.0)), ("in".to_string(), "body".to_string(), "body".to_string()));
}

#[test]
fn the_background_image_of_an_inline_box_is_cut_into_its_lines() {
    // The place of each tile that shows, and the part of it in the fragment.
    let show = |dir: &str, position: &str| {
        let p = page(&format!(
            "<style>html,body{{margin:0;font-size:10px;line-height:20px}}</style><div dir={dir} style='width:60px'><a style='padding:0 6px;\
             background:linear-gradient(red,red) {position} / 6px 10px no-repeat'>aaaaaaaa bbbbbbbb cccc</a></div>"
        ));
        p.display_list().items.iter().filter_map(|i| match i {
            DisplayItem::Gradient { rect, .. } => Some((rect.x, rect.y, rect.width)),
            _ => None,
        }).collect::<Vec<_>>()
    };
    // Each character has a width of 5. The lines have the widths 46, 40, and 26.
    assert_eq!(show("ltr", "left center"), [(0.0, 5.0, 6.0)]);
    assert_eq!(show("ltr", "right center"), [(20.0, 45.0, 6.0)]);
    // The box on one line is 112 wide: its center is 53 to 59, and that is 7 to 13 in the second line.
    assert_eq!(show("ltr", "center"), [(7.0, 25.0, 6.0)]);
    assert_eq!(show("rtl", "right center"), [(54.0, 5.0, 6.0)]);
    assert_eq!(show("rtl", "left center"), [(34.0, 45.0, 6.0)]);
}

#[test]
fn the_clip_property_clips_a_positioned_box_and_its_descendants() {
    let show = |style: &str| {
        let mut p = page(&format!(
            "{BASE}<div id=a style='left:10px;top:20px;width:200px;height:100px;background:red;{style}'><p id=in style='position:relative;margin:0;height:100px;width:150px;background:blue'></p></div>"
        ));
        let (mut clips, mut open) = (Vec::new(), 0);
        for i in &p.display_list().items {
            match i {
                DisplayItem::PushClip { rect, .. } => {
                    clips.push(*rect);
                    open += 1;
                }
                DisplayItem::PopClip => open -= 1,
                DisplayItem::Rect { color, .. } if color.a > 0 => assert!(open > 0 || style.contains("relative"), "each box has the clip"),
                _ => {}
            }
        }
        (p.eval("getComputedStyle(document.getElementById('a')).clip").unwrap(), clips, p)
    };
    let (text, clips, p) = show("position:absolute;clip:rect(5px, 60px, auto, 10px)");
    assert_eq!(text, "rect(5px, 60px, auto, 10px)");
    assert_eq!(clips, vec![Rect::new(20.0, 25.0, 50.0, 95.0); 2]);
    assert_eq!((id_at(&p, 30.0, 40.0), id_at(&p, 15.0, 40.0), id_at(&p, 75.0, 40.0)), ("in".to_string(), "html".to_string(), "html".to_string()));
    // The usual text for a screen reader: nothing shows.
    let (_, clips, p) = show("position:fixed;clip:rect(0 0 0 0)");
    assert!(clips.iter().all(|c| c.width == 0.0 && c.height == 0.0));
    assert_eq!(id_at(&p, 11.0, 21.0), "html");
    // The property has no effect on a box that is not absolutely positioned.
    assert_eq!(show("position:relative;clip:rect(0 0 0 0)").1, Vec::<Rect>::new());
}

#[test]
fn shadows_and_outlines_have_their_geometry() {
    let p = page(&format!(
        "{BASE}<div style='margin:20px;outline:2px solid #00f;outline-offset:5px;box-shadow:inset 1px 2px 3px 4px #f00, 5px 6px 7px 8px #0f0'></div>
         <div style='margin:20px;outline:2px solid #0ff;outline-offset:-10px'></div>"
    ));
    let items = &p.display_list().items;
    let shadows: Vec<_> = items.iter().filter_map(|i| match i {
        DisplayItem::Shadow { rect, offset, blur, spread, inset, .. } => Some((*rect, (offset.x, offset.y), *blur, *spread, *inset)),
        _ => None,
    }).collect();
    let border_box = Rect::new(20.0, 20.0, 100.0, 100.0);
    // The outer shadow is below the box, and the inset shadow is above its background.
    assert_eq!(shadows, [(border_box, (5.0, 6.0), 7.0, 8.0, false), (border_box, (1.0, 2.0), 3.0, 4.0, true)]);
    let outline = |color: Color| items.iter().find_map(|i| match i {
        DisplayItem::Border { rect, widths, colors, .. } if colors[0] == color => Some((*rect, widths.top)),
        _ => None,
    });
    // The outline is outside of the border box by the offset and by its width. A negative offset moves it in.
    assert_eq!(outline(Color::rgb(0, 0, 255)), Some((Rect::new(13.0, 13.0, 114.0, 114.0), 2.0)));
    assert_eq!(outline(Color::rgb(0, 255, 255)), Some((Rect::new(28.0, 148.0, 84.0, 84.0), 2.0)));
}
