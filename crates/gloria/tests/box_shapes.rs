//! The forms of CSS Borders 4, CSS Shapes 1, and CSS Images 5 that read more than one box: `corner-shape`, `border-shape`,
//! images in `shape-outside`, `object-view-box`, and the motion paths in the containing block. The values and the geometry
//! are compared with Chrome in `crates/gloria-ref/tests/chrome`.

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::geom::Point;
use gloria::host::ScriptedResponse;
use gloria::paint::DisplayItem;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{html}"))
}

/// The polygons of the display list with their fill rules.
fn polygons(h: &Harness) -> Vec<(Vec<Point>, bool)> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushClipPolygon { points, even_odd } = i { Some((points.clone(), *even_odd)) } else { None }).collect()
}

/// The rectangle around points: left, top, right, bottom.
fn around(points: &[Point]) -> [f32; 4] {
    points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, p| [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)].map(|v| (v * 100.0).round() / 100.0))
}

#[test]
fn a_box_without_a_shape_has_the_usual_items() {
    for css in ["border-radius: 10px", "corner-shape: bevel", "corner-shape: round; border-radius: 10px", "border-shape: none"] {
        let h = page(&format!("<div style='width: 80px; height: 40px; border: 4px solid red; {css}'></div>"));
        assert!(polygons(&h).is_empty(), "{css}");
        assert_eq!(h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Border { .. })).count(), 1, "{css}");
    }
}

#[test]
fn a_corner_shape_cuts_the_background_the_border_and_the_content() {
    let h = page("<div id=a style='width: 80px; height: 40px; border: 4px solid red; background: blue; border-radius: 10px; corner-shape: bevel; overflow: hidden'><p id=b style='width: 100px; height: 100px; margin: 0; background: lime'></p></div>");
    let a = h.rect("a");
    let found = polygons(&h);
    // The background, the border, and the content.
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(around(&found[0].0), [a.x, a.y, a.x + 88.0, a.y + 48.0]);
    // Two points for each corner, the first point again.
    assert_eq!((found[0].0.len(), found[0].1), (13, false));
    assert!(found[1].1);
    assert_eq!(around(&found[2].0), [a.x + 4.0, a.y + 4.0, a.x + 84.0, a.y + 44.0]);
    let hit = |x: f32, y: f32| h.page.hit_test(a.x + x, a.y + y);
    assert_ne!(hit(4.0, 4.0), Some(h.id("a")));
    assert_eq!(hit(6.0, 6.0), Some(h.id("a")));
    // The inner edge is 4 pixels from the line of the corner.
    assert_eq!(hit(7.0, 7.0), Some(h.id("a")));
    assert_eq!(hit(8.5, 8.5), Some(h.id("b")));
}

#[test]
fn a_border_shape_is_a_line_or_a_ring() {
    let h = page("<div style='width: 80px; height: 80px; border: 10px dashed red; border-shape: circle(30px)'></div>");
    let a = polygons(&h);
    assert_eq!((a.len(), a[0].1), (1, true));
    let [left, top, right, bottom] = around(&a[0].0);
    assert!((right - left - 70.0).abs() < 0.1 && (bottom - top - 70.0).abs() < 0.1, "{a:?}");
    let h = page("<div style='width: 80px; height: 80px; border-shape: circle(30px) circle(10px); background: red'></div>");
    let a = polygons(&h);
    let [left, _, right, _] = around(&a[0].0);
    assert!((right - left - 60.0).abs() < 0.1, "{a:?}");
}

#[test]
fn the_polygons_have_a_limit() {
    let path = "C0 0 900000 900000 0 1".repeat(20_000);
    let h = page(&format!("<div style=\"width: 80px; height: 80px; background: red; border: 9px solid; border-shape: path('M0 0{path}')\"></div>"));
    let points: usize = polygons(&h).iter().map(|p| p.0.len()).sum();
    assert!(points > 0 && points < 1 << 18, "{points}");
    // A line with points in one place, an empty shape, and numbers that are not finite.
    for shape in ["polygon(0 0)", "polygon(0 0, 0 0, 0 0)", "polygon(0 0, 100% 0, 0 0, 100% 0)", "circle(0px)", "circle(1e30px)", "inset(900px)", "polygon(0 0, 1e38px 1e38px, -1e38px 1e38px)"] {
        let h = page(&format!("<div style='width: 80px; height: 80px; background: red; border: 9px dotted; overflow: hidden; box-shadow: 0 0 5px 3px red, inset 0 0 5px 99px red; border-shape: {shape} {shape}'>x</div>"));
        assert!(polygons(&h).len() > 2, "{shape}");
        page(&format!("<div style='width: 80px; height: 80px; background: red; border: 9px dotted; outline: 1px solid; border-shape: {shape}'>x</div>"));
    }
    for (shape, radius) in [("superellipse(1e30)", "1e30px"), ("superellipse(-1e30)", "0.001px"), ("superellipse(0.0001) scoop", "50%"), ("notch", "1px / 500px")] {
        page(&format!("<div style='width: 80px; height: 80px; background: red; border: 90px dotted red; border-left: 1px dashed blue; overflow: hidden; border-radius: {radius}; corner-shape: {shape}'>x</div>"));
    }
}

