//! Tests of the rasterizer, the Text interface, and the file network. They make display lists by hand and read pixels.

use gloria::geom::{Color, Edges, Point, Radii, Rect};
use gloria::host::{FontId, FontQuery, FontSettings, Network, NetworkEvent, Request, RequestId, ResourceKind, TextHost};
use gloria::paint::{Backdrop, BlendMode, BorderStyle, DisplayItem, DisplayList, GroupMask, MaskComposite, MaskLayer, Filter, Gradient, GradientShape, Image, ImageId, Sampling};
use gloria_ref::{CosmicText, FileNetwork, render, save_png};
use tiny_skia::Pixmap;

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 128, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const WHITE: (u8, u8, u8) = (255, 255, 255);

fn no_images(_: ImageId) -> Option<&'static Image> {
    None
}

fn draw_with(text: &mut CosmicText, items: Vec<DisplayItem>, width: f32, height: f32, scale: f32) -> Pixmap {
    let list = DisplayList { items, background: Color::TRANSPARENT };
    render(&list, &no_images, text, width, height, scale)
}

fn draw(items: Vec<DisplayItem>, width: f32, height: f32, scale: f32) -> Pixmap {
    draw_with(&mut CosmicText::new(), items, width, height, scale)
}

fn px(pixmap: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let c = pixmap.pixel(x, y).expect("the pixel is in the picture");
    assert_eq!(c.alpha(), 255, "the picture is opaque");
    (c.red(), c.green(), c.blue())
}

fn near(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    a.0.abs_diff(b.0) <= 3 && a.1.abs_diff(b.1) <= 3 && a.2.abs_diff(b.2) <= 3
}

fn rect(x: f32, y: f32, w: f32, h: f32, color: Color) -> DisplayItem {
    DisplayItem::Rect { rect: Rect::new(x, y, w, h), color, radii: Radii::ZERO }
}

fn font(text: &mut CosmicText, family: &str) -> FontId {
    text.font(&FontQuery { families: &[family.to_string()], weight: 400, italic: false, web_fonts: &[] })
}

/// A font with settings, or `None` if the system does not have the family.
fn font_with(text: &mut CosmicText, family: &str, italic: bool, change: impl FnOnce(&mut FontSettings)) -> Option<FontId> {
    text.font_system().db().faces().find(|f| f.families.iter().any(|(n, _)| n == family))?;
    let mut settings = FontSettings::default();
    change(&mut settings);
    Some(text.font_with(&FontQuery { families: &[family.to_string()], weight: 400, italic, web_fonts: &[] }, &settings))
}

#[test]
fn the_features_of_a_font_change_the_text() {
    let mut text = CosmicText::new();
    let Some(plain) = font_with(&mut text, "Times New Roman", false, |_| {}) else { return };
    let off = font_with(&mut text, "Times New Roman", false, |s| s.features = vec![(*b"kern", 0)]).expect("the font");
    assert!(text.measure(off, 40.0, "AVAVAV") > text.measure(plain, 40.0, "AVAVAV") + 5.0);
    // The same settings give the same font.
    assert_eq!(font_with(&mut text, "Times New Roman", false, |_| {}), Some(plain));
}

#[test]
fn a_family_has_fonts_of_more_than_one_width() {
    let mut text = CosmicText::new();
    let Some(wide) = font_with(&mut text, "Helvetica Neue", false, |_| {}) else { return };
    let narrow = text.font_with(&FontQuery { families: &["Helvetica Neue".to_string()], weight: 700, italic: false, web_fonts: &[] }, &FontSettings { width: 75.0, ..FontSettings::default() });
    assert!(text.measure(narrow, 40.0, "width") < text.measure(wide, 40.0, "width"));
}

#[test]
fn the_host_makes_small_capitals_and_oblique_glyphs_only_if_the_style_permits_it() {
    let mut text = CosmicText::new();
    let small = |text: &mut CosmicText, features: &[&[u8; 4]], on: bool| {
        font_with(text, "Monaco", false, |s| {
            s.features = features.iter().map(|t| (**t, 1)).collect();
            s.synthesis.small_caps = on;
        })
    };
    let Some(caps) = small(&mut text, &[b"smcp"], true) else { return };
    let plain = font_with(&mut text, "Monaco", false, |_| {}).expect("the font");
    let width = text.measure(plain, 20.0, "A");
    assert!((text.measure(caps, 20.0, "Abc") - width * 2.4).abs() < 0.1);
    let all = small(&mut text, &[b"c2sc", b"smcp"], true).expect("the font");
    assert!((text.measure(all, 20.0, "Abc") - width * 2.1).abs() < 0.1);
    let none = small(&mut text, &[b"smcp"], false).expect("the font");
    assert!((text.measure(none, 20.0, "Abc") - width * 3.0).abs() < 0.1);
    // The glyphs are the ones of the capitals.
    let capital = text.outline(plain, 14.0, "B", 0.0, 0.0);
    assert_eq!(text.outline(caps, 20.0, "b", 0.0, 0.0), capital);
    // Monaco has no italic face.
    let upright = text.outline(plain, 20.0, "l", 0.0, 0.0);
    let oblique = font_with(&mut text, "Monaco", true, |_| {}).expect("the font");
    assert_ne!(text.outline(oblique, 20.0, "l", 0.0, 0.0), upright);
    let refused = font_with(&mut text, "Monaco", true, |s| s.synthesis.style = false).expect("the font");
    assert_eq!(text.outline(refused, 20.0, "l", 0.0, 0.0), upright);
}

