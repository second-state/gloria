//! A navigation to a fragment of the document is done in the call (HTML Standard, "navigate to a fragment"): the URL, the
//! new entry, `history.length`, `:target`, the scroll offset, `navigate`, and `popstate` change before the call returns,
//! and `hashchange` comes in a task of its own. The expected lines are the lines of Chrome 159 for the same page, with
//! the start of its session history (Chrome has one more entry before the page) and the place of `#b` (2018 in Chrome: the
//! test host has other line heights).

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// `note` writes into `log`; `state()` is the fragment, `history.length`, the id of `:target`, `scrollY`, the index of
/// the current entry, and `history.state`.
const TOOLS: &str = "<script>
var log = [];
const note = (...v) => log.push(v.join(' '));
const short = (u) => u.replace(/^[^#]*/, '') || '-';
addEventListener('popstate', (e) => note('popstate', JSON.stringify(e.state), short(location.href)));
addEventListener('hashchange', (e) => note('hashchange', short(e.oldURL), short(e.newURL)));
var api = false;
const watch = () => {
  api = true;
  navigation.addEventListener('navigate', (e) => note('navigate', e.navigationType, short(e.destination.url), e.hashChange));
  navigation.addEventListener('currententrychange', (e) => note('change', e.navigationType));
  navigation.addEventListener('navigatesuccess', () => note('success'));
};
const state = () => [short(location.href), history.length, document.querySelector(':target')?.id, Math.round(scrollY), api ? navigation.currentEntry.index : '', JSON.stringify(history.state)].join();
</script>";

const BODY: &str = "<div style='height:3000px'><p id=a style='margin-top:1000px'>a</p><p id=b style='margin-top:1000px'>b</p><a id=link href='#a'>l</a></div>";

fn site(api: bool) -> Harness {
    let mut h = empty();
    let watch = if api { "<script>watch()</script>" } else { "" };
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body style='margin:0'>{TOOLS}{watch}{BODY}</body>")));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

/// Runs a script and gives the lines of its events: before the call, in the call, the microtasks, and the tasks.
fn run(h: &mut Harness, code: &str) -> String {
    eval(h, "scrollTo(0, 0); return 0");
    settle(h);
    eval(h, &format!("log = []; note('before', state()); {code}; note('sync', state()); Promise.resolve().then(() => note('micro')); setTimeout(() => note('task'), 0); return 0"));
    settle(h);
    eval(h, "return log.join(' | ')").trim_matches('"').to_string()
}

#[test]
fn location_and_links_navigate_to_a_fragment_in_the_call() {
    let mut h = site(true);
    let cases = [
        ("location.hash = 'a'", "before -,1,,0,0,null | navigate push #a true | change push | popstate null #a | sync #a,2,a,1000,1,null | success | micro | hashchange - #a | task"),
        ("location.href = '#b'", "before #a,2,a,0,1,null | navigate push #b true | change push | popstate null #b | sync #b,3,b,2016,2,null | success | micro | hashchange #a #b | task"),
        ("location.assign('#a')", "before #b,3,b,0,2,null | navigate push #a true | change push | popstate null #a | sync #a,4,a,1000,3,null | success | micro | hashchange #b #a | task"),
        ("location.replace('#b')", "before #a,4,a,0,3,null | navigate replace #b true | change replace | popstate null #b | sync #b,4,b,2016,3,null | success | micro | hashchange #a #b | task"),
        ("document.getElementById('link').click()", "before #b,4,b,0,3,null | navigate push #a true | change push | popstate null #a | sync #a,5,a,1000,4,null | success | micro | hashchange #b #a | task"),
        ("location.hash = 'a'", "before #a,5,a,0,4,null | sync #a,5,a,0,4,null | micro | task"),
        ("location.hash = 'x1'; history.replaceState({r: 1}, ''); note('after replace', state())", "before #a,5,a,0,4,null | navigate push #x1 true | change push | popstate null #x1 | navigate replace #x1 false | change replace | after replace #x1,6,,0,5,{\\\"r\\\":1} | sync #x1,6,,0,5,{\\\"r\\\":1} | success | micro | hashchange #a #x1 | task"),
        ("location.hash = 'x2'; history.pushState({p: 1}, ''); note('after push', state())", "before #x1,6,,0,5,{\\\"r\\\":1} | navigate push #x2 true | change push | popstate null #x2 | navigate push #x2 false | change push | after push #x2,8,,0,7,{\\\"p\\\":1} | sync #x2,8,,0,7,{\\\"p\\\":1} | success | micro | hashchange #x1 #x2 | task"),
        // A traversal is not in the call.
        ("history.back()", "before #x2,8,,0,7,{\\\"p\\\":1} | sync #x2,8,,0,7,{\\\"p\\\":1} | micro | navigate traverse #x2 false | change traverse | success | popstate null #x2 | task"),
        ("history.back()", "before #x2,8,,0,6,null | sync #x2,8,,0,6,null | micro | navigate traverse #x1 true | change traverse | success | popstate {\\\"r\\\":1} #x1 | hashchange #x2 #x1 | task"),
        ("history.forward()", "before #x1,8,,0,5,{\\\"r\\\":1} | sync #x1,8,,0,5,{\\\"r\\\":1} | micro | navigate traverse #x2 true | change traverse | success | popstate null #x2 | hashchange #x1 #x2 | task"),
        ("location.hash = 't1'; location.hash = 't2'", "before #x2,8,,0,6,null | navigate push #t1 true | change push | popstate null #t1 | navigate push #t2 true | change push | popstate null #t2 | sync #t2,9,,0,8,null | success | micro | hashchange #x2 #t1 | hashchange #t1 #t2 | task"),
        ("addEventListener('beforeunload', () => note('beforeunload')); location.hash = 'bu'", "before #t2,9,,0,8,null | navigate push #bu true | change push | popstate null #bu | sync #bu,10,,0,9,null | success | micro | hashchange #t2 #bu | task"),
        ("location.hash = ''", "before #bu,10,,0,9,null | navigate push # true | change push | popstate null # | sync #,11,,0,10,null | success | micro | hashchange #bu # | task"),
        ("navigation.navigate('#nv')", "before #,11,,0,10,null | navigate push #nv true | change push | popstate null #nv | sync #nv,12,,0,11,null | success | micro | hashchange # #nv | task"),
    ];
    for (code, want) in cases {
        assert_eq!(run(&mut h, code), want, "{code}");
    }
}

#[test]
fn a_document_without_the_navigation_api_gets_the_same_events() {
    let mut h = site(false);
    assert_eq!(run(&mut h, "location.hash = 'b'"), "before -,1,,0,,null | popstate null #b | sync #b,2,b,2016,,null | micro | hashchange - #b | task");
    assert_eq!(run(&mut h, "document.getElementById('link').click(); note('target', document.querySelector(':target').id)"), "before #b,2,b,0,,null | popstate null #a | target a | sync #a,3,a,1000,,null | micro | hashchange #b #a | task");
    // `#top` and an empty fragment name the top of the document.
    eval(&mut h, "scrollTo(0, 500); return 0");
    assert_eq!(eval(&mut h, "location.hash = 'top'; return [scrollY, history.length]"), "[0,4]");
}

/// A listener of `navigate` cancels a navigation to a fragment, or it takes it: then the document has no `popstate` and no
/// `hashchange` (HTML Standard, "URL and history update steps").
#[test]
fn a_listener_of_navigate_cancels_or_takes_a_navigation_to_a_fragment() {
    let mut h = site(true);
    eval(&mut h, "globalThis.mode = 'cancel'; navigation.addEventListener('navigate', (e) => { if (mode === 'cancel') e.preventDefault(); else if (mode === 'take') e.intercept(); }); return 0");
    assert_eq!(run(&mut h, "location.hash = 'a'"), "before -,1,,0,0,null | navigate push #a true | sync -,1,,0,0,null | micro | task");
    assert_eq!(run(&mut h, "mode = 'take'; location.hash = 'a'"), "before -,1,,0,0,null | navigate push #a true | change push | sync #a,2,,0,1,null | success | micro | task");
}

/// A navigation to a fragment does not end the navigation to another document, as in Chrome.
#[test]
fn a_fragment_does_not_end_the_navigation_to_another_document() {
    let mut h = site(false);
    h.net.respond("GET", &format!("{A}/next"), ScriptedResponse::html("<!doctype html><p id=next>next</p>"));
    h.net.hold("GET", &format!("{A}/next"));
    eval(&mut h, "location.href = '/next'; return 0");
    h.settle();
    assert_eq!(eval(&mut h, "location.hash = 'a'; return [location.hash, history.length]"), "[\"#a\",2]");
    h.net.release("GET", &format!("{A}/next"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, history.length]"), "[\"/next\",3]");
}

/// A frame of the same origin navigates to a fragment in the call of the script of its parent. A frame of another
/// origin does it after the task, because its window is the cross-origin window.
#[test]
fn a_frame_navigates_to_a_fragment_in_the_call() {
    let mut h = empty();
    let frame = format!("<!doctype html><body>{TOOLS}<p id=f>f</p></body>");
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}<iframe id=same src=/frame></iframe><iframe id=other src={B}/frame></iframe></body>")));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html(&frame));
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html(&frame));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    let out = eval(&mut h, "const w = document.getElementById('same').contentWindow; w.location.hash = 'f'; return [w.location.hash, w.document.querySelector(':target').id, w.log]");
    assert_eq!(out, r##"["#f","f",["popstate null #f"]]"##);
    eval(&mut h, "document.getElementById('other').contentWindow.location.href = 'http://b.test/frame#f'; return 0");
    settle(&mut h);
    assert_eq!(h.page.eval_in_frame(1, "JSON.stringify([location.hash, document.querySelector(':target').id, log])").unwrap(), r##"["#f","f",["popstate null #f","hashchange - #f"]]"##);
}

/// A click of the user and a navigation of the host go through the same steps. A target in a closed `details` element
/// opens it after the call, because `beforematch` and `toggle` are events, and the page scrolls to it then.
#[test]
fn the_user_the_host_and_hidden_targets() {
    let mut h = site(true);
    h.click_id("link");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [log, state()]"), r##"[["navigate push #a true","change push","popstate null #a","success","hashchange - #a"],"#a,2,a,1000,1,null"]"##);
    eval(&mut h, "log = []; return 0");
    h.page.navigate(&format!("{A}/#b"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [log, state()]"), r##"[["navigate push #b true","change push","popstate null #b","success","hashchange #a #b"],"#b,3,b,2016,2,null"]"##);
    eval(&mut h, "scrollTo(0, 0); document.body.insertAdjacentHTML('beforeend', '<div style=\"height:2000px\"></div><details id=d><summary>s</summary><p id=inner>x</p></details>'); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "location.hash = 'inner'; return [document.querySelector(':target').id, scrollY, document.getElementById('d').open]"), r#"["inner",0,false]"#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [document.getElementById('d').open, scrollY > 2000]"), "[true,true]");
}
