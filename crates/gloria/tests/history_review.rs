//! Attack tests of an independent review of the limits of the session history (`navigate::MAX_HISTORY_ENTRIES`,
//! `Page::set_history_limit`, the removal of the entries whose state a `pushState` discarded) and of the bodies
//! of requests in the budget of the messages.
//!
//! The second part has the attack tests of an independent review of the navigation to a fragment in the call and of
//! the joint session history (`crate::joint`, `toFragment` in `js/navigation.js`). The expected lines of the tests
//! that compare with a browser are the lines of Chrome 159 for the same page.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use std::time::{Duration, Instant};

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const MIB: usize = 1 << 20;

const TOOLS: &str = "<script>function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }
var big = 'x'.repeat(1024 * 1024);</script>";

fn run(h: &mut Harness) {
    for _ in 0..30 {
        let pump = h.page.pump();
        if !pump.loading && !pump.needs_paint {
            return;
        }
    }
}

/// A page with a document at `http://a.test/` with this body. Each origin has documents at `/frame`, `/two`, and
/// `/p0` to `/p9` with the tools, and answers a `POST` to `/up`. `/two` of `a.test` has the body `two`.
fn page(body: &str, two: &str) -> Harness {
    let mut h = empty();
    let doc = |body: &str| ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>"));
    h.net.respond("GET", &format!("{A}/"), doc(body));
    h.net.respond("GET", &format!("{A}/two"), doc(two));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), doc(""));
        for n in 0..10 {
            h.net.respond("GET", &format!("{origin}/p{n}"), doc(""));
        }
        h.net.respond("POST", &format!("{origin}/up"), ScriptedResponse::new(200, "text/plain", b"ok"));
    }
    h.page.navigate(&format!("{A}/"));
    run(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The URL of the current entry of the session history.
fn current(h: &Harness) -> String {
    let (urls, index) = h.page.history();
    urls[index].to_string()
}

// ---- Traversals and the changes of the entries ----

#[test]
fn a_push_while_a_forward_traversal_waits_does_not_give_its_state_to_another_document() {
    let mut h = page("", "");
    h.page.navigate(&format!("{A}/two"));
    run(&mut h);
    h.page.go_back();
    run(&mut h);
    assert_eq!(h.page.history(), (vec![&*format!("{A}/"), &*format!("{A}/two")], 0));
    // The traversal to `/two` waits for its response. The document of `/` pushes an entry in the meantime: the
    // push removes the entries after the current entry, and the entry of the traversal is one of them.
    h.net.hold("GET", &format!("{A}/two"));
    h.page.go_forward();
    h.page.pump();
    eval(&mut h, "history.pushState({ mine: 1 }, '', '/mine'); 0");
    h.page.pump();
    h.net.release("GET", &format!("{A}/two"));
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/two"));
    // The state of the push belongs to the document of `/`, not to the new document of `/two`.
    assert_eq!(eval(&mut h, "JSON.stringify(history.state)"), "null");
    assert_eq!(current(&h), format!("{A}/two"));
    assert_eq!(h.page.history().0, vec![format!("{A}/"), format!("{A}/mine"), format!("{A}/two")]);
}

#[test]
fn an_entry_that_a_waiting_traversal_targets_can_go_away() {
    let mut h = page("", "");
    h.page.set_history_limit(4 * MIB);
    assert_eq!(eval(&mut h, "for (let n = 0; n < 3; n++) history.pushState({ n, big }, '', '/p' + n); 0"), "0");
    run(&mut h);
    h.page.navigate(&format!("{B}/frame"));
    run(&mut h);
    // The traversal to `/p0` waits. The document of `b.test` needs room, and the state of `/p0` is the oldest.
    h.net.hold("GET", &format!("{A}/p0"));
    eval(&mut h, "history.go(-3); 0");
    h.page.pump();
    assert_eq!(eval(&mut h, "attempt(() => history.pushState({ big }, ''))"), "undefined");
    h.page.pump();
    h.net.release("GET", &format!("{A}/p0"));
    run(&mut h);
    // The traversal makes a new entry: its entry went away with its state.
    assert_eq!(h.page.url(), format!("{A}/p0"));
    assert_eq!(current(&h), format!("{A}/p0"));
    assert_eq!(eval(&mut h, "JSON.stringify(history.state)"), "null");
    assert!(h.page.history_memory() <= 4 * MIB);
    assert_eq!(h.page.history().0.iter().filter(|u| u.ends_with("/p0")).count(), 1);
}

#[test]
fn a_state_that_another_frame_discards_while_a_traversal_waits_keeps_the_current_entry() {
    // `/two` has a frame of `a.test` and a frame of `b.test`. The frame of `a.test` pushes into the session
    // history of the page when it gets a message. A message from a frame of another origin comes in `pump`
    // before the responses of the network.
    let frames = format!("<iframe src='{A}/frame'></iframe><iframe src='{B}/frame'></iframe>");
    let mut h = page("", &frames);
    h.page.set_history_limit(4 * MIB);
    eval(&mut h, "for (let n = 0; n < 3; n++) history.pushState({ n, big }, '', '/p' + n); 0");
    run(&mut h);
    h.page.navigate(&format!("{A}/two"));
    run(&mut h);
    eval_frame(&mut h, 0, "onmessage = () => { parent.history.pushState({ big }, ''); }; 0");
    h.net.hold("GET", &format!("{A}/p0"));
    eval(&mut h, "history.go(-3); 0");
    h.page.pump();
    eval_frame(&mut h, 1, "parent.frames[0].postMessage('go', '*'); 0");
    h.net.release("GET", &format!("{A}/p0"));
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/p0"));
    // The page shows the document of the current entry.
    assert_eq!(current(&h), format!("{A}/p0"));
    assert_eq!(eval(&mut h, "JSON.stringify(history.state)"), "null");
    h.page.go_back();
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/"));
}

#[test]
fn pushes_of_an_unload_listener_do_not_move_the_entry_of_the_traversal() {
    let unload = "<script>addEventListener('unload', () => { for (let i = 0; i < 60; i++) history.pushState(null, '', '/u' + i); });</script>";
    let mut h = page("", unload);
    eval(&mut h, "history.pushState({ first: 1 }, '', '/p1'); 0");
    run(&mut h);
    h.page.navigate(&format!("{A}/two"));
    run(&mut h);
    h.page.go_back();
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/p1"));
    assert_eq!(current(&h), format!("{A}/p1"));
    assert_eq!(eval(&mut h, "JSON.stringify(history.state)"), r#"{"first":1}"#);
}

#[test]
fn big_pushes_of_a_before_unload_listener_do_not_move_the_entry_of_the_traversal() {
    let listener = "<script>addEventListener('beforeunload', () => { attempt(() => history.pushState({ big }, '')); });</script>";
    let mut h = page("", listener);
    h.page.set_history_limit(4 * MIB);
    eval(&mut h, "for (let n = 0; n < 3; n++) history.pushState({ n, big }, '', '/p' + n); 0");
    run(&mut h);
    h.page.navigate(&format!("{A}/two"));
    run(&mut h);
    // The listener of `/two` needs room: the state of `/p0` goes away. The traversal goes to `/p2`.
    h.page.go_back();
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/p2"));
    assert_eq!(current(&h), format!("{A}/p2"));
    assert_eq!(eval(&mut h, "history.state.n"), "2");
    // The push of the listener came after the event: the entry of `/p0` went away, and the push made an entry.
    let two = format!("{A}/two");
    assert_eq!(h.page.history(), (vec![&*format!("{A}/"), &*format!("{A}/p1"), &*format!("{A}/p2"), &*two, &*two], 2));
}

#[test]
fn history_length_and_popstate_after_the_limit_of_50() {
    let mut h = page("", "");
    eval(&mut h, "globalThis.got = []; addEventListener('popstate', (e) => got.push(e.state && e.state.i)); for (let i = 0; i < 70; i++) history.pushState({ i }, '', '/h' + i); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "history.length"), "50");
    eval(&mut h, "history.go(-49); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "[got.join(), location.pathname].join()"), "20,/h20");
    // The first entry is the oldest entry that stays: a step back does nothing.
    eval(&mut h, "history.back(); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "location.pathname"), "/h20");
    eval(&mut h, "history.go(49); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "[got.join(), location.pathname].join()"), "20,69,/h69");
}

// ---- The budgets ----

#[test]
fn a_frame_that_removes_itself_after_a_push_gives_back_its_bytes() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"), "");
    eval_frame(&mut h, 0, "history.pushState({ big }, '', '/f'); frameElement.remove(); 0");
    run(&mut h);
    assert_eq!(h.page.history_memory(), 0);
}

#[test]
fn the_body_of_an_aborted_request_goes_back() {
    let mut h = page("", "");
    h.net.hold("POST", &format!("{A}/up"));
    eval(&mut h, "globalThis.ac = new AbortController(); globalThis.r = 'wait'; fetch('/up', { method: 'POST', body: big, signal: ac.signal }).catch((e) => { r = e.name; }); 0");
    assert!(h.page.message_memory() >= MIB);
    eval(&mut h, "ac.abort(); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "r"), "AbortError");
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_body_of_a_redirected_request_is_counted_once() {
    let mut h = page("", "");
    h.net.respond("POST", &format!("{A}/moved"), ScriptedResponse::redirect(307, "/up"));
    eval(&mut h, "globalThis.r = 'wait'; fetch('/moved', { method: 'POST', body: big }).then((x) => x.text()).then((t) => { r = t; }); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "r"), "ok");
    assert_eq!(h.page.message_memory(), 0);
    // The host got the body two times.
    let bodies: Vec<usize> = h.net.requests().iter().filter(|r| r.method == "POST").map(|r| r.body.len()).collect();
    assert_eq!(bodies, vec![MIB, MIB]);
}

#[test]
fn the_body_of_a_request_of_a_document_that_goes_away_goes_back() {
    let mut h = page("", "");
    h.net.hold("POST", &format!("{A}/up"));
    eval(&mut h, "fetch('/up', { method: 'POST', body: big }); const x = new XMLHttpRequest(); x.open('POST', '/up'); x.send(big); 0");
    assert!(h.page.message_memory() >= 2 * MIB);
    h.page.navigate(&format!("{B}/frame"));
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_body_of_a_request_of_a_removed_frame_goes_back() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"), "");
    h.net.hold("POST", &format!("{B}/up"));
    eval_frame(&mut h, 0, "fetch('/up', { method: 'POST', body: big }); 0");
    assert!(h.page.message_memory() >= MIB);
    eval(&mut h, "document.querySelector('iframe').remove(); 0");
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_body_of_a_request_of_a_worker_goes_back() {
    let mut h = page("", "");
    let worker = "onmessage = (e) => { fetch('/up', { method: 'POST', body: 'x'.repeat(1024 * 1024) }).then((r) => r.text()).then((t) => postMessage(t), (e) => postMessage(e.name)); };";
    h.net.respond("GET", &format!("{A}/w.js"), ScriptedResponse::new(200, "text/javascript", worker.as_bytes()));
    h.net.hold("POST", &format!("{A}/up"));
    eval(&mut h, "globalThis.got = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => got.push(e.data); w.postMessage(1); 0");
    run(&mut h);
    assert!(h.page.message_memory() >= MIB, "{}", h.page.message_memory());
    h.net.release("POST", &format!("{A}/up"));
    run(&mut h);
    assert_eq!(eval(&mut h, "got.join()"), "ok");
    assert_eq!(h.page.message_memory(), 0);
    // A worker that ends while its request waits.
    h.net.hold("POST", &format!("{A}/up"));
    eval(&mut h, "w.postMessage(2); 0");
    run(&mut h);
    assert!(h.page.message_memory() >= MIB);
    eval(&mut h, "w.terminate(); 0");
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn a_frame_does_not_discard_the_state_of_the_document_of_its_parent() {
    let mut h = page("", "");
    h.page.set_history_limit(4 * MIB);
    eval(&mut h, "for (let n = 0; n < 3; n++) history.pushState({ n, big }, '', '/p' + n); 0");
    run(&mut h);
    h.page.navigate(&format!("{A}/two"));
    run(&mut h);
    // The document of `/p2` that comes back has no script, and its frame pushes into its session history.
    h.net.respond("GET", &format!("{A}/p2"), ScriptedResponse::html(&format!("<!doctype html><iframe src='{A}/frame'></iframe>")));
    h.page.go_back();
    run(&mut h);
    assert_eq!(h.page.url(), format!("{A}/p2"));
    let out = eval_frame(&mut h, 0, "let out = []; for (let i = 0; i < 3; i++) out.push(attempt(() => parent.history.pushState({ i, big }, ''))); out.join()");
    run(&mut h);
    // The state of `/p2` belongs to the document of the page: it stays, and the third push has no room.
    assert_eq!(out, "undefined,undefined,throws DataCloneError");
    eval(&mut h, "history.go(-2); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "[location.pathname, history.state.n].join()"), "/p2,2");
}

#[test]
fn a_foreign_document_discards_only_states_that_make_room_in_its_part() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"), "");
    h.page.set_history_limit(8 * MIB);
    // The frame shows a document of `a.test` with two states, then two documents of `b.test`.
    eval_frame(&mut h, 0, "for (let n = 0; n < 2; n++) history.pushState({ n, big }, '', '/a' + n); location.href = 'http://b.test/p0'; 0");
    run(&mut h);
    eval_frame(&mut h, 0, "for (let n = 0; n < 2; n++) history.pushState({ n, big }, '', '/b' + n); location.href = 'http://b.test/p1'; 0");
    run(&mut h);
    let before = h.page.history_memory();
    // The part of the foreign documents is 4 MiB. The second push needs room in that part, not in the budget.
    let out = eval_frame(&mut h, 0, "let out = []; for (let n = 0; n < 2; n++) out.push(attempt(() => history.pushState({ n, big }, '', '/c' + n))); out.join()");
    assert_eq!(out, "undefined,undefined");
    run(&mut h);
    // The states of `a.test` do not make room in the part of the foreign documents: they stay.
    let after = h.page.history_memory();
    assert!(after > before + MIB / 2, "{before} {after}");
    assert_eq!(eval_frame(&mut h, 0, "history.length"), "8");
}

/// The bytes of the URLs of the session history of the page.
fn url_bytes(h: &Harness) -> usize {
    h.page.history().0.iter().map(|u| u.len()).sum()
}

#[test]
fn the_urls_of_the_session_history_have_a_limit() {
    let mut h = page("", "");
    // Entries with a URL of almost 2 MiB. Before the limit, Rust kept 50 of them: 100 MiB for one frame. The test
    // makes 4: 8 MiB.
    let code = "const long = 'x'.repeat(2 * 1024 * 1024 - 100); for (let i = 0; i < 4; i++) history.pushState(null, '', '/?' + i + long); history.length";
    eval(&mut h, code);
    run(&mut h);
    assert!(url_bytes(&h) <= 5 * MIB, "{}", url_bytes(&h));
    assert_eq!(eval(&mut h, "location.search.slice(0, 3)"), "?3x");
    // A replaceState with a long URL after each short push.
    let code = "const long2 = 'y'.repeat(2 * 1024 * 1024 - 100); for (let i = 0; i < 4; i++) { history.pushState(null, '', '/s' + i); history.replaceState(null, '', '/?' + i + long2); } 0";
    eval(&mut h, code);
    run(&mut h);
    assert!(url_bytes(&h) <= 5 * MIB, "{}", url_bytes(&h));
    // A loop of fragment navigations.
    eval(&mut h, "const long3 = 'z'.repeat(2 * 1024 * 1024 - 100); globalThis.n = 0; history.pushState(null, '', '/h'); 0");
    for _ in 0..4 {
        eval(&mut h, "location.hash = (n++) + long3; 0");
        run(&mut h);
    }
    assert!(url_bytes(&h) <= 5 * MIB, "{}", url_bytes(&h));
    // Short URLs keep 50 entries.
    eval(&mut h, "for (let i = 0; i < 60; i++) history.pushState(null, '', '/t' + i); 0");
    run(&mut h);
    assert_eq!(h.page.history().0.len(), 50);
}

// ============ The joint session history and the navigation to a fragment in the call ============

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn js_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn settle_all(h: &mut Harness) {
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// A frame writes its events into `log`.
const CHILD: &str = "<!doctype html><script>
var log = [];
const here = () => location.pathname.slice(1) + location.search + location.hash;
addEventListener('popstate', (e) => log.push(here() + ' popstate ' + JSON.stringify(e.state)));
addEventListener('hashchange', () => log.push(here() + ' hashchange'));
</script><p id=x>x</p>";

fn site(top: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(top));
    for url in [format!("{A}/child"), format!("{A}/child?2"), format!("{A}/mid"), format!("{B}/child"), format!("{B}/child?2")] {
        h.net.respond("GET", &url, ScriptedResponse::html(CHILD));
    }
    h.page.navigate(&format!("{A}/"));
    settle_all(&mut h);
    h
}

/// The first `about:blank` document of a frame has no entry. Its navigations to a fragment and `history.pushState` replace
/// the entry (HTML Standard, "URL and history update steps": the initial `about:blank` document), and they are done in
/// the call. Before, `location.hash` loaded a new document after the task: the script lost its document.
#[test]
fn the_first_document_of_a_frame_navigates_to_a_fragment_in_the_call() {
    let mut h = site("<!doctype html><iframe></iframe>");
    let code = "window.mark = 1; window.seen = []; window.before = history.length;
        addEventListener('popstate', () => seen.push('popstate')); addEventListener('hashchange', () => seen.push('hashchange'));
        history.pushState(1, '', 'about:blank#p'); const a = [location.hash, history.length - before, history.state];
        location.hash = 'q'; const b = [location.hash, history.length - before];
        location.href = 'about:blank#r';
        return [a, b, location.hash, history.length - before, seen]";
    assert_eq!(js_frame(&mut h, 0, code), r##"[["#p",0,1],["#q",0],"#r",0,["popstate","popstate"]]"##);
    settle_all(&mut h);
    assert_eq!(js_frame(&mut h, 0, "return [location.href, window.mark, history.length - before, seen]"), r##"["about:blank#r",1,0,["popstate","popstate","hashchange","hashchange"]]"##);
}

/// The `hashchange` event of a navigation to a fragment is a task of its own, and each task runs the actions of its
/// document after it. A `popstate` listener that goes back and navigates to a fragment makes two traversals for each
/// traversal. Without a limit for one call of `pump`, the work of each call grew 30 times (5 s in the second call).
#[test]
fn attack_a_listener_that_goes_back_does_not_stop_the_host() {
    for (top, index) in [
        ("<!doctype html><script>addEventListener('popstate', () => frames[0].location.hash = 'q' + Math.random());</script><iframe src=child></iframe>".to_string(), Some(0)),
        ("<!doctype html><script>var log = [];</script><p id=x>x</p>".to_string(), None),
    ] {
        let mut h = site(&top);
        let code = "addEventListener('popstate', () => { log.push(1); history.back(); location.hash = 'again'; }); location.hash = 'x'; return 0";
        match index {
            Some(i) => js_frame(&mut h, i, code),
            None => js(&mut h, code),
        };
        let start = Instant::now();
        for _ in 0..8 {
            let one = Instant::now();
            h.page.pump();
            h.clock.advance(20.0);
            assert!(one.elapsed() < Duration::from_secs(2), "one call of pump took {:?}", one.elapsed());
        }
        let events = match index {
            Some(i) => js_frame(&mut h, i, "return log.length"),
            None => js(&mut h, "return log.length"),
        };
        let events: usize = events.parse().unwrap();
        assert!(events < 40_000, "{events} events in {:?}", start.elapsed());
    }
}
