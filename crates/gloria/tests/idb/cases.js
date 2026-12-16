// The cases of IndexedDB that run in Gloria and in Chrome (`chrome.py` of this directory). Each case is an async
// function that gets `log` and the name of a database of its own. `cases.txt` has the lines of Chrome.
'use strict';

const cases = {};
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
// The name of the exception of a call, or its result.
const attempt = (f) => {
  try { const v = f(); return v === undefined ? 'undefined' : typeof v === 'object' && v !== null ? 'object' : String(v); } catch (e) { return 'throws ' + e.name; }
};
const promised = (request) => new Promise((done, fail) => {
  request.onsuccess = () => done(request.result);
  request.onerror = (e) => { e.preventDefault(); e.stopPropagation(); fail(request.error); };
});
const ended = (tx) => new Promise((done) => {
  tx.addEventListener('complete', () => done('complete'));
  tx.addEventListener('abort', () => done('abort ' + (tx.error && tx.error.name)));
});
const opened = (name, version, upgrade) => new Promise((done, fail) => {
  const request = indexedDB.open(name, version);
  request.onupgradeneeded = (e) => upgrade && upgrade(request.result, request.transaction, e);
  request.onsuccess = () => done(request.result);
  request.onerror = () => fail(request.error);
});
const removed = (name) => promised(indexedDB.deleteDatabase(name));
// The keys and the values of a cursor walk.
const walk = (source, range, direction, keyOnly) => new Promise((done, fail) => {
  const out = [];
  const request = keyOnly ? source.openKeyCursor(range, direction) : source.openCursor(range, direction);
  request.onerror = () => fail(request.error);
  request.onsuccess = () => {
    const c = request.result;
    if (c === null) return done(out);
    out.push(keyOnly ? [c.key, c.primaryKey] : [c.key, c.primaryKey, c.value]);
    c.continue();
  };
});
const listen = (log, target, tag, kinds) => { for (const kind of kinds) target.addEventListener(kind, () => log(`${tag} ${kind}`)); };
const names = (list) => [...list].join(',');

cases.the_events_of_a_new_database = async (log, name) => {
  const request = indexedDB.open(name, 3);
  log(request.readyState, request instanceof IDBOpenDBRequest, request.transaction, request.source, attempt(() => request.result), attempt(() => request.error));
  let tx;
  await new Promise((done) => {
    request.onupgradeneeded = (e) => {
      tx = request.transaction;
      log('upgradeneeded', e instanceof IDBVersionChangeEvent, e.oldVersion, e.newVersion, e.bubbles, e.cancelable, e.target === request, request.readyState, request.result.version);
      log(tx.mode, names(tx.objectStoreNames), tx.db === request.result, tx.error, request.error);
      const store = request.result.createObjectStore('s', { keyPath: 'id' });
      log(names(tx.objectStoreNames), names(request.result.objectStoreNames), store.transaction === tx);
      listen(log, tx, 'tx', ['complete', 'abort', 'error']);
      store.put({ id: 1 }).onsuccess = (e) => { log('put success', e.target.result, e.bubbles, e.cancelable, e.type); };
      tx.oncomplete = () => log('in complete', request.transaction, request.readyState, request.result.version);
      Promise.resolve().then(() => log('microtask', attempt(() => store.count())));
    };
    request.onsuccess = (e) => { log('success', e.bubbles, e.cancelable, request.transaction, request.result.version, e instanceof IDBVersionChangeEvent); done(); };
  });
  log(attempt(() => tx.objectStore('s')), attempt(() => tx.abort()), attempt(() => tx.commit()));
  request.result.close();
};

cases.the_events_of_requests_and_the_microtasks = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const tx = db.transaction('s', 'readwrite');
  const store = tx.objectStore('s');
  const a = store.put(1, 'a');
  log(a.readyState, a.transaction === tx, a.source === store, attempt(() => a.result), attempt(() => a.error), a instanceof IDBOpenDBRequest);
  for (const n of [1, 2]) a.addEventListener('success', () => {
    log('listener ' + n, a.result, a.error);
    Promise.resolve().then(() => { log('microtask of ' + n); if (n === 1) store.get('a').onsuccess = (e) => log('get of the microtask', e.target.result); });
  });
  const b = store.get('b');
  b.onsuccess = () => log('b', b.result);
  listen(log, tx, 'tx', ['complete', 'success']);
  tx.addEventListener('success', (e) => log('capture tx', e.target === a), true);
  db.addEventListener('success', (e) => log('capture db', e.eventPhase), true);
  db.addEventListener('complete', () => log('db complete'));
  Promise.resolve().then(() => log('microtask of the task', attempt(() => store.get(1))));
  setTimeout(() => log('timer', attempt(() => store.get(1))), 200);
  log(await ended(tx));
  await wait(300);
  log(attempt(() => store.get(1)), attempt(() => tx.objectStore('s')), attempt(() => tx.abort()));
  db.close();
};

cases.a_transaction_is_active_only_in_its_task = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const idle = db.transaction('s');
  // The standard does not give the order of the end of `idle` and of the requests of `tx`.
  const idleEnd = ended(idle);
  const tx = db.transaction('s');
  const store = tx.objectStore('s');
  let more = 3;
  const again = () => { store.get(1).onsuccess = () => { log('get', more); if (--more > 0) again(); }; };
  again();
  await Promise.resolve();
  log('after await', attempt(() => store.get(2)));
  log(await ended(tx), await idleEnd);
  const other = db.transaction('s').objectStore('s');
  await new Promise((done) => { const c = new MessageChannel(); c.port1.onmessage = done; c.port2.postMessage(1); });
  log('a later task', attempt(() => other.get(1)));
  // A listener that makes a transaction: the next listener cannot use it.
  let made;
  const target = new EventTarget();
  const req = db.transaction('s').objectStore('s').get(0);
  req.addEventListener('success', () => { made = db.transaction('s'); log('made', attempt(() => made.objectStore('s').get(0))); });
  req.addEventListener('success', () => log('next listener', attempt(() => made.objectStore('s').get(0)), attempt(() => req.transaction.objectStore('s').get(0))));
  await wait(50);
  db.close();
};

