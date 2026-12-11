// The part of the bindings that is JavaScript. The page evaluates this file one time for each document.
// The value of the file is a function. Its argument `$` has the internal functions of Rust.
// The function returns the functions that Rust calls.
(function ($) {
  'use strict';
  const win = globalThis;
  const doc = win.document;
  const P = (name) => win[name].prototype;
  const expose = (name, value) => Object.defineProperty(win, name, { value, writable: true, configurable: true, enumerable: false });
  // Copies the properties of `source` to an interface. They are enumerable, as WebIDL says.
  const mix = (proto, source) => {
    for (const key of Reflect.ownKeys(source)) {
      const d = Object.getOwnPropertyDescriptor(source, key);
      d.enumerable = typeof key === 'string';
      Object.defineProperty(proto, key, d);
    }
  };
  const isNode = (v) => v !== null && typeof v === 'object' && $.kind(v) !== 0;
  const node = (v) => {
    if (!isNode(v)) throw new TypeError('Illegal invocation');
    return v;
  };
  const EP = P('Element');
  const getAttribute = EP.getAttribute, setAttribute = EP.setAttribute, removeAttribute = EP.removeAttribute, hasAttribute = EP.hasAttribute;
  const contains = P('Node').contains;
  const addListener = P('EventTarget').addEventListener, removeListener = P('EventTarget').removeEventListener;
  const dispatch = P('EventTarget').dispatchEvent;
  const hooks = {};

  // ---- DOMException ----

  const codes = {
    IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7,
    NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10, InvalidStateError: 11, SyntaxError: 12,
    InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18,
    NetworkError: 19, AbortError: 20, URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24,
    DataCloneError: 25,
  };
  class DOMException extends Error {
    #name;
    constructor(message = '', name = 'Error') {
      super(String(message));
      this.#name = String(name);
    }
    get name() { return this.#name; }
    get code() { return codes[this.#name] || 0; }
  }
  Object.defineProperty(DOMException.prototype, Symbol.toStringTag, { value: 'DOMException', configurable: true });
  expose('DOMException', DOMException);
  hooks.domException = (message, name) => new DOMException(message, name);
  const fail = (name, message) => { throw new DOMException(message, name); };

  // ---- Errors ----

  const describe = (error) => {
    try {
      if (error !== null && typeof error === 'object' && 'message' in error) return `${error.name || 'Error'}: ${error.message}`;
      return String(error);
    } catch {
      return 'exception';
    }
  };
  let reporting = false;
  // Reports an error that no script caught: an `error` event at the window, then a line of the console log.
  // `at` is the position to report when the engine has none for the error: `[url, line]`.
  const report = (error, at) => {
    const message = 'Uncaught ' + describe(error);
    const [filename, lineno, colno, stack] = $.errorSite(error) || [at ? at[0] : scriptUrl(), at ? at[1] : 0, 0, undefined];
    let handled = false;
    if (!reporting) {
      reporting = true;
      try {
        handled = !dispatch.call(win, new ErrorEvent('error', { message, error, filename, lineno, colno, cancelable: true }));
      } catch {
        // An error in the report does not make a second report.
      } finally {
        reporting = false;
      }
    }
    if (!handled) $.scriptError(message, filename, lineno, colno, stack);
  };
  // The URL of the script that runs now: the classic script of the parser, or the document.
  const scriptUrl = () => {
    try {
      const script = win.document.currentScript;
      return (script && script.src) || $.documentURL();
    } catch {
      return '';
    }
  };
  hooks.reportError = report;
  expose('reportError', (error) => report(error));

  // ---- Events ----

  const coerce = (v, d) => (typeof d === 'number' ? Number(v) : typeof d === 'boolean' ? Boolean(v) : typeof d === 'string' ? String(v) : v);
  const fill = (init, defaults) => {
    const d = {};
    for (const k of Object.keys(defaults)) {
      const v = init == null ? undefined : init[k];
      d[k] = v === undefined ? defaults[k] : coerce(v, defaults[k]);
    }
    return d;
  };
  const props = (C, defaults, get) => {
    for (const k of Object.keys(defaults)) {
      Object.defineProperty(C.prototype, k, { get() { return get(this)[k]; }, enumerable: true, configurable: true });
    }
  };
  const Event = win.Event;
  for (const [name, value] of [['NONE', 0], ['CAPTURING_PHASE', 1], ['AT_TARGET', 2], ['BUBBLING_PHASE', 3]]) {
    Object.defineProperty(Event, name, { value, enumerable: true });
    Object.defineProperty(Event.prototype, name, { value, enumerable: true });
  }
  const customF = { detail: null };
  class CustomEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, customF); }
    get detail() { return this.#d.detail; }
    initCustomEvent(type, bubbles, cancelable, detail) { this.initEvent(type, bubbles, cancelable); this.#d.detail = detail; }
  }
  const uiF = { view: null, detail: 0 };
  class UIEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, uiF); }
    static { props(this, uiF, (o) => o.#d); }
    get which() { return 0; }
  }
  const modF = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const modifier = (e, key) => ({ Control: e.ctrlKey, Shift: e.shiftKey, Alt: e.altKey, Meta: e.metaKey })[key] === true;
  const mouseF = { screenX: 0, screenY: 0, clientX: 0, clientY: 0, ...modF, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0 };
  // The event keeps `relatedTarget` in Rust: a listener outside of a shadow tree gets the host of the tree.
  const related = (C) => Object.defineProperty(C.prototype, 'relatedTarget', { get() { return $.related(this); }, enumerable: true, configurable: true });
  class MouseEvent extends UIEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, mouseF); $.setRelated(this, this.#d.relatedTarget); }
    static { props(this, mouseF, (o) => o.#d); related(this); }
    get x() { return this.#d.clientX; }
    get y() { return this.#d.clientY; }
    get pageX() { return this.#d.clientX + $.viewport()[3]; }
    get pageY() { return this.#d.clientY + $.viewport()[4]; }
    get offsetX() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientX - $.rect(t)[0] : this.#d.clientX; }
    get offsetY() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientY - $.rect(t)[1] : this.#d.clientY; }
    get which() { return this.#d.button + 1; }
    getModifierState(key) { return modifier(this, String(key)); }
  }
  const wheelF = { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 };
  class WheelEvent extends MouseEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, wheelF); }
    static { props(this, wheelF, (o) => o.#d); }
  }
  const pointerF = { pointerId: 0, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0, pointerType: '', isPrimary: false };
  class PointerEvent extends MouseEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, pointerF); }
    static { props(this, pointerF, (o) => o.#d); }
  }
  const keyF = { key: '', code: '', location: 0, repeat: false, isComposing: false, ...modF };
  const keyCodes = { Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, PageUp: 33, PageDown: 34, End: 35, Home: 36, Shift: 16, Control: 17, Alt: 18, Meta: 91, Unidentified: 229 };
  class KeyboardEvent extends UIEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, keyF); }
    static { props(this, keyF, (o) => o.#d); }
    get keyCode() { const k = this.#d.key; return keyCodes[k] || (k.length === 1 ? k.toUpperCase().charCodeAt(0) : 0); }
    get which() { return this.keyCode; }
    get charCode() { return this.type === 'keypress' && this.#d.key.length === 1 ? this.#d.key.charCodeAt(0) : 0; }
    getModifierState(key) { return modifier(this, String(key)); }
  }
  const inputF = { data: null, inputType: '', isComposing: false };
  class InputEvent extends UIEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, inputF); }
    static { props(this, inputF, (o) => o.#d); }
  }
  const focusF = { relatedTarget: null };
  class FocusEvent extends UIEvent {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, focusF); $.setRelated(this, this.#d.relatedTarget); }
    static { props(this, focusF, (o) => o.#d); related(this); }
  }
  const submitF = { submitter: null };
  class SubmitEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, submitF); }
    static { props(this, submitF, (o) => o.#d); }
  }
  const errorF = { message: '', filename: '', lineno: 0, colno: 0, error: undefined };
  class ErrorEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, errorF); }
    static { props(this, errorF, (o) => o.#d); }
  }
  const transitionF = { propertyName: '', elapsedTime: 0, pseudoElement: '' };
  class TransitionEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, transitionF); }
    static { props(this, transitionF, (o) => o.#d); }
  }
  const toggleF = { oldState: '', newState: '' };
  class ToggleEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, toggleF); }
    static { props(this, toggleF, (o) => o.#d); }
  }
  const animationF = { animationName: '', elapsedTime: 0, pseudoElement: '' };
  class AnimationEvent extends Event {
    #d;
    constructor(type, init) { super(type, init); this.#d = fill(init, animationF); }
    static { props(this, animationF, (o) => o.#d); }
  }
  const eventClasses = { Event, CustomEvent, UIEvent, MouseEvent, WheelEvent, PointerEvent, KeyboardEvent, InputEvent, FocusEvent, SubmitEvent, ErrorEvent,
    TransitionEvent, AnimationEvent, ToggleEvent };
  for (const name of Object.keys(eventClasses)) {
    if (name !== 'Event') {
      Object.defineProperty(eventClasses[name].prototype, Symbol.toStringTag, { value: name, configurable: true });
      expose(name, eventClasses[name]);
    }
  }
  hooks.makeEvent = (name, type, init) => new (eventClasses[name] || Event)(type, init);

  // ---- AbortController ----

  const secret = {};
  let abortSignal, isAborted, follow;
  class AbortSignal extends win.EventTarget {
    #aborted = false;
    #reason = undefined;
    #steps = [];
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get aborted() { return this.#aborted; }
    get reason() { return this.#reason; }
    throwIfAborted() { if (this.#aborted) throw this.#reason; }
    static abort(reason) { const s = new AbortSignal(secret); abortSignal(s, reason); return s; }
    static timeout(ms) {
      const s = new AbortSignal(secret);
      setTimer(false, () => abortSignal(s, new DOMException('The operation timed out', 'TimeoutError')), ms, []);
      return s;
    }
    static any(signals) {
      const s = new AbortSignal(secret);
      for (const other of signals) {
        if (isAborted(other)) { abortSignal(s, other.reason); break; }
        follow(other, () => abortSignal(s, other.reason));
      }
      return s;
    }
    static {
      isAborted = (s) => s.#aborted;
      follow = (s, step) => { s.#steps.push(step); };
      abortSignal = (s, reason) => {
        if (s.#aborted) return;
        s.#aborted = true;
        s.#reason = reason === undefined ? new DOMException('The operation was aborted', 'AbortError') : reason;
        const steps = s.#steps;
        s.#steps = [];
        for (const step of steps) step();
        dispatch.call(s, new Event('abort'));
      };
    }
  }
  class AbortController {
    #signal = new AbortSignal(secret);
    get signal() { return this.#signal; }
    abort(reason) { abortSignal(this.#signal, reason); }
  }
  expose('AbortSignal', AbortSignal);
  expose('AbortController', AbortController);
  hooks.signalAborted = (signal) => isAborted(signal);
  hooks.signalFollow = (signal, target, type, callback, capture) => follow(signal, () => removeListener.call(target, type, callback, capture));

  // ---- Event handlers (`onclick`) ----

  const elementHandlers = ['abort', 'beforeinput', 'blur', 'change', 'click', 'contextmenu', 'dblclick', 'error', 'focus', 'focusin', 'focusout',
    'input', 'invalid', 'keydown', 'keypress', 'keyup', 'load', 'mousedown', 'mouseenter', 'mouseleave', 'mousemove', 'mouseout', 'mouseover',
    'mouseup', 'pointerdown', 'pointermove', 'pointerup', 'reset', 'resize', 'scroll', 'select', 'submit', 'toggle', 'wheel',
    'transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationiteration', 'animationend', 'animationcancel'];
  const windowHandlers = ['load', 'unload', 'beforeunload', 'resize', 'scroll', 'error', 'focus', 'blur', 'hashchange', 'popstate', 'pageshow',
    'pagehide', 'message', 'online', 'offline', 'storage'];
  const handlerAccessor = (target, kind, forward) => Object.defineProperty(target, 'on' + kind, {
    get() { return $.handler(forward || this, kind); },
    set(f) { $.setHandler(forward || this, kind, f); },
    enumerable: true,
    configurable: true,
  });
  for (const kind of elementHandlers) {
    handlerAccessor(P('HTMLElement'), kind);
    handlerAccessor(P('Document'), kind);
  }
  handlerAccessor(P('Document'), 'readystatechange');
  for (const kind of new Set([...elementHandlers, ...windowHandlers, 'unhandledrejection'])) handlerAccessor(win, kind);
  for (const kind of windowHandlers) handlerAccessor(P('HTMLBodyElement'), kind, win);
  handlerAccessor(AbortSignal.prototype, 'abort');
  // Rust compiles a handler attribute with this function. A syntax error gives `null`.
  hooks.compileHandler = (el, kind, source) => {
    // The `sandbox` attribute of the frame forbids the scripts of the document.
    if ($.scriptsOff()) return null;
    const params = kind === 'error' && $.isHtml(el, 'body') ? 'event, source, lineno, colno, error' : 'event';
    try {
      // The Function constructor makes sure that the text is a function body. Then the text is compiled as a
      // script of the document at the line of the element, so that an error of the handler has that line.
      new Function(params, source);
      const make = $.compileAt(`(function($d,$f,$e){with($d){with($f){with($e){return function on${kind}(${params}){${source}\n}}}}})`, el);
      return make(doc, $.control(el, 'form') || {}, el);
    } catch (e) {
      report(e, [$.documentURL(), $.sourceLine(el)]);
      return null;
    }
  };

  // ---- Node ----

  const Node = win.Node;
  const nodeConstants = {
    ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8,
    DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1,
    DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16,
    DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32,
  };
  for (const name of Object.keys(nodeConstants)) {
    Object.defineProperty(Node, name, { value: nodeConstants[name], enumerable: true });
    Object.defineProperty(Node.prototype, name, { value: nodeConstants[name], enumerable: true });
  }
  const equal = (a, b) => {
    if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName || a.nodeValue !== b.nodeValue) return false;
    if (a.nodeType === 1) {
      const names = a.getAttributeNames();
      if (names.length !== b.getAttributeNames().length) return false;
      for (const n of names) if (getAttribute.call(a, n) !== getAttribute.call(b, n)) return false;
    }
    const x = a.childNodes, y = b.childNodes;
    if (x.length !== y.length) return false;
    for (let i = 0; i < x.length; i++) if (!equal(x[i], y[i])) return false;
    return true;
  };
  mix(Node.prototype, {
    isEqualNode(other) { node(this); return isNode(other) && equal(this, other); },
    get baseURI() { node(this); const u = $.url(''); return u ? u[0] : $.documentURL(); },
  });

  // Makes one node from the arguments of `append` and of the functions like it.
  const toNode = (items) => {
    const one = (v) => (isNode(v) ? v : doc.createTextNode(String(v)));
    if (items.length === 1) return one(items[0]);
    const f = doc.createDocumentFragment();
    for (const v of items) $.insert(f, one(v), null);
    return f;
  };
  const parentNode = {
    append(...nodes) { $.insert(node(this), toNode(nodes), null); },
    prepend(...nodes) { $.insert(node(this), toNode(nodes), this.firstChild); },
    replaceChildren(...nodes) {
      const n = toNode(nodes);
      for (const c of [...node(this).childNodes]) $.remove(c);
      $.insert(this, n, null);
    },
  };
  for (const name of ['Document', 'DocumentFragment', 'Element']) mix(P(name), parentNode);
  const childNode = {
    before(...nodes) {
      const parent = node(this).parentNode;
      if (!parent) return;
      let prev = this.previousSibling;
      while (prev && nodes.includes(prev)) prev = prev.previousSibling;
      const n = toNode(nodes);
      $.insert(parent, n, prev ? prev.nextSibling : parent.firstChild);
    },
    after(...nodes) {
      const parent = node(this).parentNode;
      if (!parent) return;
      let next = this.nextSibling;
      while (next && nodes.includes(next)) next = next.nextSibling;
      $.insert(parent, toNode(nodes), next);
    },
    replaceWith(...nodes) {
      const parent = node(this).parentNode;
      if (!parent) return;
      let next = this.nextSibling;
      while (next && nodes.includes(next)) next = next.nextSibling;
      const n = toNode(nodes);
      if (this.parentNode === parent) parent.replaceChild(n, this);
      else $.insert(parent, n, next);
    },
    remove() { if (node(this).parentNode) $.remove(this); },
  };
  for (const name of ['Element', 'CharacterData', 'DocumentType']) mix(P(name), childNode);

  // ---- CharacterData ----

  const units = (v) => Number(v) >>> 0;
  mix(P('CharacterData'), {
    get length() { return this.data.length; },
    substringData(offset, count) {
      const d = this.data;
      offset = units(offset);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      return d.substring(offset, offset + units(count));
    },
    appendData(text) { this.data = this.data + String(text); },
    insertData(offset, text) { this.replaceData(offset, 0, text); },
    deleteData(offset, count) { this.replaceData(offset, count, ''); },
    replaceData(offset, count, text) {
      const d = this.data;
      offset = units(offset);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      this.data = d.substring(0, offset) + String(text) + d.substring(offset + units(count));
    },
  });
  mix(P('Text'), {
    get wholeText() {
      let first = node(this);
      while (first.previousSibling && first.previousSibling.nodeType === 3) first = first.previousSibling;
      let text = '';
      for (let n = first; n && n.nodeType === 3; n = n.nextSibling) text += n.data;
      return text;
    },
    splitText(offset) {
      const d = this.data;
      offset = units(offset);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      const rest = doc.createTextNode(d.substring(offset));
      this.data = d.substring(0, offset);
      if (this.parentNode) $.insert(this.parentNode, rest, this.nextSibling);
      return rest;
    },
  });

  // ---- Collections ----

  function* items(list) {
    for (let i = 0; i < list.length; i++) yield list[i];
  }
  function* entries(list) {
    for (let i = 0; i < list.length; i++) yield [i, list[i]];
  }
  function* keys(list) {
    for (let i = 0; i < list.length; i++) yield i;
  }
  const iterable = {
    values() { $.owner(this, 'list'); return items(this); },
    entries() { $.owner(this, 'list'); return entries(this); },
    keys() { $.owner(this, 'list'); return keys(this); },
    forEach(callback, thisArg) {
      $.owner(this, 'list');
      for (let i = 0; i < this.length; i++) callback.call(thisArg, this[i], i, this);
    },
  };
  for (const name of ['NodeList', 'DOMTokenList']) {
    mix(P(name), iterable);
    Object.defineProperty(P(name), Symbol.iterator, { value: P(name).values, writable: true, configurable: true });
  }
  for (const name of ['HTMLCollection', 'NamedNodeMap']) {
    Object.defineProperty(P(name), Symbol.iterator, { value: iterable.values, writable: true, configurable: true });
  }

  const tokensOf = (list) => {
    const el = $.owner(list, 'tokens');
    const attr = $.owner(list, 'tokensAttr');
    const text = $.attr(el, attr) || '';
    return { el, attr, set: new Set(text.split(/[\t\n\f\r ]+/).filter((t) => t !== '')) };
  };
  const token = (t) => {
    t = String(t);
    if (t === '') fail('SyntaxError', 'The token is empty');
    if (/[\t\n\f\r ]/.test(t)) fail('InvalidCharacterError', 'The token contains white space');
    return t;
  };
  const writeTokens = (t) => $.setAttr(t.el, t.attr, [...t.set].join(' '));
  mix(P('DOMTokenList'), {
    contains(name) { return tokensOf(this).set.has(String(name)); },
    add(...names) {
      const t = tokensOf(this);
      for (const n of names.map(token)) t.set.add(n);
      writeTokens(t);
    },
    remove(...names) {
      const t = tokensOf(this);
      for (const n of names.map(token)) t.set.delete(n);
      writeTokens(t);
    },
    toggle(name, force) {
      const t = tokensOf(this);
      name = token(name);
      const on = force === undefined ? !t.set.has(name) : Boolean(force);
      if (on === t.set.has(name)) return on;
      if (on) t.set.add(name); else t.set.delete(name);
      writeTokens(t);
      return on;
    },
    replace(old, name) {
      const t = tokensOf(this);
      old = token(old);
      name = token(name);
      if (!t.set.has(old)) return false;
      t.set = new Set([...t.set].map((x) => (x === old ? name : x)));
      writeTokens(t);
      return true;
    },
    supports() { $.owner(this, 'tokens'); return true; },
    get value() { const t = tokensOf(this); return $.attr(t.el, t.attr) || ''; },
    set value(v) { const t = tokensOf(this); $.setAttr(t.el, t.attr, String(v)); },
    toString() { return this.value; },
  });

  // ---- Geometry ----

  let setRect;
  class DOMRectReadOnly {
    #r;
    constructor(x = 0, y = 0, width = 0, height = 0) { this.#r = [Number(x), Number(y), Number(width), Number(height)]; }
    get x() { return this.#r[0]; }
    get y() { return this.#r[1]; }
    get width() { return this.#r[2]; }
    get height() { return this.#r[3]; }
    get top() { return Math.min(this.#r[1], this.#r[1] + this.#r[3]); }
    get bottom() { return Math.max(this.#r[1], this.#r[1] + this.#r[3]); }
    get left() { return Math.min(this.#r[0], this.#r[0] + this.#r[2]); }
    get right() { return Math.max(this.#r[0], this.#r[0] + this.#r[2]); }
    toJSON() { return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, right: this.right, bottom: this.bottom, left: this.left }; }
    static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
    static { setRect = (o, i, v) => { o.#r[i] = Number(v); }; }
  }
  class DOMRect extends DOMRectReadOnly {
    get x() { return super.x; }
    set x(v) { setRect(this, 0, v); }
    get y() { return super.y; }
    set y(v) { setRect(this, 1, v); }
    get width() { return super.width; }
    set width(v) { setRect(this, 2, v); }
    get height() { return super.height; }
    set height(v) { setRect(this, 3, v); }
  }
  expose('DOMRectReadOnly', DOMRectReadOnly);
  expose('DOMRect', DOMRect);

  const computed = (el, name) => $.collection(el, 'computed').getPropertyValue(name);
  const px = (el, name) => parseFloat(computed(el, name)) || 0;
  const isRoot = (el) => el === doc.documentElement;
  const isViewportElement = (el) => el === doc.documentElement || el === doc.body;
  const offsetParent = (el) => {
    if (el === doc.body || isRoot(el) || computed(el, 'position') === 'fixed') return null;
    let p = el.parentElement;
    while (p && p !== doc.body && computed(p, 'position') === 'static' && !['td', 'th', 'table'].includes(p.localName)) p = p.parentElement;
    return p;
  };
  const clientSize = (el, i) => {
    if (isRoot(el)) return $.viewport()[i];
    const r = $.rect(el);
    const sides = i === 0 ? ['border-left-width', 'border-right-width'] : ['border-top-width', 'border-bottom-width'];
    return Math.max(0, Math.round(r[2 + i] - px(el, sides[0]) - px(el, sides[1])));
  };
  mix(EP, {
    getBoundingClientRect() { const r = $.rect(this); return new DOMRect(r[0], r[1], r[2], r[3]); },
    getClientRects() { const r = $.rect(this); return r[2] === 0 && r[3] === 0 ? [] : [new DOMRect(r[0], r[1], r[2], r[3])]; },
    get clientWidth() { return clientSize(this, 0); },
    get clientHeight() { return clientSize(this, 1); },
    get clientLeft() { $.rect(this); return Math.round(px(this, 'border-left-width')); },
    get clientTop() { $.rect(this); return Math.round(px(this, 'border-top-width')); },
    // The size of the content of a scroll container that is not the viewport is not known here: the result is the client size.
    get scrollWidth() { return isRoot(this) ? $.viewport()[5] : clientSize(this, 0); },
    get scrollHeight() { return isRoot(this) ? $.viewport()[6] : clientSize(this, 1); },
    get scrollLeft() { return isViewportElement(this) ? $.viewport()[3] : $.scroll(this)[0]; },
    set scrollLeft(v) { if (isViewportElement(this)) $.scrollTo(Number(v), $.viewport()[4]); else $.setScroll(this, Number(v), $.scroll(this)[1]); },
    get scrollTop() { return isViewportElement(this) ? $.viewport()[4] : $.scroll(this)[1]; },
    set scrollTop(v) { if (isViewportElement(this)) $.scrollTo($.viewport()[3], Number(v)); else $.setScroll(this, $.scroll(this)[0], Number(v)); },
    scrollIntoView() { const r = $.rect(this); $.scrollTo(r[4], r[5]); },
    scrollTo(x, y) {
      if (x !== null && typeof x === 'object') { y = x.top; x = x.left; }
      const s = $.scroll(this);
      $.setScroll(this, x === undefined ? s[0] : Number(x), y === undefined ? s[1] : Number(y));
    },
  });
  mix(P('HTMLElement'), {
    get offsetParent() { $.rect(this); return offsetParent(this); },
    get offsetWidth() { return Math.round($.rect(this)[2]); },
    get offsetHeight() { return Math.round($.rect(this)[3]); },
    get offsetLeft() { const r = $.rect(this), p = offsetParent(this); return Math.round(r[4] - (p ? $.rect(p)[4] + px(p, 'border-left-width') : 0)); },
    get offsetTop() { const r = $.rect(this), p = offsetParent(this); return Math.round(r[5] - (p ? $.rect(p)[5] + px(p, 'border-top-width') : 0)); },
  });

  // ---- Element ----

  const adjacent = (el, where, n) => {
    switch (String(where).toLowerCase()) {
      case 'beforebegin': if (el.parentNode) $.insert(el.parentNode, n, el); else return false; break;
      case 'afterbegin': $.insert(el, n, el.firstChild); break;
      case 'beforeend': $.insert(el, n, null); break;
      case 'afterend': if (el.parentNode) $.insert(el.parentNode, n, el.nextSibling); else return false; break;
      default: fail('SyntaxError', 'The position is not valid');
    }
    return true;
  };
  mix(EP, {
    insertAdjacentElement(where, el) {
      $.attr(this, 'id');
      if (!isNode(el) || $.kind(el) !== 1) throw new TypeError('The argument is not an Element');
      return adjacent(this, where, el) ? el : null;
    },
    insertAdjacentText(where, text) { $.attr(this, 'id'); adjacent(this, where, doc.createTextNode(String(text))); },
    insertAdjacentHTML(where, text) {
      $.attr(this, 'id');
      const w = String(where).toLowerCase();
      let context = this;
      if (w === 'beforebegin' || w === 'afterend') {
        context = this.parentNode;
        if (!context || context.nodeType === 9) fail('NoModificationAllowedError', 'The element has no parent element');
      }
      adjacent(this, w, $.parseFragment(context.nodeType === 1 ? context : doc.body || this, String(text)));
    },
    getAttributeNode(name) { return this.attributes.getNamedItem(name); },
    getAttributeNS(ns, name) { return getAttribute.call(this, name); },
    setAttributeNS(ns, name, value) { const n = String(name); setAttribute.call(this, n.includes(':') && ns !== null ? n.slice(n.indexOf(':') + 1) : n, value); },
    removeAttributeNS(ns, name) { removeAttribute.call(this, name); },
    hasAttributeNS(ns, name) { return hasAttribute.call(this, name); },
  });

  // ---- Reflected attributes ----

  const reflectors = {
    str: (attr) => ({ get() { return $.attr(this, attr) ?? ''; }, set(v) { $.setAttr(this, attr, String(v)); } }),
    bool: (attr) => ({ get() { return $.attr(this, attr) !== null; }, set(v) { $.setAttr(this, attr, v ? '' : null); } }),
    int: (attr, dflt = 0) => ({
      get() { const n = parseInt($.attr(this, attr) ?? '', 10); return Number.isNaN(n) ? dflt : n; },
      set(v) { $.setAttr(this, attr, String(Math.trunc(Number(v)) || 0)); },
    }),
    url: (attr) => ({
      get() { const a = $.attr(this, attr); if (a === null) return ''; const u = $.url(a); return u ? u[0] : a; },
      set(v) { $.setAttr(this, attr, String(v)); },
    }),
    // An enumerated attribute: the known values, the default for no attribute, and the default for a value that is not known.
    enum: (attr, values, missing, invalid = missing) => ({
      get() { const a = $.attr(this, attr); if (a === null) return missing; const l = a.toLowerCase(); return values.includes(l) ? l : invalid; },
      set(v) { $.setAttr(this, attr, String(v)); },
    }),
  };
  const reflect = (name, table) => {
    const proto = P(name);
    for (const prop of Object.keys(table)) {
      const spec = typeof table[prop] === 'string' ? [table[prop]] : table[prop];
      const [type, attr = prop.toLowerCase(), ...rest] = spec;
      Object.defineProperty(proto, prop, { ...reflectors[type](attr, ...rest), enumerable: true, configurable: true });
    }
  };
  const inputTypes = ['hidden', 'text', 'search', 'tel', 'url', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number',
    'range', 'color', 'checkbox', 'radio', 'file', 'submit', 'image', 'reset', 'button'];
  reflect('Element', { id: 'str', className: ['str', 'class'], slot: 'str' });
  reflect('HTMLElement', { title: 'str', lang: 'str', dir: 'str', hidden: 'bool', accessKey: 'str', draggable: 'bool', translate: 'str', nonce: 'str' });
  reflect('HTMLAnchorElement', { href: 'url', target: 'str', rel: 'str', download: 'str', hreflang: 'str', type: 'str', name: 'str' });
  reflect('HTMLAreaElement', { href: 'url', target: 'str', rel: 'str', alt: 'str', coords: 'str', shape: 'str' });
  reflect('HTMLBaseElement', { href: 'url', target: 'str' });
  reflect('HTMLButtonElement', { type: ['enum', 'type', ['submit', 'reset', 'button'], 'submit'], name: 'str', value: 'str', disabled: 'bool', autofocus: 'bool' });
  reflect('HTMLCanvasElement', { width: ['int', 'width', 300], height: ['int', 'height', 150] });
  reflect('HTMLFieldSetElement', { disabled: 'bool', name: 'str' });
  reflect('HTMLFormElement', {
    action: 'url', method: ['enum', 'method', ['get', 'post', 'dialog'], 'get'], name: 'str', target: 'str', acceptCharset: ['str', 'accept-charset'],
    enctype: ['enum', 'enctype', ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'], 'application/x-www-form-urlencoded'],
    noValidate: 'bool', autocomplete: ['enum', 'autocomplete', ['on', 'off'], 'on'],
  });
  reflect('HTMLIFrameElement', { src: 'url', name: 'str', width: 'str', height: 'str', srcdoc: 'str' });
  mix(P('HTMLIFrameElement'), { get sandbox() { return $.collection(this, 'sandbox'); }, set sandbox(v) { $.setAttr(this, 'sandbox', String(v)); } });
  reflect('HTMLImageElement', { src: 'url', alt: 'str', srcset: 'str', sizes: 'str', loading: ['enum', 'loading', ['lazy', 'eager'], 'eager'],
    decoding: ['enum', 'decoding', ['sync', 'async', 'auto'], 'auto'], useMap: 'str', isMap: 'bool', crossOrigin: 'str' });
  reflect('HTMLInputElement', {
    type: ['enum', 'type', inputTypes, 'text'], name: 'str', defaultValue: ['str', 'value'], defaultChecked: ['bool', 'checked'], disabled: 'bool',
    readOnly: 'bool', required: 'bool', placeholder: 'str', maxLength: ['int', 'maxlength', -1], minLength: ['int', 'minlength', -1], min: 'str',
    max: 'str', step: 'str', pattern: 'str', autocomplete: 'str', autofocus: 'bool', multiple: 'bool', size: ['int', 'size', 20], src: 'url',
    alt: 'str', accept: 'str', inputMode: 'str', formAction: 'url', formMethod: 'str', formNoValidate: 'bool',
  });
  reflect('HTMLLabelElement', { htmlFor: ['str', 'for'] });
  reflect('HTMLLIElement', { value: 'int' });
  reflect('HTMLLinkElement', { href: 'url', rel: 'str', type: 'str', media: 'str', hreflang: 'str', as: 'str', crossOrigin: 'str', disabled: 'bool' });
  reflect('HTMLMetaElement', { name: 'str', content: 'str', httpEquiv: ['str', 'http-equiv'], media: 'str' });
  reflect('HTMLOListElement', { start: ['int', 'start', 1], reversed: 'bool', type: 'str' });
  reflect('HTMLOptGroupElement', { disabled: 'bool', label: 'str' });
  reflect('HTMLOptionElement', { disabled: 'bool', defaultSelected: ['bool', 'selected'] });
  reflect('HTMLScriptElement', { src: 'url', type: 'str', defer: 'bool', noModule: 'bool', charset: 'str', crossOrigin: 'str', integrity: 'str' });
  reflect('HTMLSelectElement', { name: 'str', disabled: 'bool', multiple: 'bool', required: 'bool', size: 'int', autofocus: 'bool' });
  reflect('HTMLStyleElement', { media: 'str', type: 'str' });
  reflect('HTMLTableCellElement', { colSpan: ['int', 'colspan', 1], rowSpan: ['int', 'rowspan', 1], headers: 'str', scope: 'str' });
  reflect('HTMLTextAreaElement', {
    name: 'str', disabled: 'bool', readOnly: 'bool', required: 'bool', placeholder: 'str', rows: ['int', 'rows', 2], cols: ['int', 'cols', 20],
    maxLength: ['int', 'maxlength', -1], minLength: ['int', 'minlength', -1], wrap: 'str', autofocus: 'bool',
  });

  // ---- HTML elements ----

  const urlParts = ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  const anchor = {
    get relList() { return $.collection(this, 'rel'); },
    toString() { return this.href; },
  };
  urlParts.slice(1).forEach((part, i) => Object.defineProperty(anchor, part, {
    get() { const u = $.url($.attr(this, 'href') ?? ''); return u && $.attr(this, 'href') !== null ? u[i + 1] : ''; },
    enumerable: true,
    configurable: true,
  }));
  mix(P('HTMLAnchorElement'), anchor);
  mix(P('HTMLAnchorElement'), { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  mix(P('HTMLAreaElement'), anchor);
  mix(P('HTMLLinkElement'), { get relList() { return $.collection(this, 'rel'); } });

  const focusable = (el) => $.attr(el, 'tabindex') !== null || ['a', 'area', 'button', 'input', 'select', 'textarea'].includes(el.localName);
  mix(P('HTMLElement'), {
    get innerText() { return $.innerText(this); },
    set innerText(v) {
      const lines = String(v ?? '').split(/\r\n|\r|\n/);
      const f = doc.createDocumentFragment();
      lines.forEach((line, i) => {
        if (i > 0) $.insert(f, doc.createElement('br'), null);
        if (line !== '') $.insert(f, doc.createTextNode(line), null);
      });
      for (const c of [...this.childNodes]) $.remove(c);
      $.insert(this, f, null);
    },
    get outerText() { return $.innerText(this); },
    get tabIndex() { const n = parseInt($.attr(this, 'tabindex') ?? '', 10); return Number.isNaN(n) ? (focusable(this) ? 0 : -1) : n; },
    set tabIndex(v) { $.setAttr(this, 'tabindex', String(Math.trunc(Number(v)) || 0)); },
    get isContentEditable() { $.attr(this, 'id'); return false; },
    focus() { $.focus(this); },
    blur() { $.blur(this); },
    click() {
      if ($.attr(this, 'disabled') !== null && ['button', 'input', 'select', 'textarea'].includes(this.localName)) return;
      dispatch.call(this, new PointerEvent('click', { bubbles: true, cancelable: true, composed: true, view: win }));
    },
  });

  // An SVG element has the style, the data attributes, the focus, and the event handlers of an HTML element.
  // The interfaces of the SVG elements (`SVGSVGElement`, `SVGPathElement`, and the others) are not implemented.
  mix(P('SVGElement'), {
    get tabIndex() { const n = parseInt($.attr(this, 'tabindex') ?? '', 10); return Number.isNaN(n) ? -1 : n; },
    set tabIndex(v) { $.setAttr(this, 'tabindex', String(Math.trunc(Number(v)) || 0)); },
    focus() { $.focus(this); },
    blur() { $.blur(this); },
    get ownerSVGElement() { $.attr(this, 'id'); const p = this.parentNode; return p !== null && p.nodeType === 1 ? p.closest('svg') : null; },
  });
  for (const kind of elementHandlers) handlerAccessor(P('SVGElement'), kind);

  // Tables.
  const indexIn = (list, el) => [...list].indexOf(el);
  const insertAt = (parent, list, index, make) => {
    const i = index === undefined ? -1 : Math.trunc(Number(index)) || 0;
    if (i < -1 || i > list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    const el = make();
    $.insert(parent, el, i === -1 || i === list.length ? null : list[i]);
    return el;
  };
  const deleteAt = (list, index) => {
    let i = Math.trunc(Number(index)) || 0;
    if (i < -1 || i >= list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    if (i === -1) i = list.length - 1;
    if (i >= 0) $.remove(list[i]);
  };
  const childNamed = (el, name) => [...el.children].find((c) => c.localName === name) ?? null;
  const section = (table, name) => {
    let el = childNamed(table, name);
    if (el === null) {
      el = doc.createElement(name);
      // A `thead` goes before the first row group, a `caption` is the first child, and a `tfoot` is the last child.
      const before = name === 'caption' ? table.firstChild : name === 'thead' ? [...table.children].find((c) => !['caption', 'colgroup'].includes(c.localName)) ?? null : null;
      $.insert(table, el, before);
    }
    return el;
  };
  mix(P('HTMLTableElement'), {
    get rows() { return $.collection(this, 'tableRows'); },
    get tBodies() { return $.collection(this, 'tBodies'); },
    get caption() { $.attr(this, 'id'); return childNamed(this, 'caption'); },
    get tHead() { $.attr(this, 'id'); return childNamed(this, 'thead'); },
    get tFoot() { $.attr(this, 'id'); return childNamed(this, 'tfoot'); },
    createCaption() { $.attr(this, 'id'); return section(this, 'caption'); },
    createTHead() { $.attr(this, 'id'); return section(this, 'thead'); },
    createTFoot() { $.attr(this, 'id'); return section(this, 'tfoot'); },
    createTBody() {
      const el = doc.createElement('tbody'), bodies = this.tBodies;
      $.insert(this, el, bodies.length === 0 ? null : bodies[bodies.length - 1].nextSibling);
      return el;
    },
    deleteCaption() { childNamed(this, 'caption')?.remove(); },
    deleteTHead() { childNamed(this, 'thead')?.remove(); },
    deleteTFoot() { childNamed(this, 'tfoot')?.remove(); },
    insertRow(index) {
      const rows = this.rows;
      const i = index === undefined ? -1 : Math.trunc(Number(index)) || 0;
      if (i < -1 || i > rows.length) fail('IndexSizeError', 'The index is not in the range of the rows');
      const row = doc.createElement('tr');
      if (rows.length === 0) {
        const bodies = this.tBodies;
        $.insert(bodies.length === 0 ? this.createTBody() : bodies[bodies.length - 1], row, null);
      } else if (i === -1 || i === rows.length) {
        $.insert(rows[rows.length - 1].parentNode, row, null);
      } else {
        $.insert(rows[i].parentNode, row, rows[i]);
      }
      return row;
    },
    deleteRow(index) { deleteAt(this.rows, index); },
  });
  mix(P('HTMLTableSectionElement'), {
    get rows() { return $.collection(this, 'sectionRows'); },
    insertRow(index) { return insertAt(this, this.rows, index, () => doc.createElement('tr')); },
    deleteRow(index) { deleteAt(this.rows, index); },
  });
  const tableOf = (row) => { const p = row.parentNode; return p === null ? null : p.localName === 'table' ? p : p.parentNode; };
  mix(P('HTMLTableRowElement'), {
    get cells() { return $.collection(this, 'cells'); },
    get rowIndex() { $.attr(this, 'id'); const t = tableOf(this); return t !== null && t.localName === 'table' ? indexIn(t.rows, this) : -1; },
    get sectionRowIndex() { $.attr(this, 'id'); const p = this.parentNode; return p === null ? -1 : indexIn([...p.children].filter((c) => c.localName === 'tr'), this); },
    insertCell(index) { return insertAt(this, this.cells, index, () => doc.createElement('td')); },
    deleteCell(index) { deleteAt(this.cells, index); },
  });
  mix(P('HTMLTableCellElement'), {
    get cellIndex() { $.attr(this, 'id'); const p = this.parentNode; return p !== null && p.localName === 'tr' ? indexIn(p.cells, this) : -1; },
  });

  // A `details` element. Rust records each change of the `open` attribute and keeps the name groups
  // (`dom::details_after_open`). The `toggle` events of the changes of one task run in one later task, and an
  // element that changed back gets no event.
  reflect('HTMLDetailsElement', { open: 'bool', name: 'str' });
  let togglesPending = false;
  hooks.detailsSignal = () => {
    if (togglesPending) return;
    togglesPending = true;
    setTimer(false, () => {
      togglesPending = false;
      const list = $.takeDetailsToggles();
      for (let i = 0; i < list.length; i += 2) {
        const state = (open) => (open ? 'open' : 'closed');
        const now = $.attr(list[i], 'open') !== null;
        if (now !== list[i + 1]) dispatch.call(list[i], new ToggleEvent('toggle', { oldState: state(list[i + 1]), newState: state(now) }));
      }
    }, 0, []);
  };

  // A dialog. `showModal` shows the dialog as `show` does: the top layer, the backdrop, and the inert state of
  // the rest of the document are not implemented.
  const dialogValues = new WeakMap();
  mix(P('HTMLDialogElement'), {
    get open() { return $.attr(this, 'open') !== null; },
    set open(v) { $.setAttr(this, 'open', v ? '' : null); },
    get returnValue() { $.attr(this, 'id'); return dialogValues.get(this) ?? ''; },
    set returnValue(v) { $.attr(this, 'id'); dialogValues.set(this, String(v)); },
    show() { $.setAttr(this, 'open', ''); },
    showModal() {
      if ($.attr(this, 'open') !== null) fail('InvalidStateError', 'The dialog is open');
      if (!this.isConnected) fail('InvalidStateError', 'The dialog is not in a document');
      $.setAttr(this, 'open', '');
    },
    close(value) {
      if ($.attr(this, 'open') === null) return;
      $.setAttr(this, 'open', null);
      if (value !== undefined) dialogValues.set(this, String(value));
      setTimer(false, () => dispatch.call(this, new Event('close')), 0, []);
    },
  });
  handlerAccessor(P('HTMLDialogElement'), 'close');
  handlerAccessor(P('HTMLDialogElement'), 'cancel');

  // Form controls.
  hooks.patternMismatch = (form) => [...form.elements].find((el) => el.localName === 'input' && check(el)[0].patternMismatch) ?? null;
  const formOwner = { get form() { return $.control(this, 'form'); } };
  // The document or the shadow root that has the node. The labels of a control are in the tree of the control.
  const scope = (n) => { const r = n.getRootNode(); return r.nodeType === 9 || r.nodeType === 11 ? r : doc; };
  const labels = (el) => [...scope(el).querySelectorAll('label')].filter((l) => l.control === el);
  // The page checks the constraints (`forms::validate`). The pattern is checked here: the engine has the RegExp.
  const problems = { ValueMissing: 'valueMissing', TypeMismatch: 'typeMismatch', BadInput: 'badInput', TooShort: 'tooShort', TooLong: 'tooLong',
    RangeUnderflow: 'rangeUnderflow', RangeOverflow: 'rangeOverflow', CustomError: 'customError' };
  const check = (el) => {
    const v = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false,
      rangeOverflow: false, stepMismatch: false, badInput: false, customError: false };
    let message = '';
    const found = el.localName === 'button' ? null : $.page('validate', el);
    if (found) {
      v[problems[found[0]]] = true;
      message = found[1];
    } else if (el.localName === 'input' && $.attr(el, 'disabled') === null && $.attr(el, 'readonly') === null) {
      const pattern = $.attr(el, 'pattern'), value = String(el.value);
      if (pattern !== null && value !== '' && ['text', 'search', 'url', 'tel', 'email', 'password'].includes(el.type)) {
        try { v.patternMismatch = !new RegExp(`^(?:${pattern})$`, 'v').test(value); } catch { /* A pattern that does not compile matches. */ }
        if (v.patternMismatch) message = 'Match the requested format.';
      }
    }
    v.valid = !Object.keys(v).some((k) => v[k]);
    return [Object.freeze(v), message];
  };
  const validity = (el) => check(el)[0];
  const validation = {
    get willValidate() { return $.attr(this, 'disabled') === null && $.attr(this, 'readonly') === null; },
    get validity() { return validity(this); },
    get validationMessage() { return check(this)[1]; },
    setCustomValidity(message) { $.setControl(this, 'customValidity', String(message)); },
    checkValidity() {
      if (validity(this).valid) return true;
      dispatch.call(this, new Event('invalid', { cancelable: true }));
      return false;
    },
    reportValidity() {
      const [v, message] = check(this);
      if (v.valid) return true;
      if (dispatch.call(this, new Event('invalid', { cancelable: true }))) $.page('reportValidity', this, message);
      return false;
    },
    get labels() { $.attr(this, 'id'); return labels(this); },
  };
  for (const name of ['HTMLInputElement', 'HTMLTextAreaElement', 'HTMLSelectElement', 'HTMLButtonElement']) {
    mix(P(name), formOwner);
    mix(P(name), validation);
  }
  for (const name of ['HTMLLabelElement', 'HTMLFieldSetElement', 'HTMLOptionElement']) mix(P(name), formOwner);

  const selection = {
    select() { $.page('setSelection', this, 0, this.value.length); },
    setSelectionRange(start, end) { $.page('setSelection', this, start, end); },
    get selectionStart() { return $.page('selection', this)[0]; },
    set selectionStart(v) { $.page('setSelection', this, v, Math.max(v, this.selectionEnd)); },
    get selectionEnd() { return $.page('selection', this)[1]; },
    set selectionEnd(v) { $.page('setSelection', this, Math.min(v, this.selectionStart), v); },
  };
  mix(P('HTMLInputElement'), selection);
  mix(P('HTMLTextAreaElement'), selection);
  mix(P('HTMLInputElement'), {
    get value() {
      switch (this.type) {
        case 'checkbox': case 'radio': return $.attr(this, 'value') ?? 'on';
        case 'hidden': case 'submit': case 'image': case 'reset': case 'button': return $.attr(this, 'value') ?? '';
        case 'file': return '';
        default: return $.control(this, 'value');
      }
    },
    set value(v) {
      v = v === null ? '' : String(v);
      switch (this.type) {
        case 'checkbox': case 'radio': case 'hidden': case 'submit': case 'image': case 'reset': case 'button': $.setAttr(this, 'value', v); break;
        case 'file': if (v !== '') fail('InvalidStateError', 'A script cannot set the value of a file input'); break;
        default: $.setControl(this, 'value', v.replace(/[\r\n]/g, ''));
      }
    },
    get checked() { return $.control(this, 'checked'); },
    set checked(v) { $.setControl(this, 'checked', Boolean(v)); },
    get valueAsNumber() { const t = this.type; return t === 'number' || t === 'range' ? (this.value === '' ? NaN : Number(this.value)) : NaN; },
    set valueAsNumber(v) { this.value = Number.isNaN(Number(v)) ? '' : String(Number(v)); },
    get indeterminate() { return $.slot(this, 9) === true; },
    set indeterminate(v) { $.attr(this, 'id'); $.setSlot(this, 9, Boolean(v)); },
    get files() { $.attr(this, 'id'); return null; },
    get width() { return Math.round($.rect(this)[2]); },
    get height() { return Math.round($.rect(this)[3]); },
  });
  mix(P('HTMLTextAreaElement'), {
    get type() { $.attr(this, 'id'); return 'textarea'; },
    get value() { return $.control(this, 'value'); },
    set value(v) { $.setControl(this, 'value', v === null ? '' : String(v)); },
    get defaultValue() { return this.textContent; },
    set defaultValue(v) { this.textContent = v; },
    get textLength() { return this.value.length; },
  });
  mix(P('HTMLButtonElement'), {});
  const optionsOf = (select) => $.collection(select, 'options');
  mix(P('HTMLSelectElement'), {
    get type() { return $.attr(this, 'multiple') !== null ? 'select-multiple' : 'select-one'; },
    get options() { return optionsOf(this); },
    get length() { return optionsOf(this).length; },
    item(i) { return optionsOf(this)[i] ?? null; },
    get selectedOptions() { return [...optionsOf(this)].filter((o) => o.selected); },
    get selectedIndex() {
      const list = [...optionsOf(this)];
      const i = list.findIndex((o) => $.control(o, 'selected'));
      if (i >= 0 || $.attr(this, 'multiple') !== null || this.size > 1) return i;
      return list.findIndex((o) => $.attr(o, 'disabled') === null);
    },
    set selectedIndex(v) {
      const list = [...optionsOf(this)];
      for (const o of list) $.setControl(o, 'selected', false);
      if (list[v]) $.setControl(list[v], 'selected', true);
    },
    get value() { const o = optionsOf(this)[this.selectedIndex]; return o ? o.value : ''; },
    set value(v) {
      const list = [...optionsOf(this)];
      const hit = list.find((o) => o.value === String(v));
      for (const o of list) $.setControl(o, 'selected', false);
      if (hit) $.setControl(hit, 'selected', true);
    },
    add(option, before = null) {
      const ref = typeof before === 'number' ? optionsOf(this)[before] ?? null : before;
      $.insert(ref ? ref.parentNode : this, option, ref);
    },
  });
  Object.defineProperty(P('HTMLSelectElement'), Symbol.iterator, { value() { return items(optionsOf(this)); }, writable: true, configurable: true });
  const selectOf = (option) => {
    let p = option.parentNode;
    if (p && p.localName === 'optgroup') p = p.parentNode;
    return p && p.localName === 'select' ? p : null;
  };
  mix(P('HTMLOptionElement'), {
    get value() { return $.control(this, 'value'); },
    set value(v) { $.setAttr(this, 'value', String(v)); },
    get text() { return this.textContent.trim().split(/\s+/).join(' '); },
    set text(v) { this.textContent = v; },
    get label() { return $.attr(this, 'label') ?? this.text; },
    set label(v) { $.setAttr(this, 'label', String(v)); },
    get selected() { const s = selectOf(this); return s ? [...optionsOf(s)][s.selectedIndex] === this || $.control(this, 'selected') : $.control(this, 'selected'); },
    set selected(v) { $.setControl(this, 'selected', Boolean(v)); },
    get index() { const s = selectOf(this); return s ? [...optionsOf(s)].indexOf(this) : 0; },
  });
  mix(P('HTMLLabelElement'), {
    get control() {
      const id = $.attr(this, 'for');
      if (id !== null) {
        const el = scope(this).getElementById(id);
        return el && ['button', 'input', 'meter', 'output', 'progress', 'select', 'textarea'].includes(el.localName) ? el : null;
      }
      return this.querySelector('button, input:not([type=hidden]), meter, output, progress, select, textarea');
    },
  });
  mix(P('HTMLFormElement'), {
    get elements() { return $.collection(this, 'formElements'); },
    get length() { return $.collection(this, 'formElements').length; },
    checkValidity() { return [...this.elements].map((e) => (e.checkValidity ? e.checkValidity() : true)).every(Boolean); },
    reportValidity() {
      const bad = [...this.elements].filter((e) => e.checkValidity && !e.checkValidity());
      if (bad.length > 0) $.page('reportValidity', bad[0], bad[0].validationMessage);
      return bad.length === 0;
    },
    // The page submits the form after the current task (`Page::submit_now`, `Page::submit_form`).
    submit() { $.page('submit', this, null, false); },
    requestSubmit(submitter = null) {
      if (submitter !== null && (!(submitter instanceof win.HTMLElement) || submitter.form !== this)) throw new TypeError('The submitter is not a submit button of this form');
      $.page('submit', this, submitter, true);
    },
    reset() {
      if (!dispatch.call(this, new Event('reset', { bubbles: true, cancelable: true }))) return;
      $.page('resetForm', this);
    },
  });
  Object.defineProperty(P('HTMLFormElement'), Symbol.iterator, { value() { return items(this.elements); }, writable: true, configurable: true });
  const imageSrc = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'src');
  const imageSrcset = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'srcset');
  const imageSizes = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'sizes');
  mix(P('HTMLImageElement'), {
    get width() { const n = parseInt($.attr(this, 'width') ?? '', 10); return Number.isNaN(n) ? Math.round($.rect(this)[2]) : n; },
    set width(v) { $.setAttr(this, 'width', String(Math.trunc(Number(v)) || 0)); },
    get height() { const n = parseInt($.attr(this, 'height') ?? '', 10); return Number.isNaN(n) ? Math.round($.rect(this)[3]) : n; },
    set height(v) { $.setAttr(this, 'height', String(Math.trunc(Number(v)) || 0)); },
    get complete() { return $.image('info', this)[0]; },
    get naturalWidth() { return $.image('info', this)[1]; },
    get naturalHeight() { return $.image('info', this)[2]; },
    // A script that sets `src` starts the load, also for an image that is not in the document (`new Image()`).
    get src() { return imageSrc.get.call(this); },
    // The page starts the load when the attribute changes (`attribute_changed` in `node.rs`).
    set src(v) { imageSrc.set.call(this, v); },
    get srcset() { return imageSrcset.get.call(this); },
    set srcset(v) { imageSrcset.set.call(this, v); },
    get sizes() { return imageSizes.get.call(this); },
    set sizes(v) { imageSizes.set.call(this, v); },
    decode() {
      return new Promise((resolve, reject) => {
        const check = () => {
          const [complete, width] = $.image('info', this);
          if (!complete) return false;
          if (width > 0) resolve(); else reject(new DOMException('The image cannot be decoded', 'EncodingError'));
          return true;
        };
        if (check()) return;
        const done = () => { this.removeEventListener('load', done); this.removeEventListener('error', done); check(); };
        this.addEventListener('load', done);
        this.addEventListener('error', done);
      });
    },
    get currentSrc() { return $.image('info', this)[3]; },
  });
  mix(P('HTMLScriptElement'), {
    get text() { return this.textContent; },
    set text(v) { this.textContent = v; },
    get async() { return $.attr(this, 'async') !== null; },
    set async(v) { $.setAttr(this, 'async', v ? '' : null); },
  });
  mix(P('HTMLTitleElement'), { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  mix(P('HTMLTemplateElement'), { get content() { return $.templateContent(this); } });
  mix(P('HTMLCanvasElement'), { getContext() { $.attr(this, 'id'); return null; } });
  const elementConstructor = (name, tag, init) => {
    const C = function (...args) {
      if (!new.target) throw new TypeError(`The constructor ${name} needs 'new'`);
      const el = doc.createElement(tag);
      init(el, ...args);
      return el;
    };
    Object.defineProperty(C, 'name', { value: name });
    C.prototype = P(tag === 'img' ? 'HTMLImageElement' : 'HTMLOptionElement');
    expose(name, C);
  };
  elementConstructor('Image', 'img', (el, width, height) => {
    if (width !== undefined) el.width = width;
    if (height !== undefined) el.height = height;
  });
  elementConstructor('Option', 'option', (el, text, value, defaultSelected, selected) => {
    if (text !== undefined && text !== '') el.textContent = text;
    if (value !== undefined) el.value = value;
    if (defaultSelected) el.defaultSelected = true;
    if (selected) el.selected = true;
  });

  // ---- Location ----

  // The page navigates after the current task (`Page::navigate_with`).
  const go = (url, replace = false) => $.page('navigate', String(url), replace);
  class Location {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    assign(url) { go(url); }
    replace(url) { go(url, true); }
    reload() { $.page('reload'); }
    toString() { return this.href; }
  }
  urlParts.forEach((part, i) => Object.defineProperty(Location.prototype, part, {
    get() { const u = $.url(); return u ? u[i] : i === 0 ? $.documentURL() : ''; },
    set(v) {
      if (part === 'href') return go(v);
      if (part === 'hash') return go(this.href.split('#')[0] + '#' + String(v).replace(/^#/, ''));
      try { const u = new win.URL(this.href); u[part] = v; go(u.href); } catch { $.log('warn', `A script set location.${part}. The page cannot change this part of the URL.`); }
    },
    enumerable: true,
    configurable: true,
  }));
  class History {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get length() { return $.page('historyLength'); }
    get state() { return null; }
    go(delta = 0) { $.page('go', Math.trunc(Number(delta)) || 0); }
    back() { $.page('go', -1); }
    forward() { $.page('go', 1); }
  }
  expose('History', History);
  Object.defineProperty(win, 'history', { value: new History(secret), enumerable: true, configurable: true });
  const location = new Location(secret);
  expose('Location', Location);
  Object.defineProperty(win, 'location', { get() { return location; }, set(v) { go(v); }, enumerable: true, configurable: false });

  // ---- Document ----

  const createEventNames = { event: Event, events: Event, htmlevents: Event, customevent: CustomEvent, uievent: UIEvent, uievents: UIEvent,
    mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, focusevent: FocusEvent };
  mix(P('Document'), {
    get defaultView() { return win; },
    get location() { return location; },
    set location(v) { go(v); },
    get URL() { return location.href; },
    get documentURI() { return location.href; },
    get domain() { return location.hostname; },
    get referrer() { return ''; },
    get characterSet() { return 'UTF-8'; },
    get charset() { return 'UTF-8'; },
    get inputEncoding() { return 'UTF-8'; },
    get hidden() { return false; },
    get visibilityState() { return 'visible'; },
    get scrollingElement() { return this.documentElement; },
    hasFocus() { return true; },
    createEvent(name) {
      const C = createEventNames[String(name).toLowerCase()];
      if (!C) fail('NotSupportedError', 'The event interface is not supported');
      return new C('');
    },
    elementFromPoint(x, y) { return $.hitTest(Number(x), Number(y)); },
    open() { return this; },
    close() {},
  });

  // ---- MutationObserver ----

  const observers = new Set();
  let deliveryPending = false;
  let notify, deliver;
  class MutationRecord {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
  }
  class MutationObserver {
    #callback;
    #targets = [];
    #queue = [];
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      this.#callback = callback;
    }
    observe(target, options) {
      node(target);
      const o = options == null ? {} : options;
      const opts = {
        childList: Boolean(o.childList),
        subtree: Boolean(o.subtree),
        attributeOldValue: Boolean(o.attributeOldValue),
        characterDataOldValue: Boolean(o.characterDataOldValue),
        attributeFilter: o.attributeFilter === undefined ? null : [...o.attributeFilter].map(String),
      };
      opts.attributes = o.attributes === undefined ? opts.attributeOldValue || opts.attributeFilter !== null : Boolean(o.attributes);
      opts.characterData = o.characterData === undefined ? opts.characterDataOldValue : Boolean(o.characterData);
      if (!opts.childList && !opts.attributes && !opts.characterData) throw new TypeError('The options observe nothing');
      if (opts.attributeOldValue && !opts.attributes) throw new TypeError('attributeOldValue needs attributes');
      if (opts.characterDataOldValue && !opts.characterData) throw new TypeError('characterDataOldValue needs characterData');
      this.#targets = this.#targets.filter((t) => t.node !== target);
      this.#targets.push({ node: target, opts });
      observers.add(this);
      $.setObserving(true);
    }
    disconnect() {
      this.#targets = [];
      this.#queue = [];
      observers.delete(this);
      $.setObserving(observers.size > 0);
    }
    takeRecords() {
      const q = this.#queue;
      this.#queue = [];
      return q;
    }
    static {
      notify = (type, target, added, removed, prev, next, attributeName, old) => {
        for (const o of observers) {
          let match = false, oldValue = null;
          for (const t of o.#targets) {
            if (t.node !== target && !(t.opts.subtree && contains.call(t.node, target))) continue;
            if (type === 'attributes' && (!t.opts.attributes || (t.opts.attributeFilter && !t.opts.attributeFilter.includes(attributeName)))) continue;
            if (type === 'characterData' && !t.opts.characterData) continue;
            if (type === 'childList' && !t.opts.childList) continue;
            match = true;
            if ((type === 'attributes' && t.opts.attributeOldValue) || (type === 'characterData' && t.opts.characterDataOldValue)) oldValue = old;
          }
          if (!match) continue;
          const record = Object.assign(new MutationRecord(secret), {
            type, target, addedNodes: added, removedNodes: removed, previousSibling: prev, nextSibling: next, attributeName,
            attributeNamespace: null, oldValue,
          });
          o.#queue.push(record);
          if (!deliveryPending) {
            deliveryPending = true;
            Promise.resolve().then(deliver);
          }
        }
      };
      deliver = () => {
        deliveryPending = false;
        for (const o of [...observers]) {
          const q = o.#queue;
          if (q.length === 0) continue;
          o.#queue = [];
          try {
            o.#callback.call(o, q, o);
          } catch (e) {
            report(e);
          }
        }
      };
    }
  }
  expose('MutationObserver', MutationObserver);
  expose('MutationRecord', MutationRecord);
  hooks.mutation = (...args) => notify(...args);

  // ---- Timers and animation frames ----

  const timers = new Map();
  function setTimer(repeat, handler, delay, args) {
    if (typeof handler !== 'function') {
      const source = String(handler);
      handler = () => (0, eval)(source);
    }
    const id = $.setTimer(Number(delay) || 0, repeat);
    timers.set(id, { handler, args, repeat });
    return id;
  }
  const clearTimer = (id) => {
    id = Number(id);
    if (timers.delete(id)) $.clearTimer(id);
  };
  hooks.runTimer = (id) => {
    const t = timers.get(id);
    if (!t) return;
    if (!t.repeat) timers.delete(id);
    try {
      t.handler.apply(win, t.args);
    } catch (e) {
      report(e);
    }
  };
  expose('setTimeout', (handler, delay, ...args) => setTimer(false, handler, delay, args));
  expose('setInterval', (handler, delay, ...args) => setTimer(true, handler, delay, args));
  expose('clearTimeout', clearTimer);
  expose('clearInterval', clearTimer);
  expose('queueMicrotask', (callback) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    Promise.resolve().then(() => {
      try {
        callback();
      } catch (e) {
        report(e);
      }
    });
  });
  let frames = [];
  let nextFrame = 1;
  expose('requestAnimationFrame', (callback) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    const id = nextFrame++;
    frames.push({ id, callback });
    $.requestFrame();
    return id;
  });
  expose('cancelAnimationFrame', (id) => { frames = frames.filter((f) => f.id !== Number(id)); });
  hooks.runFrame = (now) => {
    const list = frames;
    frames = [];
    for (const f of list) {
      try {
        f.callback.call(win, now);
      } catch (e) {
        report(e);
      }
    }
  };

  // ---- Console ----

  const format = (v, depth, seen) => {
    switch (typeof v) {
      case 'string': return depth === 0 ? v : JSON.stringify(v);
      case 'bigint': return `${v}n`;
      case 'symbol': return v.toString();
      case 'function': return `[Function: ${v.name || '(anonymous)'}]`;
      case 'object': break;
      default: return String(v);
    }
    if (v === null) return 'null';
    try {
      if (isNode(v)) {
        if ($.kind(v) === 1) return `<${v.localName}${v.id ? '#' + v.id : ''}${v.className ? '.' + v.className.split(/\s+/).join('.') : ''}>`;
        return $.kind(v) === 3 ? `#text ${JSON.stringify(v.data)}` : v.nodeName;
      }
      if (v instanceof Error) return (depth === 0 && typeof v.stack === 'string' && v.stack) || describe(v);
      if (seen.includes(v)) return '[Circular]';
      if (depth > 2) return Array.isArray(v) ? '[Array]' : '[Object]';
      const inner = [...seen, v];
      if (Array.isArray(v)) return `[${v.map((x) => format(x, depth + 1, inner)).join(', ')}]`;
      const body = Object.keys(v).map((k) => `${k}: ${format(v[k], depth + 1, inner)}`).join(', ');
      const tag = Object.prototype.toString.call(v).slice(8, -1);
      return (tag === 'Object' ? '' : tag + ' ') + (body === '' ? '{}' : `{ ${body} }`);
    } catch {
      return '[object]';
    }
  };
  const line = (args) => {
    args = [...args];
    let out = '';
    if (typeof args[0] === 'string' && /%[sdifoOc]/.test(args[0])) {
      out = args.shift().replace(/%([sdifoOc%])/g, (all, c) => {
        if (c === '%') return '%';
        if (args.length === 0) return all;
        const v = args.shift();
        return c === 's' ? format(v, 0, []) : c === 'd' || c === 'i' ? String(parseInt(v, 10)) : c === 'f' ? String(parseFloat(v)) : c === 'c' ? '' : format(v, 1, []);
      });
      if (args.length > 0) out += ' ';
    }
    return out + args.map((a) => format(a, 0, [])).join(' ');
  };
  const counts = new Map(), clocks = new Map();
  const console = {
    log(...args) { $.log('log', line(args)); },
    info(...args) { $.log('info', line(args)); },
    warn(...args) { $.log('warn', line(args)); },
    error(...args) { $.log('error', line(args)); },
    debug(...args) { $.log('debug', line(args)); },
    trace(...args) { $.log('log', 'Trace' + (args.length > 0 ? ': ' + line(args) : '') + $.stackNow()); },
    dir(v) { $.log('log', format(v, 1, [])); },
    table(v) { $.log('log', format(v, 1, [])); },
    group(...args) { if (args.length > 0) $.log('log', line(args)); },
    groupCollapsed(...args) { if (args.length > 0) $.log('log', line(args)); },
    groupEnd() {},
    clear() {},
    assert(condition, ...args) { if (!condition) $.log('error', 'Assertion failed' + (args.length > 0 ? ': ' + line(args) : '')); },
    count(label = 'default') { const n = (counts.get(label) || 0) + 1; counts.set(label, n); $.log('log', `${label}: ${n}`); },
    countReset(label = 'default') { counts.delete(label); },
    time(label = 'default') { clocks.set(label, $.now()); },
    timeEnd(label = 'default') { if (clocks.has(label)) { $.log('log', `${label}: ${$.now() - clocks.get(label)} ms`); clocks.delete(label); } },
    timeLog(label = 'default') { if (clocks.has(label)) $.log('log', `${label}: ${$.now() - clocks.get(label)} ms`); },
  };
  expose('console', console);

  // ---- Window ----

  expose('btoa', (data) => {
    const out = $.btoa(String(data));
    if (out === null) fail('InvalidCharacterError', 'The string has a character outside of Latin-1');
    return out;
  });
  expose('atob', (data) => {
    const out = $.atob(String(data));
    if (out === null) fail('InvalidCharacterError', 'The string is not valid base64');
    return out;
  });

  // ---- The structured clone algorithm (HTML Standard, section 2.7) ----

  // `serialize` makes a list of records, one for each object, and `deserialize` makes the objects again.
  // A value in a record is a primitive value, `[index]` for an object, or `{ t, v }` for a primitive value that
  // JSON cannot hold. With `text`, the result has only values of JSON: the session history keeps it as text.
  // `transfer` is the list of the objects that move to the new owner: ArrayBuffer objects and message ports.
  const viewTypes = new Set(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
    'Float16Array', 'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array', 'DataView'].filter((name) => typeof win[name] === 'function'));
  const errorTypes = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };
  const boxed = { Boolean, Number, String, BigInt };
  const ports = { is: () => false, move: null };
  // The cross-origin windows of this realm (`cross.js`). A window cannot be cloned.
  const crossWindows = new WeakSet();
  const noClone = (what) => fail('DataCloneError', `${what} cannot be cloned`);
  const serialize = (value, text, transfer) => {
    const list = transfer === undefined || transfer === null ? [] : [...transfer];
    const moving = new Set();
    for (const x of list) {
      const ok = x !== null && typeof x === 'object' && (ports.is(x) || (Object.prototype.toString.call(x) === '[object ArrayBuffer]' && !x.detached));
      if (!ok || moving.has(x) || text) noClone('A value of the transfer list');
      moving.add(x);
    }
    const records = [], ids = new Map();
    const enc = (v) => {
      switch (typeof v) {
        case 'undefined': return { t: 'u' };
        case 'boolean': case 'string': return v;
        case 'number': return Number.isFinite(v) && !Object.is(v, -0) ? v : { t: 'n', v: Object.is(v, -0) ? '-0' : String(v) };
        case 'bigint': return { t: 'b', v: String(v) };
        case 'symbol': return noClone('A symbol');
        case 'function': return noClone('A function');
      }
      if (v === null) return null;
      if (ids.has(v)) return [ids.get(v)];
      if (isNode(v)) return noClone('A node');
      if (crossWindows.has(v)) return noClone('A window');
      const id = records.length;
      const r = [];
      records.push(r);
      ids.set(v, id);
      const tag = Object.prototype.toString.call(v).slice(8, -1);
      const entries = () => Object.keys(v).map((k) => [k, enc(v[k])]);
      switch (tag) {
        case 'Boolean': case 'Number': case 'String': case 'BigInt': r.push('Boxed', enc(boxed[tag].prototype.valueOf.call(v))); break;
        case 'Date': r.push('Date', enc(v.getTime())); break;
        case 'RegExp': r.push('RegExp', v.source, v.flags); break;
        case 'ArrayBuffer':
          if (v.detached) noClone('A detached ArrayBuffer');
          if (text) {
            const bytes = new Uint8Array(v);
            let binary = '';
            for (let k = 0; k < bytes.length; k += 4096) binary += String.fromCharCode.apply(null, bytes.subarray(k, k + 4096));
            r.push('ArrayBuffer', $.btoa(binary));
          } else {
            r.push('ArrayBuffer', moving.has(v) ? v : v.slice(0));
          }
          break;
        case 'Array': r.push('Array', v.length, entries()); break;
        case 'Object': r.push('Object', entries()); break;
        case 'Map': {
          const pairs = [...v];
          r.push('Map', pairs.map(([k, x]) => [enc(k), enc(x)]));
          break;
        }
        case 'Set': {
          const items = [...v];
          r.push('Set', items.map(enc));
          break;
        }
        case 'Error': {
          const name = typeof v.name === 'string' && v.name in errorTypes ? v.name : 'Error';
          const stack = typeof v.stack === 'string' ? v.stack : null;
          r.push('Error', name, typeof v.message === 'string' ? v.message : null, stack, 'cause' in v ? [enc(v.cause)] : null);
          break;
        }
        case 'DOMException': r.push('DOMException', String(v.message), String(v.name)); break;
        default:
          if (viewTypes.has(tag) && ArrayBuffer.isView(v)) {
            if (v.buffer.detached) noClone('A view of a detached ArrayBuffer');
            r.push('View', tag, enc(v.buffer), v.byteOffset, tag === 'DataView' ? v.byteLength : v.length);
          } else if (ports.is(v) && moving.has(v)) {
            r.push('Port', v);
          } else {
            noClone(`An object of the type ${tag}`);
          }
      }
      return [id];
    };
    const root = enc(value);
    // The transfer is the last step: an error before this point leaves each object with its owner.
    const moved = new Map();
    for (const x of moving) moved.set(x, ports.is(x) ? ports.move(x) : x.transfer());
    for (const r of records) {
      if (r[0] === 'Port' || (r[0] === 'ArrayBuffer' && moved.has(r[1]))) r[1] = moved.get(r[1]);
    }
    return { root, records, ports: list.filter(ports.is).map((x) => moved.get(x)) };
  };
  const deserialize = ({ root, records }) => {
    const made = new Array(records.length);
    const dec = (x) => {
      if (x === null || typeof x !== 'object') return x;
      if (!Array.isArray(x)) return x.t === 'u' ? undefined : x.t === 'n' ? Number(x.v) : BigInt(x.v);
      const id = x[0];
      if (id in made) return made[id];
      const r = records[id];
      let out;
      switch (r[0]) {
        case 'Boxed': return (made[id] = Object(dec(r[1])));
        case 'Date': return (made[id] = new Date(dec(r[1])));
        case 'RegExp': return (made[id] = new RegExp(r[1], r[2]));
        case 'ArrayBuffer':
          if (typeof r[1] !== 'string') return (made[id] = r[1]);
          return (made[id] = Uint8Array.from($.atob(r[1]) || '', (c) => c.charCodeAt(0)).buffer);
        case 'Port': return (made[id] = r[1]);
        case 'Array':
          out = made[id] = new Array(r[1]);
          for (const [k, e] of r[2]) Object.defineProperty(out, k, { value: dec(e), writable: true, enumerable: true, configurable: true });
          return out;
        case 'Object':
          out = made[id] = {};
          for (const [k, e] of r[1]) Object.defineProperty(out, k, { value: dec(e), writable: true, enumerable: true, configurable: true });
          return out;
        case 'Map':
          out = made[id] = new Map();
          for (const [k, e] of r[1]) out.set(dec(k), dec(e));
          return out;
        case 'Set':
          out = made[id] = new Set();
          for (const e of r[1]) out.add(dec(e));
          return out;
        case 'Error':
          // The data can come from a document of another origin: only the names of the lists make an object.
          if (!Object.hasOwn(errorTypes, r[1])) break;
          out = made[id] = new errorTypes[r[1]]();
          if (r[2] !== null) Object.defineProperty(out, 'message', { value: r[2], writable: true, enumerable: false, configurable: true });
          if (r[3] !== null) Object.defineProperty(out, 'stack', { value: r[3], writable: true, enumerable: false, configurable: true });
          if (r[4] !== null) Object.defineProperty(out, 'cause', { value: dec(r[4][0]), writable: true, enumerable: false, configurable: true });
          return out;
        case 'DOMException': return (made[id] = new DOMException(r[1], r[2]));
        case 'View': {
          if (!viewTypes.has(r[1])) break;
          const buffer = dec(r[2]);
          if (Object.prototype.toString.call(buffer) !== '[object ArrayBuffer]') break;
          return (made[id] = new win[r[1]](buffer, r[3], r[4]));
        }
      }
      throw new TypeError('The data of a clone is not valid');
    };
    return dec(root);
  };
  expose('structuredClone', (value, options) => deserialize(serialize(value, false, options === undefined || options === null ? undefined : options.transfer)));

  expose('alert', (message = '') => { $.dialog('alert', String(message), ''); });
  expose('confirm', (message = '') => $.dialog('confirm', String(message), ''));
  expose('prompt', (message = '', value = '') => $.dialog('prompt', String(message), String(value)));
  expose('getComputedStyle', (el) => $.collection(el, 'computed'));

  class MediaQueryList extends win.EventTarget {
    #media;
    constructor(key, media) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
      this.#media = media;
    }
    get media() { return this.#media; }
    get matches() { return $.matchMedia(this.#media); }
    addListener(f) { addListener.call(this, 'change', f); }
    removeListener(f) { removeListener.call(this, 'change', f); }
  }
  handlerAccessor(MediaQueryList.prototype, 'change');
  expose('MediaQueryList', MediaQueryList);
  expose('matchMedia', (query) => new MediaQueryList(secret, String(query)));

  expose('performance', {
    now: () => $.now(),
    get timeOrigin() { return Date.now() - $.now(); },
    mark() {},
    measure() {},
    getEntriesByName: () => [],
    getEntriesByType: () => [],
  });
  // The properties are on the object, not on the interface. A page finds the interface with `instanceof`.
  class Navigator {
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  expose('Navigator', Navigator);
  expose('navigator', Object.assign(Object.create(Navigator.prototype), {
    userAgent: 'Mozilla/5.0 (Gloria)', appName: 'Netscape', appVersion: '5.0 (Gloria)', product: 'Gecko', platform: '', vendor: '',
    language: 'en-US', languages: Object.freeze(['en-US', 'en']), onLine: true, cookieEnabled: false, hardwareConcurrency: 1, maxTouchPoints: 0,
  }));
  const scrollArgs = (x, y, base) => {
    if (x !== null && typeof x === 'object') { y = x.top; x = x.left; }
    const v = $.viewport();
    $.scrollTo((base ? v[3] : 0) + (x === undefined ? (base ? 0 : v[3]) : Number(x)), (base ? v[4] : 0) + (y === undefined ? (base ? 0 : v[4]) : Number(y)));
  };
  expose('scrollTo', (x, y) => scrollArgs(x, y, false));
  expose('scroll', (x, y) => scrollArgs(x, y, false));
  expose('scrollBy', (x, y) => scrollArgs(x, y, true));
  expose('focus', () => {});
  expose('blur', () => {});
  expose('close', () => {});
  expose('stop', () => {});
  expose('getSelection', () => null);
  const readOnly = {
    innerWidth: () => $.viewportSize()[0],
    innerHeight: () => $.viewportSize()[1],
    outerWidth: () => $.viewportSize()[0],
    outerHeight: () => $.viewportSize()[1],
    devicePixelRatio: () => $.viewportSize()[2],
    scrollX: () => $.viewport()[3],
    scrollY: () => $.viewport()[4],
    pageXOffset: () => $.viewport()[3],
    pageYOffset: () => $.viewport()[4],
    screenX: () => 0,
    screenY: () => 0,
    length: () => $.frameCount(),
    closed: () => false,
    origin: () => $.ownOrigin(),
    isSecureContext: () => location.protocol === 'https:',
  };
  for (const name of Object.keys(readOnly)) {
    // A script can replace these properties (`[Replaceable]` in WebIDL).
    Object.defineProperty(win, name, {
      get: readOnly[name],
      set(v) { Object.defineProperty(win, name, { value: v, writable: true, enumerable: true, configurable: true }); },
      enumerable: true,
      configurable: true,
    });
  }
  const screenSize = (i) => () => $.viewportSize()[i];
  const screen = { colorDepth: 24, pixelDepth: 24, availLeft: 0, availTop: 0 };
  for (const [name, i] of [['width', 0], ['height', 1], ['availWidth', 0], ['availHeight', 1]]) {
    Object.defineProperty(screen, name, { get: screenSize(i), enumerable: true });
  }
  expose('screen', screen);
  expose('name', '');

  // The values that the other parts of the bindings use (`net.js`).
  hooks.shared = { serialize, deserialize, ports, crossWindows, describe, secret, expose, mix, fail, DOMException, report, setTimer, clearTimer, dispatch, handlerAccessor, isNode, isAborted, follow, location };
  return hooks;
})
