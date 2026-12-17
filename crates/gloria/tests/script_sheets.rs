//! A script of the parser waits for the style sheets before it (docs/browser-design.md, section 12).

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

/// Loads a page. The network holds the file `/held.css` until `h.net.release`.
fn open(html: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{html}")));
    h.net.respond("GET", &held(), ScriptedResponse::new(200, "text/css", b"p { width: 77px }"));
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), ScriptedResponse::new(200, "text/javascript", b"w('file')"));
    h.net.hold("GET", &held());
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    h
}

fn held() -> String {
    format!("{ORIGIN}/held.css")
}

fn log(h: &mut Harness) -> String {
    h.page.eval("log.join(' ')").expect("the script")
}

const START: &str = "<script>log = []; w = (n) => log.push(n + getComputedStyle(document.querySelector('p')).width)</script><p>x</p><style>p { width: 5px }</style>";

#[test]
fn a_script_waits_for_the_sheets_before_it() {
    for (sheet, script, name) in [
        ("<link rel=stylesheet href=held.css>", "<script>w('inline')</script>", "inline"),
        ("<link rel=stylesheet href=held.css>", "<script src=a.js></script>", "file"),
        ("<link rel=stylesheet href=held.css>", "<script defer src=a.js></script>", "file"),
        ("<link rel=stylesheet href=held.css>", "<script type=module>w('module')</script>", "module"),
        ("<style>@import 'held.css';</style>", "<script>w('import')</script>", "import"),
        ("<link rel=stylesheet href=held.css media=screen>", "<script>w('media')</script>", "media"),
    ] {
        let mut h = open(&format!("{START}{sheet}{script}<b id=after></b>"));
        assert_eq!(log(&mut h), "", "{sheet}{script}");
        h.net.release("GET", &held());
        h.settle();
        assert_eq!(log(&mut h), format!("{name}77px"), "{sheet}{script}");
        assert_eq!(h.page.eval("String(!!document.getElementById('after'))").unwrap(), "true");
    }
}

#[test]
fn a_script_does_not_wait_for_the_other_sheets() {
    for sheet in [
        "<link rel=stylesheet href=held.css media=print>",
        "<link rel='alternate stylesheet' title=t href=held.css>",
        "<link rel=stylesheet disabled href=held.css>",
        "<link rel=preload as=style href=held.css>",
        // A script made the element.
        "<script>{ const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'held.css'; document.head.append(l) }</script>",
        "<script>document.head.insertAdjacentHTML('beforeend', '<link rel=stylesheet href=held.css>')</script>",
    ] {
        let mut h = open(&format!("{START}{sheet}<script>w('now')</script>"));
        assert_eq!(log(&mut h), "now5px", "{sheet}");
    }
}

#[test]
fn a_sheet_that_fails_lets_the_script_run() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{START}<link rel=stylesheet href=none.css><script>w('then')</script>")));
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    assert_eq!(log(&mut h), "then5px");
}

#[test]
fn a_written_script_waits_too() {
    let mut h = open(&format!("{START}<script>document.write(\"<link rel=stylesheet href=held.css><script>w('written')</\" + 'script>'); w('after')</script><script>w('next')</script>"));
    assert_eq!(log(&mut h), "after5px");
    h.net.release("GET", &held());
    h.settle();
    assert_eq!(log(&mut h), "after5px written77px next77px");
}

#[test]
fn an_async_script_and_a_timer_do_not_wait() {
    let mut h = open(&format!("{START}<script>setTimeout(() => w('timer'))</script><link rel=stylesheet href=held.css><script async src=a.js></script><script>w('inline')</script>"));
    h.settle();
    let mut early: Vec<String> = log(&mut h).split(' ').map(str::to_string).collect();
    early.sort();
    assert_eq!(early, ["file5px", "timer5px"]);
    h.net.release("GET", &held());
    h.settle();
    assert!(log(&mut h).ends_with(" inline77px"));
}