cases.an_exception_in_a_listener_aborts = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s').put('old', 1));
  const tx = db.transaction('s', 'readwrite');
  const store = tx.objectStore('s');
  const seen = [];
  const onerror = (e) => { seen.push(e.message.includes('from the listener')); e.preventDefault(); };
  addEventListener('error', onerror);
  const a = store.put('new', 1), b = store.put('more', 2);
  a.onsuccess = () => { log('a'); Promise.resolve().then(() => log('microtask', attempt(() => store.get(1)))); throw new Error('from the listener'); };
  a.addEventListener('success', () => log('second listener of a', attempt(() => store.get(1))));
  b.onsuccess = () => log('b success');
  b.onerror = (e) => { log('b error', b.error.name, tx.error.name, e.bubbles, e.cancelable, attempt(() => b.result)); };
  listen(log, tx, 'tx', ['complete', 'abort', 'error']);
  listen(log, db, 'db', ['abort', 'error']);
  log(await ended(tx));
  await wait(10);
  removeEventListener('error', onerror);
  log(seen, tx.error instanceof DOMException, await promised(db.transaction('s').objectStore('s').getAll()));
  db.close();
};

cases.the_error_events = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s').add('old', 1));
  listen(log, db, 'db', ['abort', 'error']);
  for (const [prevent, key] of [[true, 2], [false, 12]]) {
    const tx = db.transaction('s', 'readwrite');
    listen(log, tx, 'tx', ['complete', 'abort', 'error']);
    const store = tx.objectStore('s');
    store.add('second', key);
    const bad = store.add('again', 1);
    bad.onerror = (e) => { log('error', bad.error.name, attempt(() => bad.result), tx.error, e.bubbles, e.cancelable, attempt(() => store.get(1))); if (prevent) e.preventDefault(); };
    const next = store.put('third', key + 1);
    next.onsuccess = () => log('next success');
    next.onerror = () => log('next error', next.error.name, tx.error.name);
    log(await ended(tx), tx.error && tx.error.name);
    log(await promised(db.transaction('s').objectStore('s').getAllKeys()));
  }
  // `stopPropagation` does not stop the abort.
  const tx = db.transaction('s', 'readwrite');
  tx.objectStore('s').add('x', 1).onerror = (e) => e.stopPropagation();
  log(await ended(tx));
  db.close();
};

cases.abort_rolls_back = async (log, name) => {
  const db = await opened(name, 1, (db) => {
    const s = db.createObjectStore('s', { autoIncrement: true });
    s.createIndex('i', 'v');
    s.add({ v: 'a' }); s.add({ v: 'b' }); s.add({ v: 'c' });
    db.createObjectStore('t').put('kept', 'k');
  });
  const tx = db.transaction(['s', 't'], 'readwrite');
  const s = tx.objectStore('s'), t = tx.objectStore('t');
  s.put({ v: 'changed' }, 1); s.put({ v: 'changed again' }, 1); s.delete(2); s.add({ v: 'd' }); t.clear(); t.put('new', 'n');
  log(await promised(s.index('i').getAllKeys()), await promised(t.getAllKeys()));
  s.clear(); s.put({ v: 'after clear' }, 3);
  const last = s.count();
  last.onsuccess = () => { log('count', last.result); const pending = s.get(1); pending.onerror = (e) => log('pending', pending.error.name, pending.readyState, e.eventPhase); tx.abort(); log('aborted', pending.readyState, attempt(() => tx.abort()), attempt(() => s.get(1)), tx.error); };
  listen(log, tx, 'tx', ['error', 'abort']);
  log(await ended(tx));
  const now = db.transaction(['s', 't'], 'readwrite');
  log(await walk(now.objectStore('s')), await walk(now.objectStore('s').index('i'), null, 'next', true), await promised(now.objectStore('t').getAll()));
  log(await promised(now.objectStore('s').add({ v: 'e' })));
  db.close();
};

cases.transactions_wait_for_their_scope = async (log, name) => {
  const db = await opened(name, 1, (db) => { db.createObjectStore('a'); db.createObjectStore('b'); });
  const run = (tag, scope, mode, work) => { const tx = db.transaction(scope, mode); tx.oncomplete = () => log(tag + ' complete'); if (work) work(tx); return ended(tx); };
  const all = [
    run('w1', 'a', 'readwrite', (tx) => { tx.objectStore('a').put(1, 'x').onsuccess = () => { log('w1 put'); tx.objectStore('a').put(2, 'x').onsuccess = () => log('w1 put again'); }; }),
    run('r1', 'a', 'readonly', (tx) => { tx.objectStore('a').get('x').onsuccess = (e) => log('r1', e.target.result); }),
    run('empty', 'a', 'readwrite'),
    run('w2', ['a', 'b'], 'readwrite', (tx) => { tx.objectStore('b').put(1, 'x').onsuccess = () => { log('w2'); tx.objectStore('a').put(3, 'x'); }; }),
    run('r2', 'a', 'readonly', (tx) => { tx.objectStore('a').get('x').onsuccess = (e) => log('r2', e.target.result); }),
    run('r3', 'a', 'readonly', (tx) => { tx.objectStore('a').get('x').onsuccess = (e) => log('r3', e.target.result); }),
  ];
  await Promise.all(all);
  db.close();
};

