// The CSS Font Loading API: `FontFace`, `FontFaceSet` (`document.fonts`), and `FontFaceSetLoadEvent`.
//
// A face is a face of the document in Rust (`fonts.rs`, `crate::font::FontSet`). A `FontFace` of a script holds the
// handle of its face. A face of an `@font-face` rule ("CSS-connected") gets an object when a script reads the set:
// Rust gives the faces of the rules with their numbers (`$.fontRules`). Rust calls `hooks.fontsUpdate` at the next
// `pump` after a change of the state of a face or of the document: the objects, their promises, and the set then
// follow the state, and the events of the set go out.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that Rust
// calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, str, member, seq, dispatch, secret, eventType, eventInit, isArrayBuffer, isSharedBuffer, copyBuffer, DOMException } = S;
  const Promise = win.Promise, Map = win.Map, Set = win.Set, WeakMap = win.WeakMap, ArrayBuffer = win.ArrayBuffer;
  // The global scope of a worker has no document: its set (`self.fonts`) has the faces that its scripts add.
  const doc = S.dom ? win.document : null;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  // The values of `FontFaceLoadStatus`, by the number that Rust gives (`crate::font::FaceStatus`).
  const STATUS = ['unloaded', 'loading', 'loaded', 'error'];
  // The attributes of the descriptors, in the order of the members of `FontFaceDescriptors` (`SCRIPT_DESCRIPTORS`
  // in Rust), and their defaults.
  const NAMES = ['ascentOverride', 'descentOverride', 'display', 'featureSettings', 'lineGapOverride', 'stretch', 'style', 'unicodeRange', 'variationSettings', 'weight'];
  const DEFAULTS = { __proto__: null, ascentOverride: 'normal', descentOverride: 'normal', display: 'auto', featureSettings: 'normal', lineGapOverride: 'normal',
    stretch: 'normal', style: 'normal', unicodeRange: 'U+0-10FFFF', variationSettings: 'normal', weight: 'normal' };

  // The state of the set of the document, as Rust gave it last: true if the document is complete.
  let quiet = false;
  // The faces of scripts whose status is `loading`, by their numbers. The page tells their ends.
  const pending = new Map();
  // The set of the document of this realm, after the first read of `document.fonts`.
  let liveSet = null;
  // The events of the sets that wait for the end of the task of `fontsUpdate`: `[set, type, faces]`.
  const queued = [];

  const pendingPromise = () => {
    const p = { __proto__: null, promise: null, resolve: null, reject: null, settled: false };
    p.promise = new Promise((resolve, reject) => { p.resolve = resolve; p.reject = reject; });
    return p;
  };

  // ---- FontFace ----

  // The record of a face of a rule that `ruleFace` makes: the constructor takes it.
  let making = null;
  let isFace, stateOf, changeStatus, ruleFace;
  class FontFace {
    #f;
    constructor(family, source, descriptors = undefined) {
      if (making !== null) {
        const m = making;
        making = null;
        this.#f = m;
        return;
      }
      if (arguments.length < 2) throw new TypeError('The constructor of FontFace needs a family and a source');
      family = str(family);
      // `(CSSOMString or BufferSource)`: a buffer or a view of a buffer is the data of a font; another value is
      // the text of a list of `url()` entries.
      let bytes = null, text = null;
      if (isArrayBuffer(source) || isSharedBuffer(source) || ArrayBuffer.isView(source)) bytes = copyBuffer(source);
      else text = str(source);
      const values = { __proto__: null };
      for (const name of NAMES) {
        const v = member(descriptors, name);
        values[name] = v === undefined ? DEFAULTS[name] : str(v);
      }
      const made = $.fontNew(family, text, bytes, NAMES.map((name) => values[name]));
      const f = { __proto__: null, handle: null, id: 0, css: false, status: 'unloaded', family, values, p: pendingPromise() };
      // The promise of the face does not report an error that no script handles: a script that asks for the
      // promise gets the error.
      f.p.promise.catch(() => {});
      this.#f = f;
      if (made === null) {
        // A value does not match its grammar: each attribute is the empty string (CSS Font Loading, section 2.1).
        f.family = '';
        for (const name of NAMES) values[name] = '';
        changeStatus(this, 'error', 'SyntaxError');
        return;
      }
      f.handle = made[0];
      f.id = made[1];
      changeStatus(this, STATUS[made[2]], 'SyntaxError');
    }
    static {
      isFace = (v) => v !== null && typeof v === 'object' && #f in v;
      stateOf = (v) => {
        if (!isFace(v)) throw new TypeError('The value is not a FontFace');
        return v.#f;
      };
      ruleFace = (id, code, family, list) => {
        const values = { __proto__: null };
        for (let i = 0; i < NAMES.length; i++) values[NAMES[i]] = list[i];
        making = { __proto__: null, handle: null, id, css: true, gone: false, status: 'unloaded', family, values, p: pendingPromise() };
        making.p.promise.catch(() => {});
        const face = new FontFace();
        changeStatus(face, STATUS[code], 'NetworkError');
        return face;
      };
    }
    get family() { return stateOf(this).family; }
    set family(value) { setDescriptor(this, 'family', value); }
    get status() { return stateOf(this).status; }
    get loaded() { return stateOf(this).p.promise; }
    load() { return loadFace(this); }
  }
  const loadFace = (face) => {
    const f = stateOf(face);
    if (f.status === 'unloaded' && (f.css || f.handle !== null)) changeStatus(face, STATUS[$.fontLoad(f.css ? f.id : f.handle)], 'NetworkError');
    return f.p.promise;
  };
  // A setter checks the value with the grammar of its descriptor. A face of a rule keeps the new text, but its
  // rule and the font matching do not change.
  const setDescriptor = (face, name, value) => {
    const f = stateOf(face);
    value = str(value);
    if (!$.fontDescriptor(f.css ? null : f.handle, name, value)) fail('SyntaxError', `'${value}' is not a valid value of ${name}`);
    if (name === 'family') f.family = value;
    else f.values[name] = value;
  };
  for (const name of NAMES) {
    Object.defineProperty(FontFace.prototype, name, {
      get() { return stateOf(this).values[name]; },
      set(value) { setDescriptor(this, name, value); },
      enumerable: true, configurable: true,
    });
  }
  tag(FontFace, 'FontFace');
  expose('FontFace', FontFace);

  // ---- FontFaceSetLoadEvent ----

  let loadEvent;
  class FontFaceSetLoadEvent extends win.Event {
    #faces;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      const list = member(init, 'fontfaces');
      const faces = list === undefined ? [] : seq(list, (x) => { if (!isFace(x)) throw new TypeError('A value of fontfaces is not a FontFace'); return x; });
      super(t, base);
      this.#faces = Object.freeze(faces);
    }
    static {
      loadEvent = (type, faces) => {
        const e = new FontFaceSetLoadEvent(type);
        e.#faces = Object.freeze([...faces]);
        return e;
      };
    }
    get fontfaces() { return this.#faces; }
  }
  tag(FontFaceSetLoadEvent, 'FontFaceSetLoadEvent');
  expose('FontFaceSetLoadEvent', FontFaceSetLoadEvent);

  // ---- FontFaceSet ----

  let setState, noteFace, maybeLoaded;
  class FontFaceSet extends win.EventTarget {
    #s;
    constructor(key, live) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
      // `rules`: the objects of the faces of the rules by their numbers, in the order of the rules. `added`: the
      // faces that a script added, in order. `loading`, `loaded`, and `failed`: the lists of CSS Font Loading,
      // section 2.4. `announced`: the set fired `loading`, and the next switch to `loaded` fires its events.
      this.#s = { __proto__: null, live, rules: new Map(), added: new Set(), status: 'loaded', ready: pendingPromise(), loading: new Set(), loaded: [], failed: [], announced: false };
    }
    static {
      setState = (v) => {
        if (v === null || typeof v !== 'object' || !(#s in v)) throw new TypeError('Illegal invocation');
        return v.#s;
      };
    }
    get size() { return faceList(setState(this)).length; }
    get status() { return setState(this).status; }
    get ready() { return setState(this).ready.promise; }
    has(face) {
      const s = setState(this);
      const f = stateOf(face);
      if (!f.css) return s.added.has(face);
      syncRules(s);
      return s.rules.get(f.id) === face;
    }
    add(face) {
      const s = setState(this);
      const f = stateOf(face);
      if (f.css) fail('InvalidModificationError', 'A face of an @font-face rule cannot be added to a set');
      if (s.added.has(face)) return this;
      s.added.add(face);
      if (s.live && f.handle !== null) $.fontMember(f.handle, true);
      noteFace(this, face, 'unloaded', f.status);
      return this;
    }
    delete(face) {
      const s = setState(this);
      const f = stateOf(face);
      if (f.css || !s.added.delete(face)) return false;
      if (s.live && f.handle !== null) $.fontMember(f.handle, false);
      forget(s, face);
      return true;
    }
    clear() {
      const s = setState(this);
      for (const face of [...s.added]) {
        s.added.delete(face);
        const f = stateOf(face);
        if (s.live && f.handle !== null) $.fontMember(f.handle, false);
        forget(s, face);
      }
    }
    forEach(callback, thisArg) {
      const list = faceList(setState(this));
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const face of list) Reflect.apply(callback, thisArg, [face, face, this]);
    }
    entries() { return faceList(setState(this)).map((face) => [face, face]).values(); }
    values() { return faceList(setState(this)).values(); }
    check(font, text = ' ') {
      const s = setState(this);
      if (arguments.length < 1) throw new TypeError('The method check needs a font');
      for (const face of matching(s, str(font), str(text))) {
        if (stateOf(face).status !== 'loaded') return false;
      }
      return true;
    }
    load(font, text = ' ') {
      let faces;
      try {
        const s = setState(this);
        if (arguments.length < 1) throw new TypeError('The method load needs a font');
        faces = matching(s, str(font), str(text));
      } catch (e) {
        return Promise.reject(e);
      }
      return Promise.all(faces.map(loadFace)).then(() => faces);
    }
  }
  Object.defineProperty(FontFaceSet.prototype, 'keys', { value: FontFaceSet.prototype.values, writable: true, enumerable: true, configurable: true });
  Object.defineProperty(FontFaceSet.prototype, Symbol.iterator, { value: FontFaceSet.prototype.values, writable: true, configurable: true });
  for (const kind of ['loading', 'loadingdone', 'loadingerror']) S.handlerAccessor(FontFaceSet.prototype, kind);
  tag(FontFaceSet, 'FontFaceSet');
  expose('FontFaceSet', FontFaceSet);

  // The faces of the rules of the document as Rust has them now. A face whose rule went away leaves the set; a
  // new face of a rule joins it. At the start of the set (`initial`), a face that loads is in the list of the
  // loads without a `loading` event.
  const syncRules = (s, initial = false) => {
    if (!s.live) return;
    const seen = new Map();
    for (const [id, code, family, values] of $.fontRules()) {
      let face = s.rules.get(id);
      if (face === undefined) {
        face = ruleFace(id, code, family, values);
        const status = stateOf(face).status;
        if (!initial) noteFace(liveSet, face, 'unloaded', status);
        else if (status === 'loading') s.loading.add(face);
      }
      seen.set(id, face);
    }
    for (const [id, face] of s.rules) {
      if (!seen.has(id)) {
        stateOf(face).gone = true;
        forget(s, face);
      }
    }
    s.rules = seen;
  };
  // The faces of the set: the faces of the rules, then the faces that a script added.
  const faceList = (s) => {
    syncRules(s);
    return [...s.rules.values(), ...s.added];
  };
  // The faces of the set that a font and a text select. A SyntaxError: the font is not a value of `font`.
  const matching = (s, font, text) => {
    const ids = $.fontMatch(font, text);
    if (ids === null) fail('SyntaxError', `'${font}' is not a valid value of the font property`);
    if (!s.live) return [];
    syncRules(s);
    const out = [];
    for (const id of ids) {
      let face = s.rules.get(id);
      if (face === undefined) {
        for (const added of s.added) {
          if (stateOf(added).id === id) { face = added; break; }
        }
      }
      if (face !== undefined) out.push(face);
    }
    return out;
  };
  // A face left the set: it leaves the lists of the loads too.
  const forget = (s, face) => {
    s.loading.delete(face);
    s.loaded = s.loaded.filter((f) => f !== face);
    s.failed = s.failed.filter((f) => f !== face);
  };
  // The steps of CSS Font Loading, section 2.4, for a face of the set whose status changed.
  noteFace = (set, face, was, now) => {
    if (set === null || was === now) return;
    const s = setState(set);
    if (!s.live) return;
    if (now === 'loading') {
      if (s.loading.size === 0) {
        s.status = 'loading';
        if (s.ready.settled) s.ready = pendingPromise();
        s.announced = true;
        queued.push([set, 'loading', []]);
      }
      s.loading.add(face);
    } else if ((now === 'loaded' || now === 'error') && s.loading.delete(face)) {
      (now === 'loaded' ? s.loaded : s.failed).push(face);
    }
  };
  // The set switches to `loaded` when no face loads and the document is complete.
  maybeLoaded = (set) => {
    const s = setState(set);
    if (s.loading.size !== 0 || !quiet) return;
    s.status = 'loaded';
    if (!s.ready.settled) {
      s.ready.settled = true;
      s.ready.resolve(set);
    }
    if (s.announced) {
      queued.push([set, 'loadingdone', s.loaded]);
      if (s.failed.length > 0) queued.push([set, 'loadingerror', s.failed]);
    }
    s.announced = false;
    s.loaded = [];
    s.failed = [];
  };
  // The status of a face changed: its promise settles, and the set of the document follows.
  changeStatus = (face, now, errorName) => {
    const f = stateOf(face);
    const was = f.status;
    if (now === was || was === 'loaded' || was === 'error') return;
    f.status = now;
    if (now === 'loading') {
      if (!f.css) pending.set(f.id, face);
    } else {
      pending.delete(f.id);
      if (now === 'loaded') {
        f.p.settled = true;
        f.p.resolve(face);
      } else if (now === 'error') {
        f.p.settled = true;
        f.p.reject(new DOMException(errorName === 'SyntaxError' ? 'The FontFace is not valid' : 'The font did not load', errorName));
      }
    }
    if (liveSet !== null) {
      const s = setState(liveSet);
      if (f.css ? s.rules.get(f.id) === face : s.added.has(face)) noteFace(liveSet, face, was, now);
    }
  };

  // Rust calls this function at the next `pump` after a change of the state of a face or of the document.
  hooks.fontsUpdate = () => {
    const states = $.fontStates();
    quiet = states[0];
    const codes = new Map();
    for (let i = 1; i < states.length; i += 2) codes.set(states[i], states[i + 1]);
    const update = (face) => {
      const code = codes.get(stateOf(face).id);
      if (code !== undefined) changeStatus(face, STATUS[code], 'NetworkError');
    };
    for (const face of [...pending.values()]) update(face);
    if (liveSet !== null) {
      const s = setState(liveSet);
      syncRules(s);
      for (const face of [...s.rules.values(), ...s.added]) update(face);
      maybeLoaded(liveSet);
    }
    const events = queued.splice(0, queued.length);
    for (const [set, type, faces] of events) dispatch.call(set, loadEvent(type, faces));
  };

  // `document.fonts`. The set of the document of this realm has the faces of its rules and takes part in its font
  // matching. Another document (one that a script made) has a set of its own that only keeps a list.
  const sets = new WeakMap();
  // Makes the set of a document or of the global scope of a worker. A live set takes part in the font matching.
  const makeSet = (live) => {
    const set = new FontFaceSet(secret, live);
    const s = setState(set);
    if (!live) {
      s.ready.settled = true;
      s.ready.resolve(set);
      return set;
    }
    liveSet = set;
    quiet = $.fontStates()[0];
    syncRules(s, true);
    s.status = s.loading.size === 0 && quiet ? 'loaded' : 'loading';
    if (s.status === 'loaded') {
      s.ready.settled = true;
      s.ready.resolve(set);
    }
    return set;
  };
  if (!S.dom) {
    // `self.fonts` of a worker (CSS Font Loading, section 4.1, `FontFaceSource`).
    Object.defineProperty(win.WorkerGlobalScope.prototype, 'fonts', {
      get() {
        if (this !== win) throw new TypeError('Illegal invocation');
        return liveSet === null ? makeSet(true) : liveSet;
      },
      enumerable: true, configurable: true,
    });
    return;
  }
  Object.defineProperty(win.Document.prototype, 'fonts', {
    get() {
      if (this === null || typeof this !== 'object' || $.kind(this) !== 9) throw new TypeError('Illegal invocation');
      let set = sets.get(this);
      if (set !== undefined) return set;
      set = makeSet(this === doc);
      sets.set(this, set);
      return set;
    },
    enumerable: true, configurable: true,
  });
});
