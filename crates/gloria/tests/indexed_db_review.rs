//! IndexedDB: the attack tests of an independent review.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::{Clock, ScriptedResponse};
use gloria::idb::{Databases, LoadError};
use std::time::Instant;
use workers::{eval, script};

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const CODE: &str = concat!(include_str!("idb/cases.js"), "\n", include_str!("idb/driver.js"), "\nglobalThis.out = null;");

/// True if a run ended in time. With `GLORIA_GC_STRESS`, each safepoint collects, and a time shows nothing.
fn in_time(start: Instant, millis: u128) -> bool {
    start.elapsed().as_millis() < millis * if cfg!(debug_assertions) { 20 } else { 1 } || std::env::var_os("GLORIA_GC_STRESS").is_some()
}

/// A page at `http://a.test/` with the frames `frames`: the attributes of each `iframe`.
fn page(databases: &Databases, frames: &[&str]) -> Harness {
    let mut h = empty();
    h.page.set_databases(databases.clone());
    let doc = |body: &str| ScriptedResponse::html(&format!("<!doctype html><title>doc</title><script src='{A}/code.js'></script>{body}"));
    h.net.respond("GET", &format!("{A}/code.js"), script(CODE));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), doc(""));
    }
    let body: String = frames.iter().map(|f| format!("<iframe {f}></iframe>")).collect();
    h.net.respond("GET", &format!("{A}/"), doc(&body));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..5 {
        h.settle();
    }
    h
}

/// The value of an async function body: in the page, or in a frame.
fn run_in(h: &mut Harness, frame: Option<usize>, body: &str) -> String {
    let code = format!("out = null; (async () => {{ {body} }})().then((v) => {{ out = show(v); }}, (e) => {{ out = 'throws ' + e.name; }}); 0");
    let eval = |h: &mut Harness, code: &str| match frame {
        None => h.page.eval(code),
        Some(i) => h.page.eval_in_frame(i, code),
    };
    eval(h, &code).unwrap_or_else(|e| panic!("{body}: {e}"));
    for _ in 0..3000 {
        h.page.pump();
        if eval(h, "out !== null").as_deref() == Ok("true") {
            return eval(h, "out").expect("out");
        }
        h.clock.advance(2.0);
    }
    panic!("no result of {body}: {:?}", h.page.take_log());
}

fn run(h: &mut Harness, body: &str) -> String {
    run_in(h, None, body)
}

/// Fails if `body` needs more than `seconds`. The limits are far above the time of a correct run, and far below the
/// time of the run before the fix.
fn within(h: &mut Harness, seconds: u64, body: &str) -> String {
    let start = Instant::now();
    let out = run(h, body);
    assert!(in_time(start, u128::from(seconds) * 1000), "{:?}: {body}", start.elapsed());
    out
}

/// Each transaction without a request ended the next one in a recursion: the stack of the host was full.
#[test]
fn a_chain_of_empty_transactions_needs_no_stack() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('c', 1, (db) => db.createObjectStore('s')); const t = db.transaction('s', 'readwrite'); t.objectStore('s').put(1, 1);
      const order = []; let last; for (let i = 0; i < 60000; i++) { last = db.transaction('s', 'readwrite'); if (i < 3) last.oncomplete = () => order.push(i); } const end = await ended(last);
      const a = db.transaction('s', 'readwrite'); a.objectStore('s').put(2, 1); for (let i = 0; i < 60000; i++) last = db.transaction('s', 'readwrite'); a.abort(); return [end, await ended(last), order];";
    assert_eq!(run(h, code), r#"["complete","complete",[0,1,2]]"#);
}

/// The same chain, and the document goes away.
#[test]
fn a_chain_of_empty_transactions_of_a_document_that_goes_away() {
    let h = &mut page(&Databases::new(), &["src=/frame"]);
    run(h, "globalThis.db = await opened('c', 1, (db) => db.createObjectStore('s')); return 1;");
    run_in(h, Some(0), "const db = await opened('c'); const t = db.transaction('s', 'readwrite'), s = t.objectStore('s'); const more = () => { s.get(1).onsuccess = more; }; more(); return 1;");
    run(h, "globalThis.last = null; for (let i = 0; i < 60000; i++) last = db.transaction('s', 'readwrite'); document.querySelector('iframe').remove(); return await ended(last);");
}

#[test]
fn an_abort_does_not_read_the_transactions_before_it() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('c', 1, (db) => db.createObjectStore('s')); const w = [];
      for (let i = 0; i < 20000; i++) db.transaction('s').objectStore('s').get(1); for (let i = 0; i < 20000; i++) w.push(db.transaction('s', 'readwrite')); for (const t of w) t.abort(); return 1;";
    assert_eq!(within(h, 15, code), "1");
}

