// The Navigation API (HTML Standard, section 7.2.6): `window.navigation`, the entries of the session history, and the
// event `navigate`, whose listeners can cancel a navigation or take it (`intercept()`).
//
// The session history is in Rust (`navigate.rs`, `navigation.rs`). This file keeps one object for each entry that the
// document sees. A document that does not read `window.navigation` does no work here (`used`).
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that Rust
// calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { P, mix, secret, expose, fail, dispatch, str, usv, member, needs, eventType, eventInit, exposeEvents, handlers, tag, isSignal, isNode, localNameOf, DOMException } = S;
  const { Event, ErrorEvent, AbortController } = win;
  const doc = win.document;
  const activeElement = Object.getOwnPropertyDescriptor(P('Document'), 'activeElement').get;
  const prevented = Object.getOwnPropertyDescriptor(Event.prototype, 'defaultPrevented').get;
  const own = (key) => { if (key !== secret) throw new TypeError('Illegal constructor'); };
  const then = Promise.prototype.then;
  const aborted = () => new DOMException('The navigation was aborted', 'AbortError');
  const invalid = (text) => new DOMException(text, 'InvalidStateError');

  // True after the first read of `window.navigation`.
  let used = false;
  // The entries that the document sees, the index of the current one, and the number of this version of the list.
  let list = [], at = -1, version = -1;
  // False after the document went away.
  let alive = true;
  // The entries that left the list and wait for their event `dispose`.
  let gone = [];
  // The navigation that did not end: a record of `fire`.
  let ongoing = null;
  let transition = null, activation = null;
  // The traversals that wait for the page, by the key of their entry.
  const upcoming = new Map();

  // ---- The entries ----

  let factsOf;
  class NavigationHistoryEntry extends win.EventTarget {
    // `{ key, id, url, same, index, text }`. `text` is the state of an entry that left the session history.
    #f;
    constructor(key, facts) { own(key); super(); this.#f = facts; }
    get url() { return this.#f.url; }
    get key() { return this.#f.key; }
    get id() { return this.#f.id; }
    get index() { refresh(); return this.#f.index; }
    get sameDocument() { return this.#f.same; }
    getState() { return valueOf(textOf(this.#f)); }
    static { factsOf = (e) => e.#f; }
  }
  handlers(NavigationHistoryEntry.prototype, ['dispose']);
  const textOf = (f) => (f.text === undefined ? $.nav('state', f.id) : f.text);
  const valueOf = (text) => (text === null ? undefined : S.stateValue(text));

  // Reads the list of Rust again if it changed. An entry keeps its object.
  const refresh = () => {
    const now = $.nav('list', version);
    if (now === true) return;
    const old = list;
    alive = now !== undefined;
    list = [];
    at = -1;
    version = -1;
    if (alive && now !== null) {
      version = now[0];
      at = now[1];
      const known = new Map();
      for (const e of old) known.set(factsOf(e).id, e);
      for (let i = 2; i < now.length; i += 4) {
        const index = list.length, id = now[i + 1];
        let e = known.get(id);
        if (e === undefined) e = new NavigationHistoryEntry(secret, { key: now[i], id, url: now[i + 2], same: now[i + 3], index, text: undefined });
        else { factsOf(e).index = index; factsOf(e).same = now[i + 3]; known.delete(id); }
        list[index] = e;
      }
      for (const e of known.values()) {
        const f = factsOf(e);
        f.index = -1;
        if (f.text === undefined) f.text = null;
        gone[gone.length] = e;
      }
    }
  };
  // The entries that a new entry removes keep their state: a listener of `dispose` can read it.
  const keepStates = (replace) => {
    refresh();
    for (let i = replace ? at : at + 1; i >= 0 && i < (replace ? at + 1 : list.length); i++) {
      const f = factsOf(list[i]);
      f.text = $.nav('state', f.id);
    }
  };
  const current = () => { refresh(); return list[at] ?? null; };

  // ---- The other objects ----

  class NavigationDestination {
    // `{ url, key, id, index, text, same }`.
    #d;
    constructor(key, d) { own(key); this.#d = d; }
    get url() { return this.#d.url; }
    get key() { return this.#d.key; }
    get id() { return this.#d.id; }
    get index() { return this.#d.index; }
    get sameDocument() { return this.#d.same; }
    getState() { return valueOf(this.#d.text); }
    static is(v) { return v !== null && typeof v === 'object' && #d in v; }
  }
  const isDestination = NavigationDestination.is;
  delete NavigationDestination.is;
  class NavigationTransition {
    // `{ type, from, to, committed, finished }`.
    #t;
    constructor(key, t) { own(key); this.#t = t; }
    get navigationType() { return this.#t.type; }
    get from() { return this.#t.from; }
    get to() { return this.#t.to; }
    get committed() { return this.#t.committed.promise; }
    get finished() { return this.#t.finished.promise; }
  }
  class NavigationActivation {
    #a;
    constructor(key, a) { own(key); this.#a = a; }
    get entry() { return this.#a.entry; }
    get from() { return this.#a.from; }
    get navigationType() { return this.#a.type; }
  }

  // ---- The events ----

  const TYPES = ['push', 'replace', 'reload', 'traverse'];
  const typeArg = (v) => {
    v = str(v);
    if (!TYPES.includes(v)) throw new TypeError(`'${v}' is not a type of a navigation`);
    return v;
  };
  const choice = (options, name) => {
    let v = member(options, name);
    if (v === undefined) return undefined;
    v = str(v);
    if (v !== 'after-transition' && v !== 'manual') throw new TypeError(`'${v}' is not a value of '${name}'`);
    return v;
  };
  const callback = (options, name) => {
    const f = member(options, name);
    if (f !== undefined && typeof f !== 'function') throw new TypeError(`The member '${name}' is not a function`);
    return f;
  };

  class NavigationCurrentEntryChangeEvent extends Event {
    #f;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      needs(arguments, 2);
      const base = eventInit(init);
      // The members of the dictionary, in the order of the standard.
      const from = member(init, 'from');
      if (from === null || typeof from !== 'object' || !isEntry(from)) throw new TypeError("The member 'from' is not a NavigationHistoryEntry");
      const kind = member(init, 'navigationType');
      const navigationType = kind === undefined || kind === null ? null : typeArg(kind);
      super(t, base);
      this.#f = { from, navigationType };
    }
    get navigationType() { return this.#f.navigationType; }
    get from() { return this.#f.from; }
  }
  const isEntry = (v) => { try { return factsOf(v) !== undefined; } catch { return false; } };

  // The record of `fire` for an event of the page.
  const records = new WeakMap();
  const recordOf = (event) => {
    const n = records.get(event);
    if (n === undefined) fail('SecurityError', 'A script made the event');
    return n;
  };
  class NavigateEvent extends Event {
    #f;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      needs(arguments, 2);
      const base = eventInit(init);
      const canIntercept = !!member(init, 'canIntercept');
      const destination = member(init, 'destination');
      if (!isDestination(destination)) throw new TypeError("The member 'destination' is not a NavigationDestination");
      const text = member(init, 'downloadRequest');
      const downloadRequest = text === undefined || text === null ? null : str(text);
      const formData = member(init, 'formData') ?? null;
      if (formData !== null && !S.isFormData(formData)) throw new TypeError("The member 'formData' is not a FormData");
      const hasUAVisualTransition = !!member(init, 'hasUAVisualTransition');
      const hashChange = !!member(init, 'hashChange');
      const info = member(init, 'info');
      const kind = member(init, 'navigationType');
      const navigationType = kind === undefined ? 'push' : typeArg(kind);
      const signal = member(init, 'signal');
      if (!isSignal(signal)) throw new TypeError("The member 'signal' is not an AbortSignal");
      const sourceElement = member(init, 'sourceElement') ?? null;
      if (sourceElement !== null && !(isNode(sourceElement) && $.kind(sourceElement) === 1)) throw new TypeError("The member 'sourceElement' is not an Element");
      const userInitiated = !!member(init, 'userInitiated');
      super(t, base);
      this.#f = { canIntercept, destination, downloadRequest, formData, hasUAVisualTransition, hashChange, info, navigationType, signal, sourceElement, userInitiated };
    }
    get navigationType() { return this.#f.navigationType; }
    get destination() { return this.#f.destination; }
    get canIntercept() { return this.#f.canIntercept; }
    get userInitiated() { return this.#f.userInitiated; }
    get hashChange() { return this.#f.hashChange; }
    get signal() { return this.#f.signal; }
    get formData() { return this.#f.formData; }
    get downloadRequest() { return this.#f.downloadRequest; }
    get info() { return this.#f.info; }
    get hasUAVisualTransition() { return this.#f.hasUAVisualTransition; }
    // An element of a shadow tree does not go out of the tree.
    get sourceElement() { const el = this.#f.sourceElement; return el === null ? null : $.retarget(el, doc); }
    intercept(options = undefined) {
      const { canIntercept } = this.#f;
      // The members of `NavigationInterceptOptions`, in the order of the standard.
      const focusReset = choice(options, 'focusReset'), handler = callback(options, 'handler');
      const precommit = callback(options, 'precommitHandler'), scroll = choice(options, 'scroll');
      const n = recordOf(this);
      if (!canIntercept) fail('SecurityError', 'The document cannot take this navigation');
      if (!n.open || n.ended || prevented.call(this)) throw invalid('The event ended, or a listener canceled it');
      if (precommit !== undefined) {
        if (!n.cancelable) throw invalid('A listener cannot hold this navigation');
        n.precommit[n.precommit.length] = precommit;
      }
      n.taken = true;
      if (handler !== undefined) n.handlers[n.handlers.length] = handler;
      if (focusReset !== undefined) n.focusReset = focusReset;
      if (scroll !== undefined) n.scroll = scroll;
    }
    scroll() {
      this.#f;
      const n = recordOf(this);
      if (!n.taken || !n.committed || n.ended || n.scrolled) throw invalid('The document does not scroll for this event now');
      settleScroll(n);
    }
  }
  exposeEvents({ NavigateEvent, NavigationCurrentEntryChangeEvent });

  // The object of a precommit handler: it can change the destination before the document gets the URL.
  class NavigationPrecommitController {
    #n;
    constructor(key, n) { own(key); this.#n = n; }
    redirect(url, options = undefined) {
      const n = this.#n;
      needs(arguments, 1);
      url = usv(url);
      const { history, info, state, hasInfo } = navigateOptions(options);
      if (n.committed || n.ended) throw invalid('The navigation cannot change its destination now');
      if (n.type !== 'push' && n.type !== 'replace') throw invalid('Only a new entry can have another destination');
      if ($.url(url) === null) fail('SyntaxError', 'The URL is not valid');
      const [target, same] = S.rewrite(url);
      if (!same) fail('SecurityError', 'The document cannot have this URL');
      const text = state === undefined ? n.destination.text : S.stateText(state);
      if (history !== 'auto') n.type = history;
      if (hasInfo) n.info = info;
      n.destination.text = text;
      n.destination.url = target;
    }
    addHandler(handler) {
      const n = this.#n;
      needs(arguments, 1);
      if (typeof handler !== 'function') throw new TypeError('The handler is not a function');
      if (n.committed || n.ended) throw invalid('The navigation has its entry already');
      n.handlers[n.handlers.length] = handler;
    }
  }
  for (const [name, C] of Object.entries({ NavigationHistoryEntry, NavigationDestination, NavigationTransition, NavigationActivation, NavigationPrecommitController })) {
    tag(C, name);
    expose(name, C);
  }

  // ---- The algorithm ----

  // The decisions of `fire`. Rust has the same numbers (`Page::navigate_event`).
  const GO = 0, STOP = 1, TAKEN = 2, WAITS = 3;
  const quiet = (p) => { p.then(undefined, () => {}); };
  // The promises of one call of `navigate()`, `reload()`, `back()`, `forward()`, or `traverseTo()`.
  const newTracker = (info) => {
    const t = { info, committed: Promise.withResolvers(), finished: Promise.withResolvers(), entry: null };
    quiet(t.finished.promise);
    return t;
  };
  const resultOf = (t) => ({ committed: t.committed.promise, finished: t.finished.promise });
  const rejectTracker = (t, e) => { t.committed.reject(e); t.finished.reject(e); };
  const failed = (e) => {
    const t = newTracker(undefined);
    rejectTracker(t, e);
    return resultOf(t);
  };

  // Calls `good` after all promises or values of the list, or `bad` with the first error.
  const waitForAll = (values, good, bad) => {
    let left = values.length;
    if (left === 0) { Promise.resolve().then(good); return; }
    const one = () => { if (--left === 0) good(); };
    // `Promise.resolve` reads `constructor` of a promise of a script, and its getter can throw.
    const promise = (v) => { try { return Promise.resolve(v); } catch { return new Promise((resolve) => { resolve(v); }); } };
    for (const v of values) then.call(promise(v), one, (e) => { if (left > 0) { left = -1; bad(e); } });
  };
  // The results of functions of a script. An error is a promise that is rejected.
  const callAll = (functions, args) => functions.map((f) => {
    try { return Reflect.apply(f, undefined, args); } catch (e) { return Promise.reject(e); }
  });

  const settleScroll = (n) => {
    n.scrolled = true;
    $.nav('settled', n.type === 'traverse' || n.type === 'reload', false);
  };
  // The page scrolls and moves the focus after a navigation that a listener took.
  const settle = (n, good) => {
    if (!n.taken || !n.committed) return;
    // An element that got the focus in the meantime keeps it.
    const now = activeElement.call(doc);
    if (n.focusReset !== 'manual' && (now === null || now === n.focused || localNameOf(now) === 'body')) $.nav('settled', null, true);
    if (good && n.scroll !== 'manual' && !n.scrolled) settleScroll(n);
  };
  const succeed = (n) => {
    if (n.ended) return;
    n.ended = true;
    ongoing = null;
    settle(n, true);
    dispatch.call(theNavigation, new Event('navigatesuccess'));
    n.tracker?.finished.resolve(n.entry);
    if (n.transition !== null) { n.transition.finished.resolve(); if (transition === n.shown) transition = null; }
  };
  const stopNow = (n, error) => {
    if (n.ended) return;
    n.ended = true;
    if (ongoing === n) ongoing = null;
    settle(n, false);
    S.abortSignal(n.signal, error);
    const [filename, lineno, colno] = $.errorSite(error) || ['', 0, 0];
    dispatch.call(theNavigation, new ErrorEvent('navigateerror', { __proto__: null, error, message: `Uncaught ${S.describe(error)}`, filename, lineno, colno }));
    if (n.tracker !== null) rejectTracker(n.tracker, error);
    if (n.transition !== null) { n.transition.committed.reject(error); n.transition.finished.reject(error); if (transition === n.shown) transition = null; }
  };

  // Dispatches `navigate`. `o` has the facts of the navigation: `type`, `url`, `same` (the document stays), `hash`,
  // `entry` (of a traversal), `text` (the state), `cancelable`, `user`, `source`, `formData`, `download`, and `tracker`.
  // `o.commit(n)` makes the new entry; the caller calls it for the results GO and TAKEN, and then `after`.
  const fire = (o) => {
    refresh();
    if (at < 0) return GO;
    if (ongoing !== null) stopNow(ongoing, aborted());
    const f = o.entry ? factsOf(o.entry) : null;
    const destination = { url: o.url, key: f ? f.key : '', id: f ? f.id : '', index: f ? f.index : -1, text: f ? textOf(f) : o.text ?? null, same: o.same };
    const { signal } = new AbortController();
    const info = o.tracker ? o.tracker.info : undefined;
    const shown = new NavigationDestination(secret, destination);
    const event = new NavigateEvent('navigate', {
      __proto__: null, cancelable: o.cancelable, navigationType: o.type, destination: shown, info, signal,
      canIntercept: S.rewrite(o.url)[1] && (o.type !== 'traverse' || o.same), userInitiated: o.user, hashChange: o.hash,
      sourceElement: o.source, formData: o.formData, downloadRequest: o.download,
    });
    const n = {
      signal, info, destination, type: o.type, cancelable: o.cancelable, same: o.same, tracker: o.tracker ?? null, commit: o.commit, from: list[at], entry: null,
      open: true, taken: false, committed: false, ended: false, scrolled: false, handlers: [], precommit: [], focusReset: undefined, scroll: undefined, focused: null, transition: null, shown: null,
    };
    records.set(event, n);
    ongoing = n;
    const goes = dispatch.call(theNavigation, event);
    n.open = false;
    // A listener started another navigation, or it called `stop()`.
    if (n.ended) return STOP;
    if (!goes) { stopNow(n, aborted()); return STOP; }
    if (!n.taken) return GO;
    n.same = true;
    n.transition = { type: n.type, from: n.from, to: shown, committed: Promise.withResolvers(), finished: Promise.withResolvers() };
    quiet(n.transition.committed.promise);
    quiet(n.transition.finished.promise);
    transition = n.shown = new NavigationTransition(secret, n.transition);
    if (n.precommit.length === 0) return TAKEN;
    const controller = new NavigationPrecommitController(secret, n);
    waitForAll(callAll(n.precommit, [controller]), () => {
      if (n.ended) return;
      try {
        n.commit(n);
      } catch (e) {
        stopNow(n, e);
        return;
      }
      // The page does a traversal, and it calls `S.navigated` then.
      if (n.type !== 'traverse') after(n.type);
    }, (e) => stopNow(n, e));
    return WAITS;
  };

  // The document has its new entry: the events and the promises of the change.
  const after = (type) => {
    const from = list[at];
    refresh();
    if (from === undefined || at < 0) return;
    const now = list[at], old = gone;
    gone = [];
    const n = ongoing !== null && ongoing.same && !ongoing.committed ? ongoing : null;
    if (n !== null) {
      n.committed = true;
      n.entry = now;
      n.focused = activeElement.call(doc);
      n.tracker?.committed.resolve(now);
      n.transition?.committed.resolve();
    }
    dispatch.call(theNavigation, new NavigationCurrentEntryChangeEvent('currententrychange', { __proto__: null, from, navigationType: type }));
    for (const e of old) dispatch.call(e, new Event('dispose'));
    if (n === null || n.ended) return;
    waitForAll(callAll(n.handlers, []), () => succeed(n), (e) => stopNow(n, e));
  };

  // Makes a new entry for a URL of this document.
  const enter = (url, replace, text, fragment) => {
    keepStates(replace);
    S.pushEntry(null, url, replace, true, text, fragment);
    S.clearState();
  };
  const enterTaken = (n) => enter(n.destination.url, n.type === 'replace', n.destination.text, false);

  // A navigation to a fragment of this document (HTML Standard, "navigate to a fragment"). `navigate`, the new entry, the
  // URL, `:target`, the scroll offset, and `popstate` come in the call, and `hashchange` comes in a task of its own, as
  // in Chrome. `o` has `url`, `replace`, `text` (the state of `navigation.navigate()`), `user`, `source`, `ask` (the
  // document gets the event `navigate`), and `tracker`.
  const toFragment = (o) => {
    const here = $.documentURL();
    const type = o.replace ? 'replace' : 'push', hash = o.url !== here;
    if (!used) {
      S.pushEntry(null, o.url, o.replace, true, null, true);
      S.clearState();
    } else {
      let n = null;
      if (o.ask) {
        const verdict = fire({ type, url: o.url, same: true, hash, text: o.text, cancelable: true, user: o.user, source: o.source, tracker: o.tracker, commit: enterTaken });
        n = ongoing;
        if (verdict === TAKEN) {
          try { enterTaken(n); } catch (e) { stopNow(n, e); return; }
          after(n.type);
          return;
        }
        if (verdict !== GO) return;
      }
      try { enter(o.url, o.replace, o.text, true); } catch (e) { if (n === null) throw e; stopNow(n, e); return; }
      after(type);
    }
    S.popstate(null);
    if (hash) S.soon(() => S.hashchange(here, o.url));
  };
  const bare = (u) => u.split('#', 1)[0];
  const fragmentOf = (u) => { const i = u.indexOf('#'); return i < 0 ? '' : u.slice(i + 1); };
  // `Location` navigates to a URL (`go` in `dom.js`). The result is false if the URL is not a fragment of this document:
  // the page navigates after the task. `hashOnly`: the setter of `location.hash`, which does nothing for the same fragment.
  S.fragmentNavigation = (url, replace, hashOnly) => {
    const here = $.documentURL();
    if (!url.includes('#') || bare(url) !== bare(here)) return false;
    if (S.unloading || (hashOnly && fragmentOf(url) === fragmentOf(here))) return true;
    if (!$.state('fragment', url)) return false;
    toFragment({ url, replace: replace || url === here, text: null, user: false, source: null, ask: true, tracker: null });
    return true;
  };
  // The page navigates to a fragment of this document: a link that the user activated, the host, or another document
  // (`Page::navigate_with`).
  hooks.fragmentNavigation = (url, replace, user, source, ask) => {
    if (S.unloading || !$.state('fragment', url)) return;
    toFragment({ url, replace: replace || url === $.documentURL(), text: null, user, source, ask, tracker: null });
  };

  // Rust calls this function for a navigation that the bindings did not start (`Page::navigate_event`). `hash`: only the
  // fragment changes. `key` names the entry of a traversal. `post`: a form sends its entries in the body.
  hooks.navigateEvent = (type, url, same, hash, key, cancelable, user, source, post, download) => {
    refresh();
    let entry = null, tracker = null, commit = enterTaken;
    if (type === 'traverse') {
      entry = list.find((e) => factsOf(e).key === key) ?? null;
      tracker = upcoming.get(key) ?? null;
      upcoming.delete(key);
      if (entry === null) return GO;
      commit = () => { $.nav('traverse', key, true); };
    } else if (type === 'reload') {
      commit = () => {};
    }
    const formData = post ? S.sentForm ?? null : null;
    S.sentForm = null;
    const text = type === 'reload' && at >= 0 ? textOf(factsOf(list[at])) : null;
    const verdict = fire({ type, url, same, hash, entry, text, cancelable, user, source, formData, download, tracker, commit });
    if (verdict === TAKEN && type !== 'traverse') {
      const n = ongoing;
      try { commit(n); } catch (e) { stopNow(n, e); return STOP; }
      after(n.type);
    } else if (verdict === GO && same && type !== 'traverse') {
      keepStates(type === 'replace');
    }
    return verdict;
  };
  // The page changed the entry of this document (`Page::traverse`, a navigation to a fragment).
  S.navigated = (type) => { if (used) after(type); };
  // The page found no entry for a traversal (`key`), or the navigation ended without a document.
  S.navigationEnded = (key) => {
    const t = upcoming.get(key);
    upcoming.delete(key);
    if (t !== undefined) rejectTracker(t, invalid('The entry is not in the session history'));
    else if (key === undefined && ongoing !== null) stopNow(ongoing, aborted());
  };
  // `history.pushState` and `history.replaceState`. `commit` makes the entry for a URL.
  S.classicEntry = (url, replace, commit) => {
    if (!used) return commit(url, replace, null);
    // A precommit handler can give another URL (`NavigationPrecommitController.redirect`).
    const change = (n) => { keepStates(n.type === 'replace'); commit(n.destination.url, n.type === 'replace', n.destination.text); };
    const verdict = fire({ type: replace ? 'replace' : 'push', url, same: true, hash: false, cancelable: true, user: false, commit: change });
    if (verdict !== GO && verdict !== TAKEN) return;
    const n = ongoing;
    if (n === null) { keepStates(replace); commit(url, replace, null); after(replace ? 'replace' : 'push'); return; }
    try {
      change(n);
    } catch (e) {
      stopNow(n, e);
      throw e;
    }
    after(n.type);
  };

  // ---- window.navigation ----

  // The members of `NavigationNavigateOptions`, in the order of the standard.
  const navigateOptions = (options) => {
    const info = member(options, 'info');
    let history = member(options, 'history');
    history = history === undefined ? 'auto' : str(history);
    if (history !== 'auto' && history !== 'push' && history !== 'replace') throw new TypeError(`'${history}' is not a value of 'history'`);
    return { info, hasInfo: info !== undefined, history, state: member(options, 'state') };
  };
  const checkActive = () => {
    if (!alive || S.unloading) throw invalid('The document cannot navigate now');
  };
  // Runs the steps of a method that gives promises. An exception of a step rejects them.
  const promised = (steps) => {
    try { return steps(); } catch (e) { return failed(e); }
  };
  const sentOrFail = (reason) => {
    if (reason === 'size') fail('DataCloneError', 'The state is larger than 16 MiB');
    if (reason === 'memory') fail('DataCloneError', 'The page has no memory for the state');
  };
  const traverse = (key, info) => {
    const waiting = upcoming.get(key);
    if (waiting !== undefined) return resultOf(waiting);
    const t = newTracker(info);
    upcoming.set(key, t);
    $.nav('traverse', key, false);
    return resultOf(t);
  };
  const step = (by, options) => {
    const info = member(options, 'info');
    return promised(() => {
      refresh();
      checkActive();
      const entry = at < 0 ? undefined : list[at + by];
      if (entry === undefined) throw invalid('The session history has no such entry');
      return traverse(factsOf(entry).key, info);
    });
  };

  class Navigation extends win.EventTarget {
    #own;
    constructor(key) { own(key); super(); }
    entries() { this.#own; refresh(); return [...list]; }
    get currentEntry() { this.#own; return current(); }
    get transition() { this.#own; return transition; }
    get activation() {
      this.#own;
      refresh();
      if (activation === null && at >= 0) {
        const [type, key, id, url, same] = $.nav('from');
        let from = null;
        if (key !== undefined) from = list.find((e) => factsOf(e).id === id) ?? new NavigationHistoryEntry(secret, { key, id, url, same, index: -1, text: null });
        activation = new NavigationActivation(secret, { type, from, entry: list[at] });
      }
      return activation;
    }
    get canGoBack() { this.#own; refresh(); return at > 0; }
    get canGoForward() { this.#own; refresh(); return at >= 0 && at + 1 < list.length; }
    updateCurrentEntry(options) {
      this.#own;
      needs(arguments, 1);
      const state = member(options, 'state');
      if (state === undefined) throw new TypeError("The member 'state' is missing");
      const entry = current();
      if (entry === null) throw invalid('The document has no entry');
      sentOrFail($.nav('set', S.stateText(state)));
      dispatch.call(theNavigation, new NavigationCurrentEntryChangeEvent('currententrychange', { __proto__: null, from: entry }));
    }
    navigate(url, options = undefined) {
      this.#own;
      needs(arguments, 1);
      url = usv(url);
      const { history, info, state } = navigateOptions(options);
      return promised(() => {
        const parsed = $.url(url);
        if (parsed === null) fail('SyntaxError', 'The URL is not valid');
        const target = parsed[0];
        if (parsed[1] === 'javascript:') fail('NotSupportedError', 'The method does not run a javascript: URL');
        refresh();
        const here = $.documentURL();
        if (history === 'push' && here === 'about:blank') fail('NotSupportedError', 'This navigation makes no new entry');
        const text = state === undefined ? null : S.stateText(state);
        checkActive();
        const t = newTracker(info);
        const replace = history === 'replace' || (history === 'auto' && target === here);
        const same = at >= 0 && target.includes('#') && bare(target) === bare(here);
        if (same && $.state('fragment', target)) {
          toFragment({ url: target, replace, text, user: false, source: null, ask: true, tracker: t });
          return resultOf(t);
        }
        const type = replace ? 'replace' : 'push';
        const verdict = fire({ type, url: target, same, hash: false, text, cancelable: true, user: false, tracker: t, commit: enterTaken });
        const n = ongoing;
        if (verdict === TAKEN) {
          try { enterTaken(n); } catch (e) { stopNow(n, e); return resultOf(t); }
          after(type);
        } else if (verdict === GO) {
          try { sentOrFail($.nav('go', target, replace, text)); } catch (e) { if (n === null) throw e; stopNow(n, e); }
        }
        return resultOf(t);
      });
    }
    reload(options = undefined) {
      this.#own;
      const info = member(options, 'info'), state = member(options, 'state');
      return promised(() => {
        refresh();
        const text = state === undefined ? (at < 0 ? null : textOf(factsOf(list[at]))) : S.stateText(state);
        checkActive();
        const t = newTracker(info);
        const commit = () => { if (state !== undefined) sentOrFail($.nav('set', text)); };
        const verdict = fire({ type: 'reload', url: $.documentURL(), same: false, hash: false, text, cancelable: true, user: false, tracker: t, commit });
        if (verdict !== GO && verdict !== TAKEN) return resultOf(t);
        const n = ongoing;
        try { commit(); } catch (e) { stopNow(n, e); return resultOf(t); }
        if (verdict === TAKEN) after('reload');
        else $.nav('reload');
        return resultOf(t);
      });
    }
    traverseTo(key, options = undefined) {
      this.#own;
      needs(arguments, 1);
      key = str(key);
      const info = member(options, 'info');
      return promised(() => {
        const entry = current();
        checkActive();
        if (entry === null) throw invalid('The document has no entry');
        if (factsOf(entry).key === key) {
          const t = newTracker(info);
          t.committed.resolve(entry);
          t.finished.resolve(entry);
          return resultOf(t);
        }
        if (!list.some((e) => factsOf(e).key === key)) throw invalid('The session history has no such entry');
        return traverse(key, info);
      });
    }
    back(options = undefined) { this.#own; return step(-1, options); }
    forward(options = undefined) { this.#own; return step(1, options); }
  }
  handlers(Navigation.prototype, ['navigate', 'navigatesuccess', 'navigateerror', 'currententrychange']);
  tag(Navigation, 'Navigation');
  expose('Navigation', Navigation);
  const theNavigation = new Navigation(secret);
  $.replaceable({
    get navigation() {
      // From the first read, the page tells the bindings about the navigations.
      if (!used) { used = true; refresh(); }
      return theNavigation;
    },
  });
})
