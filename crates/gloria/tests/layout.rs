//! Layout tests: each page in `tests/pages` has a layout tree dump next to it.
//!
//! The Text interface is `FixedText`: each character is 0.5 em wide (1 em for wide characters), so the dumps
//! do not depend on the fonts of the machine. `GLORIA_BLESS=1 cargo test -p gloria --test layout` writes the dumps.

use gloria::dom::DomTree;
use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, InputEvent, Page, PointerButton, Viewport};
use std::path::PathBuf;

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(html, "about:blank");
    page.pump();
    page
}

#[test]
fn pages_match_their_dumps() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/pages");
    let bless = std::env::var_os("GLORIA_BLESS").is_some();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("the directory of the pages")
        .map(|e| e.expect("a directory entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .collect();
    names.sort();
    assert!(names.len() >= 10, "the pages are missing");
    let mut failed = Vec::new();
    for path in names {
        let html = std::fs::read_to_string(&path).expect("the page");
        let dump = page(&html).dump_layout();
        let expected_path = path.with_extension("txt");
        if bless {
            std::fs::write(&expected_path, &dump).expect("write the dump");
            continue;
        }
        let expected = std::fs::read_to_string(&expected_path).unwrap_or_default();
        if expected != dump {
            eprintln!("--- {} ---\n{dump}", path.display());
            failed.push(path.file_name().expect("a file name").to_string_lossy().into_owned());
        }
    }
    assert!(failed.is_empty(), "the layout changed for: {failed:?}");
}

#[test]
fn display_list_has_the_paint_order() {
    use gloria::paint::DisplayItem;
    let p = page(
        "<style>body{margin:0;background:#eee} #a{width:50px;height:50px;background:#f00;position:relative;z-index:2}
         #b{width:50px;height:50px;background:#00f;margin-top:-20px}</style><div id=a></div><div id=b>hi</div>",
    );
    let list = p.display_list();
    assert_eq!(list.background, gloria::geom::Color::rgb(0xee, 0xee, 0xee));
    let kinds: Vec<String> = list
        .items
        .iter()
        .map(|i| match i {
            DisplayItem::Rect { color, .. } => format!("rect {:02x}{:02x}{:02x}", color.r, color.g, color.b),
            DisplayItem::Text { text, .. } => format!("text {text}"),
            _ => "other".to_string(),
        })
        .collect();
    // The box with `z-index` is painted after the text of the box that follows it in the tree.
    assert_eq!(kinds, ["rect eeeeee", "rect 0000ff", "text hi", "rect ff0000"]);
}

#[test]
fn input_events_change_the_page() {
    let mut p = page(
        "<style>body{margin:0} a:hover{color:red} #tall{height:1000px}</style>
         <input type=checkbox id=c style='margin:0;width:20px;height:20px;display:block'><a href=x id=l>link</a><div id=tall></div>",
    );
    let dom = p.dom();
    let c = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some("c")).expect("the checkbox");
    assert_eq!(p.hit_test(5.0, 5.0), Some(c));
    assert!(p.dump_layout().contains("replaced <input#c> 0,0 20x20"));
    p.handle_event(InputEvent::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Primary });
    p.handle_event(InputEvent::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Primary });
    assert!(p.pump().needs_paint);
    assert!(p.dom().state(c).contains(gloria::dom::ElementState::CHECKED));

    assert_eq!(p.cursor_at(5.0, 25.0), gloria::style::Cursor::Pointer);
    p.handle_event(InputEvent::PointerMove { x: 5.0, y: 25.0 });
    p.pump();
    let dom = p.dom();
    let l = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some("l")).expect("the link");
    assert_eq!(dom.style(l).expect("a style").color, gloria::geom::Color::rgb(255, 0, 0));

    assert!(p.content_size().height > 1000.0);
    p.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: 120.0 });
    assert_eq!(p.scroll_offset().y, 120.0);
    assert!(p.pump().needs_paint);
    assert_eq!(p.hit_test(5.0, 5.0).and_then(|n| p.dom().attr(n, "id").map(str::to_string)), Some("tall".to_string()));
}

/// The top of the first rectangle of one color in the display list.
fn rect_top(p: &Page, color: (u8, u8, u8)) -> Option<f32> {
    use gloria::paint::DisplayItem;
    p.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if (c.r, c.g, c.b) == color => Some(rect.y),
        _ => None,
    })
}

fn id_at(p: &Page, x: f32, y: f32) -> Option<String> {
    p.hit_test(x, y).and_then(|n| p.dom().attr(n, "id").map(str::to_string))
}

#[test]
fn sticky_boxes_follow_the_scroll_offsets() {
    let mut p = page(
        "<style>body{margin:0} #sec{height:200px;margin-top:30px} #h{position:sticky;top:10px;height:20px;background:#f00}
         #box{overflow:auto;height:100px;width:200px} #s{position:sticky;top:0;height:10px;background:#00f} #in{height:400px}
         .tall{height:1000px} #foot{position:sticky;bottom:0;height:20px;background:#0f0}</style>
         <div id=sec><div id=h></div></div><div id=box><div id=s></div><div id=in></div></div>
         <div class=tall></div><div id=foot></div>
         <script>addEventListener('scroll', () => console.log(document.getElementById('h').getBoundingClientRect().top))</script>",
    );
    // Layout keeps the boxes in flow.
    let dump = p.dump_layout();
    assert!(dump.contains("block <div#h> 0,30 400x20"), "{dump}");
    assert!(dump.contains("block <div#foot> 0,1330 400x20"), "{dump}");
    // Without a scroll offset the header is at its place in flow. The footer is at the bottom of the viewport.
    assert_eq!(rect_top(&p, (255, 0, 0)), Some(30.0));
    assert_eq!(rect_top(&p, (0, 255, 0)), Some(280.0));
    assert_eq!(id_at(&p, 5.0, 290.0), Some("foot".to_string()));

    // The header stays 10 pixels below the top of the viewport.
    p.scroll_to(0.0, 100.0);
    p.pump();
    assert_eq!(rect_top(&p, (255, 0, 0)), Some(10.0));
    assert_eq!(id_at(&p, 5.0, 15.0), Some("h".to_string()));
    assert_eq!(p.take_log().last().map(|e| e.text.clone()), Some("10".to_string()));
    // The header does not leave its containing block: the bottom of the section is at 10.
    p.scroll_to(0.0, 220.0);
    p.pump();
    assert_eq!(rect_top(&p, (255, 0, 0)), Some(-10.0));

    // In a scroll container, the box stays at the top of the scrollport.
    p.scroll_to(0.0, 0.0);
    p.handle_event(InputEvent::Wheel { x: 10.0, y: 250.0, dx: 0.0, dy: 50.0 });
    p.pump();
    assert_eq!(p.scroll_offset().y, 0.0);
    assert_eq!(rect_top(&p, (0, 0, 255)), Some(230.0));
    assert_eq!(id_at(&p, 5.0, 235.0), Some("s".to_string()));
    assert_eq!(id_at(&p, 5.0, 245.0), Some("in".to_string()));
    // The end of the page: the footer is at its place in flow.
    p.scroll_to(0.0, 2000.0);
    p.pump();
    assert_eq!(p.scroll_offset().y, 1050.0);
    assert_eq!(rect_top(&p, (0, 255, 0)), Some(280.0));
}
