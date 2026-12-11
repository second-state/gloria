// Globals that pages use often and that are not part of another group: the report of a promise that no code
// handles, `TreeWalker`, `NodeIterator`, `ResizeObserver`, `IntersectionObserver`, `requestIdleCallback`,
// `postMessage`, `CSS`, `crypto`, and `performance.timing`.
//
// A name here does its work, or it is not defined. `tests/dom_globals.rs` has the list of both groups.
//
// The value of the file is a function. `$` has the internal functions of Rust (`globals.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, report, describe, setTimer, clearTimer, dispatch, isNode } = S;
  const Event = win.Event, doc = win.document;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- A promise that is rejected and that no code handles ----

  class PromiseRejectionEvent extends Event {
    #f;
    constructor(type, init) {
      if (init === null || typeof init !== 'object' || !('promise' in init)) throw new TypeError('The event needs its promise');
      super(type, init);
      this.#f = [init.promise, init.reason];
    }
    get promise() { return this.#f[0]; }
    get reason() { return this.#f[1]; }
  }
  tag(PromiseRejectionEvent, 'PromiseRejectionEvent');
  expose('PromiseRejectionEvent', PromiseRejectionEvent);
  // Rust calls this function at the end of a task for each promise that is rejected and has no handler.
  hooks.unhandledRejection = (promise, reason) => {
    let handled = false;
    try {
      handled = !dispatch.call(win, new PromiseRejectionEvent('unhandledrejection', { promise, reason, cancelable: true }));
    } catch (e) {
      report(e);
    }
    if (!handled) {
      const [url, lineno, colno, stack] = $.errorSite(reason) || [$.documentURL(), 0, 0, undefined];
      $.scriptError('Uncaught (in promise) ' + describe(reason), url, lineno, colno, stack);
    }
  };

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
    if (!((1 << (node.nodeType - 1)) & state.whatToShow)) return 3;
    const filter = state.filter;
    if (filter === null) return 1;
    state.active = true;
    try {
      return Number(typeof filter === 'function' ? filter(node) : filter.acceptNode(node));
    } finally {
      state.active = false;
    }
  };
  const traversalArgs = (root, whatToShow, filter) => {
    if (!isNode(root)) throw new TypeError('The root is not a node');
    if (filter !== null && filter !== undefined && typeof filter !== 'function' && typeof filter !== 'object') throw new TypeError('The filter is not a function or an object');
    return { root, whatToShow: whatToShow === undefined ? 0xFFFFFFFF : Number(whatToShow) >>> 0, filter: filter === undefined ? null : filter, active: false };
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
        node = node.parentNode;
        if (node !== null && accept(this.#s, node) === 1) { this.#current = node; return node; }
      }
      return null;
    }
    #children(first) {
      const s = this.#s;
      let node = first ? this.#current.firstChild : this.#current.lastChild;
      while (node !== null) {
        const result = accept(s, node);
        if (result === 1) { this.#current = node; return node; }
        if (result === 3) {
          const child = first ? node.firstChild : node.lastChild;
          if (child !== null) { node = child; continue; }
        }
        while (node !== null) {
          const sibling = first ? node.nextSibling : node.previousSibling;
          if (sibling !== null) { node = sibling; break; }
          const parent = node.parentNode;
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
        let sibling = next ? node.nextSibling : node.previousSibling;
        while (sibling !== null) {
          node = sibling;
          const result = accept(s, node);
          if (result === 1) { this.#current = node; return node; }
          sibling = next ? node.firstChild : node.lastChild;
          if (result === 2 || sibling === null) sibling = next ? node.nextSibling : node.previousSibling;
        }
        node = node.parentNode;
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
        let sibling = node.previousSibling;
        while (sibling !== null) {
          node = sibling;
          let result = accept(s, node);
          while (result !== 2 && node.lastChild !== null) {
            node = node.lastChild;
            result = accept(s, node);
          }
          if (result === 1) { this.#current = node; return node; }
          sibling = node.previousSibling;
        }
        if (node === s.root || node.parentNode === null) return null;
        node = node.parentNode;
        if (accept(s, node) === 1) { this.#current = node; return node; }
      }
      return null;
    }
    nextNode() {
      const s = this.#s;
      let node = this.#current;
      let result = 1;
      for (;;) {
        while (result !== 2 && node.firstChild !== null) {
          node = node.firstChild;
          result = accept(s, node);
          if (result === 1) { this.#current = node; return node; }
        }
        let sibling = null;
        let up = node;
        while (up !== null) {
          if (up === s.root) return null;
          sibling = up.nextSibling;
          if (sibling !== null) { node = sibling; break; }
          up = up.parentNode;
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
          let next = node.firstChild;
          for (let up = node; next === null && up !== null && up !== root; up = up.parentNode) next = up.nextSibling;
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
          let previous = node.previousSibling;
          if (previous === null) previous = node.parentNode;
          else while (previous.lastChild !== null) previous = previous.lastChild;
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
    // The editing commands are not implemented. The standard says that such a command gives false.
    execCommand: { value() { return false; }, writable: true, enumerable: true, configurable: true },
    queryCommandSupported: { value() { return false; }, writable: true, enumerable: true, configurable: true },
    queryCommandEnabled: { value() { return false; }, writable: true, enumerable: true, configurable: true },
  });

  // ---- ResizeObserver and IntersectionObserver ----

  // The page calls `hooks.observe` after each layout while an observer has a target.
  const resizeObservers = new Set(), intersectionObservers = new Set();
  const sync = () => $.observing(resizeObservers.size + intersectionObservers.size > 0);
  const elementArg = (target) => {
    if (!isNode(target) || target.nodeType !== 1) throw new TypeError('The target is not an element');
    return target;
  };
  const rect = (x, y, width, height) => new win.DOMRectReadOnly(x, y, width, height);
  const px = (text) => parseFloat(text) || 0;
  let resizeChanges, intersectionChanges;
  class ResizeObserver {
    #callback;
    // The size of each target that the callback got last: the widths and the heights of the two boxes.
    #targets = new Map();
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      this.#callback = callback;
    }
    observe(target) {
      this.#targets.set(elementArg(target), '0,0,0,0');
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
          let border = [0, 0], content = [0, 0], origin = [0, 0];
          if (target.isConnected && target.getClientRects().length > 0) {
            const box = target.getBoundingClientRect();
            const style = win.getComputedStyle(target);
            const left = px(style.paddingLeft), top = px(style.paddingTop);
            const edgeX = left + px(style.paddingRight) + px(style.borderLeftWidth) + px(style.borderRightWidth);
            const edgeY = top + px(style.paddingBottom) + px(style.borderTopWidth) + px(style.borderBottomWidth);
            border = [box.width, box.height];
            content = [Math.max(0, box.width - edgeX), Math.max(0, box.height - edgeY)];
            origin = [left, top];
          }
          const now = `${content[0]},${content[1]},${border[0]},${border[1]}`;
          if (now === last) continue;
          o.#targets.set(target, now);
          const size = (s) => Object.freeze([Object.freeze({ inlineSize: s[0], blockSize: s[1] })]);
          const ratio = win.devicePixelRatio;
          entries.push(Object.freeze({ target, contentRect: rect(origin[0], origin[1], content[0], content[1]), borderBoxSize: size(border), contentBoxSize: size(content),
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
    const parts = String(text).trim().split(/\s+/).filter((p) => p !== '');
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
    constructor(callback, options = {}) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      if (options === null || options === undefined) options = {};
      const root = options.root === undefined ? null : options.root;
      if (root !== null && !(isNode(root) && (root.nodeType === 1 || root.nodeType === 9))) throw new TypeError('The root is not an element or a document');
      const list = options.threshold === undefined ? [0] : Array.isArray(options.threshold) ? options.threshold.map(Number) : [Number(options.threshold)];
      if (list.some((t) => !(t >= 0 && t <= 1))) throw new RangeError('A threshold must be from 0 to 1');
      this.#callback = callback;
      this.#root = root;
      this.#margin = parseMargin(options.rootMargin === undefined ? '0px' : options.rootMargin);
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
        const root = o.#root !== null && o.#root.nodeType === 1 ? o.#root : null;
        let bounds;
        if (root) {
          const r = root.getBoundingClientRect();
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
          const inRoot = root ? root.contains(target) && root !== target : true;
          if (target.isConnected && inRoot && target.getClientRects().length > 0) {
            box = target.getBoundingClientRect();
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
          entries.push(Object.freeze({ time: win.performance.now(), target, rootBounds: rect(bounds[0], bounds[1], bounds[2] - bounds[0], bounds[3] - bounds[1]),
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
        callback.call(o, entries, o);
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
    const start = win.performance.now();
    return setTimer(false, () => callback.call(win, { didTimeout: false, timeRemaining: () => Math.max(0, 50 - (win.performance.now() - start)) }), 0, []);
  });
  expose('cancelIdleCallback', (id) => clearTimer(id));

  class MessageEvent extends Event {
    #f;
    constructor(type, init = {}) {
      super(type, init);
      const i = init === null || init === undefined ? {} : init;
      this.#f = { data: i.data === undefined ? null : i.data, origin: i.origin === undefined ? '' : String(i.origin), lastEventId: i.lastEventId === undefined ? '' : String(i.lastEventId),
        source: i.source === undefined ? null : i.source, ports: Object.freeze(i.ports === undefined ? [] : [...i.ports]) };
    }
    get data() { return this.#f.data; }
    get origin() { return this.#f.origin; }
    get lastEventId() { return this.#f.lastEventId; }
    get source() { return this.#f.source; }
    get ports() { return this.#f.ports; }
  }
  tag(MessageEvent, 'MessageEvent');
  expose('MessageEvent', MessageEvent);
  // The options of `postMessage`: a transfer list, or an object with `transfer` (and `targetOrigin` for a window).
  const transferOf = (options) => {
    if (options === undefined || options === null) return [];
    if (typeof options !== 'object') throw new TypeError('The options are not an object');
    if (typeof options[Symbol.iterator] === 'function') return [...options];
    return options.transfer === undefined ? [] : [...options.transfer];
  };
  S.transferOf = transferOf;
  S.MessageEvent = MessageEvent;
  // A script of another frame with the origin of this document can call this function: the message goes to this
  // window, and its source is the window of the script. A script of another origin does not have this function:
  // it has the function of a cross-origin window (`cross.js`).
  expose('postMessage', (message, options, transfer) => {
    const dictionary = options !== null && typeof options === 'object';
    const target = dictionary ? options.targetOrigin : options;
    const source = $.frameCaller();
    const origin = $.ownOrigin();
    let send = true;
    if (target !== undefined && target !== '*' && target !== '/') {
      const u = $.urlParse(String(target));
      if (u === null) fail('SyntaxError', `'${target}' is not an origin`);
      send = u[10] === origin;
    }
    const data = S.serialize(message, false, dictionary ? transferOf(options) : transferOf(transfer));
    if (!send) return;
    setTimer(false, () => dispatch.call(win, new MessageEvent('message', { data: S.deserialize(data), origin, source, ports: data.ports })), 0, []);
  });

  // ---- MessageChannel ----

  // The two ports of a channel are in one thread. Each port has a state: the state of the other port, the
  // messages that wait, and the port object that owns the state now. A transfer gives the state to a new port
  // object, and the old object has no state after that.
  const deliver = (state) => {
    // One task for one message. A task finds no message when the port was closed or moved in the meantime.
    setTimer(false, () => {
      if (!state.started || state.owner === null || state.queue.length === 0) return;
      const data = state.queue.shift();
      let value;
      try {
        value = S.deserialize(data);
      } catch {
        dispatch.call(state.owner, new MessageEvent('messageerror', {}));
        return;
      }
      dispatch.call(state.owner, new MessageEvent('message', { data: value, ports: data.ports }));
    }, 0, []);
  };
  class MessagePort extends win.EventTarget {
    #s;
    constructor(key, state) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
      this.#s = state;
      state.owner = this;
    }
    postMessage(message, options) {
      const transfer = transferOf(options);
      if (transfer.includes(this)) fail('DataCloneError', 'A port cannot be in its own transfer list');
      const s = this.#s;
      // The other port is in the transfer list: the message has no receiver after the transfer.
      const lost = s !== null && s.other !== null && transfer.includes(s.other.owner);
      const data = S.serialize(message, false, transfer);
      if (s === null || s.other === null || lost) return;
      s.other.queue.push(data);
      if (s.other.started) deliver(s.other);
    }
    start() {
      const s = this.#s;
      if (s === null || s.started) return;
      s.started = true;
      for (let i = 0; i < s.queue.length; i++) deliver(s);
    }
    close() {
      const s = this.#s;
      if (s === null) return;
      if (s.other !== null) s.other.other = null;
      s.other = null;
      s.queue.length = 0;
      s.owner = null;
      this.#s = null;
    }
    get onmessage() { return $.handler(this, 'message'); }
    // The first handler starts the port, as the HTML Standard says.
    set onmessage(f) { $.setHandler(this, 'message', f); this.start(); }
    static {
      S.ports.is = (v) => typeof v === 'object' && v !== null && #s in v;
      S.ports.move = (port) => {
        const s = port.#s;
        if (s === null) fail('DataCloneError', 'The port was moved or closed');
        port.#s = null;
        s.started = false;
        return new MessagePort(secret, s);
      };
    }
  }
  S.handlerAccessor(MessagePort.prototype, 'messageerror');
  tag(MessagePort, 'MessagePort');
  expose('MessagePort', MessagePort);
  class MessageChannel {
    #ports;
    constructor() {
      const a = { other: null, queue: [], started: false, owner: null };
      const b = { other: a, queue: [], started: false, owner: null };
      a.other = b;
      this.#ports = [new MessagePort(secret, a), new MessagePort(secret, b)];
    }
    get port1() { return this.#ports[0]; }
    get port2() { return this.#ports[1]; }
  }
  tag(MessageChannel, 'MessageChannel');
  expose('MessageChannel', MessageChannel);

  // ---- CSS, crypto, and small values ----

  const cssEscape = (value) => {
    const text = String(value);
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
        if (arguments.length >= 2) return $.cssSupports(String(a), String(b));
        return $.cssSupports(String(a));
      },
      writable: true, enumerable: true, configurable: true,
    },
    escape: { value: cssEscape, writable: true, enumerable: true, configurable: true },
    [Symbol.toStringTag]: { value: 'CSS', configurable: true },
  });
  expose('CSS', CSS);

  const integerArrays = ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array'];
  const hex = (bytes, from, to) => Array.from(bytes.subarray(from, to), (b) => b.toString(16).padStart(2, '0')).join('');
  // `crypto.subtle` has `digest` only: login pages hash a password with it. The other functions of the Web
  // Cryptography API (keys, signatures, encryption) are not defined, so a feature test for them gives the true answer.
  const digestName = (algorithm) => {
    const name = typeof algorithm === 'string' ? algorithm : algorithm !== null && typeof algorithm === 'object' ? algorithm.name : undefined;
    if (typeof name !== 'string') throw new TypeError('The algorithm needs a name');
    return name;
  };
  const subtle = Object.create(Object.prototype, {
    digest: {
      value(algorithm, data) {
        // The function does not throw: an error rejects the promise.
        return new Promise((resolve, reject) => {
          const name = digestName(algorithm);
          let bytes;
          if (data instanceof ArrayBuffer) bytes = data.slice(0);
          else if (ArrayBuffer.isView(data)) bytes = data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
          else throw new TypeError('The data is not an ArrayBuffer and not a view of one');
          const out = $.digest(name, bytes);
          if (out === null) reject(new DOMException(`The algorithm ${name} is not supported`, 'NotSupportedError'));
          else resolve(out);
        });
      },
      writable: true, enumerable: true, configurable: true,
    },
    [Symbol.toStringTag]: { value: 'SubtleCrypto', configurable: true },
  });
  const crypto = Object.create(Object.prototype, {
    subtle: { get() { return subtle; }, enumerable: true, configurable: true },
    getRandomValues: {
      value(array) {
        if (!ArrayBuffer.isView(array) || !integerArrays.some((name) => array instanceof win[name])) fail('TypeMismatchError', 'The argument is not an integer typed array');
        if (array.byteLength > 65536) fail('QuotaExceededError', 'The array is larger than 65536 bytes');
        new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(new Uint8Array($.randomBytes(array.byteLength)));
        return array;
      },
      writable: true, enumerable: true, configurable: true,
    },
    randomUUID: {
      value() {
        const b = new Uint8Array($.randomBytes(16));
        b[6] = (b[6] & 0x0F) | 0x40;
        b[8] = (b[8] & 0x3F) | 0x80;
        return `${hex(b, 0, 4)}-${hex(b, 4, 6)}-${hex(b, 6, 8)}-${hex(b, 8, 10)}-${hex(b, 10, 16)}`;
      },
      writable: true, enumerable: true, configurable: true,
    },
    [Symbol.toStringTag]: { value: 'Crypto', configurable: true },
  });
  expose('crypto', crypto);

  Object.defineProperty(win.navigator, 'javaEnabled', { value: () => false, writable: true, enumerable: true, configurable: true });
  let status = '';
  Object.defineProperty(win, 'status', { get: () => status, set: (v) => { status = String(v); }, enumerable: true, configurable: true });
  // There is no Selection: `getSelection` is not defined, so that a page can find that.
  delete win.getSelection;

  // ---- The style sheet of a `style` element ----
  //
  // A script can read and change the rules of a `style` element (`insertRule`, `deleteRule`, `cssRules`): the
  // libraries that write CSS from scripts use this. The sheet of a `link` element has no object. A rule has its
  // text; it has no `style` object. A sheet that a script made with `new CSSStyleSheet()` gives its rules to the
  // documents and the shadow roots that have it in `adoptedStyleSheets`.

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
        const rule = text.slice(from, i + 1).replace(/^(\s|\/\*[^]*?\*\/)+/, '').trim();
        if (rule !== '' && rule !== ';') rules.push(rule);
        from = i + 1;
      }
    }
    return rules;
  };
  const ruleTypes = { import: 3, media: 4, 'font-face': 5, page: 6, keyframes: 7, '-webkit-keyframes': 7, namespace: 10, supports: 12 };
  class CSSRule {
    #text; #sheet;
    constructor(key, text, sheet) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#text = text;
      this.#sheet = sheet;
    }
    get cssText() { return this.#text; }
    get parentStyleSheet() { return this.#sheet; }
    get parentRule() { this.#text; return null; }
    get type() { const at = /^@([-\w]+)/.exec(this.#text); return at === null ? 1 : ruleTypes[at[1].toLowerCase()] ?? 0; }
    get selectorText() { return this.#text.startsWith('@') ? undefined : this.#text.slice(0, this.#text.indexOf('{')).trim(); }
  }
  const sheets = new WeakMap();
  // The adopted sheets of a document or of a shadow root: the list and its proxy (`adoptedStyleSheets`).
  const adopted = new WeakMap();
  const WeakRef = win.WeakRef;
  let syncAdopted, isConstructed;
  class CSSStyleSheet {
    #owner; #source; #rules;
    // The media query and the `disabled` flag of a sheet that a script made, and the documents and the shadow
    // roots that have the sheet in `adoptedStyleSheets`. The set has weak references: a sheet that a script
    // keeps does not keep a shadow tree that the document dropped.
    #media = ''; #disabled = false; #adopters = new Set();
    // `new CSSStyleSheet()` makes a sheet without an element.
    constructor(key, owner) {
      this.#owner = key === secret ? owner : null;
      this.#source = this.#owner === null ? '' : owner.textContent;
      this.#rules = splitRules(this.#source).map((text) => new CSSRule(secret, text, this));
      if (this.#owner === null && key !== undefined && key !== null) {
        if (key.media !== undefined) this.#media = String(key.media);
        this.#disabled = Boolean(key.disabled);
      }
    }
    static {
      syncAdopted = (root, before) => CSSStyleSheet.#sync(root, before);
      // True for a sheet that a script made.
      isConstructed = (v) => v !== null && typeof v === 'object' && #owner in v && v.#owner === null;
    }
    // Gives the sheets of `root` to the page. `before` is the list before the change.
    static #sync(root, before) {
      const { list, ref } = adopted.get(root);
      for (const s of before) if (!list.includes(s)) s.#adopters.delete(ref);
      const out = [];
      for (const s of list) {
        s.#adopters.add(ref);
        if (!s.#disabled) out.push(s.#media, s.#rules.map((r) => r.cssText).join('\n'));
      }
      $.setAdopted(root, out);
    }
    // The text of a sheet that a script made replaces its rules. `@import` rules are ignored.
    replaceSync(text) {
      if (this.#owner !== null) fail('NotAllowedError', 'The sheet belongs to an element');
      this.#rules = splitRules(String(text)).filter((rule) => !/^@import\b/i.test(rule)).map((rule) => new CSSRule(secret, rule, this));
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
    static of(el) {
      let sheet = sheets.get(el);
      // A new text content makes a new sheet.
      if (sheet === undefined || sheet.#source !== el.textContent) sheets.set(el, sheet = new CSSStyleSheet(secret, el));
      return sheet;
    }
    get ownerNode() { return this.#owner; }
    get parentStyleSheet() { this.#owner; return null; }
    get href() { this.#owner; return null; }
    get type() { this.#owner; return 'text/css'; }
    get title() { return this.#owner === null ? null : this.#owner.getAttribute('title'); }
    get disabled() { return this.#disabled; }
    // The list is the list of the sheet: a script must not change it.
    get cssRules() { return this.#rules; }
    get rules() { return this.#rules; }
    #changed() {
      if (this.#owner !== null) $.setSheetRules(this.#owner, this.#source, this.#rules.map((r) => r.cssText).join('\n'));
      for (const ref of [...this.#adopters]) {
        const root = ref.deref();
        if (root === undefined) this.#adopters.delete(ref);
        else CSSStyleSheet.#sync(root, []);
      }
    }
    insertRule(rule, index = 0) {
      const i = Math.trunc(Number(index)) || 0;
      if (i < 0 || i > this.#rules.length) fail('IndexSizeError', 'The index is not in the range of the rules');
      const parts = splitRules(String(rule));
      if (parts.length !== 1 || !/[;}]$/.test(parts[0]) || /^[{};]/.test(parts[0])) fail('SyntaxError', 'The text is not one rule');
      this.#rules.splice(i, 0, new CSSRule(secret, parts[0], this));
      this.#changed();
      return i;
    }
    deleteRule(index) {
      const i = Math.trunc(Number(index)) || 0;
      if (i < 0 || i >= this.#rules.length) fail('IndexSizeError', 'The index is not in the range of the rules');
      this.#rules.splice(i, 1);
      this.#changed();
    }
    addRule(selector, style, index) { this.insertRule(`${selector} { ${style} }`, index === undefined ? this.#rules.length : index); return -1; }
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
        const next = [...value];
        if (!next.every(isConstructed)) fail('NotAllowedError', 'An adopted style sheet must come from new CSSStyleSheet()');
        const before = list.splice(0, list.length, ...next);
        syncAdopted(this, before);
      },
      enumerable: true, configurable: true,
    });
  }
  for (const C of [CSSStyleSheet, CSSRule]) { tag(C, C.name); expose(C.name, C); }
  Object.defineProperty(win.HTMLStyleElement.prototype, 'sheet', { get() { return this.isConnected ? sheetOf(this) : null; }, enumerable: true, configurable: true });
  // The sheets of the `style` elements. The sheets of the `link` elements are not in the list.
  for (const name of ['Document', 'ShadowRoot']) {
    Object.defineProperty(win[name].prototype, 'styleSheets', {
      get() { return [...this.querySelectorAll('style')].filter((el) => el.namespaceURI === 'http://www.w3.org/1999/xhtml').map(sheetOf); },
      enumerable: true, configurable: true,
    });
  }

  // ---- User Timing and PerformanceObserver ----
  //
  // The page records only the marks and the measures of scripts. A `PerformanceObserver` of another entry type
  // (`resource`, `paint`, `longtask`, and the others) gets no entries.

  class PerformanceEntry {
    #v;
    constructor(key, v) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#v = v;
    }
    get name() { return this.#v.name; }
    get entryType() { return this.#v.entryType; }
    get startTime() { return this.#v.startTime; }
    get duration() { return this.#v.duration; }
    get detail() { return this.#v.detail; }
    toJSON() { return { name: this.name, entryType: this.entryType, startTime: this.startTime, duration: this.duration, detail: this.detail }; }
  }
  class PerformanceMark extends PerformanceEntry {
    constructor(name, options) {
      if (arguments.length === 0) throw new TypeError('A mark needs a name');
      const startTime = options?.startTime === undefined ? win.performance.now() : Number(options.startTime);
      if (!(startTime >= 0)) throw new TypeError('The start time of a mark is not a time');
      super(secret, { name: String(name), entryType: 'mark', startTime, duration: 0, detail: options?.detail === undefined ? null : win.structuredClone(options.detail) });
    }
  }
  class PerformanceMeasure extends PerformanceEntry {}
  for (const C of [PerformanceEntry, PerformanceMark, PerformanceMeasure]) { tag(C, C.name); expose(C.name, C); }

  const timeline = [];
  const performanceObservers = new Set();
  const supported = Object.freeze(['mark', 'measure']);
  class PerformanceObserverEntryList {
    #list;
    constructor(key, list) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#list = list;
    }
    getEntries() { return [...this.#list]; }
    getEntriesByType(type) { return this.#list.filter((e) => e.entryType === String(type)); }
    getEntriesByName(name, type) { return this.#list.filter((e) => e.name === String(name) && (type === undefined || e.entryType === String(type))); }
  }
  class PerformanceObserver {
    #callback; #types = new Set(); #records = []; #due = false;
    static get supportedEntryTypes() { return supported; }
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      this.#callback = callback;
    }
    observe(options) {
      if (options === null || typeof options !== 'object') throw new TypeError('The options are not an object');
      const { entryTypes, type } = options;
      if ((entryTypes === undefined) === (type === undefined)) throw new TypeError('The options need `entryTypes` or `type`, and not the two');
      for (const t of entryTypes === undefined ? [type] : [...entryTypes]) {
        if (supported.includes(String(t))) this.#types.add(String(t));
      }
      if (this.#types.size !== 0) performanceObservers.add(this);
      if (type !== undefined && options.buffered) for (const e of timeline) if (e.entryType === String(type)) PerformanceObserver.#add(this, e);
    }
    disconnect() { performanceObservers.delete(this); this.#types.clear(); this.#records = []; }
    takeRecords() { const r = this.#records; this.#records = []; return r; }
    static #add(o, entry) {
      o.#records.push(entry);
      if (o.#due) return;
      o.#due = true;
      setTimer(false, () => {
        o.#due = false;
        const records = o.takeRecords();
        if (records.length !== 0) o.#callback.call(o, new PerformanceObserverEntryList(secret, records), o);
      }, 0, []);
    }
    static queue(entry) {
      timeline.push(entry);
      for (const o of [...performanceObservers]) if (o.#types.has(entry.entryType)) PerformanceObserver.#add(o, entry);
      return entry;
    }
  }
  const queueEntry = PerformanceObserver.queue;
  delete PerformanceObserver.queue;
  for (const C of [PerformanceObserver, PerformanceObserverEntryList]) { tag(C, C.name); expose(C.name, C); }

  // The time of a mark, or of an attribute of `performance.timing`, for `measure`.
  const markTime = (v) => {
    if (typeof v === 'number') return v;
    const name = String(v);
    const mark = timeline.findLast((e) => e.entryType === 'mark' && e.name === name);
    if (mark !== undefined) return mark.startTime;
    if (name in win.performance.timing && name !== 'toJSON') return Math.max(0, win.performance.timing[name] - start);
    fail('SyntaxError', `The mark '${name}' does not exist`);
  };
  const clear = (type, name) => {
    for (let i = timeline.length - 1; i >= 0; i--) {
      if (timeline[i].entryType === type && (name === undefined || timeline[i].name === String(name))) timeline.splice(i, 1);
    }
  };
  Object.assign(win.performance, {
    mark(name, options) { return queueEntry(arguments.length === 0 ? new PerformanceMark() : new PerformanceMark(name, options)); },
    measure(name, startOrOptions, endMark) {
      if (arguments.length === 0) throw new TypeError('A measure needs a name');
      // An object without `start`, `end`, `duration`, and `detail` is the same as no options.
      const o = startOrOptions !== null && typeof startOrOptions === 'object' && ['start', 'end', 'duration', 'detail'].some((k) => startOrOptions[k] !== undefined) ? startOrOptions : null;
      if (o !== null && (endMark !== undefined || (o.start === undefined && o.end === undefined) || (o.start !== undefined && o.end !== undefined && o.duration !== undefined))) {
        throw new TypeError('The options of the measure are not valid');
      }
      let end;
      if (endMark !== undefined) end = markTime(endMark);
      else if (o !== null && o.end !== undefined) end = markTime(o.end);
      else if (o !== null && o.duration !== undefined) end = markTime(o.start) + Number(o.duration);
      else end = win.performance.now();
      let startTime = 0;
      if (o !== null && o.start !== undefined) startTime = markTime(o.start);
      else if (o !== null && o.duration !== undefined) startTime = end - Number(o.duration);
      else if (startOrOptions !== undefined && startOrOptions !== null && typeof startOrOptions !== 'object') startTime = markTime(startOrOptions);
      const detail = o === null || o.detail === undefined ? null : win.structuredClone(o.detail);
      return queueEntry(new PerformanceMeasure(secret, { name: String(name), entryType: 'measure', startTime, duration: end - startTime, detail }));
    },
    clearMarks(name) { clear('mark', name); },
    clearMeasures(name) { clear('measure', name); },
    getEntries: () => [...timeline].sort((a, b) => a.startTime - b.startTime),
    getEntriesByType: (type) => win.performance.getEntries().filter((e) => e.entryType === String(type)),
    getEntriesByName: (name, type) => win.performance.getEntries().filter((e) => e.name === String(name) && (type === undefined || e.entryType === String(type))),
  });

  // `performance.timing`: the times of the load of the document, in milliseconds of the wall clock. The times
  // before the document (the request and the response) are the start time: the page does not record them.
  const start = Math.round(win.performance.timeOrigin);
  const times = { domLoading: start, domInteractive: 0, domContentLoadedEventStart: 0, domContentLoadedEventEnd: 0, domComplete: 0, loadEventStart: 0, loadEventEnd: 0 };
  const wall = () => Math.round(win.performance.timeOrigin + win.performance.now());
  doc.addEventListener('readystatechange', () => {
    if (doc.readyState === 'interactive' && !times.domInteractive) times.domInteractive = wall();
    if (doc.readyState === 'complete' && !times.domComplete) times.domComplete = wall();
  }, true);
  doc.addEventListener('DOMContentLoaded', () => { times.domContentLoadedEventStart = wall(); setTimer(false, () => { times.domContentLoadedEventEnd = times.domContentLoadedEventEnd || wall(); }, 0, []); }, true);
  win.addEventListener('load', () => { times.loadEventStart = wall(); setTimer(false, () => { times.loadEventEnd = times.loadEventEnd || wall(); }, 0, []); }, true);
  const timing = {};
  for (const name of ['navigationStart', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'requestStart', 'responseStart', 'responseEnd']) {
    Object.defineProperty(timing, name, { get: () => start, enumerable: true });
  }
  for (const name of ['unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'secureConnectionStart']) Object.defineProperty(timing, name, { get: () => 0, enumerable: true });
  for (const name of Object.keys(times)) Object.defineProperty(timing, name, { get: () => times[name], enumerable: true });
  Object.defineProperty(timing, 'toJSON', { value() { return { ...this }; } });
  Object.defineProperty(win.performance, 'timing', { get: () => timing, enumerable: true, configurable: true });
})
