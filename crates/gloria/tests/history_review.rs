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
        let pumps = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 4 } else { 8 };
        for _ in 0..pumps {
            let one = Instant::now();
            h.page.pump();
            h.clock.advance(20.0);
            // Each safepoint collects with `GLORIA_GC_STRESS`: the count of the events below is the check then.
            assert!(std::env::var_os("GLORIA_GC_STRESS").is_some() || one.elapsed() < Duration::from_secs(2), "one call of pump took {:?}", one.elapsed());
        }
        let events = match index {
            Some(i) => js_frame(&mut h, i, "return log.length"),
            None => js(&mut h, "return log.length"),
        };
        let events: usize = events.parse().unwrap();
        assert!(events < 40_000, "{events} events in {:?}", start.elapsed());
    }
}

/// One traversal changes the top document and a frame. A `popstate` listener of the top document removes the frame, or a
/// listener of the frame removes the frame, its parent's content, or navigates: the traversal goes on without a panic,
/// also with collections, and the documents agree on `history.length`.
#[test]
fn attack_a_listener_removes_a_frame_of_the_traversal() {
    for (who, code) in [
        ("top", "document.querySelector('iframe').remove()"),
        ("top", "document.body.textContent = ''"),
        ("top", "document.open(); document.write('<p>new</p>'); document.close()"),
        ("frame", "frameElement.remove()"),
        ("frame", "parent.document.body.innerHTML = '<iframe src=child></iframe>'"),
        ("frame", "parent.location.hash = 'p'; history.forward(); parent.history.back()"),
        ("frame", "parent.history.pushState(null, '', '?p'); location.hash = 'f'"),
    ] {
        let mut h = site("<!doctype html><script>var log = [];</script><iframe src=child></iframe>");
        js(&mut h, "history.pushState(1, '', '?t'); return 0");
        js_frame(&mut h, 0, "history.pushState(2, '', '?f'); return 0");
        settle_all(&mut h);
        let listen = format!("addEventListener('popstate', () => {{ {code} }}); return 0");
        if who == "top" {
            js(&mut h, &listen);
        } else {
            js_frame(&mut h, 0, &listen);
        }
        js(&mut h, "history.go(-2); return 0");
        for _ in 0..4 {
            h.page.gc();
            settle_all(&mut h);
        }
        let top = js(&mut h, "return history.length");
        for i in 0..4 {
            match h.page.eval_in_frame(i, "history.length") {
                Ok(n) => assert_eq!(n, top, "{code}"),
                Err(_) => break,
            }
        }
        h.page.go_back();
        h.page.go_forward();
        settle_all(&mut h);
    }
}

