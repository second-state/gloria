//! SVG images in a page: an SVG file as an image, and an `svg` element in an HTML document.
//!
//! The engine makes a drawing for each use and each size. The tests read the pixels of the drawing that the display
//! list names.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::geom::Rect;
use gloria::host::ScriptedResponse;

use gloria::page::Viewport;
use gloria::paint::{DisplayItem, Image};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const NONE: [u8; 4] = [0, 0, 0, 0];

/// A file of 20 by 10 units: the left half is red and the right half is blue.
const HALVES: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='10' height='10' fill='red'/><rect x='10' width='10' height='10' fill='blue'/></svg>";

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

fn load_at(html: &str, ratio: f32, files: &[(&str, &str, &str)]) -> Harness {
    let mut h = empty();
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: ratio });
    for (path, kind, body) in files {
        h.net.respond("GET", &url(path), ScriptedResponse::new(200, kind, body.as_bytes()));
    }
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&url("/page"));
    h.settle();
    h
}

fn load(html: &str, files: &[(&str, &str, &str)]) -> Harness {
    load_at(html, 1.0, files)
}

fn asked(h: &Harness) -> Vec<String> {
    h.net.take_requests().into_iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).filter(|u| u != "/page").collect()
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The images of the display list: the rectangle and the pixels.
fn images(h: &Harness) -> Vec<(Rect, &Image)> {
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Image { rect, image, .. } => Some((*rect, h.page.image(*image).expect("the image of an item"))),
            _ => None,
        })
        .collect()
}

/// The drawing in the box of an element.
fn drawing<'a>(h: &'a Harness, id: &str) -> &'a Image {
    let r = h.rect(id);
    let all = images(h);
    let found = all.iter().find(|(rect, _)| (rect.x - r.x).abs() < 0.01 && (rect.y - r.y).abs() < 0.01 && (rect.width - r.width).abs() < 0.01);
    found.unwrap_or_else(|| panic!("no image is at the box of {id}: {:?}", all.iter().map(|i| i.0).collect::<Vec<_>>())).1
}

fn px(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.rgba[i..i + 4].try_into().expect("four bytes")
}

fn size(h: &Harness, id: &str) -> (f32, f32) {
    let r = h.rect(id);
    (r.width, r.height)
}

