//! The attack tests of an independent review of the SVG code: the text, the patterns, the filters, the DOM, and the
//! animations of SVG. The input is a file or a page that is not trusted.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::paint::{DisplayItem, Image};
use gloria::work;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const NS: &str = "xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'";

/// Runs `attack` on a thread of its own, and fails if it needs more than `seconds` in a release build. A debug build has
/// 20 times more. With `GLORIA_GC_STRESS` there is no limit: the collector uses most of the time.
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
    let limit = Duration::from_secs(if cfg!(debug_assertions) { seconds * 20 } else { seconds });
    match wait.recv_timeout(limit) {
        Ok(time) => println!("{time:?}"),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("the attack needs more than {limit:?}"),
        Err(mpsc::RecvTimeoutError::Disconnected) => std::panic::resume_unwind(thread.join().unwrap_err()),
    }
}

/// Makes the step budget small with `GLORIA_GC_STRESS`: a loop to the end of the budget collects at each safepoint.
fn endless(h: &mut Harness) {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        h.page.set_step_budget(20_000);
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

/// Each case has many elements and a sheet that makes the work for each of them large.
#[test]
fn the_sheets_of_a_file_count_their_work() {
    let g = |n: usize| "<g/>".repeat(n);
    let deep = |n: usize, x: &str| format!("{}{x}{}", "<g>".repeat(n), "</g>".repeat(n));
    let cases: Vec<(&str, String)> = vec![
        ("many universal rules", format!("<style>{}</style>{}", "*{x:y;r:1}".repeat(100_000), g(90_000))),
        ("many declarations", format!("<style>g{{{}}}</style>{}", "fill:red;stroke:red;".repeat(50_000), g(90_000))),
        ("a long selector", format!("<style>:is({}g){{fill:red}}</style>{}", ":not(*),".repeat(120_000), g(90_000))),
        ("a long attribute", format!("<style>{}</style><g x='{}'/>{}", "[x*=zzzzzzzzzzy]{fill:red}".repeat(30_000), "z".repeat(8_000_000), "<g x='zzzzzzzz'/>".repeat(40_000))),
        ("many classes", format!("<style>{}</style><g class='{}'/>", (0..60_000).map(|i| format!(".a{i}.b{{fill:red}}")).collect::<String>(), (0..900_000).map(|i| format!("a{i} ")).collect::<String>())),
        (":nth-child of a list", format!("<style>{}</style>{}", (0..2000).map(|i| format!(":nth-child({i}n + 1 of :nth-last-child({i}n + 2 of g)){{fill:red}}")).collect::<String>(), g(90_000))),
        (":has()", format!("<style>{}</style>{}", (0..500).map(|i| format!("g:has(g ~ .a{i}){{fill:red}}")).collect::<String>(), deep(400, &g(80_000)))),
        ("sibling combinators", format!("<style>{}</style>{}", (0..500).map(|i| format!(".a{i} ~ g ~ g{{fill:red}}")).collect::<String>(), g(90_000))),
        ("nested rules", format!("<style>{}fill:red{}</style>{}", "g, g g{".repeat(500), "}".repeat(500), deep(400, &g(10_000)))),
        ("a large value of var()", format!("<style>g{{--a:{};{}}} g g{{--c:var(--b9)var(--b9)}}</style>{}", "x ".repeat(5000), (0..10).map(|i| format!("--b{i}:var(--{0})var(--{0})var(--{0});", if i == 0 { "a".into() } else { format!("b{}", i - 1) })).collect::<String>(), deep(400, &g(50_000)))),
        ("var() in each element", format!("<style>g{{--a:{};--b:var(--a)var(--a)}}</style>{}", "x ".repeat(400_000), "<g style='--c:var(--b)'/>".repeat(40_000))),
        ("many @media rules", format!("<style>{}</style>{}", "@media (width > 1px) and (height > 1px) { * { fill: red } }".repeat(15_000), g(50_000))),
        ("scopes", format!("<style>{}</style>{}", "@scope (g) to (a) { g g { fill: red } }".repeat(2000), deep(400, &g(50_000)))),
        ("many style elements", format!("{}{}", "<style>g{fill:red}</style>".repeat(45_000), g(45_000))),
        ("many style attributes", "<g style='fill:red;stroke:calc(1px + 2px)'/>".repeat(90_000)),
        ("an inherited list", format!("<style>g{{stroke-dasharray:{}calc(1px + 1em)}}</style>{}", "1 ".repeat(400_000), deep(400, &g(90_000)))),
        ("many keyframes", format!("<style>@keyframes k{{{}}}g{{animation:k 1s infinite}}</style>{}", (0..5000).map(|i| format!("{}%{{fill:red;stroke:blue;--a:{i}}}", i as f32 / 50.0)).collect::<String>(), g(50_000))),
        ("many animations", format!("<style>@keyframes k{{to{{fill:red}}}}g{{animation:{}}}</style>{}", ["k 1s infinite"; 500].join(","), g(50_000))),
        ("large lists in keyframes", format!("<style>@keyframes k{{to{{stroke-dasharray:{}calc(1em)}}}}g{{animation:k 1s infinite}}</style>{}", "1em ".repeat(2000), g(50_000))),
        ("layers", format!("<style>{}</style>{}", (0..30_000).map(|i| format!("@layer a{i}.b{{g{{fill:red}}}}")).collect::<String>(), g(50_000))),
    ];
    for (name, content) in cases {
        println!("{name}");
        within(10, move || drop(file(&content)));
    }
}

/// The document of the cascade has a price, so a file cannot make many of them.
#[test]
fn the_files_in_a_file_share_the_limit_for_their_styles() {
    within(10, || {
        let inner = "data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%229%22 height=%229%22%3E%3Cstyle%3Eg{fill:red}%3C/style%3E%3C/svg%3E";
        file(&(0..45_000).map(|i| format!("<image width='9' height='9' href='{inner}%3C!--{i}--%3E'/>")).collect::<String>());
    });
}

/// The outline of an element reads all elements in it.
#[test]
fn the_outlines_of_a_file_count_their_work() {
    let r = "<rect width='9' height='9' stroke='red'/>";
    for (css, content) in [
        ("g { outline: 1px solid red }", format!("{}{}{}", "<g>".repeat(250), r.repeat(50_000), "</g>".repeat(250))),
        ("* { outline: 9999px dotted red }", r.repeat(50_000)),
        ("tspan { outline: 1px dashed red }", format!("<text>{}{}{}</text>", "<tspan>".repeat(250), "<tspan x='1'>a</tspan>".repeat(20_000), "</tspan>".repeat(250))),
        ("g { outline: 1px solid red; clip-path: url(#c) }", format!("<clipPath id='c'>{}</clipPath>{}", r.repeat(10_000), format!("<g>{r}</g>").repeat(10_000))),
    ] {
        within(10, move || drop(file(&format!("<style>{css}</style>{content}"))));
    }
}

/// The Tab key looks for links in the copies of `use` elements.
#[test]
fn many_copies_do_not_stop_the_tab_key() {
    within(15, || {
        let uses = "<use href='#g'/>".repeat(20_000);
        let body = format!("<svg><defs><g id=g>{}</g><g id=h><use href='#h'/></g></defs>{uses}<use href='#h'/><use href='#none'/></svg>", "<rect/>".repeat(50_000));
        for body in [body.clone(), format!("<div><template shadowrootmode=open>{body}</template></div>"), format!("{body}<i id=g></i>")] {
            let mut h = load(&body, "");
            h.key("Tab");
            h.key("Tab");
        }
    });
}

/// A name of a box is a name of its own tree. Each tree has its own names, and each paint finds them.
#[test]
fn many_shadow_trees_with_masks_have_an_end() {
    within(15, || {
        let tree = "<style>b::before{content:'';display:block;width:3px;height:3px;filter:url(#f);mask:url(#m);clip-path:url(#c)}</style><svg width=0 height=0><filter id=f><feOffset/></filter><mask id=m><use href=#m /></mask><clipPath id=c><use href=#r /></clipPath><rect id=r width=3 height=3 /></svg><b></b>";
        let host = format!("<div><template shadowrootmode=open>{tree}</template></div>");
        let mut h = load(&format!("<div id=x></div>{}", host.repeat(2_000)), "");
        for i in 0..3 {
            h.page.eval(&format!("document.getElementById('x').style.background = 'rgb({i}, 0, 0)'")).unwrap();
            h.settle();
        }
    });
}

/// Each size of an image can need its own styles.
#[test]
fn the_looks_of_a_file_share_the_limits_of_the_page() {
    within(15, || {
        let css = "@media (min-width: 50px) { rect { fill: red } }".repeat(200);
        let text = format!("<svg {NS} width='20' height='20'><style>{css}</style>{}</svg>", "<rect width='20' height='20'/>".repeat(20_000));
        let images: String = (0..300).map(|i| format!("<img src=a.svg width={} height=20>", 20 + i)).collect();
        let mut h = load(&images, &text);
        wait(&mut h, 200.0);
        assert!(h.page.layout_memory().0 <= 256 << 20);
    });
}

/// Each frame of the CSS animations counts, also when no property of the drawing changes.
#[test]
fn the_css_animations_of_a_file_count_their_work() {
    let many = "<g><rect width='9' height='9'/></g>".repeat(10_000);
    let lists = format!("stroke-dasharray:{}calc(1em)", "1em 2em ".repeat(100));
    for css in [
        "@keyframes k { to { fill: red } } g { animation: k 1s infinite }".to_string(),
        "@keyframes k { to { font-size: 90px } } svg { animation: k 1s infinite } g { stroke-width: calc(1em + 1px) }".to_string(),
        "@keyframes k { to { --a: 1 } } svg { animation: k 10ms infinite } rect { x: var(--a) }".to_string(),
        "@keyframes k { to { left: 9px } } * { animation: k 1s infinite }".to_string(),
        format!("@keyframes k {{ from {{ {lists} }} to {{ {lists}; color: red }} }} g {{ animation: k 1s infinite }}"),
        "@starting-style { * { fill: red } } * { transition: all 100s }".to_string(),
    ] {
        println!("{css:.80}");
        let many = many.clone();
        within(20, move || {
            let images: String = (0..20).map(|i| format!("<img src=a.svg width={} height=20>", 20 + i)).collect();
            let mut h = load(&images, &format!("<svg {NS} width='20' height='20'><style>@media (width > 1px) {{ {css} }}</style>{many}</svg>"));
            for _ in 0..60 {
                wait(&mut h, 16.0);
            }
            assert!(h.page.layout_memory().0 <= 256 << 20);
        });
    }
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
    let r = "<rect width='20' height='200' fill-opacity='.1'/>".repeat(9_000);
    let mut h = load(&format!("<svg viewBox='0 0 200 200' width=1000 height=1000><g id=g>{r}</g></svg>"), "");
    let before = (work::items_done(), work::styles());
    for i in 0..200 {
        eval(&mut h, &format!("document.getElementById('g').setAttribute('transform', 'scale({})')", 1 + i % 5));
        h.clock.advance(1.0);
        h.page.pump();
    }
    wait(&mut h, 10_000.0);
    assert_eq!(widths(&h), [500]);
    // Each ms of the page gives 100,000 steps. The first drawings use the limit, and the last one can go above it.
    let (items, styles) = (work::items_done() - before.0, work::styles() - before.1);
    assert!(items < 10_200 * 100_000 + 2 * 400_000_000, "{items}");
    // The children do not inherit the transform.
    assert!(styles < 1000, "{styles}");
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
    let s = "<rect width=9 height=9 />".repeat(20_000);
    // The calls in the step budget of one task. The last two do not read the drawing again.
    for (call, most) in [("s.getBBox()", 500), ("s.getCurrentTime()", 100), ("s.setCurrentTime(1)", 100), ("document.elementFromPoint(5, 5)", 100_000), ("s.lastChild.getCTM()", 5_000_000)] {
        let mut h = load(&format!("<svg id=s width=10 height=10>{s}</svg>"), "");
        endless(&mut h);
        assert_eq!(h.page.eval(&format!("var calls = 0; const s = document.getElementById('s'); for (;; calls++) {call}")), Err("the task stopped".to_string()), "{call}");
        let calls: u32 = eval(&mut h, "return calls").parse().unwrap();
        assert!(calls < most, "{call}: {calls}");
    }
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

// Random input.

struct Random(u64);

impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.next(list.len())]
    }

    /// A usual number most of the time, so that most elements show.
    fn number(&mut self) -> &'static str {
        if self.next(5) > 0 {
            return self.of(&["1", "2.5", "10", "20", "50", "80", "0.5", "30%"]);
        }
        self.of(&["0", "-0", "1", "-1", "2.5", "10", "50", "100", "1e-9", "1e-38", "1e9", "-1e9", "3e38", "-3e38", "1e999", "0.5", "50%", "200%", "-5%", "1e30%", "2em", "1e30em", "3ex", "NaN", "auto", "", "255", "256", "4294967296", "0.0001"])
    }

    fn numbers(&mut self) -> String {
        let n = 1 + self.next(8);
        (0..n).map(|_| self.number()).collect::<Vec<_>>().join(self.of(&[" ", ",", ";"]))
    }

    fn path(&mut self) -> String {
        let n = 1 + self.next(8);
        format!("M{} {}", self.next(99), self.next(99)) + &(0..n).map(|_| format!("{}{}", self.of(&["M", "l", "L", "h", "V", "c", "S", "q", "T", "a", "A", "z", "Z"]), (0..self.next(8)).map(|_| format!("{} ", self.number())).collect::<String>())).collect::<String>()
    }

    fn transform(&mut self) -> String {
        let n = self.next(4);
        (0..n).map(|_| format!("{}({})", self.of(&["matrix", "translate", "scale", "rotate", "skewX", "skewY"]), self.numbers())).collect()
    }

    fn attribute(&mut self) -> String {
        let name = self.of(&[
            "x", "y", "transform", "fill", "stroke", "stroke-width", "opacity", "width", "height", "cx", "cy", "r", "rx", "ry", "x1", "x2", "y1", "y2", "fx", "fy", "fr", "dx", "dy", "rotate", "textLength", "startOffset", "viewBox", "d", "points", "transform", "patternTransform", "gradientTransform", "stroke-width",
            "stroke-dasharray", "stroke-dashoffset", "stroke-miterlimit", "stroke-linejoin", "stroke-linecap", "fill", "stroke", "opacity", "fill-opacity", "offset", "clip-path", "mask", "filter", "marker-mid", "marker-start", "markerWidth", "markerHeight",
            "refX", "refY", "orient", "href", "stdDeviation", "radius", "scale", "baseFrequency", "numOctaves", "seed", "stitchTiles", "order", "kernelMatrix", "divisor", "bias", "targetX", "targetY", "edgeMode", "surfaceScale", "specularExponent", "diffuseConstant", "azimuth", "elevation", "z", "limitingConeAngle",
            "tableValues", "type", "values", "in", "in2", "result", "operator", "k1", "k2", "k3", "k4", "mode", "patternUnits", "patternContentUnits", "gradientUnits", "maskUnits", "primitiveUnits", "filterUnits", "clipPathUnits", "spreadMethod", "font-size", "letter-spacing", "text-anchor", "writing-mode", "lengthAdjust",
            "begin", "dur", "end", "repeatCount", "from", "to", "by", "keyTimes", "keySplines", "keyPoints", "calcMode", "attributeName", "additive", "accumulate", "path", "display", "overflow", "preserveAspectRatio", "xlink:href", "vector-effect", "shape-rendering", "paint-order", "baseline-shift", "min", "max", "repeatDur", "fill", "style",
        ]);
        self.attribute_of(name)
    }

    fn attribute_of(&mut self, name: &str) -> String {
        let value = match name {
            "fill" | "stroke" if self.next(2) == 0 => "red".to_string(),
            "fill" | "stroke" | "clip-path" | "mask" | "filter" | "marker-mid" | "marker-start" => format!("url(#{})", self.next(12)),
            "href" | "xlink:href" => format!("#{}", self.next(12)),
            "d" | "path" => self.path(),
            "transform" | "patternTransform" | "gradientTransform" => self.transform(),
            "attributeName" => self.of(&["x", "width", "d", "points", "transform", "fill", "opacity", "viewBox", "stdDeviation", "href", "style", "stroke-dasharray", "r"]).to_string(),
            "type" => self.of(&["translate", "rotate", "scale", "matrix", "saturate", "hueRotate", "fractalNoise", "turbulence", "table", "discrete", "gamma", "linear"]).to_string(),
            "in" | "in2" | "result" => self.of(&["SourceGraphic", "SourceAlpha", "a", "b"]).to_string(),
            "operator" | "mode" => self.of(&["over", "in", "arithmetic", "dilate", "erode", "multiply", "color", "xor"]).to_string(),
            "stitchTiles" | "edgeMode" | "orient" | "spreadMethod" | "calcMode" | "additive" | "accumulate" | "lengthAdjust" | "stroke-linejoin" | "stroke-linecap" | "writing-mode" | "overflow" | "preserveAspectRatio" | "vector-effect" | "shape-rendering" => {
                self.of(&["stitch", "wrap", "none", "duplicate", "auto", "auto-start-reverse", "reflect", "repeat", "paced", "spline", "discrete", "sum", "spacingAndGlyphs", "round", "square", "miter", "vertical-rl", "visible", "crispEdges", "optimizeSpeed", "xMaxYMin slice", "non-scaling-stroke"]).to_string()
            }
            "patternUnits" | "patternContentUnits" | "gradientUnits" | "maskUnits" | "primitiveUnits" | "filterUnits" | "clipPathUnits" => self.of(&["userSpaceOnUse", "objectBoundingBox"]).to_string(),
            "begin" | "end" => format!("{}.{}{}", self.next(12), self.of(&["begin", "end", "click", "repeat(1)"]), self.of(&["", "+1s", "-1e30s", "+1e30s"])) + self.of(&["", ";0", ";1s", ";-3e38s"]),
            "style" => self.of(&["fill:calc(1px)", "stroke-width:calc(2px*3);stroke:red", "display:inline", "--a:1;opacity:var(--a)", "transform:translate(50%)", "all:unset", "font:inherit", "filter:blur(1e30px)", "fill:initial", "outline:2px dashed red", "outline:1e30px double;outline-offset:-1e30px"]).to_string(),
            "dur" | "min" | "max" | "repeatDur" => format!("{}{}", self.number(), self.of(&["s", "ms", "h", ""])),
            "repeatCount" => self.of(&["indefinite", "1e30", "0.1", "3", "-1"]).to_string(),
            "values" | "keyTimes" | "keySplines" | "keyPoints" | "from" | "to" | "by" | "points" | "viewBox" | "stroke-dasharray" | "tableValues" | "kernelMatrix" | "dx" | "dy" | "rotate" | "stdDeviation" | "radius" | "baseFrequency" | "order" => self.numbers(),
            _ => self.number().to_string(),
        };
        format!(" {name}='{value}'")
    }

    fn element(&mut self, depth: usize, out: &mut String) {
        let name = self.of(&[
            "g", "svg", "rect", "circle", "ellipse", "line", "path", "polyline", "polygon", "use", "switch", "text", "tspan", "textPath", "pattern", "linearGradient", "radialGradient", "stop", "clipPath", "mask", "marker", "symbol", "filter", "image", "a", "defs", "animate", "set", "animateMotion", "mpath", "animateTransform",
            "feGaussianBlur", "feTurbulence", "feMorphology", "feConvolveMatrix", "feDisplacementMap", "feImage", "feTile", "feOffset", "feDropShadow", "feDiffuseLighting", "feSpecularLighting", "feSpotLight", "fePointLight", "feDistantLight", "feColorMatrix", "feComponentTransfer", "feFuncR", "feComposite", "feBlend", "feMerge", "feMergeNode", "feFlood",
        ]);
        // A shape at each second place.
        let name = if self.next(2) == 0 { self.of(&["g", "rect", "circle", "path", "polygon", "text", "line"]) } else { name };
        *out += &format!("<{name} id='{}'", self.next(12));
        let mut names = vec!["id".to_string()];
        // What the element needs to show.
        let needs: &[&str] = match name {
            "rect" | "svg" | "image" | "use" | "pattern" | "mask" | "filter" => &["width", "height"],
            "circle" => &["r", "cx"],
            "ellipse" => &["rx", "ry"],
            "line" => &["x2", "y2", "stroke"],
            "path" => &["d", "stroke"],
            "polygon" | "polyline" => &["points"],
            "marker" => &["markerWidth", "markerHeight"],
            "animate" | "set" | "animateTransform" => &["attributeName", "to", "dur"],
            "animateMotion" => &["path", "dur"],
            "feGaussianBlur" | "feDropShadow" => &["stdDeviation"],
            "feMorphology" => &["radius"],
            "feConvolveMatrix" => &["order", "kernelMatrix"],
            "feTurbulence" => &["baseFrequency"],
            _ => &[],
        };
        for need in needs {
            let a = self.attribute_of(need);
            names.push(need.to_string());
            *out += &a;
        }
        for _ in 0..self.next(8) {
            let a = self.attribute();
            let key = a[1..a.find('=').unwrap()].to_string();
            if !names.contains(&key) {
                names.push(key);
                *out += &a;
            }
        }
        *out += ">";
        if matches!(name, "text" | "tspan" | "textPath" | "a") {
            *out += self.of(&["abc", " a  b ", "\u{5E9}\u{5DC}", "e\u{301}x", ""]);
        }
        if depth > 0 {
            for _ in 0..self.next(5) {
                self.element(depth - 1, out);
            }
        }
        *out += &format!("</{name}>");
    }
}

