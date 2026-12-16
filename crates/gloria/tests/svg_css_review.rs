//! Attack tests of an independent review of the CSS engine for SVG files.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use gloria::paint::{DisplayItem, Image};

fn file(css: &str, content: &str) -> String {
    let content = content.replace('R', "<rect width='20' height='20'/>");
    format!("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>{}</style>{content}</svg>", css.replace('&', "&amp;").replace('<', "&lt;"))
}

fn load(html: &str, files: &[(&str, String)]) -> Harness {
    let mut h = empty();
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    for (path, body) in files {
        h.net.respond("GET", &format!("{ORIGIN}{path}"), ScriptedResponse::new(200, "image/svg+xml", body.as_bytes()));
    }
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<style>img, div {{ display: block }}</style>{html}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

/// Moves the clock, and gives the time to the next wake of the page.
fn wait(h: &mut Harness, ms: f64) -> Option<f64> {
    h.clock.advance(ms);
    h.settle();
    let now = gloria::host::Clock::now(&h.clock);
    h.page.pump().next_timer.map(|t| ((t - now) * 10.0).round() / 10.0)
}

/// Fails if `attack` needs more time in a release build. A debug build has 20 times more. With `GLORIA_GC_STRESS` there is
/// no limit.
fn within(seconds: f64, name: &str, attack: impl FnOnce()) {
    let start = std::time::Instant::now();
    attack();
    let time = start.elapsed().as_secs_f64();
    let limit = if cfg!(debug_assertions) { seconds * 20.0 } else { seconds };
    assert!(time < limit || std::env::var_os("GLORIA_GC_STRESS").is_some(), "{name}: {time} s");
}

const SPIN: &str = "@keyframes k { to { fill: lime } } rect { fill: red; animation: k 1s linear infinite }";

/// The widths of the images of the page in pixels. 0: the drawing waits.
fn sizes(h: &Harness) -> Vec<u32> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image).map(|i| i.width) } else { None }).collect()
}

fn run(h: &mut Harness, script: &str) -> String {
    h.page.eval(&format!("(() => {{ const e = id => document.getElementById(id); {script} }})()")).unwrap()
}

