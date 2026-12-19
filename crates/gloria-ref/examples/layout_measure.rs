//! Measures the time of a full layout and the time of an update after small changes that scripts and users make
//! often. The numbers are the input of `docs/plans/incremental-layout.md`.
//!
//! `cargo run --release -p gloria-ref --example layout_measure -- [--width N]... [--only CHANGE] [--seconds S] [--rounds N] [--loads N] (PAGE.html | --replay DIR | --portal)...`
//!
//! The default widths are 480 and 1280, and the height is 800. The Text interface is `CosmicText`. The clock does
//! not move in the measurement, so no timer and no animation runs. Each change has rounds: a round makes the
//! change (or takes it back), calls `Page::pump`, and reads the display list. The program prints the median time
//! of the rounds that make the change, and the counts of `gloria::work` for one such round:
//!
//! - `boxes`: the fragments that the layout made plus its questions for intrinsic widths (`work::boxes`).
//! - `styles`: the styles of elements that the cascade computed (`work::styles`).
//! - `min`: the nodes that an incremental layout must visit at least: the ancestors of the changed node, the
//!   siblings after each of them, and the nodes of the changed subtree. `-`: the change needs no layout.
//!
//! The changes:
//!
//! - `full`: the width of the viewport changes by one pixel. All styles, the box tree, the layout, and the display
//!   list are new. This is the time of a first layout without the load.
//! - `type`: a key press types one character into the first visible text field (the other rounds delete it).
//! - `color`: a class on the deepest visible block element sets `color`.
//! - `height`: a class on the same element sets `padding-bottom`, so its height changes.
//! - `append`: a script appends a copy of the last child to the element with the most children (a list).
//! - `remove`: a script removes the middle child of the same list (the next round puts it back).
//! - `hover`: the pointer moves between two points that are in different elements.
//! - `scroll`: a wheel event scrolls the viewport by 100 pixels.
//! - `clock`: a script changes the text of a small `span` in the deepest block element (a clock).
//!
//! `--only CHANGE` runs only one change for `--seconds S` (default 2), so that a profiler (`/usr/bin/sample`) sees
//! only its work. `--rounds N` runs exactly N rounds after the four first rounds: two runs with different N give the
//! instructions of one round (`/usr/bin/time -l`, "instructions retired"), a number that the load of the machine does
//! not change. For each page and width the program prints a line `split` too: the time of `layout::tree::build` and of
//! `layout::layout_document` for the current tree, called directly. These two do not have the images of the page
//! (`NoResources`), so an image without a size in its attributes has no size there.
//!
//! `--loads N` measures only the load: the program makes the page and loads it N times, with one Text interface for
//! all loads, and prints a line `load` with the median time of a load. With N = 0 it makes only the Text interface.
//! Thus the instructions of the process with N = 1, less the instructions with N = 0, are the instructions of a first
//! load, and the instructions with N = K + 1, less the instructions with N = 1, divided by K, are the instructions of
//! a load with the caches of the Text interface full.

use gloria::dom::DomTree;
use gloria::geom::{Point, Size};
use gloria::host::{Clock, ManualClock};
use gloria::layout::anchor::{AnchorInput, Sources, States};
use gloria::layout::{layout_document, tree, Canvas};
use gloria::page::{Hosts, InputEvent, Key, Modifiers, Page, Viewport};
use gloria_ref::{engine_setup, CosmicText, FileNetwork, ReplayClock, ReplayNetwork, SharedText, TestEntropy};
use std::path::Path;
use std::time::Instant;

const HEIGHT: f32 = 800.0;

/// The style rules of the changes `color` and `height`.
const RULES: &str = ".lm-color { color: #c00 !important } .lm-tall { padding-bottom: 13px !important }";

