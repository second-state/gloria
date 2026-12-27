//! Attack tests of a review of the sheets of a refused document (docs/browser-design.md, section 9, "The layout
//! limit", "A refused document has no parsed sheet"): the text of a sheet that the document must not read, the
//! document after it comes back, a new sheet in the place of an old one near the limit, and the stop of the parser.

mod common;

use common::{empty, Harness};
use gloria::host::{FixedText, ManualClock, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::navigate::PageEvent;
use gloria::page::{Hosts, Page, Viewport};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{}: {e}", &code[..code.len().min(300)]));
    h.settle();
    out
}

/// The URLs of the `PageEvent::OutOfMemory` that the host got.
fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

/// Advances the time of the page by `frames` frames of 20 milliseconds.
fn run_frames(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        h.clock.advance(20.0);
        h.page.pump();
        h.page.display_list();
    }
}

fn count(h: &Harness) -> usize {
    h.page.layout_memory().0
}

fn css(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", text.as_bytes())
}

/// The texts of the display list, in order.
fn texts(h: &mut Harness) -> Vec<String> {
    run_frames(h, 3);
    let mut out = h.texts();
    out.sort();
    out
}

/// Loads the document at `http://a.test/`.
fn load(h: &mut Harness) {
    h.page.navigate(&format!("{A}/"));
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// Makes the page refuse its document: a limit of one byte and a change.
fn refuse(h: &mut Harness) {
    h.page.set_layout_limit(1);
    eval(h, "document.body.appendChild(document.createElement('u')).id = 'refusal'; 0");
    run_frames(h, 2);
    assert_eq!(ends(h), [format!("{A}/")]);
}

/// Makes the page refuse its document, and leaves room for its small sheets: the elements of the document have more
/// bytes than the limit. So the page can still parse the sheets and load their imports.
fn refuse_the_elements(h: &mut Harness) {
    h.page.set_layout_limit(256 << 10);
    eval(h, "const u = document.createElement('u'); u.id = 'refusal'; u.innerHTML = '<u>x</u>'.repeat(1000); document.body.appendChild(u); 0");
    run_frames(h, 2);
    assert_eq!(ends(h), [format!("{A}/")]);
}

/// Gives the page room again, with a change of the document and of the documents of its frames.
fn restore(h: &mut Harness) {
    run_frames(h, 1);
    ends(h);
    h.page.set_layout_limit(256 << 20);
    eval(h, "document.getElementById('refusal').remove(); for (const f of document.querySelectorAll('iframe')) if (f.contentDocument) f.contentDocument.body.appendChild(f.contentDocument.createElement('u')).remove(); 0");
    run_frames(h, 3);
    assert_eq!(ends(h), [""; 0]);
}

/// A generator of numbers with a seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The lines of two texts that are different, for a message.
fn differences(got: &str, want: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (got.lines().collect(), want.lines().collect());
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or("(no line)"), b.get(i).copied().unwrap_or("(no line)"));
        if x != y {
            out.push(format!("  line {i}: {x}\n  wanted: {y}"));
        }
    }
    out.join("\n")
}

/// A text without the lines of the resource timing: a page that parses a sheet later loads its imports later.
fn no_resources(text: &str) -> String {
    text.lines().filter(|l| !l.starts_with("resources ")).collect::<Vec<_>>().join("\n")
}

/// The mark in the text of each file that the document must not read.
const MARK: &str = "SECRETMARK";

/// Reads each sheet object that a script can reach, and tries each operation that changes one. The result has each
/// text that the script got, and the name of each error.
const PROBE: &str = "var held = window.held || (window.held = []); \
    function rulesOf(t, depth) { if (t === null || t === undefined) return 'null'; let out; try { out = [...t.cssRules].map(r => r.cssText + (r.styleSheet !== undefined && depth < 6 ? ' [' + rulesOf(r.styleSheet, depth + 1) + ']' : '')).join(' '); } catch (e) { out = e.name; } \
        try { out += ' rules:' + [...t.rules].map(r => r.cssText).join(' '); } catch (e) { out += ' rules:' + e.name; } \
        return out + ' href:' + t.href + ' media:' + t.media.mediaText + ' disabled:' + t.disabled + ' title:' + t.title + ' owner:' + (t.ownerNode ? t.ownerNode.id : t.ownerRule ? 'rule' : 'none'); } \
    function changes(t) { if (t === null || t === undefined) return 'null'; const out = []; let n = 0; try { n = t.cssRules.length; } catch (e) { } \
        for (const [name, f] of [['insert', () => t.insertRule('.probe { top: 1px }', n)], ['read', () => t.cssRules[n].cssText], ['style', () => t.cssRules[n].style.cssText], ['delete', () => t.deleteRule(n)], ['add', () => t.addRule('.probe', 'top: 1px', n)], ['remove', () => t.removeRule(n)], ['replace', () => t.replaceSync('.probe { top: 1px }')], ['length', () => t.cssRules.length], ['item', () => t.cssRules.item(0).cssText]]) { try { out.push(name + '=' + f()); } catch (e) { out.push(name + ':' + e.name); } } return out.join(); } \
    function probe(doc) { const out = []; \
        out.push('colors ' + [...doc.querySelectorAll('p')].map(p => getComputedStyle(p).color + '/' + getComputedStyle(p).backgroundColor).join()); \
        for (const t of doc.styleSheets) out.push('list ' + rulesOf(t, 0) + ' ' + changes(t)); \
        for (const e of doc.querySelectorAll('link, style')) { out.push('element ' + e.id + ' ' + rulesOf(e.sheet, 0) + ' ' + changes(e.sheet)); if (e.sheet && !held.includes(e.sheet)) held.push(e.sheet); } \
        for (const t of held) { out.push('held ' + rulesOf(t, 0) + ' ' + changes(t)); try { for (const r of t.cssRules) if (r.styleSheet && !held.includes(r.styleSheet)) held.push(r.styleSheet); } catch (e) { } } \
        out.push('resources ' + performance.getEntriesByType('resource').map(e => e.name).sort().join()); \
        out.push('fonts ' + [...doc.fonts].map(f => f.family).join()); \
        return out.join('\\n'); } 0";

/// What a script does to the `link` of a file that it must not read.
const OPAQUE_STEPS: &[&str] = &[
    "0",
    "x.sheet.media.mediaText = 'screen'",
    "x.sheet.disabled = true",
    "x.sheet.disabled = false",
    "x.sheet.media.appendMedium('print'); x.sheet.media.deleteMedium('print')",
    "x.media = 'all'",
    "x.title = 'set'",
    "x.rel = 'alternate stylesheet'",
    "x.rel = 'stylesheet'",
    "x.disabled = true",
    "x.disabled = false",
    "x.crossOrigin = 'anonymous'",
    "x.removeAttribute('crossorigin')",
    "x.href = '/redirect.css'",
    "x.href = 'http://b.test/secret.css'",
    "x.integrity = 'sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='",
    "x.removeAttribute('integrity')",
    "window.other = document.implementation.createHTMLDocument(''); other.head.appendChild(x)",
    "document.head.appendChild(x)",
    "document.getElementById('f').contentDocument.head.appendChild(x)",
    "document.head.appendChild(x)",
    "window.copy = x.cloneNode(); copy.id = 'copy'; document.head.appendChild(copy)",
    "copy.remove()",
    "document.getElementById('s').sheet.insertRule('@import url(\"http://b.test/late.css\");', 0)",
    "document.getElementById('s').sheet.cssRules[0].styleSheet",
    "document.getElementById('s').sheet.deleteRule(0)",
    "document.getElementById('s').textContent += ' .k9 { top: 0 }'",
    "x.remove(); document.head.insertBefore(x, document.head.firstChild)",
    "window.root = document.getElementById('host').attachShadow({ mode: 'open' }); root.appendChild(x.cloneNode()).id = 'inner'",
    "root.firstChild.sheet",
    "root.innerHTML = '<style id=si>@import url(\"http://b.test/inner.css\");</style><p>shadow</p>'",
];

/// A page whose document has four files of another origin without a CORS check: the file of a `link`, a file that
/// this file imports, a file that a `style` element imports, and a file after a redirect.
fn page_with_opaque_sheets() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>@import url(\"{B}/inner.css\"); p {{ margin: 0 }}</style>\
        <link id=x rel=stylesheet href='{B}/secret.css'><link id=r rel=stylesheet href='/redirect.css'><link id=own rel=stylesheet href='/own.css'>\
        <body><p class=k1>one</p><p class=k2>two</p><p class=k3>three</p><p class=k4>four</p><section id=host></section><iframe id=f src='/frame'></iframe></body>")));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html("<!doctype html><head></head><body><p class=k1>frame</p></body>"));
    h.net.respond("GET", &format!("{A}/own.css"), css(".k4 { color: rgb(40, 40, 40) }"));
    h.net.respond("GET", &format!("{A}/redirect.css"), ScriptedResponse::redirect(302, &format!("{B}/after.css")));
    h.net.respond("GET", &format!("{B}/after.css"), css(&format!(".k3 {{ color: rgb(3, 3, 3) }} .{MARK}-after {{ top: 3px }}")));
    h.net.respond("GET", &format!("{B}/secret.css"), css(&format!("@import url(deep.css); .k1 {{ color: rgb(1, 1, 1) }} .k1 {{ background-image: url(hidden-{MARK}.png) }} .{MARK}-link {{ top: 0 }} @font-face {{ font-family: marked; src: url(hidden-{MARK}.ttf) }}")));
    h.net.respond("GET", &format!("{B}/deep.css"), css(&format!(".k1 {{ background-color: rgb(10, 10, 10) }} .{MARK}-deep {{ top: 1px }}")));
    h.net.respond("GET", &format!("{B}/inner.css"), css(&format!(".k2 {{ color: rgb(2, 2, 2) }} .{MARK}-inner {{ top: 2px }}")));
    h.net.respond("GET", &format!("{B}/late.css"), css(&format!(".k2 {{ background-color: rgb(20, 20, 20) }} .{MARK}-late {{ top: 2px }}")));
    load(&mut h);
    eval(&mut h, PROBE);
    eval(&mut h, "var x = document.getElementById('x'); 0");
    h
}

