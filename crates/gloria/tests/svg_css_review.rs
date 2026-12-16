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

// The border between a file and the page.

/// A file reads no state of the page. Each rect is lime if its selector or its value sees only the file.
#[test]
fn a_file_does_not_read_the_page() {
    let bad = ["a:visited rect", "a:any-link:visited rect", ":hover", "rect:active", ":focus", ":focus-within rect", ":focus-visible", "html rect", "body rect", "img rect", ".page rect", ":host rect", ":host-context(*) rect", "::slotted(rect)", ":root:has(.page) rect", "#img rect", "svg:target rect", ":popover-open", ":modal", "a:link:hover rect", "* > svg rect", ":lang(de)", ":defined:hover", ":state(x)"];
    let good = [
        "rect { fill: var(--page, lime) }",
        "@container (width > 1px) { rect { fill: red } } rect { fill: lime }",
        "@container style(--page: red) { rect { fill: red } } rect { fill: lime }",
        "@container page (width > 1px) { rect { fill: red } } rect { fill: lime }",
        "rect { fill: lime; width: 50cqw; height: 50cqh; x: 0 }",
        "rect { fill: var(--reg, lime) }",
        "rect { fill: lime; width: 1rem } rect { width: calc(1.25rem) }",
        "svg { color: lime } rect { fill: currentColor }",
        "rect { fill: lime; animation: page 1s infinite }",
        "rect { fill: light-dark(lime, red) }",
        "@media (prefers-color-scheme: dark) { rect { fill: red } } rect { fill: lime }",
    ];
    let cases = bad.iter().map(|s| format!("rect {{ fill: lime }} {s} {{ fill: red }}")).chain(good.map(String::from)).collect::<Vec<_>>();
    let page = "<html lang=de><style>@property --reg { syntax: '<color>'; inherits: true; initial-value: red } @keyframes page { from, to { fill: red } }
        html { font-size: 2px; color: red; --page: red } rect { fill: red !important; width: 0 !important } .page { container: page / size; width: 100px; height: 30px }</style>";
    let files: Vec<(String, String)> = cases.iter().enumerate().map(|(i, css)| (format!("/{i}.svg"), file(css, "<a href='http://a.test/page'><rect width='20' height='20'/></a>"))).collect();
    let files: Vec<(&str, String)> = files.iter().map(|(p, f)| (&**p, f.clone())).collect();
    let body: String = files.iter().map(|(p, _)| format!("<div class=page><a href={ORIGIN}/page><img id=img tabindex=0 src={p}></a></div>")).collect();
    let mut h = load(&format!("{page}{body}"), &files);
    run(&mut h, "e('img').focus()");
    for (i, css) in cases.iter().enumerate() {
        run(&mut h, &format!("document.images[{i}].focus(); document.images[{i}].scrollIntoView()"));
        h.settle();
        let y: f64 = run(&mut h, &format!("return '' + (document.images[{i}].getBoundingClientRect().top + 5)")).parse().unwrap();
        h.moved(5.0, y as f32);
        wait(&mut h, 50.0);
        assert_eq!(centers(&h)[i], [0, 255, 0], "{css}");
    }
}

