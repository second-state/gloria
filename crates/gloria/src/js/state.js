// The state of a page that a script reads and changes: `history.pushState`, `popstate`, `hashchange`, the events of
// the life of a document, `localStorage`, `sessionStorage`, `document.referrer`, the visibility, `window.open`, and
// `window.close`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`state.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, dispatch } = S;
  const Event = win.Event, JSON = win.JSON;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- The events ----

  class PopStateEvent extends Event {
    #state;
    constructor(type, init = {}) {
      super(type, init);
      this.#state = init && init.state !== undefined ? init.state : null;
    }
    get state() { return this.#state; }
    get hasUAVisualTransition() { return false; }
  }
  class HashChangeEvent extends Event {
    #urls;
    constructor(type, init = {}) {
      super(type, init);
      this.#urls = [init && init.oldURL !== undefined ? String(init.oldURL) : '', init && init.newURL !== undefined ? String(init.newURL) : ''];
    }
    get oldURL() { return this.#urls[0]; }
    get newURL() { return this.#urls[1]; }
  }
  class PageTransitionEvent extends Event {
    #persisted;
    constructor(type, init = {}) {
      super(type, init);
      this.#persisted = Boolean(init && init.persisted);
    }
    get persisted() { return this.#persisted; }
  }
  class BeforeUnloadEvent extends Event {
    #value = '';
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super('beforeunload', { cancelable: true });
    }
    get returnValue() { return this.#value; }
    set returnValue(v) { this.#value = String(v); }
  }
  class StorageEvent extends Event {
    #f;
    constructor(type, init = {}) {
      super(type, init);
      const i = init === null || init === undefined ? {} : init;
      const text = (v) => (v === undefined || v === null ? null : String(v));
      this.#f = { key: text(i.key), oldValue: text(i.oldValue), newValue: text(i.newValue), url: i.url === undefined ? '' : String(i.url), storageArea: i.storageArea === undefined ? null : i.storageArea };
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
    if (url !== undefined && url !== null) {
      const base = $.url('');
      const u = $.urlParse(String(url).toWellFormed(), base ? base[0] : undefined);
      // The new URL can differ from the URL of the document only in the path, the query, and the fragment.
      const same = u !== null && here !== null && [1, 2, 3, 4].every((i) => u[i] === here[i]) && (here[10] !== 'null' || (u[7] === here[7] && u[8] === here[8]));
      if (!same) fail('SecurityError', `A history entry of this document cannot have the URL '${url}'`);
      target = u[0];
    }
    $.state('push', text, target, replace);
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
    pushState: { value(data, unused, url) { change(data, url, false); }, writable: true, enumerable: true, configurable: true },
    replaceState: { value(data, unused, url) { change(data, url, true); }, writable: true, enumerable: true, configurable: true },
    // The page gives a history entry its scroll position back. The value `manual` is stored and not used.
    scrollRestoration: { value: 'auto', writable: true, enumerable: true, configurable: true },
  });

  // Rust calls this function for an event of the session history or of the life of the document.
  hooks.stateEvent = (kind, a, b) => {
    switch (kind) {
      case 'popstate':
        current = parse(a);
        loaded = true;
        dispatch.call(win, new PopStateEvent('popstate', { state: current }));
        return false;
      case 'fragment':
        // A navigation to a fragment makes an entry without a state.
        current = null;
        loaded = true;
        return false;
      case 'hashchange':
        dispatch.call(win, new HashChangeEvent('hashchange', { oldURL: a, newURL: b }));
        return false;
      case 'pagehide':
        dispatch.call(win, new PageTransitionEvent('pagehide', { persisted: false }));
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
      index = Number(index) >>> 0;
      return index < keys.length ? keys[index] : null;
    }
    getItem(key) { return $.storage(area(this), 'get', String(key)); }
    setItem(key, value) {
      if (arguments.length < 2) throw new TypeError('setItem needs a key and a value');
      if (!$.storage(area(this), 'set', String(key), String(value))) fail('QuotaExceededError', 'The storage of this origin is full');
    }
    removeItem(key) { $.storage(area(this), 'remove', String(key)); }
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
  expose('open', (url = '', name = '') => {
    url = String(url);
    name = String(name);
    const frame = name === '' || name.toLowerCase() === '_blank' ? null : $.frameTarget(name);
    if (frame !== null ? url !== '' : url !== '' && url !== 'about:blank') $.state('open', url, name);
    return frame;
  });
  expose('close', () => { $.state('close'); });
})
