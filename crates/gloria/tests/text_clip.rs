//! `background-clip: text` and `-webkit-text-fill-color`. The clip is a `PushClipPolygon` item with the outlines of
//! the glyphs (`TextHost::outline`). `FixedText` gives each character a box as its outline.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Point, Rect};
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, ManualClock, ScriptedNetwork, TestEntropy, TextHost};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::DisplayItem;

const RED: Color = Color::rgb(255, 0, 0);

fn load(html: &str) -> Harness {
    harness(&format!("{PLAIN}{html}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The polygons of the list, each with the item after it.
fn clips(items: &[DisplayItem]) -> Vec<(Vec<Point>, DisplayItem)> {
    items
        .windows(2)
        .filter_map(|w| match &w[0] {
            DisplayItem::PushClipPolygon { points, even_odd: false } => Some((points.clone(), w[1].clone())),
            _ => None,
        })
        .collect()
}

/// The box around the points.
fn bounds(points: &[Point]) -> Rect {
    let fold = |f: fn(f32, f32) -> f32, v: fn(&Point) -> f32| points.iter().map(v).reduce(f).expect("a point");
    let (x, y) = (fold(f32::min, |p| p.x), fold(f32::min, |p| p.y));
    Rect::new(x, y, fold(f32::max, |p| p.x) - x, fold(f32::max, |p| p.y) - y)
}

/// True if the point is in the polygon with the rule `nonzero`.
fn inside(points: &[Point], x: f32, y: f32) -> bool {
    let mut winding = 0;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a.y <= y) != (b.y <= y) && a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x) > x {
            winding += if b.y > a.y { 1 } else { -1 };
        }
    }
    winding != 0
}

fn texts(items: &[DisplayItem]) -> Vec<(String, Color)> {
    items.iter().filter_map(|i| if let DisplayItem::Text { text, color, .. } = i { Some((text.clone(), *color)) } else { None }).collect()
}

#[test]
fn a_background_shows_only_in_the_glyphs() {
    let h = load("<p id=p style='background:linear-gradient(red,blue);-webkit-background-clip:text;color:transparent'>ab <b>c</b></p>");
    let all = clips(&h.page.display_list().items);
    assert_eq!(all.len(), 1);
    let (points, item) = &all[0];
    let r = h.rect("p");
    assert!(matches!(item, DisplayItem::Gradient { rect, .. } if *rect == r));
    // The characters are 10 pixels wide, and the outline is 16 pixels high.
    let b = bounds(points);
    assert_eq!((b.x, b.width, b.height), (r.x, 40.0, 16.0));
    let y = b.y + 4.0;
    assert_eq!([5.0, 15.0, 25.0, 35.0, 45.0].map(|x| inside(points, r.x + x, y)), [true, true, false, true, false]);
    let pops = h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::PopClip)).count();
    assert_eq!(pops, 1);
}

#[test]
fn the_color_and_each_layer_have_their_own_clip() {
    let h = load("<p id=p style='background-color:red;background-image:linear-gradient(lime,lime),linear-gradient(blue,blue);background-clip:padding-box,text'>a</p>");
    let items = &h.page.display_list().items;
    let all = clips(items);
    // The color has the clip of the last layer.
    assert_eq!(all.len(), 2);
    assert!(matches!(all[0].1, DisplayItem::Rect { color: RED, .. }));
    assert!(matches!(all[1].1, DisplayItem::Gradient { .. }));
    assert!(items.iter().any(|i| matches!(i, DisplayItem::Gradient { gradient, .. } if gradient.stops[0].1 == Color::rgb(0, 255, 0))));
}

#[test]
fn the_text_of_floats_and_not_of_absolute_boxes() {
    let h = load("<div style='background:red;background-clip:text'>a<i style='float:right'>bb</i><u style='position:absolute;top:50px'>c</u><s style='visibility:hidden;text-decoration:none'>ddd</s></div>");
    let (points, _) = &clips(&h.page.display_list().items)[0];
    let b = bounds(points);
    assert_eq!((b.x, b.right()), (0.0, 400.0));
    assert!(b.bottom() < 20.0);
    assert!(!inside(points, 15.0, b.y + 4.0));
    assert!(inside(points, 392.0, b.y + 4.0));
}

#[test]
fn an_underline_is_a_part_of_the_text() {
    let h = load("<p id=p style='background:red;background-clip:text;text-decoration:underline'>a b</p>");
    let (points, _) = &clips(&h.page.display_list().items)[0];
    let line = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Line { from, .. } = i { Some(from.y) } else { None }).expect("the line");
    // Between the two words there is only the line.
    assert!(inside(points, 15.0, line) && !inside(points, 15.0, line - 4.0));
}