/// The number of pixels in the rectangle that are not white.
fn ink(pixmap: &Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if !near(px(pixmap, x, y), WHITE) {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn a_rect_covers_its_pixels_at_scale_1_and_2() {
    for scale in [1u32, 2] {
        let p = draw(vec![rect(10.0, 20.0, 30.0, 10.0, RED)], 60.0, 40.0, scale as f32);
        assert_eq!((p.width(), p.height()), (60 * scale, 40 * scale));
        assert_eq!(px(&p, 10 * scale, 20 * scale), (255, 0, 0));
        assert_eq!(px(&p, 40 * scale - 1, 30 * scale - 1), (255, 0, 0));
        assert_eq!(px(&p, 10 * scale - 1, 20 * scale), WHITE);
        assert_eq!(px(&p, 40 * scale, 25 * scale), WHITE);
        assert_eq!(px(&p, 25 * scale, 30 * scale), WHITE);
    }
}

#[test]
fn the_background_of_the_list_fills_the_picture() {
    let list = DisplayList { items: Vec::new(), background: Color::rgb(1, 2, 3) };
    let p = render(&list, &no_images, &mut CosmicText::new(), 4.0, 4.0, 1.0);
    assert_eq!(px(&p, 3, 3), (1, 2, 3));
}

#[test]
fn round_corners_do_not_fill_the_corner_pixel() {
    let item = DisplayItem::Rect { rect: Rect::new(0.0, 0.0, 40.0, 40.0), color: RED, radii: Radii([(10.0, 10.0); 4]) };
    let p = draw(vec![item], 40.0, 40.0, 1.0);
    assert_eq!(px(&p, 0, 0), WHITE);
    assert_eq!(px(&p, 39, 39), WHITE);
    assert_eq!(px(&p, 20, 0), (255, 0, 0));
    assert_eq!(px(&p, 5, 5), (255, 0, 0));
}

#[test]
fn a_clip_hides_the_pixels_outside() {
    let items = vec![
        DisplayItem::PushClip { rect: Rect::new(10.0, 10.0, 10.0, 10.0), radii: Radii::ZERO },
        DisplayItem::PushClip { rect: Rect::new(15.0, 0.0, 30.0, 30.0), radii: Radii::ZERO },
        rect(0.0, 0.0, 40.0, 40.0, RED),
        DisplayItem::PopClip,
        rect(0.0, 12.0, 40.0, 2.0, BLUE),
        DisplayItem::PopClip,
        rect(30.0, 30.0, 5.0, 5.0, GREEN),
    ];
    let p = draw(items, 40.0, 40.0, 1.0);
    assert_eq!(px(&p, 16, 16), (255, 0, 0));
    assert_eq!(px(&p, 12, 16), WHITE, "the second clip hides this pixel");
    assert_eq!(px(&p, 25, 16), WHITE, "the first clip hides this pixel");
    assert_eq!(px(&p, 12, 12), (0, 0, 255), "the first clip is open again");
    assert_eq!(px(&p, 5, 12), WHITE);
    assert_eq!(px(&p, 32, 32), (0, 128, 0), "no clip is open");
}

#[test]
fn opacity_blends_the_group() {
    let items = vec![
        DisplayItem::PushOpacity { opacity: 0.5, bounds: Rect::new(0.0, 0.0, 20.0, 20.0) },
        rect(0.0, 0.0, 20.0, 20.0, RED),
        // The group is drawn together: the second rectangle hides the first one before the blend.
        rect(10.0, 0.0, 10.0, 20.0, BLUE),
        DisplayItem::PushOpacity { opacity: 0.5, bounds: Rect::new(0.0, 10.0, 5.0, 5.0) },
        rect(0.0, 10.0, 5.0, 5.0, Color::BLACK),
        DisplayItem::PopOpacity,
        DisplayItem::PopOpacity,
    ];
    let p = draw(items, 30.0, 20.0, 1.0);
    assert!(near(px(&p, 5, 5), (255, 128, 128)), "{:?}", px(&p, 5, 5));
    assert!(near(px(&p, 15, 5), (128, 128, 255)), "{:?}", px(&p, 15, 5));
    // Black at 0.5 on red is (128, 0, 0). The group at 0.5 on white makes it (191, 128, 128).
    assert!(near(px(&p, 2, 12), (191, 128, 128)), "{:?}", px(&p, 2, 12));
    assert_eq!(px(&p, 25, 5), WHITE);
}

#[test]
fn a_transform_moves_and_scales() {
    let items = vec![
        DisplayItem::PushTransform { matrix: [2.0, 0.0, 0.0, 2.0, 10.0, 0.0] },
        rect(0.0, 0.0, 5.0, 5.0, RED),
        DisplayItem::PopTransform,
        rect(0.0, 20.0, 5.0, 5.0, BLUE),
    ];
    let p = draw(items, 30.0, 30.0, 1.0);
    assert_eq!(px(&p, 10, 0), (255, 0, 0));
    assert_eq!(px(&p, 19, 9), (255, 0, 0));
    assert_eq!(px(&p, 9, 0), WHITE);
    assert_eq!(px(&p, 20, 5), WHITE);
    assert_eq!(px(&p, 2, 22), (0, 0, 255));
}

#[test]
fn a_rotation_draws_inside_the_rotated_box() {
    // A rotation of 90 degrees about the origin, then a translation of 20 pixels to the right.
    let items = vec![
        DisplayItem::PushTransform { matrix: [0.0, 1.0, -1.0, 0.0, 20.0, 0.0] },
        rect(0.0, 0.0, 10.0, 20.0, RED),
        DisplayItem::PopTransform,
    ];
    let p = draw(items, 30.0, 30.0, 1.0);
    assert_eq!(px(&p, 10, 5), (255, 0, 0));
    assert_eq!(px(&p, 10, 15), WHITE);
    assert_eq!(px(&p, 25, 5), WHITE);
}

#[test]
fn a_projection_draws_the_plane() {
    // The x axis goes away from the viewer: W = 1 + x / 20. The right side of the square is at 20 / 2 = 10.
    let matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 1.0];
    let bounds = Rect::new(0.0, 0.0, 20.0, 20.0);
    let plane = |inner: Vec<DisplayItem>| {
        let mut items = vec![DisplayItem::PushProjection { matrix, bounds, affine: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] }];
        items.extend(inner);
        items.push(DisplayItem::PopProjection);
        items
    };
    let p = draw(plane(vec![rect(0.0, 0.0, 10.0, 20.0, RED), rect(10.0, 0.0, 10.0, 20.0, BLUE)]), 30.0, 30.0, 1.0);
    // The colors meet at 10 / 1.5 = 6.67. The bottom side goes from 20 to 10.
    assert!(near(px(&p, 4, 5), (255, 0, 0)), "{:?}", px(&p, 4, 5));
    assert!(near(px(&p, 8, 5), (0, 0, 255)), "{:?}", px(&p, 8, 5));
    assert_eq!(px(&p, 11, 5), WHITE);
    assert!(near(px(&p, 1, 17), (255, 0, 0)), "{:?}", px(&p, 1, 17));
    assert_eq!(px(&p, 8, 14), WHITE);
    // The open clip and the open transform apply to the picture.
    let mut items = vec![DisplayItem::PushClip { rect: Rect::new(0.0, 0.0, 15.0, 30.0), radii: Radii::ZERO }, DisplayItem::PushTransform { matrix: [1.0, 0.0, 0.0, 1.0, 10.0, 0.0] }];
    items.extend(plane(vec![rect(0.0, 0.0, 20.0, 20.0, RED)]));
    items.extend([DisplayItem::PopTransform, DisplayItem::PopClip, rect(25.0, 25.0, 2.0, 2.0, BLUE)]);
    let p = draw(items, 30.0, 30.0, 1.0);
    assert!(near(px(&p, 13, 5), (255, 0, 0)) && px(&p, 5, 5) == WHITE && px(&p, 17, 5) == WHITE);
    assert_eq!(px(&p, 26, 26), (0, 0, 255), "the state of the renderer is the one before the projection");
    // A plane behind the viewer does not show, and a very large one does not need more memory than the limit.
    let behind = DisplayItem::PushProjection { matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0], bounds, affine: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
    let large = DisplayItem::PushProjection { matrix, bounds: Rect::new(0.0, 0.0, 1e9, 1e9), affine: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
    let p = draw(vec![behind, rect(0.0, 0.0, 20.0, 20.0, RED), DisplayItem::PopProjection, large, rect(0.0, 0.0, 20.0, 20.0, RED), DisplayItem::PopProjection], 30.0, 30.0, 1.0);
    assert_eq!((p.width(), p.height()), (30, 30));
}

#[test]
fn border_sides_have_their_colors() {
    let yellow = Color::rgb(255, 255, 0);
    let border = |styles, radii| DisplayItem::Border {
        rect: Rect::new(10.0, 10.0, 40.0, 40.0),
        widths: Edges::new(4.0, 6.0, 8.0, 2.0),
        colors: [RED, GREEN, BLUE, yellow],
        styles,
        radii,
    };
    for radii in [Radii::ZERO, Radii([(3.0, 3.0); 4])] {
        let p = draw(vec![border([BorderStyle::Solid; 4], radii)], 60.0, 60.0, 1.0);
        assert_eq!(px(&p, 30, 11), (255, 0, 0));
        assert_eq!(px(&p, 46, 30), (0, 128, 0));
        assert_eq!(px(&p, 30, 45), (0, 0, 255));
        assert_eq!(px(&p, 10, 30), (255, 255, 0));
        assert_eq!(px(&p, 30, 30), WHITE, "the inside is empty");
        assert_eq!(px(&p, 30, 14), WHITE);
        assert_eq!(px(&p, 5, 30), WHITE);
        // The corner at the bottom on the right has a mitre: blue below the diagonal, green above it.
        assert_eq!(px(&p, 45, 48), (0, 0, 255));
        assert_eq!(px(&p, 48, 43), (0, 128, 0));
    }
    let styles = [BorderStyle::Solid, BorderStyle::None, BorderStyle::Hidden, BorderStyle::Solid];
    let p = draw(vec![border(styles, Radii::ZERO)], 60.0, 60.0, 1.0);
    assert_eq!(px(&p, 30, 11), (255, 0, 0));
    assert_eq!(px(&p, 46, 30), WHITE);
    assert_eq!(px(&p, 30, 45), WHITE);
}

#[test]
fn a_round_corner_is_divided_between_its_two_sides() {
    let border = DisplayItem::Border {
        rect: Rect::new(0.0, 0.0, 60.0, 60.0),
        widths: Edges::new(4.0, 4.0, 4.0, 4.0),
        colors: [RED, GREEN, BLUE, Color::rgb(255, 255, 0)],
        styles: [BorderStyle::Solid; 4],
        radii: Radii([(20.0, 20.0); 4]),
    };
    let p = draw(vec![border], 60.0, 60.0, 1.0);
    // The curve of the corner is below the inner edge of the top side, and it has the color of the top side.
    assert_eq!(px(&p, 11, 4), (255, 0, 0));
    assert_eq!(px(&p, 4, 11), (255, 255, 0));
    assert_eq!(px(&p, 48, 4), (255, 0, 0));
    assert_eq!(px(&p, 55, 11), (0, 128, 0));
    assert_eq!(px(&p, 55, 48), (0, 128, 0));
    assert_eq!(px(&p, 48, 55), (0, 0, 255));
    assert_eq!(px(&p, 12, 12), WHITE);
}

#[test]
fn a_uniform_round_border_is_a_ring() {
    let border = DisplayItem::Border {
        rect: Rect::new(0.0, 0.0, 40.0, 40.0),
        widths: Edges::new(4.0, 4.0, 4.0, 4.0),
        colors: [RED; 4],
        styles: [BorderStyle::Solid; 4],
        radii: Radii([(12.0, 12.0); 4]),
    };
    let p = draw(vec![border], 40.0, 40.0, 1.0);
    assert_eq!(px(&p, 0, 0), WHITE);
    assert_eq!(px(&p, 20, 1), (255, 0, 0));
    assert_eq!(px(&p, 5, 5), (255, 0, 0), "the corner of the ring");
    assert_eq!(px(&p, 8, 8), WHITE, "inside the inner curve");
    assert_eq!(px(&p, 20, 20), WHITE);
}

#[test]
fn border_styles_have_gaps() {
    let border = |style| DisplayItem::Border {
        rect: Rect::new(0.0, 0.0, 100.0, 30.0),
        widths: Edges::new(6.0, 0.0, 0.0, 0.0),
        colors: [RED; 4],
        styles: [style, BorderStyle::None, BorderStyle::None, BorderStyle::None],
        radii: Radii::ZERO,
    };
    let row = |style, y: u32| {
        let p = draw(vec![border(style)], 100.0, 30.0, 1.0);
        (0..100).filter(|x| px(&p, *x, y) == (255, 0, 0)).count()
    };
    assert_eq!(row(BorderStyle::Solid, 3), 100);
    assert_eq!(row(BorderStyle::Double, 0), 100);
    assert_eq!(row(BorderStyle::Double, 3), 0, "the middle third of a double border is empty");
    assert_eq!(row(BorderStyle::Double, 5), 100);
    let dashed = row(BorderStyle::Dashed, 3);
    assert!(dashed > 40 && dashed < 90, "{dashed}");
    let dotted = row(BorderStyle::Dotted, 3);
    assert!(dotted > 20 && dotted < 70, "{dotted}");
}

/// A box without a size, with a dashed top border and transparent sides at the left and at the right, shows a
/// triangle with its point at the bottom: a dashed side ends at the diagonals of its corners.
#[test]
fn a_dashed_side_ends_at_its_corners() {
    let clear = Color::rgba(0, 0, 0, 0);
    let item = DisplayItem::Border {
        rect: Rect::new(10.0, 10.0, 16.0, 8.0),
        widths: Edges::new(8.0, 8.0, 0.0, 8.0),
        colors: [RED, clear, clear, clear],
        styles: [BorderStyle::Dashed, BorderStyle::Solid, BorderStyle::None, BorderStyle::Solid],
        radii: Radii::ZERO,
    };
    let p = draw(vec![item], 40.0, 30.0, 1.0);
    let row = |y: u32| (0..40).filter(|x| px(&p, *x, y) == (255, 0, 0)).count();
    assert!(row(10) >= 14, "{}", row(10));
    assert!((6..=8).contains(&row(14)), "{}", row(14));
    assert!(row(17) <= 2, "{}", row(17));
}

#[test]
fn a_gradient_goes_from_the_first_stop_to_the_last_stop() {
    let item = DisplayItem::Gradient {
        rect: Rect::new(0.0, 0.0, 100.0, 10.0),
        radii: Radii::ZERO,
        gradient: Gradient {
            shape: GradientShape::Linear { start: Point::new(0.0, 0.0), end: Point::new(100.0, 0.0) },
            stops: vec![(0.0, RED), (1.0, BLUE)],
            repeating: false,
        },
    };
    let p = draw(vec![item], 100.0, 10.0, 1.0);
    let (left, middle, right) = (px(&p, 1, 5), px(&p, 50, 5), px(&p, 98, 5));
    assert!(left.0 > 240 && left.2 < 15, "{left:?}");
    assert!(middle.0.abs_diff(128) < 12 && middle.2.abs_diff(128) < 12, "{middle:?}");
    assert!(right.0 < 15 && right.2 > 240, "{right:?}");
}

fn gradient(shape: GradientShape, stops: &[(f32, Color)], repeating: bool) -> Pixmap {
    let item = DisplayItem::Gradient {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        radii: Radii::ZERO,
        gradient: Gradient { shape, stops: stops.to_vec(), repeating },
    };
    draw(vec![item], 100.0, 100.0, 1.0)
}

#[test]
fn a_linear_gradient_uses_stops_outside_of_the_line_and_repeats() {
    let line = GradientShape::Linear { start: Point::new(0.0, 0.0), end: Point::new(100.0, 0.0) };
    // The stops are at -100 and at 100 pixels: the left edge shows the middle of the two colors.
    let p = gradient(line, &[(-1.0, RED), (1.0, BLUE)], false);
    let (left, right) = (px(&p, 1, 50), px(&p, 98, 50));
    assert!(left.0.abs_diff(128) < 12 && left.2.abs_diff(128) < 12, "{left:?}");
    assert!(right.0 < 12 && right.2 > 243, "{right:?}");
    // The colors stay before the first stop and after the last stop.
    let p = gradient(line, &[(0.4, RED), (0.6, BLUE)], false);
    assert_eq!((px(&p, 10, 50), px(&p, 90, 50)), ((255, 0, 0), (0, 0, 255)));
    // A gradient that repeats: two stripes of 10 pixels each.
    let p = gradient(line, &[(0.0, RED), (0.1, RED), (0.1, BLUE), (0.2, BLUE)], true);
    for x in [5, 25, 45, 85] {
        assert_eq!(px(&p, x, 50), (255, 0, 0), "{x}");
        assert_eq!(px(&p, x + 10, 50), (0, 0, 255), "{x}");
    }
}

#[test]
fn a_radial_gradient_is_an_ellipse_around_its_center() {
    // A circle of 40 pixels around the middle with a hard edge.
    let circle = GradientShape::Radial { center: Point::new(50.0, 50.0), radius_x: 40.0, radius_y: 40.0 };
    let p = gradient(circle, &[(0.0, RED), (1.0, RED), (1.0, BLUE)], false);
    assert_eq!(px(&p, 50, 50), (255, 0, 0));
    assert_eq!((px(&p, 85, 50), px(&p, 50, 15)), ((255, 0, 0), (255, 0, 0)));
    assert_eq!((px(&p, 95, 50), px(&p, 50, 5), px(&p, 80, 80)), ((0, 0, 255), (0, 0, 255), (0, 0, 255)));
    // An ellipse: 40 pixels wide and 20 pixels high.
    let ellipse = GradientShape::Radial { center: Point::new(50.0, 50.0), radius_x: 40.0, radius_y: 20.0 };
    let p = gradient(ellipse, &[(0.0, RED), (1.0, RED), (1.0, BLUE)], false);
    assert_eq!((px(&p, 85, 50), px(&p, 50, 65)), ((255, 0, 0), (255, 0, 0)));
    assert_eq!((px(&p, 50, 75), px(&p, 50, 25)), ((0, 0, 255), (0, 0, 255)));
    // The color changes along the radius.
    let p = gradient(circle, &[(0.0, RED), (1.0, BLUE)], false);
    let middle = px(&p, 70, 50);
    assert!(middle.0.abs_diff(128) < 12 && middle.2.abs_diff(128) < 12, "{middle:?}");
    // Rings that repeat: red from 0 to 10, blue from 10 to 20, and so on.
    let p = gradient(circle, &[(0.0, RED), (0.25, RED), (0.25, BLUE), (0.5, BLUE)], true);
    assert_eq!((px(&p, 55, 50), px(&p, 65, 50), px(&p, 75, 50), px(&p, 85, 50)), ((255, 0, 0), (0, 0, 255), (255, 0, 0), (0, 0, 255)));
    // The first stop is not at the center: the ring that repeats starts at 20 pixels.
    let p = gradient(circle, &[(0.5, RED), (0.75, RED), (0.75, BLUE), (1.0, BLUE)], true);
    assert_eq!((px(&p, 75, 50), px(&p, 85, 50), px(&p, 55, 50), px(&p, 65, 50)), ((255, 0, 0), (0, 0, 255), (255, 0, 0), (0, 0, 255)));
}

#[test]
fn a_conic_gradient_starts_at_the_top_and_turns_clockwise() {
    let quarters = [(0.0, RED), (0.25, RED), (0.25, GREEN), (0.5, GREEN), (0.5, BLUE), (0.75, BLUE), (0.75, Color::rgb(0, 0, 0)), (1.0, Color::rgb(0, 0, 0))];
    let p = gradient(GradientShape::Conic { center: Point::new(50.0, 50.0), angle: 0.0 }, &quarters, false);
    // The first quarter is from the top to the right: the top right part of the box.
    assert_eq!(px(&p, 75, 25), (255, 0, 0));
    assert_eq!(px(&p, 75, 75), (0, 128, 0));
    assert_eq!(px(&p, 25, 75), (0, 0, 255));
    assert_eq!(px(&p, 25, 25), (0, 0, 0));
    // `from 90deg` turns the picture by one quarter.
    let p = gradient(GradientShape::Conic { center: Point::new(50.0, 50.0), angle: 90.0 }, &quarters, false);
    assert_eq!((px(&p, 75, 75), px(&p, 25, 75), px(&p, 25, 25), px(&p, 75, 25)), ((255, 0, 0), (0, 128, 0), (0, 0, 255), (0, 0, 0)));
    // A gradient that repeats: 8 parts of 45 degrees.
    let p = gradient(GradientShape::Conic { center: Point::new(50.0, 50.0), angle: 0.0 }, &[(0.0, RED), (0.125, RED), (0.125, BLUE), (0.25, BLUE)], true);
    assert_eq!((px(&p, 60, 10), px(&p, 90, 40), px(&p, 90, 60), px(&p, 60, 90)), ((255, 0, 0), (0, 0, 255), (255, 0, 0), (0, 0, 255)));
}

#[test]
fn a_gradient_to_transparent_keeps_its_color() {
    // CSS mixes with premultiplied alpha: the middle of red and transparent is red with half of the alpha.
    let line = GradientShape::Linear { start: Point::new(0.0, 0.0), end: Point::new(100.0, 0.0) };
    let p = gradient(line, &[(0.0, RED), (1.0, Color::rgba(0, 0, 255, 0))], false);
    let middle = px(&p, 50, 50);
    assert!(middle.0 > 240 && middle.1.abs_diff(128) < 20 && middle.2.abs_diff(128) < 30, "{middle:?}");
}

#[test]
fn a_shadow_without_blur_is_sharp_and_not_in_the_box() {
    let shadow = |blur, inset| DisplayItem::Shadow {
        rect: Rect::new(20.0, 20.0, 20.0, 20.0),
        radii: Radii::ZERO,
        offset: Point::new(5.0, 5.0),
        blur,
        spread: 0.0,
        color: Color::BLACK,
        inset,
    };
    let p = draw(vec![shadow(0.0, false)], 60.0, 60.0, 1.0);
    assert_eq!(px(&p, 30, 30), WHITE, "the shadow is not drawn in the box");
    assert_eq!(px(&p, 44, 44), (0, 0, 0));
    assert_eq!(px(&p, 45, 44), WHITE);
    assert_eq!(px(&p, 42, 30), (0, 0, 0));
    assert_eq!(px(&p, 22, 22), WHITE);

    let p = draw(vec![shadow(8.0, false)], 60.0, 60.0, 1.0);
    assert_eq!(px(&p, 30, 30), WHITE);
    let edge = px(&p, 45, 35);
    assert!(edge.0 > 60 && edge.0 < 200, "the edge of a blurred shadow is gray: {edge:?}");
    let far = px(&p, 52, 35);
    assert!(far.0 > edge.0, "the shadow is lighter far from the box");
    assert_eq!(px(&p, 59, 2), WHITE);

    let p = draw(vec![shadow(0.0, true)], 60.0, 60.0, 1.0);
    assert_eq!(px(&p, 22, 30), (0, 0, 0), "an inset shadow is in the box, on the side that the offset leaves");
    assert_eq!(px(&p, 30, 22), (0, 0, 0));
    assert_eq!(px(&p, 30, 30), WHITE);
    assert_eq!(px(&p, 18, 30), WHITE);
    assert_eq!(px(&p, 42, 30), WHITE);

    let p = draw(vec![shadow(6.0, true)], 60.0, 60.0, 1.0);
    assert!(px(&p, 20, 30).0 < 100, "{:?}", px(&p, 20, 30));
    assert!(px(&p, 38, 38).0 > 230, "{:?}", px(&p, 38, 38));
    assert_eq!(px(&p, 18, 30), WHITE);
}

#[test]
fn an_image_part_is_drawn_into_the_rect() {
    // Two by two pixels: red, green, blue, half transparent black.
    let image = Image { width: 2, height: 2, rgba: vec![255, 0, 0, 255, 0, 128, 0, 255, 0, 0, 255, 255, 0, 0, 0, 128] };
    let images = |id: ImageId| (id == ImageId(7)).then_some(&image);
    let whole = Rect::new(0.0, 0.0, 2.0, 2.0);
    let items = vec![
        DisplayItem::Image { rect: Rect::new(0.0, 0.0, 20.0, 20.0), image: ImageId(7), source: whole, radii: Radii::ZERO, sampling: Sampling::Smooth },
        // Only the green pixel.
        DisplayItem::Image {
            rect: Rect::new(30.0, 0.0, 10.0, 10.0),
            image: ImageId(7),
            source: Rect::new(1.0, 0.0, 1.0, 1.0),
            radii: Radii::ZERO,
            sampling: Sampling::Smooth,
        },
        DisplayItem::Image { rect: Rect::new(30.0, 20.0, 10.0, 10.0), image: ImageId(8), source: whole, radii: Radii::ZERO, sampling: Sampling::Smooth },
    ];
    let list = DisplayList { items, background: Color::TRANSPARENT };
    let p = render(&list, &images, &mut CosmicText::new(), 40.0, 30.0, 1.0);
    assert!(near(px(&p, 2, 2), (255, 0, 0)), "{:?}", px(&p, 2, 2));
    assert!(near(px(&p, 17, 2), (0, 128, 0)), "{:?}", px(&p, 17, 2));
    assert!(near(px(&p, 2, 17), (0, 0, 255)), "{:?}", px(&p, 2, 17));
    assert!(near(px(&p, 17, 17), (127, 127, 127)), "{:?}", px(&p, 17, 17));
    for (x, y) in [(30, 0), (35, 5), (39, 9)] {
        assert!(near(px(&p, x, y), (0, 128, 0)), "{:?}", px(&p, x, y));
    }
    assert_eq!(px(&p, 25, 5), WHITE);
    assert_eq!(px(&p, 35, 25), WHITE, "an image that is not there draws nothing");
}

#[test]
fn a_line_is_drawn_with_its_width() {
    let line = |style| DisplayItem::Line {
        from: Point::new(10.0, 10.0),
        to: Point::new(50.0, 10.0),
        width: 2.0,
        color: BLUE,
        style,
    };
    let p = draw(vec![line(BorderStyle::Solid)], 60.0, 20.0, 1.0);
    assert_eq!(px(&p, 30, 9), (0, 0, 255));
    assert_eq!(px(&p, 30, 10), (0, 0, 255));
    assert_eq!(px(&p, 30, 8), WHITE);
    assert_eq!(px(&p, 30, 11), WHITE);
    assert_eq!(px(&p, 9, 10), WHITE);
    assert_eq!(px(&p, 50, 10), WHITE);
    let p = draw(vec![line(BorderStyle::Dashed)], 60.0, 20.0, 1.0);
    let blue = (10..50).filter(|x| px(&p, *x, 10) == (0, 0, 255)).count();
    assert!(blue > 15 && blue < 35, "{blue}");
}

#[test]
fn measure_includes_spaces() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    assert_eq!(sans, font(&mut text, "sans-serif"), "the same query returns the same id");
    assert_ne!(sans, font(&mut text, "monospace"));
    let ab = text.measure(sans, 16.0, "ab");
    assert!(ab > 8.0 && ab < 32.0, "{ab}");
    assert!(text.measure(sans, 16.0, "a b") > ab + 2.0);
    let hello = text.measure(sans, 16.0, "hello");
    assert!(text.measure(sans, 16.0, "hello ") > hello + 2.0, "a space at the end has its advance");
    assert!(text.measure(sans, 16.0, " hello") > hello + 2.0);
    assert!((text.measure(sans, 32.0, "hello") - 2.0 * hello).abs() < 0.5);
    assert_eq!(text.measure(sans, 16.0, ""), 0.0);
    assert_eq!(text.measure(sans, 16.0, "hello"), hello);

    let mono = font(&mut text, "monospace");
    let i = text.measure(mono, 16.0, "iiii");
    let m = text.measure(mono, 16.0, "mmmm");
    assert!((i - m).abs() < 0.01, "monospace: {i} {m}");

    let cjk = text.measure(sans, 16.0, "你好");
    assert!(cjk > 24.0 && cjk < 40.0, "{cjk}");
}

