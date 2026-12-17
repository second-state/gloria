//! The pages in `pages/` go through the full pipeline: parse, style, layout, display list, picture.
//! The fonts are the fonts of the machine, so the tests read only pixels that do not depend on text.

use gloria::host::{ManualClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, render_page, CosmicText, FileNetwork, SharedText};
use std::path::PathBuf;

fn render(name: &str) -> (Page, tiny_skia::Pixmap) {
    render_at(name, 1.0)
}

/// Renders a page with a device pixel ratio.
fn render_at(name: &str, ratio: f32) -> (Page, tiny_skia::Pixmap) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join(name);
    let html = std::fs::read_to_string(&path).expect("the page");
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(ManualClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: ratio });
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
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    let before = render_page(&page, &text);
    run_script(&mut page, &text, &clock, "click 240,238; type li@example.com").expect("the steps");
    let after = render_page(&page, &text);
    // The focus ring is at the left edge of the email field, and the text is in the field.
    assert_ne!(pixel(&before, 85, 238), pixel(&after, 85, 238));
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
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(ManualClock::new()), Box::new(TestEntropy::new()));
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
    for part in ["\"I. \"", "\"[note] \"", "\"\u{ab}\"", "\"\u{203a}\"", "\"20. \"", "\"\u{4e8c}\u{3001}\"", "\"\u{3b2}. \"", "\"-> \"", "\"D\""] {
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

#[test]
fn paint_page() {
    use gloria::dom::DomTree;
    use gloria::page::InputEvent;
    let (mut page, pixmap) = render("paint.html");
    let dump = page.dump_layout();
    // The position of the box of an element: the word before the size in its line of the dump.
    let at = |id: &str| -> (u32, u32) {
        let line = dump.lines().find(|l| l.contains(&format!("#{id}>"))).unwrap_or_else(|| panic!("{id} has no box"));
        let (x, y) = line.split_whitespace().rev().nth(1).and_then(|p| p.split_once(',')).expect("a position");
        (x.parse::<f32>().expect("a number") as u32, y.parse::<f32>().expect("a number") as u32)
    };
    let (red, green, blue, yellow) = ((0xe1, 0x1d, 0x48), (0x16, 0xa3, 0x4a), (0x24, 0x63, 0xeb), (0xfa, 0xcc, 0x15));
    let page_color = (0xf4, 0xf5, 0xf7);
    // A rotation of 90 degrees is clockwise: the top border of the box is at the right.
    let (x, y) = at("rot90");
    assert_eq!(pixel(&pixmap, x + 25 + 12, y + 15), (0xf5, 0x9e, 0x0b));
    assert_eq!(pixel(&pixmap, x + 25 - 12, y + 15), blue);
    // A linear gradient to the right, and a radial gradient from its center.
    let (x, y) = at("lin");
    let (left, right) = (pixel(&pixmap, x + 1, y + 25), pixel(&pixmap, x + 68, y + 25));
    assert!(left.0 > 200 && left.2 < 90 && right.0 < 60 && right.2 > 210, "{left:?} {right:?}");
    let (x, y) = at("rad");
    let (middle, corner) = (pixel(&pixmap, x + 35, y + 25), pixel(&pixmap, x + 1, y + 1));
    assert!(middle.1 > 190 && corner.1 < 60, "{middle:?} {corner:?}");
    // A conic gradient starts at the top and goes clockwise.
    let (x, y) = at("con");
    assert_eq!(pixel(&pixmap, x + 37, y + 13), red);
    assert_eq!(pixel(&pixmap, x + 37, y + 37), green);
    assert_eq!(pixel(&pixmap, x + 13, y + 37), blue);
    assert_eq!(pixel(&pixmap, x + 13, y + 13), (0x11, 0x11, 0x11));
    assert_eq!(pixel(&pixmap, x + 1, y + 1), page_color);
    // The gradient that repeats has stripes of 5 pixels around its center.
    let (x, y) = at("reprad");
    assert_eq!((pixel(&pixmap, x + 35, y + 25), pixel(&pixmap, x + 35 + 7, y + 25)), (blue, (255, 255, 255)));
    // `background-clip: content-box` shows the color only in the content box.
    let (x, y) = at("clip");
    assert_eq!((pixel(&pixmap, x + 35, y + 25), pixel(&pixmap, x + 8, y + 25)), (blue, page_color));
    // The top layer is a red dot. The layer below it is green in the right half.
    let (x, y) = at("layers");
    assert_eq!(pixel(&pixmap, x + 10, y + 10), red);
    let half = pixel(&pixmap, x + 60, y + 25);
    assert!(half.1 > half.0 && half.1 > half.2, "{half:?}");
    // The tile at `right 6px bottom 4px`.
    let (x, y) = at("corner");
    assert_eq!((pixel(&pixmap, x + 54, y + 40), pixel(&pixmap, x + 67, y + 40)), (blue, (0xdf, 0xe5, 0xee)));
    // The spread of two shadows without a blur, and an inset shadow.
    let (x, y) = at("shspread");
    assert_eq!((pixel(&pixmap, x - 3, y + 25), pixel(&pixmap, x - 8, y + 25)), (red, blue));
    let (x, y) = at("shinset2");
    assert_eq!((pixel(&pixmap, x + 35, y + 3), pixel(&pixmap, x + 35, y + 25)), (red, (255, 255, 255)));
    // The outline is 5 pixels outside of the box.
    let (x, y) = at("out");
    assert_eq!((pixel(&pixmap, x - 6, y + 25), pixel(&pixmap, x - 3, y + 25)), (red, page_color));
    // The clip paths cut the corners of the boxes.
    for id in ["cpc", "cpe", "cpi", "cpp"] {
        let (x, y) = at(id);
        assert_eq!(pixel(&pixmap, x + 2, y + 2), page_color, "{id}");
        assert_ne!(pixel(&pixmap, x + 35, y + 30), page_color, "{id}");
    }
    // The fixed background has stripes of 20 pixels from the top of the viewport.
    let (x, y) = at("fixed");
    let stripe = |y: u32| if (y / 20) % 2 == 0 { blue } else { yellow };
    assert_eq!(pixel(&pixmap, x + 75, y + 25), stripe(y + 25));

    // The hit test: the box with the larger `z-index` is above the other box.
    let id_at = |page: &Page, x: f32, y: f32| page.hit_test(x, y).and_then(|n| page.dom().attr(n, "id").map(str::to_string));
    let (x, y) = at("za");
    assert_eq!(id_at(&page, x as f32 + 60.0, y as f32 + 20.0).as_deref(), Some("za"));
    assert_eq!(id_at(&page, x as f32 + 100.0, y as f32 + 20.0).as_deref(), Some("zb"));
    // The clip path takes the corner out of the hit test.
    let (cx, cy) = at("cpc");
    assert_ne!(id_at(&page, cx as f32 + 2.0, cy as f32 + 2.0).as_deref(), Some("cpc"));
    assert_eq!(id_at(&page, cx as f32 + 35.0, cy as f32 + 25.0).as_deref(), Some("cpc"));

    // After a scroll the thumb of the scroll bar of the viewport is lower, and the fixed background stays.
    let thumb_rows = |pixmap: &tiny_skia::Pixmap| (0..800).filter(|y| pixel(pixmap, 476, *y) != page_color).collect::<Vec<u32>>();
    let before = thumb_rows(&pixmap);
    page.handle_event(InputEvent::Wheel { x: 240.0, y: 400.0, dx: 0.0, dy: 300.0 });
    gloria_ref::settle(&mut page);
    assert_eq!(page.scroll_offset().y, 300.0);
    let text = SharedText::new(CosmicText::new());
    let scrolled = render_page(&page, &text);
    let after = thumb_rows(&scrolled);
    assert!(!before.is_empty() && !after.is_empty() && after[0] > before[0], "{before:?} {after:?}");
    let (x, y) = at("fixed");
    assert_eq!(pixel(&scrolled, x + 75, y + 25 - 300), stripe(y + 25 - 300));
    assert_eq!(id_at(&page, x as f32 + 5.0, y as f32 - 295.0).as_deref(), Some("fixed"));
}

#[test]
fn spinner_page_moves_with_the_clock() {
    use gloria_ref::{run_script, settle, ManualClock};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("spinner.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    let (accent, ring) = ((0x24, 0x63, 0xeb), (0xdb, 0xe4, 0xff));
    // The ring has its center at 240,146. The segment with the accent color starts at the top.
    let start = render_page(&page, &text);
    assert_eq!(pixel(&start, 240, 118), accent);
    assert_eq!(pixel(&start, 240, 174), ring);
    // The bar has no width at the start.
    assert_eq!(pixel(&start, 100, 290), (0xe4, 0xe7, 0xec));
    // The page asks for the next frame while the animations run. The effects sample at the clock of the scripts,
    // whose steps of 0.1 ms have edges that move: the time is within 0.2 ms of 16 ms.
    let next = page.pump().next_timer.expect("a next frame");
    assert!((next - 16.0).abs() < 0.2, "{next}");
    // After half of a turn the segment is at the bottom.
    run_script(&mut page, &text, &clock, "wait 500").expect("the steps");
    let half = render_page(&page, &text);
    assert_eq!(pixel(&half, 240, 118), ring);
    assert_eq!(pixel(&half, 240, 174), accent);
    // After 2 seconds the bar has half of its width.
    run_script(&mut page, &text, &clock, "wait 1500").expect("the steps");
    let later = render_page(&page, &text);
    assert_eq!(pixel(&later, 240, 118), accent);
    assert_eq!(pixel(&later, 100, 290), accent);
    assert_eq!(pixel(&later, 300, 290), (0xe4, 0xe7, 0xec));
    // The pointer on the button starts the transition of its color.
    let before = pixel(&later, 240, 350);
    run_script(&mut page, &text, &clock, "move 240,336; wait 150").expect("the steps");
    let middle = pixel(&render_page(&page, &text), 240, 350);
    run_script(&mut page, &text, &clock, "wait 150").expect("the steps");
    let end = pixel(&render_page(&page, &text), 240, 350);
    assert_eq!(before, accent);
    assert_eq!(end, (0xb4, 0x23, 0x18));
    assert!(middle != before && middle != end, "{middle:?}");
}

#[test]
fn images_page() {
    use gloria::dom::DomTree;
    use gloria::paint::DisplayItem;
    for ratio in [1.0f32, 2.0] {
        let (page, pixmap) = render_at("images.html", ratio);
        let dom = page.dom();
        let rect = |id: &str| {
            let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
            dom.layout_rect(node).unwrap_or_else(|| panic!("{id} has no box"))
        };
        // A pixel of the picture at a place in the box of an element. The place is in CSS pixels.
        let at = |id: &str, dx: f32, dy: f32| {
            let r = rect(id);
            pixel(&pixmap, ((r.x + dx) * ratio) as u32, ((r.y + dy) * ratio) as u32)
        };
        // Each format shows the same picture: a blue sky at the top left, a green hill at the bottom.
        for id in ["png", "jpeg", "gif", "bmp", "webp", "webp-background", "picture"] {
            assert_eq!((rect(id).width, rect(id).height), (96.0, 64.0), "{id}");
            let (sky, hill) = (at(id, 6.0, 6.0), at(id, 34.0, 58.0));
            assert!(sky.2 > 180 && sky.2 > sky.0 + 60, "{id} at {ratio}: {sky:?}");
            assert!(hill.1 > 100 && hill.1 > hill.0 + 40 && hill.1 > hill.2 + 40, "{id} at {ratio}: {hill:?}");
        }
        // `srcset`: the two files have the same size in CSS pixels. The file for the ratio 2 has an orange sky.
        assert_eq!((rect("set").width, rect("set").height), (60.0, 40.0));
        let sky = at("set", 4.0, 4.0);
        assert_eq!(sky.0 > sky.2, ratio == 2.0, "{sky:?}");
        // `image-rendering: pixelated`: a pixel of the image is a square of 16 pixels with one color.
        let (cream, red) = ((250, 240, 200), (200, 40, 40));
        assert_eq!((at("pixelated", 30.0, 8.0), at("pixelated", 34.0, 8.0)), (cream, red));
        // The lossless WebP file has the same pixels as the PNG file.
        assert_eq!((at("webp-lossless", 30.0, 8.0), at("webp-lossless", 34.0, 8.0)), (cream, red));
        // The alpha plane of a lossy WebP file: the hole shows the background of the element, and the top does not.
        let behind = (0xe0, 0xa0, 0x30);
        assert_eq!(at("webp-alpha", 60.0, 30.0), behind);
        assert!(at("webp-alpha", 40.0, 5.0) != behind);
        // An animation shows its first frame: 33 by 21 pixels at (20, 10) on a transparent canvas.
        assert_eq!((at("webp-animation", 8.0, 30.0), at("webp-animation", 70.0, 20.0)), (behind, behind));
        assert!(at("webp-animation", 36.0, 12.0) != behind);
        // The smooth filter mixes the two colors near the border between two pixels.
        let mixed = at("smooth", 32.0, 8.0);
        assert!(mixed.1 > 60 && mixed.1 < 220, "{mixed:?}");
        // The width comes from the text of the caption. The attributes and then the image give the ratio 3.
        assert!((rect("fluid").width / rect("fluid").height - 3.0).abs() < 0.01);
        // The images that did not load: an inline box with the icon and the text, and a box with the size and the border.
        assert_eq!((rect("sized").width, rect("sized").height), (122.0, 62.0));
        assert!(rect("broken").width > 60.0 && rect("broken").height < 30.0);
        let icons = page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Line { .. })).count();
        assert_eq!(icons, 3 * 3);
        assert!(!page.is_loading());
    }
}