/// A script gives a key path many names, and the value has itself as a property.
#[test]
fn the_work_of_a_key_path_counts() {
    let h = &mut page(&Databases::new(), &[]);
    let value = "const v = {}; for (let i = 0; i < 5000; i++) v['p' + i] = i; v.s = v;";
    let index = |path: &str| format!("{value} const path = {path}; return await opened('c', 1, (db) => {{ const s = db.createObjectStore('s'); s.createIndex('i', path); s.put(v, 1); }}).then(() => 'ok', (e) => e.name);");
    assert_eq!(within(h, 15, &index("Array(400000).fill('s').join('.')")), r#""AbortError""#);
    assert_eq!(within(h, 15, &index("Array(400000).fill('p4999')")), r#""AbortError""#);
    let store = format!("{value} const keyPath = Array(400000).fill('s').join('.'); return await opened('d', 1, (db) => {{ db.createObjectStore('s', {{ keyPath }}).put(v); }}).then(() => 'ok', (e) => e.name);");
    assert_eq!(within(h, 15, &store), r#""AbortError""#);
    let late = format!("{value} return await opened('e', 1, (db) => {{ const s = db.createObjectStore('s'); s.put(v, 1); s.createIndex('i', Array(400000).fill('s').join('.')); }}).then(() => 'ok', (e) => e.name);");
    assert_eq!(within(h, 15, &late), r#""AbortError""#);
    // A usual path reads a usual value.
    assert_eq!(within(h, 15, &index("'s.s.s.p4999'")), r#""ok""#);
}

/// The values of a `multiEntry` array share one large array: a small value gave gigabytes of keys.
#[test]
fn the_keys_of_one_value_have_a_limit() {
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    let code = "const a = Array(2000).fill(1), v = []; for (let i = 0; i < 20000; i++) v.push([i, a]); const make = (multiEntry) => (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'v', { multiEntry }); const r = s.put({ v }, 1); r.onerror = () => { errors.push(r.error.name); }; };
      const errors = []; return [await opened('c', 1, make(true)).then(() => 'ok', (e) => e.name), errors];";
    assert_eq!(within(h, 15, code), r#"["AbortError",["QuotaExceededError"]]"#);
    // The same array again and again is one key.
    let same = "const a = Array(20000).fill(1), v = Array(100000).fill(a); const db = await opened('d', 1, (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'v', { multiEntry: true }); s.put({ v }, 1); }); return (await promised(db.transaction('s').objectStore('s').index('i').getAllKeys())).length;";
    assert_eq!(within(h, 15, same), "1");
    assert!(databases.usage(A) < 10 << 20, "{}", databases.usage(A));
}

/// A new name took the bytes of the key path out of the quota.
#[test]
fn a_new_name_keeps_the_bytes_of_the_key_path() {
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    run(h, "const p = 'p'.repeat(1 << 20); const db = await opened('n', 1, (db) => { const s = db.createObjectStore('s', { keyPath: p }); s.name = 't'; s.createIndex('i', p).name = 'j'; }); db.close(); return 1;");
    assert!(databases.usage(A) > 2 << 20, "{}", databases.usage(A));
}

/// The end of a record read its value again for each index.
#[test]
fn the_end_of_a_large_record_is_fast() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('c', 1, (db) => { const s = db.createObjectStore('s'); for (let i = 0; i < 100; i++) s.createIndex('i' + i, 'zz'); s.put('a'.repeat(10 << 20), 1); });
      for (let i = 0; i < 300; i++) { const t = db.transaction('s', 'readwrite'), s = t.objectStore('s'); s.delete(1).onsuccess = () => t.abort(); await ended(t); } return await promised(db.transaction('s').objectStore('s').count());";
    assert_eq!(within(h, 60, code), "1");
}

/// The keys of the requests that wait were in no budget: 500 requests held 4 GB.
#[test]
fn the_keys_of_requests_that_wait_have_a_limit() {
    let h = &mut page(&Databases::new(), &["src='http://b.test/frame'"]);
    let code = "const db = await opened('k', 1, (db) => db.createObjectStore('s').createIndex('i', 'i')); const out = [], k = 'k'.repeat(4000000);
      for (const f of [(s) => s.get(k), (s) => s.count(k), (s) => s.getAll(k), (s) => s.openCursor(k), (s) => s.index('i').get(k), (s) => s.delete(k), (s) => s.put(1, k)]) {
        const t = db.transaction('s', 'readwrite'), s = t.objectStore('s'); let n = 0, name; try { for (; n < 200; n++) f(s).onerror = (e) => e.preventDefault(); } catch (e) { name = e.name; } out.push(n < 20 ? name || 'ok' : n); t.abort(); await ended(t);
      }
      const t = db.transaction('s'), s = t.objectStore('s'); s.get(k); for (let i = 0; i < 100000; i++) s.get('key ' + i); out.push(await ended(t)); return [...new Set(out)];";
    // The values of `put` are in the quota of the origin: there the request fails, and the method does not throw.
    assert_eq!(run(h, code), r#"["QuotaExceededError","complete"]"#);
    assert_eq!(run_in(h, Some(0), code), r#"["QuotaExceededError","complete"]"#);
}

/// The scope of a transaction is a list that a script controls.
#[test]
fn the_scopes_of_transactions_have_a_limit() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('c', 1, (db) => { for (let i = 0; i < 1000; i++) db.createObjectStore('s' + i); }); const all = [...db.objectStoreNames]; let n = 0; try { for (; n < 5000; n++) db.transaction(all).objectStore('s1').get(1); } catch (e) { return [n < 1100, e.name]; } return n;";
    assert_eq!(run(h, code), r#"[true,"QuotaExceededError"]"#);
    assert_eq!(run(h, "const db = await opened('c'); return await ended(db.transaction([...db.objectStoreNames]));"), r#""complete""#);
}

/// A script that asks again in each event gets many events in one `pump`, but not for an unlimited time.
#[test]
fn one_pump_does_not_run_heavy_events_for_ever() {
    let h = &mut page(&Databases::new(), &[]);
    run(h, "globalThis.db = await opened('c', 1, (db) => db.createObjectStore('s')); globalThis.n = 0; return 1;");
    h.page.eval("{ const s = db.transaction('s').objectStore('s'); const more = () => { n++; for (let i = 0; i < 3000000; i++); s.get(1).onsuccess = more; }; more(); } n = 0").expect("a transaction");
    h.page.pump();
    let n: u32 = h.page.eval("n").expect("n").parse().expect("a number");
    assert!((1..10).contains(&n), "{n}");
    h.page.pump();
    assert!(h.page.has_database_events());
}

/// The host removes the databases while a connection closes and two requests wait for it. The requests got a
/// connection to a database that went away, and the second one waited for ever.
#[test]
fn the_host_removes_databases_while_requests_wait() {
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    run(h, "globalThis.seen = []; const db = await opened('r', 1, (db) => db.createObjectStore('old')); const t = db.transaction('old', 'readwrite'), s = t.objectStore('old'); const more = () => { s.get(1).onsuccess = more; }; more(); db.close();
      for (const v of [2, 3, undefined]) { const r = indexedDB.open('r', v); r.onupgradeneeded = (e) => { seen.push(`up ${e.oldVersion} ${r.result.objectStoreNames.length}`); r.result.createObjectStore('s' + v); }; r.onsuccess = () => { seen.push('open ' + r.result.version); r.result.close(); }; r.onerror = () => seen.push(r.error.name); } await wait(30); return seen;");
    databases.remove(A);
    assert_eq!(run(h, "await wait(50); return seen;"), r#"["up 0 0","open 2","up 2 1","open 3","open 3"]"#);
    assert_eq!(databases.origins(), [A]);
}

/// A listener removes the frame of its document, or navigates it, in each event. The connections end each time.
#[test]
fn a_listener_ends_its_document_in_each_event() {
    for end in ["parent.document.querySelector('iframe').remove()", "location.href = 'about:blank'; stop()", "location.reload()", "document.open(); document.write('x'); document.close()", "db.close(); t && t.abort && attempt(() => t.abort())", "indexedDB.deleteDatabase('f')"] {
        for at in ["upgradeneeded", "open", "blocked", "versionchange", "request", "complete", "abort", "error", "getter", "microtask"] {
            let h = &mut page(&Databases::new(), &["src=/frame"]);
            let code = format!("var db, t = null; const at = (name) => {{ if (name === '{at}') {{ {end}; }} }};
              const r = indexedDB.open('f', 1); r.onupgradeneeded = () => {{ db = r.result; t = r.transaction; const s = db.createObjectStore('s'); s.put(1, 1); at('upgradeneeded'); }}; r.onerror = () => 0;
              r.onsuccess = () => {{ db = r.result; at('open'); db.onversionchange = () => at('versionchange');
                attempt(() => {{ t = db.transaction('s', 'readwrite'); t.oncomplete = () => at('complete'); const s = t.objectStore('s'); Promise.resolve().then(() => at('microtask')); s.put({{ get a() {{ at('getter'); }} }}, 2); s.get(1).onsuccess = () => at('request');
                  const u = db.transaction('s', 'readwrite'); u.onabort = () => at('abort'); u.onerror = () => at('error'); u.objectStore('s').add(1, 1); }});
                const b = indexedDB.open('f', 2); b.onblocked = () => {{ at('blocked'); db.close(); }}; b.onupgradeneeded = () => 0; b.onerror = () => 0; b.onsuccess = () => b.result.close(); }}; 0");
            h.page.eval_in_frame(0, &code).unwrap_or_else(|e| panic!("{at}: {e}"));
            for _ in 0..30 {
                h.page.pump();
                h.clock.advance(5.0);
            }
            // The frame holds nothing after it.
            run(h, "document.querySelector('iframe')?.remove(); return 1;");
            let got = run(h, "await promised(indexedDB.deleteDatabase('f')); (await opened('f', 1, (db) => db.createObjectStore('s'))).close(); return (await indexedDB.databases()).length;");
            assert_eq!(got, "1", "{at}: {end}");
        }
    }
}

/// A document without a URL of its own has the origin of the document that made it, and a sandbox takes it away.
#[test]
fn the_documents_without_a_url() {
    let look = "const name = await (async () => { try { return (await indexedDB.databases()).map((d) => d.name).join(); } catch (e) { return e.name; } })();";
    let h = &mut page(&Databases::new(), &["srcdoc='<p>'", "srcdoc='<p>' sandbox='allow-scripts'", "src='http://b.test/frame'", "src=about:blank"]);
    run(h, "(await opened('secret', 1, (db) => db.createObjectStore('s'))).close(); return 1;");
    let mut got = Vec::new();
    for i in 0..4 {
        h.page.eval_in_frame(i, &format!("var seen = null; (async () => {{ {look} seen = name; }})(); 0")).expect("a frame");
        // A worker of a `blob:` URL has the origin of the document that made the URL.
        h.page.eval_in_frame(i, &format!("var worker = null; try {{ const w = new Worker(URL.createObjectURL(new Blob([{:?}]))); w.onmessage = (e) => {{ worker = e.data; }}; }} catch (e) {{ worker = e.name; }} 0", format!("(async () => {{ {look} postMessage(name); }})()"))).expect("a worker");
        for _ in 0..30 {
            h.page.pump();
            h.clock.advance(5.0);
        }
        got.push(h.page.eval_in_frame(i, "`${seen}/${worker}`").expect("seen"));
    }
    assert_eq!(got, ["secret/secret", "SecurityError/SecurityError", "/", "secret/secret"]);
}

/// A key with a getter changes the things of the call: the store and the index go away, and a cursor moves.
#[test]
fn a_getter_of_a_key_changes_the_things_of_the_call() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const out = []; const trap = (f) => { const k = [0]; Object.defineProperty(k, 0, { get() { f(); return 5; }, enumerable: true }); return k; };
      const db = await opened('g', 1, (db) => {
        const s = db.createObjectStore('s'), i = s.createIndex('i', 'i'); s.put({ i: 1 }, 1);
        out.push(attempt(() => i.get(trap(() => s.deleteIndex('i')))));
        out.push(attempt(() => s.get(trap(() => db.deleteObjectStore('s')))));
        const u = db.createObjectStore('u'); out.push(attempt(() => u.put(1, trap(() => { db.deleteObjectStore('u'); }))));
        const v = db.createObjectStore('v'); out.push(attempt(() => db.createObjectStore('w', { get keyPath() { db.createObjectStore('w'); return 'a'; } })));
        out.push(attempt(() => v.createIndex('x', 'x', { get unique() { db.deleteObjectStore('v'); return true; } })));
        db.createObjectStore('s'); });
      const t = db.transaction('s', 'readwrite'), s = t.objectStore('s'); for (let i = 0; i < 9; i++) s.put(i, [i]);
      const r = s.openCursor(); const c = await promised(r); let n = 0; r.onsuccess = () => n++; out.push(attempt(() => c.continue(trap(() => c.continue())))); await promised(s.count()); out.push(n <= 2);
      out.push(attempt(() => c.update({ get a() { c.delete(); c.advance(1); } }))); await promised(s.count());
      out.push(attempt(() => s.getAll({ get query() { t.abort(); return 1; } })), attempt(() => s.get(1)), attempt(() => c.continue()));
      const x = db.transaction('s', 'readwrite'); out.push(attempt(() => x.objectStore('s').put(1, trap(() => { db.close(); x.commit(); }))), await ended(x)); return out;";
    assert_eq!(
        run(h, code),
        r#"["throws InvalidStateError","throws InvalidStateError","throws InvalidStateError","throws ConstraintError","throws InvalidStateError","undefined",true,"throws TransactionInactiveError","throws TransactionInactiveError","throws TransactionInactiveError","throws TransactionInactiveError","throws TransactionInactiveError","complete"]"#
    );
}

const RANDOM: &str = "globalThis.seed = 12345; const next = (n) => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 16) % n; };
const value = () => ({ a: next(4) ? next(6) : 'x'.repeat(next(50)), m: next(3) ? Array.from({ length: next(6) }, () => next(5)) : next(3), b: next(5) ? 0 : new Uint8Array(next(40)) });
const change = (s) => { const k = next(12); switch (next(8)) { case 0: return s.delete(k); case 1: return s.delete(IDBKeyRange.bound(k, k + 3)); case 2: return next(4) ? s.put(value()) : s.clear(); case 3: return s.add(value(), k + 0.5); default: return s.put(value(), k); } };
const quiet = (r) => { r.onerror = (e) => e.preventDefault(); };
const schema = (db, t) => { for (const name of ['p', 'q']) { if (!db.objectStoreNames.contains(name)) { db.createObjectStore(name, { autoIncrement: true }); } const s = t.objectStore(name);
  for (let i = 0; i < 6; i++) { if (next(3) === 0) { const n = 'i' + next(4); if (s.indexNames.contains(n)) { if (next(2)) s.deleteIndex(n); else if (!s.indexNames.contains('r' + n)) s.index(n).name = 'r' + n; } else if (n !== 'i3' || 1) s.createIndex(n, n === 'i0' ? 'm' : n === 'i1' ? 'a' : n === 'i2' ? ['a', 'm'] : 'm.length', { multiEntry: n === 'i0' }); } quiet(change(s)); } if (next(9) === 0) db.deleteObjectStore(name); } };";
const DUMP: &str = "const out = []; for (const name of db.objectStoreNames) { const s = db.transaction(name).objectStore(name); out.push(name, await promised(s.getAllKeys()), (await promised(s.getAll())).map((v) => [v.a, v.m, [...(v.b || [])]]));
  for (const i of s.indexNames) { out.push(i); const r = s.index(i).openKeyCursor(); await new Promise((done) => { r.onsuccess = () => { const c = r.result; if (!c) return done(); out.push([c.key, c.primaryKey]); c.continue(); }; }); } }";

/// Random changes: an abort gives the same databases and the same number of bytes, and a load of a snapshot gives the
/// same databases, the same entries of the indexes, and the same number of bytes.
#[test]
fn random_changes_and_aborts_keep_the_databases_exact() {
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    run(h, &format!("{RANDOM} globalThis.tools = {{ next, value, change, quiet, schema }}; return 1;"));
    let mut aborts = 0;
    for round in 2..60 {
        // An upgrade, which can abort.
        let before = (databases.snapshot(A), databases.usage(A));
        let up = format!("const r = indexedDB.open('x', {round}); let gone = tools.next(3) === 0; r.onupgradeneeded = () => {{ tools.schema(r.result, r.transaction); if (gone) r.transaction.abort(); }}; return await promised(r).then((db) => {{ db.close(); return 'ok'; }}, (e) => e.name);");
        if run(h, &up) != r#""ok""# {
            aborts += 1;
            assert!(databases.snapshot(A) == before.0, "round {round}");
            assert_eq!(databases.usage(A), before.1, "round {round}");
            continue;
        }
        // A transaction that waits, one that aborts, and one that completes. The snapshot in the middle has no change.
        run(h, "const db = globalThis.db = await opened('x'); if (!db.objectStoreNames.length) return 0; const t = globalThis.t = db.transaction([...db.objectStoreNames], 'readwrite'); for (const n of db.objectStoreNames) for (let i = 0; i < 9; i++) tools.quiet(tools.change(t.objectStore(n))); await promised(t.objectStore(db.objectStoreNames[0]).count()); return 1;");
        // The task above can end the transaction: hold it with one request for each event.
        run(h, "if (!db.objectStoreNames.length) return 0; const t = db.transaction([...db.objectStoreNames], 'readwrite'); for (const n of db.objectStoreNames) for (let i = 0; i < 9; i++) tools.quiet(tools.change(t.objectStore(n))); const s = t.objectStore(db.objectStoreNames[0]); globalThis.hold = true; const more = () => { if (hold) s.get(1).onsuccess = more; else t.abort(); }; globalThis.end = ended(t); s.count().onsuccess = more; await wait(5); return 1;");
        let middle = databases.snapshot(A);
        run(h, "globalThis.hold = false; if (db.objectStoreNames.length) await end; return 1;");
        assert!(databases.snapshot(A) == middle, "round {round}");
        // The other databases have the same bytes and the same answers.
        let here = run(h, &format!("{DUMP} db.close(); return out;"));
        let copy = Databases::new();
        copy.load(A, &middle).expect("a snapshot");
        assert_eq!(copy.usage(A), databases.usage(A), "round {round}");
        let other = &mut page(&copy, &[]);
        assert_eq!(run(other, &format!("const db = await opened('x'); {DUMP} return out;")), here, "round {round}");
    }
    assert!((5..50).contains(&aborts), "{aborts}");
    run(h, "await promised(indexedDB.deleteDatabase('x')); return 1;");
    assert_eq!(databases.usage(A), 0);
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

/// The bytes of a host with one database `d`, one object store, one record with the key 1, and `multiEntry` indexes of
/// the path `v`.
fn crafted(text: &str, path: &str, indexes: u32) -> Vec<u8> {
    let name = |out: &mut Vec<u8>, n: &str| {
        out.extend_from_slice(&(n.len() as u32).to_le_bytes());
        n.bytes().for_each(|b| out.extend_from_slice(&[b, 0]));
    };
    let mut out = b"GLORIADB\x01\0\0\0\x01\0\0\0".to_vec();
    name(&mut out, "d");
    out.extend_from_slice(&1u64.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    name(&mut out, "s");
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&1u64.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    put_bytes(&mut out, &[0x10, 0xBF, 0xF0, 0, 0, 0, 0, 0, 0]);
    put_bytes(&mut out, text.as_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&indexes.to_le_bytes());
    for i in 0..indexes {
        name(&mut out, &format!("i{i}"));
        out.push(1);
        put_bytes(&mut out, path.as_bytes());
        out.extend_from_slice(&[0, 1]);
    }
    out
}

#[test]
fn hostile_bytes_of_a_host_need_little_work() {
    let array = |n: usize, item: &dyn Fn(usize) -> String| format!("[\"Array\",{n},[{}]]", (0..n).map(|i| format!("[\"{i}\",{}]", item(i))).collect::<Vec<_>>().join(","));
    let start = Instant::now();
    let ok = format!("[[0],[[\"Object\",[[\"v\",[1]]]],{}],[]]", array(3, &|i| i.to_string()));
    let databases = Databases::new();
    databases.load(A, &crafted(&ok, "v", 2)).expect("the bytes are correct");
    // 10000 arrays that share one array of 10000 numbers.
    let n = 10000;
    let pairs: Vec<String> = (0..n).map(|i| format!("[\"Array\",2,[[\"0\",{i}],[\"1\",[2]]]]")).collect();
    let shared = format!("[[0],[[\"Object\",[[\"v\",[1]]]],{},{},{}],[]]", array(n, &|i| format!("[{}]", i + 3)), array(n, &|_| "1".into()), pairs.join(","));
    assert_eq!(databases.load(A, &crafted(&shared, "v", 1)), Err(LoadError::TooLarge));
    // A path that goes around in one object.
    let mut entries: Vec<String> = (0..20000).map(|i| format!("[\"p{i}\",{i}]")).collect();
    entries.push("[\"s\",[0]]".into());
    let around = format!("[[0],[[\"Object\",[{}]]],[]]", entries.join(","));
    assert_eq!(databases.load(A, &crafted(&around, &vec!["s"; 200_000].join("."), 1)), Err(LoadError::TooLarge));
    // A length that is not the length of the entries.
    for length in ["1e300", "-1", "4294967296", "0.5"] {
        let text = format!("[[0],[[\"Object\",[[\"v\",[1]]]],[\"Array\",{length},[[\"0\",1]]]],[]]");
        databases.load(A, &crafted(&text, "v", 1)).expect("no key");
    }
    assert!(in_time(start, 20000), "{:?}", start.elapsed());
}

/// Damaged texts of values that a host gives: a read of them in a page gives a value or an error, and nothing panics.
#[test]
fn the_bindings_read_damaged_values() {
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    run(h, "const db = await opened('d', 1, (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'list', { multiEntry: true }); const v = { list: [1, 'b', [new Date(4)]], when: new Date(3), map: new Map([[1, { a: 2n }]]), set: new Set([NaN]), re: /a/g, e: new RangeError('m'), u: new Uint16Array([1, 2]), w: new DataView(new ArrayBuffer(3)), blob: new File(['abc'], 'n', { type: 't/x' }), box: new String('s'), n: null, d: new DOMException('m', 'n'), parts: [new DOMRect(1, 2), new DOMPoint(1), new DOMMatrix([1, 2, 3, 4, 5, 6]), new DOMQuad(), new ImageData(2, 2), new QuotaExceededError('m', { quota: 1 })] }; v.self = v; s.put(v, 1); }); db.close(); return 1;");
    let bytes = databases.snapshot(A);
    let from = bytes.windows(4).position(|w| w == b"[[0]").expect("the text");
    let to = from + bytes[from..].windows(4).position(|w| w == b",[]]").expect("the end") + 4;
    let mut seed = 99u32;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    let (mut loaded, mut values) = (0, 0);
    // The native functions get the objects that the bindings made from the damaged text.
    h.page.eval("globalThis.use = (list) => { const c = document.createElement('canvas').getContext('2d'); for (const v of list) for (const o of Array.isArray(v?.parts) ? v.parts : []) for (const f of [() => c.putImageData(o, 0, 0), () => c.setTransform(o), () => new DOMMatrix().multiply(o), () => structuredClone(o), () => JSON.stringify(o), () => String(o), () => o.getBounds()]) try { f(); } catch {} }; 0").unwrap();
    let words: &[&[u8]] = &[b"\"Port\"", b"\"Offscreen\"", b"\"CryptoKey\"", b"\"ImageBitmap\"", b"\"FileList\"", b"\"Blob\"", b"\"View\"", b"\"DataView\"", b"\"Interface\"", b"\"ImageData\"", b"\"DOMMatrix\"", b"\"DOMQuad\"", b"null", b"{}", b"[]", b"[0]", b"9999999999", b"-1", b"\"__proto__\""];
    for _ in 0..600 {
        let mut text = bytes[from..to].to_vec();
        for _ in 0..1 + random(3) {
            let at = random(text.len());
            if random(2) == 0 {
                text[at] = b"[]{}\",:019nultrfaObejct"[random(23)];
            } else {
                // A value of JSON goes away for another one.
                let start = text[..at].iter().rposition(|b| matches!(b, b',' | b'[')).map_or(0, |i| i + 1);
                let end = text[start..].iter().position(|b| matches!(b, b',' | b']')).map_or(text.len(), |i| start + i);
                text.splice(start..end, words[random(words.len())].iter().copied());
            }
        }
        let mut other = bytes[..from - 4].to_vec();
        put_bytes(&mut other, &text);
        other.extend_from_slice(&bytes[to..]);
        if databases.load(A, &other).is_err() {
            continue;
        }
        loaded += 1;
        let got = run(h, "const db = await opened('d'); const all = []; for (const f of [(s) => s.getAll(), (s) => s.index('i').openCursor(), (s) => s.getAllRecords()]) { const t = db.transaction('s'); const r = f(t.objectStore('s')); r.onerror = (e) => e.preventDefault(); all.push(await ended(t), r.error && r.error.name); if (Array.isArray(r.result)) use(r.result); } db.close(); return all.join();");
        values += got.contains("complete,,complete,,complete,") as u32;
        assert!(!got.contains("throws"), "{got}");
    }
    assert!(loaded > 100 && values > 10, "{loaded} {values}");
}

/// A page in a secure context: `navigator.locks` and `navigator.storage` are there.
fn secure_page() -> Harness {
    let mut h = empty();
    h.page.set_databases(Databases::new());
    h.net.respond("GET", "https://a.test/", ScriptedResponse::html("<!doctype html><title>doc</title>"));
    h.page.navigate("https://a.test/");
    for _ in 0..5 {
        h.settle();
    }
    h
}

/// Each member of the new interfaces gets an object of another kind, a proxy of the right object, and an object that inherits
/// from it. The member throws or its promise rejects, and the guarded objects do not change.
#[test]
fn the_members_refuse_each_object_of_another_kind() {
    let mut h = secure_page();
    let code = r#"
      var out = [], rejected = 0, calls = 0;
      const open = indexedDB.open('brand', 1);
      open.onupgradeneeded = () => { const s = open.result.createObjectStore('s', { keyPath: 'a' }); s.createIndex('i', 'b'); s.put({ a: 1, b: 2 }); };
      open.onsuccess = () => {
        const db = open.result, t = db.transaction('s', 'readwrite'), s = t.objectStore('s'), i = s.index('i'), r = s.openCursor();
        r.onsuccess = () => { if (r.result) { const all = { db, t, s, i, r, open, c: r.result, range: IDBKeyRange.only(1), list: db.objectStoreNames, factory: indexedDB }; run(all); } };
      };
      const sheet = document.head.appendChild(Object.assign(document.createElement('style'), { textContent: '@media all { p { a { color: red } } } @scope (p) {} @container (width > 1px) {} @property --q { syntax: "*"; inherits: true }' })).sheet;
      const rest = { locks: navigator.locks, storage: navigator.storage, perms: navigator.permissions, scheduler, task: new TaskController(), signal: new TaskController().signal, media: sheet.cssRules[0], style: sheet.cssRules[0].cssRules[0], scope: sheet.cssRules[1], container: sheet.cssRules[2], prop: sheet.cssRules[3], sheet, list: sheet.cssRules[0].media };
      const run = (more) => {
        const all = { ...rest, ...more }, names = Object.keys(all), members = [];
        for (const n of names) {
          for (let p = Object.getPrototypeOf(all[n]); p && ![Object.prototype, EventTarget.prototype, AbortSignal.prototype, AbortController.prototype, Array.prototype].includes(p); p = Object.getPrototypeOf(p)) {
            for (const k of Reflect.ownKeys(p)) {
              if (k === 'constructor' || k === Symbol.iterator || k === 'toJSON') continue;
              const d = Object.getOwnPropertyDescriptor(p, k);
              for (const f of [d.get, d.set, d.value]) if (typeof f === 'function') members.push([p, String(k), f]);
            }
          }
        }
        calls = members.length;
        for (const [p, k, f] of members) {
          for (const n of [...names, 'window', 'proto', 'plain', 'null', 'proxy', 'child']) {
            const own = names.find((m) => p.isPrototypeOf(all[m]));
            const o = n === 'window' ? window : n === 'proto' ? Object.prototype : n === 'plain' ? {} : n === 'null' ? null : n === 'proxy' ? new Proxy(all[own], {}) : n === 'child' ? Object.create(all[own]) : all[n];
            if (n in all && p.isPrototypeOf(o)) continue;
            // An event handler attribute works for each event target, and `null` is the window.
            if (k.startsWith('on') && (o === null || o instanceof EventTarget) && n !== 'proxy' && n !== 'child') continue;
            try {
              const v = f.call(o, 'x', 'x', 'x');
              if (v instanceof Promise) v.then(() => out.push('resolved ' + p[Symbol.toStringTag] + '.' + k + ' on ' + n), () => { rejected++; });
              else out.push((p[Symbol.toStringTag] ?? p.constructor.name) + '.' + k + ' on ' + n);
            } catch (e) { if (!(e instanceof TypeError)) out.push(e.name + ' ' + k + ' on ' + n); }
          }
        }
      }; 0"#;
    eval(&mut h, code);
    for _ in 0..10 {
        h.settle();
    }
    assert!(eval(&mut h, "calls").parse::<usize>().unwrap() > 120, "{}", eval(&mut h, "calls"));
    assert_eq!(eval(&mut h, "out.join('\\n')"), "");
    assert_eq!(eval(&mut h, "Object.keys(Object.prototype).length + Object.keys(Array.prototype).length"), "0");
}

/// The script changes the prototypes, the iterators, and the species, and it gives proxies and frozen objects.
#[test]
fn changed_prototypes_and_proxies_do_not_change_the_databases() {
    let mut h = secure_page();
    let code = r#"
      var out = '', stolen = '';
      const spy = (name) => ({ get() { stolen += name + ' '; return undefined; }, set(v) { stolen += 'set ' + name + ' '; }, configurable: true });
      const P = Promise.prototype;
      for (const k of ['push', 'map', 'forEach', 'slice', 'concat', 'join', 'includes', 'indexOf', 'sort', 'shift', 'splice']) Array.prototype[k] = () => { stolen += k + ' '; };
      for (const C of [Map, Set, WeakMap]) for (const k of ['get', 'set', 'has', 'add', 'delete', 'forEach']) if (C.prototype[k]) C.prototype[k] = () => { stolen += k + ' '; };
      P.then = function () { stolen += 'then '; }; P.catch = P.then;
      Object.defineProperty(Promise, Symbol.species, { get() { stolen += 'species '; return Array; } }); Object.defineProperty(Array, Symbol.species, { get() { stolen += 'array species '; return Set; } });
      const define = Object.defineProperty;
      for (const k of ['0', '1', 'keyPath', 'autoIncrement', 'unique', 'multiEntry', 'locale', 'mode', 'durability', 'count', 'query', 'direction', 'value', 'done', 'signal', 'steal', 'ifAvailable', 'delay', 'priority']) define(Object.prototype, k, Object.setPrototypeOf(spy(k), null));
      const none = (o) => Object.freeze(Object.setPrototypeOf(o, null));
      const open = indexedDB.open('proto', 1);
      open.onupgradeneeded = () => { const s = open.result.createObjectStore('s', none({ keyPath: ['a', 'b'], autoIncrement: false })); s.createIndex('i', 'c', none({ multiEntry: true, unique: false })); s.put(none({ a: 1, b: 2, c: [3, 4, 3] })); Array.prototype[Symbol.iterator] = function* () { stolen += 'iterator '; }; };
      open.onerror = () => { out += 'open ' + open.error + '|'; };
      open.onsuccess = () => {
        const t = open.result.transaction('s', 'readwrite', none({ durability: 'relaxed' })), s = t.objectStore('s');
        const proxy = new Proxy({}, { get(t, k) { if (k === 'a') { t.n = 1; } return { a: 5, b: 6, c: 7 }[k]; }, ownKeys() { return ['a', 'b', 'c']; }, getOwnPropertyDescriptor(t, k) { return { value: { a: 5, b: 6, c: 7 }[k], enumerable: true, configurable: true }; } });
        s.put(proxy);
        const c = s.index('i').count(); c.onsuccess = () => { out += 'count ' + c.result + '|'; };
        const g = s.getAll(); g.onsuccess = () => { out += 'all ' + g.result.length + ' ' + g.result[0].c.length + ' ' + g.result[1].a + '|'; };
        const k = s.index('i').getAllKeys(IDBKeyRange.bound(3, 4)); k.onsuccess = () => { out += 'keys ' + k.result.length + ' ' + k.result[0][1] + '|'; };
      };
      (async () => { const v = await navigator.locks.request('x', none({ mode: 'shared' }), () => 8); out += 'lock ' + v + '|'; })();
      (async () => { const v = await scheduler.postTask(() => 9, none({ priority: 'background' })); out += 'task ' + v + '|'; })();
      0"#;
    eval(&mut h, code);
    for _ in 0..10 {
        h.settle();
        h.clock.advance(5.0);
    }
    let got = eval(&mut h, "out + stolen");
    for part in ["count 3|", "all 2 3 5|", "keys 2 2|", "lock 8|", "task 9|"] {
        assert!(got.contains(part), "{part}: {got} {:?}", h.page.take_log());
    }
    assert!(got.ends_with('|'), "{got}");
}

/// A connection of another page that never closes blocks a new version. The page that waits sleeps, its other databases
/// work, and it gets the database when the other page goes away.
#[test]
fn a_blocked_version_does_not_keep_a_page_awake() {
    let databases = Databases::new();
    let mut first = page(&databases, &[]);
    let mut second = page(&databases, &[]);
    assert_eq!(run(&mut first, "globalThis.db = await new Promise((r) => { const q = indexedDB.open('x', 1); q.onsuccess = () => r(q.result); }); return db.version;"), "1");
    eval(&mut second, "var log = []; for (let i = 0; i < 300; i++) { const q = indexedDB.open('x', 2); q.onblocked = () => log.push('blocked'); q.onsuccess = () => { log.push('open'); }; } 0");
    for _ in 0..20 {
        second.page.pump();
        first.page.pump();
        second.clock.advance(1.0);
    }
    let next = second.page.pump().next_timer;
    assert!(next.is_none_or(|t| t > second.clock.now() + 100.0), "{next:?}");
    assert_eq!(eval(&mut second, "log.join()"), "blocked");
    assert_eq!(run(&mut second, "return await new Promise((r) => { const q = indexedDB.open('y', 1); q.onsuccess = () => r(q.result.version); });"), "1");
    drop(first);
    for _ in 0..20 {
        second.settle();
    }
    assert_eq!(eval(&mut second, "log.length + log[1]"), "301open");
}
