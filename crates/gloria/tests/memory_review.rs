//! Attack tests for two kinds of memory that a script controls and that Rust holds: the states of the session
//! history (`history.pushState`, `history.replaceState`) and the bodies of requests (`fetch`, `XMLHttpRequest`,
//! `navigator.sendBeacon`).
//!
//! The two are in the budget of the messages of the page (`Page::set_message_limit`, `Page::message_memory`).
//! The session history of a frame keeps at most 50 entries (`navigate::MAX_HISTORY_ENTRIES`), and one state has
//! at most 16 MiB (`navigate::MAX_STATE_BYTES`).
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::budget::DEFAULT_MESSAGE_BYTES;
use gloria::host::ScriptedResponse;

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

/// A page at `http://a.test/` with this body. Each origin has a document at `/frame` and at `/other`, and
/// answers a `POST` to `/up`.
fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}</body>")));
        h.net.respond("GET", &format!("{origin}/other"), ScriptedResponse::html("<!doctype html><body>other</body>"));
        h.net.respond("POST", &format!("{origin}/up"), ScriptedResponse::new(200, "text/plain", b"ok"));
    }
    h.page.navigate(&format!("{A}/"));
    run(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, code: &str) -> String {
    h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

// ---- The session history ----

#[test]
fn a_loop_of_push_state_keeps_50_entries_and_stays_in_the_budget() {
    let mut h = page("");
    // 10 000 calls with a state of 1 MiB (1000 in a debug build). Before the limits, Rust kept each state: 10 GiB.
    let rounds = if cfg!(debug_assertions) { 1 } else { 10 };
    for round in 0..rounds {
        let code = format!("(() => {{ let r; for (let i = 0; i < 1000; i++) {{ const n = {round} * 1000 + i; r = attempt(() => history.pushState({{ n, big }}, '', '/p' + n)); if (r !== 'undefined') break; }} return r; }})()");
        assert_eq!(eval(&mut h, &code), "undefined", "round {round}");
        run(&mut h);
        let held = h.page.message_memory();
        assert!(held <= 51 * MIB, "round {round}: {held}");
    }
    let (peak, _) = h.page.memory_peaks();
    assert!(peak <= DEFAULT_MESSAGE_BYTES, "{peak}");
    let (urls, index) = h.page.history();
    assert_eq!(urls.len(), 50);
    assert_eq!(index, 49);
    let last = rounds * 1000 - 1;
    assert_eq!(urls[0], format!("{A}/p{}", last - 49));
    assert_eq!(urls[49], format!("{A}/p{last}"));
    assert_eq!(eval(&mut h, "[history.length, history.state.n, history.state.big.length, location.pathname].join()"), format!("50,{last},1048576,/p{last}"));
    // The page works: a traversal gives the state of the entry back.
    eval(&mut h, "addEventListener('popstate', (e) => { globalThis.got = e.state.n; }); history.go(-49); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "[got, location.pathname].join()"), format!("{},/p{}", last - 49, last - 49));
}

#[test]
fn a_loop_of_replace_state_holds_one_state() {
    let mut h = page("");
    let calls = if cfg!(debug_assertions) { 300 } else { 3000 };
    let code = format!("let r; for (let i = 0; i < {calls}; i++) {{ r = attempt(() => history.replaceState({{ i, big }}, '', '/r' + i)); if (r !== 'undefined') break; }} r");
    assert_eq!(eval(&mut h, &code), "undefined");
    let held = h.page.message_memory();
    assert!(held < 3 * MIB, "{held}");
    run(&mut h);
    assert!(h.page.message_memory() < 2 * MIB);
    assert_eq!(h.page.history().0, vec![format!("{A}/r{}", calls - 1)]);
    assert_eq!(eval(&mut h, "[history.length, history.state.i].join()"), format!("1,{}", calls - 1));
}

#[test]
fn a_state_above_16_mib_throws_a_data_clone_error() {
    let mut h = page("");
    // The size check comes before the check of the URL: the HTML Standard serializes the state first.
    let out = eval(&mut h, "[attempt(() => history.pushState('x'.repeat(16 * 1024 * 1024), '', '/a')), attempt(() => history.pushState('x'.repeat(16 * 1024 * 1024), '', 'http://b.test/')), attempt(() => history.pushState(null, '', 'http://b.test/')), location.pathname].join()");
    assert_eq!(out, "throws DataCloneError,throws DataCloneError,throws SecurityError,/");
    assert_eq!(h.page.message_memory(), 0);
    // A state below the limit goes.
    assert_eq!(eval(&mut h, "attempt(() => history.pushState('x'.repeat(15 * 1024 * 1024), '', '/b'))"), "undefined");
    run(&mut h);
    assert_eq!(eval(&mut h, "[history.length, history.state.length, location.pathname].join()"), "2,15728640,/b");
}

#[test]
fn the_states_stop_at_the_limit_of_the_page() {
    let mut h = page("");
    h.page.set_message_limit(8 * MIB);
    let code = "let out = []; for (let i = 0; i < 20; i++) out.push(attempt(() => history.pushState(big, '', '/s' + i))); out.filter((r) => r === 'undefined').length + ' ' + out.pop()";
    assert_eq!(eval(&mut h, code), "7 throws DataCloneError");
    assert!(h.page.message_memory() <= 8 * MIB);
    run(&mut h);
    // The history has the entries whose state had room.
    assert_eq!(h.page.history().0.len(), 8);
    // A state without data needs no memory.
    assert_eq!(eval(&mut h, "attempt(() => history.pushState(null, '', '/t'))"), "undefined");
    // The bytes of the entries after the current entry go back when a push removes them.
    eval(&mut h, "history.go(-5); 0");
    run(&mut h);
    eval(&mut h, "history.pushState(null, '', '/u'); 0");
    run(&mut h);
    let held = h.page.message_memory();
    assert!((3 * MIB..4 * MIB).contains(&held), "{held}");
}

#[test]
fn a_foreign_frame_gets_one_half_and_its_states_go_with_it() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.set_message_limit(8 * MIB);
    let code = "let out = []; for (let i = 0; i < 10; i++) out.push(attempt(() => history.pushState(big, '', '/f' + i))); out.filter((r) => r === 'undefined').length";
    assert_eq!(eval_frame(&mut h, code), "3");
    run(&mut h);
    let foreign = h.page.message_memory();
    assert!((3 * MIB..4 * MIB).contains(&foreign), "{foreign}");
    // The page has its room.
    assert_eq!(eval(&mut h, "attempt(() => history.pushState(big, '', '/a1'))"), "undefined");
    run(&mut h);
    // The frame goes away with its session history.
    eval(&mut h, "document.querySelector('iframe').remove(); 0");
    run(&mut h);
    let held = h.page.message_memory();
    assert!((MIB..2 * MIB).contains(&held), "{held}");
}

#[test]
fn a_frame_keeps_50_entries() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"));
    let code = "for (let i = 0; i < 300; i++) history.pushState({ i }, '', '/g' + i); history.length";
    assert_eq!(eval_frame(&mut h, code), "50");
    run(&mut h);
    assert_eq!(eval_frame(&mut h, "[history.length, history.state.i].join()"), "50,299");
    // The history of the page did not change.
    assert_eq!(h.page.history().0.len(), 1);
}