#[test]
fn frames_page() {
    use gloria::dom::DomTree;
    let (page, pixmap) = render("frames.html");
    assert!(!page.is_loading());
    let dom = page.dom();
    let note = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some("note")).expect("the note");
    assert_eq!(dom.text_content(note), "The page has 3 frames. The second frame has 1 frame.");
    // The first frame: its content box starts at (20, 72). The red bar is 40 pixels high, and the canvas of the
    // document is yellow below it. The document is longer than the frame: the page is below the frame.
    assert_eq!(pixel(&pixmap, 100, 80), (0xc6, 0x28, 0x28));
    assert_eq!(pixel(&pixmap, 100, 170), (0xff, 0xd5, 0x4f));
    assert_eq!(pixel(&pixmap, 100, 186), (0x1f, 0x3a, 0x5f));
    assert_eq!(pixel(&pixmap, 100, 196), (0xf4, 0xf1, 0xea));
    // The second frame has a frame with a purple canvas at (30, 218).
    assert_eq!(pixel(&pixmap, 100, 240), (0x6a, 0x1b, 0x9a));
    assert_eq!(pixel(&pixmap, 300, 240), (0xbb, 0xde, 0xfb));
    // The third frame: the bar of the script, and the page shows through the canvas of the frame.
    assert_eq!(pixel(&pixmap, 100, 350), (0x2e, 0x7d, 0x32));
    assert_eq!(pixel(&pixmap, 300, 350), (0xf4, 0xf1, 0xea));
}

