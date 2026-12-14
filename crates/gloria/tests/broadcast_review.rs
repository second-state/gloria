//! `BroadcastChannel`: the attack tests of an independent review. Each test is one way to get a message of
//! another origin, to send a message to another origin, or to use more time or memory than the budgets give.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use std::time::{Duration, Instant};
use workers::{run, script};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// A script for each document: `listen(name, tag)` opens a channel and records each message in `got`.
const TOOLS: &str = "<script>var got = [];
function listen(name, tag) {
  const c = new BroadcastChannel(name);
  c.onmessage = (e) => got.push([tag, e.data, e.origin]);
  return c;
}
function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }
</script>";

fn doc(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>"))
}

fn tick(h: &mut Harness) {
    for _ in 0..3 {
        h.clock.advance(20.0);
        run(h);
    }
}

/// A page at `http://a.test/` with `body`, and the files of a test.
fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), doc(body));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    tick(&mut h);
    h
}

/// Runs a script of the page, then the page. The result is the JSON text of the value.
fn top(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// The same for the document of the frame `index`.
fn frame(h: &mut Harness, index: usize, code: &str) -> String {
    let out = h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// The script of a worker: it opens the channel `n`, records each message in `got`, and evaluates the text of each
/// message of its owner.
const WORKER: &str = "var got = []; const c = new BroadcastChannel('n'); c.onmessage = (e) => got.push([e.data, e.origin]);
onmessage = (e) => { postMessage((0, eval)(e.data)); };";

/// A page with a frame of its origin (index 0) and a frame of the other origin (index 1). Each document and its
/// worker `w` open the channel `n` and record the messages in `got`.
fn origins() -> Harness {
    let open = "<script>listen('n', location.host); var answer; var w = new Worker('/w.js'); w.onmessage = (e) => { answer = e.data; };</script>";
    let mut h = page(
        &format!("{open}<iframe src='/same'></iframe><iframe src='{B}/other'></iframe>"),
        &[(&format!("{A}/same"), doc(open)), (&format!("{B}/other"), doc(open)), (&format!("{A}/w.js"), script(WORKER)), (&format!("{B}/w.js"), script(WORKER))],
    );
    tick(&mut h);
    h
}

/// Runs code in the worker of the document of the frame `index` (`None`: the page). The result is JSON text.
fn ask(h: &mut Harness, index: Option<usize>, code: &str) -> String {
    let send = format!("answer = undefined; w.postMessage({}); 0", workers::quote(&format!("JSON.stringify({code})")));
    match index {
        None => h.page.eval(&send).unwrap(),
        Some(i) => h.page.eval_in_frame(i, &send).unwrap(),
    };
    tick(h);
    match index {
        None => h.page.eval("answer").unwrap(),
        Some(i) => h.page.eval_in_frame(i, "answer").unwrap(),
    }
}

/// The messages of each document and of each worker: the page, the frame of a, the frame of b.
fn heard(h: &mut Harness) -> Vec<String> {
    let mut out = Vec::new();
    for index in [None, Some(0), Some(1)] {
        out.push(match index {
            None => top(h, "return got.map((g) => [g[1], g[2]])"),
            Some(i) => frame(h, i, "return got.map((g) => [g[1], g[2]])"),
        });
        out.push(ask(h, index, "got"));
    }
    out
}

#[test]
fn each_order_of_the_senders_keeps_each_message_in_its_origin() {
    // The six global scopes send in each rotation of one order. A message of a goes to the four global scopes of a,
    // and a message of b to the two of b (the places of `heard`: the page, its worker, the frame of a, its worker,
    // the frame of b, its worker). The test looks for a state of an earlier sender that sends a later
    // message to the wrong place.
    let senders: [(Option<usize>, bool); 6] = [(None, false), (None, true), (Some(0), false), (Some(0), true), (Some(1), false), (Some(1), true)];
    for rotation in 0..6 {
        let mut h = origins();
        for k in 0..6 {
            let (index, worker) = senders[(rotation + k) % 6];
            let text = format!("m{k}");
            match (index, worker) {
                (_, true) => drop(ask(&mut h, index, &format!("(c.postMessage('{text}'), 0)"))),
                (None, false) => drop(top(&mut h, &format!("new BroadcastChannel('n').postMessage('{text}'); return 0"))),
                (Some(i), false) => drop(frame(&mut h, i, &format!("new BroadcastChannel('n').postMessage('{text}'); return 0"))),
            }
        }
        for (place, list) in heard(&mut h).iter().enumerate() {
            let (origin, other) = if place < 4 { (A, B) } else { (B, A) };
            assert!(!list.contains(other), "rotation {rotation}, place {place}: {list}");
            // A document sends with a new channel, so it hears each message of its origin. A worker sends with its
            // channel, so it does not hear its own message.
            let count = list.matches(origin).count();
            let expected = [4, 3, 4, 3, 2, 1][place];
            assert_eq!(count, expected, "rotation {rotation}, place {place}: {list}");
        }
    }
}

#[test]
fn a_frame_that_goes_to_another_origin_gets_no_message_that_waits() {
    let mut h = origins();
    // The page sends, and in the same task the frame of a goes to b. The new document of b opens `n` at once.
    top(&mut h, &format!("new BroadcastChannel('n').postMessage('secret of a'); document.querySelector('iframe').src = '{B}/other'; return 0"));
    assert_eq!(frame(&mut h, 0, "return [location.host, got.length]"), r#"["b.test",0]"#);
    // The new document of b gets no message of a, and the page gets no message of b.
    frame(&mut h, 0, "new BroadcastChannel('n').postMessage('from b'); return 0");
    top(&mut h, "new BroadcastChannel('n').postMessage('second secret of a'); return 0");
    for i in 0..2 {
        assert_eq!(frame(&mut h, i, "return got.map((g) => [g[1], g[2]])"), r#"[["from b","http://b.test"]]"#);
    }
    assert!(!top(&mut h, "return got.map((g) => [g[1], g[2]])").contains(B));
}

#[test]
fn a_channel_of_a_document_that_went_away_sends_and_gets_nothing() {
    let mut h = origins();
    // The page keeps the constructor and a channel of the old document of the frame of a. The frame goes to b.
    top(&mut h, "globalThis.Old = frames[0].BroadcastChannel; globalThis.old = new frames[0].BroadcastChannel('n'); globalThis.oldGot = []; old.onmessage = (e) => oldGot.push(e.data); return 0");
    top(&mut h, &format!("document.querySelector('iframe').src = '{B}/other'; return 0"));
    assert_eq!(frame(&mut h, 0, "return location.host"), r#""b.test""#);
    assert_eq!(
        top(&mut h, "got.length = 0; const n = new Old('n'); n.postMessage('from a dead document'); old.postMessage('from a dead channel'); return [n.name, attempt(() => old.close())]"),
        r#"["n","undefined"]"#
    );
    frame(&mut h, 1, "new BroadcastChannel('n').postMessage('from b'); return 0");
    assert_eq!(top(&mut h, "return [got.length, oldGot.length]"), "[0,0]");
    for i in 0..2 {
        assert_eq!(frame(&mut h, i, "return got.map((g) => g[1])"), r#"["from b"]"#);
    }
}

#[test]
fn a_worker_of_a_document_that_goes_to_another_origin_sends_nothing_to_it() {
    let mut h = origins();
    // The worker of the frame of b sends, and in the same task the frame goes to a.
    frame(&mut h, 1, &format!("w.postMessage(\"c.postMessage('from the worker of b'), 0\"); location.href = '{A}/same'; return 0"));
    assert_eq!(frame(&mut h, 1, "return [location.host, got.length]"), r#"["a.test",0]"#);
    assert!(!top(&mut h, "return got.map((g) => [g[1], g[2]])").contains(B));
    assert_eq!(frame(&mut h, 0, "return got.length"), "0");
}

#[test]
fn a_listener_that_closes_or_opens_channels() {
    let mut h = page("<iframe src='/same'></iframe>", &[(&format!("{A}/same"), doc(""))]);
    // `a` closes `b` and opens `c` in the task of the first message. `b` gets nothing, and `c` gets only the
    // later messages. `d` closes itself at its first message.
    top(
        &mut h,
        "const a = listen('d', 'a'); globalThis.b = listen('d', 'b'); const d = listen('d', 'd');
         a.addEventListener('message', (e) => { if (e.data === 1) { b.close(); listen('d', 'c'); } });
         d.addEventListener('message', () => d.close());
         const s = new BroadcastChannel('d'); s.postMessage(1); s.postMessage(2); return 0",
    );
    top(&mut h, "new BroadcastChannel('d').postMessage(3); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[0] + g[1])"), r#"["a1","d1","a2","a3","c3"]"#);
    // A listener of the page removes the frame while messages wait for it. The page does not crash, the frame
    // gets no later message, and the bytes go back.
    top(&mut h, "globalThis.frameGot = frames[0].got; listen('r', 'page').onmessage = () => document.querySelector('iframe').remove(); return 0");
    frame(&mut h, 0, "listen('r', 'frame'); return 0");
    top(&mut h, "globalThis.s = new BroadcastChannel('r'); s.postMessage(1); s.postMessage(2); return 0");
    assert_eq!(top(&mut h, "s.postMessage(3); s.close(); return document.querySelectorAll('iframe').length"), "0");
    assert!(top(&mut h, "return frameGot.map((g) => g[1])").len() <= "[1,2]".len());
    // The budget has the names of the open channels of the page: "d" four times (`a`, `c`, and the two senders)
    // and "r".
    assert_eq!(h.page.message_memory(), 5);
}

#[test]
fn a_deep_or_a_large_message() {
    let mut h = page("<iframe src='/same'></iframe>", &[(&format!("{A}/same"), doc(""))]);
    frame(&mut h, 0, "listen('m', 'frame'); return 0");
    // A message that nests deep: the sender throws, or the receiver makes the value. The page does not crash.
    let deep = top(&mut h, "let v = []; for (let i = 0; i < 100000; i++) v = [v]; return attempt(() => new BroadcastChannel('m').postMessage(v))");
    let got = frame(&mut h, 0, "let n = 0; for (let v = got.length ? got[0][1] : null; Array.isArray(v); v = v[0]) n++; return [got.length, n]");
    assert!(deep == r#""undefined""# && got == "[1,100000]" || deep.starts_with(r#""throws"#) && got == "[0,0]", "{deep} {got}");
    // A message above the limit of one receiver: the sender throws, and the budget does not change.
    top(&mut h, "globalThis.big = new BroadcastChannel('m'); return 0");
    let before = h.page.message_memory();
    assert_eq!(top(&mut h, "return attempt(() => big.postMessage(new ArrayBuffer(65 << 20)))"), r#""throws QuotaExceededError""#);
    assert_eq!(h.page.message_memory(), before);
}

#[test]
fn the_channels_of_a_worker_of_a_foreign_document_count_for_the_foreign_part() {
    let worker = "const all = []; try { for (let i = 0; i < 2000; i++) all.push(new BroadcastChannel('x')); postMessage(all.length); } catch (e) { postMessage([all.length, e.name]); }";
    let mut h = page(&format!("<iframe src='{B}/other'></iframe>"), &[(&format!("{B}/other"), doc("")), (&format!("{B}/many.js"), script(worker))]);
    frame(&mut h, 0, "globalThis.answer = 0; globalThis.w = new Worker('/many.js'); w.onmessage = (e) => { answer = e.data; }; return 0");
    assert_eq!(frame(&mut h, 0, "return answer"), r#"[512,"QuotaExceededError"]"#);
    assert_eq!(
        top(&mut h, "globalThis.all = []; try { for (let i = 0; i < 2000; i++) all.push(new BroadcastChannel('x')); } catch (e) { return [all.length, e.name]; } return all.length"),
        r#"[512,"QuotaExceededError"]"#
    );
}

#[test]
fn a_method_of_another_realm_is_no_way_to_a_channel() {
    let mut h = page("<iframe src='/same'></iframe>", &[(&format!("{A}/same"), doc(""))]);
    frame(&mut h, 0, "globalThis.mine = listen('k', 'frame'); return 0");
    // The private name of the channel belongs to the class of one realm.
    assert_eq!(
        top(
            &mut h,
            "const c = new BroadcastChannel('k'); const f = frames[0]; return [attempt(() => BroadcastChannel.prototype.postMessage.call(f.mine, 1)), attempt(() => f.BroadcastChannel.prototype.close.call(c)), attempt(() => f.BroadcastChannel.prototype.postMessage.call(c, 2))]"
        ),
        r#"["throws TypeError","throws TypeError","throws TypeError"]"#
    );
    assert_eq!(frame(&mut h, 0, "return got.length"), "0");
    // A channel that the page makes with the constructor of the frame belongs to the frame. Its message comes to the
    // page with the origin of the frame, and the other channel of the frame gets it.
    top(&mut h, "listen('k', 'page'); new frames[0].BroadcastChannel('k').postMessage(3); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => [g[0], g[1], g[2]])"), r#"[["page",3,"http://a.test"]]"#);
    assert_eq!(frame(&mut h, 0, "return got.map((g) => [g[0], g[1]])"), r#"[["frame",3]]"#);
}

/// The step budget of the tests of the work of Rust. A script with few steps that gives Rust much work must stop at it.
const STEPS: u64 = 5_000_000;

#[test]
fn the_work_of_close_counts_as_steps() {
    // Each cycle puts about one million messages into the queue of the page, and each `close` reads the queue.
    // The script has few steps, but the work of Rust took seconds for each cycle.
    let mut h = page("", &[]);
    h.page.set_step_budget(STEPS);
    let out = h.page.eval(
        "let cycles = 0;
         for (; cycles < 10; cycles++) {
           const all = [];
           for (let i = 0; i < 1024; i++) all.push(new BroadcastChannel('x'));
           for (let i = 0; i < 1024; i++) all[0].postMessage(0);
           for (const c of all) c.close();
         }
         cycles",
    );
    assert_eq!(out, Err("the task stopped".to_string()));
    // The next task of the page runs.
    assert_eq!(h.page.eval("1"), Ok("1".to_string()));
}

#[test]
fn the_work_of_a_long_name_counts_as_steps() {
    // Each `postMessage` compares the names of 1000 channels: 100 MB for one step of the script.
    let mut h = page("", &[]);
    h.page.set_step_budget(STEPS);
    let out = h.page.eval(
        "const name = 'n'.repeat(100000);
         const all = [];
         for (let i = 0; i < 1000; i++) all.push(new BroadcastChannel(name));
         let posts = 0;
         for (; posts < 200; posts++) { try { all[0].postMessage(0); } catch (e) {} }
         posts",
    );
    assert_eq!(out, Err("the task stopped".to_string()));
    // A channel with a short name in a page with many channels sends its message.
    assert_eq!(top(&mut h, "const c = listen('short', 'a'); new BroadcastChannel('short').postMessage(1); return 0"), "0");
    assert_eq!(top(&mut h, "return got.map((g) => g[1])"), "[1]");
}

/// The time of the `pump` after a script sends `messages` messages to each of 1023 channels of a frame, and the
/// time of the removal of the frame with the messages that wait for it.
fn pump_times(messages: usize) -> (Duration, Duration) {
    let mut h = page("<iframe src='/same'></iframe>", &[(&format!("{A}/same"), doc(""))]);
    frame(&mut h, 0, "globalThis.all = []; for (let i = 0; i < 1023; i++) all.push(new BroadcastChannel('q')); return 0");
    h.page.eval(&format!("const q = new BroadcastChannel('q'); for (let i = 0; i < {messages}; i++) q.postMessage(i); 0")).unwrap();
    let start = Instant::now();
    h.page.pump();
    let give = start.elapsed();
    let start = Instant::now();
    h.page.eval("document.querySelector('iframe').remove(); 0").unwrap();
    h.page.pump();
    let remove = start.elapsed();
    assert_eq!(h.page.message_memory(), 1);
    (give, remove)
}

#[test]
fn a_long_queue_does_not_make_a_pump_slow() {
    // One `pump` runs at most 1024 tasks of channels. The time of the `pump` must not grow much with the number of
    // the messages that wait after them. Before the fix, the `pump` read each message of the queue and searched
    // its channel in the list: with one million messages it took 194 ms, with 65536 messages 18 ms (release build).
    // The removal of a frame with the messages that wait for it must also stay short.
    // The large queue has 16 times the messages of the small queue. Each time is the smallest of three runs, and
    // the runs of the two sizes alternate (`common::smallest_times`).
    let (mut small, mut large) = ((Duration::MAX, Duration::MAX), (Duration::MAX, Duration::MAX));
    for _ in 0..3 {
        for (messages, best) in [(64, &mut small), (1024, &mut large)] {
            let (give, remove) = pump_times(messages);
            *best = (best.0.min(give), best.1.min(remove));
        }
    }
    let slack = Duration::from_millis(10);
    // The pump runs 1024 tasks for each queue: the two times are almost the same. Before the fix: 10 times.
    assert!(large.0 < small.0 * 4 + slack, "the pump: {:?} for 64 messages to each channel, {:?} for 1024", small.0, large.0);
    // The removal reads each message one time: 16 times the time. A removal that is quadratic in the length of
    // the queue needs 256 times the time.
    assert!(large.1 < small.1 * 32 + slack, "the removal: {:?} for 64 messages to each channel, {:?} for 1024", small.1, large.1);
}