#[test]
fn an_inline_box_on_two_lines() {
    let h = load("<div style='width:60px'><span style='background:linear-gradient(red,blue);background-clip:text'>aaaa bbbb</span></div>");
    let all = clips(&h.page.display_list().items);
    assert_eq!(all.len(), 2);
    assert!(bounds(&all[0].0).y < bounds(&all[1].0).y);
}

#[test]
fn a_fieldset_with_a_legend() {
    let h = load("<fieldset style='background:red;background-clip:text'><legend>a</legend>bc</fieldset>");
    let (points, _) = &clips(&h.page.display_list().items)[0];
    let b = bounds(points);
    assert!(b.width >= 20.0 && b.height > 30.0, "{b:?}");
}

#[test]
fn vertical_text() {
    for (mode, upright) in [("vertical-rl", "mixed"), ("vertical-rl", "upright"), ("sideways-lr", "mixed")] {
        let h = load(&format!("<p id=p style='background:red;background-clip:text;writing-mode:{mode};text-orientation:{upright}'>abc</p>"));
        let (points, _) = &clips(&h.page.display_list().items)[0];
        let (b, r) = (bounds(points), h.rect("p"));
        assert!(b.height > b.width, "{mode} {upright}: {b:?}");
        assert!(b.x >= r.x && b.right() <= r.right() && b.y >= r.y - 0.01, "{mode} {upright}: {b:?} in {r:?}");
    }
}

/// A Text interface without `outline`: the default of the trait.
struct NoOutlines(FixedText);

impl TextHost for NoOutlines {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.0.measure(font, size, text)
    }
}

#[test]
fn a_host_without_outlines_gets_text_of_one_color() {
    let colors = |style: &str| {
        let hosts = Hosts { text: Box::new(NoOutlines(FixedText::new())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
        let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        page.load_html(&format!("{PLAIN}<p style='color:transparent;{style};background-clip:text'>ab</p>"), "http://portal.test/");
        page.pump();
        let items = &page.display_list().items;
        assert!(!items.iter().any(|i| matches!(i, DisplayItem::PushClipPolygon { .. } | DisplayItem::Gradient { .. } | DisplayItem::Rect { .. })));
        texts(items).into_iter().map(|t| t.1).filter(|c| !c.is_transparent()).collect::<Vec<_>>()
    };
    assert_eq!(colors("background:red"), [RED]);
    assert_eq!(colors("background:linear-gradient(red,red)"), [RED]);
    assert_eq!(colors("background:linear-gradient(black,white)"), [Color::rgb(128, 128, 128)]);
}

#[test]
fn the_work_for_text_clips_has_a_limit() {
    // Each of the nested elements has the text of all elements below it.
    let html = format!("{}{}", "<div class=x>a".repeat(1000), "</div>".repeat(1000));
    let h = load(&format!("<style>.x{{background:red;background-clip:text}}</style>{html}"));
    let points: usize = h.page.display_list().items.iter().map(|i| if let DisplayItem::PushClipPolygon { points, .. } = i { points.len() } else { 0 }).sum();
    assert!(points > 0 && points < 3_000_000, "{points}");
}

#[test]
fn the_fill_color_is_the_color_of_the_glyphs() {
    let mut h = load("<div style='-webkit-text-fill-color:red;color:blue;text-decoration:underline'>a<b style='color:lime'>b</b></div><input style='-webkit-text-fill-color:red;color:blue' value=c><input style='-webkit-text-fill-color:red' placeholder=d>");
    let items = &h.page.display_list().items;
    assert_eq!(texts(items), ["a", "b", "c", "d"].map(|t| (t.to_string(), RED)));
    assert!(items.iter().any(|i| matches!(i, DisplayItem::Line { color, .. } if *color == Color::rgb(0, 0, 255))));
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('b')).webkitTextFillColor + getComputedStyle(document.body).getPropertyValue('-webkit-text-fill-color')"), "rgb(255, 0, 0)rgb(0, 0, 0)");
    // The change of the color needs no layout.
    let before = gloria::work::boxes();
    eval(&mut h, "document.querySelector('div').style.webkitTextFillColor = 'lime'");
    assert_eq!(gloria::work::boxes(), before);
    assert_eq!(texts(&h.page.display_list().items)[0].1, Color::rgb(0, 255, 0));
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_syntax() {
    let mut h = load("<div id=b></div>");
    let code = r#"[['background-clip', 'text'], ['-webkit-background-clip', 'text'], ['background-clip', 'text, border-box'], ['background', 'red text'], ['background', 'linear-gradient(red, blue) padding-box text'],
        ['-webkit-text-fill-color', 'transparent'], ['-webkit-text-fill-color', 'currentcolor'],
        ['background-origin', 'text'], ['text-fill-color', 'red'], ['background-clip', 'border-area']].map((p) => +CSS.supports(p[0], p[1])).join('')"#;
    assert_eq!(eval(&mut h, code), "1111111000");
}