#[test]
fn a_file_is_an_image() {
    let mut h = load("<img id=i src='/a.svg' alt=a>", &[("/a.svg", "image/svg+xml", HALVES)]);
    assert_eq!(size(&h, "i"), (20.0, 10.0));
    let image = drawing(&h, "i");
    assert_eq!((image.width, image.height, px(image, 2, 5), px(image, 17, 5)), (20, 10, RED, BLUE));
    assert_eq!(eval(&mut h, "const i = document.getElementById('i'); return [i.naturalWidth, i.naturalHeight, i.complete];"), "[20,10,true]");
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn a_drawing_has_the_size_of_its_box_in_device_pixels() {
    // The box is 4 times the size of the file, and a CSS pixel is 2 device pixels.
    let mut h = load_at("<img id=i src='/a.svg' width=80 height=40 alt=a>", 2.0, &[("/a.svg", "image/svg+xml", HALVES)]);
    let image = drawing(&h, "i");
    assert_eq!((image.width, image.height, px(image, 79, 40), px(image, 81, 40)), (160, 80, RED, BLUE));
    // A new size makes a new drawing. The engine frees the old one: the number of images with pixels does not grow.
    let mut ids = std::collections::HashSet::new();
    for width in [40, 60, 100, 120, 30, 50, 70] {
        eval(&mut h, &format!("document.getElementById('i').width = {width}; return 0;"));
        let image = drawing(&h, "i");
        assert_eq!((image.width, image.height), (width * 2, 80));
        for item in &h.page.display_list().items {
            if let DisplayItem::Image { image, .. } = item {
                ids.insert(*image);
            }
        }
    }
    let alive = ids.iter().filter(|id| h.page.image(**id).is_some()).count();
    assert!(alive <= 2, "{alive} of {ids:?}");
}

#[test]
fn the_type_of_the_response_can_be_wrong() {
    let files = [("/a", "text/plain", HALVES), ("/b", "application/octet-stream", "<?xml version='1.0'?>\n<!-- a comment -->\n<svg xmlns='http://www.w3.org/2000/svg' width='6' height='6'/>")];
    let h = load("<img id=a src='/a' alt=a><img id=b src='/b' alt=b><img id=c src='/c' alt=c>", &[files[0], files[1], ("/c", "image/svg+xml", "<html><svg/></html>")]);
    assert_eq!((size(&h, "a"), size(&h, "b")), ((20.0, 10.0), (6.0, 6.0)));
    // A file that is not an SVG document is an image that did not load.
    assert!(images(&h).len() <= 2);
}

#[test]
fn data_urls() {
    let html = "<img id=a alt=a src=\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' height='8'%3E%3Crect width='8' height='8' fill='red'/%3E%3C/svg%3E\">
        <img id=b alt=b src='data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0OCIgaGVpZ2h0PSI0OCI+PHJlY3QgeD0iOCIgeT0iOCIgd2lkdGg9IjMyIiBoZWlnaHQ9IjMyIiBmaWxsPSIjYzgyODI4Ii8+PC9zdmc+'>
        <img id=c alt=c src=\"data:image/svg+xml;charset=utf-8,<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='blue'/></svg>\">";
    let h = load(html, &[]);
    assert_eq!((size(&h, "a"), size(&h, "b"), size(&h, "c")), ((8.0, 8.0), (48.0, 48.0), (4.0, 4.0)));
    assert_eq!((px(drawing(&h, "a"), 4, 4), px(drawing(&h, "b"), 4, 4), px(drawing(&h, "b"), 24, 24), px(drawing(&h, "c"), 1, 1)), (RED, NONE, [200, 40, 40, 255], BLUE));
    assert_eq!(asked(&h), [] as [&str; 0]);
}

#[test]
fn the_natural_size_of_a_file() {
    let with = |attrs: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' {attrs}><rect width='100%' height='100%' fill='red'/></svg>");
    let files = [
        ("/box.svg", "image/svg+xml", with("viewBox='0 0 40 10'")),
        ("/none.svg", "image/svg+xml", with("")),
        ("/width.svg", "image/svg+xml", with("width='80' viewBox='0 0 40 10'")),
        ("/units.svg", "image/svg+xml", with("width='1in' height='2em'")),
        ("/percent.svg", "image/svg+xml", with("width='100%' height='100%'")),
    ];
    let files: Vec<(&str, &str, &str)> = files.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect();
    let html = "<div style='width:200px'><img id=box src='/box.svg' alt=a></div><img id=none src='/none.svg' alt=a>
        <img id=width src='/width.svg' alt=a><img id=units src='/units.svg' alt=a><img id=percent src='/percent.svg' alt=a>
        <img id=high src='/box.svg' height=20 alt=a>";
    let h = load(html, &files);
    // Only a view box: the image has a ratio and no size. It fills the width of its container.
    assert_eq!(size(&h, "box"), (200.0, 50.0));
    // No size and no ratio: 300 by 150. A percentage is not a size.
    assert_eq!((size(&h, "none"), size(&h, "percent")), ((300.0, 150.0), (300.0, 150.0)));
    // One side and a view box give the other side.
    assert_eq!((size(&h, "width"), size(&h, "high")), ((80.0, 20.0), (80.0, 20.0)));
    assert_eq!(size(&h, "units"), (96.0, 32.0));
    assert_eq!(px(drawing(&h, "box"), 199, 49), RED);
}

#[test]
fn a_file_in_the_other_places_for_an_image() {
    let files = [("/a.svg", "image/svg+xml", HALVES)];
    let html = "<style>#bg{width:100px;height:50px;background:url(/a.svg) no-repeat 0 0 / 100px 50px}
        li{list-style-image:url(/a.svg)} #c::before{content:url(/a.svg)}</style>
        <div id=bg></div><ul><li id=li>item</li></ul><div id=c></div>
        <picture><source srcset='/a.svg' type='image/svg+xml'><img id=p src='/no.gif' alt=a></picture>";
    let h = load(html, &files);
    assert_eq!(asked(&h), ["/a.svg"]);
    let all = images(&h);
    // The background has its own size, so it has its own drawing. The marker, the content, and the `img` share one.
    assert_eq!(all.len(), 4);
    let background = drawing(&h, "bg");
    assert_eq!((background.width, background.height, px(background, 49, 25), px(background, 51, 25)), (100, 50, RED, BLUE));
    assert_eq!(size(&h, "p"), (20.0, 10.0));
    for (rect, image) in all {
        assert_eq!((rect.width as u32, rect.height as u32), (image.width, image.height));
    }
}

#[test]
fn an_svg_element_is_a_box_with_a_drawing() {
    let html = "<svg id=a width=40 height=20><rect width=20 height=20 fill=red /></svg>
        <svg id=b viewBox='0 0 10 10' style='width:30px'><circle cx=5 cy=5 r=5 fill=blue /></svg>
        <svg id=c><rect width=10 height=10 /></svg>
        <div style='width:100px'><svg id=d viewBox='0 0 2 1' style='display:block'><rect width=2 height=1 fill=red /></svg></div>
        <svg id=e width=2em height=50% viewBox='0 0 1 1'></svg>
        <svg id=f width=40 height=20 style='width:10px;height:10px'><rect width=40 height=20 fill=red /></svg>";
    let mut h = load(html, &[]);
    assert_eq!((size(&h, "a"), size(&h, "b"), size(&h, "c"), size(&h, "d")), ((40.0, 20.0), (30.0, 30.0), (300.0, 150.0), (100.0, 50.0)));
    assert_eq!((size(&h, "e").0, size(&h, "f")), (40.0, (10.0, 10.0)));
    let a = drawing(&h, "a");
    assert_eq!((a.width, a.height, px(a, 10, 10), px(a, 30, 10)), (40, 20, RED, NONE));
    let b = drawing(&h, "b");
    assert_eq!((b.width, px(b, 15, 15), px(b, 0, 0)), (30, BLUE, NONE));
    // The view box is not there, so the drawing of `f` does not scale: the box cuts it.
    assert_eq!(px(drawing(&h, "f"), 9, 9), RED);
    assert_eq!(eval(&mut h, "const r = document.getElementById('b').getBoundingClientRect(); return [r.width, r.height];"), "[30,30]");
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_styles_of_the_document_apply_in_an_svg_element() {
    let html = "<style>.icon{color:green} .icon .mark{fill:blue} #b path{fill:currentColor;stroke:red;stroke-width:4} .gone{display:none} .dim{opacity:.5}
        #a:hover rect{fill:red}</style>
        <span style='color:red'><svg id=a width=20 height=20><rect width=20 height=20 fill=currentColor /></svg></span>
        <svg id=b class=icon width=20 height=20><path d='M0 0h20v20h-20z' fill=red /></svg>
        <svg id=c class=icon width=20 height=20><rect class=mark width=10 height=20 fill=red /><rect x=10 width=10 height=20 style='fill:currentColor' fill=red /></svg>
        <svg id=d width=20 height=20><rect width=20 height=20 fill=red /><rect class=gone width=10 height=20 fill=blue /><g class=dim><rect x=10 width=10 height=20 fill=blue /></g></svg>
        <svg id=e width=20 height=20 fill=blue><g fill=green><rect width=10 height=20 /></g><rect x=10 width=10 height=20 /></svg>";
    let mut h = load(html, &[]);
    assert_eq!(px(drawing(&h, "a"), 10, 10), RED);
    assert_eq!((px(drawing(&h, "b"), 10, 10), px(drawing(&h, "b"), 0, 10)), (GREEN, RED));
    assert_eq!((px(drawing(&h, "c"), 5, 10), px(drawing(&h, "c"), 15, 10)), (BLUE, GREEN));
    let d = drawing(&h, "d");
    assert_eq!(px(d, 5, 10), RED);
    assert!(px(d, 15, 10)[0] > 120 && px(d, 15, 10)[2] > 120, "{:?}", px(d, 15, 10));
    assert_eq!((px(drawing(&h, "e"), 5, 10), px(drawing(&h, "e"), 15, 10)), (GREEN, BLUE));
    // A change of the color of the text makes a new drawing.
    eval(&mut h, "document.querySelector('span').style.color = 'blue'; return 0;");
    assert_eq!(px(drawing(&h, "a"), 10, 10), BLUE);
    h.page.check_incremental().expect("the incremental update");
    // A change of an attribute and of the tree, too.
    eval(&mut h, "document.querySelector('#b path').setAttribute('d', 'M0 0h10v20h-10z'); document.querySelector('#e g').remove(); return 0;");
    assert_eq!((px(drawing(&h, "b"), 4, 10), px(drawing(&h, "b"), 16, 10), px(drawing(&h, "e"), 5, 10)), (GREEN, NONE, NONE));
    h.page.check_incremental().expect("the incremental update");
    // The pointer is on `a`: the rule with `:hover` applies.
    let r = h.rect("a");
    h.moved(r.x + 5.0, r.y + 5.0);
    assert_eq!(px(drawing(&h, "a"), 10, 10), RED);
}

#[test]
fn use_shows_a_symbol_of_another_svg_element() {
    let html = "<svg style='display:none'><symbol id=half viewBox='0 0 2 2'><rect width=1 height=2 /></symbol><linearGradient id=g><stop stop-color=red /></linearGradient></svg>
        <svg id=a width=20 height=20 style='color:green' fill=currentColor><use href='#half' /></svg>
        <svg id=b width=20 height=20><use xlink:href='#half' fill=blue /></svg>
        <svg id=c width=20 height=20><rect width=20 height=20 fill='url(#g)' /></svg>
        <svg id=d width=20 height=20><use href='#d' /><use href='#none' /><use href='http://other.test/x.svg#half' /><use href='/x.svg#half' /></svg>";
    let h = load(html, &[]);
    assert_eq!((px(drawing(&h, "a"), 5, 10), px(drawing(&h, "a"), 15, 10)), (GREEN, NONE));
    assert_eq!(px(drawing(&h, "b"), 5, 10), BLUE);
    assert_eq!(px(drawing(&h, "c"), 10, 10), RED);
    // A reference to itself, to nothing, or to a file shows nothing and loads nothing.
    assert!(drawing(&h, "d").rgba.iter().all(|b| *b == 0));
    assert_eq!(asked(&h), [] as [&str; 0]);
}

#[test]
fn an_svg_image_starts_no_request_and_runs_no_script() {
    let file = "<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY x SYSTEM 'http://portal.test/entity'>]>
        <?xml-stylesheet href='/sheet.css'?>
        <svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='10' height='10' onload='window.ran = 1'>
        <style>@import url(/import.css); rect { fill: url(/paint.svg#p) blue }</style>
        <script href='/script.js'/><script>window.ran = 2</script>
        <image href='/image.png' width='10' height='10'/><use xlink:href='/use.svg#a'/>
        <rect width='10' height='10' filter='url(/filter.svg#f)'/>&x;
        <foreignObject width='10' height='10'><img xmlns='http://www.w3.org/1999/xhtml' src='/foreign.png'/></foreignObject></svg>";
    let html = "<img id=i src='/a.svg' alt=a><svg id=s width=10 height=10 onload='window.ran = 3'><image href='/inline.png' width=10 height=10 /><use href='/use.svg#a' /><rect width=10 height=10 fill='url(/paint.svg#p) red' /></svg>";
    let mut h = load(html, &[("/a.svg", "image/svg+xml", file)]);
    // Only the `image` element of the document loads its file.
    assert_eq!(asked(&h), ["/a.svg", "/inline.png"]);
    assert_eq!((px(drawing(&h, "i"), 5, 5), px(drawing(&h, "s"), 5, 5)), (BLUE, RED));
    assert_eq!(eval(&mut h, "return typeof window.ran;"), "\"undefined\"");
}

#[test]
fn a_change_in_an_svg_element_that_changes_no_style_and_no_box_makes_a_new_drawing() {
    let html = "<svg style='display:none'><symbol id=s viewBox='0 0 1 1'><rect id=inner width=1 height=1 fill=red /></symbol></svg>
        <svg id=a width=20 height=20><rect width=20 height=20 fill=red /><rect id=top width=20 height=20 fill=blue /></svg>
        <svg id=b width=20 height=20><use href='#s' /></svg>
        <svg id=c width=20 height=20><circle id=dot cx=10 cy=10 r=2 fill=red /></svg>";
    let mut h = load(html, &[]);
    assert_eq!((px(drawing(&h, "a"), 10, 10), px(drawing(&h, "b"), 10, 10), px(drawing(&h, "c"), 2, 2)), (BLUE, RED, NONE));
    // One change for each pump: the removal of an element, an attribute that is not a style, and an attribute
    // of an element that has no box and that another `svg` element shows.
    eval(&mut h, "document.getElementById('top').remove(); return 0;");
    assert_eq!(px(drawing(&h, "a"), 10, 10), RED);
    eval(&mut h, "document.getElementById('dot').setAttribute('r', '10'); return 0;");
    assert_eq!(px(drawing(&h, "c"), 4, 10), RED);
    eval(&mut h, "document.getElementById('inner').setAttribute('width', '0.25'); return 0;");
    assert_eq!((px(drawing(&h, "b"), 2, 10), px(drawing(&h, "b"), 10, 10)), (RED, NONE));
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn a_large_size_has_a_limit() {
    let file = "<svg xmlns='http://www.w3.org/2000/svg' width='1e9' height='1e9'><rect width='100%' height='100%' fill='red'/></svg>";
    let html = "<img id=i src='/a.svg' alt=a><svg id=s width=100000 height=100000><rect width=100% height=100% fill=blue /></svg>
        <svg id=t width=1e30 height=NaN viewBox='0 0 0 0'><rect width=10 height=10 /></svg>";
    let h = load(html, &[("/a.svg", "image/svg+xml", file)]);
    for (_, image) in images(&h) {
        assert!(image.width as u64 * image.height as u64 <= 8 << 20 && image.width <= 8192 && image.height <= 8192, "{} {}", image.width, image.height);
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
    }
    assert_eq!(px(drawing(&h, "s"), 100, 100), BLUE);
}

#[test]
fn mask_image_shows_the_background_color_in_the_shape_of_an_svg_file() {
    // The file has a black disc: only its alpha has an effect.
    let disc = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><circle cx='10' cy='10' r='10'/></svg>";
    let html = "<style>.i{display:inline-block;width:20px;height:20px;background-color:currentColor;color:blue}
        #a{-webkit-mask-image:url(/disc.svg);mask-image:url(/disc.svg);-webkit-mask-size:20px;mask-size:20px}
        #b{mask:url(/disc.svg) center / 10px 10px no-repeat;background-color:rgb(255 0 0 / 50%)}
        #c{mask-image:url(/none.svg)} #d{mask-image:url(/dot.gif);mask-size:20px 20px} #e{mask-image:url(/disc.svg);background-image:linear-gradient(red,blue)}
        #f{mask-image:linear-gradient(black,transparent)} #g{mask:url(#m)} #h{mask-image:url(/disc.svg);background:none}</style>
        <span class=i id=a></span><span class=i id=b></span><span class=i id=c></span><span class=i id=d></span><span class=i id=e></span><span class=i id=f></span><span class=i id=g></span><span class=i id=h></span>";
    let gif: &[u8] = &[b'G', b'I', b'F', b'8', b'9', b'a', 2, 0, 2, 0, 0, 0, 0, 0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 1, 0x2C, 0, 0x3B];
    let mut h = empty();
    h.net.respond("GET", &url("/disc.svg"), ScriptedResponse::new(200, "image/svg+xml", disc.as_bytes()));
    h.net.respond("GET", &url("/dot.gif"), ScriptedResponse::new(200, "image/gif", gif));
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&url("/page"));
    h.settle();
    let mut asked = asked(&h);
    asked.sort();
    assert_eq!(asked, ["/disc.svg", "/dot.gif", "/none.svg"]);
    let a = drawing(&h, "a");
    assert_eq!((a.width, px(a, 10, 10), px(a, 0, 0)), (20, BLUE, [0, 0, 255, 0]));
    // The second mask is one tile of 10 pixels in the middle of the box. The color has an alpha of one half.
    let r = h.rect("b");
    let all = images(&h);
    let (rect, b) = all.iter().find(|(rect, _)| (rect.x - r.x - 5.0).abs() < 0.01).expect("the tile of the mask");
    assert_eq!((rect.width, rect.height, px(b, 5, 5)), (10.0, 10.0, [255, 0, 0, 128]));
    // A mask image that failed: the box shows nothing. The other masks are groups (`tests/masks.rs`). A mask that names an
    // element that is not there hides the box.
    let rects: Vec<Rect> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { rect, .. } = i { Some(*rect) } else { None }).collect();
    let has = |id: &str| rects.iter().any(|rect| (rect.x - h.rect(id).x).abs() < 0.01 && rect.width == 20.0);
    assert_eq!(["a", "b", "c", "d", "e", "f", "g", "h"].map(has), [false, false, false, false, true, true, false, false]);
    // The mask from the GIF file has the pixels of the file, which are transparent.
    assert_eq!(all.len(), 3);
    let dot = drawing(&h, "d");
    assert_eq!((dot.width, dot.height, px(dot, 1, 1)), (2, 2, [0, 0, 255, 0]));
    // A new color makes a new drawing.
    eval(&mut h, "document.getElementById('a').style.color = 'red'; return 0;");
    assert_eq!(px(drawing(&h, "a"), 10, 10), RED);
    let supports = "return [CSS.supports('mask-image', 'url(a.svg)'), CSS.supports('-webkit-mask', 'url(a.svg) no-repeat 50% / contain'), CSS.supports('mask', 'red'), CSS.supports('mask-image', 'url(#a)')];";
    assert_eq!(eval(&mut h, supports), "[true,true,false,true]");
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_page_keeps_the_drawing_of_a_mask() {
    // The drawing of the mask is an item of the group, not of the display list.
    let html = "<div id=a style='width:20px;height:20px;mask:url(/red.svg)'>x</div><p id=b>x</p>";
    let mut h = load(html, &[("/red.svg", "image/svg+xml", HALVES)]);
    for color in ["red", "lime", "blue"] {
        eval(&mut h, &format!("document.getElementById('b').style.color = '{color}'"));
        let mask = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::PushEffect { mask, .. } = i { mask.clone() } else { None }).expect("the mask");
        let DisplayItem::Image { image, .. } = &mask.layers[0].items[0] else { panic!("an image") };
        let image = h.page.image(*image).expect("the drawing");
        assert!(image.width > 0 && px(image, 1, 1)[3] == 255, "{color}");
        h.page.check_incremental().expect("the incremental update");
    }
}

#[test]
fn a_view_box_without_a_size_in_a_box_that_shrinks_to_fit() {
    // The sizes are the sizes of Chrome. The element adds no width to a box that shrinks to fit, unless a minimum
    // size gives it one. Then it fills the width that the box has (CSS 2.2, section 10.3.2).
    let files = [("/box.svg", "image/svg+xml", "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 1'/>")];
    let svg = |id: &str, style: &str| format!("<svg id={id} viewBox='0 0 2 1' style='{style}'></svg>");
    let html = format!(
        "<style>.w{{width:200px;overflow:hidden;position:relative}} .f{{float:left}}</style>
        <div class=w>{}</div><div class=w>{}</div><div class=w style='height:90px'>{}</div><div class=w style='display:flex'>{}</div>
        <div class=w><div class=f>{}</div></div><div class=w><div class=f>{}</div></div><div class=w style='width:900px'><div class=f>{}</div></div>
        <div class=w><div class=f style='width:min-content'>{}</div></div><div class=w style='display:flex'>{}<div style='flex:none;width:150px'></div></div>
        <div class=w><img id=img class=f src=/box.svg></div><div class=w><div class=f><img id=inner src=/box.svg></div></div>
        <div class=w style='width:900px'><div class=f>{}</div></div>
        <div class=w><div class=f><div style='width:120px;height:5px'></div>{}</div></div>
        <div class=w style='width:900px'><div class=f>{}</div></div><div class=w style='width:900px'><div class=f>{}</div></div>
        <div class=w style='height:90px'>{}</div><div class=w style='height:90px'>{}</div>
        <div class=w style='display:flex;height:30px'>{}</div><div class=w style='display:flex;height:30px;align-items:center'>{}</div>
        <div style='display:inline-flex'>{}<div style='width:40px;height:9px'></div></div>
        <div class=w style='width:900px'><div class=f>{}</div></div><div class=w style='display:flex;flex-direction:column'>{}</div>",
        svg("float", "float:left"),
        svg("inline", "display:inline-block"),
        svg("abs", "position:absolute"),
        svg("item", ""),
        svg("shrink", ""),
        svg("min", "min-width:30px;min-height:20px"),
        svg("icb", ""),
        svg("least", ""),
        svg("squeezed", ""),
        svg("most", "max-width:100px"),
        svg("beside", ""),
        svg("percent", "width:100%"),
        svg("half", "width:50%"),
        svg("left", "position:absolute;left:30px"),
        svg("inset", "position:absolute;left:10px;right:10px"),
        svg("header", ""),
        svg("centered", ""),
        svg("row", ""),
        svg("high", "width:100%;height:24px"),
        svg("column", "height:100%"),
    );
    let h = load(&html, &files);
    for id in ["float", "inline", "abs", "item", "img", "centered", "column"] {
        assert_eq!(size(&h, id), (200.0, 100.0), "{id}");
    }
    for id in ["shrink", "inner", "icb", "most", "least"] {
        assert_eq!(size(&h, id), (0.0, 0.0), "{id}");
    }
    assert_eq!(size(&h, "min"), (40.0, 20.0));
    assert_eq!(size(&h, "squeezed"), (50.0, 25.0));
    assert_eq!(size(&h, "beside"), (120.0, 60.0));
    assert_eq!(size(&h, "percent"), (300.0, 150.0));
    assert_eq!(size(&h, "half"), (150.0, 75.0));
    assert_eq!(size(&h, "left"), (170.0, 85.0));
    assert_eq!(size(&h, "inset"), (180.0, 90.0));
    assert_eq!(size(&h, "header"), (60.0, 30.0));
    assert_eq!(size(&h, "row"), (20.0, 10.0));
    assert_eq!(size(&h, "high"), (48.0, 24.0));
}

/// The drawing of an element as rows of letters: `R`, `G`, `B`, `K` for black, `.` for transparent, `?` for another color.
fn rows(h: &Harness, id: &str) -> Vec<String> {
    let image = drawing(h, id);
    let letter = |x, y| match px(image, x, y) {
        RED => 'R',
        GREEN => 'G',
        BLUE => 'B',
        [0, 0, 0, 255] => 'K',
        NONE => '.',
        _ => '?',
    };
    (0..image.height).map(|y| (0..image.width).map(|x| letter(x, y)).collect()).collect()
}

#[test]
fn text_has_the_styles_of_the_document() {
    // The host draws a character as a rectangle of 0.5 em by 0.8 em.
    let html = "<style>.t{font-size:10px;fill:red} .end{text-anchor:end} .up{text-transform:uppercase;letter-spacing:5px}</style>
        <svg id=a width=40 height=10><text class=t y=9>a b</text></svg>
        <svg id=b width=40 height=10><text class='t end' x=20 y=9>ab</text></svg>
        <svg id=c width=40 height=10><text class='t up' y=9>\u{df}</text></svg>
        <div style='font-size:10px;color:blue'><svg id=d width=40 height=10 fill=currentColor><text y=9>a<tspan fill=green> \u{e9} </tspan></text></svg></div>
        <svg id=e width=40 height=10 font-size=10 font-family=serif><text xml:space=preserve y=9> a</text></svg>
        <img id=f alt=f src='/t.svg'>";
    let file = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='10'><text y='9' font-size='10' fill='green'>ab</text></svg>";
    let mut h = load(html, &[("/t.svg", "image/svg+xml", file)]);
    assert_eq!(rows(&h, "a")[4], "RRRRR.....RRRRR.........................");
    assert_eq!(rows(&h, "b")[4], "..........RRRRRRRRRR....................");
    // `\u{df}` in upper case is two letters.
    assert_eq!(rows(&h, "c")[4], "RRRRR.....RRRRR.........................");
    assert_eq!(rows(&h, "d")[4], "BBBBB.....GGGGG.........................");
    assert_eq!(rows(&h, "e")[4], ".....KKKKK..............................");
    assert_eq!(rows(&h, "f")[4], "GGGGGGGGGG..............................");
    // A change of the text makes a new drawing, and so does a change of a style.
    eval(&mut h, "document.querySelector('#a text').firstChild.data = 'abc'; document.querySelector('#b text').classList.remove('end'); return 0;");
    assert_eq!(rows(&h, "a")[4], "RRRRRRRRRRRRRRR.........................");
    assert_eq!(rows(&h, "b")[4], "....................RRRRRRRRRR..........");
    eval(&mut h, "document.querySelector('#a text').setAttribute('text-anchor', 'middle'); document.querySelector('#a text').setAttribute('x', 20); return 0;");
    assert_eq!(rows(&h, "a")[4].find('R'), Some(13).or(Some(12)));
    h.page.check_incremental().expect("the incremental update");
    assert_eq!(eval(&mut h, "const s = getComputedStyle(document.querySelector('#a text')); return [s.textAnchor, s.dominantBaseline, s.baselineShift, s.getPropertyValue('alignment-baseline')];"), "[\"middle\",\"auto\",\"0px\",\"auto\"]");
    assert_eq!(eval(&mut h, "return [CSS.supports('text-anchor', 'end'), CSS.supports('text-anchor', 'left'), CSS.supports('dominant-baseline: central')];"), "[true,false,true]");
}

/// A PNG file with a red pixel at the left and a blue pixel at the right.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR42mP4z8AAQv8BD/kD/Zh51wAAAAAASUVORK5CYII=";

/// A file that is green.
const FIELD: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='green'/></svg>";

#[test]
fn an_image_element_loads_its_file_as_an_img_element_does() {
    let html = "<script>window.log = []; document.addEventListener('load', (e) => log.push('load ' + e.target.id), true); document.addEventListener('error', (e) => log.push('error ' + e.target.id), true);</script>
        <svg id=s width=8 height=8><image id=one href=/a.svg width=4 height=8 /><image id=two xlink:href=b.svg x=4 width=4 height=8 /><image href='' /><image href='#s' /></svg>";
    let mut h = load(html, &[("/a.svg", "image/svg+xml", FIELD), ("/c.svg", "image/svg+xml", HALVES)]);
    assert_eq!(asked(&h), ["/a.svg", "/b.svg"]);
    let image = drawing(&h, "s");
    assert_eq!((px(image, 1, 4), px(image, 6, 4)), (GREEN, NONE));
    assert_eq!(eval(&mut h, "return log.sort();"), "[\"error two\",\"load one\"]");
    // A script changes the URL: the page loads the new file, and the drawing changes.
    eval(&mut h, "document.getElementById('two').setAttribute('href', '/c.svg'); return 0;");
    assert_eq!(asked(&h), ["/c.svg"]);
    let image = drawing(&h, "s");
    assert_eq!((px(image, 1, 4), px(image, 4, 4), px(image, 7, 4)), (GREEN, RED, BLUE));
    // A canvas takes the element as an image source.
    assert_eq!(eval(&mut h, "const x = document.createElement('canvas').getContext('2d'); x.drawImage(document.getElementById('one'), 0, 0); return [...x.getImageData(1, 1, 1, 1).data];"), "[0,128,0,255]");
}

#[test]
fn an_image_in_a_file_is_only_a_data_url() {
    let file = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><image href='/a.svg' width='4' height='8'/><image x='4' width='4' height='8' href=\"PNG\" preserveAspectRatio='none'/></svg>".replace("PNG", PNG);
    let h = load("<img id=i alt=i src=/f.svg>", &[("/a.svg", "image/svg+xml", FIELD), ("/f.svg", "image/svg+xml", &file)]);
    assert_eq!(asked(&h), ["/f.svg"]);
    assert_eq!((rows(&h, "i")[4].get(..4).unwrap(), px(drawing(&h, "i"), 4, 4), px(drawing(&h, "i"), 7, 4)), ("....", RED, BLUE));
}

#[test]
fn the_rules_of_the_document_apply_in_a_hidden_svg_element() {
    let html = "<style>.c{fill:green} div .d{fill:blue;stroke-width:0} :root{--x:red} .e{fill:var(--x)} div{color:blue}</style>
        <div style='display:none'><p><svg><symbol id=s viewBox='0 0 4 1'><rect class=c width=1 height=1 /><g class=d><rect x=1 width=1 height=1 /></g><rect class=e x=2 width=1 height=1 /><rect x=3 width=1 height=1 fill=currentColor /></symbol></svg></p></div>
        <svg id=a width=4 height=1><use href='#s' /></svg>";
    let mut h = load(html, &[]);
    // The elements inherit from the `use` element, which has no color.
    assert_eq!(rows(&h, "a")[0], "GBRK");
    eval(&mut h, "document.querySelector('.c').setAttribute('class', 'd'); return 0;");
    assert_eq!(rows(&h, "a")[0], "BBRK");
    // The elements still have no box. Their styles are there for a script.
    assert_eq!(eval(&mut h, "const e = document.querySelector('.d'); return [getComputedStyle(e).fill, e.getClientRects().length];"), "[\"rgb(0, 0, 255)\",0]");
}

#[test]
fn patterns_and_markers_have_the_styles_of_the_document() {
    let html = "<style>.m{marker-end:url(#m)} #m rect{fill:blue} .v{overflow:visible}</style>
        <svg style='display:none'><pattern id=p width=2 height=8 patternUnits=userSpaceOnUse><rect width=1 height=8 fill=red /></pattern>
        <marker id=m markerWidth=2 markerHeight=1 orient=auto><rect width=4 height=1 /></marker></svg>
        <svg id=a width=8 height=8><rect width=8 height=8 fill='url(#p)' /></svg>
        <svg id=b width=8 height=1><path class=m d='M0 0H2' /></svg>
        <svg id=c width=8 height=1><switch><rect systemLanguage=fr width=8 height=1 fill=red /><rect systemLanguage=en width=8 height=1 fill=green /></switch></svg>";
    let mut h = load(html, &[]);
    assert_eq!((rows(&h, "a")[3].as_str(), rows(&h, "b")[0].as_str(), rows(&h, "c")[0].as_str()), ("R.R.R.R.", "..BB....", "GGGGGGGG"));
    eval(&mut h, "document.getElementById('m').setAttribute('class', 'v'); return 0;");
    assert_eq!(rows(&h, "b")[0], "..BBBB..");
    eval(&mut h, "document.getElementById('m').setAttribute('overflow', 'hidden'); document.getElementById('m').removeAttribute('class'); return 0;");
    assert_eq!(rows(&h, "b")[0], "..BB....");
    assert_eq!(eval(&mut h, "const s = getComputedStyle(document.querySelector('.m')); return [s.markerEnd, s.markerStart, s.paintOrder, s.vectorEffect, s.maskType, s.floodColor];"), "[\"url(\\\"#m\\\")\",\"none\",\"normal\",\"none\",\"luminance\",\"rgb(0, 0, 0)\"]");
    assert_eq!(eval(&mut h, "const e = document.querySelector('.m'); e.style.marker = 'url(#x)'; const a = [e.style.markerMid, e.style.marker]; e.style.markerMid = 'none'; return a.concat(e.style.marker, CSS.supports('paint-order', 'stroke fill'), CSS.supports('paint-order', 'stroke stroke'));"), "[\"url(\\\"#x\\\")\",\"url(\\\"#x\\\")\",\"\",true,false]");
}

/// The groups of the display list that have a filter, or a mask.
fn groups(h: &Harness) -> Vec<(Rect, &[gloria::paint::Filter], Option<&gloria::paint::GroupMask>)> {
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::PushEffect { bounds, filters, mask, .. } => Some((*bounds, &filters[..], mask.as_deref())),
            _ => None,
        })
        .collect()
}

/// Applies the filters of the only group to a picture of the page with the box of `a` in red.
fn filtered(h: &Harness) -> Image {
    let (w, h_) = (60, 60);
    let [(_, filters, _)] = groups(h)[..] else { panic!("one group: {:?}", h.page.display_list().items) };
    let r = h.rect("a");
    let mut rgba = vec![0; w * h_ * 4];
    for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
            *p = RED;
        }
    }
    assert!(gloria::filter::apply(filters, &mut rgba, w, h_, true, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], gloria::filter::Edge::Transparent));
    Image { width: w as u32, height: h_ as u32, rgba }
}

