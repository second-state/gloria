//! The URLs of images in a style sheet are relative to the URL of the style sheet (CSS Values 4, section 4.5).

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

/// A page at `/page` with the sheets `/css/a.css` and `/other/b.css`.
fn load(a: &str, b: &str, body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/css/a.css"), ScriptedResponse::new(200, "text/css", a.as_bytes()));
    h.net.respond("GET", &format!("{ORIGIN}/other/b.css"), ScriptedResponse::new(200, "text/css", b.as_bytes()));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html><link rel=stylesheet href=/css/a.css><link rel=stylesheet href=/other/b.css>{body}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

/// The paths of the image requests, in alphabetical order.
fn images(h: &Harness) -> Vec<String> {
    let mut paths: Vec<String> = h.net.requests().iter().filter_map(|r| r.url.strip_prefix(ORIGIN).filter(|p| p.ends_with(".bmp")).map(str::to_string)).collect();
    paths.sort();
    paths
}

#[test]
fn each_property_with_an_image_uses_the_url_of_the_sheet() {
    for (css, expected) in [
        ("background-image:url(x.bmp)", vec!["/css/x.bmp"]),
        ("background:url(../img/x.bmp) no-repeat,url(y.bmp)", vec!["/css/y.bmp", "/img/x.bmp"]),
        ("background:url(/x.bmp)", vec!["/x.bmp"]),
        ("background-color:red;mask-image:url(x.bmp)", vec!["/css/x.bmp"]),
        ("display:list-item;list-style-image:url(x.bmp)", vec!["/css/x.bmp"]),
    ] {
        let h = load(&format!("div{{width:20px;height:20px;{css}}}"), "", "<div></div>");
        assert_eq!(images(&h), expected, "{css}");
    }
    let h = load("div::before{content:url(x.bmp)}", "", "<div></div>");
    assert_eq!(images(&h), ["/css/x.bmp"]);
}

#[test]
fn the_url_of_an_image_in_a_keyframe_is_relative_to_the_sheet() {
    let h = load("@keyframes k{from,to{background-image:url(x.bmp)}} div{width:20px;height:20px;animation:k 10s}", "", "<div></div>");
    assert_eq!(images(&h), ["/css/x.bmp"]);
}

#[test]
fn a_url_from_a_custom_property_is_relative_to_the_sheet_that_uses_it() {
    // A custom property is text: the sheet with `var()` gives the base.
    let h = load(":root{--i:url(x.bmp)}", "div{width:20px;height:20px;background:var(--i),url(y.bmp)}", "<div></div>");
    assert_eq!(images(&h), ["/other/x.bmp", "/other/y.bmp"]);
}

#[test]
fn a_style_element_and_a_style_attribute_use_the_url_of_the_document() {
    let h = load("", "", "<style>p{height:20px;background:url(x.bmp)}</style><p></p><div style='height:20px;background:url(y.bmp)'></div>");
    assert_eq!(images(&h), ["/x.bmp", "/y.bmp"]);
}

#[test]
fn the_computed_value_has_the_absolute_url() {
    let mut h = load("div{background-image:url(x.bmp)}", "", "<div></div>");
    let value = h.page.eval("getComputedStyle(document.querySelector('div')).backgroundImage").unwrap();
    assert_eq!(value, format!("url(\"{ORIGIN}/css/x.bmp\")"));
}