cases.commit_ends_a_transaction = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const tx = db.transaction('s', 'readwrite', { durability: 'relaxed' });
  const store = tx.objectStore('s');
  log(tx.durability, db.transaction('s').durability, attempt(() => db.transaction('s', 'readonly', { durability: 'hard' })), attempt(() => db.transaction('s', 'readonly', { durability: 'much' })));
  const a = store.put(1, 1);
  a.onsuccess = () => log('a', attempt(() => store.get(1)), attempt(() => tx.abort()));
  listen(log, tx, 'tx', ['complete', 'abort']);
  tx.commit();
  log(attempt(() => store.put(2, 2)), attempt(() => tx.commit()), attempt(() => tx.objectStore('s')));
  log(await ended(tx));
  log(await promised(db.transaction('s').objectStore('s').getAllKeys()));
  const two = db.transaction('s', 'readwrite');
  two.objectStore('s').add(1, 1);
  two.commit();
  log(await ended(two));
  db.close();
};

cases.versionchange_and_blocked = async (log, name) => {
  const first = await opened(name, 1, (db) => db.createObjectStore('s'));
  first.onversionchange = (e) => { log('first versionchange', e.oldVersion, e.newVersion, e.bubbles, e.cancelable, e instanceof IDBVersionChangeEvent, e.target === first); first.close(); };
  const second = await opened(name);
  log('version', second.version);
  second.onversionchange = (e) => { log('second versionchange', e.oldVersion, e.newVersion); setTimeout(() => { log('close'); second.close(); }, 50); };
  const up = indexedDB.open(name, 2);
  const after = indexedDB.open(name);
  after.onsuccess = () => { log('after', after.result.version); after.result.close(); };
  up.onblocked = (e) => log('blocked', e.oldVersion, e.newVersion, e instanceof IDBVersionChangeEvent, up.readyState);
  up.onupgradeneeded = (e) => log('upgradeneeded', e.oldVersion, e.newVersion);
  const db = await new Promise((done) => { up.onsuccess = () => { log('success'); done(up.result); }; });
  let reason;
  await promised(indexedDB.open(name, 1)).catch((e) => { reason = e.name; });
  log(reason);
  db.onversionchange = (e) => { log('versionchange of delete', e.oldVersion, e.newVersion); };
  const del = indexedDB.deleteDatabase(name);
  del.onblocked = (e) => { log('delete blocked', e.oldVersion, e.newVersion); db.close(); };
  await new Promise((done) => { del.onsuccess = (e) => { log('deleted', del.result, e instanceof IDBVersionChangeEvent, e.oldVersion, e.newVersion, e.type); done(); }; });
  const none = indexedDB.deleteDatabase(name);
  await new Promise((done) => { none.onsuccess = (e) => { log('deleted nothing', none.result, e.oldVersion, e.newVersion); done(); }; });
};

cases.a_connection_closes_after_its_transactions = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const tx = db.transaction('s', 'readwrite');
  tx.objectStore('s').put(1, 1).onsuccess = () => { log('put'); tx.objectStore('s').put(2, 2).onsuccess = () => log('put 2'); };
  tx.oncomplete = () => log('complete');
  db.onversionchange = () => log('versionchange must not come');
  db.close();
  log(attempt(() => db.transaction('s')), attempt(() => db.close()), names(db.objectStoreNames));
  await removed(name);
  log('removed');
};

cases.an_upgrade_that_aborts = async (log, name) => {
  const db1 = await opened(name, 1, (db) => { db.createObjectStore('old').createIndex('i', 'v'); db.createObjectStore('gone').put('v', 'k'); });
  db1.close();
  const request = indexedDB.open(name, 2);
  let db, fresh, old, index, made;
  request.onupgradeneeded = () => {
    db = request.result;
    const tx = request.transaction;
    old = tx.objectStore('old');
    index = old.index('i');
    fresh = db.createObjectStore('fresh');
    made = old.createIndex('made', 'w');
    fresh.put(1, 1);
    old.name = 'renamed'; index.name = 'j';
    db.deleteObjectStore('gone');
    log(names(db.objectStoreNames), names(old.indexNames), db.version, names(tx.objectStoreNames));
    listen(log, tx, 'tx', ['complete', 'abort']);
    listen(log, db, 'db', ['abort']);
    tx.abort();
    log('after abort', names(db.objectStoreNames), db.version, old.name, index.name, fresh.name, names(old.indexNames), names(tx.objectStoreNames));
  };
  request.onsuccess = () => log('success');
  await new Promise((done) => { request.onerror = (e) => { log('error', request.error.name, attempt(() => request.result), request.transaction, e.bubbles); done(); }; });
  log(db.version, names(db.objectStoreNames), attempt(() => db.transaction('old')), attempt(() => fresh.name), attempt(() => fresh.get(1)), attempt(() => made.get(1)), names(fresh.indexNames));
  log((await indexedDB.databases()).filter((d) => d.name === name).map((d) => [d.name === name, d.version]));
  const again = await opened(name);
  const tx = again.transaction(['old', 'gone']);
  log(again.version, names(again.objectStoreNames), names(tx.objectStore('old').indexNames), await promised(tx.objectStore('gone').getAllKeys()));
  again.close();
  // An exception in `upgradeneeded`, and a close in it.
  const thrown = indexedDB.open(name + 'x', 1);
  const quiet = (e) => e.preventDefault();
  addEventListener('error', quiet);
  thrown.onupgradeneeded = () => { listen(log, thrown.transaction, 'tx', ['complete', 'abort']); throw new Error('x'); };
  await new Promise((done) => { thrown.onsuccess = done; thrown.onerror = () => { log('thrown', thrown.error.name); done(); }; });
  removeEventListener('error', quiet);
  const closed = indexedDB.open(name + 'y', 1);
  closed.onupgradeneeded = () => { listen(log, closed.transaction, 'tx', ['complete', 'abort']); closed.result.createObjectStore('s'); closed.result.close(); };
  await new Promise((done) => { closed.onsuccess = () => { log('success'); done(); }; closed.onerror = () => { log('closed', closed.error.name); done(); }; });
  log((await indexedDB.databases()).filter((d) => d.name.startsWith(name)).map((d) => [d.name.slice(name.length), d.version]));
};