/// The page keeps the text of a file that the document must not read, to parse it again after a refusal. A script
/// tries each way to that text before the refusal, while the page refuses the document, and after the document came
/// back. It gets what it gets on a page that never refused its document, and never a rule of such a file.
#[test]
fn a_script_does_not_read_the_kept_text_of_a_file_of_another_origin() {
    let step = |h: &mut Harness, code: &str| {
        let made = h.page.eval(&format!("try {{ {code}; 'ok' }} catch (e) {{ e.name }}")).unwrap();
        run_frames(h, 4);
        let frame = eval(h, "(() => { const d = document.getElementById('f').contentDocument; return d ? probe(d) : 'none'; })()");
        let other = eval(h, "window.other ? probe(other) : 'none'");
        format!("{made}\n{}\nframe: {frame}\nother: {other}", eval(h, "probe(document)"))
    };
    let mut plain = page_with_opaque_sheets();
    let want: Vec<String> = OPAQUE_STEPS.iter().map(|code| step(&mut plain, code)).collect();
    // The page without a refusal gives the script no rule of the four files, and it applies their rules.
    assert!(want[0].contains("SecurityError") && want[0].contains("colors rgb(1, 1, 1)/rgb(10, 10, 10),rgb(2, 2, 2)/rgba(0, 0, 0, 0),rgb(3, 3, 3)/rgba(0, 0, 0, 0),rgb(40, 40, 40)/rgba(0, 0, 0, 0)"), "{}", want[0]);
    for (code, got) in OPAQUE_STEPS.iter().zip(&want) {
        assert!(!got.contains(MARK), "{code}: {got}");
    }
    // The document is refused for all steps.
    let mut h = page_with_opaque_sheets();
    refuse_the_elements(&mut h);
    let mut failed = Vec::new();
    for (code, want) in OPAQUE_STEPS.iter().zip(&want) {
        let got = step(&mut h, code);
        assert!(!got.contains(MARK), "refused, {code}: {got}");
        // A refused document has no computed style: all but the colors is the same.
        let sheets = |text: &str| text.lines().filter(|l| !l.contains("colors ") && !l.starts_with("fonts ")).collect::<Vec<_>>().join("\n");
        if no_resources(&sheets(&got)) != no_resources(&sheets(want)) {
            failed.push(format!("refused, {code}:\n{}", differences(&no_resources(&sheets(&got)), &no_resources(&sheets(want)))));
        }
    }
    restore(&mut h);
    let got = step(&mut h, "0");
    assert!(!got.contains(MARK), "{got}");
    let want_end = step(&mut plain, "0");
    if no_resources(&got) != no_resources(&want_end) {
        failed.push(format!("after all steps:\n{}", differences(&no_resources(&got), &no_resources(&want_end))));
    }
    // The page refuses the document before each step, and the document comes back after it.
    let mut h = page_with_opaque_sheets();
    for (code, want) in OPAQUE_STEPS.iter().zip(&want) {
        refuse(&mut h);
        let made = h.page.eval(&format!("try {{ {code}; 'ok' }} catch (e) {{ e.name }}")).unwrap();
        run_frames(&mut h, 2);
        restore(&mut h);
        let got = step(&mut h, "0");
        assert!(!got.contains(MARK), "{code}: {got}");
        let got = got.replacen("ok", &made, 1);
        if no_resources(&got) != no_resources(want) {
            failed.push(format!("a refusal around {code}:\n{}", differences(&no_resources(&got), &no_resources(want))));
        }
    }
    assert!(failed.is_empty(), "{} differences\n{}", failed.len(), failed.join("\n\n"));
}

/// 300 rules whose values count about 1000 bytes each.
fn fill(tag: &str) -> String {
    (0..300).map(|i| format!(".{tag}{i} {{ --{tag}{i}: {} }} ", "x".repeat(1000))).collect()
}

/// 300 declarations whose values count about 1000 bytes each.
fn fill_declarations(tag: &str) -> String {
    (0..300).map(|i| format!("--{tag}{i}: {}; ", "x".repeat(1000))).collect()
}

/// Sheets whose last part hides or moves the element `#secret`, after or beside values of 300 KB. Each has the
/// content of the `head` element, a script that runs after the load, the expression that reads the effect of the
/// last part, and the result of the expression on a page without a limit.
fn cut_cases() -> Vec<(&'static str, String, String, &'static str, &'static str)> {
    let display = "getComputedStyle(document.getElementById('secret')).display";
    let margin = "getComputedStyle(document.getElementById('secret')).marginLeft";
    let big = "x".repeat(300_000);
    let style = |css: String| format!("<style>{css}</style>");
    vec![
        ("the last rule of a sheet", style(format!("{} #secret {{ display: none }}", fill("a"))), String::new(), display, "none"),
        ("the last rule in nested blocks", style(format!("@layer l {{ @supports (color: red) {{ @media all {{ {} #secret {{ display: none }} }} }} }}", fill("a"))), String::new(), display, "none"),
        ("the last declaration of a rule", style(format!("#secret {{ {} display: none }}", fill_declarations("a"))), String::new(), display, "none"),
        ("the last nested rule of a rule", style(format!("body {{ {} & #secret {{ display: none }} }}", fill("a").replace(".a", "& .a"))), String::new(), display, "none"),
        ("an important declaration after the values", style(format!("#secret {{ display: block }} {} #secret {{ display: none !important }}", fill("a"))), String::new(), display, "none"),
        ("a second sheet", format!("{}{}", style(fill("a")), style("#secret { display: none }".to_string())), String::new(), display, "none"),
        ("a rule before the values", style(format!("#secret {{ display: none }} {}", fill("a"))), String::new(), display, "none"),
        ("the last keyframe of a rule", style(format!("@keyframes k {{ from {{ {} margin-left: 100px }} to {{ margin-left: 100px }} }} #secret {{ animation: k 1000s }}", fill_declarations("a"))), String::new(), margin, "100px"),
        ("keyframes after the values", style(format!("{} @keyframes k {{ from {{ margin-left: 100px }} to {{ margin-left: 100px }} }} #secret {{ animation: k 1000s }}", fill("a"))), String::new(), margin, "100px"),
        // The parser drops an important declaration of a keyframe after it read the block.
        ("a keyframe with an important declaration that the parser drops", style(format!("@keyframes k {{ from {{ --junk: {big} !important; margin-left: 100px }} to {{ margin-left: 100px }} }} #secret {{ animation: k 1000s }}")), String::new(), margin, "100px"),
        ("a keyframe with a property of an animation that the parser drops", style(format!("@keyframes k {{ from {{ animation-name: {}; margin-left: 100px }} to {{ margin-left: 100px }} }} #secret {{ animation: k 1000s }}", (0..30_000).map(|i| format!("n{i}")).collect::<Vec<_>>().join(", "))), String::new(), margin, "100px"),
        // The parser drops the declarations that an `@position-try` rule does not take.
        ("a position-try rule with a declaration that the parser drops", style(format!("@position-try --t {{ --junk: {big}; left: 5px; top: 77px }} #secret {{ position: absolute; left: 10000px; top: 0; width: 10px; height: 10px; margin: 0; position-try-fallbacks: --t }}")), String::new(), "document.getElementById('secret').getBoundingClientRect().x + ''", "5"),
        ("a registered property after the values", style(format!("{} @property --reg {{ syntax: '<length>'; inherits: false; initial-value: 7px }}", fill("a"))), String::new(), "getComputedStyle(document.getElementById('secret')).getPropertyValue('--reg')", "7px"),
        ("a sheet of a script", String::new(), format!("const t = new CSSStyleSheet(); t.replaceSync({:?}); document.adoptedStyleSheets = [t];", format!("{} #secret {{ display: none }}", fill("a"))), display, "none"),
        ("rules of a script", "<style id=s>#secret { display: none }</style>".to_string(), format!("const t = document.getElementById('s').sheet; for (let i = 0; i < 300; i++) t.insertRule('.a' + i + ' {{ --a' + i + ': {} }}', 0);", "x".repeat(1000)), display, "none"),
        ("the file of a link", "<link rel=stylesheet href='/last.css'>".to_string(), String::new(), display, "none"),
        ("a file that a file imports", "<link rel=stylesheet href='/outer.css'>".to_string(), String::new(), display, "none"),
        ("a sheet in a shadow tree", String::new(), format!("const root = document.getElementById('host').attachShadow({{ mode: 'open' }}); root.innerHTML = {:?};", format!("<style>{} :host {{ display: none }}</style><slot></slot>", fill("a"))), "getComputedStyle(document.getElementById('host')).display", "none"),
    ]
}

