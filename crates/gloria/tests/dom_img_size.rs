//! The `width` and `height` IDL attributes of `img` (HTML Standard, section 4.8.4.4): the rendered size of the
//! content box if the image is rendered; else the natural size if the image is available; else 0. Chrome and
//! Firefox give the `width` and `height` attributes before the natural size when the image is not rendered, and
//! Gloria does the same.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;

/// A GIF image of a size. The frame has no pixels, so the image is transparent.
fn gif(width: u16, height: u16) -> ScriptedResponse {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0x2C, 0, 0, 0, 0]);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&[0, 2, 1, 0x2C, 0, 0x3B]);
    ScriptedResponse::new(200, "image/gif", &out)
}

/// Loads a document. The network has `/a.gif`, an image of 40 by 30 pixels.
fn load(html: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/a.gif"), gif(40, 30));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// `size(id)`: `[width, height]` of the element with the id.
const SIZE: &str = "const size = (id) => { const i = document.getElementById(id); return [i.width, i.height]; };";

#[test]
fn a_rendered_image_gives_the_size_of_its_content_box() {
    let mut h = load(
        "<img id=a src='/a.gif' width=10 height=10 style='width:50px;height:20px'>
         <img id=b src='/a.gif' style='padding:5px;border:3px solid;width:30px'>
         <img id=c src='/a.gif'>
         <img id=d src='/missing.gif' width=10 height=12>",
    );
    let out = eval(&mut h, &format!("{SIZE} return [size('a'), size('b'), size('c'), size('d')];"));
    // `b` has the ratio of the image: 30 by 22.5 pixels.
    assert_eq!(out, "[[50,20],[30,23],[40,30],[10,12]]");
}

#[test]
fn an_image_that_is_not_rendered_gives_the_attributes_then_the_natural_size() {
    let mut h = load(
        "<img id=a src='/a.gif' width=10 style='display:none'>
         <div style='display:none'><img id=b src='/a.gif'></div>
         <img id=c style='display:none'>
         <img id=d style='display:none' width=7 height=8>",
    );
    let out = eval(&mut h, &format!("{SIZE} return [size('a'), size('b'), size('c'), size('d')];"));
    assert_eq!(out, "[[10,30],[40,30],[0,0],[7,8]]");
}

#[test]
fn an_image_that_is_not_in_the_document_gives_the_attributes_then_the_natural_size() {
    let mut h = load("<img id=a src='/a.gif'>");
    let out = eval(
        &mut h,
        "const a = document.getElementById('a');
         a.remove();
         const removed = [a.width, a.height];
         const empty = new Image();
         const sized = new Image(5, 6);
         return [removed, [empty.width, empty.height], [sized.width, sized.height]];",
    );
    assert_eq!(out, "[[40,30],[0,0],[5,6]]");
}

/// HTML Standard, section 4.10.5.1.20: the `width` and `height` of an image button follow the rules of `img`.
#[test]
fn an_image_button_gives_the_size_of_img() {
    let mut h = load(
        "<input type=image id=a src='/a.gif'>
         <input type=image id=b src='/a.gif' style='padding:5px;border:3px solid;width:50px;height:20px'>
         <input type=image id=c src='/a.gif' width=10 style='display:none'>
         <input type=image id=d src='/a.gif'>
         <input type=image id=e style='display:none'>",
    );
    let out = eval(
        &mut h,
        &format!(
            "{SIZE}
             const d = document.getElementById('d');
             d.remove();
             return [size('a'), size('b'), size('c'), [d.width, d.height], size('e')];"
        ),
    );
    assert_eq!(out, "[[40,30],[50,20],[10,30],[40,30],[0,0]]");
}

/// An `input` element of another type has no image: its `width` and `height` are 0, as in Chrome and Firefox.
/// The setters set the attributes.
#[test]
fn an_input_that_is_not_an_image_button_gives_zero() {
    let mut h = load("<input id=a style='width:100px'>");
    let out = eval(
        &mut h,
        &format!(
            "{SIZE}
             const a = document.getElementById('a');
             const text = size('a');
             a.width = 7;
             a.height = 8;
             return [text, a.getAttribute('width'), a.getAttribute('height')];"
        ),
    );
    assert_eq!(out, "[[0,0],\"7\",\"8\"]");
}