/// A file changes nothing of the page: no registered property, no animation, no event, no font, no counter style.
#[test]
fn a_file_does_not_change_the_page() {
    let css = "@property --reg { syntax: '<color>'; inherits: false; initial-value: red } @keyframes k { to { fill: lime; color: red } } @counter-style page { system: cyclic; symbols: XXXXXXXXXXXXXXXX }
        @font-face { font-family: pagefont; src: url(/f.ttf) } @container (width > 0px) { p { color: red } } @layer page { p { color: red } } p, html, rect, * { color: red; --x: 1; animation: k 1s infinite; transition: all 1s; anchor-name: --a; position: fixed; left: anchor(--a left) }
        @starting-style { * { color: blue } } @scope (html) { p { color: red } } :root { --reg: red; counter-reset: c 5; font-size: 90px; zoom: 3 }";
    let read = "const p = document.getElementById('p'), s = getComputedStyle(p); return JSON.stringify([s.color, s.getPropertyValue('--reg'), s.fontSize, s.animationName, s.left, s.zoom, document.getAnimations().length, document.fonts.size, document.styleSheets.length, p.getBoundingClientRect().width, document.timeline.currentTime > 0, window.log])";
    let page = "<script>log = []; for (const t of ['animationstart', 'animationend', 'animationiteration', 'animationcancel', 'transitionrun', 'transitionstart', 'transitionend', 'error']) addEventListener(t, e => log.push(e.type), true)</script>
        <style>ol { list-style: page; font-family: pagefont }</style><p id=p style='width:min-content'>abc</p><ol><li>x</ol>";
    let mut results = Vec::new();
    for images in ["", "<img src=/a.svg><div style='width:20px;height:20px;background:url(/a.svg);mask:url(/a.svg)'></div><input type=image src=/a.svg><svg width=20 height=20><image href=/a.svg width=20 height=20 /></svg>"] {
        let mut h = load(&format!("{page}{images}"), &[("/a.svg", file(css, "R"))]);
        (0..5).for_each(|_| _ = wait(&mut h, 400.0));
        let texts: Vec<String> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(format!("{text:?}")) } else { None }).collect();
        let urls: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url).filter(|u| !u.ends_with("a.svg")).collect();
        results.push((run(&mut h, read), texts, urls));
    }
    println!("{:?}", results[0]);
    assert_eq!(results[0], results[1]);
}

// The links in the copies of `use` elements.

/// The link at a point follows the transforms, the clip paths, and the copies around it. A copy of a copy has an end.
#[test]
fn the_link_at_a_point_of_a_copy() {
    let a = "<a id=l href='#x'><rect width=20 height=20 /></a>";
    let b = "<a href='#y'><rect x=40 width=20 height=20 /></a>";
    for (what, content, points) in [
        ("transform", format!("<defs>{a}</defs><use href='#l' transform='translate(100 50) rotate(45) scale(2)'/>"), vec![((10.0, 10.0), ""), ((100.0, 80.0), "#x"), ((100.0, 45.0), "")]),
        ("nested transform", format!("<defs><g id=g transform='scale(2)'>{a}{b}</g><use id=v href='#g' x=10 /></defs><use href='#v' y=30 transform='scale(.5)'/>"), vec![((4.0, 20.0), ""), ((10.0, 20.0), "#x"), ((50.0, 20.0), "#y"), ((35.0, 20.0), "")]),
        ("clip path", format!("<defs><g id=g>{a}{b}</g><clipPath id=c><rect x=50 width=50 height=9 /></clipPath></defs><use href='#g' clip-path='url(#c)'/>"), vec![((5.0, 5.0), ""), ((55.0, 5.0), "#y"), ((55.0, 15.0), ""), ((45.0, 5.0), "")]),
        ("clip path of the link", format!("<defs><g id=g style='clip-path:circle(5px at 10px 10px)'>{a}</g></defs><use href='#g'/>"), vec![((10.0, 10.0), "#x")]),
        ("covered", format!("<defs><g id=g>{a}<rect width=10 height=20 /></g></defs><use href='#g'/>"), vec![((5.0, 5.0), ""), ((15.0, 5.0), "#x")]),
        ("covered, no events", format!("<defs><g id=g>{a}<rect width=10 height=20 pointer-events=none /></g></defs><use href='#g'/>"), vec![((5.0, 5.0), "#x")]),
        ("symbol", format!("<symbol id=g viewBox='0 0 60 20'>{a}{b}</symbol><use href='#g' x=50 width=120 height=40 />"), vec![((60.0, 10.0), "#x"), ((140.0, 10.0), "#y"), ((100.0, 10.0), "")]),
        ("link in a link", format!("<defs><g id=g><a href='#z'>{a}</a></g></defs><use href='#g'/>"), vec![((5.0, 5.0), "#x")]),
        ("cycle", format!("<defs><g id=g>{a}<use href='#g' x=50 /></g></defs><use href='#g'/>"), vec![((5.0, 5.0), "#x"), ((150.0, 5.0), "")]),
        ("hidden link", "<defs><g id=g><a href='#x' visibility=hidden><rect width=20 height=20 /></a></g></defs><use href='#g'/>".into(), vec![((5.0, 5.0), "")]),
        ("two copies", format!("<defs>{a}</defs><use href='#l'/><use href='#l' x=100 />"), vec![((5.0, 5.0), "#x"), ((105.0, 5.0), "#x"), ((60.0, 5.0), "")]),
    ] {
        for ((x, y), hash) in points {
            let mut h = load(&format!("<style>body {{ margin: 0 }}</style><svg width=300 height=200 style='display:block'>{content}</svg>"), &[]);
            h.click(x, y);
            h.settle();
            assert_eq!(run(&mut h, "return location.hash"), hash, "{what} {x},{y}");
        }
    }
}

