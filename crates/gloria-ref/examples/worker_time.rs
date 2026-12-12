//! Measures the cost of a page and of a worker.
//!
//! `cargo run --release -p gloria-ref --example worker_time`
//!
//! The program prints the mean time to make a page (`Page::new` and an empty document), and the mean time from
//! `new Worker(url)` to the first message of the worker. It also prints the number of heap items of one engine,
//! the memory of a worker that lives, and the time of a long task of a worker with slices of some sizes.
//! The Text interface is `FixedText` and the clock does not move.

use gloria::host::{FixedText, ManualClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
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

fn main() {
    const ROUNDS: u32 = 40;
    // Two rounds before the measurement.
    drop(new_page());
    drop(new_page());
    let start = Instant::now();
    for _ in 0..ROUNDS {
        drop(new_page());
    }
    println!("page: {:.0} microseconds", start.elapsed().as_secs_f64() * 1e6 / ROUNDS as f64);

    let mut page = new_page();
    let script = "globalThis.n = 0; globalThis.keep = []; globalThis.start = () => { const w = new Worker('data:text/javascript,postMessage(1)'); w.onmessage = () => { n++; }; keep.push(w); }; typeof Worker";
    if page.eval(script).as_deref() != Ok("function") {
        println!("worker: not defined");
        return;
    }
    let mut total = 0.0;
    let mut rounds = 0;
    for round in 0..ROUNDS + 2 {
        let start = Instant::now();
        page.eval("start()").expect("the script runs");
        for _ in 0..16 {
            page.pump();
            if page.eval("n").as_deref() == Ok(&(round + 1).to_string()) {
                break;
            }
        }
        if round >= 2 {
            total += start.elapsed().as_secs_f64() * 1e6;
            rounds += 1;
        }
        // The page has a limit for its workers.
        page.eval("keep.pop().terminate()").expect("the script runs");
        page.pump();
    }
    assert_eq!(page.eval("n").as_deref(), Ok(&(ROUNDS + 2).to_string()[..]), "each worker sent its message");
    println!("worker: {:.0} microseconds from the constructor to the first message", total / rounds as f64);
    let stats = page.worker_stats();
    println!("worker engine: {} heap items at its start; page engine: {} heap items", stats.last_start_heap, stats.page_heap);

    // A long task of a worker in slices, and the same task in one call of `pump`.
    long_task("in one call", Some(0));
    long_task("default slice", None);
    long_task("slice of 250 000 steps", Some(250_000));
    long_task("slice of 8 000 000 steps", Some(8_000_000));

    // The memory of a worker: the growth of the resident set of the process for 32 workers that live.
    const LIVE: usize = 32;
    page.set_worker_limit(LIVE);
    let before = resident_kb();
    page.eval(&format!("for (let i = 0; i < {LIVE}; i++) start()")).expect("the script runs");
    for _ in 0..16 {
        page.pump();
    }
    assert_eq!(page.worker_stats().engines, LIVE);
    match (before, resident_kb()) {
        (Some(before), Some(after)) => println!("worker memory: {} KB of resident set for each of {LIVE} workers", after.saturating_sub(before) / LIVE as u64),
        _ => println!("worker memory: `ps` gave no number"),
    }
}

/// A proof of work in a worker: the smallest number for which a hash of the text has 20 zero bits at its start.
const WORK: &str = "function hash(s) { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
onmessage = (e) => { for (let n = 0; ; n++) { if ((hash(e.data + n) >>> 12) === 0) { postMessage(n); return; } } };";

/// Runs the long task of `WORK`. Prints the time of the task and of the calls of `pump`.
/// `slice`: the steps of one slice; `None` is the default, and 0 runs the task in one call.
fn long_task(name: &str, slice: Option<u64>) {
    let mut page = new_page();
    if let Some(slice) = slice {
        page.set_step_budget(0);
        page.set_worker_budget(slice, 0);
    }
    let script = format!("globalThis.answer = -1; const w = new Worker(URL.createObjectURL(new Blob([{WORK:?}]))); w.onmessage = (e) => {{ answer = e.data; }}; 0");
    page.eval(&script).expect("the script runs");
    for _ in 0..4 {
        page.pump();
    }
    page.eval("w.postMessage('gloria-4-'); 0").expect("the script runs");
    let start = Instant::now();
    let (mut pumps, mut longest) = (0u32, 0.0f64);
    loop {
        let one = Instant::now();
        page.pump();
        pumps += 1;
        longest = longest.max(one.elapsed().as_secs_f64());
        if page.eval("answer").as_deref() != Ok("-1") {
            break;
        }
        assert!(pumps < 1_000_000, "the worker gives an answer");
    }
    let total = start.elapsed().as_secs_f64();
    println!(
        "long task, {name}: answer {}, {:.0} ms, {pumps} calls of pump, mean {:.2} ms, longest {:.2} ms",
        page.eval("answer").unwrap_or_default(),
        total * 1e3,
        total * 1e3 / pumps as f64,
        longest * 1e3
    );
}

/// The resident set size of this process in KB, from `ps`.
fn resident_kb() -> Option<u64> {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}
