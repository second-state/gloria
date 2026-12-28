//! A script changes the sheet of a `link` element: the sheet has one parsed form, and it counts one time in the layout
//! limit (docs/browser-design.md, section 9, "The layout limit", "The form of the file of a `link` goes away").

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

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{}: {e}", &code[..code.len().min(300)]));
    run_frames(h, 4);
    out
}

fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

fn count(h: &mut Harness) -> usize {
    h.page.gc();
    run_frames(h, 2);
    h.page.layout_memory().0
}

fn width(h: &mut Harness) -> String {
    eval(h, "getComputedStyle(document.getElementById('p')).width")
}

/// A sheet of approximately 200 KB that gives the paragraph a width.
fn big(width: usize) -> String {
    (0..200).map(|i| format!(".a{i} {{ margin-left: 1px; --v{i}: {} }} ", "x".repeat(1000))).chain([format!("#p {{ width: {width}px }}")]).collect()
}

/// The two pages: the rules are in the file of the `link`, or in a sheet that the file imports.
const FILES: [(&str, &str); 2] = [("the file", "/big.css"), ("an import of the file", "/outer.css")];

fn open(href: &str) -> Harness {
    let mut h = empty();
    let file = |text: &str| ScriptedResponse::new(200, "text/css", text.as_bytes());
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><link id=l rel=stylesheet href='{href}'><body><p id=p>text</p></body>")));
    h.net.respond("GET", &format!("{A}/big.css"), file(&big(70)));
    h.net.respond("GET", &format!("{A}/outer.css"), file("@import url(/middle.css); .outer { top: 0 }"));
    h.net.respond("GET", &format!("{A}/middle.css"), file("@import url(/big.css); .middle { top: 0 }"));
    h.page.navigate(&format!("{A}/"));
    run_frames(&mut h, 8);
    eval(&mut h, "var l = document.getElementById('l'); 0");
    assert_eq!(width(&mut h), "70px");
    h
}

/// The count of a page after a change of a small rule is the count before it, and not the count with a second form of
/// the sheet.
#[test]
fn a_changed_sheet_of_a_link_counts_one_time() {
    for (name, href) in FILES {
        for change in ["l.sheet.insertRule('.z { top: 1px }', l.sheet.cssRules.length); 0", "l.sheet.cssRules[l.sheet.cssRules.length - 1].style.top = '3px'; 0", "l.sheet.media.mediaText = 'screen'; 0"] {
            let mut h = open(href);
            let before = count(&mut h);
            assert!(before > 200_000, "{name}: {before}");
            for _ in 0..3 {
                eval(&mut h, change);
                assert_eq!(width(&mut h), "70px", "{name}: {change}");
                let after = count(&mut h);
                assert!(after.abs_diff(before) < 20_000, "{name}: {change}: {before} bytes before and {after} bytes after");
            }
        }
    }
}

/// The first change of the rules of a `link` near the limit gives no refusal: the page parses the new form without the
/// form of the file.
#[test]
fn the_first_change_of_a_link_near_the_limit_gives_no_refusal() {
    for (name, href) in FILES {
        let mut h = open(href);
        let before = count(&mut h);
        h.page.set_layout_limit(before + 100_000);
        eval(&mut h, "l.sheet.insertRule('#p { height: 9px }', l.sheet.cssRules.length); 0");
        assert_eq!((ends(&mut h), width(&mut h)), (vec![], "70px".to_string()), "{name}");
        assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('p')).height"), "9px", "{name}");
    }
}

