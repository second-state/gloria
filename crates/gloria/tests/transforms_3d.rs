//! Tests of the transforms of three dimensions (CSS Transforms 2). The numbers are the results of Chrome for the
//! same pages.

mod common;

use common::*;
use gloria::paint::DisplayItem;

const BASE: &str = "<!doctype html><style>body{margin:0}.s{position:absolute;left:0;top:0;width:200px;height:200px}
.c{position:absolute;left:50px;top:50px;width:100px;height:100px;background:green}.o{left:0;top:0}</style>";

fn page(html: &str) -> Harness {
    harness(&format!("{BASE}{html}"))
}

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The bounding rectangle of the element `x`.
fn bounds(html: &str) -> [f32; 4] {
    let mut h = page(html);
    let text = eval(&mut h, "(() => { const r = document.getElementById('x').getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join(' '); })()");
    let v: Vec<f32> = text.split(' ').map(|v| v.parse().expect("a number")).collect();
    [v[0], v[1], v[2], v[3]]
}

#[track_caller]
fn assert_bounds(html: &str, want: [f32; 4]) {
    let got = bounds(html);
    let same = got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.02 + b.abs() * 1e-3);
    assert!(same, "{html}: {got:?} is not {want:?}");
}

/// The matrices of the list: the matrices of two dimensions, and the number of projections.
fn matrices(h: &Harness) -> (Vec<[f32; 6]>, usize) {
    let items = &h.page.display_list().items;
    let flat = items.iter().filter_map(|i| if let DisplayItem::PushTransform { matrix } = i { Some(*matrix) } else { None }).collect();
    (flat, items.iter().filter(|i| matches!(i, DisplayItem::PushProjection { .. })).count())
}

#[test]
fn the_computed_matrix_has_three_dimensions_only_if_it_needs_them() {
    for (value, want) in [
        ("rotateX(45deg)", "matrix3d(1, 0, 0, 0, 0, 0.707107, 0.707107, 0, 0, -0.707107, 0.707107, 0, 0, 0, 0, 1)"),
        ("perspective(100px) rotateY(45deg)", "matrix3d(0.707107, 0, -0.707107, 0.00707107, 0, 1, 0, 0, 0.707107, 0, 0.707107, -0.00707107, 0, 0, 0, 1)"),
        ("translateZ(0)", "matrix(1, 0, 0, 1, 0, 0)"),
        ("translate3d(10px, 5px, 0)", "matrix(1, 0, 0, 1, 10, 5)"),
        ("translateZ(10px)", "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 10, 1)"),
        ("rotate3d(1,1,0,60deg)", "matrix3d(0.75, 0.25, -0.612372, 0, 0.25, 0.75, 0.612372, 0, 0.612372, -0.612372, 0.5, 0, 0, 0, 0, 1)"),
        ("rotate3d(0,0,0,60deg)", "matrix(1, 0, 0, 1, 0, 0)"),
        ("scale3d(2,3,4)", "matrix3d(2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 4, 0, 0, 0, 0, 1)"),
        ("perspective(none)", "matrix(1, 0, 0, 1, 0, 0)"),
        ("perspective(0)", "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -1, 0, 0, 0, 1)"),
        ("rotateZ(90deg) rotateX(0deg)", "matrix(0, 1, -1, 0, 0, 0)"),
        ("translate3d(10%,20%,30px)", "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 10, 20, 30, 1)"),
        ("rotateX(90deg)", "matrix3d(1, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1)"),
    ] {
        let mut h = page(&format!("<div id=x class=c style='transform:{value}'></div>"));
        assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('x')).transform"), want, "{value}");
    }
}

