//! Tests of a review of four changes of the layout limit (docs/browser-design.md, section 9, "The layout limit"):
//! the stop of the parser as a recorded fact, the room that the page makes before it parses a new sheet, the new
//! attempt of a refused document in a frame of an animation, and the text of the files of style sheets in the Blob
//! budget.

mod common;

use common::{empty, Harness};
use gloria::host::{FixedText, ManualClock, Network, NetworkEvent, Request, RequestId, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::navigate::PageEvent;
use gloria::net::cache::HttpCache;
use gloria::page::{Hosts, Page, Viewport};
use std::collections::VecDeque;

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

/// A sheet with 300 rules of about 1000 bytes that gives the paragraphs the margin `k`.
fn margins(k: usize) -> String {
    (0..300).map(|i| format!(".a{i} {{ margin-left: {k}px; --v{i}: {} }} ", "x".repeat(1000))).collect()
}

/// 300 paragraphs for the rules of `margins`.
fn paragraphs() -> String {
    (0..300).map(|i| format!("<p class='a{i}'>text {i}</p>")).collect()
}

// ==== A. The room before the parse of a new sheet ====

/// A page whose document has a sheet of 300 KB in the element `s`, a `style` element with an `@import` rule, and
/// results of a layout. The limit has room for the results and for one half of a second sheet.
fn near_limit_page() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>{}</style><style id=i>@import url(\"data:text/css,.q%7Btop:0%7D\"); p {{ margin-top: 0; margin-bottom: 0 }}</style><body>{}</body>", margins(1), paragraphs())));
    h.net.respond("GET", &format!("{A}/small.css"), css(".small { top: 0 }"));
    load(&mut h);
    eval(&mut h, "document.querySelector('.a7').getBoundingClientRect().x");
    run_frames(&mut h, 2);
    let steady = count(&h);
    eval(&mut h, &format!("var sheets = [{:?}, {:?}], s = document.getElementById('s'); 0", margins(2), margins(3)));
    run_frames(&mut h, 2);
    assert_eq!(ends(&mut h), [""; 0]);
    h.page.set_layout_limit(steady + 150_000);
    h
}

