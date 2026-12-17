//! The symbols of list markers have the sizes and the places of Chrome. The rectangles come from pictures of Chrome with
//! a font whose ascent is 0.8 of its size, as in `FixedText`.

mod common;

use common::harness;
use gloria::geom::Rect;
use gloria::paint::DisplayItem;

/// The rectangles of the symbols: x, y, width, height. The triangles have the rectangle around their points.
fn symbols(css: &str, list: &str) -> Vec<[f32; 4]> {
    let h = harness(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} ul {{ position: absolute; margin: 0; left: 0; top: 0; font: 50px/80px a; padding: 0 0 0 100px;
         width: 150px; {css} }} li::marker {{ color: #ff0000 }}</style><ul>{list}</ul>"
    ));
    let red = |c: &gloria::geom::Color| (c.r, c.g, c.b) == (255, 0, 0);
    let round = |r: &Rect| [r.x, r.y, r.width, r.height].map(|v: f32| (v * 10.0).round() / 10.0);
    let items = &h.page.display_list().items;
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match (item, i.checked_sub(1).map(|i| &items[i])) {
            (DisplayItem::Rect { color, .. }, Some(DisplayItem::PushClipPolygon { points, .. })) if red(color) => {
                let range = |f: fn(&gloria::geom::Point) -> f32| points.iter().map(f).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
                let ((x0, x1), (y0, y1)) = (range(|p| p.x), range(|p| p.y));
                Some(round(&Rect::new(x0, y0, x1 - x0, y1 - y0)))
            }
            (DisplayItem::Rect { rect, color, .. }, _) if red(color) => Some(round(rect)),
            (DisplayItem::Border { rect, colors, .. }, _) if red(&colors[0]) => Some(round(rect)),
            _ => None,
        })
        .collect()
}

const FOUR: &str = "<li style='list-style-type: disclosure-closed'>A<li style='list-style-type: disclosure-open'>A
    <li style='list-style-type: square'>A<li style='list-style-type: circle'>A";

#[test]
fn a_symbol_outside_of_the_list_item() {
    assert_eq!(symbols("", FOUR), [[59.0, 22.0, 28.4, 33.0], [59.0, 104.3, 33.0, 28.4], [67.0, 196.0, 13.0, 13.0], [67.0, 276.0, 13.0, 13.0]]);
    assert_eq!(symbols("direction: rtl; padding: 0 100px 0 0", FOUR)[0], [162.6, 22.0, 28.4, 33.0]);
    assert_eq!(symbols("direction: rtl; padding: 0 100px 0 0", FOUR)[2], [170.0, 196.0, 13.0, 13.0]);
}

#[test]
fn a_symbol_in_the_line() {
    let inside = "list-style-position: inside; padding: 0";
    assert_eq!(symbols(inside, FOUR), [[0.0, 22.0, 28.4, 33.0], [0.0, 104.3, 33.0, 28.4], [0.0, 196.0, 13.0, 13.0], [0.0, 276.0, 13.0, 13.0]]);
}

#[test]
fn a_symbol_in_vertical_text() {
    let list = "<li>A<li style='list-style-type: disclosure-closed'>A";
    let place = "width: 160px; height: 100px; padding: 80px 0 0; left: 0; writing-mode:";
    assert_eq!(symbols(&format!("{place} vertical-rl"), list), [[111.0, 47.0, 13.0, 13.0], [25.0, 39.0, 33.0, 28.4]]);
    assert_eq!(symbols(&format!("{place} vertical-lr"), list), [[31.0, 47.0, 13.0, 13.0], [105.0, 39.0, 33.0, 28.4]]);
    assert_eq!(symbols(&format!("{place} sideways-rl"), list)[0], [111.0, 47.0, 13.0, 13.0]);
}
