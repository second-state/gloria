//! Vertical writing modes (CSS Writing Modes 4): `writing-mode`, `text-orientation`, and `text-combine-upright`.
//!
//! The Text interface is `FixedText`: an ideograph is 1 em wide, and a Latin letter is 0.5 em wide. The font
//! size is 20px and the line height is 20px: the ascent is 16px. The viewport is 400 by 300 pixels.
//! The ideographs of the tests are U+65E5, U+672C, and U+8A9E.

mod common;

use gloria::geom::{Point, Rect};
use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::{DisplayItem, TextFlow};

const BASE: &str = "<style>html,body{margin:0;font-size:20px;line-height:20px} p{margin:0}</style>";
const JA: &str = "\u{65E5}\u{672C}\u{8A9E}";

/// A page with a document. `root` is the style of the root element.
fn page_with(root: &str, body: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(&format!("<!doctype html><html style='{root}'>{BASE}<body>{body}"), "about:blank");
    page.pump();
    page
}

fn page(body: &str) -> Page {
    page_with("", body)
}

/// A page whose root element has `writing-mode: vertical-rl`.
fn vertical(body: &str) -> Page {
    page_with("writing-mode:vertical-rl", body)
}

fn js(p: &mut Page, source: &str) -> String {
    let ids = "var [a, b, c, d, v, s] = ['a', 'b', 'c', 'd', 'v', 's'].map((i) => document.getElementById(i));";
    p.eval(&format!("{ids}{source}")).unwrap_or_else(|e| panic!("{source}: {e}"))
}

/// The border box of an element in the document.
fn rect(p: &mut Page, id: &str) -> (f32, f32, f32, f32) {
    let text = js(p, &format!("var r = document.getElementById('{id}').getBoundingClientRect(); [r.x + scrollX, r.y + scrollY, r.width, r.height].join()"));
    let n: Vec<f32> = text.split(',').map(|v| v.parse().unwrap()).collect();
    (n[0], n[1], n[2], n[3])
}

/// The text items of the display list: the text, the origin, the length along the line, and the form.
fn texts(p: &Page) -> Vec<(String, f32, f32, f32, TextFlow)> {
    p.display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { text, origin, width, flow, .. } => Some((text.clone(), origin.x, origin.y, *width, *flow)),
            _ => None,
        })
        .collect()
}

fn t(text: &str, x: f32, y: f32, width: f32, flow: TextFlow) -> (String, f32, f32, f32, TextFlow) {
    (text.to_string(), x, y, width, flow)
}

/// The rectangles of the display list with a color.
fn rects(p: &Page, rgb: (u8, u8, u8)) -> Vec<Rect> {
    p.display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Rect { rect, color, .. } if (color.r, color.g, color.b) == rgb && color.a == 255 => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn a_vertical_block_in_a_horizontal_page_has_the_size_of_its_text() {
    let mut p = page(&format!("<div id=v style='writing-mode:vertical-rl'>{JA}</div><div id=a>x</div>"));
    // Three cells of 20 pixels in one line: the line is 20 pixels wide.
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 20.0, 60.0));
    // The next block is below the vertical block.
    assert_eq!(rect(&mut p, "a"), (0.0, 60.0, 400.0, 20.0));
    // The origin of upright text is the middle of the top side of its first cell.
    assert_eq!(texts(&p)[0], t(JA, 10.0, 0.0, 60.0, TextFlow::Upright));
}

#[test]
fn the_lines_of_vertical_rl_go_from_right_to_left() {
    let mut p = page(&format!("<div id=v style='writing-mode:vertical-rl;height:40px'>{JA}\u{65E5}</div>"));
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 40.0, 40.0));
    assert_eq!(texts(&p), [t("\u{65E5}\u{672C}", 30.0, 0.0, 40.0, TextFlow::Upright), t("\u{8A9E}\u{65E5}", 10.0, 0.0, 40.0, TextFlow::Upright)]);
}

