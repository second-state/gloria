//! `navigator.locks`, `navigator.storage`, and `navigator.permissions`. The lines of the cases were read from Chrome too.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use workers::script;

const A: &str = "https://a.test";
const B: &str = "https://b.test";
const TOOLS: &str = "globalThis.out = null; globalThis.seen = [];
const log = (...a) => { seen.push(a.map(String).join(' ')); };
const wait = (ms = 0) => new Promise((done) => setTimeout(done, ms));
const name = async (p) => { try { return 'ok ' + await p; } catch (e) { return e && e.name || String(e); } };
const held = async () => { const q = await navigator.locks.query(); const t = (l) => l.map((x) => x.name + ' ' + x.mode).join(); return '[' + t(q.held) + '][' + t(q.pending) + ']'; };";

/// A page at `https://a.test/` with a frame for each item of `frames`: the URL and the attributes.
fn page(frames: &[(&str, &str)]) -> Harness {
    let mut h = empty();
    let doc = |body: &str| ScriptedResponse::html(&format!("<!doctype html><title>doc</title><script>{TOOLS}</script>{body}"));
    let mut body = String::new();
    for (url, attributes) in frames {
        h.net.respond("GET", url, doc(""));
        body.push_str(&format!("<iframe src='{url}' {attributes}></iframe>"));
    }
    h.net.respond("GET", &format!("{A}/"), doc(&body));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/w.js"), script(&format!("{TOOLS} onmessage = async (e) => {{ try {{ postMessage(String(await (0, eval)('(async () => {{' + e.data + '}})()'))); }} catch (x) {{ postMessage('throws ' + x.name); }} }};")));
    }
    h.page.navigate(&format!("{A}/"));
    for _ in 0..5 {
        h.settle();
    }
    h
}

/// The value of an async function body: in the page, or in a frame.
fn run(h: &mut Harness, frame: Option<usize>, body: &str) -> String {
    let eval = |h: &mut Harness, code: &str| match frame {
        None => h.page.eval(code),
        Some(i) => h.page.eval_in_frame(i, code),
    };
    eval(h, &format!("out = null; seen = []; (async () => {{ {body} }})().then((v) => {{ out = String(v); }}, (e) => {{ out = 'throws ' + e.stack; }}); 0")).unwrap_or_else(|e| panic!("{body}: {e}"));
    for _ in 0..2000 {
        h.page.pump();
        if eval(h, "out !== null").as_deref() == Ok("true") {
            return eval(h, "out").expect("out");
        }
        h.clock.advance(1.0);
    }
    panic!("no result of {body}: {:?}", h.page.take_log());
}

const IN_WORKER: &str = "globalThis.ask = (code) => { const w = globalThis.w = globalThis.w || new Worker('/w.js'); w.postMessage(code); return new Promise((done) => { w.onmessage = (e) => done(e.data); w.onerror = () => done('error'); }); };";

#[test]
fn the_locks_of_one_document() {
    let h = &mut page(&[]);
    let code = "const order = navigator.locks.request('a', async (lock) => { log('first', lock.name, lock.mode, lock instanceof Lock, await held()); await wait(5); return 7; });
      const second = navigator.locks.request('a', { mode: 'shared' }, (l) => { log('second', l.mode); return wait(5).then(() => 'two'); });
      const third = navigator.locks.request('a', { mode: 'shared' }, async (l) => { log('third', await held()); });
      const other = navigator.locks.request('b', () => { log('other'); throw new RangeError(); });
      log('sync', await held());
      log(await navigator.locks.request('a', { ifAvailable: true }, (l) => l), await name(other), await order, await second, await third, await held());
      return seen.join('; ');";
    assert_eq!(
        run(h, None, code),
        "other; sync [a exclusive,b exclusive][a shared,a shared]; first a exclusive true [a exclusive,b exclusive][a shared,a shared]; second shared; third [a shared,a shared][]; null RangeError 7 two undefined [][]"
    );
}

#[test]
fn the_errors_and_the_signal_of_a_request() {
    let h = &mut page(&[]);
    let code = "const r = (...a) => name(navigator.locks.request(...a)), f = () => 1, c = new AbortController();
      log(await r('a'), await r('a', 1), await r('-a', f), await r('a', { mode: 'x' }, f), await r('a', { steal: true, ifAvailable: true }, f), await r('a', { steal: true, mode: 'shared' }, f), await r('a', { steal: true, signal: c.signal }, f), await r('a', { signal: 1 }, f), await r('a', {}, f), attempt(() => new Lock()), attempt(() => new LockManager()));
      function attempt(f) { try { return f(); } catch (e) { return e.name; } }
      let free; const holder = navigator.locks.request('s', () => new Promise((done) => { free = done; }));
      const waits = r('s', { signal: c.signal }, () => log('never'));
      await wait(2); log(await held()); c.abort('why'); log(await waits, await held(), await r('s', { signal: c.signal }, f));
      const late = new AbortController(); free(); log(await navigator.locks.request('s', { signal: late.signal }, async () => { late.abort(); await wait(); return 'kept'; }));
      const stolen = r('t', () => new Promise(() => {})); await wait(2); log(await r('t', { steal: true }, async () => { log(await stolen, await held()); return 2; }), await held());
      return seen.join('; ');";
    assert_eq!(
        run(h, None, code),
        "TypeError TypeError NotSupportedError TypeError NotSupportedError NotSupportedError NotSupportedError TypeError ok 1 TypeError TypeError; [s exclusive][s exclusive]; why [s exclusive][] why; kept; AbortError [t exclusive][]; ok 2 [][]"
    );
}

