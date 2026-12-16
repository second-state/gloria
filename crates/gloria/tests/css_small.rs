//! Properties and selectors that the survey of CSS found (`crates/gloria-ref/tests/css_survey.rs`), where a text is not
//! sufficient: the paint, the selection, and the state of the user.

mod common;

use common::{harness, Harness};

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn text_security_hides_the_characters() {
    let html = "<style>body { margin: 0; font-size: 20px } ::selection { color: red }</style><div id=a style='-webkit-text-security: disc'>aé日b</div>";
    let mut h = harness(html);
    assert_eq!(h.texts().join("|"), "\u{2022}\u{2022}\u{2022}\u{2022}");
    // The selection and the text of the page have the characters of the node.
    for (start, end) in [(0, 1), (1, 2), (2, 4), (0, 4)] {
        js(&mut h, &format!("getSelection().setBaseAndExtent(a.firstChild, {start}, a.firstChild, {end})"));
        h.settle();
        assert!(h.texts().iter().all(|t| t.chars().all(|c| c == '\u{2022}')), "{start} {end}: {:?}", h.texts());
        assert_eq!(js(&mut h, "String(getSelection())"), js(&mut h, &format!("a.textContent.slice({start}, {end})")));
    }
    h.down(1.0, 10.0);
    h.moved(35.0, 10.0);
    h.up(35.0, 10.0);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_user_validity_follows_the_user() {
    let mut h = harness("<form id=f onsubmit='return false'><input id=i type=email required><input id=ok value=x required></form>");
    let state = "['i', 'ok'].map((n) => document.getElementById(n)).map((e) => e.matches(':user-invalid') + ' ' + e.matches(':user-valid')).join()";
    // An input that the user did not change has no answer, and neither has a change by a script.
    assert_eq!(js(&mut h, state), "false false,false false");
    assert_eq!(js(&mut h, &format!("i.value = 'x'; i.value = ''; {state}")), "false false,false false");
    // A submission asks each control.
    js(&mut h, "f.requestSubmit()");
    h.settle();
    assert_eq!(js(&mut h, state), "true false,false true");
    js(&mut h, "f.reset()");
    h.settle();
    assert_eq!(js(&mut h, state), "false false,false false");
    // A change by the user counts when the control loses the focus.
    h.click_id("i");
    h.text("a");
    h.click_id("ok");
    assert_eq!(js(&mut h, state), "true false,false false");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_geometry_of_svg_has_a_transition_from_its_attribute() {
    let mut h = harness("<style>circle { transition: r 1s linear } .big { r: 30px }</style><svg width=100 height=100><circle id=c r=10 cx=50 cy=50></svg>");
    js(&mut h, "var c = document.getElementById('c'); c.getBoundingClientRect(); c.classList.add('big')");
    h.settle();
    h.clock.advance(500.0);
    h.settle();
    assert_eq!(js(&mut h, "getComputedStyle(c).r + ' ' + c.getBoundingClientRect().width"), "20px 40");
    h.clock.advance(600.0);
    h.settle();
    assert_eq!(js(&mut h, "getComputedStyle(c).r"), "30px");
}

#[test]
fn a_motion_path_places_the_box() {
    let mut h = harness("<style>body { margin: 0 } div { width: 20px; height: 10px; offset-path: path('M 100 50 H 300') }</style><div id=a></div><div id=b style='offset-distance: 50%; offset-rotate: 0deg'></div>");
    let rect = |h: &mut Harness, id: &str| js(h, &format!("(() => {{ const r = {id}.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join() }})()"));
    // The anchor is the center of the box, and the path starts at the corner of the box.
    assert_eq!(rect(&mut h, "a"), "90,45,20,10");
    assert_eq!(rect(&mut h, "b"), "190,55,20,10");
    assert_eq!(js(&mut h, "document.elementFromPoint(200, 60).id"), "b");
    // A path is a transform: the box contains its fixed boxes.
    js(&mut h, "b.innerHTML = '<p id=p style=\"position: fixed; left: 0; top: 0; margin: 0; width: 5px; height: 5px\"></p>'");
    assert_eq!(rect(&mut h, "p"), "190,55,5,5");
    h.page.check_incremental().unwrap();
}

#[test]
fn an_item_of_an_old_flexible_box_has_the_width_of_the_box() {
    let mut h = harness("<style>body { margin: 0; font-size: 20px; line-height: 30px } p { margin: 0 } div { display: -webkit-box; width: 100px }</style><div id=a><p>aaa bbb ccc ddd</p><p>aaa</p></div>");
    // Chrome does not shrink the items, and it gives an item at most the width of the box.
    assert_eq!(js(&mut h, "[...a.children].map((p) => p.offsetLeft + ' ' + p.offsetWidth).join()"), "0 100,100 30");
}
