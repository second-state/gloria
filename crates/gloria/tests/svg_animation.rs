//! The animations of SVG (SMIL): `animate`, `set`, `animateTransform`, and `animateMotion` in an `svg` element and in an
//! SVG file. Most tests animate the width of a bar, and they read the number of pixels of the bar.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::{Clock, ScriptedResponse};
use gloria::page::Pump;
use gloria::paint::{DisplayItem, Image};
use std::time::{Duration, Instant};

fn load(body: &str, file: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/a.svg"), ScriptedResponse::new(200, "image/svg+xml", file.as_bytes()));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<style>svg, img, div {{ display: block }}</style>{body}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    // The elements of SVG with an id are not properties of the window.
    h.page.eval("var [s, r, a] = ['s', 'r', 'a'].map((id) => document.getElementById(id)); 0").unwrap();
    h
}

/// An `svg` element with a black bar of 10 by 10 pixels whose content is `inside`.
fn bar(inside: &str) -> String {
    format!("<svg id=s width=100 height=10><rect id=r width=10 height=10>{inside}</rect></svg>")
}

fn images(h: &Harness) -> Vec<&Image> {
    let images = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None });
    images.collect()
}

/// The number of pixels of each image whose alpha is more than one half, in the row 5.
fn widths(h: &Harness) -> Vec<usize> {
    let row = |i: &Image| (0..i.width as usize).filter(|x| i.rgba[(5 * i.width as usize + x) * 4 + 3] > 127).count();
    images(h).into_iter().map(row).collect()
}

fn width(h: &Harness) -> usize {
    widths(h)[0]
}

