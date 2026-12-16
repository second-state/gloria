// The CSS Custom Highlight API: `Highlight`, `HighlightRegistry`, and `CSS.highlights`.
//
// A highlight is a set of ranges, and the registry gives it a name. The page paints the text of the ranges with the
// style of `::highlight(name)` (`crate::highlight`). Each change sets a mark in Rust (`$.highlightsChanged`). Before the
// next paint, Rust calls `hooks.syncHighlights`, and that function gives Rust all registered highlights in one call.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that Rust
// calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, secret, str, num, member, seq, rangeHandle } = S;
  const Map = win.Map, Set = win.Set;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const iterator = (C, value) => Object.defineProperty(C.prototype, Symbol.iterator, { value, writable: true, configurable: true });

  // The highlights of the registry: the name and the highlight. A highlight can have more than one name.
  const registered = new Map();
  let uses;
  // A highlight changed. Only a registered highlight shows.
  const changed = (highlight) => { if (uses(highlight, 0) > 0) $.highlightsChanged(); };
  const TYPES = ['highlight', 'spelling-error', 'grammar-error'];

  let partsOf;
  const rangeArg = (v) => {
    if (rangeHandle(v) === null) throw new TypeError('The value is not an AbstractRange');
    return v;
  };
  class Highlight {
    #ranges;
    #priority = 0;
    #type = TYPES[0];
    // The number of names of the highlight in the registry.
    #uses = 0;
    static {
      partsOf = (o) => (o !== null && typeof o === 'object' && #ranges in o ? { __proto__: null, ranges: o.#ranges, priority: o.#priority } : null);
      uses = (o, add) => (o.#uses += add);
    }
    constructor(...ranges) { this.#ranges = new Set(ranges.map(rangeArg)); }
    get priority() { return this.#priority; }
    set priority(v) {
      this.#priority;
      this.#priority = num(v) | 0;
      changed(this);
    }
    get type() { return this.#type; }
    set type(v) {
      this.#type;
      v = str(v);
      if (TYPES.includes(v)) this.#type = v;
    }
    get size() { return this.#ranges.size; }
    has(range) { return this.#ranges.has(rangeArg(range)); }
    add(range) {
      const list = this.#ranges;
      if (!list.has(rangeArg(range))) {
        list.add(range);
        changed(this);
      }
      return this;
    }
    delete(range) {
      if (!this.#ranges.delete(rangeArg(range))) return false;
      changed(this);
      return true;
    }
    clear() {
      if (this.#ranges.size === 0) return;
      this.#ranges.clear();
      changed(this);
    }
    forEach(callback, thisArg = undefined) {
      const list = this.#ranges;
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const range of list) Reflect.apply(callback, thisArg, [range, range, this]);
    }
    entries() { return this.#ranges.entries(); }
    keys() { return this.#ranges.values(); }
    values() { return this.#ranges.values(); }
  }
  iterator(Highlight, Highlight.prototype.values);
  tag(Highlight, 'Highlight');
  expose('Highlight', Highlight);

  let registry;
  const check = (o) => { if (o !== registry) throw new TypeError('Illegal invocation'); };
  const drop = (name) => {
    const old = registered.get(name);
    if (old === undefined) return false;
    uses(old, -1);
    registered.delete(name);
    $.highlightsChanged();
    return true;
  };
  class HighlightRegistry {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get size() { check(this); return registered.size; }
    get(name) { check(this); return registered.get(str(name)); }
    has(name) { check(this); return registered.has(str(name)); }
    set(name, highlight) {
      check(this);
      if (arguments.length < 2) throw new TypeError('The method needs a name and a highlight');
      name = str(name);
      if (partsOf(highlight) === null) throw new TypeError('The value is not a Highlight');
      const old = registered.get(name);
      if (old !== undefined) uses(old, -1);
      uses(highlight, 1);
      registered.set(name, highlight);
      $.highlightsChanged();
      return this;
    }
    delete(name) { check(this); return drop(str(name)); }
    clear() { check(this); for (const name of [...registered.keys()]) drop(name); }
    forEach(callback, thisArg = undefined) {
      check(this);
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const [name, highlight] of registered) Reflect.apply(callback, thisArg, [highlight, name, this]);
    }
    entries() { check(this); return registered.entries(); }
    keys() { check(this); return registered.keys(); }
    values() { check(this); return registered.values(); }
    // The highlights at a point of the viewport, the top one first, with their ranges at that point.
    highlightsFromPoint(x, y, options = undefined) {
      check(this);
      if (arguments.length < 2) throw new TypeError('The method needs two coordinates');
      x = num(x);
      y = num(y);
      const roots = member(options, 'shadowRoots');
      const open = roots === undefined ? [] : seq(roots, (r) => {
        if ($.kind(r) !== 11) throw new TypeError('A value of shadowRoots is not a ShadowRoot');
        return r;
      });
      sync();
      const names = [...registered.keys()];
      const out = [];
      // For each highlight: the number of its name, and the numbers of its ranges.
      for (const [at, ...ranges] of $.highlightsFromPoint(x, y, open)) {
        const highlight = registered.get(names[at]), all = [...partsOf(highlight).ranges];
        out.push({ highlight, ranges: ranges.map((i) => all[i]) });
      }
      return out;
    }
  }
  iterator(HighlightRegistry, HighlightRegistry.prototype.entries);
  tag(HighlightRegistry, 'HighlightRegistry');
  expose('HighlightRegistry', HighlightRegistry);
  registry = new HighlightRegistry(secret);
  Object.defineProperty(win.CSS, 'highlights', { get: () => registry, enumerable: true, configurable: true });

  // `[name, priority, number of a list of ranges, ...]`, and the lists: a highlight with two names has one list.
  const sync = () => {
    const names = [], lists = [], known = new Map();
    for (const [name, highlight] of registered) {
      const p = partsOf(highlight);
      let at = known.get(highlight);
      if (at === undefined) {
        at = lists.length;
        known.set(highlight, at);
        lists.push(Array.from(p.ranges, rangeHandle));
      }
      names.push(name, p.priority, at);
    }
    $.setHighlights(names, lists);
  };
  hooks.syncHighlights = sync;
})
