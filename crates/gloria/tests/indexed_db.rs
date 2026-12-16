//! IndexedDB in a document. The cases of `idb/cases.js` run in headless Chrome too (`idb/chrome.py`), and
//! `idb/cases.txt` has the lines of Chrome: the order of the events, the exceptions, and the results.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::idb::{Databases, LoadError};
use gloria::navigate::PageEvent;

const A: &str = "http://a.test";

const CODE: &str = concat!(include_str!("idb/cases.js"), "\n", include_str!("idb/driver.js"));

fn page() -> Harness {
    with(&Databases::new())
}

/// A page that uses the databases of a host.
fn with(databases: &Databases) -> Harness {
    let mut h = empty();
    h.page.set_databases(databases.clone());
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><title>doc</title>"));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    h.page.eval(&format!("{CODE}\nvar out = null, caseNames = Object.keys(cases);")).expect("the cases load");
    h
}

/// Runs the page until the variable `out` has a value.
fn wait(h: &mut Harness) -> String {
    for _ in 0..3000 {
        h.page.pump();
        if h.page.eval("out !== null").as_deref() == Ok("true") {
            return h.page.eval("out").expect("out");
        }
        h.clock.advance(2.0);
    }
    panic!("the case did not end: {:?}", h.page.take_log());
}

/// The value of an async function body of the page, as `show` writes it.
fn run(h: &mut Harness, body: &str) -> String {
    h.page.eval(&format!("out = null; (async () => {{ {body} }})().then((v) => {{ out = show(v); }}, (e) => {{ out = 'throws ' + e.name; }}); 0")).unwrap_or_else(|e| panic!("{body}: {e}"));
    wait(h)
}

