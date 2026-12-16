//! Measures the bytes and the time of a new document.
//!
//! `cargo run --release -p gloria-ref --example realm_size`
//!
//! The program prints the bytes of the heap of a page with an empty document by part, the bytes that each empty
//! frame adds, and the mean time to make a page, a frame, and a navigation of a frame.

use gloria::host::{FixedText, ManualClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_js::heap::HeapParts;
use gloria_ref::FileNetwork;
use std::time::Instant;

fn new_page() -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(FileNetwork::new()), Box::new(ManualClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 800.0, device_pixel_ratio: 1.0 });
    page.set_engine_setup(gloria_ref::engine_setup());
    page.load_html("<!doctype html><title>t</title><body></body>", "http://page.test/");
    page.pump();
    page
}

fn rows(p: &HeapParts) -> [(&'static str, usize); 14] {
    [
        ("Source text", p.source),
        ("Instructions", p.code),
        ("Cells of the inline caches", p.caches),
        ("Constants and lists", p.constants),
        ("Position tables", p.positions),
        ("Function records", p.functions),
        ("Function objects", p.function_objects),
        ("Other objects", p.other_objects),
        ("Dictionary shapes", p.dictionaries),
        ("Other shapes", p.shapes),
        ("Strings, symbols, boxes", p.strings_and_cells),
        ("Interned names", p.names),
        ("Free slots and other memory", p.rest),
        ("Total", p.total),
    ]
}

/// The median of `rounds` times of `work`, in milliseconds.
fn time(rounds: usize, mut work: impl FnMut()) -> f64 {
    work();
    let mut times: Vec<f64> = (0..rounds)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[rounds / 2]
}

fn main() {
    const FRAMES: usize = 10;
    let mut page = new_page();
    let one = page.heap_parts();
    let add = "document.body.appendChild(document.createElement('iframe')).contentDocument ? 1 : 0";
    for _ in 0..FRAMES {
        page.eval(add).expect("the script runs");
        page.pump();
    }
    let all = page.heap_parts();
    println!("| Part | The page, KB | Each more frame, KB |");
    println!("|---|---:|---:|");
    for ((name, a), (_, b)) in rows(&one).into_iter().zip(rows(&all)) {
        println!("| {name} | {:.0} | {:.0} |", a as f64 / 1024.0, (b as f64 - a as f64) / 1024.0 / FRAMES as f64);
    }
    println!("functions: {} in the page, {} of them wait for the first call", one.function_count, one.waiting_count);
    println!("functions: {} with {FRAMES} frames, {} of them wait for the first call", all.function_count, all.waiting_count);
    println!("a page with an empty document: {:.1} ms", time(21, || drop(new_page())));
    println!("a frame: {:.1} ms", time(20, || drop(page.eval(add))));
}
