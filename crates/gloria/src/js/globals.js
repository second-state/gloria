// Globals of a document that pages use often and that are not part of another group: `TreeWalker`,
// `NodeIterator`, `ResizeObserver`, `IntersectionObserver`, `requestIdleCallback`, `postMessage`, `CSS`, the style
// sheets of the elements, and `performance.timing`. The globals that a worker has also are in `common.js`.
//
// A name here does its work, or it is not defined. `tests/dom_globals.rs` has the list of both groups.
//
// The value of the file is a function. `$` has the internal functions of Rust (`globals.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, report, setTimer, clearScriptTimer, dispatch, isNode, parentOf, connected, firstOf, lastOf, nextOf, previousOf, textOf, tree, transferOf, messageEvent, str, usv, num, member, seq, callOperation, trimAscii } = S;
  const Event = win.Event, doc = win.document;
  // The function of the start: a script can put its own function in the place of the global.
  const getComputedStyle = win.getComputedStyle;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- TreeWalker and NodeIterator ----

  const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xFFFFFFFF, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4, SHOW_CDATA_SECTION: 8,
    SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32, SHOW_PROCESSING_INSTRUCTION: 64, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_TYPE: 512,
    SHOW_DOCUMENT_FRAGMENT: 1024, SHOW_NOTATION: 2048 };
  // The standard says that `NodeFilter` is a callback interface: an object with the constants.
  const NodeFilterObject = function NodeFilter() { throw new TypeError('Illegal constructor'); };
  for (const [name, value] of Object.entries(NodeFilter)) Object.defineProperty(NodeFilterObject, name, { value, enumerable: true });
  expose('NodeFilter', NodeFilterObject);
  // The answer of the filter of a traversal for a node. `state.active` stops a filter that calls the traversal.
  const accept = (state, node) => {
    if (state.active) fail('InvalidStateError', 'The filter of the traversal runs now');
    if (!((1 << ($.kind(node) - 1)) & state.whatToShow)) return 3;
    const filter = state.filter;
    if (filter === null) return 1;
    state.active = true;
    try {
      // `NodeFilter` is a callback interface: a function, or an object with `acceptNode`.
      return num(callOperation(filter, 'acceptNode', node));
    } finally {
      state.active = false;
    }
  };
  const traversalArgs = (root, whatToShow, filter) => {
    if (!isNode(root)) throw new TypeError('The root is not a node');
    if (filter !== null && filter !== undefined && typeof filter !== 'function' && typeof filter !== 'object') throw new TypeError('The filter is not a function or an object');
    return { root, whatToShow: whatToShow === undefined ? 0xFFFFFFFF : num(whatToShow) >>> 0, filter: filter === undefined ? null : filter, active: false };
  };
  class TreeWalker {
    #s;
    #current;
    constructor(key, state) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#s = state;
      this.#current = state.root;
    }
    get root() { return this.#s.root; }
    get whatToShow() { return this.#s.whatToShow; }
    get filter() { return this.#s.filter; }
    get currentNode() { return this.#current; }
    set currentNode(node) {
      if (!isNode(node)) throw new TypeError('The value is not a node');
      this.#current = node;
    }
    parentNode() {
      let node = this.#current;
      while (node !== null && node !== this.#s.root) {
        node = parentOf(node);
        if (node !== null && accept(this.#s, node) === 1) { this.#current = node; return node; }
      }
      return null;
    }
    #children(first) {
      const s = this.#s;
      let node = first ? firstOf(this.#current) : lastOf(this.#current);
      while (node !== null) {
        const result = accept(s, node);
        if (result === 1) { this.#current = node; return node; }
        if (result === 3) {
          const child = first ? firstOf(node) : lastOf(node);
          if (child !== null) { node = child; continue; }
        }
        while (node !== null) {
          const sibling = first ? nextOf(node) : previousOf(node);
          if (sibling !== null) { node = sibling; break; }
          const parent = parentOf(node);
          if (parent === null || parent === s.root || parent === this.#current) return null;
          node = parent;
        }
      }
      return null;
    }
    #siblings(next) {
      const s = this.#s;
      let node = this.#current;
      if (node === s.root) return null;
      for (;;) {
        let sibling = next ? nextOf(node) : previousOf(node);
        while (sibling !== null) {
          node = sibling;
          const result = accept(s, node);
          if (result === 1) { this.#current = node; return node; }
          sibling = next ? firstOf(node) : lastOf(node);
          if (result === 2 || sibling === null) sibling = next ? nextOf(node) : previousOf(node);
        }
        node = parentOf(node);
        if (node === null || node === s.root) return null;
        if (accept(s, node) === 1) return null;
      }
    }
    firstChild() { return this.#children(true); }
    lastChild() { return this.#children(false); }
    nextSibling() { return this.#siblings(true); }
    previousSibling() { return this.#siblings(false); }
    previousNode() {
      const s = this.#s;
      let node = this.#current;
      while (node !== s.root) {
        let sibling = previousOf(node);
        while (sibling !== null) {
          node = sibling;
          let result = accept(s, node);
          while (result !== 2 && lastOf(node) !== null) {
            node = lastOf(node);
            result = accept(s, node);
          }
          if (result === 1) { this.#current = node; return node; }
          sibling = previousOf(node);
        }
        if (node === s.root || parentOf(node) === null) return null;
        node = parentOf(node);
        if (accept(s, node) === 1) { this.#current = node; return node; }
      }
      return null;
    }
    nextNode() {
      const s = this.#s;
      let node = this.#current;
      let result = 1;
      for (;;) {
        while (result !== 2 && firstOf(node) !== null) {
          node = firstOf(node);
          result = accept(s, node);
          if (result === 1) { this.#current = node; return node; }
        }
        let sibling = null;
        let up = node;
        while (up !== null) {
          if (up === s.root) return null;
          sibling = nextOf(up);
          if (sibling !== null) { node = sibling; break; }
          up = parentOf(up);
        }
        if (sibling === null) return null;
        result = accept(s, node);
        if (result === 1) { this.#current = node; return node; }
      }
    }
  }
  tag(TreeWalker, 'TreeWalker');
  expose('TreeWalker', TreeWalker);
  // A NodeIterator does not move its reference node when a script removes that node from the tree.
  class NodeIterator {
    #s;
    #reference;
    #before = true;
    constructor(key, state) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#s = state;
      this.#reference = state.root;
    }
    get root() { return this.#s.root; }
    get whatToShow() { return this.#s.whatToShow; }
    get filter() { return this.#s.filter; }
    get referenceNode() { return this.#reference; }
    get pointerBeforeReferenceNode() { return this.#before; }
    nextNode() {
      const root = this.#s.root;
      let node = this.#reference;
      let before = this.#before;
      for (;;) {
        if (!before) {
          let next = firstOf(node);
          for (let up = node; next === null && up !== null && up !== root; up = parentOf(up)) next = nextOf(up);
          if (next === null) return null;
          node = next;
        } else {
          before = false;
        }
        if (accept(this.#s, node) === 1) break;
      }
      this.#reference = node;
      this.#before = false;
      return node;
    }
    previousNode() {
      const root = this.#s.root;
      let node = this.#reference;
      let before = this.#before;
      for (;;) {
        if (before) {
          if (node === root) return null;
          let previous = previousOf(node);
          if (previous === null) previous = parentOf(node);
          else while (lastOf(previous) !== null) previous = lastOf(previous);
          if (previous === null) return null;
          node = previous;
        } else {
          before = true;
        }
        if (accept(this.#s, node) === 1) break;
      }
      this.#reference = node;
      this.#before = true;
      return node;
    }
    detach() {}
  }
  tag(NodeIterator, 'NodeIterator');
  expose('NodeIterator', NodeIterator);
  Object.defineProperties(win.Document.prototype, {
    createTreeWalker: { value(root, whatToShow, filter) { return new TreeWalker(secret, traversalArgs(root, whatToShow, filter)); }, writable: true, enumerable: true, configurable: true },
    createNodeIterator: { value(root, whatToShow, filter) { return new NodeIterator(secret, traversalArgs(root, whatToShow, filter)); }, writable: true, enumerable: true, configurable: true },
  });

  // ---- ResizeObserver and IntersectionObserver ----

  // The page calls `hooks.observe` after each layout while an observer has a target.
  const resizeObservers = new Set(), intersectionObservers = new Set();
  const sync = () => $.observing(resizeObservers.size + intersectionObservers.size > 0);
  const elementArg = (target) => {
    if (!isNode(target) || $.kind(target) !== 1) throw new TypeError('The target is not an element');
    return target;
  };
  const rect = (x, y, width, height) => new win.DOMRectReadOnly(x, y, width, height);
  const px = (text) => parseFloat(text) || 0;
  let resizeChanges, intersectionChanges;

  // The entries that the observers give to their callbacks. The key `made` marks a construction of the bindings.
  const made = {};
  const illegal = (key) => { if (key !== made) throw new TypeError('Illegal constructor'); };
  let makeSize;
  class ResizeObserverSize {
    #s;
    constructor(key) { illegal(key); }
    get inlineSize() { return this.#s[0]; }
    get blockSize() { return this.#s[1]; }
    static { makeSize = (inline, block) => { const s = new ResizeObserverSize(made); s.#s = [inline, block]; return s; }; }
  }
  tag(ResizeObserverSize, 'ResizeObserverSize');
  expose('ResizeObserverSize', ResizeObserverSize);
  // The members of a `ResizeObserverEntry`. Each list of sizes is one frozen array, so a member gives the same array each time.
  const resizeF = { target: null, contentRect: null, borderBoxSize: null, contentBoxSize: null, devicePixelContentBoxSize: null };
  let makeResizeEntry;
  class ResizeObserverEntry {
    #e;
    constructor(key) { illegal(key); }
    static {
      S.props(this, resizeF, (o) => o.#e);
      makeResizeEntry = (fields) => { const e = new ResizeObserverEntry(made); e.#e = fields; return e; };
    }
  }
  tag(ResizeObserverEntry, 'ResizeObserverEntry');
  expose('ResizeObserverEntry', ResizeObserverEntry);
  // `IntersectionObserverEntry` has a constructor with an `IntersectionObserverEntryInit` (Intersection Observer,
  // section 2.3). Each member of the dictionary is required.
  const intersectionF = { time: 0, rootBounds: null, boundingClientRect: null, intersectionRect: null, isIntersecting: false, intersectionRatio: 0, target: null };
  const fromRect = win.DOMRectReadOnly.fromRect;
  class IntersectionObserverEntry {
    #e;
    constructor(init, fields) {
      if (init === made) {
        this.#e = fields;
        return;
      }
      if (arguments.length < 1) throw new TypeError('An IntersectionObserverEntry needs an IntersectionObserverEntryInit');
      const required = (name) => {
        const v = member(init, name);
        if (v === undefined) throw new TypeError(`The member '${name}' of IntersectionObserverEntryInit is required`);
        return v;
      };
      const double = (v) => {
        v = num(v);
        if (!Number.isFinite(v)) throw new TypeError('The value is not a finite number');
        return v;
      };
      // The members in the order of Web IDL.
      const boundingClientRect = fromRect.call(win.DOMRectReadOnly, required('boundingClientRect'));
      const intersectionRatio = double(required('intersectionRatio'));
      const intersectionRect = fromRect.call(win.DOMRectReadOnly, required('intersectionRect'));
      const isIntersecting = Boolean(required('isIntersecting'));
      const bounds = required('rootBounds');
      const rootBounds = bounds === null ? null : fromRect.call(win.DOMRectReadOnly, bounds);
      const target = elementArg(required('target'));
      const time = double(required('time'));
      this.#e = { __proto__: null, time, rootBounds, boundingClientRect, intersectionRect, isIntersecting, intersectionRatio, target };
    }
    static { S.props(this, intersectionF, (o) => o.#e); }
  }
  tag(IntersectionObserverEntry, 'IntersectionObserverEntry');
  expose('IntersectionObserverEntry', IntersectionObserverEntry);
  class ResizeObserver {
    #callback;
    // The size of each target that the callback got last: the widths and the heights of the two boxes.
    #targets = new Map();
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      this.#callback = callback;
    }
    observe(target, options) {
      target = elementArg(target);
      // The page measures the boxes for each value of `box`. The member is read for the conversion only.
      const box = member(options, 'box');
      if (box !== undefined && !['content-box', 'border-box', 'device-pixel-content-box'].includes(str(box))) throw new TypeError('The box is not a ResizeObserverBoxOptions value');
      this.#targets.set(target, '0,0,0,0');
      resizeObservers.add(this);
      sync();
    }
    unobserve(target) {
      this.#targets.delete(elementArg(target));
      if (this.#targets.size === 0) resizeObservers.delete(this);
      sync();
    }
    disconnect() {
      this.#targets.clear();
      resizeObservers.delete(this);
      sync();
    }
    static {
      resizeChanges = (o) => {
        const entries = [];
        for (const [target, last] of o.#targets) {
          let border = [0, 0], content = [0, 0], origin = [0, 0], vertical = false;
          if (connected(target) && tree.clientRects(target).length > 0) {
            // The sizes are the sizes of the layout: a transform does not change them.
            const box = $.rect(target);
            const style = getComputedStyle(target);
            vertical = style.writingMode !== 'horizontal-tb';
            const left = px(style.paddingLeft), top = px(style.paddingTop);
            const edgeX = left + px(style.paddingRight) + px(style.borderLeftWidth) + px(style.borderRightWidth);
            const edgeY = top + px(style.paddingBottom) + px(style.borderTopWidth) + px(style.borderBottomWidth);
            border = [box[2], box[3]];
            content = [Math.max(0, box[2] - edgeX), Math.max(0, box[3] - edgeY)];
            origin = [left, top];
          }
          const now = `${content[0]},${content[1]},${border[0]},${border[1]}`;
          if (now === last) continue;
          o.#targets.set(target, now);
          // The inline size of a box with a vertical writing mode is its height.
          const size = (s) => Object.freeze([vertical ? makeSize(s[1], s[0]) : makeSize(s[0], s[1])]);
          const ratio = win.devicePixelRatio;
          entries.push(makeResizeEntry({ __proto__: null, target, contentRect: rect(origin[0], origin[1], content[0], content[1]), borderBoxSize: size(border), contentBoxSize: size(content),
            devicePixelContentBoxSize: size([Math.round(content[0] * ratio), Math.round(content[1] * ratio)]) }));
        }
        return entries.length ? [o.#callback, entries] : null;
      };
    }
  }
  tag(ResizeObserver, 'ResizeObserver');
  expose('ResizeObserver', ResizeObserver);

  // The four margins of `rootMargin`, as `[value, isPercent]`, in the order top, right, bottom, left.
  const parseMargin = (text) => {
    const parts = trimAscii(text).split(/[\t\n\f\r ]+/).filter((p) => p !== '');
    if (parts.length > 4) throw new SyntaxError('rootMargin has more than four values');
    const values = parts.map((p) => {
      const m = /^(-?\d*\.?\d+)(px|%)$/.exec(p);
      if (!m) throw new SyntaxError('A value of rootMargin must be in px or in percent');
      return [Number(m[1]), m[2] === '%'];
    });
    if (values.length === 0) values.push([0, false]);
    const [top, right = top, bottom = top, left = right] = values;
    return [top, right, bottom, left];
  };
  // The page does not clip the target with the boxes between the target and the root: only the root clips.
  class IntersectionObserver {
    #callback;
    #root;
    #margin;
    #thresholds;
    #targets = new Map();
    constructor(callback, options) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      // The members of the dictionary, in the order of the standard: `root`, `rootMargin`, `threshold`.
      const given = member(options, 'root');
      const root = given === undefined ? null : given;
      if (root !== null && !(isNode(root) && ($.kind(root) === 1 || $.kind(root) === 9))) throw new TypeError('The root is not an element or a document');
      const margin = member(options, 'rootMargin');
      const marginText = margin === undefined ? '0px' : str(margin);
      // `(double or sequence<double>)`.
      const threshold = member(options, 'threshold');
      const items = threshold !== null && (typeof threshold === 'object' || typeof threshold === 'function') ? $.sequence(threshold, num) : null;
      const list = threshold === undefined ? [0] : items !== null ? items : [num(threshold)];
      if (list.some((t) => !(t >= 0 && t <= 1))) throw new RangeError('A threshold must be from 0 to 1');
      this.#callback = callback;
      this.#root = root;
      this.#margin = parseMargin(marginText);
      this.#thresholds = list.length ? list.sort((a, b) => a - b) : [0];
    }
    get root() { return this.#root; }
    get rootMargin() { return this.#margin.map((m) => `${m[0]}${m[1] ? '%' : 'px'}`).join(' '); }
    get thresholds() { return [...this.#thresholds]; }
    observe(target) {
      target = elementArg(target);
      if (!this.#targets.has(target)) this.#targets.set(target, { index: -1, intersecting: false });
      intersectionObservers.add(this);
      sync();
    }
    unobserve(target) {
      this.#targets.delete(elementArg(target));
      if (this.#targets.size === 0) intersectionObservers.delete(this);
      sync();
    }
    disconnect() {
      this.#targets.clear();
      intersectionObservers.delete(this);
      sync();
    }
    // The callback gets each entry in the task of the layout, so no record waits.
    takeRecords() { return []; }
    static {
      intersectionChanges = (o) => {
        const root = o.#root !== null && $.kind(o.#root) === 1 ? o.#root : null;
        let bounds;
        if (root) {
          const r = tree.boundingRect(root);
          bounds = [r.left, r.top, r.right, r.bottom];
        } else {
          bounds = [0, 0, win.innerWidth, win.innerHeight];
        }
        const width = bounds[2] - bounds[0], height = bounds[3] - bounds[1];
        const m = o.#margin.map((v, i) => (v[1] ? (v[0] / 100) * (i % 2 ? width : height) : v[0]));
        bounds = [bounds[0] - m[3], bounds[1] - m[0], bounds[2] + m[1], bounds[3] + m[2]];
        const entries = [];
        for (const [target, state] of o.#targets) {
          let box = rect(0, 0, 0, 0), overlap = rect(0, 0, 0, 0), intersecting = false;
          const inRoot = root ? tree.contains(root, target) && root !== target : true;
          if (connected(target) && inRoot && tree.clientRects(target).length > 0) {
            box = tree.boundingRect(target);
            const left = Math.max(box.left, bounds[0]), top = Math.max(box.top, bounds[1]);
            const right = Math.min(box.right, bounds[2]), bottom = Math.min(box.bottom, bounds[3]);
            // Boxes that only touch at an edge intersect.
            intersecting = right >= left && bottom >= top;
            if (intersecting) overlap = rect(left, top, right - left, bottom - top);
          }
          const area = box.width * box.height;
          const ratio = area > 0 ? Math.min(1, (overlap.width * overlap.height) / area) : intersecting ? 1 : 0;
          let index = o.#thresholds.findIndex((t) => t > ratio);
          if (index < 0) index = o.#thresholds.length;
          if (index === state.index && intersecting === state.intersecting) continue;
          state.index = index;
          state.intersecting = intersecting;
          entries.push(new IntersectionObserverEntry(made, { __proto__: null, time: win.performance.now(), target, rootBounds: rect(bounds[0], bounds[1], bounds[2] - bounds[0], bounds[3] - bounds[1]),
            boundingClientRect: box, intersectionRect: overlap, isIntersecting: intersecting, intersectionRatio: ratio }));
        }
        return entries.length ? [o.#callback, entries] : null;
      };
    }
  }
  tag(IntersectionObserver, 'IntersectionObserver');
  expose('IntersectionObserver', IntersectionObserver);
  // The result is true if a callback ran: the page then does the layout again.
  hooks.observe = () => {
    const calls = [];
    for (const o of [...resizeObservers]) { const c = resizeChanges(o); if (c) calls.push([o, c]); }
    for (const o of [...intersectionObservers]) { const c = intersectionChanges(o); if (c) calls.push([o, c]); }
    for (const [o, [callback, entries]] of calls) {
      try {
        Reflect.apply(callback, o, [entries, o]);
      } catch (e) {
        report(e);
      }
    }
    return calls.length > 0;
  };

  // ---- requestIdleCallback and postMessage ----

  // The page has no idle period of its own: the callback runs in a task of a timer, with 50 ms.
  expose('requestIdleCallback', (callback, options) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    // The callback runs at once, so `timeout` has no effect. The member is read for the conversion only.
    const timeout = member(options, 'timeout');
    if (timeout !== undefined) num(timeout);
    const start = win.performance.now();
    const timeRemaining = () => Math.max(0, Math.round((50 - (win.performance.now() - start)) * 10) / 10);
    return setTimer(false, () => Reflect.apply(callback, win, [{ didTimeout: false, timeRemaining }]), 0, [], true);
  });
  expose('cancelIdleCallback', clearScriptTimer);

  // A script of another frame with the origin of this document can call this function: the message goes to this
  // window, and its source is the window of the script. A script of another origin does not have this function:
  // it has the function of a cross-origin window (`cross.js`).
  expose('postMessage', (message, options, transfer) => {
    // The two forms: `(message, options)` with `transfer` and `targetOrigin`, and `(message, targetOrigin, transfer)`.
    const dictionary = options !== null && typeof options === 'object';
    let target, list;
    if (dictionary) {
      list = transferOf(options);
      const given = member(options, 'targetOrigin');
      target = given === undefined ? '/' : usv(given);
    } else {
      target = options === undefined ? undefined : usv(options);
      list = transferOf(transfer);
    }
    const source = $.frameCaller();
    const origin = $.ownOrigin();
    let send = true;
    if (target !== undefined && target !== '*' && target !== '/') {
      const u = $.urlParse(target);
      if (u === null) fail('SyntaxError', `'${target}' is not an origin`);
      send = u[10] === origin;
    }
    const data = S.serialize(message, false, list);
    if (!send) return;
    setTimer(false, () => dispatch.call(win, messageEvent('message', { __proto__: null, data: S.deserialize(data), origin, source, ports: data.ports })), 0, []);
  });

  // ---- CSS, crypto, and small values ----

  const cssEscape = (value) => {
    const text = str(value);
    let out = '';
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      if (c === 0) out += '�';
      else if ((c >= 1 && c <= 0x1F) || c === 0x7F || (c >= 0x30 && c <= 0x39 && (i === 0 || (i === 1 && text[0] === '-')))) out += `\\${c.toString(16)} `;
      else if (i === 0 && c === 0x2D && text.length === 1) out += '\\-';
      else if (c >= 0x80 || c === 0x2D || c === 0x5F || (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A)) out += text[i];
      else out += `\\${text[i]}`;
    }
    return out;
  };
  const CSS = Object.create(Object.prototype, {
    supports: {
      value(a, b) {
        if (arguments.length >= 2) {
          const property = str(a);
          return $.cssSupports(property, str(b));
        }
        return $.cssSupports(str(a));
      },
      writable: true, enumerable: true, configurable: true,
    },
    escape: { value: cssEscape, writable: true, enumerable: true, configurable: true },
    // CSS Properties and Values API 1, section 4.1.
    registerProperty: {
      value(definition) {
        const inherits = member(definition, 'inherits');
        if (inherits === undefined) throw new TypeError('The member inherits is missing');
        const initial = member(definition, 'initialValue');
        const initialText = initial === undefined ? null : str(initial);
        const name = member(definition, 'name');
        if (name === undefined) throw new TypeError('The member name is missing');
        const nameText = str(name);
        const syntax = member(definition, 'syntax');
        const error = $.registerProperty(nameText, syntax === undefined ? '*' : str(syntax), !!inherits, initialText);
        if (error !== null) fail(error, 'The custom property cannot be registered');
      },
      writable: true, enumerable: true, configurable: true,
    },
    [Symbol.toStringTag]: { value: 'CSS', configurable: true },
  });
  expose('CSS', CSS);

  Object.defineProperty(win.navigator, 'javaEnabled', { value: () => false, writable: true, enumerable: true, configurable: true });
  let status = '';
  Object.defineProperty(win, 'status', { get: () => status, set: (v) => { status = str(v); }, enumerable: true, configurable: true });
  // There is no Selection: `getSelection` is not defined, so that a page can find that.
  delete win.getSelection;

  // ---- The style sheets of the elements ----
  //
  // A script can read and change the rules of a `style` element and of a `link` element (`insertRule`,
  // `deleteRule`, `cssRules`): the libraries that write CSS from scripts use this. Rust says if a `link` element has
  // a sheet, and if the document can read it (`$.linkSheet`). A rule has its text. The `style`
  // object of a style rule reads the declarations from the text and writes them into it. A sheet that a script made
  // with `new CSSStyleSheet()` gives its rules to the documents and the shadow roots that have it in
  // `adoptedStyleSheets`.

  // The rules at the top level of a sheet.
  const splitRules = (text) => {
    const rules = [];
    let depth = 0, from = 0;
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (c === '/' && text[i + 1] === '*') {
        const end = text.indexOf('*/', i + 2);
        i = end < 0 ? text.length : end + 1;
      } else if (c === '"' || c === "'") {
        for (i++; i < text.length && text[i] !== c; i++) if (text[i] === '\\') i++;
      } else if (c === '\\') {
        i++;
      } else if (c === '{') {
        depth++;
      } else if ((c === '}' && depth > 0 && --depth === 0) || (c === ';' && depth === 0)) {
        const rule = trimAscii(text.slice(from, i + 1).replace(/^([\t\n\f\r ]|\/\*[^]*?\*\/)+/, ''));
        if (rule !== '' && rule !== ';') rules.push(rule);
        from = i + 1;
      }
    }
    return rules;
  };
  const ruleTypes = { import: 3, media: 4, 'font-face': 5, page: 6, keyframes: 7, '-webkit-keyframes': 7, namespace: 10, 'counter-style': 11, supports: 12 };
  // The text of a rule. A script can give a rule its own `cssText`.
  let ruleText, ruleSheet, ruleParent, childRules, setRuleText, spliceRules, ruleChanged;
  class CSSRule {
    #text; #sheet; #parent; #rules = null;
    static {
      ruleText = (r) => r.#text;
      ruleSheet = (r) => r.#sheet;
      ruleParent = (r) => r.#parent;
      // The rules in the block of a rule. The list is made at the first read, so that a deep nest of blocks
      // makes no deep recursion when a sheet is made.
      childRules = (r) => {
        if (r.#rules === null) {
          const text = r.#text;
          // The last declaration in an `@scope` rule has no `;`.
          r.#rules = splitRules(`${text.slice(text.indexOf('{') + 1, text.length - 1)};`).map((t) => makeRule(t, r.#sheet, r));
        }
        return r.#rules;
      };
      // Gives a rule a new text. Each rule around it gets the text of its rules, and the sheet goes to the page.
      setRuleText = (r, text) => {
        r.#text = text;
        let top = r;
        for (let p = r.#parent; p !== null; p = p.#parent) {
          const head = p.#text.slice(0, p.#text.indexOf('{') + 1);
          p.#text = `${head} ${childRules(p).map(ruleText).join(' ')} }`;
          top = p;
        }
        // A rule that a script removed has no sheet.
        if (r.#sheet !== null) ruleChanged(r.#sheet, top);
      };
      // Removes `remove` rules at the index in the block of a rule and inserts the rules with the texts.
      spliceRules = (r, index, remove, ...texts) => {
        for (const old of childRules(r).splice(index, remove, ...texts.map((t) => makeRule(t, r.#sheet, r)))) old.#sheet = old.#parent = null;
        const text = r.#text;
        setRuleText(r, `${text.slice(0, text.indexOf('{') + 1)} ${childRules(r).map(ruleText).join(' ')} }`);
      };
    }
    constructor(key, text, sheet, parent) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#text = text;
      this.#sheet = sheet;
      this.#parent = parent;
    }
    get cssText() { return this.#text; }
    get parentStyleSheet() { return this.#sheet; }
    get parentRule() { return this.#parent; }
    get type() { const at = /^@([-\w]+)/.exec(this.#text); return at === null ? 1 : ruleTypes[at[1].toLowerCase()] ?? 0; }
  }
  // A style rule. Its `style` object reads the declarations from the text of the rule and writes them into it
  // (`hooks.ruleBlock`, `hooks.setRuleBlock`). The rules in the block (`@starting-style`) stay, after the
  // declarations.
  const ruleSelector = (text) => trimAscii(text.slice(0, text.indexOf('{')));
  const ruleBody = (text) => text.slice(text.indexOf('{') + 1, text.length - 1);
  const styleRuleText = (selector, block, text) =>
    [selector, '{', block, ...splitRules(ruleBody(text)).filter((t) => t.startsWith('@') && t.endsWith('}')), '}'].filter((t) => t !== '').join(' ');
  hooks.ruleBlock = (r) => ruleBody(ruleText(r));
  hooks.setRuleBlock = (r, block) => { setRuleText(r, styleRuleText(ruleSelector(ruleText(r)), block, ruleText(r))); };
  class CSSStyleRule extends CSSRule {
    #style = null;
    #block() { return this.#style ??= $.collection(this, 'ruleStyle'); }
    get selectorText() { this.#style; return ruleSelector(ruleText(this)); }
    set selectorText(v) {
      const block = $.styleText(this.#block());
      v = trimAscii(str(v));
      if ($.selectorValid(v, isScoped(this))) setRuleText(this, styleRuleText(v, block, ruleText(this)));
    }
    get style() { return this.#block(); }
    set style(v) { $.setStyleText(this.#block(), str(v)); }
    get cssText() { return styleRuleText(ruleSelector(ruleText(this)), $.styleText(this.#block()), ruleText(this)); }
  }
  // The text of the rule for `insertRule`.
  const oneRule = (text) => {
    const parts = splitRules(text);
    if (parts.length !== 1 || !/[;}]$/.test(parts[0]) || /^[{};]/.test(parts[0])) fail('SyntaxError', 'The text is not one rule');
    return parts[0];
  };
  const ruleIndex = (value, limit) => {
    const i = Math.trunc(num(value)) || 0;
    if (i < 0 || i > limit) fail('IndexSizeError', 'The index is not in the range of the rules');
    return i;
  };
  // A rule with a block of rules (CSS Conditional 3, section 7.1).
  class CSSGroupingRule extends CSSRule {
    #group = true;
    get cssRules() { this.#group; return childRules(this); }
    insertRule(rule, index = 0) {
      this.#group;
      const text = str(rule);
      const i = ruleIndex(index, childRules(this).length);
      const one = oneRule(text);
      if (/^@(import|namespace)\b/i.test(one)) fail('HierarchyRequestError', 'The rule cannot be in another rule');
      spliceRules(this, i, 0, one);
      return i;
    }
    deleteRule(index) {
      this.#group;
      spliceRules(this, ruleIndex(index, childRules(this).length - 1), 1);
    }
  }
  // `@scope` (CSS Cascade 6, section 2.5). `start` and `end` are the selectors of the prelude, or `null`.
  class CSSScopeRule extends CSSGroupingRule {
    #bounds;
    constructor(key, text, sheet, parent, bounds) {
      super(key, text, sheet, parent);
      this.#bounds = bounds;
    }
    get start() { return this.#bounds[0]; }
    get end() { return this.#bounds[1]; }
  }
  // A grouping rule with a condition (CSS Conditional 3, section 7.2). Only `@container` has a class of its own.
  class CSSConditionRule extends CSSGroupingRule {
    #condition;
    constructor(key, text, sheet, parent, condition) {
      super(key, text, sheet, parent);
      this.#condition = condition;
    }
    get conditionText() { return this.#condition; }
  }
  // `@container` (CSS Conditional 5, section 8). `parts` has the condition, the name, and the query. The last two are
  // empty for a list of conditions.
  class CSSContainerRule extends CSSConditionRule {
    #name; #query;
    constructor(key, text, sheet, parent, parts) {
      super(key, text, sheet, parent, key === secret ? parts[0] : '');
      this.#name = parts[1];
      this.#query = parts[2];
    }
    get containerName() { return this.#name; }
    get containerQuery() { return this.#query; }
  }
  // True if the rule is in an `@scope` rule: its selectors are scoped selectors.
  const isScoped = (r) => {
    for (let p = ruleParent(r); p !== null; p = ruleParent(p)) if (/^@scope\b/i.test(ruleText(p))) return true;
    return false;
  };
  // The rules of cascade layers (CSS Cascade 5, section 6.4.6). The text after `@layer` has the names.
  const layerText = (text) => text.slice(6, text.endsWith('}') ? text.indexOf('{') : text.length - 1);
  class CSSLayerBlockRule extends CSSGroupingRule {
    #name;
    constructor(key, text, sheet, parent) {
      super(key, text, sheet, parent);
      this.#name = trimAscii(layerText(text));
    }
    get name() { return this.#name; }
  }
  // `@starting-style` with a block of rules (CSS Transitions 2, section 3.3.1).
  class CSSStartingStyleRule extends CSSGroupingRule {}
  // `@counter-style` (CSS Counter Styles 3, section 8). The rule keeps its text; Rust reads a descriptor from the
  // text, and it makes the text with a new value. A value that is not valid changes nothing.
  class CSSCounterStyleRule extends CSSRule {
    #counter = true;
    static #get(r, key) { r.#counter; return $.counterRuleGet(ruleText(r), key); }
    static #set(r, key, value) {
      r.#counter;
      const text = $.counterRuleSet(ruleText(r), key, str(value));
      if (text !== null) setRuleText(r, text);
    }
    get name() { return CSSCounterStyleRule.#get(this, 'name'); }
    set name(v) { CSSCounterStyleRule.#set(this, 'name', v); }
    get system() { return CSSCounterStyleRule.#get(this, 'system'); }
    set system(v) { CSSCounterStyleRule.#set(this, 'system', v); }
    get symbols() { return CSSCounterStyleRule.#get(this, 'symbols'); }
    set symbols(v) { CSSCounterStyleRule.#set(this, 'symbols', v); }
    get additiveSymbols() { return CSSCounterStyleRule.#get(this, 'additive-symbols'); }
    set additiveSymbols(v) { CSSCounterStyleRule.#set(this, 'additive-symbols', v); }
    get negative() { return CSSCounterStyleRule.#get(this, 'negative'); }
    set negative(v) { CSSCounterStyleRule.#set(this, 'negative', v); }
    get prefix() { return CSSCounterStyleRule.#get(this, 'prefix'); }
    set prefix(v) { CSSCounterStyleRule.#set(this, 'prefix', v); }
    get suffix() { return CSSCounterStyleRule.#get(this, 'suffix'); }
    set suffix(v) { CSSCounterStyleRule.#set(this, 'suffix', v); }
    get range() { return CSSCounterStyleRule.#get(this, 'range'); }
    set range(v) { CSSCounterStyleRule.#set(this, 'range', v); }
    get pad() { return CSSCounterStyleRule.#get(this, 'pad'); }
    set pad(v) { CSSCounterStyleRule.#set(this, 'pad', v); }
    get speakAs() { return CSSCounterStyleRule.#get(this, 'speak-as'); }
    set speakAs(v) { CSSCounterStyleRule.#set(this, 'speak-as', v); }
    get fallback() { return CSSCounterStyleRule.#get(this, 'fallback'); }
    set fallback(v) { CSSCounterStyleRule.#set(this, 'fallback', v); }
  }
  // `@property` (CSS Properties and Values API 1, section 6.1).
  class CSSPropertyRule extends CSSRule {
    #parts;
    constructor(key, sheet, parent, parts) {
      super(key, parts[0], sheet, parent);
      this.#parts = parts;
    }
    get name() { return this.#parts[1]; }
    get syntax() { return this.#parts[2]; }
    get inherits() { return this.#parts[3]; }
    get initialValue() { return this.#parts[4]; }
  }
  class CSSLayerStatementRule extends CSSRule {
    #names;
    constructor(key, text, sheet, parent) {
      super(key, text, sheet, parent);
      this.#names = Object.freeze(layerText(text).split(',').map(trimAscii));
    }
    get nameList() { return this.#names; }
  }
  class CSSImportRule extends CSSRule {
    #layer;
    constructor(key, text, sheet, parent) {
      super(key, text, sheet, parent);
      // The layer after the URL: `layer(name)`, `layer` for an anonymous layer, or none.
      const m = /^@import[\t\n\f\r ]*(?:url\((?:[^)"']|"[^"]*"|'[^']*')*\)|"[^"]*"|'[^']*')[\t\n\f\r ]*(?:layer\(([^)]*)\)|(layer)(?![-\w(]))?/i.exec(text);
      this.#layer = m === null ? null : m[1] !== undefined ? trimAscii(m[1]) : m[2] !== undefined ? '' : null;
    }
    get layerName() { return this.#layer; }
  }
  // The object of the class of a rule.
  const makeRule = (text, sheet, parent) => {
    const at = /^@([-\w]+)/.exec(text);
    const name = at === null ? '' : at[1].toLowerCase();
    if (name === 'layer') return new (text.endsWith('}') ? CSSLayerBlockRule : CSSLayerStatementRule)(secret, text, sheet, parent);
    if (name === 'starting-style' && text.endsWith('}')) return new CSSStartingStyleRule(secret, text, sheet, parent);
    if (name === 'scope') {
      const bounds = $.scopeRule(text);
      if (bounds !== null) return new CSSScopeRule(secret, text, sheet, parent, bounds);
    }
    if (name === 'container') {
      const parts = $.containerRule(text);
      if (parts !== null) return new CSSContainerRule(secret, text, sheet, parent, parts);
    }
    if (name === 'counter-style') {
      // The rule has the text of its valid descriptors. A text that is not such a rule is a rule without a class.
      const counter = $.counterRule(text);
      if (counter !== null) return new CSSCounterStyleRule(secret, counter, sheet, parent);
    }
    if (name === 'property') {
      const parts = $.propertyRule(text);
      if (parts !== null) return new CSSPropertyRule(secret, sheet, parent, parts);
    }
    const isStyle = at === null && text.includes('{') && text.endsWith('}');
    return new (name === 'import' ? CSSImportRule : isStyle ? CSSStyleRule : CSSRule)(secret, text, sheet, parent);
  };
  const sheets = new WeakMap();
  // The adopted sheets of a document or of a shadow root: the list and its proxy (`adoptedStyleSheets`).
  const adopted = new WeakMap();
  const WeakRef = win.WeakRef;
  let syncAdopted, isConstructed, isSheet;
  class CSSStyleSheet {
    // The rules are `null` until the first read: the list of the sheets of a document must not parse each file.
    // `#href` is the URL of the sheet of a `link` element, and `#readable` is false if its file is of another
    // origin and has no CORS check.
    // `#texts` is the list of Rust with the text of each rule (`js/sheets.rs`), or `null` before the first change.
    #owner; #source; #rules = null; #texts = null; #href = null; #readable = true;
    // The media query and the `disabled` flag of a sheet that a script made, and the documents and the shadow
    // roots that have the sheet in `adoptedStyleSheets`. The set has weak references: a sheet that a script
    // keeps does not keep a shadow tree that the document dropped.
    #media = ''; #disabled = false; #adopters = new Set();
    // `new CSSStyleSheet()` makes a sheet without an element.
    constructor(key, owner, link) {
      this.#owner = key === secret ? owner : null;
      // The source is the text of a `style` element, or the number of the load of a `link` element.
      this.#source = this.#owner === null ? '' : link === null ? textOf(owner) : link[0];
      if (link !== null && this.#owner !== null) {
        this.#href = link[1];
        this.#readable = link[2];
      }
      if (this.#owner === null) {
        this.#rules = [];
        // The members of `CSSStyleSheetInit` of a script, in the order of the standard. `baseURL` is not used.
        const baseURL = member(key, 'baseURL');
        if (baseURL !== undefined) str(baseURL);
        this.#disabled = !!member(key, 'disabled');
        const media = member(key, 'media');
        if (media !== undefined) this.#media = str(media);
      }
    }
    get #list() {
      if (this.#rules === null) {
        const text = this.#href === null ? this.#source : $.linkSheetText(this.#source) ?? '';
        this.#rules = splitRules(text).filter((rule) => !/^@charset\b/i.test(rule)).map((rule) => makeRule(rule, this, null));
      }
      return this.#rules;
    }
    // The list for a script (CSSOM, section 6.1.2, the origin-clean flag).
    get #open() {
      if (!this.#readable) fail('SecurityError', 'The style sheet is of another origin');
      return this.#list;
    }
    static {
      syncAdopted = (root, before) => CSSStyleSheet.#sync(root, before);
      // True for a sheet that a script made.
      ruleChanged = (s, rule) => {
        if (s.#texts !== null && !$.ruleText(s.#texts, s.#list, rule, ruleText(rule))) s.#texts = null;
        // A rule that a script removed changes nothing.
        if (s.#texts !== null || s.#list.includes(rule)) s.#changed();
      };
      isSheet = (v) => v !== null && typeof v === 'object' && #owner in v;
      isConstructed = (v) => isSheet(v) && v.#owner === null;
    }
    // Gives the sheets of `root` to the page. `before` is the list before the change.
    get #textList() { return this.#texts ??= $.ruleTexts(this.#list.map(ruleText)); }
    // Removes `remove` rules at the index and inserts `rule`, if there is one.
    #splice(index, remove, ...rule) {
      if (!$.ruleSplice(this.#textList, this.#list, index, remove, rule[0], rule.length === 0 ? undefined : ruleText(rule[0]))) {
        this.#list.splice(index, remove, ...rule);
        this.#texts = null;
      }
      this.#changed();
    }
    static #sync(root, before) {
      const { list, ref } = adopted.get(root);
      for (const s of before) if (!list.includes(s)) s.#adopters.delete(ref);
      const out = [];
      for (const s of list) {
        s.#adopters.add(ref);
        if (!s.#disabled) out.push(s.#media, s.#textList);
      }
      $.setAdopted(root, out);
    }
    // The text of a sheet that a script made replaces its rules. `@import` rules are ignored.
    replaceSync(text) {
      text = str(text);
      if (this.#owner !== null) fail('NotAllowedError', 'The sheet belongs to an element');
      this.#rules = splitRules(text).filter((rule) => !/^@import\b/i.test(rule)).map((rule) => makeRule(rule, this, null));
      this.#texts = null;
      this.#changed();
    }
    replace(text) {
      try {
        this.replaceSync(text);
        return Promise.resolve(this);
      } catch (e) {
        return Promise.reject(e);
      }
    }
    // The sheet of a `style` element or of a `link` element in a document, or `null`.
    static of(el) {
      const link = $.isHtml(el, 'link') ? $.linkSheet(el) : null;
      if (link === null && !$.isHtml(el, 'style')) return null;
      let sheet = sheets.get(el);
      // A new text content or a new load makes a new sheet.
      if (sheet === undefined || sheet.#source !== (link === null ? textOf(el) : link[0])) sheets.set(el, sheet = new CSSStyleSheet(secret, el, link));
      return sheet;
    }
    get ownerNode() { return this.#owner; }
    get parentStyleSheet() { this.#owner; return null; }
    get href() { return this.#href; }
    get type() { this.#owner; return 'text/css'; }
    get title() { return this.#owner === null ? null : $.attr(this.#owner, 'title'); }
    get disabled() { return this.#disabled; }
    set disabled(v) {
      v = !!v;
      if (v === this.#disabled) return;
      this.#disabled = v;
      this.#changed();
    }
    // The list is the list of the sheet: a script must not change it.
    get cssRules() { return this.#open; }
    get rules() { return this.#open; }
    #changed() {
      // An old sheet of an element changes nothing. Without a list, no script read the rules: they are the source.
      if (this.#owner !== null && sheets.get(this.#owner) === this) {
        $.setSheetRules(this.#owner, this.#source, this.#disabled ? $.ruleTexts([]) : this.#rules === null ? null : this.#textList);
      }
      for (const ref of [...this.#adopters]) {
        const root = ref.deref();
        if (root === undefined) this.#adopters.delete(ref);
        else CSSStyleSheet.#sync(root, []);
      }
    }
    insertRule(rule, index = 0) {
      const text = str(rule);
      const list = this.#open;
      const i = ruleIndex(index, list.length);
      this.#splice(i, 0, makeRule(oneRule(text), this, null));
      return i;
    }
    deleteRule(index) {
      const list = this.#open;
      this.#splice(ruleIndex(index, list.length - 1), 1);
    }
    addRule(selector, style, index) {
      const text = `${str(selector)} { ${str(style)} }`;
      this.insertRule(text, index === undefined ? this.#open.length : index);
      return -1;
    }
    removeRule(index) { this.deleteRule(index === undefined ? 0 : index); }
  }
  const sheetOf = CSSStyleSheet.of;
  delete CSSStyleSheet.of;

  // `adoptedStyleSheets` of a document and of a shadow root. The value is an array that tells the page each
  // change (`push`, `splice`, an assignment to an index). An item is a sheet that a script made.
  const adoptedOf = (root) => {
    const kind = root !== null && typeof root === 'object' ? $.kind(root) : 0;
    if (kind !== 9 && !(kind === 11 && $.shadowInfo(root) !== null)) throw new TypeError('Illegal invocation');
    let entry = adopted.get(root);
    if (entry === undefined) {
      const list = [];
      const change = (apply) => {
        const before = [...list];
        const ok = apply();
        syncAdopted(root, before);
        return ok;
      };
      const index = (key) => typeof key === 'string' && /^(0|[1-9]\d*)$/.test(key);
      const proxy = new Proxy(list, {
        set(target, key, value, receiver) {
          if (index(key) && !isConstructed(value)) fail('NotAllowedError', 'An adopted style sheet must come from new CSSStyleSheet()');
          return change(() => Reflect.set(target, key, value, receiver));
        },
        defineProperty(target, key, descriptor) {
          if (index(key) && !isConstructed(descriptor.value)) fail('NotAllowedError', 'An adopted style sheet must come from new CSSStyleSheet()');
          return change(() => Reflect.defineProperty(target, key, descriptor));
        },
        deleteProperty(target, key) { return change(() => Reflect.deleteProperty(target, key)); },
      });
      adopted.set(root, entry = { list, proxy, ref: new WeakRef(root) });
    }
    return entry;
  };
  for (const name of ['Document', 'ShadowRoot']) {
    Object.defineProperty(win[name].prototype, 'adoptedStyleSheets', {
      get() { return adoptedOf(this).proxy; },
      set(value) {
        const { list } = adoptedOf(this);
        const next = seq(value, (v) => { if (!isSheet(v)) throw new TypeError('A value is not a CSSStyleSheet'); return v; });
        if (!next.every(isConstructed)) fail('NotAllowedError', 'An adopted style sheet must come from new CSSStyleSheet()');
        const before = list.splice(0, list.length, ...next);
        syncAdopted(this, before);
      },
      enumerable: true, configurable: true,
    });
  }
  for (const C of [CSSStyleSheet, CSSRule, CSSStyleRule, CSSImportRule, CSSGroupingRule, CSSScopeRule, CSSConditionRule, CSSContainerRule, CSSLayerBlockRule, CSSLayerStatementRule, CSSStartingStyleRule, CSSCounterStyleRule, CSSPropertyRule]) { tag(C, C.name); expose(C.name, C); }
  for (const name of ['HTMLStyleElement', 'HTMLLinkElement']) {
    Object.defineProperty(win[name].prototype, 'sheet', { get() { return connected(this) ? sheetOf(this) : null; }, enumerable: true, configurable: true });
  }
  // The sheets of the `style` elements and of the `link` elements, in the order of the tree.
  for (const name of ['Document', 'ShadowRoot']) {
    const proto = win[name].prototype;
    Object.defineProperty(proto, 'styleSheets', {
      get() { return [...proto.querySelectorAll.call(this, 'style, link')].map(sheetOf).filter((s) => s !== null); },
      enumerable: true, configurable: true,
    });
  }


  // `performance.timing`: the times of the load of the document, in milliseconds of the wall clock. The times
  // before the document (the request and the response) are the start time: the page does not record them.
  // The page gives the time origin only after the bindings are there.
  const start = () => Math.round(win.performance.timeOrigin);
  // `times` has numbers of `performance.now()`, for the navigation entry too (`common.js`). null: not yet.
  const times = { domInteractive: null, domContentLoadedEventStart: null, domContentLoadedEventEnd: null, domComplete: null, loadEventStart: null, loadEventEnd: null };
  const record = (name) => { if (times[name] === null) times[name] = win.performance.now(); };
  doc.addEventListener('readystatechange', () => {
    if (doc.readyState === 'interactive') record('domInteractive');
    if (doc.readyState === 'complete') record('domComplete');
  }, true);
  doc.addEventListener('DOMContentLoaded', () => { record('domContentLoadedEventStart'); setTimer(false, () => record('domContentLoadedEventEnd'), 0, []); }, true);
  win.addEventListener('load', () => { record('loadEventStart'); setTimer(false, () => { record('loadEventEnd'); S.navigationEnds(); }, 0, []); }, true);
  S.navigationEntry(times);
  const timing = {};
  for (const name of ['navigationStart', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'requestStart', 'responseStart', 'responseEnd', 'domLoading']) {
    Object.defineProperty(timing, name, { get: start, enumerable: true });
  }
  for (const name of ['unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'secureConnectionStart']) Object.defineProperty(timing, name, { get: () => 0, enumerable: true });
  for (const name of Object.keys(times)) Object.defineProperty(timing, name, { get: () => (times[name] === null ? 0 : Math.round(start() + times[name])), enumerable: true });
  Object.defineProperty(timing, 'toJSON', { value() { return { ...this }; } });
  Object.defineProperty(win.performance, 'timing', { get: () => timing, enumerable: true, configurable: true });
})
