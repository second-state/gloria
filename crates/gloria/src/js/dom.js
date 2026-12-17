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
  const { needs, fromRust, constant, P, tag, expose, mix, isNode, addListener, removeListener, dispatch, DOMException, fail, report, fill, props, CustomEvent, exposeEvents, secret, handlers, setTimer, str, usv, num, member, seq, eventType, eventInit, parentOf, connected, localNameOf, nodeNameOf, firstOf, nextOf, previousOf, childNodesOf, childrenOf, parentElementOf, nodeValueOf, dataOf, textOf, setTextOf, listLength, listItem, listArray, tree, trimAscii } = S;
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
  let setUI, isKey, keyCodeOf, isMouse, buttonNumber;
  class UIEvent extends Event {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, uiF); }
    static {
      props(this, uiF, (o) => o.#d);
      setUI = (e, type, bubbles, cancelable, view, detail) => {
        e.#d;
        if (view !== null && view !== undefined && view !== win) throw new TypeError('The view is not a Window');
        if (!$.setEvent(e, type, bubbles, cancelable)) return false;
        e.#d = { view: view ?? null, detail };
        return true;
      };
    }
    // The key or the button of the event: the interfaces below have the number.
    get which() { this.#d; return isKey(this) ? keyCodeOf(this) : isMouse(this) ? buttonNumber(this) : 0; }
    initUIEvent(type, bubbles = false, cancelable = false, view = null, detail = 0) { needs(arguments, 1); setUI(this, str(type), bubbles, cancelable, view, num(detail) | 0); }
  }
  const modF = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const modifier = (e, key) => ({ Control: e.ctrlKey, Shift: e.shiftKey, Alt: e.altKey, Meta: e.metaKey })[key] === true;
  const mouseF = { screenX: 0, screenY: 0, clientX: 0, clientY: 0, ...modF, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0 };
  // The event keeps `relatedTarget` in Rust: a listener outside of a shadow tree gets the host of the tree.
  const related = (C) => Object.defineProperty(C.prototype, 'relatedTarget', { get() { return $.related(this); }, enumerable: true, configurable: true });
  const eventGetter = (name) => Object.getOwnPropertyDescriptor(Event.prototype, name).get;
  const typeOf = eventGetter('type'), targetOf = eventGetter('target'), trustedOf = eventGetter('isTrusted');
  const MOVES = ['mousemove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'pointermove', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave'];
  const fromFirst = (type) => type === 'mouseout' || type === 'mouseleave';
  const layerPlace = (e, client, i) => {
    const page = client + $.viewport()[3 + i];
    let el = targetOf.call(e);
    if (!isNode(el) || $.kind(el) !== 1) return page;
    while (el !== null && computed(el, 'position') === 'static') el = parentElementOf(el);
    return Math.round(el === null || isRoot(el) ? page : client - $.rect(el)[7 + i]);
  };
  let isPointer;
  class MouseEvent extends UIEvent {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), init); this.#d = fill(init, mouseF); $.setRelated(this, this.#d.relatedTarget); }
    static {
      props(this, mouseF, (o) => o.#d); related(this);
      isMouse = (o) => #d in o;
      // A trusted event of a move without a button gives 0, as in Chrome.
      buttonNumber = (o) => (o.#d.buttons === 0 && trustedOf.call(o) && MOVES.includes(typeOf.call(o)) ? 0 : o.#d.button + 1);
    }
    get fromElement() { return isPointer(this) ? null : fromFirst(typeOf.call(this)) ? targetOf.call(this) : $.related(this); }
    get toElement() { return isPointer(this) ? null : fromFirst(typeOf.call(this)) ? $.related(this) : targetOf.call(this); }
    // The place in the nearest box with a position.
    get layerX() { return layerPlace(this, this.#d.clientX, 0); }
    get layerY() { return layerPlace(this, this.#d.clientY, 1); }
    initMouseEvent(type, bubbles = false, cancelable = false, view = null, detail = 0, screenX = 0, screenY = 0, clientX = 0, clientY = 0, ctrlKey = false, altKey = false, shiftKey = false, metaKey = false, button = 0, relatedTarget = null) {
      this.#d;
      needs(arguments, 1);
      type = str(type);
      [detail, screenX, screenY, clientX, clientY, button] = [num(detail) | 0, num(screenX) | 0, num(screenY) | 0, num(clientX) | 0, num(clientY) | 0, num(button) << 16 >> 16];
      if (!setUI(this, type, bubbles, cancelable, view, detail)) return;
      this.#d = { ...mouseF, screenX, screenY, clientX, clientY, ctrlKey: !!ctrlKey, altKey: !!altKey, shiftKey: !!shiftKey, metaKey: !!metaKey, button, relatedTarget };
      $.setRelated(this, relatedTarget);
    }
    get x() { return this.#d.clientX; }
    get y() { return this.#d.clientY; }
    get pageX() { return this.#d.clientX + $.viewport()[3]; }
    get pageY() { return this.#d.clientY + $.viewport()[4]; }
    get offsetX() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientX - $.rect(t)[7] : this.#d.clientX; }
    get offsetY() { const t = this.target; return isNode(t) && $.kind(t) === 1 ? this.#d.clientY - $.rect(t)[8] : this.#d.clientY; }
    getModifierState(key) { return modifier(this, str(key)); }
  }
  const wheelF = { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 };
  class WheelEvent extends MouseEvent {
    #d;
    // The older `wheelDelta` members: the bindings convert a notch of the wheel (100 pixels) to 120.
    #older;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), init);
      this.#d = fill(init, wheelF);
      const { deltaX, deltaY } = this.#d;
      if (fromRust(init)) { this.#older = [Math.round(-deltaX * 1.2), Math.round(-deltaY * 1.2)]; return; }
      const older = (name, d) => { const v = member(init, name); return v === undefined ? d | 0 : num(v) | 0; };
      this.#older = [older('wheelDeltaX', deltaX), older('wheelDeltaY', deltaY)];
      if (member(init, 'deltaX') === undefined && this.#older[0] !== 0) this.#d.deltaX = -this.#older[0];
      if (member(init, 'deltaY') === undefined && this.#older[1] !== 0) this.#d.deltaY = -this.#older[1];
    }
    static { props(this, wheelF, (o) => o.#d); }
    get wheelDeltaX() { return this.#older[0]; }
    get wheelDeltaY() { return this.#older[1]; }
    get wheelDelta() { return this.#older[1] || this.#older[0]; }
  }
  ['DOM_DELTA_PIXEL', 'DOM_DELTA_LINE', 'DOM_DELTA_PAGE'].forEach((name, i) => constant(WheelEvent, name, i));
  const pointerF = { pointerId: 0, width: 1, height: 1, pressure: 0, tangentialPressure: 0, tiltX: 0, tiltY: 0, twist: 0, altitudeAngle: Math.PI / 2, azimuthAngle: 0, pointerType: '', isPrimary: false };
  // Pointer Events, 4.1.4: the two forms of the angles of a pen, in degrees and in radians.
  const anglesOf = (x, y) => {
    const RAD = Math.PI / 180, flat = Math.abs(x) === 90 || Math.abs(y) === 90;
    let azimuth = 0;
    if (x === 0) azimuth = y > 0 ? Math.PI / 2 : y < 0 ? 3 * Math.PI / 2 : 0;
    else if (y === 0) azimuth = x < 0 ? Math.PI : 0;
    else if (!flat) {
      azimuth = Math.atan2(Math.tan(y * RAD), Math.tan(x * RAD));
      if (azimuth < 0) azimuth += 2 * Math.PI;
    }
    const altitude = flat ? 0 : x === 0 ? Math.PI / 2 - Math.abs(y * RAD) : y === 0 ? Math.PI / 2 - Math.abs(x * RAD) : Math.atan(1 / Math.sqrt(Math.tan(x * RAD) ** 2 + Math.tan(y * RAD) ** 2));
    return [altitude, azimuth];
  };
  const tiltOf = (altitude, azimuth) => {
    const DEG = 180 / Math.PI;
    if (altitude === 0) {
      const part = (v) => (Math.abs(v) < 1e-9 ? 0 : v > 0 ? 90 : -90);
      return [part(Math.cos(azimuth)), part(Math.sin(azimuth))];
    }
    const t = Math.tan(altitude);
    return [Math.round(Math.atan(Math.cos(azimuth) / t) * DEG) + 0, Math.round(Math.atan(Math.sin(azimuth) / t) * DEG) + 0];
  };
  class PointerEvent extends MouseEvent {
    #d;
    #coalesced = null; #predicted = null;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), init);
      const d = this.#d = fill(init, pointerF);
      if (fromRust(init)) return;
      const tilt = member(init, 'tiltX') !== undefined || member(init, 'tiltY') !== undefined;
      const angles = member(init, 'altitudeAngle') !== undefined || member(init, 'azimuthAngle') !== undefined;
      if (tilt && !angles) [d.altitudeAngle, d.azimuthAngle] = anglesOf(d.tiltX, d.tiltY);
      if (angles && !tilt) [d.tiltX, d.tiltY] = tiltOf(d.altitudeAngle, d.azimuthAngle);
      const events = (name) => { const v = member(init, name); return v === undefined ? null : seq(v, (e) => { if (e === null || typeof e !== 'object' || !isPointer(e)) throw new TypeError('A value is not a PointerEvent'); return e; }); };
      this.#coalesced = events('coalescedEvents');
      this.#predicted = events('predictedEvents');
    }
    static { props(this, pointerF, (o) => o.#d); isPointer = (o) => #coalesced in o; }
    // The page gives one event for each move of the pointer, so the list of a trusted event has only that event.
    getCoalescedEvents() { return this.#coalesced !== null ? [...this.#coalesced] : trustedOf.call(this) && typeOf.call(this) === 'pointermove' ? [this] : []; }
    getPredictedEvents() { return this.#predicted !== null ? [...this.#predicted] : []; }
  }
  if (!$.secureContext()) delete PointerEvent.prototype.getCoalescedEvents;
  const keyF = { key: '', code: '', location: 0, repeat: false, isComposing: false, ...modF };
  const keyCodes = { Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, Insert: 45, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, PageUp: 33, PageDown: 34,
    End: 35, Home: 36, Shift: 16, Control: 17, Alt: 18, Meta: 91, CapsLock: 20, Pause: 19, ContextMenu: 93, NumLock: 144, ScrollLock: 145, Unidentified: 229, Process: 229 };
  // The keys of a keyboard for English (UI Events, section 7.3): the code of a key with the two characters of the key.
  const charCodes = { ';:': 186, '=+': 187, ',<': 188, '-_': 189, '.>': 190, '/?': 191, '`~': 192, '[{': 219, '\\|': 220, ']}': 221, '\'"': 222,
    '0)': 48, '1!': 49, '2@': 50, '3#': 51, '4$': 52, '5%': 53, '6^': 54, '7&': 55, '8*': 56, '9(': 57 };
  // The number of a key of the user. A printable key gives its character in a `keypress` event.
  const charOf = (key) => (key === 'Enter' ? 13 : key.length === 1 ? key.charCodeAt(0) : 0);
  const codeOf = (key) => {
    if (key in keyCodes) return keyCodes[key];
    const f = /^F([1-9]|1\d|2[0-4])$/.exec(key);
    if (f !== null) return 111 + Number(f[1]);
    if (key.length !== 1) return 0;
    for (const pair of Object.keys(charCodes)) if (pair.includes(key)) return charCodes[pair];
    const c = key.toUpperCase().charCodeAt(0);
    return c >= 65 && c <= 90 ? c : 0;
  };
  class KeyboardEvent extends UIEvent {
    #d;
    // The codes of an event of a script, or null for an event of the user.
    #codes = null;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), init);
      this.#d = fill(init, keyF);
      if (!fromRust(init)) this.#codes = [num(member(init, 'keyCode') ?? 0) >>> 0, num(member(init, 'charCode') ?? 0) >>> 0];
    }
    static {
      props(this, keyF, (o) => o.#d);
      isKey = (o) => #d in o;
      keyCodeOf = (o) => (o.#codes !== null ? o.#codes[0] : typeOf.call(o) === 'keypress' ? charOf(o.#d.key) : codeOf(o.#d.key));
    }
    get keyCode() { this.#d; return keyCodeOf(this); }
    get charCode() { return this.#codes !== null ? this.#codes[1] : typeOf.call(this) === 'keypress' ? charOf(this.#d.key) : 0; }
    getModifierState(key) { needs(arguments, 1); return modifier(this, str(key)); }
    // Chrome gives the name of the key to the parameter `keyIdentifier`, which no member reads.
    initKeyboardEvent(type, bubbles = false, cancelable = false, view = null, keyIdentifier = '', location = 0, ctrlKey = false, altKey = false, shiftKey = false, metaKey = false) {
      this.#d;
      needs(arguments, 1);
      type = str(type);
      str(keyIdentifier);
      location = num(location) >>> 0;
      if (!setUI(this, type, bubbles, cancelable, view, 0)) return;
      this.#d = { ...keyF, location, ctrlKey: !!ctrlKey, altKey: !!altKey, shiftKey: !!shiftKey, metaKey: !!metaKey };
      this.#codes = [0, 0];
    }
  }
  ['STANDARD', 'LEFT', 'RIGHT', 'NUMPAD'].forEach((name, i) => constant(KeyboardEvent, 'DOM_KEY_LOCATION_' + name, i));
  const inputF = { data: null, inputType: '', isComposing: false };
  // The target ranges of the events of a text control are empty (Input Events, section 4.1.2). An event of an
  // editing host has the range that the edit changes (`S.setTargetRanges`), and an event of a script has the
  // ranges of its `targetRanges`.
  class InputEvent extends UIEvent {
    #d;
    #ranges;
    // The content of a paste or of a replacement in an editing host, or null.
    #transfer;
    constructor(type, init = undefined) {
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
    constructor(type, init = undefined) { super(eventType(arguments.length, type), init); this.#d = fill(init, compositionF); }
    static { props(this, compositionF, (o) => o.#d); }
    initCompositionEvent(type, bubbles = false, cancelable = false, view = null, data = '') {
      this.#d;
      needs(arguments, 1);
      [type, data] = [str(type), str(data)];
      if (setUI(this, type, bubbles, cancelable, view, 0)) this.#d = { data };
    }
  }
  // Only `createEvent` makes this event (UI Events, section 10.3.3).
  class TextEvent extends UIEvent {
    #data = '';
    constructor() {
      if (arguments[0] !== secret) throw new TypeError('Illegal constructor');
      super('');
    }
    get data() { return this.#data; }
    initTextEvent(type, bubbles = false, cancelable = false, view = null, data = 'undefined') {
      this.#data;
      needs(arguments, 1);
      [type, data] = [str(type), str(data)];
      if (setUI(this, type, bubbles, cancelable, view, 0)) this.#data = data;
    }
  }
  const focusF = { relatedTarget: null };
  class FocusEvent extends UIEvent {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), init); this.#d = fill(init, focusF); $.setRelated(this, this.#d.relatedTarget); }
    static { props(this, focusF, (o) => o.#d); related(this); }
  }
  const submitF = { submitter: null };
  class SubmitEvent extends Event {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, submitF); }
    static { props(this, submitF, (o) => o.#d); }
  }
  const transitionF = { propertyName: '', elapsedTime: 0, pseudoElement: '' };
  class TransitionEvent extends Event {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, transitionF); }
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
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, toggleF);
      if (this.#d.source !== null && !(isNode(this.#d.source) && $.kind(this.#d.source) === 1)) throw new TypeError('The member source is not an Element');
    }
    static { props(this, toggleF, (o) => o.#d); exposeSource(this, (o) => o.#d); }
  }
  const animationF = { animationName: '', elapsedTime: 0, pseudoElement: '' };
  class AnimationEvent extends Event {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, animationF); }
    static { props(this, animationF, (o) => o.#d); }
  }
  exposeEvents({ UIEvent, MouseEvent, WheelEvent, PointerEvent, KeyboardEvent, InputEvent, CompositionEvent, TextEvent, FocusEvent, SubmitEvent, TransitionEvent, AnimationEvent, ToggleEvent });

  // ---- Event handlers (`onclick`) ----

  // `GlobalEventHandlers` (HTML, 8.1.8.2, and the standards of the pointer events, the selection, and the animations).
  const globalHandlers = ['abort', 'animationcancel', 'animationend', 'animationiteration', 'animationstart', 'auxclick', 'beforeinput', 'beforematch', 'beforetoggle',
    'blur', 'cancel', 'canplay', 'canplaythrough', 'change', 'click', 'close', 'command', 'contextlost', 'contextmenu', 'contextrestored', 'cuechange', 'dblclick',
    'drag', 'dragend', 'dragenter', 'dragleave', 'dragover', 'dragstart', 'drop', 'durationchange', 'emptied', 'ended', 'error', 'focus', 'formdata', 'gotpointercapture',
    'input', 'invalid', 'keydown', 'keypress', 'keyup', 'load', 'loadeddata', 'loadedmetadata', 'loadstart', 'lostpointercapture', 'mousedown', 'mouseenter', 'mouseleave',
    'mousemove', 'mouseout', 'mouseover', 'mouseup', 'pause', 'play', 'playing', 'pointercancel', 'pointerdown', 'pointerenter', 'pointerleave', 'pointermove',
    'pointerout', 'pointerover', 'pointerup', 'progress', 'ratechange', 'reset', 'resize', 'scroll', 'scrollend', 'securitypolicyviolation', 'seeked', 'seeking', 'select',
    'selectionchange', 'selectstart', 'slotchange', 'stalled', 'submit', 'suspend', 'timeupdate', 'toggle', 'transitioncancel', 'transitionend', 'transitionrun',
    'transitionstart', 'volumechange', 'waiting', 'webkitanimationend', 'webkitanimationiteration', 'webkitanimationstart', 'webkittransitionend', 'wheel'];
  // `WindowEventHandlers`: a `body` and a `frameset` have them for the window.
  const windowHandlers = ['afterprint', 'beforeprint', 'beforeunload', 'hashchange', 'languagechange', 'message', 'messageerror', 'offline', 'online', 'pagehide', 'pageshow',
    'popstate', 'rejectionhandled', 'storage', 'unhandledrejection', 'unload'];
  // The events of the clipboard have no handler at the window (Clipboard API and events).
  for (const name of ['HTMLElement', 'SVGElement', 'MathMLElement', 'Document']) handlers(P(name), [...globalHandlers, 'copy', 'cut', 'paste']);
  handlers(P('ShadowRoot'), ['slotchange']);
  handlers(P('Document'), ['readystatechange', 'visibilitychange']);
  handlers(win, [...globalHandlers, ...windowHandlers]);
  // These handlers of a `body` and of a `frameset` are the handlers of the window too.
  const bodyHandlers = ['blur', 'error', 'focus', 'load', 'resize', 'scroll', ...windowHandlers];
  handlers(P('HTMLBodyElement'), bodyHandlers, win);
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
    ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, ENTITY_REFERENCE_NODE: 5, ENTITY_NODE: 6, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8,
    DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, NOTATION_NODE: 12, DOCUMENT_POSITION_DISCONNECTED: 1,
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
      // An error must leave the children in their places.
      $.checkInsert(this, n);
      for (const c of listArray(childNodesOf(this))) $.remove(c);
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
    forEach(callback, thisArg = undefined) {
      $.owner(this, 'list');
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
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
  // The update steps (DOM, 7.1): an empty set makes no attribute.
  const writeTokens = (t) => {
    if (t.set.size > 0 || $.attr(t.el, t.attr) !== null) $.setAttr(t.el, t.attr, [...t.set].join(' '));
  };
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
    toggle(name, force = undefined) {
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
    // The tokens that have an effect in Gloria. An attribute without a list of its supported tokens is a TypeError.
    supports(name) {
      const el = $.owner(this, 'tokens'), attr = $.owner(this, 'tokensAttr');
      name = asciiLower(str(name));
      if (attr === 'rel') return ($.isHtml(el, 'link') ? ['alternate', 'icon', 'stylesheet'] : ['noopener', 'noreferrer']).includes(name);
      if (attr === 'sandbox') {
        return ['allow-downloads', 'allow-forms', 'allow-modals', 'allow-popups', 'allow-popups-to-escape-sandbox', 'allow-same-origin', 'allow-scripts',
          'allow-top-navigation', 'allow-top-navigation-by-user-activation', 'allow-top-navigation-to-custom-protocols'].includes(name);
      }
      throw new TypeError('The attribute has no list of supported tokens');
    },
    get value() { const t = tokensOf(this); return $.attr(t.el, t.attr) || ''; },
    set value(v) { $.owner(this, 'tokens'); v = str(v); const t = tokensOf(this); $.setAttr(t.el, t.attr, v); },
    toString() { const t = tokensOf(this); return $.attr(t.el, t.attr) || ''; },
  });

  // ---- Geometry ----

  const { DOMRect } = win;
  const rectLists = S.listClass('DOMRectList');
  S.domRectList = (list) => { const rects = S.rectList(list); return rectLists.make(() => rects); };

  const computed = (el, name) => $.collection(el, 'computed').getPropertyValue(name);
  const px = (el, name) => parseFloat(computed(el, name)) || 0;
  const isRoot = (el) => el === doc.documentElement;
  // `r` is the result of `$.rect(el)`. An element without a box has no offset parent.
  const offsetParent = (el, r) => {
    if (r[6] === 0 || el === doc.body || isRoot(el)) return null;
    let p = parentElementOf(el);
    // A box with a transform or with a filter contains the fixed boxes in it. The viewport is not an offset parent.
    if (computed(el, 'position') === 'fixed') {
      while (p && !$.containsFixed(p)) p = parentElementOf(p);
      return p;
    }
    // A cell or a table is the offset parent of a box that is not positioned.
    const flow = computed(el, 'position') === 'static';
    while (p && p !== doc.body && computed(p, 'position') === 'static' && !$.containsFixed(p) && !(flow && ['td', 'th', 'table'].includes(localNameOf(p)))) p = parentElementOf(p);
    return p;
  };
  // The used width of a border, without the zoom: 0 is the left one, 1 the top, 2 the right, and 3 the bottom. `r` is the
  // result of `$.rect(el)`. The border of a table and of its cells can be a half of a collapsed border.
  const BORDERS = ['border-left-width', 'border-top-width', 'border-right-width', 'border-bottom-width'];
  const border = (el, r, i) => r[15] > 1 ? r[16 + i] / r[11] : px(el, BORDERS[i]);
  // The distance from the edge of the padding box of the offset parent, in the lengths of the element: `r[11]` is the
  // zoom of the element.
  const offsetOf = (el, i) => {
    const r = $.rect(el), p = offsetParent(el, r);
    if (r[6] === 3) return 0;
    if (p === null) return Math.round(r[i] / (r[11] || 1));
    const q = $.rect(p);
    return Math.round((r[i] - q[i] - border(p, q, i - 4) * (q[11] || 1)) / r[11]);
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
    const viewport = el === null || $.viewportElement(el) === 3;
    const [left, top] = viewport ? $.viewport().slice(3, 5) : $.scroll(el);
    x = x === undefined ? left : by ? left + x : x;
    y = y === undefined ? top : by ? top + y : y;
    if (viewport) $.scrollTo(x, y, behavior, by); else $.setScroll(el, x, y, behavior, by);
  };
  // The size of the padding box. The size and the sides of an inline box are zero.
  const paddingSize = (el, i) => {
    const r = $.rect(el);
    if (r[6] !== 1) return 0;
    return Math.max(0, Math.round(r[2 + i] - border(el, r, i) - border(el, r, 2 + i) - r[12 + i]));
  };
  // The client size of a table contains its borders and its captions, as in each browser.
  const clientSize = (el, i) => {
    if ($.viewportElement(el) & 1) return $.viewport()[i];
    const r = $.rect(el);
    return r[15] & 1 ? Math.round(r[2 + i]) : paddingSize(el, i);
  };
  mix(EP, {
    getBoundingClientRect() { const r = $.rect(this); return new DOMRect(r[7], r[8], r[9], r[10]); },
    getClientRects() { return S.domRectList($.rects(this)); },
    get clientWidth() { return clientSize(this, 0); },
    get clientHeight() { return clientSize(this, 1); },
    get clientLeft() { const r = $.rect(this); return r[6] !== 1 ? 0 : Math.round(border(this, r, 0) + r[14]); },
    get clientTop() { const r = $.rect(this); return r[6] !== 1 ? 0 : Math.round(border(this, r, 1)); },
    // The size of the scrollable overflow: the client size and the part of the content that is not in it.
    get scrollWidth() { return $.viewportElement(this) === 3 ? $.viewport()[5] : paddingSize(this, 0) + Math.round($.scrollArea(this)[0]); },
    get scrollHeight() { return $.viewportElement(this) === 3 ? $.viewport()[6] : paddingSize(this, 1) + Math.round($.scrollArea(this)[1]); },
    get scrollLeft() { return $.viewportElement(this) === 3 ? $.viewport()[3] : $.scroll(this)[0]; },
    set scrollLeft(v) { v = num(v); if ($.viewportElement(this) === 3) $.scrollTo(v, $.viewport()[4]); else $.setScroll(this, v, $.scroll(this)[1]); },
    get scrollTop() { return $.viewportElement(this) === 3 ? $.viewport()[4] : $.scroll(this)[1]; },
    set scrollTop(v) { v = num(v); if ($.viewportElement(this) === 3) $.scrollTo($.viewport()[3], v); else $.setScroll(this, $.scroll(this)[0], v); },
    scrollIntoView(arg = undefined) {
      if (arg === null) arg = {};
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
    checkVisibility(options = undefined) {
      // The members of the dictionary in lexicographical order. `contentVisibilityAuto` changes nothing: the engine
      // always lays out the content of `content-visibility: auto`.
      const opacity = !!member(options, 'checkOpacity'), visibility = !!member(options, 'checkVisibilityCSS');
      member(options, 'contentVisibilityAuto');
      const opacityToo = !!member(options, 'opacityProperty'), visibilityToo = !!member(options, 'visibilityProperty');
      return $.checkVisibility(this, opacity || opacityToo, visibility || visibilityToo);
    },
    scroll(x = undefined, y) { scrollTarget(this, scrollPoint(x, y), false); },
    scrollTo(x = undefined, y) { scrollTarget(this, scrollPoint(x, y), false); },
    scrollBy(x = undefined, y) { scrollTarget(this, scrollPoint(x, y), true); },
    // The function of Chrome and of Safari: it moves only an element that does not show.
    scrollIntoViewIfNeeded(center = true) {
      $.attr(this, 'id');
      const r = $.rect(this), v = $.viewport(), out = (i) => r[7 + i] < 0 || r[7 + i] + r[9 + i] > v[i];
      let hidden = out(0) || out(1);
      for (let p = parentElementOf(this); p !== null && !hidden; p = parentElementOf(p)) {
        if (computed(p, 'overflow-y') === 'visible' && computed(p, 'overflow-x') === 'visible') continue;
        const q = $.rect(p);
        hidden = [0, 1].some((i) => r[7 + i] < q[7 + i] || r[7 + i] + r[9 + i] > q[7 + i] + q[9 + i]);
      }
      if (hidden) $.scrollIntoView(this, center ? 1 : 3, center ? 1 : 3, 0);
    },
    get currentCSSZoom() { return $.rect(this)[11] || 1; },
  });
  mix(P('HTMLElement'), {
    get offsetParent() { return offsetParent(this, $.rect(this)); },
    get offsetWidth() { return Math.round($.rect(this)[2]); },
    get offsetHeight() { return Math.round($.rect(this)[3]); },
    get offsetLeft() { return offsetOf(this, 4); },
    get offsetTop() { return offsetOf(this, 5); },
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
      text = $.trusted(0, text, 'Element insertAdjacentHTML', this);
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

  // `reflect.rs` has the table of the attributes that only reflect a content attribute.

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
  // ---- HTML elements ----

  const urlParts = ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  // `HTMLHyperlinkElementUtils` (HTML, 4.6.3). `$.linkPart(el, part)` gives a part of the URL of the link, and
  // `$.setLinkPart(el, part, value)` writes the changed URL into the attribute.
  for (const name of ['HTMLAnchorElement', 'HTMLAreaElement']) {
    const link = (v) => {
      if (!isNode(v) || !$.isHtml(v, name === 'HTMLAreaElement' ? 'area' : 'a')) throw new TypeError('Illegal invocation');
      return v;
    };
    mix(P(name), {
      get origin() { return $.linkPart(link(this), 'origin'); },
      get protocol() { return $.linkPart(link(this), 'protocol'); },
      set protocol(v) { $.setLinkPart(link(this), 'protocol', usv(v)); },
      get username() { return $.linkPart(link(this), 'username'); },
      set username(v) { $.setLinkPart(link(this), 'username', usv(v)); },
      get password() { return $.linkPart(link(this), 'password'); },
      set password(v) { $.setLinkPart(link(this), 'password', usv(v)); },
      get host() { return $.linkPart(link(this), 'host'); },
      set host(v) { $.setLinkPart(link(this), 'host', usv(v)); },
      get hostname() { return $.linkPart(link(this), 'hostname'); },
      set hostname(v) { $.setLinkPart(link(this), 'hostname', usv(v)); },
      get port() { return $.linkPart(link(this), 'port'); },
      set port(v) { $.setLinkPart(link(this), 'port', usv(v)); },
      get pathname() { return $.linkPart(link(this), 'pathname'); },
      set pathname(v) { $.setLinkPart(link(this), 'pathname', usv(v)); },
      get search() { return $.linkPart(link(this), 'search'); },
      set search(v) { $.setLinkPart(link(this), 'search', usv(v)); },
      get hash() { return $.linkPart(link(this), 'hash'); },
      set hash(v) { $.setLinkPart(link(this), 'hash', usv(v)); },
      toString() { return $.linkPart(link(this), 'href'); },
    });
  }
  mix(P('HTMLAnchorElement'), { get text() { return textOf(this); }, set text(v) { setTextOf(node(this), str(v)); } });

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
  // The text with a `br` element for each end of a line ("rendered text fragment").
  const textFragment = (text) => {
    const f = doc.createDocumentFragment();
    text.split(/\r\n|\r|\n/).forEach((line, i) => {
      if (i > 0) $.insert(f, doc.createElement('br'), null);
      if (line !== '') $.insert(f, doc.createTextNode(line), null);
    });
    return f;
  };
  // "Merge with the next text node".
  const joinText = (n) => {
    const next = nextOf(n);
    if (next === null || $.kind(next) !== 3) return;
    const text = dataOf(n);
    $.editData(n, text + dataOf(next), text.length, 0);
    $.remove(next);
  };
  mix(P('HTMLElement'), {
    get innerText() { return $.innerText(this); },
    set innerText(v) {
      const f = textFragment(v === null ? '' : str(v));
      for (const c of listArray(childNodesOf(this))) $.remove(c);
      $.insert(this, f, null);
    },
    get outerText() { return $.innerText(this); },
    // HTML, 3.2.7: the text goes into the place of the element, and it joins the text nodes next to it.
    set outerText(v) {
      node(this);
      v = v === null ? '' : str(v);
      const parent = parentOf(this);
      if (parent === null) fail('NoModificationAllowedError', 'The element has no parent');
      const next = nextOf(this), previous = previousOf(this), f = textFragment(v);
      if (firstOf(f) === null) $.insert(f, doc.createTextNode(''), null);
      tree.replaceChild(parent, f, this);
      if (next !== null && $.kind(previousOf(next)) === 3) joinText(previousOf(next));
      if (previous !== null && $.kind(previous) === 3) joinText(previous);
    },
    get tabIndex() { return tabIndexOf(this) ?? (tabDefaults.some((name) => $.isHtml(this, name)) || isDetailsSummary(this) || $.editable(this) === 2 ? 0 : -1); },
    set tabIndex(v) { setTabIndex(this, v); },
    focus(options = undefined) { $.focus(this, preventScroll(options)); },
    blur() { $.blur(this); },
    click() {
      if ($.attr(this, 'disabled') !== null && ['button', 'input', 'select', 'textarea'].includes(localNameOf(this))) return;
      if (!$.clicking(this, true)) return;
      // The one event of the bindings that is not trusted.
      P('EventTarget').dispatchEvent.call(this, new PointerEvent('click', { __proto__: null, bubbles: true, cancelable: true, composed: true, view: win }));
      $.clicking(this, false);
    },
  });

  mix(P('MathMLElement'), {
    get tabIndex() { return tabIndexOf(this) ?? -1; },
    set tabIndex(v) { setTabIndex(this, v); },
    focus(options = undefined) { $.focus(this, preventScroll(options)); },
    blur() { $.blur(this); },
  });
  // An SVG element has the style, the data attributes, the focus, and the event handlers of an HTML element.
  // `svg.js` has the members of the interfaces of the SVG elements.
  mix(P('SVGElement'), {
    // The SVG `a` element is focusable without the attribute.
    get tabIndex() { return tabIndexOf(this) ?? (localNameOf(this) === 'a' ? 0 : -1); },
    set tabIndex(v) { setTabIndex(this, v); },
    focus(options = undefined) { $.focus(this, preventScroll(options)); },
    blur() { $.blur(this); },
    get ownerSVGElement() { $.attr(this, 'id'); const p = parentOf(this); return p !== null && $.kind(p) === 1 ? EP.closest.call(p, 'svg') : null; },
  });

  // Tables.
  const insertAt = (parent, list, index, make) => {
    const i = index === undefined ? -1 : num(index) | 0;
    if (i < -1 || i > list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    const el = make();
    $.insert(parent, el, i === -1 || i === list.length ? null : list[i]);
    return el;
  };
  const removeChildNamed = (el, name) => { const c = childNamed(el, name); if (c !== null) $.remove(c); };
  const deleteAt = (list, index) => {
    let i = num(index) | 0;
    if (i < -1 || i >= list.length) fail('IndexSizeError', 'The index is not in the range of the rows or the cells');
    if (i === -1) i = list.length - 1;
    if (i >= 0) $.remove(list[i]);
  };
  const childNamed = (el, name) => listArray(childrenOf(el)).find((c) => localNameOf(c) === name) ?? null;
  const section = (table, name, made) => {
    let el = made === undefined ? childNamed(table, name) : null;
    if (el === null) {
      el = made === undefined ? doc.createElement(name) : made;
      // A `thead` goes before the first row group, a `caption` is the first child, and a `tfoot` is the last child.
      const before = name === 'caption' ? firstOf(table) : name === 'thead' ? listArray(childrenOf(table)).find((c) => !['caption', 'colgroup'].includes(localNameOf(c))) ?? null : null;
      $.insert(table, el, before);
    }
    return el;
  };
  // An assignment to `caption`, `tHead`, and `tFoot` (HTML, 4.9.1).
  const setSection = (table, name, v) => {
    html(table, 'table');
    if (v !== null && v !== undefined) {
      if (!isNode(v) || (name === 'caption' ? !$.isHtml(v, name) : !['thead', 'tbody', 'tfoot'].some((t) => $.isHtml(v, t)))) throw new TypeError('The value is not a part of a table of this kind');
      if (!$.isHtml(v, name)) fail('HierarchyRequestError', `The element is not a ${name} element`);
    }
    const old = childNamed(table, name);
    if (old !== null && old !== v) $.remove(old);
    if (v !== null && v !== undefined) section(table, name, v);
  };
  mix(P('HTMLTableElement'), {
    get rows() { return sameList(html(this, 'table'), 'tableRows'); },
    get tBodies() { return sameList(html(this, 'table'), 'tBodies'); },
    get caption() { $.attr(this, 'id'); return childNamed(this, 'caption'); },
    set caption(v) { setSection(this, 'caption', v); },
    get tHead() { $.attr(this, 'id'); return childNamed(this, 'thead'); },
    set tHead(v) { setSection(this, 'thead', v); },
    get tFoot() { $.attr(this, 'id'); return childNamed(this, 'tfoot'); },
    set tFoot(v) { setSection(this, 'tfoot', v); },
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
    insertRow(index = undefined) {
      const i = index === undefined ? -1 : num(index) | 0;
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
    get rows() { $.attr(this, 'id'); return sameList(this, 'sectionRows'); },
    insertRow(index = undefined) { return insertAt(this, $.collection(this, 'sectionRows'), index, () => doc.createElement('tr')); },
    deleteRow(index) { deleteAt($.collection(this, 'sectionRows'), index); },
  });
  const isSection = (el) => ['thead', 'tbody', 'tfoot'].includes(localNameOf(el)) && $.isHtml(el, localNameOf(el));
  // The parent of an element, or null if the parent is not an element.
  const parentElement = (el) => { const p = parentOf(el); return p !== null && $.kind(p) === 1 ? p : null; };
  mix(P('HTMLTableRowElement'), {
    get cells() { return sameList(html(this, 'tr'), 'cells'); },
    get rowIndex() {
      let t = parentElement(html(this, 'tr'));
      if (t !== null && isSection(t)) t = parentElement(t);
      return t !== null && $.isHtml(t, 'table') ? $.placeOf(sameList(t, 'tableRows'), this) : -1;
    },
    get sectionRowIndex() {
      const p = parentElement(html(this, 'tr'));
      if (p === null) return -1;
      return isSection(p) ? $.placeOf(sameList(p, 'sectionRows'), this) : $.isHtml(p, 'table') ? $.placeOf(sameList(p, 'tableRows'), this) : -1;
    },
    insertCell(index = undefined) { return insertAt(this, $.collection(this, 'cells'), index, () => doc.createElement('td')); },
    deleteCell(index) { deleteAt($.collection(this, 'cells'), index); },
  });
  mix(P('HTMLTableCellElement'), {
    get cellIndex() { $.attr(this, 'id'); const p = parentElement(this); return p !== null && $.isHtml(p, 'tr') ? $.placeOf(sameList(p, 'cells'), this) : -1; },
  });

  // A `details` element. Rust records each change of the `open` attribute and keeps the name groups
  // (`dom::details_after_open`). The `toggle` events of the changes of one task run in one later task, and an
  // element that changed back gets no event.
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
  Object.assign(S, { enumMember, ToggleEvent });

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
  // The labels of a control: the same `NodeList` while the labels are the same.
  const labelLists = new WeakMap();
  const labels = (el) => {
    const now = listArray(querySelectorAll.call(scope(el), 'label')).filter((l) => labelControl(l) === el);
    const old = labelLists.get(el);
    if (old !== undefined && listLength(old) === now.length && now.every((l, i) => listItem(old, i) === l)) return old;
    const list = $.collection(el, 'static', now);
    labelLists.set(el, list);
    return list;
  };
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
  // One `ValidityState` for each element: its members read the state of the element.
  let flagsOf;
  class ValidityState {
    #read;
    constructor(...args) { if (args[0] !== secret) throw new TypeError('Illegal constructor'); this.#read = args[1]; }
    static { flagsOf = (v) => v.#read(); }
  }
  $.fields(ValidityState.prototype, [...Object.keys(noFlags()), 'valid'], (v) => flagsOf(v));
  tag(ValidityState, 'ValidityState');
  expose('ValidityState', ValidityState);
  const validityStates = new WeakMap();
  const validityState = S.validityState = (el, read) => {
    let state = validityStates.get(el);
    if (state === undefined) validityStates.set(el, state = new ValidityState(secret, () => read(el)));
    return state;
  };
  const validation = {
    get willValidate() { return $.page('willValidate', this); },
    get validity() { $.attr(this, 'id'); return validityState(this, validity); },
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
  const barredFlags = (el) => {
    const v = noFlags();
    v.customError = $.control(el, 'customValidity') !== '';
    v.valid = !v.customError;
    return v;
  };
  const barred = {
    get willValidate() { $.attr(this, 'id'); return false; },
    get validity() { $.attr(this, 'id'); return validityState(this, barredFlags); },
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
  hooks.tokens = sameList;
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

  // The document of the frame, if it is an SVG file.
  const contentTypeOf = Object.getOwnPropertyDescriptor(P('Document'), 'contentType').get;
  const frameDocument = Object.getOwnPropertyDescriptor(P('HTMLIFrameElement'), 'contentDocument');
  mix(P('HTMLIFrameElement'), {
    getSVGDocument() { const d = frameDocument.get.call(this); return d !== null && contentTypeOf.call(d) === 'image/svg+xml' ? d : null; },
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
  handlers(P('HTMLFrameSetElement'), bodyHandlers, win);

  const dateTime = Date.prototype.getTime;
  // The selection of a text control (HTML, 4.10.20). An `input` element of another type has no selection that a
  // script can read: the getters give null, and the other members throw.
  const selects = (el) => !$.isHtml(el, 'input') || ['text', 'search', 'url', 'tel', 'password'].includes(inputType(el));
  const mustSelect = (el) => { if (!selects(el)) fail('InvalidStateError', 'An input element of this type has no selection'); return $.page('selection', el); };
  const DIRECTIONS = ['none', 'forward', 'backward'];
  const directionOf = (v) => { const i = DIRECTIONS.indexOf(v); return i < 0 ? 0 : i; };
  const selectRange = (el, start, end, direction) => $.page('setSelection', el, start, end, direction);
  const selection = {
    select() { selectRange(this, 0, $.control(this, 'value').length, 0); },
    setSelectionRange(start, end, direction = undefined) {
      $.attr(this, 'id');
      [start, end] = [num(start) >>> 0, num(end) >>> 0];
      if (direction !== undefined) direction = str(direction);
      mustSelect(this);
      selectRange(this, start, end, directionOf(direction));
    },
    setRangeText(text, start = undefined, end, mode = 'preserve') {
      $.attr(this, 'id');
      if (arguments.length === 0 || arguments.length === 2) throw new TypeError('The function needs 1, 3, or 4 arguments');
      text = str(text);
      const whole = arguments.length === 1;
      if (!whole) [start, end] = [num(start) >>> 0, num(end) >>> 0];
      mode = str(mode);
      if (!['select', 'start', 'end', 'preserve'].includes(mode)) throw new TypeError(`'${mode}' is not a selection mode`);
      let [a, b] = mustSelect(this);
      if (whole) [start, end] = [a, b];
      if (start > end) fail('IndexSizeError', 'The start is after the end');
      // As in Chrome, the selection uses the length of the text of the script.
      const lines = $.isHtml(this, 'textarea') ? text.replace(/\r\n?/g, '\n') : text;
      const value = $.control(this, 'value');
      start = Math.min(start, value.length);
      end = Math.min(end, value.length);
      $.setControl(this, 'value', value.slice(0, start) + lines + value.slice(end));
      const last = start + text.length, change = text.length - (end - start);
      if (mode === 'select') [a, b] = [start, last];
      else if (mode === 'start') a = b = start;
      else if (mode === 'end') a = b = last;
      else {
        a = a > end ? a + change : a > start ? start : a;
        b = b > end ? b + change : b > start ? last : b;
      }
      selectRange(this, a, b, 0);
    },
    get selectionStart() { $.attr(this, 'id'); return selects(this) ? $.page('selection', this)[0] : null; },
    set selectionStart(v) { v = num(v) >>> 0; const [, end, d] = mustSelect(this); selectRange(this, v, Math.max(v, end), d); },
    get selectionEnd() { $.attr(this, 'id'); return selects(this) ? $.page('selection', this)[1] : null; },
    set selectionEnd(v) { v = num(v) >>> 0; const [start, , d] = mustSelect(this); selectRange(this, start, v, d); },
    get selectionDirection() { $.attr(this, 'id'); return selects(this) ? DIRECTIONS[$.page('selection', this)[2]] : null; },
    set selectionDirection(v) { v = str(v); const [start, end] = mustSelect(this); selectRange(this, start, end, directionOf(v)); },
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
      v ??= null;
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
  // HTML Standard: strip and collapse ASCII white space.
  const optionText = (o) => trimAscii(textOf(o)).split(/[\t\n\f\r ]+/).join(' ');
  const isRadio = (el) => $.isHtml(el, 'input') && inputType(el) === 'radio';
  const selectIndex = (select, i) => { $.selectOnly(select, listItem(optionsOf(select), i) ?? null); };
  const addOption = (select, option, before) => {
    if (!isNode(option) || (!$.isHtml(option, 'option') && !$.isHtml(option, 'optgroup'))) throw new TypeError('The value is not an option element or an optgroup element');
    // `(HTMLElement or long)?`: a value that is not a node is a number.
    if (before !== null && before !== undefined && !isNode(before)) before = listItem(optionsOf(select), num(before) | 0) ?? null;
    if (before === undefined) before = null;
    if (before !== null && (before === select || !tree.contains(select, before))) fail('NotFoundError', 'The element is not in the select element');
    if (before !== option) $.insert(before === null ? select : parentOf(before), option, before);
  };
  const removeOption = (select, i) => { const o = listItem(optionsOf(select), i); if (i >= 0 && o) $.remove(o); };
  // As in Chrome, a `select` element gets at most 100000 options in this way.
  const setOptionCount = (select, count) => {
    const old = listLength(optionsOf(select));
    if (count > old) {
      if (count <= 100000) for (let i = old; i < count; i++) $.insert(select, doc.createElement('option'), null);
    } else if (count < old) for (const o of listArray(optionsOf(select)).slice(count)) $.remove(o);
  };
  hooks.setOption = (select, i, option) => {
    if (option === null || option === undefined) { removeOption(select, i); return; }
    if (!isNode(option) || !$.isHtml(option, 'option')) throw new TypeError('The value is not an option element');
    const count = listLength(optionsOf(select));
    if (i < count) { const old = listItem(optionsOf(select), i); if (old !== option) tree.replaceChild(parentOf(old), option, old); return; }
    if (i >= 100000) return;
    setOptionCount(select, i);
    $.insert(select, option, null);
  };
  mix(P('HTMLSelectElement'), {
    get type() { return $.attr(this, 'multiple') !== null ? 'select-multiple' : 'select-one'; },
    get options() { return optionsOf(html(this, 'select')); },
    get length() { return listLength(optionsOf(this)); },
    set length(v) { setOptionCount(html(this, 'select'), num(v) >>> 0); },
    item(i) { return listItem(optionsOf(this), num(i) >>> 0) ?? null; },
    namedItem(name) { return P('HTMLCollection').namedItem.call(optionsOf(this), name); },
    get selectedOptions() { return sameList(html(this, 'select'), 'selectedOptions'); },
    get selectedIndex() { return $.selectedIndex(html(this, 'select')); },
    set selectedIndex(v) { html(this, 'select'); v = num(v) | 0; selectIndex(this, v); },
    get value() { return $.control(html(this, 'select'), 'value'); },
    set value(v) {
      v = str(v);
      $.selectOnly(this, listArray(optionsOf(html(this, 'select'))).find((o) => $.control(o, 'value') === v) ?? null);
    },
    add(option, before = null) { addOption(html(this, 'select'), option, before); },
    // Without an argument: the function of `ChildNode`.
    remove(index = undefined) {
      if (arguments.length === 0) childNode.remove.call(this);
      else removeOption(html(this, 'select'), num(index) | 0);
    },
  });
  // The members of a list of options change the `select` element (HTML, 2.6.4.3).
  const ownerSelect = (list) => $.owner(list, 'options');
  mix(P('HTMLOptionsCollection'), {
    get length() { ownerSelect(this); return listLength(this); },
    set length(v) { setOptionCount(ownerSelect(this), num(v) >>> 0); },
    get selectedIndex() { return $.selectedIndex(ownerSelect(this)); },
    set selectedIndex(v) { v = num(v) | 0; selectIndex(ownerSelect(this), v); },
    add(option, before = null) { addOption(ownerSelect(this), option, before); },
    remove(index) { removeOption(ownerSelect(this), num(index) | 0); },
  });
  // The radio buttons of a form with one name (HTML, 2.6.4.2).
  mix(P('RadioNodeList'), {
    get value() {
      $.owner(this, 'controls');
      const on = listArray(this).find((el) => isRadio(el) && $.control(el, 'checked'));
      return on === undefined ? '' : inputValue(on);
    },
    set value(v) {
      $.owner(this, 'controls');
      v = str(v);
      const el = listArray(this).find((el) => isRadio(el) && inputValue(el) === v);
      if (el !== undefined) $.setControl(el, 'checked', true);
    },
  });
  Object.defineProperty(P('HTMLSelectElement'), Symbol.iterator, { value() { return items(optionsOf(this)); }, writable: true, configurable: true });
  // The `select` element of an option: its nearest ancestor with this name.
  const selectOf = (option) => EP.closest.call(option, 'select');
  mix(P('HTMLOptionElement'), {
    // HTML, 4.10.10: the form owner of the `select` element of the option.
    get form() { $.attr(this, 'id'); const s = selectOf(this); return s === null ? null : $.control(s, 'form'); },
    get value() { return $.control(this, 'value'); },
    set value(v) { $.setAttr(this, 'value', str(v)); },
    get text() { return optionText(this); },
    set text(v) { setTextOf(node(this), str(v)); },
    get label() { return $.attr(this, 'label') ?? optionText(this); },
    set label(v) { $.setAttr(this, 'label', str(v)); },
    get selected() { return $.control(this, 'selected'); },
    set selected(v) { $.setControl(this, 'selected', Boolean(v)); },
    get index() { const s = selectOf(this); return s ? $.placeOf(optionsOf(s), this) : 0; },
  });
  mix(P('HTMLLabelElement'), {
    get control() { return labelControl(node(this)); },
  });
  mix(P('HTMLFormElement'), {
    get elements() { return $.collection(formThis(this), 'formElements'); },
    get length() { return listLength($.collection(formThis(this), 'formElements')); },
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
  // An `unsigned long` that reflects an attribute: a value above the range sets the default 0 (HTML, 2.6.1).
  const setSize = (el, name, v) => { v = num(v) >>> 0; $.setAttr(el, name, String(v > MAX ? 0 : v)); };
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
    set width(v) { setSize(this, 'width', v); },
    get height() { return inputImageSize(node(this), 1); },
    set height(v) { setSize(this, 'height', v); },
  });
  const imagePlace = (el, i) => {
    html(el, 'img');
    return $.image('rendered', el) ? Math.floor($.rect(el)[7 + i] + $.viewport()[3 + i]) : 0;
  };
  mix(P('HTMLImageElement'), {
    get width() { return imageSize(node(this), 0); },
    set width(v) { setSize(this, 'width', v); },
    get height() { return imageSize(node(this), 1); },
    set height(v) { setSize(this, 'height', v); },
    get complete() { return $.image('info', this)[0]; },
    get naturalWidth() { return $.image('info', this)[1]; },
    get naturalHeight() { return $.image('info', this)[2]; },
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
    // CSSOM View: the place of the border box in the page. An image without a box gives 0.
    get x() { return imagePlace(this, 0); },
    get y() { return imagePlace(this, 1); },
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
    set text(v) { $.scriptText(this, v, 'text'); },
    // The members of `HTMLElement` and `Node` have setters of their own here: the text of a script is a sink.
    get textContent() { return textOf(this); },
    set textContent(v) { $.scriptText(this, v, 'textContent'); },
    get innerText() { return $.innerText(this); },
    set innerText(v) { $.scriptText(this, v, 'innerText'); },
    get async() { return $.attr(this, 'async') !== null || $.forceAsync(this); },
    set async(v) { $.clearForceAsync(this); $.setAttr(this, 'async', v ? '' : null); },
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
    $.setControl(el, 'firstSelected', Boolean(selected));
  });

  // ---- Location ----

  // A navigation to a fragment of the document is done in the call (`S.fragmentNavigation`). The page does each other
  // navigation after the current task (`Page::navigate_with`). A URL that does not parse is a
  // SyntaxError (HTML Standard, `Location`). A document whose base URL is not a URL (the path of a local file)
  // gives the text to the page.
  // `from`: the result of `$.caller()` in the member that the script called (`policy::caller_permits_url`).
  const go = (url, from, replace = false, hash = false) => {
    const text = usv(url);
    const parsed = $.url(text);
    if (parsed === null && $.url('') !== null) fail('SyntaxError', 'The URL is not valid');
    if (parsed !== null && S.fragmentNavigation(parsed[0], replace, hash)) return;
    $.page('navigate', text, replace, hash, from);
  };
  S.goTo = go;
  class Location {
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
  }
  const location = new Location(secret);
  const here = (v) => { if (v !== location) throw new TypeError('Illegal invocation'); };
  const part = (i) => { const u = $.url(); return u ? u[i] : i === 0 ? $.documentURL() : ''; };
  const href = () => part(0);
  const setPart = (name, v) => {
    v = usv(v);
    const u = $.urlSet(href(), name, v);
    if (u === null) $.log('warn', `A script set location.${name}. The page cannot change this part of the URL.`);
    else go(u[0]);
  };
  // The members are on the object, and a script cannot change them (Web IDL, `[LegacyUnforgeable]`).
  mix(location, {
    get href() { here(this); return href(); },
    set href(v) { here(this); go(v, $.caller()); },
    get origin() { here(this); return part(8); },
    get protocol() { here(this); return part(1); },
    set protocol(v) { here(this); setPart('protocol', v); },
    get host() { here(this); return part(2); },
    set host(v) { here(this); setPart('host', v); },
    get hostname() { here(this); return part(3); },
    set hostname(v) { here(this); setPart('hostname', v); },
    get port() { here(this); return part(4); },
    set port(v) { here(this); setPart('port', v); },
    get pathname() { here(this); return part(5); },
    set pathname(v) { here(this); setPart('pathname', v); },
    get search() { here(this); return part(6); },
    set search(v) { here(this); setPart('search', v); },
    get hash() { here(this); return part(7); },
    set hash(v) { here(this); go(href().split('#')[0] + '#' + usv(v).replace(/^#/, ''), undefined, false, true); },
    get ancestorOrigins() { here(this); return ancestors ??= S.stringList($.ancestorOrigins()); },
    assign(url) { here(this); go(url, $.caller()); },
    reload() { here(this); $.page('reload'); },
    replace(url) { here(this); go(url, $.caller(), true); },
    toString() { here(this); return href(); },
  }, true);
  let ancestors;
  Object.defineProperty(location, 'valueOf', { value: Object.prototype.valueOf });
  Object.defineProperty(location, Symbol.toPrimitive, { value: undefined });
  class History {
    #own = true;
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    get length() { this.#own; return $.page('historyLength'); }
    get scrollRestoration() { this.#own; return $.state('manualScroll') ? 'manual' : 'auto'; }
    set scrollRestoration(v) { this.#own; v = str(v); if (v === 'auto' || v === 'manual') $.state('manualScroll', v === 'manual'); }
    go(delta = 0) { this.#own; $.page('go', Math.trunc(num(delta)) || 0); }
    back() { this.#own; $.page('go', -1); }
    forward() { this.#own; $.page('go', 1); }
  }
  tag(Location, 'Location');
  tag(History, 'History');
  expose('History', History);
  expose('Location', Location);
  const history = S.history = new History(secret);
  mix(win, { get history() { return history; } });
  mix(win, { get location() { return location; }, set location(v) { go(v, $.caller()); } }, true);

  // ---- Document ----

  const createEventNames = { __proto__: null, event: Event, events: Event, htmlevents: Event, customevent: CustomEvent, uievent: UIEvent, uievents: UIEvent,
    mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, focusevent: FocusEvent };
  S.createEventNames = createEventNames;
  // The interfaces of the other files of the bindings (DOM, 4.5, `createEvent`).
  const LATER_EVENTS = { __proto__: null, svgevents: 'Event', compositionevent: 'CompositionEvent', messageevent: 'MessageEvent', storageevent: 'StorageEvent',
    hashchangeevent: 'HashChangeEvent', beforeunloadevent: 'BeforeUnloadEvent', dragevent: 'DragEvent', textevent: 'TextEvent' };
  // These two have no public constructor.
  const PRIVATE_EVENTS = ['beforeunloadevent', 'textevent'];
  // The result of the functions of `js/open.rs`: the name of an exception, or undefined.
  const written = (problem) => { if (problem !== undefined) fail(problem, 'The document cannot change its content with this method'); };
  // The text needs no check of Trusted Types only if each argument is a trusted value. Its text comes from the host data.
  const joined = (d, parts, name, end) => {
    docThis(d);
    let text = '';
    let all = parts.length > 0;
    for (let i = 0; i < parts.length; i++) {
      const trusted = $.trustedKind(parts[i]) === 0;
      text += trusted ? $.trusted(0, parts[i], '', d) : str(parts[i]);
      all = all && trusted;
    }
    return (all ? text : $.trusted(0, text, `Document ${name}`, d)) + end;
  };
  const docThis = (v) => { if (!isNode(v) || $.kind(v) !== 9) throw new TypeError('Illegal invocation'); return v; };
  const rootElementOf = (d) => documentElementOf.call(docThis(d));
  const bodyOf = (d) => Object.getOwnPropertyDescriptor(P('Document'), 'body').get.call(docThis(d));
  const DIRS = ['ltr', 'rtl', 'auto'];
  const twoDigits = (n) => (n < 10 ? '0' : '') + n;
  mix(P('Document'), {
    get defaultView() { return win; },
    get location() { return location; },
    set location(v) { go(v, $.caller()); },
    get URL() { return location.href; },
    get documentURI() { return location.href; },
    get domain() { return location.hostname; },
    // The setter changes nothing, because an origin has its own agent cluster. Only the host of the document and a
    // domain around it are possible.
    set domain(v) {
      v = str(v);
      const host = location.hostname;
      if (v === '' || this !== doc || (v !== host && !(v.includes('.') && host.endsWith('.' + v) && !/^[\d.]+$|^\[/.test(host)))) fail('SecurityError', `'${v}' is not a suffix of the host`);
    },
    get referrer() { return ''; },
    get characterSet() { return 'UTF-8'; },
    get charset() { return 'UTF-8'; },
    get inputEncoding() { return 'UTF-8'; },
    get hidden() { return false; },
    get visibilityState() { return 'visible'; },
    get scrollingElement() {
      // In quirks mode, the body stands for the viewport, if it is not a scroll container of its own.
      const root = documentElementOf.call(this);
      if (this !== doc || root === null || $.viewportElement(root) !== 4) return root;
      const body = bodyOf(this);
      return body !== null && $.viewportElement(body) === 3 ? body : null;
    },
    hasFocus() { return this === doc; },
    createEvent(name) {
      name = asciiLower(str(name));
      const C = createEventNames[name] ?? win[LATER_EVENTS[name]];
      if (!C) fail('NotSupportedError', 'The event interface is not supported');
      return $.blankEvent(new C(PRIVATE_EVENTS.includes(name) ? secret : ''));
    },
    open() {
      // Three arguments: `window.open` (HTML, "The document.open() method").
      if (arguments.length >= 3) {
        if (docThis(this) !== doc) fail('InvalidAccessError', 'The document has no window');
        return S.openWindow(arguments[0], arguments[1], arguments[2]);
      }
      written($.docOpen(this));
      return this;
    },
    close() { written($.docClose(this)); },
    // The members call the native functions themselves: `js/open.rs` finds the document of the script behind one
    // function of the bindings (`Vm::cross_realm_caller`).
    write() { const text = joined(this, arguments, 'write', ''); written($.docWrite(this, text)); },
    writeln() { const text = joined(this, arguments, 'writeln', '\n'); written($.docWrite(this, text)); },
    get all() { return sameList(docThis(this), 'all'); },
    get forms() { return sameList(docThis(this), 'forms'); },
    get images() { return sameList(docThis(this), 'images'); },
    get links() { return sameList(docThis(this), 'links'); },
    get scripts() { return sameList(docThis(this), 'scripts'); },
    get anchors() { return sameList(docThis(this), 'anchors'); },
    get embeds() { return sameList(docThis(this), 'embeds'); },
    get plugins() { return sameList(docThis(this), 'embeds'); },
    get applets() { return sameList(docThis(this), 'applets'); },
    // The obsolete functions that the standard keeps without an effect.
    clear() { docThis(this); },
    captureEvents() { docThis(this); },
    releaseEvents() { docThis(this); },
    get dir() {
      const el = rootElementOf(this), v = el === null || !$.isHtml(el, 'html') ? '' : asciiLower($.attr(el, 'dir') ?? '');
      return DIRS.includes(v) ? v : '';
    },
    set dir(v) { v = str(v); const el = rootElementOf(this); if (el !== null && $.isHtml(el, 'html')) $.setAttr(el, 'dir', v); },
    // `MM/DD/YYYY hh:mm:ss` in the local time: the `Last-Modified` header of the response, else the time now.
    get lastModified() {
      const t = this === doc ? $.lastModified() : null, d = t === null ? new Date() : new Date(t);
      return `${twoDigits(d.getMonth() + 1)}/${twoDigits(d.getDate())}/${d.getFullYear()} ${twoDigits(d.getHours())}:${twoDigits(d.getMinutes())}:${twoDigits(d.getSeconds())}`;
    },
    get webkitHidden() { docThis(this); return Reflect.get(P('Document'), 'hidden', this); },
    get webkitVisibilityState() { docThis(this); return Reflect.get(P('Document'), 'visibilityState', this); },
    get xmlVersion() { return $.isHtmlDocument(docThis(this)) ? null : '1.0'; },
    get xmlEncoding() { docThis(this); return null; },
    get xmlStandalone() { docThis(this); return false; },
    get rootElement() { const el = rootElementOf(this); return el !== null && el instanceof win.SVGSVGElement ? el : null; },
  });
  // The obsolete colors of a document reflect the attributes of its `body` element.
  for (const [name, attr] of [['fgColor', 'text'], ['bgColor', 'bgcolor'], ['linkColor', 'link'], ['vlinkColor', 'vlink'], ['alinkColor', 'alink']]) {
    Object.defineProperty(P('Document'), name, {
      get() { const b = bodyOf(this); return b === null ? '' : $.attr(b, attr) ?? ''; },
      set(v) { v = v === null ? '' : str(v); const b = bodyOf(this); if (b !== null) $.setAttr(b, attr, v); },
      enumerable: true, configurable: true,
    });
  }
  mix(EP, { get part() { $.attr(this, 'id'); return sameList(this, 'part'); }, set part(v) { $.setAttr(this, 'part', str(v)); } });

  // The names that a `with` statement does not take from a node (Web IDL, `[Unscopable]`): an event handler attribute
  // such as `onclick="remove()"` calls the function of the window.
  const CHILD = ['after', 'before', 'remove', 'replaceWith'], PARENT = ['append', 'prepend', 'replaceChildren'];
  for (const [name, list] of [['Element', [...CHILD, ...PARENT, 'slot']], ['CharacterData', CHILD], ['DocumentType', CHILD], ['Document', [...PARENT, 'fullscreen']], ['DocumentFragment', PARENT]]) {
    const names = { __proto__: null };
    for (const n of list.sort()) names[n] = true;
    Object.defineProperty(P(name), Symbol.unscopables, { value: names, configurable: true });
  }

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
    observe(target, options = undefined) {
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
  tag(MutationObserver, 'MutationObserver');
  expose('MutationObserver', MutationObserver);
  expose('WebKitMutationObserver', MutationObserver);
  expose('MutationRecord', MutationRecord);
  hooks.mutation = (...args) => notify(...args);

  // ---- Animation frames ----

  let frames = [];
  let nextFrame = 1;
  const requestFrame = (callback) => {
    if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
    const id = nextFrame++;
    frames.push({ id, callback });
    $.requestFrame();
    return id;
  };
  const cancelFrame = (id) => { id = num(id); frames = frames.filter((f) => f.id !== id); };
  mix(win, {
    requestAnimationFrame(callback) { return requestFrame(callback); },
    cancelAnimationFrame(handle) { cancelFrame(handle); },
    webkitRequestAnimationFrame(callback) { return requestFrame(callback); },
    webkitCancelAnimationFrame(handle) { cancelFrame(handle); },
  });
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
  expose('getComputedStyle', (el, pseudoElt = undefined) => {
    if (!isNode(el) || $.kind(el) !== 1) throw new TypeError('The argument is not an Element');
    // A value without `:` gives the style of the element (CSSOM, section 7.2).
    const pseudo = pseudoElt === undefined || pseudoElt === null ? '' : str(pseudoElt);
    return $.collection(el, 'computed', pseudo);
  });

  const mediaF = { media: '', matches: false };
  class MediaQueryListEvent extends Event {
    #d;
    constructor(type, init = undefined) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, mediaF); }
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
    // A change of the device can change the orientation of the screen too.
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
        orientationUpdate();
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
  handlers(MediaQueryList.prototype, ['change']);
  tag(MediaQueryList, 'MediaQueryList');
  expose('MediaQueryList', MediaQueryList);
  expose('matchMedia', (query) => new MediaQueryList(secret, str(query)));

  // The state of a document does not change: its URL keeps its origin.
  const secureContext = $.secureContext();
  let status = '';
  mix(win, {
    scroll(x = undefined, y = undefined) { scrollTarget(null, scrollPoint(x, y), false); },
    scrollTo(x = undefined, y = undefined) { scrollTarget(null, scrollPoint(x, y), false); },
    scrollBy(x = undefined, y = undefined) { scrollTarget(null, scrollPoint(x, y), true); },
    focus() {},
    blur() {},
    stop() { $.page('stop'); },
    // The page has one view, which is not a popup: a script cannot move it or change its size (CSSOM View, 4).
    moveTo(x, y) { num(x); num(y); },
    moveBy(x, y) { num(x); num(y); },
    resizeTo(width, height) { num(width); num(height); },
    resizeBy(width, height) { num(width); num(height); },
    // The HTML Standard says that these two do nothing.
    captureEvents() {},
    releaseEvents() {},
    get closed() { return false; },
    get isSecureContext() { return secureContext; },
    get crossOriginIsolated() { return false; },
    get originAgentCluster() { return false; },
    get name() { return $.windowName(); },
    set name(v) { $.windowName(str(v)); },
    get status() { return status; },
    set status(v) { status = str(v); },
    // No script opened the page.
    get opener() { return null; },
    set opener(v) { if (v !== null) Object.defineProperty(win, 'opener', { value: v, writable: true, enumerable: true, configurable: true }); },
  });
  class BarProp {
    #own = true;
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    // The page is not a popup (HTML, 7.2.2.5).
    get visible() { this.#own; return true; }
  }
  tag(BarProp, 'BarProp');
  expose('BarProp', BarProp);
  class External {
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    // The HTML Standard says that these two do nothing.
    AddSearchProvider() {}
    IsSearchProviderInstalled() {}
  }
  tag(External, 'External');
  expose('External', External);
  const external = new External(secret);
  $.replaceable({
    get innerWidth() { return $.viewportSize()[0]; },
    get innerHeight() { return $.viewportSize()[1]; },
    get outerWidth() { return $.viewportSize()[3]; },
    get outerHeight() { return $.viewportSize()[4]; },
    get devicePixelRatio() { return $.viewportSize()[2]; },
    get scrollX() { return $.viewport()[3]; },
    get scrollY() { return $.viewport()[4]; },
    get pageXOffset() { return $.viewport()[3]; },
    get pageYOffset() { return $.viewport()[4]; },
    get screenX() { return 0; },
    get screenY() { return 0; },
    get screenLeft() { return 0; },
    get screenTop() { return 0; },
    get length() { return $.frameCount(); },
    get origin() { return $.ownOrigin(); },
    get event() { return $.currentEvent(); },
    get external() { return external; },
    get clientInformation() { return S.navigator; },
    get visualViewport() { return visualViewport; },
    get screen() { return screen; },
  });
  for (const name of ['locationbar', 'menubar', 'personalbar', 'scrollbars', 'statusbar', 'toolbar']) {
    const bar = new BarProp(secret);
    $.replaceable({ get [name]() { return bar; } });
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
  handlers(VisualViewport.prototype, ['resize', 'scroll']);
  Object.defineProperty(VisualViewport.prototype, Symbol.toStringTag, { value: 'VisualViewport', configurable: true });
  expose('VisualViewport', VisualViewport);
  const visualViewport = new VisualViewport(secret);
  hooks.visualViewport = () => visualViewport;
  // The screen (CSSOM View, 4.3) and its orientation (Screen Orientation). The host gives the size of the screen.
  const orientationOf = () => { const s = $.viewportSize(); return s[3] >= s[4] ? 'landscape-primary' : 'portrait-primary'; };
  class ScreenOrientation extends win.EventTarget {
    #own = true;
    constructor() {
      if (arguments[0] !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get angle() { this.#own; return 0; }
    get type() { this.#own; return orientationOf(); }
    // The page cannot turn the screen.
    async lock(orientation) {
      this.#own;
      const given = str(orientation);
      if (!['any', 'natural', 'landscape', 'portrait', 'portrait-primary', 'portrait-secondary', 'landscape-primary', 'landscape-secondary'].includes(given)) throw new TypeError(`'${given}' is not an orientation`);
      fail('NotSupportedError', 'The device has no lock for the orientation');
    }
    unlock() { this.#own; }
  }
  tag(ScreenOrientation, 'ScreenOrientation');
  handlers(ScreenOrientation.prototype, ['change']);
  expose('ScreenOrientation', ScreenOrientation);
  const orientation = new ScreenOrientation(secret);
  let lastOrientation = orientationOf();
  const orientationUpdate = () => {
    const now = orientationOf(), before = lastOrientation;
    lastOrientation = now;
    if (before !== now) dispatch.call(orientation, new Event('change'));
  };
  class Screen extends win.EventTarget {
    #own = true;
    constructor() {
      if (arguments[0] !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get availWidth() { this.#own; return $.viewportSize()[3]; }
    get availHeight() { this.#own; return $.viewportSize()[4]; }
    get width() { this.#own; return $.viewportSize()[3]; }
    get height() { this.#own; return $.viewportSize()[4]; }
    get colorDepth() { this.#own; return 24; }
    get pixelDepth() { this.#own; return 24; }
    get availLeft() { this.#own; return 0; }
    get availTop() { this.#own; return 0; }
    get orientation() { this.#own; return orientation; }
  }
  tag(Screen, 'Screen');
  expose('Screen', Screen);
  const screen = new Screen(secret);

  S.location = location;
})
