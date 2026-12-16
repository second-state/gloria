//! The style sheets of an SVG file that the page shows as an image: the selectors, the cascade, the media queries,
//! and the values. `svg_css/cases.txt` has the cases that need one file and one color.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use gloria::paint::{DisplayItem, Image};

const LIME: [u8; 3] = [0, 255, 0];
const RED: [u8; 3] = [255, 0, 0];

/// An SVG file of 20 by 20 units.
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

fn images(h: &Harness) -> Vec<&Image> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None }).collect()
}

/// The color of a pixel on a white page.
fn px(image: &Image, x: u32, y: u32) -> [u8; 3] {
    let p = &image.rgba[((y * image.width + x) * 4) as usize..][..4];
    let a = p[3] as u32;
    [0, 1, 2].map(|i| ((p[i] as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
}

/// The color at the center of each image of the page.
fn centers(h: &Harness) -> Vec<[u8; 3]> {
    images(h).into_iter().map(|i| px(i, i.width / 2, i.height / 2)).collect()
}

fn color(text: &str) -> [u8; 3] {
    match text {
        "lime" => LIME,
        "red" => RED,
        "white" => [255; 3],
        "black" => [0; 3],
        _ => {
            let parts: Vec<u8> = text.trim_start_matches("rgb(").trim_end_matches(')').split(',').map(|p| p.parse().expect("a number")).collect();
            [parts[0], parts[1], parts[2]]
        }
    }
}

#[test]
fn the_cases_have_the_colors_of_chrome() {
    let cases: Vec<Vec<&str>> = include_str!("svg_css/cases.txt").lines().filter(|l| !l.starts_with('#')).map(|l| l.rsplitn(3, " | ").collect()).collect();
    assert!(cases.len() > 95);
    let files: Vec<(String, String)> = cases.iter().enumerate().map(|(i, c)| (format!("/{i}.svg"), file(c[2], c[1]))).collect();
    let html: String = files.iter().map(|(path, _)| format!("<img src='{path}' alt=''>")).collect();
    let h = load(&html, &files.iter().map(|(p, f)| (&**p, f.clone())).collect::<Vec<_>>());
    let got = centers(&h);
    assert_eq!(got.len(), cases.len());
    let mut wrong = Vec::new();
    for (case, got) in cases.iter().zip(got) {
        if got.iter().zip(color(case[0])).any(|(a, b)| a.abs_diff(b) > 2) {
            wrong.push(format!("{} | {}: {got:?}, not {}", case[2], case[1], case[0]));
        }
    }
    assert!(wrong.is_empty(), "{} cases are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_media_attribute_and_the_type_of_a_style_element() {
    let sheet = |attrs: &str, color: &str| format!("<style {attrs}>rect {{ fill: {color} }}</style>");
    let sheets = [sheet("", "lime"), sheet("media='print'", "red"), sheet("type='text/plain'", "red"), sheet("type='text/css' media='(min-width: 1px)'", "#0f0")].concat();
    let h = load("<img src='/a.svg' alt=''>", &[("/a.svg", format!("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>{sheets}<rect width='20' height='20'/></svg>"))]);
    assert_eq!(centers(&h), [LIME]);
}

#[test]
fn a_media_query_and_a_unit_of_the_viewport_read_the_size_of_the_image() {
    let wide = file("rect { fill: red } @media (min-width: 70px) and (orientation: landscape) { rect { fill: lime } }", "R");
    let line = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><style>line { stroke: lime; stroke-width: 10vw }</style><line y1='14' x2='20' y2='14'/></svg>".to_string();
    let html = "<img src='/a.svg' alt='' width=80 height=40><img src='/a.svg' alt='' width=60 height=40><img src='/a.svg' alt='' width=80 height=90>\
        <div style='width: 80px; height: 40px; background: url(/a.svg) 0 0 / 100% 100%'></div><div style='width: 80px; height: 40px; background: url(/a.svg) 0 0 / 40px 40px'></div>\
        <img src='/b.svg' alt='' width=40 height=40><img src='/b.svg' alt='' width=100 height=100>";
    let mut h = load(html, &[("/a.svg", wide), ("/b.svg", line)]);
    assert_eq!(centers(&h), [LIME, RED, RED, LIME, RED, RED, [255; 3], LIME]);
    // The size changes.
    h.page.eval("document.querySelector('img').width = 50; 0").unwrap();
    h.settle();
    assert_eq!(centers(&h)[0], RED);
}

#[test]
fn the_color_scheme_of_an_element_goes_into_its_image() {
    use gloria::css::sheet::ColorScheme;
    let svg = file("rect { fill: red } @media (prefers-color-scheme: dark) { rect { fill: lime } }", "R");
    let html = "<img src='/a.svg' alt=''><img src='/a.svg' alt='' style='color-scheme: light'><img src='/a.svg' alt='' style='color-scheme: dark'><img src='/a.svg' alt='' style='color-scheme: light dark'>\
        <div style='width: 20px; height: 20px; color-scheme: dark; background: url(/a.svg)'></div>";
    let mut h = load(html, &[("/a.svg", svg.clone())]);
    assert_eq!(centers(&h), [RED, RED, LIME, RED, LIME]);
    h.page.set_color_scheme(ColorScheme::Dark);
    h.settle();
    assert_eq!(centers(&h), [LIME, RED, LIME, LIME, LIME]);
    let mut h = load(&format!("<meta name=color-scheme content=light>{html}"), &[("/a.svg", svg)]);
    h.page.set_color_scheme(ColorScheme::Dark);
    h.settle();
    assert_eq!(centers(&h), [RED, RED, LIME, LIME, LIME]);
}

#[test]
fn the_natural_size_of_a_file_does_not_read_its_sheets() {
    let h = load("<img id=a src='/a.svg' alt=''>", &[("/a.svg", file("svg { width: 50px; height: 5px; padding: 3px }", "R"))]);
    assert_eq!((h.rect("a").width, h.rect("a").height), (20.0, 20.0));
}

#[test]
fn text_transform_changes_the_text_of_a_file() {
    // The host draws a character as a rectangle of 0.5 em by 0.8 em. `\u{df}` in upper case is two letters.
    let text = |css: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>{css}</style><text y='15'>\u{df}</text></svg>");
    let h = load("<img src='/a.svg' alt=''><img src='/b.svg' alt=''>", &[("/a.svg", text("text { text-transform: uppercase }")), ("/b.svg", text("text { }"))]);
    assert_eq!(images(&h).into_iter().map(|i| px(i, 12, 10)).collect::<Vec<_>>(), [[0; 3], [255; 3]]);
}

// The animations.

/// Moves the clock. Returns the time in milliseconds until the next frame that the page wants.
fn wait(h: &mut Harness, ms: f64) -> Option<f64> {
    use gloria::host::Clock;
    h.clock.advance(ms);
    let next = h.settle().next_timer;
    next.map(|t| (t - h.clock.now()).round())
}

/// True for each image that is lime at the point.
fn lime_at(h: &Harness, x: u32, y: u32) -> Vec<bool> {
    images(h).into_iter().map(|i| px(i, x, y) == LIME).collect()
}

const SPIN: &str = "@keyframes spin { to { transform: rotate(360deg) } } rect { fill: lime; animation: spin 1s linear infinite; transform-origin: 10px 10px }";

#[test]
fn a_spinner_turns_in_each_place_for_an_image() {
    let a = file(SPIN, "<rect x='8' width='4' height='10'/>");
    let b = file(&SPIN.replace("10px 10px", "50% 100%; transform-box: fill-box"), "<rect x='8' width='4' height='10'/>");
    let html = "<img src='/a.svg' alt=''><img src='/b.svg' alt=''><div style='width: 20px; height: 20px; background: url(/a.svg)'></div>";
    let mut h = load(html, &[("/a.svg", a), ("/b.svg", b)]);
    for (x, y) in [(10, 3), (16, 10), (10, 16), (3, 10), (10, 3)] {
        assert_eq!(lime_at(&h, x, y), [true; 3], "{x} {y}");
        assert!(lime_at(&h, 19 - x, 19 - y).iter().all(|l| !l));
        assert_eq!(wait(&mut h, 250.0), Some(16.0));
    }
    // A long run keeps the pixels of a small number of images.
    let mut ids = std::collections::HashSet::new();
    for _ in 0..100 {
        wait(&mut h, 16.0);
        ids.extend(h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }));
    }
    let alive = ids.iter().filter(|id| h.page.image(**id).is_some()).count();
    assert!(alive <= 10, "{alive} images");
    // The page sleeps when no image shows, and the animation is at the time of its clock after that.
    let shown = |h: &mut Harness, display: &str| _ = h.page.eval(&format!("document.body.style.display = '{display}'; 0")).unwrap();
    shown(&mut h, "none");
    assert_eq!(wait(&mut h, 0.0), None);
    assert_eq!(wait(&mut h, 10_150.0), None);
    shown(&mut h, "");
    // 1250 + 1600 + 10150 ms are 13 rounds.
    assert_eq!(wait(&mut h, 0.0), Some(16.0));
    assert_eq!(lime_at(&h, 10, 3), [true; 3]);
}

#[test]
fn an_animation_that_ends_lets_the_page_sleep() {
    let css = "@keyframes k { to { fill: lime } } rect { fill: red; animation: k 1s steps(2) 500ms forwards }";
    let mut h = load("<img src='/a.svg' alt=''>", &[("/a.svg", file(css, "R"))]);
    assert_eq!((centers(&h), wait(&mut h, 100.0)), (vec![RED], Some(400.0)));
    assert_eq!((wait(&mut h, 1000.0), centers(&h)), (Some(400.0), vec![[128, 128, 0]]));
    assert_eq!((wait(&mut h, 500.0), centers(&h)), (None, vec![LIME]));
    assert!(!h.page.pump().needs_paint);
}

#[test]
fn an_animation_follows_reduced_motion_and_the_size() {
    let css = "@keyframes k { to { fill: lime } } rect { fill: red } @media (prefers-reduced-motion: no-preference) and (max-width: 50px) { rect { animation: k 1s steps(1, start) infinite } }";
    let html = "<img src='/a.svg' alt=''><img src='/a.svg' alt='' width=80><img src='/a.svg' alt='' width=40>";
    let mut h = load(html, &[("/a.svg", file(css, "R"))]);
    assert_eq!(centers(&h), [LIME, RED, LIME]);
    h.page.set_reduced_motion(true);
    assert_eq!((wait(&mut h, 100.0), centers(&h)), (None, vec![RED; 3]));
    h.page.set_reduced_motion(false);
    assert!(wait(&mut h, 100.0).is_some());
    assert_eq!(centers(&h), [LIME, RED, LIME]);
}

#[test]
fn the_two_kinds_of_animations_run_in_one_file() {
    let css = "@keyframes k { to { fill: lime } } rect { fill: red; animation: k 1s steps(1, end) forwards }";
    let rect = "<rect height='20'><animate attributeName='width' from='0' to='20' dur='2s' fill='freeze'/></rect>";
    let mut h = load("<img src='/a.svg' alt=''>", &[("/a.svg", file(css, rect))]);
    wait(&mut h, 900.0);
    assert_eq!([4, 14].map(|x| px(images(&h)[0], x, 5)), [RED, [255; 3]]);
    wait(&mut h, 600.0);
    assert_eq!([4, 17].map(|x| px(images(&h)[0], x, 5)), [LIME, [255; 3]]);
    wait(&mut h, 600.0);
    assert_eq!((centers(&h), wait(&mut h, 100.0)), (vec![LIME], None));
}

#[test]
fn the_images_of_one_file_have_one_time() {
    let mut h = load("<img src='/a.svg' alt=''><img id=b hidden src='/a.svg' alt='' width=40>", &[("/a.svg", file(SPIN, "<rect x='8' width='4' height='10'/>"))]);
    wait(&mut h, 500.0);
    h.page.eval("document.getElementById('b').hidden = false; 0").unwrap();
    wait(&mut h, 0.0);
    let all = images(&h);
    assert_eq!((px(all[0], 10, 16), px(all[1], 20, 32)), (LIME, LIME));
}

// `shape-rendering`.

/// The shapes of `svg_css/crisp.txt` with `crispEdges` have the pixels of Chrome: `.` is empty, `#` is full, and a digit is a
/// part in tenths. Chrome makes a curve from fewer lines, and it draws a thin line with one pixel for each column: at most
/// three pixels of a shape are different.
#[test]
fn crisp_shapes_have_the_pixels_of_chrome() {
    let lines: Vec<&str> = include_str!("svg_css/crisp.txt").lines().collect();
    let cases: Vec<&[&str]> = lines.chunks(9).collect();
    assert!(cases.len() > 18);
    for kind in ["crispEdges", "optimizeSpeed"] {
        let files: Vec<(String, String)> = cases.iter().enumerate().map(|(i, c)| (format!("/{i}.svg"), format!("<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><g shape-rendering='{kind}'>{}</g></svg>", c[0]))).collect();
        let html: String = (0..cases.len()).map(|i| format!("<img src='/{i}.svg' alt=''>")).collect();
        let h = load(&html, &files.iter().map(|(n, t)| (n.as_str(), t.clone())).collect::<Vec<_>>());
        assert_eq!(images(&h).len(), cases.len());
        let mut wrong = String::new();
        for (i, image) in images(&h).into_iter().enumerate() {
            let alpha = |x: usize, y: usize| image.rgba[(y * 8 + x) * 4 + 3] as f32 / 255.0;
            let case = cases[i];
            let same = |x: usize, y: usize| match case[y + 1].as_bytes()[x] {
                b'.' => alpha(x, y) < 0.04,
                b'#' => alpha(x, y) == 1.0,
                d => (alpha(x, y) * 10.0 - f32::from(d - b'0') - 0.5).abs() < 1.2,
            };
            if (0..64).filter(|n| !same(n % 8, n / 8)).count() > 3 {
                let row = |y: usize| (0..8).map(|x| match alpha(x, y) { 0.0 => '.', 1.0 => '#', a => char::from(b'0' + (a * 10.0) as u8) }).collect::<String>();
                wrong += &format!("{i} {}\n{}\n", case[0], (0..8).map(|y| format!("{} {}\n", case[y + 1], row(y))).collect::<String>());
            }
        }
        assert!(wrong.is_empty(), "{kind}\n{wrong}");
    }
}

#[test]
fn shape_rendering_is_a_property() {
    let mut h = load("<svg shape-rendering=crispEdges width=8 height=8><g id=a><rect id=b x=.5 width=1 height=1 /></g></svg>", &[]);
    let mut eval = |code: &str| h.page.eval(code).unwrap();
    eval("var [a, b] = ['a', 'b'].map((id) => document.getElementById(id)); var of = (e) => getComputedStyle(e).shapeRendering; 0");
    assert_eq!(eval("[of(document.body), of(a), of(b)].join()"), "auto,crispedges,crispedges");
    assert_eq!(eval("['auto', 'OPTIMIZESPEED', 'geometricPrecision', 'optimizeQuality', 'initial'].map((v) => (a.style.shapeRendering = v, of(b))).join()"), "auto,optimizespeed,geometricprecision,geometricprecision,auto");
    assert_eq!(eval("[CSS.supports('shape-rendering', 'crispEdges'), CSS.supports('shape-rendering', 'sharp')].join()"), "true,false");
}

// `outline`.

/// The box of the red pixels of an image: the left, the top, the right, and the bottom side.
fn red_box(image: &Image) -> Option<[usize; 4]> {
    let red = |p: &[u8]| p[3] > 127 && p[0] > 100 && p[1] < 60 && p[2] < 60;
    let w = image.width as usize;
    let found: Vec<(usize, usize)> = image.rgba.chunks(4).enumerate().filter(|(_, p)| red(p)).map(|(i, _)| (i % w, i / w)).collect();
    let (x, y) = (|| found.iter().map(|p| p.0), || found.iter().map(|p| p.1));
    Some([x().min()?, y().min()?, x().max()? + 1, y().max()? + 1])
}

/// The outlines have the boxes of Chrome.
#[test]
fn an_element_of_a_drawing_has_an_outline() {
    let o = "style='outline:4px solid red'";
    let r = "width=40 height=30 fill=silver";
    let cases = [
        (format!("<g {o}><rect x=20.3 y=20.3 {r} /></g>"), [16, 16, 64, 54]),
        (format!("<g {o}><rect x=20.7 y=20.7 {r} /></g>"), [17, 17, 65, 55]),
        (format!("<rect {o} x=20.5 y=20.5 {r} />"), [17, 17, 65, 55]),
        (format!("<g {o}><path d='M20 20L60 50' stroke=black stroke-width=6 /></g>"), [13, 13, 67, 57]),
        (format!("<g {o}><path d='M20 50L40 20L60 50' stroke=black stroke-width=6 fill=none /></g>"), [4, 4, 76, 66]),
        (format!("<g {o} transform='scale(2)'><rect x=10.3 y=10.3 width=20 height=10 /></g>"), [12, 12, 68, 48]),
        (format!("<g {o} opacity=.5><rect x=20 y=20 {r} /></g>"), [16, 16, 64, 54]),
        (format!("<g {o}><rect x=20 y=20 {r} visibility=hidden /><rect x=50 y=50 width=10 height=10 /></g>"), [16, 16, 64, 64]),
        (format!("<g {o} clip-path='url(#c)'><rect x=20 y=20 {r} /></g><clipPath id=c><rect x=10 y=10 width=30 height=80 /></clipPath>"), [16, 16, 44, 54]),
        (format!("<g {o}><g clip-path='url(#c)'><rect x=20 y=20 {r} /></g></g><clipPath id=c><rect x=10 y=10 width=30 height=80 /></clipPath>"), [16, 16, 64, 54]),
        (format!("<svg {o} x=20 y=20 width=40 height=30><rect width=10 height=10 /></svg>"), [16, 16, 34, 34]),
        (format!("<g style='outline:6px double red'><rect x=20 y=20 {r} /></g>"), [14, 14, 66, 56]),
        (format!("<g style='outline:4px dashed red'><rect x=20 y=20 {r} /></g>"), [16, 16, 64, 54]),
        (format!("<g style='outline:4px dotted red'><rect x=20 y=20 {r} /></g>"), [16, 16, 64, 54]),
        (format!("<g {o}><rect x=20 y=20 width=40 height=30 fill=none /></g>"), [16, 16, 64, 54]),
        (format!("<defs><rect id=c x=20 y=20 {r} /></defs><use {o} href='#c' x=5 />"), [21, 16, 69, 54]),
        (format!("<g {o}><rect x=20 y=20 {r} /></g><rect x=10 y=10 width=90 height=30 fill=blue />"), [16, 40, 64, 54]),
        ("<g style='outline:4px solid red;outline-offset:3px'><rect x=20 y=20 width=40 height=30 /></g>".to_string(), [13, 13, 67, 57]),
    ];
    for (content, expected) in cases {
        let h = load(&format!("<svg width=100 height=100>{content}</svg>"), &[]);
        assert_eq!(red_box(images(&h)[0]), Some(expected), "{content}");
    }
    for content in [format!("<g {o}></g>"), format!("<g {o} visibility=hidden><rect x=20 y=20 {r} /></g><circle r=9 />")] {
        let h = load(&format!("<svg width=100 height=100>{content}</svg>"), &[]);
        assert!(images(&h).iter().all(|i| red_box(i).is_none()), "{content}");
    }
    // A file has the same outlines, also around a link in a text.
    let text = "<text x='10' y='50' font-size='20'>T<a>ext</a></text>";
    let h = load("<img src='/a.svg' alt=''><img src='/b.svg' alt=''>", &[("/a.svg", file("rect { outline: 2px solid red; outline-offset: -7px }", "R")), ("/b.svg", file("a { outline: 1px solid red }", text))]);
    assert_eq!(red_box(images(&h)[0]), Some([5, 5, 15, 15]));
}