#[test]
fn the_properties_have_the_values_of_css_transforms_2() {
    for (name, value, want) in [
        ("rotate", "x 45deg", "x 45deg"),
        ("rotate", "45deg y", "y 45deg"),
        ("rotate", "1 1 0 45deg", "1 1 0 45deg"),
        ("rotate", "0 0 -1 45deg", "-45deg"),
        ("rotate", "0 2 0 45deg", "y 45deg"),
        ("rotate", "z 45deg", "45deg"),
        ("rotate", "0deg", "0deg"),
        ("rotate", "none", "none"),
        ("translate", "10px", "10px"),
        ("translate", "10px 20px 30px", "10px 20px 30px"),
        ("translate", "10px 20px 0px", "10px 20px"),
        ("translate", "0px 0px 5px", "0px 0px 5px"),
        ("translate", "0px", "0px"),
        ("scale", "2 2", "2"),
        ("scale", "2 3", "2 3"),
        ("scale", "2 2 2", "2 2 2"),
        ("scale", "1", "1"),
        ("transform-origin", "10px 20px 30px", "10px 20px 30px"),
        ("transform-origin", "left top 5px", "0px 0px 5px"),
        ("transform-origin", "10px", "10px 50px"),
        ("perspective", "100px", "100px"),
        ("perspective", "0", "0px"),
        ("perspective", "-1px", "none"),
        ("perspective", "2em", "32px"),
        ("perspective-origin", "right 10px bottom 5px", "90px 95px"),
        ("perspective-origin", "top", "50px 0px"),
        ("transform-style", "preserve-3d", "preserve-3d"),
        ("transform-style", "flat", "flat"),
        ("backface-visibility", "hidden", "hidden"),
        ("-webkit-perspective", "100px", "100px"),
        ("-webkit-backface-visibility", "hidden", "hidden"),
    ] {
        let mut h = page(&format!("<div id=x class=c style='{name}:{value}'></div>"));
        assert_eq!(eval(&mut h, &format!("getComputedStyle(document.getElementById('x')).getPropertyValue('{name}')")), want, "{name}: {value}");
    }
    let mut h = page("");
    for value in ["perspective: 1px", "transform-style: preserve-3d", "transform: rotateX(1deg)", "backface-visibility: hidden", "perspective-origin: 0 0"] {
        assert_eq!(eval(&mut h, &format!("CSS.supports('{value}')")), "true", "{value}");
    }
}

#[test]
fn a_perspective_changes_the_bounds() {
    let own = |t: &str| format!("<div id=x class=c style='transform:{t}'></div>");
    assert_bounds(&own("rotateX(45deg)"), [50.0, 64.645, 100.0, 70.711]);
    assert_bounds(&own("perspective(100px) rotateY(45deg)"), [45.308, 22.654, 80.812, 154.692]);
    assert_bounds(&own("perspective(200px) translateZ(100px)"), [0.0, 0.0, 200.0, 200.0]);
    assert_bounds(&own("perspective(50px) rotateY(60deg)"), [-86.603, -273.205, 200.0, 746.41]);
    assert_bounds(&own("rotateX(90deg)"), [50.0, 100.0, 100.0, 0.0]);
    // The perspective of the parent.
    let turned = "<div id=x class='c o' style='transform:rotateY(45deg)'></div>";
    let inside = |style: &str, html: &str| format!("<div class=s style='{style}'>{html}</div>");
    let deep = [-3.684, -21.474, 91.24, 121.474];
    assert_bounds(&inside("perspective:200px", turned), deep);
    assert_bounds(&inside("perspective:200px", &format!("<div>{turned}</div>")), [14.645, 0.0, 70.711, 100.0]);
    assert_bounds(&inside("perspective:200px", &format!("<div style='display:contents'>{turned}</div>")), deep);
    assert_bounds(&inside("perspective:200px", &format!("<div style='transform-style:preserve-3d'>{turned}</div>")), deep);
    assert_bounds(&inside("perspective:200px;border:10px solid;padding:5px", "<div id=x style='width:100px;height:100px;transform:rotateY(45deg)'></div>"), [11.316, -6.474, 91.24, 121.474]);
    assert_bounds(&inside("width:100px;height:100px;perspective:200px", "<div id=x class='c o' style='transform-origin:0 0 20px;transform:rotateY(90deg)'></div>"), [-27.778, -5.556, 27.778, 111.111]);
}

