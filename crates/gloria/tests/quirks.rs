//! Quirks mode. The pages `quirks-*.html` and `limited-quirks.html` of `crates/gloria-ref/tests/chrome` compare the
//! layout with Chrome. These tests have what such a page cannot show.

mod common;

use common::{harness, Harness, PLAIN};

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn check(h: &mut Harness) {
    h.settle();
    h.page.check_incremental().unwrap();
}

/// The place and the height of an element.
fn at(h: &Harness, id: &str) -> (f32, f32) {
    let r = h.rect(id);
    (r.y, r.height)
}

#[test]
fn the_mode_decides_the_layout() {
    let body = format!("{PLAIN}<body id=b><p id=p>text</p><div id=d style='height:50%'></div>");
    let show = |doctype: &str| {
        let h = harness(&format!("{doctype}{body}"));
        (at(&h, "b").0, at(&h, "p"), at(&h, "d"))
    };
    // The view is 300px high. The top margin of the paragraph goes away, and the percentage has a base.
    assert_eq!(show(""), (0.0, (0.0, 20.0), (40.0, 150.0)));
    assert_eq!(show("<!doctype html>"), (20.0, (20.0, 20.0), (60.0, 0.0)));
    // Limited quirks mode has only the quirk of the line height.
    let limited = "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">";
    assert_eq!(show(limited), (20.0, (20.0, 20.0), (60.0, 0.0)));
    let line = |doctype: &str| at(&harness(&format!("{doctype}{PLAIN}<div id=d style='line-height:50px'><canvas width=20 height=10></canvas></div>")), "d").1;
    assert_eq!((line(""), line(limited)), (10.0, 10.0));
    assert!(line("<!doctype html>") >= 50.0);
}

#[test]
fn a_change_of_a_margin_changes_the_quirk() {
    let mut h = harness(&format!("{PLAIN}<body id=b><p id=p>text</p>"));
    assert_eq!(at(&h, "p").0, 0.0);
    // The script reads the margin of the style sheet.
    assert_eq!(js(&mut h, "getComputedStyle(p).marginTop"), "20px");
    // The same margin from the page stays.
    js(&mut h, "p.style.marginTop = '20px'");
    check(&mut h);
    assert_eq!(at(&h, "p").0, 20.0);
    js(&mut h, "p.style.marginTop = 'revert'");
    check(&mut h);
    assert_eq!(at(&h, "p").0, 0.0);
    // An element can be the first one with content, and then not.
    js(&mut h, "b.insertAdjacentHTML('afterbegin', '<div id=first>x</div>')");
    check(&mut h);
    assert_eq!(at(&h, "p").0, 40.0);
    js(&mut h, "first.textContent = ''");
    check(&mut h);
    assert_eq!(at(&h, "p").0, 0.0);
}

#[test]
fn the_heights_follow_the_view_and_the_styles() {
    let mut h = harness(&format!("{PLAIN}<body id=b><div><div id=d style='height:50%'></div></div>"));
    assert_eq!(at(&h, "d").1, 150.0);
    js(&mut h, "b.style.margin = '10px'");
    check(&mut h);
    assert_eq!((at(&h, "b"), at(&h, "d").1), ((10.0, 280.0), 140.0));
    js(&mut h, "d.parentNode.style.height = '60px'");
    check(&mut h);
    assert_eq!(at(&h, "d").1, 30.0);
    js(&mut h, "d.parentNode.style.height = ''; b.style.position = 'absolute'");
    check(&mut h);
    assert_eq!(at(&h, "d").1, 0.0);
}

#[test]
fn a_table_has_the_color_of_the_body() {
    let mut h = harness(&format!("{PLAIN}<body id=b text=blue><div id=d style='color:red;font-size:30px'><table id=t><td id=c>x</table></div>"));
    let color = |h: &mut Harness| js(h, "getComputedStyle(c).color + ' ' + getComputedStyle(c).fontSize");
    assert_eq!(color(&mut h), "rgb(0, 0, 255) 16px");
    js(&mut h, "b.style.color = 'green'");
    assert_eq!(color(&mut h), "rgb(0, 128, 0) 16px");
    check(&mut h);
    js(&mut h, "d.style.color = 'lime'");
    assert_eq!(color(&mut h), "rgb(0, 128, 0) 16px");
    js(&mut h, "t.style.color = 'inherit'");
    assert_eq!(color(&mut h), "rgb(0, 255, 0) 16px");
    check(&mut h);
    // The value of the engine is not a value for a page.
    js(&mut h, "d.style.color = '-internal-body-color'");
    assert_eq!(js(&mut h, "d.style.color"), "lime");
}

#[test]
fn hover_alone_matches_only_a_link() {
    let page = |doctype: &str, rule: &str| {
        let mut h = harness(&format!("{doctype}{PLAIN}<style>{rule}{{color:lime}}</style><div id=d>text</div><a id=a href=x>link</a>"));
        let mut lime = |id: &str| {
            let r = h.rect(id);
            h.moved(r.x + 5.0, r.y + 5.0);
            h.settle();
            js(&mut h, &format!("getComputedStyle({id}).color")) == "rgb(0, 255, 0)"
        };
        (lime("d"), lime("a"))
    };
    assert_eq!(page("", ":hover"), (false, true));
    assert_eq!(page("", "div:hover"), (true, false));
    assert_eq!(page("", "#d:hover"), (true, false));
    assert_eq!(page("", ":is(:hover)"), (true, true));
    assert_eq!(page("<!doctype html>", ":hover"), (true, true));
}

#[test]
fn a_hidden_form_takes_no_space() {
    let h = harness(&format!("{PLAIN}<form><input type=hidden></form><div id=d>text</div>"));
    assert_eq!(at(&h, "d").0, 0.0);
    let h = harness(&format!("{PLAIN}<form id=f>text</form><div id=d>text</div>"));
    assert_eq!((at(&h, "f"), at(&h, "d").0), ((0.0, 20.0), 40.0));
}

#[test]
fn another_writing_mode_and_a_column_do_not_fail() {
    for style in ["writing-mode:vertical-rl", "columns:2", "display:flex", "display:grid", "display:inline", "display:contents", "position:fixed", "float:left", "display:table-cell", "contain:strict", "container-type:size", "overflow:hidden"] {
        for element in ["html", "body"] {
            let mut h = harness(&format!("{PLAIN}<style>{element}{{{style}}}</style><p id=p>text</p><div style='height:50%'><table height='50%'><td><p>a</table></div><ul><li><div>x</div></ul>"));
            check(&mut h);
            js(&mut h, "p.remove(); document.body.append(document.createElement('form'))");
            check(&mut h);
        }
    }
}