/// Compares the lines of the cases with the lines of Chrome.
fn compare(mut start: impl FnMut(&str) -> Harness) {
    let expected = include_str!("idb/cases.txt");
    let names: Vec<String> = page().page.eval("caseNames.join()").expect("names").split(',').map(String::from).collect();
    let mut bad = Vec::new();
    for name in &names {
        // Each case has a page, so a failure of one case does not change the next one.
        let got = wait(&mut start(name));
        let want = expected.split("## ").find(|p| p.split('\n').next() == Some(name)).unwrap_or_else(|| panic!("cases.txt has no case {name}"));
        if got.strip_prefix("## ") != Some(want) {
            bad.push(name);
            println!("---- {name}");
            let (got, want): (Vec<_>, Vec<_>) = (got.lines().skip(1).collect(), want.lines().skip(1).collect());
            for i in 0..got.len().max(want.len()) {
                let (g, w) = (got.get(i), want.get(i));
                if g != w {
                    println!("line {i}\n  gloria {g:?}\n  chrome {w:?}");
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {} cases are different: {bad:?}", bad.len(), names.len());
}

#[test]
fn the_cases_give_the_lines_of_chrome() {
    compare(|name| {
        let mut h = page();
        h.page.eval(&format!("runCase('{name}').then((text) => {{ out = text; }}); 0")).expect("the case starts");
        h
    });
}

#[test]
fn the_cases_give_the_same_lines_in_a_worker() {
    compare(|name| {
        let mut h = page();
        h.net.respond("GET", &format!("{A}/w.js"), workers::script(&format!("{CODE}\nrunCase('{name}').then(postMessage);")));
        h.page.eval("new Worker('/w.js').onmessage = (e) => { out = e.data; }; 0").expect("the worker starts");
        h
    });
}

/// The events of the databases that a page gave to its host.
fn changes(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::DatabasesChanged { origin } = e { Some(origin) } else { None }).collect()
}

const FILL: &str = "const db = await opened('keep', 3, (db) => {
  const s = db.createObjectStore('s', { keyPath: 'id', autoIncrement: true });
  s.createIndex('tag', 'tags', { multiEntry: true }); s.createIndex('pair', ['a', 'b'], { unique: true });
  db.createObjectStore('plain').put({ d: new Date(5), b: new Uint8Array([1, 2]).buffer, m: new Map([[1, 'é\\ud800']]) }, [1, 'k', new Date(3)]);
});
const s = db.transaction('s', 'readwrite').objectStore('s');
s.put({ tags: ['x', 'y'], a: 1, b: 2 }); s.put({ tags: ['y'], a: 1, b: 3 }); s.put({ id: 40, tags: 'z' });
await ended(s.transaction);";
const READ: &str = "const db = await opened('keep');
const tx = db.transaction(['s', 'plain'], 'readwrite'), s = tx.objectStore('s');
const other = await promised(tx.objectStore('plain').openCursor());
const out = [db.version, [...db.objectStoreNames], s.keyPath, s.autoIncrement, [...s.indexNames], s.index('tag').multiEntry, s.index('pair').unique, s.index('pair').keyPath,
  await promised(s.getAll()), await promised(s.index('tag').getAllKeys('y')), await promised(s.index('pair').getKey([1, 3])),
  other.key, other.value.d, other.value.b, [...other.value.m][0], await promised(s.put({})), (await indexedDB.databases()).map((d) => d.name + d.version)];
tx.abort(); db.close(); return out;";

#[test]
fn a_host_keeps_the_databases_across_runs() {
    let databases = Databases::new();
    let mut h = with(&databases);
    assert_eq!((databases.origins(), databases.usage(A)), (vec![], 0));
    run(&mut h, FILL);
    assert_eq!(changes(&mut h), [A], "one event for each task of the host, not for each transaction");
    assert_eq!(databases.origins(), [A]);
    assert!(databases.usage(A) > 1000);
    let expected = run(&mut h, READ);
    assert!(expected.ends_with(r#",41,["keep3"]]"#), "{expected}");
    changes(&mut h);
    // The snapshot has no change of a transaction that is not at its end.
    let bytes = databases.snapshot(A);
    let same = run(&mut h, "const db = await opened('keep'); globalThis.s = db.transaction('s', 'readwrite').objectStore('s'); await promised(s.clear()); globalThis.more = () => { s.get(1).onsuccess = more; }; more(); return 1;");
    assert_eq!(same, "1");
    assert_eq!(databases.snapshot(A), bytes);
    assert_eq!(databases.load(A, &bytes), Err(LoadError::InUse));
    // The same bytes in another run.
    let later = Databases::new();
    later.load(A, &bytes).expect("a snapshot");
    assert_eq!(later.snapshot(A), bytes);
    let mut h = with(&later);
    assert_eq!(run(&mut h, READ), expected);
    assert_eq!(changes(&mut h), Vec::<String>::new(), "a transaction that aborts changes nothing");
    // Other origins have other databases.
    assert_eq!(later.usage("http://b.test"), 0);
    assert_eq!(Databases::new().load(A, &Databases::new().snapshot(A)), Ok(()));
}

#[test]
fn a_damaged_snapshot_changes_nothing() {
    let databases = Databases::new();
    let mut h = with(&databases);
    run(&mut h, &format!("{FILL} db.close();"));
    h.page.load_html("", "about:blank");
    let bytes = databases.snapshot(A);
    let used = databases.usage(A);
    assert_eq!(databases.load(A, b""), Err(LoadError::Damaged));
    let mut other = bytes.clone();
    other[8] = 9;
    assert_eq!(databases.load(A, &other), Err(LoadError::Version(9)));
    for end in 0..bytes.len() {
        assert_eq!(databases.load(A, &bytes[..end]), Err(LoadError::Damaged), "{end}");
    }
    let mut seed = 7u32;
    for at in 8..bytes.len() {
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let mut other = bytes.clone();
            other[at] = (seed >> 16) as u8;
            // A change of a character of a value can be valid. A read of such a value must not panic.
            let copy = Databases::new();
            if copy.load(A, &other).is_ok() {
                assert!(copy.load(A, &copy.snapshot(A)).is_ok());
            } else {
                assert_eq!(copy.usage(A), 0);
            }
        }
    }
    databases.set_quota(1000);
    assert_eq!(databases.load(A, &bytes), Err(LoadError::TooLarge));
    assert_eq!((databases.usage(A), databases.snapshot(A) == bytes), (used, true));
}

/// A host can load bytes whose text is not a structured clone. The request gets an error, and the page lives.
#[test]
fn a_value_that_is_damaged_gives_an_error() {
    let databases = Databases::new();
    let mut h = with(&databases);
    run(&mut h, "const db = await opened('d', 1, (db) => db.createObjectStore('s').put({ name: 1 }, 1)); db.close();");
    let mut bytes = databases.snapshot(A);
    let at = bytes.windows(6).position(|w| w == b"Object").expect("the text of the value");
    bytes[at] = b'Q';
    databases.load(A, &bytes).expect("the text has the form of a value");
    let got = run(&mut h, "const db = await opened('d'); const tx = db.transaction('s'); const r = tx.objectStore('s').get(1); return [await ended(tx), r.error.name, r.error instanceof DOMException];");
    assert_eq!(got, r#"["abort DataError","DataError",true]"#);
}

/// Pumps the pages of a host until no event of a database waits.
fn both(a: &mut Harness, b: &mut Harness) {
    for _ in 0..50 {
        for h in [&mut *a, &mut *b] {
            h.page.pump();
            h.clock.advance(1.0);
        }
        if !a.page.has_database_events() && !b.page.has_database_events() {
            return;
        }
    }
    panic!("the pages did not come to rest");
}

const LOG: &str = "var seen = [], conn; const note = (text) => () => { seen.push(text); };
const start = (version) => { const r = indexedDB.open('shared', version); for (const k of ['blocked', 'upgradeneeded', 'success', 'error']) r.addEventListener(k, () => { seen.push(k); if (k === 'success') conn = r.result; if (k === 'upgradeneeded' && !r.result.objectStoreNames.length) r.result.createObjectStore('s'); }); r.addEventListener('success', () => conn.addEventListener('versionchange', note('versionchange'))); };
const take = () => { const t = seen.join(); seen = []; return t; }; 0";

#[test]
fn two_pages_share_the_databases_of_a_host() {
    let databases = Databases::new();
    let (mut a, mut b) = (with(&databases), with(&databases));
    let take = |h: &mut Harness| h.page.eval("take()").expect("take");
    for h in [&mut a, &mut b] {
        h.page.eval(LOG).expect("the functions");
    }
    a.page.eval("start(1)").expect("open");
    both(&mut a, &mut b);
    assert_eq!(take(&mut a), "upgradeneeded,success");
    b.page.eval("start(2)").expect("open");
    both(&mut a, &mut b);
    assert_eq!((take(&mut a), take(&mut b)), ("versionchange".into(), "blocked".into()));
    a.page.eval("conn.close()").expect("close");
    both(&mut a, &mut b);
    assert_eq!(take(&mut b), "upgradeneeded,success");
    // A transaction of one page waits for the transaction of the other page.
    a.page.eval("start(2)").expect("open");
    both(&mut a, &mut b);
    take(&mut a);
    b.page.eval("var tx = conn.transaction('s', 'readwrite'); tx.objectStore('s').put('b', 1); var go = () => { if (!window.stop2) tx.objectStore('s').get(1).onsuccess = go; }; go(); 0").expect("a transaction");
    a.page.eval("conn.transaction('s').objectStore('s').get(1).onsuccess = (e) => { seen.push('got ' + e.target.result); }; 0").expect("a transaction");
    for _ in 0..3 {
        a.page.pump();
        b.page.pump();
    }
    assert_eq!(take(&mut a), "");
    b.page.eval("window.stop2 = true").expect("stop");
    both(&mut a, &mut b);
    assert_eq!(take(&mut a), "got b");
    // A page that goes away ends its transactions and its connections.
    b.page.eval("window.stop2 = false; tx = conn.transaction('s', 'readwrite'); tx.objectStore('s').put('never', 1); go(); 0").expect("a transaction");
    b.page.pump();
    a.page.eval("conn.transaction('s').objectStore('s').get(1).onsuccess = (e) => { seen.push('got ' + e.target.result); }; start(3); 0").expect("a transaction");
    a.page.pump();
    drop(b);
    for _ in 0..5 {
        a.page.pump();
    }
    assert_eq!(take(&mut a), "versionchange,got b,blocked");
    a.page.eval("conn.close()").expect("close");
    a.page.pump();
    assert_eq!(take(&mut a), "upgradeneeded,success");
}

#[test]
fn a_document_that_goes_away_ends_its_transactions() {
    let databases = Databases::new();
    let mut h = with(&databases);
    run(&mut h, "const db = await opened('n', 1, (db) => db.createObjectStore('s')); const s = db.transaction('s', 'readwrite').objectStore('s'); s.put(1, 1); const more = () => { s.get(1).onsuccess = more; }; more(); await promised(s.put(2, 2)); indexedDB.open('n', 2);");
    h.page.eval("indexedDB.open('half', 1); 0").expect("a request");
    h.page.load_html("<!doctype html><title>next</title>", &format!("{A}/"));
    h.settle();
    h.page.eval(&format!("{CODE}\nvar out = null; 0")).expect("the cases load");
    assert_eq!(run(&mut h, "const db = await opened('n', 2); return [await promised(db.transaction('s').objectStore('s').count()), (await indexedDB.databases()).length];"), "[0,1]");
    // An open request of an unloaded document makes no database.
    assert_eq!(databases.origins(), [A]);
}

#[test]
fn the_host_removes_the_databases_of_an_origin() {
    let databases = Databases::new();
    let mut h = with(&databases);
    run(&mut h, "globalThis.lines = []; const log = (t) => lines.push(t);
      const db = await opened('r', 1, (db) => db.createObjectStore('s').put(1, 1)); db.onclose = () => log('close'); db.onversionchange = () => log('versionchange');
      const tx = db.transaction('s'); tx.onabort = () => log('abort ' + tx.error.name); const s = tx.objectStore('s'); const more = () => { const r = s.get(1); r.onsuccess = more; r.onerror = () => log(r.error.name); }; more(); globalThis.db = db;");
    databases.remove(A);
    assert_eq!((databases.origins(), databases.usage(A)), (vec![], 0));
    assert_eq!(
        run(&mut h, "await wait(20); lines.push(attempt(() => db.transaction('s')), (await indexedDB.databases()).length); (await opened('r', 1, () => lines.push('new'))).close(); return lines;"),
        r#"["AbortError","abort AbortError","close","throws InvalidStateError",0,"new"]"#
    );
}