/// One load of a case of `cut_cases` with a limit. Returns the events of the host, the result of the expression, the
/// count, and the texts that the page shows.
fn cut_run(case: &(&str, String, String, &str, &str), limit: Option<usize>) -> (Vec<String>, String, usize, Vec<String>) {
    let mut h = empty();
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{}<body><p>shown</p><p id=secret>secret</p><section id=host>hosted</section></body>", case.1)));
    h.net.respond("GET", &format!("{A}/last.css"), css(&format!("{} #secret {{ display: none }}", fill("a"))));
    h.net.respond("GET", &format!("{A}/outer.css"), css(&format!("@import url(/in.css); {}", fill("a"))));
    h.net.respond("GET", &format!("{A}/in.css"), css(&format!("{} #secret {{ display: none }}", fill("b"))));
    load(&mut h);
    if !case.2.is_empty() {
        eval(&mut h, &format!("{} 0", case.2));
    }
    run_frames(&mut h, 4);
    let (found, value) = (ends(&mut h), eval(&mut h, case.3));
    let shown = texts(&mut h);
    (found, value, count(&h), shown)
}

/// Loads a case with each limit from almost nothing to more than the page needs. Returns the count without a limit,
/// the number of refusals, and the limits with a wrong result: a document that shows without the effect of the last
/// part of its sheet, or a refusal that shows something.
#[allow(clippy::type_complexity)]
fn cut_sweep(case: &(&str, String, String, &str, &str)) -> (usize, usize, Vec<String>) {
    let (found, value, all, shown) = cut_run(case, None);
    assert_eq!((found, value.as_str()), (vec![], case.4), "{}", case.0);
    let secret = shown.iter().any(|t| t == "secret" || t == "hosted");
    // A debug build and a run with `GLORIA_GC_STRESS` try each fourth limit.
    let step = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 4 } else { 1 };
    let limits: Vec<usize> = (1..=40).step_by(step).map(|i| i * 10_000).chain([all.saturating_sub(5000), all + 5000, all + 150_000, all + 400_000]).collect();
    let (mut refusals, mut wrong, tried) = (0, Vec::new(), limits.len());
    for limit in limits {
        let (found, value, held, shown) = cut_run(case, Some(limit));
        if found.is_empty() {
            // The document shows: it has all rules.
            if value != case.4 || shown.iter().any(|t| t == "secret" || t == "hosted") != secret || !shown.iter().any(|t| t == "shown") {
                wrong.push(format!("limit {limit}: {:?} (the page counts {held}, shows {shown:?})", &value[..value.len().min(40)]));
            }
        } else {
            refusals += 1;
            if found != [format!("{A}/")] || !shown.is_empty() || held > 1024 {
                wrong.push(format!("limit {limit}: refusals {found:?}, the page counts {held} and shows {shown:?}"));
            }
        }
    }
    eprintln!("{}: the page counts {all} bytes without a limit; {refusals} of {tried} limits gave a refusal; {} wrong", case.0, wrong.len());
    (all, refusals, wrong)
}

/// The cases of `cut_cases` in which the parser of a sheet drops a block after it cut the block.
const DROPPED_BLOCKS: &[&str] = &["the last keyframe of a rule", "a keyframe with an important declaration that the parser drops", "a position-try rule with a declaration that the parser drops"];

