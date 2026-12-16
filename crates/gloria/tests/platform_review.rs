//! `navigator.locks`, `navigator.storage`, `navigator.permissions`, and `scheduler`: the attack tests of an independent
//! review.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::idb::Databases;
use std::time::Instant;
use workers::script;

const A: &str = "https://a.test";
const B: &str = "https://b.test";

/// A page at `https://a.test/` with frames: the attributes of each `iframe`.
fn page(frames: &[&str]) -> Harness {
    let mut h = empty();
    h.page.set_databases(Databases::new());
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), ScriptedResponse::html("<!doctype html><p>frame"));
    }
    let body: String = frames.iter().map(|f| format!("<iframe {f}></iframe>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><title>doc</title>{body}")));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..5 {
        h.settle();
    }
    h
}

/// True if a run ended in time. With `GLORIA_GC_STRESS`, each safepoint collects, and a time shows nothing.
fn in_time(start: Instant, millis: u128) -> bool {
    start.elapsed().as_millis() < millis * if cfg!(debug_assertions) { 20 } else { 1 } || std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn eval_in(h: &mut Harness, frame: usize, js: &str) -> String {
    h.page.eval_in_frame(frame, js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn pump(h: &mut Harness, times: usize) {
    for _ in 0..times {
        h.page.pump();
        h.clock.advance(2.0);
    }
}

/// Each request compared its name with the names of all requests, and one step paid for a name of any length.
#[test]
fn long_names_of_locks_need_little_time() {
    let mut h = page(&[]);
    let start = Instant::now();
    let code = "var base = 'n'.repeat(16000), free, granted = 0, error = ''; const gate = new Promise((r) => { free = r; });
      for (let i = 1000; i < 5000; i++) navigator.locks.request(base + i, () => { granted++; return gate; }).catch((e) => { error = e.name; }); error";
    assert_eq!(eval(&mut h, code), "");
    pump(&mut h, 12);
    assert_eq!(eval(&mut h, "granted + error"), "4000");
    eval(&mut h, "free(); navigator.locks.request(base + 4999, () => { granted++; }); 0");
    pump(&mut h, 3);
    assert_eq!(eval(&mut h, "granted"), "4001");
    assert!(in_time(start, 1500), "{:?}", start.elapsed());
}

/// A `query` copies the names. The copies count as steps, and they need room in the heap.
#[test]
fn a_query_of_many_names_counts_its_bytes() {
    let mut h = page(&[]);
    eval(&mut h, "var error = ''; for (let i = 0; i < 3000; i++) navigator.locks.request('n'.repeat(15000) + i, () => new Promise(() => 0)).catch((e) => { error = e.name; }); 0");
    pump(&mut h, 4);
    assert_eq!(eval(&mut h, "error"), "");
    // The heap has room for a small `query`, and not for the names again.
    let used = h.page.heap_memory().bytes;
    h.page.set_heap_limit(used + (30 << 20));
    eval(&mut h, "var seen = []; navigator.locks.query().then((q) => seen.push(q.held.length), (e) => seen.push(e.name)); 0");
    pump(&mut h, 2);
    assert_eq!(eval(&mut h, "seen.join()"), "RangeError");
    h.page.set_heap_limit(512 << 20);
    let start = Instant::now();
    let _ = h.page.eval("for (let i = 0; i < 100000; i++) navigator.locks.query().catch(() => 0);");
    assert!(in_time(start, 20000), "{:?}", start.elapsed());
    pump(&mut h, 12);
    assert_eq!(eval(&mut h, "1"), "1");
}

/// Two names with a surrogate without its partner were one name.
#[test]
fn a_name_of_a_lock_keeps_its_code_units() {
    let mut h = page(&[]);
    eval(&mut h, "var seen = []; navigator.locks.request('\\ud800', () => new Promise(() => 0)); navigator.locks.request('\\ud801', (l) => { seen.push(l.name === '\\ud801'); }); navigator.locks.query().then((q) => seen.push(q.held.map((l) => escape(l.name)).join())); 0");
    pump(&mut h, 4);
    assert_eq!(eval(&mut h, "seen.join()"), "true,%uD800,%uD801");
}

/// A document, a frame of its origin, a frame of another origin, a frame with a sandbox, and a frame with `srcdoc`.
#[test]
fn the_locks_belong_to_one_origin() {
    let mut h = page(&["src=/frame", &format!("src={B}/frame"), "src=/frame sandbox=allow-scripts", "srcdoc=x"]);
    eval(&mut h, "navigator.locks.request('secret', () => new Promise(() => 0)); 0");
    pump(&mut h, 3);
    let code = "var seen = []; const note = (text) => (v) => { seen.push(text + (v && v.name || '')); };
      navigator.locks.query().then((q) => seen.push('held ' + q.held.map((l) => l.name)), note('query '));
      navigator.locks.request('secret', { ifAvailable: true }, (l) => { seen.push(l === null ? 'busy' : 'free'); }).catch(note('request '));
      navigator.storage.estimate().then(() => note('storage')(), note('storage ')); 0";
    let mut got = Vec::new();
    for i in 0..4 {
        eval_in(&mut h, i, code);
        pump(&mut h, 4);
        got.push(eval_in(&mut h, i, "seen.sort().join()"));
    }
    assert_eq!(got, ["busy,held secret,storage", "free,held ,storage", "query SecurityError,request SecurityError,storage TypeError", "busy,held secret,storage"]);
    // The other origin cannot end or take the lock: the numbers of the requests are not facts.
    eval_in(&mut h, 1, "for (let i = 0; i < 50; i++) navigator.locks.request('secret', { steal: true }, () => 0).catch(() => 0); 0");
    pump(&mut h, 4);
    eval(&mut h, "var seen = ''; navigator.locks.query().then((q) => { seen = q.held.length; }); 0");
    pump(&mut h, 3);
    assert_eq!(eval(&mut h, "seen"), "1");
}

/// A callback and a listener that remove their frame, and a worker that ends: the next request gets the lock.
#[test]
fn a_lock_ends_with_its_global_scope() {
    for (name, code) in [
        ("callback", "navigator.locks.request('x', () => { frameElement.remove(); return new Promise(() => 0); })"),
        ("navigation", "navigator.locks.request('x', () => { location.href = 'about:blank'; return new Promise(() => 0); })"),
        ("stolen", "navigator.locks.request('x', () => new Promise(() => 0)).catch(() => { frameElement.remove(); }); navigator.locks.request('x', { steal: true }, () => new Promise(() => 0)).catch(() => 0)"),
        ("query", "navigator.locks.request('x', () => new Promise(() => 0)); navigator.locks.query().then(() => { frameElement.remove(); })"),
        ("abort", "{ const c = new AbortController(); navigator.locks.request('x', () => new Promise(() => 0)); navigator.locks.request('x', { signal: c.signal }, () => 0).catch(() => { frameElement.remove(); }); c.abort(); }"),
        ("worker", "{ const w = new Worker(URL.createObjectURL(new Blob(['navigator.locks.request(\"x\", () => { postMessage(1); return new Promise(() => 0); })']))); w.onmessage = () => w.terminate(); }"),
        ("thenable", "navigator.locks.request('x', () => ({ then(r) { frameElement.remove(); r(1); } }))"),
    ] {
        let mut h = page(&["src=/frame"]);
        eval_in(&mut h, 0, &format!("{code}; 0"));
        pump(&mut h, 1);
        eval(&mut h, "var got = 0; navigator.locks.request('x', () => { got = 1; }); 0");
        pump(&mut h, 8);
        assert_eq!(eval(&mut h, "got"), "1", "{name}");
    }
}

/// The options of a request with getters that abort the signal, and a signal that aborts when the answer waits.
#[test]
fn hostile_options_of_a_request() {
    let mut h = page(&[]);
    eval(&mut h, "var seen = []; const note = (t) => (v) => { seen.push(t + (v && v.name || v)); };
      const c = new AbortController(); navigator.locks.request('a', { get mode() { c.abort(); return 'shared'; }, signal: c.signal }, () => seen.push('ran')).then(note('1 '), note('1 '));
      const d = new AbortController(); navigator.locks.request('b', { signal: d.signal }, () => { seen.push('ran b'); }).then(note('2 '), note('2 ')); d.abort();
      navigator.locks.request('b', () => { seen.push('free b'); });
      navigator.locks.request('c', new Proxy({}, { get(t, k) { if (k === 'steal') throw new RangeError('x'); } }), () => 0).then(note('3 '), note('3 '));
      navigator.locks.request({ toString() { navigator.locks.request('d', () => new Promise(() => 0)); return 'd'; } }, { ifAvailable: true }, (l) => { seen.push('d ' + l); });
      Object.prototype.mode = 'shared'; navigator.locks.request('e', () => new Promise(() => 0)); navigator.locks.request('e', () => { seen.push('two e'); }); delete Object.prototype.mode; 0");
    pump(&mut h, 4);
    assert_eq!(eval(&mut h, "seen.sort().join('|')"), "1 AbortError|2 AbortError|3 RangeError|d null|free b");
}

/// The change of a priority was a recursion: a long chain of signals threw a RangeError, and then the priority of
/// the controller could not change any more.
#[test]
fn a_long_chain_of_signals_changes_its_priority() {
    let mut h = page(&[]);
    let code = "var c = new TaskController(), s = c.signal, ran = []; s.onprioritychange = (e) => { try { c.setPriority('user-blocking'); } catch (e) { ran.push(e.name); } };
      for (let i = 0; i < 20000; i++) s = TaskSignal.any([], { priority: s }); scheduler.postTask(() => ran.push('blocking'), { priority: 'user-blocking' }); scheduler.postTask(() => ran.push('last'), { signal: s }); scheduler.postTask(() => ran.push('visible'));
      c.setPriority('background'); s.priority";
    assert_eq!(eval(&mut h, code), "background");
    pump(&mut h, 4);
    assert_eq!(eval(&mut h, "ran.join()"), "NotAllowedError,blocking,visible,last");
    assert_eq!(eval(&mut h, "c.signal.onprioritychange = null; c.setPriority('user-visible'); s.priority"), "user-visible");
}

/// Tasks that post again for ever: each `pump` ends, and the input of the user and the timers get their turn.
#[test]
fn the_scheduler_does_not_starve_the_page() {
    let mut h = page(&[]);
    eval(&mut h, "var n = 0, t = 0, click = 0; document.onclick = () => click++; const go = () => { n++; scheduler.postTask(go, { priority: 'user-blocking' }); scheduler.yield(); }; for (let i = 0; i < 500; i++) go(); const more = async () => { for (;;) await scheduler.yield(); }; more(); setTimeout(() => { t = 1; }, 3); 0");
    let start = Instant::now();
    pump(&mut h, 4);
    h.click(5.0, 5.0);
    assert!(in_time(start, 10000), "{:?}", start.elapsed());
    assert_eq!(eval(&mut h, "[n > 1000, t, click].join()"), "true,1,1");
}

#[test]
fn hostile_tasks_of_the_scheduler() {
    let mut h = page(&["src=/frame"]);
    eval(&mut h, "var seen = []; const note = (t) => (v) => { seen.push(t + (v && v.name || v)); };
      const c = new TaskController(); scheduler.postTask(() => seen.push('ran'), { signal: c.signal }).catch(note('1 ')); c.abort();
      scheduler.postTask(() => 0, { delay: -1 }).catch(note('2 ')); scheduler.postTask(() => 0, { delay: NaN }).catch(note('3 '));
      scheduler.postTask(() => 0, { signal: {} }).catch(note('4 ')); scheduler.postTask(() => 0, { priority: 'x' }).catch(note('5 '));
      const d = new TaskController(); scheduler.postTask(() => { d.abort(); return 6; }, { signal: d.signal }).then(note(''), note('6 '));
      for (const f of ['postTask', 'yield']) Object.getPrototypeOf(scheduler)[f].call({}, () => 0).catch(note('this ')); 0");
    // The document goes away in its task, and its other tasks do not run.
    eval_in(&mut h, 0, "scheduler.postTask(() => { parent.seen.push('one'); frameElement.remove(); }); scheduler.postTask(() => parent.seen.push('two')); scheduler.postTask(() => parent.seen.push('late'), { delay: 4 }); 0");
    pump(&mut h, 6);
    assert_eq!(eval(&mut h, "seen.sort().join('|')"), "1 AbortError|2 TypeError|3 TypeError|4 TypeError|5 TypeError|6|one|this TypeError|this TypeError");
}

/// A worker in a long task has many events, and the events of the page were searched behind them one by one.
#[test]
fn the_events_of_a_busy_worker_do_not_slow_the_page() {
    let mut h = page(&[]);
    h.net.respond("GET", &format!("{A}/w.js"), script("const r = indexedDB.open('w', 1); r.onupgradeneeded = () => r.result.createObjectStore('s'); r.onsuccess = () => { const s = r.result.transaction('s').objectStore('s'); for (let i = 0; i < 400000; i++) s.get(1); postMessage(1); setTimeout(() => { for (;;); }, 0); };"));
    eval(&mut h, "var go = 0, n = 0, db; const w = new Worker('/w.js'); w.onmessage = () => { go = 1; }; const r = indexedDB.open('p', 1); r.onupgradeneeded = () => r.result.createObjectStore('s'); r.onsuccess = () => { db = r.result; }; 0");
    for _ in 0..100 {
        pump(&mut h, 1);
        if eval(&mut h, "go && db ? 1 : 0") == "1" {
            break;
        }
    }
    eval(&mut h, "{ const s = db.transaction('s').objectStore('s'); for (let i = 0; i < 400000; i++) s.get(1).onsuccess = () => { n++; }; } 0");
    let start = Instant::now();
    for _ in 0..10 {
        h.page.pump();
    }
    assert!(in_time(start, 6000), "{:?}", start.elapsed());
    assert_eq!(eval(&mut h, "n"), "10240");
}

/// A timer that removes its frame: the other timers of the frame that are due ran after it.
#[test]
fn the_timers_of_a_frame_end_with_it() {
    let mut h = page(&["src=/frame"]);
    eval(&mut h, "var seen = []; 0");
    eval_in(&mut h, 0, "setTimeout(() => { parent.seen.push('one'); frameElement.remove(); }); setTimeout(() => parent.seen.push('two')); 0");
    pump(&mut h, 4);
    assert_eq!(eval(&mut h, "seen.join()"), "one");
}

/// The answers of the permissions, and names that are members of `Object.prototype`.
#[test]
fn the_names_of_permissions() {
    let mut h = page(&[&format!("src={B}/frame")]);
    let code = "var seen = []; for (const name of ['__proto__', 'constructor', 'toString', 'geolocation', 'clipboard-read', 'persistent-storage', { toString: () => 'clipboard-write' }]) navigator.permissions.query({ name }).then((s) => seen.push(s.name + ' ' + s.state), (e) => seen.push(e.name));
      navigator.permissions.query.call({}, { name: 'clipboard-read' }).catch((e) => seen.push('this ' + e.name)); 0";
    eval(&mut h, code);
    eval_in(&mut h, 0, code);
    pump(&mut h, 3);
    assert_eq!(eval(&mut h, "seen.sort().join('|')"), "TypeError|TypeError|TypeError|TypeError|clipboard-read prompt|clipboard-write granted|persistent-storage denied|this TypeError");
    assert_eq!(eval_in(&mut h, 0, "seen.sort().join('|')"), "TypeError|TypeError|TypeError|TypeError|clipboard-read denied|clipboard-write denied|persistent-storage denied|this TypeError");
}
