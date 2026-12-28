//! Review tests: the count of the rules of a sheet, and the room of a new sheet.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const A: &str = "http://a.test";

fn run_frames(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        h.clock.advance(20.0);
        h.settle();
        h.page.display_list();
    }
}

fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{}: {e}", &code[..code.len().min(300)]));
    h.settle();
    out
}

fn load(html: &str, limit: usize) -> Harness {
    let mut h = empty();
    h.page.set_layout_limit(limit);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(html));
    h.net.respond("GET", &format!("{A}/i.css"), ScriptedResponse::new(200, "text/css", b".i1 { left: 1px }"));
    h.page.navigate(&format!("{A}/"));
    run_frames(&mut h, 5);
    h
}

/// The document has room for two times its largest count, and the page must show it.
#[test]
fn an_estimate_refuses_no_page_with_two_times_its_memory() {
    let mut x = 7u64;
    let mut r = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        format!("{}.{}", x % 900, x / 1000 % 1000)
    };
    let path: String = (0..1000).map(|_| format!(" C{} {} {} {} {} {}", r(), r(), r(), r(), r(), r())).collect();
    let families = (0..400).map(|i| format!("Font{i}")).collect::<Vec<_>>().join(",");
    let mut wrong = Vec::new();
    for (name, css) in [
        ("clip-path: path() with 1000 curves", format!(".a{{clip-path:path(\"M0 0{path}\")}}")),
        ("font with 400 families", format!(".a{{font:12px {families}}}")),
        ("a nested rule a:hover with a custom property of 100 KB", format!(".a{{a:hover{{--x:{}}}}}", "0 ".repeat(50_000))),
        ("the nested rule &:is(a:hover) with the same property (control)", format!(".a{{&:is(a:hover){{--x:{}}}}}", "0 ".repeat(50_000))),
        ("a property that the page does not know", format!(".a{{-x-data:{}}}", "0 ".repeat(50_000))),
    ] {
        let html = format!("<!doctype html><style>{css}</style><p id=p>text</p>");
        let mut h = load(&html, 256 << 20);
        let most = h.page.layout_memory().1;
        assert_eq!(ends(&mut h).len(), 0);
        let mut h = load(&html, 2 * most + 100_000);
        let events = ends(&mut h).len();
        println!("{name}: text {} most {most} limit {} refusals {events}", css.len(), 2 * most + 100_000);
        if events > 0 {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The rules of the fonts of a sheet that went away stay in the font set after a refusal. The next sheet fits alone.
#[test]
fn the_fonts_of_a_removed_sheet_do_not_refuse_the_next_sheet() {
    let fonts: String = (0..700).map(|i| format!("@font-face{{font-family:font{i};src:url(http://a.test/{}.woff)}}", "f".repeat(100))).collect();
    let rules: String = (0..1500).map(|i| format!(".a{i}{{top:{i}px}}")).collect();
    let page = |css: &str| format!("<!doctype html><style id=s>{css}</style><p id=p>text</p>");
    let mut h = load(&page(&rules), 256 << 20);
    let alone = h.page.layout_memory();
    let mut f = load(&page(&fonts), 256 << 20);
    let font = f.page.layout_memory();
    let limit = alone.1.max(font.1) + 60_000;
    println!("rules {alone:?} fonts {font:?} limit {limit}");
    assert_eq!((ends(&mut h).len(), ends(&mut f).len()), (0, 0));
    // The page fits with the rules, and it fits with the fonts.
    let mut h = load(&page(&rules), limit);
    assert_eq!(ends(&mut h).len(), 0);
    let mut h = load(&page(&fonts), limit);
    assert_eq!(ends(&mut h).len(), 0);
    eval(&mut h, &format!("document.getElementById('s').textContent = {rules:?}; 0"));
    run_frames(&mut h, 5);
    eval(&mut h, "document.body.append('x'); 0");
    run_frames(&mut h, 5);
    println!("after the change {:?}", h.page.layout_memory());
    assert_eq!((ends(&mut h).len(), h.texts().iter().any(|t| t.contains("text"))), (0, true));
}

/// The same document comes back after a refusal: the font set has the rules of the old parse beside the new parse.
#[test]
fn a_document_with_many_fonts_comes_back_under_the_same_limit() {
    let fonts: String = (0..700).map(|i| format!("@font-face{{font-family:font{i};src:url(http://a.test/{}.woff)}}", "f".repeat(100))).collect();
    let rules: String = (0..1500).map(|i| format!(".a{i}{{top:{i}px}}")).collect();
    let html = format!("<!doctype html><style id=s>{fonts}{rules}</style><p id=p>text</p>");
    let limit = load(&html, 256 << 20).page.layout_memory().1 + 60_000;
    let mut h = load(&html, limit);
    assert_eq!(ends(&mut h).len(), 0);
    h.page.set_layout_limit(1);
    eval(&mut h, "document.body.append('x'); 0");
    run_frames(&mut h, 3);
    assert_eq!(ends(&mut h).len(), 1);
    h.page.set_layout_limit(limit);
    for _ in 0..5 {
        eval(&mut h, "document.body.append('y'); 0");
        run_frames(&mut h, 5);
    }
    println!("limit {limit}, the refused document counts {:?}", h.page.layout_memory());
    assert!(h.texts().iter().any(|t| t.contains("text")), "the document does not come back");
}

/// The parsed `media` attribute of a `style` element is in the count, as the media list of an `@media` rule is.
#[test]
fn the_media_attribute_of_a_sheet_counts() {
    let list = vec!["(width>1px)"; 200_000].join(",");
    let resident = || std::fs::read_to_string("/proc/self/statm").expect("statm").split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).expect("pages") * 4096;
    let mut counts = Vec::new();
    for html in [format!("<!doctype html><style>@media {list}{{p{{top:0}}}}</style><p>p</p>"), format!("<!doctype html><style media='{list}'>p{{top:0}}</style><p>p</p>")] {
        let before = resident();
        let h = load(&html, 256 << 20);
        println!("count {:?}, the process grew by {}", h.page.layout_memory(), resident().saturating_sub(before));
        counts.push(h.page.layout_memory().0);
        std::mem::forget(h);
    }
    assert!(counts[1] > counts[0] / 2, "the list of an @media rule counts {}, and the list of the attribute counts {}", counts[0], counts[1]);
}

/// The same with a limit: the memory of a page with a limit of 32 MiB.
#[test]
fn a_page_with_many_media_attributes_is_refused() {
    let list = vec!["(width>1px)"; 20_000].join(",");
    let resident = || std::fs::read_to_string("/proc/self/statm").expect("statm").split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).expect("pages") * 4096;
    let before = resident();
    let mut h = load("<!doctype html><p>p</p>", 32 << 20);
    eval(&mut h, &format!("const list = {list:?}; for (let i = 0; i < 100; i++) {{ const s = document.createElement('style'); s.textContent = `.a${{i}}{{top:0}}`; s.media = list; document.head.append(s); }} 0"));
    run_frames(&mut h, 3);
    let (events, grown, memory) = (ends(&mut h).len(), resident().saturating_sub(before), h.page.layout_memory());
    println!("refusals {events}, count {memory:?}, the process grew by {grown}");
    assert!(events == 1 || grown < 100 << 20, "refusals {events}, count {memory:?}, the process grew by {grown}");
}