#[test]
fn preserve_3d_keeps_the_children_in_the_space() {
    let nested = |style: &str| format!("<div class='c o' style='transform-style:preserve-3d;transform:rotateY(30deg);{style}'><div id=x class='c o' style='transform:rotateY(30deg)'></div></div>");
    let (deep, flat) = ([25.0, 0.0, 50.0, 100.0], [12.5, 0.0, 75.0, 100.0]);
    assert_bounds(&nested(""), deep);
    assert_bounds(&nested("transform-style:flat"), flat);
    // A property that draws the box as one picture makes the used value `flat`.
    for style in ["opacity:0.5", "overflow:hidden", "clip-path:inset(0)", "mix-blend-mode:multiply", "isolation:isolate", "filter:blur(1px)"] {
        assert_bounds(&nested(style), flat);
    }
    assert_bounds(&nested("perspective:100px"), [16.667, -16.667, 53.333, 133.333]);
    let grandchild = "<div class='c o' style='transform-style:preserve-3d;transform:rotateY(30deg)'><div><div id=x class='c o' style='transform:rotateY(30deg)'></div></div></div>";
    assert_bounds(grandchild, flat);
}

#[test]
fn a_space_contains_the_fixed_boxes() {
    let fixed = |style: &str| format!("<div style='position:absolute;left:30px;top:30px;width:100px;height:100px;{style}'><div id=x style='position:fixed;left:0;top:0;width:10px;height:10px'></div></div>");
    assert_bounds(&fixed("perspective:100px"), [30.0, 30.0, 10.0, 10.0]);
    assert_bounds(&fixed("transform-style:preserve-3d"), [30.0, 30.0, 10.0, 10.0]);
    assert_bounds(&fixed("backface-visibility:hidden"), [0.0, 0.0, 10.0, 10.0]);
}

/// The result of `elementFromPoint` for each point.
#[track_caller]
fn assert_hits(html: &str, points: &[(i32, i32)], want: &str) {
    let mut h = page(html);
    let got: Vec<String> = points
        .iter()
        .map(|(x, y)| eval(&mut h, &format!("(() => {{ const e = document.elementFromPoint({x}, {y}); return e ? e.id || e.localName : 'none'; }})()")))
        .collect();
    assert_eq!(got.join(" "), want, "{html}");
}

fn cube(turn: &str) -> String {
    let face = |id: &str, t: &str| format!("<div id={id} class='c o' style='transform:{t} translateZ(50px)'></div>");
    let faces: String = [("front", ""), ("back", "rotateY(180deg)"), ("right", "rotateY(90deg)"), ("left", "rotateY(-90deg)"), ("top", "rotateX(90deg)"), ("bottom", "rotateX(-90deg)")]
        .map(|(id, t)| face(id, t))
        .concat();
    format!("<div class=s style='perspective:400px'><div id=p class=c style='transform-style:preserve-3d;transform:{turn}'>{faces}</div></div>")
}

#[test]
fn the_planes_paint_from_the_back_to_the_front() {
    let center = [(100, 100)];
    let two = "<div id=a class=c style='transform:translateZ(10px)'></div><div id=b class=c style='transform:translateZ(5px)'></div>";
    assert_hits(&format!("<div class=s style='transform-style:preserve-3d'>{two}</div>"), &center, "a");
    assert_hits(&format!("<div class=s>{two}</div>"), &center, "b");
    let parent = |child: &str| format!("<div id=p class=s style='background:red;transform-style:preserve-3d'>{child}</div>");
    assert_hits(&parent("<div id=a class=c style='transform:translateZ(-10px)'></div>"), &center, "p");
    assert_hits(&parent("<div id=a class=c style='z-index:-1;transform:translateZ(0)'></div>"), &center, "a");
    assert_hits(&parent("<div id=t class=c></div><div id=a class=c style='transform:translateZ(-1px)'></div>"), &center, "t");
    let points = [(100, 100), (60, 100), (140, 100), (100, 45), (100, 155), (150, 100), (45, 100)];
    for (turn, want) in [
        ("none", "front front front front front front front"),
        ("rotateY(30deg)", "front left front front front front left"),
        ("rotateX(-30deg) rotateY(30deg)", "front left front top front front left"),
        ("rotateY(180deg)", "back back back back back back back"),
        ("rotateX(20deg) rotateY(-50deg)", "right front right right bottom right front"),
    ] {
        assert_hits(&cube(turn), &points, want);
    }
    let nested = "<div class=s style='transform-style:preserve-3d'><div id=a class=c style='transform:translateZ(20px)'></div>
        <div id=q class=c style='transform-style:preserve-3d;transform:translateZ(10px)'><div id=b class='c o' style='transform:translateZ(15px)'></div></div></div>";
    assert_hits(nested, &center, "b");
}