#[test]
fn a_filter_element_changes_an_html_box() {
    let html = |zoom: &str| {
        format!(
            "<style>body{{margin:0}} svg{{display:none}} #a{{position:absolute;left:10px;top:20px;width:20px;height:10px;filter:url(#f);{zoom}}} .c{{flood-color:blue}}</style>
            <svg><defs><filter id=f x=0 y=0 width=2 height=1 color-interpolation-filters=sRGB><feFlood class=c x=0 y=0 width=5 height=5 result=b /><feOffset id=o in=SourceGraphic dx=10 /><feMerge><feMergeNode /><feMergeNode in=b /></feMerge></filter></defs></svg><div id=a></div>"
        )
    };
    let mut h = load(&html(""), &[]);
    let image = filtered(&h);
    // The origin of the user space is the corner of the border box.
    assert_eq!((px(&image, 12, 22), px(&image, 12, 27), px(&image, 22, 27), px(&image, 38, 27), px(&image, 41, 27)), (BLUE, NONE, RED, RED, NONE));
    // A change of the element changes the page.
    eval(&mut h, "document.getElementById('o').setAttribute('dx', '0')");
    assert_eq!(px(&filtered(&h), 12, 27), RED);
    eval(&mut h, "document.querySelector('.c').style.floodColor = 'lime'");
    assert_eq!(px(&filtered(&h), 12, 22), [0, 255, 0, 255]);
    h.page.check_incremental().expect("the incremental update");
    // Without the element the box shows without the filter. An empty element hides the box.
    eval(&mut h, "document.getElementById('f').replaceChildren()");
    assert!(filtered(&h).rgba.iter().all(|b| *b == 0));
    eval(&mut h, "document.getElementById('f').remove()");
    assert!(groups(&h).is_empty());
    let image = filtered(&load(&html("zoom:2"), &[]));
    let r = load(&html("zoom:2"), &[]).rect("a");
    let at = |x: f32, y: f32| px(&image, (r.x + x) as u32, (r.y + y) as u32);
    assert_eq!((at(8.0, 8.0), at(11.0, 8.0), at(21.0, 8.0)), (BLUE, NONE, RED));
}