#[test]
fn metrics_come_from_the_font() {
    let mut text = CosmicText::new();
    for family in ["sans-serif", "serif", "monospace", "system-ui", "No Such Family"] {
        let id = font(&mut text, family);
        let m = text.metrics(id, 20.0);
        assert!(m.ascent > 10.0 && m.ascent < 30.0, "{family}: {m:?}");
        assert!(m.descent > 2.0 && m.descent < 12.0, "{family}: {m:?}");
        assert!(m.line_gap >= 0.0 && m.line_gap < 10.0, "{family}: {m:?}");
        assert!(m.x_height > 6.0 && m.x_height < 14.0, "{family}: {m:?}");
        let double = text.metrics(id, 40.0);
        assert!((double.ascent - 2.0 * m.ascent).abs() < 0.01);
    }
}

fn text_item(text: &str, font: FontId, x: f32, y: f32, size: f32) -> DisplayItem {
    DisplayItem::Text {
        origin: Point::new(x, y),
        text: text.to_string(),
        font,
        size,
        color: Color::BLACK,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        width: 0.0,
        rtl: false,
        flow: Default::default(),
    }
}

#[test]
fn a_run_from_right_to_left_has_mirrored_brackets_and_the_reverse_order() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    let item = |s: &str, rtl: bool| {
        let DisplayItem::Text { origin, text, font, size, color, letter_spacing, word_spacing, width, .. } = text_item(s, sans, 5.0, 25.0, 20.0) else {
            unreachable!()
        };
        DisplayItem::Text { origin, text, font, size, color, letter_spacing, word_spacing, width, rtl, flow: Default::default() }
    };
    // Rule L4: an opening bracket in a run from right to left has the glyph of the closing bracket.
    let mirrored = draw_with(&mut text, vec![item("(", true)], 60.0, 40.0, 1.0);
    let closing = draw_with(&mut text, vec![item(")", false)], 60.0, 40.0, 1.0);
    assert!(ink(&mirrored, 0, 0, 60, 40) > 0);
    assert!(mirrored.data() == closing.data(), "the bracket is mirrored, and the mark before the run has no width");
    // Neutral characters in a run from right to left: the first character is at the right end.
    let reversed = draw_with(&mut text, vec![item("-.", true)], 60.0, 40.0, 1.0);
    let forward = draw_with(&mut text, vec![item(".-", false)], 60.0, 40.0, 1.0);
    assert!(reversed.data() == forward.data());
}

