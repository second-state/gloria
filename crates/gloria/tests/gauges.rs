//! `progress` and `meter`: the size of the box, the bar that the page paints, and the properties `accent-color` and
//! `appearance` (HTML Standard, sections 4.10.13, 4.10.14, 15.5.14, and 15.5.15; CSS UI 4).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::paint::DisplayItem;

const ACCENT: Color = Color::rgb(0x00, 0x75, 0xff);
const GOOD: Color = Color::rgb(0x10, 0x7c, 0x10);
const FAIR: Color = Color::rgb(0xff, 0xb9, 0x00);
const POOR: Color = Color::rgb(0xd8, 0x3b, 0x01);
const RED: Color = Color::rgb(0xff, 0, 0);

/// The `Rect` items in the box of an element: the rectangle relative to the box, the color, and true for round corners.
fn bars(h: &Harness, id: &str) -> Vec<(Rect, Color, bool)> {
    let r = h.rect(id);
    let inside = |i: &Rect| i.x >= r.x - 0.01 && i.right() <= r.right() + 0.01 && i.y >= r.y - 0.01 && i.bottom() <= r.bottom() + 0.01;
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Rect { rect, color, radii } if inside(rect) => Some((Rect::new(rect.x - r.x, rect.y - r.y, rect.width, rect.height), *color, !radii.is_zero())),
            _ => None,
        })
        .collect()
}

/// The value part of the bar: the last rectangle.
fn part(h: &Harness, id: &str) -> (Rect, Color) {
    let all = bars(h, id);
    let last = all.last().expect("the box has a bar");
    (last.0, last.1)
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

#[test]
fn the_boxes_have_their_default_sizes() {
    let h = harness(&format!(
        "{PLAIN}<progress id=p></progress><meter id=m></meter><div style='font-size:10px'><progress id=small></progress></div>
        <progress id=wide style='width:50%;height:6px;border:1px solid'></progress><progress id=text>a long text that the engine does not show</progress>"
    ));
    let size = |id: &str| (h.rect(id).width, h.rect(id).height);
    assert_eq!((size("p"), size("m"), size("small")), ((200.0, 20.0), (100.0, 20.0), (100.0, 10.0)));
    assert_eq!(size("wide").1, 6.0);
    assert_eq!(size("text"), (200.0, 20.0));
}

#[test]
fn the_bar_shows_the_value() {
    let mut h = harness(&format!("{PLAIN}<progress id=p value=3 max=10></progress><br><progress id=r dir=rtl value=.25></progress>"));
    let all = bars(&h, "p");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].0.width, 200.0);
    assert_eq!((all[1].0.x, all[1].0.width.round(), all[1].1), (0.0, 60.0, ACCENT));
    // The bar of a box from right to left starts at the right.
    let (rect, _) = part(&h, "r");
    assert_eq!((rect.x, rect.width), (150.0, 50.0));
    for (code, width) in [
        ("p.value = 7", 140.0),
        ("p.setAttribute('value', '50')", 200.0),
        ("p.max = 100", 100.0),
        // A maximum that is not more than zero is 1.
        ("p.setAttribute('max', '-4'); p.value = 0.5", 100.0),
    ] {
        eval(&mut h, &format!("var p = document.getElementById('p'); {code}"));
        assert_eq!(part(&h, "p").0.width, width, "{code}");
    }
    // A value that is not a number, and a value below zero, are zero: the track has no part.
    for value in ["x", "-1"] {
        eval(&mut h, &format!("p.setAttribute('value', '{value}')"));
        assert_eq!(bars(&h, "p").len(), 1, "{value}");
    }
}

#[test]
fn a_progress_without_a_value_looks_different() {
    let mut h = harness(&format!("{PLAIN}<progress id=p style='display:block;margin:30px'></progress>"));
    // The part is in the middle of the bar. It does not move.
    assert_eq!(bars(&h, "p").len(), 2);
    let middle = |h: &Harness| {
        let (rect, color, round) = bars(h, "p")[1];
        (rect.x.round(), rect.y, rect.width.round(), rect.height, color, round)
    };
    assert_eq!(middle(&h), (80.0, 5.0, 40.0, 10.0, ACCENT, true));
    eval(&mut h, "document.getElementById('p').value = 0.5");
    assert_eq!(part(&h, "p"), (Rect::new(0.0, 5.0, 100.0, 10.0), ACCENT));
    eval(&mut h, "document.getElementById('p').removeAttribute('value')");
    assert_eq!(middle(&h), (80.0, 5.0, 40.0, 10.0, ACCENT, true));
}

#[test]
fn the_region_of_a_meter_gives_the_color() {
    // The optimum is in the middle, in the low region, or in the high region.
    for (attrs, width, color) in [
        ("value=.5", 50.0, GOOD),
        ("min=10 max=20 value=15", 50.0, GOOD),
        ("max=100 low=30 high=70 value=20", 20.0, FAIR),
        ("max=100 low=30 high=70 value=50", 50.0, GOOD),
        ("max=100 low=30 high=70 value=80", 80.0, FAIR),
        ("max=100 low=30 high=70 optimum=10 value=30", 30.0, GOOD),
        ("max=100 low=30 high=70 optimum=10 value=70", 70.0, FAIR),
        ("max=100 low=30 high=70 optimum=10 value=71", 71.0, POOR),
        ("max=100 low=30 high=70 optimum=90 value=70", 70.0, GOOD),
        ("max=100 low=30 high=70 optimum=90 value=30", 30.0, FAIR),
        ("max=100 low=30 high=70 optimum=90 value=29", 29.0, POOR),
        // A maximum below the minimum is the minimum, and a value is in the range.
        ("max=10 value=400", 100.0, GOOD),
    ] {
        let h = harness(&format!("{PLAIN}<meter id=m {attrs}></meter>"));
        let (rect, found) = part(&h, "m");
        assert_eq!((rect.width.round(), found), (width, color), "{attrs}");
    }
    let h = harness(&format!("{PLAIN}<meter id=m min=5 max=1 value=5></meter>"));
    assert_eq!(bars(&h, "m").len(), 1);
}