#[test]
fn a_mask_element_and_a_clip_path_element_cut_an_html_box() {
    let page = |style: &str| {
        load(
            &format!(
                "<style>body{{margin:0}} svg{{display:none}} #a{{position:absolute;left:10px;top:20px;width:20px;height:10px;background:red;{style}}}</style>
                <svg><mask id=m><rect width=10 height=10 fill=white /><rect id=r x=10 width=10 height=5 fill=red /></mask>
                <mask id=b maskContentUnits=objectBoundingBox><rect width=.5 height=1 fill=white /></mask>
                <clipPath id=c><rect width=5 height=10 /></clipPath><clipPath id=e clipPathUnits=objectBoundingBox><rect width=.5 height=1 /></clipPath></svg><div id=a></div>"
            ),
            &[],
        )
    };
    let alpha = |h: &Harness, layer: usize, points: &[(f32, f32)]| -> Vec<u8> {
        let groups = groups(h);
        let [(_, _, Some(mask))] = groups[..] else { panic!("one mask: {groups:?}") };
        let [DisplayItem::Image { rect, image, .. }] = &mask.layers[layer].items[..] else { panic!("one picture") };
        let image = h.page.image(*image).expect("the picture of the mask");
        let r = h.rect("a");
        points.iter().map(|(x, y)| px(image, (r.x + x - rect.x) as u32, (r.y + y - rect.y) as u32)[3]).collect()
    };
    let points = [(2.0, 2.0), (8.0, 8.0), (12.0, 2.0), (12.0, 8.0)];
    let mut h = page("mask:url(#m)");
    assert_eq!(alpha(&h, 0, &points), [255, 255, 54, 0]);
    eval(&mut h, "document.getElementById('r').setAttribute('fill', 'white')");
    assert_eq!(alpha(&h, 0, &points), [255, 255, 255, 0]);
    h.page.check_incremental().expect("the incremental update");
    assert_eq!(alpha(&page("mask:url(#m) alpha"), 0, &points), [255, 255, 255, 0]);
    assert_eq!(alpha(&page("mask:url(#b)"), 0, &points), [255, 255, 0, 0]);
    assert_eq!(alpha(&page("clip-path:url(#c)"), 0, &points), [255, 0, 0, 0]);
    assert_eq!(alpha(&page("clip-path:url(#e)"), 0, &points), [255, 255, 0, 0]);
    // The clip path is one more layer of the mask.
    let h = page("mask:url(#m);clip-path:url(#c)");
    assert_eq!((alpha(&h, 0, &points), alpha(&h, 1, &points)), (vec![255, 255, 54, 0], vec![255, 0, 0, 0]));
    // A reference to an element of another kind: a clip path has no effect, and a mask hides the box.
    let red = |h: &Harness| h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Rect { color, .. } if color.r == 255));
    for (style, shows) in [("clip-path:url(#none)", true), ("clip-path:url(#m)", true), ("mask:url(#c)", false), ("mask:url(#none)", false)] {
        let h = page(style);
        assert_eq!((red(&h), groups(&h).iter().filter(|g| g.2.is_some()).count()), (shows, 0), "{style}");
    }
    let mut h = page("clip-path:url(#c)");
    assert_eq!(eval(&mut h, "const s = getComputedStyle(document.getElementById('a')); return [s.clipPath, CSS.supports('clip-path', 'url(#c)'), CSS.supports('clip-path', 'url(c.svg#c)')]"), r##"["url(\"#c\")",true,false]"##);
}