/// A login page of a network: the style and the form of `tests/portal.rs`, without the script.
const PORTAL: &str = "<!doctype html><html><head><meta charset=utf-8><meta name=viewport content='width=device-width'><title>Hotel Wi-Fi</title><style>
  body { font: 16px sans-serif; margin: 0; background: #e8eef7; color: #1f2937 }
  .card { max-width: 320px; margin: 36px auto; padding: 24px; background: #fff; border-radius: 12px; box-shadow: 0 2px 10px rgba(0,0,0,.2) }
  h1 { font-size: 22px; margin: 0 0 12px }
  label { display: block; margin: 14px 0 4px; font-size: 14px }
  input { width: 100%; box-sizing: border-box; padding: 8px; font-size: 16px; border: 1px solid #94a3b8; border-radius: 6px }
  button { margin-top: 18px; width: 100%; padding: 10px; font-size: 16px; background: #2563eb; color: #fff; border: 0; border-radius: 6px }
  #msg { color: #b91c1c; min-height: 20px; margin: 10px 0 0 }
</style></head><body><div class=card><h1>Hotel Wi-Fi</h1>
<p id=state>Sign in to use the network of Hotel Aurora.</p>
<form id=form>
  <label for=room>Room</label><input id=room name=room required>
  <label for=code>Access code</label><input id=code name=code type=password required>
  <button id=go>Connect</button>
  <p id=msg></p>
</form></div></body></html>";

/// Finds the elements of the changes and gives them names on `window`. Returns the counts of `min` as text.
const SETUP: &str = r#"(function () {
  var all = document.body ? document.body.getElementsByTagName('*') : [];
  var n = all.length, best = null, bestDepth = -1, bestDist = 1e9, list = null, listCount = 0;
  function depth(e) { var d = 0; for (var p = e; p && p !== document; p = p.parentNode) d++; return d; }
  function shown(e) { var r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }
  for (var i = 0; i < n; i++) {
    var e = all[i];
    if (e.closest('svg') || !shown(e)) continue;
    if (e.childElementCount > listCount) { listCount = e.childElementCount; list = e; }
    var cs = getComputedStyle(e);
    if (cs.display === 'inline' || cs.display === 'contents' || cs.position === 'fixed' || cs.position === 'absolute') continue;
    // The element has text, and it is not a replaced element or a form control.
    if (/^(IMG|INPUT|TEXTAREA|SELECT|BUTTON|VIDEO|AUDIO|CANVAS|IFRAME|OBJECT|EMBED|PICTURE)$/.test(e.tagName) || !/\S/.test(e.textContent)) continue;
    var d = depth(e), dist = Math.abs(i - n / 2);
    if (d > bestDepth || (d === bestDepth && dist < bestDist)) { best = e; bestDepth = d; bestDist = dist; }
  }
  var input = null, fields = document.querySelectorAll('input, textarea');
  for (var j = 0; j < fields.length; j++) {
    var t = (fields[j].getAttribute('type') || 'text').toLowerCase();
    if (['text', 'search', 'email', 'password', 'tel', 'url'].indexOf(t) >= 0 && shown(fields[j])) { input = fields[j]; break; }
  }
  var s = document.createElement('style');
  s.textContent = RULES_TEXT;
  (document.head || document.documentElement).appendChild(s);
  window.__lmDeep = best;
  window.__lmList = list;
  window.__lmItem = list && list.lastElementChild ? list.lastElementChild.cloneNode(true) : null;
  window.__lmInput = input;
  if (best) {
    var c = document.createElement('span');
    c.textContent = '12:00:00';
    best.appendChild(c);
    window.__lmClock = c;
  }
  // The nodes that a change of the node `e` can move: its ancestors and the siblings after each of them.
  function chain(e) { var k = 0; for (var p = e; p && p !== document; p = p.parentNode) { k++; for (var q = p.nextSibling; q; q = q.nextSibling) k++; } return k; }
  function subtree(e) { var k = 1; for (var q = e.firstChild; q; q = q.nextSibling) k += subtree(q); return k; }
  return [n, best ? chain(best) : 0, best ? chain(best) + subtree(best) : 0, list ? chain(list) + subtree(list.lastElementChild || list) : 0,
    input ? chain(input) + 1 : 0, best ? chain(__lmClock) + 1 : 0, best ? best.tagName + '@' + bestDepth : '-', listCount, input ? 1 : 0].join(' ');
})()"#;

struct Facts {
    elements: usize,
    min_height: usize,
    min_append: usize,
    min_type: usize,
    min_clock: usize,
    deep: String,
    list_children: usize,
    has_input: bool,
}

fn parse_facts(text: &str) -> Facts {
    let parts: Vec<&str> = text.split(' ').collect();
    let num = |i: usize| parts.get(i).and_then(|p| p.parse().ok()).unwrap_or(0);
    Facts {
        elements: num(0),
        min_height: num(2),
        min_append: num(3),
        min_type: num(4),
        min_clock: num(5),
        deep: parts.get(6).unwrap_or(&"-").to_string(),
        list_children: num(7),
        has_input: num(8) == 1,
    }
}

/// One measured change: the median time in microseconds and the counts of one round that makes the change.
struct Measure {
    median: f64,
    min: f64,
    rounds: usize,
    boxes: u64,
    styles: u64,
}

/// What the command line selects.
struct Config {
    /// Only this change runs (`--only NAME`), for a profiler.
    only: Option<String>,
    /// The time of the rounds of one change (`--seconds S`, default 2).
    seconds: f64,
    /// The exact number of rounds of each change (`--rounds N`), so that two builds do the same work. A count of the
    /// instructions of the process (`/usr/bin/time -l`) then does not depend on the load of the machine.
    rounds: Option<u32>,
    /// Only the load runs, this number of times (`--loads N`).
    loads: Option<u32>,
}

impl Config {
    fn wants(&self, change: &str) -> bool {
        self.only.as_deref().is_none_or(|o| o == change)
    }
}

/// Runs the rounds of a change. Round `i` with an even `i` makes the change, and the next round takes it back.
/// Only the even rounds count. The rounds stop after `seconds`, but at least 12 rounds run. Without `--only`, at
/// most 400 rounds run.
fn measure(page: &mut Page, config: &Config, mut round: impl FnMut(&mut Page, u32)) -> Measure {
    let mut step = |page: &mut Page, i: u32| {
        let boxes = gloria::work::boxes();
        let styles = gloria::work::styles();
        let start = Instant::now();
        round(page, i);
        page.pump();
        page.display_list();
        (start.elapsed().as_secs_f64() * 1e6, gloria::work::boxes() - boxes, gloria::work::styles() - styles)
    };
    // Four rounds before the measurement: the page reaches the state that the rounds repeat.
    for i in 0..4 {
        step(page, i);
    }
    let mut times = Vec::new();
    let mut counts = (0, 0);
    let start = Instant::now();
    let mut i = 0;
    let max = if config.only.is_some() { u32::MAX } else { 400 };
    let more = |i: u32| match config.rounds {
        Some(n) => i < n,
        None => i < max && (i < 12 || start.elapsed().as_secs_f64() < config.seconds),
    };
    while more(i) {
        let (t, b, s) = step(page, i);
        if i % 2 == 0 {
            times.push(t);
            counts = (b, s);
        }
        i += 1;
    }
    times.sort_by(f64::total_cmp);
    if times.is_empty() {
        times.push(0.0);
    }
    Measure { median: times[times.len() / 2], min: times[0], rounds: times.len(), boxes: counts.0, styles: counts.1 }
}

fn eval(page: &mut Page, script: &str) -> String {
    page.eval(script).unwrap_or_else(|e| format!("error: {e}"))
}

/// Two points of the viewport that are in different elements.
fn two_points(page: &Page, width: f32) -> Option<((f32, f32), (f32, f32))> {
    let mut points = Vec::new();
    for y in (40..HEIGHT as u32).step_by(60) {
        for x in (40..width as u32).step_by(80) {
            points.push((x as f32, y as f32));
        }
    }
    let first = points[0];
    let hit = |p: (f32, f32)| page.hit_test(p.0, p.1);
    points.iter().rev().copied().find(|p| hit(*p) != hit(first)).map(|second| (first, second))
}

fn key(page: &mut Page, key: Key) {
    page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers: Modifiers::default() });
    if let Key::Character(c) = key {
        page.handle_event(InputEvent::Text(c.to_string()));
    }
    page.handle_event(InputEvent::KeyUp { key, modifiers: Modifiers::default() });
}

