//! `border-image` (CSS Backgrounds 3, section 6): the parser, the display items, and the request of the image.
//! The geometry of the nine regions has unit tests in `paint/border_image.rs`.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use gloria::paint::DisplayItem;

/// A BMP of 30 by 30 pixels.
fn picture() -> Vec<u8> {
    let (w, h) = (30u32, 30u32);
    let size = w * h * 4;
    let mut out = b"BM".to_vec();
    out.extend((54 + size).to_le_bytes());
    out.extend([0; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 24]);
    out.extend((0..w * h).flat_map(|i| [i as u8, 0, 0, 255]));
    out
}

const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='30'><rect width='30' height='30' fill='red'/></svg>";

fn load(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.net.respond("GET", &format!("{ORIGIN}/a.bmp"), ScriptedResponse::new(200, "image/bmp", &picture()));
    h.net.respond("GET", &format!("{ORIGIN}/a.svg"), ScriptedResponse::new(200, "image/svg+xml", SVG.as_bytes()));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The images of the list: the part of the image, and the place relative to the box of an element.
fn images(h: &Harness, id: &str) -> Vec<(Rect, Rect)> {
    let r = h.rect(id);
    let items = h.page.display_list().items.iter();
    items
        .filter_map(|i| match i {
            DisplayItem::Image { rect, source, .. } => Some((*source, Rect::new(rect.x - r.x, rect.y - r.y, rect.width, rect.height))),
            _ => None,
        })
        .collect()
}

fn borders(h: &Harness) -> usize {
    h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Border { .. })).count()
}

const BOX: &str = "<style>#b{width:80px;height:40px;margin:20px;border:10px solid red}</style><div id=b></div>";

#[test]
fn an_image_takes_the_place_of_the_border() {
    let h = load(&format!("{BOX}<style>#b{{border-image:url(/a.bmp) 10}}</style>"));
    let all = images(&h, "b");
    assert_eq!((all.len(), borders(&h)), (8, 0));
    assert_eq!(all[0], (Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(0.0, 0.0, 10.0, 10.0)));
    assert_eq!(all[1], (Rect::new(10.0, 0.0, 10.0, 10.0), Rect::new(10.0, 0.0, 80.0, 10.0)));
    assert_eq!(all[7], (Rect::new(20.0, 20.0, 10.0, 10.0), Rect::new(90.0, 50.0, 10.0, 10.0)));
    // An image that does not load: the border of the style.
    let h = load(&format!("{BOX}<style>#b{{border-image:url(/no.bmp) 10}}</style>"));
    assert_eq!((images(&h, "b").len(), borders(&h)), (0, 1));
}

#[test]
fn fill_width_outset_and_repeat() {
    let h = load(&format!("{BOX}<style>#b{{border-image:url(/a.bmp) 10 fill / 5px 2 10% auto / 3px 1 round stretch}}</style>"));
    let all = images(&h, "b");
    // The area is 3 pixels larger at the top and at the bottom, and 10 pixels at the two sides.
    assert_eq!(all[0].1, Rect::new(-10.0, -3.0, 10.0, 5.0));
    let last = all[all.len() - 1].1;
    assert_eq!((last.right(), last.bottom(), last.width), (110.0, 63.0, 20.0));
    assert!((last.height - 6.6).abs() < 1e-3);
    // The top edge is 90 pixels long with tiles of 5 pixels.
    assert_eq!(all.iter().filter(|(s, d)| s.x == 10.0 && s.y == 0.0 && d.height == 5.0).count(), 18);
    assert!(all.iter().any(|(s, _)| s.x == 10.0 && s.y == 10.0));
}

#[test]
fn a_gradient_is_one_image_for_the_box() {
    let h = load(&format!("{BOX}<style>#b{{border-image:linear-gradient(45deg, red, blue) 10}}</style>"));
    let parts = |h: &Harness| -> Vec<(Rect, gloria::paint::Gradient)> {
        let items = h.page.display_list().items.iter();
        items.filter_map(|i| if let DisplayItem::Gradient { rect, gradient, .. } = i { Some((*rect, gradient.clone())) } else { None }).collect()
    };
    let transforms = |h: &Harness| -> Vec<[f32; 6]> { h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushTransform { matrix } = i { Some(*matrix) } else { None }).collect() };
    let all = parts(&h);
    assert_eq!((all.len(), borders(&h), transforms(&h).len()), (8, 0, 0));
    // Each part has the gradient of the full image.
    assert!(all.iter().all(|p| p.1.shape == all[0].1.shape && p.1.stops == all[0].1.stops));
    let r = h.rect("b");
    assert_eq!(all[7].0, Rect::new(r.x + 90.0, r.y + 50.0, 10.0, 10.0));
    // A part with a different size is a part of the same gradient with a transform.
    let h = load(&format!("{BOX}<style>#b{{border-image:linear-gradient(45deg, red, blue) 5}}</style>"));
    let (all, matrices) = (parts(&h), transforms(&h));
    assert_eq!((all.len(), matrices.len()), (8, 8));
    assert_eq!((all[0].0, matrices[0]), (Rect::new(0.0, 0.0, 5.0, 5.0), [2.0, 0.0, 0.0, 2.0, r.x, r.y]));
}

