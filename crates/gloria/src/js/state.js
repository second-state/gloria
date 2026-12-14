// The state of a page that a script reads and changes: `history.pushState`, `popstate`, `hashchange`, the events of
// the life of a document, `localStorage`, `sessionStorage`, `document.referrer`, the visibility, `window.open`, and
// `window.close`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`state.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, dispatch, str, usv, num, member, eventType, eventInit } = S;
  const Event = win.Event, JSON = win.JSON;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- The events ----

  class PopStateEvent extends Event {
    #state;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      // The members of `PopStateEventInit`, in the order of the standard. The page has no visual transition.
      member(init, 'hasUAVisualTransition');
      const state = member(init, 'state');
      super(t, base);
      this.#state = state === undefined ? null : state;
    }
    get state() { return this.#state; }
    get hasUAVisualTransition() { return false; }
  }
  class HashChangeEvent extends Event {
    #urls;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      // The members of `HashChangeEventInit`, in the order of the standard.
      const newURL = member(init, 'newURL');
      const newText = newURL === undefined ? '' : usv(newURL);
      const oldURL = member(init, 'oldURL');
      const oldText = oldURL === undefined ? '' : usv(oldURL);
      super(t, base);
      this.#urls = [oldText, newText];
    }
    get oldURL() { return this.#urls[0]; }
    get newURL() { return this.#urls[1]; }
  }
  class PageTransitionEvent extends Event {
    #persisted;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      const persisted = !!member(init, 'persisted');
      super(t, base);
      this.#persisted = persisted;
    }
    get persisted() { return this.#persisted; }
  }
  class BeforeUnloadEvent extends Event {
    #value = '';
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super('beforeunload', { __proto__: null, cancelable: true });
    }
    get returnValue() { return this.#value; }
    set returnValue(v) { this.#value = str(v); }
  }
  class StorageEvent extends Event {
    #f;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      // The members of `StorageEventInit`, in the order of the standard.
      const text = (v) => (v === undefined || v === null ? null : str(v));
      const key = text(member(init, 'key'));
      const newValue = text(member(init, 'newValue'));
      const oldValue = text(member(init, 'oldValue'));
      const storageArea = member(init, 'storageArea');
      const url = member(init, 'url');
      const urlText = url === undefined ? '' : usv(url);
      super(t, base);
      this.#f = { key, oldValue, newValue, url: urlText, storageArea: storageArea === undefined ? null : storageArea };
    }
    get key() { return this.#f.key; }
    get oldValue() { return this.#f.oldValue; }
    get newValue() { return this.#f.newValue; }
    get url() { return this.#f.url; }
    get storageArea() { return this.#f.storageArea; }
  }
  for (const [name, C] of Object.entries({ PopStateEvent, HashChangeEvent, PageTransitionEvent, BeforeUnloadEvent, StorageEvent })) {
    tag(C, name);
    expose(name, C);
  }

  // ---- history ----

  // The state of the current entry. It is read from the page one time: a document that comes back has the state
  // of its entry.
  let current = null;
  let loaded = false;
  const parse = (text) => (text === null || text === '' ? null : S.deserialize(JSON.parse(text)));
  // `url` is converted: a string, `undefined`, or `null`.
  const change = (data, url, replace) => {
    // The page keeps the state as text, so that a later document of the same entry can read it. The text is the
    // record list of the structured clone algorithm, thus a Map, a Date, and a cycle are correct states.
    let text = null;
    let copy = null;
    if (data !== undefined && data !== null) {
      const records = S.serialize(data, true);
      text = JSON.stringify(records);
      copy = S.deserialize(records);
    }
    const here = $.urlParse($.documentURL());
    let target = here ? here[0] : $.documentURL();
    let same = true;
    if (url !== undefined && url !== null) {
      const base = $.url('');
      const u = $.urlParse(url, base ? base[0] : undefined);
      // The new URL can differ from the URL of the document only in the path, the query, and the fragment.
      same = u !== null && here !== null && [1, 2, 3, 4].every((i) => u[i] === here[i]) && (here[10] !== 'null' || (u[7] === here[7] && u[8] === here[8]));
      if (same) target = u[0];
    }
    // Rust checks the size of the state and the room for it before the URL (`js/state.rs`).
    switch ($.state('push', text, target, replace, same)) {
      case 'size': fail('DataCloneError', 'The state is larger than 16 MiB');
      case 'memory': fail('DataCloneError', 'The page has no memory for the state');
      case 'url': fail('SecurityError', `A history entry of this document cannot have the URL '${url}'`);
    }
    current = copy;
    loaded = true;
  };
  Object.defineProperties(win.History.prototype, {
    state: {
      get() {
        if (!loaded) { current = parse($.state('initial')); loaded = true; }
        return current;
      },
      enumerable: true,
      configurable: true,
    },
    pushState: { value(data, unused, url) { str(unused); change(data, url === undefined || url === null ? url : usv(url), false); }, writable: true, enumerable: true, configurable: true },
    replaceState: { value(data, unused, url) { str(unused); change(data, url === undefined || url === null ? url : usv(url), true); }, writable: true, enumerable: true, configurable: true },
    // The page gives a history entry its scroll position back. The value `manual` is stored and not used.
    scrollRestoration: { value: 'auto', writable: true, enumerable: true, configurable: true },
  });

  // Rust calls this function for an event of the session history or of the life of the document.
  hooks.stateEvent = (kind, a, b) => {
    switch (kind) {
      case 'popstate':
        current = parse(a);
        loaded = true;
        dispatch.call(win, new PopStateEvent('popstate', { __proto__: null, state: current }));
        return false;
      case 'fragment':
        // A navigation to a fragment makes an entry without a state.
        current = null;
        loaded = true;
        return false;
      case 'hashchange':
        dispatch.call(win, new HashChangeEvent('hashchange', { __proto__: null, oldURL: a, newURL: b }));
        return false;
      case 'pagehide':
        dispatch.call(win, new PageTransitionEvent('pagehide', { __proto__: null, persisted: false }));
        return false;
      case 'unload':
        dispatch.call(win, new Event('unload'));
        return false;
      case 'beforeunload': {
        const event = new BeforeUnloadEvent(secret);
        dispatch.call(win, event);
        return event.defaultPrevented || event.returnValue !== '';
      }
      default:
        return false;
    }
  };

  // ---- localStorage and sessionStorage ----

  // The Storage objects and their proxies. The value is true for `sessionStorage`.
  const areas = new WeakMap();
  const area = (self) => {
    const session = areas.get(self);
    if (session === undefined) throw new TypeError('Illegal invocation');
    return session;
  };
  class Storage {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get length() { return $.storage(area(this), 'keys').length; }
    key(index) {
      const keys = $.storage(area(this), 'keys');
      index = num(index) >>> 0;
      return index < keys.length ? keys[index] : null;
    }
    getItem(key) { return $.storage(area(this), 'get', str(key)); }
    setItem(key, value) {
      if (arguments.length < 2) throw new TypeError('setItem needs a key and a value');
      const k = str(key);
      if (!$.storage(area(this), 'set', k, str(value))) fail('QuotaExceededError', 'The storage of this origin is full');
    }
    removeItem(key) { $.storage(area(this), 'remove', str(key)); }
    clear() { $.storage(area(this), 'clear'); }
  }
  tag(Storage, 'Storage');
  expose('Storage', Storage);
  // An item is also a property of the object (`localStorage.name`). The members of the interface come first.
  const storageObject = (session) => {
    const target = new Storage(secret);
    const named = (key) => typeof key === 'string' && !(key in Storage.prototype);
    const proxy = new Proxy(target, {
      get(t, key) {
        if (!named(key)) return Reflect.get(t, key, t);
        const value = t.getItem(key);
        return value === null ? undefined : value;
      },
      set(t, key, value) {
        if (typeof key !== 'string') return Reflect.set(t, key, value, t);
        t.setItem(key, value);
        return true;
      },
      has(t, key) { return !named(key) ? Reflect.has(t, key) : t.getItem(key) !== null; },
      deleteProperty(t, key) {
        if (typeof key === 'string') t.removeItem(key);
        return true;
      },
      ownKeys(t) { return $.storage(session, 'keys'); },
      getOwnPropertyDescriptor(t, key) {
        if (typeof key !== 'string') return undefined;
        const value = t.getItem(key);
        return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true };
      },
      defineProperty(t, key, descriptor) {
        if (typeof key !== 'string' || !('value' in descriptor)) return false;
        t.setItem(key, descriptor.value);
        return true;
      },
    });
    areas.set(target, session);
    areas.set(proxy, session);
    return proxy;
  };
  const local = storageObject(false), session = storageObject(true);
  Object.defineProperty(win, 'localStorage', { get: () => local, enumerable: true, configurable: true });
  Object.defineProperty(win, 'sessionStorage', { get: () => session, enumerable: true, configurable: true });

  // ---- The document and the window ----

  Object.defineProperties(win.Document.prototype, {
    referrer: { get() { return $.state('referrer'); }, enumerable: true, configurable: true },
    characterSet: { get() { return $.state('encoding'); }, enumerable: true, configurable: true },
    charset: { get() { return $.state('encoding'); }, enumerable: true, configurable: true },
    inputEncoding: { get() { return $.state('encoding'); }, enumerable: true, configurable: true },
    hidden: { get() { return !$.state('visible'); }, enumerable: true, configurable: true },
    visibilityState: { get() { return $.state('visible') ? 'visible' : 'hidden'; }, enumerable: true, configurable: true },
  });
  // The page has one view. The host gets the URL (`PageEvent::OpenUrlRequest`) and decides; the script gets no window.
  // A name of a frame navigates that frame, and the result is its window.
  expose('open', (url = '', name = '', features = '') => {
    url = usv(url);
    name = str(name);
    // The page has no window features. The argument is converted only.
    str(features);
    const frame = name === '' || name.toLowerCase() === '_blank' ? null : $.frameTarget(name);
    if (frame !== null ? url !== '' : url !== '' && url !== 'about:blank') $.state('open', url, name);
    return frame;
  });
  expose('close', () => { $.state('close'); });
})