cases.keys_and_their_order = async (log) => {
  const cmp = (a, b) => attempt(() => indexedDB.cmp(a, b));
  const order = [-Infinity, -1.5, 0, 5e-324, 1, Infinity, new Date(-1), new Date(0), '', '\0', 'a', 'a\0', 'aa', 'b', '\x7f', '\x80', 'é', '䀀', '\ud800', '𐀀', '￿',
    new Uint8Array([]), new Uint8Array([0]), new Uint8Array([0, 0]), new Uint8Array([0, 1]), new Uint8Array([1]), new Uint8Array([255]), [], [-Infinity], [1], [1, 1], [1, 'a'], [2], ['a'], [new Uint8Array([1])], [[]], [[], 1], [[1]]];
  log(order.every((a, i) => order.every((b, j) => indexedDB.cmp(a, b) === Math.sign(i - j))) ? 'the order is correct' : order.flatMap((a, i) => order.map((b, j) => (indexedDB.cmp(a, b) === Math.sign(i - j) ? '' : `${i},${j}`))).filter((x) => x).join(' '));
  log(cmp(0, -0), cmp(new Uint8Array([1, 2]), new Uint16Array([0x201])), cmp(new Uint8Array([1, 2]).buffer, new DataView(new Uint8Array([0, 1, 2]).buffer, 1)));
  const cycle = []; cycle.push(cycle);
  const shared = [1];
  const holes = [1, , 2];
  const gone = new Uint8Array(4); structuredClone(gone, { transfer: [gone.buffer] });
  const bad = [NaN, new Date(NaN), undefined, null, true, {}, () => 1, /x/, 1n, Symbol('x'), new String('a'), new Number(1), [NaN], [1, undefined], cycle, holes, gone, { length: 0 }, new Set(), globalThis, new Proxy([], {})];
  log(bad.map((k) => cmp(k, 1)).join());
  log(cmp([shared, shared], [[1], [1]]), attempt(() => indexedDB.cmp(1)), attempt(() => indexedDB.cmp()), cmp(Object.assign([1], { x: {} }), [1]));
  const getter = [1]; Object.defineProperty(getter, 0, { get() { throw new RangeError('x'); } });
  const good = [1]; Object.defineProperty(good, 0, { get() { return 7; } });
  log(cmp(getter, 1), cmp(good, [7]));
  let deep = []; for (let i = 0; i < 100; i++) deep = [deep];
  log(cmp(deep, deep), cmp(deep, [deep]));
};

cases.key_paths = async (log, name) => {
  const db = await opened(name, 1, (db) => {
    const t = (path, extra) => attempt(() => db.createObjectStore('p' + JSON.stringify(path) + JSON.stringify(extra || ''), { keyPath: path, ...extra }));
    log(['', 'a', 'a.b', '$_.é', 'a b', '1', 'a.', '.a', 'a..b', 'a,b', ' ', [], ['a'], ['a', ''], ['a', 'b.c'], [['a']], null, undefined, 5, {}].map((p) => t(p)).join());
    log([['', { autoIncrement: true }], [['a'], { autoIncrement: true }], ['a', { autoIncrement: true }], [[], { autoIncrement: true }]].map(([p, x]) => t(p, x)).join());
  });
  const all = db.transaction(db.objectStoreNames, 'readwrite');
  const store = (path) => all.objectStore('p' + JSON.stringify(path) + '""');
  log(store('a').keyPath, store(['a', 'b.c']).keyPath, store(['a']).keyPath === store(['a']).keyPath, store('').keyPath === '', all.objectStore('pnull""').keyPath, all.objectStore('p"a"{"autoIncrement":true}').autoIncrement);
  const put = async (s, ...args) => { try { return await promised(s.put(...args)); } catch (e) { return 'throws ' + e.name; } };
  log(await put(store(''), 'text'), await put(store(''), 5), await put(store(''), {}), await put(store(''), [1]), await put(store(''), new Date(7)));
  log(await put(store('a'), { a: 1 }), await put(store('a'), { a: 1 }, 1), await put(store('a'), { b: 1 }), await put(store('a'), 'text'), await put(store('a'), { a: null }), await put(store('a'), 5), await put(store('a'), null));
  log(await put(store('a.b'), { a: { b: [1, 'x'] } }), await put(store('a.b'), { a: 1 }), await put(store('a.b'), { a: null }), await put(store('a.b'), {}));
  log(await put(store(['a', 'b.c']), { a: 1, b: { c: 'x' } }), await put(store(['a', 'b.c']), { a: 1 }), await put(store(['a']), { a: [1] }), await put(store(['a']), { a: {} }));
  const free = db.transaction(db.objectStoreNames, 'readwrite').objectStore('pnull""');
  log(await put(free, 1), await put(free, 1, NaN), await put(free, 1, 2), attempt(() => free.put()), attempt(() => free.put(1, undefined)));
  db.close();
  const db2 = await opened(name, 2, (db) => { for (const p of ['length', 'a.length', 'size', 'type', 'name', 'lastModified', 'toString', 'a.0', '__proto__', 'constructor']) attempt(() => db.createObjectStore(p, { keyPath: p })); });
  const tx = db2.transaction(db2.objectStoreNames, 'readwrite');
  const p = (s, v) => put(tx.objectStore(s), v);
  log(await p('length', 'four'), await p('length', [1, 2]), await p('length', { length: 'own' }), await p('a.length', { a: 'xyz' }), await p('a.length', { a: new String('xyz') }));
  log(await p('size', new Blob(['12345'])), await p('type', new Blob(['1'], { type: 'text/css' })), await p('name', new File(['1'], 'f.txt')), await p('lastModified', new File(['1'], 'f', { lastModified: 9 })), await p('size', new Map([[1, 2]])));
  log(await p('toString', {}), await p('constructor', { constructor: 3 }), await p('a.length', { a: { length: 2 } }), await p('length', new Uint8Array(3)));
  // A getter runs one time, in the clone.
  let runs = 0;
  log(await p('length', { get length() { return ++runs; } }), runs);
  db2.close();
};