const SHEETS: &[&str] = &[
    "#1, #2 > * { fill: calc(1px); stroke-width: calc(1px + 10%) }",
    ":root { --a: 10px; --b: var(--c, red); --c: var(--b) } * { stroke-width: var(--a); fill: var(--b) }",
    "@media (min-width: 60px) { * { stroke: blue; stroke-dasharray: calc(1vw * 3) 2% 1e30vw } }",
    "@media (prefers-color-scheme: dark) { svg { background: rgb(0 0 0 / 50%); color-scheme: dark } }",
    "g:has(rect) ~ :not(path):nth-child(2n + 1 of .x, g) { opacity: calc(0.5 * 1); transform: rotate(calc(1turn / 7)) scale(1e30) }",
    "@layer a { * { fill: light-dark(red, blue) } } @layer b { g { & > * { stroke: color-mix(in oklab, currentColor, red) } } }",
    "* { transform-box: fill-box; transform-origin: 50% 1e30px; translate: 10% 1px; scale: -1; mix-blend-mode: screen }",
    ":root { transform: scale(0); display: none; width: 1px } svg svg { transform: none; overflow: visible }",
    "@scope (g) to (rect) { :scope > * { visibility: hidden } } text { text-transform: uppercase; font: 1e30px/2 serif }",
    "* { outline: 3px solid red; outline-offset: -2px } text * { outline: 1e-30px dotted blue }",
    "@keyframes a { 10% { fill: lime; transform: rotate(1turn) } 50% { --p: 1e30px; stroke-dasharray: 1 2 3; opacity: 0 } } * { animation: a 70ms infinite alternate }",
    "@keyframes b { from { color: red; font-size: 1px } to { transform: scale(1e30); display: none; visibility: hidden; d: none } } g, svg { animation: b 1s -300ms 2 both, a 1ms 3 }",
    "@starting-style { * { fill: lime; opacity: 0 } } rect { transition: all 100ms }",
    "@property --p { syntax: '<length>'; inherits: true; initial-value: 4px } * { --p: 1em; stroke-dashoffset: var(--p) } * { font-size: 200% }",
];

