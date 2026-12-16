// `navigator.storage`, `navigator.locks`, and `navigator.permissions`, for a document and for a worker.
//
// The locks are in Rust (`crate::locks`): this file has the promise and the callback of each request.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { dom, secret, expose, fail, str, num, member, DOMException, handlerAccessor, isSignal, isAborted, reasonOf, follow } = S;
  const EventTarget = win.EventTarget;
  const only = (key) => { if (key !== secret) throw new TypeError('Illegal constructor'); };
  const need = (args, count) => { if (args.length < count) throw new TypeError(`The method needs ${count} argument${count === 1 ? '' : 's'}`); };
  const define = (C) => {
    for (const key of Object.getOwnPropertyNames(C.prototype)) {
      if (key === 'constructor') continue;
      const d = Object.getOwnPropertyDescriptor(C.prototype, key);
      d.enumerable = true;
      Object.defineProperty(C.prototype, key, d);
    }
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
    expose(C.name, C);
  };
  const onNavigator = (name, value) => Object.defineProperty(win.navigator, name, { get: () => value, enumerable: true, configurable: true });
  // A member that is an AbortSignal, or undefined.
  const signalOf = (options) => {
    const signal = member(options, 'signal');
    if (signal !== undefined && !isSignal(signal)) throw new TypeError('The signal is not an AbortSignal');
    return signal;
  };

  // ---- navigator.permissions ----

  // The permissions that this page knows. The others are features that Gloria does not have, so a query of them is a
  // TypeError, as the standard says for a name that is not supported. An answer does not change.
  const states = {
    __proto__: null,
    // A write needs an action of the user, and no question.
    'clipboard-write': () => ($.clipboardPossible() ? 'granted' : 'denied'),
    // The host decides about each read.
    'clipboard-read': () => ($.clipboardPossible() ? 'prompt' : 'denied'),
    // The host decides how long it keeps the data. The page cannot promise it.
    'persistent-storage': () => 'denied',
  };
  class PermissionStatus extends EventTarget {
    #name; #state;
    constructor(...args) { only(args[0]); super(); this.#name = args[1]; this.#state = args[2]; }
    get name() { return this.#name; }
    get state() { return this.#state; }
  }
  handlerAccessor(PermissionStatus.prototype, 'change');
  define(PermissionStatus);
  class Permissions {
    #ok = true;
    constructor(...args) { only(args[0]); }
    async query(descriptor) {
      this.#ok;
      need(arguments, 1);
      if (descriptor === null || typeof descriptor !== 'object') throw new TypeError('The descriptor is not an object');
      const given = member(descriptor, 'name');
      if (given === undefined) throw new TypeError('The descriptor has no name');
      const name = str(given), state = states[name];
      if (state === undefined) throw new TypeError(`'${name}' is not a permission that this browser has`);
      return new PermissionStatus(secret, name, state());
    }
  }
  define(Permissions);
  onNavigator('permissions', new Permissions(secret));

  if ($.platformSecure()) {
    // ---- navigator.storage ----

    class StorageManager {
      #ok = true;
      constructor(...args) { only(args[0]); }
      async estimate() {
        this.#ok;
        const e = $.idbEstimate();
        if (e === null) throw new TypeError('A document with an opaque origin has no storage');
        return { usage: e[0], quota: e[1] };
      }
      // The host decides how long it keeps the data, so the storage is never persistent.
      async persisted() {
        this.#ok;
        if ($.idbEstimate() === null) throw new TypeError('A document with an opaque origin has no storage');
        return false;
      }
      async persist() { return this.persisted(); }
    }
    // A worker has no `persist`.
    if (!dom) delete StorageManager.prototype.persist;
    define(StorageManager);
    onNavigator('storage', new StorageManager(secret));

    // ---- navigator.locks ----

    class Lock {
      #name; #mode;
      constructor(...args) { only(args[0]); this.#name = args[1]; this.#mode = args[2]; }
      get name() { return this.#name; }
      get mode() { return this.#mode; }
    }
    define(Lock);
    // The requests of this global scope, until the lock ends: the name, the mode, the callback, the signal, and the
    // functions of the promise.
    const requests = new Map();
    // The functions that give the result of a `query`, by the number of the answer.
    const queries = new Map();
    class LockManager {
      #ok = true;
      constructor(...args) { only(args[0]); }
      request(name, options, callback = undefined) {
        const count = arguments.length;
        // An `async` method would need more microtasks for the result.
        try {
          this.#ok;
          need(arguments, 2);
          return LockManager.#make(str(name), count === 2 ? undefined : options, count === 2 ? options : callback);
        } catch (e) {
          return Promise.reject(e);
        }
      }
      static #make(n, options, callback) {
        const ifAvailable = !!member(options, 'ifAvailable');
        const given = member(options, 'mode');
        const mode = given === undefined ? 'exclusive' : str(given);
        if (mode !== 'exclusive' && mode !== 'shared') throw new TypeError(`'${mode}' is not a mode of a lock`);
        const signal = signalOf(options);
        const steal = !!member(options, 'steal');
        if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
        if (n[0] === '-') fail('NotSupportedError', 'A name that starts with "-" is for the browser');
        if (steal && ifAvailable) fail('NotSupportedError', 'A request cannot have `steal` and `ifAvailable`');
        if (steal && mode !== 'exclusive') fail('NotSupportedError', 'A request with `steal` is exclusive');
        if (signal !== undefined && (steal || ifAvailable)) fail('NotSupportedError', 'A request with a signal cannot have `steal` or `ifAvailable`');
        if (signal !== undefined && isAborted(signal)) throw reasonOf(signal);
        const id = $.lockRequest(n, mode === 'exclusive', ifAvailable, steal);
        const request = { name: n, mode, callback, signal, granted: false, resolve: null, reject: null };
        requests.set(id, request);
        if (signal !== undefined) {
          follow(signal, () => {
            if (request.granted) return;
            requests.delete(id);
            $.lockRelease(id);
            request.reject(reasonOf(signal));
          });
        }
        return new Promise((resolve, reject) => {
          request.resolve = resolve;
          request.reject = reject;
        });
      }
      async query() {
        this.#ok;
        const [id, ...lists] = $.lockQuery();
        const [held, pending] = lists.map((list) => list.map(([name, exclusive, clientId]) => ({ name, mode: exclusive ? 'exclusive' : 'shared', clientId })));
        return new Promise((resolve) => { queries.set(id, () => resolve({ held, pending })); });
      }
    }
    define(LockManager);
    onNavigator('locks', new LockManager(secret));
    // Rust gives the answer for a request.
    hooks.lockAnswer = (kind, id) => {
      if (kind === 'listed') {
        const show = queries.get(id);
        queries.delete(id);
        show();
        return;
      }
      const r = requests.get(id);
      if (r === undefined) {
        $.lockRelease(id);
        return;
      }
      if (kind === 'stolen') {
        requests.delete(id);
        r.reject(new DOMException('Another request took the lock', 'AbortError'));
        return;
      }
      r.granted = true;
      // The result of the callback: the lock ends when the promise of it ends.
      const { callback } = r;
      const waiting = new Promise((resolve) => resolve(callback(kind === 'busy' ? null : new Lock(secret, r.name, r.mode))));
      const end = (settle) => (value) => {
        if (requests.delete(id)) $.lockRelease(id);
        settle(value);
      };
      waiting.then(end(r.resolve), end(r.reject));
    };
  }
})
