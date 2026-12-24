//! The attack tests of a third independent review of the count of the layout limit (docs/browser-design.md, section 9,
//! "The layout limit"): the values that no counter has, the values of the sheets, and the drift of the count.

mod common;

use common::{harness, Harness};
use gloria::dom::DomTree;
use gloria::navigate::PageEvent;

const LIMIT: usize = 1 << 19;

fn limited(html: &str) -> Harness {
    let mut h = harness(html);
    h.page.set_layout_limit(LIMIT);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The URLs of the `PageEvent::OutOfMemory` that the host got.
fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

/// Advances the time of the page by `frames` frames of `ms` milliseconds.
fn run_frames(h: &mut Harness, frames: usize, ms: f64) {
    for _ in 0..frames {
        h.clock.advance(ms);
        h.page.pump();
        h.page.display_list();
    }
}

/// The resident memory of the process in bytes, from `ps`.
fn resident() -> usize {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim_ascii().parse::<usize>().expect("a number") * 1024
}

/// Each style that a style slot of the document or of its shadow trees holds, with the slots of the pseudo-elements.
fn slot_styles(h: &Harness) -> Vec<std::rc::Rc<gloria::style::ComputedStyle>> {
    let dom = h.page.dom();
    let mut out = Vec::new();
    for n in dom.composed_descendants(dom.document()) {
        out.extend(dom.style(n).cloned());
        out.extend(gloria::dom::Pseudo::ALL.iter().filter_map(|p| dom.pseudo_style(n, *p).cloned()));
    }
    out
}

/// The values of a property for the probe: the name of the case, the property, and the body of a function of
/// JavaScript that gives the text of a value with about `n` items for the element `k`. The case `formulas` gives 32
/// properties a formula with 120 parts. A color with a tree has its own test.
const VALUES: &[(&str, &str, &str)] = &[
    ("box-shadow", "box-shadow", "return Array.from({ length: n }, (_, i) => (i + k) + 'px 0 red').join(',')"),
    ("text-shadow", "text-shadow", "return Array.from({ length: n }, (_, i) => (i + k) + 'px 0 red').join(',')"),
    ("filter", "filter", "return 'blur(' + k + 'px) ' + 'blur(1px) '.repeat(n)"),
    ("filter-shadow", "filter", "return 'blur(' + k + 'px) ' + 'drop-shadow(1px 1px red) '.repeat(n)"),
    ("backdrop-filter", "backdrop-filter", "return 'blur(' + k + 'px) ' + 'blur(1px) '.repeat(n)"),
    ("transform", "transform", "return 'translate(' + k + 'px) ' + 'translate(1px) '.repeat(n)"),
    ("transition", "transition", "return Array.from({ length: n }, (_, i) => 'p' + (i + k) + ' 1s').join(',')"),
    ("animation-name", "animation-name", "return Array.from({ length: n }, (_, i) => 'p' + (i + k)).join(',')"),
    ("will-change", "will-change", "return Array.from({ length: n }, (_, i) => 'p' + (i + k)).join(',')"),
    ("font-family", "font-family", "return Array.from({ length: n }, (_, i) => 'p' + (i + k)).join(',')"),
    ("grid-columns", "grid-template-columns", "return k + 'px ' + '1px '.repeat(n)"),
    ("grid-names", "grid-template-columns", "return k + 'px ' + '[a b c d] 1px '.repeat(n / 4)"),
    ("grid-areas", "grid-template-areas", "return Array.from({ length: 50 }, (_, i) => '\"' + Array.from({ length: n / 50 }, (_, j) => 'a' + (i * 1000 + j + k)).join(' ') + '\"').join(' ')"),
    ("background-layers", "background-image", "return Array.from({ length: n }, (_, i) => 'linear-gradient(red ' + (i + k) + 'px, blue)').join(',')"),
    ("gradient-stops", "background-image", "return 'linear-gradient(' + Array.from({ length: n }, (_, i) => 'red ' + (i + k) + 'px').join(',') + ')'"),
    ("background-position", "background-position", "return Array.from({ length: n }, (_, i) => (i + k) + 'px 1px').join(',')"),
    ("clip-path", "clip-path", "return 'polygon(' + Array.from({ length: n }, (_, i) => (i + k) + 'px 1px').join(',') + ')'"),
    ("shape-outside", "shape-outside", "return 'polygon(' + Array.from({ length: n }, (_, i) => (i + k) + 'px 1px').join(',') + ')'"),
    ("offset-path", "offset-path", "return 'path(\"M' + k + ' 0' + ' L1 1'.repeat(n) + '\")'"),
    ("offset-polygon", "offset-path", "return 'polygon(' + Array.from({ length: n }, (_, i) => (i + k) + 'px 1px').join(',') + ')'"),
    ("clip-path-path", "clip-path", "return 'path(\"M' + k + ' 0' + ' L1 1'.repeat(n) + '\")'"),
    ("d", "d", "return 'path(\"M' + k + ' 0' + ' L1 1'.repeat(n) + '\")'"),
    ("content", "content", "return Array.from({ length: n }, (_, i) => '\"' + (i + k) + '\"').join(' ')"),
    ("content-text", "content", "return '\"' + k + 'x'.repeat(n * 16) + '\"'"),
    ("counter-reset", "counter-reset", "return Array.from({ length: n }, (_, i) => 'c' + (i + k) + ' 1').join(' ')"),
    ("counter-increment", "counter-increment", "return Array.from({ length: n }, (_, i) => 'c' + (i + k) + ' 1').join(' ')"),
    ("quotes", "quotes", "return Array.from({ length: n }, (_, i) => '\"' + (i + k) + '\" \"b\"').join(' ')"),
    ("font-features", "font-feature-settings", "return Array.from({ length: n }, (_, i) => '\"' + String(1000 + (i + k) % 9000) + '\" 1').join(',')"),
    ("font-variations", "font-variation-settings", "return Array.from({ length: n }, (_, i) => '\"' + String(1000 + (i + k) % 9000) + '\" 1').join(',')"),
    ("custom", "--big", "return k + 'x'.repeat(n * 16)"),
    ("linear-easing", "transition-timing-function", "return 'linear(' + Array.from({ length: n }, (_, i) => ((i + k) % 7) / 7).join(',') + ')'"),
    ("easing-list", "transition-timing-function", "return Array.from({ length: n }, (_, i) => 'steps(' + (i + k + 1) + ')').join(',')"),
    ("mask-layers", "mask-image", "return Array.from({ length: n }, (_, i) => 'linear-gradient(red ' + (i + k) + 'px, blue)').join(',')"),
    ("border-image", "border-image-source", "return 'linear-gradient(' + Array.from({ length: n }, (_, i) => 'red ' + (i + k) + 'px').join(',') + ')'"),
    ("mask-box-image", "-webkit-mask-box-image", "return 'linear-gradient(' + Array.from({ length: n }, (_, i) => 'red ' + (i + k) + 'px').join(',') + ')'"),
    ("box-reflect", "-webkit-box-reflect", "return 'below 0 linear-gradient(' + Array.from({ length: n }, (_, i) => 'red ' + (i + k) + 'px').join(',') + ')'"),
    ("image-set", "background-image", "return 'image-set(' + Array.from({ length: n }, (_, i) => '\"i' + (i + k) + '.png\" ' + (i + 1) + 'x').join(',') + ')'"),
    ("list-image-set", "list-style-image", "return 'image-set(' + Array.from({ length: n }, (_, i) => '\"i' + (i + k) + '.png\" ' + (i + 1) + 'x').join(',') + ')'"),
    ("anchor-name", "anchor-name", "return Array.from({ length: n }, (_, i) => '--a' + (i + k)).join(',')"),
    ("container-name", "container-name", "return Array.from({ length: n }, (_, i) => 'c' + (i + k)).join(' ')"),
    ("try-fallbacks", "position-try-fallbacks", "return Array.from({ length: n }, (_, i) => '--a' + (i + k)).join(',')"),
    ("list-style-string", "list-style-type", "return '\"' + k + 'x'.repeat(n * 16) + '\"'"),
    ("symbols", "list-style-type", "return 'symbols(' + Array.from({ length: n }, (_, i) => '\"' + (i + k) + '\"').join(' ') + ')'"),
    ("emphasis", "text-emphasis-style", "return '\"' + k + 'x'.repeat(n * 16) + '\"'"),
    ("hyphenate-character", "hyphenate-character", "return '\"' + k + 'x'.repeat(n * 16) + '\"'"),
    ("grid-area", "grid-area", "return 'a' + k + 'x'.repeat(n * 16)"),
    ("animation-duration", "animation-duration", "return Array.from({ length: n }, (_, i) => (i + k) + 's').join(',')"),
    ("border-shape", "border-shape", "return 'polygon(' + Array.from({ length: n }, (_, i) => (i + k) + 'px 1px').join(',') + ')'"),
    ("formulas", "text-indent", "const f = 'min(' + Array.from({ length: 60 }, (_, i) => (i + 1) + '% + ' + (i + k) + 'px').join(',') + ')'; return f + ';' + ['height','min-width','min-height','max-width','max-height','margin','padding','inset','gap','border-width','outline-offset','text-indent','letter-spacing','word-spacing','flex-basis','border-radius','scroll-margin','scroll-padding','line-height','font-size','translate','background-size','background-position','perspective','column-width','outline-width','border-spacing','vertical-align','transform-origin','object-position','mask-position'].map(p => p + ':' + f).join(';')"),
];

/// One run of the probe in a process of its own: the environment names the case. It prints the growth of the
/// resident memory and of the count for 200 elements with a value of 2000 items each. Without the name of a case, the
/// test does nothing.
#[test]
fn probe_child() {
    let Ok(case) = std::env::var("REVIEW3_CASE") else { return };
    let mode = std::env::var("REVIEW3_MODE").unwrap_or_default();
    let (_, prop, body) = VALUES.iter().find(|v| v.0 == case).expect("a case");
    let mut h = harness("<!doctype html><style>body { visibility: hidden } i { display: block; position: absolute }</style><body></body>");
    h.page.set_layout_limit(8 << 30);
    h.page.set_heap_limit(8 << 30);
    h.page.display_list();
    let (rss, count) = (resident(), h.page.layout_memory().0);
    let set = match &*mode {
        // The text of the value is in the heap, and no parser reads it.
        "data" => "e.setAttribute('data-v', PROP + ': ' + value(N, k));",
        // The cascade parses the declaration of the attribute for the element.
        _ => "e.setAttribute('style', PROP + ': ' + value(N, k));",
    };
    let script = format!("const PROP = '{prop}', N = 2000; function value(n, k) {{ {body} }} for (let k = 0; k < 200; k++) {{ const e = document.createElement('i'); {set} document.body.appendChild(e); }} 0");
    eval(&mut h, &script);
    run_frames(&mut h, 2, 20.0);
    let value = eval(&mut h, &format!("getComputedStyle(document.querySelector('i')).getPropertyValue('{prop}').length"));
    h.page.gc();
    let (rss, count) = (resident().saturating_sub(rss), h.page.layout_memory().0.saturating_sub(count));
    println!("REVIEW3 {rss} {count} {value} {}", ends(&mut h).len());
}

/// Runs one case of the probe in a new process. Returns the growth of the resident memory, the growth of the count,
/// and the length of the computed value.
fn probe(case: &str, mode: &str) -> (usize, usize, usize) {
    let exe = std::env::current_exe().expect("the path of the test");
    let out = std::process::Command::new(exe).args(["--exact", "probe_child", "--nocapture", "--test-threads=1"]).env("REVIEW3_CASE", case).env("REVIEW3_MODE", mode).output().expect("a run");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().find_map(|l| l.split("REVIEW3 ").nth(1)).unwrap_or_else(|| panic!("{case} {mode}: {text} {}", String::from_utf8_lossy(&out.stderr)));
    let n: Vec<usize> = line.split(' ').map(|n| n.parse().expect("a number")).collect();
    (n[0], n[1], n[2])
}

/// Each property with a list, a text, or a formula: 200 elements get a value with 2000 items in the `style` attribute.
/// The count grows as the process grows. The process without the styles is a run with the same text in another
/// attribute. The numbers of the process are not exact: the test fails only if the process grew by more than two times
/// the count and 8 MiB.
#[test]
fn the_count_follows_the_memory_of_each_property_with_a_list() {
    // The resident memory of a debug build and of a run with a collection at each safepoint tells nothing.
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut failed = Vec::new();
    for (case, _, _) in VALUES {
        let (base, with) = (probe(case, "data"), probe(case, "style"));
        let (mut real, counted) = (with.0.saturating_sub(base.0), with.1.saturating_sub(base.1));
        // The resident memory of a process changes with the load of the machine: a case fails only if three
        // measurements are above the bound.
        for _ in 0..2 {
            if real > 2 * counted + (8 << 20) {
                real = real.min(probe(case, "style").0.saturating_sub(probe(case, "data").0));
            }
        }
        eprintln!("{case:20} the process grew by {:7} KiB, the count by {:7} KiB, the computed value has {} bytes", real >> 10, counted >> 10, with.2);
        // The computed value of `transform` is a matrix.
        if with.2 < 500 && *case != "transform" {
            failed.push(format!("{case}: the computed value has {} bytes: the case tests nothing", with.2));
        }
        if real > 2 * counted + (8 << 20) {
            failed.push(format!("{case}: the process grew by {real} bytes, and the count grew by {counted} bytes"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The bytes of the texts of the custom property `name` that the style slots hold: each text counts one time.
fn texts(h: &Harness, name: &str) -> usize {
    let mut seen = std::collections::HashMap::new();
    for s in slot_styles(h) {
        if let Some(text) = s.custom.get(name) {
            seen.insert(text.address(), text.len());
        }
    }
    seen.values().sum()
}

/// A color with `currentColor` in it stays a tree until its use (`CssColor::Expr`). The tree has no count. A rule
/// with `var()` gives each element a tree of its own, and the text of the tree is one time in the document.
#[test]
fn the_tree_of_a_color_of_each_element_counts() {
    // 40 elements hold 40 trees of 16 383 nodes each: the trees count, and they do not fit in the limit.
    let mut h = harness("<!doctype html><style id=s>body { visibility: hidden } i { display: block }</style><body></body>");
    h.page.set_layout_limit(2 << 20);
    eval(&mut h, "function t(d) { return d == 0 ? 'currentColor' : 'color-mix(in srgb, ' + t(d - 1) + ', ' + t(d - 1) + ')'; } var tree = t(13); document.getElementById('s').textContent += ':root { --c: ' + tree + ' } i { background-color: var(--c) }'; tree.length");
    run_frames(&mut h, 2, 20.0);
    let (rss, count) = (resident(), h.page.layout_memory().0);
    eval(&mut h, "for (let k = 0; k < 40; k++) document.body.appendChild(document.createElement('i')); 0");
    run_frames(&mut h, 2, 20.0);
    let (grown, counted, found) = (resident().saturating_sub(rss), h.page.layout_memory().0.saturating_sub(count), ends(&mut h));
    eprintln!("color trees: the process grew by {grown} bytes, the count grew by {counted} bytes, refusals {found:?}");
    assert!(!found.is_empty() || grown < 4 * counted + (8 << 20), "40 elements with a tree of a color made the process larger by {grown} bytes, the count grew by {counted} bytes, the limit is 2 097 152, and the page did not refuse the document");
}

/// The text of a custom property of a `style` attribute is a string of the declaration that the cascade parsed for
/// the element: no sheet has it. The map of a child that keeps its style keeps the string of an old parse.
#[test]
fn the_texts_of_a_style_attribute_count_after_the_attribute_changed() {
    // 40 children hold 40 texts of 100 000 bytes of 40 parses of one attribute: each text counts while a map has it.
    let mut h = limited(&format!("<!doctype html><style>body {{ visibility: hidden }} .c {{ --k: 0 }}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    eval(&mut h, "var big = 'x'.repeat(100000), p = document.getElementById('p'); 0");
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("p.setAttribute('style', '--y: ' + big + '; --k: ' + ({round} + 1)); 0"));
        h.page.display_list();
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].style.setProperty('--q', {round}); 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    found.extend(ends(&mut h));
    let (real, count) = (texts(&h, "--y"), h.page.layout_memory().0);
    eprintln!("attribute texts: real {real}, count {count}, refusals {found:?}");
    // The attribute has one text of 100 000 bytes.
    assert!(!found.is_empty() || count + 200_000 >= real, "the maps hold {real} bytes of texts, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// The same with a rule of a sheet: a script gives the `style` element another text in each round, so each round
/// has a new sheet, and the old sheet goes away. The maps of the children keep the strings of the old sheets.
#[test]
fn the_texts_of_a_sheet_count_after_the_sheet_went_away() {
    // 40 children hold 40 texts of 100 000 bytes of 40 sheets that are gone: each text counts while a map has it.
    let mut h = limited(&format!("<!doctype html><style>body {{ visibility: hidden }} .c {{ --k: 0 }}</style><style id=s></style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    eval(&mut h, "var big = 'x'.repeat(100000), s = document.getElementById('s'); 0");
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("s.textContent = '#p {{ --y: ' + big + '; --k: ' + ({round} + 1) + ' }}'; 0"));
        h.page.display_list();
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].style.setProperty('--q', {round}); 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    found.extend(ends(&mut h));
    let (real, count) = (texts(&h, "--y"), h.page.layout_memory().0);
    eprintln!("sheet texts: real {real}, count {count}, refusals {found:?}");
    // The sheet of now has one text of 100 000 bytes.
    assert!(!found.is_empty() || count + 200_000 >= real, "the maps hold {real} bytes of texts, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// The same with the name of a custom property: the name is a string of the declaration too, and the map of a child
/// keeps the name of an old parse.
#[test]
fn the_names_of_a_style_attribute_count_after_the_attribute_changed() {
    let mut h = limited(&format!("<!doctype html><style>body {{ visibility: hidden }} .c {{ --k: 0 }}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    eval(&mut h, "var big = 'x'.repeat(100000), p = document.getElementById('p'); 0");
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("p.setAttribute('style', '--y' + big + ': 1; --k: ' + ({round} + 1)); 0"));
        h.page.display_list();
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].style.setProperty('--q', {round}); 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    found.extend(ends(&mut h));
    let mut seen = std::collections::HashMap::new();
    for s in slot_styles(&h) {
        for name in s.custom.keys().filter(|n| n.len() > 1000) {
            seen.insert(name.as_ptr() as usize, name.len());
        }
    }
    let (real, count) = (seen.values().sum::<usize>(), h.page.layout_memory().0);
    eprintln!("attribute names: real {real}, count {count}, refusals {found:?}");
    // The attribute has one name of 100 000 bytes.
    assert!(!found.is_empty() || count + 200_000 >= real, "the maps hold {real} bytes of names, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// Runs the test `name` alone in a new process, and returns false in the first process: the resident memory of a
/// process that runs the other tests at the same time tells nothing about one test.
fn alone(name: &str) -> bool {
    if std::env::var("REVIEW3_ALONE").as_deref() == Ok(name) {
        return true;
    }
    let exe = std::env::current_exe().expect("the path of the test");
    let out = std::process::Command::new(exe).args(["--exact", name, "--nocapture", "--test-threads=1"]).env("REVIEW3_ALONE", name).output().expect("a run");
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}", &errors[errors.len().saturating_sub(2000)..]);
    false
}

/// The font of a 2D context keeps the list of its families. The text of `font` has no limit, and one string of a
/// script gives each context a list of its own.
#[test]
fn the_families_of_the_font_of_a_context_have_a_limit() {
    if !alone("the_families_of_the_font_of_a_context_have_a_limit") {
        return;
    }
    // A font text of 10 000 families is above the limit of the text of `font`: the contexts keep their font.
    let mut h = limited("<!doctype html><body></body>");
    eval(&mut h, "var held = [], font = '10px ' + Array.from({ length: 10000 }, (_, i) => 'f' + i).join(','); 0");
    h.page.gc();
    let (rss, heap) = (resident(), h.page.heap_memory().bytes);
    eval(&mut h, "for (let k = 0; k < 100; k++) { const c = document.createElement('canvas').getContext('2d'); c.font = font; held.push(c); } held[0].font.length");
    h.page.gc();
    let (grown, heap, count, canvas) = (resident().saturating_sub(rss), h.page.heap_memory().bytes.saturating_sub(heap), h.page.layout_memory().0, h.page.canvas_memory());
    eprintln!("canvas fonts: the process grew by {grown} bytes, the heap by {heap}, the layout count is {count}, the canvas count is {canvas}");
    assert!(grown < 4 * (heap + count + canvas) + (16 << 20), "100 contexts with a font of 10 000 families made the process larger by {grown} bytes; the heap grew by {heap} bytes, the layout count is {count}, and the canvas count is {canvas}");
}

/// `save()` keeps a copy of the state, and the state has the text of the font.
#[test]
fn the_states_of_a_context_do_not_each_hold_the_text_of_the_font() {
    if !alone("the_states_of_a_context_do_not_each_hold_the_text_of_the_font") {
        return;
    }
    // The states of a context share the font, and a font text of 200 000 bytes is above the limit.
    let mut h = limited("<!doctype html><body></body>");
    eval(&mut h, "var held = [], font = '10px ' + 'f'.repeat(200000); 0");
    h.page.gc();
    let (rss, heap) = (resident(), h.page.heap_memory().bytes);
    eval(&mut h, "const c = document.createElement('canvas').getContext('2d'); c.font = font; held.push(c); for (let k = 0; k < 1000; k++) c.save(); c.font.length");
    h.page.gc();
    let (grown, heap, count, canvas) = (resident().saturating_sub(rss), h.page.heap_memory().bytes.saturating_sub(heap), h.page.layout_memory().0, h.page.canvas_memory());
    eprintln!("canvas states: the process grew by {grown} bytes, the heap by {heap}, the layout count is {count}, the canvas count is {canvas}");
    assert!(grown < 4 * (heap + count + canvas) + (16 << 20), "1000 states of a context with a font text of 200 000 bytes made the process larger by {grown} bytes; the heap grew by {heap} bytes, the layout count is {count}, and the canvas count is {canvas}");
}

/// A page adds a frame with a document of its origin, shows it, and removes it, 60 times. The styles of a removed
/// frame are garbage of the heap. The limit is 3/2 of the largest count of one round.
#[test]
fn the_styles_of_removed_frames_do_not_end_the_document() {
    // The styles of a removed frame go away with the frame, not at the next collection of the heap.
    let run = |limit: Option<usize>| {
        let mut h = harness("<!doctype html><body><p>text</p></body>");
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        let (mut counts, mut found) = (Vec::new(), Vec::new());
        for round in 0..60 {
            eval(&mut h, &format!("var f = document.createElement('iframe'); f.srcdoc = '<!doctype html>' + '<p class=a{round}>text</p>'.repeat(300); document.body.appendChild(f); 0"));
            run_frames(&mut h, 3, 20.0);
            counts.push(h.page.layout_memory().0);
            eval(&mut h, "f.remove(); f = null; 0");
            run_frames(&mut h, 2, 20.0);
            counts.push(h.page.layout_memory().0);
            found.extend(ends(&mut h));
        }
        (counts, found)
    };
    let (counts, found) = run(None);
    assert_eq!(found, [""; 0]);
    let first = counts[0];
    let max = counts.iter().copied().max().unwrap();
    eprintln!("removed frames: one frame {first}, after its removal {}, the largest count {max}, the last counts {:?}", counts[1], &counts[counts.len() - 4..]);
    let (limited, found) = run(Some(first * 3 / 2));
    assert!(found.is_empty(), "a page that shows one frame at a time counts {first} bytes with one frame; with a limit of {} it got {} refusals, and its counts were {:?}", first * 3 / 2, found.len(), &limited[..limited.len().min(12)]);
}

/// A script keeps the documents of 20 frames that it removed. No code reads the styles of such a document, as no
/// code reads the style of a node that left its document.
#[test]
fn the_document_of_a_removed_frame_that_a_script_keeps_has_no_styles() {
    // A kept document of a removed frame holds no styles (626 000 bytes for 300 paragraphs before).
    let mut h = harness("<!doctype html><body><p>text</p></body>");
    eval(&mut h, "var kept = []; 0");
    run_frames(&mut h, 2, 20.0);
    let first = h.page.layout_memory().0;
    let mut one = 0;
    for _ in 0..20 {
        eval(&mut h, "var f = document.createElement('iframe'); f.srcdoc = '<!doctype html>' + '<p>text</p>'.repeat(300); document.body.appendChild(f); 0");
        run_frames(&mut h, 3, 20.0);
        if one == 0 {
            one = h.page.layout_memory().0;
        }
        eval(&mut h, "kept.push(f.contentDocument); f.remove(); f = null; 0");
        run_frames(&mut h, 2, 20.0);
        h.page.gc();
    }
    run_frames(&mut h, 2, 20.0);
    let after = h.page.layout_memory().0;
    eprintln!("kept documents of removed frames: the page counts {first} bytes at the start, at most {one} with one frame, and {after} with no frame and 20 kept documents");
    assert!(after < first + one / 4, "the page counts {first} bytes without a frame and at most {one} bytes with one frame; after 20 frames that it removed and whose documents a script keeps, it counts {after} bytes with no frame");
}

/// An element with an effect goes to another document, and no script keeps it. The animator of the first document
/// keeps nothing for it.
#[test]
fn the_effects_of_an_element_that_went_to_another_document_go_away() {
    // An effect of the first document keeps its target, and the target has no style after its frame went away.
    let mut failed = Vec::new();
    for (name, to) in [("a frame", "f.contentDocument.body"), ("a document of a script", "document.implementation.createHTMLDocument('').body"), ("the content of a template", "document.createElement('template').content")] {
        let mut h = harness("<!doctype html><body><div id=w></div></body>");
        eval(&mut h, "var w = document.getElementById('w'); 0");
        run_frames(&mut h, 2, 20.0);
        let first = h.page.layout_memory().0;
        let mut counts = Vec::new();
        for _ in 0..50 {
            eval(&mut h, "var f = document.createElement('iframe'); f.srcdoc = '<!doctype html><p>frame</p>'; document.body.appendChild(f); 0");
            run_frames(&mut h, 2, 20.0);
            eval(&mut h, &format!("var e = document.createElement('div'); w.appendChild(e); e.animate([{{ opacity: 0 }}, {{ opacity: 1 }}], {{ duration: 1e6, fill: 'both' }}); {to}.appendChild(e); e = null; 0"));
            run_frames(&mut h, 2, 20.0);
            eval(&mut h, "f.remove(); f = null; 0");
            run_frames(&mut h, 2, 20.0);
            h.page.gc();
            run_frames(&mut h, 2, 20.0);
            counts.push(h.page.layout_memory().0);
        }
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        eprintln!("an element with an effect goes to {name}: the page counts {first} bytes at the start, {} after 1 round, {} after 50 rounds", counts[0], counts[49]);
        if counts[49] > first + 512 {
            failed.push(format!("an element with an effect goes to {name}: the page counts {first} bytes at the start, {} after 1 round, and {} after 50 rounds", counts[0], counts[49]));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *seed >> 33
}

const MIX: &str = "<!doctype html><style>\
    @property --len { syntax: '<length>'; inherits: false; initial-value: 0px } \
    :root { --gap: 4px; --tint: color-mix(in srgb, currentColor, red) } body { margin: 0 } \
    @keyframes fade { from { opacity: 0.2; text-shadow: 1px 1px red, 2px 2px blue } to { opacity: 1 } } \
    .a { color: var(--tint); padding: var(--gap); transition: opacity 0.2s, --len 0.2s, margin-left 0.2s } .a.on { opacity: 0.5; --len: 9px; margin-left: var(--len); box-shadow: 0 0 1px red, 1px 1px 2px blue } \
    .b { animation: fade 0.5s infinite alternate; font-family: a, b, c } .c { writing-mode: vertical-rl; zoom: 1.5 } .d::before { content: 'x' attr(class); color: var(--tint) } \
    .e::first-line { color: red } .f { display: none } .g { container-type: inline-size } @container (min-width: 50px) { .g > * { text-indent: 2px } } \
    ::selection { background: yellow } ::highlight(h) { color: green } [popover] { padding: var(--gap) } \
    </style><style id=dyn></style><body><div id=w></div></body>";

const MIX_SETUP: &str = "var w = document.getElementById('w'), dyn = document.getElementById('dyn'), anims = [], frames = [], hosts = [], sheets = [], kept = []; \
    function list(n, k) { return Array.from({ length: n }, (_, i) => (i + k) + 'px 0 red').join(','); } \
    function pick(r) { return w.children.length ? w.children[r % w.children.length] : null; } \
    const ops = [ \
      r => { const e = document.createElement(['div', 'p', 'details', 'fieldset', 'span'][r % 5]); e.className = 'abcdefg'[r % 7] + ' ' + 'abcdefg'[(r >> 3) % 7]; e.innerHTML = '<span>text ' + r + '</span><i>i</i>' + (r % 4 ? '' : '<summary>s</summary><input value=v>'); w.appendChild(e); if (w.children.length > 40) w.firstChild.remove(); }, \
      r => { const e = pick(r); if (e) e.classList.toggle('on'); }, \
      r => { const e = pick(r); if (e) e.setAttribute('style', r % 3 ? 'text-shadow: ' + list(r % 50 + 1, r) : '--k: ' + r + '; margin-top: var(--k)px'); }, \
      r => { const e = pick(r); if (e) { anims.push(e.animate([{ opacity: 0, textShadow: list(r % 30 + 1, r) }, { opacity: 1, transform: 'rotate(' + r + 'deg)' }], { duration: 100 + r % 900, fill: ['none', 'both', 'forwards'][r % 3] })); if (anims.length > 20) anims.shift().cancel(); } }, \
      r => { const a = anims[r % (anims.length || 1)]; if (a) { try { [() => a.cancel(), () => a.finish(), () => a.commitStyles(), () => a.pause(), () => a.effect.setKeyframes([{ boxShadow: list(r % 20 + 1, r) }, { boxShadow: 'none' }]), () => a.reverse()][r % 6](); } catch (e) {} } }, \
      r => { const e = document.createElement('section'); e.attachShadow({ mode: 'open' }).innerHTML = '<style>:host { color: red; --in: ' + r + ' } b { text-shadow: ' + list(r % 9 + 1, r) + ' }</style><b><slot></slot></b>'; e.textContent = 'slotted'; w.appendChild(e); hosts.push(e); if (hosts.length > 4) hosts.shift().remove(); }, \
      r => { const s = new CSSStyleSheet(); s.replaceSync('.a { letter-spacing: ' + r % 5 + 'px; filter: blur(' + r % 3 + 'px) }'); sheets.push(s); if (sheets.length > 3) sheets.shift(); document.adoptedStyleSheets = r % 4 ? sheets : []; }, \
      r => { const s = dyn.sheet; if (r % 3 && s.cssRules.length < 12) s.insertRule('.a:nth-child(' + (r % 7 + 1) + ') { text-shadow: ' + list(r % 40 + 1, r) + ' }', 0); else if (s.cssRules.length) s.deleteRule(r % s.cssRules.length); }, \
      r => { const f = document.createElement('iframe'); f.srcdoc = '<!doctype html><style>p { color: color-mix(in srgb, currentColor, blue); text-shadow: ' + list(r % 9 + 1, r) + ' }</style><p>frame ' + r + '</p><p id=q>q</p>'; document.body.appendChild(f); frames.push(f); if (frames.length > 2) frames.shift().remove(); }, \
      r => { const f = frames[r % (frames.length || 1)], e = pick(r); const d = f && f.contentDocument; if (d && d.body && e) { if (r % 2) { if (!e.getAnimations({ subtree: true }).length && !e.matches('.b, .a')) d.body.appendChild(e); } else { const q = d.getElementById('q'); if (q) w.appendChild(document.importNode(q, true)); } if (w.children.length > 40) w.firstChild.remove(); } }, \
      r => { const e = pick(r); if (e) { e.classList.toggle('f'); let n = 0; for (const c of e.querySelectorAll('*')) n += getComputedStyle(c).color.length + getComputedStyle(c, '::before').content.length; } }, \
      r => { document.documentElement.style.setProperty('--gap', r % 9 + 'px'); if (r % 5 == 0) document.documentElement.style.setProperty('--tint', 'color-mix(in srgb, currentColor, rgb(' + r % 255 + ' 0 0))'); }, \
      r => { const e = pick(r); if (e) { e.classList.toggle('c'); e.classList.toggle('g'); } }, \
      r => { const e = pick(r); if (e) kept.push(getComputedStyle(e, ['::before', '::after', '::marker', '::first-line'][r % 4]).color); if (kept.length > 50) kept.length = 0; }, \
      r => { const d = new DOMParser().parseFromString('<p style=\"text-shadow: ' + list(5, r) + '\">x</p>', 'text/html'); kept.push(d); const t = document.createElement('template'); t.innerHTML = '<p class=a>t</p>'; w.appendChild(t.content.cloneNode(true)); if (w.children.length > 40) w.firstChild.remove(); }, \
      r => { const e = pick(r); if (e && e.matches('details')) e.open = !e.open; else if (e) { e.popover = 'auto'; try { e.matches(':popover-open') ? e.hidePopover() : e.showPopover(); } catch (x) {} } }, \
      r => { const e = pick(r); if (e) { const p = e.parentNode; e.remove(); kept.push(e); if (r % 2) p.appendChild(e); } }, \
      r => { dyn.textContent = r % 4 ? '.a { --y: ' + 'y'.repeat(r % 300) + '; outline: ' + r % 3 + 'px solid } .b { text-shadow: ' + list(r % 60 + 1, r) + ' }' : ''; }, \
      r => { const e = pick(r); if (e) { const g = new Range(); g.selectNodeContents(e); if (r % 2) { getSelection().removeAllRanges(); getSelection().addRange(g); } else CSS.highlights.set('h', new Highlight(g)); } }, \
      r => { const c = document.createElement('canvas'); const x = c.getContext('2d'); const e = pick(r); if (e && r % 2) e.appendChild(c); x.font = '2em a' + r; x.fillText('t', 1, 9); }, \
    ]; \
    function clean() { for (const a of document.getAnimations()) a.cancel(); anims = []; kept = []; for (const f of frames) f.remove(); frames = []; hosts = []; sheets = []; document.adoptedStyleSheets = []; \
      getSelection().removeAllRanges(); CSS.highlights.clear(); dyn.textContent = ''; while (dyn.sheet.cssRules.length) dyn.sheet.deleteRule(0); document.documentElement.removeAttribute('style'); } 0";

/// 2000 rounds of random operations on a page with frames, shadow trees, sheets of scripts, effects, and reads of
/// styles. The count does not drift: after the rounds and a clean, the page counts what a new page with the same
/// document counts, and the empty document counts what a new empty document counts.
#[test]
fn random_operations_do_not_move_the_count() {
    let mut h = harness(MIX);
    eval(&mut h, MIX_SETUP);
    let mut seed = 20261224;
    let (mut counts, mut found) = (Vec::new(), Vec::new());
    for round in 0..2000 {
        let r = next(&mut seed);
        // An element that came from a frame has the functions of the realm of the frame: they throw after the frame went away.
        eval(&mut h, &format!("try {{ ops[{} % ops.length]({}); }} catch (e) {{}} 0", r >> 8, r & 0xffff));
        run_frames(&mut h, 1, 16.0 + (r % 3) as f64 * 40.0);
        counts.push(h.page.layout_memory().0);
        found.extend(ends(&mut h));
        if round % 250 == 249 {
            h.page.check_incremental().unwrap_or_else(|e| panic!("round {round}: {}", &e[..e.len().min(600)]));
        }
    }
    assert_eq!(found, [""; 0]);
    let part = |r: std::ops::Range<usize>| (counts[r.clone()].iter().copied().min().unwrap(), counts[r].iter().copied().max().unwrap());
    eprintln!("random operations: rounds 200..500 held {:?} bytes, rounds 1700..2000 held {:?}", part(200..500), part(1700..2000));
    assert!(part(1700..2000).1 < 2 * part(200..500).1, "the rounds 200..500 held {:?} bytes, and the rounds 1700..2000 held {:?}", part(200..500), part(1700..2000));
    eval(&mut h, "clean(); 0");
    run_frames(&mut h, 4, 300.0);
    h.page.gc();
    eval(&mut h, "document.body.appendChild(document.createElement('b')).remove(); 0");
    run_frames(&mut h, 2, 100.0);
    h.page.check_incremental().unwrap_or_else(|e| panic!("{}", &e[..e.len().min(600)]));
    let after = h.page.layout_memory().0;
    // A shadow tree, an open popover, and the value of a control are not in the text of the document.
    eval(&mut h, "for (const e of [...w.children]) if (e.shadowRoot || e.matches('[popover], section') || e.querySelector('input, canvas')) e.remove(); 0");
    run_frames(&mut h, 2, 100.0);
    h.page.gc();
    eval(&mut h, "document.body.appendChild(document.createElement('b')).remove(); 0");
    run_frames(&mut h, 2, 100.0);
    let plain = h.page.layout_memory().0;
    let html = eval(&mut h, "document.documentElement.outerHTML");
    let mut fresh = harness(&format!("<!doctype html>{html}"));
    run_frames(&mut fresh, 2, 100.0);
    let new = fresh.page.layout_memory().0;
    eval(&mut h, "w.textContent = ''; 0");
    run_frames(&mut h, 2, 100.0);
    h.page.gc();
    eval(&mut h, "document.body.appendChild(document.createElement('b')).remove(); 0");
    run_frames(&mut h, 2, 100.0);
    let empty = h.page.layout_memory().0;
    let mut start = harness(MIX);
    run_frames(&mut start, 2, 100.0);
    let first = start.page.layout_memory().0;
    eprintln!("random operations: after the clean {after}, without the parts that the text does not have {plain}, a new page {new}, the empty document {empty}, a new empty document {first}");
    // The page with the rounds and the new page do not share the same lists: the difference is 1 % of the count.
    assert!(plain.abs_diff(new) <= new / 50, "the page counts {plain} bytes after 2000 rounds, and a new page with the same document counts {new}");
    assert!(empty.abs_diff(first) <= 512, "the empty document counts {empty} bytes after 2000 rounds, and a new empty document counts {first}");
}

/// A script changes a style and reads the styles of the elements in an element without a box, again and again.
/// The time grows with the number of the reads, and each read gives the value of now.
#[test]
fn the_reads_of_styles_without_a_box_after_a_change_need_linear_time() {
    let run = |n: &usize, script: &str| {
        let mut h = harness(&format!("<!doctype html><style>body.x {{ color: rgb(1, 2, 3) }} .k {{ color: rgb(4, 5, 6) }}</style><body><div id=w style='display: none'>{}</div></body>", "<p><span>t</span></p>".repeat(*n)));
        let start = std::time::Instant::now();
        let out = eval(&mut h, script);
        (start.elapsed(), out)
    };
    // One change of the document, then a read of each element: 20 rounds.
    let rounds = "var w = document.getElementById('w'), bad = 0; for (let r = 0; r < 20; r++) { document.body.classList.toggle('x'); const want = r % 2 ? 'rgb(0, 0, 0)' : 'rgb(1, 2, 3)'; for (const c of w.children) if (getComputedStyle(c.firstChild).color != want) bad++; } bad";
    // A change of each element before its read.
    let each = "var w = document.getElementById('w'), bad = 0; for (let r = 0; r < 2; r++) for (const c of w.children) { c.firstChild.classList.toggle('k'); if (getComputedStyle(c.firstChild).color != (r ? 'rgb(0, 0, 0)' : 'rgb(4, 5, 6)')) bad++; } bad";
    for (name, script) in [("rounds", rounds), ("each", each)] {
        assert_eq!(run(&300, script).1, "0", "{name}");
        let (small, large) = (run(&500, script).0, run(&2000, script).0);
        eprintln!("hidden reads, {name}: 500 elements {small:?}, 2000 elements {large:?}");
        common::assert_times(name, 500, 2000, 8, |n| run(n, script).0);
    }
}

/// An ordinary page: 300 elements with transitions, and a class of the root that changes an inherited color each
/// 10 frames, so each element has a transition most of the time. 1000 frames with a limit of 3/2 of the largest count.
#[test]
fn a_page_with_a_transition_on_each_element_fits_in_a_limit_a_little_above_its_count() {
    let run = |limit: Option<usize>| {
        let mut h = harness(&format!("<!doctype html><style>* {{ transition: color 0.3s, background-color 0.3s }} :root.x {{ color: red }} :root.y p {{ background-color: blue }}</style><body>{}</body>", "<p>text <b>b</b></p>".repeat(100)));
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        let (mut counts, mut found) = (Vec::new(), Vec::new());
        for i in 0..1000 {
            if i % 10 == 0 {
                eval(&mut h, &format!("document.documentElement.classList.toggle('{}'); 0", if i % 20 == 0 { "x" } else { "y" }));
            }
            run_frames(&mut h, 1, 30.0);
            counts.push(h.page.layout_memory().0);
            found.extend(ends(&mut h));
        }
        (counts.into_iter().max().unwrap(), found, h.page.layout_memory().1)
    };
    let (max, found, peak) = run(None);
    assert_eq!(found, [""; 0]);
    let (limited, found, _) = run(Some(max * 3 / 2));
    eprintln!("transitions: the largest count after a frame {max}, the peak {peak}, with the limit {limited}, refusals {}", found.len());
    assert!(found.is_empty(), "the page counts at most {max} bytes after a frame (peak {peak}); with a limit of {} it got {} refusals", max * 3 / 2, found.len());
}

/// A navigation gives the bytes of the old document back.
#[test]
fn a_navigation_gives_the_bytes_of_the_old_document_back() {
    const SMALL: &str = "<!doctype html><body><p>small</p></body>";
    let mut h = harness(&format!("<!doctype html><style>p {{ text-shadow: 1px 1px red; transition: color 1s }} .x p {{ color: red }}</style><body>{}<iframe srcdoc='<p>frame</p>'></iframe></body>", "<p>text</p>".repeat(500)));
    eval(&mut h, "document.body.className = 'x'; var kept = [...document.querySelectorAll('p')].map(p => [getComputedStyle(p), p.animate([{ opacity: 0 }, { opacity: 1 }], 1e6)]); 0");
    run_frames(&mut h, 3, 20.0);
    let large = h.page.layout_memory().0;
    h.page.load_html(SMALL, "http://portal.test/next");
    h.settle();
    run_frames(&mut h, 2, 20.0);
    h.page.gc();
    run_frames(&mut h, 2, 20.0);
    let (after, mut fresh) = (h.page.layout_memory().0, harness(SMALL));
    run_frames(&mut fresh, 4, 20.0);
    let new = fresh.page.layout_memory().0;
    eprintln!("navigation: the first document {large}, after the navigation {after}, a new page {new}");
    assert_eq!((after, ends(&mut h)), (new, vec![]));
    // The page goes away while a script keeps nothing: no count is below zero.
    drop(h);
}

thread_local! {
    static HELD: std::cell::RefCell<Option<Harness>> = const { std::cell::RefCell::new(None) };
}

/// A host on one thread keeps its page in a value of the thread. The page goes away when the thread ends, after or
/// before the values of the thread that the count uses.
#[test]
fn a_page_in_a_value_of_the_thread_goes_away_at_the_end_of_the_thread() {
    if std::env::var("REVIEW3_CASE").as_deref() == Ok("thread") {
        let thread = std::thread::spawn(|| {
            let mut h = harness(MIX);
            eval(&mut h, MIX_SETUP);
            eval(&mut h, "for (let r = 0; r < 200; r++) { try { ops[r % ops.length](r * 7919); } catch (e) {} } 0");
            run_frames(&mut h, 3, 20.0);
            let count = h.page.layout_memory().0;
            HELD.with(|held| *held.borrow_mut() = Some(h));
            count
        });
        println!("REVIEW3 {}", thread.join().expect("the thread ends without a panic"));
        return;
    }
    let exe = std::env::current_exe().expect("the path of the test");
    let out = std::process::Command::new(exe).args(["--exact", "a_page_in_a_value_of_the_thread_goes_away_at_the_end_of_the_thread", "--nocapture", "--test-threads=1"]).env("REVIEW3_CASE", "thread").output().expect("a run");
    let (text, errors) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("REVIEW3 "), "{:?}\n{text}\n{}", out.status, &errors[errors.len().saturating_sub(2000)..]);
}

/// A script reads the styles of 300 elements in an element without a box. The styles do not fit in the limit
/// together. Each read gives a value, or the page tells the host that the document does not fit.
#[test]
fn a_read_of_a_style_without_a_box_gives_a_value_or_the_page_refuses_the_document() {
    // A read that does not fit drops the styles of the earlier reads: each of the 300 reads gives its value.
    let mut h = limited("<!doctype html><style>#w > p { text-shadow: var(--l) }</style><body><p id=v>shown</p><div id=w style='display: none'></div></body>");
    eval(&mut h, "var w = document.getElementById('w'); document.documentElement.style.setProperty('--l', Array.from({ length: 200 }, (_, i) => i + 'px 0 red').join(',')); w.innerHTML = '<p>t</p>'.repeat(300); 0");
    run_frames(&mut h, 2, 20.0);
    assert_eq!(ends(&mut h), [""; 0]);
    let out = eval(&mut h, "var seen = {}; for (const c of w.children) { const v = getComputedStyle(c); const k = v.display + '/' + v.textShadow.length; seen[k] = (seen[k] || 0) + 1; } JSON.stringify(seen)");
    let (found, count) = (ends(&mut h), h.page.layout_memory());
    eprintln!("reads above the limit: {out}, count {count:?}, refusals {found:?}");
    assert!(!found.is_empty() || out == r#"{"block/5888":300}"#, "300 reads of `display` and of the length of `text-shadow` gave {out}; the page counts {count:?} bytes, the limit is {LIMIT}, and the host got no event");
    // The document of the page shows, and a read works again.
    assert_eq!(eval(&mut h, "[getComputedStyle(w.firstChild).display, document.getElementById('v').offsetHeight > 0].join()"), "block,true");
}