cases.key_generators = async (log, name) => {
  const db = await opened(name, 1, (db) => {
    db.createObjectStore('out', { autoIncrement: true });
    const named = db.createObjectStore('in', { autoIncrement: true, keyPath: 'id' }); named.createIndex('u', 'u', { unique: true });
    db.createObjectStore('deep', { autoIncrement: true, keyPath: 'a.b.id' });
    db.createObjectStore('full', { autoIncrement: true });
  });
  const tx = db.transaction(db.objectStoreNames, 'readwrite');
  const s = (n) => tx.objectStore(n);
  const put = async (store, ...args) => { try { return await promised(s(store).add(...args)); } catch (e) { return 'throws ' + e.name; } };
  log(await put('out', 'a'), await put('out', 'b', 10), await put('out', 'c'), await put('out', 'd', 5.5), await put('out', 'e'), await put('out', 'f', 20.9), await put('out', 'g'), await put('out', 'h', 'text'), await put('out', 'i', new Date(1e3)), await put('out', 'j', [100]), await put('out', 'k', -50), await put('out', 'l'));
  log(await put('in', { v: 1 }), await put('in', { v: 2, id: 7 }), await put('in', { v: 3 }), await put('in', 5), await put('in', [1]), await put('in', { id: {} }), await put('in', { id: undefined }), await put('in', { v: 1 }, 3), await put('in', { id: 'x' }));
  log(await walk(s('in')));
  log(await put('deep', {}), await put('deep', { a: {} }), await put('deep', { a: { b: { c: 1 } } }), await put('deep', { a: 1 }), await put('deep', { a: { b: 'x' } }), await put('deep', { a: { b: { id: 50 } } }), await put('deep', { a: { b: null } }));
  log(await walk(s('deep')));
  log(await put('full', 'a', 2 ** 53 - 1), await put('full', 'b'), await put('full', 'c'), await put('full', 'd', 3), await put('full', 'e'));
  log(await put('out', 'z', Infinity), await put('out', 'y'));
  const value = { v: 1 };
  log(await put('in', value), value.id);
  log(await put('in', { u: 1 }), await put('in', { u: 1 }), await put('in', { v: 'after the error' }));
  db.close();
};

cases.indexes = async (log, name) => {
  const db = await opened(name, 1, (db) => {
    const s = db.createObjectStore('s', { keyPath: 'id' });
    log([['v', 'v'], ['u', 'u', { unique: true }], ['m', 'm', { multiEntry: true }], ['um', 'um', { multiEntry: true, unique: true }], ['pair', ['v', 'w']], ['bad', 'a b'], ['v', 'x'], ['multi', ['a', 'b'], { multiEntry: true }]].map(([n, p, o]) => attempt(() => s.createIndex(n, p, o))).join());
    const v = s.index('v');
    log(names(s.indexNames), v.name, v.keyPath, v.unique, v.multiEntry, v.objectStore === s, s.index('v') === v, s.index('pair').keyPath, s.index('pair').keyPath === s.index('pair').keyPath, s.index('um').multiEntry, s.index('u').unique);
  });
  let tx = db.transaction('s', 'readwrite');
  let s = tx.objectStore('s');
  const put = async (v, f = 'put') => { try { return await promised(s[f](v)); } catch (e) { return 'throws ' + e.name; } };
  log(await put({ id: 1, v: 'b', w: 1, m: [1, 2, 2, NaN, 'x'] }), await put({ id: 2, v: 'a', u: 5, m: 1 }), await put({ id: 3, v: 'a', w: 2, u: 6, m: [] }), await put({ id: 4, v: 'b', w: 0, u: 5 }), await put({ id: 5, v: null, m: [[1]], um: [1, 2] }), await put({ id: 6, um: [3, 2] }), await put({ id: 5, um: [2, 4] }), await put({ id: 2, v: 'c', u: 5, m: 1 }));
  log(await walk(s, null, 'next', true));
  for (const n of ['v', 'u', 'm', 'um', 'pair']) log(n, await walk(s.index(n), null, 'next', true));
  const v = s.index('v');
  log(await promised(v.get('a')), await promised(v.getKey('b')), await promised(v.get('none')), await promised(v.getKey('none')), await promised(v.count('a')), await promised(v.count()), await promised(v.getAllKeys()), await promised(v.getAll('a')), await promised(v.getAllKeys(IDBKeyRange.lowerBound('b'), 1)));
  await put({ id: 7, v: 'a' }); await put({ id: 8, v: 'a' }); await put({ id: 9, v: 'b' });
  for (const d of ['next', 'nextunique', 'prev', 'prevunique']) log(d, await walk(v, null, d, true), await walk(v, IDBKeyRange.bound('a', 'b', true), d, true));
  log(await walk(v, 'c'));
  await promised(s.delete(IDBKeyRange.lowerBound(7)));
  log(await walk(v, null, 'next', true));
  await promised(s.clear());
  log(await promised(v.count()), await promised(s.index('m').getAllKeys()));
  log(attempt(() => s.index('none')), attempt(() => v.get()), attempt(() => v.get(undefined)), attempt(() => v.get({})), attempt(() => v.count(null)), attempt(() => v.getAll(undefined)), attempt(() => s.createIndex('x', 'x')));
  db.close();
};

