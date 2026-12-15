//! The geometry of an element without a box (CSSOM View): an element that is not connected, or that has
//! `display: none`, gives a zero rectangle, no client rectangles, 0 for the sizes and the offsets, and no offset
//! parent.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const PAGE: &str = "<body style='margin:0'><div id=p style='position:relative; padding:10px'>
  <div id=a style='width:100px; height:50px; border:2px solid; margin:5px'><span id=b style='display:block; width:40px; height:20px'>x</span></div></div>";

/// The geometry of `a` and `b`. The values of a box that layout gave are not zero.
const GEOMETRY: &str = "const g = (el) => {
    const r = el.getBoundingClientRect();
    return [r.x, r.y, r.width, r.height, el.getClientRects().length, el.offsetWidth, el.offsetHeight, el.offsetTop,
      el.offsetLeft, el.offsetParent === null, el.clientWidth, el.clientHeight, el.scrollWidth, el.scrollHeight,
      el.clientTop, el.clientLeft];
  };
  const a = document.getElementById('a'), b = document.getElementById('b');";

const NONE: &str = "[0,0,0,0,0,0,0,0,0,true,0,0,0,0,0,0]";

#[test]
fn an_element_that_a_script_removed_has_no_geometry() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        &format!(
            "{GEOMETRY}
             const before = [g(a)[2], g(b)[2]];
             a.remove();
             return [before, g(a), g(b)];"
        ),
    );
    assert_eq!(out, format!("[[104,40],{NONE},{NONE}]"));
}

#[test]
fn an_element_with_display_none_after_a_layout_has_no_geometry() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        &format!(
            "{GEOMETRY}
             const before = g(a)[2];
             a.style.display = 'none';
             return [before, g(a), g(b)];"
        ),
    );
    assert_eq!(out, format!("[104,{NONE},{NONE}]"));
}

#[test]
fn an_element_that_comes_back_gets_its_geometry_again() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        &format!(
            "{GEOMETRY}
             const before = g(b);
             a.remove();
             const out = g(b)[2];
             document.getElementById('p').append(a);
             const after = g(b);
             return [out, JSON.stringify(before) === JSON.stringify(after), after[9]];"
        ),
    );
    assert_eq!(out, "[0,true,false]");
}

#[test]
fn an_element_that_went_into_a_document_that_the_page_does_not_show_has_no_geometry() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        &format!(
            "{GEOMETRY}
             const before = g(a)[2];
             const d = new DOMParser().parseFromString('<body>', 'text/html');
             d.body.append(a);
             return [before, a.isConnected, g(a), g(b)];"
        ),
    );
    assert_eq!(out, format!("[104,true,{NONE},{NONE}]"));
}
