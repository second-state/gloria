//! The scroll origin of a scroll container and of the viewport (CSSOM View, section 4, "scrolling area"), and
//! `scrollWidth` and `scrollHeight`.
//!
//! The content of a box from left to right overflows to the right, and its scroll offset is zero or positive.
//! The content of a box with `direction: rtl` overflows to the left, and its scroll offset is zero or negative.

use gloria::geom::{Point, Rect};
use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, InputEvent, Page, Viewport};
use gloria::paint::DisplayItem;

const BASE: &str = "<!doctype html><style>html,body{margin:0;font-size:20px;line-height:20px}</style>";

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(&format!("{BASE}{html}"), "about:blank");
    page.pump();
    page
}

/// Runs a script. The elements of the tests are in variables with the names of their ids.
fn js(p: &mut Page, source: &str) -> String {
    let ids = "var [s, t, m, c, k, wide, plain] = ['s', 't', 'm', 'c', 'k', 'wide', 'plain'].map((i) => document.getElementById(i));";
    p.eval(&format!("{ids}{source}")).unwrap_or_else(|e| panic!("{source}: {e}"))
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

const SCROLLER: &str = "<style>#s{width:100px;height:40px;overflow:auto;scrollbar-width:none} #in{width:300px;height:100px} #a{width:20px;height:20px;background:#f00}</style>";

#[test]
fn scroll_width_and_scroll_height_are_the_size_of_the_scrollable_overflow() {
    let mut p = page(&format!("{SCROLLER}<div id=s><div id=in><div id=a></div></div></div><div id=plain style='width:50px;height:30px;padding:5px;border:2px solid'>x</div>"));
    assert_eq!(js(&mut p, "[s.scrollWidth, s.scrollHeight, s.clientWidth, s.clientHeight].join()"), "300,100,100,40");
    // An element whose content does not overflow has its client size.
    assert_eq!(js(&mut p, "[plain.scrollWidth, plain.scrollHeight].join()"), "60,40");
    // The values follow the content.
    assert_eq!(js(&mut p, "document.getElementById('in').style.width = '150px'; [s.scrollWidth, s.scrollHeight].join()"), "150,100");
    // A box that does not clip has the size of its scrollable overflow too.
    assert_eq!(js(&mut p, "s.style.overflow = 'visible'; [s.scrollWidth, s.scrollHeight].join()"), "150,100");
}

#[test]
fn the_scroll_offset_of_an_element_stays_in_its_range() {
    let mut p = page(&format!("{SCROLLER}<div id=s><div id=in><div id=a></div></div></div><div id=plain style='width:50px;height:30px'>x</div>"));
    assert_eq!(js(&mut p, "s.scrollLeft = 50; s.scrollTop = 10; [s.scrollLeft, s.scrollTop].join()"), "50,10");
    assert_eq!(js(&mut p, "s.scrollLeft = 5000; s.scrollTop = 5000; [s.scrollLeft, s.scrollTop].join()"), "200,60");
    assert_eq!(js(&mut p, "s.scrollLeft = -5; s.scrollTop = -5; [s.scrollLeft, s.scrollTop].join()"), "0,0");
    assert_eq!(js(&mut p, "s.scrollTo(120, 30); [s.scrollLeft, s.scrollTop].join()"), "120,30");
    // The range becomes smaller with the content: the offset follows at the next layout.
    assert_eq!(js(&mut p, "document.getElementById('in').style.width = '150px'; s.clientWidth; [s.scrollLeft, s.scrollTop].join()"), "50,30");
    // An element that is not a scroll container does not scroll.
    assert_eq!(js(&mut p, "plain.scrollLeft = 10; plain.scrollTop = 10; [plain.scrollLeft, plain.scrollTop].join()"), "0,0");
}

#[test]
fn the_content_of_a_scroll_container_from_right_to_left_overflows_to_the_left() {
    let mut p = page(&format!("{SCROLLER}<div id=s dir=rtl><div id=in><div id=a></div></div></div>"));
    // The start of the content is at the right: the red box shows at the right edge.
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(80.0, 0.0, 20.0, 20.0)]);
    assert_eq!(js(&mut p, "[s.scrollWidth, s.scrollLeft, document.getElementById('in').getBoundingClientRect().left].join()"), "300,0,-200");
    // The offset is zero at the start and negative toward the left.
    assert_eq!(js(&mut p, "s.scrollLeft = -50; s.scrollLeft"), "-50");
    p.pump();
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(130.0, 0.0, 20.0, 20.0)]);
    assert_eq!(js(&mut p, "s.scrollLeft = 10; s.scrollLeft"), "0");
    assert_eq!(js(&mut p, "s.scrollLeft = -5000; s.scrollLeft"), "-200");
    assert_eq!(js(&mut p, "document.getElementById('in').getBoundingClientRect().left"), "0");
    assert_eq!(js(&mut p, "s.scrollTo({ left: -120 }); s.scrollLeft"), "-120");
}