cases.an_index_for_existing_records = async (log, name) => {
  const db = await opened(name, 1, (db) => { const s = db.createObjectStore('s'); s.put({ a: 1, b: [1, 2] }, 'x'); s.put({ a: 1, b: [2, 3] }, 'y'); s.put({ b: 'z' }, 'z'); });
  db.close();
  const two = await opened(name, 2, (db, tx) => {
    const s = tx.objectStore('s');
    s.put({ a: 3 }, 'w');
    const i = s.createIndex('a', 'a'); s.createIndex('b', 'b', { multiEntry: true });
    s.put({ a: 0 }, 'v');
    i.getAllKeys().onsuccess = (e) => log('keys', e.target.result);
    s.index('b').getAllKeys().onsuccess = (e) => log('b keys', e.target.result);
    s.deleteIndex('a');
    log(attempt(() => i.get(1)), attempt(() => s.index('a')), attempt(() => s.deleteIndex('a')), i.name);
    s.createIndex('a', 'b').count().onsuccess = (e) => log('count', e.target.result);
  });
  two.close();
  const request = indexedDB.open(name, 3);
  request.onupgradeneeded = () => {
    const tx = request.transaction, s = tx.objectStore('s');
    listen(log, tx, 'tx', ['complete', 'abort', 'error']);
    s.createIndex('u', 'a', { unique: true });
    const after = s.count();
    after.onsuccess = () => log('after success'); after.onerror = () => log('after error', after.error.name);
    tx.addEventListener('abort', () => log(tx.error.name));
  };
  await new Promise((done) => { request.onsuccess = () => { log('success'); done(); }; request.onerror = () => { log('error', request.error.name); done(); }; });
};

cases.cursors = async (log, name) => {
  const db = await opened(name, 1, (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'v'); for (let i = 1; i <= 9; i++) s.put({ v: i % 3 }, i); db.createObjectStore('in', { keyPath: 'id' }).put({ id: 1 }); });
  const tx = db.transaction(['s', 'in'], 'readwrite');
  const s = tx.objectStore('s'), i = s.index('i');
  const request = s.openCursor(IDBKeyRange.lowerBound(2));
  const next = () => new Promise((done) => { request.onsuccess = () => done(request.result); });
  let c = await next();
  const same = c;
  log(c instanceof IDBCursorWithValue, c.key, c.primaryKey, c.value, c.direction, c.source === s, c.request === request, request.source === s);
  c.value.mark = 1;
  log(c.value.mark, c.value === c.value);
  log(attempt(() => c.continue(2)), attempt(() => c.continue(1)), attempt(() => c.continue({})), attempt(() => c.advance(0)), attempt(() => c.advance(-1)), attempt(() => c.continuePrimaryKey(3, 3)));
  c.continue(4);
  log(request.readyState, attempt(() => request.result), attempt(() => c.continue()), attempt(() => c.advance(1)), attempt(() => c.update(1)), attempt(() => c.delete()), c.key, c.value);
  c = await next();
  log(c === same, c.key, c.value);
  log(await promised(c.update({ v: 'new' })), c.value, await promised(s.get(4)));
  log(await promised(c.delete()), await promised(s.get(4)), c.key);
  // `update` after `delete` puts the record again.
  log(await promised(c.update({ v: 8 })), await promised(s.count()));
  c.advance(3); c = await next(); log(c.key);
  c.advance(10); c = await next(); log(c, request.readyState, attempt(() => same.continue()), same.key, same.primaryKey, same.value);
  // A cursor of an index.
  const steps = [];
  const ir = i.openCursor(null, 'next');
  await new Promise((done) => { ir.onsuccess = () => { const c = ir.result; if (!c) return done(); steps.push([c.key, c.primaryKey]); if (steps.length === 1) { log(attempt(() => c.continuePrimaryKey(0, 3)), attempt(() => c.continuePrimaryKey(0, 2)), attempt(() => c.continuePrimaryKey(0)), attempt(() => c.continuePrimaryKey(0, {}))); c.continuePrimaryKey(0, 7); } else if (steps.length === 2) c.continue(2); else c.continue(); }; });
  log(steps);
  const back = i.openCursor(null, 'prevunique'); await promised(back);
  log(back.result.key, back.result.primaryKey, attempt(() => back.result.continuePrimaryKey(0, 0)), attempt(() => back.result.continue(9)));
  const kc = s.openKeyCursor(); await promised(kc);
  log(kc.result instanceof IDBCursorWithValue, 'value' in kc.result, attempt(() => kc.result.update(1)), attempt(() => kc.result.delete()));
  const inline = tx.objectStore('in').openCursor(); await promised(inline);
  log(attempt(() => inline.result.update({ id: 2 })), attempt(() => inline.result.update({})), attempt(() => inline.result.update({ id: 1, x: 1 })), attempt(() => inline.result.update(() => 1)));
  // The records that the walk adds and removes.
  const seen = [];
  const live = s.openCursor(); await new Promise((done) => { live.onsuccess = () => { const c = live.result; if (!c) return done(); seen.push(c.key); if (c.key === 1) { s.delete(2); s.put(0, 2.5); s.put(0, 0.5); } c.continue(); }; });
  log(seen);
  log(attempt(() => s.openCursor(null, 'sideways')), attempt(() => s.openCursor({})), attempt(() => s.openKeyCursor(undefined, undefined)));
  const ro = db.transaction('s').objectStore('s').openCursor(); await promised(ro);
  log(attempt(() => ro.result.update(1)), attempt(() => ro.result.delete()), attempt(() => c.continue()));
  db.close();
};

