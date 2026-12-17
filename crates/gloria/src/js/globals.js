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
  const { mix, secret, expose, fail, report, setTimer, clearScriptTimer, dispatch, isNode, parentOf, connected, firstOf, lastOf, nextOf, previousOf, textOf, tree, transferOf, messageEvent, str, usv, num, member, seq, callOperation, trimAscii } = S;
  const Event = win.Event, doc = win.document;
  // The function of the start: a script can put its own function in the place of the global.
  const getComputedStyle = win.getComputedStyle;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- TreeWalker and NodeIterator ----

  const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xFFFFFFFF, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4, SHOW_CDATA_SECTION: 8,
    SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32, SHOW_PROCESSING_INSTRUCTION: 64, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_TYPE: 512,
    SHOW_DOCUMENT_FRAGMENT: 1024, SHOW_NOTATION: 2048 };
  // The standard says that `NodeFilter` is a callback interface: an object with the constants.
  const NodeFilterObject = { NodeFilter() { throw new TypeError('Illegal constructor'); } }.NodeFilter;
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
    createTreeWalker: { value(root, whatToShow = undefined, filter) { return new TreeWalker(secret, traversalArgs(root, whatToShow, filter)); }, writable: true, enumerable: true, configurable: true },
    createNodeIterator: { value(root, whatToShow = undefined, filter) { return new NodeIterator(secret, traversalArgs(root, whatToShow, filter)); }, writable: true, enumerable: true, configurable: true },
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
    observe(target, options = undefined) {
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
            const edgeX = left + px(style.paddingRight) + px(style.borderLeftWidth) + px(style.borderRightWidth) + box[12];
            const edgeY = top + px(style.paddingBottom) + px(style.borderTopWidth) + px(style.borderBottomWidth) + box[13];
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
    constructor(callback, options = undefined) {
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
          entries.push(new IntersectionObserverEntry(made, { __proto__: null, time: $.now(), target, rootBounds: rect(bounds[0], bounds[1], bounds[2] - bounds[0], bounds[3] - bounds[1]),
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

  class IdleDeadline {
    #start;
    constructor(key, start) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#start = start;
    }
    get didTimeout() { this.#start; return false; }
    timeRemaining() { return Math.max(0, Math.round((50 - ($.now() - this.#start)) * 10) / 10); }
  }
  tag(IdleDeadline, 'IdleDeadline');
  expose('IdleDeadline', IdleDeadline);
  // The page has no idle period of its own: the callback runs in a task of a timer, with 50 ms.
  expose('requestIdleCallback', (callback, options = undefined) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    // The callback runs at once, so `timeout` has no effect. The member is read for the conversion only.
    const timeout = member(options, 'timeout');
    if (timeout !== undefined) num(timeout);
    const start = $.now();
    return setTimer(false, () => Reflect.apply(callback, win, [new IdleDeadline(secret, start)]), 0, [], true);
  });
  expose('cancelIdleCallback', (id) => clearScriptTimer(id));

  // A script of another frame with the origin of this document can call this function: the message goes to this
  // window, and its source is the window of the script. A script of another origin does not have this function:
  // it has the function of a cross-origin window (`cross.js`).
  expose('postMessage', (message, options = undefined, transfer = undefined) => {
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
      value(a, b = undefined) {
        S.needs(arguments, 1);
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

  S.onNavigator({ javaEnabled() { S.theNavigator(this); return false; } });

  // ---- The style sheets of the elements ----
  //
  // A script can read and change the rules of a `style` element and of a `link` element (`insertRule`,
  // `deleteRule`, `cssRules`): the libraries that write CSS from scripts use this. Rust says if a `link` element has
  // a sheet, and if the document can read it (`$.linkSheet`). A rule has its text. The `style`
  // object of a style rule reads the declarations from the text and writes them into it. A sheet that a script made
  // with `new CSSStyleSheet()` gives its rules to the documents and the shadow roots that have it in
  // `adoptedStyleSheets`.

  // The rule objects. Rust finds the rules in a text (`$.ruleList`, `css/rule_text.rs`) and gives for each one the name of
  // its class, its text, the index of the `{` of its block, and the normal forms of the parts of its prelude. The text
  // is the state for the page. The declarations at the start of a style rule and the rules in a block are read at the
  // first use, so that a deep nest of blocks makes no deep recursion when a sheet is made.
  const ruleTypes = { style: 1, import: 3, media: 4, 'font-face': 5, page: 6, keyframes: 7, keyframe: 8, margin: 9, namespace: 10, 'counter-style': 11, supports: 12, 'font-feature-values': 14 };
  // The kinds with a block of rules.
  const groupKinds = ['media', 'supports', 'container', 'layer', 'scope', 'starting-style', 'function'];
  // The place of the rules in a rule, for Rust: in a style rule, in an `@scope` rule, in an `@keyframes` rule, and so on. A group rule
  // has the place of the rule around it, and 0 is the sheet.
  const rulePlaces = { style: 1, scope: 2, keyframes: 3, page: 4, function: 5 };
  // The object of `cssRules`: it reads the array of the bindings. No script gets the array.
  const ruleLists = new WeakMap();
  const ruleListOf = (array) => {
    let list = ruleLists.get(array);
    if (list === undefined) ruleLists.set(array, list = $.collection(array, 'rules'));
    return list;
  };
  let ruleText, ruleKind, rulePart, ruleShow, childRules, ruleHead, setRulePart, spliceRules, ruleChanged, dropRule, rulePlace, outerPlace, setWholeText, ruleSheet, isRule;
  class CSSRule {
    #kind; #text; #open; #parts; #inner; #outer; #sheet; #parent; #rules = null; #block = null; #style = null;
    static {
      isRule = (v) => #kind in v;
      ruleText = (r) => r.#text;
      ruleKind = (r) => r.#kind;
      rulePart = (r, i) => r.#parts[i];
      rulePlace = (r) => r.#inner;
      outerPlace = (r) => r.#outer;
      ruleSheet = (r) => r.#sheet;
      dropRule = (r) => { r.#sheet = r.#parent = null; };
      const bare = (r) => r.#kind === 'nested' || r.#kind === 'function-declarations';
      const body = (r) => (bare(r) ? r.#text : r.#text.slice(r.#open + 1, r.#text.length - 1));
      childRules = (r) => {
        if (r.#rules === null) {
          const list = r.#kind in rulePlaces || groupKinds.includes(r.#kind) ? $.ruleList(body(r), r.#inner) : [];
          if (r.#kind === 'style' || r.#kind === 'page') r.#block = list.length > 0 && list[0][0] === 'nested' ? list.shift()[1] : '';
          r.#rules = list.map((entry) => makeRule(entry, null, r)).filter((rule) => rule !== null);
        }
        return r.#rules;
      };
      // The declarations of the rule itself.
      const block = (r) => {
        if (r.#kind === 'style' || r.#kind === 'page') childRules(r);
        return r.#block ??= body(r);
      };
      // Makes the text of a rule from its parts.
      const join = (r) => {
        const kids = r.#rules === null ? '' : r.#rules.map(ruleText).join(' ');
        r.#text = bare(r) ? r.#block : `${r.#text.slice(0, r.#open)}{${r.#block ?? ''} ${kids}}`;
      };
      // Each rule around a changed rule gets a new text, and the sheet goes to the page.
      const changed = (r) => {
        let top = r;
        for (let p = r.#parent; p !== null; p = p.#parent) {
          childRules(p);
          join(p);
          top = p;
        }
        // A rule that a script removed has no sheet.
        if (top.#sheet !== null) ruleChanged(top.#sheet, top);
      };
      // Gives the prelude of a rule a new text, and the parts from the index their new normal forms.
      setRulePart = (r, head, i, ...parts) => {
        r.#parts.splice(i, parts.length, ...parts);
        r.#text = head + r.#text.slice(r.#open);
        r.#open = head.length;
        changed(r);
      };
      setWholeText = (r, text) => { r.#text = text; changed(r); };
      // Removes `remove` rules at the index in the block of a rule and inserts the rules.
      spliceRules = (r, index, remove, ...rules) => {
        for (const old of childRules(r).splice(index, remove, ...rules)) dropRule(old);
        join(r);
        changed(r);
      };
      hooks.ruleBlock = block;
      hooks.setRuleBlock = (r, text) => {
        block(r);
        r.#block = text;
        join(r);
        changed(r);
      };
      ruleHead = (r) => {
        const [name] = r.#parts;
        switch (r.#kind) {
          case 'style': case 'keyframe': return name;
          case 'media': return `@media ${r.#parts[0]}`;
          case 'margin': return `@${name}`;
          case 'keyframes': return `${/^@-webkit-/i.test(r.#text) ? '@-webkit-keyframes' : '@keyframes'} ${name}`;
          default: return name === '' ? `@${r.#kind}` : `@${r.#kind} ${name}`;
        }
      };
      // The serialization of a rule (CSSOM, section 6.7.3), with the white space of the usual browsers.
      ruleShow = (r) => {
        // A `CSSNestedDeclarations` object without declarations has no text.
        const lines = (first) => `${first}${childRules(r).map(ruleShow).filter((text) => text !== '').map((text) => `  ${text}\n`).join('')}}`;
        switch (r.#kind) {
          case 'style': case 'keyframe': case 'font-face': case 'page': case 'margin': case 'position-try': {
            const text = $.blockText(block(r), r.#kind);
            if (r.#kind === 'page') return [`${ruleHead(r)} {`, ...[text].filter((t) => t !== ''), ...childRules(r).map(ruleShow), '}'].join(' ');
            if (childRules(r).length > 0) return lines(`${ruleHead(r)} {\n${text === '' ? '' : `  ${text}\n`}`);
            return text === '' ? `${ruleHead(r)} { }` : `${ruleHead(r)} { ${text} }`;
          }
          case 'nested': case 'function-declarations': return $.blockText(block(r), r.#kind);
          case 'function': return [`${ruleHead(r)} {`, ...childRules(r).map(ruleShow).filter((text) => text !== ''), '}'].join(' ');
          case 'keyframes': return lines(`${ruleHead(r)} { \n`);
          default: return groupKinds.includes(r.#kind) ? lines(`${ruleHead(r)} {\n`) : r.#text;
        }
      };
    }
    constructor(key, entry, sheet, parent) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      [this.#kind, this.#text, this.#open, this.#parts] = entry;
      this.#sheet = sheet;
      this.#parent = parent;
      this.#outer = parent === null ? 0 : parent.#inner;
      this.#inner = rulePlaces[this.#kind] ?? this.#outer;
    }
    get cssText() { return ruleShow(this); }
    // The rules do not change by this member (CSSOM, section 6.4.2).
    set cssText(v) { this.#text; str(v); }
    get parentStyleSheet() {
      let top = this;
      while (top.#parent !== null) top = top.#parent;
      return top.#sheet;
    }
    get parentRule() { return this.#parent; }
    get type() { return ruleTypes[this.#kind] ?? 0; }
    // The `style` object of the rule. It reads the declarations with `hooks.ruleBlock`.
    static style(r) { return r.#style ??= $.collection(r, 'ruleStyle', r.#kind); }
  }
  const ruleStyle = CSSRule.style;
  delete CSSRule.style;
  for (const [name, value] of Object.entries({ STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, MARGIN_RULE: 9, NAMESPACE_RULE: 10, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12, FONT_FEATURE_VALUES_RULE: 14 })) {
    for (const o of [CSSRule, CSSRule.prototype]) Object.defineProperty(o, name, { value, enumerable: true });
  }
  // The rule of a member, if it is of one of the kinds.
  const asRule = (r, ...kinds) => {
    if (!kinds.includes(ruleKind(r))) throw new TypeError('Illegal invocation');
    return r;
  };
  const ruleIndex = (value, limit) => {
    const i = Math.trunc(num(value)) || 0;
    if (i < 0 || i > limit) fail('IndexSizeError', 'The index is not in the range of the rules');
    return i;
  };
  // The rule of a text for `insertRule`.
  const oneRule = (text, sheet, parent) => {
    const entry = $.ruleOne(text, parent === null ? 0 : rulePlace(parent));
    if (typeof entry === 'string') fail(entry, 'The text is not one rule that is valid here');
    if (parent !== null && (entry[0] === 'import' || entry[0] === 'namespace')) fail('HierarchyRequestError', 'The rule cannot be in another rule');
    if (parent !== null && ruleKind(parent) === 'page' && entry[0] !== 'margin') fail('SyntaxError', 'The text is not a margin rule');
    const rule = makeRule(entry, sheet, parent);
    if (rule === null) fail('SyntaxError', 'The text is not one rule');
    return rule;
  };
  const insertInto = (r, rule, index) => {
    const text = str(rule);
    const i = ruleIndex(index, childRules(r).length);
    spliceRules(r, i, 0, oneRule(text, null, r));
    return i;
  };
  const deleteFrom = (r, index) => { spliceRules(r, ruleIndex(index, childRules(r).length - 1), 1); };
  // A style rule (CSS Nesting 1, section 5.1, for the rules in it).
  class CSSStyleRule extends CSSRule {
    get selectorText() { return rulePart(asRule(this, 'style'), 0); }
    set selectorText(v) {
      asRule(this, 'style');
      v = trimAscii(str(v));
      const text = $.ruleSelector(v, outerPlace(this));
      if (text !== null) setRulePart(this, text, 0, text);
    }
    get style() { return ruleStyle(asRule(this, 'style')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'style')), str(v)); }
    get cssRules() { return ruleListOf(childRules(asRule(this, 'style'))); }
    insertRule(rule, index = 0) { return insertInto(asRule(this, 'style'), rule, index); }
    deleteRule(index) { deleteFrom(asRule(this, 'style'), index); }
  }
  // The declarations between two rules in a block (CSS Nesting 1, section 5.2).
  class CSSNestedDeclarations extends CSSRule {
    get style() { return ruleStyle(asRule(this, 'nested')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'nested')), str(v)); }
  }
  // A rule with a block of rules (CSS Conditional 3, section 7.1).
  class CSSGroupingRule extends CSSRule {
    get cssRules() { return ruleListOf(childRules(asRule(this, 'page', ...groupKinds))); }
    insertRule(rule, index = 0) { return insertInto(asRule(this, 'page', ...groupKinds), rule, index); }
    deleteRule(index) { deleteFrom(asRule(this, 'page', ...groupKinds), index); }
  }
  // `@scope` (CSS Cascade 6, section 2.5). `start` and `end` are the selectors of the prelude, or `null`.
  class CSSScopeRule extends CSSGroupingRule {
    get start() { return rulePart(asRule(this, 'scope'), 1); }
    get end() { return rulePart(asRule(this, 'scope'), 2); }
  }
  // A grouping rule with a condition (CSS Conditional 3, section 7.2).
  class CSSConditionRule extends CSSGroupingRule {
    get conditionText() { return rulePart(asRule(this, 'media', 'supports', 'container'), 0); }
  }
  class CSSSupportsRule extends CSSConditionRule {}
  // The media queries of a rule or of a sheet (CSSOM, section 4.4). The owner keeps the text: `read` gives it, and
  // `write` changes it.
  class MediaList {
    #read; #write; #count = 0;
    constructor(key, read, write) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#read = read;
      this.#write = write;
      this.#index();
    }
    get #list() { return $.mediaList(this.#text); }
    // The queries are properties with the names `0`, `1`, and so on.
    #index() {
      const list = this.#list;
      for (let i = 0; i < list.length; i++) Object.defineProperty(this, i, { value: list[i], enumerable: true, configurable: true });
      for (let i = list.length; i < this.#count; i++) delete this[i];
      this.#count = list.length;
    }
    #set(list) {
      this.#write(list.join(', '));
      this.#index();
    }
    static set(list, v) { list.#set($.mediaList(v)); }
    // The owner got another text.
    static fresh(list) { list.#index(); return list; }
    get length() { return this.#list.length; }
    get #text() { return this.#read(); }
    get mediaText() { return this.#text; }
    set mediaText(v) { this.#set(v === null ? [] : $.mediaList(str(v))); }
    item(index) { return this.#list[num(index) >>> 0] ?? null; }
    appendMedium(medium) {
      const add = $.mediaList(str(medium)), list = this.#list;
      if (add.length === 1 && !list.includes(add[0])) this.#set([...list, add[0]]);
    }
    deleteMedium(medium) {
      const [one] = $.mediaList(str(medium)), list = this.#list;
      if (!list.includes(one)) fail('NotFoundError', 'The list does not have the media query');
      this.#set(list.filter((m) => m !== one));
    }
    toString() { return this.#text; }
  }
  const setMedia = MediaList.set, freshMedia = MediaList.fresh;
  delete MediaList.set;
  delete MediaList.fresh;
  class CSSMediaRule extends CSSConditionRule {
    #media = null;
    get #queries() { return this.#media ??= new MediaList(secret, () => rulePart(this, 0), (text) => setRulePart(this, `@media ${text}`, 0, text)); }
    get media() { return this.#queries; }
    set media(v) { setMedia(this.#queries, str(v)); }
  }
  // `@container` (CSS Conditional 5, section 8). The name and the query are empty for a list of conditions.
  class CSSContainerRule extends CSSConditionRule {
    get containerName() { return rulePart(asRule(this, 'container'), 1); }
    get containerQuery() { return rulePart(asRule(this, 'container'), 2); }
  }
  // The rules of cascade layers (CSS Cascade 5, section 6.4.6).
  class CSSLayerBlockRule extends CSSGroupingRule {
    get name() { return rulePart(asRule(this, 'layer'), 0); }
  }
  class CSSLayerStatementRule extends CSSRule {
    #names = null;
    get nameList() {
      if (this.#names === null) {
        const names = [];
        for (let i = 0; rulePart(this, i) !== undefined; i++) names.push(rulePart(this, i));
        this.#names = Object.freeze(names);
      }
      return this.#names;
    }
  }
  // `@starting-style` with a block of rules (CSS Transitions 2, section 3.3.1).
  class CSSStartingStyleRule extends CSSGroupingRule {}
  // `@keyframes` (CSS Animations 1, section 6.4). The keyframes are properties with the names `0`, `1`, and so on.
  class CSSKeyframesRule extends CSSRule {
    #count = 0;
    constructor(...args) {
      super(...args);
      this.#index();
    }
    #index() {
      const list = childRules(this);
      for (let i = 0; i < list.length; i++) Object.defineProperty(this, i, { value: list[i], enumerable: true, configurable: true });
      for (let i = list.length; i < this.#count; i++) delete this[i];
      this.#count = list.length;
    }
    // The last keyframe with the offsets of the text, or -1.
    #find(select) {
      this.#count;
      const key = $.keyText(str(select));
      return key === null ? -1 : childRules(this).findLastIndex((r) => rulePart(r, 0) === key);
    }
    get name() { this.#count; return rulePart(this, 1); }
    set name(v) {
      this.#count;
      v = str(v);
      // An empty text is a string, and each other name is an identifier.
      const text = v === '' ? '""' : cssEscape(v);
      setRulePart(this, `${/^@-webkit-/i.test(ruleText(this)) ? '@-webkit-keyframes' : '@keyframes'} ${text}`, 0, text, v);
    }
    get cssRules() { this.#count; return ruleListOf(childRules(this)); }
    get length() { this.#count; return childRules(this).length; }
    // A text that is not one keyframe changes nothing.
    appendRule(rule) {
      this.#count;
      const entry = $.ruleOne(str(rule), rulePlace(this));
      if (typeof entry === 'string') return;
      spliceRules(this, childRules(this).length, 0, makeRule(entry, null, this));
      this.#index();
    }
    deleteRule(select) {
      const i = this.#find(select);
      if (i < 0) return;
      spliceRules(this, i, 1);
      this.#index();
    }
    findRule(select) { return childRules(this)[this.#find(select)] ?? null; }
  }
  class CSSKeyframeRule extends CSSRule {
    get keyText() { return rulePart(asRule(this, 'keyframe'), 0); }
    set keyText(v) {
      asRule(this, 'keyframe');
      const text = $.keyText(str(v));
      if (text === null) fail('SyntaxError', 'The text is not the selector of a keyframe');
      setRulePart(this, text, 0, text);
    }
    get style() { return ruleStyle(asRule(this, 'keyframe')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'keyframe')), str(v)); }
  }
  // `@font-face` (CSS Fonts 4, section 13.1). Its `style` object has the descriptors.
  class CSSFontFaceRule extends CSSRule {
    get style() { return ruleStyle(asRule(this, 'font-face')); }
  }
  // `@position-try` (CSS Anchor Positioning, section 6.5).
  class CSSPositionTryRule extends CSSRule {
    get name() { return rulePart(asRule(this, 'position-try'), 0); }
    get style() { return ruleStyle(asRule(this, 'position-try')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'position-try')), str(v)); }
  }
  // `@page` (CSSOM, section 6.4.6). The engine does not print: the rule changes nothing.
  class CSSPageRule extends CSSGroupingRule {
    get selectorText() { return rulePart(asRule(this, 'page'), 0); }
    set selectorText(v) {
      asRule(this, 'page');
      const text = $.pageText(str(v));
      if (text !== null) setRulePart(this, `@page ${text}`, 0, text);
    }
    get style() { return ruleStyle(asRule(this, 'page')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'page')), str(v)); }
  }
  // A margin rule of `@page` (CSS Paged Media 3, section 5). It changes nothing.
  class CSSMarginRule extends CSSRule {
    get name() { return rulePart(asRule(this, 'margin'), 0); }
    get style() { return ruleStyle(asRule(this, 'margin')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'margin')), str(v)); }
  }
  // `@namespace` (CSSOM, section 6.4.9). The selectors of the engine have no prefixes: the rule changes nothing.
  class CSSNamespaceRule extends CSSRule {
    get namespaceURI() { return rulePart(asRule(this, 'namespace'), 0); }
    get prefix() { return rulePart(asRule(this, 'namespace'), 1); }
  }
  // `@counter-style` (CSS Counter Styles 3, section 8). The rule keeps its text; Rust reads a descriptor from the
  // text, and it makes the text with a new value. A value that is not valid changes nothing.
  class CSSCounterStyleRule extends CSSRule {
    #counter = true;
    static #get(r, key) { r.#counter; return $.counterRuleGet(ruleText(r), key); }
    static #set(r, key, value) {
      r.#counter;
      const text = $.counterRuleSet(ruleText(r), key, str(value));
      if (text !== null) setWholeText(r, text);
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
  // `@font-feature-values` (CSS Fonts 4, section 13.4). The text of the rule is the state, and each operation reads it.
  // The numbers of a name are in an array that the script gets: a change of the array changes nothing.
  class CSSFontFeatureValuesMap {
    #rule; #block;
    constructor(key, rule, block) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#rule = rule;
      this.#block = block;
    }
    get #map() {
      const map = new Map();
      $.featureValues(ruleText(this.#rule), this.#block).forEach((entry) => map.set(entry[0], entry[1]));
      return map;
    }
    get size() { return this.#map.size; }
    get(name) {
      const map = this.#map;
      return map.get(str(name));
    }
    has(name) {
      const map = this.#map;
      return map.has(str(name));
    }
    set(name, values) {
      const rule = this.#rule;
      if (arguments.length < 2) throw new TypeError('The method needs 2 arguments');
      name = str(name);
      let list = values !== null && (typeof values === 'object' || typeof values === 'function') ? $.sequence(values, num) : null;
      // A list that is longer than each limit of Rust changes nothing.
      list = list === null ? [num(values)] : list.slice(0, 1000);
      if (list.length > 0) setWholeText(rule, $.featureValuesSet(ruleText(rule), this.#block, name, ...list.map((v) => v >>> 0)));
    }
    delete(name) {
      const map = this.#map;
      name = str(name);
      if (!map.has(name)) return false;
      setWholeText(this.#rule, $.featureValuesSet(ruleText(this.#rule), this.#block, name));
      return true;
    }
    clear() { setWholeText(this.#rule, $.featureValuesSet(ruleText(this.#rule), this.#block)); }
    forEach(callback, thisArg = undefined) {
      const map = this.#map;
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      map.forEach((values, name) => { Reflect.apply(callback, thisArg, [values, name, this]); });
    }
    entries() { return this.#map.entries(); }
    keys() { return this.#map.keys(); }
    values() { return this.#map.values(); }
  }
  Object.defineProperty(CSSFontFeatureValuesMap.prototype, Symbol.iterator, { value: CSSFontFeatureValuesMap.prototype.entries, writable: true, configurable: true });
  tag(CSSFontFeatureValuesMap, 'CSSFontFeatureValuesMap');
  class CSSFontFeatureValuesRule extends CSSRule {
    #maps = { __proto__: null };
    static #map(r, block) { return r.#maps[block] ??= new CSSFontFeatureValuesMap(secret, r, block); }
    get fontFamily() { return $.featureFamilies(ruleText(asRule(this, 'font-feature-values'))); }
    set fontFamily(v) { setWholeText(this, $.featureFamilies(ruleText(asRule(this, 'font-feature-values')), str(v))); }
    get annotation() { return CSSFontFeatureValuesRule.#map(this, 'annotation'); }
    get ornaments() { return CSSFontFeatureValuesRule.#map(this, 'ornaments'); }
    get stylistic() { return CSSFontFeatureValuesRule.#map(this, 'stylistic'); }
    get swash() { return CSSFontFeatureValuesRule.#map(this, 'swash'); }
    get characterVariant() { return CSSFontFeatureValuesRule.#map(this, 'character-variant'); }
    get styleset() { return CSSFontFeatureValuesRule.#map(this, 'styleset'); }
  }
  // `@function` (CSS Mixins 1, section 8). The parts are the prelude, the name, the type of the result, and three for each
  // parameter: its name, its type, and its default value or `null`.
  class CSSFunctionRule extends CSSGroupingRule {
    get name() { return rulePart(asRule(this, 'function'), 1); }
    get returnType() { return rulePart(asRule(this, 'function'), 2); }
    getParameters() {
      asRule(this, 'function');
      const list = [];
      for (let i = 3; rulePart(this, i) !== undefined; i += 3) {
        const param = rulePart(this, i + 2) === null ? {} : { defaultValue: rulePart(this, i + 2) };
        param.name = rulePart(this, i);
        param.type = rulePart(this, i + 1);
        list.push(param);
      }
      return list;
    }
  }
  // The declarations between two rules in the block of `@function`.
  class CSSFunctionDeclarations extends CSSRule {
    get style() { return ruleStyle(asRule(this, 'function-declarations')); }
    set style(v) { $.setStyleText(ruleStyle(asRule(this, 'function-declarations')), str(v)); }
  }
  // `@property` (CSS Properties and Values API 1, section 6.1).
  class CSSPropertyRule extends CSSRule {
    get name() { return rulePart(asRule(this, 'property'), 1); }
    get syntax() { return rulePart(asRule(this, 'property'), 2); }
    get inherits() { return rulePart(asRule(this, 'property'), 3); }
    get initialValue() { return rulePart(asRule(this, 'property'), 4); }
  }
  // `@import` (CSSOM, section 6.4.4). `styleSheet` is the sheet of the file, or `null` before its file is there.
  let importedSheet, importMedia;
  class CSSImportRule extends CSSRule {
    #media = null; #imported = null;
    static {
      // The sheet, if a script read it before.
      importedSheet = (r) => r.#imported;
      importMedia = (r) => r.#queries;
    }
    get styleSheet() { return this.#imported ??= openImport(asRule(this, 'import')); }
    get href() { return rulePart(asRule(this, 'import'), 1); }
    get layerName() { return rulePart(asRule(this, 'import'), 2); }
    get supportsText() { return rulePart(asRule(this, 'import'), 3); }
    get #queries() {
      return this.#media ??= new MediaList(secret, () => rulePart(this, 4), (text) => setRulePart(this, `${rulePart(this, 0)}${text === '' ? '' : ' '}${text};`, 4, text));
    }
    get media() { return this.#queries; }
    set media(v) { setMedia(this.#queries, str(v)); }
  }
  const ruleClasses = {
    style: CSSStyleRule, nested: CSSNestedDeclarations, media: CSSMediaRule, supports: CSSSupportsRule, container: CSSContainerRule,
    layer: CSSLayerBlockRule, layers: CSSLayerStatementRule, scope: CSSScopeRule, 'starting-style': CSSStartingStyleRule,
    keyframes: CSSKeyframesRule, keyframe: CSSKeyframeRule, 'font-face': CSSFontFaceRule, page: CSSPageRule, margin: CSSMarginRule,
    namespace: CSSNamespaceRule, import: CSSImportRule, property: CSSPropertyRule, 'counter-style': CSSCounterStyleRule, 'position-try': CSSPositionTryRule, function: CSSFunctionRule,
    'function-declarations': CSSFunctionDeclarations, 'font-feature-values': CSSFontFeatureValuesRule, other: CSSRule,
  };
  // The object of an entry of `$.ruleList`, or `null` if the parser of the sheets drops the rule.
  const makeRule = (entry, sheet, parent) => {
    const [kind, text] = entry;
    if (kind === 'counter-style' || kind === 'font-feature-values') {
      // The rule has the text of its valid descriptors.
      entry[1] = kind === 'counter-style' ? $.counterRule(text) : $.featureRule(text);
      if (entry[1] === null) return null;
    }
    if (kind === 'property') {
      entry[3] = $.propertyRule(text);
      if (entry[3] === null) return null;
      [entry[1]] = entry[3];
    }
    return new ruleClasses[kind](secret, entry, sheet, parent);
  };
  // The `@import` rules are first, then the `@namespace` rules, then the others (CSSOM, "insert a CSS rule"). An `@layer`
  // statement can be before an `@import` rule.
  const checkPlace = (list, i, kind, made) => {
    const kindAt = (k) => (k >= 0 && k < list.length ? ruleKind(list[k]) : '');
    if (kind === 'import' && made) fail('SyntaxError', 'A sheet of a script has no @import rules');
    if (kind === 'namespace' && !['', 'import', 'namespace', 'layers'].includes(kindAt(list.length - 1))) fail('InvalidStateError', 'The sheet has other rules');
    let before = i - 1, after = i;
    while (kindAt(before) === 'layers') before--;
    while (kindAt(after) === 'layers') after++;
    const order = (k) => (k === 'import' ? 0 : k === 'namespace' ? 1 : 2);
    const wrong = kind === 'layers' ? kindAt(after) === 'namespace' : (kindAt(before) !== '' && order(kindAt(before)) > order(kind)) || (kindAt(after) !== '' && order(kindAt(after)) < order(kind));
    if (wrong && (order(kind) < 2 || order(kindAt(after)) < 2)) fail('HierarchyRequestError', 'The rule cannot be at this place');
  };
  const sheets = new WeakMap();
  // The adopted sheets of a document or of a shadow root: the list and its proxy (`adoptedStyleSheets`).
  const adopted = new WeakMap();
  const WeakRef = win.WeakRef;
  let syncAdopted, isConstructed, isSheet, openImport;
  class StyleSheet {
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
  }
  class CSSStyleSheet extends StyleSheet {
    // The rules are `null` until the first read: the list of the sheets of a document must not parse each file.
    // `#owner` is the element of the sheet, or its `@import` rule, or `null` for a sheet that a script made. `#source`
    // is the number of the sheet of a `style` element, or the number of the load of a file.
    // `#href` is the URL of the sheet of a file, and `#readable` is false if the file is of another
    // origin and has no CORS check. `#text` is the text of a sheet that is not the sheet of a `link` element.
    // `#texts` is the list of Rust with the text of each rule (`js/sheets.rs`), or `null` before the first change.
    #owner; #source; #text = null; #rules = null; #texts = null; #href = null; #readable = true; #edited = false;
    // The media queries: the text of a sheet that a script made, or the text that a script gave in the place of the
    // `media` attribute with the value `#mediaOf`. `#mediaList` is the object.
    #media = null; #mediaOf = null; #mediaList = null;
    // The `disabled` flag, and the documents and the shadow roots that have the sheet in `adoptedStyleSheets`. The
    // set has weak references: a sheet that a script keeps does not keep a shadow tree that the document dropped.
    #disabled = false; #adopters = new Set();
    // `new CSSStyleSheet()` makes a sheet without an element.
    constructor(key = undefined, owner, source, link) {
      super(secret);
      this.#owner = key === secret ? owner : null;
      if (this.#owner !== null) {
        this.#source = source;
        if (link === null) this.#text = textOf(owner);
        else {
          this.#href = link[1];
          this.#readable = link[2];
        }
      }
      if (this.#owner === null) {
        this.#media = '';
        this.#rules = [];
        // The members of `CSSStyleSheetInit` of a script, in the order of the standard. `baseURL` is not used.
        const baseURL = member(key, 'baseURL');
        if (baseURL !== undefined) str(baseURL);
        this.#disabled = !!member(key, 'disabled');
        const media = member(key, 'media');
        if (media !== undefined) this.#media = $.mediaList(str(media)).join(', ');
      }
    }
    get #list() {
      if (this.#rules === null) {
        this.#rules = this.#parse(this.#text ?? $.linkSheetText(this.#source) ?? '');
      }
      return this.#rules;
    }
    #parse(text) { return $.ruleList(text, 0).map((entry) => makeRule(entry, this, null)).filter((rule) => rule !== null); }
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
        if (s.#texts === null && !s.#list.includes(rule)) return;
        s.#edited = true;
        s.#changed();
      };
      isSheet = (v) => v !== null && typeof v === 'object' && #owner in v;
      isConstructed = (v) => isSheet(v) && v.#owner === null;
      openImport = (rule) => {
        // The path of the rule from the sheet of the element on. An old sheet has no path.
        const path = [];
        let sheet = ruleSheet(rule);
        for (let r = rule; ; r = sheet.#owner, sheet = ruleSheet(r)) {
          if (sheet === null || !sheet.#current) return null;
          path.unshift(sheet.#list.filter((one) => ruleKind(one) === 'import').indexOf(r));
          if (!sheet.#imported) break;
        }
        const entry = sheet.#owner === null ? null : $.importSheet(sheet.#owner, path.join(' '));
        if (entry === null) return null;
        const made = new CSSStyleSheet(secret, rule, entry[0], entry);
        if (made.#readable) made.#text = $.linkSheetText(entry[0]) ?? '';
        return made;
      };
    }
    get #imported() { return isRule(this.#owner); }
    // False for a sheet that its element or its rule does not have any more.
    get #current() {
      const owner = this.#owner;
      if (owner === null) return true;
      if (this.#imported) return ruleSheet(owner) !== null && importedSheet(owner) === this;
      return sheets.get(owner) === this && sheetOf(owner) === this;
    }
    // Gives the sheets of `root` to the page. `before` is the list before the change.
    get #textList() { return this.#texts ??= $.ruleTexts(this.#list.map(ruleText)); }
    // Removes `remove` rules at the index and inserts `rule`, if there is one.
    #splice(index, remove, ...rule) {
      const old = this.#list.slice(index, index + remove);
      if (!$.ruleSplice(this.#textList, this.#list, index, remove, rule[0], rule.length === 0 ? undefined : ruleText(rule[0]))) {
        this.#list.splice(index, remove, ...rule);
        this.#texts = null;
      }
      old.forEach(dropRule);
      this.#edited = true;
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
      // The list stays the same object: `cssRules` shows the new rules.
      this.#list.splice(0).forEach(dropRule);
      for (const rule of this.#parse(text)) if (ruleKind(rule) !== 'import') this.#list.push(rule);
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
      if (link === null && !$.isStyle(el)) return null;
      let sheet = sheets.get(el);
      // A new text content or a new load makes a new sheet.
      const source = link === null ? $.styleSheetNumber(el) : link[0];
      if (sheet === undefined || sheet.#source !== source) sheets.set(el, sheet = new CSSStyleSheet(secret, el, source, link));
      return sheet;
    }
    get ownerNode() { return this.#owner === null || this.#imported || !this.#current ? null : this.#owner; }
    get ownerRule() { return this.#owner !== null && this.#imported ? this.#owner : null; }
    get parentStyleSheet() { return this.#owner !== null && this.#imported ? ruleSheet(this.#owner) : null; }
    // The text of the media queries. A new value of the attribute takes the place of the text of a script.
    get #mediaText() {
      if (this.#owner === null) return this.#media;
      const attr = $.attr(this.#owner, 'media') ?? '';
      return this.#media !== null && this.#mediaOf === attr ? this.#media : $.mediaList(attr).join(', ');
    }
    #setMediaText(text) {
      this.#media = text;
      if (this.#owner !== null) this.#mediaOf = $.attr(this.#owner, 'media') ?? '';
      this.#changed();
    }
    // The sheet of an `@import` rule has the list of the rule.
    get #queries() {
      if (this.#owner !== null && this.#imported) return importMedia(this.#owner);
      return freshMedia(this.#mediaList ??= new MediaList(secret, () => this.#mediaText, (text) => this.#setMediaText(text)));
    }
    get media() { return this.#queries; }
    set media(v) { setMedia(this.#queries, str(v)); }
    get href() { return this.#href; }
    get type() { this.#owner; return 'text/css'; }
    get title() { return this.#owner === null || this.#imported ? null : $.attr(this.#owner, 'title'); }
    get disabled() { return this.#disabled; }
    set disabled(v) {
      v = !!v;
      if (v === this.#disabled) return;
      this.#disabled = v;
      this.#changed();
    }
    get cssRules() { return ruleListOf(this.#open); }
    get rules() { return ruleListOf(this.#open); }
    // The rules that the page must use, or `null` for the rules of the source.
    get #given() { return this.#disabled ? $.ruleTexts([]) : this.#edited ? this.#textList : null; }
    // Puts the path and the rules of each imported sheet that a script changed into `out`.
    #givenImports(path, out) {
      const rules = this.#rules ?? [];
      // The `@import` rules are first, with `@layer` statements between them.
      for (let k = 0, i = 0; k < rules.length; k++) {
        const kind = ruleKind(rules[k]);
        if (kind !== 'import' && kind !== 'layers') break;
        if (kind === 'layers') continue;
        const sheet = importedSheet(rules[k]), at = path + ' ' + i++;
        if (sheet === null) continue;
        const given = sheet.#given;
        if (given !== null) out.push(at, given);
        sheet.#givenImports(at, out);
      }
      return out;
    }
    #changed() {
      // An old sheet of an element changes nothing.
      if (this.#owner !== null) {
        if (!this.#current) return;
        if (this.#imported) ruleSheet(this.#owner).#changed();
        else {
          const media = this.#media !== null && this.#mediaOf === ($.attr(this.#owner, 'media') ?? '') ? this.#media : null;
          $.setSheetRules(this.#owner, this.#source, this.#given, media, this.#givenImports('', []));
        }
        return;
      }
      for (const ref of [...this.#adopters]) {
        const root = ref.deref();
        if (root === undefined) this.#adopters.delete(ref);
        else CSSStyleSheet.#sync(root, []);
      }
    }
    insertRule(rule, index = 0) { return this.#insert(rule, index); }
    #insert(rule, index) {
      const text = str(rule);
      const list = this.#open;
      const i = ruleIndex(index, list.length);
      const one = oneRule(text, this, null);
      checkPlace(list, i, ruleKind(one), this.#owner === null);
      this.#splice(i, 0, one);
      return i;
    }
    deleteRule(index) { this.#delete(index); }
    #delete(index) {
      const list = this.#open;
      this.#splice(ruleIndex(index, list.length - 1), 1);
    }
    addRule(selector = undefined, style, index) {
      const text = `${str(selector)} { ${str(style)} }`;
      this.#insert(text, index === undefined ? this.#open.length : index);
      return -1;
    }
    removeRule(index = undefined) { this.#delete(index === undefined ? 0 : index); }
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
  $.move(StyleSheet.prototype, CSSStyleSheet.prototype, ['type', 'href', 'ownerNode', 'parentStyleSheet', 'title', 'media', 'disabled']);
  for (const C of [StyleSheet, CSSStyleSheet, MediaList, CSSRule, CSSFunctionRule, CSSFunctionDeclarations, CSSFontFeatureValuesRule, CSSStyleRule, CSSNestedDeclarations, CSSImportRule, CSSNamespaceRule, CSSGroupingRule, CSSScopeRule, CSSConditionRule, CSSMediaRule, CSSSupportsRule, CSSContainerRule, CSSKeyframesRule, CSSKeyframeRule, CSSFontFaceRule, CSSPageRule, CSSMarginRule, CSSLayerBlockRule, CSSLayerStatementRule, CSSStartingStyleRule, CSSCounterStyleRule, CSSPropertyRule, CSSPositionTryRule]) { tag(C, C.name); expose(C.name, C); }
  for (const name of ['HTMLStyleElement', 'SVGStyleElement', 'HTMLLinkElement']) mix(win[name].prototype, { get sheet() { return connected(this) ? sheetOf(this) : null; } });
  const { get: isOff, set: setOff } = Object.getOwnPropertyDescriptor(StyleSheet.prototype, 'disabled');
  for (const name of ['HTMLStyleElement', 'SVGStyleElement']) {
    mix(win[name].prototype, {
      get disabled() { const sheet = connected(this) ? sheetOf(this) : null; return sheet !== null && isOff.call(sheet); },
      set disabled(v) { const sheet = connected(this) ? sheetOf(this) : null; if (sheet !== null) setOff.call(sheet, v); },
    });
  }
  // Lists with an index property for each item.
  const values = Array.prototype[Symbol.iterator];
  $.copy(win.HTMLFormControlsCollection.prototype, win.HTMLCollection.prototype, ['namedItem']);
  for (const C of [MediaList, CSSKeyframesRule, ...['HTMLAllCollection', 'HTMLOptionsCollection', 'HTMLFormControlsCollection', 'RadioNodeList'].map((name) => win[name])]) Object.defineProperty(C.prototype, Symbol.iterator, { value: values, writable: true, configurable: true });
  // The sheets of the `style` elements and of the `link` elements, in the order of the tree.
  const sheetList = S.listClass('StyleSheetList'), sheetLists = new WeakMap();
  for (const name of ['Document', 'ShadowRoot']) {
    const proto = win[name].prototype;
    const all = proto.querySelectorAll;
    const read = (root) => [...all.call(root, 'style, link')].map(sheetOf).filter((s) => s !== null);
    mix(proto, {
      get styleSheets() {
        let list = sheetLists.get(this);
        if (list === undefined) {
          all.call(this, 'style');
          const root = new WeakRef(this);
          sheetLists.set(this, list = sheetList.make(() => { const r = root.deref(); return r === undefined ? [] : read(r); }));
        }
        sheetList.now(list);
        return list;
      },
    });
  }


  // `performance.timing`: the times of the load of the document, in milliseconds of the wall clock. The times
  // before the document (the request and the response) are the start time: the page does not record them.
  // The page gives the time origin only after the bindings are there.
  const start = () => Math.round(S.performance.timeOrigin);
  // `times` has numbers of `performance.now()`, for the navigation entry too (`common.js`). null: not yet.
  const times = { domInteractive: null, domContentLoadedEventStart: null, domContentLoadedEventEnd: null, domComplete: null, loadEventStart: null, loadEventEnd: null };
  const record = (name) => { if (times[name] === null) times[name] = $.now(); };
  doc.addEventListener('readystatechange', () => {
    if (doc.readyState === 'interactive') record('domInteractive');
    if (doc.readyState === 'complete') record('domComplete');
  }, true);
  doc.addEventListener('DOMContentLoaded', () => { record('domContentLoadedEventStart'); setTimer(false, () => record('domContentLoadedEventEnd'), 0, []); }, true);
  win.addEventListener('load', () => { record('loadEventStart'); setTimer(false, () => { record('loadEventEnd'); S.navigationEnds(); }, 0, []); }, true);
  S.navigationEntry(times);
  class PerformanceTiming {
    #own = true;
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    static { allTimes = (v) => { v.#own; return Object.fromEntries(timeNames.map((name) => [name, timeOf(name)])); }; }
    toJSON() { return allTimes(this); }
  }
  var allTimes;
  const zero = ['redirectStart', 'redirectEnd', 'secureConnectionStart', 'unloadEventStart', 'unloadEventEnd'];
  const timeNames = ['connectStart', 'navigationStart', 'secureConnectionStart', 'fetchStart', 'domContentLoadedEventStart', 'responseStart', 'domInteractive', 'domainLookupEnd', 'responseEnd', 'redirectStart',
    'requestStart', 'unloadEventEnd', 'unloadEventStart', 'domLoading', 'domComplete', 'domainLookupStart', 'loadEventStart', 'domContentLoadedEventEnd', 'loadEventEnd', 'redirectEnd', 'connectEnd'];
  const timeOf = (name) => (zero.includes(name) ? 0 : !(name in times) ? start() : times[name] === null ? 0 : Math.round(start() + times[name]));
  $.fields(PerformanceTiming.prototype, timeNames, allTimes);
  tag(PerformanceTiming, 'PerformanceTiming');
  expose('PerformanceTiming', PerformanceTiming);
  const timing = new PerformanceTiming(secret);
  S.timeOf = (name) => (timeNames.includes(name) ? timeOf(name) : null);
  class PerformanceNavigation {
    #own = true;
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    get type() { this.#own; return { __proto__: null, navigate: 0, reload: 1, back_forward: 2 }[S.navigationKind()] ?? 255; }
    get redirectCount() { this.#own; return 0; }
    toJSON() { this.#own; return { type: this.type, redirectCount: 0 }; }
  }
  for (const [name, value] of [['TYPE_NAVIGATE', 0], ['TYPE_RELOAD', 1], ['TYPE_BACK_FORWARD', 2], ['TYPE_RESERVED', 255]]) S.constant(PerformanceNavigation, name, value);
  tag(PerformanceNavigation, 'PerformanceNavigation');
  expose('PerformanceNavigation', PerformanceNavigation);
  const navigation = new PerformanceNavigation(secret);
  const measured = (v) => { if (v !== S.performance) throw new TypeError('Illegal invocation'); };
  mix(win.Performance.prototype, {
    get timing() { measured(this); return timing; },
    get navigation() { measured(this); return navigation; },
  });
  S.performanceParts = () => ({ timing: timing.toJSON(), navigation: navigation.toJSON() });
})
