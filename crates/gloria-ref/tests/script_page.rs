//! This test needs the German locale data: it runs only with the feature `all-locales`.
//! The page `pages/script.html`: a script builds the page, checks a field at each `input` event, and changes a
//! class at a click. The engine gets the locale data from the reference backend.

#![cfg(feature = "all-locales")]

use gloria::host::TestEntropy;
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{engine_setup, log_lines, run_script, settle, CosmicText, FileNetwork, ManualClock, SharedText};

#[test]
fn a_script_builds_the_page_and_reacts_to_the_user() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/pages/script.html");
    let clock = ManualClock::new();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 600.0, height: 560.0, device_pixel_ratio: 1.0 });
    page.set_engine_setup(engine_setup());
    page.navigate(&format!("file://{path}"));
    settle(&mut page);
    assert_eq!(page.title(), "A page that a script builds");
    let layout = page.dump_layout();
    assert!(layout.contains("1234567.891 in German: 1.234.567,891."), "{layout}");
    run_script(&mut page, &text, &clock, "click 100,122; type 12ab; key Backspace; key Backspace; type 3456; click 110,288").expect("the steps run");
    assert_eq!(log_lines(&mut page), ["ready: 3 cards", "input: 12ab not valid", "input: 12a not valid", "input: 12 not valid", "input: 123456 valid", "click: card on"]);
    let layout = page.dump_layout();
    assert!(layout.contains("The access code has the correct form."), "{layout}");
    assert!(layout.contains("The card is on. Clicks: 1."), "{layout}");
}