#[test]
fn the_lines_of_vertical_lr_go_from_left_to_right() {
    let mut p = page(&format!("<div id=v style='writing-mode:vertical-lr;height:40px'>{JA}\u{65E5}</div>"));
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 40.0, 40.0));
    assert_eq!(texts(&p), [t("\u{65E5}\u{672C}", 10.0, 0.0, 40.0, TextFlow::Upright), t("\u{8A9E}\u{65E5}", 30.0, 0.0, 40.0, TextFlow::Upright)]);
}

#[test]
fn latin_text_in_a_vertical_line_is_sideways() {
    let p = page("<div style='writing-mode:vertical-rl'>\u{65E5}\u{672C}abc</div>");
    // The baseline of the sideways text is 16 pixels (the ascent) from the right side of the line. The origin
    // is the top end of the baseline. The three letters are 30 pixels long.
    assert_eq!(texts(&p), [t("\u{65E5}\u{672C}", 10.0, 0.0, 40.0, TextFlow::Upright), t("abc", 4.0, 40.0, 30.0, TextFlow::Sideways)]);
    // `vertical-lr`: the side of the ascenders is the right side too.
    let p = page("<div style='writing-mode:vertical-lr'>abc</div>");
    assert_eq!(texts(&p), [t("abc", 4.0, 0.0, 30.0, TextFlow::Sideways)]);
}

#[test]
fn text_orientation_changes_the_form_of_the_characters() {
    let p = page("<div style='writing-mode:vertical-rl;text-orientation:upright'>ab</div>");
    // Each upright letter has a cell of 1 em.
    assert_eq!(texts(&p), [t("ab", 10.0, 0.0, 40.0, TextFlow::Upright)]);
    let p = page(&format!("<div style='writing-mode:vertical-rl;text-orientation:sideways'>{JA}</div>"));
    assert_eq!(texts(&p), [t(JA, 4.0, 0.0, 60.0, TextFlow::Sideways)]);
    let p = page(&format!("<div style='writing-mode:sideways-rl'>{JA}</div>"));
    assert_eq!(texts(&p), [t(JA, 4.0, 0.0, 60.0, TextFlow::Sideways)]);
}

#[test]
fn sideways_lr_goes_from_the_bottom_to_the_top() {
    let mut p = page("<div id=v style='writing-mode:sideways-lr;height:100px'>abc def</div>");
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 20.0, 100.0));
    // The text starts at the bottom of the box. The origin is the bottom end of the baseline, and the side of
    // the ascenders is the left side.
    assert_eq!(texts(&p), [t("abc def", 16.0, 100.0, 70.0, TextFlow::SidewaysLeft)]);
}

#[test]
fn a_vertical_document_puts_its_blocks_from_right_to_left() {
    let mut p = vertical(&format!("<p id=a>{JA}</p><p id=b>{JA}</p>"));
    // A block has the height of the viewport, and the first block is at the right side of the viewport.
    assert_eq!(rect(&mut p, "a"), (380.0, 0.0, 20.0, 300.0));
    assert_eq!(rect(&mut p, "b"), (360.0, 0.0, 20.0, 300.0));
    assert_eq!(texts(&p), [t(JA, 390.0, 0.0, 60.0, TextFlow::Upright), t(JA, 370.0, 0.0, 60.0, TextFlow::Upright)]);
}

#[test]
fn the_writing_mode_of_the_body_is_the_principal_writing_mode() {
    let mut p = page_with("", &format!("<style>body{{writing-mode:vertical-rl}}</style><p id=a>{JA}</p>"));
    assert_eq!(rect(&mut p, "a"), (380.0, 0.0, 20.0, 300.0));
}

#[test]
fn the_flow_relative_properties_follow_the_writing_mode() {
    let mut p = vertical(
        "<div id=a style='margin-block-start:10px;padding-inline-start:5px;inline-size:100px;block-size:50px;border-block-end:2px solid'></div>
         <div id=b style='margin-inline-start:7px;inset-block-start:3px;position:relative;width:30px;height:40px'></div>",
    );
    // The block start is the right side, and the inline start is the top side.
    assert_eq!(rect(&mut p, "a"), (338.0, 0.0, 52.0, 105.0));
    assert_eq!(js(&mut p, "var cs = getComputedStyle(a); [cs.marginRight, cs.paddingTop, cs.height, cs.width, cs.borderLeftWidth, cs.inlineSize, cs.blockSize, cs.marginBlockStart].join()"), "10px,5px,100px,50px,2px,100px,50px,10px");
    // `inset-block-start` is `right`: the box moves 3 pixels to the left.
    assert_eq!(rect(&mut p, "b"), (305.0, 7.0, 30.0, 40.0));
    // In a horizontal document the same names are the usual sides.
    let mut p = page("<div id=a style='margin-block-start:10px;padding-inline-start:5px;inline-size:100px;block-size:50px'></div>");
    assert_eq!(rect(&mut p, "a"), (0.0, 10.0, 105.0, 50.0));
}