#[test]
fn the_display_list_has_the_order_of_the_planes() {
    let colors = |h: &Harness| -> Vec<String> {
        h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { color, .. } = i { Some(format!("{},{},{}", color.r, color.g, color.b)) } else { None }).collect()
    };
    let h = page("<div class=s style='transform-style:preserve-3d'><div class=c style='background:rgb(1,0,0);transform:translateZ(10px)'></div><div class=c style='background:rgb(2,0,0);transform:translateZ(5px)'></div></div>");
    assert_eq!(colors(&h), ["2,0,0", "1,0,0"]);
    assert_eq!(matrices(&h), (vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]; 2], 0));
    // The face that shows its back is not in the list.
    let card = |turn: &str| format!("<div class=s style='transform-style:preserve-3d;transform:{turn}'><div class=c style='background:rgb(1,0,0);backface-visibility:hidden'></div><div class=c style='background:rgb(2,0,0);backface-visibility:hidden;transform:rotateY(180deg)'></div></div>");
    assert_eq!(colors(&page(&card("none"))), ["1,0,0"]);
    assert_eq!(colors(&page(&card("rotateY(180deg)"))), ["2,0,0"]);
}

#[test]
fn the_back_of_a_box_can_be_hidden() {
    let center = [(100, 100)];
    let card = |turn: &str| format!("<div class=s style='transform-style:preserve-3d;transform:{turn}'><div id=f class=c style='backface-visibility:hidden'></div><div id=b class=c style='backface-visibility:hidden;transform:rotateY(180deg)'></div></div>");
    assert_hits(&card("none"), &center, "f");
    assert_hits(&card("rotateY(180deg)"), &center, "b");
    assert_hits("<div id=f class=c style='backface-visibility:hidden;transform:rotateY(180deg)'></div>", &center, "html");
    // The parent is flat: the child does not show its back in the plane of the parent.
    assert_hits("<div id=q class=c style='transform:rotateY(180deg)'><div id=f class='c o' style='backface-visibility:hidden'></div></div>", &center, "f");
    assert_hits("<div id=f class=c style='transform:rotateY(90deg)'></div>", &center, "html");
    assert_hits("<div id=q class=s style='transform-style:preserve-3d;transform:rotateY(180deg)'><div id=f style='width:200px;height:200px;backface-visibility:hidden'></div></div>", &center, "q");
}

#[test]
fn the_hit_test_goes_through_the_perspective() {
    let points = [(60, 100), (70, 100), (80, 100), (110, 100), (120, 100), (115, 30), (70, 60), (70, 40)];
    assert_hits("<div id=p class=s style='perspective:100px'><div id=a class=c style='transform:rotateY(60deg)'></div></div>", &points, "a a a a p p a a");
}

