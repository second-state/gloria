//! The attack tests of an independent review of the SVG code: the text, the patterns, the filters, the DOM, and the
//! animations of SVG. The input is a file or a page that is not trusted.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::paint::{DisplayItem, Image};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const NS: &str = "xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'";

/// Runs `attack` on a thread of its own, and fails if it needs more than `seconds` in a release build. A debug build has
/// ten times more. With `GLORIA_GC_STRESS` there is no limit: the collector uses most of the time.
#[track_caller]
fn within(seconds: u64, attack: impl FnOnce() + Send + 'static) {
    let (done, wait) = mpsc::channel();
    let thread = std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
        let start = Instant::now();
        attack();
        let _ = done.send(start.elapsed());
    });
    let thread = thread.unwrap();
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return thread.join().unwrap();
    }
    let limit = Duration::from_secs(if cfg!(debug_assertions) { seconds * 10 } else { seconds });
    match wait.recv_timeout(limit) {
        Ok(time) => println!("{time:?}"),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("the attack needs more than {limit:?}"),
        Err(mpsc::RecvTimeoutError::Disconnected) => std::panic::resume_unwind(thread.join().unwrap_err()),
    }
}

/// A page with `body` and the file `/a.svg`.
fn load(body: &str, file: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/a.svg"), ScriptedResponse::new(200, "image/svg+xml", file.as_bytes()));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<style>svg, img, div {{ display: block }}</style>{body}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

/// Shows a file with this content in an image of 200 by 200 pixels.
fn file(content: &str) -> Harness {
    load("<img src=a.svg width=200 height=200>", &format!("<svg {NS} width='200' height='200'>{content}</svg>"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn images(h: &Harness) -> Vec<&Image> {
    let images = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None });
    images.collect()
}

/// The number of pixels of each image whose alpha is more than one half, in the row 5.
fn widths(h: &Harness) -> Vec<usize> {
    let row = |i: &Image| (0..i.width as usize).filter(|x| i.rgba.get((5 * i.width as usize + x) * 4 + 3).is_some_and(|a| *a > 127)).count();
    images(h).into_iter().map(row).collect()
}

/// Advances the clock in small steps. A drawing that waits for its turn comes in one of the paints.
fn wait(h: &mut Harness, ms: f64) {
    for _ in 0..(ms / 50.0) as u32 {
        h.clock.advance(50.0);
        h.settle();
    }
}

// The work of one drawing.

#[test]
fn a_dash_pattern_without_a_finite_sum_has_an_end() {
    within(10, || {
        file("<path d='M0 0H100' stroke='red' stroke-dasharray='3e38 3e38' stroke-dashoffset='-1'/>");
        let mut h = load("<canvas id=c></canvas>", "");
        eval(&mut h, "const x = document.getElementById('c').getContext('2d'); x.setLineDash([1.7e308, 1.7e308]); x.lineDashOffset = -1; x.moveTo(0, 0); x.lineTo(9, 9); x.stroke()");
    });
}

#[test]
fn an_element_with_many_attributes_has_an_end() {
    within(10, || {
        let a: String = (0..400_000).map(|i| format!(" a{i}='1'")).collect();
        file(&format!("<g{a}/>"));
    });
}

/// Each reference reads its target again, and a read costs what the target has.
#[test]
fn a_large_target_of_many_references_has_an_end() {
    let uses = |n: usize| "<use href='#p'/>".repeat(n);
    within(10, move || drop(file(&format!("<path id='p' d='M0 0{}'/>{}", "z".repeat(499_000), uses(90_000)))));
    within(10, move || drop(file(&format!("<path id='p' d='{}'/>{}", " ".repeat(8_000_000), uses(90_000)))));
    within(10, move || drop(file(&format!("<switch id='p'>{}</switch>{}", "<g systemLanguage='xx'/>".repeat(49_000), uses(50_000)))));
    within(10, || {
        let text = "<textPath href='#p'>a</textPath>".repeat(40_000);
        file(&format!("<path id='p' d='M0 0{}'/><text>{text}</text>", "l1 1".repeat(400_000)));
    });
}

#[test]
fn the_shapes_of_a_clip_path_count_their_masks() {
    within(10, || {
        let c = "<rect width='200' height='200'/>".repeat(90_000);
        load("<img src=a.svg width=2800 height=2800>", &format!("<svg {NS} width='200' height='200'><clipPath id='c'>{c}</clipPath><rect width='200' height='200' clip-path='url(#c)'/></svg>"));
    });
}

#[test]
fn the_selectors_of_a_file_count_their_work() {
    within(10, || {
        let s: String = (0..1024).map(|i| format!("{} {{fill:red}}", format!("g .a{} ", i % 7).repeat(40))).collect();
        let r = "<rect class='a1 b c d e f a2 a3 a4 a5 a6'/>".repeat(90_000);
        file(&format!("<style>{s}</style>{}{r}{}", "<g>".repeat(400), "</g>".repeat(400)));
    });
}

#[test]
fn a_usual_file_with_many_references_still_shows() {
    let uses: String = (0..1000).map(|i| format!("<use href='#p' x='{}' clip-path='url(#c)' fill='url(#g)'/>", i % 100)).collect();
    let h = file(&format!("<defs><path id='p' d='M0 0h100v10h-100z'/><clipPath id='c'><rect width='200' height='10'/></clipPath><linearGradient id='g'><stop/><stop offset='1'/></linearGradient></defs>{uses}"));
    assert_eq!(widths(&h), [199]);
}

// The work of one page update, and of many.

#[test]
fn the_drawings_of_one_page_share_a_limit_for_the_work() {
    within(15, || {
        let r = "<rect width='200' height='200' fill='red' fill-opacity='.1'/>".repeat(99_000);
        let i: String = (0..40).map(|i| format!("<img src=a.svg width={} height=1000>", 1000 + i)).collect();
        load(&i, &format!("<svg {NS} width='200' height='200'>{r}</svg>"));
    });
}

/// A document with many `svg` elements that name one large symbol: each one has a copy of the symbol. The copies
/// are in the memory of the layout.
#[test]
fn the_copies_of_a_symbol_count_in_the_memory_of_the_layout() {
    within(15, || {
        let r = "<rect width='1' height='1'/>".repeat(50_000);
        let one = "<svg width=10 height=10><use href='#s'/></svg>";
        let page = |n: usize| load(&format!("<svg width=0 height=0><symbol id=s>{r}</symbol></svg>{}", one.repeat(n)), "");
        let (none, some) = (page(0).page.layout_memory().0, page(2).page.layout_memory().0);
        assert!(some > none + 10_000_000, "{none} {some}");
        let h = page(500);
        assert!(h.page.layout_memory().1 <= 256 << 20, "{:?}", h.page.layout_memory());
    });
}

/// An animation that needs all the time gets new pictures from time to time, and the last picture is the right one.
#[test]
fn a_heavy_animation_waits_and_its_last_picture_is_current() {
    within(15, || {
        let r = "<rect width='20' height='200' fill-opacity='.1'/>".repeat(9_000);
        let mut h = load(&format!("<svg viewBox='0 0 200 200' width=1000 height=1000><g id=g>{r}</g></svg>"), "");
        for i in 0..200 {
            eval(&mut h, &format!("document.getElementById('g').setAttribute('transform', 'scale({})')", 1 + i % 5));
            h.clock.advance(1.0);
            h.page.pump();
        }
        wait(&mut h, 10_000.0);
        assert_eq!(widths(&h), [500]);
    });
}

#[test]
fn the_animations_of_a_file_count_their_work() {
    within(15, || {
        let d = "l1 1".repeat(400_000);
        let s = "<animate attributeName='d' to='M0 0' dur='9s'/>".repeat(4000);
        let mut h = file(&format!("<path id='p' d='M0 0{d}'>{s}</path>"));
        wait(&mut h, 100.0);
    });
}

/// The page wakes for the animation of each frame, not only for the one that it painted last.
#[test]
fn an_animation_in_a_frame_runs() {
    let mut h = load(
        "<svg width=10 height=10><rect width=10 height=10 /></svg><iframe width=200 height=50 srcdoc=\"<style>body{margin:0}</style><svg id=s width=100 height=10><rect width=10 height=10><animate attributeName=width from=0 to=100 dur=1s fill=freeze /></rect></svg>\"></iframe>",
        "",
    );
    wait(&mut h, 500.0);
    let half = *widths(&h).iter().max().unwrap();
    assert!((45..=60).contains(&half), "{half}");
    wait(&mut h, 1000.0);
    assert_eq!(*widths(&h).iter().max().unwrap(), 100);
}

// The work that a script starts.

#[test]
fn a_canvas_pays_for_the_drawing_of_a_file() {
    within(15, || {
        let r = "<rect width='200' height='200' fill-opacity='.1'/>".repeat(99_000);
        let mut h = load("<img id=i src=a.svg width=20 height=20><canvas id=c width=2000 height=2000></canvas>", &format!("<svg {NS} width='1000' height='1000'>{r}</svg>"));
        let code = "const i = document.getElementById('i'), x = document.getElementById('c').getContext('2d'); x.scale(2, 2); for (;;) x.drawImage(i, 0, 0)";
        assert_eq!(h.page.eval(code), Err("the task stopped".to_string()));
    });
}

#[test]
fn the_geometry_and_the_clock_of_a_large_drawing_cost_steps() {
    within(15, || {
        let s = "<rect width=9 height=9 />".repeat(20_000);
        for call in ["s.getBBox()", "s.getCurrentTime()", "s.setCurrentTime(1)", "document.elementFromPoint(5, 5)", "s.lastChild.getCTM()"] {
            let mut h = load(&format!("<svg id=s width=10 height=10>{s}</svg>"), "");
            assert_eq!(h.page.eval(&format!("const s = document.getElementById('s'); for (;;) {call}")), Err("the task stopped".to_string()), "{call}");
        }
    });
}

// Numbers that are large.

#[test]
fn the_noise_of_large_numbers_does_not_overflow() {
    for attributes in ["baseFrequency='3e38'", "baseFrequency='3e38' stitchTiles='stitch'", "baseFrequency='1e15' stitchTiles='stitch' x='-3e30' width='3e37'", "baseFrequency='1e-40' stitchTiles='stitch'", "seed='-3e38'"] {
        let f = format!("<filter id='f' primitiveUnits='userSpaceOnUse'><feTurbulence numOctaves='9' {attributes}/></filter><rect width='9' height='9' filter='url(#f)'/>");
        assert_eq!(images(&file(&f)).len(), 1, "{attributes}");
    }
}

/// A drawing has at most 512 levels. The elements after a deep one still show.
#[test]
fn an_element_after_a_deep_one_shows() {
    let h = load(&format!("<svg width=100 height=10>{}{}<rect width=100 height=10 /></svg>", "<g>".repeat(600), "</g>".repeat(600)), "");
    assert_eq!(widths(&h), [100]);
}