#[test]
fn svg_page() {
    use gloria::dom::DomTree;
    for ratio in [1.0f32, 2.0] {
        let (page, pixmap) = render_at("svg.html", ratio);
        assert!(!page.is_loading());
        let dom = page.dom();
        let rect = |id: &str| {
            let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
            dom.layout_rect(node).unwrap_or_else(|| panic!("{id} has no box"))
        };
        let at = |id: &str, dx: f32, dy: f32| {
            let r = rect(id);
            pixel(&pixmap, ((r.x + dx) * ratio) as u32, ((r.y + dy) * ratio) as u32)
        };
        // Each of these drawings has the same shape from CSS in the cell at its right, 56 pixels away.
        // The two rasterizers can differ at an edge, thus a small part of the pixels can be different.
        for id in ["rect", "circle", "round", "stroke", "grad", "opacity", "viewbox", "arc", "current", "rule", "use", "transform"] {
            let r = rect(id);
            assert_eq!((r.width, r.height), (48.0, 48.0), "{id}");
            let side = (48.0 * ratio) as u32;
            let (x0, y0, shift) = ((r.x * ratio) as u32, (r.y * ratio) as u32, (56.0 * ratio) as u32);
            let mut different = 0;
            for y in 0..side {
                for x in 0..side {
                    let (a, b) = (pixel(&pixmap, x0 + x, y0 + y), pixel(&pixmap, x0 + shift + x, y0 + y));
                    let far = |a: u8, b: u8| a.abs_diff(b) > 48;
                    different += (far(a.0, b.0) || far(a.1, b.1) || far(a.2, b.2)) as u32;
                }
            }
            assert!(different * 100 <= side * side, "{id} at {ratio}: {different} pixels are different");
            // The cell is not empty.
            assert!((0..side * side).any(|i| pixel(&pixmap, x0 + i % side, y0 + i / side) != (255, 255, 255)), "{id}");
        }
        let (white, blue, red) = ((255, 255, 255), (0x1e, 0x64, 0xc8), (0xc8, 0x28, 0x28));
        // The drawings without a shape from CSS: a pixel inside the shape and a pixel outside of it.
        assert_eq!((at("clip", 24.0, 24.0), at("clip", 4.0, 4.0)), (blue, white));
        assert_eq!((at("evenodd", 8.0, 8.0), at("evenodd", 24.0, 24.0)), (blue, white));
        assert_eq!((at("dash", 8.0, 24.0), at("dash", 16.0, 24.0), at("dash", 24.0, 24.0)), (blue, white, blue));
        assert!(at("radial", 24.0, 24.0).0 > 240);
        assert_eq!(at("radial", 1.0, 1.0), white);
        let edge = at("radial", 24.0, 2.0);
        assert!(edge.2 > 180 && edge.0 < 80, "{edge:?}");
        assert_eq!((at("join", 24.0, 10.0), at("join", 24.0, 36.0)), (blue, white));
        assert_eq!((at("mask", 4.0, 4.0), at("mask", 24.0, 24.0)), (blue, white));
        // The files: the disc is blue and its bar is white. The file of the data URL has a red square.
        for id in ["file", "bg"] {
            let middle = rect(id).width / 2.0;
            assert_eq!((at(id, middle, middle), at(id, middle, middle - 8.0)), (white, blue), "{id}");
        }
        assert_eq!((rect("fluid").width, rect("fluid").height), (32.0, 32.0));
        assert_eq!((at("fluid", 16.0, 16.0), at("fluid", 16.0, 6.0)), (white, blue));
        assert_eq!((at("data", 24.0, 24.0), at("data", 4.0, 4.0)), (red, white));
        // `mask-image`: the disc of the file in the green background color of the box. The bar is not transparent.
        let green = (0x1e, 0x96, 0x32);
        assert_eq!((at("icon", 24.0, 24.0), at("icon", 24.0, 12.0), at("icon", 4.0, 4.0)), (green, green, white));
        // Row 7. The letter M has a full stem at its left side, and the corner of its cell is empty.
        assert!((12..20).any(|x| at("text", x as f32, 24.0) == blue));
        assert_eq!(at("text", 2.0, 2.0), white);
        assert_eq!((at("pattern", 4.0, 4.0), at("pattern", 12.0, 4.0), at("pattern", 36.0, 36.0)), (red, white, red));
        assert_eq!((at("marker", 10.0, 24.0), at("marker", 13.0, 20.5), at("marker", 24.0, 20.5), at("marker", 34.0, 20.5)), (blue, blue, white, blue));
        assert_eq!((at("image", 24.0, 24.0), at("image", 24.0, 12.0), at("image", 2.0, 2.0)), (white, blue, white));
        assert_ne!(at("image", 42.0, 6.0), white);
        assert_eq!((at("order", 24.0, 10.0), at("order", 24.0, 4.0)), (green, red));
        // Row 8. The shadow of the square is black, and it shows 8 pixels from the square.
        let black = (0, 0, 0);
        assert_eq!((at("filter", 10.0, 10.0), at("filter", 33.0, 33.0), at("filter", 33.0, 10.0)), (blue, black, white));
        assert_eq!((at("box-filter", 4.0, 4.0), at("box-filter", 25.0, 25.0), at("box-filter", 25.0, 4.0)), (blue, black, white));
        assert_ne!(at("noise", 10.0, 10.0), at("noise", 30.0, 30.0));
        assert_eq!((at("box-mask", 4.0, 4.0), at("box-mask", 24.0, 24.0)), (blue, white));
        assert_eq!((at("box-clip", 10.0, 10.0), at("box-clip", 40.0, 40.0)), (blue, white));
        // The parts that the engine does not draw show nothing.
        // The animations: the arc made a quarter of a turn, a dot is at its top, and the square is at a quarter of its path.
        let blue = (0x1e, 0x64, 0xc8);
        assert_eq!([at("spin", 36.7, 36.7), at("spin", 36.7, 11.3)], [blue, white]);
        assert_eq!([at("dots", 8.0, 8.0), at("dots", 8.0, 24.0)], [(0x1e, 0x96, 0x32), white]);
        assert_eq!(at("motion", 12.7, 12.7), (0xc8, 0x28, 0x28));
        let r = rect("nothing");
        for y in 0..(48.0 * ratio) as u32 {
            for x in 0..(48.0 * ratio) as u32 {
                assert_eq!(pixel(&pixmap, (r.x * ratio) as u32 + x, (r.y * ratio) as u32 + y), white);
            }
        }
    }
}