#[test]
fn the_user_agent_margins_are_on_the_block_axis() {
    let mut p = page_with("writing-mode:vertical-rl", "<style>p{margin:revert}</style><p id=a>x</p><p id=b>x</p><dl id=c>x</dl>");
    // 1 em at the block start (the right side), and no margin at the top.
    assert_eq!(rect(&mut p, "a"), (360.0, 0.0, 20.0, 300.0));
    assert_eq!(rect(&mut p, "b"), (320.0, 0.0, 20.0, 300.0));
    assert_eq!(rect(&mut p, "c"), (280.0, 0.0, 20.0, 300.0));
}

#[test]
fn a_percentage_is_a_part_of_the_same_physical_side() {
    let mut p = vertical("<div style='width:200px'><div id=a style='width:25%;height:50%;padding-top:10%'></div></div><div id=b style='width:25%;height:10px'></div>");
    // The width is a part of the width of the containing block, the height is a part of its height, and a
    // padding is a part of the inline size of the containing block: its height.
    assert_eq!(rect(&mut p, "a"), (350.0, 0.0, 50.0, 180.0));
    // The block size of the body is not definite: a percentage of it is `auto`.
    assert_eq!(rect(&mut p, "b"), (200.0, 0.0, 0.0, 10.0));
}

#[test]
fn a_positioned_box_in_a_vertical_document_reads_the_physical_offsets() {
    let mut p = vertical(&format!(
        "<div id=a style='position:absolute;left:20px;top:10px;width:30px;height:40px'></div>
         <div id=b style='position:relative;width:100px;height:200px'>{JA}<div id=c style='position:absolute;right:5px;bottom:6px;width:10px;height:10px'></div><span id=d style='position:absolute'>x</span></div>
         <div id=s style='position:fixed;right:0;bottom:0;width:8px;height:9px'></div>"
    ));
    assert_eq!(rect(&mut p, "a"), (20.0, 10.0, 30.0, 40.0));
    assert_eq!(rect(&mut p, "b"), (300.0, 0.0, 100.0, 200.0));
    assert_eq!(rect(&mut p, "c"), (385.0, 184.0, 10.0, 10.0));
    // The static position: after the text of the first line.
    assert_eq!(rect(&mut p, "d"), (380.0, 60.0, 20.0, 10.0));
    assert_eq!(rect(&mut p, "s"), (392.0, 291.0, 8.0, 9.0));
}

#[test]
fn a_horizontal_block_in_a_vertical_document_is_an_orthogonal_flow() {
    let mut p = vertical("<p id=a>x</p><div id=b style='writing-mode:horizontal-tb;width:100px'>aa bb cc dd ee ff</div><p id=c>x</p>");
    // The block is 100 pixels wide: 3 words in a line, 2 lines. It is at the inline start: the top.
    assert_eq!(rect(&mut p, "b"), (280.0, 0.0, 100.0, 40.0));
    assert_eq!(rect(&mut p, "c"), (260.0, 0.0, 20.0, 300.0));
    assert_eq!(texts(&p)[1], t("aa bb cc", 280.0, 16.0, 80.0, TextFlow::Horizontal));
    // Without a width, the inline size of the orthogonal flow is not more than the width of the viewport.
    let mut p = vertical("<div id=b style='writing-mode:horizontal-tb'>aa bb</div>");
    assert_eq!(rect(&mut p, "b"), (350.0, 0.0, 50.0, 20.0));
}

