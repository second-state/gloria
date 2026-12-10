//! Measures the time of style, layout, and the display list for each page that the command line names.
//!
//! `cargo run --release -p gloria-ref --example layout_time -- crates/gloria-ref/pages/*.html`
//!
//! Each round changes the width of the viewport by one pixel. Thus the page computes all stages again.

use gloria::host::{StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, CosmicText, FileNetwork, SharedText};
use std::time::Instant;

const ROUNDS: u32 = 200;

fn main() {
    for path in std::env::args().skip(1) {
        let html = std::fs::read_to_string(&path).expect("the page");
        let text = SharedText::new(CosmicText::new());
        let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
        let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
        let start = Instant::now();
        load_page(&mut page, &html, &path);
        let load = start.elapsed();
        let mut best = f64::MAX;
        let start = Instant::now();
        for round in 0..ROUNDS {
            let one = Instant::now();
            page.set_viewport(Viewport { width: 481.0 - (round % 2) as f32, height: 800.0, device_pixel_ratio: 1.0 });
            page.pump();
            best = best.min(one.elapsed().as_secs_f64() * 1e6);
        }
        let mean = start.elapsed().as_secs_f64() * 1e6 / ROUNDS as f64;
        println!("{path}: load {:.2} ms, style+layout+paint mean {mean:.0} us, best {best:.0} us", load.as_secs_f64() * 1e3);
    }
}