#[test]
fn a_transform_without_depth_is_the_same_as_two_dimensions() {
    for (deep, flat) in [
        ("translateZ(0)", "translate(0)"),
        ("translate3d(12px, 7px, 0)", "translate(12px, 7px)"),
        ("translate3d(12px, 7px, 9px)", "translate(12px, 7px)"),
        ("scale3d(2, 3, 1)", "scale(2, 3)"),
        ("rotate3d(0, 0, 1, 30deg)", "rotate(30deg)"),
        ("matrix3d(1,0,0,0, 0,1,0,0, 0,0,1,0, 5,6,0,1)", "matrix(1,0,0,1,5,6)"),
        ("scaleZ(3)", "scale(1)"),
    ] {
        let list = |t: &str| page(&format!("<div class=c style='transform:{t}'>text</div>")).page.display_list().items.clone();
        assert_eq!(list(deep), list(flat), "{deep}");
    }
    let h = page("<div class=c style='transform:perspective(100px) rotateY(45deg)'></div>");
    assert_eq!(matrices(&h), (vec![], 1));
    // Without a perspective, the projection of a turned box is an affine map.
    let h = page("<div class=c style='transform:rotateY(60deg)'></div>");
    let (flat, deep) = matrices(&h);
    assert!(deep == 0 && (flat[0][0] - 0.5).abs() < 1e-6 && flat[0][3] == 1.0, "{flat:?}");
}

#[test]
fn a_projection_has_the_bounds_and_an_affine_map() {
    let h = page("<div class=c style='box-shadow:0 0 10px 5px red;transform:perspective(100px) rotateY(45deg)'></div>");
    let found = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushProjection { matrix, bounds, affine } = i { Some((*matrix, *bounds, *affine)) } else { None });
    let (m, bounds, affine) = found.expect("a projection");
    assert!(bounds.x <= 35.0 && bounds.right() >= 165.0, "{bounds:?}");
    // The center of the box stays in its place.
    let w = m[6] * 100.0 + m[7] * 100.0 + m[8];
    assert!(((m[0] * 100.0 + m[1] * 100.0 + m[2]) / w - 100.0).abs() < 1e-2);
    assert!((affine[0] * 100.0 + affine[2] * 100.0 + affine[4] - 100.0).abs() < 1e-2);
    let pushes = h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::PopProjection)).count();
    assert_eq!(pushes, 1);
}

#[test]
fn the_values_interpolate() {
    for (name, from, to, at, want) in [
        ("transform", "rotateX(0deg)", "rotateX(90deg)", 0.5, "matrix3d(1, 0, 0, 0, 0, 0.707107, 0.707107, 0, 0, -0.707107, 0.707107, 0, 0, 0, 0, 1)"),
        ("transform", "translate(10px,0)", "translate3d(30px,0,40px)", 0.5, "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 20, 0, 20, 1)"),
        ("transform", "rotate3d(1,0,0,90deg)", "rotate3d(0,1,0,90deg)", 0.5, "matrix3d(0.666667, 0.333333, -0.666667, 0, 0.333333, 0.666667, 0.666667, 0, 0.666667, -0.666667, 0.333333, 0, 0, 0, 0, 1)"),
        ("transform", "perspective(100px)", "perspective(200px)", 0.5, "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -0.0075, 0, 0, 0, 1)"),
        ("transform", "none", "perspective(200px)", 0.5, "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -0.0025, 0, 0, 0, 1)"),
        ("transform", "rotateX(90deg)", "translateX(100px)", 0.25, "matrix3d(1, 0, 0, 0, 0, 0.382683, 0.92388, 0, 0, -0.92388, 0.382683, 0, 25, 0, 0, 1)"),
        ("transform", "rotate(90deg)", "rotateY(90deg)", 0.5, "matrix3d(0.333333, 0.666667, -0.666667, 0, -0.666667, 0.666667, 0.333333, 0, 0.666667, 0.333333, 0.666667, 0, 0, 0, 0, 1)"),
        ("transform", "scale(2)", "scale3d(1,1,3)", 0.5, "matrix3d(1.5, 0, 0, 0, 0, 1.5, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1)"),
        ("transform", "none", "rotateY(180deg)", 0.5, "matrix3d(0, 0, -1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1)"),
        ("transform", "skewX(30deg)", "rotateX(60deg) translateZ(20px)", 0.5, "matrix3d(1, 0, 0, 0, 0.288675, 0.866025, 0.5, 0, 0, -0.5, 0.866025, 0, 0, -8.66025, 5, 1)"),
        ("rotate", "x 0deg", "x 90deg", 0.5, "x 45deg"),
        ("rotate", "x 90deg", "y 90deg", 0.5, "0.707107 0.707107 0 70.5288deg"),
        ("rotate", "none", "y 90deg", 0.5, "y 45deg"),
        ("translate", "none", "10px 20px 30px", 0.5, "5px 10px 15px"),
        ("scale", "none", "2 2 3", 0.5, "1.5 1.5 2"),
        ("scale", "2", "4", 0.5, "3"),
        ("transformOrigin", "0 0 0", "10px 20px 30px", 0.5, "5px 10px 15px"),
        ("perspective", "100px", "300px", 0.5, "200px"),
        ("perspective", "none", "300px", 0.25, "none"),
        ("perspectiveOrigin", "0 0", "100px 100px", 0.5, "50px 50px"),
        ("transformStyle", "flat", "preserve-3d", 0.6, "preserve-3d"),
        ("backfaceVisibility", "visible", "hidden", 0.6, "hidden"),
    ] {
        let mut h = page("<div id=x class=c></div>");
        eval(&mut h, &format!("window.a = document.getElementById('x').animate({{ {name}: ['{from}', '{to}'] }}, {{ duration: 1000, fill: 'both' }}); a.pause(); a.currentTime = {}", at * 1000.0));
        h.page.pump();
        assert_eq!(eval(&mut h, &format!("getComputedStyle(document.getElementById('x')).{name}")), want, "{name}: {from} -> {to}");
    }
}