#[test]
fn text_is_drawn_on_the_baseline() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    for scale in [1.0f32, 2.0] {
        let s = scale as u32;
        let width = text.measure(sans, 20.0, "Hxh");
        let p = draw_with(&mut text, vec![text_item("Hxh", sans, 10.0, 30.0, 20.0)], 80.0, 50.0, scale);
        let right = (10.0 + width).ceil() as u32 + 1;
        assert!(ink(&p, 10 * s, 12 * s, right * s, 30 * s) > 40, "the letters are above the baseline");
        assert_eq!(ink(&p, 0, 31 * s, 80 * s, 50 * s), 0, "no letter of this text goes below the baseline");
        assert_eq!(ink(&p, 0, 0, 80 * s, 10 * s), 0);
        assert_eq!(ink(&p, 0, 0, 9 * s, 50 * s), 0);
        assert_eq!(ink(&p, (right + 1) * s, 0, 80 * s, 50 * s), 0, "the text is not wider than its measure");
        // The stem of the H is black, not gray: the text is sharp.
        assert!((12 * s..30 * s).any(|y| (10 * s..right * s).any(|x| px(&p, x, y).0 < 40)));
    }
}

#[test]
fn cjk_text_is_drawn() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    let p = draw_with(&mut text, vec![text_item("你好", sans, 5.0, 25.0, 20.0)], 60.0, 40.0, 1.0);
    // A glyph that is not found is an empty box with few pixels. A CJK glyph has many strokes.
    assert!(ink(&p, 5, 5, 25, 30) > 80, "{}", ink(&p, 5, 5, 25, 30));
    assert!(ink(&p, 25, 5, 46, 30) > 80, "{}", ink(&p, 25, 5, 46, 30));
}

