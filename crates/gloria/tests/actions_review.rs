//! The attack tests of an independent review of the actions of a task (`Core::acting`, `Page::frame_work`,
//! `Page::unload_events`).

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;

const START: &str = "<script>const $ = (s) => document.getElementById(s); let log = [];</script>";

fn page(body: &str) -> Harness {
    let h = harness(&format!("<!doctype html>{PLAIN}{START}<body>{body}"));
    for path in ["one", "two", "three", "evil"] {
        h.net.respond("GET", &format!("{ORIGIN}/{path}"), ScriptedResponse::html(&format!("<p id={path}>{path}")));
    }
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The last navigation of a task wins, as in Chrome, also if the document has a listener of `beforeunload`.
#[test]
fn the_last_navigation_wins() {
    let body = "<a id=a href=/one>1</a><a id=b href=/two>2</a><form id=f action=/three></form>";
    for listener in ["", "onbeforeunload = () => { log.push('b'); };"] {
        for (code, path) in [
            ("$('a').click(); $('b').click()", "/two"),
            ("$('b').click(); $('a').click()", "/one"),
            ("$('a').click(); $('b').click(); $('f').submit()", "/three"),
            ("$('f').submit(); location.href = '/one'", "/one"),
            ("location.href = '/one'; $('b').click()", "/two"),
        ] {
            let mut h = page(body);
            eval(&mut h, &format!("{listener} {code}"));
            h.settle();
            assert_eq!(h.page.url().split('?').next().unwrap(), format!("{ORIGIN}{path}"), "{listener} {code}");
        }
    }
}

/// A script makes a link only to click it, or removes the link in its listener.
#[test]
fn a_link_that_is_not_in_the_tree() {
    for code in ["const a = document.createElement('a'); a.href = '/one'; a.click()", "$('a').onclick = () => $('a').remove(); $('a').click()"] {
        let mut h = page("<a id=a href=/one>1</a>");
        eval(&mut h, code);
        h.settle();
        assert_eq!(h.page.url(), format!("{ORIGIN}/one"), "{code}");
    }
}

/// The listeners of the events of a document that goes away act again and again: the stack does not grow, and they do
/// not stop the navigation of the user.
#[test]
fn the_listeners_of_an_unload_do_not_keep_the_user() {
    let body = "<label id=l for=c>l</label><input type=checkbox id=c><a id=a href=/evil>a</a><a id=j href='#x'>j</a><button id=b>b</button>";
    for event in ["beforeunload", "pagehide", "unload"] {
        for code in [
            "$('c').onclick = () => { if (++n < 200000) $('l').click(); }; $('l').click()",
            "for (let i = 0; i < 1000; i++) $('a').click()",
            "for (let i = 0; i < 1000; i++) { $('b').click(); $('a').click(); location.href = '/evil'; location.hash = 'y' + i; }",
            "$('b').onclick = () => { if (++n < 200000) { $('b').click(); $('a').click(); } }; $('a').click()",
            "for (let i = 0; i < 200; i++) history.pushState(i, '', '#' + i); history.back()",
        ] {
            let mut h = page(body);
            eval(&mut h, &format!("globalThis.n = 0; addEventListener('{event}', () => {{ {code} }})"));
            h.page.navigate(&format!("{ORIGIN}/one"));
            for _ in 0..5 {
                h.settle();
                h.clock.advance(5.0);
            }
            assert_eq!(h.page.url(), format!("{ORIGIN}/one"), "{event} {code}");
            assert!(h.page.pump().next_timer.is_none(), "{event} {code}");
        }
    }
}

/// An action of a listener removes its frame, or replaces its document. The actions of the page still run.
#[test]
fn the_document_goes_away_in_its_action() {
    for code in [
        "parent.document.getElementById('f').remove()",
        "parent.document.getElementById('f').src = 'about:blank'",
        "document.open(); document.write('<p>new'); document.close()",
        "location.href = 'about:blank'",
    ] {
        let mut h = page("<iframe id=f srcdoc='<button id=b>b</button><input type=checkbox id=c><label id=l for=c>l</label>'></iframe><input type=checkbox id=k><label id=m for=k>m</label>");
        h.settle();
        let run = format!("const d = $('f').contentDocument, w = $('f').contentWindow; d.getElementById('c').onclick = w.Function(\"{}\"); d.getElementById('l').click(); $('m').click(); d.getElementById('l').click();", code.replace('"', "\\\""));
        eval(&mut h, &run);
        h.settle();
        h.page.gc();
        assert_eq!(eval(&mut h, "return $('k').checked"), "true", "{code}");
        // The flag of the loop is off: the next action runs.
        eval(&mut h, "$('m').click()");
        assert_eq!(eval(&mut h, "return $('k').checked"), "false", "{code}");
        h.settle();
        assert!(h.page.pump().next_timer.is_none(), "{code}");
    }
}

/// A page that acts without an end gives the control back to the host in each `pump`.
#[test]
fn an_endless_action_gives_the_control_back() {
    let mut h = page("<a id=l href='javascript:void next()'>l</a><p id=p>p</p>");
    eval(&mut h, "globalThis.n = 0; globalThis.next = () => { n++; if (!globalThis.halt) $('l').click(); }; $('l').click()");
    let first: u32 = eval(&mut h, "return n").parse().unwrap();
    assert!(first <= 101, "{first}");
    let pump = h.page.pump();
    assert!(pump.next_timer.is_some_and(|t| t <= gloria::host::Clock::now(&h.clock)), "the host calls again at once");
    h.click_id("p");
    eval(&mut h, "globalThis.halt = true");
    h.settle();
    h.settle();
    assert!(h.page.pump().next_timer.is_none());
}

/// A label that a listener clicks again does nothing in its own click, as in Chrome.
#[test]
fn a_label_in_its_own_click() {
    let mut h = page("<input type=checkbox id=c><label id=l for=c>l</label>");
    eval(&mut h, "globalThis.n = 0; $('c').onclick = () => { n++; $('l').click(); }; $('l').click()");
    assert_eq!(eval(&mut h, "return n + ' ' + $('c').checked"), "1 true");
}

/// A script that puts a script into the document again and again.
#[test]
fn scripts_that_add_scripts() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<script>globalThis.n = 0; globalThis.add = () => { if (++n < 5000) { const s = document.createElement('script'); s.src = 'data:text/javascript,add()'; document.head.append(s); } }; add()</script>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..100 {
        h.settle();
    }
    assert!(h.page.eval("String(n)").unwrap().parse::<u32>().unwrap() > 60);
}