#[test]
fn a_change_of_the_parent_moves_the_planes() {
    let mut h = page("<div id=p class=s><div id=x class='c o' style='transform:rotateY(45deg)'></div></div>");
    assert_eq!(matrices(&h).1, 0);
    eval(&mut h, "document.getElementById('p').style.perspective = '200px'");
    h.page.pump();
    assert_eq!(matrices(&h).1, 1);
    assert_eq!(h.page.check_incremental(), Ok(()));
    eval(&mut h, "document.getElementById('p').style.perspective = 'none'");
    h.page.pump();
    assert_eq!(matrices(&h).1, 0);
    assert_eq!(h.page.check_incremental(), Ok(()));
}

#[test]
fn an_animation_of_the_parent_puts_the_children_in_the_space() {
    let mut h = page("<style>@keyframes k{from{perspective:200px}to{perspective:400px}}</style><div id=p class=s><div id=x class='c o' style='transform:rotateY(45deg)'></div></div>");
    eval(&mut h, "document.getElementById('p').style.animation = 'k 1s linear'");
    h.page.pump();
    h.clock.advance(500.0);
    h.page.pump();
    assert_eq!(matrices(&h).1, 1);
}

#[test]
fn the_overflow_counts_the_planes() {
    // The plane of the parent has no area on the page, and the child turns back to the viewer.
    let mut h = page("<div style='position:absolute;left:0;top:0;width:100px;height:100px;transform-style:preserve-3d;transform:rotateX(90deg)'>
        <div class='c o' style='height:1000px;transform-origin:50% 50px;transform:rotateX(-90deg)'></div></div>");
    assert_eq!(eval(&mut h, "document.documentElement.scrollHeight"), "1000");
}

#[test]
fn many_planes_have_the_order_of_their_centers() {
    let planes: String = (0..100).map(|i| format!("<div id=p{i} class='c o' style='transform:translateZ({}px)'></div>", (i * 37) % 100)).collect();
    // The plane 27 has the largest distance: 27 * 37 = 999.
    assert_hits(&format!("<div class=s style='transform-style:preserve-3d'>{planes}</div>"), &[(50, 50)], "p27");
}

/// A scroll container of 100 by 100 pixels with a content of 400 pixels.
fn scroller(id: &str, css: &str) -> String {
    format!("<div id={id} class=c style='overflow:auto;{css}'><div style='height:400px'></div></div>")
}

#[test]
fn the_thumb_follows_the_pointer_through_the_perspective() {
    // The projection makes the box two times larger: the thumb of the bar is at the right side.
    let mut h = page(&format!("<div class=s style='perspective:100px;perspective-origin:0 0'>{}</div>", scroller("x", "left:0;top:0;transform-origin:0 0;transform:translateZ(50px)")));
    assert_eq!(eval(&mut h, "x.getBoundingClientRect().width"), "200");
    h.down(190.0, 20.0);
    h.moved(190.0, 68.0);
    // 24 of the 72 pixels of the free track.
    assert_eq!(eval(&mut h, "Math.round(x.scrollTop)"), "100");
    h.up(190.0, 68.0);
    // A turned box: the pointer is at the place where the bar shows.
    let mut h = page(&format!("<div class=s style='perspective:200px'>{}</div>", scroller("x", "transform:rotateY(40deg)")));
    let r: Vec<f32> = eval(&mut h, "(() => { const r = x.getBoundingClientRect(); return [r.right, r.y + r.height / 2].join() })()").split(',').map(|v| v.parse().unwrap()).collect();
    h.click(r[0] - 3.0, r[1]);
    assert_ne!(eval(&mut h, "x.scrollTop"), "0");
}

#[test]
fn the_nearest_plane_has_the_scroll_bar() {
    let space = |a: &str, b: &str| format!("<div class=s style='transform-style:preserve-3d'>{}{}</div>", scroller("a", a), scroller("b", b));
    let tops = |html: &str| {
        let mut h = page(html);
        h.click(145.0, 140.0);
        eval(&mut h, "[a, b].map((x) => x.scrollTop > 0).join()")
    };
    assert_eq!(tops(&space("", "")), "false,true");
    assert_eq!(tops(&space("transform:translateZ(1px)", "")), "true,false");
    // A plane without a bar that is nearer to the viewer covers the bar.
    let cover = format!("{}<div id=b class=c style='transform:translateZ(9px)'></div>", scroller("a", "transform:translateZ(1px)"));
    assert_eq!(tops(&format!("<div class=s style='transform-style:preserve-3d'>{cover}</div>")), "false,false");
    assert_eq!(tops(&format!("<div class=s style='transform-style:preserve-3d'>{}</div>", cover.replace("9px", "0"))), "true,false");
    // The back of a box has no bar.
    assert_eq!(tops(&space("", "backface-visibility:hidden;transform:rotateY(180deg)")), "true,false");
    // The user does not operate the bar of an inert box.
    assert_eq!(tops(&format!("<div inert>{}</div>", space("", ""))), "false,false");
}

#[test]
fn a_dialog_is_not_in_the_space_of_its_parent() {
    for parent in ["perspective:100px", "transform-style:preserve-3d;transform:rotateY(60deg)", "transform:scale(2)", "contain:paint;width:20px;height:20px"] {
        let mut h = page(&format!(
            "<style>dialog{{border:0;padding:0;margin:0;left:10px;top:20px;width:40px;height:30px}}</style>
             <div id=p style='{parent}'><dialog id=d style='transform:translateZ(50px)'>x</dialog><button>y</button></div>"
        ));
        let code = "d.showModal(); (() => { const r = d.getBoundingClientRect(); return [r.x, r.y, r.width, r.height, document.elementFromPoint(15, 45).id].join(' ') })()";
        assert_eq!(eval(&mut h, code), "10 20 40 30 d", "{parent}");
        // The backdrop covers the viewport, and a point on it belongs to the dialog.
        assert_eq!(eval(&mut h, "document.elementFromPoint(300, 200).id"), "d", "{parent}");
        assert_eq!(matrices(&h).1, 0, "{parent}");
    }
}

#[test]
fn an_animated_custom_property_keeps_the_box_in_the_space() {
    let mut h = page(
        "<style>@property --l{syntax:'<length>';inherits:true;initial-value:0px} @keyframes k{from,to{--l:5px}}</style>
         <div style='perspective:100px;perspective-origin:0 0;width:100px'><div id=x style='animation:k 1s paused;width:50px;height:50px;transform-origin:0 0;transform:translateZ(50px);overflow-x:scroll'></div></div>",
    );
    assert_eq!(eval(&mut h, "x.getBoundingClientRect().width + getComputedStyle(x).overflowY + getComputedStyle(x).getPropertyValue('--l')"), "100auto5px");
}