cases.ranges = async (log, name) => {
  const R = IDBKeyRange;
  const show = (r) => [r.lower, r.upper, r.lowerOpen, r.upperOpen];
  log(show(R.only(1)), show(R.lowerBound('a')), show(R.lowerBound('a', true)), show(R.upperBound([1])), show(R.upperBound(1, true)), show(R.bound(1, 2)), show(R.bound(1, 2, true, true)), show(R.bound(1, 1)));
  log(attempt(() => R.bound(2, 1)), attempt(() => R.bound(1, 1, true)), attempt(() => R.bound(1, 1, false, true)), attempt(() => R.only({})), attempt(() => R.only()), attempt(() => R.lowerBound()), attempt(() => R.bound(1)), attempt(() => new R()));
  const r = R.bound(1, [5], true, false);
  log([0, 1, 1.5, 'a', [5], [5, 1]].map((k) => r.includes(k)), attempt(() => r.includes()), attempt(() => r.includes({})), r.lower === r.lower, r.upper === r.upper);
  const db = await opened(name, 1, (db) => { const s = db.createObjectStore('s'); for (let i = 1; i <= 6; i++) s.put('v' + i, i); s.put('text', 'k'); });
  const s = db.transaction('s', 'readwrite').objectStore('s');
  log(await promised(s.get(R.lowerBound(2, true))), await promised(s.getKey(R.upperBound(3))), await promised(s.getKey(99)), await promised(s.count(R.bound(2, 4))), await promised(s.count(3)), await promised(s.getAll(R.bound(2, 5, true, true))), await promised(s.getAll(null, 2)), await promised(s.getAllKeys(R.lowerBound(5))), await promised(s.getAll(undefined, 0)), await promised(s.getAll(4)));
  log(attempt(() => s.get()), attempt(() => s.get(null)), attempt(() => s.getKey(undefined)), attempt(() => s.delete()), attempt(() => s.delete(undefined)), attempt(() => s.count({})), attempt(() => s.getAll(null, -1)), attempt(() => s.getAll(null, 2 ** 32)), attempt(() => s.getAll(null, 'x')), attempt(() => s.getAll({})));
  log(await promised(s.delete(R.bound(2, 3))), await promised(s.delete(99)), await promised(s.getAllKeys()));
  db.close();
};

cases.records_in_batches = async (log, name) => {
  const db = await opened(name, 1, (db) => { const s = db.createObjectStore('s'); s.createIndex('i', 'v'); for (let i = 1; i <= 6; i++) s.put({ v: i % 2 }, i); });
  const s = db.transaction('s').objectStore('s'), i = s.index('i');
  const rows = async (request) => (await promised(request)).map((r) => [r instanceof IDBRecord, r.key, r.primaryKey, r.value]);
  log(await rows(s.getAllRecords()), await rows(s.getAllRecords({ query: IDBKeyRange.lowerBound(3), count: 2, direction: 'prev' })));
  for (const direction of ['next', 'nextunique', 'prev', 'prevunique']) log(direction, await rows(i.getAllRecords({ direction, count: 4 })), await promised(i.getAllKeys({ direction })), await promised(s.getAllKeys({ direction, query: IDBKeyRange.upperBound(2) })));
  log(await promised(s.getAll({ count: 1 })), await promised(s.getAll({})), attempt(() => s.getAll({ direction: 'up' })), attempt(() => s.getAll({ query: {} })), attempt(() => s.getAllRecords(1)), attempt(() => s.getAllRecords(null)), attempt(() => s.getAll({ count: -1 })), attempt(() => s.getAll([NaN])), attempt(() => s.getAll(new Date(NaN))));
  const list = await promised(s.getAllRecords({ count: 1 }));
  log(list[0].value === list[0].value, attempt(() => new IDBRecord()), String(list[0]));
  db.close();
};

cases.names_and_exceptions = async (log, name) => {
  log(attempt(() => indexedDB.open()), attempt(() => indexedDB.open(name, 0)), attempt(() => indexedDB.open(name, -1)), attempt(() => indexedDB.open(name, 2 ** 53)), attempt(() => indexedDB.open(name, 'x')), attempt(() => indexedDB.open(name, null)), attempt(() => indexedDB.deleteDatabase()));
  let kept;
  const db = await opened(name, 1.9, (db, tx) => {
    const make = (...args) => attempt(() => db.createObjectStore(...args));
    log(db.version, make(), make('s'), make('s'), make('s', { keyPath: 'a b' }), make('u', undefined), make('n', null), make('', {}), make('t', { keyPath: '', autoIncrement: true }), make(5), make('x', 5));
    log(names(db.objectStoreNames), db.objectStoreNames.contains('s'), db.objectStoreNames.length, db.objectStoreNames[0], db.objectStoreNames.item(99), db.objectStoreNames instanceof DOMStringList, db.objectStoreNames === db.objectStoreNames);
    log(attempt(() => db.deleteObjectStore('none')), attempt(() => db.deleteObjectStore()), attempt(() => db.transaction('s')));
    kept = tx.objectStore('s');
    kept.name = 'renamed'; log(kept.name, names(db.objectStoreNames), attempt(() => { kept.name = 'u'; }), attempt(() => { kept.name = 'renamed'; }));
    const index = kept.createIndex('i', 'v'); kept.createIndex('j', 'v');
    log(attempt(() => { index.name = 'j'; }), attempt(() => { index.name = 'k'; }), names(kept.indexNames), attempt(() => kept.createIndex('k', 'v')), attempt(() => kept.createIndex()), attempt(() => kept.createIndex('only a name')), attempt(() => kept.deleteIndex('i')));
    db.deleteObjectStore('u');
    const gone = db.createObjectStore('gone'); const goneIndex = gone.createIndex('i', 'v'); gone.put({ v: 1 }, 1).onsuccess = (e) => log('put before the delete', e.target.result);
    db.deleteObjectStore('gone');
    log(attempt(() => gone.put(1, 1)), attempt(() => gone.get(1)), attempt(() => goneIndex.get(1)), attempt(() => gone.index('i')), attempt(() => gone.createIndex('z', 'z')), attempt(() => { gone.name = 'q'; }), attempt(() => tx.objectStore('gone')), gone.name, names(gone.indexNames));
  });
  log(attempt(() => db.createObjectStore('z')), attempt(() => db.deleteObjectStore('renamed')), attempt(() => db.transaction('none')), attempt(() => db.transaction([])), attempt(() => db.transaction()), attempt(() => db.transaction('renamed', 'versionchange')), attempt(() => db.transaction('renamed', 'bad')), attempt(() => db.transaction(['renamed', 'none'])), attempt(() => { kept.name = 'q'; }));
  const tx = db.transaction(['renamed', 'n', 'renamed']);
  log(names(tx.objectStoreNames), tx.mode, tx.objectStore('n') === tx.objectStore('n'), attempt(() => tx.objectStore('5')), attempt(() => tx.objectStore('none')), attempt(() => tx.objectStore()), names(db.transaction(db.objectStoreNames).objectStoreNames));
  const n = tx.objectStore('n');
  log(attempt(() => n.put(1, 1)), attempt(() => n.add(1, 1)), attempt(() => n.delete(1)), attempt(() => n.clear()), attempt(() => n.put(1)), attempt(() => n.put(() => 1, 1)), attempt(() => n.createIndex('x', 'x')), attempt(() => n.deleteIndex('x')), attempt(() => { n.name = 'y'; }));
  log(name === db.name, String(db), String(tx), String(n), String(indexedDB), String(n.get(1)), attempt(() => IDBDatabase()), attempt(() => new IDBDatabase()), attempt(() => new IDBFactory()));
  db.close();
  log(attempt(() => db.transaction('n')), attempt(() => db.transaction('none')), attempt(() => db.transaction([])));
};