#[test]
fn spacing_moves_the_next_glyphs() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    let last_ink = |p: &Pixmap| (0..p.width()).rev().find(|x| ink(p, *x, 0, x + 1, p.height()) > 0).unwrap();
    let item = |letter_spacing, word_spacing| DisplayItem::Text {
        origin: Point::new(5.0, 25.0),
        text: "a b".to_string(),
        font: sans,
        size: 20.0,
        color: Color::BLACK,
        letter_spacing,
        word_spacing,
        width: 0.0,
        rtl: false,
        flow: Default::default(),
    };
    let plain = last_ink(&draw_with(&mut text, vec![item(0.0, 0.0)], 120.0, 40.0, 1.0));
    let letters = last_ink(&draw_with(&mut text, vec![item(10.0, 0.0)], 120.0, 40.0, 1.0));
    let words = last_ink(&draw_with(&mut text, vec![item(0.0, 30.0)], 120.0, 40.0, 1.0));
    assert_eq!(letters, plain + 20, "two clusters are before the last letter");
    assert_eq!(words, plain + 30);
}

#[test]
fn text_obeys_the_clip_and_the_transform() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "sans-serif");
    let items = vec![
        DisplayItem::PushClip { rect: Rect::new(0.0, 0.0, 20.0, 40.0), radii: Radii::ZERO },
        text_item("HHHHHH", sans, 5.0, 25.0, 20.0),
        DisplayItem::PopClip,
    ];
    let p = draw_with(&mut text, items, 100.0, 40.0, 1.0);
    assert!(ink(&p, 0, 0, 20, 40) > 20);
    assert_eq!(ink(&p, 20, 0, 100, 40), 0);

    // A rotation uses the outlines of the glyphs. The text goes down from (50, 5).
    let items = vec![
        DisplayItem::PushTransform { matrix: [0.0, 1.0, -1.0, 0.0, 50.0, 5.0] },
        text_item("HHH", sans, 0.0, 0.0, 20.0),
        DisplayItem::PopTransform,
    ];
    let p = draw_with(&mut text, items, 100.0, 60.0, 1.0);
    assert!(ink(&p, 50, 5, 70, 55) > 40, "{}", ink(&p, 50, 5, 70, 55));
    assert_eq!(ink(&p, 0, 0, 49, 60), 0);
}

