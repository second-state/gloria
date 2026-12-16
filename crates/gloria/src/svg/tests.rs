//! Tests of the renderer: an SVG file goes to pixels.

use super::*;
use crate::host::FixedText;
use crate::paint::Image;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const NONE: [u8; 4] = [0, 0, 0, 0];

fn parse(body: &str) -> Document {
    Document::parse(body.as_bytes()).expect("an SVG document")
}

/// Draws a document with one pixel for each CSS pixel.
fn draw(body: &str, w: u32, h: u32) -> Image {
    parse(body).render(&mut FixedText::new(), w as f32, h as f32, w, h)
}

/// Draws the content of an `svg` element of 8 by 8 pixels.
fn draw8(content: &str) -> Image {
    draw(&format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='8' height='8'>{content}</svg>"), 8, 8)
}

fn px(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2], image.rgba[i + 3]]
}

/// The pixels of the image as one letter for each pixel: `R`, `G`, `B`, `K` for black, `.` for transparent,
/// and `?` for each other color.
fn picture(image: &Image) -> Vec<String> {
    (0..image.height)
        .map(|y| {
            (0..image.width)
                .map(|x| match px(image, x, y) {
                    RED => 'R',
                    GREEN => 'G',
                    BLUE => 'B',
                    BLACK => 'K',
                    NONE => '.',
                    _ => '?',
                })
                .collect()
        })
        .collect()
}

#[test]
fn basic_shapes() {
    let image = draw8("<rect x='1' y='2' width='3' height='4' fill='red'/><polygon points='5,0 8,0 8,3 5,3' fill='blue'/>");
    assert_eq!(picture(&image), [".....BBB", ".....BBB", ".RRR.BBB", ".RRR....", ".RRR....", ".RRR....", "........", "........"]);
    // A circle: the center is full, the corners of its box are empty, and the edge has a part of the color.
    let image = draw8("<circle cx='4' cy='4' r='4' fill='red'/>");
    assert_eq!(px(&image, 4, 4), RED);
    assert_eq!(px(&image, 0, 0)[3], 0);
    assert!((1..255).contains(&px(&image, 1, 1)[3]));
    // The area of the circle is 16 pi = 50.27 pixels.
    let sum: f32 = image.rgba.chunks(4).map(|p| p[3] as f32 / 255.0).sum();
    assert!((sum - 50.27).abs() < 0.4, "{sum}");
    let image = draw8("<ellipse cx='4' cy='4' rx='4' ry='2' fill='red'/>");
    assert_eq!((px(&image, 1, 4), px(&image, 4, 1)[3]), (RED, 0));
    // A line has only a stroke. A polyline is not closed.
    let image = draw8("<line x1='0' y1='4' x2='8' y2='4' stroke='blue' stroke-width='2' fill='red'/>");
    assert_eq!(picture(&image)[2..6], ["........", "BBBBBBBB", "BBBBBBBB", "........"]);
    let image = draw8("<polyline points='1,1 7,1 7,7' fill='none' stroke='red' stroke-width='2'/>");
    assert_eq!((px(&image, 4, 1), px(&image, 7, 4), px(&image, 3, 4)), (RED, RED, NONE));
    // A rectangle with round corners: the corner pixel is not full.
    let image = draw8("<rect width='8' height='8' rx='2' fill='red'/>");
    assert_eq!((px(&image, 0, 0)[3] < 200, px(&image, 4, 0)), (true, RED));
}

