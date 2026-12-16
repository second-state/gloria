//! The steps with a finger of `run_script`: `pinch`, `doubletap`, `longpress`, and `rightclick`.

use gloria::host::TestEntropy;
use gloria::navigate::PageEvent;
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{render_page, run_script, settle, CosmicText, FileNetwork, ManualClock, SharedText};

#[test]
fn the_steps_with_a_finger() {
    let clock = ManualClock::new();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.set_touch_points(5);
    page.set_wide_fallback(true);
    let html = "<!doctype html><body style='margin:0'><div style='position:absolute;left:100px;top:100px;width:200px;height:100px;background:rgb(255,0,0)'><a href='http://portal.test/x'>link</a></div>";
    page.load_html(html, "http://portal.test/");
    settle(&mut page);
    let start = page.visual_viewport().scale;
    assert!((start - 400.0 / 980.0).abs() < 0.01);
    let mut steps = |page: &mut Page, steps: &str| run_script(page, &text, &clock, steps).expect("the steps run");

    steps(&mut page, "doubletap 100,70");
    let v = page.visual_viewport();
    assert_eq!(v.scale, 1.0);
    // The page draws the box at its place with the scale of the page.
    let picture = render_page(&page, &SharedText::new(CosmicText::new()));
    let color = |x: f32, y: f32| picture.pixel((x - v.offset.x) as u32, (y - v.offset.y) as u32).map(|p| (p.red(), p.green(), p.blue()));
    assert_eq!(color(200.0, 180.0), Some((255, 0, 0)));
    assert_eq!(color(310.0, 150.0), Some((255, 255, 255)));
    steps(&mut page, "doubletap 100,70");
    assert_eq!(page.visual_viewport().scale, start);
    steps(&mut page, "pinch 200,150 3");
    assert!(page.visual_viewport().scale > start * 1.5);
    steps(&mut page, "pinch 200,150 0.2");
    assert_eq!(page.visual_viewport().scale, start);

    page.take_events();
    let at = format!("{},{}", 105.0 * start, 108.0 * start);
    steps(&mut page, &format!("longpress {at}; rightclick {at}"));
    let links: Vec<_> = page.take_events().into_iter().filter_map(|e| if let PageEvent::ContextMenu(m) = e { m.link_url } else { None }).collect();
    assert_eq!(links, ["http://portal.test/x", "http://portal.test/x"]);
    assert!(run_script(&mut page, &text, &clock, "pinch 200,150 0").is_err());
}