#[test]
fn the_wheel_scrolls_a_container_from_right_to_left() {
    let mut p = page(&format!("{SCROLLER}<div id=s dir=rtl><div id=in><div id=a></div></div></div>"));
    // The content has nothing at the right of its start.
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 20.0, dx: 30.0, dy: 0.0 });
    assert_eq!(js(&mut p, "s.scrollLeft"), "0");
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 20.0, dx: -30.0, dy: 0.0 });
    assert_eq!(js(&mut p, "s.scrollLeft"), "-30");
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 20.0, dx: -3000.0, dy: 0.0 });
    assert_eq!(js(&mut p, "s.scrollLeft"), "-200");
    assert_eq!(p.scroll_offset(), Point::new(0.0, 0.0));
}

#[test]
fn a_long_line_from_right_to_left_overflows_to_the_left() {
    // 30 Hebrew letters are 300 pixels wide.
    let text = "\u{05D0}".repeat(30);
    let mut p = page(&format!("<div id=s dir=rtl style='width:100px;overflow:auto;white-space:nowrap'>{text}</div>"));
    assert_eq!(js(&mut p, "[s.scrollWidth, s.scrollLeft].join()"), "300,0");
    assert_eq!(js(&mut p, "s.scrollLeft = -999; s.scrollLeft"), "-200");
    // The same line from left to right overflows to the right.
    let mut p = page("<div id=s style='width:100px;overflow:auto;white-space:nowrap'>abcdefghijabcdefghijabcdefghij</div>");
    assert_eq!(js(&mut p, "s.scrollLeft = 999; [s.scrollWidth, s.scrollLeft].join()"), "300,200");
}

#[test]
fn the_scroll_bar_of_a_container_from_right_to_left_starts_at_the_right() {
    let thumb = |p: &Page| -> Vec<Rect> {
        p.display_list()
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Rect { rect, color, .. } if (color.r, color.a) == (96, 170) => Some(*rect),
                _ => None,
            })
            .collect()
    };
    let mut p = page("<style>#s{width:200px;height:40px;overflow-x:auto;overflow-y:hidden} #in{width:800px;height:20px}</style><div id=s dir=rtl><div id=in></div></div>");
    // The track is 196 pixels long, and one quarter of the content shows. The thumb is at the right end.
    assert_eq!(thumb(&p), [Rect::new(149.0, 32.0, 49.0, 6.0)]);
    js(&mut p, "s.scrollLeft = -600");
    p.pump();
    assert_eq!(thumb(&p), [Rect::new(2.0, 32.0, 49.0, 6.0)]);
}

#[test]
fn the_viewport_of_a_document_from_right_to_left_scrolls_to_the_left() {
    let mut p = page("<style>#wide{width:1000px;height:50px} #a{width:20px;height:20px;background:#f00}</style><body dir=rtl><div id=wide><div id=a></div></div>");
    // The root element is 400 pixels wide, and the wide box starts at its right edge.
    assert!(p.dump_layout().contains("block <div#wide> -600,0 1000x50"), "{}", p.dump_layout());
    assert_eq!(p.content_size().width, 1000.0);
    assert_eq!(p.scroll_range(), (Point::new(-600.0, 0.0), Point::new(0.0, 0.0)));
    assert_eq!(p.scroll_offset(), Point::new(0.0, 0.0));
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(380.0, 0.0, 20.0, 20.0)]);
    // The host scrolls to the left with a negative offset.
    p.scroll_to(-100.0, 0.0);
    p.pump();
    assert_eq!(p.scroll_offset(), Point::new(-100.0, 0.0));
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(480.0, 0.0, 20.0, 20.0)]);
    assert_eq!(js(&mut p, "[scrollX, pageXOffset, document.documentElement.scrollLeft, document.documentElement.scrollWidth].join()"), "-100,-100,-100,1000");
    p.scroll_to(50.0, 0.0);
    assert_eq!(p.scroll_offset().x, 0.0);
    p.scroll_by(-5000.0, 0.0);
    assert_eq!(p.scroll_offset().x, -600.0);
    assert_eq!(js(&mut p, "wide.getBoundingClientRect().left"), "0");
    // A script scrolls with the same numbers.
    assert_eq!(js(&mut p, "scrollTo(-250, 0); scrollX"), "-250");
    assert_eq!(js(&mut p, "scrollBy(-50, 0); scrollX"), "-300");
    assert_eq!(js(&mut p, "scrollTo(10, 0); scrollX"), "0");
    // The wheel moves the viewport.
    p.handle_event(InputEvent::Wheel { x: 50.0, y: 20.0, dx: -40.0, dy: 0.0 });
    assert_eq!(p.scroll_offset().x, -40.0);
}