#[test]
fn shadow_page() {
    use gloria::dom::DomTree;
    let (page, pixmap) = render("shadow.html");
    assert!(!page.is_loading());
    let dom = page.dom();
    let by_id = |id: &str| dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
    // An element of the shadow tree of a host.
    let inner = |host: &str, id: &str| dom.composed_descendants(by_id(host)).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
    let at = |node, dx: f32, dy: f32| {
        let r = dom.layout_rect(node).expect("the element has a box");
        // A negative distance counts from the right edge or the bottom edge.
        let x = if dx < 0.0 { r.x + r.width + dx } else { r.x + dx };
        let y = if dy < 0.0 { r.y + r.height + dy } else { r.y + dy };
        pixel(&pixmap, x as u32, y as u32)
    };
    let (navy, red, white) = ((0x1f, 0x3a, 0x5f), (0xc6, 0x28, 0x28), (255, 255, 255));
    // The card: the rule `header` of the document does not color the header of the shadow tree.
    assert_eq!(at(inner("card", "head"), -10.0, 10.0), navy);
    assert_eq!(at(by_id("card"), 1.0, 1.0), navy);
    assert_eq!(at(inner("card", "body"), -10.0, 10.0), white);
    // The children of the host are in the default slot, and `::slotted()` gives their colors.
    assert_eq!(at(by_id("swatch"), 5.0, 5.0), (0xff, 0x8f, 0x00));
    assert_eq!(at(by_id("plain"), 5.0, 5.0), (0x00, 0x83, 0x8f));
    assert!(dom.layout_rect(by_id("swatch")).unwrap().y > dom.layout_rect(inner("card", "head")).unwrap().y);
    assert!(dom.layout_rect(by_id("lost")).is_none());
    // `::part()` of the document colors the footer of each card.
    for card in ["card", "warn", "dark"] {
        assert_eq!(at(inner(card, "foot"), 20.0, 5.0), (0x6a, 0x1b, 0x9a), "{card}");
    }
    // `:host(.warn)`, the fallback content of a slot, and `:host-context(.dark)`.
    assert_eq!(at(by_id("warn"), 1.0, 1.0), red);
    assert_eq!(at(inner("warn", "fallback"), 5.0, 5.0), (0x9e, 0x9e, 0x9e));
    assert!(dom.layout_rect(inner("card", "fallback")).is_none());
    assert_eq!(at(inner("dark", "body"), -10.0, 10.0), (0x26, 0x32, 0x38));
    // The declarative shadow root: its bar has the color and the height of its own style sheet.
    let bar = inner("decl", "inner");
    assert_eq!((at(bar, 50.0, 5.0), dom.layout_rect(bar).unwrap().height), ((0x2e, 0x7d, 0x32), 20.0));
    assert_eq!(at(by_id("light"), -10.0, 5.0), (0xbb, 0xde, 0xfb));
    assert_eq!((at(by_id("outer"), 50.0, 5.0), dom.layout_rect(by_id("outer")).unwrap().height), (red, 40.0));
    assert_eq!(
        dom.text_content(by_id("note")),
        "Bars that the document finds: 1; slots of the card: 2; boxes of the element without a slot: 0; targets: swatch 9 card 7."
    );
}

