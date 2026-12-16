// The part of the bindings that is JavaScript and that needs a document: the interfaces of the nodes, the events of
// the user interface, the handler attributes, `location`, `history`, and the functions of the window.
// The page evaluates this file one time for each document, after `prelude.js`. A worker does not have it.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares. The file adds `location` to `S`.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const doc = win.document;
  const Event = win.Event;
  const { P, expose, mix, isNode, addListener, removeListener, dispatch, DOMException, fail, report, fill, props, CustomEvent, exposeEvents, secret, handlerAccessor, setTimer, str, usv, num, member, seq, eventType, eventInit, parentOf, connected, localNameOf, nodeNameOf, firstOf, nextOf, previousOf, childNodesOf, childrenOf, parentElementOf, nodeValueOf, dataOf, textOf, setTextOf, listLength, listItem, listArray, tree, trimAscii } = S;
  // A member that writes a public property of `this` needs this check first: without it, a script calls the
  // member with a guarded object (`Object.prototype`) as `this`, and the write goes to the kept copy also.
  // A member of a dictionary of a script with an enumeration type: the value, or `undefined` if it is not present.
  const enumMember = (dict, name, values) => {
    const v = member(dict, name);
    if (v === undefined) return undefined;
    const t = str(v);
    if (!values.includes(t)) throw new TypeError(`'${t}' is not a valid value of ${name}`);
    return t;
  };
  // `preventScroll` of `FocusOptions`. The engine does not use `focusVisible`, but its conversion runs.
  const preventScroll = (options) => { member(options, 'focusVisible'); return !!member(options, 'preventScroll'); };
  const node = (v) => {
    if (!isNode(v)) throw new TypeError('Illegal invocation');
    return v;
  };
  const EP = P('Element');
  const attributesOf = Object.getOwnPropertyDescriptor(EP, 'attributes').get, documentElementOf = Object.getOwnPropertyDescriptor(P('Document'), 'documentElement').get;
  const contains = P('Node').contains;

  // ---- The events of the user interface ----

  const uiF = { view: null, detail: 0 };
  class UIEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, uiF); }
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
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, mouseF); $.setRelated(this, this.#d.relatedTarget); }
    static { props(this, mouseF, (o) => o.#d); related(this); }
    get x() { return this.#d.clientX; }
    get y() { return this.#d.clientY; }
    get pageX() { return this.#d.clientX + $.viewport()[3]; }
    get pageY() { return this.#d.clientY + $.viewport()[4]; }
    get offsetX() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientX - $.rect(t)[7] : this.#d.clientX; }
    get offsetY() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientY - $.rect(t)[8] : this.#d.clientY; }
    get which() { return this.#d.button + 1; }
    getModifierState(key) { return modifier(this, str(key)); }
  }
  const wheelF = { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 };
  class WheelEvent extends MouseEvent {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, wheelF); }
    static { props(this, wheelF, (o) => o.#d); }
  }
  const pointerF = { pointerId: 0, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0, pointerType: '', isPrimary: false };
  class PointerEvent extends MouseEvent {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, pointerF); }
    static { props(this, pointerF, (o) => o.#d); }
  }
  const keyF = { key: '', code: '', location: 0, repeat: false, isComposing: false, ...modF };
  const keyCodes = { Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, PageUp: 33, PageDown: 34, End: 35, Home: 36, Shift: 16, Control: 17, Alt: 18, Meta: 91, Unidentified: 229, Process: 229 };
  class KeyboardEvent extends UIEvent {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, keyF); }
    static { props(this, keyF, (o) => o.#d); }
    get keyCode() { const k = this.#d.key; return keyCodes[k] || (k.length === 1 ? k.toUpperCase().charCodeAt(0) : 0); }
    get which() { return Reflect.get(KeyboardEvent.prototype, 'keyCode', this); }
    get charCode() { return Reflect.get(Event.prototype, 'type', this) === 'keypress' && this.#d.key.length === 1 ? this.#d.key.charCodeAt(0) : 0; }
    getModifierState(key) { return modifier(this, str(key)); }
  }
  const inputF = { data: null, inputType: '', isComposing: false };
  // The target ranges of the events of a text control are empty (Input Events, section 4.1.2). An event of an
  // editing host has the range that the edit changes (`S.setTargetRanges`), and an event of a script has the
  // ranges of its `targetRanges`.
  class InputEvent extends UIEvent {
    #d;
    #ranges;
    // The content of a paste or of a replacement in an editing host, or null.
    #transfer;
    constructor(type, init) {
      super(eventType(arguments.length, type), init);
      this.#d = fill(init, inputF);
      const transfer = member(init, 'dataTransfer');
      if (transfer !== undefined && transfer !== null && !S.isTransfer(transfer)) throw new TypeError('The member dataTransfer is not a DataTransfer');
      this.#transfer = transfer === undefined ? null : transfer;
      const ranges = member(init, 'targetRanges');
      this.#ranges = ranges === undefined ? [] : seq(ranges, S.staticRangeItem);
    }
    static {
      props(this, inputF, (o) => o.#d);
      S.setTargetRanges = (event, ranges) => { event.#ranges = ranges; };
      S.setDataTransfer = (event, transfer) => { event.#transfer = transfer; };
    }
    get dataTransfer() { return this.#transfer; }
    getTargetRanges() { return [...this.#ranges]; }
  }
  // The events of a composition of the input method (UI Events, section 3.8).
  const compositionF = { data: '' };
  class CompositionEvent extends UIEvent {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, compositionF); }
    static { props(this, compositionF, (o) => o.#d); }
  }
  const focusF = { relatedTarget: null };
  class FocusEvent extends UIEvent {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), init); this.#d = fill(init, focusF); $.setRelated(this, this.#d.relatedTarget); }
    static { props(this, focusF, (o) => o.#d); related(this); }
  }
  const submitF = { submitter: null };
  class SubmitEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, submitF); }
    static { props(this, submitF, (o) => o.#d); }
  }
  const transitionF = { propertyName: '', elapsedTime: 0, pseudoElement: '' };
  class TransitionEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, transitionF); }
    static { props(this, transitionF, (o) => o.#d); }
  }
  const currentTarget = Object.getOwnPropertyDescriptor(Event.prototype, 'currentTarget').get;
  // The source of an event can be in a closed shadow tree: a listener gets the element that it can see.
  const exposeSource = (C, get) => Object.defineProperty(C.prototype, 'source', {
    get() { const { source } = get(this); return source === null ? null : $.retarget(source, currentTarget.call(this)); }, enumerable: true, configurable: true,
  });
  S.exposeSource = exposeSource;
  const toggleF = { oldState: '', newState: '', source: null };
  class ToggleEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, toggleF);
      if (this.#d.source !== null && !(isNode(this.#d.source) && $.kind(this.#d.source) === 1)) throw new TypeError('The member source is not an Element');
    }
    static { props(this, toggleF, (o) => o.#d); exposeSource(this, (o) => o.#d); }
  }
  const animationF = { animationName: '', elapsedTime: 0, pseudoElement: '' };
  class AnimationEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, animationF); }
    static { props(this, animationF, (o) => o.#d); }
  }
  exposeEvents({ UIEvent, MouseEvent, WheelEvent, PointerEvent, KeyboardEvent, InputEvent, CompositionEvent, FocusEvent, SubmitEvent, TransitionEvent, AnimationEvent, ToggleEvent });

  // ---- Event handlers (`onclick`) ----

  const elementHandlers = ['abort', 'beforeinput', 'beforematch', 'beforetoggle', 'blur', 'cancel', 'change', 'click', 'close', 'command', 'contextmenu', 'dblclick', 'drag', 'dragend', 'dragenter', 'dragleave', 'dragover', 'dragstart', 'drop', 'error', 'focus', 'focusin', 'focusout', 'formdata',
    'input', 'invalid', 'keydown', 'keypress', 'keyup', 'load', 'mousedown', 'mouseenter', 'mouseleave', 'mousemove', 'mouseout', 'mouseover',
    'mouseup', 'pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'gotpointercapture', 'lostpointercapture', 'reset', 'resize', 'scroll', 'scrollend', 'securitypolicyviolation', 'select', 'submit', 'toggle', 'wheel',
    'transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationiteration', 'animationend', 'animationcancel'];
  const windowHandlers = ['load', 'unload', 'beforeunload', 'resize', 'scroll', 'scrollend', 'error', 'focus', 'blur', 'hashchange', 'popstate', 'pageshow',
    'pagehide', 'message', 'online', 'offline', 'storage', 'beforeprint', 'afterprint'];
  for (const kind of elementHandlers) {
    handlerAccessor(P('HTMLElement'), kind);
    handlerAccessor(P('Document'), kind);
  }
  // The events of the clipboard have no handler at the window (Clipboard API and events).
  for (const kind of ['copy', 'cut', 'paste']) for (const name of ['HTMLElement', 'SVGElement', 'Document']) handlerAccessor(P(name), kind);
  handlerAccessor(P('Document'), 'readystatechange');
  for (const kind of new Set([...elementHandlers, ...windowHandlers, 'unhandledrejection'])) handlerAccessor(win, kind);
  for (const kind of windowHandlers) handlerAccessor(P('HTMLBodyElement'), kind, win);
  // Rust compiles a handler attribute with this function. A syntax error gives `null`.
  hooks.compileHandler = (el, kind, source) => {
    // The `sandbox` attribute of the frame forbids the scripts of the document.
    if ($.scriptsOff()) return null;
    const params = kind === 'error' && $.isHtml(el, 'body') ? 'event, source, lineno, colno, error' : 'event';
    try {
      // The Function constructor makes sure that the text is a function body. Then the text is compiled as a
      // script of the document at the line of the element, so that an error of the handler has that line.
      // `$.functionBody` calls it without the hook for strings that become code: the policy permitted the attribute.
      $.functionBody(Function, params, source);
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
  const attrGet = (name) => Object.getOwnPropertyDescriptor(P('Attr'), name).get;
  const attrNamespace = attrGet('namespaceURI'), attrLocalName = attrGet('localName'), attrValue = attrGet('value');
  const equal = (a, b) => {
    if ($.kind(a) !== $.kind(b)) return false;
    // Two attributes are equal if their namespace, local name, and value are equal (DOM, section 4.4).
    if ($.kind(a) === 2) return attrNamespace.call(a) === attrNamespace.call(b) && attrLocalName.call(a) === attrLocalName.call(b) && attrValue.call(a) === attrValue.call(b);
    if (nodeNameOf(a) !== nodeNameOf(b) || nodeValueOf(a) !== nodeValueOf(b)) return false;
    if ($.kind(a) === 1) {
      // Each attribute of one element has an attribute with the same namespace, local name, and value in the other.
      const x = $.attrList(a), y = $.attrList(b);
      if (x.length !== y.length) return false;
      for (let i = 0; i < x.length; i += 3) {
        let found = false;
        for (let j = 0; j < y.length && !found; j += 3) found = x[i] === y[j] && x[i + 1] === y[j + 1] && x[i + 2] === y[j + 2];
        if (!found) return false;
      }
    }
    const x = listArray(childNodesOf(a)), y = listArray(childNodesOf(b));
    if (x.length !== y.length) return false;
    for (let i = 0; i < x.length; i++) if (!equal(x[i], y[i])) return false;
    return true;
  };
  mix(Node.prototype, {
    isEqualNode(other) { node(this); return isNode(other) && equal(this, other); },
    get baseURI() { node(this); const u = $.url(''); return u ? u[0] : $.documentURL(); },
  });

  // The arguments of `append` and of the functions like it: a node, or the text of a value of a script. The
  // conversions come first, before the function reads or changes the tree.
  const texts = (items) => items.map((v) => (isNode(v) ? v : str(v)));
  // Makes one node from the converted arguments.
  const toNode = (items) => {
    const one = (v) => (isNode(v) ? v : doc.createTextNode(v));
    if (items.length === 1) return one(items[0]);
    const f = doc.createDocumentFragment();
    for (const v of items) $.insert(f, one(v), null);
    return f;
  };
  const parentNode = {
    append(...nodes) { node(this); $.insert(this, toNode(texts(nodes)), null); },
    prepend(...nodes) { node(this); $.insert(this, toNode(texts(nodes)), firstOf(this)); },
    replaceChildren(...nodes) {
      node(this);
      const n = toNode(texts(nodes));
      for (const c of listArray(childNodesOf(node(this)))) $.remove(c);
      $.insert(this, n, null);
    },
  };
  for (const name of ['Document', 'DocumentFragment', 'Element']) mix(P(name), parentNode);
  const childNode = {
    before(...nodes) {
      node(this);
      nodes = texts(nodes);
      const parent = parentOf(this);
      if (!parent) return;
      let prev = previousOf(this);
      while (prev && nodes.includes(prev)) prev = previousOf(prev);
      const n = toNode(nodes);
      $.insert(parent, n, prev ? nextOf(prev) : firstOf(parent));
    },
    after(...nodes) {
      node(this);
      nodes = texts(nodes);
      const parent = parentOf(this);
      if (!parent) return;
      let next = nextOf(this);
      while (next && nodes.includes(next)) next = nextOf(next);
      $.insert(parent, toNode(nodes), next);
    },
    replaceWith(...nodes) {
      node(this);
      nodes = texts(nodes);
      const parent = parentOf(this);
      if (!parent) return;
      let next = nextOf(this);
      while (next && nodes.includes(next)) next = nextOf(next);
      const n = toNode(nodes);
      if (parentOf(this) === parent) tree.replaceChild(parent, n, this);
      else $.insert(parent, n, next);
    },
    remove() { if (parentOf(node(this))) $.remove(this); },
  };
  for (const name of ['Element', 'CharacterData', 'DocumentType']) mix(P(name), childNode);

  // ---- CharacterData ----

  const units = (v) => num(v) >>> 0;
  mix(P('CharacterData'), {
    get length() { return dataOf(this).length; },
    substringData(offset, count) {
      offset = units(offset);
      count = units(count);
      const d = dataOf(this);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      return d.substring(offset, offset + count);
    },
    appendData(text) { P('CharacterData').replaceData.call(this, dataOf(node(this)).length, 0, text); },
    insertData(offset, text) { P('CharacterData').replaceData.call(this, offset, 0, text); },
    deleteData(offset, count) { P('CharacterData').replaceData.call(this, offset, count, ''); },
    replaceData(offset, count, text) {
      node(this);
      offset = units(offset);
      count = units(count);
      text = str(text);
      const d = dataOf(this);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      $.editData(this, d.substring(0, offset) + text + d.substring(offset + count), offset, count);
    },
  });
  mix(P('Text'), {
    get wholeText() {
      let first = node(this);
      while (previousOf(first) && $.kind(previousOf(first)) === 3) first = previousOf(first);
      let text = '';
      for (let n = first; n && $.kind(n) === 3; n = nextOf(n)) text += dataOf(n);
      return text;
    },
    splitText(offset) {
      node(this);
      offset = units(offset);
      const d = dataOf(this);
      if (offset > d.length) fail('IndexSizeError', 'The offset is larger than the length of the data');
      const rest = doc.createTextNode(d.substring(offset));
      if (parentOf(this)) {
        $.insert(parentOf(this), rest, nextOf(this));
        $.splitRanges(this, offset, rest);
      }
      $.editData(this, d.substring(0, offset), offset, d.length - offset);
      return rest;
    },
  });

  // ---- Collections ----

  // A collection is an object that a script holds: the bindings read it with `S.listLength` and `S.listItem`.
  function* items(list) {
    for (let i = 0; i < listLength(list); i++) yield listItem(list, i);
  }
  function* entries(list) {
    for (let i = 0; i < listLength(list); i++) yield [i, listItem(list, i)];
  }
  function* keys(list) {
    for (let i = 0; i < listLength(list); i++) yield i;
  }
  const iterable = {
    values() { $.owner(this, 'list'); return items(this); },
    entries() { $.owner(this, 'list'); return entries(this); },
    keys() { $.owner(this, 'list'); return keys(this); },
    forEach(callback, thisArg) {
      $.owner(this, 'list');
      for (let i = 0; i < listLength(this); i++) Reflect.apply(callback, thisArg, [listItem(this, i), i, this]);
    },
  };
  for (const name of ['NodeList', 'DOMTokenList']) {
    mix(P(name), iterable);
    Object.defineProperty(P(name), Symbol.iterator, { value: P(name).values, writable: true, configurable: true });
  }
  for (const name of ['HTMLCollection', 'NamedNodeMap', 'CSSStyleDeclaration', 'CSSRuleList']) {
    Object.defineProperty(P(name), Symbol.iterator, { value: iterable.values, writable: true, configurable: true });
  }

  const tokensOf = (list) => {
    const el = $.owner(list, 'tokens');
    const attr = $.owner(list, 'tokensAttr');
    const text = $.attr(el, attr) || '';
    return { el, attr, set: new Set(text.split(/[\t\n\f\r ]+/).filter((t) => t !== '')) };
  };
  // A token that `str` converted. A function converts each argument before it checks the first one.
  const token = (t) => {
    if (t === '') fail('SyntaxError', 'The token is empty');
    if (/[\t\n\f\r ]/.test(t)) fail('InvalidCharacterError', 'The token contains white space');
    return t;
  };
  const writeTokens = (t) => $.setAttr(t.el, t.attr, [...t.set].join(' '));
  mix(P('DOMTokenList'), {
    contains(name) { $.owner(this, 'tokens'); name = str(name); return tokensOf(this).set.has(name); },
    add(...names) {
      $.owner(this, 'tokens');
      const list = names.map(str);
      list.forEach(token);
      const t = tokensOf(this);
      for (const n of list) t.set.add(n);
      writeTokens(t);
    },
    remove(...names) {
      $.owner(this, 'tokens');
      const list = names.map(str);
      list.forEach(token);
      const t = tokensOf(this);
      for (const n of list) t.set.delete(n);
      writeTokens(t);
    },
    toggle(name, force) {
      $.owner(this, 'tokens');
      name = token(str(name));
      const t = tokensOf(this);
      const on = force === undefined ? !t.set.has(name) : Boolean(force);
      if (on === t.set.has(name)) return on;
      if (on) t.set.add(name); else t.set.delete(name);
      writeTokens(t);
      return on;
    },
    replace(old, name) {
      $.owner(this, 'tokens');
      old = str(old);
      name = str(name);
      token(old);
      token(name);
      const t = tokensOf(this);
      if (!t.set.has(old)) return false;
      t.set = new Set([...t.set].map((x) => (x === old ? name : x)));
      writeTokens(t);
      return true;
    },
    supports() { $.owner(this, 'tokens'); return true; },
    get value() { const t = tokensOf(this); return $.attr(t.el, t.attr) || ''; },
    set value(v) { $.owner(this, 'tokens'); v = str(v); const t = tokensOf(this); $.setAttr(t.el, t.attr, v); },
    toString() { const t = tokensOf(this); return $.attr(t.el, t.attr) || ''; },
  });

  // ---- Geometry ----

  let setRect;
  class DOMRectReadOnly {
    #r;
    constructor(x = 0, y = 0, width = 0, height = 0) { this.#r = [num(x), num(y), num(width), num(height)]; }
    get x() { return this.#r[0]; }
    get y() { return this.#r[1]; }
    get width() { return this.#r[2]; }
    get height() { return this.#r[3]; }
    get top() { return Math.min(this.#r[1], this.#r[1] + this.#r[3]); }
    get bottom() { return Math.max(this.#r[1], this.#r[1] + this.#r[3]); }
    get left() { return Math.min(this.#r[0], this.#r[0] + this.#r[2]); }
    get right() { return Math.max(this.#r[0], this.#r[0] + this.#r[2]); }
    // Web IDL, the default `toJSON`: the getters of the interface, also if the object has own properties.
    toJSON() { const out = {}; for (const k of ['x', 'y', 'width', 'height', 'top', 'right', 'bottom', 'left']) out[k] = Reflect.get(DOMRectReadOnly.prototype, k, this); return out; }
    static fromRect(r) {
      // The members of `DOMRectInit`, in the order of Web IDL.
      const height = num(member(r, 'height') ?? 0), width = num(member(r, 'width') ?? 0), x = num(member(r, 'x') ?? 0), y = num(member(r, 'y') ?? 0);
      return new this(x, y, width, height);
    }
    static { setRect = (o, i, v) => { o.#r[i] = num(v); }; }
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
  // The rectangles of a list of `$.rects` or of `$.textRects`: four numbers for each one.
  S.rectList = (list) => {
    const out = [];
    for (let i = 0; i < list.length; i += 4) out.push(new DOMRect(list[i], list[i + 1], list[i + 2], list[i + 3]));
    return out;
  };

  const computed = (el, name) => $.collection(el, 'computed').getPropertyValue(name);
  const px = (el, name) => parseFloat(computed(el, name)) || 0;
  const isRoot = (el) => el === doc.documentElement;
  const isViewportElement = (el) => el === doc.documentElement || el === doc.body;
  // `r` is the result of `$.rect(el)`. An element without a box has no offset parent.
  const offsetParent = (el, r) => {
    if (r[6] === 0 || el === doc.body || isRoot(el)) return null;
    let p = parentElementOf(el);
    // A box with a transform or with a filter contains the fixed boxes in it. The viewport is not an offset parent.
    if (computed(el, 'position') === 'fixed') {
      while (p && !$.containsFixed(p)) p = parentElementOf(p);
      return p;
    }
    while (p && p !== doc.body && computed(p, 'position') === 'static' && !$.containsFixed(p) && !['td', 'th', 'table'].includes(localNameOf(p))) p = parentElementOf(p);
    return p;
  };
  // The distance from the edge of the padding box of the offset parent, in the lengths of the element: `r[11]` is the
  // zoom of the element.
  const offsetOf = (el, i, border) => {
    const r = $.rect(el), p = offsetParent(el, r);
    if (p === null) return Math.round(r[i] / (r[11] || 1));
    const q = $.rect(p);
    return Math.round((r[i] - q[i] - px(p, border) * (q[11] || 1)) / r[11]);
  };
  // The arguments of `scrollTo` and of the functions like it: two numbers, or `ScrollToOptions`. A member that
  // is not there stays `undefined`.
  // The place and the behavior of the arguments of a scroll function: 0 for `auto`, 1 for `instant`, 2 for `smooth`.
  const BEHAVIORS = ['auto', 'instant', 'smooth'];
  const scrollPoint = (x, y) => {
    if (x !== null && typeof x === 'object') {
      const o = x, behavior = enumMember(o, 'behavior', BEHAVIORS);
      x = member(o, 'left');
      x = x === undefined ? undefined : num(x);
      y = member(o, 'top');
      return [x, y === undefined ? undefined : num(y), behavior === undefined ? 0 : BEHAVIORS.indexOf(behavior)];
    }
    return [x === undefined ? undefined : num(x), y === undefined ? undefined : num(y), 0];
  };
  // `el` is null for the viewport.
  const scrollTarget = (el, [x, y, behavior], by) => {
    const viewport = el === null || isViewportElement(el);
    const [left, top] = viewport ? $.viewport().slice(3, 5) : $.scroll(el);
    x = x === undefined ? left : by ? left + x : x;
    y = y === undefined ? top : by ? top + y : y;
    if (viewport) $.scrollTo(x, y, behavior, by); else $.setScroll(el, x, y, behavior, by);
  };
  // The size and the sides of an inline box are zero.
  const clientSize = (el, i) => {
    if (isRoot(el)) return $.viewport()[i];
    const r = $.rect(el);
    if (r[6] !== 1) return 0;
    const sides = i === 0 ? ['border-left-width', 'border-right-width'] : ['border-top-width', 'border-bottom-width'];
    return Math.max(0, Math.round(r[2 + i] - px(el, sides[0]) - px(el, sides[1]) - r[12 + i]));
  };
  mix(EP, {
    getBoundingClientRect() { const r = $.rect(this); return new DOMRect(r[7], r[8], r[9], r[10]); },
    getClientRects() { return S.rectList($.rects(this)); },
    get clientWidth() { return clientSize(this, 0); },
    get clientHeight() { return clientSize(this, 1); },
    get clientLeft() { const r = $.rect(this); return r[6] !== 1 ? 0 : Math.round(px(this, 'border-left-width') + r[14]); },
    get clientTop() { return $.rect(this)[6] !== 1 ? 0 : Math.round(px(this, 'border-top-width')); },
    // The size of the scrollable overflow: the client size and the part of the content that is not in it.
    get scrollWidth() { return isRoot(this) ? $.viewport()[5] : clientSize(this, 0) + Math.round($.scrollArea(this)[0]); },
    get scrollHeight() { return isRoot(this) ? $.viewport()[6] : clientSize(this, 1) + Math.round($.scrollArea(this)[1]); },
    get scrollLeft() { return isViewportElement(this) ? $.viewport()[3] : $.scroll(this)[0]; },
    set scrollLeft(v) { v = num(v); if (isViewportElement(this)) $.scrollTo(v, $.viewport()[4]); else $.setScroll(this, v, $.scroll(this)[1]); },
    get scrollTop() { return isViewportElement(this) ? $.viewport()[4] : $.scroll(this)[1]; },
    set scrollTop(v) { v = num(v); if (isViewportElement(this)) $.scrollTo($.viewport()[3], v); else $.setScroll(this, $.scroll(this)[0], v); },
    scrollIntoView(arg) {
      let behavior = 0;
      // `(boolean or ScrollIntoViewOptions)`. The engine scrolls the start of the element to the start of the view.
      if (arg !== null && (typeof arg === 'object' || typeof arg === 'function')) {
        const b = enumMember(arg, 'behavior', BEHAVIORS);
        if (b !== undefined) behavior = BEHAVIORS.indexOf(b);
        enumMember(arg, 'container', ['all', 'nearest']);
      }
      // `true` and no argument: the top edge. `false`: the bottom edge. The default of the inline axis is `nearest`.
      let block = arg === false ? 2 : 0, inline = 3;
      if (arg !== null && (typeof arg === 'object' || typeof arg === 'function')) {
        const names = ['start', 'center', 'end', 'nearest'];
        const b = enumMember(arg, 'block', names), i = enumMember(arg, 'inline', names);
        if (b !== undefined) block = names.indexOf(b);
        if (i !== undefined) inline = names.indexOf(i);
      }
      $.scrollIntoView(this, block, inline, behavior);
    },
    checkVisibility(options) {
      // The members of the dictionary in lexicographical order. `contentVisibilityAuto` changes nothing: the engine
      // always lays out the content of `content-visibility: auto`.
      const opacity = !!member(options, 'checkOpacity'), visibility = !!member(options, 'checkVisibilityCSS');
      member(options, 'contentVisibilityAuto');
      const opacityToo = !!member(options, 'opacityProperty'), visibilityToo = !!member(options, 'visibilityProperty');
      return $.checkVisibility(this, opacity || opacityToo, visibility || visibilityToo);
    },
    scroll(x, y) { scrollTarget(this, scrollPoint(x, y), false); },
    scrollTo(x, y) { scrollTarget(this, scrollPoint(x, y), false); },
    scrollBy(x, y) { scrollTarget(this, scrollPoint(x, y), true); },
  });
  mix(P('HTMLElement'), {
    get offsetParent() { return offsetParent(this, $.rect(this)); },
    get offsetWidth() { return Math.round($.rect(this)[2]); },
    get offsetHeight() { return Math.round($.rect(this)[3]); },
    get offsetLeft() { return offsetOf(this, 4, 'border-left-width'); },
    get offsetTop() { return offsetOf(this, 5, 'border-top-width'); },
  });

  // ---- Element ----

  // `where` is a string that the caller converted.
  const adjacent = (el, where, n) => {
    switch (asciiLower(where)) {
      case 'beforebegin': if (parentOf(el)) $.insert(parentOf(el), n, el); else return false; break;
      case 'afterbegin': $.insert(el, n, firstOf(el)); break;
      case 'beforeend': $.insert(el, n, null); break;
      case 'afterend': if (parentOf(el)) $.insert(parentOf(el), n, nextOf(el)); else return false; break;
      default: fail('SyntaxError', 'The position is not valid');
    }
    return true;
  };
  mix(EP, {
    insertAdjacentElement(where, el) {
      $.attr(this, 'id');
      where = str(where);
      if (!isNode(el) || $.kind(el) !== 1) throw new TypeError('The argument is not an Element');
      return adjacent(this, where, el) ? el : null;
    },
    insertAdjacentText(where, text) { $.attr(this, 'id'); where = str(where); text = str(text); adjacent(this, where, doc.createTextNode(text)); },
    insertAdjacentHTML(where, text) {
      $.attr(this, 'id');
      const w = asciiLower(str(where));
      text = str(text);
      let context = this;
      if (w === 'beforebegin' || w === 'afterend') {
        context = parentOf(this);
        if (!context || $.kind(context) === 9) fail('NoModificationAllowedError', 'The element has no parent element');
      }
      adjacent(this, w, $.parseFragment(context, text));
    },
    getAttributeNode(name) { name = str(name); return P('NamedNodeMap').getNamedItem.call(attributesOf.call(this), name); },
  });

  // ---- Reflected attributes ----

  // The rules for parsing integers, non-negative integers, and floating-point number values (HTML, 2.3.4) of
  // `crate::microsyntax`: the number, or null for an error or for no attribute.
  const integer = (text) => (text === null ? null : $.parseNumber(text, 0));
  const nonNegative = (text) => (text === null ? null : $.parseNumber(text, 1));
  const floatValue = (text) => (text === null ? null : $.parseNumber(text, 2));
  // The largest value of a reflected `long` and `unsigned long` (HTML, 2.6.1).
  const MAX = 2147483647;
  // A `double` of Web IDL: an infinity or NaN is a TypeError.
  const finite = S.finite = (v) => {
    v = num(v);
    if (!Number.isFinite(v)) throw new TypeError('The value is not a finite number');
    return v;
  };
  // ASCII lowercase: `toLowerCase` maps more characters (the Kelvin sign gives `k`).
  const asciiLower = (s) => s.replace(/[A-Z]+/g, (c) => c.toLowerCase());
  const reflectors = {
    str: (attr) => ({ get() { return $.attr(this, attr) ?? ''; }, set(v) { $.setAttr(this, attr, str(v)); } }),
    bool: (attr) => ({ get() { return $.attr(this, attr) !== null; }, set(v) { $.setAttr(this, attr, v ? '' : null); } }),
    // A `long` (HTML, 2.6.1): an integer in the range of `long`, else the default. Web IDL converts the value of an
    // assignment with ToInt32.
    long: (attr, dflt = 0) => ({
      get() { const n = integer($.attr(this, attr)); return n !== null && n >= -MAX - 1 && n <= MAX ? n : dflt; },
      set(v) { $.setAttr(this, attr, String(num(v) | 0)); },
    }),
    // A `long` limited to only non-negative numbers: -1 without a default. An assignment of a negative value throws.
    nonNegLong: (attr, dflt = -1) => ({
      get() { const n = nonNegative($.attr(this, attr)); return n !== null && n <= MAX ? n : dflt; },
      set(v) {
        v = num(v) | 0;
        if (v < 0) fail('IndexSizeError', `The value of ${attr} is negative`);
        $.setAttr(this, attr, String(v));
      },
    }),
    // An `unsigned long` limited to only positive numbers: a value from 1 to 2147483647, else the default. An
    // assignment of 0 throws, but not with fallback: then it sets the default.
    positive: (attr, dflt = 1, fallback = false) => ({
      get() { const n = nonNegative($.attr(this, attr)); return n !== null && n >= 1 && n <= MAX ? n : dflt; },
      set(v) {
        v = num(v) >>> 0;
        if (v === 0 && !fallback) fail('IndexSizeError', `The value of ${attr} is 0`);
        $.setAttr(this, attr, String(v >= 1 && v <= MAX ? v : dflt));
      },
    }),
    url: (attr) => ({
      get() { const a = $.attr(this, attr); if (a === null) return ''; const u = $.url(a); return u ? u[0] : a; },
      set(v) { $.setAttr(this, attr, str(v)); },
    }),
    // An enumerated attribute: the known values, the default for no attribute, and the default for a value that is not known.
    // HTML Standard: the match is ASCII case-insensitive, and the value is not trimmed (`forms::input_type` of Rust).
    enum: (attr, values, missing, invalid = missing) => ({
      get() { const a = $.attr(this, attr); if (a === null) return missing; const l = asciiLower(a); return values.includes(l) ? l : invalid; },
      set(v) { $.setAttr(this, attr, str(v)); },
    }),
    // A CORS settings attribute (HTML, 2.5.4): null for no attribute, and `anonymous` for an empty or unknown value.
    // An assignment of null removes the attribute.
    cors: (attr) => ({
      get() { const a = $.attr(this, attr); if (a === null) return null; const l = asciiLower(a); return l === 'use-credentials' ? l : 'anonymous'; },
      set(v) { $.setAttr(this, attr, v === null ? null : str(v)); },
    }),
    // A string or null: null for no attribute. An assignment of null removes the attribute.
    maybe: (attr) => ({ get() { return $.attr(this, attr); }, set(v) { $.setAttr(this, attr, v === null || v === undefined ? null : str(v)); } }),
    // A string with `[LegacyNullToEmptyString]`: an assignment of null sets the empty string.
    nstr: (attr) => ({ get() { return $.attr(this, attr) ?? ''; }, set(v) { $.setAttr(this, attr, v === null ? '' : str(v)); } }),
    // An `unsigned long` (HTML, 2.6.1): a value that is not a non-negative integer or that is larger than 2147483647
    // gives the default. An assignment of such a value sets the default.
    uint: (attr, dflt = 0) => ({
      get() { const n = nonNegative($.attr(this, attr)); return n === null || n > MAX ? dflt : n; },
      set(v) { v = num(v) >>> 0; $.setAttr(this, attr, String(v > MAX ? dflt : v)); },
    }),
    // An `unsigned long` that is clamped to the range [lo, hi]. An assignment keeps the range 0 to 2147483647.
    clamped: (attr, dflt, lo, hi) => ({
      get() { const n = nonNegative($.attr(this, attr)); return n === null ? dflt : n < lo ? lo : n > hi ? hi : n; },
      set(v) { v = num(v) >>> 0; $.setAttr(this, attr, String(v > MAX ? dflt : v)); },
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
  reflect('HTMLElement', { title: 'str', lang: 'str', dir: 'str', inert: 'bool', autofocus: 'bool', accessKey: 'str', translate: 'str' });
  // Without the attribute, an image with a source and a link with a URL are draggable.
  mix(P('HTMLElement'), {
    get hidden() {
      const v = $.attr(this, 'hidden');
      return v !== null && (asciiLower(v) === 'until-found' ? 'until-found' : true);
    },
    // The type is (boolean or unrestricted double or DOMString)?.
    set hidden(v) {
      if (v !== null && v !== undefined && typeof v !== 'boolean' && typeof v !== 'number') v = str(v);
      $.setAttr(this, 'hidden', !v ? null : typeof v === 'string' && asciiLower(v) === 'until-found' ? 'until-found' : '');
    },
    get draggable() {
      const v = asciiLower($.attr(this, 'draggable') ?? '');
      if (v === 'true' || v === 'false') return v === 'true';
      return ($.isHtml(this, 'a') && $.attr(this, 'href') !== null) || ($.isHtml(this, 'img') && $.attr(this, 'src') !== null);
    },
    set draggable(v) { $.setAttr(this, 'draggable', v ? 'true' : 'false'); },
  });
  const referrerPolicy = ['enum', 'referrerpolicy', ['no-referrer', 'no-referrer-when-downgrade', 'same-origin', 'origin', 'strict-origin', 'origin-when-cross-origin', 'strict-origin-when-cross-origin', 'unsafe-url'], ''];
  reflect('HTMLAnchorElement', { referrerPolicy, href: 'url', target: 'str', rel: 'str', download: 'str', hreflang: 'str', type: 'str', name: 'str' });
  reflect('HTMLAreaElement', { referrerPolicy, href: 'url', target: 'str', rel: 'str', download: 'str', alt: 'str', coords: 'str', shape: 'str' });
  reflect('HTMLBaseElement', { href: 'url', target: 'str' });
  reflect('HTMLButtonElement', { type: ['enum', 'type', ['submit', 'reset', 'button'], 'submit'], name: 'str', value: 'str', disabled: 'bool', autofocus: 'bool' });
  reflect('HTMLFieldSetElement', { disabled: 'bool', name: 'str' });
  reflect('HTMLFormElement', {
    action: 'url', method: ['enum', 'method', ['get', 'post', 'dialog'], 'get'], name: 'str', target: 'str', acceptCharset: ['str', 'accept-charset'],
    enctype: ['enum', 'enctype', ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'], 'application/x-www-form-urlencoded'],
    noValidate: 'bool', autocomplete: ['enum', 'autocomplete', ['on', 'off'], 'on'],
  });
  reflect('HTMLIFrameElement', { referrerPolicy, src: 'url', name: 'str', width: 'str', height: 'str', srcdoc: 'str', allow: 'str', allowFullscreen: ['bool', 'allowfullscreen'] });
  mix(P('HTMLIFrameElement'), { get sandbox() { return $.collection(this, 'sandbox'); }, set sandbox(v) { $.setAttr(this, 'sandbox', str(v)); } });
  reflect('HTMLImageElement', { referrerPolicy, name: 'str', src: 'url', alt: 'str', srcset: 'str', sizes: 'str', loading: ['enum', 'loading', ['lazy', 'eager'], 'eager'],
    decoding: ['enum', 'decoding', ['sync', 'async', 'auto'], 'auto'], useMap: 'str', isMap: 'bool', crossOrigin: 'cors', hspace: 'uint', vspace: 'uint',
    border: 'nstr' });
  reflect('HTMLInputElement', {
    type: ['enum', 'type', inputTypes, 'text'], name: 'str', defaultValue: ['str', 'value'], defaultChecked: ['bool', 'checked'], disabled: 'bool',
    readOnly: 'bool', required: 'bool', placeholder: 'str', maxLength: ['nonNegLong', 'maxlength'], minLength: ['nonNegLong', 'minlength'], min: 'str',
    max: 'str', step: 'str', pattern: 'str', autocomplete: 'str', autofocus: 'bool', multiple: 'bool', size: ['positive', 'size', 20], src: 'url',
    alt: 'str', accept: 'str', capture: 'str', webkitdirectory: 'bool', inputMode: 'str', formAction: 'url', formMethod: 'str', formNoValidate: 'bool',
  });
  reflect('HTMLLabelElement', { htmlFor: ['str', 'for'] });
  reflect('HTMLLIElement', { value: 'long' });
  reflect('HTMLLinkElement', { referrerPolicy, href: 'url', rel: 'str', type: 'str', media: 'str', hreflang: 'str', as: 'str', crossOrigin: 'cors', disabled: 'bool' });
  reflect('HTMLMetaElement', { name: 'str', content: 'str', httpEquiv: ['str', 'http-equiv'], media: 'str' });
  reflect('HTMLOListElement', { start: ['long', 'start', 1], reversed: 'bool', type: 'str' });
  reflect('HTMLOptGroupElement', { disabled: 'bool', label: 'str' });
  reflect('HTMLOptionElement', { disabled: 'bool', defaultSelected: ['bool', 'selected'] });
  reflect('HTMLScriptElement', { referrerPolicy, src: 'url', type: 'str', defer: 'bool', noModule: 'bool', charset: 'str', crossOrigin: 'cors', integrity: 'str' });
  reflect('HTMLSelectElement', { name: 'str', disabled: 'bool', multiple: 'bool', required: 'bool', size: 'uint', autofocus: 'bool' });
  reflect('HTMLStyleElement', { media: 'str', type: 'str' });
  reflect('HTMLTableCellElement', { colSpan: ['clamped', 'colspan', 1, 1, 1000], rowSpan: ['clamped', 'rowspan', 1, 0, 65534], headers: 'str', scope: 'str' });
  reflect('HTMLTextAreaElement', {
    name: 'str', disabled: 'bool', readOnly: 'bool', required: 'bool', placeholder: 'str', rows: ['positive', 'rows', 2, true], cols: ['positive', 'cols', 20, true],
    maxLength: ['nonNegLong', 'maxlength'], minLength: ['nonNegLong', 'minlength'], wrap: 'str', autofocus: 'bool',
  });
  reflect('HTMLDataElement', { value: 'str' });
  reflect('HTMLDirectoryElement', { compact: 'bool' });
  reflect('HTMLDListElement', { compact: 'bool' });
  reflect('HTMLEmbedElement', { src: 'url', type: 'str', width: 'str', height: 'str', align: 'str', name: 'str' });
  reflect('HTMLFontElement', { color: 'nstr', face: 'str', size: 'str' });
  reflect('HTMLFrameSetElement', { cols: 'str', rows: 'str' });
  reflect('HTMLLegendElement', { align: 'str' });
  reflect('HTMLMapElement', { name: 'str' });
  reflect('HTMLMenuElement', { compact: 'bool' });
  reflect('HTMLModElement', { cite: 'url', dateTime: ['str', 'datetime'] });
  reflect('HTMLObjectElement', {
    data: 'url', type: 'str', name: 'str', useMap: 'str', width: 'str', height: 'str', align: 'str', archive: 'str', code: 'str', declare: 'bool',
    hspace: 'uint', standby: 'str', vspace: 'uint', codeBase: ['url', 'codebase'], codeType: ['str', 'codetype'], border: 'nstr',
  });
  reflect('HTMLOutputElement', { name: 'str' });
  reflect('HTMLParamElement', { name: 'str', value: 'str', type: 'str', valueType: ['str', 'valuetype'] });
  reflect('HTMLPreElement', { width: 'long' });
  reflect('HTMLQuoteElement', { cite: 'url' });
  reflect('HTMLSourceElement', { src: 'url', type: 'str', srcset: 'str', sizes: 'str', media: 'str', width: 'uint', height: 'uint' });
  reflect('HTMLTableCaptionElement', { align: 'str' });
  reflect('HTMLTableElement', { border: 'str', width: 'str', cellPadding: ['nstr', 'cellpadding'], cellSpacing: ['nstr', 'cellspacing'] });
  reflect('HTMLTableColElement', { span: ['clamped', 'span', 1, 1, 1000], align: 'str', ch: ['str', 'char'], chOff: ['str', 'charoff'], vAlign: ['str', 'valign'], width: 'str' });
  reflect('HTMLTimeElement', { dateTime: ['str', 'datetime'] });
  reflect('HTMLTrackElement', {
    kind: ['enum', 'kind', ['subtitles', 'captions', 'descriptions', 'chapters', 'metadata'], 'subtitles', 'metadata'], src: 'url', srclang: 'str',
    label: 'str', default: 'bool',
  });

  // ---- HTML elements ----

  const anchorHref = Object.getOwnPropertyDescriptor(P('HTMLAnchorElement'), 'href').get;
  const urlParts = ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  const anchor = {
    get relList() { return $.collection(this, 'rel'); },
    toString() { return anchorHref.call(this); },
  };
  urlParts.slice(1).forEach((part, i) => Object.defineProperty(anchor, part, {
    get() { const u = $.url($.attr(this, 'href') ?? ''); return u && $.attr(this, 'href') !== null ? u[i + 1] : ''; },
    enumerable: true,
    configurable: true,
  }));
  mix(P('HTMLAnchorElement'), anchor);
  mix(P('HTMLAnchorElement'), { get text() { return textOf(this); }, set text(v) { setTextOf(node(this), str(v)); } });
  mix(P('HTMLAreaElement'), anchor);
  mix(P('HTMLLinkElement'), { get relList() { return $.collection(this, 'rel'); } });

  // The `tabIndex` IDL attribute (HTML, 6.6.3) reflects `tabindex` as a `long`. The default is 0 for the elements that
  // are focusable without the attribute, and -1 for the others.
  const tabDefaults = ['a', 'area', 'button', 'frame', 'iframe', 'input', 'object', 'select', 'textarea'];
  const isDetailsSummary = (el) => {
    const p = parentOf(el);
    if (!$.isHtml(el, 'summary') || p === null || !$.isHtml(p, 'details')) return false;
    let c = firstOf(p);
    while (c !== null && !$.isHtml(c, 'summary')) c = nextOf(c);
    return c === el;
  };
  const tabIndexOf = (el) => { const n = integer($.attr(el, 'tabindex')); return n !== null && n >= -MAX - 1 && n <= MAX ? n : null; };
  const setTabIndex = (el, v) => $.setAttr(el, 'tabindex', String(num(v) | 0));
  mix(P('HTMLElement'), {
    get innerText() { return $.innerText(this); },
    set innerText(v) {
      const lines = (v === null ? '' : str(v)).split(/\r\n|\r|\n/);
      const f = doc.createDocumentFragment();
      lines.forEach((line, i) => {
        if (i > 0) $.insert(f, doc.createElement('br'), null);
        if (line !== '') $.insert(f, doc.createTextNode(line), null);
      });
      for (const c of listArray(childNodesOf(this))) $.remove(c);
      $.insert(this, f, null);
    },
    get outerText() { return $.innerText(this); },
    get tabIndex() { return tabIndexOf(this) ?? (tabDefaults.some((name) => $.isHtml(this, name)) || isDetailsSummary(this) || $.editable(this) === 2 ? 0 : -1); },
    set tabIndex(v) { setTabIndex(this, v); },
    focus(options) { $.focus(this, preventScroll(options)); },
    blur() { $.blur(this); },
    click() {
      if ($.attr(this, 'disabled') !== null && ['button', 'input', 'select', 'textarea'].includes(localNameOf(this))) return;
      // The one event of the bindings that is not trusted.
      P('EventTarget').dispatchEvent.call(this, new PointerEvent('click', { __proto__: null, bubbles: true, cancelable: true, composed: true, view: win }));
    },
  });

  // An SVG element has the style, the data attributes, the focus, and the event handlers of an HTML element.
  // `svg.js` has the members of the interfaces of the SVG elements.
  mix(P('SVGElement'), {
    // The SVG `a` element is focusable without the attribute.
    get tabIndex() { return tabIndexOf(this) ?? (localNameOf(this) === 'a' ? 0 : -1); },
    set tabIndex(v) { setTabIndex(this, v); },
    focus(options) { $.focus(this, preventScroll(options)); },
    blur() { $.blur(this); },
    get ownerSVGElement() { $.attr(this, 'id'); const p = parentOf(this); return p !== null && $.kind(p) === 1 ? EP.closest.call(p, 'svg') : null; },
  });
  for (const kind of elementHandlers) handlerAccessor(P('SVGElement'), kind);

  // Tables.
  const indexIn = (list, el) => [...list].indexOf(el);
  const insertAt = (parent, list, index, make) => {
    const i = index === undefined ? -1 : Math.trunc(num(index)) || 0;
    if (i < -1 || i > list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    const el = make();
    $.insert(parent, el, i === -1 || i === list.length ? null : list[i]);
    return el;
  };
  const removeChildNamed = (el, name) => { const c = childNamed(el, name); if (c !== null) $.remove(c); };
  const deleteAt = (list, index) => {
    let i = Math.trunc(num(index)) || 0;
    if (i < -1 || i >= list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    if (i === -1) i = list.length - 1;
    if (i >= 0) $.remove(list[i]);
  };
  const childNamed = (el, name) => listArray(childrenOf(el)).find((c) => localNameOf(c) === name) ?? null;
  const section = (table, name) => {
    let el = childNamed(table, name);
    if (el === null) {
      el = doc.createElement(name);
      // A `thead` goes before the first row group, a `caption` is the first child, and a `tfoot` is the last child.
      const before = name === 'caption' ? firstOf(table) : name === 'thead' ? listArray(childrenOf(table)).find((c) => !['caption', 'colgroup'].includes(localNameOf(c))) ?? null : null;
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
      const el = doc.createElement('tbody'), bodies = $.collection(this, 'tBodies');
      $.insert(this, el, bodies.length === 0 ? null : nextOf(bodies[bodies.length - 1]));
      return el;
    },
    deleteCaption() { removeChildNamed(this, 'caption'); },
    deleteTHead() { removeChildNamed(this, 'thead'); },
    deleteTFoot() { removeChildNamed(this, 'tfoot'); },
    insertRow(index) {
      const i = index === undefined ? -1 : Math.trunc(num(index)) || 0;
      const rows = $.collection(this, 'tableRows');
      if (i < -1 || i > rows.length) fail('IndexSizeError', 'The index is not in the range of the rows');
      const row = doc.createElement('tr');
      if (rows.length === 0) {
        const bodies = $.collection(this, 'tBodies');
        $.insert(bodies.length === 0 ? P('HTMLTableElement').createTBody.call(this) : bodies[bodies.length - 1], row, null);
      } else if (i === -1 || i === rows.length) {
        $.insert(parentOf(rows[rows.length - 1]), row, null);
      } else {
        $.insert(parentOf(rows[i]), row, rows[i]);
      }
      return row;
    },
    deleteRow(index) { deleteAt($.collection(this, 'tableRows'), index); },
  });
  mix(P('HTMLTableSectionElement'), {
    get rows() { return $.collection(this, 'sectionRows'); },
    insertRow(index) { return insertAt(this, $.collection(this, 'sectionRows'), index, () => doc.createElement('tr')); },
    deleteRow(index) { deleteAt($.collection(this, 'sectionRows'), index); },
  });
  const tableOf = (row) => { const p = parentOf(row); return p === null ? null : $.kind(p) === 1 && localNameOf(p) === 'table' ? p : parentOf(p); };
  mix(P('HTMLTableRowElement'), {
    get cells() { return $.collection(this, 'cells'); },
    get rowIndex() { $.attr(this, 'id'); const t = tableOf(this); return t !== null && $.kind(t) === 1 && localNameOf(t) === 'table' ? indexIn($.collection(t, 'tableRows'), this) : -1; },
    get sectionRowIndex() { $.attr(this, 'id'); const p = parentOf(this); return p === null ? -1 : indexIn(listArray(childrenOf(p)).filter((c) => localNameOf(c) === 'tr'), this); },
    insertCell(index) { return insertAt(this, $.collection(this, 'cells'), index, () => doc.createElement('td')); },
    deleteCell(index) { deleteAt($.collection(this, 'cells'), index); },
  });
  mix(P('HTMLTableCellElement'), {
    get cellIndex() { $.attr(this, 'id'); const p = parentOf(this); return p !== null && $.kind(p) === 1 && localNameOf(p) === 'tr' ? indexIn($.collection(p, 'cells'), this) : -1; },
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
        if (now !== list[i + 1]) dispatch.call(list[i], new ToggleEvent('toggle', { __proto__: null, oldState: state(list[i + 1]), newState: state(now) }));
      }
    }, 0, []);
  };

  // `popover.js` has the interface of the `dialog` element.
  Object.assign(S, { reflect, enumMember, ToggleEvent });

  // Form controls.
  const formOwner = { get form() { return $.control(this, 'form'); } };
  // The document or the shadow root that has the node. The labels of a control are in the tree of the control.
  // The functions of the start read the tree: a script can give a node its own `getRootNode` or `control`.
  const getRootNode = P('Node').getRootNode, getElementById = P('Document').getElementById;
  const querySelector = EP.querySelector, querySelectorAll = EP.querySelectorAll;
  const scope = (n) => { const r = getRootNode.call(n); return $.kind(r) === 9 || $.kind(r) === 11 ? r : doc; };
  const LABELABLE = ['button', 'input', 'meter', 'output', 'progress', 'select', 'textarea'];
  // The labeled control of a `label` element.
  const labelControl = (label) => {
    const id = $.attr(label, 'for');
    if (id !== null) {
      const el = getElementById.call(scope(label), id);
      return el && (LABELABLE.some((name) => $.isHtml(el, name)) || $.internals('associated', el)) ? el : null;
    }
    const first = querySelector.call(label, 'button, input:not([type=hidden]), meter, output, progress, select, textarea');
    if (!S.face.defined()) return first;
    // A form-associated custom element is a labelable element too.
    for (const el of querySelectorAll.call(label, '*')) {
      if (el === first || $.internals('associated', el)) return el;
    }
    return null;
  };
  const labels = (el) => listArray(querySelectorAll.call(scope(el), 'label')).filter((l) => labelControl(l) === el);
  // `ElementInternals.labels` (`custom.js`).
  S.labels = labels;
  // The page checks the constraints (`forms::problems`).
  // The type and the value of an `input` element. A script can give an element its own `type` or `value`.
  const inputTypeOf = Object.getOwnPropertyDescriptor(P('HTMLInputElement'), 'type').get;
  const inputType = (el) => inputTypeOf.call(el);
  const inputValue = (el) => {
    switch (inputType(el)) {
      case 'checkbox': case 'radio': return $.attr(el, 'value') ?? 'on';
      case 'hidden': case 'submit': case 'image': case 'reset': case 'button': return $.attr(el, 'value') ?? '';
      case 'file': { const files = $.files(el); return files.length === 0 ? '' : 'C:\\fakepath\\' + S.files.native([files[0]])[0][1]; }
      default: return $.control(el, 'value');
    }
  };
  // The `FileList` of a file control: the same object while the files are the same.
  const fileLists = new WeakMap();
  const filesOf = (el) => {
    const files = $.files(el), list = fileLists.get(el);
    const old = list === undefined ? null : S.files.of(list);
    if (old !== null && old.length === files.length && old.every((f, i) => f === files[i])) return list;
    const made = S.files.list(files);
    fileLists.set(el, made);
    return made;
  };
  // The old list goes away with its files: the budget of the Blob objects gets their bytes back.
  const setFiles = S.setFiles = (el, files) => { fileLists.delete(el); $.setFiles(el, files); };
  // The user selected files with the picker of the host.
  hooks.pickedFiles = (el, files) => { setFiles(el, S.files.native(files.map((f) => S.files.fromHost(...f)))); };
  // `v` is a string that the caller converted.
  const setInputValue = (el, v) => {
    switch (inputType(el)) {
      case 'checkbox': case 'radio': case 'hidden': case 'submit': case 'image': case 'reset': case 'button': $.setAttr(el, 'value', v); break;
      case 'file': if (v !== '') fail('InvalidStateError', 'A script cannot set the value of a file input'); setFiles(el, []); break;
      // The page runs the value sanitization algorithm of the type (`forms::sanitize`).
      default: $.setControl(el, 'value', v);
    }
  };
  const problems = { ValueMissing: 'valueMissing', TypeMismatch: 'typeMismatch', BadInput: 'badInput', TooShort: 'tooShort', TooLong: 'tooLong',
    RangeUnderflow: 'rangeUnderflow', RangeOverflow: 'rangeOverflow', CustomError: 'customError', PatternMismatch: 'patternMismatch',
    StepMismatch: 'stepMismatch' };
  const noFlags = () => ({ valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false,
    rangeOverflow: false, stepMismatch: false, badInput: false, customError: false });
  const check = (el) => {
    const v = noFlags();
    let message = '';
    // The message of the first problem, and the name of each problem.
    const found = $.page('validate', el);
    if (found) {
      message = found[0];
      for (let i = 1; i < found.length; i++) v[problems[found[i]]] = true;
    }
    v.valid = !Object.keys(v).some((k) => v[k]);
    return [Object.freeze(v), message];
  };
  const validity = (el) => check(el)[0];
  const validation = {
    get willValidate() { return $.page('willValidate', this); },
    get validity() { return validity(this); },
    get validationMessage() { return check(this)[1]; },
    setCustomValidity(message) { $.setControl(this, 'customValidity', str(message)); },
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
  const buttonType = Object.getOwnPropertyDescriptor(P('HTMLButtonElement'), 'type').get;
  // The submitter of `requestSubmit` and of the constructor of `FormData`: a submit button of the form, or null.
  const checkSubmitter = S.checkSubmitter = (form, submitter) => {
    if (submitter === null) return;
    const button = isNode(submitter) && ($.isHtml(submitter, 'button') ? buttonType.call(submitter) === 'submit' : $.isHtml(submitter, 'input') && ['submit', 'image'].includes(inputType(submitter)));
    if (!button) throw new TypeError('The submitter is not a submit button');
    if ($.control(submitter, 'form') !== form) fail('NotFoundError', 'The submitter is not a button of this form');
  };
  const formThis = (v) => {
    if (!isNode(v) || !$.isHtml(v, 'form')) throw new TypeError('Illegal invocation');
    return v;
  };
  // "Check validity" of a listed element for its form, with the functions of the start: a script can give an
  // element its own `checkValidity`.
  const checkOne = (el) => {
    if ($.internals('associated', el)) return S.face.check(el, false);
    return ['input', 'textarea', 'select', 'button'].some((name) => $.isHtml(el, name)) ? validation.checkValidity.call(el) : true;
  };
  // The `fieldset`, `object`, and `output` elements are barred from constraint validation (HTML, 4.10.20.1):
  // `checkValidity` gives true, and the message is empty. The custom error shows in `validity`.
  const barred = {
    get willValidate() { $.attr(this, 'id'); return false; },
    get validity() {
      const v = noFlags();
      v.customError = $.control(this, 'customValidity') !== '';
      v.valid = !v.customError;
      return Object.freeze(v);
    },
    get validationMessage() { $.attr(this, 'id'); return ''; },
    checkValidity() { $.attr(this, 'id'); return true; },
    reportValidity() { $.attr(this, 'id'); return true; },
    setCustomValidity(message) { $.setControl(this, 'customValidity', str(message)); },
  };
  for (const name of ['HTMLFieldSetElement', 'HTMLObjectElement', 'HTMLOutputElement']) {
    mix(P(name), formOwner);
    mix(P(name), barred);
  }
  const labelsMember = { get labels() { $.attr(this, 'id'); return labels(this); } };
  for (const name of ['HTMLMeterElement', 'HTMLOutputElement', 'HTMLProgressElement']) mix(P(name), labelsMember);
  // HTML, 4.10.4: the form owner of the labeled control, if that control is a form-associated element.
  mix(P('HTMLLabelElement'), {
    get form() {
      const c = labelControl(node(this));
      return c === null || $.isHtml(c, 'meter') || $.isHtml(c, 'progress') ? null : $.control(c, 'form');
    },
  });
  // HTML, 4.10.16: the form owner of the parent `fieldset` element.
  mix(P('HTMLLegendElement'), {
    get form() { $.attr(this, 'id'); const p = parentOf(this); return p !== null && $.isHtml(p, 'fieldset') ? $.control(p, 'form') : null; },
  });
  // The collections with `[SameObject]`: one object for each element and kind.
  const sameLists = new WeakMap();
  const sameList = (el, kind) => {
    let lists = sameLists.get(el);
    if (lists === undefined) {
      lists = new Map();
      sameLists.set(el, lists);
    }
    let list = lists.get(kind);
    if (list === undefined) {
      list = $.collection(el, kind);
      lists.set(kind, list);
    }
    return list;
  };
  // The interface of `this`: a node with one of the names, or a TypeError (the brand check of WebIDL).
  const html = (v, name) => {
    if (!isNode(v) || !$.isHtml(v, name)) throw new TypeError('Illegal invocation');
    return v;
  };
  mix(P('HTMLFieldSetElement'), {
    get type() { $.attr(this, 'id'); return 'fieldset'; },
    get elements() { return sameList(html(this, 'fieldset'), 'listed'); },
  });
  mix(P('HTMLDataListElement'), { get options() { return sameList(html(this, 'datalist'), 'datalistOptions'); } });
  mix(P('HTMLMapElement'), { get areas() { return sameList(html(this, 'map'), 'areas'); } });

  // An `output` element (HTML, 4.10.12). The default value override is in `outputDefaults`; without it, the
  // default value is the text of the element.
  const outputDefaults = new WeakMap();
  const outputDefault = (el) => { const v = outputDefaults.get(el); return v === undefined ? textOf(el) : v; };
  mix(P('HTMLOutputElement'), {
    get htmlFor() { return sameList(html(this, 'output'), 'htmlFor'); },
    set htmlFor(v) { html(this, 'output'); $.setAttr(this, 'for', str(v)); },
    get type() { html(this, 'output'); return 'output'; },
    get defaultValue() { return outputDefault(html(this, 'output')); },
    set defaultValue(v) {
      html(this, 'output');
      v = str(v);
      if (outputDefaults.has(this)) outputDefaults.set(this, v);
      else setTextOf(this, v);
    },
    get value() { return textOf(html(this, 'output')); },
    set value(v) {
      html(this, 'output');
      v = str(v);
      outputDefaults.set(this, outputDefault(this));
      setTextOf(this, v);
    },
  });
  // The reset algorithm of an `output` element. Rust calls it for each `output` element of a form that resets.
  hooks.outputReset = (el) => {
    setTextOf(el, outputDefault(el));
    outputDefaults.delete(el);
  };

  // A `meter` element (HTML, 4.10.14): the values that the attributes give, with the rules that keep them in order.
  const floatAttr = (el, name) => floatValue($.attr(el, name));
  const clamp = (v, lo, hi) => (v < lo ? lo : v > hi ? hi : v);
  const meterValues = (el) => {
    html(el, 'meter');
    const min = floatAttr(el, 'min') ?? 0;
    const max = Math.max(min, floatAttr(el, 'max') ?? 1);
    const low = clamp(floatAttr(el, 'low') ?? min, min, max);
    return {
      value: clamp(floatAttr(el, 'value') ?? 0, min, max), min, max, low,
      high: clamp(floatAttr(el, 'high') ?? max, low, max), optimum: clamp(floatAttr(el, 'optimum') ?? (min + max) / 2, min, max),
    };
  };
  for (const name of ['value', 'min', 'max', 'low', 'high', 'optimum']) {
    Object.defineProperty(P('HTMLMeterElement'), name, {
      get() { return meterValues(this)[name]; },
      set(v) { html(this, 'meter'); $.setAttr(this, name, String(finite(v))); },
      enumerable: true,
      configurable: true,
    });
  }
  // A `progress` element (HTML, 4.10.13). Without a `value` attribute, the progress bar is indeterminate.
  const progressMax = (el) => { const max = floatAttr(html(el, 'progress'), 'max'); return max !== null && max > 0 ? max : 1; };
  const progressValue = (el) => {
    const max = progressMax(el);
    return $.attr(el, 'value') === null ? 0 : clamp(floatAttr(el, 'value') ?? 0, 0, max);
  };
  mix(P('HTMLProgressElement'), {
    get value() { return progressValue(this); },
    set value(v) { html(this, 'progress'); $.setAttr(this, 'value', String(finite(v))); },
    get max() { return progressMax(this); },
    // The attribute is limited to only positive numbers: an assignment of zero or less does nothing.
    set max(v) { html(this, 'progress'); v = finite(v); if (v > 0) $.setAttr(this, 'max', String(v)); },
    get position() { const v = progressValue(this); return $.attr(this, 'value') === null ? -1 : v / progressMax(this); },
  });

  // The `object` and `embed` elements. The page does not load their content: no document and no plug-in.
  mix(P('HTMLObjectElement'), {
    get contentDocument() { html(this, 'object'); return null; },
    get contentWindow() { html(this, 'object'); return null; },
    getSVGDocument() { html(this, 'object'); return null; },
  });
  mix(P('HTMLEmbedElement'), { getSVGDocument() { html(this, 'embed'); return null; } });
  // A `track` element. The page has no media elements: a track does not load (`NONE`). `track` (a `TextTrack`)
  // is not defined.
  const trackStates = { NONE: 0, LOADING: 1, LOADED: 2, ERROR: 3 };
  for (const name of Object.keys(trackStates)) {
    Object.defineProperty(win.HTMLTrackElement, name, { value: trackStates[name], enumerable: true });
    Object.defineProperty(P('HTMLTrackElement'), name, { value: trackStates[name], enumerable: true });
  }
  mix(P('HTMLTrackElement'), { get readyState() { html(this, 'track'); return 0; } });
  for (const kind of windowHandlers) handlerAccessor(P('HTMLFrameSetElement'), kind, win);

  const dateTime = Date.prototype.getTime;
  const selection = {
    select() { $.page('setSelection', this, 0, $.control(this, 'value').length); },
    // The engine has no direction of a selection; `direction` is converted only.
    setSelectionRange(start, end, direction) { [start, end] = [num(start), num(end)]; if (direction !== undefined) str(direction); $.page('setSelection', this, start, end); },
    get selectionStart() { return $.page('selection', this)[0]; },
    set selectionStart(v) { v = num(v); $.page('setSelection', this, v, Math.max(v, $.page('selection', this)[1])); },
    get selectionEnd() { return $.page('selection', this)[1]; },
    set selectionEnd(v) { v = num(v); $.page('setSelection', this, Math.min(v, $.page('selection', this)[0]), v); },
  };
  mix(P('HTMLInputElement'), selection);
  mix(P('HTMLTextAreaElement'), selection);
  mix(P('HTMLInputElement'), {
    get value() { return inputValue(this); },
    set value(v) { v = v === null ? '' : str(v); setInputValue(this, v); },
    get checked() { return $.control(this, 'checked'); },
    set checked(v) { $.setControl(this, 'checked', Boolean(v)); },
    // The page converts between a value and its number (`forms::number`).
    get valueAsNumber() { return $.page('inputNumber', this, false) ?? NaN; },
    set valueAsNumber(v) {
      node(this);
      v = num(v);
      if (v === Infinity || v === -Infinity) throw new TypeError('The value is not a finite number');
      setInputValue(this, $.page('numberText', this, v, false));
    },
    get valueAsDate() { const t = $.page('inputNumber', this, true); return t === null ? null : new Date(t); },
    set valueAsDate(v) {
      node(this);
      if (v !== null && typeof v !== 'object') throw new TypeError('The value is not a Date');
      // `getTime` throws a TypeError for an object that is not a Date. The page throws for a type without a date.
      const text = $.page('numberText', this, NaN, true);
      setInputValue(this, v === null ? text : $.page('numberText', this, dateTime.call(v), true));
    },
    stepUp(n = 1) { const text = $.page('step', this, num(n) | 0, true); if (text !== null) setInputValue(this, text); },
    stepDown(n = 1) { const text = $.page('step', this, num(n) | 0, false); if (text !== null) setInputValue(this, text); },
    // The suggestions source element: the first element of the tree with the id, if it is a `datalist`.
    get list() {
      const id = $.attr(this, 'list');
      if (id === null || ['hidden', 'password', 'checkbox', 'radio', 'file', 'submit', 'image', 'reset', 'button'].includes(inputType(this))) return null;
      const el = getElementById.call(scope(this), id);
      return el !== null && $.isHtml(el, 'datalist') ? el : null;
    },
    get indeterminate() { return $.slot(this, 9) === true; },
    set indeterminate(v) { $.attr(this, 'id'); $.setSlot(this, 9, Boolean(v)); },
    get files() { return inputType(this) === 'file' ? filesOf(this) : null; },
    set files(v) {
      const type = inputType(this);
      if (v === null || v === undefined) return;
      const list = S.files.of(v);
      if (list === null) throw new TypeError('The value is not a FileList');
      if (type !== 'file') return;
      $.setFiles(this, S.files.native(list));
      // The control keeps the object of the script, as in Chrome.
      fileLists.set(this, v);
    },
  });
  mix(P('HTMLTextAreaElement'), {
    get type() { $.attr(this, 'id'); return 'textarea'; },
    get value() { return $.control(this, 'value'); },
    set value(v) { $.setControl(this, 'value', v === null ? '' : str(v)); },
    get defaultValue() { return textOf(this); },
    set defaultValue(v) { setTextOf(node(this), str(v)); },
    get textLength() { return $.control(this, 'value').length; },
  });
  mix(P('HTMLButtonElement'), {});
  const optionsOf = (select) => $.collection(select, 'options');
  // The selected option of a select element, and the text and the selectedness of an option, with the functions of
  // the start: a script can give an element its own `size`, `selectedIndex`, or `textContent`. The display size is
  // the `size` attribute as a non-negative integer, as in `DomTree::selected_index`.
  const selectedIndexOf = (select) => {
    const list = listArray(optionsOf(select));
    const i = list.findIndex((o) => $.control(o, 'selected'));
    if (i >= 0 || $.attr(select, 'multiple') !== null || nonNegative($.attr(select, 'size')) > 1) return i;
    return list.findIndex((o) => $.attr(o, 'disabled') === null);
  };
  // HTML Standard: strip and collapse ASCII white space.
  const optionText = (o) => trimAscii(textOf(o)).split(/[\t\n\f\r ]+/).join(' ');
  const optionSelected = (o) => {
    const s = selectOf(o);
    return s ? listArray(optionsOf(s))[selectedIndexOf(s)] === o || $.control(o, 'selected') : $.control(o, 'selected');
  };
  mix(P('HTMLSelectElement'), {
    get type() { return $.attr(this, 'multiple') !== null ? 'select-multiple' : 'select-one'; },
    get options() { return optionsOf(this); },
    get length() { return optionsOf(this).length; },
    item(i) { i = num(i) >>> 0; return optionsOf(this)[i] ?? null; },
    get selectedOptions() { return listArray(optionsOf(this)).filter((o) => optionSelected(o)); },
    get selectedIndex() { return selectedIndexOf(this); },
    set selectedIndex(v) {
      v = num(v) | 0;
      const list = listArray(optionsOf(this));
      for (const o of list) $.setControl(o, 'selected', false);
      if (list[v]) $.setControl(list[v], 'selected', true);
    },
    get value() { const o = optionsOf(this)[selectedIndexOf(this)]; return o ? $.control(o, 'value') : ''; },
    set value(v) {
      v = str(v);
      const list = listArray(optionsOf(this));
      const hit = list.find((o) => $.control(o, 'value') === v);
      for (const o of list) $.setControl(o, 'selected', false);
      if (hit) $.setControl(hit, 'selected', true);
    },
    add(option, before = null) {
      // `(HTMLElement or long)?`: a value that is not a node is a number.
      if (before !== null && before !== undefined && !isNode(before)) before = num(before) | 0;
      const ref = typeof before === 'number' ? optionsOf(this)[before] ?? null : before;
      $.insert(ref ? parentOf(ref) : this, option, ref);
    },
  });
  Object.defineProperty(P('HTMLSelectElement'), Symbol.iterator, { value() { return items(optionsOf(this)); }, writable: true, configurable: true });
  const selectOf = (option) => {
    let p = parentOf(option);
    if (p && $.isHtml(p, 'optgroup')) p = parentOf(p);
    return p && $.isHtml(p, 'select') ? p : null;
  };
  mix(P('HTMLOptionElement'), {
    // HTML, 4.10.10: the form owner of the `select` element of the option.
    get form() { $.attr(this, 'id'); const s = selectOf(this); return s === null ? null : $.control(s, 'form'); },
    get value() { return $.control(this, 'value'); },
    set value(v) { $.setAttr(this, 'value', str(v)); },
    get text() { return optionText(this); },
    set text(v) { setTextOf(node(this), str(v)); },
    get label() { return $.attr(this, 'label') ?? optionText(this); },
    set label(v) { $.setAttr(this, 'label', str(v)); },
    get selected() { return optionSelected(this); },
    set selected(v) { $.setControl(this, 'selected', Boolean(v)); },
    get index() { const s = selectOf(this); return s ? listArray(optionsOf(s)).indexOf(this) : 0; },
  });
  mix(P('HTMLLabelElement'), {
    get control() { return labelControl(node(this)); },
  });
  mix(P('HTMLFormElement'), {
    get elements() { return $.collection(this, 'formElements'); },
    get length() { return $.collection(this, 'formElements').length; },
    checkValidity() { return listArray($.collection(formThis(this), 'formElements')).map((e) => checkOne(e)).every(Boolean); },
    reportValidity() {
      const bad = listArray($.collection(formThis(this), 'formElements')).filter((e) => !checkOne(e));
      if (bad.length > 0) {
        const el = bad[0], face = $.internals('associated', el);
        $.page('reportValidity', face ? $.internals('anchor', el) ?? el : el, face ? $.internals('validity', el)[1] : check(el)[1]);
      }
      return bad.length === 0;
    },
    // The page submits the form after the current task (`Page::submit_now`, `Page::submit_form`).
    submit() { $.page('submit', this, null, false); },
    // HTML Standard: the submitter is a submit button, and its form owner is this form.
    requestSubmit(submitter = null) {
      formThis(this);
      checkSubmitter(this, submitter);
      $.page('submit', this, submitter, true);
    },
    reset() {
      // The event is trusted: only a form gets it.
      formThis(this);
      if (!dispatch.call(this, new Event('reset', { bubbles: true, cancelable: true }))) return;
      $.page('resetForm', this);
    },
  });
  Object.defineProperty(P('HTMLFormElement'), Symbol.iterator, { value() { return items($.collection(this, 'formElements')); }, writable: true, configurable: true });
  const imageSrc = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'src');
  const imageSrcset = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'srcset');
  const imageSizes = Object.getOwnPropertyDescriptor(P('HTMLImageElement'), 'sizes');
  const imageWidth = reflectors.uint('width'), imageHeight = reflectors.uint('height');
  // HTML Standard, section 4.8.4.4: the size of the content box if the image is rendered, else the natural size,
  // else 0. Chrome and Firefox give the attribute before the natural size when the image is not rendered, so the
  // getters do the same. `i` is 0 for the width and 1 for the height.
  const imageSize = (el, i) => {
    if ($.image('rendered', el)) {
      const [a, b, c, d] = i === 0 ? ['border-left-width', 'border-right-width', 'padding-left', 'padding-right']
        : ['border-top-width', 'border-bottom-width', 'padding-top', 'padding-bottom'];
      return Math.max(0, Math.round($.rect(el)[2 + i] - px(el, a) - px(el, b) - px(el, c) - px(el, d)));
    }
    const n = nonNegative($.attr(el, i === 0 ? 'width' : 'height'));
    return n !== null && n <= MAX ? n : $.image('info', el)[1 + i];
  };
  // HTML Standard, section 4.10.5.1.20: an image button follows the rules of `img`. An `input` element of another
  // type has no image, so it gives 0, as in Chrome and Firefox.
  const inputImageSize = (el, i) => inputType(el) === 'image' ? imageSize(el, i) : 0;
  mix(P('HTMLInputElement'), {
    get width() { return inputImageSize(node(this), 0); },
    set width(v) { imageWidth.set.call(this, v); },
    get height() { return inputImageSize(node(this), 1); },
    set height(v) { imageHeight.set.call(this, v); },
  });
  mix(P('HTMLImageElement'), {
    get width() { return imageSize(node(this), 0); },
    set width(v) { imageWidth.set.call(this, v); },
    get height() { return imageSize(node(this), 1); },
    set height(v) { imageHeight.set.call(this, v); },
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
        const done = () => { removeListener.call(this, 'load', done); removeListener.call(this, 'error', done); check(); };
        addListener.call(this, 'load', done);
        addListener.call(this, 'error', done);
      });
    },
    get currentSrc() { return $.image('info', this)[3]; },
  });
  for (const name of ['HTMLInputElement', 'HTMLSelectElement']) {
    mix(P(name), {
      showPicker() {
        if (!isNode(this) || !$.isHtml(this, name === 'HTMLInputElement' ? 'input' : 'select')) throw new TypeError('Illegal invocation');
        $.showPicker(this);
      },
    });
  }
  Object.defineProperty(win.HTMLScriptElement, 'supports', {
    value: { supports(type) {
      if (arguments.length === 0) throw new TypeError('The function needs 1 argument');
      return ['classic', 'module', 'importmap'].includes(str(type));
    } }.supports, writable: true, enumerable: true, configurable: true,
  });
  mix(P('HTMLScriptElement'), {
    get text() { return textOf(this); },
    set text(v) { setTextOf(node(this), str(v)); },
    get async() { return $.attr(this, 'async') !== null; },
    set async(v) { $.setAttr(this, 'async', v ? '' : null); },
  });
  mix(P('HTMLTitleElement'), { get text() { return textOf(this); }, set text(v) { setTextOf(node(this), str(v)); } });
  mix(P('HTMLTemplateElement'), { get content() { return $.templateContent(this); } });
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
    if (width !== undefined) width = num(width);
    if (height !== undefined) height = num(height);
    if (width !== undefined) el.width = width;
    if (height !== undefined) el.height = height;
  });
  elementConstructor('Option', 'option', (el, text, value, defaultSelected, selected) => {
    if (text !== undefined) text = str(text);
    if (value !== undefined) value = str(value);
    if (text !== undefined && text !== '') el.textContent = text;
    if (value !== undefined) el.value = value;
    if (defaultSelected) el.defaultSelected = true;
    if (selected) el.selected = true;
  });

  // ---- Location ----

  // The page navigates after the current task (`Page::navigate_with`). A URL that does not parse is a
  // SyntaxError (HTML Standard, `Location`). A document whose base URL is not a URL (the path of a local file)
  // gives the text to the page.
  const go = (url, replace = false, hash = false) => {
    const text = usv(url);
    if ($.url(text) === null && $.url('') !== null) fail('SyntaxError', 'The URL is not valid');
    $.page('navigate', text, replace, hash);
  };
  class Location {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    assign(url) { go(url); }
    replace(url) { go(url, true); }
    reload() { $.page('reload'); }
    toString() { return Reflect.get(Location.prototype, 'href', this); }
  }
  urlParts.forEach((part, i) => Object.defineProperty(Location.prototype, part, {
    get() { const u = $.url(); return u ? u[i] : i === 0 ? $.documentURL() : ''; },
    set(v) {
      v = usv(v);
      if (part === 'href') return go(v);
      if (part === 'hash') return go(this.href.split('#')[0] + '#' + v.replace(/^#/, ''), false, true);
      try { const u = new win.URL(this.href); u[part] = v; go(u.href); } catch { $.log('warn', `A script set location.${part}. The page cannot change this part of the URL.`); }
    },
    enumerable: true,
    configurable: true,
  }));
  class History {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get length() { return $.page('historyLength'); }
    get state() { return null; }
    go(delta = 0) { $.page('go', Math.trunc(num(delta)) || 0); }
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
  S.createEventNames = createEventNames;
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
    get scrollingElement() { return documentElementOf.call(this); },
    hasFocus() { return true; },
    createEvent(name) {
      const C = createEventNames[asciiLower(str(name))];
      if (!C) fail('NotSupportedError', 'The event interface is not supported');
      return new C('');
    },
    open() { return this; },
    close() {},
  });

  // ---- MutationObserver ----

  const observers = new Set();
  let deliveryPending = false;
  let notify, deliver;
  // The members of a record. The attributes are getters of the prototype, as Web IDL says.
  const recordF = { type: '', target: null, addedNodes: null, removedNodes: null, previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, oldValue: null };
  let makeRecord;
  class MutationRecord {
    #r;
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    static {
      props(this, recordF, (o) => o.#r);
      makeRecord = (fields) => { const r = new MutationRecord(secret); r.#r = fields; return r; };
    }
  }
  Object.defineProperty(MutationRecord.prototype, Symbol.toStringTag, { value: 'MutationRecord', configurable: true });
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
      // The members of `MutationObserverInit`, in the order of Web IDL.
      const filter = member(options, 'attributeFilter');
      const attributeFilter = filter === undefined ? null : seq(filter, 'string');
      const attributeOldValue = member(options, 'attributeOldValue');
      const attributes = member(options, 'attributes');
      const characterData = member(options, 'characterData');
      const characterDataOldValue = member(options, 'characterDataOldValue');
      const opts = {
        childList: Boolean(member(options, 'childList')),
        subtree: Boolean(member(options, 'subtree')),
        attributeOldValue: Boolean(attributeOldValue),
        characterDataOldValue: Boolean(characterDataOldValue),
        attributeFilter,
      };
      opts.attributes = attributes === undefined ? opts.attributeOldValue || opts.attributeFilter !== null : Boolean(attributes);
      opts.characterData = characterData === undefined ? opts.characterDataOldValue : Boolean(characterData);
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
      notify = (type, target, added, removed, prev, next, attributeName, old, attributeNamespace) => {
        for (const o of observers) {
          let match = false, oldValue = null;
          for (const t of o.#targets) {
            if (t.node !== target && !(t.opts.subtree && contains.call(t.node, target))) continue;
            // An attribute filter matches only attributes without a namespace (DOM, "queue a mutation record").
            if (type === 'attributes' && (!t.opts.attributes || (t.opts.attributeFilter && (attributeNamespace !== null || !t.opts.attributeFilter.includes(attributeName))))) continue;
            if (type === 'characterData' && !t.opts.characterData) continue;
            if (type === 'childList' && !t.opts.childList) continue;
            match = true;
            if ((type === 'attributes' && t.opts.attributeOldValue) || (type === 'characterData' && t.opts.characterDataOldValue)) oldValue = old;
          }
          if (!match) continue;
          const record = makeRecord({
            __proto__: null, type, target, addedNodes: added, removedNodes: removed, previousSibling: prev, nextSibling: next, attributeName,
            attributeNamespace, oldValue,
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
            Reflect.apply(o.#callback, o, [q, o]);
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

  // ---- Animation frames ----

  let frames = [];
  let nextFrame = 1;
  expose('requestAnimationFrame', (callback) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    const id = nextFrame++;
    frames.push({ id, callback });
    $.requestFrame();
    return id;
  });
  expose('cancelAnimationFrame', (id) => { id = num(id); frames = frames.filter((f) => f.id !== id); });
  hooks.runFrame = (now) => {
    const list = frames;
    frames = [];
    for (const f of list) {
      try {
        Reflect.apply(f.callback, win, [now]);
      } catch (e) {
        report(e);
      }
    }
  };

  // ---- Window ----

  expose('alert', (message = '') => { $.dialog('alert', str(message), ''); });
  expose('confirm', (message = '') => $.dialog('confirm', str(message), ''));
  expose('prompt', (message = '', value = '') => { message = str(message); return $.dialog('prompt', message, str(value)); });
  expose('getComputedStyle', (el, pseudoElt) => {
    if (!isNode(el) || $.kind(el) !== 1) throw new TypeError('The argument is not an Element');
    // A value without `:` gives the style of the element (CSSOM, section 7.2).
    const pseudo = pseudoElt === undefined || pseudoElt === null ? '' : str(pseudoElt);
    return $.collection(el, 'computed', pseudo);
  });

  const mediaF = { media: '', matches: false };
  class MediaQueryListEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, mediaF); }
    static { props(this, mediaF, (o) => o.#d); }
  }
  exposeEvents({ MediaQueryListEvent });
  // The lists with a `change` listener: they stay alive, and `mediaUpdate` evaluates them. A list without a
  // listener goes away at the next `prune`.
  const listened = new Set();
  let pruneAt = 64, mediaCount = 0, mediaRound = 0;
  const prune = () => {
    for (const m of listened) if (!$.listens(m, 'change')) listened.delete(m);
    pruneAt = Math.max(64, listened.size * 2);
  };
  class MediaQueryList extends win.EventTarget {
    // `#first` is the answer at the time `#round`: the list is newer than the evaluation before that round.
    #media; #number = mediaCount++; #round = mediaRound; #first;
    constructor(key, media) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
      this.#media = $.mediaList(media).join(', ');
      this.#first = $.matchMedia(this.#media);
    }
    static {
      hooks.mediaListened = (target) => {
        if (!(#media in target)) return;
        listened.add(target);
        if (listened.size >= pruneAt) prune();
      };
      // Rust calls this function in a frame after a change of the device (`Page::media_events`).
      hooks.mediaUpdate = () => {
        prune();
        const changed = [];
        for (const m of listened) {
          const matches = $.matchMedia(m.#media);
          if (matches !== (m.#round === mediaRound ? m.#first : $.matchMedia(m.#media, true))) changed.push({ m, matches });
        }
        mediaRound++;
        changed.sort((a, b) => a.m.#number - b.m.#number);
        for (const { m, matches } of changed) dispatch.call(m, new MediaQueryListEvent('change', { __proto__: null, media: m.#media, matches }));
      };
    }
    get media() { return this.#media; }
    get matches() { return $.matchMedia(this.#media); }
    addListener(f) { addListener.call(this, 'change', f); }
    removeListener(f) { removeListener.call(this, 'change', f); }
  }
  handlerAccessor(MediaQueryList.prototype, 'change');
  expose('MediaQueryList', MediaQueryList);
  expose('matchMedia', (query) => new MediaQueryList(secret, str(query)));

  expose('scrollTo', (x, y) => scrollTarget(null, scrollPoint(x, y), false));
  expose('scroll', (x, y) => scrollTarget(null, scrollPoint(x, y), false));
  expose('scrollBy', (x, y) => scrollTarget(null, scrollPoint(x, y), true));
  expose('focus', () => {});
  expose('blur', () => {});
  expose('close', () => {});
  expose('stop', () => {});
  expose('getSelection', () => null);
  // The state of a document does not change: its URL keeps its origin.
  const secureContext = $.secureContext();
  const readOnly = {
    innerWidth: () => $.viewportSize()[0],
    innerHeight: () => $.viewportSize()[1],
    outerWidth: () => $.viewportSize()[3],
    outerHeight: () => $.viewportSize()[4],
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
    isSecureContext: () => secureContext,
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
  // The visual viewport (CSSOM View, section 11). Rust has its state (`visual.rs`), and Rust dispatches its events (`Page::visual_viewport_events`).
  class VisualViewport extends win.EventTarget {
    #own = true;
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get offsetLeft() { this.#own; return $.visualViewport()[0]; }
    get offsetTop() { this.#own; return $.visualViewport()[1]; }
    get pageLeft() { this.#own; return $.visualViewport()[2]; }
    get pageTop() { this.#own; return $.visualViewport()[3]; }
    get width() { this.#own; return $.visualViewport()[4]; }
    get height() { this.#own; return $.visualViewport()[5]; }
    get scale() { this.#own; return $.visualViewport()[6]; }
  }
  for (const kind of ['resize', 'scroll']) handlerAccessor(VisualViewport.prototype, kind);
  Object.defineProperty(VisualViewport.prototype, Symbol.toStringTag, { value: 'VisualViewport', configurable: true });
  expose('VisualViewport', VisualViewport);
  const visualViewport = new VisualViewport(secret);
  hooks.visualViewport = () => visualViewport;
  Object.defineProperty(win, 'visualViewport', {
    get: () => visualViewport,
    set(v) { Object.defineProperty(win, 'visualViewport', { value: v, writable: true, enumerable: true, configurable: true }); },
    enumerable: true, configurable: true,
  });
  const screenSize = (i) => () => $.viewportSize()[i];
  const screen = { colorDepth: 24, pixelDepth: 24, availLeft: 0, availTop: 0 };
  for (const [name, i] of [['width', 3], ['height', 4], ['availWidth', 3], ['availHeight', 4]]) {
    Object.defineProperty(screen, name, { get: screenSize(i), enumerable: true });
  }
  expose('screen', screen);
  expose('name', '');

  S.location = location;
})