/// The names of an HTML box are names of the tree of its element. The results are the ones of Chrome.
#[test]
fn a_box_in_a_shadow_tree_names_the_elements_of_its_tree() {
    // The document has the elements with the place 0 and the color red, and the shadow tree has 20 and lime.
    let elements = |x: u32, color: &str| {
        format!(
            "<svg width=0 height=0 style='position:absolute'><filter id=f color-interpolation-filters=sRGB x=0 y=0 width=1 height=1><feFlood flood-color='{color}' /></filter>
            <clipPath id=c><rect x={x} width=20 height=40 /></clipPath><mask id=m style='mask-type:alpha'><rect x={x} width=20 height=40 /></mask></svg>"
        )
    };
    let (outer, inner) = (elements(0, "red"), elements(20, "lime"));
    let size = "position:absolute;top:0;left:0;width:40px;height:40px;background:gray;";
    // What the box shows: `d` is an element of the document, and `s` is one of the shadow tree.
    let shown = |h: &Harness, filter: bool| {
        let groups = groups(h);
        if filter {
            return match &groups[..] {
                [] => "no group",
                _ => match px(&filtered(h), 5, 5) {
                    RED => "d",
                    [0, 255, 0, 255] => "s",
                    _ => "other",
                },
            };
        }
        let Some(mask) = groups.iter().find_map(|g| g.2) else { return "no group" };
        let [DisplayItem::Image { image, .. }] = &mask.layers[0].items[..] else { return "other" };
        let image = h.page.image(*image).expect("the picture of the mask");
        match (px(image, 5, 5)[3], px(image, 25, 5)[3]) {
            (255, 0) => "d",
            (0, 255) => "s",
            _ => "other",
        }
    };
    for (style, filter) in [("filter:url(#f)", true), ("clip-path:url(#c)", false), ("mask:url(#m)", false)] {
        let cases = [
            ("style attribute", &outer, format!("{inner}<div id=a style='{size}{style}'></div>"), String::new(), "s"),
            ("a sheet of the shadow tree", &outer, format!("<style>div{{{size}{style}}}</style>{inner}<div></div>"), String::new(), "s"),
            ("a pseudo-element", &outer, format!("<style>b::before{{content:'';{size}{style}}}</style>{inner}<b></b>"), String::new(), "s"),
            ("a pseudo-element in vertical text", &outer, format!("<style>b{{writing-mode:vertical-rl}}b::before{{content:'';{size}{style}}}</style>{inner}<b></b>"), String::new(), "s"),
            ("a pseudo-element in the flow", &outer, format!("<style>b::before{{content:'';display:block;height:40px;{style}}}</style>{inner}<b></b>"), String::new(), "s"),
            ("only in the document", &outer, format!("<div style='{size}{style}'></div>"), String::new(), "no group"),
            ("a box of the document", &String::new(), inner.clone(), format!("<i style='{size}{style}'></i>"), "no group"),
            ("`:host`", &outer, format!("<style>:host{{{style}}}</style>{inner}<div style='{size}'></div>"), String::new(), "d"),
            ("`::slotted()`", &outer, format!("<style>::slotted(i){{{style}}}</style>{inner}<slot></slot>"), format!("<i style='{size}'></i>"), "d"),
            ("`::part()`", &format!("{outer}<style>#a::part(x){{{style}}}</style>"), format!("{inner}<p part=x style='margin:0;{size}'></p>"), String::new(), "s"),
        ];
        for (name, document, shadow, light, result) in cases {
            let html = format!("<style>body{{margin:0}} #a{{position:absolute;width:40px;height:40px}}</style>{document}<div id=a><template shadowrootmode=open>{shadow}</template>{light}</div>");
            let mut h = load(&html, &[]);
            assert_eq!(shown(&h, filter), result, "{style}: {name}");
            if result == "s" {
                // A change in the shadow tree changes the box.
                eval(&mut h, "const r = document.getElementById('a').shadowRoot; for (const i of 'fcm') r.getElementById(i).id = 'none'");
                assert_ne!(shown(&h, filter), "s", "{style}: {name}");
                h.page.check_incremental().expect("the incremental update");
            }
        }
    }
}