#[test]
fn canvas_page() {
    use gloria::dom::DomTree;
    for ratio in [1.0f32, 2.0] {
        let (mut page, pixmap) = render_at("canvas.html", ratio);
        assert!(!page.is_loading());
        assert!(page.take_log().is_empty(), "the page logs nothing");
        let dom = page.dom();
        let rect = |id: &str| {
            let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the element");
            dom.layout_rect(node).unwrap_or_else(|| panic!("{id} has no box"))
        };
        let at = |id: &str, dx: f32, dy: f32| {
            let r = rect(id);
            pixel(&pixmap, ((r.x + dx) * ratio) as u32, ((r.y + dy) * ratio) as u32)
        };
        // Each of these canvases has the same shape from CSS in the cell at its right, 56 pixels away.
        // The two rasterizers can differ at an edge, thus a small part of the pixels can be different.
        for id in ["rect", "circle", "round", "stroke", "grad", "alpha", "transform", "clip"] {
            let r = rect(id);
            assert_eq!((r.width, r.height), (48.0, 48.0), "{id}");
            let side = (48.0 * ratio) as u32;
            let (x0, y0, shift) = ((r.x * ratio) as u32, (r.y * ratio) as u32, (56.0 * ratio) as u32);
            let mut different = 0;
            for y in 0..side {
                for x in 0..side {
                    let (a, b) = (pixel(&pixmap, x0 + x, y0 + y), pixel(&pixmap, x0 + shift + x, y0 + y));
                    let far = |a: u8, b: u8| a.abs_diff(b) > 48;
                    different += (far(a.0, b.0) || far(a.1, b.1) || far(a.2, b.2)) as u32;
                }
            }
            // The bitmap of a canvas has the size of its attributes: at the ratio 2 the host makes it larger,
            // and its edges are less sharp than the edges of the shape from CSS.
            let part = if ratio == 1.0 { 1 } else { 12 };
            assert!(different * 100 <= side * side * part, "{id} at {ratio}: {different} pixels are different");
            assert!((0..side * side).any(|i| pixel(&pixmap, x0 + i % side, y0 + i / side) != (255, 255, 255)), "{id}");
        }
        let (white, blue, red, green) = ((255, 255, 255), (0x1e, 0x64, 0xc8), (0xc8, 0x28, 0x28), (0x1e, 0x96, 0x32));
        // The large canvas: the border is one pixel, so its bitmap starts one pixel inside the box.
        let chart = |x: f32, y: f32| at("chart", x + 1.0, y + 1.0);
        // The first part of the pie is red, the second is blue, and the third is green.
        assert_eq!((chart(420.0, 80.0), chart(390.0, 105.0), chart(385.0, 60.0)), (red, blue, green));
        // A bar has the gradient: more blue than red at each place, and lighter at the bottom.
        let (top, bottom) = (chart(51.0, 62.0), chart(51.0, 118.0));
        assert!(top.2 > top.0 && bottom.2 > bottom.0 && bottom.0 > top.0 + 60, "{top:?} {bottom:?}");
        // The middle of the star is empty with the even-odd rule, and a point of the star is green.
        assert_eq!((chart(340.0, 185.0), chart(340.0, 160.0)), (white, green));
        // The two circles: yellow, the product of the two colors, and blue.
        assert_eq!((chart(385.0, 180.0), chart(445.0, 180.0)), ((0xf0, 0xd0, 0x20), (0x20, 0xb0, 0xf0)));
        let both = chart(415.0, 180.0);
        assert!(both.0 < 0x30 && both.1 > 0x80 && both.1 < 0xa0 && both.2 < 0x30, "{both:?}");
        // The shadow is darker than the page at the right of the white box, and the box is white.
        let shade = chart(187.0, 185.0);
        assert!(chart(150.0, 175.0) == white && shade.0 < 235 && shade.0 == shade.1, "{shade:?}");
        // The text: the title has dark pixels, and the place at its right has none.
        let dark = |x0: f32, x1: f32, y0: f32, y1: f32| {
            let mut n = 0;
            let (mut y, step) = (y0, 1.0 / ratio);
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    n += (chart(x, y).0 < 100) as u32;
                    x += step;
                }
                y += step;
            }
            n
        };
        assert!(dark(240.0, 380.0, 10.0, 28.0) as f32 > 150.0 * ratio, "the title has {} dark pixels", dark(240.0, 380.0, 10.0, 28.0));
        assert_eq!(dark(390.0, 455.0, 10.0, 28.0), 0);
        // The image of the file: the sky of the scene, and the label on it.
        let sky = at("photo", 10.0, 6.0);
        assert!(sky.2 > 180 && sky.2 > sky.0, "{sky:?}");
        // Eight by four pixels at 96 by 48: each pixel of the bitmap is a square of 12 pixels with one color.
        assert_eq!((rect("scaled").width, rect("scaled").height), (96.0, 48.0));
        assert_eq!((at("scaled", 2.0, 2.0), at("scaled", 10.0, 10.0), at("scaled", 14.0, 2.0), at("scaled", 2.0, 14.0)), (blue, blue, red, red));
        // The pixels of `putImageData`.
        let p = at("pixels", 10.0, 20.0);
        assert!(p.0.abs_diff(50) <= 3 && p.1.abs_diff(100) <= 3 && p.2 == 128, "{p:?}");
    }
}

#[test]
fn subgrid_page() {
    use gloria::dom::DomTree;
    let (page, pixmap) = render("subgrid.html");
    assert!(!page.is_loading());
    // The swatches: relative colors and `color-mix()`. The page background is #f4f1ea.
    assert_eq!(pixel(&pixmap, 50, 40), (255, 0, 0), "oklch(from red l c h)");
    assert_eq!(pixel(&pixmap, 120, 40), (128, 0, 128), "color-mix(in srgb, red, blue)");
    // The hue of #2463eb plus 180 degrees: the red, the green, and the blue change their order.
    assert_eq!(pixel(&pixmap, 190, 40), (0xeb, 0xac, 0x24));
    // One half of #2463eb over the background.
    let half = pixel(&pixmap, 260, 40);
    assert!(half.0.abs_diff(140) <= 1 && half.1.abs_diff(170) <= 1 && half.2.abs_diff(235) <= 1, "{half:?}");
    // `currentColor` is #0a7f3f: the red and the green change places.
    assert_eq!(pixel(&pixmap, 400, 40), (0x7f, 0x0a, 0x3f));

    let dom = page.dom();
    let rects = |selector: fn(&str) -> bool| -> Vec<gloria::geom::Rect> {
        dom.descendants(dom.document())
            .into_iter()
            .filter(|n| dom.attr(*n, "class").is_some_and(selector))
            .filter_map(|n| dom.layout_rect(n))
            .collect()
    };
    // The parts of the three cards are in the rows of the outer grid: each part has one top and one height.
    for part in [(|c| c == "head") as fn(&str) -> bool, |c| c == "body", |c| c == "foot"] {
        let r = rects(part);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|x| x.y == r[0].y && x.height == r[0].height), "{r:?}");
    }
    let cards = rects(|c| c == "card");
    assert!(cards.iter().all(|c| c.height == cards[0].height && (c.width - cards[0].width).abs() < 0.01), "{cards:?}");
    // The fields are subgrids: the second column starts at one place. The label with the most text gives the
    // width of the first column, also for the field with a border and padding.
    let bars = rects(|c| c == "bar");
    assert_eq!(bars.len(), 3);
    assert!(bars.iter().all(|b| b.x == bars[0].x), "{bars:?}");
    assert_eq!(bars[0].right(), 460.0);
    // The right padding and the right border of the third field take space from its last column.
    assert_eq!(bars[2].right(), 448.0);
    // The gaps: 30 pixels between the tracks; a subgrid with a gap of zero and one with a gap of 60 pixels.
    let gaps: Vec<(f32, f32)> = rects(|c| c == "cell").iter().map(|r| (r.x, r.width)).collect();
    assert_eq!(
        gaps,
        [(20.0, 120.0), (170.0, 120.0), (320.0, 120.0), (20.0, 135.0), (155.0, 150.0), (305.0, 135.0), (20.0, 105.0), (185.0, 90.0), (335.0, 105.0)]
    );
}