/// The parser of a sheet stops when the document has no room for one more value. A sheet that the parser cut must
/// never be the sheet that the document shows: with each limit, the document shows all rules of its sheets, or the
/// page refuses it and it shows nothing.
#[test]
fn a_document_shows_a_whole_sheet_or_nothing_at_each_limit() {
    let mut failed = Vec::new();
    for case in cut_cases().iter().filter(|c| !DROPPED_BLOCKS.contains(&c.0)) {
        let (all, refusals, wrong) = cut_sweep(case);
        assert!(refusals > 0, "{}", case.0);
        if !wrong.is_empty() {
            failed.push(format!("{} (want {:?}, {all} bytes without a limit):\n  {}", case.0, case.4, wrong.join("\n  ")));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The same for a keyframe and for an `@position-try` rule with more values than the document has room for. The
/// parser stops in the block of declarations, the rule parser then drops the block as not valid, the values of the
/// block go out of the count, and the parser reads the rest of the sheet. The counter records that the parser
/// stopped (`count::take_cut`), so the page refuses the document. Before that record, the document showed with an
/// animation without its first keyframe, or with a box at a wrong place.
#[test]
fn a_keyframe_or_a_position_try_rule_that_the_parser_cut_is_not_shown() {
    let mut failed = Vec::new();
    for case in cut_cases().iter().filter(|c| DROPPED_BLOCKS.contains(&c.0)) {
        let (all, _, wrong) = cut_sweep(case);
        if !wrong.is_empty() {
            failed.push(format!("{} (want {:?}, {all} bytes without a limit): {} limits, for example\n  {}", case.0, case.4, wrong.len(), wrong[..wrong.len().min(3)].join("\n  ")));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A document with a running animation of CSS, and a limit near the count of the document. The page shows the
/// document, or it refuses it one time and shows nothing. It does not do both in turns: a frame of an animation
/// starts a new attempt only if the document has more room than the attempt that the page refused
/// (`Core::retry_fits`). Before that rule, with a limit of 0 to 750 bytes above the count, the host got 58 events in
/// 100 frames, and the page parsed the sheet of 300 KB 50 times.
#[test]
fn a_document_with_an_animation_near_the_limit_is_refused_at_most_one_time() {
    let run = |limit: Option<usize>| {
        let mut h = empty();
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>{} @keyframes k {{ from {{ margin-left: 0 }} to {{ margin-left: 100px }} }} #secret {{ animation: k 1s infinite alternate }}</style><body><p>shown</p><p id=secret>secret</p></body>", fill("a"))));
        load(&mut h);
        let (mut events, mut shown, mut most, parsed) = (ends(&mut h).len(), 0, 0, gloria::work::sheets());
        for _ in 0..100 {
            run_frames(&mut h, 1);
            events += ends(&mut h).len();
            shown += usize::from(h.texts().iter().any(|t| t == "shown"));
            most = most.max(count(&h));
        }
        (events, shown, most, gloria::work::sheets() - parsed)
    };
    let (events, shown, all, parsed) = run(None);
    assert_eq!((events, shown, parsed), (0, 100, 0));
    let mut failed = Vec::new();
    for limit in (all - 1000..=all + 2000).step_by(250) {
        let (events, shown, most, parsed) = run(Some(limit));
        eprintln!("limit {limit} (the largest count without a limit is {all}): {events} refusals in 100 frames, {shown} frames show the document, the largest count is {most}, the page parsed {parsed} sheets of 300 KB");
        if events > 1 || (events == 1 && shown > 2) {
            failed.push(format!("limit {limit}: {events} refusals in 100 frames, {shown} frames show the document, and the page parsed {parsed} sheets"));
        }
    }
    assert!(failed.is_empty(), "the largest count without a limit is {all}\n{}", failed.join("\n"));
}

/// A sheet with 300 rules of about 1000 bytes that gives the paragraphs the margin `k`.
fn margins(k: usize) -> String {
    (0..300).map(|i| format!(".a{i} {{ margin-left: {k}px; --v{i}: {} }} ", "x".repeat(1000))).collect()
}

/// What a script and a user see of the state of the document of `stateful_page`.
const STATE: &str = "(() => { const q = id => document.getElementById(id), out = []; \
    out.push('focus ' + (document.activeElement && document.activeElement.id) + ' ' + q('inp').selectionStart + '-' + q('inp').selectionEnd + ' ' + q('inp').value + ' ' + q('ta').value.length + ' ' + q('ta').scrollTop); \
    out.push('selection ' + getSelection().toString()); \
    out.push('scroll ' + scrollY + ' ' + q('scroller').scrollTop); \
    out.push('animations ' + document.getAnimations().map((a, i) => (a.animationName || a.transitionProperty) + ' ' + a.playState + ' ' + Math.round(a.currentTime) + ' ' + (a === anims[i])).join()); \
    out.push('kept ' + anims.map(a => a.playState + ' ' + Math.round(a.currentTime)).join()); \
    out.push('styles ' + [getComputedStyle(q('anim')).marginLeft, getComputedStyle(q('trans')).marginLeft, getComputedStyle(q('late')).marginLeft, getComputedStyle(q('hov')).marginLeft, getComputedStyle(q('sel')).marginLeft, getComputedStyle(document.querySelector('.a7')).marginLeft].map(v => Math.round(parseFloat(v))).join()); \
    out.push('open ' + [q('det').open, q('pop').matches(':popover-open'), q('dlg').open, q('modal').matches(':modal'), q('req').matches(':invalid'), q('req').matches(':user-invalid'), q('hov').matches(':hover'), q('check').checked].join()); \
    out.push('pixel ' + [...q('cv').getContext('2d').getImageData(2, 2, 1, 1).data].join()); \
    out.push('image ' + q('img').complete + ' ' + q('img').naturalWidth + ' ' + q('img').getBoundingClientRect().width); \
    out.push('rects ' + ['anim', 'inp', 'scroller', 'det', 'pop', 'dlg', 'hov'].map(id => { const r = q(id).getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join(' '); }).join()); \
    out.push('log ' + log.splice(0).join()); return out.join('\\n'); })()";

/// A page whose document has state of each kind: the focus and the selection of a text control, a selection of the
/// document, scroll offsets, a running animation and a running transition with their objects, an open `details`
/// element, a popover, two dialogs, a control that the user made not valid, a pointer over an element, pixels of a
/// canvas, an image, and observers. The sheet of the element `s` has 300 KB of values.
fn stateful_page() -> Harness {
    let body: String = (0..300).map(|i| format!("<p class='a{i}'>text {i}</p>")).collect();
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>{}</style>\
        <style>@keyframes move {{ from {{ margin-left: 0 }} to {{ margin-left: 200px }} }} #anim {{ animation: move 10s linear }} #late.on {{ animation: move 10s linear 100ms }} \
        #trans {{ transition: margin-left 10s linear; margin-left: 0 }} #trans.go {{ margin-left: 100px }} #scroller {{ height: 50px; overflow: auto }} p {{ margin-top: 0; margin-bottom: 0 }} \
        @font-face {{ font-family: web; src: url(/web.ttf) }} #hov {{ font-family: web, monospace; background-image: url(/back.png) }} #hov:hover {{ color: rgb(1, 2, 3) }} #hov {{ transition: margin-left 5s linear }}</style>\
        <body><p id=hov>hover</p><form><input id=req required><input id=check type=checkbox></form><p id=anim>anim</p><p id=trans>trans</p><p id=late>late</p><input id=inp value='hello world'><textarea id=ta rows=2></textarea>\
        <div id=scroller><div style='height: 500px'>tall</div></div><details id=det><summary>summary</summary><p>inside</p></details>\
        <div id=pop popover=manual>popover</div><dialog id=dlg>dialog</dialog><dialog id=modal>modal</dialog>\
        <canvas id=cv width=10 height=10></canvas><img id=img src='/dot.png' width=20 height=20><p id=sel>selected text</p>{body}</body>", margins(1))));
    h.net.respond("GET", &format!("{A}/dot.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &format!("{A}/back.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &format!("{A}/web.ttf"), ScriptedResponse::new(200, "font/ttf", b"not a font"));
    load(&mut h);
    eval(&mut h, "var log = [], q = id => document.getElementById(id); \
        for (const type of ['animationstart', 'animationend', 'animationcancel', 'animationiteration', 'transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'focus', 'blur', 'scroll', 'scrollend', 'toggle', 'beforetoggle', 'select', 'selectionchange', 'close', 'cancel', 'input', 'change', 'mouseover', 'mouseout', 'load', 'error']) document.addEventListener(type, e => log.push(type + ':' + (e.target.id || e.target.nodeName)), true); \
        addEventListener('resize', () => log.push('resize')); document.fonts.addEventListener('loadingdone', () => log.push('fonts')); \
        new IntersectionObserver(es => log.push('io:' + es.map(e => e.target.id + e.isIntersecting).join('+'))).observe(q('anim')); \
        new ResizeObserver(es => log.push('ro:' + es.map(e => e.target.id + Math.round(e.contentRect.width)).join('+'))).observe(q('trans')); \
        new PerformanceObserver(l => log.push('shift:' + l.getEntries().length)).observe({ type: 'layout-shift', buffered: true }); \
        new MutationObserver(l => log.push('mutation:' + l.length)).observe(document.body, { attributes: true, subtree: true }); \
        q('det').open = true; q('pop').showPopover(); q('dlg').show(); q('ta').value = 'line\\n'.repeat(30); q('ta').scrollTop = 40; q('inp').focus(); q('inp').setSelectionRange(2, 5); q('scroller').scrollTop = 120; getSelection().selectAllChildren(q('sel')); \
        q('cv').getContext('2d').fillStyle = 'rgb(10, 20, 30)'; q('cv').getContext('2d').fillRect(0, 0, 10, 10); \
        q('trans').getBoundingClientRect(); q('trans').className = 'go'; q('late').className = 'on'; scrollTo(0, 6); 0");
    run_frames(&mut h, 2);
    // The pointer is over the first paragraph, and the user changed a control.
    let at: Vec<f32> = eval(&mut h, "(r => [r.x + r.width / 2, r.y + r.height / 2])(q('check').getBoundingClientRect()).join()").split(',').map(|v| v.parse().unwrap()).collect();
    h.click(at[0], at[1]);
    h.moved(30.0, 5.0);
    eval(&mut h, "q('inp').focus(); q('inp').setSelectionRange(2, 5); var anims = document.getAnimations(); document.querySelector('.a7').getBoundingClientRect().x");
    run_frames(&mut h, 2);
    h
}

/// A PNG file with one red pixel.
fn png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xde, 0, 0, 0, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0, 0, 3, 1,
        1, 0, 0x18, 0xdd, 0x8d, 0xb0, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]
}

/// The changes of a sheet of `stateful_page`. The new sheet does not fit beside the old sheet and the old results.
const RESTARTS: &[&str] = &[
    "document.getElementById('s').textContent = sheets[0]",
    "var n = document.createElement('style'); n.textContent = sheets[1]; document.head.appendChild(n); document.getElementById('s').remove()",
    "adopted.replaceSync(sheets[0]); document.adoptedStyleSheets = [adopted]; n.remove()",
    "adopted.replaceSync(sheets[1])",
];

/// What the script does in the task of each change of `RESTARTS`: it starts an animation, starts a transition,
/// ends an animation and turns a transition back, and changes a transition that runs.
const WITH_STYLES: &[&str] = &[
    "q('sel').style.animation = 'move 5s linear'",
    "q('hov').style.marginLeft = '50px'",
    "q('late').className = ''; q('trans').className = ''",
    "q('hov').style.marginLeft = '10px'; q('det').open = false; q('pop').hidePopover(); q('anim').style.animationPlayState = 'paused'",
];

/// Makes the changes of `RESTARTS` on a page with room and on a page with a limit that has room for the results and
/// for one half of a second sheet. Returns the differences of what a script, a user, the host, and the network see.
/// The page frees the old sheet and the old results before the parser reads the new sheet (`Core::make_room`), so
/// the page with the limit does what the page with room does: it parses each new sheet one time, and no other sheet.
fn replacement_differences(also: &[&str]) -> Vec<String> {
    let run = |limited: bool| {
        let mut h = stateful_page();
        let steady = count(&h);
        eval(&mut h, &format!("var sheets = [{:?}, {:?}], adopted = new CSSStyleSheet(); 0", margins(2), margins(3)));
        if limited {
            h.page.set_layout_limit(steady + 150_000);
        }
        let mut out = vec![eval(&mut h, STATE)];
        let parsed = gloria::work::sheets();
        for (i, change) in RESTARTS.iter().enumerate() {
            eval(&mut h, &format!("{change}; {}; 0", also.get(i).unwrap_or(&"0")));
            let mut shown = 0;
            for _ in 0..5 {
                run_frames(&mut h, 1);
                shown += usize::from(h.texts().iter().any(|t| t == "hover"));
            }
            let events: Vec<String> = h.page.take_events().iter().map(|e| format!("{e:?}")).collect();
            out.push(format!("{}\nframes that show the document {shown}\nevents of the host {events:?}\nrequests {:?}", eval(&mut h, STATE), h.net.take_requests().iter().map(|r| r.url.clone()).collect::<Vec<_>>()));
        }
        (out, gloria::work::sheets() - parsed, steady)
    };
    let ((plain, plain_parsed, steady), (limited, parsed, _)) = (run(false), run(true));
    eprintln!("the page counts {steady} bytes; the 4 changes parse {plain_parsed} sheets on a page with room and {parsed} sheets with the limit");
    // The page with the limit did not start from nothing: it parsed no other sheet of the document again.
    assert_eq!(parsed, plain_parsed);
    assert!(plain[0].contains("focus inp 2-5 hello world 150 40") && plain[0].contains("selection selected text") && plain[0].contains("open true,true,true,false,true,false,true,true") && plain[0].contains("pixel 10,20,30,255"), "{}", plain[0]);
    let mut failed = Vec::new();
    for (i, (got, want)) in limited.iter().zip(&plain).enumerate() {
        if got != want {
            failed.push(format!("after {}:\n{}", if i == 0 { "the load".to_string() } else { format!("{}; {}", RESTARTS[i - 1], also.get(i - 1).unwrap_or(&"")) }, differences(got, want)));
        }
    }
    failed
}

/// A new sheet takes the place of an old one in a document near the limit. The two sheets do not fit together beside
/// the old results. The page frees the old sheet and the old results first, and the host gets no event. A script and
/// a user see no difference: the document has the state, the events, and the requests of the same document on a
/// page with room.
#[test]
fn a_new_sheet_near_the_limit_keeps_the_state_of_the_document() {
    let failed = replacement_differences(&[]);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The same, and the task of the new sheet changes styles too. The page keeps the styles before the change, so a
/// transition starts, a transition turns back, and an animation ends as on the page with room. An older form of the
/// page started the document from nothing without a report: it dropped the styles before the change, no transition
/// started, and a script got a `layout-shift` entry that the page with room does not give.
#[test]
fn a_new_sheet_near_the_limit_starts_and_turns_the_transitions_of_its_task() {
    let failed = replacement_differences(WITH_STYLES);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The document has no room for the new sheet, also without the old sheet and the old results. No state of the page
/// goes away without a report: the page refuses the document with one event, the document shows nothing, and the
/// frames after it parse nothing. With room and a change, the document comes back with the new sheet.
#[test]
fn a_new_sheet_without_room_is_one_refusal_and_the_document_comes_back() {
    for (i, change) in RESTARTS.iter().enumerate().take(2) {
        let mut h = stateful_page();
        let steady = count(&h);
        eval(&mut h, &format!("var sheets = [{:?}, {:?}], adopted = new CSSStyleSheet(); 0", margins(2), margins(3)));
        run_frames(&mut h, 2);
        assert_eq!(ends(&mut h), [""; 0]);
        // The styles and the display list of the document count more than this limit less one sheet.
        h.page.set_layout_limit(steady - 400_000);
        eval(&mut h, &format!("{change}; {}; 0", WITH_STYLES[i]));
        let (parsed, mut shown, mut events) = (gloria::work::sheets(), 0, Vec::new());
        for _ in 0..20 {
            run_frames(&mut h, 1);
            shown += usize::from(h.texts().iter().any(|t| t == "hover"));
            events.extend(ends(&mut h));
        }
        assert_eq!((events, shown), (vec![format!("{A}/")], 0), "{change}");
        // The values of the animations of the document stay in the count.
        assert!(count(&h) < 64 << 10, "{change}: {}", count(&h));
        // The document has running animations. A frame of an animation starts no attempt without more room.
        assert!(gloria::work::sheets() - parsed <= 3, "{change}: {}", gloria::work::sheets() - parsed);
        h.page.set_layout_limit(256 << 20);
        eval(&mut h, "document.body.appendChild(document.createElement('u')).remove(); 0");
        run_frames(&mut h, 3);
        assert_eq!(ends(&mut h), [""; 0], "{change}");
        assert!(h.texts().iter().any(|t| t == "hover"), "{change}");
        assert_eq!(eval(&mut h, "Math.round(parseFloat(getComputedStyle(document.querySelector('.a7')).marginLeft))"), ["2", "3"][i], "{change}");
    }
}

/// A page without a document whose text host takes the fonts of the page.
fn empty_with_fonts() -> Harness {
    let (net, clock) = (ScriptedNetwork::new(), ManualClock::new());
    let hosts = Hosts { text: Box::new(FixedText::with_web_fonts()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    Harness { page: Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 }), net, clock }
}

/// The rectangles and the styles of the elements of `mixed_page`, and what its sheet objects say.
const MIXED_LOOK: &str = "(() => { const out = []; const walk = (root, tag) => { for (const e of root.querySelectorAll('p, b, i, li, section, div')) { const r = e.getBoundingClientRect(), s = getComputedStyle(e); \
    out.push(tag + e.tagName + '.' + e.className + ':' + [r.x, r.y, r.width, r.height, s.color, s.backgroundColor, s.marginLeft, s.paddingLeft, s.textIndent, s.fontFamily, s.listStyleType, s.getPropertyValue('--v'), s.getPropertyValue('--reg'), s.getPropertyValue('--r1'), s.getPropertyValue('--r3'), getComputedStyle(e, '::before').content].join(' ')); if (e.shadowRoot) walk(e.shadowRoot, tag + '>'); } }; walk(document, ''); \
    const rules = t => { try { return [...t.cssRules].map(r => r.cssText + (r.styleSheet ? ' [' + rules(r.styleSheet) + ']' : '')).join(' '); } catch (e) { return e.name; } }; \
    out.push('sheets ' + [...document.styleSheets].map(t => (t.ownerNode ? t.ownerNode.id : 'none') + (t.disabled ? ' off' : '') + ' ' + t.media.mediaText + ':' + rules(t)).join(' | ')); out.push('adopted ' + document.adoptedStyleSheets.map(rules).join(' | ')); \
    out.push('animations ' + document.getAnimations().map(a => a.animationName || a.transitionProperty || 'script').join()); out.push('fonts ' + [...document.fonts].map(f => f.family + ' ' + f.status).join()); return out.join('\\n'); })()";

/// The changes of the sheets of `mixed_page`. A test calls `op(k, n)` with two random numbers.
const MIXED_OPS: &str = "var E = document.getElementById('e').sheet, made = 0, q = id => document.getElementById(id); \
    function op(k, n) { switch (k) { \
        case 0: E.insertRule('.c' + (n % 12) + ' { padding-left: ' + (n % 9) + 'px }', n % (E.cssRules.length + 1)); break; \
        case 1: if (E.cssRules.length > 1) E.deleteRule(n % E.cssRules.length); break; \
        case 2: adopted.replaceSync('.c' + (n % 12) + ' { color: rgb(9, ' + (n % 200) + ', 9) } b { --v: adopted' + n + ' }'); break; \
        case 3: { const l = q(['l', 'm', 'x', 't1', 't2', 'slow'][n % 6]); l.disabled = !l.disabled; break; } \
        case 4: q('m').media = ['(min-width: 300px)', '(min-width: 3000px)', 'print', ''][n % 4]; break; \
        case 5: { const t = q(['s', 'e', 'layers'][n % 3]).sheet; t.disabled = !t.disabled; break; } \
        case 6: { const old = q('extra'); if (old) old.remove(); else { const t = document.createElement('style'); t.id = 'extra'; t.textContent = '.c' + (n % 12) + ' { margin-left: ' + (n % 7) + 'px } @layer top { .c0 { color: rgb(0, 0, ' + (n % 200) + ') } }'; document.head.appendChild(t); } break; } \
        case 7: { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/late' + (made++ % 6) + '.css'; l.className = 'late'; l.id = 'late' + made; document.head.appendChild(l); break; } \
        case 8: { const ls = document.querySelectorAll('link.late'); if (ls.length) ls[n % ls.length].remove(); break; } \
        case 9: inner.replaceSync('i { color: rgb(12, ' + (n % 200) + ', 12) }'); root.adoptedStyleSheets = n % 3 ? [inner] : []; break; \
        case 10: try { CSS.registerProperty({ name: '--r' + (n % 5), syntax: '<length>', inherits: false, initialValue: (n % 9) + 'px' }); } catch (e) { } break; \
        case 11: document.querySelectorAll('p')[n % 12].classList.toggle('c' + ((n >> 4) % 12)); break; \
        case 12: document.getElementById('d').sheet.cssRules[0].styleSheet.insertRule('.c' + (n % 12) + ' { text-indent: ' + (n % 5) + 'px }', 0); break; \
        case 13: q('layers').textContent = ['@layer base, theme, top;', '@layer top, theme, base;', '@layer theme, base;'][n % 3]; break; \
        case 14: q('t1').title = ['one', 'two', ''][n % 3]; break; \
        case 15: document.adoptedStyleSheets = n % 2 ? [adopted] : [adopted, second]; break; \
        case 16: q('s').media = ['', 'screen', 'print'][n % 3]; break; \
        case 17: { const t = q('own').sheet; t.insertRule('.c' + (n % 12) + ' { text-indent: ' + (n % 5) + 'px }', t.cssRules.length); break; } \
        case 18: { const t = q('own').sheet; if (t.cssRules.length > 1) t.deleteRule(t.cssRules.length - 1); break; } \
        case 19: q('host').classList.toggle('c' + (n % 12)); break; \
    } } 0";

/// A page with each kind of rule and of sheet: cascade layers in three sheets, a registered property of a rule and
/// of a script, a font face, keyframes, a counter style, a container query, a scope, nested rules, imports with a
/// layer and with a condition, two files that import each other, a file that fails, a file of another origin, a
/// preferred and an alternative sheet, media queries, and sheets of scripts in the document and in a shadow tree.
fn mixed_page() -> Harness {
    let mut h = empty_with_fonts();
    let body: String = (0..12).map(|i| format!("<p class='c{i}'>paragraph {i}</p>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=layers>@layer base, theme, top;</style>\
        <style id=s>p {{ margin: 0 }} @layer theme {{ .c0 {{ color: rgb(0, 100, 0) }} }} @layer base {{ .c0 {{ color: rgb(100, 0, 0); background-color: rgb(1, 1, 1) }} }} \
        @property --reg {{ syntax: '<length>'; inherits: false; initial-value: 7px }} @font-face {{ font-family: web; src: url(/web.ttf) }} .c1 {{ font-family: web }} \
        @keyframes move {{ from {{ margin-left: 10px }} to {{ margin-left: 10px }} }} .c2 {{ animation: move 1000s; background-image: url(/back.png) }} @counter-style stars {{ system: cyclic; symbols: '*'; suffix: ' ' }} li {{ list-style: stars }} \
        section {{ container-type: inline-size }} @container (min-width: 100px) {{ .c3 {{ color: rgb(3, 3, 3) }} }} @scope (.scope) {{ b {{ color: rgb(4, 4, 4) }} }} \
        .c4 {{ color: rgb(40, 0, 0); & b {{ background-color: rgb(4, 40, 4) }} }} .c5::before {{ content: 'before' }}</style>\
        <link id=l rel=stylesheet href='/chain.css'><link id=own rel=stylesheet href='/own.css'><link id=m rel=stylesheet media='(min-width: 300px)' href='/media.css'><link id=print rel=stylesheet media=print href='/print.css'>\
        <link id=fail rel=stylesheet href='/fail.css'><link id=x rel=stylesheet href='{B}/other.css'><link id=t1 rel=stylesheet title=one href='/one.css'><link id=t2 rel='alternate stylesheet' title=two href='/two.css'>\
        <link id=slow rel=stylesheet href='/slow.css'><style id=d>@import url(/twice.css); .c6 {{ color: rgb(6, 6, 6) }}</style><style id=e>.c7 {{ color: rgb(7, 7, 7) }}</style>\
        <body>{body}<section><p class=c3>in a container</p></section><div class='scope c4'><b>bold</b></div><ul><li>item</li></ul><section id=host></section></body>")));
    h.net.respond("GET", &format!("{A}/web.ttf"), ScriptedResponse::new(200, "font/ttf", &[0, 1, 0, 0, 0, 0, 0, 0]));
    h.net.respond("GET", &format!("{A}/back.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &format!("{A}/chain.css"), css("@import url(/in1.css) layer(top); @import url(/in2.css) supports(display: grid); @import url(/no.css) supports(display: nothing); @import url(/cycle1.css); .c8 { color: rgb(8, 8, 8) }"));
    h.net.respond("GET", &format!("{A}/in1.css"), css(".c0 { color: rgb(0, 0, 100) } .c9 { margin-left: 9px }"));
    h.net.respond("GET", &format!("{A}/in2.css"), css(".c9 { color: rgb(9, 0, 0) }"));
    h.net.respond("GET", &format!("{A}/no.css"), css(".c9 { color: rgb(99, 99, 99) }"));
    h.net.respond("GET", &format!("{A}/cycle1.css"), css("@import url(/cycle2.css); .c10 { color: rgb(10, 0, 0) }"));
    h.net.respond("GET", &format!("{A}/cycle2.css"), css("@import url(/cycle1.css); .c10 { background-color: rgb(0, 10, 0) }"));
    h.net.respond("GET", &format!("{A}/own.css"), css(".c11 { color: rgb(11, 0, 0) }"));
    h.net.respond("GET", &format!("{A}/media.css"), css(".c11 { background-color: rgb(0, 11, 0) }"));
    h.net.respond("GET", &format!("{A}/print.css"), css("p { color: rgb(99, 99, 99) }"));
    h.net.respond("GET", &format!("{A}/fail.css"), ScriptedResponse::error("no route"));
    h.net.respond("GET", &format!("{B}/other.css"), css(".c5 { color: rgb(5, 5, 5) }"));
    h.net.respond("GET", &format!("{A}/one.css"), css(".c6 { background-color: rgb(1, 6, 1) }"));
    h.net.respond("GET", &format!("{A}/two.css"), css(".c6 { background-color: rgb(2, 6, 2) }"));
    h.net.respond("GET", &format!("{A}/slow.css"), css(".c7 { background-color: rgb(0, 7, 0) }"));
    h.net.respond("GET", &format!("{A}/twice.css"), css(".c8 { background-color: rgb(0, 8, 0) }"));
    for i in 0..6 {
        h.net.respond("GET", &format!("{A}/late{i}.css"), css(&format!("@import url(/in2.css); .c{i} {{ text-decoration-color: rgb({i}, 1, 1); margin-left: {i}px }}")));
    }
    load(&mut h);
    eval(&mut h, "var adopted = new CSSStyleSheet(), second = new CSSStyleSheet(), inner = new CSSStyleSheet(); adopted.replaceSync('.c9 { color: rgb(9, 9, 9) } b { --v: adopted }'); second.replaceSync('@layer top { .c1 { color: rgb(0, 1, 0) } }'); document.adoptedStyleSheets = [adopted]; \
        inner.replaceSync('i { color: rgb(12, 12, 12) }'); var root = document.getElementById('host').attachShadow({ mode: 'open' }); root.innerHTML = '<style>i { margin-left: 12px } :host { --v: host }</style><i>shadow</i>'; root.adoptedStyleSheets = [inner]; \
        CSS.registerProperty({ name: '--r1', syntax: '<length>', inherits: false, initialValue: '1px' }); 0");
    eval(&mut h, MIXED_OPS);
    run_frames(&mut h, 3);
    h
}

/// The files of `mixed_page` that the network holds in a part of the rounds.
const HELD: &[&str] = &["/slow.css", "/late1.css", "/late3.css", "/late4.css", "/in2.css"];

/// 200 rounds with a generator that has a seed. Two pages get the same changes of their sheets, and the network
/// holds and gives the same files. One of the two pages refuses its document before the changes of each second
/// round, and the document comes back after them. The two pages show the same, their sheet objects say the same,
/// and they made the same requests.
#[test]
fn a_document_that_comes_back_shows_what_a_page_without_a_refusal_shows() {
    let rounds = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 40 } else { 200 };
    for seed in [1u64, 0x9e37_79b9_7f4a_7c15] {
        let (mut plain, mut h) = (mixed_page(), mixed_page());
        assert_eq!((eval(&mut h, MIXED_LOOK), texts(&mut h)), (eval(&mut plain, MIXED_LOOK), texts(&mut plain)));
        let mut random = Random(seed);
        let (mut trail, mut errors) = (Vec::new(), 0);
        for round in 0..rounds {
            let refused = random.below(2) == 0;
            if refused {
                refuse(&mut h);
            }
            for _ in 0..1 + random.below(3) {
                match random.below(24) {
                    20 | 21 => {
                        for url in HELD {
                            plain.net.hold("GET", &format!("{A}{url}"));
                            h.net.hold("GET", &format!("{A}{url}"));
                        }
                        trail.push("hold".to_string());
                    }
                    22 | 23 => {
                        for url in HELD {
                            plain.net.release("GET", &format!("{A}{url}"));
                            h.net.release("GET", &format!("{A}{url}"));
                        }
                        trail.push("release".to_string());
                    }
                    k => {
                        let code = format!("try {{ op({k}, {}); 'ok' }} catch (e) {{ e.name }}", random.below(1000));
                        let (a, b) = (plain.page.eval(&code).unwrap(), h.page.eval(&code).unwrap());
                        trail.push(format!("{code} {a}{}", if refused { " (refused)" } else { "" }));
                        assert_eq!(b, a, "seed {seed}, round {round}: {:?}", &trail[trail.len().saturating_sub(12)..]);
                        errors += usize::from(a != "ok");
                    }
                }
                run_frames(&mut plain, 1);
                run_frames(&mut h, 1);
            }
            if refused {
                restore(&mut h);
            }
            run_frames(&mut plain, 3);
            run_frames(&mut h, 3);
            let (want, got) = ((eval(&mut plain, MIXED_LOOK), texts(&mut plain)), (eval(&mut h, MIXED_LOOK), texts(&mut h)));
            assert!(got == want, "seed {seed}, round {round}:\n{}\ntexts {:?}\nwanted {:?}\nthe last steps: {:?}", differences(&got.0, &want.0), got.1, want.1, &trail[trail.len().saturating_sub(12)..]);
        }
        for url in HELD {
            plain.net.release("GET", &format!("{A}{url}"));
            h.net.release("GET", &format!("{A}{url}"));
        }
        run_frames(&mut plain, 3);
        run_frames(&mut h, 3);
        let requests = |h: &Harness| {
            let mut all: Vec<String> = h.net.requests().iter().map(|r| r.url.clone()).collect();
            all.sort();
            all
        };
        let (want, got) = (requests(&plain), requests(&h));
        let fonts = |list: &[String]| list.iter().filter(|u| u.ends_with("web.ttf")).count();
        eprintln!("seed {seed}: {rounds} rounds, {} steps, {errors} with an error, {} requests without a refusal and {} with the refusals; the font file {} and {} times", trail.len(), want.len(), got.len(), fonts(&want), fonts(&got));
        assert_eq!(fonts(&got), fonts(&want), "seed {seed}");
        assert_eq!(got, want, "seed {seed}");
    }
}

/// The memory that the process holds, in bytes: the bytes that the allocator gave out (`vmmap`, the row `TOTAL` of
/// the table of the zones), or the resident memory from `ps` on a system without `vmmap`. The resident memory is
/// not exact: the allocator keeps large blocks that the process freed.
fn allocated() -> usize {
    let pid = std::process::id().to_string();
    let zones = std::process::Command::new("vmmap").args(["-summary", &pid]).output().ok().map(|out| String::from_utf8_lossy(&out.stdout).to_string());
    let bytes = |field: &str| {
        let (number, unit) = field.split_at(field.len() - 1);
        let scale = match unit { "K" => 1 << 10, "M" => 1 << 20, "G" => 1 << 30, _ => return field.parse::<f64>().ok().map(|n| n as usize) };
        number.parse::<f64>().ok().map(|n| (n * scale as f64) as usize)
    };
    if let Some(found) = zones.as_deref().and_then(|text| text.lines().rev().find(|l| l.starts_with("TOTAL"))).and_then(|l| l.split_ascii_whitespace().nth(6)).and_then(bytes) {
        return found;
    }
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim_ascii().parse::<usize>().expect("a number") * 1024
}

/// The cases of the memory probe: the name, the origin of the files of the 10 sheets of a frame of `http://b.test`,
/// and the kind of the text of a file of 30 MiB (`comment`: one comment and one rule; `values`: 30 rules with a
/// value of 1 MiB each).
const MEMORY_CASES: &[(&str, &str, &str)] = &[
    ("comments of another origin", "http://c.test", "comment"),
    ("comments of the origin of the frame", B, "comment"),
    ("values of another origin", "http://c.test", "values"),
    ("values of the origin of the frame", B, "values"),
];

/// One run of the memory probe in a process of its own: the environment names the case. It prints the growth of
/// the memory of the process, the count, and the number of refusals. Without the name of a case, the test does nothing.
#[test]
fn memory_child() {
    let Ok(case) = std::env::var("REVIEW5_CASE") else { return };
    if case.starts_with("svg") {
        return svg_child(&case);
    }
    let (_, origin, kind) = MEMORY_CASES.iter().find(|c| c.0 == case).expect("a case");
    let mut h = empty();
    if *kind == "values" {
        // The subject of these cases is the layout limit. The text of the files counts in the Blob budget, in which
        // the foreign documents have 128 MiB by default: the frame gets room for the text of the 10 files.
        h.page.set_blob_limit(1 << 30);
    }
    let links: String = (0..10).map(|i| format!("<link rel=stylesheet href='{origin}/big{i}.css'>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p><iframe id=f src='{B}/f'></iframe></body>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("<!doctype html>{links}<body><p class=a0>frame</p></body>")));
    {
        let value = "x".repeat(1 << 20);
        for i in 0..10 {
            // The text of a comment has a block of its own size. `format!` makes a block of two times the size, and the
            // allocator gives such a free block, whole, to a later request of 30 MiB: the probe then counts 60 MiB for
            // one text of the page.
            let text: String = if *kind == "comment" { ["/* ", &"x".repeat(30 << 20), &format!(" */ .a0 {{ color: rgb({i}, 0, 0) }}")].concat() } else { (0..30).map(|k| format!(".a{k} {{ --v{i}-{k}: {value} }} ")).collect() };
            h.net.respond("GET", &format!("{origin}/big{i}.css"), css(&text));
        }
    }
    h.page.display_list();
    let before = allocated();
    h.page.navigate(&format!("{A}/"));
    let mut most = 0;
    for _ in 0..40 {
        h.clock.advance(20.0);
        h.settle();
        h.page.display_list();
        most = most.max(count(&h));
    }
    let found = ends(&mut h);
    h.page.gc();
    run_frames(&mut h, 3);
    let color = h.page.eval_in_frame(0, "getComputedStyle(document.querySelector('p')).color").unwrap_or_default();
    println!("REVIEW5 {} {} {} {most} {color}", allocated().saturating_sub(before), count(&h), found.len());
}

/// Runs one case of the memory probe in a new process. Returns the growth of the memory, the count at the
/// end, the number of refusals, and the largest count after a task.
fn memory_probe(case: &str) -> (Vec<usize>, String) {
    let exe = std::env::current_exe().expect("the path of the test");
    let out = std::process::Command::new(exe).args(["--exact", "memory_child", "--nocapture", "--test-threads=1"]).env("REVIEW5_CASE", case).output().expect("a run");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().find_map(|l| l.split("REVIEW5 ").nth(1)).unwrap_or_else(|| panic!("{case}: {text} {}", String::from_utf8_lossy(&out.stderr)));
    let mut parts = line.splitn(5, ' ');
    let n: Vec<usize> = parts.by_ref().take(4).map(|n| n.parse().expect("a number")).collect();
    (n, parts.next().unwrap_or("").to_string())
}

/// A frame of another origin loads 10 sheets of 30 MiB each. The page keeps the text of each file, to parse it again
/// after a refusal, and the text counts in the Blob budget (`Core::sheet_file`). With the default limits the foreign
/// documents have 128 MiB there: the frame keeps the text of 4 files, and the other 6 files do not load. Before that
/// rule no budget counted the text: the page kept 338 MiB for a document that shows and that no limit refuses, also
/// for the files that the document must not read (8 MiB on the base of the change that kept them).
#[test]
fn the_text_of_the_sheets_of_a_foreign_frame_is_in_a_budget() {
    // A debug build needs minutes for 300 MB of CSS.
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut failed = Vec::new();
    for (case, _, kind) in MEMORY_CASES {
        let (n, color) = memory_probe(case);
        eprintln!("10 sheets of 30 MiB in a foreign frame, {case}: the process grew by {} MiB, the page counts {} bytes at the end, {} refusals, the color of the frame is {color:?}", n[0] >> 20, n[1], n[2]);
        // A document with rules above the limit is refused, and it then holds the text and no parsed sheet.
        let wrong = if *kind == "values" { n[2] != 1 || n[1] > 64 << 10 || n[0] > 400 << 20 } else { n[2] != 0 || (*case == "comments of another origin" && n[0] > 150 << 20) };
        if wrong {
            failed.push(format!("{case}: the process grew by {} MiB, and the page counts {} bytes ({} refusals)", n[0] >> 20, n[1], n[2]));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The memory probe for the sheets of SVG files: a document shows 20 SVG files as images. The `style` element of
/// each file has rules for which the limit of 1 MiB of CSS text of a file has room (`svg-rules`: 80 000 small
/// rules), or one value of 8 MiB, which that limit counts as one byte (`svg-values`), or no rule (`svg-none`).
fn svg_child(case: &str) {
    let mut h = empty();
    let imgs: String = (0..20).map(|i| format!("<img src='/s{i}.svg' width=20 height=20>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p>top</p>{imgs}</body>")));
    for i in 0..20 {
        let rules: String = match case {
            "svg-rules" => (0..80_000).map(|k| format!("a{k}{{top:{i}}}")).collect(),
            "svg-values" => format!("rect {{ --v{i}: {} }}", "x".repeat(8 << 20)),
            _ => String::new(),
        };
        let file = format!("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>rect {{ fill: rgb(0, {i}, 0) }} {rules}</style><rect width='20' height='20'/></svg>");
        h.net.respond("GET", &format!("{A}/s{i}.svg"), ScriptedResponse::new(200, "image/svg+xml", file.as_bytes()));
    }
    h.page.display_list();
    let before = allocated();
    load(&mut h);
    run_frames(&mut h, 5);
    let found = ends(&mut h);
    h.page.gc();
    run_frames(&mut h, 3);
    let images = h.page.display_list().items.iter().filter(|item| matches!(item, gloria::paint::DisplayItem::Image { .. })).count();
    println!("REVIEW5 {} {} {} {} images:{images}", allocated().saturating_sub(before), count(&h), found.len(), h.page.image_memory().0);
}

/// The sheets of an SVG file count in no document. A page shows 20 files as images. The process does not grow by
/// much more than the page counts in its budgets for the layout and for the images: the parsed rules of a file
/// with 80 000 rules hold about 2.5 MiB that no budget has.
#[test]
fn the_sheets_of_svg_files_hold_little_more_than_the_budgets_count() {
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut failed = Vec::new();
    let (none, _) = memory_probe("svg-none");
    for case in ["svg-rules", "svg-values"] {
        let (n, images) = memory_probe(case);
        let (grown, counted) = (n[0].saturating_sub(none[0]), n[1] + n[3]);
        eprintln!("20 SVG files, {case}: the process grew by {} MiB more than with files without rules, the layout budget counts {} bytes, the image budget counts {} bytes, {} refusals, {images}", grown >> 20, n[1], n[3], n[2]);
        if grown > 4 * counted + (32 << 20) || images != "images:20" {
            failed.push(format!("{case}: the process grew by {} MiB, and the budgets count {} MiB; {images}", grown >> 20, counted >> 20));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The parser cut the sheet of a document at the load, and the page refuses the document. A script reads, removes,
/// inserts, and changes rules by their index. The rule objects have each rule of the text, and after the document
/// comes back it shows what a page with room shows after the same script.
#[test]
fn the_rules_of_a_sheet_that_the_parser_cut_have_the_indexes_of_the_text() {
    let run = |limit: Option<usize>| {
        let mut h = empty();
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        let body: String = (0..300).step_by(13).map(|i| format!("<p class='a{i}'>text {i}</p>")).collect();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>@media all {{ {} }} @keyframes k {{ from {{ top: 0 }} }} {}</style><link id=l rel=stylesheet href='/own.css'><body>{body}</body>", margins(1), margins(2).replace(".a", ".b"))));
        h.net.respond("GET", &format!("{A}/own.css"), css(&margins(3).replace(".a", ".c")));
        load(&mut h);
        let refused = ends(&mut h);
        let read = eval(&mut h, "var s = document.getElementById('s').sheet, l = document.getElementById('l').sheet, m = s.cssRules[0]; \
            [s.cssRules.length, m.cssRules.length, m.cssRules[299].selectorText, s.cssRules[1].name, s.cssRules[301].selectorText, l.cssRules.length, l.cssRules[299].selectorText].join()");
        eval(&mut h, "m.deleteRule(0); m.insertRule('.a299 { margin-left: 77px }', 299); m.cssRules[12].style.marginLeft = '55px'; s.deleteRule(1); s.insertRule('.a26 { margin-left: 26px }', 301); \
            l.deleteRule(0); l.insertRule('.a39 { margin-left: 39px }', 299); l.cssRules[0].style.paddingLeft = '5px'; document.querySelector('.a26').classList.add('c1'); 0");
        run_frames(&mut h, 2);
        if limit.is_some() {
            ends(&mut h);
            h.page.set_layout_limit(256 << 20);
            eval(&mut h, "document.body.appendChild(document.createElement('u')).remove(); 0");
            run_frames(&mut h, 2);
        }
        let look = eval(&mut h, "[...document.querySelectorAll('p')].map(p => p.className + ' ' + getComputedStyle(p).marginLeft + ' ' + getComputedStyle(p).paddingLeft + ' ' + p.getBoundingClientRect().x).join() + ' ' + [s.cssRules.length, m.cssRules.length, l.cssRules.length, m.cssRules[12].cssText.slice(0, 40), l.cssRules[299].cssText]");
        (refused, read, look, ends(&mut h))
    };
    let plain = run(None);
    assert_eq!((plain.0.len(), plain.1.as_str(), plain.3.len()), (0, "302,300,.a299,k,.b299,300,.c299", 0));
    assert!(plain.2.starts_with("a0 0px 0px 8,a13 55px 0px 63,a26 c1 3px 5px 11,a39 39px 0px 47,") && plain.2.contains("a299 77px 0px 85"), "{}", plain.2);
    for limit in [50_000, 200_000, 400_000, 700_000] {
        let got = run(Some(limit));
        assert_eq!((got.0.len(), &got.1, &got.2, got.3.len()), (1, &plain.1, &plain.2, 0), "limit {limit}");
    }
}

/// The page refuses a document, and a script of the document then adds 20 000 `style` elements and inserts 20 000
/// rules. The sheets wait as text: the page parses none of them and counts nothing. The heap limit is the limit of
/// the texts: with a heap limit of 48 MiB, a script that adds text without an end stops with the event of the heap.
#[test]
fn the_sheets_that_wait_in_a_refused_document_are_text_in_the_heap() {
    let n = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 2000 } else { 20_000 };
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style id=s>p { margin: 0 }</style><body><p class=a7>text</p></body>"));
    load(&mut h);
    eval(&mut h, "var adopted = new CSSStyleSheet(); document.adoptedStyleSheets = [adopted]; 0");
    refuse(&mut h);
    let (parsed, start) = (gloria::work::sheets(), std::time::Instant::now());
    eval(&mut h, &format!("const value = 'x'.repeat(1000); for (let i = 0; i < {n}; i++) {{ document.head.appendChild(document.createElement('style')).textContent = '.a' + i + ' {{ margin-left: ' + (i % 50) + 'px; --v: ' + value + ' }}'; adopted.insertRule('.a' + i + ' {{ padding-left: ' + (i % 40) + 'px; --w: ' + value + ' }}', i); }} 0"));
    run_frames(&mut h, 3);
    let (parsed, time) = (gloria::work::sheets() - parsed, start.elapsed());
    eprintln!("{n} style elements and {n} rules in a refused document: the page parsed {parsed} sheets and counts {} bytes, {time:?}", count(&h));
    // Each frame after the change tries one time: it parses sheets until one does not fit in the limit of one byte.
    assert!(parsed <= 8 && count(&h) == 0, "{parsed} {}", count(&h));
    assert_eq!(ends(&mut h), [""; 0]);
    restore(&mut h);
    assert_eq!(eval(&mut h, "(s => s.marginLeft + ' ' + s.paddingLeft)(getComputedStyle(document.querySelector('.a7')))"), "7px 7px");
    // The texts are in the heap of the document.
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><body><p>text</p></body>"));
    load(&mut h);
    refuse(&mut h);
    h.page.set_heap_limit(48 << 20);
    let out = h.page.eval("const value = 'x'.repeat(100000); var made = 0; for (; made < 100000; made++) document.head.appendChild(document.createElement('style')).textContent = '.a' + made + ' { --v: ' + value + ' }'; made");
    run_frames(&mut h, 2);
    let events = h.page.take_events();
    eprintln!("a script adds style elements of 100 KB to a refused document with a heap limit of 48 MiB: {out:?}, the page counts {} bytes, the events {events:?}", count(&h));
    assert!(out.is_err() && count(&h) == 0, "{out:?} {}", count(&h));
}

/// A script gives a document near the limit a new sheet in each frame. The page parses the new sheet one time for a
/// frame and no other sheet, as a page with room does. It makes no request, and the host gets no event.
#[test]
fn a_new_sheet_in_each_frame_near_the_limit_parses_one_sheet_for_a_frame() {
    let frames = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 20 } else { 100 };
    let run = |limited: bool| {
        let mut h = stateful_page();
        let steady = count(&h);
        eval(&mut h, &format!("var sheets = [{:?}, {:?}], turn = 0; 0", margins(2), margins(3)));
        if limited {
            h.page.set_layout_limit(steady + 150_000);
        }
        h.net.take_requests();
        let (parsed, start, mut shown, mut events) = (gloria::work::sheets(), std::time::Instant::now(), 0, 0);
        for _ in 0..frames {
            h.page.eval("document.getElementById('s').textContent = sheets[turn++ % 2]; 0").unwrap();
            run_frames(&mut h, 1);
            shown += usize::from(h.texts().iter().any(|t| t == "hover"));
            events += ends(&mut h).len();
        }
        (gloria::work::sheets() - parsed, start.elapsed(), shown, events, h.net.take_requests().len(), eval(&mut h, "getComputedStyle(document.querySelector('.a7')).marginLeft"))
    };
    let (plain, limited) = (run(false), run(true));
    eprintln!("{frames} frames with a new sheet each: with room {} parses in {:?}; near the limit {} parses in {:?}", plain.0, plain.1, limited.0, limited.1);
    assert_eq!((plain.2, plain.3, plain.4, plain.5.as_str()), (frames, 0, 0, "3px"));
    assert_eq!((limited.2, limited.3, limited.4, &limited.5), (frames, 0, 0, &plain.5));
    assert_eq!((limited.0, plain.0), (frames as u64, frames as u64));
}

/// The page refuses a document whose sheet does not fit. A new document in its place shows: after `document.open`,
/// after a navigation of the page, after a traversal back to the first document with room, and in a frame after a
/// new `src` and a new `srcdoc`.
#[test]
fn a_new_document_in_the_place_of_a_refused_document_parses_its_sheets() {
    let big = fill("a");
    let mut h = empty();
    h.page.set_layout_limit(200_000);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>{big}</style><body><p>first</p></body>")));
    h.net.respond("GET", &format!("{A}/second"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href='/own.css'><style>p { margin-left: 7px }</style><body><p>second</p></body>"));
    h.net.respond("GET", &format!("{A}/framed"), ScriptedResponse::html("<!doctype html><body><p>outer</p><iframe id=f src='/inner'></iframe></body>"));
    h.net.respond("GET", &format!("{A}/inner"), ScriptedResponse::html(&format!("<!doctype html><style>{big}</style><body><p>inner</p></body>")));
    h.net.respond("GET", &format!("{A}/small"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href='/own.css'><body><p>small</p></body>"));
    h.net.respond("GET", &format!("{A}/own.css"), css("p { color: rgb(1, 2, 3) }"));
    let look = "(p => getComputedStyle(p).color + ' ' + getComputedStyle(p).marginLeft + ' ' + p.getBoundingClientRect().x)(document.querySelector('p'))";
    load(&mut h);
    assert_eq!((ends(&mut h), texts(&mut h), count(&h)), (vec![format!("{A}/")], vec![], 0));
    // A script writes a new document.
    eval(&mut h, "document.open(); document.write(\"<!doctype html><link rel=stylesheet href='/own.css'><style>p { margin-left: 5px }</style><body><p>written</p></body>\"); document.close(); 0");
    run_frames(&mut h, 4);
    assert_eq!((ends(&mut h), texts(&mut h), eval(&mut h, look)), (vec![], vec!["written".to_string()], "rgb(1, 2, 3) 5px 13".to_string()));
    // The page goes to the refused document again, and then to another document.
    load(&mut h);
    assert_eq!((ends(&mut h), texts(&mut h)), (vec![format!("{A}/")], vec![]));
    h.page.navigate(&format!("{A}/second"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!((ends(&mut h), texts(&mut h), eval(&mut h, look)), (vec![], vec!["second".to_string()], "rgb(1, 2, 3) 7px 15".to_string()));
    // Back to the first document, now with room for it.
    h.page.set_layout_limit(4 << 20);
    eval(&mut h, "history.back(); 0");
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!((ends(&mut h), texts(&mut h)), (vec![], vec!["first".to_string()]));
    // The document of a frame.
    h.page.set_layout_limit(200_000);
    h.page.navigate(&format!("{A}/framed"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!((ends(&mut h), texts(&mut h)), (vec![format!("{A}/inner")], vec!["outer".to_string()]));
    eval(&mut h, "document.getElementById('f').src = '/small'; 0");
    run_frames(&mut h, 5);
    assert_eq!((ends(&mut h), texts(&mut h), h.page.eval_in_frame(0, look).unwrap()), (vec![], vec!["outer".to_string(), "small".to_string()], "rgb(1, 2, 3) 0px 8".to_string()));
    eval(&mut h, "document.getElementById('f').src = '/inner'; 0");
    run_frames(&mut h, 5);
    assert_eq!((ends(&mut h), texts(&mut h)), (vec![format!("{A}/inner")], vec!["outer".to_string()]));
    eval(&mut h, "document.getElementById('f').srcdoc = \"<!doctype html><link rel=stylesheet href='/own.css'><style>p { margin-left: 9px }</style><p>srcdoc</p>\"; 0");
    run_frames(&mut h, 5);
    assert_eq!((ends(&mut h), texts(&mut h), h.page.eval_in_frame(0, look).unwrap()), (vec![], vec!["outer".to_string(), "srcdoc".to_string()], "rgb(1, 2, 3) 9px 17".to_string()));
}

/// A document with a running animation and a running transition is refused for 10 frames and comes back. The
/// objects of the animations are the objects of before, their time went on, and no event of a start comes again.
#[test]
fn the_animations_of_a_document_that_comes_back_do_not_start_again() {
    let run = |refused: bool| {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>@keyframes move { from { margin-left: 0 } to { margin-left: 200px } } #anim { animation: move 10s linear } #trans { transition: margin-left 10s linear; margin-left: 0 } #trans.go { margin-left: 100px } p { margin: 0 }</style><body><p id=anim>anim</p><p id=trans>trans</p></body>"));
        load(&mut h);
        eval(&mut h, "var log = []; for (const type of ['animationstart', 'animationend', 'animationcancel', 'transitionrun', 'transitionstart', 'transitionend', 'transitioncancel']) document.addEventListener(type, e => log.push(type + ':' + e.target.id)); document.getElementById('trans').getBoundingClientRect(); document.getElementById('trans').className = 'go'; 0");
        run_frames(&mut h, 3);
        eval(&mut h, "var anims = document.getAnimations(); 0");
        if refused {
            refuse(&mut h);
        }
        run_frames(&mut h, 10);
        if refused {
            restore(&mut h);
        } else {
            run_frames(&mut h, 6);
        }
        run_frames(&mut h, 5);
        eval(&mut h, "[document.getAnimations().length, document.getAnimations().every(a => anims.includes(a)), anims.map(a => a.playState + ' ' + Math.round(a.currentTime / 100)).join(), [getComputedStyle(document.getElementById('anim')).marginLeft, getComputedStyle(document.getElementById('trans')).marginLeft].map(v => Math.round(parseFloat(v))).join(), log.join()].join(' | ')")
    };
    let (plain, refused) = (run(false), run(true));
    eprintln!("without a refusal: {plain}\nafter the refusal:  {refused}");
    assert!(plain.starts_with("2 | true | running "), "{plain}");
    assert_eq!(refused, plain);
}