/// Random drawings do not stop the process: as a file, as an element, with their animations, and with the geometry that a
/// script asks for.
#[test]
fn random_drawings_do_not_stop_the_process() {
    let rounds = std::env::var("GLORIA_SVG_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(if std::env::var_os("GLORIA_GC_STRESS").is_some() { 3 } else { 60 });
    let first = std::env::var("GLORIA_SVG_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut shown = 0;
    for seed in first..first + rounds {
        let mut random = Random(seed * 7919 + 1);
        let mut content = String::new();
        while content.len() < 4000 {
            random.element(4, &mut content);
        }
        let start = Instant::now();
        let root = format!("width='{}' height='{}' {}", 40 + random.next(100), 40 + random.next(100), if random.next(2) == 0 { format!("viewBox='{} {} {} {}'", random.number(), random.number(), random.number(), random.number()) } else { String::new() });
        let sheet: String = (0..random.next(4)).map(|_| random.of(SHEETS)).collect();
        let text = format!("<svg {NS} {root}><style>{}</style>{content}</svg>", sheet.replace('&', "&amp;"));
        let mut h = load(&format!("<img src=a.svg><img src=a.svg width=77 height=50 style='color-scheme:dark'><svg id=s {root}>{content}</svg><p style='filter:url(#1);clip-path:url(#2);mask:url(#3)'>x</p>"), &text);
        if std::env::var_os("GLORIA_SVG_SHOW").is_some() {
            println!("{seed} {:?} {text}", images(&h).iter().map(|i| (i.width, i.height, i.rgba.iter().filter(|v| **v > 0).count())).collect::<Vec<_>>());
        }
        shown += u64::from(images(&h).iter().any(|i| i.rgba.iter().any(|v| *v > 0)));
        for ms in [16.0, 500.0, 5000.0, 1e7] {
            h.clock.advance(ms);
            h.settle();
        }
        let code = "const run = (f) => { try { f() } catch (e) {} }; for (const e of document.querySelectorAll('#s *')) { for (const name of ['getBBox', 'getCTM', 'getScreenCTM', 'getTotalLength', 'getNumberOfChars', 'getComputedTextLength', 'getStartTime', 'beginElement', 'endElement', 'getBoundingClientRect']) run(() => e[name]()); run(() => e.getPointAtLength(1e30)); run(() => e.isPointInStroke({ x: 1e38, y: -1e38 })); run(() => e.getExtentOfChar(0)); run(() => e.getSubStringLength(0, 9)); }
            for (let x = 0; x < 100; x += 20) document.elementFromPoint(x, x + 60)";
        if let Err(e) = h.page.eval(code) {
            println!("{seed}: {e}");
        }
        h.settle();
        if start.elapsed() > Duration::from_secs(1) {
            println!("{seed}: {:?}", start.elapsed());
        }
    }
    assert!(shown > rounds / 5, "{shown}");
}

// The DOM of SVG.

/// Each member of a list of SVG reads an attribute. A loop over a long attribute costs steps, so it has an end.
#[test]
fn a_loop_over_a_long_attribute_has_an_end() {
    within(60, || {
        let points = "1 2 ".repeat(50_000);
        let path = " ".repeat(2_000_000);
        for code in [
            "p.points.numberOfItems", "p.points.getItem(1).x = 5", "p.points.appendItem(s.createSVGPoint())", "p.points.removeItem(0)", "p.setAttribute('x', k); p.points.length", "d.getAttribute('d')", "d.setAttribute('d', d.getAttribute('d'))", "d.getAttributeNS(null, 'd')",
            "d.setAttribute('x', k); d.getTotalLength()", "t.textLength.baseVal.value", "t.x.baseVal.getItem(1).value = 3",
        ] {
            let body = format!("<svg id=s width=100 height=100><polyline id=p points='{points}' /><path id=d d='M0 0{path}L1 1' /><text id=t x='{points}'>abc</text></svg>");
            let mut h = load(&body, "");
            endless(&mut h);
            let start = Instant::now();
            let out = h.page.eval(&format!("const [s, p, d, t] = ['s', 'p', 'd', 't'].map((id) => document.getElementById(id)); for (let k = 0;; k++) {{ {code} }}"));
            assert!(out.is_err(), "{code}");
            println!("{:?} {code} {out:?}", start.elapsed());
        }
    });
}

/// A chart adds its points and moves them one after the other.
#[test]
fn a_list_with_many_points_is_usable() {
    let mut h = load("<svg id=s width=100 height=100><polyline id=p /></svg>", "");
    // A collection at each safepoint needs a small list.
    let n = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 300 } else { 3000 };
    let code = "const s = document.getElementById('s'), list = document.getElementById('p').points;
        for (let i = 0; i < N; i++) { const p = s.createSVGPoint(); p.x = i; p.y = 1; list.appendItem(p); }
        for (let i = 0; i < N; i++) list.getItem(i).y = 2;
        for (let i = 0; i < N / 3; i++) list.removeItem(0);
        list.insertItemBefore(list.getItem(5), 1); list.replaceItem(list.getItem(0), 2);
        const text = document.getElementById('p').getAttribute('points').split(' ');
        return [list.length, text.length, text.slice(0, 8).join(' '), list[N * 2 / 3].x, list[N * 2 / 3 + 1], list[1] === list.getItem(1), text.slice(-2).join(' ')]";
    let (a, last) = (n / 3, n - 1);
    assert_eq!(eval(&mut h, &format!("const N = {n}; {code}")), format!("{},{},{a} 2 {} 2 {a} 2 {} 2,{last},,true,{last} 2", n * 2 / 3 + 1, n * 4 / 3 + 2, a + 5, a + 2));
}

/// A wrong `this`, a proxy, and a prototype of a script.
#[test]
fn the_members_check_their_object() {
    let mut h = load("<svg id=s width=100 height=100 viewBox='1 2 3 4'><rect id=r width=10 height=10 transform='translate() scale(2)' /><marker id=m orient='5constructor' /><polyline id=p points='1 2' /></svg>", "");
    let code = "const $ = (id) => document.getElementById(id), s = $('s'), r = $('r'), p = $('p');
        const error = (f) => { try { return 'value ' + f(); } catch (e) { return e.name; } };
        const getter = (o, name) => { for (; o; o = Object.getPrototypeOf(o)) { const d = Object.getOwnPropertyDescriptor(o, name); if (d) return d.get; } };
        const wrong = [];
        for (const [o, names] of [[s.viewBox.baseVal, ['x', 'width', 'right', 'bottom']], [r.width, ['baseVal']], [r.width.baseVal, ['value', 'unitType']], [p.points, ['length']], [r, ['width', 'transform', 'className']], [s.preserveAspectRatio.baseVal, ['align']], [$('m').orientAngle.baseVal, ['value']]])
            for (const name of names) for (const bad of [{}, null, 1, Object.create(o), new Proxy(o, {}), Object.getPrototypeOf(o), document]) { const got = error(() => getter(o, name).call(bad)); if (got !== 'TypeError') wrong.push(name + ' ' + got); }
        for (const [o, name, args] of [[r, 'getBBox', []], [r, 'getCTM', []], [r, 'getTotalLength', []], [s, 'getCurrentTime', []], [s, 'setCurrentTime', [1]], [s, 'createSVGLength', []], [p.points, 'getItem', [0]], [p.points, 'clear', []], [p.points, 'appendItem', [s.createSVGPoint()]], [r.width.baseVal, 'convertToSpecifiedUnits', [5]]])
            for (const bad of [{}, null, 1, Object.create(o), new Proxy(o, {}), document.createTextNode('x'), document.body]) { const got = error(() => o[name].call(bad, ...args)); if (got !== 'TypeError') wrong.push(name + ' ' + got); }
        const angle = $('m').orientAngle.baseVal;
        return [wrong.join('; '), angle.value, angle.unitType, r.transform.baseVal.length, error(() => p.points.appendItem({ get x() { p.remove(); p.setAttribute('points', '7 8 9 10'); return 3; } }).x), p.getAttribute('points')].join('|')";
    assert_eq!(eval(&mut h, code), "|0|1|0|value 3|7 8 9 10 3 0");
}

/// The objects of an element stay usable when the element goes to another document or out of the tree.
#[test]
fn the_objects_follow_their_element() {
    let mut h = load("<svg id=s width=100 height=100><rect id=r x=5 width='50%' height=10 transform='scale(2)' /><text id=t x='1 2'>ab</text></svg><iframe srcdoc='<p>x'></iframe>", "");
    let code = "const $ = (id) => document.getElementById(id), s = $('s'), r = $('r'), t = $('t');
        const list = r.transform.baseVal, first = list.getItem(0), width = r.width.baseVal, x = t.x.baseVal.getItem(1);
        const state = () => [width.value, r.getBBox().width, r.getCTM().a, t.getNumberOfChars(), r.getTotalLength() > 0, s.getCurrentTime() >= 0].join(' ');
        const out = [state()];
        s.remove(); out.push(state());
        s.style.display = 'none'; document.body.append(s); out.push(state());
        frames[0].document.body.append(s); s.style.display = ''; out.push(r.ownerDocument === frames[0].document, state());
        r.remove(); out.push(state()); first.setScale(3, 3); x.value = 9; out.push(r.getAttribute('transform'), t.getAttribute('x'));
        return out.join('|')";
    let out = eval(&mut h, code);
    println!("{out}");
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!((parts[0], parts[3]), ("50 50 2 2 true true", "true"), "{out}");
    assert_eq!(parts[6..], ["scale(3 3)", "1 9"], "{out}");
}

// The borders between documents.

/// An animation changes the drawing and not the document: the link, its target, and its scheme stay.
#[test]
fn an_animation_does_not_change_a_link() {
    let mut h = load("<svg width=200 height=200><a id=a href='#ok'><rect width=100 height=100 /><set attributeName=href to='javascript:window.ran = 1' /><set attributeName=xlink:href to='javascript:window.ran = 1' /><animate attributeName=href values='javascript:window.ran = 1' dur=1s fill=freeze /></a></svg>", "");
    wait(&mut h, 1200.0);
    h.click(50.0, 50.0);
    h.settle();
    assert_eq!(eval(&mut h, "return [window.ran, location.hash]"), ",#ok");
}

/// An SVG file loads nothing, in each place where a URL can be.
#[test]
fn a_file_starts_no_request_and_runs_no_script() {
    let u = "http://b.test/x";
    let content = format!(
        "<?xml-stylesheet href='{u}'?><style>@import url({u}); rect {{ fill: url({u}#a); filter: url({u}#a); mask: url({u}); background: url({u}) }} @font-face {{ font-family: F; src: url({u}) }} text {{ font-family: F }}</style>
         <script>window.ran = 1</script><script href='{u}'/><image href='{u}' width='9' height='9'/><image xlink:href='/y' width='9' height='9'/><use href='{u}#a'/><filter id='f'><feImage href='{u}'/></filter><rect width='9' height='9' filter='url(#f)' onload='window.ran = 1'/>
         <text>x</text><foreignObject width='99' height='99'><img xmlns='http://www.w3.org/1999/xhtml' src='{u}'/><iframe xmlns='http://www.w3.org/1999/xhtml' src='{u}'/></foreignObject><a href='{u}'><rect width='9' height='9'/></a><image href='data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22%3E%3Cimage href=%22{u}%22/%3E%3C/svg%3E'/><set attributeName='href' to='{u}'/>"
    );
    let file = format!("<svg {NS} width='200' height='200' onload='window.ran = 1'>{content}</svg>");
    let mut h = load("<img src=a.svg><div style='width:9px;height:9px;background:url(a.svg);mask:url(a.svg)'></div><input type=image src=a.svg><svg width=99 height=99><image href=a.svg width=99 height=99 /></svg>", &file);
    wait(&mut h, 200.0);
    let urls: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls, [format!("{ORIGIN}/page"), format!("{ORIGIN}/a.svg")]);
    assert_eq!(eval(&mut h, "return window.ran"), "undefined");
}