/// A listener of an event of the click changes the link, the copy, or the document. The click never follows a link that is
/// not there before the `click` event, and an event of a script is never a click in the copy.
#[test]
fn a_listener_changes_the_link_of_a_copy() {
    let body = "<style>body { margin: 0 }</style><svg id=s width=300 height=200 style='display:block'><defs><a id=l href='#x'><rect width=20 height=20 /></a><a id=m href='#m'><rect width=20 height=20 /></a></defs><use id=u href='#l'/></svg><iframe id=f></iframe>";
    for (script, hash) in [
        ("e('u').onmousedown = () => e('l').remove()", ""),
        ("e('u').onmouseup = () => e('u').setAttribute('href', '#m')", "#m"),
        ("e('u').onmouseup = () => e('u').remove()", ""),
        ("e('u').onclick = () => e('l').setAttribute('href', '#z')", "#z"),
        ("e('u').onclick = () => e('l').removeAttribute('href')", ""),
        ("e('u').onclick = () => { const l = e('l'); e('f').contentDocument.adoptNode(l); e('f').remove() }", "#x"),
        ("e('u').onclick = () => { e('s').innerHTML = ''; document.body.textContent = '' }", "#x"),
        ("e('u').onclick = ev => { ev.target.onclick = null; e('m').dispatchEvent(new MouseEvent('click')); ev.preventDefault() }", "#m"),
        // An inner click in the listener does not take the link.
        ("e('u').onclick = ev => { e('u').onclick = null; e('u').dispatchEvent(new MouseEvent('click', { bubbles: true })); ev.preventDefault() }", ""),
        ("e('u').onmouseup = () => { e('u').dispatchEvent(new MouseEvent('click', { bubbles: true })); e('u').remove() }", ""),
        ("e('u').onclick = ev => { if (!ev.isTrusted) throw 1 }", "#x"),
        ("e('u').setAttribute('tabindex', 0); e('u').onfocus = () => e('l').remove()", ""),
    ] {
        let mut h = load(body, &[]);
        run(&mut h, script);
        h.click(5.0, 5.0);
        h.settle();
        assert_eq!(run(&mut h, "return location.hash"), hash, "{script}");
        wait(&mut h, 100.0);
    }
}

/// A link that a listener gives to another document acts as a link without a copy.
#[test]
fn a_listener_gives_the_link_of_a_copy_to_a_frame() {
    let link = "<a id=l href='#x'><rect width=20 height=20 /></a>";
    let results = [format!("<defs>{link}</defs><use id=u href='#l'/>"), format!("<g id=u>{link}</g>")].map(|content| {
        ["", "; e('f').remove()"].map(|then| {
            let mut h = load(&format!("<style>body {{ margin: 0 }}</style><svg width=300 height=200 style='display:block'>{content}</svg><iframe id=f></iframe>"), &[]);
            run(&mut h, &format!("e('u').onclick = () => {{ e('f').contentDocument.adoptNode(e('l')){then} }}"));
            h.click(5.0, 5.0);
            h.settle();
            run(&mut h, "return location.hash + ' ' + document.getElementById('f')?.contentDocument.URL")
        })
    });
    assert_eq!(results[0], results[1]);
    println!("{results:?}");
}