#[test]
fn an_svg_file_is_drawn_for_the_size_of_the_corners() {
    let h = load(&format!("{BOX}<style>#b{{border-width:20px;border-image:url(/a.svg) 10}}</style>"));
    let sizes: Vec<_> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Image { image, source, .. } => Some((h.page.image(*image).expect("the drawing").width, *source)),
            _ => None,
        })
        .collect();
    assert_eq!(sizes.len(), 8);
    assert_eq!(sizes[0], (60, Rect::new(0.0, 0.0, 20.0, 20.0)));
    // A drawing keeps its ratio, so the two axes have one scale: the larger one.
    let h = load(&format!("{BOX}<style>#b{{border-width:20px 5px;border-image:url(/a.svg) 10}}</style>"));
    let drawn = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Image { image, source, .. } = i { Some((h.page.image(*image).expect("the drawing"), *source)) } else { None });
    let (image, source) = drawn.expect("an image");
    assert_eq!((image.width, image.height, source), (60, 60, Rect::new(0.0, 0.0, 20.0, 20.0)));
}

#[test]
fn a_box_without_a_border_shows_the_image_if_the_width_is_a_length() {
    let h = load("<style>div{width:80px;height:40px;margin:20px}</style><div id=b style='border-image:url(/a.bmp) 10 / 5px'></div>");
    assert_eq!(images(&h, "b").len(), 8);
    let h = load("<style>div{width:80px;height:40px;margin:20px}</style><div id=b style='border-image:url(/a.bmp) 10'></div>");
    assert_eq!(images(&h, "b").len(), 0);
}

#[test]
fn a_fieldset_keeps_the_gap_of_its_legend() {
    let h = load("<fieldset id=b style='border:10px solid;border-image:linear-gradient(red,blue) 10'><legend>a</legend>b</fieldset>");
    let items = &h.page.display_list().items;
    let clip = items.iter().position(|i| matches!(i, DisplayItem::PushClipPolygon { .. })).expect("the clip");
    assert!(matches!(items[clip + 1], DisplayItem::Gradient { .. }));
}

#[test]
fn a_wrapped_inline_box_shows_parts_of_one_border() {
    let h = load("<div style='width:100px'><span id=b style='border:10px solid;border-image:url(/a.bmp) 10'>aaaaaaaa bbbbbbbb</span></div>");
    let left = |s: &Rect| s.x == 0.0 && s.y == 10.0;
    let right = |s: &Rect| s.x == 20.0 && s.y == 10.0;
    let all = images(&h, "b");
    // The clip of each fragment hides the side that the other fragment has.
    let clips = h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::PushClip { .. })).count();
    assert_eq!((clips, all.iter().filter(|i| left(&i.0)).count(), all.iter().filter(|i| right(&i.0)).count()), (2, 2, 2));
}

#[test]
fn the_number_of_the_items_has_a_limit() {
    let h = load("<div id=b style='width:300px;height:30000px;border:0.01px solid;border-image:url(/a.bmp) 10 fill / 0.01px / 0 repeat'></div>");
    let count = h.page.display_list().items.len();
    assert!(count > 8 && count < 10_000, "{count}");
}