/// The time of `tree::build` and of `layout_document` for the current tree, called directly, in microseconds, and the
/// `work::boxes` count of the layout.
fn split(page: &Page, text: &SharedText, width: f32) -> (f64, f64, u64) {
    let dom = page.dom();
    let states = States::new();
    let scroll_of = |_| Point::new(0.0, 0.0);
    let mut builds = Vec::new();
    let mut layouts = Vec::new();
    let mut boxes = 0;
    for _ in 0..7 {
        let start = Instant::now();
        let Some(root) = tree::build(dom, &tree::NoResources) else { return (0.0, 0.0, 0) };
        builds.push(start.elapsed().as_secs_f64() * 1e6);
        let anchors = AnchorInput { scroll: Point::new(0.0, 0.0), scroll_of: &scroll_of, states: &states, sources: Sources::new(Vec::new()) };
        let canvas = Canvas { viewport: Size::new(width, HEIGHT), direction: gloria::direction::principal(dom), quirks: dom.quirks_mode() };
        let mut host = text.clone();
        let before = gloria::work::boxes();
        let start = Instant::now();
        let fragment = layout_document(&root, &[], &mut host, canvas, &anchors, &|_, _, _| None);
        layouts.push(start.elapsed().as_secs_f64() * 1e6);
        boxes = gloria::work::boxes() - before;
        drop((fragment, root));
    }
    builds.sort_by(f64::total_cmp);
    layouts.sort_by(f64::total_cmp);
    (builds[3], layouts[3], boxes)
}