#[test]
fn an_inline_box_with_another_writing_mode_is_an_inline_block() {
    let mut p = page(&format!("<p>ab<span id=v style='writing-mode:vertical-rl'>{JA}</span>cd</p>"));
    assert_eq!(js(&mut p, "getComputedStyle(v).display"), "inline-block");
    // The bottom of the box is on the baseline of the line.
    assert_eq!(rect(&mut p, "v"), (20.0, 0.0, 20.0, 60.0));
    assert_eq!(texts(&p), [t("ab", 0.0, 60.0, 20.0, TextFlow::Horizontal), t(JA, 30.0, 0.0, 60.0, TextFlow::Upright), t("cd", 40.0, 60.0, 20.0, TextFlow::Horizontal)]);
}

#[test]
fn a_flex_container_and_a_grid_follow_the_writing_mode() {
    let mut p = vertical(
        "<div style='display:flex;width:100px'><div id=a style='width:30px;height:40px'></div><div id=b style='flex:1'></div></div>
         <div style='display:grid;grid-template-columns:50px 60px;grid-template-rows:20px 30px'><div id=c></div><div id=d></div><div id=s></div></div>",
    );
    // The main axis of a row is the inline axis: it goes down.
    assert_eq!(rect(&mut p, "a"), (370.0, 0.0, 30.0, 40.0));
    assert_eq!(rect(&mut p, "b"), (300.0, 40.0, 100.0, 260.0));
    // The columns of a grid are on the inline axis, and the rows go from right to left.
    assert_eq!(rect(&mut p, "c"), (280.0, 0.0, 20.0, 50.0));
    assert_eq!(rect(&mut p, "d"), (280.0, 50.0, 20.0, 60.0));
    assert_eq!(rect(&mut p, "s"), (250.0, 0.0, 30.0, 50.0));
}

#[test]
fn a_table_in_a_vertical_document_has_vertical_rows() {
    let mut p = vertical("<table style='border-spacing:0'><tr><td id=a style='padding:0;width:50px;height:30px'></td><td id=b style='padding:0;width:60px;height:30px'></td></tr><tr><td id=c style='padding:0;width:25px;height:40px'></td><td></td></tr></table>");
    // A row has the width of its widest cell, and a column has the height of its highest cell.
    assert_eq!(rect(&mut p, "a"), (340.0, 0.0, 60.0, 40.0));
    assert_eq!(rect(&mut p, "b"), (340.0, 40.0, 60.0, 30.0));
    assert_eq!(rect(&mut p, "c"), (315.0, 0.0, 25.0, 40.0));
    // The first length of `border-spacing` is the horizontal distance: the distance between two rows.
    let mut p = vertical("<table style='border-spacing:4px 10px'><tr><td id=a style='padding:0;width:20px;height:30px'></td><td id=b style='padding:0;width:20px;height:30px'></td></tr><tr><td id=c style='padding:0;width:20px;height:30px'></td></tr></table>");
    assert_eq!(rect(&mut p, "a"), (376.0, 10.0, 20.0, 30.0));
    assert_eq!(rect(&mut p, "b"), (376.0, 50.0, 20.0, 30.0));
    assert_eq!(rect(&mut p, "c"), (352.0, 10.0, 20.0, 30.0));
}

#[test]
fn a_replaced_box_keeps_its_physical_size() {
    let mut p = vertical(&format!("<p>{JA}<canvas id=a width=30 height=50></canvas><input id=b type=checkbox style='margin:0'></p><div id=c style='aspect-ratio:2;height:60px'></div>"));
    assert_eq!(rect(&mut p, "a").2, 30.0);
    assert_eq!(rect(&mut p, "a").3, 50.0);
    assert_eq!((rect(&mut p, "b").2, rect(&mut p, "b").3), (13.0, 13.0));
    // The canvas is after the text in the line.
    assert_eq!(rect(&mut p, "a").1, 60.0);
    // `aspect-ratio` is the ratio of the physical width to the physical height.
    assert_eq!(rect(&mut p, "c"), (rect(&mut p, "c").0, 0.0, 120.0, 60.0));
}