#[test]
fn the_locks_belong_to_one_origin() {
    let h = &mut page(&[(&format!("{A}/same"), ""), (&format!("{B}/other"), ""), (&format!("{A}/boxed"), "sandbox='allow-scripts'")]);
    h.page.eval(IN_WORKER).expect("a function");
    h.page.eval_in_frame(1, IN_WORKER).expect("a function");
    assert_eq!(run(h, None, "navigator.locks.request('x', () => new Promise((done) => { window.free = done; })); return held();"), "[x exclusive][]");
    assert_eq!(run(h, Some(0), "log(await held()); navigator.locks.request('x', () => { log('mine'); }); return (await held()) + seen;"), "[x exclusive][x exclusive][x exclusive][]");
    assert_eq!(run(h, None, "return ask('return navigator.locks.request(\"x\", { ifAvailable: true }, (l) => l === null).then(async (r) => r + await held())');"), "true[x exclusive][x exclusive]");
    // Another origin sees nothing, and it takes nothing.
    assert_eq!(run(h, Some(1), "return (await held()) + (await navigator.locks.request('x', { steal: true }, () => 'own')) + (await ask('return held()'));"), "[][]own[][]");
    assert_eq!(run(h, Some(2), "return [await name(navigator.locks.request('x', () => 1)), await name(navigator.locks.query()), await name(navigator.storage.estimate())];"), "SecurityError,SecurityError,TypeError");
    // The clients have different identifiers, and a script cannot read the one of another origin.
    assert_eq!(run(h, None, "const q = await navigator.locks.query(); return [q.held[0].clientId.length, q.held[0].clientId !== q.pending[0].clientId];"), "32,true");
    // The lock of a document that goes away is free.
    assert_eq!(run(h, None, "free(); await wait(2); return held();"), "[][]");
    assert_eq!(run(h, Some(0), "navigator.locks.request('y', () => new Promise(() => {})); await wait(1); return held();"), "[y exclusive][]");
    assert_eq!(run(h, None, "const r = navigator.locks.request('y', () => 'free'); await wait(1); const before = await held(); frames[0].location = 'about:blank'; return before + (await r);"), "[y exclusive][y exclusive]free");
    // The lock of a worker that ends is free.
    assert_eq!(run(h, None, "await ask('navigator.locks.request(\"z\", () => new Promise(() => {})); await wait(1);'); const r = navigator.locks.request('z', () => 'free'); await wait(1); const before = await held(); w.terminate(); return before + (await r);"), "[z exclusive][z exclusive]free");
}

#[test]
fn the_number_of_requests_has_a_limit() {
    let h = &mut page(&[(&format!("{B}/other"), "")]);
    let code = "const all = []; for (let i = 0; i < 9000; i++) all.push(navigator.locks.request('n', () => new Promise(() => {})).catch((e) => e.name)); await wait(1); const q = await navigator.locks.query(); return q.held.length + q.pending.length + ' ' + (await all[8999]);";
    assert_eq!(run(h, Some(0), code), "4096 QuotaExceededError");
    assert_eq!(run(h, None, "return navigator.locks.request('n', () => 'free');"), "free");
}

#[test]
fn the_storage_manager() {
    let h = &mut page(&[]);
    h.page.eval(IN_WORKER).expect("a function");
    let code = "const s = navigator.storage, e = await s.estimate(); 
      const open = () => new Promise((done) => { const r = indexedDB.open('d', 1); r.onupgradeneeded = () => r.result.createObjectStore('s').put('x'.repeat(5000), 1); r.onsuccess = () => done(r.result); });
      await open(); const f = await s.estimate();
      return [e.usage, e.quota > 1e7, f.usage > 5000, f.usage < 7500, f.quota === e.quota, Object.keys(e), await s.persisted(), await s.persist(), s instanceof StorageManager, (await ask('const e = await navigator.storage.estimate(); return [e.usage > 5000, \"persist\" in navigator.storage, await navigator.storage.persisted()]'))].join();";
    assert_eq!(run(h, None, code), "0,true,true,true,true,usage,quota,false,false,true,true,false,false");
    // A document without a secure context has neither `storage` nor `locks`.
    h.net.respond("GET", "http://plain.test/", ScriptedResponse::html(&format!("<!doctype html><script>{TOOLS}</script>")));
    h.page.navigate("http://plain.test/");
    h.settle();
    assert_eq!(run(h, None, "return ['storage' in navigator, 'locks' in navigator, typeof StorageManager, typeof LockManager, typeof Lock, (await navigator.permissions.query({ name: 'clipboard-write' })).state].join();"), "false,false,undefined,undefined,undefined,denied");
}

#[test]
fn the_permissions() {
    let h = &mut page(&[(&format!("{B}/other"), "")]);
    let code = "const q = (n) => navigator.permissions.query({ name: n }).then((s) => [s.name, s.state, s.onchange, s instanceof PermissionStatus, s instanceof EventTarget].join(':'), (e) => e.name);
      return [await q('clipboard-read'), await q('clipboard-write'), await q('persistent-storage'), await q('geolocation'), await q('nothing'), await q(undefined), await name(navigator.permissions.query()), await name(navigator.permissions.query(1))].join();";
    assert_eq!(run(h, None, code), "clipboard-read:prompt::true:true,clipboard-write:granted::true:true,persistent-storage:denied::true:true,TypeError,TypeError,TypeError,TypeError,TypeError");
    assert_eq!(run(h, Some(0), "return [(await navigator.permissions.query({ name: 'clipboard-read' })).state, (await navigator.permissions.query({ name: 'clipboard-write' })).state].join();"), "denied,denied");
}