// The pictures of Chrome.

/// The pixels of a drawing of 100 by 100 units in an `svg` element and in an SVG file.
fn pixels(content: &str, points: &[(usize, usize)]) -> Vec<Vec<[u8; 4]>> {
    let h = load(&format!("<svg width=100 height=100>{content}</svg>\n<img src=a.svg>"), &format!("<svg {NS} width='100' height='100'>{content}</svg>"));
    let images = images(&h);
    assert_eq!(images.len(), 2, "{content}");
    images.iter().map(|i| points.iter().map(|&(x, y)| { let at = (y * i.width as usize + x) * 4; i.rgba[at..at + 4].try_into().unwrap() }).collect()).collect()
}

/// The content of an element mixes with what is below it in its group.
#[test]
fn a_blend_mode_mixes_the_colors() {
    let yellow = "<rect width='60' height='60' fill='#ff0'/>";
    let red = [255, 0, 0, 255];
    for (content, at) in [
        ("<rect width='100' height='100' fill='#f0f' style='mix-blend-mode:multiply'/>", red),
        ("<style>g { mix-blend-mode: multiply }</style><g><rect width='100' height='100' fill='#f0f'/></g>", red),
        ("<g><rect width='100' height='100' fill='#f0f' style='mix-blend-mode:multiply'/></g>", red),
        // A group with an opacity or with `isolation` is alone.
        ("<g style='isolation:isolate'><rect width='100' height='100' fill='#f0f' style='mix-blend-mode:multiply'/></g>", [255, 0, 255, 255]),
        ("<g style='mix-blend-mode:normal'><rect width='100' height='100' fill='#f0f' style='mix-blend-mode:difference'/></g>", [0, 255, 255, 255]),
    ] {
        for found in pixels(&format!("{yellow}{content}"), &[(30, 30), (80, 80)]) {
            assert_eq!(found, [at, [255, 0, 255, 255]], "{content}");
        }
    }
}