/// `disabled` of the sheet object gives the sheet no rules, and then the rules of the file again. The form of the file
/// goes away and comes back, without a request.
#[test]
fn a_sheet_without_a_change_gets_the_rules_of_its_file_again() {
    for (name, href) in FILES {
        let mut h = open(href);
        let before = count(&mut h);
        h.page.set_layout_limit(before + 100_000);
        let requests = h.net.requests().len();
        for _ in 0..3 {
            eval(&mut h, "l.sheet.disabled = true; 0");
            assert_ne!(width(&mut h), "70px", "{name}");
            let off = count(&mut h);
            assert!(off < before / 4, "{name}: {before} bytes, and {off} bytes without the rules");
            eval(&mut h, "l.sheet.disabled = false; 0");
            assert_eq!((ends(&mut h), width(&mut h)), (vec![], "70px".to_string()), "{name}");
            let after = count(&mut h);
            assert!(after.abs_diff(before) < 20_000, "{name}: {before} and {after}");
        }
        // Both changes in one task, with a read between them.
        assert_eq!(eval(&mut h, "l.sheet.disabled = true; const w = getComputedStyle(p).width; l.sheet.disabled = false; (w === '70px') + ' ' + getComputedStyle(p).width"), "false 70px", "{name}");
        assert_eq!(h.net.requests().len(), requests, "{name}");
        assert_eq!(ends(&mut h), [""; 0], "{name}");
    }
}

/// The rules that a script gave to an imported sheet stay while the sheet of the `link` has no rules.
#[test]
fn a_changed_import_stays_changed_after_disabled() {
    let mut h = open("/outer.css");
    eval(&mut h, "var imp = l.sheet.cssRules[0].styleSheet.cssRules[0].styleSheet; imp.insertRule('#p { width: 80px }', imp.cssRules.length); 0");
    assert_eq!(width(&mut h), "80px");
    let before = count(&mut h);
    eval(&mut h, "l.sheet.disabled = true; 0");
    assert_ne!(width(&mut h), "80px");
    assert!(count(&mut h) < before / 4);
    eval(&mut h, "l.sheet.disabled = false; 0");
    assert_eq!(width(&mut h), "80px");
    let after = count(&mut h);
    assert!(after.abs_diff(before) < 20_000, "{before} and {after}");
}

/// A file of an import arrives while the script has the sheet of the `link` disabled. The page parses the file when the
/// sheet has its rules again.
#[test]
fn an_import_that_arrives_late_waits_for_the_rules_of_the_file() {
    let mut h = empty();
    let file = |text: &str| ScriptedResponse::new(200, "text/css", text.as_bytes());
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><body><p id=p>text</p></body>"));
    h.net.respond("GET", &format!("{A}/outer.css"), file("@import url(/middle.css);"));
    h.net.respond("GET", &format!("{A}/middle.css"), file("@import url(/big.css);"));
    h.net.respond("GET", &format!("{A}/big.css"), file(&big(70)));
    h.net.hold("GET", &format!("{A}/middle.css"));
    h.page.navigate(&format!("{A}/"));
    run_frames(&mut h, 4);
    eval(&mut h, "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/outer.css'; document.head.append(l); 0");
    let before = count(&mut h);
    eval(&mut h, "l.sheet.disabled = true; 0");
    h.net.release("GET", &format!("{A}/middle.css"));
    run_frames(&mut h, 6);
    assert_ne!(width(&mut h), "70px");
    let off = count(&mut h);
    assert!(off < before + 20_000, "{before} and {off}");
    eval(&mut h, "l.sheet.disabled = false; 0");
    run_frames(&mut h, 6);
    assert_eq!(width(&mut h), "70px");
}

/// The document is refused while its `link` has the rules of a script. It comes back with these rules, one time in the
/// count, and later the sheet gets the rules of its file.
#[test]
fn a_refused_document_comes_back_with_one_form_of_a_changed_link() {
    for (name, href) in FILES {
        let mut h = open(href);
        let before = count(&mut h);
        eval(&mut h, "l.sheet.insertRule('#p { width: 80px !important }', l.sheet.cssRules.length); 0");
        for change in ["0", "l.sheet.disabled = true; 0", "l.sheet.disabled = false; 0", "l.sheet.deleteRule(l.sheet.cssRules.length - 1); 0"] {
            h.page.set_layout_limit(1);
            eval(&mut h, "document.body.append('x'); 0");
            assert_eq!(ends(&mut h), [format!("{A}/")], "{name}: {change}");
            eval(&mut h, change);
            h.page.set_layout_limit(before + 100_000);
            eval(&mut h, "document.body.append('x'); 0");
            let wide = width(&mut h);
            let after = count(&mut h);
            assert_eq!(ends(&mut h), [""; 0], "{name}: {change}");
            if change.contains("true") {
                assert!(after < before / 4, "{name}: {before} and {after}");
            } else {
                assert_eq!(wide, if change.contains("delete") { "70px" } else { "80px" }, "{name}: {change}");
                assert!(after.abs_diff(before) < 20_000, "{name}: {change}: {before} and {after}");
            }
        }
    }
}

