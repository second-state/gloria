//! The look of the form controls (`theme.rs`): the thin line of a control without styles of the author, the properties
//! that take it away, the states, and the marks. The colors are from Chrome.

mod common;

use common::{harness, Harness};
use gloria::geom::{Color, Rect};
use gloria::paint::{BorderStyle, DisplayItem};

const LINE: Color = Color::rgb(0x76, 0x76, 0x76);
const ACCENT: Color = Color::rgb(0x00, 0x75, 0xff);

/// The width, the color, and the style of the top border that an element shows, and true for round corners.
fn border(h: &Harness, id: &str) -> Option<(f32, Color, BorderStyle, bool)> {
    let r = h.rect(id);
    h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Border { rect, widths, colors, styles, radii } if same(rect, &r) => Some((widths.top, colors[0], styles[0], !radii.is_zero())),
        _ => None,
    })
}

/// The color of the first rectangle with the box of an element.
fn fill(h: &Harness, id: &str) -> Option<Color> {
    let r = h.rect(id);
    h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, color, .. } if same(rect, &r) => Some(*color),
        _ => None,
    })
}

fn same(a: &Rect, b: &Rect) -> bool {
    (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01 && (a.width - b.width).abs() < 0.01 && (a.height - b.height).abs() < 0.01
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

const THEME: Option<(f32, Color, BorderStyle, bool)> = Some((1.0, LINE, BorderStyle::Solid, true));

#[test]
fn a_control_without_author_styles_has_a_thin_line() {
    let mut h = harness("<input id=t><button id=b>B</button><select id=s><option>A</select><textarea id=a></textarea><input type=color id=c>");
    for id in ["t", "b", "s", "a", "c"] {
        assert_eq!(border(&h, id), THEME, "{id}");
    }
    assert_eq!((fill(&h, "t"), fill(&h, "b")), (Some(Color::WHITE), Some(Color::rgb(0xef, 0xef, 0xef))));
    // The computed style is another one.
    assert_eq!(eval(&mut h, "var s = e => getComputedStyle(document.getElementById(e)); s('t').border + '|' + s('b').border + '|' + s('b').borderRadius"), "2px inset rgb(118, 118, 118)|2px outset rgb(0, 0, 0)|0px");
}

#[test]
fn a_declaration_of_the_author_gives_the_box_its_own_style() {
    let look = |tag: &str, css: &str| {
        let h = harness(&format!("<style>#x {{ {css} }}</style>{tag}"));
        border(&h, "x")
    };
    let input = "<input id=x>";
    for css in ["", "padding: 9px", "width: 50px", "color: red", "outline: 1px solid", "background-repeat: no-repeat", "border: 3px solid; border: revert", "background: red; background: revert", "border-color: revert-layer"] {
        assert_eq!(look(input, css), THEME, "{css}");
    }
    let inset = Some((2.0, LINE, BorderStyle::Inset, false));
    for css in ["background-color: white", "background: none", "box-shadow: 1px 1px", "border-image: none", "border-color: rgb(118, 118, 118)"] {
        assert_eq!(look(input, css), inset, "{css}");
    }
    assert_eq!(look(input, "border-radius: 3px"), Some((2.0, LINE, BorderStyle::Inset, true)));
    assert_eq!(look(input, "border: none"), None);
    assert_eq!(look(input, "appearance: none"), inset);
    assert_eq!(look(input, "border-top: 5px solid red"), Some((5.0, Color::rgb(255, 0, 0), BorderStyle::Solid, false)));
    // A shadow takes the look only from a text field.
    assert_eq!(look("<button id=x>", "box-shadow: 1px 1px"), THEME);
    assert_eq!(look("<select id=x></select>", "box-shadow: 1px 1px"), THEME);
    assert_eq!(look("<textarea id=x></textarea>", "box-shadow: 1px 1px"), Some((1.0, LINE, BorderStyle::Solid, false)));
    // The style attribute and a script are the author too.
    let mut h = harness("<input id=x>");
    eval(&mut h, "document.getElementById('x').style.background = 'red'");
    assert_eq!(border(&h, "x"), inset);
    eval(&mut h, "document.getElementById('x').style.background = ''");
    assert_eq!(border(&h, "x"), THEME);
}

#[test]
fn a_check_box_has_no_border_of_the_author() {
    let mut h = harness("<input type=checkbox id=x style='border:5px solid red;padding:4px'><input type=checkbox id=n style='appearance:none;border:5px solid red'>");
    let r = h.rect("x");
    assert_eq!((r.width, r.height, border(&h, "x")), (13.0, 13.0, THEME));
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('x')).borderTopWidth"), "0px");
    let r = h.rect("n");
    assert_eq!((r.width, r.height), (10.0, 10.0));
}

#[test]
fn the_states_of_a_control_show() {
    let mut h = harness("<button id=b>B</button><br><input type=checkbox id=c checked><br><input id=off disabled>");
    let gray = |v| Color::rgb(v, v, v);
    assert_eq!(border(&h, "off").map(|b| b.1), Some(Color::rgba(118, 118, 118, 77)));
    assert_eq!(fill(&h, "off"), Some(gray(0xf8)));
    let r = h.rect("b");
    let at = (r.x + 5.0, r.y + 5.0);
    h.moved(at.0, at.1);
    h.settle();
    assert_eq!((fill(&h, "b"), border(&h, "b").map(|b| b.1)), (Some(gray(0xe5)), Some(gray(0x4f))));
    h.down(at.0, at.1);
    h.settle();
    assert_eq!((fill(&h, "b"), border(&h, "b").map(|b| b.1)), (Some(gray(0xf5)), Some(gray(0x8d))));
    h.up(at.0, at.1);
    let c = h.rect("c");
    assert_eq!(fill(&h, "c"), Some(ACCENT));
    h.moved(c.x + 5.0, c.y + 5.0);
    h.settle();
    assert_eq!((fill(&h, "b"), fill(&h, "c")), (Some(gray(0xef)), Some(Color::rgb(0x00, 0x5c, 0xc8))));
}

#[test]
fn an_indeterminate_check_box_has_a_bar() {
    let mut h = harness("<input type=checkbox id=c>");
    assert_eq!(fill(&h, "c"), Some(Color::WHITE));
    eval(&mut h, "document.getElementById('c').indeterminate = true");
    assert_eq!(fill(&h, "c"), Some(ACCENT));
    let lines = |h: &Harness| h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Line { .. })).count();
    assert_eq!(lines(&h), 0);
    eval(&mut h, "var c = document.getElementById('c'); c.indeterminate = false; c.checked = true");
    assert_eq!((fill(&h, "c"), lines(&h)), (Some(ACCENT), 2));
}
