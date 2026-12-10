//! The pages in `pages/` go through the full pipeline: parse, style, layout, display list, picture.
//! The fonts are the fonts of the machine, so the tests read only pixels that do not depend on text.

use gloria::host::StdClock;
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, render_page, CosmicText, FileNetwork, SharedText};
use std::path::PathBuf;

fn render(name: &str) -> (Page, tiny_skia::Pixmap) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join(name);
    let html = std::fs::read_to_string(&path).expect("the page");
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(StdClock::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    load_page(&mut page, &html, path.to_str().expect("a path in UTF-8"));
    let pixmap = render_page(&page, &text);
    (page, pixmap)
}

fn pixel(pixmap: &tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let c = pixmap.pixel(x, y).expect("a pixel in the picture");
    (c.red(), c.green(), c.blue())
}

#[test]
fn login_page() {
    let (page, pixmap) = render("login.html");
    assert_eq!(page.title(), "Sign in to the network");
    assert!(!page.is_loading());
    // The logo: a square with the accent color in the header.
    assert_eq!(pixel(&pixmap, 34, 28), (0x24, 0x63, 0xeb));
    // The header is white and the card is white.
    assert_eq!(pixel(&pixmap, 300, 10), (255, 255, 255));
    assert_eq!(pixel(&pixmap, 240, 100), (255, 255, 255));
    assert!(page.dump_layout().contains("control <button"));
}

#[test]
fn article_page_loads_its_style_sheets_and_its_image() {
    let (page, pixmap) = render("article.html");
    // `article.css` gives the color of the navigation bar. It imports `base.css`.
    assert_eq!(pixel(&pixmap, 470, 5), (0x14, 0x32, 0x4a));
    let dump = page.dump_layout();
    // The image has the size of its attributes and floats to the right.
    assert!(dump.contains("replaced <img> 338,"), "{dump}");
    assert!(page.image(gloria::paint::ImageId(0)).is_some());
    assert!(dump.contains("table <table>"));
}

#[test]
fn chinese_page() {
    let (page, pixmap) = render("chinese.html");
    assert_eq!(page.title(), "潮汐表的原理");
    assert_eq!(pixel(&pixmap, 240, 4), (0xb7, 0x28, 0x2e));
    assert!(page.content_size().height > 800.0);
}

#[test]
fn a_script_signs_in_on_the_login_page() {
    use gloria_ref::{run_script, settle, ManualClock};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("login.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    let before = render_page(&page, &text);
    run_script(&mut page, &text, &clock, "click 240,238; type li@example.com").expect("the steps");
    let after = render_page(&page, &text);
    // The focus ring is at the left edge of the email field, and the text is in the field.
    assert_ne!(pixel(&before, 84, 238), pixel(&after, 84, 238));
    assert_eq!(page.text_input_state().map(|s| s.value), Some("li@example.com".to_string()));
    // The caret shows, and it does not show after half of its period.
    run_script(&mut page, &text, &clock, "wait 530").expect("the steps");
    assert_ne!(after.data(), render_page(&page, &text).data());

    run_script(&mut page, &text, &clock, "key Tab; type secret12; key Enter").expect("the steps");
    assert_eq!(page.title(), "You are connected");
    run_script(&mut page, &text, &clock, "back").expect("the steps");
    assert_eq!(page.title(), "Sign in to the network");
    assert!(run_script(&mut page, &text, &clock, "jump 1,2").is_err());
}

#[test]
fn grid_page() {
    let (page, pixmap) = render("grid.html");
    // The header is in the first row and the footer is in the last row: the row between them takes the free space.
    assert_eq!(pixel(&pixmap, 240, 20), (0x14, 0x32, 0x4a));
    assert_eq!(pixel(&pixmap, 240, 785), (0xd9, 0xde, 0xe4));
    let dump = page.dump_layout();
    assert!(dump.contains("grid <div> 0,0 480x800"), "{dump}");
    // The column of the navigation is 110 pixels wide. The main column starts after the gap.
    assert!(dump.contains("block <nav> 8,"), "{dump}");
    let nav = dump.lines().find(|l| l.contains("block <nav>")).expect("the navigation");
    assert!(nav.contains(" 110x"), "{nav}");
    assert!(dump.contains("block <main> 126,"), "{dump}");
}

#[test]
fn features_page() {
    use gloria::page::InputEvent;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("features.html");
    let html = std::fs::read_to_string(&path).expect("the page");
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(StdClock::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    load_page(&mut page, &html, path.to_str().expect("a path in UTF-8"));
    let pixmap = render_page(&page, &text);
    let dump = page.dump_layout();
    // The position and the size of the box of an element: the two last words of its line in the dump.
    let geometry = |id: &str| -> (f32, f32, String) {
        let line = dump.lines().find(|l| l.contains(&format!("#{id}>"))).unwrap_or_else(|| panic!("{id} has no box"));
        let mut words = line.split_whitespace().rev();
        let size = words.next().expect("a size").to_string();
        let (x, y) = words.next().and_then(|p| p.split_once(',')).expect("a position");
        (x.parse().expect("a number"), y.parse().expect("a number"), size)
    };
    // `aspect-ratio: 2 / 1` with a width of 120 pixels.
    let (x, y, size) = geometry("ratio");
    assert_eq!(size, "120x60");
    assert_eq!(pixel(&pixmap, x as u32 + 60, y as u32 + 30), (0x24, 0x63, 0xeb));
    // `min(100%, 200px)` and `clamp(50px, 25%, 400px)` in a box of 448 pixels.
    assert_eq!(geometry("minw").2, "200x12");
    assert_eq!(geometry("clampw").2, "112x12");
    // The generated content, the counters, and the markers are in the tree.
    for part in ["\"I. \"", "\"[note] \"", "\"\u{ab}\"", "\"\u{203a}\"", "\"20.\"", "\"\u{4e8c}\u{3001}\"", "\"\u{3b2}. \"", "\"-> \"", "\"D\""] {
        assert!(dump.contains(part), "{part} is not in {dump}");
    }
    // The sticky header stays at the top of the viewport after a scroll.
    assert_eq!(pixel(&pixmap, 470, 5), (0x14, 0x32, 0x4a));
    page.handle_event(InputEvent::Wheel { x: 240.0, y: 400.0, dx: 0.0, dy: 300.0 });
    gloria_ref::settle(&mut page);
    assert_eq!(page.scroll_offset().y, 300.0);
    let scrolled = render_page(&page, &text);
    assert_eq!(pixel(&scrolled, 470, 5), (0x14, 0x32, 0x4a));
    assert_eq!(pixel(&scrolled, x as u32 + 60, y as u32 + 30 - 300), (0x24, 0x63, 0xeb));
}
