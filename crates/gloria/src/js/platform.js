// `navigator.storage`, `navigator.locks`, `navigator.permissions`, and `scheduler`, for a document and for a worker.
//
// The locks are in Rust (`crate::locks`): this file has the promise and the callback of each request.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { dom, secret, expose, fail, str, usv, num, member, seq, eventType, eventInit, DOMException, handlers, isSignal, isAborted, reasonOf, follow, setTimer } = S;
  const EventTarget = win.EventTarget, Event = win.Event;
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
  const onNavigator = (name, value) => S.onNavigator({ get [name]() { S.theNavigator(this); return value; } });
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
  handlers(PermissionStatus.prototype, ['change']);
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

  if (dom && $.platformSecure()) {
    // ---- cookieStore ----

    const isObject = (v) => v !== null && (typeof v === 'object' || typeof v === 'function');
    const SITES = ['strict', 'lax', 'none'];
    const optional = (o, key, convert) => { const v = member(o, key); return v === undefined ? undefined : convert(v); };
    const nullable = (convert) => (v) => v === null ? null : convert(v);
    const finite = (v) => { const n = num(v); if (n - n !== 0) throw new TypeError('The number is not finite'); return n; };
    // A `long long` of Web IDL.
    const whole = (v) => { const n = num(v); return n - n !== 0 ? 0 : n; };
    const site = (v) => { const s = str(v); if (!SITES.includes(s)) throw new TypeError(`'${s}' is not a value of 'sameSite'`); return s; };
    const needed = (v, name) => { if (v === undefined) throw new TypeError(`The member '${name}' is missing`); return v; };
    // A `CookieListItem`: the members that are there, in the order of a dictionary.
    const listItem = (o) => {
      const item = {};
      for (const key of ['domain', 'expires', 'name', 'partitioned', 'path', 'sameSite', 'secure', 'value']) {
        const convert = key === 'domain' ? nullable(usv) : key === 'expires' ? nullable(finite) : key === 'partitioned' || key === 'secure' ? (v) => !!v : key === 'sameSite' ? site : usv;
        const v = optional(o, key, convert);
        if (v !== undefined) item[key] = v;
      }
      return item;
    };
    // The same from Rust (`item` of `cookies.rs`).
    const fromJar = ([name, value, domain, path, expires, secure, sameSite]) => {
      const item = { domain };
      if (expires !== undefined) item.expires = expires;
      item.name = name; item.partitioned = false; item.path = path;
      if (sameSite !== undefined) item.sameSite = sameSite;
      item.secure = secure;
      if (value !== undefined) item.value = value;
      return item;
    };

    class CookieChangeEvent extends Event {
      #changed; #deleted;
      constructor(type, init = undefined) {
        const t = eventType(arguments.length, type), base = eventInit(init);
        const list = (key) => { const v = member(init, key); return Object.freeze(v === undefined ? [] : seq(v, listItem)); };
        const changed = list('changed'), deleted = list('deleted');
        super(t, base);
        this.#changed = changed; this.#deleted = deleted;
      }
      get changed() { return this.#changed; }
      get deleted() { return this.#deleted; }
      static make(what, item) {
        const e = new CookieChangeEvent('change');
        if (what === 'changed') e.#changed = Object.freeze([item]); else e.#deleted = Object.freeze([item]);
        return e;
      }
    }
    const makeChange = CookieChangeEvent.make;
    delete CookieChangeEvent.make;
    define(CookieChangeEvent);

    // The operations whose promise waits, by number. The result comes in a task, after the events of the operation.
    const waiting = new Map();
    let last = 0, store;
    // `work` gives the result of an operation. An exception rejects the promise.
    const operation = (work) => {
      try {
        const result = work(), id = ++last;
        return new Promise((resolve) => { waiting.set(id, () => resolve(result)); $.cookieDone(id); });
      } catch (e) {
        return Promise.reject(e);
      }
    };
    // `(name)` or `(options)` of `get` and `getAll`.
    const query = (args) => {
      const given = args[0];
      if (given !== undefined && given !== null && !isObject(given)) return [usv(given), undefined];
      return [optional(given, 'name', usv), optional(given, 'url', usv)];
    };
    class CookieStore extends EventTarget {
      #ok = true;
      constructor(...args) { only(args[0]); super(); }
      get(name = undefined) {
        return operation(() => {
          this.#ok;
          const [key, url] = query(arguments);
          if (key === undefined && url === undefined) throw new TypeError('The method needs a name or a URL');
          const list = $.cookieList(key, url);
          return list.length === 0 ? null : fromJar(list[0]);
        });
      }
      getAll(name = undefined) {
        return operation(() => { this.#ok; const [key, url] = query(arguments); return $.cookieList(key, url).map(fromJar); });
      }
      set(name, value = undefined) {
        return operation(() => {
          this.#ok;
          need(arguments, 1);
          if (arguments.length > 1) { $.cookieSet(usv(name), usv(value), null, '/', null, null, 'strict'); return; }
          if (name !== undefined && name !== null && !isObject(name)) throw new TypeError('The method needs a name and a value');
          const o = name, domain = optional(o, 'domain', nullable(usv)), expires = optional(o, 'expires', nullable(finite)), maxAge = optional(o, 'maxAge', nullable(whole));
          const key = needed(optional(o, 'name', usv), 'name');
          member(o, 'partitioned');
          const path = optional(o, 'path', usv), sameSite = optional(o, 'sameSite', site), text = needed(optional(o, 'value', usv), 'value');
          if ((expires ?? null) !== null && (maxAge ?? null) !== null) throw new TypeError('A cookie cannot have `expires` and `maxAge`');
          $.cookieSet(key, text, domain ?? null, path ?? '/', expires ?? null, maxAge ?? null, sameSite ?? 'strict');
        });
      }
      delete(name) {
        return operation(() => {
          this.#ok;
          need(arguments, 1);
          if (name !== undefined && name !== null && !isObject(name)) { $.cookieSet(usv(name), null, null, '/', null, null, 'strict'); return; }
          const domain = optional(name, 'domain', nullable(usv)), key = needed(optional(name, 'name', usv), 'name');
          member(name, 'partitioned');
          $.cookieSet(key, null, domain ?? null, optional(name, 'path', usv) ?? '/', null, null, 'strict');
        });
      }
    }
    handlers(CookieStore.prototype, ['change']);
    define(CookieStore);
    hooks.cookieNote = (what, value) => {
      if (what !== 'done') { S.dispatch.call(store, makeChange(what, fromJar(value))); return; }
      const end = waiting.get(value);
      waiting.delete(value);
      end();
    };
    S.mix(win, {
      get cookieStore() {
        if (store === undefined) { store = new CookieStore(secret); $.cookieWatch(); }
        return store;
      },
    });
  }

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

  // ---- scheduler (Prioritized Task Scheduling) ----

  const priorities = ['user-blocking', 'user-visible', 'background'];
  const priorityOf = (v) => {
    const s = str(v);
    if (!priorities.includes(s)) throw new TypeError(`'${s}' is not a priority`);
    return s;
  };
  class TaskPriorityChangeEvent extends Event {
    #previous;
    constructor(type, init) {
      const t = S.eventType(arguments.length, type);
      if (arguments.length < 2) throw new TypeError('The event needs its dictionary');
      const base = S.eventInit(init);
      const previous = member(init, 'previousPriority');
      if (previous === undefined) throw new TypeError('The dictionary needs `previousPriority`');
      super(t, base);
      this.#previous = priorityOf(previous);
    }
    get previousPriority() { return this.#previous; }
  }
  define(TaskPriorityChangeEvent);
  // The priority of a TaskSignal, and the function that changes it. An AbortSignal has no priority.
  let signalPriority, changePriority;
  class TaskSignal extends win.AbortSignal {
    #priority; #changing = false;
    // The signals of `TaskSignal.any` that take the priority of this one.
    #dependents = [];
    constructor(...args) { super(args[0]); this.#priority = args[1]; }
    static any(signals, init = undefined) {
      const given = member(init, 'priority');
      const from = given !== null && typeof given === 'object' && #priority in given ? given : null;
      const s = new TaskSignal(secret, from !== null ? from.#priority : given === undefined ? 'user-visible' : priorityOf(given));
      const both = win.AbortSignal.any(signals);
      if (isAborted(both)) S.abortSignal(s, reasonOf(both));
      else follow(both, () => S.abortSignal(s, reasonOf(both)));
      if (from !== null) from.#dependents.push(s);
      return s;
    }
    static {
      signalPriority = (s) => (#priority in s ? s.#priority : null);
      changePriority = (signal, priority) => {
        if (signal.#changing) fail('NotAllowedError', 'The priority changes now');
        // A list and no recursion: a script selects the length of a chain of dependent signals. The signals of the list
        // change, and each entry has the place of the next dependent signal.
        const list = [];
        const enter = (s) => {
          const previousPriority = s.#priority;
          if (previousPriority === priority) return;
          s.#changing = true;
          s.#priority = priority;
          list.push({ s, next: 0 });
          move(s);
          S.dispatch.call(s, new TaskPriorityChangeEvent('prioritychange', { __proto__: null, previousPriority }));
        };
        enter(signal);
        while (list.length !== 0) {
          const top = list[list.length - 1];
          if (top.next < top.s.#dependents.length) {
            enter(top.s.#dependents[top.next++]);
          } else {
            top.s.#changing = false;
            list.pop();
          }
        }
      };
    }
    get priority() { return this.#priority; }
  }
  handlers(TaskSignal.prototype, ['prioritychange']);
  define(TaskSignal);
  class TaskController extends win.AbortController {
    #signal;
    constructor(init = undefined) {
      const given = member(init, 'priority');
      const signal = new TaskSignal(secret, given === undefined ? 'user-visible' : priorityOf(given));
      super(secret, signal);
      this.#signal = signal;
    }
    setPriority(priority) {
      const signal = this.#signal;
      need(arguments, 1);
      changePriority(signal, priorityOf(priority));
    }
  }
  define(TaskController);

  // The tasks that wait: for each priority the continuations of `yield`, and then the tasks of `postTask`. A task is
  // `{ priority, signal, order, continuation, run, reject }`. `signal` is the TaskSignal that gives the priority, or null.
  const waiting = priorities.flatMap(() => [new Set(), new Set()]);
  const placeOf = (task) => waiting[2 * priorities.indexOf(task.signal === null ? task.priority : signalPriority(task.signal)) + (task.continuation ? 0 : 1)];
  let order = 0;
  // The task of `scheduler` that runs now, with the number of the task of the page: `yield` takes its priority.
  let current = null, currentNumber = 0;
  // One task of the page runs one task of the scheduler.
  const step = () => {
    const from = waiting.find((s) => s.size !== 0);
    if (from === undefined) return;
    const [task] = from;
    from.delete(task);
    current = task;
    currentNumber = $.taskNumber();
    task.run();
  };
  // `abort` is the signal that ends the task, or undefined. `priority` is a fixed priority, or null for the one of
  // the signal.
  const enqueue = (task, abort) => {
    if (abort !== undefined && isAborted(abort)) return;
    task.order = order++;
    placeOf(task).add(task);
    S.soon(step);
  };
  // A change of the priority of a signal moves its tasks. The tasks of a priority keep their order.
  const move = (signal) => {
    const moved = [];
    for (const set of waiting) for (const task of set) if (task.signal === signal) { set.delete(task); moved.push(task); }
    for (const to of new Set(moved.map(placeOf))) {
      const all = [...to, ...moved.filter((t) => placeOf(t) === to)].sort((a, b) => a.order - b.order);
      to.clear();
      for (const task of all) to.add(task);
    }
  };
  const hasPriority = (signal) => signal !== undefined && signalPriority(signal) !== null;
  // A task and its promise. `start` gives the task to the queue, now or after a delay.
  const makeTask = (priority, abort, continuation, body, start) => new Promise((resolve, reject) => {
    const task = { priority: priority === null ? 'user-visible' : priority, signal: priority === null && hasPriority(abort) ? abort : null, abort, order: 0, continuation, run: null };
    let ended = false;
    task.run = () => {
      ended = true;
      try {
        resolve(body());
      } catch (e) {
        reject(e);
      }
    };
    if (abort !== undefined) {
      follow(abort, () => {
        if (ended) return;
        for (const set of waiting) set.delete(task);
        reject(reasonOf(abort));
      });
    }
    start(task);
  });
  class Scheduler {
    #ok = true;
    constructor(...args) { only(args[0]); }
    postTask(callback, options = undefined) {
      try {
        this.#ok;
        need(arguments, 1);
        if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
        const given = member(options, 'delay');
        const delay = given === undefined ? 0 : Math.trunc(num(given));
        if (!(delay >= 0 && delay <= Number.MAX_SAFE_INTEGER)) throw new TypeError('The delay is out of range');
        const wanted = member(options, 'priority');
        const priority = wanted === undefined ? null : priorityOf(wanted);
        const abort = signalOf(options);
        if (abort !== undefined && isAborted(abort)) throw reasonOf(abort);
        return makeTask(priority, abort, false, () => callback(), (task) => {
          if (delay === 0) enqueue(task, abort);
          else setTimer(false, () => enqueue(task, abort), Math.min(delay, 0x7FFFFFFF), []);
        });
      } catch (e) {
        return Promise.reject(e);
      }
    }
    yield() {
      try {
        this.#ok;
        // Only the same task of the page gives its priority and its signal, also in the microtasks after it.
        const from = current !== null && currentNumber === $.taskNumber() ? current : null;
        const abort = from === null ? undefined : from.abort;
        if (abort !== undefined && isAborted(abort)) throw reasonOf(abort);
        return makeTask(from === null || from.signal !== null ? null : from.priority, abort, true, () => undefined, (task) => enqueue(task, abort));
      } catch (e) {
        return Promise.reject(e);
      }
    }
  }
  define(Scheduler);
  const scheduler = new Scheduler(secret);
  $.replaceable({ get scheduler() { return scheduler; } });
})