/// A copied link has the limits of its document.
#[test]
fn a_copied_link_in_a_sandbox() {
    for (sandbox, href, ran) in [("", "javascript:parent.ran=1;void 0", "1"), ("sandbox='allow-same-origin'", "javascript:parent.ran=1;void 0", "0"), ("sandbox='allow-same-origin allow-scripts'", "javascript:parent.ran=1;void 0", "1")] {
        for key in [false, true] {
            let mut h = load(&format!("<script>ran = 0</script><style>body {{ margin: 0 }} iframe {{ border: 0 }}</style><iframe {sandbox} srcdoc=\"<style>body {{ margin: 0 }}</style><svg width=99 height=99><defs><a id=l target=_self href='{href}'><rect width=20 height=20 /></a></defs><use href='#l'/></svg>\"></iframe>"), &[]);
            if key {
                h.key("Tab");
                h.key("Enter");
            } else {
                h.click(5.0, 5.0);
            }
            h.settle();
            assert_eq!(run(&mut h, "return String(ran)"), ran, "{sandbox} {key}");
        }
    }
    let mut h = load("<style>body { margin: 0 } iframe { border: 0 }</style><iframe sandbox='allow-scripts allow-popups-to-escape-sandbox' srcdoc=\"<style>body { margin: 0 }</style><svg width=99 height=99><defs><a id=l target=_top href='http://a.test/'><rect width=20 height=20 /></a></defs><use href='#l'/></svg>\"></iframe>", &[]);
    h.click(5.0, 5.0);
    h.settle();
    assert_eq!(run(&mut h, "return location.pathname"), "/page");
}

/// A drag that starts on a copied link is not a drag of the `use` element, and the page does not follow the link at its end
/// in another place. A drag on the original link gives the link.
#[test]
fn a_drag_of_a_copied_link() {
    for (content, data) in [
        ("<defs><a id=l href='#x'><rect width=20 height=20 /></a></defs><use href='#l'/>", ""),
        ("<a id=l href='#x'><rect width=20 height=20 /></a>", "http://portal.test/page#x"),
    ] {
        let mut h = load(&format!("<style>body {{ margin: 0 }}</style><svg width=300 height=200 style='display:block'>{content}</svg><p id=p>text"), &[]);
        run(&mut h, "globalThis.data = ''; document.ondragstart = e => { data += e.dataTransfer.getData('text/uri-list') }");
        h.clock.advance(1000.0);
        h.moved(5.0, 5.0);
        h.down(5.0, 5.0);
        h.moved(100.0, 100.0);
        h.moved(100.0, 120.0);
        h.up(100.0, 120.0);
        h.settle();
        assert_eq!(run(&mut h, "return data + ' ' + location.hash"), format!("{data} "), "{content}");
    }
}