/// A frame with `allow-top-navigation-by-user-activation` traverses the top document only after an action of the user in
/// it, as it navigates the top frame only then.
#[test]
fn attack_a_sandboxed_frame_needs_an_action_of_the_user_to_traverse_the_top_document() {
    let mut h = site("<!doctype html><iframe id=sb sandbox='allow-scripts allow-top-navigation-by-user-activation' src=child></iframe>");
    js(&mut h, "history.pushState(1, '', '?t'); return 0");
    settle_all(&mut h);
    js_frame(&mut h, 0, "history.back(); return 0");
    settle_all(&mut h);
    assert_eq!(js(&mut h, "return location.search"), r#""?t""#);
    h.click_id("sb");
    js_frame(&mut h, 0, "history.back(); return 0");
    settle_all(&mut h);
    assert_eq!(js(&mut h, "return location.search"), r#""""#);
}

/// A script changes the built-in objects and the interfaces that a navigation to a fragment could use. The bindings do
/// the navigation with their own copies: the URL, the entry, `:target`, and the events are the ones of the link.
#[test]
fn attack_changed_functions_do_not_change_a_navigation_to_a_fragment() {
    let mut h = site("<!doctype html><script>var log = [];</script><p id=a>a</p><p id=b>b</p><p id=evil>e</p><a id=link href='#b'>l</a>");
    let code = "addEventListener('popstate', (e) => log.push('popstate ' + location.hash));
        String.prototype.split = function () { return ['http://evil.test/']; };
        String.prototype.indexOf = function () { return -1; };
        String.prototype.slice = function () { return 'evil'; };
        String.prototype.includes = function () { return false; };
        Array.prototype.push = function () { return 0; };
        globalThis.URL = function () { return { href: 'http://evil.test/#evil', hash: '#evil' }; };
        EventTarget.prototype.dispatchEvent = function () { throw new Error('evil'); };
        Object.defineProperty(HTMLAnchorElement.prototype, 'href', { get() { return 'http://a.test/#evil'; } });
        Object.defineProperty(HTMLAnchorElement.prototype, 'hash', { get() { return '#evil'; } });
        Object.defineProperty(Location.prototype, 'href', { get() { return 'http://a.test/#evil'; }, set() {} });
        History.prototype.pushState = function () { throw new Error('evil'); };
        Object.defineProperty(Object.prototype, 'url', { get() { return 'http://a.test/#evil'; }, set() {}, configurable: true });
        Object.defineProperty(Object.prototype, 'replace', { get() { return true; }, set() {}, configurable: true });
        location.hash = 'a';
        const one = [document.querySelector(':target').id, history.length];
        document.getElementById('link').click();
        const two = [document.querySelector(':target').id, history.length];
        location.assign('#a');
        navigation.navigate('#b');
        return [one, two, document.querySelector(':target').id, history.length, log.length, document.URL]";
    assert_eq!(js(&mut h, code), r##"[["a",2],["b",3],"b",5,0,"http://a.test/#b"]"##);
}

/// A document of `b.test` for the random test: it writes the URLs and the states of its events into `log`.
const RANDOM_DOC: &str = "<!doctype html><script>
var log = [];
const tag = location.origin.includes('b.test') ? 'SB' : 'SA';
var n = 0;
addEventListener('popstate', (e) => log.push('popstate ' + location.href + ' ' + JSON.stringify(e.state)));
addEventListener('hashchange', (e) => log.push('hashchange ' + e.oldURL + ' ' + e.newURL));
addEventListener('pageshow', () => log.push('pageshow ' + location.href));
if (window.navigation) navigation.addEventListener('navigate', (e) => log.push('navigate ' + e.destination.url + ' ' + e.destination.key));
</script><p id=t1>a</p><p id=t2>b</p><a id=link href='#t1'>l</a>";

/// What a document can read of the session history: its URL, its entries, its state, its referrer, and the events.
const READ: &str = "JSON.stringify([location.href, history.length, history.state, document.referrer, navigation.entries().map((e) => [e.url, e.key, e.id, JSON.stringify(e.getState() ?? null)]), navigation.currentEntry && navigation.currentEntry.url, log.splice(0)])";

/// A random mix of navigations, navigations to a fragment, `pushState`, traversals, and frames of two origins, with a
/// fixed seed and a time limit. After each step: no document reads a URL or a state of the other origin (`SA` and `SB`
/// mark them), each document has the same `history.length`, and nothing panics.
#[test]
fn attack_random_navigations_of_two_origins() {
    let mut h = empty();
    let doc = |body: &str| ScriptedResponse::html(&format!("{RANDOM_DOC}{body}"));
    let top = "<iframe src=/c></iframe><iframe src=http://b.test/c></iframe>";
    let nest = "<iframe src=http://a.test/c></iframe>";
    // A traversal loads the URL of an entry that `pushState` made again.
    for (origin, tag) in [(A, "SA"), (B, "SB")] {
        for (path, body) in [("/", top), ("/c", ""), ("/nest", nest), ("/away", "")] {
            let queries = (0..200).flat_map(|n| [format!("?{tag}{n}"), format!("?{tag}r{n}")]).chain([String::new(), "?2".to_string()]);
            for query in queries {
                h.net.respond("GET", &format!("{origin}{path}{query}"), doc(body));
            }
        }
    }
    h.page.navigate(&format!("{A}/"));
    settle_all(&mut h);
    let mut seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0x5eed_1234_abcd_0001);
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let start = Instant::now();
    let mut steps = 0;
    let (mut checks, mut docs_seen, mut own_tags) = (0, 0, 0);
    while steps < 600 && start.elapsed() < Duration::from_secs(20) {
        steps += 1;
        let docs = 1 + (0..8).take_while(|i| h.page.eval_in_frame(*i, "0").is_ok()).count();
        let target = next(docs as u64) as usize;
        let code = match next(14) {
            0 | 1 => "history.pushState({ s: tag + n }, '', '?' + tag + (n++)); 0".to_string(),
            2 | 3 => "location.hash = tag + (n++); 0".to_string(),
            4 => "history.back(); 0".to_string(),
            5 => "history.forward(); 0".to_string(),
            6 => format!("history.go({}); 0", next(7) as i64 - 3),
            7 => "{ const e = navigation.entries(); if (e.length) navigation.traverseTo(e[n++ % e.length].key); } 0".to_string(),
            8 => "document.getElementById('link').click(); 0".to_string(),
            9 => ["location.href = '/c?2'", "location.href = 'http://b.test/c'", "location.href = '/nest'", "location.replace('/c')"][next(4) as usize].to_string() + "; 0",
            10 => "{ const f = document.createElement('iframe'); f.src = (n++ % 2 ? 'http://b.test' : 'http://a.test') + '/c'; document.body.append(f); } 0".to_string(),
            11 => "{ const f = document.querySelectorAll('iframe'); if (f.length) f[n++ % f.length].remove(); } 0".to_string(),
            12 => "history.replaceState({ r: tag + n }, '', '?' + tag + 'r' + (n++)); 0".to_string(),
            _ => {
                match next(4) {
                    0 => h.page.go_back(),
                    1 => h.page.go_forward(),
                    2 => js(&mut h, "location.href = '/away'; return 0").truncate(0),
                    _ => js(&mut h, "history.go(-1); return 0").truncate(0),
                }
                String::new()
            }
        };
        if !code.is_empty() {
            let _ = if target == 0 { h.page.eval(&code) } else { h.page.eval_in_frame(target - 1, &code) };
        }
        if next(3) == 0 {
            h.page.gc();
        }
        h.clock.advance(20.0);
        h.page.pump();
        if next(2) == 0 {
            continue;
        }
        settle_all(&mut h);
        // The checks.
        let mut lengths = Vec::new();
        let mut texts = vec![h.page.eval(READ).unwrap_or_default()];
        for i in 0..8 {
            match h.page.eval_in_frame(i, READ) {
                Ok(text) => texts.push(text),
                Err(_) => break,
            }
        }
        for text in &texts {
            if text.is_empty() {
                continue;
            }
            let own_b = text.starts_with("[\"http://b.test");
            let foreign = if own_b { "SA" } else { "SB" };
            // A document of `b.test` reads the URL of `a.test` only as an origin in `document.referrer`.
            assert!(!text.contains(foreign), "step {steps}: {text}");
            docs_seen += 1;
            own_tags += text.matches(if own_b { "SB" } else { "SA" }).count();
            let length: Vec<&str> = text.splitn(3, ',').collect();
            lengths.push(length.get(1).map(|s| s.to_string()).unwrap_or_default());
        }
        assert!(lengths.windows(2).all(|w| w[0] == w[1]), "step {steps}: {lengths:?} {texts:#?}");
        checks += 1;
        let (urls, _) = h.page.history();
        assert!(urls.iter().all(|u| !u.contains("SB") || u.starts_with("http://b.test")), "step {steps}: {urls:?}");
    }
    // The test is useful only if it checks many states with entries of both origins. With the seeds 1 to 24, a release
    // build does 600 steps with 272 to 339 checks and more than 3400 marks. A slow build stops at the time limit, and
    // with `GLORIA_GC_STRESS` each safepoint collects.
    let least = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 5 } else { 100 };
    assert!(steps > least && checks * 3 > steps && own_tags > checks && docs_seen > checks, "{steps} {checks} {own_tags} {docs_seen}");
}