#[test]
fn a_form_control_in_a_vertical_document_is_horizontal() {
    let mut p = vertical("<p><input id=a value=abc style='font:20px/20px monospace;border:0;padding:0;margin:0;width:100px'></p>");
    assert_eq!(js(&mut p, "getComputedStyle(a).writingMode"), "horizontal-tb");
    assert_eq!((rect(&mut p, "a").2, rect(&mut p, "a").3), (100.0, 20.0));
    assert!(texts(&p).iter().any(|i| i.0 == "abc" && i.4 == TextFlow::Horizontal));
}

#[test]
fn a_vertical_document_scrolls_to_the_left() {
    let mut p = vertical("<div id=a style='width:900px;height:100px'></div><div id=b style='width:10px;height:10px'></div>");
    assert_eq!(rect(&mut p, "a"), (-500.0, 0.0, 900.0, 100.0));
    // The scroll origin is the right side of the content: the offsets are zero or negative.
    assert_eq!(p.scroll_range(), (Point::new(-510.0, 0.0), Point::new(0.0, 0.0)));
    assert_eq!(js(&mut p, "[document.documentElement.scrollWidth, document.documentElement.scrollHeight, scrollX].join()"), "910,300,0");
    assert_eq!(js(&mut p, "scrollTo(-200, 0); [scrollX, b.getBoundingClientRect().x].join()"), "-200,-310");
    assert_eq!(js(&mut p, "scrollTo(50, 0); scrollX"), "0");
    // A scroll container.
    let mut p = page("<div id=s style='writing-mode:vertical-rl;width:100px;height:50px;overflow:auto;scrollbar-width:none'><div id=a style='width:250px;height:20px'></div></div>");
    assert_eq!(js(&mut p, "[s.scrollWidth, s.scrollLeft].join()"), "250,0");
    assert_eq!(js(&mut p, "s.scrollLeft = -500; s.scrollLeft"), "-150");
    assert_eq!(js(&mut p, "s.scrollLeft = 10; s.scrollLeft"), "0");
}

#[test]
fn css_supports_knows_the_values_that_have_an_effect() {
    let mut p = page("");
    let supports = |p: &mut Page, name: &str, value: &str| js(p, &format!("CSS.supports('{name}', '{value}')"));
    for value in ["horizontal-tb", "vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr"] {
        assert_eq!(supports(&mut p, "writing-mode", value), "true", "{value}");
    }
    for value in ["mixed", "upright", "sideways"] {
        assert_eq!(supports(&mut p, "text-orientation", value), "true", "{value}");
    }
    assert_eq!(supports(&mut p, "text-combine-upright", "all"), "true");
    assert_eq!(supports(&mut p, "text-combine-upright", "none"), "true");
    assert_eq!(supports(&mut p, "text-combine-upright", "digits 2"), "false");
    assert_eq!(supports(&mut p, "writing-mode", "diagonal"), "false");
    assert_eq!(supports(&mut p, "text-orientation", "use-glyph-orientation"), "false");
    // The properties inherit.
    let mut p = page("<div style='writing-mode:vertical-lr;text-orientation:upright'><p id=a>x</p></div>");
    assert_eq!(js(&mut p, "var cs = getComputedStyle(a); [cs.writingMode, cs.textOrientation, cs.textCombineUpright].join()"), "vertical-lr,upright,none");
}

#[test]
fn text_combine_upright_puts_horizontal_text_in_one_cell() {
    let mut p = vertical(&format!("<p id=a>{JA}<span id=b style='text-combine-upright:all'>12</span>\u{65E5}</p>"));
    // The cell is 20 pixels long, as a cell of an upright character.
    assert_eq!(texts(&p), [t(JA, 390.0, 0.0, 60.0, TextFlow::Upright), t("12", 380.0, 76.0, 20.0, TextFlow::Horizontal), t("\u{65E5}", 390.0, 80.0, 20.0, TextFlow::Upright)]);
    assert_eq!(rect(&mut p, "a"), (380.0, 0.0, 20.0, 300.0));
    // A text that is wider than the cell has narrow glyphs: the display list has a scale for it.
    let p = vertical("<p><span style='text-combine-upright:all'>2026</span></p>");
    let scale = p.display_list().items.iter().find_map(|i| if let DisplayItem::PushTransform { matrix } = i { Some(matrix[0]) } else { None });
    assert_eq!(scale, Some(0.5));
    // In horizontal text the property changes nothing.
    let p = page("<p><span style='text-combine-upright:all'>12</span></p>");
    assert_eq!(texts(&p), [t("12", 0.0, 16.0, 20.0, TextFlow::Horizontal)]);
}