enum Source {
    File(String),
    Replay(String),
    Portal,
}

impl Source {
    fn name(&self) -> String {
        match self {
            Source::File(p) | Source::Replay(p) => Path::new(p).file_name().map_or(p.clone(), |n| n.to_string_lossy().to_string()),
            Source::Portal => "portal".to_string(),
        }
    }
}

/// Makes a page and loads the source. Returns `None` if the source does not open.
fn open(source: &Source, width: f32, text: &SharedText) -> Option<Page> {
    let clock = ManualClock::new();
    let viewport = Viewport { width, height: HEIGHT, device_pixel_ratio: 1.0 };
    let mut setup = engine_setup();
    let (url, page) = match source {
        Source::Replay(dir) => {
            let network = ReplayNetwork::open(Path::new(dir)).map_err(|e| eprintln!("{dir}: {e}")).ok()?;
            let url = network.page_url().to_string();
            let time = network.time();
            let hosts = Hosts::new(Box::new(text.clone()), Box::new(network), Box::new(clock.clone()), Box::new(TestEntropy::new()));
            let mut page = Page::new(hosts, viewport);
            let engine_clock = clock.clone();
            page.set_engine_setup(Box::new(move |engine| {
                setup(engine);
                engine.set_clock(Box::new(ReplayClock::new(time, engine_clock.clone())));
            }));
            (url, page)
        }
        Source::File(path) => {
            let full = std::fs::canonicalize(path).map_err(|e| eprintln!("{path}: {e}")).ok()?;
            let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(clock.clone()), Box::new(TestEntropy::new()));
            let mut page = Page::new(hosts, viewport);
            page.set_engine_setup(setup);
            (format!("file://{}", full.to_string_lossy()), page)
        }
        Source::Portal => {
            let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(clock.clone()), Box::new(TestEntropy::new()));
            let mut page = Page::new(hosts, viewport);
            page.set_engine_setup(setup);
            page.load_html(PORTAL, "http://portal.test/login");
            (String::new(), page)
        }
    };
    let mut page = page;
    if !url.is_empty() {
        page.navigate(&url);
    }
    // The load: pumps until no request is open, then 3 seconds of the clock from timer to timer. The limits
    // keep a page that never rests in bounds.
    let start = Instant::now();
    let mut quiet = 0;
    for _ in 0..20_000 {
        if start.elapsed().as_secs() > 60 {
            break;
        }
        let pump = page.pump();
        if pump.loading || pump.needs_paint {
            quiet = 0;
            if clock.now() < 3000.0 {
                clock.advance(if pump.loading { 1.0 } else { 16.0 });
            }
            continue;
        }
        match pump.next_timer {
            Some(due) if due <= 3000.0 => clock.advance((due - clock.now()).max(1.0)),
            _ => {
                quiet += 1;
                if quiet == 2 {
                    break;
                }
            }
        }
    }
    Some(page)
}