/// What a script does in the task of a new text of the element `s`. Each read makes the page read the sheets of the
/// document before the pass (`Core::collect` without `replace`).
const READS: &[(&str, &str)] = &[
    ("no read", "0"),
    ("the sheet of an import rule", "document.getElementById('i').sheet.cssRules[0].styleSheet"),
    ("the sheet of a new link", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/small.css'; document.head.appendChild(l); l.sheet"),
];

/// A new text takes the place of the text of a `style` element near the limit, and the script of the task reads a
/// sheet object. The page with the read does what the page without the read does: no refusal, and the new sheet
/// shows.
#[test]
fn a_read_of_a_sheet_object_in_the_task_of_a_new_text_gives_no_refusal() {
    let mut failed = Vec::new();
    for (name, read) in READS {
        let mut h = near_limit_page();
        eval(&mut h, &format!("s.textContent = sheets[0]; {read}; 0"));
        run_frames(&mut h, 3);
        let events = ends(&mut h);
        let shown = h.texts().iter().any(|t| t == "text 7");
        let margin = eval(&mut h, "getComputedStyle(document.querySelector('.a7')).marginLeft");
        eprintln!("{name}: refusals {events:?}, the document shows: {shown}, margin {margin:?}");
        if !events.is_empty() || !shown || margin != "2px" {
            failed.push(format!("{name}: refusals {events:?}, the document shows: {shown}, margin {margin:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The read of a sheet object in the task of a new text frees the old sheet, its rule set, and the results of the
/// layout before the pass. The next reads of the same task get the values of the new sheet, as in a task without
/// the read of the sheet object: the styles of an element with and without a box, of a pseudo-element, and of a
/// highlight, a rectangle, the element at a point, and the transition from the style before the change.
#[test]
fn the_reads_after_a_read_of_a_sheet_object_get_the_new_sheet() {
    let sheet = |k: usize| format!("#t {{ margin-left: {k}px; transition: margin-left 1s linear }} #t::before {{ content: 'b{k}' }} #t::highlight(h) {{ color: rgb({k}, 0, 0) }} #in {{ padding-left: {k}px }} #none {{ display: none }}");
    let state = "[getComputedStyle(t).marginLeft, getComputedStyle(t, '::before').content, getComputedStyle(t, '::highlight(h)').color, getComputedStyle(document.getElementById('in')).paddingLeft, \
        t.getBoundingClientRect().x, document.elementFromPoint(60, 5).id, document.getAnimations().length].join('|')";
    let mut got = Vec::new();
    for (name, read) in READS {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>{}</style><style id=i>@import url(\"data:text/css,.q%7Btop:0%7D\"); body, p {{ margin: 0 }}</style><body><p id=t>target</p><div id=none><b id=in>in</b></div></body>", sheet(10))));
        h.net.respond("GET", &format!("{A}/small.css"), css(".small { top: 0 }"));
        load(&mut h);
        eval(&mut h, "var s = document.getElementById('s'), t = document.getElementById('t'); t.getBoundingClientRect().x");
        let in_task = eval(&mut h, &format!("s.textContent = {:?}; {read}; {state}", sheet(40)));
        run_frames(&mut h, 2);
        let later = eval(&mut h, state);
        eprintln!("{name}: {in_task} / {later}");
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        got.push((in_task, later));
    }
    assert_eq!(got[0].0, "10px|\"b40\"|rgb(40, 0, 0)|40px|10|t|1");
    assert!(got.iter().all(|g| g.0 == got[0].0), "{got:?}");
    assert!(got.iter().all(|g| g.1.split('|').nth(1) == Some("\"b40\"") && g.1.ends_with("|t|1")), "{got:?}");
}

/// A script adds a rule to the sheet of a `style` element near the limit, as a library for styles does. The page
/// makes room before it parses the sheet again, and the host gets no event.
#[test]
fn a_new_rule_in_the_sheet_of_a_style_element_near_the_limit_gives_no_refusal() {
    let mut h = near_limit_page();
    for i in 0..3 {
        eval(&mut h, &format!("s.sheet.insertRule('.a7 {{ margin-left: {}px }}', s.sheet.cssRules.length); 0", 5 + i));
        run_frames(&mut h, 3);
        let state = eval(&mut h, "getComputedStyle(document.querySelector('.a7')).marginLeft + ' ' + s.sheet.cssRules.length");
        assert_eq!((ends(&mut h), state), (vec![], format!("{}px {}", 5 + i, 301 + i)));
    }
}

/// A script changes the rules of the sheet of a `link` near the limit two times. The second change makes a new
/// sheet in the place of the sheet of the first change.
#[test]
fn a_second_change_of_the_rules_of_a_link_near_the_limit_gives_no_refusal() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><link id=l rel=stylesheet href='/big.css'><style>p {{ margin-top: 0; margin-bottom: 0 }}</style><body>{}</body>", paragraphs())));
    h.net.respond("GET", &format!("{A}/big.css"), css(&margins(1)));
    load(&mut h);
    eval(&mut h, "var l = document.getElementById('l'); l.sheet.insertRule('.z1 { top: 1px }', 0); document.querySelector('.a7').getBoundingClientRect().x");
    run_frames(&mut h, 3);
    let steady = count(&h);
    assert_eq!(ends(&mut h), [""; 0]);
    h.page.set_layout_limit(steady + 150_000);
    eval(&mut h, "l.sheet.insertRule('.a7 { margin-left: 5px }', l.sheet.cssRules.length); 0");
    run_frames(&mut h, 3);
    let events = ends(&mut h);
    let shown = h.texts().iter().any(|t| t == "text 7");
    let state = eval(&mut h, "getComputedStyle(document.querySelector('.a7')).marginLeft + ' ' + l.sheet.cssRules.length");
    eprintln!("the page counts {steady} bytes with the rules of one change; after the second change: refusals {events:?}, shows {shown}, {state}");
    assert_eq!((events, shown, state.as_str()), (vec![], true, "5px 302"));
}

/// A shadow tree has a sheet of 300 KB, in a `style` element or from a script, and the document is near the limit.
/// A new text takes the place of the old one. The document without the old sheet and the old results has room for
/// the new sheet: the host gets no event, and the new sheet shows.
#[test]
fn a_new_sheet_of_a_shadow_tree_near_the_limit_gives_no_refusal() {
    let mut failed = Vec::new();
    for (name, setup, change) in [
        ("a style element", "root.innerHTML = '<style></style>' + body; root.firstChild.textContent = first", "root.firstChild.textContent = sheets[0]"),
        ("a sheet of a script", "root.innerHTML = body; var made = new CSSStyleSheet(); made.replaceSync(first); root.adoptedStyleSheets = [made]", "made.replaceSync(sheets[0])"),
    ] {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>p { margin-top: 0; margin-bottom: 0 }</style><body><p>outer</p><div id=host></div></body>"));
        load(&mut h);
        eval(&mut h, &format!("var sheets = [{:?}, {:?}], first = {:?}, body = {:?}, root = document.getElementById('host').attachShadow({{ mode: 'open' }}); {setup}; root.querySelector('.a7').getBoundingClientRect().x", margins(2), margins(3), margins(1), paragraphs()));
        run_frames(&mut h, 3);
        let steady = count(&h);
        assert_eq!((ends(&mut h), eval(&mut h, "getComputedStyle(root.querySelector('.a7')).marginLeft").as_str()), (vec![], "1px"), "{name}");
        h.page.set_layout_limit(steady + 150_000);
        eval(&mut h, &format!("{change}; 0"));
        run_frames(&mut h, 3);
        let events = ends(&mut h);
        let shown = h.texts().iter().any(|t| t == "text 7");
        let margin = eval(&mut h, "getComputedStyle(root.querySelector('.a7')).marginLeft");
        eprintln!("{name}: the page counts {steady} bytes; refusals {events:?}, the document shows: {shown}, margin {margin:?}");
        if !events.is_empty() || !shown || margin != "2px" {
            // What the user sees after the refusal: nothing in the next frames, and the document after the next change.
            run_frames(&mut h, 20);
            let later = h.texts().iter().any(|t| t == "text 7");
            eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
            run_frames(&mut h, 3);
            eprintln!("{name}: 20 frames later the document shows: {later}; after one more change: {}, refusals {:?}", h.texts().iter().any(|t| t == "text 7"), ends(&mut h));
            failed.push(format!("{name}: refusals {events:?}, the document shows: {shown}, margin {margin:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The other ways to a new parsed form of a sheet of 300 KB, each in a document near the limit: the setup, the
/// changes, and the expression for the paragraph `.a7`. Each change puts a new sheet in the place of an old one, and
/// the last one gives the paragraph the margin 2px.
const WAYS: &[(&str, &str, &[&str], &str)] = &[
    (
        "new rules of an imported sheet, two times",
        "document.body.innerHTML = body; var st = document.createElement('style'); st.textContent = '@import url(/big1.css);'; document.head.appendChild(st)",
        &["var imp = st.sheet.cssRules[0].styleSheet; imp.insertRule('.a7 { margin-left: 5px }', imp.cssRules.length)", "imp.insertRule('.a7 { margin-left: 2px }', imp.cssRules.length)"],
        "document.querySelector('.a7')",
    ),
    (
        "new rules of a sheet that an imported sheet of a link imports",
        "document.body.innerHTML = body; var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/outer.css'; document.head.appendChild(l)",
        &["var imp = l.sheet.cssRules[0].styleSheet.cssRules[0].styleSheet; imp.insertRule('.a7 { margin-left: 5px }', imp.cssRules.length)", "imp.insertRule('.a7 { margin-left: 2px }', imp.cssRules.length)"],
        "document.querySelector('.a7')",
    ),
    (
        "a new href of a link",
        "document.body.innerHTML = body; var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/big1.css'; document.head.appendChild(l)",
        &["l.href = '/big2.css'"],
        "document.querySelector('.a7')",
    ),
    (
        "a new data: URL of a link",
        "document.body.innerHTML = body; var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'data:text/css,' + encodeURIComponent(sheets[2]); document.head.appendChild(l)",
        &["l.href = 'data:text/css,' + encodeURIComponent(sheets[0])"],
        "document.querySelector('.a7')",
    ),
    (
        // The page keeps the parsed form of the file of a link beside the form with the rules of a script, so the
        // first change is in the count before the limit.
        "a deleted rule of a link, after the first change",
        "document.body.innerHTML = body; var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/big2.css'; document.head.appendChild(l); l.onload = () => l.sheet.deleteRule(0)",
        &["l.sheet.deleteRule(0)", "l.sheet.deleteRule(0)"],
        "document.querySelector('.a7')",
    ),
    (
        "replace() of a sheet of the document",
        "document.body.innerHTML = body; var made = new CSSStyleSheet(); made.replaceSync(first); document.adoptedStyleSheets = [made]",
        &["made.replace(sheets[0])"],
        "document.querySelector('.a7')",
    ),
    (
        "another sheet object in adoptedStyleSheets of the document",
        "document.body.innerHTML = body; var made = new CSSStyleSheet(); made.replaceSync(first); document.adoptedStyleSheets = [made]",
        &["var next = new CSSStyleSheet(); next.replaceSync(sheets[0]); document.adoptedStyleSheets = [next]"],
        "document.querySelector('.a7')",
    ),
    (
        "a new media attribute of a style element",
        "document.body.innerHTML = body; var st = document.createElement('style'); st.textContent = sheets[0]; document.head.appendChild(st)",
        &["st.media = 'screen'", "st.media = 'all'"],
        "document.querySelector('.a7')",
    ),
    (
        "a sheet of a script that three shadow roots share",
        "var made = new CSSStyleSheet(); made.replaceSync(first); var roots = [0, 1, 2].map(() => document.body.appendChild(document.createElement('div')).attachShadow({ mode: 'open' })); for (const r of roots) { r.innerHTML = body; r.adoptedStyleSheets = [made]; }",
        &["made.replaceSync(sheets[1])", "made.replaceSync(sheets[0])"],
        "roots[2].querySelector('.a7')",
    ),
    (
        "the style elements of three shadow trees with one text",
        "var roots = [0, 1, 2].map(() => document.body.appendChild(document.createElement('div')).attachShadow({ mode: 'open' })); for (const r of roots) { r.innerHTML = '<style></style>' + body; r.firstChild.textContent = first; }",
        &["for (const r of roots) r.firstChild.textContent = sheets[0]"],
        "roots[2].querySelector('.a7')",
    ),
];

/// Each way to a new parsed form of a sheet goes through the one function that makes room (`Core::make_room`): the
/// old form of the sheet and the results of the layout go away before the parser reads the new text. So a
/// document near the limit gets no refusal, and the new sheet shows.
#[test]
fn each_way_to_a_new_form_of_a_sheet_near_the_limit_gives_no_refusal() {
    let mut failed = Vec::new();
    for (name, setup, changes, element) in WAYS {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>p { margin-top: 0; margin-bottom: 0 }</style><body></body>"));
        h.net.respond("GET", &format!("{A}/big1.css"), css(&margins(1)));
        h.net.respond("GET", &format!("{A}/big2.css"), css(&margins(2)));
        h.net.respond("GET", &format!("{A}/outer.css"), css("@import url(/middle.css);"));
        h.net.respond("GET", &format!("{A}/middle.css"), css("@import url(/big1.css);"));
        load(&mut h);
        eval(&mut h, &format!("var sheets = [{:?}, {:?}, {:?}], first = {:?}, body = {:?}; {setup}; 0", margins(2), margins(3), margins(4), margins(1), paragraphs()));
        run_frames(&mut h, 4);
        eval(&mut h, &format!("{element}.getBoundingClientRect().x"));
        run_frames(&mut h, 3);
        let steady = count(&h);
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        assert!(steady > 1_000_000 && h.texts().iter().any(|t| t == "text 7"), "{name}: {steady}");
        h.page.set_layout_limit(steady + 150_000);
        let mut events = Vec::new();
        for change in *changes {
            eval(&mut h, &format!("{change}; 0"));
            run_frames(&mut h, 4);
            events.extend(ends(&mut h));
        }
        let shown = h.texts().iter().any(|t| t == "text 7");
        let margin = eval(&mut h, &format!("getComputedStyle({element}).marginLeft"));
        eprintln!("{name}: the page counts {steady} bytes; refusals {events:?}, the document shows: {shown}, margin {margin:?}");
        if !events.is_empty() || !shown || margin != "2px" {
            failed.push(format!("{name}: refusals {events:?}, the document shows: {shown}, margin {margin:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The objects of the old sheet that a script kept work after a new text of the `style` element: they have the old
/// text, they take changes, and they have no effect on the document.
#[test]
fn the_kept_objects_of_a_replaced_sheet_keep_their_rules() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style id=s>#t { color: rgb(1, 2, 3) } @media screen { #t { top: 1px } } @keyframes k { from { left: 0 } }</style><body><p id=t>target</p></body>"));
    load(&mut h);
    eval(&mut h, "var s = document.getElementById('s'), old = s.sheet, rule = old.cssRules[0], media = old.cssRules[1], inner = media.cssRules[0], frames = old.cssRules[2], decl = rule.style; 0");
    let got = eval(&mut h, "s.textContent = '#t { color: rgb(9, 9, 9) }'; \
        const out = [getComputedStyle(t).color, rule.cssText, inner.cssText, frames.cssRules[0].keyText, rule.parentStyleSheet === old, old.ownerNode === null, s.sheet !== old, s.sheet.cssRules.length, old.cssRules.length]; \
        rule.style.color = 'rgb(4, 5, 6)'; decl.setProperty('top', '3px'); old.insertRule('#t { left: 8px }', 0); media.insertRule('#t { left: 9px }', 0); \
        out.push(rule.style.color, decl.top, old.cssRules.length, old.cssRules[1] === rule, media.cssRules.length, getComputedStyle(t).color, getComputedStyle(t).left); out.join('|')");
    assert_eq!(got, "rgb(9, 9, 9)|#t { color: rgb(1, 2, 3); }|#t { top: 1px; }|0%|true|true|true|1|3|rgb(4, 5, 6)|3px|4|true|2|rgb(9, 9, 9)|auto");
    run_frames(&mut h, 2);
    assert_eq!(eval(&mut h, "[rule.cssText, old.cssRules.length, s.sheet.cssRules[0].cssText, getComputedStyle(t).color].join('|')"), "#t { color: rgb(4, 5, 6); top: 3px; }|4|#t { color: rgb(9, 9, 9); }|rgb(9, 9, 9)");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A new text of a `style` element changes a property with a transition, a running animation has its `@keyframes`
/// rule in the replaced sheet, and a registered property has its rule there. The transition starts from the style
/// before the change, and the animation does not start again.
#[test]
fn a_new_text_starts_a_transition_and_keeps_the_animation_of_its_keyframes() {
    let sheet = |left: usize, to: usize| format!("@property --len {{ syntax: '<length>'; inherits: false; initial-value: 7px }} @keyframes move {{ from {{ margin-left: 0px }} to {{ margin-left: {to}px }} }} #tr {{ margin-left: {left}px }} #reg {{ padding-left: var(--len) }}");
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>#tr {{ transition: margin-left 1s linear }} #an {{ animation: move 10s linear }} p {{ margin: 0 }}</style><style id=s>{}</style><body><p id=tr>tr</p><p id=an>an</p><p id=reg>reg</p></body>", sheet(0, 1000))));
    load(&mut h);
    eval(&mut h, "var log = [], q = id => document.getElementById(id); for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationend', 'animationcancel']) document.addEventListener(type, e => log.push(type + ':' + e.target.id)); var kept = document.getAnimations()[0]; 0");
    run_frames(&mut h, 5);
    let before: f64 = eval(&mut h, "kept.currentTime").parse().unwrap();
    // The same keyframes, and another margin for the transition.
    eval(&mut h, &format!("q('s').textContent = {:?}; 0", sheet(100, 1000)));
    run_frames(&mut h, 25);
    let got = eval(&mut h, "[log.join(), Math.round(parseFloat(getComputedStyle(q('tr')).marginLeft) / 10), document.getAnimations().length, document.getAnimations().includes(kept), kept.playState, getComputedStyle(q('reg')).paddingLeft].join('|')");
    let now: f64 = eval(&mut h, "kept.currentTime").parse().unwrap();
    assert_eq!(got, "transitionrun:tr,transitionstart:tr|5|2|true|running|7px");
    assert!((now - before - 500.0).abs() <= 45.0, "the animation was at {before} ms, and 25 frames later it is at {now} ms");
    let margin: f64 = eval(&mut h, "parseFloat(getComputedStyle(q('an')).marginLeft)").parse().unwrap();
    assert!((margin - now / 10.0).abs() <= 2.0, "{margin} at {now} ms");
    // Other keyframes: the animation has the new values at its time, and it does not start again.
    eval(&mut h, &format!("q('s').textContent = {:?}; 0", sheet(100, 2000)));
    run_frames(&mut h, 5);
    let (now, margin): (f64, f64) = (eval(&mut h, "kept.currentTime").parse().unwrap(), eval(&mut h, "parseFloat(getComputedStyle(q('an')).marginLeft)").parse().unwrap());
    assert!(now > before + 550.0 && (margin - now / 5.0).abs() <= 4.0, "{margin} at {now} ms");
    assert_eq!(eval(&mut h, "log.filter(l => l.startsWith('animation')).join() + '|' + document.getAnimations().includes(kept)"), "|true");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A sheet with an `@font-face` rule gets a new text with the same rule 20 times. The page asks for the file of the
/// font at most one time for each text.
#[test]
fn a_new_text_with_the_same_font_face_asks_for_the_font_at_most_one_time() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style id=s>@font-face { font-family: web; src: url(/web.ttf) } p { font-family: web, monospace }</style><body><p>text</p></body>"));
    h.net.respond("GET", &format!("{A}/web.ttf"), ScriptedResponse::new(200, "font/ttf", b"not a font"));
    load(&mut h);
    h.net.take_requests();
    for i in 0..20 {
        eval(&mut h, &format!("document.getElementById('s').textContent = '@font-face {{ font-family: web; src: url(/web.ttf) }} p {{ font-family: web, monospace; top: {i}px }}'; 0"));
        run_frames(&mut h, 3);
    }
    let requests = h.net.take_requests().len();
    eprintln!("20 new texts with one @font-face rule: {requests} requests");
    assert!(requests <= 20, "{requests}");
    assert!(h.texts().iter().any(|t| t == "text"));
}

/// The texts of the random test: rules for the elements, keyframes, a registered property, an import, and a text
/// that is not valid.
fn random_sheet(r: &mut Random) -> String {
    let mut out = String::new();
    for _ in 0..r.below(5) {
        match r.below(9) {
            0 => out.push_str(&format!(".c{} {{ margin-left: {}px }} ", r.below(4), r.below(30))),
            1 => out.push_str(&format!("p:nth-child({}n) {{ padding-top: {}px; font-family: f{}, g, h }} ", 1 + r.below(4), r.below(9), r.below(3))),
            2 => out.push_str(&format!("@media (min-width: {}px) {{ .c{} {{ border-left: {}px solid }} }} ", [100, 900][r.below(2)], r.below(4), r.below(5))),
            3 => out.push_str(&format!("@property --p{} {{ syntax: '<length>'; inherits: {}; initial-value: {}px }} .c{} {{ text-indent: var(--p{}) }} ", r.below(2), r.below(2) == 0, r.below(20), r.below(4), r.below(2))),
            4 => out.push_str(&format!("body {{ --v{}: {}px; quotes: 'a{}' 'b' }} .c{} {{ margin-top: var(--v{}, 1px) }} ", r.below(3), r.below(12), r.below(3), r.below(4), r.below(3))),
            5 => out.push_str(&format!("@import url(\"data:text/css,.c{}%7Bmargin-right:{}px%7D\"); ", r.below(4), r.below(20))),
            6 => out.push_str(&format!(".c{} {{ display: {} }} ", r.below(4), ["none", "inline-block", "block", "flex"][r.below(4)])),
            7 => out.push_str(&format!("}} .c{} {{ margin-left: {{ }} @keyframes {{ ", r.below(4))),
            _ => out.push_str(&format!("div > .c{}:not(.c{}) {{ width: {}px }} ", r.below(4), r.below(4), 50 + r.below(200))),
        }
    }
    // An import rule is valid only at the start.
    let (imports, rest): (Vec<&str>, Vec<&str>) = out.split_inclusive("; ").partition(|part| part.starts_with("@import"));
    imports.concat() + &rest.concat()
}

const RANDOM_BODY: &str = "<style id=s0></style><style id=s1></style><body><div id=d0><p class=c0>one</p><p class='c1 c2'>two</p><p class=c3>three</p></div><div id=d1 class=c2><p class=c1>four</p><p class='c0 c3'>five</p><section id=host></section></div></body>";

/// The places of the sheets of the random test, and the script that gives place `i` the text `text`.
const PLACES: &[&str] = &[
    "document.getElementById('s0').textContent = text",
    "document.getElementById('s1').textContent = text",
    "adopted0.replaceSync(text)",
    "adopted1.replaceSync(text)",
    "inner.textContent = text",
    "shadowed.replaceSync(text)",
];

const RANDOM_SETUP: &str = "var adopted0 = new CSSStyleSheet(), adopted1 = new CSSStyleSheet(), shadowed = new CSSStyleSheet(), root = document.getElementById('host').attachShadow({ mode: 'open' }); \
    root.innerHTML = '<style></style><p class=c0>six</p><p class=c2>seven</p>'; var inner = root.firstChild; document.adoptedStyleSheets = [adopted0, adopted1]; root.adoptedStyleSheets = [shadowed]; 0";

const RANDOM_STATE: &str = "[...document.querySelectorAll('*'), ...root.querySelectorAll('*')].map(e => { const c = getComputedStyle(e), r = e.getBoundingClientRect(); \
    return [e.id || e.className || e.localName, c.marginLeft, c.marginTop, c.marginRight, c.paddingTop, c.borderLeftWidth, c.textIndent, c.display, c.width, c.fontFamily, c.quotes, r.x, r.y, r.width, r.height].join(' '); }).join('\\n')";

fn random_page() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{RANDOM_BODY}")));
    load(&mut h);
    eval(&mut h, RANDOM_SETUP);
    h
}

/// 500 new texts of the sheets of a document: `style` elements, sheets of scripts, and the sheets of a shadow tree.
/// After each one the page has the state of an update from nothing, and at each 25th one a script reads the styles
/// and the rectangles of a new page that got only the last text of each place.
#[test]
fn a_document_after_500_new_sheets_is_the_document_of_a_new_page() {
    let rounds = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 150 } else { 500 };
    let mut r = Random(0x6c61796f7574);
    let mut h = random_page();
    let mut last: Vec<String> = vec![String::new(); PLACES.len()];
    for round in 0..rounds {
        let (place, text) = (r.below(PLACES.len()), random_sheet(&mut r));
        // A part of the rounds reads a style in the task of the change, or changes a class too.
        let also = ["0", "getComputedStyle(document.querySelector('.c1')).marginLeft", "document.getElementById('d1').classList.toggle('c2'); document.getElementById('d1').classList.toggle('c2')", "document.getElementById('s0').sheet.cssRules.length"][r.below(4)];
        eval(&mut h, &format!("{{ const text = {text:?}; {}; {also}; }} 0", PLACES[place]));
        last[place] = text;
        run_frames(&mut h, 1 + r.below(2));
        if let Err(e) = h.page.check_incremental() {
            panic!("round {round}, place {place}: {e}\nthe texts: {last:#?}");
        }
        if round % 25 == 24 || round + 1 == rounds {
            run_frames(&mut h, 2);
            let got = eval(&mut h, RANDOM_STATE);
            let mut fresh = random_page();
            for (place, text) in last.iter().enumerate() {
                eval(&mut fresh, &format!("{{ const text = {text:?}; {}; }} 0", PLACES[place]));
            }
            run_frames(&mut fresh, 3);
            let want = eval(&mut fresh, RANDOM_STATE);
            assert_eq!(got, want, "round {round}\nthe texts: {last:#?}");
            assert_eq!(count(&h), count(&fresh), "round {round}: the count of the page and of a new page\nthe texts: {last:#?}");
        }
    }
    assert_eq!(ends(&mut h), [""; 0]);
}

// ==== B. A pass for all elements keeps no list of an old style ====

/// A page with 3000 elements. The root has a long `font-family` list, `quotes`, and 50 custom properties, and each
/// third element has a list of its own.
fn inherited_lists_page() -> Harness {
    let families: String = (0..40).map(|i| format!("'family number {i}'")).collect::<Vec<_>>().join(", ");
    let customs: String = (0..50).map(|i| format!("--custom-{i}: {}; ", "v".repeat(40))).collect();
    let body: String = (0..1000).map(|i| format!("<div class='row r{}'><span class=own>a{i}</span> <span>b</span></div>", i % 7)).collect();
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>html {{ font-family: {families}; quotes: '<<' '>>' '<' '>'; {customs} }} .own {{ font-family: {families}, monospace; transition: color 1s, top 2s, left 3s; --own: {} }} .r3 {{ --custom-3: other }} html.on {{ --custom-0: changed }}</style><body>{body}</body>", "w".repeat(60))));
    load(&mut h);
    run_frames(&mut h, 2);
    h
}

/// A pass for all elements gives each element a new style. After the pass the document counts what it counted
/// before, and the largest count in the pass has room in a limit of one and a half times the count.
#[test]
fn a_pass_for_all_elements_does_not_grow_the_count_of_the_inherited_lists() {
    let mut h = inherited_lists_page();
    let steady = count(&h);
    let mut lines = Vec::new();
    for (name, change) in [
        ("a small new sheet", "document.head.appendChild(document.createElement('style')).textContent = '.none { top: 0 }'"),
        ("a class of the root", "document.documentElement.className = 'on'"),
        ("a new text of the small sheet", "document.head.lastChild.textContent = '.none { top: 1px }'"),
        ("no class of the root", "document.documentElement.className = ''"),
    ] {
        eval(&mut h, &format!("{change}; 0"));
        run_frames(&mut h, 3);
        lines.push(format!("{name}: {} bytes", count(&h)));
        assert!(count(&h) <= steady + steady / 20, "the page counted {steady} bytes; after {name}: {} bytes", count(&h));
    }
    eprintln!("3000 elements with inherited lists: {steady} bytes after the load; {}; the largest count is {}", lines.join("; "), h.page.layout_memory().1);
    // The limit has room for one half more than the count.
    h.page.set_layout_limit(steady + steady / 2);
    for i in 0..4 {
        eval(&mut h, &format!("document.head.lastChild.textContent = '.none {{ top: {i}px }}'; 0"));
        run_frames(&mut h, 3);
        // DEFECT: a pass for all elements holds the lists of the old styles and of the new styles, and a page at two thirds of the limit is refused.
        assert_eq!(ends(&mut h), [""; 0], "a new text of a small sheet, the count is {steady}, the limit is {}", steady + steady / 2);
    }
    assert!(h.texts().iter().any(|t| t == "a7"));
}

// ==== C. The text of the files in the Blob budget ====

/// A network that gives the body of a response in parts of `part` bytes, and that does not stop a response when the
/// page cancels its request.
#[derive(Clone)]
struct PartsNetwork {
    table: ScriptedNetwork,
    part: usize,
    events: VecDeque<(RequestId, NetworkEvent)>,
}

impl Network for PartsNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        self.table.start(id, request);
    }
    fn cancel(&mut self, _id: RequestId) {}
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        if self.events.is_empty() {
            match self.table.poll()? {
                (id, NetworkEvent::Data(bytes)) => self.events.extend(bytes.chunks(self.part).map(|c| (id, NetworkEvent::Data(c.to_vec())))),
                other => self.events.push_back(other),
            }
        }
        self.events.pop_front()
    }
}

fn empty_with_parts(part: usize) -> Harness {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let network = PartsNetwork { table: net.clone(), part, events: VecDeque::new() };
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    Harness { page, net, clock }
}

/// A sheet whose text is a comment of `bytes` bytes and one rule for the element `t`.
fn padded(bytes: usize, margin: usize) -> String {
    format!("/* {} */ #t {{ margin-left: {margin}px }}", "x".repeat(bytes))
}

const LINK_LOG: &str = "var got = []; function link(href, id) { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = href; l.id = id || ''; l.onload = () => got.push('load ' + l.getAttribute('href')); l.onerror = () => got.push('error ' + l.getAttribute('href')); document.head.appendChild(l); return l; } 0";

/// A page with the default limits loads 40 sheets of 500 KB, and the Blob budget counts their text.
#[test]
fn a_page_loads_40_sheets_of_500_kb_with_the_default_limits() {
    let mut h = empty();
    let links: String = (0..40).map(|i| format!("<link rel=stylesheet href='/part{i}.css'>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{links}<body><p id=t>text</p></body>")));
    let mut bytes = 0;
    for i in 0..40 {
        let text = padded(500_000, i + 1);
        bytes += text.len();
        h.net.respond("GET", &format!("{A}/part{i}.css"), css(&text));
    }
    load(&mut h);
    run_frames(&mut h, 3);
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('t')).marginLeft + ' ' + document.styleSheets.length"), "40px 40");
    assert_eq!(h.page.blob_memory(), bytes);
    assert_eq!(ends(&mut h), [""; 0]);
    // The next document has no text of the old one.
    h.net.respond("GET", &format!("{A}/next"), ScriptedResponse::html("<!doctype html><body><p>next</p></body>"));
    h.page.navigate(&format!("{A}/next"));
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!(h.page.blob_memory(), 0);
}

/// A frame of another origin loads 20 sheets of 5 MiB with the default limits: 100 MiB of the 128 MiB of the
/// foreign documents. The page then loads a sheet of its own.
#[test]
fn a_foreign_frame_loads_20_sheets_of_5_mib_with_the_default_limits() {
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut h = empty();
    let links: String = (0..20).map(|i| format!("<link rel=stylesheet href='/part{i}.css' onerror='parent.postMessage(\"error\", \"*\")'>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><script>var errors = 0; onmessage = () => errors++;</script><body><p id=t>top</p><iframe src='{B}/f'></iframe></body>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("<!doctype html>{links}<body><p id=t>frame</p></body>")));
    for i in 0..20 {
        h.net.respond("GET", &format!("{B}/part{i}.css"), css(&padded(5 << 20, i + 1)));
    }
    h.net.respond("GET", &format!("{A}/own.css"), css(&padded(5 << 20, 77)));
    load(&mut h);
    run_frames(&mut h, 4);
    assert_eq!(h.page.eval_in_frame(0, "getComputedStyle(document.getElementById('t')).marginLeft").unwrap(), "20px");
    eval(&mut h, LINK_LOG);
    eval(&mut h, "link('/own.css'); 0");
    run_frames(&mut h, 4);
    assert_eq!(eval(&mut h, "errors + ' ' + got.join() + ' ' + getComputedStyle(document.getElementById('t')).marginLeft"), "0 load /own.css 77px");
    let held = h.page.blob_memory();
    assert!(held > 105 << 20 && held < 106 << 20, "{held}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The Blob count goes back when the files of sheets go away: a `link` that leaves the document, a new `href`, a
/// file that a sheet imports, a frame that goes away, and a navigation of a frame.
#[test]
fn the_text_of_a_file_leaves_the_blob_budget_with_its_sheet() {
    let rounds = if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() { 60 } else { 300 };
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><body><p id=t>text</p></body>"));
    for i in 0..4 {
        h.net.respond("GET", &format!("{A}/file{i}.css"), css(&padded(20_000 + i * 1000, i + 1)));
    }
    h.net.respond("GET", &format!("{A}/importer.css"), css("@import url(file0.css); @import url(file1.css); #t { top: 0 }"));
    h.net.respond("GET", &format!("{A}/moved.css"), ScriptedResponse::redirect(302, &format!("{A}/file2.css")));
    h.net.respond("GET", &format!("{A}/missing.css"), ScriptedResponse::new(404, "text/css", padded(30_000, 9).as_bytes()));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href='/file3.css'><link rel=stylesheet href='/importer.css'><body><p id=t>frame</p></body>"));
    h.net.respond("GET", &format!("{A}/frame2"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href='/file1.css'><body><p id=t>frame 2</p></body>"));
    load(&mut h);
    eval(&mut h, LINK_LOG);
    let start = h.page.blob_memory();
    assert_eq!(start, 0);
    let mut r = Random(77);
    let mut most = 0;
    for round in 0..rounds {
        let step = match r.below(8) {
            0 => format!("link('/file{}.css', 'x')", r.below(4)),
            1 => "link('/importer.css', 'x')".to_string(),
            2 => "link('/moved.css', 'x')".to_string(),
            3 => "link('/missing.css', 'x')".to_string(),
            4 => format!("for (const l of document.querySelectorAll('link')) l.href = '/file{}.css'", r.below(4)),
            5 => format!("const f = document.createElement('iframe'); f.src = '/frame{}'; document.body.appendChild(f)", ["", "2"][r.below(2)]),
            6 => "for (const f of document.querySelectorAll('iframe')) f.src = '/frame2'".to_string(),
            _ => "const s = document.createElement('style'); s.textContent = '@import url(/file3.css);'; document.head.appendChild(s)".to_string(),
        };
        eval(&mut h, &format!("{{ {step}; }} 0"));
        run_frames(&mut h, 1 + r.below(3));
        most = most.max(h.page.blob_memory());
        if round % 6 == 5 {
            eval(&mut h, "for (const e of document.querySelectorAll('link, iframe, style')) e.remove(); 0");
            run_frames(&mut h, 4);
            assert_eq!(h.page.blob_memory(), start, "round {round}");
        }
    }
    eprintln!("{rounds} rounds: the largest Blob count is {most}");
    assert!(most > 40_000, "{most}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A response without room in the Blob budget arrives in parts from a network that does not stop it. The `link`
/// gets one `error` event, the page keeps no byte of it, and a small file loads with a new `href`.
#[test]
fn a_response_without_room_is_one_error_event() {
    for part in [1000, 64 << 10, usize::MAX] {
        let mut h = empty_with_parts(part);
        h.page.set_blob_limit(200_000);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><link id=first rel=stylesheet href='/fits.css'><body><p id=t>text</p></body>"));
        h.net.respond("GET", &format!("{A}/fits.css"), css(&padded(100_000, 1)));
        h.net.respond("GET", &format!("{A}/large.css"), css(&padded(150_000, 2)));
        h.net.respond("GET", &format!("{A}/importer.css"), css("@import url(large.css); #t { margin-top: 3px }"));
        h.net.respond("GET", &format!("{A}/small.css"), css(&padded(50_000, 4)));
        load(&mut h);
        eval(&mut h, LINK_LOG);
        let held = h.page.blob_memory();
        assert!(held > 100_000 && held < 101_000, "{part}: {held}");
        eval(&mut h, "var l = link('/large.css'); 0");
        run_frames(&mut h, 8);
        assert_eq!(eval(&mut h, "got.join() + ' ' + getComputedStyle(document.getElementById('t')).marginLeft + ' ' + (l.sheet === null)"), "error /large.css 1px true", "{part}");
        assert_eq!(h.page.blob_memory(), held, "{part}");
        // The file that a sheet imports has no room: the sheet loads without it.
        eval(&mut h, "got.length = 0; var m = link('/importer.css'); 0");
        run_frames(&mut h, 8);
        assert_eq!(eval(&mut h, "got.join() + ' ' + getComputedStyle(document.getElementById('t')).marginTop + ' ' + getComputedStyle(document.getElementById('t')).marginLeft"), "load /importer.css 3px 1px", "{part}");
        assert!(h.page.blob_memory() < held + 100, "{part}: {}", h.page.blob_memory());
        eval(&mut h, "got.length = 0; l.href = '/small.css'; 0");
        run_frames(&mut h, 8);
        assert_eq!(eval(&mut h, "got.join() + ' ' + getComputedStyle(document.getElementById('t')).marginLeft"), "load /small.css 4px", "{part}");
        assert!(h.page.blob_memory() > held + 50_000 && h.page.blob_memory() <= 200_000, "{part}: {}", h.page.blob_memory());
        assert_eq!(ends(&mut h), [""; 0], "{part}");
    }
}

/// The files of sheets with a legacy encoding and with a byte order mark load, and the Blob budget counts the bytes
/// of their text. A file from the HTTP cache counts one time for each document that has it.
#[test]
fn the_blob_budget_counts_the_text_of_each_encoding_and_of_a_cached_file() {
    let mut h = empty_with_parts(7);
    let cache = HttpCache::new();
    h.page.set_http_cache(Some(cache.clone()));
    // "@charset" is not needed: the document has the encoding. The two Chinese characters are 4 bytes in GBK and 6 in UTF-8.
    let mut gbk = b"#t::before { content: '".to_vec();
    gbk.extend_from_slice(&[0xd6, 0xd0, 0xce, 0xc4]);
    gbk.extend_from_slice(b"' } #t { margin-left: 5px }");
    let mut marked = vec![0xef, 0xbb, 0xbf];
    marked.extend_from_slice(b"#t { margin-top: 6px }");
    let mut wide: Vec<u8> = vec![0xff, 0xfe];
    wide.extend("#t { margin-right: 7px }".encode_utf16().flat_map(u16::to_le_bytes));
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::new(200, "text/html; charset=gbk", b"<!doctype html><link rel=stylesheet href='/kept.css'><link rel=stylesheet href='/gbk.css'><link rel=stylesheet href='/marked.css'><link rel=stylesheet href='/wide.css'><body><p id=t>text</p></body>"));
    h.net.respond("GET", &format!("{A}/gbk.css"), ScriptedResponse::new(200, "text/css", &gbk));
    h.net.respond("GET", &format!("{A}/marked.css"), ScriptedResponse::new(200, "text/css", &marked));
    h.net.respond("GET", &format!("{A}/wide.css"), ScriptedResponse::new(200, "text/css", &wide));
    h.net.respond("GET", &format!("{A}/kept.css"), css(&padded(10_000, 0)).header("Cache-Control", "max-age=1000"));
    let texts = gbk.len() + 2 + marked.len() - 3 + (wide.len() - 2) / 2 + padded(10_000, 0).len();
    for round in 0..3 {
        load(&mut h);
        run_frames(&mut h, 3);
        assert_eq!(eval(&mut h, "(c => [c.marginLeft, c.marginTop, c.marginRight, getComputedStyle(document.getElementById('t'), '::before').content].join())(getComputedStyle(document.getElementById('t')))"), "5px,6px,7px,\"中文\"", "{round}");
        assert_eq!(h.page.blob_memory(), texts, "{round}");
    }
    // One request for the file that the cache keeps.
    assert_eq!(h.net.requests().iter().filter(|r| r.url.ends_with("/kept.css")).count(), 1);
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A script fills the Blob budget with Blob objects, and the user loads the document again. The files of the sheets
/// have no room: the document shows without them, as after an error of the network, and each `link` gets one event.
#[test]
fn a_document_without_blob_room_shows_without_its_sheets() {
    let mut h = empty();
    h.page.set_blob_limit(1 << 20);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><script>var got = [], held = [];</script><link rel=stylesheet href='/one.css' onload='got.push(\"load\")' onerror='got.push(\"error\")'><style>@import url(/two.css); #t { margin-top: 3px }</style><body><p id=t>text</p></body>"));
    h.net.respond("GET", &format!("{A}/one.css"), css(&padded(100_000, 1)));
    h.net.respond("GET", &format!("{A}/two.css"), css(&padded(100_000, 2)));
    load(&mut h);
    assert_eq!(eval(&mut h, "got.join() + ' ' + getComputedStyle(document.getElementById('t')).marginLeft"), "load 2px");
    eval(&mut h, "try { for (;;) held.push(new Blob([new Uint8Array(50000)])); } catch (e) { got.push(e.name); } got.join()");
    eval(&mut h, "held.length = 16; for (let i = 0; i < 8; i++) { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/one.css?' + i; l.onerror = () => got.push('error'); l.onload = () => got.push('load'); document.head.appendChild(l); } 0");
    run_frames(&mut h, 6);
    assert!(h.page.blob_memory() <= 1 << 20, "{}", h.page.blob_memory());
    assert_eq!(eval(&mut h, "got.length + ' ' + getComputedStyle(document.getElementById('t')).marginTop"), "10 3px");
    assert!(h.texts().iter().any(|t| t == "text"));
    assert_eq!(ends(&mut h), [""; 0]);
}

// ==== D. The record of a stop of the parser ====

/// A frame of another origin has a sheet above its half of the limit: the parser stops, and the page refuses the
/// frame. The record of the stop refuses no other parse: the document of the page parses sheets, `style`
/// attributes, a sheet of a script that no document has, and conditions, and it shows.
#[test]
fn a_stop_of_the_parser_in_a_frame_refuses_no_parse_of_the_page() {
    let mut h = empty();
    h.page.set_layout_limit(400_000);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>#t {{ margin-left: 1px }}</style><body><p id=t>top</p><div style='display: none'><p id=hidden style='margin-left: 9px'>hidden</p></div><iframe id=f src='{B}/f'></iframe></body>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("<!doctype html><style>{}</style><body><p style='--junk: {}' id=t>frame</p></body>", margins(1), "y".repeat(1000))));
    load(&mut h);
    run_frames(&mut h, 3);
    assert_eq!(ends(&mut h), [format!("{B}/f")]);
    for round in 0..5 {
        let got = eval(&mut h, &format!("(() => {{ document.getElementById('s').textContent = '#t {{ margin-left: {round}px }} @keyframes k {{ from {{ top: 0 }} to {{ top: 1px }} }} @position-try --p {{ left: 1px }}'; \
            document.getElementById('t').style.cssText = 'margin-top: {round}px; --own: 1'; const made = new CSSStyleSheet(); made.insertRule('.m {{ top: {round}px }}'); made.replaceSync(made.cssRules[0].cssText + ' .n {{ left: 0 }}'); \
            const svg = document.body.appendChild(new Image()); svg.src = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><style>rect {{ fill: red }}</style><rect width=\"10\" height=\"10\"/></svg>'); \
            return [getComputedStyle(document.getElementById('t')).marginLeft, getComputedStyle(document.getElementById('t')).marginTop, getComputedStyle(document.getElementById('hidden')).marginLeft, made.cssRules.length, CSS.supports('(top: 1px) and (not (bogus: 1))'), CSS.supports('selector(a > b)')].join(); }})()"));
        assert_eq!(got, format!("{round}px,{round}px,9px,2,true,true"), "{round}");
        run_frames(&mut h, 2);
        // The frame changes too: each attempt stops the parser again.
        let _ = h.page.eval_in_frame(0, "document.body.appendChild(document.createElement('u')); 0");
        run_frames(&mut h, 2);
        assert!(h.texts().iter().any(|t| t == "top"), "{round}");
        assert!(ends(&mut h).iter().all(|url| *url == format!("{B}/f")), "{round}");
    }
    // The frame gets a small sheet in the place of the large one, and it shows.
    h.page.eval_in_frame(0, "document.querySelector('style').textContent = '#t { margin-left: 4px }'; 0").unwrap();
    run_frames(&mut h, 3);
    assert_eq!(h.page.eval_in_frame(0, "getComputedStyle(document.getElementById('t')).marginLeft").unwrap(), "4px");
    assert!(h.texts().iter().any(|t| t == "frame"));
    assert_eq!(ends(&mut h), [""; 0]);
}

// ==== E. The new attempt of a refused document ====

const MOVING: &str = "<style>@keyframes move { from { margin-left: 0 } to { margin-left: 200px } } #anim { animation: move 1s linear infinite alternate }</style>";

/// The page refused a document. The host gives the page a larger limit, and nothing changes in the document. The
/// document shows again in the next frames if it has a running animation.
#[test]
fn a_refused_document_with_an_animation_comes_back_after_the_host_gives_room() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{MOVING}<body><p id=anim>anim</p><p>shown</p></body>")));
    load(&mut h);
    refuse(&mut h);
    run_frames(&mut h, 5);
    assert!(h.texts().is_empty());
    // A limit that is larger and still too small starts an attempt for each larger limit, not for each frame.
    let parsed = gloria::work::sheets();
    h.page.set_layout_limit(100);
    run_frames(&mut h, 20);
    assert!(h.texts().is_empty());
    assert!(gloria::work::sheets() - parsed <= 2, "{}", gloria::work::sheets() - parsed);
    assert!(ends(&mut h).len() <= 1);
    h.page.set_layout_limit(256 << 20);
    let mut frames = 0;
    while frames < 30 && !h.texts().iter().any(|t| t == "shown") {
        run_frames(&mut h, 1);
        frames += 1;
    }
    eprintln!("the document shows {frames} frames after the larger limit");
    assert!(frames <= 3, "{frames}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The same without an animation. The host changed the limit, and no other thing starts an attempt.
#[test]
fn a_refused_document_without_an_animation_comes_back_after_the_host_gives_room() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>p { color: green }</style><body><p id=anim>anim</p><p>shown</p></body>"));
    load(&mut h);
    refuse(&mut h);
    run_frames(&mut h, 5);
    // A limit that is larger and still too small starts one attempt, and the host gets no second event.
    let parsed = gloria::work::sheets();
    h.page.set_layout_limit(100);
    run_frames(&mut h, 20);
    assert!(h.texts().is_empty());
    assert!(gloria::work::sheets() - parsed <= 1, "{}", gloria::work::sheets() - parsed);
    assert_eq!(ends(&mut h), [""; 0]);
    h.page.set_layout_limit(256 << 20);
    let mut frames = 0;
    while frames < 30 && !h.texts().iter().any(|t| t == "shown") {
        run_frames(&mut h, 1);
        frames += 1;
    }
    eprintln!("the document shows {frames} frames after the larger limit");
    assert!(frames <= 3, "{frames}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The page refused the document of the top frame, which has no animation. The document of a frame frees memory.
/// The document of the top frame shows again without a change of its own.
#[test]
fn a_refused_document_without_an_animation_comes_back_after_another_document_frees_memory() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>{}</style><body><p>shown</p><iframe id=f src='/frame'></iframe>{}</body>", margins(1), paragraphs())));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html(&format!("<!doctype html><style id=big>{}</style><body>{}</body>", margins(1), paragraphs())));
    load(&mut h);
    run_frames(&mut h, 3);
    let all = count(&h);
    h.page.set_layout_limit(all - 100_000);
    eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
    run_frames(&mut h, 5);
    assert_eq!(ends(&mut h), [format!("{A}/")]);
    assert!(!h.texts().iter().any(|t| t == "shown"));
    // Without more room, 20 frames parse nothing.
    let parsed = gloria::work::sheets();
    run_frames(&mut h, 20);
    assert_eq!(gloria::work::sheets() - parsed, 0);
    h.page.eval_in_frame(0, "document.getElementById('big').remove(); 0").unwrap();
    let mut frames = 0;
    while frames < 30 && !h.texts().iter().any(|t| t == "shown") {
        run_frames(&mut h, 1);
        frames += 1;
    }
    eprintln!("the document shows {frames} frames after the frame freed its sheet");
    assert!(frames <= 4, "{frames}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A page with a frame of its origin. The document of the frame has a sheet of 300 KB.
fn page_with_large_frame(frame_head: &str, frame_body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{MOVING}<style id=s>{}</style><body><p id=anim>anim</p><p>shown</p><iframe id=f src='/frame'></iframe>{}</body>", margins(1), paragraphs())));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html(&format!("<!doctype html><style id=big>{}</style>{frame_head}<body>{frame_body}{}</body>", margins(1), paragraphs())));
    load(&mut h);
    run_frames(&mut h, 3);
    h
}

/// The page refused the document of the top frame, which has a running animation. The document of a frame frees
/// memory. The document of the top frame shows again without a change of its own.
#[test]
fn a_refused_document_with_an_animation_comes_back_after_another_document_frees_memory() {
    let mut h = page_with_large_frame("", "");
    let all = count(&h);
    h.page.set_layout_limit(all - 100_000);
    eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
    run_frames(&mut h, 5);
    assert_eq!(ends(&mut h), [format!("{A}/")]);
    assert!(!h.texts().iter().any(|t| t == "shown"));
    h.page.eval_in_frame(0, "document.getElementById('big').remove(); 0").unwrap();
    let mut frames = 0;
    while frames < 30 && !h.texts().iter().any(|t| t == "shown") {
        run_frames(&mut h, 1);
        frames += 1;
    }
    eprintln!("the document shows {frames} frames after the frame freed its sheet");
    assert!(frames <= 4, "{frames}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The page refused the document of the top frame, which has a running animation and does not fit. The document of
/// a frame has an animation that changes its layout, so the room of the page changes a little in each frame. The
/// page does not parse the sheets of the refused document, and it does not tell the host, for each frame.
#[test]
fn a_refused_document_makes_no_attempt_for_each_frame_while_another_document_moves() {
    let words = "word ".repeat(60);
    let mut h = page_with_large_frame("<style>@keyframes w { from { width: 40px } to { width: 380px } } #box { animation: w 0.9s linear infinite alternate }</style>", &format!("<div id=box>{words}</div>"));
    let all = count(&h);
    h.page.set_layout_limit(all - 250_000);
    eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
    run_frames(&mut h, 5);
    assert_eq!(ends(&mut h), [format!("{A}/")]);
    let parsed = gloria::work::sheets();
    let (mut events, mut shown, mut counts) = (0, 0, std::collections::BTreeSet::new());
    for _ in 0..100 {
        run_frames(&mut h, 1);
        events += ends(&mut h).len();
        shown += usize::from(h.texts().iter().any(|t| t == "shown"));
        counts.insert(count(&h));
    }
    let parsed = gloria::work::sheets() - parsed;
    eprintln!("100 frames: {events} refusals, {parsed} sheets parsed, {shown} frames show the top document, {} different counts", counts.len());
    assert!(counts.len() > 3, "the frame does not change the count: {counts:?}");
    // An attempt starts when the room is larger than at the last refusal: some frames, not each frame. Before the
    // rule of `Core::retry_fits`, the page parsed 200 sheets in the 100 frames.
    assert!(events <= 2 && parsed <= 24, "{events} refusals and {parsed} parsed sheets in 100 frames");
}

// ==== The time of a small change ====

/// Prints the time of a new text of a small second sheet on a page with 5000 elements: the median of 15 changes.
/// Run it with `--ignored --nocapture` to compare two versions.
#[test]
#[ignore]
fn time_of_a_new_text_of_a_small_sheet() {
    let body: String = (0..1000).map(|i| format!("<div class='row r{}'><span class=a>cell {i}</span><span class=b>b</span><em>c</em><i>d</i></div>", i % 9)).collect();
    let rules: String = (0..400).map(|i| format!(".r{} .k{i} {{ color: rgb({i}, 0, 0) }} .row:nth-child({}n) > .a {{ padding-left: {}px }} ", i % 9, 2 + i % 30, i % 5)).collect();
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>{rules}</style><style id=small>.b {{ color: red }}</style><body>{body}</body>")));
    load(&mut h);
    eval(&mut h, "document.querySelector('.a').getBoundingClientRect().x");
    run_frames(&mut h, 3);
    let mut times = Vec::new();
    for (name, paint_only) in [("a paint property", true), ("a layout property", false)] {
        let mut all = Vec::new();
        for i in 0..15 {
            let text = if paint_only { format!(".b {{ color: rgb({i}, 1, 1) }}") } else { format!(".b {{ padding-left: {i}px }}") };
            let start = std::time::Instant::now();
            h.page.eval(&format!("document.getElementById('small').textContent = {text:?}; 0")).unwrap();
            h.clock.advance(20.0);
            h.page.pump();
            h.page.display_list();
            all.push(start.elapsed());
        }
        all.sort();
        times.push(format!("{name}: {:.2} ms", all[7].as_secs_f64() * 1000.0));
    }
    eprintln!("TIME {}", times.join(", "));
}