#[test]
fn text_from_right_to_left_in_a_vertical_line_goes_up() {
    let p = vertical("<p dir=rtl style='height:100px'>\u{05D0}\u{05D1}\u{05D2}</p>");
    // The line starts at the bottom. The text is sideways, and it is from right to left on its baseline.
    let items = p.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, origin, rtl, flow, .. } = i { Some((text.clone(), origin.x, origin.y, *rtl, *flow)) } else { None }).collect::<Vec<_>>();
    assert_eq!(items, [("\u{05D0}\u{05D1}\u{05D2}".to_string(), 384.0, 70.0, true, TextFlow::Sideways)]);
}

#[test]
fn a_decoration_line_of_vertical_text_is_vertical() {
    let p = vertical(&format!("<p style='text-decoration:underline'>{JA}</p>"));
    let lines: Vec<(Point, Point)> = p.display_list().items.iter().filter_map(|i| if let DisplayItem::Line { from, to, .. } = i { Some((*from, *to)) } else { None }).collect();
    // The line is at the left side of the cells.
    assert_eq!(lines, [(Point::new(381.0, 0.0), Point::new(381.0, 60.0))]);
}

#[test]
fn a_change_of_the_writing_mode_is_a_new_layout() {
    let mut p = page(&format!("<div id=v>{JA}</div>"));
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 400.0, 20.0));
    js(&mut p, "v.style.writingMode = 'vertical-rl'");
    p.pump();
    assert_eq!(rect(&mut p, "v"), (0.0, 0.0, 20.0, 60.0));
    // A paint property of a vertical document needs no layout, and the display list has the new color.
    let mut p = vertical(&format!("<p id=a style='background:#f00;width:20px;height:30px'></p><p style='color:#00f' id=b>{JA}</p>"));
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(380.0, 0.0, 20.0, 30.0)]);
    js(&mut p, "a.style.background = '#0f0'; b.style.color = '#f00'");
    p.pump();
    assert_eq!(rects(&p, (0, 255, 0)), [Rect::new(380.0, 0.0, 20.0, 30.0)]);
    assert!(p.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { color, .. } if color.r == 255)));
}

#[test]
fn a_multi_column_container_in_a_vertical_document_has_columns_from_top_to_bottom() {
    let mut p = vertical("<div style='columns:2;column-gap:20px;width:40px;height:220px'><div id=a style='width:40px;height:10px'></div><div id=b style='width:40px;height:10px'></div></div>");
    // The columns are 100 pixels long on the inline axis. Each column has 40 pixels of the block axis.
    assert_eq!(rect(&mut p, "a"), (360.0, 0.0, 40.0, 10.0));
    assert_eq!(rect(&mut p, "b"), (360.0, 120.0, 40.0, 10.0));
}

#[test]
fn a_vertical_lr_block_in_a_vertical_rl_document_keeps_its_sizes() {
    let mut p = vertical(&format!("<div id=a style='writing-mode:vertical-lr;width:60px;height:50px'>{JA}{JA}</div><div id=b style='writing-mode:sideways-lr'>ab</div><p id=c>x</p>"));
    assert_eq!(rect(&mut p, "a"), (340.0, 0.0, 60.0, 50.0));
    // The lines of the block go from left to right.
    assert_eq!(texts(&p)[0], t("\u{65E5}\u{672C}", 350.0, 0.0, 40.0, TextFlow::Upright));
    assert_eq!(texts(&p)[1].1, 370.0);
    // A block without sizes has the inline size of its containing block, and its text goes up.
    assert_eq!(rect(&mut p, "b"), (320.0, 0.0, 20.0, 300.0));
    assert_eq!(texts(&p)[3], t("ab", 336.0, 300.0, 20.0, TextFlow::SidewaysLeft));
    assert_eq!(rect(&mut p, "c"), (300.0, 0.0, 20.0, 300.0));
}