#[test]
fn the_direction_of_the_viewport_comes_from_the_body_element() {
    // `direction` on the root element goes to the `body` element by inheritance.
    let p = page("<html dir=rtl><div style='width:1000px;height:50px'></div>");
    assert_eq!(p.scroll_range().0.x, -600.0);
    // A `body` element from left to right in a root element from right to left: the viewport is from left to right.
    let p = page("<html dir=rtl><body dir=ltr><div style='width:1000px;height:50px'></div>");
    assert_eq!(p.scroll_range(), (Point::new(0.0, 0.0), Point::new(600.0, 0.0)));
    // A document from left to right does not reach content at the left of its start.
    let p = page("<div style='width:100px;height:50px;margin-left:-300px'></div>");
    assert_eq!(p.scroll_range(), (Point::new(0.0, 0.0), Point::new(0.0, 0.0)));
}

#[test]
fn scroll_into_view_scrolls_the_scroll_containers_and_the_viewport() {
    let mut p = page(
        "<style>#s{width:100px;height:40px;overflow:auto} #in{width:300px;height:200px;position:relative}
         #t{position:absolute;left:150px;top:120px;width:20px;height:20px} #tall{height:1000px}</style>
         <div style='height:500px'></div><div id=s><div id=in><div id=t></div></div></div><div id=tall></div>",
    );
    // The default: the top edge in the block axis, and the nearest edge in the inline axis.
    assert_eq!(js(&mut p, "t.scrollIntoView(); [s.scrollLeft, s.scrollTop, scrollY].join()"), "70,120,620");
    assert_eq!(js(&mut p, "t.scrollIntoView(); [s.scrollLeft, s.scrollTop, scrollY].join()"), "70,120,620");
    assert_eq!(js(&mut p, "t.scrollIntoView({ block: 'end', inline: 'start' }); [s.scrollLeft, s.scrollTop, scrollY].join()"), "150,100,340");
    assert_eq!(js(&mut p, "t.scrollIntoView({ block: 'center', inline: 'center' }); [s.scrollLeft, s.scrollTop, scrollY].join()"), "110,110,480");
    assert_eq!(js(&mut p, "scrollTo(0, 0); s.scrollTo(0, 0); t.scrollIntoView({ block: 'nearest' }); [s.scrollLeft, s.scrollTop, scrollY].join()"), "70,100,340");
    assert_eq!(js(&mut p, "t.scrollIntoView(false); [s.scrollLeft, s.scrollTop, scrollY].join()"), "70,100,340");
    assert_eq!(js(&mut p, "try { t.scrollIntoView({ block: 'top' }); 'no error' } catch (e) { e.name }"), "TypeError");
}

#[test]
fn scroll_into_view_in_a_container_from_right_to_left() {
    let mut p = page(
        "<style>#s{width:100px;height:40px;overflow:auto} #in{width:300px;height:20px;position:relative}
         #t{position:absolute;left:120px;top:0;width:20px;height:20px}</style>
         <div id=s dir=rtl><div id=in><div id=t></div></div></div>",
    );
    // The box of the content is from -200 to 100. The target is from -80 to -60.
    assert_eq!(js(&mut p, "t.scrollIntoView(); s.scrollLeft"), "-80");
    // The start of the inline axis is the right edge: the right edge of the target goes to the right edge.
    assert_eq!(js(&mut p, "t.scrollIntoView({ inline: 'start' }); s.scrollLeft"), "-160");
    assert_eq!(js(&mut p, "t.scrollIntoView({ inline: 'end' }); s.scrollLeft"), "-80");
    assert_eq!(js(&mut p, "t.getBoundingClientRect().left"), "0");
}

#[test]
fn the_columns_that_overflow_from_right_to_left_can_be_reached() {
    // Three columns of 100 pixels in a box of 100 pixels: two columns are at the left of the box.
    let mut p = page(
        "<style>#m{width:100px;height:40px;columns:1;column-gap:0;column-fill:auto;overflow:auto}
         #m div{height:40px} #c{background:#f00}</style>
         <div id=m dir=rtl><div></div><div></div><div id=c></div></div>",
    );
    assert_eq!(js(&mut p, "[m.scrollWidth, m.scrollLeft, c.getBoundingClientRect().left].join()"), "300,0,-200");
    assert_eq!(js(&mut p, "c.scrollIntoView(); [m.scrollLeft, c.getBoundingClientRect().left].join()"), "-200,0");
    p.pump();
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(0.0, 0.0, 100.0, 40.0)]);
}

#[test]
fn a_sticky_box_stays_in_a_scrollport_from_right_to_left() {
    let mut p = page(
        "<style>#s{width:100px;height:40px;overflow:auto} #in{width:300px;height:20px}
         #k{position:sticky;right:0;width:20px;height:20px;background:#f00}</style>
         <div id=s dir=rtl><div id=in><div id=k></div></div></div>",
    );
    js(&mut p, "s.scrollLeft = -150");
    p.pump();
    assert_eq!(rects(&p, (255, 0, 0)), [Rect::new(80.0, 0.0, 20.0, 20.0)]);
}
