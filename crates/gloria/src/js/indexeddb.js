// IndexedDB (Indexed Database API 3.0), for a document and for a worker.
//
// The databases are in Rust (`crate::idb`). An object of a script has the numbers of its things, and Rust checks
// each number against the global scope of the caller. A key is a string here with one character for each byte of the
// key of Rust (`idb/key.rs`): the order of two such strings is the order of the keys, and only Rust reads the bytes.
// A value is the text and the buffers of the structured clone for another heap (`packData` of `common.js`).
//
// Rust does each operation, and it decides when a transaction is active. `hooks.idbEvent` makes the event of one
// task, and Rust dispatches it and does the steps after it (`js/idb.rs`).
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, str, num, member, seq, eventType, eventInit, handlers, DOMException } = S;
  const Event = win.Event, EventTarget = win.EventTarget;
  // The requests that wait, the transactions that are not at their end, and the open connections of this global
  // scope, by their numbers. The GC does not free an object that can get an event.
  const requests = new Map(), transactions = new Map(), connections = new Map();

  const messages = {
    __proto__: null,
    ConstraintError: 'A key exists already, or the key generator is at its end',
    QuotaExceededError: 'The databases of the origin have no more memory',
    VersionError: 'The version of the database is larger than the version of the request',
    AbortError: 'The transaction or the connection was aborted',
    DataError: 'The value of the record cannot be read',
    UnknownError: 'The value of the record does not fit into the memory of the page',
  };
  const error = (name) => new DOMException(messages[name] || name, name);
  const need = (args, count) => { if (args.length < count) throw new TypeError(`The method needs ${count} argument${count === 1 ? '' : 's'}`); };
  // `[EnforceRange]` of an unsigned type with the largest value `max`.
  const enforce = (v, max) => {
    const n = Math.trunc(num(v));
    if (!(n >= 0 && n <= max)) throw new TypeError('The number is out of range');
    return n === 0 ? 0 : n;
  };
  const oneOf = (v, list) => {
    const s = str(v);
    if (!list.includes(s)) throw new TypeError(`'${s}' is not a value of the enumeration`);
    return s;
  };
  const directions = ['next', 'nextunique', 'prev', 'prevunique'];
  const directionOf = (v) => (v === undefined ? 'next' : oneOf(v, directions));
  // Makes the members of an interface enumerable, and defines the interface.
  const define = (C) => {
    for (const target of [C.prototype, C]) {
      for (const key of Object.getOwnPropertyNames(target)) {
        const d = Object.getOwnPropertyDescriptor(target, key);
        if (key === 'constructor' || key === 'prototype' || key === 'name' && target === C || key === 'length' && target === C) continue;
        d.enumerable = true;
        Object.defineProperty(target, key, d);
      }
    }
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
    expose(C.name, C);
  };
  const only = (key) => { if (key !== secret) throw new TypeError('Illegal constructor'); };

  // ---- DOMStringList ----

  class DOMStringList {
    #list;
    constructor(...args) {
      only(args[0]);
      this.#list = args[1];
      args[1].forEach((s, i) => Object.defineProperty(this, i, { value: s, enumerable: true, configurable: true }));
    }
    get length() { return this.#list.length; }
    item(index) { need(arguments, 1); const s = this.#list[num(index) >>> 0]; return s === undefined ? null : s; }
    contains(string) { need(arguments, 1); return this.#list.includes(str(string)); }
  }
  define(DOMStringList);
  Object.defineProperty(DOMStringList.prototype, Symbol.iterator, { value: Array.prototype.values, writable: true, configurable: true });
  S.stringList = (items) => new DOMStringList(secret, items);
  const nameList = (names) => new DOMStringList(secret, [...names].sort());

  // ---- Keys and key ranges ----

  const keyOf = (v) => {
    const key = $.idbKey(v);
    if (key === null) fail('DataError', 'The value is not a valid key');
    return key;
  };
  const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

  let rangeOf;
  class IDBKeyRange {
    #r;
    constructor(...args) { only(args[0]); this.#r = args[1]; }
    static { rangeOf = (v) => (v !== null && typeof v === 'object' && #r in v ? v.#r : null); }
    // A new object for each read: a script can change the array that it got.
    get lower() { return this.#r.lower === null ? undefined : $.idbKeyValue(this.#r.lower); }
    get upper() { return this.#r.upper === null ? undefined : $.idbKeyValue(this.#r.upper); }
    get lowerOpen() { return this.#r.lowerOpen; }
    get upperOpen() { return this.#r.upperOpen; }
    static only(value) { need(arguments, 1); const key = keyOf(value); return makeRange(key, key, false, false); }
    static lowerBound(lower, open = false) { need(arguments, 1); return makeRange(keyOf(lower), null, !!open, true); }
    static upperBound(upper, open = false) { need(arguments, 1); return makeRange(null, keyOf(upper), true, !!open); }
    static bound(lower, upper, lowerOpen = false, upperOpen = false) {
      need(arguments, 2);
      const a = keyOf(lower), b = keyOf(upper);
      if (a > b || (a === b && (lowerOpen || upperOpen))) fail('DataError', 'The lower bound is larger than the upper bound');
      return makeRange(a, b, !!lowerOpen, !!upperOpen);
    }
    includes(key) {
      const r = this.#r;
      need(arguments, 1);
      const k = keyOf(key);
      return (r.lower === null || k > r.lower || (k === r.lower && !r.lowerOpen)) && (r.upper === null || k < r.upper || (k === r.upper && !r.upperOpen));
    }
  }
  const makeRange = (lower, upper, lowerOpen, upperOpen) => new IDBKeyRange(secret, { lower, upper, lowerOpen, upperOpen });
  define(IDBKeyRange);
  const everything = { lower: null, upper: null, lowerOpen: false, upperOpen: false };
  const single = (key) => ({ lower: key, upper: key, lowerOpen: false, upperOpen: false });
  // "Convert a value to a key range". `all`: a value that is not there is the range of all keys.
  const toRange = (v, all) => {
    const r = rangeOf(v);
    if (r !== null) return r;
    if (v === undefined || v === null) {
      if (!all) fail('DataError', 'The method needs a key or a key range');
      return everything;
    }
    return single(keyOf(v));
  };

  // ---- Events ----

  class IDBVersionChangeEvent extends Event {
    #v;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      // The members of the dictionary, in the order of their names.
      const given = member(init, 'newVersion');
      const newVersion = given === undefined || given === null ? null : enforce(given, Number.MAX_SAFE_INTEGER);
      const old = member(init, 'oldVersion');
      super(t, base);
      this.#v = { oldVersion: old === undefined ? 0 : enforce(old, Number.MAX_SAFE_INTEGER), newVersion };
    }
    get oldVersion() { return this.#v.oldVersion; }
    get newVersion() { return this.#v.newVersion; }
  }
  Object.defineProperty(IDBVersionChangeEvent, 'length', { value: 1 });
  define(IDBVersionChangeEvent);
  const versionEvent = (type, oldVersion, newVersion) => new IDBVersionChangeEvent(type, { __proto__: null, oldVersion, newVersion });
  const plainEvent = (type) => new Event(type);
  const errorEvent = () => new Event('error', { __proto__: null, bubbles: true, cancelable: true });

  // ---- Requests ----

  // The state of a request: `object`, `done`, `result`, `error`, `source`, `tx` (the state of its transaction), and
  // `cursor` (the state of the cursor that the request moves).
  const newState = (source, tx) => ({ object: null, done: false, result: undefined, error: null, source, tx, cursor: null });
  class IDBRequest extends EventTarget {
    #r;
    constructor(...args) { only(args[0]); super(); this.#r = args[1]; args[1].object = this; }
    get result() { const r = this.#r; if (!r.done) fail('InvalidStateError', 'The request is not done'); return r.result; }
    get error() { const r = this.#r; if (!r.done) fail('InvalidStateError', 'The request is not done'); return r.error; }
    get source() { return this.#r.source; }
    get transaction() { const { tx } = this.#r; return tx === null ? null : tx.object; }
    get readyState() { return this.#r.done ? 'done' : 'pending'; }
  }
  handlers(IDBRequest.prototype, ['success', 'error']);
  define(IDBRequest);
  class IDBOpenDBRequest extends IDBRequest { constructor(...args) { super(...args); } }
  handlers(IDBOpenDBRequest.prototype, ['blocked', 'upgradeneeded']);
  define(IDBOpenDBRequest);
  // The request of an operation that Rust has.
  const request = (id, tx, source) => {
    const r = newState(source, tx);
    const object = new IDBRequest(secret, r);
    $.setParent(object, tx.object);
    requests.set(id, r);
    return object;
  };

  // ---- The factory ----

  class IDBFactory {
    #ok = true;
    constructor(...args) { only(args[0]); }
    static #open(name, version, remove) {
      const id = $.idbOpen(name, version, remove);
      const r = newState(null, null);
      requests.set(id, r);
      return new IDBOpenDBRequest(secret, r);
    }
    open(name, version = undefined) {
      this.#ok;
      need(arguments, 1);
      const n = str(name);
      const v = version === undefined ? undefined : enforce(version, Number.MAX_SAFE_INTEGER);
      if (v === 0) throw new TypeError('The version 0 is not a version');
      return IDBFactory.#open(n, v, false);
    }
    deleteDatabase(name) {
      this.#ok;
      need(arguments, 1);
      return IDBFactory.#open(str(name), undefined, true);
    }
    async databases() {
      this.#ok;
      return $.idbList().map(([name, version]) => ({ name, version }));
    }
    cmp(first, second) {
      this.#ok;
      need(arguments, 2);
      const a = keyOf(first);
      return compare(a, keyOf(second));
    }
  }
  define(IDBFactory);
  const factory = new IDBFactory(secret);
  Object.defineProperty(win, 'indexedDB', { get() { return factory; }, set: undefined, enumerable: true, configurable: true });

  // ---- Connections ----

  // The state of an object store (`store`) and of an index (`index`) in a connection: all handles of a thing share it,
  // and an upgrade transaction that aborts takes the changes back (`revert`).
  const indexState = ([id, name, path, unique, multi]) => ({ id, name, path, unique, multi, deleted: false });
  const storeState = ([id, name, path, auto, indexes]) => ({ id, name, path, auto, deleted: false, indexes: new Map(indexes.map((i) => [i[1], indexState(i)])) });
  const stateOf = (tx) => (tx.done ? 3 : $.idbState(tx.id));
  const ACTIVE = 1, AT_END = 3;
  const mustBeActive = (tx) => { if (stateOf(tx) !== ACTIVE) fail('TransactionInactiveError', 'The transaction is not active'); };
  // A key path of a script: null, a string, or a list of strings.
  const pathOf = (v) => {
    if (v === undefined || v === null) return null;
    if (typeof v === 'object' || typeof v === 'function') {
      const list = $.sequence(v, 'string');
      if (list !== null) return list;
    }
    return str(v);
  };
  const checkPath = (path) => { if (!$.idbPathOk(path)) fail('SyntaxError', 'The key path is not valid'); };
  // The value of `keyPath`: an array is the same object for each read of a handle.
  const pathValue = (path) => (Array.isArray(path) ? [...path] : path);

  class IDBDatabase extends EventTarget {
    #d;
    constructor(...args) { only(args[0]); super(); this.#d = args[1]; args[1].object = this; }
    get name() { return this.#d.name; }
    get version() { return this.#d.version; }
    get objectStoreNames() { return nameList(this.#d.stores.keys()); }
    transaction(storeNames, mode = 'readonly', options = undefined) {
      const d = this.#d;
      need(arguments, 1);
      const list = storeNames !== null && (typeof storeNames === 'object' || typeof storeNames === 'function') ? $.sequence(storeNames, 'string') : null;
      const names = [...new Set(list === null ? [str(storeNames)] : list)];
      const m = oneOf(mode, ['readonly', 'readwrite', 'versionchange']);
      const given = member(options, 'durability');
      const durability = given === undefined ? 'default' : oneOf(given, ['default', 'strict', 'relaxed']);
      if (d.upgrade !== null) fail('InvalidStateError', 'An upgrade transaction runs');
      if (d.closed) fail('InvalidStateError', 'The connection is closed');
      const scope = names.map((n) => d.stores.get(n) || fail('NotFoundError', `The database has no object store '${n}'`));
      if (scope.length === 0) fail('InvalidAccessError', 'The transaction has no object store');
      if (m === 'versionchange') throw new TypeError('A script cannot make an upgrade transaction');
      const id = $.idbTx(d.id, scope.map((s) => s.id), m === 'readwrite');
      return newTransaction(id, d, m, durability, new Map(scope.map((s) => [s.name, s]))).object;
    }
    close() {
      const d = this.#d;
      if (d.closed) return;
      d.closed = true;
      connections.delete(d.id);
      $.idbClose(d.id);
    }
    createObjectStore(name, options = undefined) {
      const d = this.#d;
      need(arguments, 1);
      const n = str(name);
      const auto = !!member(options, 'autoIncrement');
      const path = pathOf(member(options, 'keyPath'));
      const tx = upgradeOf(d);
      if (path !== null) checkPath(path);
      if (d.stores.has(n)) fail('ConstraintError', `The database has an object store '${n}'`);
      if (auto && (path === '' || Array.isArray(path))) fail('InvalidAccessError', 'A key generator needs a key path that is one name');
      const store = storeState([$.idbSchema('makeStore', tx.id, 0, 0, n, path, auto, false), n, path, auto, []]);
      d.stores.set(n, store);
      tx.undo.push(() => {
        d.stores.delete(n);
        store.deleted = true;
        store.indexes = new Map();
      });
      return storeHandle(tx, store).object;
    }
    deleteObjectStore(name) {
      const d = this.#d;
      need(arguments, 1);
      const n = str(name);
      const tx = upgradeOf(d);
      const store = d.stores.get(n) || fail('NotFoundError', `The database has no object store '${n}'`);
      $.idbSchema('deleteStore', tx.id, store.id, 0);
      const { indexes } = store;
      d.stores.delete(n);
      store.deleted = true;
      store.indexes = new Map();
      tx.undo.push(() => {
        d.stores.set(n, store);
        store.deleted = false;
        store.indexes = indexes;
      });
    }
  }
  handlers(IDBDatabase.prototype, ['abort', 'close', 'error', 'versionchange']);
  define(IDBDatabase);
  const upgradeOf = (d) => {
    if (d.upgrade === null || stateOf(d.upgrade) === AT_END) fail('InvalidStateError', 'The database is not in an upgrade transaction');
    mustBeActive(d.upgrade);
    return d.upgrade;
  };
  const connect = (id, name, [version, stores]) => {
    const d = { object: null, id, name, version, stores: new Map(stores.map((s) => [s[1], storeState(s)])), upgrade: null, closed: false };
    connections.set(id, d);
    new IDBDatabase(secret, d);
    return d;
  };

  // ---- Transactions ----

  class IDBTransaction extends EventTarget {
    #t;
    constructor(...args) { only(args[0]); super(); this.#t = args[1]; args[1].object = this; }
    get objectStoreNames() { const t = this.#t; return nameList((t.scope === null ? t.db.stores : t.scope).keys()); }
    get mode() { return this.#t.mode; }
    get durability() { return this.#t.durability; }
    get db() { return this.#t.db.object; }
    get error() { return this.#t.error; }
    objectStore(name) {
      const t = this.#t;
      need(arguments, 1);
      const n = str(name);
      if (stateOf(t) > ACTIVE) fail('InvalidStateError', 'The transaction is at its end');
      const store = (t.scope === null ? t.db.stores : t.scope).get(n);
      if (store === undefined) fail('NotFoundError', `The transaction has no object store '${n}'`);
      return storeHandle(t, store).object;
    }
    commit() {
      const t = this.#t;
      if (stateOf(t) !== ACTIVE) fail('InvalidStateError', 'The transaction is not active');
      $.idbCommit(t.id);
    }
    abort() {
      const t = this.#t;
      if (stateOf(t) > ACTIVE) fail('InvalidStateError', 'The transaction is at its end');
      $.idbAbort(t.id);
      revert(t);
    }
  }
  handlers(IDBTransaction.prototype, ['abort', 'complete', 'error']);
  define(IDBTransaction);
  // `scope` has the object stores by their names. Null: an upgrade transaction has all object stores.
  const newTransaction = (id, db, mode, durability, scope) => {
    const t = { object: null, id, db, mode, durability, scope, error: null, done: false, handles: new Map(), undo: [], cause: null };
    $.setParent(new IDBTransaction(secret, t), db.object);
    transactions.set(id, t);
    return t;
  };
  // The transaction aborted. An upgrade transaction takes the names and the version back, and its connection closes.
  const revert = (t) => {
    if (t.done) return;
    t.done = true;
    if (t.mode !== 'versionchange') return;
    for (const step of t.undo.reverse()) step();
    t.undo = [];
    const d = t.db;
    d.upgrade = null;
    d.closed = true;
    connections.delete(d.id);
  };
  hooks.idbReverted = (id, name) => {
    const t = transactions.get(id);
    if (t === undefined || t.done) return;
    t.error = t.cause !== null && t.cause.name === name ? t.cause : error(name);
    revert(t);
  };

  // ---- Object stores and indexes ----

  // The state of a handle: `object`, `tx`, `store`, `index` (null for an object store), and `path`.
  const storeHandle = (tx, store) => {
    let h = tx.handles.get(store);
    if (h === undefined) {
      h = { object: null, tx, store, index: null, path: pathValue(store.path), handles: new Map() };
      tx.handles.set(store, h);
      new IDBObjectStore(secret, h);
    }
    return h;
  };
  const indexHandle = (parent, index) => {
    let h = parent.handles.get(index);
    if (h === undefined) {
      h = { object: null, tx: parent.tx, store: parent.store, index, path: pathValue(index.path), parent };
      parent.handles.set(index, h);
      new IDBIndex(secret, h);
    }
    return h;
  };
  const mustExist = (h) => { if (h.store.deleted || (h.index !== null && h.index.deleted)) fail('InvalidStateError', 'The object store or the index was deleted'); };
  // The checks before a request.
  const check = (h, write) => {
    mustExist(h);
    if (h.tx.done) fail('TransactionInactiveError', 'The transaction is at its end');
    $.idbCheck(h.tx.id, h.store.id, h.index === null ? 0 : h.index.id, write);
  };
  const run = (what, h, range, count, direction, key, primary, toKey, toPrimary) => $.idbRun(what, h.tx.id, h.store.id, h.index === null ? 0 : h.index.id,
    range.lower, range.lowerOpen, range.upper, range.upperOpen, count, direction, key, primary, toKey, toPrimary);
  const read = (what, h, range, count = 0, direction = 'next') => request(run(what, h, range, count, direction), h.tx, h.object);
  // `get`, `getKey`, and `count`.
  const find = (what, h, query, all) => {
    check(h, false);
    return read(what, h, toRange(query, all));
  };
  // `getAll`, `getAllKeys`, and `getAllRecords`. The query is a key, a range, or a dictionary.
  const findAll = (what, h, query, count) => {
    const n = count === undefined ? 0 : enforce(count, 0xFFFFFFFF);
    check(h, false);
    if (query === undefined || query === null || rangeOf(query) !== null || (what !== 'getAllRecords' && $.idbKeyLike(query))) return read(what, h, toRange(query, true), n);
    const limit = member(query, 'count');
    const number = limit === undefined ? 0 : enforce(limit, 0xFFFFFFFF);
    const direction = directionOf(member(query, 'direction'));
    return read(what, h, toRange(member(query, 'query'), true), number, direction);
  };
  const openCursor = (what, h, query, way) => {
    const direction = directionOf(way);
    check(h, false);
    const range = toRange(query, true);
    const id = run(what, h, range, 1, direction);
    const object = request(id, h.tx, h.object);
    requests.get(id).cursor = { object: null, request: requests.get(id), h, what, range, direction, key: null, primary: null, keyValue: undefined, primaryValue: undefined, value: undefined, got: false };
    return object;
  };
  // Makes the clone of a value. The transaction is not active while a getter of the value runs.
  const put = (h, value, key, mode, source) => {
    const { tx } = h;
    $.idbPause(tx.id, true);
    let text, buffers;
    try {
      const data = S.serialize(value, false, undefined, undefined);
      // WebAssembly Web API, section 6: a module does not go into a storage.
      if (data.records.some((r) => r[0] === 'Module')) fail('DataCloneError', 'A WebAssembly.Module cannot be in a database');
      [text, buffers] = S.packData(data);
    } finally {
      $.idbPause(tx.id, false);
    }
    return request($.idbPut(tx.id, h.store.id, text, buffers, key, mode), tx, source);
  };
  const store = (h, value, key, mode) => {
    check(h, true);
    const { path, auto } = h.store;
    if (path !== null && key !== undefined) fail('DataError', 'The object store has a key path, so the call cannot have a key');
    if (path === null && !auto && key === undefined) fail('DataError', 'The object store needs a key');
    const k = key === undefined ? null : keyOf(key);
    return put(h, value, k, mode, h.object);
  };
  // The new name of an object store or of an index. `map` has the things of this kind by their names.
  const rename = (h, thing, map, what, name) => {
    mustExist(h);
    const { tx } = h;
    if (tx.mode !== 'versionchange') fail('InvalidStateError', 'The transaction is not an upgrade transaction');
    mustBeActive(tx);
    const old = thing.name;
    if (name === old) return;
    if (map.has(name)) fail('ConstraintError', `The name '${name}' is in use`);
    $.idbSchema(what, tx.id, h.store.id, h.index === null ? 0 : h.index.id, name);
    const move = (from, to) => {
      map.delete(from);
      map.set(to, thing);
      thing.name = to;
    };
    move(old, name);
    tx.undo.push(() => move(name, old));
  };

  class IDBObjectStore {
    #h;
    constructor(...args) { only(args[0]); this.#h = args[1]; args[1].object = this; }
    get name() { return this.#h.store.name; }
    set name(v) { const h = this.#h; rename(h, h.store, h.tx.db.stores, 'nameStore', str(v)); }
    get keyPath() { return this.#h.path; }
    get indexNames() { return nameList(this.#h.store.indexes.keys()); }
    get transaction() { return this.#h.tx.object; }
    get autoIncrement() { return this.#h.store.auto; }
    put(value, key = undefined) { const h = this.#h; need(arguments, 1); return store(h, value, key, 1); }
    add(value, key = undefined) { const h = this.#h; need(arguments, 1); return store(h, value, key, 0); }
    delete(query) { const h = this.#h; need(arguments, 1); check(h, true); return read('delete', h, toRange(query, false)); }
    clear() { const h = this.#h; check(h, true); return read('clear', h, everything); }
    get(query) { const h = this.#h; need(arguments, 1); return find('get', h, query, false); }
    getKey(query) { const h = this.#h; need(arguments, 1); return find('getKey', h, query, false); }
    getAll(queryOrOptions = undefined, count = undefined) { return findAll('getAll', this.#h, queryOrOptions, count); }
    getAllKeys(queryOrOptions = undefined, count = undefined) { return findAll('getAllKeys', this.#h, queryOrOptions, count); }
    getAllRecords(options = undefined) { return findAll('getAllRecords', this.#h, options, undefined); }
    count(query = undefined) { return find('count', this.#h, query, true); }
    openCursor(query = undefined, direction = undefined) { return openCursor('cursor', this.#h, query, direction); }
    openKeyCursor(query = undefined, direction = undefined) { return openCursor('keyCursor', this.#h, query, direction); }
    index(name) {
      const h = this.#h;
      need(arguments, 1);
      const n = str(name);
      mustExist(h);
      if (stateOf(h.tx) === AT_END) fail('InvalidStateError', 'The transaction is at its end');
      const index = h.store.indexes.get(n);
      if (index === undefined) fail('NotFoundError', `The object store has no index '${n}'`);
      return indexHandle(h, index).object;
    }
    createIndex(name, keyPath, options = undefined) {
      const h = this.#h;
      need(arguments, 2);
      const n = str(name);
      const given = pathOf(keyPath);
      const path = given === null ? str(keyPath) : given;
      const multi = !!member(options, 'multiEntry'), unique = !!member(options, 'unique');
      const { tx, store } = h;
      if (tx.mode !== 'versionchange') fail('InvalidStateError', 'The transaction is not an upgrade transaction');
      mustExist(h);
      mustBeActive(tx);
      if (store.indexes.has(n)) fail('ConstraintError', `The object store has an index '${n}'`);
      checkPath(path);
      if (multi && Array.isArray(path)) fail('InvalidAccessError', 'An index with multiEntry needs one key path');
      const index = indexState([$.idbSchema('makeIndex', tx.id, store.id, 0, n, path, unique, multi), n, path, unique, multi]);
      store.indexes.set(n, index);
      tx.undo.push(() => {
        store.indexes.delete(n);
        index.deleted = true;
      });
      return indexHandle(h, index).object;
    }
    deleteIndex(name) {
      const h = this.#h;
      need(arguments, 1);
      const n = str(name);
      const { tx, store } = h;
      if (tx.mode !== 'versionchange') fail('InvalidStateError', 'The transaction is not an upgrade transaction');
      mustExist(h);
      mustBeActive(tx);
      const index = store.indexes.get(n) || fail('NotFoundError', `The object store has no index '${n}'`);
      $.idbSchema('deleteIndex', tx.id, store.id, index.id);
      store.indexes.delete(n);
      index.deleted = true;
      tx.undo.push(() => {
        store.indexes.set(n, index);
        index.deleted = false;
      });
    }
  }
  define(IDBObjectStore);

  class IDBIndex {
    #h;
    constructor(...args) { only(args[0]); this.#h = args[1]; args[1].object = this; }
    get name() { return this.#h.index.name; }
    set name(v) { const h = this.#h; rename(h, h.index, h.store.indexes, 'nameIndex', str(v)); }
    get objectStore() { return this.#h.parent.object; }
    get keyPath() { return this.#h.path; }
    get multiEntry() { return this.#h.index.multi; }
    get unique() { return this.#h.index.unique; }
    get(query) { const h = this.#h; need(arguments, 1); return find('get', h, query, false); }
    getKey(query) { const h = this.#h; need(arguments, 1); return find('getKey', h, query, false); }
    getAll(queryOrOptions = undefined, count = undefined) { return findAll('getAll', this.#h, queryOrOptions, count); }
    getAllKeys(queryOrOptions = undefined, count = undefined) { return findAll('getAllKeys', this.#h, queryOrOptions, count); }
    getAllRecords(options = undefined) { return findAll('getAllRecords', this.#h, options, undefined); }
    count(query = undefined) { return find('count', this.#h, query, true); }
    openCursor(query = undefined, direction = undefined) { return openCursor('cursor', this.#h, query, direction); }
    openKeyCursor(query = undefined, direction = undefined) { return openCursor('keyCursor', this.#h, query, direction); }
  }
  define(IDBIndex);

  class IDBRecord {
    #r;
    constructor(...args) { only(args[0]); this.#r = args[1]; }
    get key() { return this.#r[0]; }
    get primaryKey() { return this.#r[1]; }
    get value() { return this.#r[2]; }
  }
  define(IDBRecord);

  // ---- Cursors ----

  const mustHaveValue = (c) => { if (!c.got) fail('InvalidStateError', 'The cursor has no record now: it moves, or it is at its end'); };
  const move = (c, count, toKey, toPrimary) => {
    const id = run(c.what, c.h, c.range, count, c.direction, c.key, c.primary, toKey, toPrimary);
    c.got = false;
    const r = c.request;
    r.done = false;
    r.result = undefined;
    r.error = null;
    requests.set(id, r);
  };
  const forward = (c) => c.direction === 'next' || c.direction === 'nextunique';
  let valueOf;
  class IDBCursor {
    #c;
    constructor(...args) { only(args[0]); this.#c = args[1]; args[1].object = this; }
    static { valueOf = (v) => v.#c.value; }
    get source() { return this.#c.h.object; }
    get direction() { return this.#c.direction; }
    get key() { return this.#c.keyValue; }
    get primaryKey() { return this.#c.primaryValue; }
    get request() { return this.#c.request.object; }
    advance(count) {
      const c = this.#c;
      need(arguments, 1);
      const n = enforce(count, 0xFFFFFFFF);
      if (n === 0) throw new TypeError('The count is 0');
      check(c.h, false);
      mustHaveValue(c);
      move(c, n, null, null);
    }
    continue(key = undefined) {
      const c = this.#c;
      check(c.h, false);
      mustHaveValue(c);
      let to = null;
      if (key !== undefined) {
        to = keyOf(key);
        if (forward(c) ? to <= c.key : to >= c.key) fail('DataError', 'The key is not after the key of the cursor');
      }
      move(c, 1, to, null);
    }
    continuePrimaryKey(key, primaryKey) {
      const c = this.#c;
      need(arguments, 2);
      check(c.h, false);
      if (c.h.index === null || c.direction === 'nextunique' || c.direction === 'prevunique') fail('InvalidAccessError', 'The method needs a cursor of an index that gives each record');
      mustHaveValue(c);
      const to = keyOf(key), primary = keyOf(primaryKey);
      const order = compare(to, c.key) || compare(primary, c.primary);
      if (forward(c) ? order <= 0 : order >= 0) fail('DataError', 'The keys are not after the keys of the cursor');
      move(c, 1, to, primary);
    }
    update(value) {
      const c = this.#c;
      need(arguments, 1);
      check(c.h, true);
      mustHaveValue(c);
      if (c.what === 'keyCursor') fail('InvalidStateError', 'The cursor has only keys');
      return put(c.h, value, c.primary, 2, this);
    }
    delete() {
      const c = this.#c;
      check(c.h, true);
      mustHaveValue(c);
      if (c.what === 'keyCursor') fail('InvalidStateError', 'The cursor has only keys');
      const h = { tx: c.h.tx, store: c.h.store, index: null };
      return request(run('delete', h, single(c.primary), 0, 'next'), c.h.tx, this);
    }
  }
  define(IDBCursor);
  class IDBCursorWithValue extends IDBCursor {
    constructor(...args) { super(...args); }
    get value() { return valueOf(this); }
  }
  define(IDBCursorWithValue);

  // ---- The events from Rust ----

  const decode = ([text, buffers]) => S.deserialize(S.channelData(text, buffers));
  // The result of a request from the data of Rust.
  const results = {
    __proto__: null,
    plain: (r, v) => v,
    value: (r, v) => decode(v),
    values: (r, list) => list.map(decode),
    records: (r, list) => list.map(([key, primary, data]) => new IDBRecord(secret, [key, primary, decode(data)])),
    cursor: (r, row) => {
      const c = r.cursor;
      if (row === null) {
        c.value = undefined;
        return null;
      }
      const value = row[2] === null ? undefined : decode(row[2]);
      [c.keyValue, c.primaryValue, , c.key, c.primary] = row;
      c.value = value;
      c.got = true;
      if (c.object === null) new (c.what === 'keyCursor' ? IDBCursor : IDBCursorWithValue)(secret, c);
      return c.object;
    },
  };
  const finish = (r, result, e) => {
    r.done = true;
    r.result = result;
    r.error = e;
  };
  const take = (map, id) => {
    const v = map.get(id);
    map.delete(id);
    return v;
  };
  // Each function gives the target and the event, or undefined if the target is gone.
  const events = {
    __proto__: null,
    done: (id, kind, data) => {
      const r = take(requests, id);
      if (r === undefined) return undefined;
      let name = kind === 'fail' ? data : null;
      if (name === null) {
        try {
          finish(r, results[kind](r, data), null);
          return [r.object, plainEvent('success')];
        } catch {
          // The page has no memory for a Blob of the value, or the host loaded a value that is damaged.
          name = 'DataError';
        }
      }
      finish(r, undefined, error(name));
      if (!r.tx.done) r.tx.cause = r.error;
      return [r.object, errorEvent(), name];
    },
    complete: (id) => {
      const t = take(transactions, id);
      if (t === undefined) return undefined;
      t.done = true;
      t.undo = [];
      if (t.mode === 'versionchange') t.db.upgrade = null;
      return [t.object, plainEvent('complete')];
    },
    abort: (id, name) => {
      const t = take(transactions, id);
      if (t === undefined) return undefined;
      if (!t.done && name !== null) t.error = error(name);
      revert(t);
      return [t.object, new Event('abort', { __proto__: null, bubbles: true })];
    },
    versionchange: (id, old, version) => {
      const d = connections.get(id);
      return d && [d.object, versionEvent('versionchange', old, version)];
    },
    close: (id) => {
      const d = take(connections, id);
      if (d === undefined) return undefined;
      d.closed = true;
      return [d.object, plainEvent('close')];
    },
    blocked: (id, old, version) => {
      const r = requests.get(id);
      return r && [r.object, versionEvent('blocked', old, version)];
    },
    upgrade: (id, old, version, conn, txId, schema) => {
      const r = requests.get(id);
      if (r === undefined) return undefined;
      const d = connect(conn, schema[2], schema);
      const t = newTransaction(txId, d, 'versionchange', 'default', null);
      t.undo.push(() => { d.version = old; });
      d.upgrade = t;
      r.tx = t;
      finish(r, d.object, null);
      return [r.object, versionEvent('upgradeneeded', old, version)];
    },
    opened: (id, conn, schema) => {
      const r = take(requests, id);
      if (r === undefined) return undefined;
      const d = connections.get(conn) || connect(conn, schema[2], schema);
      r.tx = null;
      finish(r, d.object, null);
      return [r.object, plainEvent('success')];
    },
    deleted: (id, old) => {
      const r = take(requests, id);
      if (r === undefined) return undefined;
      finish(r, undefined, null);
      return [r.object, versionEvent('success', old, null)];
    },
    openFailed: (id, name) => {
      const r = take(requests, id);
      if (r === undefined) return undefined;
      r.tx = null;
      finish(r, undefined, error(name));
      return [r.object, errorEvent()];
    },
  };
  hooks.idbEvent = (kind, ...args) => events[kind](...args);
})