#[test]
fn the_file_network_reads_files() {
    let dir = std::env::temp_dir().join(format!("gloria-ref-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a page.html");
    std::fs::write(&path, b"<p>hello").unwrap();
    let url = format!("file://{}", path.to_str().unwrap().replace(' ', "%20"));

    let mut network = FileNetwork::new();
    assert!(network.poll().is_none());
    network.start(RequestId(1), Request::get(&url, ResourceKind::Document));
    network.start(RequestId(2), Request::get(path.to_str().unwrap(), ResourceKind::Document));
    network.start(RequestId(3), Request::get("https://example.com/", ResourceKind::Document));
    network.start(RequestId(4), Request::get(&format!("{url}.missing"), ResourceKind::Document));
    network.start(RequestId(5), Request::get(path.to_str().unwrap(), ResourceKind::Document));
    network.cancel(RequestId(2));

    match network.poll() {
        Some((RequestId(1), NetworkEvent::Response { status: 200, headers, url: response_url })) => {
            assert_eq!(response_url, url);
            assert!(headers.contains(&("content-type".to_string(), "text/html".to_string())));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(network.poll(), Some((RequestId(1), NetworkEvent::Data(bytes))) if bytes == b"<p>hello"));
    assert!(matches!(network.poll(), Some((RequestId(1), NetworkEvent::Done))));
    assert!(matches!(network.poll(), Some((RequestId(3), NetworkEvent::Error(_)))));
    assert!(matches!(network.poll(), Some((RequestId(4), NetworkEvent::Error(_)))));
    assert!(matches!(network.poll(), Some((RequestId(5), NetworkEvent::Response { status: 200, .. }))));
    assert!(matches!(network.poll(), Some((RequestId(5), NetworkEvent::Data(bytes))) if bytes == b"<p>hello"));
    assert!(matches!(network.poll(), Some((RequestId(5), NetworkEvent::Done))));
    assert!(network.poll().is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Draws one picture with all kinds of items. If `GLORIA_REF_DEMO` is a directory, the test writes the pictures there.
#[test]
fn a_picture_with_all_items() {
    let mut text = CosmicText::new();
    let sans = font(&mut text, "system-ui");
    let serif = text.font(&FontQuery { families: &["serif".to_string()], weight: 700, italic: true, web_fonts: &[] });
    let mono = font(&mut text, "monospace");
    let gray = Color::rgb(120, 120, 120);
    let round = Radii([(12.0, 12.0); 4]);
    let mut pixels = Vec::new();
    for y in 0..8u32 {
        for x in 0..8u32 {
            let on = (x + y) % 2 == 0;
            pixels.extend_from_slice(if on { &[230, 80, 40, 255] } else { &[250, 220, 120, 255] });
        }
    }
    let image = Image { width: 8, height: 8, rgba: pixels };
    let images = |_: ImageId| Some(&image);

    let mut items = Vec::new();
    // A card: an outer shadow, a background, a round border.
    let card = Rect::new(20.0, 20.0, 200.0, 110.0);
    items.push(DisplayItem::Shadow {
        rect: card,
        radii: round,
        offset: Point::new(0.0, 6.0),
        blur: 16.0,
        spread: 0.0,
        color: Color::rgba(0, 0, 0, 90),
        inset: false,
    });
    items.push(DisplayItem::Rect { rect: card, color: Color::WHITE, radii: round });
    items.push(DisplayItem::Border {
        rect: card,
        widths: Edges::new(2.0, 2.0, 2.0, 2.0),
        colors: [Color::rgb(60, 110, 220); 4],
        styles: [BorderStyle::Solid; 4],
        radii: round,
    });
    // Text on a box that has the ascent and the descent of the font, with a line on the baseline.
    let hello = "Hello, gloria! 你好，世界";
    let m = text.metrics(sans, 18.0);
    let width = text.measure(sans, 18.0, hello);
    items.push(rect(32.0, 50.0 - m.ascent, width, m.ascent + m.descent, Color::rgb(225, 235, 255)));
    items.push(DisplayItem::Line {
        from: Point::new(32.0, 50.5),
        to: Point::new(32.0 + width, 50.5),
        width: 1.0,
        color: Color::rgb(255, 120, 120),
        style: BorderStyle::Solid,
    });
    items.push(text_item(hello, sans, 32.0, 50.0, 18.0));
    items.push(text_item("Bold italic serif, 16 px", serif, 32.0, 82.0, 16.0));
    items.push(text_item("fn main() { let x = 0; }", mono, 32.0, 104.0, 12.0));
    items.push(DisplayItem::Line {
        from: Point::new(32.0, 112.0),
        to: Point::new(190.0, 112.0),
        width: 2.0,
        color: gray,
        style: BorderStyle::Dashed,
    });
    items.push(DisplayItem::Line {
        from: Point::new(32.0, 120.0),
        to: Point::new(190.0, 120.0),
        width: 2.0,
        color: gray,
        style: BorderStyle::Dotted,
    });

    // Borders: one for each style, then sides with different colors and widths, then round ones.
    let styles = [
        BorderStyle::Solid,
        BorderStyle::Dashed,
        BorderStyle::Dotted,
        BorderStyle::Double,
        BorderStyle::Groove,
        BorderStyle::Ridge,
        BorderStyle::Inset,
        BorderStyle::Outset,
    ];
    for (i, style) in styles.iter().enumerate() {
        items.push(DisplayItem::Border {
            rect: Rect::new(240.0 + 55.0 * (i % 4) as f32, 20.0 + 55.0 * (i / 4) as f32, 45.0, 45.0),
            widths: Edges::new(6.0, 6.0, 6.0, 6.0),
            colors: [Color::rgb(70, 150, 90); 4],
            styles: [*style; 4],
            radii: Radii::ZERO,
        });
    }
    let four = [RED, GREEN, BLUE, Color::rgb(240, 180, 0)];
    items.push(DisplayItem::Border {
        rect: Rect::new(20.0, 150.0, 80.0, 60.0),
        widths: Edges::new(4.0, 12.0, 8.0, 16.0),
        colors: four,
        styles: [BorderStyle::Solid; 4],
        radii: Radii::ZERO,
    });
    items.push(DisplayItem::Border {
        rect: Rect::new(115.0, 150.0, 80.0, 60.0),
        widths: Edges::new(4.0, 12.0, 8.0, 16.0),
        colors: four,
        styles: [BorderStyle::Solid; 4],
        radii: Radii([(24.0, 24.0), (30.0, 12.0), (20.0, 20.0), (0.0, 0.0)]),
    });
    for (i, style) in [BorderStyle::Dashed, BorderStyle::Dotted, BorderStyle::Double].iter().enumerate() {
        items.push(DisplayItem::Border {
            rect: Rect::new(210.0 + 85.0 * i as f32, 150.0, 75.0, 60.0),
            widths: Edges::new(4.0, 4.0, 4.0, 4.0),
            colors: [Color::rgb(150, 60, 170); 4],
            styles: [*style; 4],
            radii: Radii([(16.0, 16.0); 4]),
        });
    }

    // A gradient with round corners, an inset shadow, and a sharp shadow.
    items.push(DisplayItem::Gradient {
        rect: Rect::new(20.0, 230.0, 140.0, 40.0),
        radii: Radii([(20.0, 20.0); 4]),
        gradient: Gradient {
            shape: GradientShape::Linear { start: Point::new(20.0, 230.0), end: Point::new(160.0, 270.0) },
            stops: vec![(0.0, Color::rgb(255, 90, 90)), (0.5, Color::rgb(255, 200, 60)), (1.0, Color::rgb(60, 160, 255))],
            repeating: false,
        },
    });
    let well = Rect::new(180.0, 230.0, 100.0, 40.0);
    items.push(DisplayItem::Rect { rect: well, color: Color::rgb(240, 240, 240), radii: Radii([(8.0, 8.0); 4]) });
    items.push(DisplayItem::Shadow {
        rect: well,
        radii: Radii([(8.0, 8.0); 4]),
        offset: Point::new(0.0, 3.0),
        blur: 8.0,
        spread: 0.0,
        color: Color::rgba(0, 0, 0, 140),
        inset: true,
    });
    let sharp = Rect::new(300.0, 230.0, 60.0, 30.0);
    items.push(DisplayItem::Shadow {
        rect: sharp,
        radii: Radii::ZERO,
        offset: Point::new(6.0, 6.0),
        blur: 0.0,
        spread: 0.0,
        color: Color::rgb(40, 40, 40),
        inset: false,
    });
    items.push(DisplayItem::Rect { rect: sharp, color: Color::rgb(120, 200, 160), radii: Radii::ZERO });

    // An image, an image with round corners, a group with opacity, a clip, and rotated text.
    let whole = Rect::new(0.0, 0.0, 8.0, 8.0);
    items.push(DisplayItem::Image {
        rect: Rect::new(380.0, 225.0, 48.0, 48.0),
        image: ImageId(0),
        source: whole,
        radii: Radii::ZERO,
        sampling: Sampling::Smooth,
    });
    items.push(DisplayItem::Image {
        rect: Rect::new(20.0, 290.0, 48.0, 48.0),
        image: ImageId(0),
        source: Rect::new(0.0, 0.0, 4.0, 4.0),
        radii: Radii([(24.0, 24.0); 4]),
        sampling: Sampling::Smooth,
    });
    items.push(DisplayItem::PushOpacity { opacity: 0.5, bounds: Rect::new(90.0, 290.0, 80.0, 48.0) });
    items.push(rect(90.0, 290.0, 50.0, 30.0, RED));
    items.push(rect(120.0, 308.0, 50.0, 30.0, BLUE));
    items.push(DisplayItem::PopOpacity);
    items.push(DisplayItem::PushClip { rect: Rect::new(190.0, 290.0, 90.0, 48.0), radii: Radii([(24.0, 24.0); 4]) });
    items.push(rect(180.0, 280.0, 120.0, 70.0, Color::rgb(30, 40, 60)));
    items.push(DisplayItem::Text {
        origin: Point::new(186.0, 320.0),
        text: "clipped text is cut".to_string(),
        font: sans,
        size: 16.0,
        color: Color::WHITE,
        letter_spacing: 1.0,
        word_spacing: 0.0,
        width: 0.0,
        rtl: false,
        flow: Default::default(),
    });
    items.push(DisplayItem::PopClip);
    let (sin, cos) = (-0.26f32).sin_cos();
    items.push(DisplayItem::PushTransform { matrix: [cos, sin, -sin, cos, 300.0, 330.0] });
    items.push(rect(0.0, -16.0, 130.0, 22.0, Color::rgb(255, 240, 200)));
    items.push(text_item("rotated 文字 text", sans, 4.0, 0.0, 16.0));
    items.push(DisplayItem::PopTransform);

    let list = DisplayList { items, background: Color::rgb(248, 248, 250) };
    for scale in [1u32, 2] {
        let p = render(&list, &images, &mut text, 460.0, 350.0, scale as f32);
        assert_eq!((p.width(), p.height()), (460 * scale, 350 * scale));
        // The card is white inside, and its border is blue.
        assert_eq!(px(&p, 100 * scale, 125 * scale), (255, 255, 255));
        assert_eq!(px(&p, 100 * scale, 20 * scale), (60, 110, 220));
        if let Some(dir) = std::env::var_os("GLORIA_REF_DEMO") {
            let path = std::path::Path::new(&dir).join(format!("demo-{scale}x.png"));
            save_png(&p, &path).unwrap();
            assert_eq!(Pixmap::load_png(&path).unwrap().width(), p.width());
        }
    }
}

#[test]
fn a_blur_group_spreads_its_items() {
    let square = rect(40.0, 40.0, 20.0, 20.0, RED);
    let white = rect(0.0, 0.0, 100.0, 100.0, Color::rgb(255, 255, 255));
    let blurred = vec![
        white.clone(),
        DisplayItem::PushBlur { radius: 8.0, bounds: Rect::new(40.0, 40.0, 20.0, 20.0) },
        square.clone(),
        DisplayItem::PopBlur,
    ];
    let p = draw(blurred, 100.0, 100.0, 1.0);
    // The color goes out of the square, and the edge of the square is lighter than the edge of a sharp square.
    let (outside, edge, middle, far) = (px(&p, 36, 50), px(&p, 41, 50), px(&p, 50, 50), px(&p, 10, 50));
    assert!(outside.1 < 235 && outside.1 > 100, "{outside:?}");
    assert!(edge.1 > 60 && edge.1 < 200, "{edge:?}");
    assert!(middle.1 < 40, "{middle:?}");
    assert_eq!(far, WHITE);
    // The picture is symmetric.
    assert!(near(px(&p, 36, 50), px(&p, 63, 50)) && near(px(&p, 50, 36), px(&p, 50, 63)));
    // The items after the group are sharp.
    let p = draw(vec![white, DisplayItem::PushBlur { radius: 8.0, bounds: Rect::new(0.0, 0.0, 1.0, 1.0) }, DisplayItem::PopBlur, square], 100.0, 100.0, 1.0);
    assert_eq!((px(&p, 41, 50), px(&p, 38, 50)), ((255, 0, 0), WHITE));
}

#[test]
fn a_polygon_clip_shows_only_the_inside_of_the_polygon() {
    let triangle = vec![Point::new(50.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)];
    let items = vec![
        rect(0.0, 0.0, 100.0, 100.0, Color::rgb(255, 255, 255)),
        DisplayItem::PushClipPolygon { points: triangle, even_odd: false },
        rect(0.0, 0.0, 100.0, 100.0, RED),
        DisplayItem::PopClip,
        rect(0.0, 0.0, 5.0, 5.0, BLUE),
    ];
    let p = draw(items, 100.0, 100.0, 1.0);
    assert_eq!((px(&p, 50, 60), px(&p, 50, 95), px(&p, 20, 90)), ((255, 0, 0), (255, 0, 0), (255, 0, 0)));
    assert_eq!((px(&p, 10, 30), px(&p, 90, 30), px(&p, 2, 2)), (WHITE, WHITE, (0, 0, 255)));
}

fn effect(bounds: Rect, opacity: f32, filters: Vec<Filter>, blend: BlendMode, backdrop: Option<Backdrop>) -> DisplayItem {
    DisplayItem::PushEffect { bounds, opacity, filters, blend, backdrop: backdrop.map(Box::new), mask: None }
}

#[test]
fn an_effect_group_filters_and_blends_its_items() {
    // The filter applies to the group; the clip that was open at the push applies to the result.
    let shadow = Filter::DropShadow { offset: Point::new(25.0, 0.0), std_dev: 0.0, color: BLUE };
    let items = vec![
        DisplayItem::PushClip { rect: Rect::new(0.0, 0.0, 35.0, 40.0), radii: Radii::ZERO },
        effect(Rect::new(0.0, 0.0, 10.0, 10.0), 1.0, vec![Filter::Grayscale(1.0), shadow], BlendMode::Normal, None),
        rect(0.0, 0.0, 10.0, 10.0, RED),
        DisplayItem::PopEffect,
        DisplayItem::PopClip,
    ];
    for scale in [1u32, 2] {
        let p = draw(items.clone(), 60.0, 20.0, scale as f32);
        assert!(near(px(&p, 5 * scale, 5 * scale), (54, 54, 54)), "{:?}", px(&p, 5 * scale, 5 * scale));
        assert_eq!(px(&p, 15 * scale, 5 * scale), WHITE);
        assert_eq!(px(&p, 26 * scale, 5 * scale), (0, 0, 255));
        assert_eq!(px(&p, 34 * scale, 5 * scale), (0, 0, 255));
        assert_eq!(px(&p, 35 * scale, 5 * scale), WHITE, "the clip cuts the shadow of the group");
    }
    // The opacity and the blend mode apply when the group goes on the layer below: cyan multiplied with yellow is
    // green, and one half of green over yellow is (128, 255, 0).
    let p = draw(vec![rect(0.0, 0.0, 20.0, 20.0, Color::rgb(255, 255, 0)), effect(Rect::new(0.0, 0.0, 20.0, 20.0), 0.5, vec![], BlendMode::Multiply, None), rect(0.0, 0.0, 20.0, 20.0, Color::rgb(0, 255, 255)), DisplayItem::PopEffect], 20.0, 20.0, 1.0);
    assert!(near(px(&p, 10, 10), (128, 255, 0)), "{:?}", px(&p, 10, 10));
    // The backdrop filter reads the layer below inside its rectangle, before the items of the group.
    let backdrop = Backdrop { rect: Rect::new(10.0, 0.0, 10.0, 20.0), radii: Radii::ZERO, filters: vec![Filter::Invert(1.0)] };
    let p = draw(vec![rect(0.0, 0.0, 40.0, 20.0, RED), effect(Rect::new(10.0, 0.0, 10.0, 20.0), 1.0, vec![], BlendMode::Normal, Some(backdrop)), DisplayItem::PopEffect], 40.0, 20.0, 1.0);
    assert_eq!((px(&p, 5, 5), px(&p, 15, 5), px(&p, 25, 5)), ((255, 0, 0), (0, 255, 255), (255, 0, 0)));
    // An old host that does not know the item draws the items of the group: a group with no filters, no blend
    // mode, and an opacity of 1 changes nothing.
    let p = draw(vec![effect(Rect::new(0.0, 0.0, 10.0, 10.0), 1.0, vec![], BlendMode::Normal, None), rect(0.0, 0.0, 10.0, 10.0, RED), DisplayItem::PopEffect], 10.0, 10.0, 1.0);
    assert_eq!(px(&p, 5, 5), (255, 0, 0));
}

/// The blend of a group reads only the pixels that its items change. The picture is the same as for the full layer, also
/// when the items are outside of the bounds of the group (a shadow, for example).
#[test]
fn a_group_has_all_pixels_of_its_items() {
    let shadow = DisplayItem::Shadow { rect: Rect::new(20.0, 20.0, 9.0, 9.0), radii: Radii::ZERO, offset: Point::new(0.0, 0.0), blur: 3.0, spread: 9.0, color: BLUE, inset: false };
    let turn = |items: Vec<DisplayItem>| [vec![DisplayItem::PushTransform { matrix: [0.7, 0.7, -0.7, 0.7, 30.0, 3.0] }], items, vec![DisplayItem::PopTransform]].concat();
    let group = |items: Vec<DisplayItem>| [vec![effect(Rect::new(20.0, 20.0, 9.0, 9.0), 0.8, vec![], BlendMode::Multiply, None)], items, vec![DisplayItem::PopEffect]].concat();
    // A line has no part of its own, so the group reads the full layer. This line has no color.
    let full = || vec![DisplayItem::Line { from: Point::new(0.0, 0.0), to: Point::new(1.0, 0.0), width: 1.0, color: Color::TRANSPARENT, style: BorderStyle::Solid }];
    let boxes = || vec![rect(3.0, 4.0, 11.3, 7.6, RED), rect(40.0, 44.5, 90.0, 9.0, GREEN), rect(f32::NAN, 0.0, f32::INFINITY, 4.0, BLUE)];
    for items in [boxes(), vec![shadow.clone()], turn(boxes()), [group(boxes()), turn(vec![shadow.clone()])].concat(), turn(group(vec![rect(-9.0, 9.0, 30.0, 4.0, RED)])), vec![]] {
        for scale in [1.0, 1.5] {
            let below = || vec![rect(0.0, 0.0, 50.0, 50.0, Color::rgb(250, 240, 200))];
            let part = draw([below(), group(items.clone())].concat(), 60.0, 60.0, scale);
            let all = draw([below(), group([items.clone(), full()].concat())].concat(), 60.0, 60.0, scale);
            assert!(part.data() == all.data(), "{items:?}");
        }
    }
    let shown = draw(group(vec![shadow]), 60.0, 60.0, 1.0);
    assert_ne!(px(&shown, 13, 13), WHITE);
    // Very many small groups do not each read the full picture.
    let many: Vec<DisplayItem> = (0..10_000).flat_map(|i| group(vec![rect((i % 900) as f32, 5.0, 3.0, 3.0, RED)])).collect();
    let t = std::time::Instant::now();
    draw(many, 1000.0, 1000.0, 1.0);
    assert!(t.elapsed() < std::time::Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 5 }), "{:?}", t.elapsed());
}

#[test]
fn a_mask_multiplies_the_group() {
    let layer = |x: f32, width: f32, color: Color, luminance: bool, composite: MaskComposite| MaskLayer { items: vec![rect(x, 0.0, width, 20.0, color)], luminance, composite };
    let black = Color::BLACK;
    // The bottom layer covers 0 to 20, and the top layer covers 10 to 30.
    let shown = |composite: MaskComposite| {
        let mask = GroupMask { layers: vec![layer(0.0, 20.0, black, false, MaskComposite::Add), layer(10.0, 20.0, black, false, composite)] };
        let push = DisplayItem::PushEffect { bounds: Rect::new(0.0, 0.0, 40.0, 20.0), opacity: 1.0, filters: vec![], blend: BlendMode::Normal, backdrop: None, mask: Some(Box::new(mask)) };
        let p = draw(vec![push, rect(0.0, 0.0, 40.0, 20.0, RED), DisplayItem::PopEffect], 40.0, 20.0, 1.0);
        [5, 15, 25, 35].map(|x| px(&p, x, 10) != WHITE)
    };
    assert_eq!(shown(MaskComposite::Add), [true, true, true, false]);
    assert_eq!(shown(MaskComposite::Subtract), [false, false, true, false]);
    assert_eq!(shown(MaskComposite::Intersect), [false, true, false, false]);
    assert_eq!(shown(MaskComposite::Exclude), [true, false, true, false]);
    // The luminance of white is one, and the luminance of black is zero.
    let mask = GroupMask { layers: vec![layer(0.0, 10.0, black, true, MaskComposite::Add), layer(10.0, 10.0, Color::WHITE, true, MaskComposite::Add)] };
    let push = DisplayItem::PushEffect { bounds: Rect::new(0.0, 0.0, 40.0, 20.0), opacity: 0.5, filters: vec![], blend: BlendMode::Normal, backdrop: None, mask: Some(Box::new(mask)) };
    let p = draw(vec![push, rect(0.0, 0.0, 40.0, 20.0, RED), DisplayItem::PopEffect], 40.0, 20.0, 1.0);
    assert_eq!((px(&p, 5, 10), px(&p, 25, 10)), (WHITE, WHITE));
    assert!(near(px(&p, 15, 10), (255, 128, 128)), "{:?}", px(&p, 15, 10));
}

#[test]
fn a_shadow_has_the_pixels_of_its_box() {
    // The edges of a box go to device pixels. The shadow goes with the box, so it does not show at an edge where
    // it has the same place as the box.
    let shadow = |x: f32, y: f32| DisplayItem::Shadow {
        rect: Rect::new(x, y, 20.0, 10.4),
        radii: Radii::ZERO,
        offset: Point::new(-2.0, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: BLUE,
        inset: false,
    };
    let pixmap = draw(vec![shadow(10.0, 4.3), shadow(10.4, 20.5)], 40.0, 40.0, 1.0);
    assert_eq!(ink(&pixmap, 8, 0, 10, 40), 2 * 11 + 2 * 10);
    assert_eq!(ink(&pixmap, 10, 0, 40, 40), 0);
}
