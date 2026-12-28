//! The attack tests of a fourth independent review of the count of the layout limit (docs/browser-design.md, section 9,
//! "The layout limit"): the sheets that count for their document, the documents that leave their frame, the font of a
//! canvas, and the reads of styles above the limit.

mod common;

mod workers;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{}: {e}", &code[..code.len().min(300)]));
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

fn count(h: &Harness) -> usize {
    h.page.layout_memory().0
}

/// The count after the page is at rest: the frames ran, and the collector freed what no script keeps.
fn rest(h: &mut Harness) -> usize {
    run_frames(h, 2, 20.0);
    h.page.gc();
    run_frames(h, 2, 20.0);
    count(h)
}

/// A style sheet as a framework has it: `rules` rules with class selectors and usual declarations, and `customs`
/// custom properties on the root. 3000 rules and 300 custom properties are about 300 KB.
fn framework(rules: usize, customs: usize) -> String {
    let mut css = String::from(":root {");
    for i in 0..customs {
        css += &format!(" --tone-{i}: rgb({} {} {}); --space-{i}: {}px;", i % 255, (i * 7) % 255, (i * 13) % 255, i % 40);
    }
    css += " }\n";
    for i in 0..rules {
        css += &match i % 6 {
            0 => format!(".btn-{i}, .btn-{i}:hover > .icon {{ color: var(--tone-{}); padding: var(--space-{}) 4px; border: 1px solid rgb(1 2 3) }}\n", i % customs.max(1), i % customs.max(1)),
            1 => format!(".card-{i} .title {{ font-family: Inter, Helvetica, Arial, sans-serif; box-shadow: 0 1px 2px rgba(0,0,0,.2), 0 2px 4px rgba(0,0,0,.1) }}\n"),
            2 => format!(".grid-{i} {{ display: grid; grid-template-columns: repeat(12, 1fr); gap: var(--space-{}) }}\n", i % customs.max(1)),
            3 => format!("@media (min-width: {}px) {{ .col-{i} {{ width: {}%; transition: opacity .2s ease, transform .2s ease }} }}\n", 300 + i % 900, i % 100),
            4 => format!(".text-{i}::before {{ content: \"\\f{:03x}\"; background: linear-gradient(to right, red, blue {}%, green) }}\n", i % 4000, i % 100),
            _ => format!(".m-{i} {{ margin: {}px auto; transform: translate({}px, 2px) rotate(3deg); filter: blur(1px) }}\n", i % 30, i % 9),
        };
    }
    css
}

/// The body of a page that uses the classes of the sheet of `framework`.
fn framework_body(elements: usize) -> String {
    (0..elements).map(|i| format!("<div class='btn-{} card-{} grid-{} m-{}'><span class='title text-{}'>item {i}</span></div>", i * 6, i * 6 + 1, i * 6 + 2, i * 6 + 5, i * 6 + 4)).collect()
}

/// An ordinary page with a large sheet shows under the default limit, and under a limit of 3/2 of its count.
#[test]
fn a_page_with_the_sheet_of_a_framework_fits_in_a_limit_a_little_above_its_count() {
    let css = framework(3000, 300);
    assert!(css.len() > 300_000, "{}", css.len());
    let html = format!("<!doctype html><style>{css}</style><body>{}</body>", framework_body(300));
    let mut plain = harness(&format!("<!doctype html><body>{}</body>", framework_body(300)));
    let without = rest(&mut plain);
    let mut h = harness(&html);
    let steady = rest(&mut h);
    assert_eq!(ends(&mut h), [""; 0]);
    eprintln!("framework sheet: the text has {} bytes, the page counts {steady} bytes with the sheet and {without} without it, the peak is {}", css.len(), h.page.layout_memory().1);
    assert_ne!(eval(&mut h, "document.querySelector('.title').getBoundingClientRect().width"), "0");
    // The sheet of 300 KB has 23 600 declarations of 80 bytes. With its rule set it counts less than 12 MiB.
    assert!(steady < without + (12 << 20), "{steady} {without}");
    let mut h = empty();
    h.page.set_layout_limit(steady * 3 / 2);
    h.page.load_html(&html, "http://portal.test/");
    h.settle();
    let limited = rest(&mut h);
    assert_eq!((ends(&mut h), limited), (vec![], steady));
    assert_ne!(eval(&mut h, "document.querySelector('.title').getBoundingClientRect().width"), "0");
    // The page changes a class of the root, and each element gets a new style.
    for i in 0..20 {
        eval(&mut h, &format!("document.documentElement.className = 'r{i}'; document.documentElement.style.setProperty('--tone-1', 'rgb({i} 0 0)'); 0"));
        run_frames(&mut h, 1, 20.0);
    }
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The ways in which a script changes the sheets of a document. Each is the body of `step(i)`; `undo()` takes the
/// sheets of the script away.
const SHEET_CHANGES: &[(&str, &str, &str)] = &[
    ("the text of a style element", "s.textContent = CSS.replace(/rgb\\(1 2 3\\)/g, 'rgb(' + i % 255 + ' 2 3)');", "s.textContent = '';"),
    ("a new style element", "const n = document.createElement('style'); n.textContent = CSS; document.head.appendChild(n); if (last) last.remove(); last = n;", "if (last) last.remove(); last = null;"),
    ("insertRule and deleteRule", "const t = s.sheet; t.insertRule('.x' + i + ' { --v' + i + ': ' + 'y'.repeat(500) + '; text-shadow: ' + list(40, i) + ' }', t.cssRules.length); if (t.cssRules.length > 20) t.deleteRule(i % 20);", "while (s.sheet.cssRules.length) s.sheet.deleteRule(0);"),
    ("adoptedStyleSheets", "const c = new CSSStyleSheet(); c.replaceSync(CSS); kept.push(c); if (kept.length > 3) kept.shift(); document.adoptedStyleSheets = i % 3 ? kept : [c];", "kept = []; document.adoptedStyleSheets = [];"),
    ("replaceSync of one sheet", "if (!one) { one = new CSSStyleSheet(); document.adoptedStyleSheets = [one]; } one.replaceSync(i % 2 ? CSS : '.a { color: red }');", "document.adoptedStyleSheets = []; one = null;"),
    ("the media of a style element", "if (!s.textContent) s.textContent = CSS; s.media = i % 2 ? 'print' : 'screen';", "s.media = ''; s.textContent = '';"),
    ("disabled", "if (!s.textContent) s.textContent = CSS; s.sheet.disabled = i % 2 == 0;", "s.textContent = '';"),
    ("a rule style", "if (!s.textContent) s.textContent = '.a { color: red } .b { color: blue }'; s.sheet.cssRules[i % 2].style.setProperty('--w' + i % 7, 'z'.repeat(i % 900)); s.sheet.cssRules[i % 2].style.textShadow = list(i % 30 + 1, i);", "s.textContent = '';"),
    ("a shadow tree with a sheet", "const e = document.createElement('section'); e.attachShadow({ mode: 'open' }).innerHTML = '<style>' + CSS + '</style><b class=btn-0>b</b>'; document.body.appendChild(e); if (last) last.remove(); last = e;", "if (last) last.remove(); last = null;"),
    ("cssText of a rule", "if (!s.textContent) s.textContent = '.a { color: red }'; s.sheet.cssRules[0].style.cssText = '--q: ' + 'q'.repeat(i % 2000) + '; box-shadow: ' + list(i % 50 + 1, i);", "s.textContent = '';"),
];

const SHEET_SETUP: &str = "var s = document.getElementById('s'), last = null, kept = [], one = null; function list(n, k) { return Array.from({ length: n }, (_, i) => (i + k) + 'px 0 red').join(','); }";

/// The rounds of a long test: 1000, and 200 in a build or in a run that is slow.
fn rounds() -> usize {
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 200 } else { 1000 }
}