#[test]
fn the_styles_of_css_filter_and_cut_the_elements_of_a_drawing() {
    let h = load(
        "<style>.f{filter:url(#f)} .g{filter:invert(1)} .c{clip-path:url(#c)} .m{mask:url(#m)}</style>
        <svg id=a width=40 height=10><filter id=f color-interpolation-filters=sRGB><feFlood flood-color=blue /></filter><clipPath id=c><rect width=40 height=5 /></clipPath><mask id=m><rect width=40 height=5 fill=white /></mask>
        <rect class=f width=10 height=10 /><rect class=g x=10 width=10 height=10 fill=aqua /><g class=c><rect x=20 width=10 height=10 fill=red /></g><rect class=m x=30 width=10 height=10 fill=red /></svg>",
        &[],
    );
    let image = drawing(&h, "a");
    assert_eq!([(5, 8), (15, 8), (25, 2), (25, 8), (35, 2), (35, 8)].map(|(x, y)| px(image, x, y)), [BLUE, RED, RED, NONE, RED, NONE]);
    // The box of the `svg` element has the effects of that element: they apply one time.
    let h = load("<svg id=a width=40 height=10 filter='url(#f)' mask='url(#m)'><filter id=f><feFlood flood-color=blue flood-opacity=.5 /></filter><mask id=m><rect width=40 height=5 fill=gray /></mask><rect width=40 height=10 fill=red /></svg>", &[]);
    assert_eq!(px(drawing(&h, "a"), 5, 8), RED);
    assert_eq!(groups(&h).len(), 1);
}