/// The order of the focus, and the trees of the copies.
#[test]
fn the_focus_order_of_copies() {
    let svg = |content: &str| format!("<svg width=20 height=20>{content}</svg>");
    for (what, body, order) in [
        ("order", format!("<button id=a></button>{}<button id=b></button>", svg("<defs><a id=l href='#x'><rect width=9 height=9 /></a></defs><use id=u href='#l'/><use id=v href='#none'/><use id=w href='#l'/><a id=k href='#k'><rect width=9 height=9 /></a>")), "a,u,w,k,b"),
        ("tabindex", format!("<button id=a></button>{}", svg("<defs><a id=l href='#x'><rect width=9 height=9 /></a></defs><use id=u href='#l' tabindex=-1 /><use id=w href='#l' tabindex=3 />")), "w,a"),
        ("inert", format!("<button id=a></button><div inert>{}</div>", svg("<defs><a id=l href='#x'><rect width=9 height=9 /></a></defs><use id=u href='#l'/>")), "a"),
        ("not rendered", format!("<button id=a></button>{}", svg("<defs><a id=l href='#x'><rect width=9 height=9 /></a><use id=u href='#l'/></defs><g style='display:none'><use id=v href='#l'/></g>")), "a"),
        ("another tree", format!("<button id=a></button>{}<div><template shadowrootmode=open>{}</template></div>", svg("<defs><a id=l href='#x'><rect width=9 height=9 /></a></defs>"), svg("<use id=u href='#l'/>")), "a"),
    ] {
        let mut h = load(&body, &[]);
        let count = order.split(',').count();
        let ids: Vec<String> = (0..count).map(|_| {
            h.key("Tab");
            run(&mut h, "let a = document.activeElement; while (a.shadowRoot?.activeElement) a = a.shadowRoot.activeElement; return a.id")
        }).collect();
        assert_eq!(ids.join(","), order, "{what}");
    }
}

// The copies of `use` elements.

/// A copy inherits from its `use` element only the properties that the element does not declare. The value of the parent of
/// the element has no effect on this, as in Chrome.
#[test]
fn a_copy_keeps_the_declared_values() {
    let css = "g { fill: lime; color: lime; visibility: visible; stroke-width: 0 } .u { fill: red; color: red; stroke: red; stroke-width: 100 }";
    for (shape, color) in [
        ("<rect id='j' width='20' height='20' fill='lime' stroke='none'/>", [0, 255, 0]),
        ("<rect id='j' width='20' height='20' style='fill: lime; stroke-width: 0'/>", [0, 255, 0]),
        ("<rect id='j' width='20' height='20' style='fill: currentColor; color: lime; stroke: none'/>", [0, 255, 0]),
        ("<g id='j' fill='lime'><rect width='20' height='20' stroke='none'/></g>", [0, 255, 0]),
        ("<rect id='j' width='20' height='20' stroke='none'/>", [255, 0, 0]),
        ("<rect id='j' width='20' height='20' stroke='none' style='fill: inherit'/>", [255, 0, 0]),
        ("<rect id='j' width='20' height='20' stroke='none' style='fill: unset'/>", [255, 0, 0]),
        ("<rect id='j' width='20' height='20' stroke='none' style='fill: lime; fill: inherit'/>", [255, 0, 0]),
        ("<rect id='j' width='20' height='20' stroke='none' style='fill: revert'/>", [255, 0, 0]),
        ("<rect id='j' width='20' height='20' stroke='none' style='fill: initial'/>", [0, 0, 0]),
    ] {
        let content = format!("<g transform='translate(50)'>{shape}</g><use class='u' href='#j'/>");
        // The sheet is in a file, and in a page.
        let h = load("<img src=/a.svg>", &[("/a.svg", file(css, &content))]);
        assert_eq!(centers(&h), [color], "{shape}");
        let h = load(&format!("<style>{css}</style><svg width=20 height=20>{content}</svg>"), &[]);
        assert_eq!(centers(&h), [color], "{shape}");
    }
    // The change of a property to the value that it inherits is a change of the copy.
    let mut h = load(&format!("<style>{css}</style><svg width=20 height=20><g transform='translate(50)'><rect id=j width=20 height=20 stroke=none /></g><use class=u href='#j'/></svg>"), &[]);
    assert_eq!(centers(&h), [[255, 0, 0]]);
    run(&mut h, "e('j').setAttribute('fill', 'lime')");
    h.settle();
    assert_eq!(centers(&h), [[0, 255, 0]]);
}