/// An image with 40 rows of 40 pixels. Only the first 10 pixels of each row are there.
fn bar() -> ScriptedResponse {
    let row: Vec<u8> = (0..40).flat_map(|x| if x < 10 { [255, 0, 0, 255] } else { [0; 4] }).collect();
    ScriptedResponse::new(200, "image/png", &gloria::canvas::encode_png(&row.repeat(40), 40, 40).unwrap())
}

fn float(image: &str, file: ScriptedResponse, more: &str) -> Harness {
    let mut h = empty();
    let html = format!("<!doctype html>{PLAIN}<body>{more}<div style='float: left; width: 40px; height: 40px; shape-outside: url({image})'></div><b id=t>x</b>");
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&html));
    h.net.respond("GET", image, file);
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

/// The place of the text next to a float tells a script which pixels of an image are transparent. An image of another origin
/// needs the permission of its server.
#[test]
fn the_shape_of_an_image_of_another_origin_needs_cors() {
    let same = float(&format!("{A}/i.png"), bar(), "");
    let x = same.rect("t").x;
    let other = format!("{B}/i.png");
    let open = float(&other, bar().header("access-control-allow-origin", A), "");
    assert_eq!(open.rect("t").x, x);
    let full = x + 30.0;
    assert_eq!(float(&other, bar(), "").rect("t").x, full, "no header");
    assert_eq!(float(&other, bar().header("access-control-allow-origin", "http://c.test"), "").rect("t").x, full, "another origin");
    assert_eq!(float(&other, bar().header("access-control-allow-origin", "null"), "").rect("t").x, full, "null");
    // The page has the same image from a load without CORS: its pixels stay secret.
    for more in [format!("<img src='{other}' width=1 height=1 style='position: absolute'>"), format!("<style>html {{ background: url({other}) }}</style>")] {
        assert_eq!(float(&other, bar(), &more).rect("t").x, full, "{more}");
    }
}

#[test]
fn a_view_box_shows_a_part_of_the_image() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<img id=i src=i.png style='width: 100px; height: 50px; object-view-box: inset(10px 20px 10px 0)'>")));
    h.net.respond("GET", &format!("{A}/i.png"), bar());
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    let i = h.rect("i");
    // The view box is 20 by 20 pixels: each pixel of the image is 5 by 2.5 pixels.
    let image = h.page.display_list().items.iter().find_map(|item| if let DisplayItem::Image { rect, .. } = item { Some(*rect) } else { None }).expect("the image");
    assert_eq!([image.x - i.x, image.y - i.y, image.width, image.height], [0.0, -25.0, 200.0, 100.0]);
}

#[test]
fn a_motion_path_follows_its_containing_block() {
    let mut h = page("<div id=p style='width: 200px; height: 100px'><div id=e style='width: 10px; height: 10px; offset-path: ray(90deg farthest-side) border-box; offset-position: 0 0; offset-distance: 100%; offset-rotate: 0deg; offset-anchor: 0 0'></div></div>");
    let x = |h: &mut Harness| h.page.eval("String(e.getBoundingClientRect().x - p.getBoundingClientRect().x)").unwrap();
    assert_eq!(x(&mut h), "200");
    h.page.eval("p.style.width = '300px'").unwrap();
    assert_eq!(x(&mut h), "300");
    h.page.check_incremental().unwrap();
    h.page.eval("p.style.borderLeft = '20px solid'").unwrap();
    assert_eq!(x(&mut h), "320");
    h.page.check_incremental().unwrap();
}