#[test]
fn filters_and_masks_of_many_boxes_have_a_limit() {
    let costly = "<feTurbulence baseFrequency=.1 numOctaves=9 />".repeat(20);
    let boxes = "<p></p>".repeat(300);
    let h = load(&format!("<style>p{{width:300px;height:200px;margin:0;filter:url(#f)}}</style><svg><filter id=f>{costly}</filter></svg>{boxes}"), &[]);
    let filters = groups(&h).iter().filter(|g| !g.1.is_empty()).count();
    assert!((1..50).contains(&filters), "{filters}");
    // A mask that uses itself, and one with a filter that uses the mask, end.
    let h = load(
        "<style>#a{width:20px;height:20px;background:red;mask:url(#m);clip-path:url(#c);filter:url(#f)}</style>
        <svg><filter id=f filter='url(#f)' mask='url(#m)'><feOffset/></filter><mask id=m mask='url(#m)' filter='url(#f)'><rect width=20 height=20 fill=white mask='url(#m)' filter='url(#f)' /></mask>
        <clipPath id=c clip-path='url(#c)'><rect width=20 height=20 clip-path='url(#c)' /></clipPath></svg><div id=a></div>",
        &[],
    );
    assert_eq!(groups(&h).len(), 1);
    // A very large box: the picture of the mask is inside the limits for an image.
    let h = load("<svg><mask id=m><rect width=99999 height=99999 fill=white /></mask></svg><div style='width:99999px;height:99999px;background:red;mask:url(#m)'></div>", &[]);
    assert!(images(&h).len() <= 1);
    let total: usize = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushEffect { mask: Some(m), .. } = i { Some(m) } else { None }).flat_map(|m| &m.layers).flat_map(|l| &l.items).filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None }).map(|i| i.rgba.len()).sum();
    assert!(total <= 4 * gloria::svg::MAX_PIXELS, "{total}");
}