#[test]
fn the_syntax() {
    let mut h = load("<div id=b></div><div id=c></div><style>#c{border-image-source:url(a.bmp)}</style>");
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('c')).borderImageSource"), format!("url(\"{ORIGIN}/a.bmp\")"));
    let code = r#"
        const b = document.getElementById('b'), names = ['source', 'slice', 'width', 'outset', 'repeat'];
        const of = (v) => { b.style.cssText = ''; b.style.borderImage = v; const s = getComputedStyle(b); return names.map((n) => s.getPropertyValue('border-image-' + n)).join(' | '); };
        ["none", "url(/a.bmp) 30% 5 fill round", "fill 1 2 3 4 / 5px 10% auto / 2 stretch space", "url(/a.bmp) 1 / / 3px"].map(of).join('\n');
    "#;
    assert_eq!(
        eval(&mut h, code).replace(ORIGIN, ""),
        "none | 100% | 1 | 0 | stretch\n\
         url(\"/a.bmp\") | 30% 5 fill | 1 | 0 | round\n\
         none | 1 2 3 4 fill | 5px 10% auto | 2 | stretch space\n\
         url(\"/a.bmp\") | 1 | 1 | 3px | stretch"
    );
    let code = r#"[['border-image', 'url(a.png) 30 round'], ['-webkit-border-image', 'url(a.png) 30'], ['border-image-slice', '10 fill 10'], ['border-image-slice', 'fill 10% 3'],
        ['border-image-width', 'auto 1 2px 3%'], ['border-image-outset', '1 2px'], ['border-image-repeat', 'space round'],
        ['border-image-slice', '-1'], ['border-image-slice', '10px'], ['border-image-slice', 'fill'], ['border-image-outset', '10%'], ['border-image-width', '-1px'],
        ['border-image', '1 / 2'], ['border-image', 'url(a.png) / 2'], ['border-image', 'url(a.png) 1 1 1 1 1'], ['border-image-repeat', 'no-repeat']
        ].map((p) => +CSS.supports(p[0], p[1])).join('')"#;
    assert_eq!(eval(&mut h, code), "1101111000001000");
}

#[test]
fn the_border_shorthand_resets_the_image() {
    let mut h = load(BOX);
    let code = "const b = document.getElementById('b'); b.style.borderImage = 'linear-gradient(red,blue) 1'; b.style.border = '1px solid'; getComputedStyle(b).borderImageSource";
    assert_eq!(eval(&mut h, code), "none");
    assert_eq!(borders(&h), 1);
}

#[test]
fn a_new_image_needs_no_layout() {
    let mut h = load(BOX);
    let before = gloria::work::boxes();
    eval(&mut h, "document.getElementById('b').style.borderImage = 'linear-gradient(red,blue) 1'");
    assert_eq!((borders(&h), gloria::work::boxes() - before), (0, 0));
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_color_of_a_gradient_can_be_the_text_color() {
    let h = load("<div style='color:lime;width:50px;height:50px;border:5px solid;border-image:linear-gradient(currentcolor,currentcolor) 5'></div>");
    let found = h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Gradient { gradient, .. } if gradient.stops.iter().all(|s| s.1 == Color::rgb(0, 255, 0))));
    assert!(found);
}

#[test]
fn the_url_is_relative_to_the_style_sheet() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/css/a.css"), ScriptedResponse::new(200, "text/css", b"div{height:9px;border:3px solid;border-image:url(x.bmp) 10}"));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html("<link rel=stylesheet href=/css/a.css><div></div>"));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    let urls: Vec<String> = h.net.requests().iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls[2..], [format!("{ORIGIN}/css/x.bmp")]);
}

#[test]
fn the_text_of_the_shorthand() {
    let mut h = load("<div id=b></div>");
    let code = r#"
        const b = document.getElementById('b');
        ["none", "url(/a.bmp) 30% 5 fill round", "fill 1 2 1 2 / 5px 10% auto / 2 stretch space", "url(/a.bmp) 1 / / 3px", "url(/a.bmp) 4 4 / calc(1px + 1%)"]
            .map((v) => { b.style.cssText = ''; b.style.borderImage = v; return b.style.borderImage; }).join('\n');
    "#;
    assert_eq!(
        eval(&mut h, code),
        "none\n\
         url(\"/a.bmp\") 30% 5 fill / 1 / 0 round\n\
         none 1 2 fill / 5px 10% auto / 2 stretch space\n\
         url(\"/a.bmp\") 1 / 1 / 3px stretch\n\
         url(\"/a.bmp\") 4 / calc(1% + 1px) / 0 stretch"
    );
    // `border` resets the image, and it cannot represent a border with an image.
    assert_eq!(eval(&mut h, "b.style.cssText = 'border:1px solid red'; b.style.border"), "1px solid red");
    assert_eq!(eval(&mut h, "b.style.borderImage = 'url(/a.bmp) 1'; b.style.border"), "");
    assert_eq!(eval(&mut h, "b.style.border = '1px solid red'; b.style.borderImage"), "none");
    assert_eq!(eval(&mut h, "getComputedStyle(b).borderImage"), "none 100% / 1 / 0 stretch");
}