/// The shadow has the part of the element whose copy is outside of the filter region.
#[test]
fn the_edge_of_the_region_does_not_weaken_a_shadow() {
    let content = "<filter id='f' x='0' y='0' width='100' height='60' filterUnits='userSpaceOnUse'><feDropShadow dx='0' dy='30' stdDeviation='4' flood-color='red'/></filter><rect x='10' y='10' width='80' height='40' filter='url(#f)'/>";
    for found in pixels(content, &[(50, 58), (50, 65)]) {
        assert!(found[0][3] > 250 && found[0][0] > 250 && found[1] == [0; 4], "{found:?}");
    }
}

/// `stroke-dasharray: 0 12` with round caps is a row of dots. The first dot is at the start of the line.
#[test]
fn a_dotted_line_starts_with_a_dot() {
    for found in pixels("<path d='M10 50H90' stroke='#000' stroke-width='8' stroke-dasharray='0 20' stroke-linecap='round'/>", &[(10, 50), (20, 50), (30, 50)]) {
        assert_eq!(found.iter().map(|p| p[3]).collect::<Vec<_>>(), [255, 0, 255]);
    }
}

/// Each hidden symbol needs the styles of the hidden elements around it. They are computed one time.
#[test]
fn the_symbols_in_a_deep_hidden_element_have_an_end() {
    within(10, || {
        let symbols: String = (0..19_000).map(|i| format!("<symbol id=s{i}><rect width=9 height=9 /></symbol>")).collect();
        let users: String = (0..300).map(|i| format!("<svg width=9 height=9>{}</svg>", (0..63).map(|k| format!("<use href='#s{}' />", i * 63 + k)).collect::<String>())).collect();
        let h = load(&format!("<svg style='display:none'>{}{symbols}{}</svg>{users}", "<g>".repeat(400), "</g>".repeat(400)), "");
        assert!(widths(&h).iter().filter(|w| **w == 9).count() > 100);
    });
}

