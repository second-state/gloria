// The state of a page that a script reads and changes: `history.pushState`, `popstate`, `hashchange`, the events of
// the life of a document, `localStorage`, `sessionStorage`, `document.referrer`, the visibility, `window.open`, and
// `window.close`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`state.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { mix, secret, expose, fail, dispatch, str, usv, num, member, eventType, eventInit } = S;
  const Event = win.Event, JSON = win.JSON, doc = win.document;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- The events ----

  class PopStateEvent extends Event {
    #state;
    constructor(type, init = undefined) {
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
    constructor(type, init = undefined) {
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
    constructor(type, init = undefined) {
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
    constructor(type, init = undefined) {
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
    initStorageEvent(type, bubbles = false, cancelable = false, key = null, oldValue = null, newValue = null, url = '', storageArea = null) {
      this.#f;
      S.needs(arguments, 1);
      const text = (v) => (v === null ? null : str(v));
      [type, key, oldValue, newValue, url] = [str(type), text(key), text(oldValue), text(newValue), usv(url)];
      if ($.setEvent(this, type, bubbles, cancelable)) this.#f = { key, oldValue, newValue, url, storageArea };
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
  // The URL that this document gets for `url`, a URL text (relative to the base URL). The second value is false if the
  // document cannot have the URL: it can differ from the URL of the document only in the path, the query, and the
  // fragment (HTML Standard, "can have its URL rewritten").
  const rewrite = S.rewrite = (url) => {
    const here = $.urlParse($.documentURL()), base = $.url('');
    const u = $.urlParse(url, base ? base[0] : undefined);
    const same = u !== null && here !== null && [1, 2, 3, 4].every((i) => u[i] === here[i]) && ((here[10] !== 'null' && here[1] !== 'blob:') || (u[7] === here[7] && u[8] === here[8]));
    return [u === null ? url : u[0], same];
  };
  // The text of the structured clone of a value. The page keeps it, so that a later document of the same entry can
  // read the state. The text is the record list of the algorithm, thus a Map, a Date, and a cycle are correct states.
  S.stateText = (value) => JSON.stringify(S.serialize(value, true));
  S.stateValue = (text) => S.deserialize(JSON.parse(text));
  // Puts an entry into the session history (`$.state('push')`).
  const push = S.pushEntry = (text, url, replace, same, navText, fragment) => {
    // Rust checks the size of the state and the room for it before the URL (`js/state.rs`).
    switch ($.state('push', text, url, replace, same, navText, fragment)) {
      case 'size': fail('DataCloneError', 'The state is larger than 16 MiB');
      case 'memory': fail('DataCloneError', 'The page has no memory for the state');
      case 'url': fail('SecurityError', `A history entry of this document cannot have the URL '${url}'`);
    }
  };
  // `url` is converted: a string, `undefined`, or `null`.
  const change = (data, url, replace) => {
    let text = null;
    let copy = null;
    if (data !== undefined && data !== null) {
      const records = S.serialize(data, true);
      text = JSON.stringify(records);
      copy = S.deserialize(records);
    }
    const here = $.urlParse($.documentURL());
    const [target, same] = url === undefined || url === null ? [here ? here[0] : $.documentURL(), true] : rewrite(url);
    const commit = (to, over, navText) => {
      push(text, to, over, same, navText, false);
      current = copy;
      loaded = true;
    };
    // The listeners of `navigate` can cancel the change (`navigation.js`).
    if (same) S.classicEntry(target, replace, commit);
    else commit(target, replace, null);
  };
  const mine = (v) => { if (v !== S.history) throw new TypeError('Illegal invocation'); };
  mix(win.History.prototype, {
    get state() {
      mine(this);
      if (!loaded) { current = parse($.state('initial')); loaded = true; }
      return current;
    },
    pushState(data, unused, url = undefined) { mine(this); str(unused); change(data, url === undefined || url === null ? url : usv(url), false); },
    replaceState(data, unused, url = undefined) { mine(this); str(unused); change(data, url === undefined || url === null ? url : usv(url), true); },
  });

  // Sets the state of the current entry without an event, for a new entry of the Navigation API.
  S.clearState = () => { current = null; loaded = true; };
  const popstate = S.popstate = (state) => {
    current = state;
    loaded = true;
    dispatch.call(win, new PopStateEvent('popstate', { __proto__: null, state }));
  };
  const hashchange = S.hashchange = (oldURL, newURL) => { dispatch.call(win, new HashChangeEvent('hashchange', { __proto__: null, oldURL, newURL })); };
  // True while the document gets the events of its end: a script cannot start a navigation then.
  S.unloading = false;
  const unloadEvent = (event) => {
    S.unloading = true;
    try { return dispatch.call(win, event); } finally { S.unloading = false; }
  };

  // Rust calls this function for an event of the session history or of the life of the document.
  hooks.stateEvent = (kind, a, b) => {
    switch (kind) {
      case 'popstate':
        // `b`: the navigation made an entry.
        if (b) S.navigated(b);
        popstate(parse(a));
        return false;
      case 'hashchange':
        hashchange(a, b);
        return false;
      case 'traversed':
        S.navigated('traverse');
        return false;
      // A traversal has no entry (`a` is its key), or the navigation ended without a document.
      case 'lost': case 'abort':
        S.navigationEnded(a);
        return false;
      case 'pagehide':
        unloadEvent(new PageTransitionEvent('pagehide', { __proto__: null, persisted: false }));
        return false;
      case 'unload':
        unloadEvent(new Event('unload'));
        return false;
      case 'beforeunload': {
        const event = new BeforeUnloadEvent(secret);
        unloadEvent(event);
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
  mix(win, { get localStorage() { return local; }, get sessionStorage() { return session; } });

  // ---- The document and the window ----

  mix(win.Document.prototype, {
    get referrer() { return $.state('referrer'); },
    get characterSet() { return $.state('encoding'); },
    get charset() { return $.state('encoding'); },
    get inputEncoding() { return $.state('encoding'); },
    get hidden() { return this !== doc || !$.state('visible'); },
    get visibilityState() { return this === doc && $.state('visible') ? 'visible' : 'hidden'; },
  });
  // The page has one view. The host gets the URL (`PageEvent::OpenUrlRequest`) and decides; the script gets no window.
  // A name of a frame navigates that frame, and the result is its window.
  const openWindow = { open: (url = '', name = '', features = '') => {
    url = usv(url);
    name = str(name);
    // The page has no window features. The argument is converted only.
    str(features);
    const frame = name === '' || name.toLowerCase() === '_blank' ? null : $.frameTarget(name);
    if (frame !== null ? url !== '' : url !== '' && url !== 'about:blank') $.state('open', url, name);
    return frame;
  } }.open;
  expose('open', openWindow);
  S.openWindow = openWindow;
  mix(win, { close() { $.state('close'); }, print() { $.state('print'); } });
})