cases.values_are_copies = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const tx = db.transaction('s', 'readwrite');
  const s = tx.objectStore('s');
  const value = { list: [1, , 3], when: new Date(5), map: new Map([['k', { deep: 1 }]]), set: new Set([1]), bytes: new Uint8Array([1, 2, 3]), re: /x/gi, big: 12n, nan: NaN, zero: -0, text: '\ud800 é', error: new RangeError('r') };
  value.self = value;
  s.put(value, 1);
  value.list[0] = 'changed'; value.bytes[0] = 99;
  const v = await promised(s.get(1));
  log(v !== value, v.self === v, v.list, 1 in v.list, v.when, v.map.get('k'), [...v.set], [...v.bytes], String(v.re), typeof v.big, v.nan, Object.is(v.zero, -0), v.text === value.text, v.error instanceof RangeError, v.error.message);
  const again = await promised(s.get(1));
  log(again !== v, Object.getPrototypeOf(again) === Object.prototype);
  log(attempt(() => s.put(() => 1, 2)), attempt(() => s.put(Symbol(), 2)), attempt(() => s.put(globalThis, 2)), attempt(() => s.put({ get x() { throw new RangeError('x'); } }, 2)));
  // A getter runs while the transaction is not active.
  log(attempt(() => s.put({ get x() { return attempt(() => s.get(1)); } }, 3)), await promised(s.get(3)));
  s.put(new Blob(['abc'], { type: 'text/plain' }), 4);
  const blob = await promised(s.get(4));
  log(blob instanceof Blob, blob.size, blob.type, await blob.text());
  log([undefined, null, 0, '', false].map((x, i) => attempt(() => s.getAll === undefined ? x : db.transaction('s', 'readwrite').objectStore('s').put(x, 10 + i))).join());
  log(await promised(db.transaction('s').objectStore('s').getAll(IDBKeyRange.lowerBound(10))));
  const buffer = new ArrayBuffer(8);
  log(await promised(db.transaction('s', 'readwrite').objectStore('s').put(1, buffer)), await promised(db.transaction('s').objectStore('s').getKey(buffer)));
  db.close();
};

cases.the_interfaces = async (log) => {
  for (const n of ['IDBFactory', 'IDBDatabase', 'IDBObjectStore', 'IDBIndex', 'IDBKeyRange', 'IDBCursor', 'IDBCursorWithValue', 'IDBTransaction', 'IDBRequest', 'IDBOpenDBRequest', 'IDBVersionChangeEvent', 'IDBRecord']) {
    const C = globalThis[n];
    log(n, Object.getPrototypeOf(C).name, C.length, C.prototype[Symbol.toStringTag], Object.getOwnPropertyNames(C).filter((k) => !['length', 'name', 'prototype', 'arguments', 'caller'].includes(k)).sort(), Object.getOwnPropertyNames(C.prototype).filter((k) => !k.startsWith('dataLoss')).sort().map((k) => { const d = Object.getOwnPropertyDescriptor(C.prototype, k); return k + (d.get ? (d.set ? '=' : '') : typeof d.value === 'function' && k !== 'constructor' ? d.value.length : '') + (d.enumerable ? '' : '!'); }).join(' '));
  }
  const e = new IDBVersionChangeEvent('x', { oldVersion: 3, newVersion: 4 }), f = new IDBVersionChangeEvent('y');
  log(e.oldVersion, e.newVersion, e.bubbles, e.type, f.oldVersion, f.newVersion, attempt(() => new IDBVersionChangeEvent()));
  log('indexedDB' in globalThis, indexedDB === indexedDB, indexedDB instanceof IDBFactory, attempt(() => IDBFactory.prototype.open.call({}, 'x')), attempt(() => IDBObjectStore.prototype.get.call({}, 1)), attempt(() => Object.getOwnPropertyDescriptor(IDBDatabase.prototype, 'name').get.call({})));
  log(await indexedDB.databases.call({}).then(() => 'resolved', (e) => e.name));
};

cases.an_event_of_a_script = async (log, name) => {
  const db = await opened(name, 1, (db) => db.createObjectStore('s'));
  const tx = db.transaction('s');
  const request = tx.objectStore('s').get(1);
  for (const [tag, t] of [['db', db], ['tx', tx], ['request', request]]) for (const capture of [true, false]) t.addEventListener('mine', (e) => log(tag, capture, e.eventPhase, e.target === request, e.isTrusted), capture);
  request.dispatchEvent(new Event('mine', { bubbles: true }));
  request.dispatchEvent(new Event('mine'));
  request.addEventListener('success', (e) => log(e.isTrusted, e.composedPath()[0] === request, e.currentTarget === request));
  log(await ended(tx));
  // A script cannot abort a transaction with an event of its own.
  const two = db.transaction('s', 'readwrite');
  const r = two.objectStore('s').put(1, 1);
  r.dispatchEvent(new Event('error', { bubbles: true, cancelable: true }));
  log(await ended(two));
  db.close();
};