fn row(config: &Config, name: &str, width: f32, change: &str, m: Option<Measure>, min: &str) {
    if !config.wants(change) {
        return;
    }
    match m {
        Some(m) => println!("{name:<22} {width:>5} {change:<8} {:>9.0} {:>9.0} {:>6} {:>7} {:>7} {min:>7}", m.median, m.min, m.rounds, m.boxes, m.styles),
        None => println!("{name:<22} {width:>5} {change:<8} {:>9} {:>9} {:>6} {:>7} {:>7} {min:>7}", "-", "-", "-", "-", "-"),
    }
}

/// Loads the page `loads` times with one Text interface, and prints the median time of a load and the counts of the
/// last load.
fn run_loads(source: &Source, width: f32, loads: u32) {
    let name = source.name();
    let text = SharedText::new(CosmicText::new());
    let mut times = Vec::new();
    let mut counts = (0, 0);
    for _ in 0..loads {
        let (boxes, styles) = (gloria::work::boxes(), gloria::work::styles());
        let start = Instant::now();
        let Some(page) = open(source, width, &text) else { return };
        page.display_list();
        times.push(start.elapsed().as_secs_f64() * 1e6);
        counts = (gloria::work::boxes() - boxes, gloria::work::styles() - styles);
    }
    times.sort_by(f64::total_cmp);
    let m = times.first().map(|&min| Measure { median: times[times.len() / 2], min, rounds: times.len(), boxes: counts.0, styles: counts.1 });
    row(&Config { only: None, seconds: 0.0, rounds: None, loads: None }, &name, width, "load", m, "all");
}