/// The refusal comes while the sheet has the rules of its file, after the form of the file came back.
#[test]
fn a_refusal_of_the_rules_of_the_file_is_one_event() {
    let mut h = open("/outer.css");
    let before = count(&mut h);
    eval(&mut h, "l.sheet.disabled = true; 0");
    h.page.set_layout_limit(before / 2);
    eval(&mut h, "l.sheet.disabled = false; 0");
    assert_eq!(ends(&mut h), [format!("{A}/")]);
    eval(&mut h, "l.sheet.disabled = true; 0");
    h.page.set_layout_limit(before + 100_000);
    eval(&mut h, "l.sheet.disabled = false; 0");
    assert_eq!((ends(&mut h), width(&mut h)), (vec![], "70px".to_string()));
}

/// The document must not read a file of another origin, but a script disables its sheet. The rules of the file come back,
/// also after a change of the media queries, which such a sheet does not take.
#[test]
fn the_sheet_of_another_origin_comes_back_after_disabled() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><link id=l rel=stylesheet href='http://b.test/big.css'><body><p id=p>text</p></body>"));
    h.net.respond("GET", "http://b.test/big.css", ScriptedResponse::new(200, "text/css", big(70).as_bytes()));
    h.page.navigate(&format!("{A}/"));
    run_frames(&mut h, 8);
    eval(&mut h, "var l = document.getElementById('l'); 0");
    let before = count(&mut h);
    assert_eq!(width(&mut h), "70px");
    for change in ["l.sheet.disabled = false; 0", "l.sheet.media.mediaText = 'screen'; l.sheet.disabled = false; 0"] {
        eval(&mut h, "l.sheet.disabled = true; 0");
        assert_ne!(width(&mut h), "70px");
        assert!(count(&mut h) < before / 4);
        eval(&mut h, change);
        assert_eq!(width(&mut h), "70px", "{change}");
        assert!(count(&mut h).abs_diff(before) < 20_000);
    }
}

/// Random changes of the sheet of a `link`, with refusals between them. A model has the rules, and the page shows what
/// the model says. The count has the sheet at most one time.
#[test]
fn random_changes_of_a_link_give_the_styles_of_a_model() {
    for (seed, (name, href)) in (1u64..).zip(FILES.into_iter().cycle().take(12)) {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut next = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let mut h = open(href);
        let before = count(&mut h);
        let first = eval(&mut h, "l.sheet.cssRules.length").parse::<usize>().unwrap();
        // The widths of the rules that the script added, and `disabled`. The last rule wins.
        let (mut added, mut off, mut refused, mut value) = (Vec::<u32>::new(), false, false, 100);
        let mut log = String::new();
        for _ in 0..40 {
            let code = match next(7) {
                0 | 1 => {
                    value += 1;
                    added.push(value);
                    format!("l.sheet.insertRule('#p {{ width: {value}px }}', l.sheet.cssRules.length); 0")
                }
                2 if !added.is_empty() => {
                    let at = next(added.len() as u64) as usize;
                    added.remove(at);
                    format!("l.sheet.deleteRule({}); 0", first + at)
                }
                3 | 4 => {
                    off = !off;
                    format!("l.sheet.disabled = {off}; 0")
                }
                5 => {
                    refused = !refused;
                    h.page.set_layout_limit(if refused { 1 } else { before + 150_000 });
                    "document.body.append('x'); 0".to_string()
                }
                _ => "l.sheet.media.mediaText = l.sheet.media.mediaText === 'all' ? 'screen' : 'all'; 0".to_string(),
            };
            log.push_str(&format!("{code}\n"));
            eval(&mut h, &code);
            if refused {
                continue;
            }
            ends(&mut h);
            let wide = width(&mut h);
            match added.last() {
                _ if off => assert_eq!(wide, "384px", "{name}, {seed}:\n{log}"),
                Some(value) => assert_eq!(wide, format!("{value}px"), "{name}, {seed}:\n{log}"),
                None => assert_eq!(wide, "70px", "{name}, {seed}:\n{log}"),
            }
            let now = count(&mut h);
            assert!(now < if off { before / 4 } else { before + 20_000 }, "{name}, {seed}: {before} and {now}\n{log}");
        }
        assert!(ends(&mut h).len() <= 1, "{name}, {seed}");
    }
}