#[test]
fn the_fill_is_black_and_the_stroke_is_none_at_the_start() {
    let image = draw8("<rect width='4' height='4'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 5)), (BLACK, NONE));
    let image = draw8("<path d='M0 0h8v8h-8z M2 2h4v4h-4z' fill-rule='evenodd'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 3, 3)), (BLACK, NONE));
    let image = draw8("<path d='M0 0h8v8h-8z M2 2h4v4h-4z'/>");
    assert_eq!(px(&image, 3, 3), BLACK);
}

#[test]
fn properties_inherit() {
    let image = draw8("<g fill='red' stroke='blue' stroke-width='2'><rect x='2' y='2' width='4' height='4'/><rect x='3' y='3' width='2' height='2' stroke='none' fill='green'/></g>");
    assert_eq!((px(&image, 1, 3), px(&image, 2, 3), px(&image, 3, 3)), (BLUE, BLUE, GREEN));
    // `currentColor` is the value of `color`.
    let image = draw8("<g color='red'><rect width='4' height='4' fill='currentColor'/><g color='blue'><rect x='4' width='4' height='4' fill='currentColor'/></g></g>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1)), (RED, BLUE));
    // The `style` attribute and a `style` element.
    let image = draw8("<style>.a { fill: blue } rect { fill: red }</style><rect width='4' height='4'/><rect class='a' x='4' width='4' height='4'/><rect y='4' width='4' height='4' style='fill:green'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1), px(&image, 1, 5)), (RED, BLUE, GREEN));
    // `display: none` and `visibility: hidden`. A child can be visible again.
    let image = draw8("<rect width='8' height='4' fill='red' display='none'/><g visibility='hidden'><rect width='8' height='4' fill='red'/><rect y='4' width='8' height='4' fill='blue' visibility='visible'/></g>");
    assert_eq!((px(&image, 1, 1), px(&image, 1, 5)), (NONE, BLUE));
}

#[test]
fn transforms() {
    let image = draw8("<g transform='translate(4 0)'><rect width='2' height='2' fill='red' transform='scale(2)'/></g>");
    assert_eq!(picture(&image)[..5], ["....RRRR", "....RRRR", "....RRRR", "....RRRR", "........"]);
    // A quarter turn around the center moves the top left square to the top right.
    let image = draw8("<rect width='4' height='4' fill='red' transform='rotate(90 4 4)'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1)), (NONE, RED));
    let image = draw8("<rect width='4' height='4' fill='red' transform='matrix(1 0 0 1 2 4)'/>");
    assert_eq!((px(&image, 1, 5), px(&image, 2, 5), px(&image, 2, 3)), (NONE, RED, NONE));
}

#[test]
fn the_view_box_maps_to_the_image() {
    let svg = |attrs: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' {attrs}><rect width='4' height='2' fill='red'/></svg>");
    // The default alignment puts the view box in the middle.
    let image = draw(&svg("viewBox='0 0 4 2'"), 8, 8);
    assert_eq!(picture(&image), ["........", "........", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "........", "........"]);
    let image = draw(&svg("viewBox='0 0 4 2' preserveAspectRatio='xMidYMin'"), 8, 8);
    assert_eq!((px(&image, 0, 0), px(&image, 0, 4)), (RED, NONE));
    let image = draw(&svg("viewBox='0 0 4 2' preserveAspectRatio='xMidYMax meet'"), 8, 8);
    assert_eq!((px(&image, 0, 3), px(&image, 0, 4)), (NONE, RED));
    let image = draw(&svg("viewBox='0 0 4 2' preserveAspectRatio='none'"), 8, 8);
    assert!(image.rgba.chunks(4).all(|p| p == RED));
    // `slice` fills the image, and the image clips the rest.
    let image = draw(&svg("viewBox='0 0 4 2' preserveAspectRatio='xMinYMin slice'"), 8, 8);
    assert!(image.rgba.chunks(4).all(|p| p == RED));
    // The origin of the view box.
    let image = draw(&svg("viewBox='2 0 4 4'"), 8, 8);
    assert_eq!((px(&image, 3, 1), px(&image, 4, 1), px(&image, 1, 4)), (RED, NONE, NONE));
    // An SVG file without a view box: the natural size is the view box, so a larger box scales the drawing.
    let image = draw(&svg("width='4' height='2'"), 8, 4);
    assert!(image.rgba.chunks(4).all(|p| p == RED));
    // The device pixel ratio gives more pixels for the same box.
    let image = parse(&svg("width='4' height='2'")).render(&mut FixedText::new(), 4.0, 2.0, 8, 4);
    assert!((image.width, image.height) == (8, 4) && image.rgba.chunks(4).all(|p| p == RED));
}

#[test]
fn the_natural_size() {
    let natural = |attrs: &str| {
        let n = parse(&format!("<svg {attrs}/>")).natural();
        (n.width, n.height, n.ratio_only)
    };
    assert_eq!(natural("width='20' height='10'"), (20.0, 10.0, false));
    assert_eq!(natural("width='1in' height='12pt'"), (96.0, 16.0, false));
    assert_eq!(natural("width='2em' height='1em'"), (32.0, 16.0, false));
    assert_eq!(natural(""), (300.0, 150.0, false));
    assert_eq!(natural("width='100%' height='100%'"), (300.0, 150.0, false));
    assert_eq!(natural("viewBox='0 0 10 20'"), (300.0, 600.0, true));
    assert_eq!(natural("width='40' viewBox='0 0 10 20'"), (40.0, 80.0, false));
    assert_eq!(natural("height='40' viewBox='0 0 10 20'"), (20.0, 40.0, false));
    assert_eq!(natural("height='40'"), (300.0, 40.0, false));
    assert_eq!(natural("width='40' viewBox='0 0 0 20'"), (40.0, 150.0, false));
    // The root must be `svg`, and the text must be XML.
    assert!(Document::parse(b"<html/>").is_none());
    assert!(Document::parse(b"\x89PNG").is_none());
    assert!(Document::parse(b"  \n<?xml version='1.0'?><svg/>").is_some());
    assert!(sniff(b"\xEF\xBB\xBF <svg/>") && !sniff(b"GIF89a"));
}

#[test]
fn strokes() {
    // A closed square with a stroke of 2: the stroke is 1 pixel at each side of the outline.
    let image = draw8("<rect x='2' y='2' width='4' height='4' fill='none' stroke='red' stroke-width='2'/>");
    assert_eq!(picture(&image), ["........", ".RRRRRR.", ".RRRRRR.", ".RR..RR.", ".RR..RR.", ".RRRRRR.", ".RRRRRR.", "........"]);
    // Dashes: 2 on, 2 off.
    let image = draw8("<line x1='0' y1='1' x2='8' y2='1' stroke='red' stroke-width='2' stroke-dasharray='2'/>");
    assert_eq!(picture(&image)[0], "RR..RR..");
    let image = draw8("<line x1='0' y1='1' x2='8' y2='1' stroke='red' stroke-width='2' stroke-dasharray='2 2' stroke-dashoffset='2'/>");
    assert_eq!(picture(&image)[0], "..RR..RR");
    // Caps: `square` makes the line longer.
    let image = draw8("<line x1='2' y1='1' x2='6' y2='1' stroke='red' stroke-width='2' stroke-linecap='square'/>");
    assert_eq!(picture(&image)[0], ".RRRRRR.");
    let image = draw8("<line x1='2' y1='1' x2='6' y2='1' stroke='red' stroke-width='2'/>");
    assert_eq!(picture(&image)[0], "..RRRR..");
    // The opacity of a stroke applies one time where the parts of the stroke overlap.
    let image = draw8("<polyline points='1,1 7,1 7,7' fill='none' stroke='red' stroke-width='2' stroke-opacity='0.5'/>");
    assert_eq!((px(&image, 4, 1), px(&image, 7, 1), px(&image, 7, 4)), ([255, 0, 0, 128], [255, 0, 0, 128], [255, 0, 0, 128]));
    // A stroke width in percent, and a width of zero.
    let image = draw8("<line x1='0' y1='4' x2='8' y2='4' stroke='red' stroke-width='25%'/>");
    assert_eq!((px(&image, 4, 3), px(&image, 4, 4), px(&image, 4, 2)), (RED, RED, NONE));
    let image = draw8("<line x1='0' y1='4' x2='8' y2='4' stroke='red' stroke-width='0'/>");
    assert!(image.rgba.iter().all(|b| *b == 0));
}

#[test]
fn opacity_makes_a_group() {
    // Two squares that overlap: the opacity of the group applies to the result, so the overlap has no other color.
    let image = draw8("<g opacity='0.5'><rect width='6' height='6' fill='red'/><rect x='2' y='2' width='6' height='6' fill='red'/></g>");
    assert_eq!((px(&image, 1, 1), px(&image, 4, 4), px(&image, 7, 7), px(&image, 7, 0)), ([255, 0, 0, 128], [255, 0, 0, 128], [255, 0, 0, 128], NONE));
    // `fill-opacity` applies to each shape.
    let image = draw8("<g fill-opacity='0.5' fill='red'><rect width='6' height='6'/><rect x='2' y='2' width='6' height='6'/></g>");
    assert_eq!((px(&image, 1, 1), px(&image, 4, 4)), ([255, 0, 0, 128], [255, 0, 0, 192]));
    // The opacity of a shape applies to its fill and its stroke together.
    let image = draw8("<rect x='2' y='2' width='4' height='4' fill='red' stroke='red' stroke-width='2' opacity='0.5'/>");
    assert_eq!((px(&image, 2, 2), px(&image, 1, 1)), ([255, 0, 0, 128], [255, 0, 0, 128]));
    assert!(draw8("<rect width='8' height='8' opacity='0'/>").rgba.iter().all(|b| *b == 0));
}

#[test]
fn use_shows_another_element() {
    // The content of `defs` does not show. `use` moves its target by `x` and `y`, and the target inherits from it.
    let image = draw8("<defs><rect id='r' width='2' height='2'/></defs><use href='#r' fill='red'/><use xlink:href='#r' x='4' y='4' fill='blue'/>");
    assert_eq!(picture(&image), ["RR......", "RR......", "........", "........", "....BB..", "....BB..", "........", "........"]);
    // A `symbol` shows only through `use`. Its view box scales it to the size of the `use` element.
    let image = draw8("<symbol id='s' viewBox='0 0 2 2'><rect width='1' height='2' fill='red'/></symbol><use href='#s' x='4' width='4' height='4'/>");
    assert_eq!(picture(&image)[..5], ["....RR..", "....RR..", "....RR..", "....RR..", "........"]);
    // A symbol without a size on the `use` element has the size of the viewport, and it clips its content.
    let image = draw8("<symbol id='s'><rect x='-4' width='20' height='2' fill='red'/></symbol><use href='#s' x='2'/>");
    assert_eq!(picture(&image)[0], "..RRRRRR");
    // A nested `svg` element has a position, a size, and a view box, and it clips.
    let image = draw8("<svg x='2' y='2' width='4' height='4' viewBox='0 0 2 2'><rect x='-9' y='-9' width='10' height='10' fill='red'/><rect x='1' y='1' width='9' height='9' fill='blue'/></svg>");
    assert_eq!(picture(&image), ["........", "........", "..RR....", "..RR....", "....BB..", "....BB..", "........", "........"]);
    let image = draw8("<svg x='2' y='2' width='4' height='4' overflow='visible'><rect x='-9' y='-9' width='10' height='10' fill='red'/></svg>");
    assert_eq!(px(&image, 0, 0), RED);
    // A reference that goes in a circle ends, and a reference to another file shows nothing.
    let image = draw8("<g id='a'><rect width='2' height='2' fill='red'/><use href='#a' x='2'/><use href='#b'/></g><g id='b'><use href='#a' y='2'/></g><use href='other.svg#a' fill='blue'/><use href='#nothing'/>");
    assert_eq!(picture(&image)[0], "RR......");
}

#[test]
fn gradients() {
    let stops = "<stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/>";
    // The default vector goes from the left side to the right side of the bounding box.
    let image = draw8(&format!("<linearGradient id='g'>{stops}</linearGradient><rect x='4' width='4' height='8' fill='url(#g)'/>"));
    assert_eq!(px(&image, 3, 0), NONE);
    let (left, right) = (px(&image, 4, 4), px(&image, 7, 4));
    assert!(left[0] > 200 && left[2] < 50 && right[2] > 200 && right[0] < 50, "{left:?} {right:?}");
    // With `userSpaceOnUse` the vector is in the coordinates of the shape: the middle of the image is half red.
    let image = draw8(&format!("<linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' x2='0' y1='0' y2='8'>{stops}</linearGradient><rect width='8' height='8' fill='url(#g)'/>"));
    assert_eq!(px(&image, 0, 3), px(&image, 7, 3));
    assert!(px(&image, 4, 0)[0] > 230 && (px(&image, 4, 4)[0] as i32 - 112).abs() < 8, "{:?}", px(&image, 4, 4));
    // A gradient takes its stops and its attributes from the gradient that `href` names.
    let image = draw8(&format!("<linearGradient id='base' x2='0' y2='1'>{stops}</linearGradient><linearGradient id='g' xlink:href='#base'/><rect width='8' height='8' fill='url(#g)'/>"));
    assert!(px(&image, 4, 0)[0] > 230 && px(&image, 4, 7)[2] > 230);
    // `gradientTransform` turns the gradient.
    let image = draw8(&format!("<linearGradient id='g' gradientTransform='rotate(90)'>{stops}</linearGradient><rect width='8' height='8' fill='url(#g)'/>"));
    assert!(px(&image, 4, 0)[0] > 230 && px(&image, 4, 7)[2] > 230 && px(&image, 0, 4) == px(&image, 7, 4));
    // A radial gradient: red in the center, blue at the corners.
    let image = draw8(&format!("<radialGradient id='g'>{stops}</radialGradient><rect width='8' height='8' fill='url(#g)'/>"));
    assert!(px(&image, 4, 4)[0] > 200 && px(&image, 0, 0) == BLUE && px(&image, 1, 4) == px(&image, 6, 3));
    // `spreadMethod`: the gradient starts again after its end.
    let image = draw8(&format!("<linearGradient id='g' x2='0.5' spreadMethod='repeat'>{stops}</linearGradient><rect width='8' height='8' fill='url(#g)'/>"));
    assert_eq!(px(&image, 0, 0), px(&image, 4, 0));
    // The opacity and the color of a stop, with the `style` attribute and with percent.
    let image = draw8("<linearGradient id='g'><stop offset='0%' style='stop-color:#00f;stop-opacity:0.5'/><stop offset='100%' stop-color='blue' stop-opacity='.5'/></linearGradient><rect width='8' height='8' fill='url(#g)'/>");
    assert_eq!(px(&image, 4, 4), [0, 0, 255, 128]);
    // One stop is one color. No stop, a gradient that is not there, and a `pattern` are no paint; a color after
    // the reference is the paint then.
    let image = draw8("<linearGradient id='g'><stop stop-color='red'/></linearGradient><rect width='8' height='8' fill='url(#g)'/>");
    assert_eq!(px(&image, 4, 4), RED);
    let image = draw8("<linearGradient id='g'/><pattern id='p'><rect width='8' height='8'/></pattern><rect width='8' height='4' fill='url(#g)'/><rect width='8' height='4' fill='url(#p)'/><rect y='4' width='8' height='4' fill='url(#nothing) blue'/><rect width='4' height='4' fill='url(#nothing)'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 6, 1), px(&image, 4, 6)), (NONE, NONE, BLUE));
    // A stroke with a gradient.
    let image = draw8(&format!("<linearGradient id='g'>{stops}</linearGradient><line x1='0' y1='4' x2='8' y2='4' stroke='url(#g)' stroke-width='2' gradientUnits='x'/>"));
    assert_eq!(px(&image, 4, 4)[3], 0, "a line has a bounding box without a height, so the gradient does not show");
}

#[test]
fn clip_paths() {
    let image = draw8("<clipPath id='c'><rect x='2' y='2' width='2' height='4'/><rect x='4' y='2' width='2' height='2'/></clipPath><rect width='8' height='8' fill='red' clip-path='url(#c)'/>");
    assert_eq!(picture(&image), ["........", "........", "..RRRR..", "..RRRR..", "..RR....", "..RR....", "........", "........"]);
    // The units of the bounding box, on a group.
    let image = draw8("<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='0.5' height='1'/></clipPath><g clip-path='url(#c)'><rect x='4' width='4' height='4' fill='red'/><rect x='4' y='4' width='4' height='4' fill='blue'/></g>");
    assert_eq!(picture(&image)[3..5], ["....RR..", "....BB.."]);
    // The transform of the element applies to its clip path. A clip path that is not there clips nothing.
    let image = draw8("<clipPath id='c'><circle cx='2' cy='2' r='2'/></clipPath><rect width='4' height='4' fill='red' clip-path='url(#c)' transform='translate(4 4)'/><rect width='2' height='2' fill='blue' clip-path='url(#nothing)'/>");
    assert_eq!((px(&image, 5, 5), px(&image, 4, 4)[3] < 128, px(&image, 3, 3), px(&image, 0, 0)), (RED, true, NONE, BLUE));
    // `clip-rule`, and a `use` element in a clip path.
    let image = draw8("<defs><path id='p' d='M0 0h8v8h-8z M2 2h4v4h-4z'/></defs><clipPath id='c' clip-rule='evenodd'><use href='#p'/></clipPath><rect width='8' height='8' fill='red' clip-path='url(#c)'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 4, 4)), (RED, NONE));
    // A clip path with no shape clips all of the element.
    let image = draw8("<clipPath id='c'><title>x</title></clipPath><rect width='8' height='8' fill='red' clip-path='url(#c)'/>");
    assert!(image.rgba.iter().all(|b| *b == 0));
}

#[test]
fn masks() {
    // White shows the element, black hides it, and gray shows a part.
    let image = draw8("<mask id='m'><rect width='4' height='8' fill='white'/><rect x='4' width='2' height='8' fill='#808080'/><rect x='6' width='2' height='8' fill='black'/></mask><rect width='8' height='8' fill='red' mask='url(#m)'/>");
    assert_eq!((px(&image, 1, 1), px(&image, 7, 1)), (RED, NONE));
    assert!((px(&image, 5, 1)[3] as i32 - 128).abs() < 3, "{:?}", px(&image, 5, 1));
    // The content of a mask inherits from the mask, not from the element that uses it.
    let image = draw8("<mask id='m' fill='white'><rect width='4' height='8'/></mask><g fill='black' mask='url(#m)'><rect width='8' height='8' fill='red'/></g>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1)), (RED, NONE));
    // A mask that uses itself ends.
    let image = draw8("<mask id='m'><rect width='8' height='8' fill='white' mask='url(#m)'/></mask><rect width='8' height='8' fill='red' mask='url(#m)'/>");
    assert!(image.rgba.iter().all(|b| *b == 0));
}

#[test]
fn elements_that_are_not_implemented_show_nothing() {
    let image = draw8(
        "<image href='data:image/png;base64,AAAA' width='8' height='8'/>\
         <foreignObject width='8' height='8'><div xmlns='http://www.w3.org/1999/xhtml' style='background:red'>x</div></foreignObject>\
         <filter id='f'><feFlood flood-color='red'/></filter><marker id='k'><rect width='8' height='8'/></marker>\
         <script>throw 1</script><animate attributeName='x'/><x:rect xmlns:x='urn:x' width='8' height='8'/><unknown><rect width='8' height='8'/></unknown>",
    );
    assert!(image.rgba.iter().all(|b| *b == 0));
    // `switch` shows its first child that the engine draws.
    let image = draw8("<rect width='4' height='4' fill='red'/><switch><foreignObject/><rect x='4' width='4' height='4' fill='blue'/><rect width='8' height='8'/></switch>");
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1), px(&image, 5, 5)), (RED, BLUE, NONE));
    // A link is a group.
    assert_eq!(px(&draw8("<a href='https://example.org/'><rect width='8' height='8' fill='red'/></a>"), 4, 4), RED);
}

#[test]
fn the_limits_for_input_that_is_not_trusted() {
    // A very large box gives an image inside the limits.
    for (w, h) in [(1e9, 1e9), (1e9, 1.0), (5000.0, 5000.0), (f32::INFINITY, 10.0)] {
        if let Some((pw, ph)) = raster_size(w, h, 2.0) {
            assert!(pw <= MAX_SIDE && ph <= MAX_SIDE && pw as usize * ph as usize <= MAX_PIXELS, "{w} {h}: {pw} {ph}");
        }
    }
    assert_eq!(raster_size(100.0, 50.0, 2.0), Some((200, 100)));
    assert_eq!(raster_size(0.2, 0.2, 1.0), Some((1, 1)));
    assert_eq!(raster_size(0.0, 10.0, 1.0), None);
    assert_eq!(raster_size(f32::NAN, 10.0, 1.0), None);
    let (w, h) = raster_size(6000.0, 3000.0, 1.0).unwrap();
    assert!((w as f32 / h as f32 - 2.0).abs() < 0.01);
    // `render` does not trust its caller.
    let image = parse("<svg/>").render(&mut FixedText::new(), 10.0, 10.0, 100_000, 100_000);
    assert_eq!((image.width, image.height), (1, 1));
    // Each `use` shows the level below two times: 2^40 squares. The count of the visits ends the drawing.
    let mut body = String::from("<rect id='l0' width='1' height='1' fill='red'/>");
    for i in 1..=40 {
        body.push_str(&format!("<g id='l{i}'><use href='#l{}'/><use href='#l{}'/></g>", i - 1, i - 1));
    }
    let image = draw8(&body);
    assert_eq!(px(&image, 0, 0), RED);
    // Numbers that are very large or not numbers.
    let image = draw8("<circle r='1e38' cx='NaN'/><path d='M0 0L1e38 1e38 -1e38 1e38z' transform='scale(1e30)'/><rect width='8' height='8' transform='matrix(0 0 0 0 0 0)'/><rect width='1e30' height='1e30' fill='red'/>");
    assert_eq!(px(&image, 4, 4), RED);
    // Many dashes on a long line, and very many stops.
    let image = draw8("<line x1='0' y1='4' x2='1e7' y2='4' stroke='red' stroke-width='2' stroke-dasharray='0.001'/>");
    assert_eq!(image.width, 8);
    let stops = "<stop offset='0.5' stop-color='red'/>".repeat(10_000);
    let image = draw8(&format!("<linearGradient id='g'>{stops}</linearGradient><rect width='8' height='8' fill='url(#g)'/>"));
    assert_eq!(px(&image, 4, 4), RED);
    // Elements that nest deep: the parser has a limit, and the renderer checks the stack.
    let deep = format!("<svg>{}<rect width='8' height='8' fill='red'/>{}</svg>", "<g>".repeat(400), "</g>".repeat(400));
    assert_eq!(draw(&deep, 8, 8).width, 8);
    assert!(Document::parse(format!("<svg>{}{}</svg>", "<g>".repeat(600), "</g>".repeat(600)).as_bytes()).is_none());
    // Groups with opacity that nest deeper than the limit of the layers show nothing, and they do not fail.
    let deep = format!("<svg>{}<rect width='8' height='8' fill='red'/>{}</svg>", "<g opacity='0.9'>".repeat(70), "</g>".repeat(70));
    assert!(draw(&deep, 8, 8).rgba.iter().all(|b| *b == 0));
}

// The host of the tests draws a character as a rectangle with a width of half the font size, from the baseline to
// 0.8 of the font size above it. With the font size 10, a character is 5 by 8 pixels.

/// Draws the content of an `svg` element of 40 by 10 pixels with the font size 10, and gives one row of it.
fn row(content: &str, y: usize) -> String {
    picture(&draw(&format!("<svg width='40' height='10' font-size='10'>{content}</svg>"), 40, 10))[y].clone()
}

#[test]
fn text_shows_the_outlines_of_the_host() {
    let image = draw("<svg width='40' height='10'><text x='5' y='9' font-size='10' fill='red'>a b</text></svg>", 40, 10);
    let rows = picture(&image);
    assert_eq!(rows[0], ".".repeat(40));
    assert!(rows[1..9].iter().all(|r| r == ".....RRRRR.....RRRRR...................."), "{rows:?}");
    assert_eq!(rows[9], ".".repeat(40));
    // White space characters become one space, and the spaces at the start and at the end go away.
    assert_eq!(row("<text y='9' fill='red'>\n  a \t\n b  </text>", 4), "RRRRR.....RRRRR.........................");
    assert_eq!(row("<text y='9' fill='red' xml:space='preserve'> a  b</text>", 4), ".....RRRRR..........RRRRR...............");
    assert_eq!(row("<text y='9' fill='red' style='white-space:pre'> a</text>", 4), ".....RRRRR..............................");
    // A CDATA section and a character reference are text. A comment is not.
    assert_eq!(row("<text y='9' fill='red'>a<![CDATA[b]]><!-- x -->&#x63;</text>", 4), "RRRRRRRRRRRRRRR.........................");
    // A stroke and a fill. A text with `display: none` or `visibility: hidden` does not show.
    let image = draw("<svg width='40' height='10'><text x='2' y='9' font-size='10' fill='red' stroke='blue' stroke-width='2'>a</text></svg>", 40, 10);
    assert_eq!((px(&image, 1, 5), px(&image, 2, 5), px(&image, 4, 5), px(&image, 7, 5)), (BLUE, BLUE, RED, BLUE));
    assert_eq!(row("<text y='9' fill='red'><tspan visibility='hidden'>a</tspan>b<tspan display='none'>c</tspan>d</text>", 4), ".....RRRRRRRRRR.........................");
    // A `tspan` outside of a text element shows nothing.
    assert_eq!(row("<tspan y='9' fill='red'>a</tspan>", 4), ".".repeat(40));
}

#[test]
fn the_positions_of_the_characters() {
    // Lists of positions: the last value of `x` does not repeat.
    assert_eq!(row("<text x='0 10 30' y='9' fill='red'>abcd</text>", 4), "RRRRR.....RRRRR...............RRRRRRRRRR");
    assert_eq!(row("<text x='0' dx='5 5 5' y='9' fill='red'>abcd</text>", 4), ".....RRRRR.....RRRRR.....RRRRRRRRRR.....");
    // A `tspan` has its own lists. The list of the `text` element counts the characters of the `tspan`.
    assert_eq!(row("<text x='0 5 20' y='9' fill='red'>a<tspan x='10' fill='blue'>bc</tspan></text>", 4), "RRRRR.....BBBBB.....BBBBB...............");
    assert_eq!(row("<text y='9' fill='red'>a<tspan dx='5' fill='blue'>b</tspan>c</text>", 4), "RRRRR.....BBBBBRRRRR....................");
    // `y` and `dy`.
    let image = draw("<svg width='20' height='20'><text font-size='10' y='8' dy='0 4' fill='red'>ab</text></svg>", 20, 20);
    assert_eq!((px(&image, 2, 1), px(&image, 7, 1), px(&image, 7, 11), px(&image, 2, 11)), (RED, NONE, RED, NONE));
    // Units and percentages.
    assert_eq!(row("<text x='1em' y='90%' fill='red'>a</text>", 4), "..........RRRRR.........................");
    // `rotate` turns each character around the start of its baseline. The last value repeats.
    let image = draw("<svg width='20' height='20'><text font-size='10' x='2 12' y='10' rotate='90' fill='red'>ab</text></svg>", 20, 20);
    assert_eq!((px(&image, 5, 12), px(&image, 9, 14), px(&image, 5, 8), px(&image, 15, 12)), (RED, RED, NONE, RED));
}

#[test]
fn the_anchor_and_the_baseline() {
    assert_eq!(row("<text x='20' y='9' fill='red' text-anchor='middle'>ab</text>", 4), "...............RRRRRRRRRR...............");
    assert_eq!(row("<text x='20' y='9' fill='red' text-anchor='end'>ab</text>", 4), "..........RRRRRRRRRR....................");
    // Each position starts a chunk, and the anchor applies to each chunk.
    assert_eq!(row("<text x='20' y='9' fill='red' text-anchor='end'>ab<tspan x='40'>c</tspan></text>", 4), "..........RRRRRRRRRR...............RRRRR");
    assert_eq!(row("<text x='20' y='9' fill='red' text-anchor='end'>a<tspan fill='blue'>b</tspan></text>", 4), "..........RRRRRBBBBB....................");
    // From right to left, the start is the right side.
    assert_eq!(row("<text x='20' y='9' fill='red' direction='rtl'>\u{5d0}\u{5d1}</text>", 4), "..........RRRRRRRRRR....................");
    assert_eq!(row("<text x='20' y='9' fill='red' direction='rtl' text-anchor='end'>\u{5d0}</text>", 4), "....................RRRRR...............");
    // Text from right to left in a text from left to right: the order on the screen is the other one.
    assert_eq!(row("<text y='9' fill='red'>a<tspan fill='blue'>\u{5d0}</tspan><tspan fill='green'>\u{5d1}</tspan></text>", 4), "RRRRRGGGGGBBBBB.........................");
    let top = |attrs: &str| {
        let image = draw(&format!("<svg width='10' height='40'><text y='20' font-size='20' fill='red' {attrs}>a</text></svg>"), 10, 40);
        (0..40).find(|y| px(&image, 2, *y)[3] > 127).unwrap()
    };
    // The host has an ascent of 0.8, a descent of 0.2, and an x-height of 0.5.
    assert_eq!(top(""), 4);
    assert_eq!(top("dominant-baseline='middle'"), 9);
    assert_eq!(top("dominant-baseline='central'"), 10);
    assert_eq!(top("dominant-baseline='hanging'"), 17);
    assert_eq!(top("dominant-baseline='text-before-edge'"), 20);
    assert_eq!(top("dominant-baseline='text-after-edge'"), 0);
    assert_eq!(top("style='dominant-baseline:central'"), 10);
    let image = draw("<svg width='20' height='40'><text y='20' font-size='20' fill='red'>a<tspan baseline-shift='5' fill='blue'>b</tspan></text></svg>", 20, 40);
    assert_eq!((px(&image, 12, 0), px(&image, 12, 14), px(&image, 12, 16), px(&image, 2, 16)), (BLUE, BLUE, NONE, RED));
}

#[test]
fn spacing_and_text_length() {
    assert_eq!(row("<text y='9' fill='red' letter-spacing='5'>ab</text>", 4), "RRRRR.....RRRRR.........................");
    assert_eq!(row("<text y='9' fill='red' word-spacing='5'>a b</text>", 4), "RRRRR..........RRRRR....................");
    assert_eq!(row("<text y='9' fill='red' letter-spacing='5' text-anchor='end' x='20'>ab</text>", 4), "RRRRR.....RRRRR.........................");
    assert_eq!(row("<text y='9' fill='red' textLength='40'>abc</text>", 4), "RRRRR............RRRRR.............RRRRR".replace("RRRRR............RRRRR.............RRRRR", &row("<text y='9' fill='red'><tspan x='0'>a</tspan><tspan x='17.5'>b</tspan><tspan x='35'>c</tspan></text>", 4)));
    assert_eq!(row("<text y='9' fill='red' textLength='30' lengthAdjust='spacingAndGlyphs'>a b</text>", 4), "RRRRRRRRRR..........RRRRRRRRRR..........");
    // A text with a length and an anchor.
    assert_eq!(row("<text x='40' y='9' fill='red' textLength='20' text-anchor='end'>ab</text>", 4), "....................RRRRR..........RRRRR");
}

#[test]
fn text_on_a_path() {
    // A path that goes down: the text turns by 90 degrees.
    let path = "<defs><path id='p' d='M10 5V35'/></defs>";
    let image = draw(&format!("<svg width='40' height='40'>{path}<text font-size='10' fill='red'><textPath href='#p'>ab</textPath></text></svg>"), 40, 40);
    assert_eq!((px(&image, 12, 6), px(&image, 17, 14), px(&image, 12, 16), px(&image, 8, 8)), (RED, RED, NONE, NONE));
    // The offset of the start, and an anchor in the middle of the path. A character outside of the path does not show.
    let image = draw(&format!("<svg width='40' height='40'>{path}<text font-size='10' fill='red' text-anchor='middle'><textPath href='#p' startOffset='50%'>ab</textPath></text></svg>"), 40, 40);
    assert_eq!((px(&image, 12, 14), px(&image, 12, 16), px(&image, 12, 24), px(&image, 12, 26)), (NONE, RED, RED, NONE));
    let image = draw(&format!("<svg width='40' height='40'>{path}<text font-size='10' fill='red'><textPath href='#p' startOffset='28'>ab</textPath></text></svg>"), 40, 40);
    assert!(image.rgba.iter().all(|b| *b == 0));
    // The transform of the path applies. A path that is not there shows nothing.
    let image = draw("<svg width='40' height='40'><path id='p' d='M0 0H30' fill='none' transform='translate(5 10)'/><text font-size='10' fill='red'><textPath href='#p'>a</textPath><textPath href='#q'>b</textPath></text></svg>", 40, 40);
    assert_eq!((px(&image, 6, 4), px(&image, 4, 4), px(&image, 11, 4)), (RED, NONE, NONE));
}

#[test]
fn text_in_the_other_places() {
    // A clip path, a mask, a symbol, and a link.
    assert_eq!(row("<clipPath id='c'><text y='9'>a b</text></clipPath><rect width='40' height='10' fill='red' clip-path='url(#c)'/>", 4), "RRRRR.....RRRRR.........................");
    assert_eq!(row("<mask id='m'><text y='9' fill='white'>a b</text></mask><rect width='40' height='10' fill='red' mask='url(#m)'/>", 4), "RRRRR.....RRRRR.........................");
    assert_eq!(row("<defs><text id='t' y='9'>a</text></defs><use href='#t' fill='red'/><use href='#t' x='10' fill='blue'/>", 4), "RRRRR.....BBBBB.........................");
    assert_eq!(row("<text y='9' fill='red'>a<a href='x' fill='blue'>b</a></text>", 4), "RRRRRBBBBB..............................");
    // A gradient has the box of the full text: the two characters have different colors.
    let image = draw("<svg width='10' height='10'><linearGradient id='g'><stop offset='0.5' stop-color='red'/><stop offset='0.5' stop-color='blue'/></linearGradient><text font-size='10' y='9' fill='url(#g)'>a<tspan>b</tspan></text></svg>", 10, 10);
    assert_eq!((px(&image, 2, 4), px(&image, 7, 4)), (RED, BLUE));
    // The font size: keywords, percentages of the parent, and the shorthand.
    assert_eq!(row("<g font-size='5'><text y='9' font-size='200%' fill='red'>a</text></g>", 4), "RRRRR...................................");
    assert_eq!(row("<text y='9' style='font: italic bold 2em/1 Arial, sans-serif' fill='red'>a</text>", 4), "RRRRRRRRRR..............................");
    assert_eq!(row("<style>text { font: 20px serif; text-anchor: end }</style><text x='20' y='9' fill='red'>a</text>", 4), "..........RRRRRRRRRR....................");
    // A very small font and a very large font get their outlines at another size.
    let image = draw("<svg width='40' height='10' viewBox='0 0 0.4 0.1'><text y='0.09' font-size='0.1' fill='red'>a</text></svg>", 40, 10);
    assert_eq!(picture(&image)[4], "RRRRR...................................");
    let image = draw("<svg width='40' height='10' viewBox='0 0 40000 10000'><text y='9000' font-size='10000' fill='red'>a</text></svg>", 40, 10);
    assert_eq!(picture(&image)[4], "RRRRR...................................");
}

#[test]
fn text_that_is_not_trusted() {
    // The number of the characters has a limit, and the text of a `use` element counts each time.
    let text = "a".repeat(super::text::MAX_CHARS + 10);
    let image = draw8(&format!("<rect width='8' height='8' fill='red'/><text y='8'>{text}</text><text y='8' fill='blue' font-size='16'>b</text>"));
    assert_eq!(px(&image, 1, 1), BLACK);
    let mut body = format!("<text id='l0' y='8'>{}</text>", "a ".repeat(1000));
    for i in 1..=30 {
        body.push_str(&format!("<g id='l{i}'><use href='#l{}'/><use href='#l{}'/></g>", i - 1, i - 1));
    }
    assert_eq!(draw8(&body).width, 8);
    // A long list of positions counts too.
    let list = "1 ".repeat(1_000_000);
    let image = draw8(&format!("<text x='{list}' dx='{list}' rotate='{list}' y='8'>a</text>"));
    assert_eq!(image.width, 8);
    // Numbers that are very large or not numbers.
    for attrs in ["font-size='1e30'", "font-size='-1'", "font-size='0'", "x='1e38' dx='1e38'", "textLength='1e38'", "textLength='-1'", "rotate='1e38'", "letter-spacing='1e38'", "font-size='1e-30'"] {
        assert_eq!(draw8(&format!("<text {attrs} y='8'>ab</text>")).width, 8, "{attrs}");
    }
    // A text on a path that is the text, and elements that nest deep in a text.
    assert_eq!(draw8("<text id='t' y='8'><textPath href='#t'>ab</textPath></text>").width, 8);
    let deep = format!("<text y='8' font-size='16' fill='red'>{}a{}</text>", "<tspan>".repeat(400), "</tspan>".repeat(400));
    assert_eq!(px(&draw8(&deep), 1, 4), RED);
}

/// A PNG file with a red pixel at the left and a blue pixel at the right.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR42mP4z8AAQv8BD/kD/Zh51wAAAAAASUVORK5CYII=";

/// The rows of the drawing of a content in an `svg` element of `w` by `h` pixels.
fn grid(w: u32, h: u32, content: &str) -> Vec<String> {
    picture(&draw(&format!("<svg width='{w}' height='{h}'>{content}</svg>"), w, h))
}

#[test]
fn patterns() {
    let tile = "<rect width='2' height='2' fill='red'/><rect x='2' y='2' width='2' height='2' fill='blue'/>";
    let fill = "<rect width='8' height='4' fill='url(#p)'/>";
    let checks = ["RR..RR..", "RR..RR..", "..BB..BB", "..BB..BB"];
    assert_eq!(grid(8, 4, &format!("<pattern id='p' width='4' height='4' patternUnits='userSpaceOnUse'>{tile}</pattern>{fill}")), checks);
    // Parts of the bounding box, a view box, and parts of the bounding box for the content.
    assert_eq!(grid(8, 4, &format!("<pattern id='p' width='.5' height='1'>{tile}</pattern>{fill}")), checks);
    assert_eq!(grid(8, 4, &format!("<pattern id='p' width='50%' height='100%' viewBox='0 0 4 4'>{tile}</pattern>{fill}")), checks);
    let content = "<rect width='.25' height='.5' fill='red'/><rect x='.25' y='.5' width='.25' height='.5' fill='blue'/>";
    assert_eq!(grid(8, 4, &format!("<pattern id='p' width='.5' height='1' patternContentUnits='objectBoundingBox'>{content}</pattern>{fill}")), checks);
    // The position of the tile moves the content. A transform, and a pattern that takes its content from another one.
    assert_eq!(grid(8, 4, &format!("<pattern id='p' x='2' width='4' height='4' patternUnits='userSpaceOnUse'>{tile}</pattern>{fill}"))[0], "..RR..RR");
    assert_eq!(grid(8, 4, &format!("<pattern id='q' width='2' height='2' patternUnits='userSpaceOnUse'><rect width='1' height='2' fill='red'/></pattern><pattern id='p' href='#q' patternTransform='scale(2)'/>{fill}"))[3], "RR..RR..");
    // The opacity of the fill, and a stroke with a pattern.
    let image = draw(&format!("<svg width='8' height='4'><pattern id='p' width='4' height='4' patternUnits='userSpaceOnUse'>{tile}</pattern><rect width='8' height='4' fill='url(#p)' fill-opacity='.5'/></svg>"), 8, 4);
    assert_eq!(px(&image, 0, 0), [255, 0, 0, 128]);
    assert_eq!(grid(8, 4, &format!("<pattern id='p' width='4' height='4' patternUnits='userSpaceOnUse'>{tile}</pattern><path d='M0 1H8' stroke='url(#p)' stroke-width='2'/>"))[0], "RR..RR..");
    // A pattern without a size or without content gives no paint. One that fills itself ends.
    for p in ["<pattern id='p' height='1'><rect width='9' height='9'/></pattern>", "<pattern id='p' width='1' height='1'/>", "<pattern id='p' width='1' height='1'><rect width='9' height='9' fill='url(#p)'/></pattern>"] {
        assert_eq!(grid(8, 4, &format!("{p}{fill}")), ["........"; 4], "{p}");
    }
}

#[test]
fn markers() {
    let square = |attrs: &str| format!("<marker id='m' markerWidth='2' markerHeight='2' markerUnits='userSpaceOnUse' {attrs}><rect width='2' height='2' fill='red'/></marker>");
    let path = |attrs: &str| format!("<path d='M1 1H5V5' fill='none' {attrs}/>");
    let all = "marker-start='url(#m)' marker-mid='url(#m)' marker-end='url(#m)'";
    assert_eq!(grid(8, 8, &format!("{}{}", square(""), path(all))), ["........", ".RR..RR.", ".RR..RR.", "........", "........", ".....RR.", ".....RR.", "........"]);
    assert_eq!(grid(8, 8, &format!("{}{}", square("refX='1' refY='1'"), path("style='marker-end:url(#m)'"))), ["........", "........", "........", "........", "....RR..", "....RR..", "........", "........"]);
    // The size is a multiple of the width of the stroke, and the view box scales the content.
    let marker = "<marker id='m' viewBox='0 0 10 10' refX='center' refY='5' markerWidth='2' markerHeight='2'><rect width='10' height='10' fill='red'/></marker>";
    assert_eq!(grid(8, 4, &format!("{marker}<line x1='4' y1='2' x2='9' y2='2' stroke-width='2' marker-start='url(#m)'/>")), ["..RRRR.."; 4]);
    // The viewport of the marker clips its content, unless `overflow` is `visible`.
    let wide = |attrs: &str| format!("<marker id='m' markerWidth='2' markerHeight='1' {attrs}><rect width='4' height='1' fill='red'/></marker><line x2='1' marker-start='url(#m)'/>");
    assert_eq!((grid(8, 1, &wide("")), grid(8, 1, &wide("overflow='visible'"))), (vec!["RR......".to_string()], vec!["RRRR....".to_string()]));
    // `orient`: the arrow has its tip at the right, so after the turn the tip is at the bottom.
    let arrow = |orient: &str| format!("<marker id='m' orient='{orient}' markerWidth='9' markerHeight='9' overflow='visible' markerUnits='userSpaceOnUse'><rect y='-1' width='4' height='2' fill='blue'/></marker>");
    assert_eq!(grid(4, 6, &format!("{}<path d='M2 0V2' marker-end='url(#m)'/>", arrow("auto"))), ["....", "....", ".BB.", ".BB.", ".BB.", ".BB."]);
    assert_eq!(grid(6, 2, &format!("{}<path d='M4 1H6' marker-start='url(#m)'/>", arrow("auto-start-reverse")))[0], "BBBB..");
    assert_eq!(grid(4, 4, &format!("{}<path d='M2 0H6' marker-start='url(#m)'/>", arrow("0.25turn")))[3], ".BB.");
    // The content inherits from the `marker` element. Only the four shapes with vertices have markers.
    let content = "<g fill='blue'><marker id='m' markerWidth='1' markerHeight='1'><rect width='1' height='1'/></marker></g>";
    assert_eq!(grid(2, 1, &format!("{content}<g fill='red' marker-end='url(#m)'><polyline points='0 0 1 0'/><rect width='0' height='1'/></g>")), [".B"]);
    assert_eq!(grid(2, 1, &format!("{content}<rect width='2' height='1' fill='none' marker-start='url(#m)'/>")), [".."]);
}

#[test]
fn image_elements() {
    let image = |attrs: &str, url: &str| format!("<image {attrs} href=\"{url}\"/>");
    assert_eq!(grid(8, 4, &image("width='8' height='4'", PNG))[0].replace('?', ""), "RR" .to_string() + "BB");
    assert_eq!(grid(4, 4, &image("width='4' height='4' preserveAspectRatio='none' transform='translate(1 0)'", PNG)).len(), 4);
    // The natural size, one side from the ratio, and the alignment of the view box.
    assert_eq!(grid(4, 2, &image("", PNG)), ["RB..", "...."]);
    let file = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='2' height='1'%3E%3Crect width='1' height='1' fill='red'/%3E%3Crect x='1' width='1' height='1' fill='blue'/%3E%3C/svg%3E";
    assert_eq!(grid(8, 2, &image("width='4'", file)), ["RRBB....", "RRBB...."]);
    assert_eq!(grid(8, 4, &image("x='1' width='4' height='4'", file)), [".........".get(..8).unwrap(), ".RRBB...", ".RRBB...", "........"]);
    assert_eq!(grid(8, 4, &image("width='4' height='4' preserveAspectRatio='xMinYMin slice'", file)), ["RRRR...."; 4]);
    // A file with only a view box fills the rectangle.
    let file = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'%3E%3Crect width='1' height='1' fill='green'/%3E%3C/svg%3E";
    assert_eq!(grid(6, 2, &image("width='6' height='2'", file)), ["..GG.."; 2]);
    // The ids of a file are not the ids of the document, and the picture is in a group with an opacity.
    let drawing = draw(&format!("<svg width='4' height='2'><linearGradient id='g'><stop stop-color='red'/></linearGradient><g opacity='.5'>{}</g></svg>", image("width='4' height='2'", "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'%3E%3Crect width='9' height='9' fill='url(%23g) blue'/%3E%3C/svg%3E")), 4, 2);
    assert_eq!(px(&drawing, 1, 1), [0, 0, 255, 128]);
    // A URL of another file has no picture: a file loads nothing.
    for url in ["a.png", "http://a.test/a.png", "data:image/png;base64,AAAA", "data:,", "#a"] {
        assert_eq!(grid(4, 2, &image("width='4' height='2'", url)), ["...."; 2], "{url}");
    }
    // A picture that is much larger than its place keeps the colors of all its pixels.
    let mut stripes = String::from("data:image/svg+xml,");
    stripes.push_str("%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/%3E");
    assert_eq!(grid(4, 1, &image("width='4' height='1'", &stripes)), ["...."]);
}

#[test]
fn a_smaller_picture_has_the_mean_of_its_pixels() {
    // Eight columns, black and white, in one pixel.
    let px: Vec<u8> = (0..64).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
    let texture = raster::Texture::new(px, 8, 8, Tf::scale(0.125, 0.125), false).expect("a texture");
    let mut layer = raster::Layer::new(1, 1);
    let mut edges = Vec::new();
    raster::add_polygon(&mut edges, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], &Tf::IDENTITY);
    layer.fill(&mut edges, false, &raster::Paint::Texture(Box::new(texture)), 1.0, &mut 1000);
    assert!((126..=130).contains(&layer.px[0]), "{:?}", layer.px);
}

#[test]
fn switch_paint_order_and_vector_effect() {
    let rect = |attrs: &str, color: &str| format!("<rect width='2' height='1' fill='{color}' {attrs}/>");
    let switch = |items: &[(&str, &str)]| grid(2, 1, &format!("<switch>{}</switch>", items.iter().map(|(a, c)| rect(a, c)).collect::<String>()))[0].clone();
    assert_eq!(switch(&[("systemLanguage='de'", "red"), ("systemLanguage='fr, en-US'", "blue"), ("", "green")]), "BB");
    assert_eq!(switch(&[("systemLanguage=''", "red"), ("requiredExtensions='http://a.test/'", "red"), ("requiredFeatures='x'", "green")]), "GG");
    assert_eq!(grid(2, 1, &rect("systemLanguage='de'", "red")), [".."]);
    let order = |value: &str| grid(6, 1, &format!("<path d='M0 0H4V1H0Z' fill='red' stroke='blue' stroke-width='4' paint-order='{value}'/>"))[0].clone();
    assert_eq!((order("normal"), order("stroke"), order("fill"), order("stroke fill markers")), ("BBBBBB".into(), "RRRRBB".into(), "BBBBBB".into(), "RRRRBB".into()));
    assert_eq!(order("fill stroke fill"), "BBBBBB");
    let line = |attrs: &str| grid(1, 8, &format!("<g transform='scale(4)'><path d='M0 1H4' stroke='red' stroke-width='2' {attrs}/></g>")).concat();
    assert_eq!((line(""), line("vector-effect='non-scaling-stroke'")), ("RRRRRRRR".into(), "...RR...".into()));
}

#[test]
fn the_region_and_the_type_of_a_mask() {
    let masked = |mask: &str, content: &str| grid(8, 1, &format!("<mask id='m' {mask}>{content}</mask><rect width='4' height='1' fill='red' mask='url(#m)'/>"))[0].clone();
    let white = "<rect width='99' height='99' fill='white'/>";
    assert_eq!(masked("", white), "RRRR....");
    assert_eq!(masked("width='.5'  x='0'", white), "RR......");
    assert_eq!(masked("maskUnits='userSpaceOnUse' x='1' y='0' width='2' height='1'", white), ".RR.....");
    let black = "<rect width='2' height='99' fill='black'/>";
    assert_eq!((masked("", black), masked("mask-type='alpha'", black), masked("style='mask-type:alpha'", black)), ("........".into(), "RR......".into(), "RR......".into()));
    // An element without an area has no region in parts of its box.
    assert_eq!(grid(4, 2, &format!("<mask id='m'>{white}</mask><path d='M0 1H4' stroke='red' stroke-width='2' mask='url(#m)'/>")), ["...."; 2]);
}

#[test]
fn servers_that_are_not_trusted() {
    // Patterns, markers, and masks that use each other end. Each level has two uses of the next level.
    for (open, close, attr) in [
        ("<pattern id='ID' width='1' height='1'>", "</pattern>", "fill='url(#NEXT)'"),
        ("<marker id='ID' markerWidth='9' markerHeight='9'>", "</marker>", "marker-start='url(#NEXT)' marker-end='url(#NEXT)'"),
        ("<mask id='ID'>", "</mask>", "mask='url(#NEXT)'"),
        ("<clipPath id='ID'>", "</clipPath>", "clip-path='url(#NEXT)'"),
    ] {
        let mut body = String::new();
        for i in 0..40 {
            let shape = format!("<path d='M0 0H8V8H0Z' {}/>", attr.replace("NEXT", &format!("s{}", (i + 1) % 40)));
            body.push_str(&format!("{}{shape}{shape}{close}", open.replace("ID", &format!("s{i}"))));
        }
        body.push_str(&format!("<path d='M0 0H8V8H0Z' {}/>", attr.replace("NEXT", "s0")));
        assert_eq!(draw8(&body).width, 8, "{open}");
    }
    // A pattern with a tile of many pixels, or with very many tiles.
    for (w, scale) in [("1e9", "1"), ("1e-9", "1"), ("1e-30", "1"), ("1", "1e20"), ("1", "1e-20"), ("1", "0")] {
        let body = format!("<pattern id='p' width='{w}' height='{w}' patternUnits='userSpaceOnUse' patternTransform='scale({scale})'><rect width='9' height='9'/></pattern><rect width='8' height='8' fill='url(#p)'/>");
        assert_eq!(draw8(&body).width, 8, "{w} {scale}");
    }
    // Many markers on a path.
    let path = "L1 1 2 2".repeat(100_000);
    let body = format!("<marker id='m' markerWidth='9' markerHeight='9'><rect width='9' height='9'/></marker><path d='M0 0{path}' marker-mid='url(#m)'/>");
    assert_eq!(draw8(&body).width, 8);
    // A file in a file in a file: the counters are for all of them.
    let mut inner = String::from("<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='red'/></svg>");
    for level in 1..8 {
        let url = inner.bytes().map(|b| format!("%{b:02x}")).collect::<String>();
        inner = format!("<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><image href='data:,{url}'/></svg>");
        let shown = px(&draw(&inner, 8, 8), 4, 4);
        assert_eq!(shown, if level <= 4 { RED } else { NONE }, "{level}");
        if inner.len() > 2_000_000 {
            break;
        }
    }
}

/// Draws an element with a filter in a picture of 8 by 8 pixels. The colors of the filter are sRGB.
fn filtered(filter: &str, content: &str) -> Image {
    draw8(&format!("<filter id='f' x='0' y='0' width='8' height='8' filterUnits='userSpaceOnUse' color-interpolation-filters='sRGB'>{filter}</filter><g filter='url(#f)'>{content}</g>"))
}

const SQUARE: &str = "<rect x='2' y='2' width='4' height='4' fill='red'/>";
const FLOOD: &str = "<feFlood flood-color='blue' result='b'/>";

#[test]
fn filters_that_move_and_join_pictures() {
    for (filter, want) in [
        ("<feOffset dx='2' dy='-1'/>", ["........", "....RRRR", "....RRRR", "....RRRR", "....RRRR", "........", "........", "........"]),
        ("<feFlood x='1' y='1' width='2' height='3' flood-color='blue'/>", ["........", ".BB.....", ".BB.....", ".BB.....", "........", "........", "........", "........"]),
        (
            "<feOffset in='SourceGraphic' dx='-2' dy='-2' result='a'/><feFlood flood-color='blue' width='3' height='3'/><feMerge><feMergeNode in='a'/><feMergeNode/></feMerge>",
            ["BBBR....", "BBBR....", "BBBR....", "RRRR....", "........", "........", "........", "........"],
        ),
        ("<feMorphology operator='dilate' radius='1'/>", ["........", ".RRRRRR.", ".RRRRRR.", ".RRRRRR.", ".RRRRRR.", ".RRRRRR.", ".RRRRRR.", "........"]),
        ("<feMorphology operator='erode' radius='1 0'/>", ["........", "........", "...RR...", "...RR...", "...RR...", "...RR...", "........", "........"]),
        // The tile is the subregion of the input. The other pixels of the input do not show.
        (
            "<feFlood x='1' y='1' width='1' height='1' flood-color='blue'/><feOffset x='0' y='0' width='4' height='3'/><feTile/>",
            ["........", ".B...B..", "........", "........", ".B...B..", "........", "........", ".B...B.."],
        ),
        ("<feConvolveMatrix order='3' kernelMatrix='0 0 0 0 0 1 0 0 0'/>", ["........", "........", "...RRRR.", "...RRRR.", "...RRRR.", "...RRRR.", "........", "........"]),
        // A map without a change of the place, and one that moves the picture by a half of the scale: the two
        // channels are the alpha of the flood.
        ("<feDisplacementMap in2='SourceGraphic' scale='0'/>", ["........", "........", "..RRRR..", "..RRRR..", "..RRRR..", "..RRRR..", "........", "........"]),
        (
            "<feFlood flood-color='blue' result='b'/><feDisplacementMap in='SourceGraphic' in2='b' scale='4'/>",
            ["RRRR....", "RRRR....", "RRRR....", "RRRR....", "........", "........", "........", "........"],
        ),
    ] {
        assert_eq!(picture(&filtered(filter, SQUARE)), want, "{filter}");
    }
}

#[test]
fn filters_that_change_colors() {
    let at = |filter: &str, x: u32| px(&filtered(filter, SQUARE), x, 4);
    for (filter, inside, outside) in [
        (format!("{FLOOD}<feComposite in='SourceGraphic' in2='b' operator='in'/>"), RED, NONE),
        (format!("{FLOOD}<feComposite in='b' in2='SourceGraphic' operator='out'/>"), NONE, BLUE),
        (format!("{FLOOD}<feComposite in='b' in2='SourceGraphic' operator='xor'/>"), NONE, BLUE),
        (format!("{FLOOD}<feComposite in='b' in2='SourceGraphic' operator='atop'/>"), BLUE, NONE),
        (format!("{FLOOD}<feComposite in='SourceGraphic' in2='b' operator='arithmetic' k2='1' k3='1'/>"), [255, 0, 255, 255], BLUE),
        (format!("{FLOOD}<feBlend in='SourceGraphic' in2='b' mode='screen'/>"), [255, 0, 255, 255], BLUE),
        (format!("{FLOOD}<feBlend in='SourceGraphic' in2='b' mode='multiply'/>"), [0, 0, 0, 255], BLUE),
        ("<feColorMatrix values='0 0 0 0 0 0 0 0 0 0 1 0 0 0 0 0 0 0 1 0'/>".into(), BLUE, NONE),
        ("<feColorMatrix type='saturate' values='1'/>".into(), RED, NONE),
        // A matrix with the wrong number of values is the identity.
        ("<feColorMatrix values='1 2 3'/>".into(), RED, NONE),
        ("<feColorMatrix in='SourceGraphic' type='luminanceToAlpha'/>".into(), [0, 0, 0, 54], NONE),
        ("<feComponentTransfer><feFuncR type='table' tableValues='1 0'/><feFuncB type='linear' intercept='1'/></feComponentTransfer>".into(), BLUE, NONE),
        ("<feComponentTransfer><feFuncA type='discrete' tableValues='1 0'/></feComponentTransfer>".into(), NONE, [0, 0, 0, 255]),
        ("<feFlood flood-color='blue' flood-opacity='.2'/>".into(), [0, 0, 255, 51], [0, 0, 255, 51]),
        ("<feDropShadow dx='-2' dy='0' stdDeviation='0' flood-color='blue'/>".into(), RED, BLUE),
        ("<feGaussianBlur stdDeviation='0'/>".into(), RED, NONE),
        ("<feOffset in='SourceAlpha'/>".into(), [0, 0, 0, 255], NONE),
        ("<feDiffuseLighting surfaceScale='0' lighting-color='blue'><feDistantLight azimuth='0' elevation='90'/></feDiffuseLighting>".into(), BLUE, BLUE),
        // An input that is not there is the result before it.
        ("<feFlood flood-color='blue'/><feOffset in='none'/>".into(), BLUE, BLUE),
        // Without a light there is no picture. An element that is not a primitive does nothing.
        ("<feDiffuseLighting/>".into(), NONE, NONE),
        ("<feOffset/><rect/><desc/>".into(), RED, NONE),
    ] {
        assert_eq!((at(&filter, 4), at(&filter, 1)), (inside, outside), "{filter}");
    }
}

#[test]
fn a_filter_applies_before_the_clip_and_the_opacity() {
    let f = "<filter id='f' color-interpolation-filters='sRGB' x='0' y='0' width='8' height='8' filterUnits='userSpaceOnUse'><feFlood flood-color='blue'/></filter><clipPath id='c'><rect width='4' height='8'/></clipPath>";
    let image = draw8(&format!("{f}<rect width='8' height='8' filter='url(#f)' clip-path='url(#c)' opacity='.5'/>"));
    assert_eq!((px(&image, 1, 1), px(&image, 5, 1)), ([0, 0, 255, 128], NONE));
    // The colors of a filter are linear colors at the start.
    let image = draw8("<filter id='f'><feComponentTransfer><feFuncR type='linear' slope='.5'/></feComponentTransfer></filter><rect width='8' height='8' fill='red' filter='url(#f)'/>");
    assert_eq!(px(&image, 4, 4), [188, 0, 0, 255]);
    // The default filter region is the bounding box with a tenth of its size at each side.
    let image = draw("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><filter id='f'><feFlood flood-color='red'/></filter><rect x='5' y='5' width='10' height='10' filter='url(#f)'/></svg>", 20, 20);
    assert_eq!((px(&image, 3, 10), px(&image, 4, 10), px(&image, 15, 10), px(&image, 16, 10)), (NONE, RED, RED, NONE));
    // The functions of CSS, and a list. A name that is not there takes the full list away.
    let at = |filter: &str| {
        let image = draw8(&format!("<filter id='b' color-interpolation-filters='sRGB'><feOffset dx='2'/></filter><g filter='{filter}'><rect x='2' width='4' height='8' fill='red'/></g>"));
        [px(&image, 1, 4), px(&image, 3, 4), px(&image, 7, 4)]
    };
    assert_eq!(at("invert(1)"), [NONE, [0, 255, 255, 255], NONE]);
    assert_eq!(at("drop-shadow(2px 0 0 blue)"), [NONE, RED, BLUE]);
    assert_eq!(at("url(#b) invert(1)")[1], NONE);
    assert_eq!(at("url(#b) url(#none)"), [NONE, RED, NONE]);
    assert_eq!(at("nothing(1)"), [NONE, RED, NONE]);
    // A filter without a primitive, and one without an area: the element does not show.
    for filter in ["<filter id='f'/>", "<filter id='f' width='0'><feOffset/></filter>", "<filter id='f'><feOffset width='0' /></filter>"] {
        let image = draw8(&format!("{filter}<rect width='8' height='8' filter='url(#f)'/>"));
        assert_eq!(image.rgba.iter().filter(|b| **b != 0).count(), 0, "{filter}");
    }
    // A line has no bounding box with an area: a filter region in its parts gives no picture.
    assert!(draw8("<filter id='f'><feOffset/></filter><path d='M0 4H8' stroke='red' stroke-width='4' filter='url(#f)'/>").rgba.iter().all(|b| *b == 0));
}

#[test]
fn a_filter_with_a_turn_and_a_picture() {
    // The filter region turns with the element, and the offset is in its user space.
    let image = draw8("<filter id='f' color-interpolation-filters='sRGB' x='-1' y='-1' width='3' height='3'><feOffset dx='2'/></filter><rect x='2' y='-6' width='2' height='4' fill='red' filter='url(#f)' transform='rotate(90)'/>");
    assert_eq!((px(&image, 4, 2), px(&image, 4, 5), px(&image, 4, 7)), (NONE, RED, NONE));
    let data = "data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%274%27 height=%274%27%3E%3Crect width=%274%27 height=%274%27 fill=%27blue%27/%3E%3C/svg%3E";
    let image = filtered(&format!("<feImage href=\"{data}\" x='4' y='4' width='4' height='4'/>"), SQUARE);
    assert_eq!((px(&image, 3, 3), px(&image, 5, 5)), (NONE, BLUE));
    // A file starts no request, and an element of the document is not a picture.
    for href in ["https://example.org/a.png", "#k"] {
        let image = filtered(&format!("<feImage href='{href}'/>"), &format!("<g id='k'>{SQUARE}</g>"));
        assert!(image.rgba.iter().all(|b| *b == 0), "{href}");
    }
}

#[test]
fn filters_that_are_not_trusted() {
    let nonzero = |image: &Image| image.rgba.iter().any(|b| *b != 0);
    // The filter of an element in the filter does nothing: a filter draws no element.
    let image = draw8("<filter id='f' filter='url(#f)'><feOffset filter='url(#f)'/><g filter='url(#f)'/></filter><rect width='8' height='8' fill='red' filter='url(#f)'/>");
    assert_eq!(px(&image, 4, 4), RED);
    // The largest number of primitives.
    let image = filtered(&"<feOffset dx='1'/>".repeat(5000), SQUARE);
    assert!(!nonzero(&image));
    // Numbers that are not usual.
    for v in ["1e38", "-1e38", "1e-38", "1e999", "nan", "-5", "0", ""] {
        for filter in [
            format!("<feGaussianBlur stdDeviation='{v}'/>"),
            format!("<feOffset dx='{v}' dy='{v}'/>"),
            format!("<feMorphology operator='dilate' radius='{v}'/>"),
            format!("<feTurbulence baseFrequency='{v}' seed='{v}' numOctaves='{v}' stitchTiles='stitch'/>"),
            format!("<feDisplacementMap in2='SourceGraphic' scale='{v}' xChannelSelector='R'/>"),
            format!("<feConvolveMatrix order='{v}' kernelMatrix='1 1 1 1 1 1 1 1 1' divisor='{v}' bias='{v}' targetX='{v}'/>"),
            format!("<feSpecularLighting surfaceScale='{v}' specularExponent='{v}'><feSpotLight x='{v}' z='{v}' specularExponent='{v}' limitingConeAngle='{v}'/></feSpecularLighting>"),
            format!("<feComposite operator='arithmetic' in2='SourceGraphic' k1='{v}' k2='{v}' k4='{v}'/>"),
            format!("<feComponentTransfer><feFuncR type='gamma' amplitude='{v}' exponent='{v}' offset='{v}'/></feComponentTransfer>"),
            format!("<feFlood x='{v}' width='{v}' flood-opacity='{v}'/><feTile/>"),
            format!("<feDropShadow dx='{v}' stdDeviation='{v}'/>"),
        ] {
            filtered(&filter, SQUARE);
            draw8(&format!("<filter id='f' x='{v}' y='{v}' width='{v}' height='{v}' filterUnits='userSpaceOnUse' primitiveUnits='objectBoundingBox'>{filter}</filter><g filter='url(#f)' transform='scale({v}) rotate(3)'>{SQUARE}</g><g filter='url(#f)'>{SQUARE}</g>"));
        }
    }
    // The work of one drawing has a limit. These filters need more: the drawing stops.
    let start = std::time::Instant::now();
    let costly = format!("<filter id='f' x='0' y='0' width='1' height='1'>{}</filter>", "<feTurbulence baseFrequency='.1' numOctaves='9'/>".repeat(64));
    let many = "<rect width='2000' height='2000' filter='url(#f)'/>".repeat(1000);
    draw(&format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2000 2000'>{costly}{many}</svg>"), 2000, 2000);
    // The buffers of filters in filters have a limit too.
    let nested = format!("{}<rect width='2000' height='2000'/>{}", "<g filter='url(#f)'>".repeat(60), "</g>".repeat(60));
    draw(&format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2000 2000'><filter id='f'>{}</filter>{nested}</svg>", "<feMerge result='a'><feMergeNode/><feMergeNode in='a'/></feMerge>".repeat(30)), 2000, 2000);
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

/// The tests run on threads of their own: no other sheet has an anchor.
#[test]
fn the_anchors_of_a_file_do_not_change_the_state_of_the_page() {
    let file = "<svg xmlns='http://www.w3.org/2000/svg'><style>rect { left: anchor(--a left); anchor-name: --a }</style><rect style='width: anchor-size(--a width)'/></svg>";
    assert!(Document::parse(file.as_bytes()).is_some_and(|d| d.css.0.is_some()));
    assert!(!crate::css::math::has_anchor_functions());
}