#[test]
fn a_vertical_bar_grows_along_the_line() {
    let h = harness(&format!("{PLAIN}<div style='writing-mode:vertical-rl'><progress id=p value=.25></progress></div>"));
    let r = h.rect("p");
    assert_eq!((r.width, r.height), (20.0, 200.0));
    let (rect, _) = part(&h, "p");
    assert_eq!((rect.y, rect.height), (0.0, 50.0));
}

#[test]
fn accent_color_gives_the_color_of_the_controls() {
    let mut h = harness(&format!(
        "{PLAIN}<div id=d style='accent-color:red'><progress id=p value=.5></progress><input type=range id=r><input type=checkbox id=c checked>
        <input type=checkbox id=off disabled checked><meter id=m value=.5></meter></div>"
    ));
    assert_eq!(part(&h, "p").1, RED);
    assert_eq!(part(&h, "r").1, RED);
    assert!(bars(&h, "c").iter().any(|b| b.1 == RED));
    assert!(bars(&h, "off").iter().all(|b| b.1 != RED));
    // The colors of a meter have a meaning.
    assert_eq!(part(&h, "m").1, GOOD);
    eval(&mut h, "document.getElementById('d').style.accentColor = 'auto'");
    assert_eq!((part(&h, "p").1, part(&h, "r").1), (ACCENT, ACCENT));
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('p')).accentColor"), "auto");
    eval(&mut h, "document.getElementById('d').style.cssText = 'color:red;accent-color:currentcolor'");
    assert_eq!(part(&h, "p").1, RED);
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('p')).accentColor"), "rgb(255, 0, 0)");
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn a_light_accent_color_has_a_dark_mark() {
    let mark = |color: &str| {
        let h = harness(&format!("{PLAIN}<input type=checkbox checked style='accent-color:{color}'>"));
        h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Line { color, .. } = i { Some(*color) } else { None })
    };
    assert_eq!((mark("auto"), mark("navy"), mark("yellow")), (Some(Color::WHITE), Some(Color::WHITE), Some(Color::rgb(0x3b, 0x3b, 0x3b))));
}

#[test]
fn appearance_none_gives_a_flat_bar() {
    let mut h = harness(&format!(
        "{PLAIN}<progress id=p value=.5></progress><progress id=flat value=.5 style='appearance:none'></progress>
        <progress id=styled value=.5 style='-webkit-appearance:none;background:red;border:2px solid;accent-color:blue'></progress>"
    ));
    assert!(bars(&h, "p")[0].2);
    let flat = bars(&h, "flat");
    assert_eq!((flat.len(), flat.iter().any(|b| b.2)), (2, false));
    // The flat bar fills the content box, and the background of the author is the track.
    assert_eq!(flat[1].0, Rect::new(0.0, 0.0, 100.0, 20.0));
    let styled = bars(&h, "styled");
    assert_eq!(styled.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(Rect::new(0.0, 0.0, 200.0, 20.0), RED), (Rect::new(2.0, 2.0, 98.0, 16.0), Color::rgb(0, 0, 255))]);
    let code = "[getComputedStyle(document.getElementById('p')).appearance, getComputedStyle(document.getElementById('flat')).appearance,
        getComputedStyle(document.body).appearance].join()";
    assert_eq!(eval(&mut h, code), "auto,none,none");
}

#[test]
fn appearance_none_removes_the_marks_of_the_other_controls() {
    let count = |html: &str| {
        let h = harness(&format!("{PLAIN}{html}"));
        h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Line { .. })).count()
    };
    for html in ["<select STYLE><option>a</select>", "<input type=checkbox checked STYLE>"] {
        assert_eq!((count(&html.replace("STYLE", "")), count(&html.replace("STYLE", "style='appearance:none'"))), (2, 0), "{html}");
    }
    // The slider keeps its thumb, and the author gives the track.
    let h = harness(&format!("{PLAIN}<input type=range id=r style='appearance:none'>"));
    let grey = Color::rgb(0xef, 0xef, 0xef);
    assert!(bars(&h, "r").iter().all(|b| b.1 != grey));
    assert_eq!((part(&h, "r").0.width, part(&h, "r").1), (15.0, ACCENT));
    // The accent color of a checked box is a part of the look of the control.
    let h = harness(&format!("{PLAIN}<input type=checkbox id=c checked style='appearance:none'><input type=checkbox id=d checked style='appearance:none;width:20px;height:20px;background:red'>"));
    assert!(bars(&h, "c").iter().all(|b| b.1 != ACCENT));
    assert!(bars(&h, "d").iter().any(|b| b.1 == RED));
}

#[test]
fn the_engine_supports_the_values_that_it_shows() {
    let mut h = harness(PLAIN);
    let code = "[['appearance','none'],['-webkit-appearance','none'],['-moz-appearance','textfield'],['appearance','auto'],['appearance','blue'],['accent-color','red'],
        ['accent-color','auto'],['accent-color','none']].map((p) => +CSS.supports(p[0], p[1])).join('')";
    assert_eq!(eval(&mut h, code), "11010110");
}