/// `disabled` of the sheet object of an `@import` rule takes its rules away and gives them back, also with a change of its
/// rules, and also for an import of an import.
#[test]
fn an_import_gets_the_rules_of_its_file_again() {
    for owner in ["<link id=l rel=stylesheet href='/outer.css'>", "<style id=l>@import url(/middle.css);</style>"] {
        let mut h = open("/outer.css");
        h.net.respond("GET", &format!("{A}/two"), ScriptedResponse::html(&format!("<!doctype html>{owner}<body><p id=p>text</p></body>")));
        h.page.navigate(&format!("{A}/two"));
        run_frames(&mut h, 8);
        let path = if owner.starts_with("<link") { ".cssRules[0].styleSheet" } else { "" };
        eval(&mut h, &format!("var l = document.getElementById('l'), middle = l.sheet{path}.cssRules[0].styleSheet, inner = l.sheet.cssRules[0].styleSheet; if (middle.cssRules[0].styleSheet) middle = middle.cssRules[0].styleSheet; 0"));
        // `inner` is the sheet that the element imports, and `middle` is the sheet with the large rules.
        let before = count(&mut h);
        h.page.set_layout_limit(before + 100_000);
        assert_eq!(width(&mut h), "70px", "{owner}");
        for sheet in ["middle", "inner"] {
            for _ in 0..2 {
                eval(&mut h, &format!("{sheet}.disabled = true; 0"));
                assert_eq!(width(&mut h), "384px", "{owner}: {sheet}");
                assert!(count(&mut h) < before / 4, "{owner}: {sheet}");
                eval(&mut h, &format!("{sheet}.disabled = false; 0"));
                run_frames(&mut h, 8);
                assert_eq!((ends(&mut h), width(&mut h)), (vec![], "70px".to_string()), "{owner}: {sheet}");
                assert!(count(&mut h).abs_diff(before) < 20_000, "{owner}: {sheet}");
            }
        }
        // Both are disabled, and they come back in each order.
        for order in [["middle", "inner"], ["inner", "middle"]] {
            eval(&mut h, "middle.disabled = inner.disabled = true; 0");
            assert_eq!(width(&mut h), "384px", "{owner}");
            eval(&mut h, &format!("{}.disabled = false; 0", order[0]));
            run_frames(&mut h, 8);
            assert_eq!(width(&mut h), "384px", "{owner}: {order:?}");
            eval(&mut h, &format!("{}.disabled = false; 0", order[1]));
            run_frames(&mut h, 8);
            assert_eq!(width(&mut h), "70px", "{owner}: {order:?}");
        }
        // The rules of the script come back, not the rules of the file.
        eval(&mut h, "middle.insertRule('#p { width: 80px }', middle.cssRules.length); middle.disabled = true; 0");
        assert_eq!(width(&mut h), "384px", "{owner}");
        eval(&mut h, "middle.disabled = false; 0");
        assert_eq!(width(&mut h), "80px", "{owner}");
        // A refused document gets the rules of the file.
        eval(&mut h, "inner.disabled = true; 0");
        h.page.set_layout_limit(1);
        eval(&mut h, "document.body.append('x'); 0");
        assert_eq!(ends(&mut h).len(), 1, "{owner}");
        eval(&mut h, "inner.disabled = false; 0");
        h.page.set_layout_limit(before + 100_000);
        eval(&mut h, "document.body.append('x'); 0");
        run_frames(&mut h, 8);
        assert_eq!((ends(&mut h), width(&mut h)), (vec![], "80px".to_string()), "{owner}");
    }
}