/// Moves the clock, and returns the last pump.
fn wait(h: &mut Harness, ms: f64) -> Pump {
    h.clock.advance(ms);
    h.settle()
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

#[test]
fn an_animation_runs_with_the_clock_of_the_page_and_stops() {
    let mut h = load(&bar("<animate attributeName=width from=0 to=100 dur=1s repeatCount=2 fill=freeze />"), "");
    assert_eq!(width(&h), 0);
    for (ms, expected) in [(250.0, 25), (500.0, 75), (500.0, 25), (500.0, 75)] {
        let pump = wait(&mut h, ms);
        assert_eq!(width(&h), expected);
        let next = pump.next_timer.expect("the next frame") - h.clock.now();
        assert!((15.9..17.0).contains(&next), "{next}");
    }
    // The last frame stays, and the page asks for no other one.
    let pump = wait(&mut h, 250.0);
    assert_eq!((width(&h), pump.next_timer), (100, None));
    assert!(!h.page.pump().needs_paint);
}

#[test]
fn a_page_sleeps_until_the_next_change() {
    let mut h = load(&bar("<set attributeName=width to=50 begin=2s dur=3s /><animate attributeName=height calcMode=discrete values='10;9' dur=100s begin=10s />"), "");
    let left = |h: &Harness, p: Pump| p.next_timer.map(|t| ((t - h.clock.now()) / 100.0).round() / 10.0);
    for (ms, expected, sleep) in [(0.0, 10, Some(2.0)), (2000.5, 50, Some(3.0)), (3000.0, 10, Some(5.0)), (5000.0, 10, Some(50.0)), (50000.0, 10, Some(50.0)), (50000.0, 10, None)] {
        let pump = wait(&mut h, ms);
        assert_eq!((width(&h), left(&h, pump)), (expected, sleep));
    }
    // An element without a running animation has no clock.
    let mut h = load(&bar(""), "");
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn animations_begin_at_the_times_of_other_ones() {
    // The two animations start each other, and the third one starts before the end of the second one.
    let inside = "<set id=a begin='0;b.end+0.5s' attributeName=width to=20 dur=1s /><set id=b begin=a.end attributeName=width to=40 dur=1s />\
        <set id=c begin='b.end - 0.25s' attributeName=width to=60 dur=.5s />";
    let mut h = load(&bar(inside), "");
    let mut seen = Vec::new();
    for _ in 0..24 {
        seen.push(width(&h));
        wait(&mut h, 125.0);
    }
    let one = [vec![20; 8], vec![40; 6], vec![60; 4], vec![10; 2]].concat();
    assert_eq!(seen, [one.clone(), one[..4].to_vec()].concat());
    // The page sleeps for an hour, and the circle is where it must be: 3600 s is 1440 rounds of 2.5 s.
    wait(&mut h, 3_600_000.0 - 3000.0 + 2500.0 + 1100.0);
    assert_eq!(width(&h), 40);
}

#[test]
fn a_file_moves_in_each_place_for_an_image() {
    let file = "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='10'><rect height='10'><animate attributeName='width' from='0' to='100' dur='1s' repeatCount='indefinite'/></rect></svg>";
    let mut h = load("<img src='/a.svg' alt=a><div style='width: 100px; height: 10px; background: url(/a.svg)'></div><div style='width: 100px; height: 10px; background: red; mask-image: url(/a.svg)'></div>", file);
    assert_eq!(widths(&h), [0, 0, 0]);
    let pump = wait(&mut h, 300.0);
    assert_eq!(widths(&h), [30, 30, 30]);
    assert!(pump.next_timer.is_some());
    // A long run keeps the pixels of a small number of images.
    let mut ids = std::collections::HashSet::new();
    for _ in 0..200 {
        wait(&mut h, 16.0);
        ids.extend(h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }));
    }
    let alive = ids.iter().filter(|id| h.page.image(**id).is_some()).count();
    assert!(alive <= 8, "{alive} images");
    eval(&mut h, "document.body.textContent = ''");
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn a_change_of_the_document_keeps_the_clock() {
    let mut h = load(&bar("<animate attributeName=width from=0 to=100 dur=1s repeatCount=indefinite />"), "");
    wait(&mut h, 400.0);
    eval(&mut h, "s.insertAdjacentHTML('afterbegin', '<g><animate attributeName=x dur=1s from=0 to=1 /></g>'); r.setAttribute('y', '0')");
    assert_eq!(width(&h), 40);
    // A new duration starts the animation again, from its begin.
    eval(&mut h, "r.firstChild.setAttribute('dur', '2s')");
    assert_eq!(width(&h), 20);
    // An animation that goes away leaves the value of the attribute.
    eval(&mut h, "r.firstChild.remove()");
    assert_eq!(width(&h), 10);
}

#[test]
fn a_script_operates_the_clock() {
    let mut h = load(&bar("<animate id=a attributeName=width from=0 to=100 dur=1s begin=indefinite fill=freeze />"), "");
    let mut run = |code: &str| {
        let out = eval(&mut h, code);
        (out, width(&h))
    };
    assert_eq!(run("s.pauseAnimations(); String(s.animationsPaused())").0.trim_matches('"'), "true");
    assert_eq!(run("a.beginElement(); s.setCurrentTime(0.25); s.getCurrentTime()"), ("0.25".into(), 25));
    assert_eq!(run("s.setCurrentTime(0.5); a.endElement(); s.setCurrentTime(0.9); s.getCurrentTime() > 0.89").1, 50);
    assert_eq!(run("a.beginElementAt(0.1); s.setCurrentTime(1.2); 0").1, 20);
    // The clock goes on from its place.
    assert_eq!(run("s.unpauseAnimations(); s.animationsPaused()"), ("false".into(), 20));
    wait(&mut h, 300.0);
    assert_eq!(width(&h), 50);
    assert_eq!(eval(&mut h, "a.targetElement === r && (a.setAttribute('href', '#s'), a.targetElement === s)"), "true");
    let code = "const free = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); free.setCurrentTime(4); [free.getCurrentTime(), free.animationsPaused()].join()";
    assert_eq!(eval(&mut h, code).trim_matches('"'), "0,false");
}

#[test]
fn the_hit_test_finds_a_shape_at_its_animated_place() {
    let mut h = load("<svg id=s width=100 height=10><rect id=r width=10 height=10><animateTransform attributeName=transform type=translate from=0 to=80 dur=1s /></rect></svg>", "");
    let at = "[5, 45].map((x) => document.elementFromPoint(x, 5).id).join()";
    assert_eq!(eval(&mut h, at).trim_matches('"'), "r,s");
    wait(&mut h, 500.0);
    assert_eq!(eval(&mut h, at).trim_matches('"'), "s,r");
}

#[test]
fn an_animation_starts_no_request_and_runs_no_script() {
    let inside = "<set attributeName=onclick to='document.title = 1' /><set attributeName=href to='/b.png' />";
    let mut h = load(&format!("{}<svg width=10 height=10><image id=i width=10 height=10><set attributeName=href to='/b.png' /></image></svg>", bar(inside)), "");
    wait(&mut h, 100.0);
    h.click(5.0, 5.0);
    assert_eq!(eval(&mut h, "document.title").trim_matches('"'), "");
    let urls: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls, [format!("{ORIGIN}/page")]);
}

