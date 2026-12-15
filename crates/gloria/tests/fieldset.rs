//! The paint of a `fieldset` with a rendered `legend` (HTML Standard, section 15.3.13): the border box starts in the
//! middle of the legend, and the border has a gap behind the legend. The layout is in `tests/pages/fieldset-legend.html`.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Edges, Point, Rect};
use gloria::paint::DisplayItem;

const STYLE: &str = "<style>fieldset{margin:0;width:200px;padding:5px 8px;border:2px solid red;background:blue} legend{width:50px;height:20px;padding:0} p{margin:0;height:30px}</style>";

/// The border items, each with the points of the polygon that clips it.
fn borders(h: &Harness) -> Vec<(Rect, Edges, Option<Vec<Point>>)> {
    let items = &h.page.display_list().items;
    (0..items.len())
        .filter_map(|i| match &items[i] {
            DisplayItem::Border { rect, widths, .. } => {
                let clip = match i.checked_sub(1).map(|i| &items[i]) {
                    Some(DisplayItem::PushClipPolygon { points, even_odd: true }) => Some(points.clone()),
                    _ => None,
                };
                Some((*rect, *widths, clip))
            }
            _ => None,
        })
        .collect()
}

/// True if the clip keeps the point (the even-odd rule).
fn keeps(points: &[Point], x: f32, y: f32) -> bool {
    let mut inside = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

#[test]
fn the_border_has_a_gap_behind_the_legend() {
    let h = harness(&format!("{PLAIN}{STYLE}<fieldset id=f><legend id=l>a</legend><p id=p></p></fieldset>"));
    let (f, l, p) = (h.rect("f"), h.rect("l"), h.rect("p"));
    assert_eq!((f.width, f.height, l.x - f.x, l.y - f.y, p.y - f.y), (220.0, 62.0, 10.0, 0.0, 25.0));
    let all = borders(&h);
    assert_eq!(all.len(), 1);
    let (rect, widths, clip) = all[0].clone();
    // The middle of the border is at the middle of the legend: the border box starts 9 pixels lower.
    assert_eq!(rect, Rect::new(f.x, f.y + 9.0, 220.0, 53.0));
    assert_eq!(widths, Edges::new(2.0, 2.0, 2.0, 2.0));
    let clip = clip.expect("the border has a clip");
    for (x, y, kept) in [(5.0, 10.0, true), (12.0, 10.0, false), (58.0, 10.0, false), (62.0, 10.0, true), (219.0, 30.0, true), (30.0, 61.0, true)] {
        assert_eq!(keeps(&clip, f.x + x, f.y + y), kept, "{x} {y}");
    }
    // The background starts at the same place, and it has no gap.
    let blue = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, color, .. } if color.b == 255 => Some(*rect),
        _ => None,
    });
    assert_eq!(blue, Some(rect));
}

#[test]
fn the_gap_is_at_the_block_start_side() {
    let h = harness(&format!("{PLAIN}{STYLE}<div style='writing-mode:vertical-rl'><fieldset id=f style='width:auto;height:100px'><legend id=l style='width:20px;height:40px'>a</legend><p></p></fieldset></div>"));
    let (f, l) = (h.rect("f"), h.rect("l"));
    assert_eq!((l.right(), l.y - f.y), (f.right(), 7.0));
    let (rect, _, clip) = borders(&h)[0].clone();
    assert_eq!((rect.x, rect.width), (f.x, f.width - 9.0));
    let clip = clip.expect("the border has a clip");
    assert!(!keeps(&clip, f.right() - 10.0, f.y + 20.0));
    assert!(keeps(&clip, f.right() - 10.0, f.y + 60.0));
    assert!(keeps(&clip, f.x + 1.0, f.y + 20.0));
}

#[test]
fn a_relative_legend_moves_and_the_gap_stays() {
    let h = harness(&format!("{PLAIN}{STYLE}<fieldset id=f><legend id=l style='position:relative;left:30px'>a</legend><p></p></fieldset>"));
    let f = h.rect("f");
    assert_eq!(h.rect("l").x - f.x, 40.0);
    let clip = borders(&h)[0].2.clone().expect("the border has a clip");
    assert_eq!((keeps(&clip, f.x + 12.0, f.y + 10.0), keeps(&clip, f.x + 70.0, f.y + 10.0)), (false, true));
}

#[test]
fn a_fieldset_that_clips_its_content_shows_its_legend() {
    let mut h = harness(&format!("{PLAIN}{STYLE}<fieldset id=f style='overflow:hidden;height:30px'><legend id=l>legend</legend><p id=p>content</p></fieldset>"));
    let items = &h.page.display_list().items;
    let text = |t: &str| items.iter().position(|i| matches!(i, DisplayItem::Text { text, .. } if text == t)).expect("the text");
    let depth = |at: usize| {
        items[..at].iter().fold(0, |d, i| match i {
            DisplayItem::PushClip { .. } | DisplayItem::PushClipPolygon { .. } => d + 1,
            DisplayItem::PopClip => d - 1,
            _ => d,
        })
    };
    assert_eq!((depth(text("legend")), depth(text("content"))), (0, 1));
    let hit = |h: &mut Harness, id: &str| {
        let r = h.rect(id);
        h.page.eval(&format!("document.elementFromPoint({}, {}).id", r.x + 2.0, r.y + 2.0)).unwrap()
    };
    assert_eq!((hit(&mut h, "l"), hit(&mut h, "p")), ("l".to_string(), "p".to_string()));
}

#[test]
fn a_change_of_the_paint_patches_the_boxes() {
    let mut h = harness(&format!("{PLAIN}{STYLE}<fieldset id=f style='display:flex'><legend id=l>a</legend><p id=p></p></fieldset>"));
    for code in ["f.style.color = 'green'", "l.style.color = 'red'", "f.style.borderColor = 'green'", "f.style.display = 'grid'", "l.remove()"] {
        h.page.eval(&format!("var f = document.getElementById('f'), l = document.getElementById('l') || l; {code}")).unwrap();
        h.settle();
        h.page.check_incremental().unwrap_or_else(|e| panic!("{code}: {e}"));
    }
    assert_eq!(borders(&h)[0].2, None);
}