/// The colors at the center of the images of the page, on a white page.
fn centers(h: &Harness) -> Vec<[u8; 3]> {
    let images = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None });
    let center = |i: &Image| {
        let p = &i.rgba[((i.height / 2 * i.width + i.width / 2) * 4) as usize..][..4];
        [0, 1, 2].map(|c| ((p[c] as u32 * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8)
    };
    images.map(center).collect()
}

// The wakes of the page.

/// An animation that no part of the viewport shows does not wake the page.
#[test]
fn an_animation_that_does_not_show_lets_the_page_sleep() {
    let smil = "<svg width=20 height=20><rect width=9 height=9><animate attributeName=x from=0 to=9 dur=1s repeatCount=indefinite /></rect></svg>";
    let files = [("/a.svg", file(SPIN, "R"))];
    for (wakes, html) in [
        (true, "<img src=/a.svg>"),
        (true, "<div style='height:290px'></div><img src=/a.svg>"),
        (true, "<iframe srcdoc='<img src=/a.svg>'></iframe>"),
        (true, "<div style='height:310px'></div><div style='transform:translateY(-40px)'><img src=/a.svg></div>"),
        (true, "<div style='height:310px'></div><div style='filter:drop-shadow(0 -40px red)'><img src=/a.svg></div>"),
        (true, "<div style='mask-image:url(/a.svg);width:20px;height:20px;background:red'></div>"),
        (false, "<div style='height:2000px'></div><img src=/a.svg>"),
        (false, "<div style='height:2000px'></div><iframe srcdoc='<img src=/a.svg>'></iframe>"),
        (false, "<div style='height:30px;overflow:hidden'><div style='height:200px'></div><img src=/a.svg></div>"),
        (false, "<div style='position:absolute;left:-500px'><img src=/a.svg></div>"),
        (false, "<div style='transform:translateY(400px)'><img src=/a.svg></div>"),
        (false, "<div style='clip-path:inset(100%)'><img src=/a.svg></div>"),
        (false, "<div style='visibility:hidden'><img src=/a.svg></div>"),
        (false, "<div style='opacity:0'><img src=/a.svg></div>"),
        (false, "<img src=/a.svg width=0 height=0>"),
        (false, "<details><summary>x</summary><img src=/a.svg></details>"),
        (false, "<div style='display:none'><img src=/a.svg></div>"),
        (false, "<div style='content-visibility:hidden'><img src=/a.svg></div>"),
        (false, "<iframe style='display:none' srcdoc='<img src=/a.svg>'></iframe>"),
        (true, smil),
        (false, &format!("<div style='height:2000px'></div>{smil}")),
    ] {
        let mut h = load(html, &files);
        for _ in 0..3 {
            assert_eq!(wait(&mut h, 100.0).is_some(), wakes, "{html}");
        }
    }
}

/// An image that comes into the viewport shows the time of its file, and the page wakes for it again.
#[test]
fn an_animation_goes_on_when_it_shows_again() {
    let mut h = load("<div id=d style='height:2000px'></div><img src=/a.svg>", &[("/a.svg", file(SPIN, "R"))]);
    assert_eq!(wait(&mut h, 500.0), None);
    run(&mut h, "e('d').style.height = '10px'");
    assert_eq!((wait(&mut h, 0.0).map(f64::round), centers(&h)), (Some(16.0), vec![[128, 128, 0]]));
    run(&mut h, "e('d').style.height = '3000px'");
    assert_eq!(wait(&mut h, 250.0), None);
    run(&mut h, "scrollTo(0, 5000)");
    assert_eq!((wait(&mut h, 0.0).map(f64::round), centers(&h)), (Some(16.0), vec![[64, 191, 0]]));
}

#[test]
fn an_animation_that_went_away_lets_the_page_sleep() {
    for script in ["e('f').style.display = 'none'", "e('f').remove()", "e('f').srcdoc = 'x'", "e('f').width = 0", "e('f').contentDocument.body.textContent = ''"] {
        let mut h = load("<iframe id=f srcdoc='<img src=/a.svg>'></iframe>", &[("/a.svg", file(SPIN, "R"))]);
        assert!(wait(&mut h, 100.0).is_some());
        run(&mut h, script);
        wait(&mut h, 100.0);
        assert_eq!(wait(&mut h, 100.0), None, "{script}");
    }
}

/// A file with steps asks for a frame only at the next step, and not before 16 ms. The times are after 90 ms, 190 ms, and 2190 ms.
#[test]
fn an_animation_with_steps_wakes_only_for_its_steps() {
    for (animation, times) in [
        ("k 1s linear infinite", [Some(16.0), Some(16.0), Some(16.0)]),
        ("k 1s steps(2) infinite", [Some(410.0), Some(310.0), Some(310.0)]),
        ("k 1s steps(4, start) infinite alternate", [Some(160.0), Some(60.0), Some(60.0)]),
        ("k 1s steps(5, jump-none) infinite reverse", [Some(110.0), Some(10.0), Some(16.0)]),
        ("k 10s step-end infinite", [Some(9910.0), Some(9810.0), Some(7810.0)]),
        ("k 10s step-start 2s", [Some(1910.0), Some(1810.0), Some(9810.0)]),
        ("h 10s step-end infinite", [Some(2410.0), Some(2310.0), Some(310.0)]),
        ("m 1s infinite", [Some(410.0), Some(310.0), Some(310.0)]),
        ("k 1s steps(2) infinite, k 1s linear infinite", [Some(16.0), Some(16.0), Some(16.0)]),
        ("k 1s infinite paused", [None; 3]),
        ("k 0s infinite", [None; 3]),
        ("k 1s", [Some(16.0), Some(16.0), None]),
        ("k 1s -5s", [None; 3]),
        ("e 1s infinite", [None; 3]),
        ("none 1s infinite", [None; 3]),
        ("k 1e-9s infinite", [Some(16.0); 3]),
    ] {
        let css = format!(
            "@keyframes k {{ to {{ fill: lime }} }} @keyframes e {{}} @keyframes h {{ 25% {{ fill: blue }} to {{ fill: lime }} }}
             @keyframes m {{ 0% {{ fill: red; animation-timing-function: step-end }} 50% {{ fill: lime; animation-timing-function: steps(1) }} 100% {{ fill: blue }} }} rect {{ fill: red; animation: {animation} }}"
        );
        let mut h = load("<img src=/a.svg>", &[("/a.svg", file(&css, "R"))]);
        assert_eq!([90.0, 100.0, 2000.0].map(|ms| wait(&mut h, ms).map(f64::round)), times, "{animation}");
    }
}

/// The picture at each wake of the page is the one of the next step.
#[test]
fn each_wake_of_an_animation_with_steps_gives_a_new_picture() {
    for (animation, colors) in [("steps(4) infinite", [64, 128, 191, 0, 64]), ("steps(4) infinite reverse", [128, 64, 0, 191, 128]), ("steps(4) infinite alternate", [64, 128, 191, 191, 128])] {
        let mut h = load("<img src=/a.svg>", &[("/a.svg", file(&format!("@keyframes k {{ to {{ fill: lime }} }} rect {{ fill: red; animation: k 1s {animation} }}"), "R"))]);
        wait(&mut h, 1.0);
        let mut seen = vec![centers(&h)[0][1]];
        while seen.len() < 6 {
            let next = wait(&mut h, 0.0).expect("a wake");
            assert!(next > 200.0, "{animation}: {next}");
            wait(&mut h, next + 0.1);
            let color = centers(&h)[0][1];
            if color != seen[seen.len() - 1] {
                seen.push(color);
            }
        }
        // At the end of `alternate`, two iterations share a step.
        let mut wanted = colors.to_vec();
        wanted.dedup();
        assert_eq!(seen[1..1 + wanted.len()], wanted, "{animation}");
    }
}

// The memory and the work of a file.

const MIB: usize = 1 << 20;

/// The styles of a file that stay are in the layout limit of the page: the texts of custom properties, the lists, and the
/// keyframes. A file that has no room shows its styles without the animation.
#[test]
fn the_styles_of_a_look_count_in_the_layout_limit() {
    let text = "x ".repeat(40_000);
    let many = |n: usize, x: &str| x.repeat(n);
    let frames: String = (0..50).map(|i| format!("{}% {{ fill: lime }}", i * 2)).collect();
    let spin = "@keyframes k { to { fill: lime } } #a { animation: k 1s linear infinite }";
    for (what, least, css, content) in [
        ("custom properties", 30, format!("{spin} svg {{ --a: {text} }} rect {{ --b: var(--a) var(--a) }} "), many(120, "<rect width='9' height='9'/>")),
        ("custom properties of pseudo-elements", 15, format!("{spin} svg {{ --a: {text} }} rect::before {{ content: 'x'; --b: var(--a) var(--a) }} "), many(120, "<rect width='9' height='9'/>")),
        ("transforms", 30, format!("{spin} rect {{ transform: {} }}", many(5000, "rotate(1deg)")), many(60, "<rect width='9' height='9'/>")),
        ("keyframes", 10, format!("@keyframes k {{ {frames} }} rect {{ animation: k 1s linear infinite }}"), many(200, "<rect width='9' height='9'/>")),
        ("the next style", 15, format!("@keyframes k {{ to {{ --c: var(--a) var(--a) }} }} svg {{ --a: {text}; --c: 1 }} #a {{ animation: k 10ms infinite }} rect {{ --b: var(--c) x }}"), format!("<g id='a'>{}</g>", many(120, "<rect width='9' height='9'/>"))),
    ] {
        let file = file(&css, &format!("<rect id='a' width='20' height='20'/>{content}"));
        let mut h = load("<img src=/a.svg>", &[("/a.svg", file.clone())]);
        let mut most = 0;
        for _ in 0..8 {
            wait(&mut h, 17.0);
            most = most.max(h.page.layout_memory().0);
        }
        println!("{what}: {} KiB", most >> 10);
        assert!(most > least * MIB, "{what}: {most}");
        let images: String = (0..20).map(|i| format!("<img src=/a.svg width={}>", 20 + i)).collect();
        let mut h = load(&images, &[("/a.svg", file.replace("<style>", "<style>@media (width: 1px) { g { fill: red } }"))]);
        let mut paints = 0;
        while sizes(&h).iter().filter(|s| **s > 0).count() < 20 {
            paints += 1;
            assert!(paints < 600, "{what}: {:?}", sizes(&h));
            wait(&mut h, 100.0);
            assert!(h.page.layout_memory().0 <= 80 * MIB, "{what}");
        }
        println!("   {paints} paints, {} KiB", h.page.layout_memory().0 >> 10);
    }
}

/// A file that needs all the time for its animation does not hide another file, and each heavy animation goes on.
#[test]
fn a_heavy_animation_does_not_stop_the_other_drawings() {
    let heavy = file(SPIN, &"<rect width='20' height='20' fill-opacity='.1'/>".repeat(1000));
    let mut h = load("<img src=/a.svg width=900><img src=/b.svg width=901><img src=/c.svg width=20>", &[("/a.svg", heavy.clone()), ("/b.svg", heavy), ("/c.svg", file("", "R"))]);
    let (mut changes, mut last) = ([0; 2], [None; 2]);
    for i in 0..600 {
        wait(&mut h, 100.0);
        let now = sizes(&h);
        assert_eq!(now.first(), Some(&900), "the picture went away at {i}");
        if i < 80 {
            continue;
        }
        assert_eq!(now, [900, 901, 20], "{i}");
        for (i, color) in centers(&h)[..2].iter().enumerate() {
            changes[i] += u32::from(last[i].replace(*color).is_some_and(|l| l != *color));
        }
        if changes.iter().all(|n| *n > 1) {
            return;
        }
    }
    panic!("{changes:?}");
}

/// Many files with heavy style sheets share a limit, also when a script makes them in a loop. A usual icon keeps its styles.
#[test]
fn the_files_of_a_loop_share_the_work_of_their_styles() {
    let heavy = "`<svg xmlns='http://www.w3.org/2000/svg'><style>.x${i}{fill:red}${'g:has(rect ~ rect ~ rect):has(.x .y) { fill: red } '.repeat(2000)}</style>${'<g>'.repeat(50)}${'<rect/>'.repeat(2000)}${'</g>'.repeat(50)}</svg>`";
    let icon = "`<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>.a { fill: lime } .x${i} { fill: red }</style>${'<path class=\"b\" d=\"M0 0h1\"/>'.repeat(20)}<rect class='a' width='20' height='20'/></svg>`";
    for frame in ["", "<iframe sandbox=allow-scripts id=f srcdoc='<script>onmessage = e => eval(e.data)</script>'></iframe>"] {
        let mut h = load(&format!("{frame}<p id=p>"), &[]);
        let script = |text: &str, n: u32, width: u32| format!("for (let i = 0; i < {n}; i++) {{ const g = new Image(); g.src = 'data:image/svg+xml,' + encodeURIComponent({text}); if (i == {n} - 1) {{ g.width = {width}; document.body.append(g) }} }}");
        let before = gloria::work::items_done();
        for code in [script(heavy, 120, 30), script(icon, 300, 20)] {
            let code = if frame.is_empty() { code } else { format!("e('f').contentWindow.postMessage({code:?}, '*')") };
            run(&mut h, &code);
            h.settle();
        }
        assert_eq!(centers(&h).last(), Some(&[0, 255, 0]), "{frame}");
        // Without the limit, the 120 files need 200 million steps each.
        let work = gloria::work::items_done() - before;
        assert!(work < 4_000_000_000, "{work}");
    }
}

/// The values of a file that each element calculates again are in the limit for the styles.
#[test]
fn the_parts_of_a_calculation_count() {
    let parts = |part: &str| part.repeat(50_000);
    for css in [
        format!("rect {{ width: calc(1px {}) }}", parts("+ sin(1) * 1px ")),
        format!("rect {{ opacity: calc(1 {}) }}", parts("+ sin(1) ")),
        format!("rect {{ width: min(1px, {} 1%) }}", parts("1% + 1px, ")),
        format!("rect {{ animation: k 1s infinite }} @keyframes k {{ to {{ width: calc(1px {}) }} }}", parts("+ 1em ")),
    ] {
        within(15.0, &css[..40], || {
            let mut h = load("<img src=/a.svg>", &[("/a.svg", file(&css, &"<rect width='9' height='9'/>".repeat(20_000)))]);
            (0..10).for_each(|_| _ = wait(&mut h, 100.0));
        });
    }
}