/// Loads the page and runs a few frames. The work of the timelines must have an end.
#[track_caller]
fn survives(body: &str) {
    let start = Instant::now();
    let mut h = load(body, "");
    for ms in [16.0, 1000.0, 3_600_000.0, 16.0, 16.0] {
        wait(&mut h, ms);
    }
    assert!(start.elapsed() < Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 8 }), "{:?}", start.elapsed());
}

#[test]
fn input_that_is_not_trusted_has_an_end() {
    // The two animations move each other back without an end.
    survives(&bar("<set id=a begin='5s;b.begin-1s' attributeName=x to=1 dur=1s /><set id=b begin='a.begin-1s' attributeName=x to=1 dur=1s />"));
    // Intervals that are very short.
    survives(&bar("<set id=a begin='0;b.end' attributeName=x to=1 dur=.0000000001s /><set id=b begin=a.end attributeName=x to=1 dur=.0000000001s />"));
    // Each animation starts each other one.
    let ids: Vec<String> = (0..200).map(|i| format!("a{i}.begin+0.001s")).collect();
    survives(&bar(&(0..200).map(|i| format!("<animate id=a{i} begin='0;{}' attributeName=x from=0 to=1 dur=1s />", ids.join(";"))).collect::<String>()));
    survives(&bar(&"<animate attributeName=x from=0 to=1 dur=1s repeatCount=indefinite />".repeat(20_000)));
    survives(&bar(&format!("<animate attributeName=x values='{}' dur=1s />", "1;".repeat(300_000))));
    survives(&bar(&format!("<animate attributeName=points from='{0}' to='{0}' dur=1s repeatCount=indefinite />", "1 ".repeat(300_000))));
    survives(&bar(&format!("<animateMotion path='M0 0{}' dur=1s repeatCount=indefinite />", "L1 1L0 0".repeat(100_000))));
    survives(&bar("<animate attributeName=x from=-3e38 to=3e38 by=3e38 accumulate=sum additive=sum dur=1ms repeatCount=indefinite /><animate attributeName=x begin=99999999999999999999999999h dur=1s from=0 to=1 />"));
    survives(&bar("<animate attributeName=width dur=nan repeatCount=nan repeatDur=-1 begin=';;.begin;+;a.end+;-' values=';;' keyTimes=';' /><animate attributeName=width dur=1s values='1;2' keyTimes='0;nan' /><animateMotion dur=1s path='' /><animateMotion dur=1s><mpath href='#none' /></animateMotion>"));
}

#[test]
fn the_end_of_an_interval_is_the_end_of_its_last_iteration() {
    // 2.2 - 1.2 is more than 1 in floating point.
    let mut h = load(&bar("<animate attributeName=width from=0 to=80 begin=1.2s dur=1s fill=freeze />"), "");
    wait(&mut h, 3000.0);
    assert_eq!(width(&h), 80);
}