#[test]
fn worker_page_counts_in_a_worker_and_updates_the_page() {
    use gloria_ref::{log_lines, run_script, settle, ManualClock};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("worker.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 320.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    run_script(&mut page, &text, &clock, "wait 20").expect("the steps");
    assert_eq!(log_lines(&mut page), ["result: 2262 below 20000"]);
    let layout = page.dump_layout();
    assert!(layout.contains("There are 2262 prime numbers below 20000."), "{layout}");
    assert_eq!(page.worker_stats().engines, 1);
    // The bar is full: the color of the fill is at its right end.
    let full = render_page(&page, &text);
    let bar = page.eval("JSON.stringify(document.getElementById('fill').getBoundingClientRect())").expect("the script runs");
    assert!(bar.contains("\"width\":386"), "{bar}");
    assert_eq!(pixel(&full, 420, 118), (0x24, 0x63, 0xeb));
    // A click on the button gives the worker a new task.
    let button = page.eval("(() => { const r = document.getElementById('again').getBoundingClientRect(); return Math.round(r.x + 10) + ',' + Math.round(r.y + 10); })()").expect("the script runs");
    run_script(&mut page, &text, &clock, &format!("click {button}; wait 20")).expect("the steps");
    assert_eq!(log_lines(&mut page), ["result: 6057 below 60000"]);
    assert!(page.dump_layout().contains("There are 6057 prime numbers below 60000."));
}

#[test]
fn offscreen_page_shows_the_frames_of_a_worker_and_a_bitmap() {
    use gloria_ref::{log_lines, run_script, settle, ManualClock};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("offscreen.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 320.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    run_script(&mut page, &text, &clock, "wait 20; wait 20; wait 20; wait 20").expect("the steps");
    assert_eq!(log_lines(&mut page), ["bitmap: 120 by 80 after 3 frames"]);
    assert!(page.dump_layout().contains("The worker drew 3 frames and sent a bitmap of 120 by 80 pixels."));
    let picture = render_page(&page, &text);
    let mut corner = |id: &str| {
        let r = page.eval(&format!("(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return Math.round(r.x + 1) + ',' + Math.round(r.y + 1); }})()")).expect("the script runs");
        let (x, y) = r.split_once(',').expect("two numbers");
        (x.parse::<u32>().expect("x"), y.parse::<u32>().expect("y"))
    };
    let mut at = |id: &str, dx: u32, dy: u32| {
        let (x, y) = corner(id);
        pixel(&picture, x + dx, y + dy)
    };
    let (blue, orange, green, white) = ((0x15, 0x65, 0xc0), (0xef, 0x6c, 0x00), (0x2e, 0x7d, 0x32), (0xff, 0xff, 0xff));
    // The canvas of the worker shows the third frame: three bars.
    assert_eq!([at("worker", 5, 5), at("worker", 20, 40), at("worker", 60, 40), at("worker", 100, 40), at("worker", 35, 40)], [blue, orange, orange, orange, blue]);
    // The canvas of the page has the picture of its OffscreenCanvas.
    assert_eq!([at("local", 5, 5), at("local", 60, 40)], [green, white]);
    // The bitmap is the left half of the frame at two times its width: one bar and the start of the second bar.
    assert_eq!([at("bitmap", 5, 5), at("bitmap", 40, 40), at("bitmap", 70, 40), at("bitmap", 110, 40)], [blue, orange, blue, orange]);
}

#[test]
fn filters_page() {
    let (_, p) = render("filters.html");
    let near = |a: (u8, u8, u8), b: (u8, u8, u8)| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2 && a.2.abs_diff(b.2) <= 2;
    let check = |x: u32, y: u32, want: (u8, u8, u8), what: &str| assert!(near(pixel(&p, x, y), want), "{what}: {:?}", pixel(&p, x, y));
    // `grayscale(1)` of red is the luminance of red, 0.2126.
    check(60, 60, (54, 54, 54), "grayscale");
    // The blur spreads the black box outside of its edges, and the center stays dark.
    let (edge, center) = (pixel(&p, 155, 60).0, pixel(&p, 180, 60).0);
    assert!(edge > 40 && edge < 230 && center < 40, "blur: {edge} {center}");
    check(130, 60, (255, 255, 255), "the end of the blur");
    // Cyan multiplied with yellow is green; cyan multiplied with white is cyan.
    check(320, 70, (0, 255, 0), "multiply");
    check(370, 120, (0, 255, 255), "multiply with white");
    // The drop shadow is below and right of the box.
    check(455, 75, (0, 255, 0), "drop-shadow");
    check(420, 40, (0, 0, 255), "the box of the drop shadow");
    // The backdrop filter inverts the red below the box, inside its rounded corners.
    check(90, 190, (0, 255, 255), "backdrop-filter");
    check(61, 171, (255, 0, 0), "a corner of the backdrop");
    check(40, 190, (255, 0, 0), "outside of the backdrop");
    // `isolation: isolate`: the child blends with its parent only, not with the red box below the group.
    check(320, 190, (0, 255, 0), "the child blends with the parent");
    check(350, 230, (0, 255, 255), "the child does not blend with the page");
    check(390, 230, (255, 0, 0), "the red box");
    // The functions apply in their order: red, inverted, is cyan, whose luminance is 0.7874.
    check(430, 180, (201, 201, 201), "invert then grayscale");
    // At two device pixels for each CSS pixel, the lengths of the filters scale.
    let (_, p2) = render_at("filters.html", 2.0);
    assert!(near(pixel(&p2, 120, 120), (54, 54, 54)), "grayscale at 2x");
    assert!(near(pixel(&p2, 910, 150), (0, 255, 0)), "drop-shadow at 2x: {:?}", pixel(&p2, 910, 150));
    let edge = pixel(&p2, 310, 120).0;
    assert!(edge > 40 && edge < 230, "blur at 2x: {edge}");
}

#[test]
fn editable_page_selects_and_edits() {
    use gloria_ref::{run_script, settle, ManualClock};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages").join("editable.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    page.navigate(&format!("file://{}", path.to_str().expect("a path in UTF-8")));
    settle(&mut page);
    // The places come from the layout: the fonts are the fonts of the machine.
    let mut rect = |page: &mut Page, id: &str| -> (f32, f32, f32, f32) {
        let r = page.eval(&format!("(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join(); }})()")).expect("a rectangle");
        let v: Vec<f32> = r.split(',').map(|n| n.parse().expect("a number")).collect();
        (v[0], v[1], v[2], v[3])
    };
    let count = |pixmap: &tiny_skia::Pixmap, color: (u8, u8, u8)| (0..pixmap.height()).flat_map(|y| (0..pixmap.width()).map(move |x| (x, y))).filter(|(x, y)| pixel(pixmap, *x, *y) == color).count();
    let mark = (0xff, 0xd5, 0x4a);
    assert_eq!(count(&render_page(&page, &text), mark), 0);
    // A drag in the first line of the paragraph selects text, and the highlight has the color of `::selection`.
    let (x, y, w, _) = rect(&mut page, "read");
    run_script(&mut page, &text, &clock, &format!("drag {},{} {},{}", x + 4.0, y + 12.0, x + w - 40.0, y + 12.0)).expect("the steps");
    let selected = page.selected_text();
    assert!(selected.starts_with("Drag across") || selected.starts_with("rag across"), "{selected}");
    assert!(count(&render_page(&page, &text), mark) > 500);
    assert_eq!(page.title(), format!("Selected: {}", selected.encode_utf16().count()));
    // A drag in the paragraph with `user-select: none` selects nothing.
    let (x, y, w, _) = rect(&mut page, "read");
    run_script(&mut page, &text, &clock, &format!("click {},{}", x + 4.0, y + 12.0)).expect("the steps");
    let fixed = page.eval("(() => { const r = document.querySelector('.fixed').getBoundingClientRect(); return [r.x, r.y].join(); })()").expect("a place");
    let (fx, fy) = fixed.split_once(',').map(|(a, b)| (a.parse::<f32>().expect("x"), b.parse::<f32>().expect("y"))).expect("two numbers");
    run_script(&mut page, &text, &clock, &format!("drag {},{} {},{}", fx + 4.0, fy + 12.0, fx + w - 40.0, fy + 12.0)).expect("the steps");
    assert_eq!(page.selected_text(), "");
    // The user edits the editing host: text, a format, a paragraph, and undo.
    let (x, y, _, _) = rect(&mut page, "editor");
    run_script(&mut page, &text, &clock, &format!("click {},{}; key Ctrl+Home; type New; key Ctrl+b; type bold", x + 20.0, y + 20.0)).expect("the steps");
    let state = page.text_input_state().expect("the editing host has the focus");
    assert!(state.value.starts_with("NewboldType here."), "{}", state.value);
    let html = page.eval("document.getElementById('editor').firstChild.innerHTML").expect("the content");
    assert!(html.starts_with("New<b>bold</b>Type here. "), "{html}");
    run_script(&mut page, &text, &clock, "key Enter; key Ctrl+z; key Ctrl+z").expect("the steps");
    let html = page.eval("document.getElementById('editor').firstChild.innerHTML").expect("the content");
    assert!(html.starts_with("NewType here. "), "{html}");
    let log = page.eval("document.getElementById('log').textContent").expect("the log");
    assert!(log.contains("beforeinput historyUndo") && log.contains("input insertParagraph"), "{log}");
    // The caret of the editing host shows, and it does not show after half of its period.
    let shown = render_page(&page, &text);
    run_script(&mut page, &text, &clock, "wait 530").expect("the steps");
    assert_ne!(shown.data(), render_page(&page, &text).data());
    // A button of the tools runs a command for the block of the caret. The press keeps the focus in the host.
    let (x, y, _, _) = rect(&mut page, "tools");
    let list = page.eval("(() => { const r = document.querySelector('[data-command=insertUnorderedList]').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2].join(); })()").expect("a place");
    assert!(x >= 0.0 && y >= 0.0);
    run_script(&mut page, &text, &clock, &format!("click {list}")).expect("the steps");
    let html = page.eval("document.getElementById('editor').innerHTML").expect("the content");
    assert!(html.starts_with("<ul><li>NewType here. "), "{html}");
    let log = page.eval("document.getElementById('log').textContent").expect("the log");
    assert!(log.ends_with("input insertUnorderedList"), "{log}");
}

#[test]
fn linebreak_page() {
    let (mut page, _) = render("linebreak.html");
    assert_eq!(page.title(), "Line breaking");
    // The sizes of the boxes with a selector, as "width,height" for each.
    let mut sizes = |selector: &str| -> Vec<(f32, f32)> {
        let script = format!("[...document.querySelectorAll('{selector}')].map(e => {{ const r = e.getBoundingClientRect(); return r.width + ',' + r.height; }}).join(';')");
        let text = page.eval(&script).expect("the sizes");
        text.split(';').map(|p| p.split_once(',').map(|(w, h)| (w.parse().expect("a width"), h.parse().expect("a height"))).expect("two numbers")).collect()
    };
    // The min-content width: `overflow-wrap: anywhere` breaks the word, `break-word` does not, and the
    // ideographs break but the full stop stays with the ideograph before it.
    let min = sizes(".min");
    assert!(min[1].0 < min[0].0, "{min:?}");
    assert!(min[2].1 > min[0].1, "{min:?}");
    // The word with soft hyphens has more lines than the same word with `hyphens: none`, and the words with
    // `wbr` and with U+200B have the same lines.
    let narrow = sizes("h2:nth-of-type(6) + .row > .narrow");
    assert!(narrow[0].1 > narrow[1].1, "{narrow:?}");
    assert!(narrow[2].1 > narrow[1].1 && narrow[2].1 == narrow[3].1, "{narrow:?}");
    // `nowrap` and `pre` have one and two lines; `pre-wrap` has more.
    let space = sizes("h2:nth-of-type(8) + .row > .narrow");
    assert!(space[0].1 < space[1].1 && space[1].1 < space[2].1, "{space:?}");
    // `strict` keeps each small kana with the kana before it, so its lines are not the lines of `loose`.
    let strict = sizes("h2:nth-of-type(3) + .row > .narrow");
    assert!(strict[0].1 != strict[2].1, "{strict:?}");
}

#[test]
fn widgets_page() {
    let (mut page, p) = render("widgets.html");
    let mut rects = |selector: &str| -> Vec<(u32, u32, u32, u32)> {
        let code = format!("[...document.querySelectorAll('{selector}')].map((e) => {{ const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join(' '); }}).join()");
        let text = page.eval(&code).expect("the rectangles");
        text.split(',').map(|r| r.split(' ').map(|n| n.parse().expect("a number")).collect::<Vec<u32>>()).map(|v| (v[0], v[1], v[2], v[3])).collect()
    };
    let near = |a: (u8, u8, u8), b: (u8, u8, u8)| a.0.abs_diff(b.0) <= 3 && a.1.abs_diff(b.1) <= 3 && a.2.abs_diff(b.2) <= 3;
    // The border image: the middle of the repeated stripes is full, and a box without an image keeps its border.
    let boxes = rects(".bi");
    let at = |(x, y, _, _): (u32, u32, u32, u32), dx: u32, dy: u32| pixel(&p, x + dx, y + dy);
    assert!(near(at(boxes[2], 4, 4), (0x9e, 0x9e, 0x9e)));
    // The corner, the middle of the top edge, and the filled middle of the image in three by three parts.
    assert!(near(at(boxes[5], 6, 6), (0xc6, 0x28, 0x28)));
    assert!(near(at(boxes[3], 44, 6), (0x15, 0x65, 0xc0)));
    assert_eq!(at(boxes[3], 44, 32), (255, 255, 255));
    assert!(near(at(boxes[5], 44, 32), (0x2e, 0x7d, 0x32)));
    // The posters: `contain` shows the background of the box at the side, and `cover` does not.
    let videos = rects("video");
    assert_eq!((videos[0].2, videos[0].3), (110, 60));
    assert!(near(at(videos[0], 4, 30), (0x26, 0x32, 0x38)) && near(at(videos[0], 35, 30), (0xff, 0xb3, 0x00)));
    assert!(near(at(videos[1], 4, 30), (0xff, 0xb3, 0x00)));
    assert!(near(at(videos[2], 55, 30), (0x26, 0x32, 0x38)));
}

/// `background-clip: text` with a black background gives the same picture as black text.
#[test]
fn a_text_clip_has_the_shape_of_the_text() {
    let draw = |html: &str, style: &str| {
        let text = SharedText::new(CosmicText::new());
        let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(ManualClock::new()), Box::new(TestEntropy::new()));
        let mut page = Page::new(hosts, Viewport { width: 300.0, height: 120.0, device_pixel_ratio: 1.0 });
        page.load_html(&format!("<!doctype html><meta charset=utf-8><body style='margin:10px;font:30px sans-serif'><div style='{style}'>{html}</div>"), "http://a.test/");
        page.pump();
        render_page(&page, &text)
    };
    for html in ["Glyphs &amp; 80%", "<b>letter</b> <i>a</i>", "<bdo dir=rtl>abc (de</bdo>", "\u{5E9}\u{5DC}\u{5D5}\u{5DD} x", "<u>pq gj</u>", "<span style='letter-spacing:4px;word-spacing:9px'>a b c</span>", "<p style='writing-mode:vertical-rl;margin:0;height:100px'>\u{7E26}\u{300C}a</p>"] {
        let text = draw(html, "color:#000");
        let clip = draw(html, "color:transparent;background:#000;-webkit-background-clip:text");
        let dark = |p: &tiny_skia::Pixmap| -> Vec<u8> { p.pixels().iter().map(|c| 255 - c.red()).collect() };
        let (a, b) = (dark(&text), dark(&clip));
        let ink: u32 = a.iter().map(|v| u32::from(*v)).sum();
        let differ: u32 = a.iter().zip(&b).map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
        // The two ways have different rasterizers, so the edges of the glyphs differ.
        assert!(ink > 20_000 && differ < ink / 4, "{html}: {differ} of {ink}");
    }
}

/// The page `pages/drag.html`: a drag of a card, a drop of text, and a drop of a file.
#[test]
fn the_steps_of_a_drag() {
    use gloria_ref::{run_script, settle, ManualClock};
    let clock = ManualClock::new();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 400.0, device_pixel_ratio: 1.0 });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/pages/drag.html");
    page.navigate(&format!("file://{path}"));
    settle(&mut page);
    run_script(&mut page, &text, &clock, &format!("drag 60,80 350,80; droptext 350,200 hello page; dropfile 350,80 {path}")).expect("the steps");
    assert_eq!(page.eval("[...document.querySelectorAll('#done .card')].map((e) => e.textContent).join()").unwrap(), "First card,drag.html");
    assert_eq!(page.eval("document.getElementById('note').value").unwrap(), "hello page");
    assert!(run_script(&mut page, &text, &clock, "droptext 5,5 x").is_err());
}

/// The step `files` gives a local file to the file control that asked for it.
#[test]
fn a_step_gives_a_file() {
    use gloria_ref::{run_script, settle, ManualClock};
    let clock = ManualClock::new();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html("<!doctype html><body style='margin:0'><input type=file id=i>", "http://a.test/");
    settle(&mut page);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/pages/popover.html");
    assert!(run_script(&mut page, &text, &clock, &format!("files {path}")).is_err(), "no control asked");
    run_script(&mut page, &text, &clock, &format!("click 20,10; files {path}")).expect("the steps");
    assert_eq!(page.eval("const f = document.getElementById('i').files[0]; f.name + ' ' + f.type + ' ' + (f.size > 100)").unwrap(), "popover.html text/html true");
    assert!(page.dump_layout().contains("popover.html"), "{}", page.dump_layout());
}