/// The small cases of the differences that the random files showed. The colors are the ones of Chrome.
#[test]
fn the_text_of_an_element_and_display_contents() {
    let g = "g { display: contents; opacity: .5; fill: lime; transform: translate(50px); clip-path: url(#c) }";
    for (css, content, color) in [
        ("g:empty + rect { fill: red }", "<g> </g>R", [0, 0, 0]),
        ("g:empty + rect { fill: red }", "<g><![CDATA[x]]></g>R", [0, 0, 0]),
        ("title:empty + rect { fill: red }", "<title>abc</title>R", [0, 0, 0]),
        ("style:empty + rect { fill: red }", "R", [0, 0, 0]),
        ("g:empty + rect { fill: red }", "<g><!-- --></g>R", [255, 0, 0]),
        ("g:empty + rect { fill: red }", "<g/>R", [255, 0, 0]),
        (g, "<clipPath id='c'><rect width='3' height='3'/></clipPath><g>R</g>", [0, 255, 0]),
        (g, "<g transform='translate(70)'>R</g>", [0, 255, 0]),
        ("svg svg { display: contents }", "<svg>R</svg>", [0, 0, 0]),
        ("use { display: contents }", "<defs><rect id='i' width='20' height='20'/></defs><use href='#i'/>", [0, 0, 0]),
        ("rect { display: contents }", "R", [255; 3]),
        // The transform of the root moves the clip of the image too.
        ("svg { translate: 0 -11px }", "<rect width='20' height='40'/>", [255; 3]),
        ("svg { translate: 0 -11px; overflow: visible }", "<rect width='20' height='40'/>", [255; 3]),
        ("svg { translate: 0 -5px }", "<rect width='20' height='40'/>", [0; 3]),
        ("svg { transform: scale(.4); transform-origin: 0 0; background: lime }", "<rect width='200' height='200'/>", [0, 255, 0]),
        ("a { display: contents }", "<a>R</a>", [255; 3]),
        ("switch { display: contents }", "<switch>R</switch>", [255; 3]),
    ] {
        let h = load("<img src=/a.svg>", &[("/a.svg", file(css, content))]);
        assert_eq!(centers(&h), [color], "{css} {content}");
    }
}

// Random files.