fn run(source: &Source, width: f32, config: &Config) {
    if let Some(loads) = config.loads {
        run_loads(source, width, loads);
        return;
    }
    let name = source.name();
    let text = SharedText::new(CosmicText::new());
    let load_start = Instant::now();
    let Some(mut page) = open(source, width, &text) else { return };
    let load = load_start.elapsed().as_secs_f64() * 1e3;
    // The setup adds a style sheet: the first pump after it makes all styles again.
    let facts = parse_facts(&eval(&mut page, &SETUP.replace("RULES_TEXT", &format!("{RULES:?}"))));
    page.pump();
    let (build, layout, layout_boxes) = split(&page, &text, width);
    println!(
        "{name:<22} {width:>5} split    load {load:.0} ms, {} elements, box tree {build:.0} us, layout {layout:.0} us ({layout_boxes} boxes), deep element {}, list of {}",
        facts.elements, facts.deep, facts.list_children
    );

    let full = config.wants("full").then(|| measure(&mut page, config, |page, i| page.set_viewport(Viewport { width: width + 1.0 - (i % 2) as f32, height: HEIGHT, device_pixel_ratio: 1.0 })));
    page.set_viewport(Viewport { width, height: HEIGHT, device_pixel_ratio: 1.0 });
    page.pump();
    row(config, &name, width, "full", full, "all");

    let typed = (facts.has_input && config.wants("type")).then(|| {
        eval(&mut page, "__lmInput.focus()");
        page.pump();
        let m = measure(&mut page, config, |page, i| key(page, if i % 2 == 0 { Key::Character('a') } else { Key::Backspace }));
        // A page can stop the key press or take the focus: the note says if the value got the character.
        let before = eval(&mut page, "__lmInput.value.length");
        key(&mut page, Key::Character('a'));
        page.pump();
        let after = eval(&mut page, "__lmInput.value.length");
        key(&mut page, Key::Backspace);
        page.pump();
        println!("{name:<22} {width:>5} note     the length of the value of the field: {before} before the key, {after} after it");
        m
    });
    row(config, &name, width, "type", typed, &facts.min_type.to_string());
    eval(&mut page, "document.activeElement && document.activeElement.blur && document.activeElement.blur()");
    page.pump();

    let has_deep = facts.min_height > 0;
    let color = (has_deep && config.wants("color")).then(|| measure(&mut page, config, |page, _| { eval(page, "__lmDeep.classList.toggle('lm-color')"); }));
    row(config, &name, width, "color", color, "-");
    let height = (has_deep && config.wants("height")).then(|| measure(&mut page, config, |page, _| { eval(page, "__lmDeep.classList.toggle('lm-tall')"); }));
    row(config, &name, width, "height", height, &facts.min_height.to_string());

    let append = (facts.list_children > 0 && config.wants("append")).then(|| {
        measure(&mut page, config, |page, i| {
            eval(page, if i % 2 == 0 { "window.__lmNew = __lmList.appendChild(__lmItem.cloneNode(true))" } else { "__lmNew.remove()" });
        })
    });
    row(config, &name, width, "append", append, &facts.min_append.to_string());
    let remove = (facts.list_children > 0 && config.wants("remove")).then(|| {
        measure(&mut page, config, |page, i| {
            eval(
                page,
                if i % 2 == 0 {
                    "window.__lmGone = __lmList.children[__lmList.children.length >> 1]; window.__lmAfter = __lmGone.nextSibling; __lmGone.remove()"
                } else {
                    "__lmList.insertBefore(__lmGone, __lmAfter)"
                },
            );
        })
    });
    row(config, &name, width, "remove", remove, &facts.min_append.to_string());

    let hover = two_points(&page, width).filter(|_| config.wants("hover")).map(|(a, b)| {
        measure(&mut page, config, |page, i| {
            let (x, y) = if i % 2 == 0 { b } else { a };
            page.handle_event(InputEvent::PointerMove { x, y });
        })
    });
    row(config, &name, width, "hover", hover, "?");
    page.handle_event(InputEvent::PointerLeave);
    page.pump();

    let can_scroll = page.content_size().height > HEIGHT + 100.0;
    let scroll = (can_scroll && config.wants("scroll")).then(|| {
        measure(&mut page, config, |page, i| {
            let dy = if i % 2 == 0 { 100.0 } else { -100.0 };
            page.handle_event(InputEvent::Wheel { x: width / 2.0, y: HEIGHT / 2.0, dx: 0.0, dy });
        })
    });
    row(config, &name, width, "scroll", scroll, "-");

    let clock = (has_deep && config.wants("clock")).then(|| {
        measure(&mut page, config, |page, i| {
            eval(page, &format!("__lmClock.textContent = '12:{:02}:{:02}'", (i / 60) % 60, i % 60));
        })
    });
    row(config, &name, width, "clock", clock, &facts.min_clock.to_string());
}

fn main() {
    let mut widths = Vec::new();
    let mut sources = Vec::new();
    let mut config = Config { only: None, seconds: 2.0, rounds: None, loads: None };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--width" => widths.push(args.next().and_then(|w| w.parse().ok()).expect("--width N")),
            "--replay" => sources.push(Source::Replay(args.next().expect("--replay DIR"))),
            "--portal" => sources.push(Source::Portal),
            "--only" => config.only = args.next(),
            "--seconds" => config.seconds = args.next().and_then(|s| s.parse().ok()).expect("--seconds S"),
            "--rounds" => config.rounds = Some(args.next().and_then(|s| s.parse().ok()).expect("--rounds N")),
            "--loads" => config.loads = Some(args.next().and_then(|s| s.parse().ok()).expect("--loads N")),
            _ => sources.push(Source::File(arg)),
        }
    }
    if widths.is_empty() {
        widths = vec![480.0, 1280.0];
    }
    println!("{:<22} {:>5} {:<8} {:>9} {:>9} {:>6} {:>7} {:>7} {:>7}", "page", "width", "change", "median us", "min us", "rounds", "boxes", "styles", "min");
    for source in &sources {
        for &width in &widths {
            run(source, width, &config);
        }
    }
}
