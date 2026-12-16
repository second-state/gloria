//! IndexedDB: the origin of the caller, the limits, and the work of a script that does not cooperate.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::idb::Databases;
use workers::script;

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const CODE: &str = concat!(include_str!("idb/cases.js"), "\n", include_str!("idb/driver.js"), "\nglobalThis.out = null;");

/// A page at `http://a.test/` with the frames `frames`: the URL and the attributes of each frame.
fn page(databases: &Databases, frames: &[(&str, &str)]) -> Harness {
    let mut h = empty();
    h.page.set_databases(databases.clone());
    h.net.respond("GET", &format!("{A}/code.js"), script(CODE));
    let doc = |body: &str| ScriptedResponse::html(&format!("<!doctype html><title>doc</title><script src='{A}/code.js'></script>{body}"));
    let mut body = String::new();
    for (url, attributes) in frames {
        h.net.respond("GET", url, doc(""));
        body.push_str(&format!("<iframe src='{url}' {attributes}></iframe>"));
    }
    h.net.respond("GET", &format!("{A}/"), doc(&body));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..5 {
        h.settle();
    }
    h
}

/// The value of an async function body: in the page, or in a frame.
fn run(h: &mut Harness, frame: Option<usize>, body: &str) -> String {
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

const MAKE: &str = "const db = await opened('secret', 1, (db) => db.createObjectStore('s').put(location.href, 1)); db.close(); return (await indexedDB.databases()).length;";
const LOOK: &str = "const names = (await indexedDB.databases()).map((d) => d.name); const db = await opened('secret', undefined, (db) => db.createObjectStore('s')); const v = await promised(db.transaction('s').objectStore('s').get(1)); db.close(); return [names, v];";

#[test]
fn the_databases_belong_to_one_origin() {
    let databases = Databases::new();
    let mut h = page(&databases, &[(&format!("{A}/same"), ""), (&format!("{B}/other"), "")]);
    assert_eq!(run(&mut h, None, MAKE), "1");
    assert_eq!(run(&mut h, Some(0), LOOK), r#"[["secret"],"http://a.test/"]"#);
    assert_eq!(run(&mut h, Some(1), LOOK), r#"[[],undefined]"#);
    assert_eq!(run(&mut h, Some(1), "await promised(indexedDB.deleteDatabase('secret')); return 1;"), "1");
    assert_eq!(run(&mut h, None, LOOK), r#"[["secret"],"http://a.test/"]"#);
    assert_eq!(databases.origins(), [A]);
    // `document.domain` and a script cannot change the origin.
    assert_eq!(run(&mut h, Some(1), "Object.defineProperty(window, 'origin', { value: 'http://a.test' }); return (await indexedDB.databases()).length;"), "0");
}

#[test]
fn an_opaque_origin_has_no_databases() {
    let h = &mut page(&Databases::new(), &[(&format!("{A}/boxed"), "sandbox='allow-scripts'"), (&format!("{A}/same"), "sandbox='allow-scripts allow-same-origin'")]);
    assert_eq!(run(h, None, MAKE), "1");
    let errors = "const t = [attempt(() => indexedDB.open('secret')), attempt(() => indexedDB.deleteDatabase('secret')), attempt(() => indexedDB.open('secret', 0)), indexedDB.cmp(1, 2)]; try { await indexedDB.databases(); } catch (e) { t.push(e.name); } return t;";
    assert_eq!(run(h, Some(0), errors), r#"["throws SecurityError","throws SecurityError","throws TypeError",-1,"SecurityError"]"#);
    assert_eq!(run(h, Some(1), LOOK), r#"[["secret"],"http://a.test/"]"#);
    // A worker with a `data:` URL has an opaque origin.
    let worker = "const w = new Worker('data:text/javascript,' + encodeURIComponent(\"let r; try { indexedDB.open('secret'); r = 'open'; } catch (e) { r = e.name; } postMessage(r);\")); return new Promise((done) => { w.onmessage = (e) => done(e.data); w.onerror = () => done('no worker'); });";
    let got = run(h, None, worker);
    assert!(got == r#""SecurityError""# || got == r#""no worker""#, "{got}");
}

#[test]
fn a_worker_has_the_databases_of_its_origin() {
    let databases = Databases::new();
    let mut h = page(&databases, &[(&format!("{B}/other"), "")]);
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/w.js"), script(&format!("{CODE}; onmessage = async () => {{ const f = async () => {{ {LOOK} }}; postMessage(show(await f())); }};")));
    }
    assert_eq!(run(&mut h, None, MAKE), "1");
    let ask = "const w = new Worker('/w.js'); w.postMessage(0); return new Promise((done) => { w.onmessage = (e) => done(e.data); });";
    assert_eq!(run(&mut h, None, ask), r#""[[\"secret\"],\"http://a.test/\"]""#);
    assert_eq!(run(&mut h, Some(0), ask), r#""[[],undefined]""#);
    // The connection of a worker that ends goes away.
    let end = "const w = new Worker(URL.createObjectURL(new Blob(['indexedDB.open(\"secret\").onsuccess = (e) => { self.db = e.target.result; postMessage(1); }'])));
      await new Promise((done) => { w.onmessage = done; }); const r = indexedDB.open('secret', 2), seen = []; r.onblocked = () => { seen.push('blocked'); w.terminate(); }; r.onupgradeneeded = () => seen.push('upgrade'); (await promised(r)).close(); return seen;";
    assert_eq!(run(&mut h, None, end), r#"["blocked","upgrade"]"#);
}

/// A script changes the built-in objects and calls the members with objects that are not of their interface.
#[test]
fn a_script_cannot_forge_a_handle() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('f', 1, (db) => db.createObjectStore('s', { autoIncrement: true }).createIndex('i', 'i'));
      const tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
      const bad = [{}, Object.create(s), Object.create(db), tx, null, 1, IDBObjectStore.prototype];
      const all = [];
      for (const C of [IDBFactory, IDBDatabase, IDBTransaction, IDBObjectStore, IDBIndex, IDBCursor, IDBCursorWithValue, IDBKeyRange, IDBRequest, IDBRecord]) {
        all.push(attempt(() => new C()), attempt(() => new C(Symbol('secret'), {})));
        for (const [name, d] of Object.entries(Object.getOwnPropertyDescriptors(C.prototype))) {
          if (name === 'constructor' || name.startsWith('on')) continue;
          for (const f of [d.value, d.get]) if (typeof f === 'function') for (const self of bad) {
            if (self === tx && C === IDBTransaction) continue;
            let r; try { r = f.call(self, 's', 's'); if (r instanceof Promise) { await r; } r = C.name + '.' + name + ' ran'; } catch (e) { r = e.name; }
            all.push(r);
          }
        }
      }
      return [...new Set(all.map((x) => x.replace('throws ', '')))];";
    assert_eq!(run(h, None, code), r#"["TypeError"]"#);
}

#[test]
fn the_quota_of_an_origin() {
    let databases = Databases::new();
    databases.set_quota(200_000);
    let h = &mut page(&databases, &[]);
    let code = "const db = await opened('q', 1, (db) => db.createObjectStore('s'));
      const put = async (value, key) => { const tx = db.transaction('s', 'readwrite'); const r = tx.objectStore('s').put(value, key); const end = await ended(tx); return [end, r.error && r.error.name]; };
      const out = [await put('a'.repeat(150000), 1), await put('b'.repeat(100000), 2), await put(new ArrayBuffer(100000), 2), await put('c', 'k'.repeat(100000))];
      const tx = db.transaction('s', 'readwrite'); const r = tx.objectStore('s').put('b'.repeat(100000), 2); r.onerror = (e) => e.preventDefault(); tx.objectStore('s').put('small', 3);
      out.push(await ended(tx), (await promised(db.transaction('s').objectStore('s').getAllKeys())));
      const gone = db.transaction('s', 'readwrite'); gone.objectStore('s').delete(1); await ended(gone);
      out.push(await put('b'.repeat(100000), 2)); db.close(); return out;";
    let full = r#"["abort QuotaExceededError","QuotaExceededError"]"#;
    assert_eq!(run(h, None, code), format!(r#"[["complete",null],{full},{full},{full},"complete",[1,3],["complete",null]]"#));
    assert!(databases.usage(A) < 110_000, "{}", databases.usage(A));
    assert_eq!(run(h, None, "await promised(indexedDB.deleteDatabase('q')); return 1;"), "1");
    assert_eq!(databases.usage(A), 0);
}

#[test]
fn the_foreign_documents_get_one_half() {
    let databases = Databases::new();
    databases.set_limit(400_000);
    let h = &mut page(&databases, &[(&format!("{B}/other"), "")]);
    let code = "const db = await opened('h', 1, (db) => db.createObjectStore('s')); let n = 0; for (;; n++) { const tx = db.transaction('s', 'readwrite'); tx.objectStore('s').put('a'.repeat(10000), n); if ((await ended(tx)) !== 'complete') break; } db.close(); return n;";
    assert_eq!(run(h, Some(0), code), "19");
    assert_eq!(run(h, None, code), "20");
    let code = code.replace("'h'", "'h2'");
    assert_eq!(run(h, None, &code), "0");
    assert!(databases.usage(B) < 200_000);
}

#[test]
fn the_numbers_of_things_have_limits() {
    let h = &mut page(&Databases::new(), &[]);
    let stores = "let r, n = 0; const db = await opened('many', 1, (db) => { for (; n < 5000; n++) { r = attempt(() => db.createObjectStore('s' + n)); if (r !== 'object') break; } }); db.close(); return [n, r, db.objectStoreNames.length];";
    assert_eq!(run(h, None, stores), r#"[1024,"throws QuotaExceededError",1024]"#);
    let indexes = "let r, n = 0; const db = await opened('many2', 1, (db) => { const s = db.createObjectStore('s'); for (; n < 5000; n++) { r = attempt(() => s.createIndex('s' + n, 'a')); if (r !== 'object') break; } }); db.close(); return [n, r];";
    assert_eq!(run(h, None, indexes), r#"[256,"throws QuotaExceededError"]"#);
    assert_eq!(run(h, None, "return [attempt(() => indexedDB.open('n'.repeat(5000)))]"), r#"["throws QuotaExceededError"]"#);
    // The connections that a script forgets count: only `close` and the end of the document close them.
    let open = "let n = 0, r; for (; n < 5000; n++) { r = attempt(() => indexedDB.open('one')); if (r !== 'object') break; } return [n, r];";
    assert_eq!(run(h, None, open), r#"[1024,"throws QuotaExceededError"]"#);
}

#[test]
fn the_number_of_databases_has_a_limit() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "let n = 0; try { for (; n < 1000; n++) (await opened('d' + n)).close(); } catch (e) { return [n, e.name]; } return n;";
    assert_eq!(run(h, None, code), r#"[256,"QuotaExceededError"]"#);
}

#[test]
fn a_deep_key_needs_no_stack() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const deep = (n) => { let a = []; for (let i = 1; i < n; i++) a = [a]; return a; };
      const loop = []; loop[0] = loop; const wide = [1]; wide.length = 4e9;
      const out = [indexedDB.cmp(deep(2000), deep(1999)), attempt(() => indexedDB.cmp(deep(2001), 1)), attempt(() => indexedDB.cmp(deep(100000), 1)), attempt(() => indexedDB.cmp(loop, 1)), attempt(() => indexedDB.cmp(wide, 1)), attempt(() => indexedDB.cmp('a'.repeat(5 << 20), 1))];
      const db = await opened('deep', 1, (db) => db.createObjectStore('s')); const s = db.transaction('s', 'readwrite').objectStore('s');
      let key = await promised(s.put(1, deep(2000))), n = 0; while (Array.isArray(key)) { key = key[0]; n++; }
      db.close(); return [...out, n];";
    assert_eq!(run(h, None, code), r#"[1,"throws DataError","throws DataError","throws DataError","throws DataError","throws DataError",2000]"#);
}

/// A getter of a key and of a value runs a script in the middle of a call.
#[test]
fn a_getter_that_changes_the_transaction() {
    let h = &mut page(&Databases::new(), &[]);
    let code = "const db = await opened('g', 1, (db) => db.createObjectStore('s')); const out = [];
      const tx = () => db.transaction('s', 'readwrite');
      let t = tx(), s = t.objectStore('s'); const key = [0]; Object.defineProperty(key, 0, { get() { t.abort(); return 1; }, enumerable: true });
      out.push(attempt(() => s.put(1, key)));
      t = tx(); s = t.objectStore('s'); const u = t; out.push(attempt(() => s.put({ get a() { try { u.commit(); } catch (e) { return e.name; } } }, 1)), await promised(s.get(1)));
      t = tx(); s = t.objectStore('s'); out.push(attempt(() => s.put({ get a() { t.abort(); } }, 1)), await ended(t).catch(() => 0));
      t = tx(); s = t.objectStore('s'); out.push(attempt(() => s.get([{ get x() { throw 1; } }])), attempt(() => s.put({ get a() { throw new RangeError(); } }, 1)), attempt(() => s.put(1, 1)));
      db.close(); return out;";
    assert_eq!(
        run(h, None, code),
        r#"["throws TransactionInactiveError","object",{a:"InvalidStateError"},"throws TransactionInactiveError","abort null","throws DataError","throws RangeError","object"]"#
    );
}

/// The time of the scheduler does not grow with the square of the number of the transactions.
#[test]
fn many_transactions_need_little_time() {
    let h = &mut page(&Databases::new(), &[]);
    let start = std::time::Instant::now();
    let code = "const db = await opened('t', 1, (db) => { db.createObjectStore('a'); db.createObjectStore('b'); });
      let last; for (let i = 0; i < 20000; i++) { last = db.transaction(i % 3 ? ['a'] : ['a', 'b'], i % 5 ? 'readonly' : 'readwrite'); if (i % 10 === 0) last.objectStore('a').put(i, i); }
      await ended(last); const n = await promised(db.transaction('a').objectStore('a').count());
      for (let i = 0; i < 20000; i++) { const t = db.transaction('a', 'readwrite'); t.objectStore('a').put(i, -1); if (i % 2) t.abort(); last = t; }
      await ended(last); db.close(); return n;";
    assert_eq!(run(h, None, code), "2000");
    assert!(start.elapsed().as_secs() < 60 || std::env::var_os("GLORIA_GC_STRESS").is_some(), "{:?}", start.elapsed());
}

/// The work of an operation counts as steps of its task.
#[test]
fn the_work_of_an_operation_has_a_limit() {
    let h = &mut page(&Databases::new(), &[]);
    let make = "const db = await opened('w', 1, (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'i'); for (let i = 0; i < 20000; i++) s.put({ i: 1 }, i); }); globalThis.db = db; return 1;";
    assert_eq!(run(h, None, make), "1");
    h.page.set_step_budget(15_000);
    let count = "const tx = db.transaction('s'); tx.objectStore('s').index('i').count(1).onsuccess = () => { globalThis.no = 1; }; return [await ended(tx), globalThis.no];";
    assert_eq!(run(h, None, count), r#"["abort AbortError",undefined]"#);
    h.page.set_step_budget(200_000_000);
    assert_eq!(run(h, None, count), r#"["complete",1]"#);
}

/// A result that waits holds no memory of the page: only the request is in the queue.
#[test]
fn many_reads_of_a_large_store_need_little_memory() {
    // The reads make millions of values, and each one is a safepoint: the stress mode needs hours.
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let databases = Databases::new();
    let h = &mut page(&databases, &[]);
    let code = "const db = await opened('m', 1, (db) => { const s = db.createObjectStore('s'); for (let i = 0; i < 5000; i++) s.put(i, i); });
      const s = db.transaction('s').objectStore('s'); let n = 0, r; for (let i = 0; i < 200; i++) { r = s.getAll(); r.onsuccess = (e) => { n += e.target.result.length; }; }
      await ended(s.transaction); db.close(); return n;";
    assert_eq!(run(h, None, code), "1000000");
    // An upgrade transaction does its reads in the call, and the results have a limit.
    let code = "let error = null; const r = indexedDB.open('m', 2); r.onupgradeneeded = () => { const s = r.transaction.objectStore('s'); for (let i = 0; i < 2000; i++) { const g = s.getAll(); g.onerror = () => { error = error || g.error.name; }; } }; try { await promised(r); } catch (e) { return [error, e.name]; } return 'open';";
    assert_eq!(run(h, None, code), r#"["QuotaExceededError","AbortError"]"#);
}