// ---- The bodies of requests ----

#[test]
fn one_blob_as_the_body_of_2000_fetches_stays_in_the_budget() {
    let mut h = page("");
    h.net.take_requests();
    let code = "globalThis.ok = 0; globalThis.failed = []; const blob = new Blob([big]);
        for (let i = 0; i < 2000; i++) fetch('/up', { method: 'POST', body: blob }).then(() => { ok++; }, (e) => { failed.push(e.name); });
        0";
    eval(&mut h, code);
    let held = h.page.message_memory();
    assert!(held <= DEFAULT_MESSAGE_BYTES, "{held}");
    let sent = h.net.take_requests().len();
    // The budget has room for 128 bodies of 1 MiB; the other calls do not go to the host.
    assert_eq!(sent, DEFAULT_MESSAGE_BYTES / MIB);
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    let out = eval(&mut h, "[ok, failed.length, new Set(failed).size, failed[0]].join()");
    assert_eq!(out, format!("{sent},{},1,TypeError", 2000 - sent));
    // The page works: the bytes went back.
    eval(&mut h, "fetch('/up', { method: 'POST', body: new Blob([big]) }).then(() => { globalThis.after = 'sent'; }); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "after"), "sent");
}

#[test]
fn xhr_and_send_beacon_without_room_fail_as_a_network_error() {
    let mut h = page("");
    h.page.set_message_limit(MIB + 10);
    let code = "globalThis.log = []; const x1 = new XMLHttpRequest(); x1.open('POST', '/up'); x1.onload = () => log.push('load 1');
        x1.send(big);
        const x2 = new XMLHttpRequest(); x2.open('POST', '/up'); x2.onerror = () => log.push('error 2'); x2.onload = () => log.push('load 2');
        x2.send(big);
        log.push('beacon ' + navigator.sendBeacon('/up', 'x'.repeat(100)));
        const x3 = new XMLHttpRequest(); x3.open('POST', '/up', false);
        log.push('sync ' + attempt(() => x3.send(big)));
        0";
    eval(&mut h, code);
    run(&mut h);
    assert_eq!(eval(&mut h, "log.join()"), "error 2,beacon false,sync throws NetworkError,load 1");
    assert_eq!(h.page.message_memory(), 0);
    // A beacon has room now.
    assert_eq!(eval(&mut h, "String(navigator.sendBeacon('/up', 'x'.repeat(100)))"), "true");
}

#[test]
fn the_body_of_a_foreign_frame_gets_one_half() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.set_message_limit(8 * MIB);
    let code = "globalThis.failed = 0; const blob = new Blob([big]); for (let i = 0; i < 10; i++) fetch('/up', { method: 'POST', body: blob }).catch(() => { failed++; }); 0";
    eval_frame(&mut h, code);
    let held = h.page.message_memory();
    assert!(held <= 4 * MIB, "{held}");
    run(&mut h);
    assert_eq!(eval_frame(&mut h, "String(failed)"), "6");
    assert_eq!(h.page.message_memory(), 0);
}