/// Random files with a mix of the features have the colors of Chrome. `svg_css_review/chrome.py` made them.
#[test]
fn random_files_have_the_colors_of_chrome() {
    let cases: Vec<Vec<&str>> = include_str!("svg_css_review/random.txt").lines().filter(|l| !l.starts_with('#')).map(|l| l.rsplitn(3, " | ").collect()).collect();
    let mut wrong = Vec::new();
    for part in cases.chunks(50) {
        let files: Vec<(String, String)> = part.iter().enumerate().map(|(i, c)| (format!("/{i}.svg"), file(c[2], c[1]))).collect();
        let html: String = files.iter().map(|(path, _)| format!("<img src='{path}'>")).collect();
        let h = load(&html, &files.iter().map(|(p, f)| (&**p, f.clone())).collect::<Vec<_>>());
        for (case, got) in part.iter().zip(centers(&h)) {
            let color = case[0].trim_start_matches("rgb(").trim_end_matches(')').split(',').map(|p| p.parse::<u8>().unwrap());
            if got.iter().zip(color).any(|(a, b)| a.abs_diff(b) > 3) {
                wrong.push(format!("{} | {}: {got:?}, not {}", case[2], case[1], case[0]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases are wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

// The names in shadow trees.

/// `filter`, `mask`, and `clip-path` of a box name an element of the tree of the declaration's element. The trees have
/// the same names with other colors.
#[test]
fn a_name_in_a_shadow_tree() {
    let defs = |color: &str| format!("<svg width=0 height=0 style='position:absolute'><filter id=f x=0 y=0 width=1 height=1><feFlood flood-color={color} /></filter></svg>");
    let host = |mode: &str, content: &str, light: &str| format!("<div id=h><template shadowrootmode={mode}>{content}</template>{light}</div>");
    let b = "<style>div, b { display: block; width: 20px; height: 20px; background: blue }</style>";
    for (what, html, color) in [
        ("document", format!("{}{b}<b id=x></b><style>#x {{ filter: url(#f) }}</style>", defs("red")), "red"),
        ("shadow", format!("{}{}", defs("red"), host("open", &format!("{}{b}<b id=x></b><style>#x {{ filter: url(#f) }}</style>", defs("lime")), "")), "lime"),
        ("closed", format!("{}{}", defs("red"), host("closed", &format!("{}{b}<b id=x></b><style>#x {{ filter: url(#f) }}</style>", defs("lime")), "")), "lime"),
        ("only outside", format!("{}{}", defs("red"), host("open", &format!("{b}<b id=x></b><style>#x {{ filter: url(#f) }}</style>"), "")), "none"),
        ("only inside", format!("{b}<b id=x></b><style>#x {{ filter: url(#f) }}</style>{}", host("closed", &defs("lime"), "")), "none"),
        ("before", format!("{}{}", defs("red"), host("open", &format!("{}{b}<b id=x></b><style>#x {{ background: none }} #x::before {{ content: ''; display: block; height: 20px; background: blue; filter: url(#f) }}</style>", defs("lime")), "")), "lime"),
        ("host", format!("{}{b}{}", defs("red"), host("open", &format!("{}<style>:host {{ filter: url(#f) }}</style>", defs("lime")), "")), "red"),
        ("slotted", format!("{}{b}{}", defs("red"), host("open", &format!("{}<style>::slotted(b) {{ filter: url(#f) }}</style><slot></slot>", defs("lime")), "<b></b>")), "red"),
        ("part", format!("{}<style>#h::part(p) {{ filter: url(#f) }}</style>{}", defs("red"), host("open", &format!("{}{b}<b part=p></b>", defs("lime")), "")), "lime"),
        ("slot", format!("{}{b}{}<style>#x {{ filter: url(#f) }}</style>", defs("red"), host("open", &format!("{}<slot></slot>", defs("lime")), "<b id=x></b>")), "red"),
    ] {
        let mut h = load(&html, &[]);
        let shown = filters(&h);
        assert_eq!(shown, if color == "none" { vec![] } else { vec![color] }, "{what}");
        // The same after an update.
        run(&mut h, "document.body.append('x')");
        h.settle();
        assert_eq!(filters(&h), shown, "{what}");
    }
    // An element that goes to another tree takes the names of that tree.
    let mut h = load(&format!("{}{b}<b id=x style='display: block; width: 20px; height: 20px; background: blue; filter: url(#f)'></b>{}", defs("red"), host("open", &defs("lime"), "")), &[]);
    assert_eq!(filters(&h), ["red"]);
    run(&mut h, "x = e('x'); e('h').shadowRoot.append(x)");
    h.settle();
    assert_eq!(filters(&h), ["lime"]);
    run(&mut h, "e('h').shadowRoot.querySelector('filter').remove()");
    h.settle();
    assert_eq!(filters(&h), [""; 0]);
    run(&mut h, "document.body.append(x)");
    h.settle();
    assert_eq!(filters(&h), ["red"]);
}

/// A `mask` and a `clip-path` take the elements of the tree too, in a closed root and after an update. The elements of the
/// document hide the box, and the ones of the shadow tree show it.
#[test]
fn a_mask_and_a_clip_path_in_a_shadow_tree() {
    let defs = |size: u32| {
        format!("<svg width=0 height=0 style='position:absolute'><mask id=m maskUnits=userSpaceOnUse x=0 y=0 width=50 height=50><rect width={size} height={size} fill=white /></mask><clipPath id=c><rect width={size} height={size} /></clipPath></svg>")
    };
    let shows = |h: &Harness| h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Rect { color, .. } if color.b == 255 && color.r == 0)) && !covered(h);
    for property in ["mask: url(#m)", "clip-path: url(#c)"] {
        let b = format!("<b style='display: block; width: 20px; height: 20px; background: blue; {property}'></b>");
        for mode in ["open", "closed"] {
            for (what, outside, inside, light, shown) in [
                ("inside", defs(0), format!("{}{b}", defs(50)), "", true),
                ("outside", defs(50), format!("{}{b}", defs(0)), "", false),
                ("slot", defs(50), format!("{}<slot></slot>", defs(0)), &*b, true),
                ("slot, hidden", defs(0), format!("{}<slot></slot>", defs(50)), &*b, false),
            ] {
                let mut h = load(&format!("{outside}<div><template shadowrootmode={mode}>{inside}</template>{light}</div>"), &[]);
                assert_eq!(shows(&h), shown, "{property} {mode} {what}");
                run(&mut h, "document.body.append('x')");
                h.settle();
                assert_eq!(shows(&h), shown, "{property} {mode} {what}");
            }
        }
    }
}

/// True if a mask of the page has no coverage in its middle.
fn covered(h: &Harness) -> bool {
    h.page.display_list().items.iter().any(|i| {
        let DisplayItem::PushEffect { mask: Some(mask), .. } = i else { return false };
        mask.layers.iter().any(|l| {
            !l.items.iter().any(|i| {
                let DisplayItem::Image { image, .. } = i else { return false };
                h.page.image(*image).is_some_and(|i| i.rgba[((i.height / 2 * i.width + i.width / 2) * 4 + 3) as usize] > 0)
            })
        })
    })
}

/// The flood colors of the SVG filters that the page shows.
fn filters(h: &Harness) -> Vec<&'static str> {
    let text = format!("{:?}", h.page.display_list());
    text.split("Flood(Color { ").skip(1).map(|t| if t.starts_with("r: 255, g: 0") { "red" } else { "lime" }).collect()
}

// The pages of other origins.

/// A file with styles of another origin takes the origin-clean flag of a canvas away, and one of the origin of the page does
/// not. The page learns only the natural size, which comes from the attributes.
#[test]
fn a_canvas_with_a_file_of_another_origin() {
    let mut h = empty();
    let text = file("svg { width: 77px; height: 78px } rect { fill: lime; animation: k 1s infinite } @keyframes k { to { fill: red } }", "R");
    for url in ["http://b.test/a.svg".to_string(), format!("{ORIGIN}/a.svg")] {
        h.net.respond("GET", &url, ScriptedResponse::new(200, "image/svg+xml", text.as_bytes()));
    }
    let html = "<!doctype html><img src='http://b.test/a.svg'><img src='/a.svg'>";
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(html));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    let script = "return [...document.images].map(i => {
        const c = document.createElement('canvas').getContext('2d');
        c.drawImage(i, 0, 0);
        let pixel;
        try { pixel = c.getImageData(5, 5, 1, 1).data.join() } catch (e) { pixel = e.name }
        return [i.naturalWidth, i.naturalHeight, i.width, pixel, document.getAnimations().length].join(' ');
    }).join()";
    assert_eq!(run(&mut h, script), "20 20 20 SecurityError 0,20 20 20 0,255,0,255 0");
}

/// The styles of the files of a frame of another origin hold at most one half of the part of the looks, so the files of the
/// page have room.
#[test]
fn the_looks_of_a_foreign_frame_leave_room_for_the_page() {
    let text = "x ".repeat(40_000);
    let css = format!("@media (width: 1px) {{ g {{ fill: red }} }} svg {{ --a: {text} }} rect {{ --b: var(--a) var(--a); fill: lime }}");
    let heavy = file(&css, &"<rect width='20' height='20'/>".repeat(60));
    let images: String = (0..30).map(|i| format!("<img src=http://portal.test/a.svg width={}>", 20 + i)).collect();
    let mut h = load(&format!("<iframe sandbox srcdoc='{images}' height=100></iframe><img id=i src=/b.svg width=99>"), &[("/a.svg", heavy.clone()), ("/b.svg", heavy)]);
    for _ in 0..30 {
        wait(&mut h, 100.0);
        assert!(h.page.layout_memory().0 <= 80 * MIB, "{}", h.page.layout_memory().0);
    }
    let at = sizes(&h).iter().position(|w| *w == 99).expect("the image of the page");
    assert_eq!(centers(&h)[at], [0, 255, 0]);
}