/// A hidden group gets the styles of all its elements, also if a drawing showed one of its children first.
#[test]
fn a_hidden_group_after_its_child_has_its_styles() {
    let body = "<style>.r { fill: red }</style><svg style='display:none'><g id=out><g id=in><rect class=r width=9 height=9 /></g><rect class=r y=20 width=9 height=9 /></g></svg><svg width=30 height=30><use href=#in /><use href=#out /></svg>";
    let h = load(body, "");
    let i = images(&h)[0];
    let at = (25 * i.width as usize + 5) * 4;
    assert_eq!(i.rgba[at..at + 4], [255, 0, 0, 255]);
}

/// A reference names an element of the tree of its own element: the shadow tree, or the document of the element.
#[test]
fn a_reference_stays_in_its_tree() {
    let sprite = "<svg width=0 height=0><symbol id=x><rect width=9 height=9 /></symbol></svg><svg width=30 height=9><use id=u href=#x /><use id=v href=#only x=15 /></svg>";
    let mut h = load("<svg width=0 height=0><symbol id=x><rect width=20 height=9 /></symbol><symbol id=only><rect width=9 height=9 /></symbol></svg><div id=host></div><svg width=30 height=9><use href=#x /></svg>", "");
    let code = format!(
        "const shadow = document.getElementById('host').attachShadow({{ mode: 'open' }}); shadow.innerHTML = `{sprite}`;
         const other = new DOMParser().parseFromString(`{sprite}`, 'text/html');
         return [shadow, other].map((t) => ['u', 'v'].map((id) => t.getElementById(id).getBBox().width)).join(' ')"
    );
    // Nothing in the document of a parser has a box.
    assert_eq!(eval(&mut h, &code), "9,0 0,0");
    h.settle();
    let shown: Vec<usize> = widths(&h).into_iter().filter(|w| *w > 0).collect();
    // The style of the page makes its own `svg` element a block, and the one in the shadow tree is inline: it comes last.
    assert_eq!(shown, [20, 9]);
}