#[test]
fn the_transform_properties_of_css_move_the_elements_of_a_drawing() {
    let mut h = load(
        "<style>svg { display: block } .t { transform: translate(50%) } .b { transform-box: fill-box } .c { transform: scale(.5); transform-origin: center }</style>\
         <svg id=a width=40 height=10><rect width=10 height=10 class=t /></svg><svg id=b width=40 height=10><rect width=10 height=10 class='t b' /></svg>\
         <svg id=c width=40 height=10><g class=c><rect width=40 height=10 /></g></svg><svg id=d width=40 height=10><rect width=40 height=10 class='c b' transform='translate(20)' /></svg>\
         <svg id=e width=40 height=10 style='zoom: 2'><rect width=10 height=10 transform='translate(10)' style='translate: 10px' /></svg>",
        &[],
    );
    let full = |h: &Harness, id: &str| {
        let i = drawing(h, id);
        (0..i.width).filter(|x| px(i, *x, i.height / 2)[3] > 127).collect::<Vec<_>>()
    };
    for (id, range) in [("a", 20..30), ("b", 5..15), ("c", 10..30), ("d", 10..30), ("e", 40..60)] {
        assert_eq!(full(&h, id), range.collect::<Vec<_>>(), "{id}");
    }
    let code = "const s = getComputedStyle(document.querySelector('.b')); return [s.transformOrigin, s.transformBox, getComputedStyle(document.querySelector('svg')).transformBox, CSS.supports('transform-box', 'stroke-box')];";
    assert_eq!(eval(&mut h, code), "[\"0px 0px\",\"fill-box\",\"view-box\",false]");
    // The functions of the DOM read the same transform.
    assert_eq!(eval(&mut h, "const r = document.querySelector('#a rect'); return [r.getCTM().e, r.getBoundingClientRect().x, document.elementFromPoint(25, 5) === r];"), "[20,20,true]");
    h.page.check_incremental().expect("the incremental update");
    // The attribute is a presentational hint: `none` wins over it, and the box of an outermost element has it too.
    eval(&mut h, "const r = document.querySelector('#e rect'); r.style.translate = 'none'; r.style.transform = 'none'; document.querySelector('#a rect').removeAttribute('class'); document.querySelector('#a rect').setAttribute('transform', 'translate(3)'); return 0;");
    assert_eq!((full(&h, "e")[0], full(&h, "a")[0]), (0, 3));
    h.page.check_incremental().expect("the incremental update");
    // A file has the same properties in its style sheet.
    let file = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='10'><style>.t { transform: translate(50%); transform-box: fill-box } .n { transform: none }</style><rect width='10' height='10' class='t'/><rect width='10' height='10' class='n' transform='translate(30)' fill='red'/></svg>";
    let h = load("<img id=i src='/a.svg' alt=a>", &[("/a.svg", "image/svg+xml", file)]);
    assert_eq!(full(&h, "i"), (0..15).collect::<Vec<_>>());
}

#[test]
fn the_effects_of_css_have_values_between_two_values_of_svg() {
    let mut h = load(
        "<style>@keyframes dash { from { stroke-dasharray: 0, 200; stroke-dashoffset: 0 } to { stroke-dasharray: 40px 200px; stroke-dashoffset: -20px } } @keyframes fill { to { fill: lime; fill-opacity: 0 } }\
         path { stroke: red; stroke-width: 10; animation: dash 1s linear forwards } rect { animation: fill 1s linear; color: blue; fill: currentColor; stroke-width: 2; transition: stroke-width 1s linear }</style>\
         <svg id=a width=100 height=10 style='display: block'><path d='M0 5H100' /></svg><svg id=b width=10 height=10 style='display: block'><rect width=10 height=10 /></svg>",
        &[],
    );
    h.clock.advance(500.0);
    h.settle();
    let i = drawing(&h, "a");
    assert_eq!([5, 15, 25, 35].map(|x| px(i, x, 5)[3]), [0, 255, 255, 0]);
    let [r, g, b, a] = px(drawing(&h, "b"), 5, 5);
    assert!(r == 0 && g.abs_diff(128) < 3 && b.abs_diff(128) < 3 && a.abs_diff(128) < 3, "{r} {g} {b} {a}");
    eval(&mut h, "document.querySelector('rect').style.strokeWidth = '6px'; return 0;");
    h.clock.advance(250.0);
    h.settle();
    assert_eq!(eval(&mut h, "return getComputedStyle(document.querySelector('rect')).strokeWidth;"), "\"3px\"");
}

#[test]
fn the_boxes_of_transforms_in_transforms_have_a_limit() {
    // The box of each group needs the boxes of the groups in it, with their transforms.
    let start = std::time::Instant::now();
    let groups = "<g>".repeat(400);
    let h = load(&format!("<style>g, rect {{ transform-box: fill-box; transform-origin: center; rotate: 1deg }}</style><svg id=a width=20 height=20>{groups}{}</svg>", "<rect width=9 height=9 />".repeat(200)), &[]);
    assert_eq!(px(drawing(&h, "a"), 19, 19)[3], 0);
    assert!(start.elapsed() < std::time::Duration::from_secs(if cfg!(debug_assertions) { 40 } else { 5 }), "{:?}", start.elapsed());
}
