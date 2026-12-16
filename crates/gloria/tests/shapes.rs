//! Basic shapes: `clip-path` with `path()`, `shape()`, and the boxes, the animation of a shape, and `shape-outside`
//! (CSS Shapes 1 and 2). The numbers are the ones of Chrome, except where a test says it.

mod common;

use common::{harness, limit, Harness, PLAIN};
use gloria::paint::DisplayItem;

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{html}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_shapes_have_the_texts_of_the_standard() {
    let mut h = page("<div id=e></div>");
    for (name, value, computed) in [
        ("clip-path", "path(\"M0 0H10V10Z\")", "path(\"M 0 0 H 10 V 10 Z\")"),
        ("clip-path", "path(evenodd, \"M 0 0 h 10 v 10 z\")", "path(evenodd, \"M 0 0 H 10 V 10 Z\")"),
        ("clip-path", "path(\"m1 1 2 2c1 1 2 2 3 3s1 1 2 2q1 1 2 2t1 1a5 6 10 1 0 3 3\")", "path(\"M 1 1 L 3 3 C 4 4 5 5 6 6 S 7 7 8 8 Q 9 9 10 10 T 11 11 A 5 6 10 1 0 14 14\")"),
        ("clip-path", "path(\"M0 0 X\")", "none"),
        ("clip-path", "path(\"L0 0\")", "none"),
        ("clip-path", "path(\"\")", "none"),
        ("clip-path", "shape(from 0 0, line to 10px 10px, hline by 5%, close)", "shape(from 0px 0px, line to 10px 10px, hline by 5%, close)"),
        (
            "clip-path",
            "shape(evenodd from 0px 0px, curve to 10px 10px with 5px 5px / 6px 6px, smooth to 3px 3px, arc to 5px 5px of 3px 4px large cw rotate 10deg)",
            "shape(evenodd from 0px 0px, curve to 10px 10px with 5px 5px / 6px 6px, smooth to 3px 3px, arc to 5px 5px of 3px 4px cw large rotate 10deg)",
        ),
        ("clip-path", "shape(from 0 0, vline to bottom, hline to right, move by 1px 1px, line to center center)", "shape(from 0px 0px, vline to 100%, hline to 100%, move by 1px 1px, line to 50% 50%)"),
        ("clip-path", "padding-box", "padding-box"),
        ("clip-path", "content-box circle(5px)", "circle(5px) content-box"),
        ("clip-path", "circle(5px) border-box", "circle(5px)"),
        ("clip-path", "rect(1px 2px 3px 4px)", "inset(1px calc(100% - 2px) calc(100% - 3px) 4px)"),
        ("clip-path", "xywh(1px 2px 3px 4px round 2px)", "inset(2px calc(100% - 4px) calc(100% - 6px) 1px round 2px)"),
        ("clip-path", "inset(1px round 5px / 6px)", "inset(1px round 5px / 6px)"),
        ("shape-outside", "circle()", "circle()"),
        ("shape-outside", "circle(50%) border-box", "circle(50%) border-box"),
        ("shape-outside", "margin-box", "margin-box"),
        ("shape-outside", "ellipse(10px 20px at 5px 5px)", "ellipse(10px 20px at 5px 5px)"),
        ("shape-margin", "10%", "10%"),
        ("shape-margin", "-1px", "0px"),
    ] {
        let code = format!("e.style.cssText = ''; e.style.setProperty('{name}', '{value}'); getComputedStyle(e).getPropertyValue('{name}')");
        assert_eq!(js(&mut h, &code), computed, "{name}: {value}");
    }
}

#[test]
fn a_path_clips_the_box_and_the_hit_test() {
    let square = "M10 10H70V70H10Z M30 30H50V50H30Z";
    for (rule, hole) in [("", true), ("evenodd, ", false)] {
        let h = page(&format!("<div id=a style=\"width:80px;height:80px;background:red;clip-path:path({rule}'{square}')\"></div>"));
        let a = h.rect("a");
        let hit = |x: f32, y: f32| h.page.hit_test(a.x + x, a.y + y) == Some(h.id("a"));
        assert_eq!((hit(5.0, 5.0), hit(20.0, 20.0), hit(40.0, 40.0), hit(75.0, 40.0)), (false, true, hole, false), "{rule}");
        let polygon = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushClipPolygon { points, even_odd } = i { Some((points.len(), *even_odd)) } else { None });
        assert_eq!(polygon.map(|p| p.1), Some(!hole));
    }
}

#[test]
fn a_path_with_many_curves_has_a_limit() {
    let path = "C0 0 900000 900000 0 1".repeat(20_000);
    let h = page(&format!("<div style=\"width:80px;height:80px;background:red;clip-path:path('M0 0{path}')\"></div>"));
    let points = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushClipPolygon { points, .. } = i { Some(points.len()) } else { None });
    assert!(points.is_some_and(|n| n <= (1 << 16) + 2), "{points:?}");
}