#[test]
fn scroll_into_view_reads_the_writing_mode_of_the_scrollport() {
    let mut p = vertical("<div style='width:500px;height:10px'></div><div id=a style='width:100px;height:10px'></div><div style='width:500px;height:10px'></div>");
    // The block start is the right side: the right side of the element comes to the right side of the viewport.
    assert_eq!(rect(&mut p, "a"), (-200.0, 0.0, 100.0, 10.0));
    assert_eq!(js(&mut p, "a.scrollIntoView(); scrollX"), "-500");
    assert_eq!(js(&mut p, "a.scrollIntoView({block: 'end'}); scrollX"), "-200");
}

// ---- The selection and the caret ----

/// A page with the harness of the interaction tests. The root element is vertical.
fn interactive(mode: &str, body: &str) -> common::Harness {
    common::harness(&format!("<!doctype html><html style='writing-mode:{mode}'>{BASE}<body>{body}"))
}

fn selection(h: &mut common::Harness) -> String {
    h.page.eval("(() => { const s = getSelection(); return s.rangeCount ? `${s.toString()}|${s.anchorOffset}|${s.focusOffset}` : 'none'; })()").unwrap()
}

/// The caret of a vertical line: the rectangle with a height of 1 pixel in the display list.
fn caret(h: &common::Harness) -> Option<Rect> {
    h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, .. } if rect.height == 1.0 => Some(*rect),
        _ => None,
    })
}

#[test]
fn a_drag_along_a_vertical_line_selects_its_text() {
    let mut h = interactive("vertical-rl", &format!("<p>{JA}{JA}</p>"));
    h.clock.advance(1000.0);
    h.down(390.0, 21.0);
    h.moved(390.0, 59.0);
    h.up(390.0, 59.0);
    assert_eq!(selection(&mut h), "\u{672C}\u{8A9E}|1|3");
    // The highlight is the part of the column between the two places.
    let highlight: Vec<Rect> = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Rect { rect, color, .. } if (color.r, color.g, color.b) == (0xb3, 0xd4, 0xfc) => Some(*rect),
        _ => None,
    }).collect();
    assert_eq!(highlight, [Rect::new(380.0, 20.0, 20.0, 40.0)]);
    // Sideways text: each letter is 10 pixels long.
    let mut h = interactive("vertical-rl", "<p>abcdef</p>");
    h.clock.advance(1000.0);
    h.down(390.0, 11.0);
    h.moved(390.0, 38.0);
    h.up(390.0, 38.0);
    assert_eq!(selection(&mut h), "bcd|1|4");
}

#[test]
fn the_caret_of_a_vertical_line_is_horizontal_and_the_arrow_keys_follow_the_lines() {
    // Two lines of two cells: the first line is at the right.
    let mut h = interactive("vertical-rl", &format!("<p contenteditable style='height:40px;outline:0'>{JA}\u{65E5}</p>"));
    h.click(390.0, 19.0);
    assert_eq!(selection(&mut h), "|1|1");
    assert_eq!(caret(&h), Some(Rect::new(380.0, 20.0, 20.0, 1.0)));
    // Down is the next character of the line.
    h.key("ArrowDown");
    assert_eq!(selection(&mut h), "|2|2");
    h.key("ArrowUp");
    h.key("ArrowUp");
    assert_eq!(selection(&mut h), "|0|0");
    h.key("ArrowDown");
    // Left is the next line, at the same distance from the top.
    h.key("ArrowLeft");
    assert_eq!(selection(&mut h), "|3|3");
    assert_eq!(caret(&h), Some(Rect::new(360.0, 20.0, 20.0, 1.0)));
    h.key("ArrowRight");
    assert_eq!(selection(&mut h), "|1|1");
    // The typed text goes to the caret.
    h.text("x");
    assert_eq!(h.page.eval("document.querySelector('p').textContent").unwrap(), "\u{65E5}x\u{672C}\u{8A9E}\u{65E5}");
}