/// `color-interpolation: linearRGB` on the gradient element mixes the stops in linear light.
#[test]
fn a_gradient_mixes_the_colors_in_linear_light() {
    let stops = "<stop stop-color='red'/><stop offset='1' stop-color='lime'/>";
    let rect = "<rect width='100' height='100' fill='url(#g)'/>";
    let linear = [[224, 138, 0], [187, 189, 0], [136, 225, 0]];
    let plain = [[191, 64, 0], [127, 128, 0], [63, 192, 0]];
    for (content, expected) in [
        (format!("<linearGradient id='g' color-interpolation='linearRGB'>{stops}</linearGradient>{rect}"), linear),
        (format!("<linearGradient id='g' style='color-interpolation:linearRGB'>{stops}</linearGradient>{rect}"), linear),
        (format!("<g color-interpolation='linearRGB'><linearGradient id='g'>{stops}</linearGradient></g>{rect}"), linear),
        (format!("<linearGradient id='g'>{stops}</linearGradient>{rect}"), plain),
        // The shape has no effect.
        (format!("<linearGradient id='g'>{stops}</linearGradient><g color-interpolation='linearRGB'>{rect}</g>"), plain),
        (format!("<linearGradient id='g' color-interpolation='none'>{stops}</linearGradient>{rect}"), plain),
    ] {
        for found in pixels(&content, &[(25, 50), (50, 50), (75, 50)]) {
            let near = found.iter().zip(expected).all(|(f, e)| f.iter().zip(e).all(|(a, b)| a.abs_diff(b) <= 2));
            assert!(near, "{content}: {found:?}");
        }
    }
}