/// A script changes the sheets of a document 1000 times. The count does not grow with the rounds, and it comes
/// back to the count of the start after the sheets of the script went away.
#[test]
fn sheets_that_change_do_not_move_the_count() {
    let css = framework(300, 30);
    let html = format!("<!doctype html><style id=s></style><body>{}</body>", framework_body(40));
    let mut failed = Vec::new();
    for (name, step, undo) in SHEET_CHANGES {
        let mut h = harness(&html);
        eval(&mut h, &format!("{SHEET_SETUP} const CSS = {css:?}; function step(i) {{ {step} }} function undo() {{ {undo} }} 0"));
        let first = rest(&mut h);
        let mut counts = Vec::new();
        for i in 0..rounds() {
            eval(&mut h, &format!("step({i}); 0"));
            run_frames(&mut h, 1, 20.0);
            counts.push(count(&h));
        }
        let found = ends(&mut h);
        let part = |r: std::ops::Range<usize>| counts[r.start * rounds() / 1000..r.end * rounds() / 1000].iter().copied().max().unwrap();
        eval(&mut h, "undo(); 0");
        let after = rest(&mut h);
        eprintln!("{name}: the page counts {first} bytes at the start, at most {} in the rounds 20..120, at most {} in the rounds 900..1000, and {after} after the undo", part(20..120), part(900..1000));
        if !found.is_empty() {
            failed.push(format!("{name}: {} refusals under the default limit", found.len()));
        }
        if part(900..1000) > part(20..120) * 11 / 10 {
            failed.push(format!("{name}: the count grows: at most {} in the rounds 20..120, at most {} in the rounds 900..1000", part(20..120), part(900..1000)));
        }
        if after.abs_diff(first) > 512 {
            failed.push(format!("{name}: the page counts {first} bytes at the start and {after} after 1000 rounds and the undo"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The same changes with a limit of 3/2 of the largest count of the run without a limit: the page does not refuse
/// the document.
#[test]
fn sheets_that_change_fit_in_a_limit_a_little_above_their_count() {
    let css = framework(300, 30);
    let html = format!("<!doctype html><style id=s></style><body>{}</body>", framework_body(40));
    let mut failed = Vec::new();
    for (name, step, undo) in SHEET_CHANGES {
        let run = |limit: Option<usize>| {
            let mut h = empty();
            if let Some(limit) = limit {
                h.page.set_layout_limit(limit);
            }
            h.page.load_html(&html, "http://portal.test/");
            h.settle();
            eval(&mut h, &format!("{SHEET_SETUP} const CSS = {css:?}; function step(i) {{ {step} }} function undo() {{ {undo} }} 0"));
            let (mut max, mut found) = (0, Vec::new());
            for i in 0..200 {
                eval(&mut h, &format!("step({i}); 0"));
                run_frames(&mut h, 1, 20.0);
                max = max.max(count(&h));
                found.extend(ends(&mut h));
            }
            (max, found.len(), h.page.layout_memory().1)
        };
        let (max, _, peak) = run(None);
        let (_, refusals, _) = run(Some(max * 3 / 2));
        eprintln!("{name}: the largest count after a frame is {max}, the peak is {peak}, and a limit of {} gives {refusals} refusals", max * 3 / 2);
        if refusals > 0 {
            failed.push(format!("{name}: the largest count after a frame is {max} (peak {peak}); a limit of {} gives {refusals} refusals in 200 rounds", max * 3 / 2));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn css(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", text.as_bytes())
}

/// The document `i` of a frame: a sheet with lists and custom properties, and 100 paragraphs. A script of the
/// document gives each paragraph a `style` attribute and an effect, and it keeps the effects and style objects.
fn frame_document(i: usize) -> String {
    const KEEP: &str = "<script>addEventListener('load', () => { window.held = [...document.querySelectorAll('p')].map((p, i) => { p.setAttribute('style', '--own: ' + 'o'.repeat(2000) + i); return [getComputedStyle(p), p.animate([{ opacity: 0.9, textShadow: '1px 1px red' }, { opacity: 1 }], 1e6)]; }); });</script>";
    format!("<!doctype html><style>:root {{ --c{i}: color-mix(in srgb, currentColor, red); --t: {} }} p {{ color: var(--c{i}); text-shadow: 1px 1px red, 2px 2px blue; transition: color 1s }} .on {{ color: blue }}</style><body>{}{KEEP}</body>", "t".repeat(2000), format!("<p class=k{i}>text</p>").repeat(100))
}

/// A page at `http://a.test/` with one frame. The network has 4 documents for the frame at each of the two origins.
fn framed(src: &str, limit: Option<usize>) -> Harness {
    let mut h = empty();
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p><iframe id=f src='{src}'></iframe></body>")));
    for i in 0..4 {
        h.net.respond("GET", &format!("{A}/f{i}"), ScriptedResponse::html(&frame_document(i)));
        h.net.respond("GET", &format!("{B}/f{i}"), ScriptedResponse::html(&frame_document(i)));
    }
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

/// The ways in which the document of a frame goes away and a new one comes: the name, the first address, and the
/// script of the page for the round `i`.
const FRAME_CHANGES: &[(&str, &str, &str)] = &[
    ("the src of a frame of the origin of the page", "http://a.test/f0", "f.src = 'http://a.test/f' + i % 4;"),
    ("the src of a frame of another origin", "http://b.test/f0", "f.src = 'http://b.test/f' + i % 4;"),
    ("the src of a frame that changes its origin", "http://b.test/f0", "f.src = (i % 2 ? 'http://a.test/f' : 'http://b.test/f') + i % 4;"),
    ("the location of the window of a frame", "http://a.test/f0", "f.contentWindow.location = 'http://a.test/f' + i % 4;"),
    ("the srcdoc of a frame", "http://a.test/f0", "f.srcdoc = '<!doctype html><style>p { text-shadow: ' + (i % 9 + 1) + 'px 1px red, 2px 2px blue; --big: ' + 'b'.repeat(3000) + ' }</style>' + '<p>text</p>'.repeat(100);"),
    ("a frame that a script removes and adds", "http://a.test/f0", "f.remove(); f.src = 'http://a.test/f' + i % 4; document.body.appendChild(f);"),
    ("a frame whose document a script keeps", "http://a.test/f0", "kept.push(f.contentDocument, f.contentDocument.querySelector('p'), f.contentWindow.getComputedStyle(f.contentDocument.body)); if (kept.length > 30) kept.splice(0, 3); f.src = 'http://a.test/f' + i % 4;"),
    ("a frame with effects that a script keeps", "http://a.test/f0", "const d = f.contentDocument; if (d && d.body && d.querySelector('p')) { d.querySelector('p').className = 'on'; kept.push(d.querySelector('p').animate([{ textShadow: '1px 1px red', '--k': 'k'.repeat(999) }, { textShadow: '9px 9px blue' }], 1e6), d.getAnimations()); } if (kept.length > 20) kept.splice(0, 2); f.src = 'http://a.test/f' + i % 4;"),
    ("document.open in a frame", "http://a.test/f0", "const d = f.contentDocument; d.open(); d.write('<!doctype html><style>p { text-shadow: ' + (i % 9 + 1) + 'px 1px red; --big: ' + 'b'.repeat(3000) + ' }</style>' + '<p>text</p>'.repeat(100)); d.close();"),
];

/// The document of a frame goes away and a new one comes, 200 times. The page holds the bytes of one document of
/// the frame, also with a limit of 3/2 of the largest count.
#[test]
fn a_frame_with_200_documents_holds_the_bytes_of_one() {
    let mut failed = Vec::new();
    for (name, src, step) in FRAME_CHANGES {
        let run = |limit: Option<usize>| {
            let mut h = framed(src, limit);
            eval(&mut h, &format!("var f = document.getElementById('f'), kept = []; function step(i) {{ {step} }} 0"));
            let (mut counts, mut found) = (vec![count(&h)], Vec::new());
            for i in 1..=200 {
                // A run with a collection at each safepoint needs minutes for one document of the frame.
                if i > if std::env::var_os("GLORIA_GC_STRESS").is_some() { 2 } else { rounds() / 5 } {
                    counts.push(count(&h));
                    continue;
                }
                eval(&mut h, &format!("step({i}); 0"));
                run_frames(&mut h, 3, 20.0);
                counts.push(count(&h));
                found.extend(ends(&mut h));
            }
            // The frame shows its last document.
            let width = eval(&mut h, "f.getBoundingClientRect().width + '/' + (f.contentDocument ? f.contentDocument.querySelectorAll('p')[99].getBoundingClientRect().width : 'none')");
            eval(&mut h, "kept = []; 0");
            let after = rest(&mut h);
            (counts, found, width, after)
        };
        let (counts, found, width, after) = run(None);
        let max = |r: std::ops::Range<usize>| counts[r].iter().copied().max().unwrap();
        eprintln!("{name}: the page counts {} bytes with the first document, at most {} in the rounds 1..40, at most {} in the rounds 160..200, {after} at the end; refusals {}; the frame and its last paragraph have the widths {width}", counts[0], max(1..41), max(161..201), found.len());
        if !found.is_empty() {
            failed.push(format!("{name}: {} refusals under the default limit", found.len()));
        }
        if max(161..201) > max(1..41) * 11 / 10 {
            failed.push(format!("{name}: the count grows: at most {} in the rounds 1..40, at most {} in the rounds 160..200", max(1..41), max(161..201)));
        }
        // The first read of a rectangle in a document makes the page keep its boxes.
        if after > max(1..41) + (16 << 10) {
            failed.push(format!("{name}: the page counts {after} bytes at the end, and at most {} in the rounds 1..40", max(1..41)));
        }
        if width.ends_with("/0") {
            failed.push(format!("{name}: the last document of the frame does not show: {width}"));
        }
        // A foreign document has one half of the limit: the bytes of the documents that went away take nothing from it.
        let limit = if src.starts_with(B) { max(0..201) * 5 / 2 } else { max(0..201) * 3 / 2 };
        let (_, found, limited_width, _) = run(Some(limit));
        if !found.is_empty() || limited_width != width {
            failed.push(format!("{name}: the largest count is {}; a limit of {limit} gives {} refusals, and the widths {limited_width} (without a limit: {width})", max(0..201), found.len()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The rectangles and the colors that a page shows for its paragraphs and for the paragraphs of its frames.
const LOOK: &str = "(() => { const out = []; const walk = (d, tag) => { for (const e of d.querySelectorAll('p, iframe, b')) { const r = e.getBoundingClientRect(), s = d.defaultView.getComputedStyle(e); out.push(tag + e.tagName + ':' + [r.x, r.y, r.width, r.height, s.color, s.textShadow, s.getPropertyValue('--v')].join(' ')); if (e.tagName == 'IFRAME' && e.contentDocument) walk(e.contentDocument, tag + '>'); } }; walk(document, ''); return out.join('\\n'); })()";

/// The number of the text items of the display list with each text.
fn texts(h: &mut Harness) -> Vec<String> {
    run_frames(h, 3, 20.0);
    let mut out = h.texts();
    out.sort();
    out
}

/// A script moves a frame to another place of the tree in one task, or it removes the frame and adds it in a later
/// task. The page shows what a new page with the frame at that place shows.
#[test]
fn a_frame_that_moves_shows_its_document_again() {
    const FRAME: &str = "<iframe id=f srcdoc='<!doctype html><style>:root { --v: 7px } p { color: rgb(1, 2, 3); text-shadow: var(--v) 1px red }</style><p>in the frame</p><p>second</p>'></iframe>";
    let page = |first: &str, second: &str| format!("<!doctype html><style>p {{ color: rgb(9, 8, 7) }}</style><body><div id=one>{first}</div><p>between</p><div id=two>{second}</div></body>");
    let mut fresh = harness(&page("", FRAME));
    run_frames(&mut fresh, 4, 20.0);
    let (want, want_texts, want_count) = (eval(&mut fresh, LOOK), texts(&mut fresh), rest(&mut fresh));
    assert!(want.contains(">P:") && want_texts.iter().any(|t| t.contains("in the frame")), "{want} {want_texts:?}");
    let mut failed = Vec::new();
    for (name, steps) in [
        ("appendChild in one task", &["two.appendChild(f)"][..]),
        ("remove and append in one task", &["f.remove(); two.appendChild(f)"]),
        ("remove, a frame, and append", &["f.remove()", "two.appendChild(f)"]),
        ("remove, a collection, and append", &["var d = f.contentDocument; f.remove()", "GC", "two.appendChild(f); d = null"]),
        ("the parent moves", &["var w = document.createElement('div'); one.appendChild(w); w.appendChild(f)", "two.appendChild(w)"]),
        ("a fragment", &["var g = document.createDocumentFragment(); g.appendChild(f); two.appendChild(g)"]),
        ("replaceChildren", &["two.replaceChildren(f)"]),
        ("moveBefore", &["if (two.moveBefore) two.moveBefore(f, null); else two.appendChild(f)"]),
        ("display none and back", &["two.appendChild(f)", "f.style.display = 'none'", "f.style.display = ''"]),
        ("a kept style of the document of the frame", &["var s = f.contentWindow.getComputedStyle(f.contentDocument.querySelector('p')); two.appendChild(f)", "s.color"]),
    ] {
        let mut h = harness(&page(FRAME, ""));
        run_frames(&mut h, 4, 20.0);
        eval(&mut h, "var f = document.getElementById('f'), one = document.getElementById('one'), two = document.getElementById('two'); 0");
        for step in steps {
            if *step == "GC" {
                h.page.gc();
            } else {
                eval(&mut h, &format!("{step}; 0"));
            }
            run_frames(&mut h, 2, 20.0);
        }
        run_frames(&mut h, 4, 20.0);
        let (look, shown, counted) = (eval(&mut h, LOOK), texts(&mut h), rest(&mut h));
        if look != want || shown != want_texts {
            failed.push(format!("{name}: the page shows\n{look}\n{shown:?}\nand a new page with the frame at that place shows\n{want}\n{want_texts:?}"));
        }
        // One of the cases has one more element.
        if counted.abs_diff(want_count) > 2048 {
            failed.push(format!("{name}: the page counts {counted} bytes, and a new page with the frame at that place counts {want_count}"));
        }
        assert_eq!(ends(&mut h), [""; 0], "{name}");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A script keeps the document of a frame that it removed, and it puts nodes of that document into the document of
/// the page. The nodes get the styles of their new document.
#[test]
fn the_nodes_of_a_kept_document_of_a_removed_frame_show_in_the_page() {
    let mut h = harness("<!doctype html><style>p { color: rgb(9, 8, 7); --v: page }</style><body><div id=w></div><iframe id=f srcdoc='<!doctype html><style>p { color: rgb(1, 2, 3); --v: frame; text-shadow: 1px 1px red }</style><p id=a>from the frame</p><p id=b style=\"color: rgb(4, 5, 6)\">styled</p>'></iframe></body>");
    run_frames(&mut h, 4, 20.0);
    eval(&mut h, "var f = document.getElementById('f'), d = f.contentDocument, w = document.getElementById('w'), a = d.getElementById('a'); a.animate([{ opacity: 0.5 }, { opacity: 0.5 }], 1e6); f.remove(); 0");
    run_frames(&mut h, 2, 20.0);
    h.page.gc();
    // The kept document answers, and it has no box.
    assert_eq!(eval(&mut h, "[d.getElementById('a').getBoundingClientRect().width, d.querySelectorAll('p').length, typeof getComputedStyle(d.getElementById('a')).color].join()"), "0,2,string");
    eval(&mut h, "w.appendChild(d.getElementById('a')); w.appendChild(document.importNode(d.getElementById('b'), true)); w.appendChild(d.getElementById('b')); 0");
    // A method of the realm of the frame gives no rectangle for a node in the document of the page, also before this
    // review: the test reads with the functions of the page.
    const READ: &str = "[...document.querySelectorAll('p')].map(e => { const r = Element.prototype.getBoundingClientRect.call(e), s = getComputedStyle(e); return [r.x, r.y, r.width, r.height, s.color, s.textShadow, s.opacity, s.getPropertyValue('--v')].join(' '); }).join('/')";
    let look = eval(&mut h, READ);
    let mut fresh = harness("<!doctype html><style>p { color: rgb(9, 8, 7); --v: page }</style><body><div id=w><p id=a>from the frame</p><p id=b style=\"color: rgb(4, 5, 6)\">styled</p><p id=b style=\"color: rgb(4, 5, 6)\">styled</p></div></body>");
    // The effect of the element stays with the document of the frame, which has no time.
    assert_eq!(look, eval(&mut fresh, READ));
    assert_eq!(texts(&mut h), texts(&mut fresh));
    // The kept document and its window do not break the page.
    eval(&mut h, "try { d.body.appendChild(d.createElement('p')).animate([{ opacity: 0 }], 100); } catch (e) {} try { d.defaultView && d.defaultView.getComputedStyle(d.body).color; } catch (e) {} document.adoptNode(d.documentElement); d = null; 0");
    eval(&mut h, "w.textContent = ''; 0");
    let mut empty_page = harness("<!doctype html><style>p { color: rgb(9, 8, 7); --v: page }</style><body><div id=w></div></body>");
    let (after, new) = (rest(&mut h), rest(&mut empty_page));
    assert!(after.abs_diff(new) <= 512, "the page counts {after} bytes after the frame and its nodes went away, and a new page counts {new}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The page goes to a second document and back with the session history, 30 times. The first document shows again,
/// and the page counts what a new page with that document counts.
#[test]
fn a_traversal_of_the_history_shows_the_document_again() {
    let first = format!("<!doctype html><style>:root {{ --v: 3px }} p {{ color: rgb(1, 2, 3); text-shadow: var(--v) 1px red }}</style><body>{}<iframe srcdoc='<p>frame</p>'></iframe></body>", "<p>first</p>".repeat(50));
    let second = format!("<!doctype html><style>p {{ color: rgb(4, 5, 6) }}</style><body>{}</body>", "<p>second</p>".repeat(80));
    let open = |limit: Option<usize>| {
        let mut h = empty();
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&first));
        h.net.respond("GET", &format!("{A}/second"), ScriptedResponse::html(&second));
        h.page.navigate(&format!("{A}/"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        h
    };
    let mut fresh = open(None);
    let (want, want_texts, want_count) = (eval(&mut fresh, LOOK), texts(&mut fresh), rest(&mut fresh));
    for limit in [None, Some(want_count * 3 / 2)] {
        let mut h = open(limit);
        let mut max = 0;
        for round in 0..30 {
            eval(&mut h, "var kept = [document, getComputedStyle(document.body), document.querySelector('p').animate([{ opacity: 1 }, { opacity: 1 }], 1e6)]; 0");
            if round % 2 == 0 {
                h.page.navigate(&format!("{A}/second"));
            } else {
                eval(&mut h, "location.href = '/second'; 0");
            }
            for _ in 0..4 {
                h.clock.advance(20.0);
                h.settle();
            }
            assert_eq!(eval(&mut h, "document.querySelectorAll('p').length + location.pathname"), "80/second");
            max = max.max(count(&h));
            if round % 3 == 0 {
                h.page.go_back();
            } else {
                eval(&mut h, "history.back(); 0");
            }
            for _ in 0..4 {
                h.clock.advance(20.0);
                h.settle();
            }
            max = max.max(count(&h));
        }
        assert_eq!(eval(&mut h, "location.pathname"), "/");
        let (look, shown, counted) = (eval(&mut h, LOOK), texts(&mut h), rest(&mut h));
        eprintln!("history: limit {limit:?}, the largest count {max}, the count at the end {counted}, a new page {want_count}");
        assert_eq!((look, shown), (want.clone(), want_texts.clone()));
        assert_eq!((counted, ends(&mut h)), (want_count, vec![]), "limit {limit:?}");
    }
}

/// A script writes a new document into the document of the page after the load, 50 times. The page counts what a
/// new page with the last text counts.
#[test]
fn document_open_gives_the_bytes_of_the_old_content_back() {
    let text = |i: usize| format!("<!doctype html><style>:root {{ --v{i}: {} }} p {{ color: rgb({i}, 2, 3); text-shadow: 1px 1px red, 2px 2px blue }}</style><body>{}</body>", "v".repeat(5000), "<p>written</p>".repeat(60));
    let mut h = harness(&text(0));
    let first = rest(&mut h);
    let mut max = 0;
    for i in 1..=50 {
        eval(&mut h, &format!("var kept = [getComputedStyle(document.body), document.querySelector('p')]; document.open(); document.write({:?}); document.close(); 0", text(i)));
        run_frames(&mut h, 2, 20.0);
        max = max.max(count(&h));
    }
    eval(&mut h, "kept = null; 0");
    let (look, after) = (eval(&mut h, LOOK), rest(&mut h));
    let mut fresh = harness(&text(50));
    let (want, new) = (eval(&mut fresh, LOOK), rest(&mut fresh));
    eprintln!("document.open: the first document {first}, the largest count {max}, at the end {after}, a new page {new}");
    assert_eq!(look, want);
    assert!(after.abs_diff(new) <= 512 && max < first * 3 / 2, "the first document {first}, the largest count {max}, at the end {after}, a new page {new}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A sheet of a `link` comes after the first layout, with a chain of 6 `@import` rules. The page counts what a page
/// with the same rules in `style` elements counts, and the bytes go back when the link goes away.
#[test]
fn the_sheets_of_a_link_and_of_its_imports_count_as_the_same_rules_in_the_document() {
    let part = |i: usize| format!(":root {{ --part{i}: {} }} .p{i} {{ text-shadow: {} }}", "p".repeat(4000), (0..50).map(|k| format!("{}px 0 red", k + i)).collect::<Vec<_>>().join(","));
    let body: String = (0..7).map(|i| format!("<p class=p{i}>text</p>")).collect();
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>")));
    for i in 0..7 {
        let import = if i < 6 { format!("@import url('/s{}.css');", i + 1) } else { String::new() };
        h.net.respond("GET", &format!("{A}/s{i}.css"), css(&format!("{import}{}", part(i))));
    }
    h.page.navigate(&format!("{A}/"));
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
    let without = rest(&mut h);
    let mut counts = Vec::new();
    for _ in 0..30 {
        eval(&mut h, "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/s0.css'; document.head.appendChild(l); 0");
        for _ in 0..10 {
            h.clock.advance(20.0);
            h.settle();
        }
        assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('.p6')).textShadow.split('px,').length"), "50");
        counts.push(rest(&mut h));
        eval(&mut h, "l.remove(); l = null; 0");
        counts.push(rest(&mut h));
    }
    let inline: String = (0..7).map(|i| format!("<style>{}</style>", part(i))).collect();
    let mut same = harness(&format!("<!doctype html>{inline}<body>{body}</body>"));
    let want = rest(&mut same);
    eprintln!("link with imports: without the link {without}, with it {}, the same rules in the document {want}, the last rounds {:?}", counts[0], &counts[56..]);
    assert!(counts[0].abs_diff(want) <= want / 20, "with the link {}, the same rules in the document {want}", counts[0]);
    assert!(counts.iter().step_by(2).all(|c| *c == counts[0]) && counts.iter().skip(1).step_by(2).all(|c| c.abs_diff(without) <= 512), "{counts:?} {without}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The font of a 2D context with a long list of families, with many states, and after `restore`.
#[test]
fn the_font_of_a_context_works_with_long_values_and_many_states() {
    let mut h = harness("<!doctype html><body><canvas id=c width=200 height=50></canvas></body>");
    eval(&mut h, "var g = document.getElementById('c').getContext('2d'), families = Array.from({ length: 60 }, (_, i) => '\"Family Name Number ' + i + '\"').join(', '); 0");
    // A list of 60 families, about 1500 bytes.
    assert_eq!(eval(&mut h, "g.font = 'italic bold 20px ' + families; [g.font.length > 1400, g.font.startsWith('italic bold 20px \"Family Name Number 0\"'), g.measureText('abcd').width].join()"), "true,true,40");
    // A text of 4096 bytes is a font, and a longer text changes nothing.
    assert_eq!(eval(&mut h, "var long = '12px ' + 'f'.repeat(4091); g.font = long; var a = g.font.length; g.font = '13px ' + 'f'.repeat(4092); [a, g.font.length, g.measureText('abcd').width].join()"), "4096,4096,24");
    // 10 000 pairs of `save` and `restore`, each with a font of its own: each `restore` gives the font before it.
    assert_eq!(eval(&mut h, "g.font = '10px a'; var bad = 0; for (let i = 0; i < 10000; i++) { g.save(); g.font = (i % 50 + 1) + 'px f' + i; if (g.measureText('ab').width != i % 50 + 1) bad++; g.restore(); if (g.font != '10px a' || g.measureText('ab').width != 10) bad++; } bad"), "0");
    // States that nest: each level has its font after the `restore` of the level above it.
    assert_eq!(eval(&mut h, "var bad = 0; for (let i = 1; i <= 500; i++) { g.font = i + 'px n' + i; g.save(); } g.font = '7px last'; for (let i = 500; i >= 1; i--) { g.restore(); if (g.font != i + 'px n' + i || g.measureText('ab').width != i) bad++; } bad"), "0");
    // A new size of the canvas gives the first font, and `reset` too.
    assert_eq!(eval(&mut h, "g.font = '30px a'; g.canvas.width = 100; var a = g.font; g.font = '30px a'; g.reset(); [a, g.font, g.measureText('ab').width].join()"), "10px sans-serif,10px sans-serif,10");
    // 1000 contexts with a font, which no script keeps: the canvas budget gets their bytes back.
    let before = h.page.canvas_memory();
    eval(&mut h, "for (let i = 0; i < 1000; i++) { const x = document.createElement('canvas').getContext('2d'); x.font = '20px ' + families; for (let k = 0; k < 20; k++) x.save(); } 0");
    h.page.gc();
    run_frames(&mut h, 2, 20.0);
    h.page.gc();
    assert!(h.page.canvas_memory() <= before + 8192, "the canvases count {} bytes after 1000 contexts went away, and {before} before them", h.page.canvas_memory());
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The font of a context after the canvas budget is full: the context keeps a font that works.
#[test]
fn the_font_of_a_context_stays_right_when_the_canvases_have_no_memory() {
    let mut h = harness("<!doctype html><body><canvas id=c width=100 height=100></canvas></body>");
    eval(&mut h, "var g = document.getElementById('c').getContext('2d'); g.font = '20px a'; g.fillRect(0, 0, 1, 1); 0");
    h.page.set_canvas_limit(h.page.canvas_memory());
    // The new font does not fit: the context has the font before it, and the text has the width of that font.
    assert_eq!(eval(&mut h, "g.font = '40px b'; [g.font, g.measureText('ab').width].join()"), "20px a,20");
    assert_eq!(eval(&mut h, "g.save(); g.font = '30px c'; g.restore(); [g.font, g.measureText('ab').width].join()"), "20px a,20");
}

/// What a script of the page does with the things of a document that left its frame. `d` is the document, `win` is
/// its window, `ps` are its paragraphs, `cs` is a computed style object, `an` is an animation of a script, `tr` are
/// the animations of CSS, and `sheet` is a sheet that a script of the frame made.
const DEAD_OPS: &[&str] = &[
    "for (const p of ps) n += getComputedStyle(p).textShadow.length + win.getComputedStyle(p, '::before').content.length;",
    "n += cs.color.length + cs.getPropertyValue('--big').length + cs.length;",
    "for (const p of ps) { p.style.setProperty('--own', 'o'.repeat(20000)); p.style.textShadow = list(200, 1); p.className = 'on'; } n += ps[0].getBoundingClientRect().width + ps[0].offsetWidth;",
    "an.currentTime = 5; an.play(); an.effect.setKeyframes([{ textShadow: list(500, 1), '--k': 'k'.repeat(50000) }, { textShadow: 'none' }]); n += an.effect.getKeyframes().length; an.commitStyles();",
    "for (const a of tr) { a.pause(); a.currentTime = 100; n += a.effect.getKeyframes().length; a.reverse(); a.finish(); a.cancel(); }",
    "for (const p of ps) kept.push(p.animate([{ boxShadow: list(100, 2) }, { boxShadow: 'none' }], 1e6));",
    "kept.push(new Animation(new KeyframeEffect(ps[0], [{ textShadow: list(300, 3) }, { opacity: 0 }], 1e6), d.timeline)); kept[kept.length - 1].play(); kept.push(new Animation(new KeyframeEffect(document.getElementById('top'), [{ textShadow: list(300, 3) }, { opacity: 0 }], 1e6), d.timeline)); kept[kept.length - 1].play();",
    "sheet.replaceSync(':root { --dead: ' + 'd'.repeat(200000) + ' } p { text-shadow: ' + list(500, 4) + ' }'); d.adoptedStyleSheets = [sheet]; n += d.adoptedStyleSheets.length;",
    "const t = d.createElement('style'); t.textContent = ':root { --dead: ' + 'd'.repeat(200000) + ' } p { text-shadow: ' + list(500, 4) + ' }'; d.head.appendChild(t); n += t.sheet.cssRules.length; t.sheet.insertRule('b { --more: ' + 'm'.repeat(100000) + ' }', 0); d.querySelector('style').sheet.insertRule('i { --more: ' + 'm'.repeat(100000) + ' }', 0);",
    "win.CSS.registerProperty({ name: '--reg' + 'r'.repeat(1000), syntax: '<color>', inherits: true, initialValue: 'color-mix(in srgb, red, blue)' }); n += getComputedStyle(ps[0]).getPropertyValue('--big').length;",
    "document.getElementById('top').after(ps[0]); document.body.appendChild(document.importNode(ps[1], true)); document.adoptNode(ps[2]); document.body.appendChild(ps[2]); n += getComputedStyle(ps[0]).textShadow.length; ps[0].remove(); ps[2].remove(); document.body.lastChild.remove();",
    "d.body.innerHTML = '<p style=\"--x: ' + 'x'.repeat(100000) + '\">new</p>'.repeat(50); for (const p of d.querySelectorAll('p')) n += getComputedStyle(p).getPropertyValue('--x').length; d.open(); d.write('<style>p { --w: ' + 'w'.repeat(100000) + ' }</style><p>written</p>'); d.close(); n += getComputedStyle(d.querySelector('p') || d.documentElement).color.length;",
    "const f2 = d.createElement('iframe'); f2.srcdoc = '<style>p { --in: ' + 'i'.repeat(100000) + ' }</style><p>inner</p>'; d.body.appendChild(f2); const c = d.createElement('canvas'); d.body.appendChild(c); const g = c.getContext('2d'); g.font = '20px a'; g.fillText('t', 1, 9); n += g.measureText('ab').width;",
    "const h = new win.Highlight(new win.Range()); win.CSS.highlights.set('h', h); d.fonts.add(new win.FontFace('dead', 'url(/dead.ttf)')); win.getSelection().selectAllChildren(d.body); n += d.fonts.size + win.matchMedia('(min-width: 1px)').matches;",
];

const DEAD_FRAME: &str = "<!doctype html><style>:root { --big: BIG } p { color: rgb(1, 2, 3); text-shadow: 1px 1px red, 2px 2px blue; transition: color 100s; animation: fade 100s infinite } .on { color: blue } @keyframes fade { from { opacity: 0.5; --kf: 1 } to { opacity: 1 } } p::before { content: \"x\" }</style><body>PS<iframe srcdoc=\"<p>nested</p>\"></iframe></body>";

/// A document leaves its frame, and a script of the page keeps its nodes, its styles, its animations, and a sheet.
/// Each use of these things ends without a panic. The page counts no styles for the document: with the things, at
/// most the bytes that a new page with a frame counts, and without them, the bytes of a new page without a frame.
#[test]
fn the_things_of_a_document_that_left_its_frame_do_not_count_and_do_not_break_the_page() {
    let frame = DEAD_FRAME.replace("BIG", &"b".repeat(3000)).replace("PS", &"<p>text</p>".repeat(100));
    let open = || {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>p { color: rgb(9, 8, 7) }</style><body><p id=top>top</p><iframe id=f src='/frame'></iframe></body>"));
        h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html(&frame));
        h.net.respond("GET", &format!("{A}/other"), ScriptedResponse::html("<!doctype html><p>other</p>"));
        h.net.respond("GET", &format!("{A}/small"), ScriptedResponse::html("<!doctype html><style>p { color: rgb(9, 8, 7) }</style><body><p id=top>top</p></body>"));
        h.page.navigate(&format!("{A}/"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        h
    };
    let mut with = open();
    let with_frame = rest(&mut with);
    eval(&mut with, "document.getElementById('f').src = '/other'; 0");
    run_frames(&mut with, 3, 20.0);
    let other_frame = rest(&mut with);
    eval(&mut with, "document.getElementById('f').remove(); 0");
    let without_frame = rest(&mut with);
    let mut failed = Vec::new();
    for (leave, alone) in [("f.remove();", without_frame), ("f.src = '/other';", other_frame), ("var g = document.createElement('div'); document.body.appendChild(g); g.appendChild(f); g.remove();", without_frame + 2048)] {
        for (i, op) in DEAD_OPS.iter().enumerate() {
            let mut h = open();
            eval(&mut h, "var f = document.getElementById('f'), win = f.contentWindow, d = f.contentDocument, ps = [...d.querySelectorAll('p')], kept = [], n = 0; function list(n, k) { return Array.from({ length: n }, (_, i) => (i + k) + 'px 0 red').join(','); } \
                ps[0].className = 'on'; var cs = win.getComputedStyle(ps[0]), an = ps[1].animate([{ opacity: 0 }, { opacity: 1 }], 1e6), sheet = new win.CSSStyleSheet(); 0");
            run_frames(&mut h, 2, 20.0);
            eval(&mut h, &format!("var tr = d.getAnimations(), inner = d.querySelector('iframe').contentDocument; {leave} 0"));
            run_frames(&mut h, 3, 20.0);
            if i % 2 == 0 {
                h.page.gc();
            }
            let out = eval(&mut h, &format!("(() => {{ try {{ {op} return 'ok ' + n; }} catch (e) {{ return e.name + ': ' + e.message; }} }})()"));
            run_frames(&mut h, 3, 20.0);
            // The same one time more: the first use can make a state that the second use reads.
            eval(&mut h, &format!("(() => {{ try {{ {op} return 'ok ' + n; }} catch (e) {{ return e.name; }} }})()"));
            let held = rest(&mut h);
            let found = ends(&mut h);
            assert_eq!(eval(&mut h, "Element.prototype.getBoundingClientRect.call(document.getElementById('top')).width > 0"), "true", "{leave} {op}");
            eval(&mut h, "win = d = ps = kept = cs = an = sheet = tr = inner = null; if (!f.isConnected) f = null; 0");
            let after = rest(&mut h);
            eprintln!("{leave} op {i}: {out:.60}; the page counts {held} bytes with the things and {after} without them (a page with the frame: {with_frame}, without it: {without_frame}); refusals {}", found.len());
            if held > with_frame || !found.is_empty() {
                failed.push(format!("`{leave}` then `{op:.80}`: the page counts {held} bytes with the things of the document; a page with the frame counts {with_frame}, and a page without it counts {without_frame}; refusals {}", found.len()));
            }
            if after > alone + 1024 {
                failed.push(format!("`{leave}` then `{op:.80}`: the page counts {after} bytes after the script dropped the things; a page without the frame counts {without_frame}"));
            }
            // The page goes to another document, and it goes away, while nothing or something is kept.
            if i % 3 == 0 {
                eval(&mut h, "var again = [document, document.getElementById('top').animate([{ opacity: 0 }], 1e6), getComputedStyle(document.body)]; 0");
                h.page.navigate(&format!("{A}/small"));
                for _ in 0..4 {
                    h.clock.advance(20.0);
                    h.settle();
                }
                let small = rest(&mut h);
                if small.abs_diff(without_frame) > 1024 {
                    failed.push(format!("`{leave}` then `{op:.80}`: after a navigation the page counts {small} bytes, and a new page with that document counts {without_frame}"));
                }
            }
            drop(h);
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The resident memory of the process in bytes, from `ps`.
fn resident() -> usize {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim_ascii().parse::<usize>().expect("a number") * 1024
}

/// The functions of the probe. `T(k)` is the text of a color with a tree of 1023 `color-mix()` functions whose
/// leaves are `currentColor` (a smaller depth gives a smaller tree); the trees of two elements are different. `X(k)` is a text of 30 000 bytes.
const PROBE_TOOLS: &str = "function T(k, depth = 10) { let s = 'currentColor'; for (let d = 0; d < depth; d++) s = 'color-mix(in srgb, ' + s + ' ' + ((k + d) % 90 + 5) + '%, ' + s + ')'; return s; } \
    function X(k) { return 'x' + k + 'y'.repeat(30000); } const N = 200;";

/// The cases of the probe: the name, the kind, the property whose computed value shows that the case has an effect
/// (empty: no check), and an expression of JavaScript with the text for the element `k`.
/// The kinds: `attr` (the text is the `style` attribute), `om` (the text goes through `element.style`), `sheet` (the
/// text is the block of a rule `#e<k>` of one `style` element), `rules` (the text is rules of that `style` element),
/// `move` (the text is the `style` attribute, and then the text of the element `k + 1` takes its place while a
/// transition of 1000 s runs).
const PROBES: &[(&str, &str, &str, &str)] = &[
    ("background-color", "attr", "background-color", "'background-color: ' + T(k)"),
    ("border-colors", "attr", "border-top-color", "'border: 1px solid; border-color: ' + T(k) + ' ' + T(k + 1) + ' ' + T(k + 2) + ' ' + T(k + 3)"),
    ("outline-color", "attr", "outline-color", "'outline: 1px solid ' + T(k)"),
    ("text-decoration-color", "attr", "text-decoration-color", "'text-decoration: underline ' + T(k)"),
    ("column-rule-color", "attr", "column-rule-color", "'column-rule: 1px solid ' + T(k)"),
    ("caret-color", "attr", "caret-color", "'caret-color: ' + T(k)"),
    ("accent-color", "attr", "accent-color", "'accent-color: ' + T(k)"),
    ("scrollbar-color", "attr", "scrollbar-color", "'scrollbar-color: ' + T(k) + ' ' + T(k + 1)"),
    ("text-shadow", "attr", "text-shadow", "'text-shadow: 1px 1px ' + T(k) + ', 2px 2px ' + T(k + 1)"),
    ("box-shadow", "attr", "box-shadow", "'box-shadow: 1px 1px ' + T(k) + ', 2px 2px ' + T(k + 1)"),
    ("gradient-stops", "attr", "background-image", "'background-image: linear-gradient(' + T(k) + ', ' + T(k + 1) + ' 50%, ' + T(k + 2) + ')'"),
    ("conic-and-radial", "attr", "background-image", "'background-image: radial-gradient(' + T(k) + ', red), conic-gradient(' + T(k + 1) + ', blue)'"),
    ("border-image", "attr", "border-image-source", "'border-image-source: linear-gradient(' + T(k) + ', ' + T(k + 1) + ')'"),
    ("mask-image", "attr", "mask-image", "'mask-image: linear-gradient(' + T(k) + ', ' + T(k + 1) + ')'"),
    ("text-emphasis-color", "attr", "text-emphasis-color", "'text-emphasis: dot ' + T(k)"),
    ("text-fill-stroke", "attr", "-webkit-text-fill-color", "'-webkit-text-fill-color: ' + T(k) + '; -webkit-text-stroke: 1px ' + T(k + 1)"),
    ("drop-shadow", "attr", "filter", "'filter: drop-shadow(1px 1px ' + T(k) + ') drop-shadow(2px 2px 1px ' + T(k + 1) + ')'"),
    ("backdrop-drop-shadow", "attr", "backdrop-filter", "'backdrop-filter: drop-shadow(1px 1px ' + T(k) + ')'"),
    ("light-dark", "attr", "", "'color-scheme: light dark; background-color: light-dark(' + T(k, 9) + ', ' + T(k + 1, 9) + ')'"),
    ("light-dark-in-tree", "attr", "", "'background-color: color-mix(in srgb, light-dark(' + T(k, 8) + ', ' + T(k + 1, 8) + '), light-dark(red, ' + T(k + 2, 8) + '))'"),
    ("relative", "attr", "", "'background-color: rgb(from ' + T(k, 9) + ' calc(r + ' + k + ') calc(g * 2 + b / 3 + alpha * 4 + r - 1) b / calc(alpha / 2))'"),
    ("relative-chain", "attr", "", "'background-color: ' + Array.from({ length: 6 }, () => 0).reduce((s, _, i) => 'oklch(from ' + s + ' calc(l + ' + (k + i) + ' * c / 7 - h) calc(c * 2 + l) calc(h + ' + i + ') / calc(alpha - l / 9))', T(k, 9))"),
    ("contrast-color", "attr", "", "'background-color: contrast-color(' + T(k, 9) + ')'"),
    ("box-reflect", "attr", "-webkit-box-reflect", "'-webkit-box-reflect: below 0 linear-gradient(' + T(k) + ', ' + T(k + 1) + ')'"),
    ("color-om", "om", "color", "'color: ' + T(k) + '; background-color: ' + T(k + 1)"),
    ("color-sheet", "sheet", "color", "'color: ' + T(k) + '; text-shadow: 1px 1px ' + T(k + 1)"),
    ("color-var", "sheet", "color", "'--c: ' + T(k) + '; color: var(--c); border-color: var(--c)'"),
    ("color-var-fallback", "attr", "color", "'color: var(--none, ' + T(k) + '); background-color: var(--none, var(--no, ' + T(k + 1) + '))'"),
    ("color-registered", "attr", "--rc", "'--rc: ' + T(k) + '; --ri: ' + T(k + 1)"),
    ("color-transition", "move", "color", "'transition: color 1000s, background-color 1000s, --rc 1000s; color: ' + T(k) + '; background-color: ' + T(k + 1) + '; --rc: ' + T(k + 2)"),
    ("shadow-transition", "move", "text-shadow", "'transition: all 1000s; text-shadow: 1px 1px ' + T(k) + '; box-shadow: 1px 1px ' + T(k + 1) + '; outline: 1px solid ' + T(k + 2)"),
    ("color-keyframes", "rules", "color", "'@keyframes c' + k + ' { from { color: ' + T(k) + '; text-shadow: 1px 1px ' + T(k + 1) + ' } to { color: ' + T(k + 2) + ' } } #e' + k + ' { animation: c' + k + ' 1000s }'"),
    ("color-pseudo", "rules", "", "'#e' + k + '::before { content: \"b\"; color: ' + T(k) + ' } #e' + k + '::after { content: \"a\"; background-color: ' + T(k + 1) + ' } #e' + k + '::marker { color: ' + T(k + 2) + ' }'"),
    ("custom-attr", "attr", "--v", "'--v: ' + X(k) + '; --w: ' + X(k + 1)"),
    ("custom-om", "om", "--v", "'--v: ' + X(k)"),
    ("custom-sheet", "sheet", "--v", "'--v: ' + X(k) + '; --w: ' + X(k + 1)"),
    ("custom-names", "sheet", "", "'--n' + X(k) + ': 1; --m' + X(k) + ': 2'"),
    ("custom-names-attr", "attr", "", "'--n' + X(k) + ': 1; --m' + X(k) + ': 2'"),
    ("custom-inherits-false", "attr", "--rs", "'--rs: ' + X(k)"),
    ("custom-var", "attr", "--b", "'--a: ' + X(k) + '; --b: var(--a) var(--a); --c: var(--b) q'"),
    ("custom-fallback", "attr", "--f", "'--f: var(--none, ' + X(k) + '); --g: var(--none, var(--no, ' + X(k + 1) + '))'"),
    ("property-initial", "rules", "--p0", "'@property --p' + k + ' { syntax: \"*\"; inherits: false; initial-value: ' + X(k) + ' }'"),
    ("custom-keyframes", "rules", "--kv", "'@keyframes k' + k + ' { from { --kv: ' + X(k) + '; --kw: ' + X(k + 1) + ' } to { --kv: ' + X(k + 2) + ' } } #e' + k + ' { animation: k' + k + ' 1000s }'"),
    ("custom-attr-function", "attr", "--v", "'--v: attr(data-big); --w: attr(data-big) attr(data-big)'"),
    ("content-attr-function", "rules", "", "'#e' + k + '::before { content: attr(data-big) \"' + k + '\" attr(data-big) }'"),
    ("custom-if", "attr", "--v", "'--v: if(style(--none: 1): a; else: ' + X(k) + ')'"),
    ("custom-pseudo", "rules", "", "'#e' + k + '::before { content: \"b\"; --v: ' + X(k) + ' } #e' + k + '::after { content: \"a\"; --v: ' + X(k + 1) + ' }'"),
    ("custom-transition", "move", "--rs", "'transition: --rs 1000s, --rl 1000s; --rs: ' + X(k) + '; --rl: ' + (k + 1) + 'px'"),
];

const PROBE_PAGE: &str = "<!doctype html><style>@property --rc { syntax: '<color>'; inherits: false; initial-value: red } @property --ri { syntax: '<color>'; inherits: true; initial-value: red } \
    @property --rs { syntax: '*'; inherits: false } @property --rl { syntax: '<length>'; inherits: false; initial-value: 0px } \
    body { visibility: hidden } i { display: list-item; position: absolute }</style><style id=s></style><body></body>";

/// One run of the probe in a process of its own: the environment names the case. It prints the growth of the
/// resident memory and of the count for 200 elements. Without the name of a case, the test does nothing.
#[test]
fn probe_child() {
    let Ok(case) = std::env::var("REVIEW4_CASE") else { return };
    let data = std::env::var("REVIEW4_MODE").as_deref() == Ok("data");
    let (_, kind, prop, text) = PROBES.iter().find(|v| v.0 == case).expect("a case");
    let mut h = harness(PROBE_PAGE);
    h.page.set_layout_limit(8 << 30);
    h.page.set_heap_limit(8 << 30);
    h.page.set_blob_limit(8 << 30);
    eval(&mut h, &format!("{PROBE_TOOLS} function text(k) {{ return {text}; }} var s = document.getElementById('s'), es = []; 0"));
    h.page.display_list();
    let (rss, counted) = (resident(), count(&h));
    // Each mode has the same nodes and the same texts in the heap. The mode `data` gives no text to a parser of CSS.
    let apply = match (*kind, data) {
        ("attr" | "om" | "move", true) => "e.setAttribute('data-v', text(k));",
        ("attr" | "move", false) => "e.setAttribute('style', text(k));",
        ("om", false) => "e.style.cssText = text(k);",
        ("sheet", true) => "all += '#e' + k + ' { ' + text(k) + ' } ';",
        ("sheet", false) => "all += '#e' + k + ' { ' + text(k) + ' } ';",
        _ => "all += text(k) + ' ';",
    };
    let finish = if data { "document.body.setAttribute('data-all', all);" } else { "s.textContent = all;" };
    eval(&mut h, &format!("var all = ''; for (let k = 0; k < N; k++) {{ const e = document.createElement('i'); e.id = 'e' + k; e.setAttribute('data-big', X(k)); {apply} document.body.appendChild(e); es.push(e); }} if (all) {{ {finish} }} all = null; 0"));
    run_frames(&mut h, 2, 20.0);
    if *kind == "move" {
        eval(&mut h, &format!("for (let k = 0; k < N; k++) es[k].setAttribute('{}', text(k + 1)); 0", if data { "data-v" } else { "style" }));
        run_frames(&mut h, 2, 20.0);
    }
    let value = if prop.is_empty() { "0".to_string() } else { eval(&mut h, &format!("getComputedStyle(es[0]).getPropertyValue('{prop}').length")) };
    run_frames(&mut h, 2, 20.0);
    h.page.gc();
    let (rss, counted) = (resident().saturating_sub(rss), count(&h).saturating_sub(counted));
    println!("REVIEW4 {rss} {counted} {value} {} {}", h.page.blob_memory(), ends(&mut h).len());
}

/// Runs one case of the probe in a new process. Returns the growth of the resident memory, the growth of the count,
/// the length of the computed value, and the bytes of the Blob budget.
fn probe(case: &str, mode: &str) -> [usize; 4] {
    let exe = std::env::current_exe().expect("the path of the test");
    let out = std::process::Command::new(exe).args(["--exact", "probe_child", "--nocapture", "--test-threads=1"]).env("REVIEW4_CASE", case).env("REVIEW4_MODE", mode).output().expect("a run");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().find_map(|l| l.split("REVIEW4 ").nth(1)).unwrap_or_else(|| panic!("{case} {mode}: {text} {}", String::from_utf8_lossy(&out.stderr)));
    let n: Vec<usize> = line.split(' ').map(|n| n.parse().expect("a number")).collect();
    [n[0], n[1], n[2], n[3]]
}

/// Each place of a color with a tree, and each source of a name or of a value of a custom property: 200 elements get
/// a value each. The count grows as the process grows. The process without the styles is a run with the same texts
/// in attributes that no parser of CSS reads. The numbers of the process are not exact: the test fails only if the
/// process grew by more than two times the count (with the Blob budget) and 8 MiB.
#[test]
fn the_count_follows_the_memory_of_each_color_and_of_each_custom_property() {
    // The resident memory of a debug build and of a run with a collection at each safepoint tells nothing.
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let only = std::env::var("REVIEW4_ONLY").ok();
    let mut failed = Vec::new();
    for (case, _, _, _) in PROBES.iter().filter(|p| only.as_ref().is_none_or(|o| p.0.contains(&**o))) {
        let (base, with) = (probe(case, "data"), probe(case, "style"));
        let (mut real, counted) = (with[0].saturating_sub(base[0]), with[1].saturating_sub(base[1]) + with[3].saturating_sub(base[3]));
        // The resident memory of a process changes with the load of the machine: a case fails only if three
        // measurements are above the bound.
        for _ in 0..2 {
            if real > 2 * counted + (8 << 20) {
                real = real.min(probe(case, "style")[0].saturating_sub(probe(case, "data")[0]));
            }
        }
        eprintln!("{case:24} the process grew by {:7} KiB, the count by {:7} KiB (Blob budget: {} KiB), the computed value has {} bytes", real >> 10, counted >> 10, with[3] >> 10, with[2]);
        // A case has an effect if the computed value is long, or if the count grew by 10 KiB for each element.
        if with[2] < 500 && counted < 200 * 10_000 {
            failed.push(format!("{case}: the computed value has {} bytes, and the count grew by {counted} bytes: the case tests nothing", with[2]));
        }
        if real > 2 * counted + (8 << 20) {
            failed.push(format!("{case}: the process grew by {real} bytes, and the count grew by {counted} bytes"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A paint of SVG (`fill`, `stroke`) and the other colors of SVG on 200 `rect` elements. A color with a small tree
/// counts for each element, and a color with a large tree is not a valid paint.
#[test]
fn the_tree_of_a_paint_of_svg_counts_or_is_not_valid() {
    let run = |decl: &str| {
        let mut h = harness("<!doctype html><body><svg id=g></svg></body>");
        eval(&mut h, &format!("{PROBE_TOOLS} var es = [], g = document.getElementById('g'); for (let k = 0; k < N; k++) {{ const e = document.createElementNS('http://www.w3.org/2000/svg', 'rect'); e.setAttribute('style', {decl}); g.appendChild(e); es.push(e); }} 0"));
        let counted = rest(&mut h);
        (counted, eval(&mut h, "var c = getComputedStyle(es[0]); [c.fill, c.stroke, c.stopColor, c.floodColor, c.lightingColor].join('|')"))
    };
    let (none, _) = run("'data: 1'");
    for depth in [1, 4, 6, 10] {
        let (counted, values) = run(&format!("'fill: ' + T(k, {depth}) + '; stroke: ' + T(k + 1, {depth}) + '; stop-color: ' + T(k + 2, {depth}) + '; flood-color: ' + T(k + 3, {depth}) + '; lighting-color: ' + T(k + 4, {depth})"));
        let valid = values.matches("color(srgb").count();
        eprintln!("svg colors, depth {depth}: {values}; the count is {counted} bytes, and {none} without the declarations");
        // A tree of the depth `d` has 2^d - 1 boxes of at least 32 bytes.
        let least = valid * 200 * ((1 << depth) - 1) * 32;
        assert!(counted >= none + least, "depth {depth}: {valid} colors with a tree are valid ({values}); 200 elements count {counted} bytes, and {none} bytes without the declarations");
    }
}

/// A script reads the styles of 2000 elements in an element without a box, while the document is near the layout
/// limit: the styles of the reads do not fit together, so the page drops the kept styles again and again. Each read
/// gives the right value, the page does not refuse the document, and the reads need the time of the same reads far
/// below the limit, times a small number.
#[test]
fn the_reads_of_styles_without_a_box_near_the_limit_need_linear_time() {
    // `flat`: 2000 children of one hidden element. `deep`: 1000 children under a chain of 200 hidden elements.
    for (name, build, reads, room) in [
        ("flat", "w.innerHTML = '<p><b>t</b></p>'.repeat(2000); var es = [...w.querySelectorAll('b')];", 4000, 64 << 10),
        ("deep", "let at = w; for (let i = 0; i < 200; i++) at = at.appendChild(document.createElement('div')); at.innerHTML = '<b>t</b>'.repeat(1000); var es = [...at.children];", 2000, 600 << 10),
    ] {
        let run = |limit: Option<usize>| {
            let mut h = harness(&format!("<!doctype html><style>b {{ text-shadow: 1px 1px red, 2px 2px blue; --v: {} }} .k {{ color: rgb(4, 5, 6) }}</style><body>{}<div id=w style='display: none'></div></body>", "v".repeat(200), "<p>shown</p>".repeat(200)));
            eval(&mut h, &format!("var w = document.getElementById('w'); {build} 0"));
            let steady = rest(&mut h);
            if let Some(room) = limit {
                h.page.set_layout_limit(steady + room);
            }
            // Two times: the second loop changes the class of each second element before its read, as a script of a page does.
            let script = "var bad = 0, r = 0; for (const e of es) { const s = getComputedStyle(e); if (s.color != 'rgb(0, 0, 0)' || s.textShadow.length < 40 || s.getPropertyValue('--v').length != 200 || s.display != 'inline') bad++; } for (const e of es) { if (r++ % 2) e.className = 'k'; const s = getComputedStyle(e); if (s.color != (e.className ? 'rgb(4, 5, 6)' : 'rgb(0, 0, 0)') || s.textShadow.length < 40 || s.getPropertyValue('--v').length != 200 || s.display != 'inline') bad++; } bad";
            let start = std::time::Instant::now();
            let bad = eval(&mut h, script);
            let time = start.elapsed();
            let found = ends(&mut h);
            let shows = eval(&mut h, "document.querySelector('p').getBoundingClientRect().width > 0");
            (time, bad, found, shows, steady, h.page.layout_memory().1)
        };
        let far = run(None);
        let near = run(Some(room));
        eprintln!("hidden reads, {name}: {reads} reads far below the limit {:?}; with room for {room} bytes {:?}, wrong values {}, refusals {:?}, the peak of the count {} (steady {})", far.0, near.0, near.1, near.2, near.5, near.4);
        assert_eq!((far.1.as_str(), far.3.as_str()), ("0", "true"), "{name}");
        assert_eq!((near.1.as_str(), near.2.len(), near.3.as_str()), ("0", 0, "true"), "{name}: wrong values, refusals, and if the document shows, near the limit");
        assert!(near.0 < far.0 * 20 + std::time::Duration::from_millis(200), "{name}: {reads} reads need {:?} far below the limit and {:?} with room for {room} bytes", far.0, near.0);
    }
}

/// The same reads when one style does not fit: each read gives no value, the host gets one event, and the reads do
/// not each need the time of a cascade of the document.
#[test]
fn the_reads_of_styles_that_do_not_fit_end_the_document_one_time_in_linear_time() {
    let run = |n: usize, limit: bool| {
        let mut h = harness(&format!("<!doctype html><style>b {{ text-shadow: var(--l) }}</style><body>{}<div id=w style='display: none'></div></body>", "<p>shown</p>".repeat(200)));
        eval(&mut h, &format!("var w = document.getElementById('w'); w.innerHTML = '<p><b>t</b></p>'.repeat({n}); var es = [...w.querySelectorAll('b')]; 0"));
        let steady = rest(&mut h);
        if limit {
            h.page.set_layout_limit(steady + (64 << 10));
        }
        // The list of each read has 2000 shadows: about 100 KB.
        eval(&mut h, "document.documentElement.style.setProperty('--l', Array.from({ length: 2000 }, (_, i) => i + 'px 0 red').join(',')); 0");
        let start = std::time::Instant::now();
        let out = eval(&mut h, "var seen = {}; for (const e of es) { const k = getComputedStyle(e).textShadow.length; seen[k] = (seen[k] || 0) + 1; } JSON.stringify(seen)");
        (start.elapsed(), out, ends(&mut h))
    };
    let (far, near) = (run(1000, false), run(1000, true));
    eprintln!("reads that do not fit: 1000 reads without a limit {:?} {}; with the limit {:?} {} {:?}", far.0, far.1, near.0, near.1, near.2);
    assert_eq!(near.2.len(), 1, "{:?}", near);
    assert!(near.0 < far.0 * 20 + std::time::Duration::from_millis(200), "1000 reads need {:?} without a limit and {:?} when no style fits", far.0, near.0);
    common::assert_times("reads that do not fit", 500, 2000, 8, |n| run(*n, true).0);
}

/// The font of the context of an `OffscreenCanvas` in a worker: a long list of families, many states, and the
/// width of a text after `restore`.
#[test]
fn the_font_of_a_context_in_a_worker_works_with_long_values_and_many_states() {
    let mut h = workers::eval_worker(&[]);
    let script = "(() => { const g = new OffscreenCanvas(50, 50).getContext('2d'); const families = Array.from({ length: 60 }, (_, i) => '\"Family Name Number ' + i + '\"').join(', '); \
        g.font = 'bold 20px ' + families; const out = [g.font.length > 1400, g.measureText('abcd').width]; \
        g.font = '10px a'; let bad = 0; for (let i = 0; i < 10000; i++) { g.save(); g.font = (i % 50 + 1) + 'px f' + i; if (g.measureText('ab').width != i % 50 + 1) bad++; g.restore(); if (g.font != '10px a' || g.measureText('ab').width != 10) bad++; } out.push(bad); \
        for (let i = 1; i <= 500; i++) { g.font = i + 'px n' + i; g.save(); } for (let i = 500; i >= 1; i--) { g.restore(); if (g.font != i + 'px n' + i) bad++; } out.push(bad); \
        g.font = '12px ' + 'f'.repeat(5000); out.push(g.font); g.fillText('t', 1, 20); return out.join(); })()";
    assert_eq!(workers::ask(&mut h, script), "\"true,40,0,0,1px n1\"");
    assert_eq!(workers::errors(&mut h), [""; 0]);
}

/// What a script of a frame of another origin does to hold bytes of the layout limit in styles. `BIG(n)` is a text
/// of `n` bytes, and `list(n, k)` is a list of `n` shadows.
const FOREIGN_STYLES: &[(&str, &str)] = &[
    ("the styles of many elements", "document.body.insertAdjacentHTML('beforeend', '<p style=\"text-shadow: 1px 1px red, 2px 2px blue\">text</p>'.repeat(3000));"),
    ("the effects that a script keeps", "window.held = []; for (let i = 0; i < 300; i++) held.push(document.body.appendChild(document.createElement('p')).animate([{ textShadow: list(1000, i) }, { textShadow: list(1000, i + 1) }], { duration: 1e6, fill: 'both' }));"),
    ("the custom properties of style attributes", "for (let i = 0; i < 300; i++) document.body.appendChild(document.createElement('p')).setAttribute('style', '--v: ' + BIG(10000) + i);"),
];

/// The same with the values of style sheets.
const FOREIGN_SHEETS: &[(&str, &str)] = &[
    ("the values of a style element", "document.getElementById('s').textContent = Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + ' }').join(' ');"),
    ("the values of a sheet of a script", "const c = new CSSStyleSheet(); c.replaceSync(Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + ' }').join(' ')); document.adoptedStyleSheets = [c];"),
    ("the values of inserted rules", "const t = document.getElementById('s').sheet; for (let i = 0; i < 30; i++) t.insertRule('.a' + i + ' { --v: ' + BIG(100000) + i + ' }', 0);"),
    ("the keyframes of a sheet", "document.getElementById('s').textContent = Array.from({ length: 300 }, (_, i) => '@keyframes k' + i + ' { from { --v: ' + BIG(10000) + ' } to { --v: ' + i + ' } }').join(' ');"),
    ("the initial values of registered properties", "document.getElementById('s').textContent = Array.from({ length: 300 }, (_, i) => '@property --p' + i + ' { syntax: \"*\"; inherits: false; initial-value: ' + BIG(10000) + ' }').join(' ');"),
    ("the sheet of a shadow tree", "const e = document.body.appendChild(document.createElement('div')); e.attachShadow({ mode: 'open' }).innerHTML = '<style>' + Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + ' }').join(' ') + '</style><b>b</b>';"),
    ("the sheet of a frame in the frame", "const f = document.body.appendChild(document.createElement('iframe')); f.srcdoc = '<style>' + Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + ' }').join(' ') + '</style><b>b</b>';"),
];

/// A frame of another origin holds more bytes than the layout limit of the page permits. The page refuses the
/// document of the frame. The document of the page keeps its layout, and it can add content ("the foreign documents
/// hold at most one half"). Returns the cases that failed.
fn foreign_frame_above_the_limit(holds: &[(&str, &str)]) -> Vec<String> {
    const LIMIT: usize = 1 << 20;
    let mut failed = Vec::new();
    for (name, hold) in holds {
        let mut h = empty();
        h.page.set_layout_limit(LIMIT);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p><iframe id=f src='{B}/f'></iframe></body>")));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<!doctype html><style id=s></style><body><p>frame</p></body>"));
        h.page.navigate(&format!("{A}/"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        assert_eq!(ends(&mut h), [""; 0]);
        let before = count(&h);
        h.page.eval_in_frame(0, &format!("function BIG(n) {{ return 'x'.repeat(n); }} function list(n, k) {{ return Array.from({{ length: n }}, (_, i) => (i + k) + 'px 0 red').join(','); }} {hold} 0")).unwrap_or_else(|e| panic!("{name}: {e}"));
        run_frames(&mut h, 3, 20.0);
        let (found, with) = (ends(&mut h), count(&h));
        // The page changes its own document in each of 5 frames.
        let mut widths = Vec::new();
        for i in 0..5 {
            widths.push(eval(&mut h, &format!("document.body.appendChild(document.createElement('p')).textContent = 'new {i}'; [document.getElementById('top').getBoundingClientRect().width, document.body.lastChild.getBoundingClientRect().width].join()")));
            run_frames(&mut h, 2, 20.0);
        }
        let later = ends(&mut h);
        let (texts, last) = (texts(&mut h), count(&h));
        eprintln!("a foreign frame holds {name}: the page counts {before} bytes before, {with} after the script of the frame, and {last} 5 frames later; the limit is {LIMIT}; refusals {found:?}, then {later:?}; the widths of the paragraphs of the page {widths:?}; the page shows {} texts", texts.len());
        if found.is_empty() {
            failed.push(format!("{name}: the frame did not go above its part, and the case tests nothing (the count is {with})"));
        }
        // The document of the frame in the frame has the URL `about:srcdoc`.
        if !(found.iter().chain(&later).all(|url| url.starts_with(B) || (name.ends_with("in the frame") && url == "about:srcdoc")) && widths.iter().all(|w| w == "384,384") && texts.iter().any(|t| t == "top")) {
            failed.push(format!("{name}: the limit is {LIMIT}, and the page counts {last} bytes. The refusals: {found:?}, then {later:?}. The widths of the first and of the last paragraph of the page in 5 frames: {widths:?}. The page shows {texts:?}"));
        }
        // The frame goes away, and its bytes go away: the page shows its document.
        eval(&mut h, "document.getElementById('f').remove(); 0");
        let after = rest(&mut h);
        let width = eval(&mut h, "document.getElementById('top').getBoundingClientRect().width");
        if after > before + (64 << 10) || width != "384" {
            failed.push(format!("{name}: the page counts {after} bytes after the frame went away, and {before} before the script of the frame; the width of its first paragraph is {width}"));
        }
    }
    failed
}

#[test]
fn the_styles_of_a_foreign_frame_above_the_limit_do_not_end_the_document_of_the_page() {
    let failed = foreign_frame_above_the_limit(FOREIGN_STYLES);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn the_sheets_of_a_foreign_frame_above_the_limit_do_not_end_the_document_of_the_page() {
    let failed = foreign_frame_above_the_limit(FOREIGN_SHEETS);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A page has a frame of its own origin with a large sheet and a small frame of another origin. All documents
/// together fit in the limit, and the sheet of the frame of the origin of the page is larger than one half of the
/// limit. The page refuses no document: the half is the part of the foreign documents only.
#[test]
fn the_sheet_of_a_frame_of_the_origin_of_the_page_takes_nothing_from_the_foreign_part() {
    const LIMIT: usize = 1 << 20;
    let sheet: String = (0..380).map(|i| format!(".a{i} {{ --v{i}: {} }} ", "x".repeat(1000))).collect();
    let own = format!("<!doctype html><style>{sheet}</style><body><p>own</p></body>");
    let late = "<!doctype html><link rel=stylesheet href='/late.css'><body><p>own</p></body>";
    const FOREIGN: &str = "<!doctype html><style>@keyframes move { from { margin-left: 0 } to { margin-left: 50px } } p { animation: move 1s infinite alternate }</style><body><p>foreign</p></body>";
    let mut failed = Vec::new();
    for (name, frames, own_document) in [
        ("the frame of the page comes first", format!("<iframe src='/own'></iframe><iframe src='{B}/f'></iframe>"), &*own),
        ("the foreign frame comes first", format!("<iframe src='{B}/f'></iframe><iframe src='/own'></iframe>"), &*own),
        ("the sheet is a file", format!("<iframe src='{B}/f'></iframe><iframe src='/own'></iframe>"), late),
        ("the frame of the page comes later", format!("<iframe src='{B}/f'></iframe>"), &*own),
    ] {
        let mut h = empty();
        h.page.set_layout_limit(LIMIT);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p>{frames}</body>")));
        h.net.respond("GET", &format!("{A}/own"), ScriptedResponse::html(own_document));
        h.net.respond("GET", &format!("{A}/late.css"), css(&sheet));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(FOREIGN));
        h.page.navigate(&format!("{A}/"));
        let mut found = Vec::new();
        // The page pumps one time for each frame of the animation while the documents load.
        for i in 0..40 {
            h.clock.advance(20.0);
            h.page.pump();
            h.page.display_list();
            found.extend(ends(&mut h));
            if i == 10 && !frames.contains("/own") {
                eval(&mut h, "document.body.appendChild(document.createElement('iframe')).src = '/own'; 0");
            }
        }
        let shown = texts(&mut h);
        eprintln!("{name}: the page counts {} bytes, the limit is {LIMIT}; refusals {found:?}; the page shows {shown:?}", count(&h));
        assert!(count(&h) > LIMIT / 2 && count(&h) < LIMIT, "{name}: {}", count(&h));
        if !found.is_empty() || shown != ["foreign", "own", "top"] {
            failed.push(format!("{name}: the page counts {} bytes, and the limit is {LIMIT}; refusals {found:?}; the page shows {shown:?}", count(&h)));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The values of a sheet of a `link`, of an imported sheet, and of a sheet that is not in use do not fit in the limit:
/// the page refuses the document. The refusal ends when the sheet goes away, and the page counts what it counted
/// before the sheet.
#[test]
fn a_refusal_for_the_sheet_of_a_link_ends_when_the_sheet_goes_away() {
    let large: String = (0..3000).map(|i| format!(".a{i} {{ --v{i}: {} }} ", "x".repeat(1000))).collect();
    let mut failed = Vec::new();
    for (name, add, take) in [
        ("a link", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/large.css'; document.head.appendChild(l);", "l.remove();"),
        ("a link with a new address", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/large.css'; document.head.appendChild(l);", "l.href = '/small.css';"),
        ("a link that is no style sheet", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/large.css'; document.head.appendChild(l);", "l.rel = 'author';"),
        ("an imported sheet", "var s = document.createElement('style'); s.textContent = '@import url(/large.css);'; document.head.appendChild(s);", "s.textContent = '@import url(/small.css);';"),
        ("an imported sheet whose rule goes away", "var s = document.createElement('style'); s.textContent = '@import url(/large.css); p { color: red }'; document.head.appendChild(s);", "s.sheet.deleteRule(0);"),
        ("a sheet for another medium", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.media = 'print'; l.href = '/large.css'; document.head.appendChild(l);", "l.remove();"),
        ("an alternative sheet", "var l = document.createElement('link'); l.rel = 'alternate stylesheet'; l.title = 'other'; l.href = '/large.css'; document.head.appendChild(l);", "l.remove();"),
    ] {
        let mut h = empty();
        h.page.set_layout_limit(1 << 20);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><body><p id=v>shown</p></body>"));
        h.net.respond("GET", &format!("{A}/large.css"), css(&large));
        h.net.respond("GET", &format!("{A}/small.css"), css("p { color: red }"));
        h.page.navigate(&format!("{A}/"));
        for _ in 0..4 {
            h.clock.advance(20.0);
            h.settle();
        }
        let before = rest(&mut h);
        eval(&mut h, &format!("{add} 0"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        let (with, found, width) = (count(&h), ends(&mut h), eval(&mut h, "document.getElementById('v').getBoundingClientRect().width"));
        eval(&mut h, &format!("{take} 0"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        let (after, width_after, later) = (rest(&mut h), eval(&mut h, "document.getElementById('v').getBoundingClientRect().width"), ends(&mut h));
        eprintln!("{name}: the page counts {before} bytes before the sheet, {with} with it (refusals {found:?}, width {width}), and {after} after it (refusals {later:?}, width {width_after})");
        // A sheet that the page does not parse counts nothing, and the document shows.
        // A refused document counts no sheet: the page dropped the parsed form of each of them.
        let refused = found.len() == 1 && width == "0" && with <= before;
        let free = found.is_empty() && width == "384" && with < before + 4096;
        if !(refused || free) || after > before + 4096 || width_after != "384" || !later.is_empty() {
            failed.push(format!("{name}: the page counts {before} bytes before the sheet, {with} with it (refusals {found:?}, width {width}), and {after} after it (refusals {later:?}, width {width_after})"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A navigation that ends without a new document (a response without content, a download) leaves the document of
/// the page and the document of a frame as they are: they keep their styles and show.
#[test]
fn a_navigation_without_a_new_document_leaves_the_styles() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>p { color: rgb(1, 2, 3) }</style><body><p id=top>top</p><iframe id=f src='/frame'></iframe></body>"));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html("<!doctype html><style>p { color: rgb(4, 5, 6) }</style><p>in the frame</p>"));
    h.net.respond("GET", &format!("{A}/nothing"), ScriptedResponse::new(204, "text/html", b""));
    h.net.respond("GET", &format!("{A}/file"), ScriptedResponse::new(200, "application/octet-stream", b"bytes").header("Content-Disposition", "attachment; filename=a.bin"));
    h.net.respond("GET", &format!("{A}/fails"), ScriptedResponse::error("no route"));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    let (want, want_texts, want_count) = (eval(&mut h, LOOK), texts(&mut h), rest(&mut h));
    assert!(want_texts.len() == 2 && want.contains("rgb(4, 5, 6)"), "{want} {want_texts:?}");
    for step in ["location.href = '/nothing'", "location.href = '/file'", "document.getElementById('f').src = '/nothing'", "document.getElementById('f').contentWindow.location = '/file'", "document.getElementById('f').src = '/frame#part'", "location.hash = 'here'; history.back()"] {
        eval(&mut h, &format!("{step}; 0"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        assert_eq!((eval(&mut h, LOOK), texts(&mut h), rest(&mut h), ends(&mut h)), (want.clone(), want_texts.clone(), want_count, vec![]), "{step}");
    }
}