#[test]
fn a_shape_has_values_between_two_shapes() {
    let mut h = page("<div id=e style='width:100px;height:100px'></div>");
    for (from, to, middle) in [
        ("circle(0%)", "circle(100% at 20px 50%)", "circle(50% at calc(25% + 10px) 50%)"),
        ("inset(0px round 0px)", "inset(10px 20px round 8px)", "inset(5px 10px round 4px)"),
        ("polygon(0 0, 10px 0)", "polygon(10px 0, 10px 20px)", "polygon(5px 0px, 10px 10px)"),
        ("path(\"M0 0L10 10\")", "path(\"M10 10l10 20\")", "path(\"M 5 5 L 15 20\")"),
        // Two shapes without values between them change at the middle.
        ("circle(0%)", "inset(0px)", "inset(0px)"),
        ("polygon(0 0)", "polygon(0 0, 1px 1px)", "polygon(0px 0px, 1px 1px)"),
        ("path(\"M0 0L10 10\")", "path(\"M10 10H4\")", "path(\"M 10 10 H 4\")"),
    ] {
        let code = format!(
            "e.getAnimations().forEach((a) => a.cancel()); {{ const a = e.animate({{ clipPath: ['{from}', '{to}'] }}, 100); a.pause(); a.currentTime = 50; }} getComputedStyle(e).clipPath"
        );
        assert_eq!(js(&mut h, &code), middle, "{from} to {to}");
    }
}

/// The lines of atoms of 20 by 10 pixels next to a float with a box of 100 by 100 pixels: the top, the place of the
/// first atom, and the number of the atoms of each line.
fn lines(style: &str) -> String {
    let mut h = page(&format!(
        "<style>body{{margin:0;font-size:0;line-height:10px}}i{{display:inline-block;width:20px;height:10px;vertical-align:top}}
        #c{{position:relative;width:200px}}#f{{float:left;width:60px;height:60px;margin:10px;padding:10px}}</style>
        <div id=c><div id=f style='{style}'></div>{}</div>",
        "<i></i>".repeat(80)
    ));
    js(
        &mut h,
        "const b = c.getBoundingClientRect(), rows = {};
        for (const a of c.querySelectorAll('i')) {
          const r = a.getBoundingClientRect();
          (rows[Math.round(r.top - b.top)] ??= []).push(Math.round((r.left - b.left) * 10) / 10);
        }
        Object.entries(rows).slice(0, 10).map(([y, x]) => x[0] + 'x' + x.length).join(' ')",
    )
}

#[test]
fn the_lines_go_around_the_shape_of_a_float() {
    assert_eq!(lines("shape-outside:none"), "100x5 100x5 100x5 100x5 100x5 100x5 100x5 100x5 100x5 100x5");
    assert_eq!(lines("shape-outside:circle()"), "80x6 90x5 95.8x5 99x5 100x5 100x5 99x5 95.8x5 90x5 80x6");
    assert_eq!(lines("shape-outside:circle(40px);shape-margin:10px"), "80x6 90x5 95.8x5 99x5 100x5 100x5 99x5 95.8x5 90x5 80x6");
    assert_eq!(lines("shape-outside:polygon(0 0,100px 100px,0 100px)"), "10x9 20x9 30x8 40x8 50x7 60x7 70x6 80x6 90x5 100x5");
    assert_eq!(lines("shape-outside:inset(20px 30px 10px 0 round 20px)"), "0x10 0x10 67.3x6 70x6 70x6 70x6 70x6 70x6 67.3x6 0x10");
    assert_eq!(lines("shape-outside:content-box"), "0x10 0x10 80x6 80x6 80x6 80x6 80x6 80x6 0x10 0x10");
    // A line that the shape does not reach has the full width, also next to the margin box.
    assert_eq!(lines("shape-outside:polygon(0 40px,100% 40px,100% 60px,0 60px)"), "0x10 0x10 0x10 0x10 100x5 100x5 0x10 0x10 0x10");
    assert_eq!(lines("shape-outside:path(&quot;M0 0H90V30H50V100H0Z&quot;)"), "90x5 90x5 90x5 50x7 50x7 50x7 50x7 50x7 50x7 50x7");
    // A float at the right: the lines end at the shape.
    let right = lines("float:right;shape-outside:ellipse(40px 50px at 50% 50%)");
    assert!(right.starts_with("0x6 0x5"), "{right}");
}

#[test]
fn a_line_goes_down_to_the_place_where_it_fits() {
    // The atom of 120 pixels does not fit at the top of the triangle. Chrome puts it at 70: there the width is 130.
    let mut h = page(
        "<style>body{margin:0;font-size:0;line-height:10px}#w{display:inline-block;width:120px;height:10px;vertical-align:top}#c{width:200px;position:relative}
        #f{float:left;width:100px;height:100px;shape-outside:polygon(0 0,100px 0,0 100px)}</style><div id=c><div id=f></div><b id=w></b></div>",
    );
    assert_eq!(js(&mut h, "'' + w.offsetTop + ' ' + w.offsetLeft"), "20 80");
    // A box that makes a formatting context, and another float, see the margin box.
    let mut h = page(
        "<style>body{margin:0}#f,#g{float:left;width:100px;height:100px;shape-outside:circle(10px)}#b{overflow:hidden;height:10px}</style><div id=c><div id=f></div><div id=g></div><div id=b></div></div>",
    );
    assert_eq!(js(&mut h, "g.offsetLeft + ' ' + b.offsetLeft"), "100 200");
}

#[test]
fn a_shape_of_a_large_float_has_a_limit_of_work() {
    let start = std::time::Instant::now();
    let h = page(&format!(
        "<style>body{{margin:0;width:200px}}div{{float:left;width:199px;height:1000000px;shape-outside:polygon(0 0,100% 0,100% 100%,0 100%)}}</style><div></div>{}",
        "<b style='display:inline-block;width:50px'>x</b>".repeat(5)
    ));
    assert!(h.page.display_list().items.len() > 1);
    assert!(start.elapsed() < limit(5), "{:?}", start.elapsed());
    // A shape with too many points is the margin box.
    let path = "L 10 0 L 10 100 ".repeat(3000);
    assert_eq!(lines(&format!("shape-outside:path(&quot;M0 0{path}&quot;)")), lines("shape-outside:none"));
}