#[test]
fn the_caret_of_sideways_lr_counts_from_the_bottom() {
    let mut h = interactive("sideways-lr", "<p contenteditable style='height:100px;outline:0'>abcd</p>");
    // The inline start is the bottom: the box is at the bottom of the viewport, and its text starts at its
    // bottom. The place after "a" is 10 pixels above the bottom.
    h.click(10.0, 289.0);
    assert_eq!(selection(&mut h), "|1|1");
    assert_eq!(caret(&h), Some(Rect::new(0.0, 290.0, 20.0, 1.0)));
    // Up is the next character.
    h.key("ArrowUp");
    assert_eq!(selection(&mut h), "|2|2");
    h.key("ArrowDown");
    h.key("ArrowDown");
    assert_eq!(selection(&mut h), "|0|0");
}

#[test]
fn a_click_in_a_vertical_block_of_a_horizontal_page_finds_its_text() {
    let mut h = common::harness(&format!("<!doctype html>{BASE}<p id=h>abc</p><div contenteditable style='writing-mode:vertical-rl;height:60px;outline:0'>{JA}{JA}</div>"));
    // The block is 40 pixels wide below the paragraph. Its first line is the right one.
    h.click(30.0, 20.0 + 41.0);
    assert_eq!(selection(&mut h), "|2|2");
    assert_eq!(caret(&h), Some(Rect::new(20.0, 60.0, 20.0, 1.0)));
    h.click(10.0, 20.0 + 19.0);
    assert_eq!(selection(&mut h), "|4|4");
}

#[test]
fn a_change_of_a_vertical_document_gives_the_state_of_a_new_update() {
    let mut p = vertical(&format!(
        "<p id=a>{JA}<span id=b style='text-combine-upright:all'>12</span>abc</p><div id=c style='writing-mode:horizontal-tb;width:100px'>aa bb</div><table><tr><td id=d>x</td></tr></table>"
    ));
    for change in [
        "a.style.color = '#f00'",
        "b.style.color = '#00f'",
        "c.style.background = '#0f0'",
        "d.style.borderTop = '2px solid'",
        "a.style.textOrientation = 'upright'",
        "c.style.writingMode = 'vertical-lr'",
        "document.documentElement.style.writingMode = 'horizontal-tb'",
        "document.documentElement.style.writingMode = 'sideways-lr'",
    ] {
        js(&mut p, change);
        p.pump();
        p.check_incremental().unwrap_or_else(|e| panic!("{change}: {e}"));
    }
    // The text of the cell has the new color.
    let blue = p.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { text, color, .. } if text == "12" && color.b == 255));
    assert!(blue);
}

#[test]
fn a_resize_observer_gives_the_sizes_of_the_axes_of_the_writing_mode() {
    let mut p = vertical("<div id=a style='width:30px;height:70px'></div><script>var seen = ''; new ResizeObserver((e) => { const s = e[0].contentBoxSize[0]; seen = [s.inlineSize, s.blockSize, e[0].contentRect.width].join(); }).observe(document.getElementById('a'));</script>");
    p.pump();
    p.pump();
    assert_eq!(js(&mut p, "seen"), "70,30,30");
}

#[test]
fn the_content_keywords_and_calc_size_follow_the_writing_mode() {
    // In a vertical block, `height` is the inline size and `width` is the block size.
    let v = "writing-mode:vertical-rl;float:left";
    let mut p = page(&format!(
        "<div id=a style='{v};height:max-content'>{JA}</div>\
         <div id=b style='{v};height:min-content'>{JA}</div>\
         <div id=c style='{v};height:calc-size(max-content, size * 2)'>{JA}</div>\
         <div id=d style='{v};height:60px;width:calc-size(auto, size + 10px)'>{JA}</div>"
    ));
    let size = |p: &mut Page, id: &str| {
        let r = rect(p, id);
        (r.2, r.3)
    };
    assert_eq!(size(&mut p, "a"), (20.0, 60.0));
    assert_eq!(size(&mut p, "b"), (60.0, 20.0));
    assert_eq!(size(&mut p, "c"), (20.0, 120.0));
    assert_eq!(size(&mut p, "d"), (30.0, 60.0));
}
