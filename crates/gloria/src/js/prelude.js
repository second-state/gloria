// The part of the bindings that is JavaScript and that needs no document. The page evaluates this file one time
// for each document, and one time for each worker. The parts for a document are in `dom.js` and in the files after it.
// The value of the file is a function. Its argument `$` has the internal functions of Rust.
// The function returns the functions that Rust calls.
(function ($) {
  'use strict';
  const win = globalThis;
  // False in the global scope of a worker: it has no document.
  const dom = win.document !== undefined;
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
  const isNode = dom ? (v) => v !== null && typeof v === 'object' && $.kind(v) !== 0 : () => false;
  // The state of a node, with the getters of the start. A script can give a node its own `parentNode`,
  // `isConnected`, `ownerDocument`, `nodeName`, or `localName`. A getter of a script can give a false value, and
  // it must not run in an algorithm of the tree. `$.kind` gives the node type.
  const getterOf = (name, key) => (dom ? Object.getOwnPropertyDescriptor(P(name), key).get : undefined);
  const parentGet = getterOf('Node', 'parentNode'), connectedGet = getterOf('Node', 'isConnected'), ownerGet = getterOf('Node', 'ownerDocument');
  const nodeNameGet = getterOf('Node', 'nodeName'), localNameGet = getterOf('Element', 'localName');
  const parentOf = (n) => parentGet.call(n), connected = (n) => connectedGet.call(n), ownerOf = (n) => ownerGet.call(n);
  const nodeNameOf = (n) => nodeNameGet.call(n), localNameOf = (el) => localNameGet.call(el);
  const firstGet = getterOf('Node', 'firstChild'), lastGet = getterOf('Node', 'lastChild'), nextGet = getterOf('Node', 'nextSibling');
  const previousGet = getterOf('Node', 'previousSibling'), childNodesGet = getterOf('Node', 'childNodes'), parentElementGet = getterOf('Node', 'parentElement');
  const nodeValueGet = getterOf('Node', 'nodeValue'), childrenGet = getterOf('Element', 'children');
  const dataDesc = dom ? Object.getOwnPropertyDescriptor(P('CharacterData'), 'data') : undefined;
  const firstOf = (n) => firstGet.call(n), lastOf = (n) => lastGet.call(n), nextOf = (n) => nextGet.call(n), previousOf = (n) => previousGet.call(n);
  const childNodesOf = (n) => childNodesGet.call(n), parentElementOf = (n) => parentElementGet.call(n), nodeValueOf = (n) => nodeValueGet.call(n);
  const childrenOf = (el) => childrenGet.call(el);
  const dataOf = (n) => dataDesc.get.call(n), setDataOf = (n, v) => dataDesc.set.call(n, v);
  const textDesc = dom ? Object.getOwnPropertyDescriptor(P('Node'), 'textContent') : undefined;
  const textOf = (n) => textDesc.get.call(n), setTextOf = (n, v) => textDesc.set.call(n, v);
  // A collection (NodeList, HTMLCollection, DOMTokenList, NamedNodeMap) is an object that a script holds. The
  // getter `length` and the method `item` of the start work for each kind. `listArray` gives the items in a new
  // array of the bindings.
  const listLengthGet = getterOf('NodeList', 'length'), listItemFn = dom ? P('NodeList').item : undefined;
  const listLength = (list) => listLengthGet.call(list), listItem = (list, i) => listItemFn.call(list, i);
  const listArray = (list) => {
    const out = [];
    for (let i = 0, n = listLength(list); i < n; i++) out[i] = listItem(list, i);
    return out;
  };
  // The methods of the nodes. The bindings read a method from its interface when they call it: they see the
  // method of the start (a later part of the bindings can replace it, as `custom.js` does for `cloneNode`).
  const NodeP = dom ? P('Node') : undefined, ElementP = dom ? P('Element') : undefined;
  const tree = {
    contains: (a, b) => NodeP.contains.call(a, b),
    clone: (n, deep) => NodeP.cloneNode.call(n, deep),
    position: (a, b) => NodeP.compareDocumentPosition.call(a, b),
    root: (n) => NodeP.getRootNode.call(n),
    insertBefore: (parent, n, ref) => NodeP.insertBefore.call(parent, n, ref),
    appendChild: (parent, n) => NodeP.appendChild.call(parent, n),
    replaceChild: (parent, n, old) => NodeP.replaceChild.call(parent, n, old),
    removeChild: (parent, n) => NodeP.removeChild.call(parent, n),
    attributeNames: (el) => ElementP.getAttributeNames.call(el),
    clientRects: (el) => ElementP.getClientRects.call(el),
    boundingRect: (el) => ElementP.getBoundingClientRect.call(el),
  };
  // A buffer source of a script, with the getters of the start: a script can give a view its own `buffer`,
  // `byteOffset`, `byteLength`, or `length`, and a buffer its own `slice`. `viewParts` needs a value for which
  // `ArrayBuffer.isView` is true, and it gives [the name of the type or 'DataView', buffer, byteOffset,
  // byteLength, length].
  const getOf = (o, k) => Object.getOwnPropertyDescriptor(o, k).get;
  const typedProto = Object.getPrototypeOf(win.Uint8Array.prototype), viewProto = win.DataView.prototype;
  const typedName = getOf(typedProto, Symbol.toStringTag), typedBuffer = getOf(typedProto, 'buffer'), typedOffset = getOf(typedProto, 'byteOffset');
  const typedBytes = getOf(typedProto, 'byteLength'), typedLength = getOf(typedProto, 'length');
  const viewBuffer = getOf(viewProto, 'buffer'), viewOffset = getOf(viewProto, 'byteOffset'), viewBytes = getOf(viewProto, 'byteLength');
  const viewParts = (v) => {
    const name = typedName.call(v);
    if (name === undefined) {
      // The getters of a DataView throw for a detached buffer.
      const buffer = viewBuffer.call(v);
      return isDetached(buffer) ? ['DataView', buffer, 0, 0, 0] : ['DataView', buffer, viewOffset.call(v), viewBytes.call(v), viewBytes.call(v)];
    }
    return [name, typedBuffer.call(v), typedOffset.call(v), typedBytes.call(v), typedLength.call(v)];
  };
  const typedArrayName = (v) => typedName.call(v);
  // The brand checks of the buffers. The getter `byteLength` throws for another object.
  const bufferBytes = getOf(win.ArrayBuffer.prototype, 'byteLength'), bufferDetached = getOf(win.ArrayBuffer.prototype, 'detached');
  const sharedBytes = typeof win.SharedArrayBuffer === 'function' ? getOf(win.SharedArrayBuffer.prototype, 'byteLength') : null;
  const brand = (get, v) => {
    if (get === null || v === null || typeof v !== 'object') return false;
    try { get.call(v); return true; } catch { return false; }
  };
  const isArrayBuffer = (v) => brand(bufferBytes, v), isSharedBuffer = (v) => brand(sharedBytes, v);
  const isDetached = (buffer) => isArrayBuffer(buffer) && bufferDetached.call(buffer);
  // A copy of the bytes of a buffer or of a view, as a new ArrayBuffer. A detached buffer holds no bytes.
  const copyBuffer = (v) => {
    const [buffer, offset, length] = ArrayBuffer.isView(v) ? viewParts(v).slice(1, 4) : [v, 0, (isArrayBuffer(v) ? bufferBytes : sharedBytes).call(v)];
    if (isDetached(buffer)) return new win.ArrayBuffer(0);
    return new win.Uint8Array(buffer, offset, length).slice().buffer;
  };
  const addListener = P('EventTarget').addEventListener, removeListener = P('EventTarget').removeEventListener;
  // The events that the bindings dispatch are trusted. `dispatchEvent` is for the events of a script.
  const dispatch = $.dispatch;
  const hooks = {};

  // ---- The conversions of a value of a script (`convert.rs`) ----

  // The bindings see each built-in object as it was at the start. A conversion of Web IDL of a value that a
  // script gave sees the objects of the script as the script sees them: use these functions for each such
  // conversion. Never give them a value of the bindings: a function of the script gets it.
  const str = (v) => (typeof v === 'string' ? v : $.toStr(v));
  const usv = (v) => str(v).toWellFormed();
  const num = (v) => (typeof v === 'number' ? v : $.toNum(v));

  // The white space of the standards. `String.prototype.trim` and `\s` of a RegExp match more: U+00A0, U+3000,
  // U+FEFF, and the other white space of JavaScript. `trimAscii` removes the ASCII white space of HTML (tab, LF,
  // FF, CR, and space); the white space of CSS is the same set. `trimHttp` removes the HTTP tab or space of the
  // Fetch Standard. In a RegExp, use `[\t\n\f\r ]` for the ASCII white space.
  const trimWith = (s, space) => {
    let start = 0, end = s.length;
    while (start < end && space(s.charCodeAt(start))) start++;
    while (end > start && space(s.charCodeAt(end - 1))) end--;
    return s.slice(start, end);
  };
  const trimAscii = (s) => trimWith(s, (c) => c === 9 || c === 10 || c === 12 || c === 13 || c === 32);
  const trimHttp = (s) => trimWith(s, (c) => c === 9 || c === 32);
  // `member(dictionary, name)`. `undefined` and `null` are an empty dictionary.
  const member = $.member;
  // `seq(value, kind)`: the values of a Web IDL sequence in a new array. `kind` is `'string'`, `'strings'`,
  // `undefined`, or a function of the bindings that converts or checks each value when the iterator gives it
  // (`convert.rs`). `record(value, kind)`: the `[key, value]` entries of a Web IDL record.
  const seq = (v, kind) => {
    const list = $.sequence(v, kind);
    if (list === null) throw new TypeError('The value is not iterable');
    return list;
  };
  const record = $.record;
  // The conversion of an element of `sequence<object>` (a transfer list).
  const objectItem = (v) => {
    if (v === null || (typeof v !== 'object' && typeof v !== 'function')) throw new TypeError('A value of the list is not an object');
    return v;
  };
  // `callOperation(object, name, ...args)`: call a function, or the method `name` of an object (a callback interface).
  const callOperation = $.callOperation;
  // The arguments of the constructor of `Event` for a constructor of a subclass: the type, and the members of `EventInit`.
  const eventType = (count, type) => {
    if (count === 0) throw new TypeError('The constructor needs 1 argument');
    return str(type);
  };
  // The dictionary of an event that Rust makes (`hooks.makeEvent`) has no prototype and no accessor, and no
  // script has it: the constructors read it with no call of a native function and with no conversion.
  let rustInit = null;
  const eventInit = (init) => init === rustInit ? init : ({ __proto__: null, bubbles: !!member(init, 'bubbles'), cancelable: !!member(init, 'cancelable'), composed: !!member(init, 'composed') });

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
      super(str(message));
      this.#name = str(name);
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
        handled = !dispatch.call(win, new ErrorEvent('error', { __proto__: null, message, error, filename, lineno, colno, cancelable: true }));
      } catch {
        // An error in the report does not make a second report.
      } finally {
        reporting = false;
      }
    }
    if (!handled) $.scriptError(message, filename, lineno, colno, stack);
  };
  // The URL of the script that runs now: the classic script of the parser, or the document. In a worker, it is
  // the URL of the worker.
  const scriptUrl = () => {
    try {
      const script = dom ? win.document.currentScript : null;
      return (script && script.src) || $.documentURL();
    } catch {
      return '';
    }
  };
  hooks.reportError = report;
  expose('reportError', (error) => report(error));

  // ---- Events ----

  const coerce = (v, d) => (typeof d === 'number' ? num(v) : typeof d === 'boolean' ? Boolean(v) : typeof d === 'string' ? str(v) : v);
  // The members of a dictionary of a script, converted to the types of the defaults.
  // The values of the dictionary of Rust have the types of the defaults (`events::event_init`). The result
  // has the defaults as its prototype: each member that Rust did not give comes from them. A copy member by
  // member was the largest part of the time of the constructor of an event (`docs/performance.md`).
  const fill = (init, defaults) => {
    if (init === rustInit) return { __proto__: defaults, ...init };
    const d = {};
    for (const k of Object.keys(defaults)) {
      const v = member(init, k);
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
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, customF); }
    get detail() { return this.#d.detail; }
    initCustomEvent(type, bubbles, cancelable, detail) { this.initEvent(type, bubbles, cancelable); this.#d.detail = detail; }
  }
  const errorF = { message: '', filename: '', lineno: 0, colno: 0, error: undefined };
  class ErrorEvent extends Event {
    #d;
    constructor(type, init) { super(eventType(arguments.length, type), eventInit(init)); this.#d = fill(init, errorF); }
    static { props(this, errorF, (o) => o.#d); }
  }
  // The interfaces of the events that Rust makes. `dom.js` adds the interfaces of the events of a document.
  const eventClasses = { Event };
  const exposeEvents = (classes) => {
    for (const name of Object.keys(classes)) {
      Object.defineProperty(classes[name].prototype, Symbol.toStringTag, { value: name, configurable: true });
      expose(name, classes[name]);
      eventClasses[name] = classes[name];
    }
  };
  exposeEvents({ CustomEvent, ErrorEvent });
  hooks.makeEvent = (name, type, init) => {
    rustInit = init;
    try {
      return new (eventClasses[name] || Event)(type, init);
    } finally {
      rustInit = null;
    }
  };

  // ---- AbortController ----

  const secret = {};
  let abortSignal, isAborted, isSignal, follow, reasonOf;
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
      // `unsigned long long` with [EnforceRange] (DOM Standard): an integer from 0 to 2^53 - 1.
      ms = num(ms);
      if (!Number.isFinite(ms)) throw new TypeError('The time is not a finite number');
      ms = Math.trunc(ms);
      if (ms < 0 || ms > Number.MAX_SAFE_INTEGER) throw new TypeError('The time is out of range');
      const s = new AbortSignal(secret);
      const id = $.setTimer(ms, false);
      timers.set(id, { handler: () => abortSignal(s, new DOMException('The operation timed out', 'TimeoutError')), args: [], repeat: false });
      return s;
    }
    static any(signals) {
      const list = seq(signals, (x) => { if (!isSignal(x)) throw new TypeError('A value is not an AbortSignal'); return x; });
      const s = new AbortSignal(secret);
      for (const other of list) {
        if (isAborted(other)) { abortSignal(s, reasonOf(other)); break; }
        follow(other, () => abortSignal(s, reasonOf(other)));
      }
      return s;
    }
    static {
      isAborted = (s) => s.#aborted;
      reasonOf = (s) => s.#reason;
      isSignal = (s) => s !== null && typeof s === 'object' && #aborted in s;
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
    #signal;
    // A TaskController gives its TaskSignal (`platform.js`).
    constructor(...args) { this.#signal = args[0] === secret ? args[1] : new AbortSignal(secret); }
    get signal() { return this.#signal; }
    abort(reason) { abortSignal(this.#signal, reason); }
  }
  expose('AbortSignal', AbortSignal);
  expose('AbortController', AbortController);
  hooks.signalAborted = (signal) => isAborted(signal);
  hooks.signalFollow = (signal, target, type, callback, capture) => follow(signal, () => removeListener.call(target, type, callback, capture));

  // ---- Event handlers (`onclick`) ----

  const handlerAccessor = (target, kind, forward) => Object.defineProperty(target, 'on' + kind, {
    get() { return $.handler(forward || this, kind); },
    set(f) { $.setHandler(forward || this, kind, f); },
    enumerable: true,
    configurable: true,
  });
  handlerAccessor(AbortSignal.prototype, 'abort');

  // ---- Timers and animation frames ----

  const timers = new Map();
  // `script`: a script made the timer, so a script can clear it. A script can guess each id, and the bindings have
  // timers too: a part of PBKDF2, a message of a port, the time limit of a request.
  function setTimer(repeat, handler, delay, args, script = false) {
    if (typeof handler !== 'function') {
      const source = str(handler);
      handler = () => (0, eval)(source);
    }
    // The delay is a `long` (HTML Standard): ToInt32. A fraction of a millisecond goes away.
    const id = $.setTimer(num(delay) | 0, repeat);
    timers.set(id, { handler, args, repeat, script });
    return id;
  }
  // Runs a function of the bindings in a task of its own. The delay does not grow with the nesting.
  const soon = (handler) => { timers.set($.setTimer(0, false, true), { handler, args: [], repeat: false, script: false }); };
  const clearTimer = (id) => {
    id = num(id);
    if (timers.delete(id)) $.clearTimer(id);
  };
  const clearScriptTimer = (id) => {
    id = num(id);
    if (timers.get(id)?.script) clearTimer(id);
  };
  hooks.runTimer = (id) => {
    const t = timers.get(id);
    if (!t) return;
    if (!t.repeat) timers.delete(id);
    try {
      Reflect.apply(t.handler, win, t.args);
    } catch (e) {
      report(e);
    }
  };
  // The timer task of a worker calls the function itself, so that the call can suspend (`worker_task.rs`).
  // The result is a list of the function and its arguments, or `undefined` if no timer has the id.
  hooks.timerCall = (id) => {
    const t = timers.get(id);
    if (!t) return undefined;
    if (!t.repeat) timers.delete(id);
    return [t.handler, ...t.args];
  };
  expose('setTimeout', (handler, delay, ...args) => setTimer(false, handler, delay, args, true));
  expose('setInterval', (handler, delay, ...args) => setTimer(true, handler, delay, args, true));
  expose('clearTimeout', clearScriptTimer);
  expose('clearInterval', clearScriptTimer);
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
        if ($.kind(v) === 1) {
          const id = $.attr(v, 'id'), cls = $.attr(v, 'class');
          return `<${localNameOf(v)}${id ? '#' + id : ''}${cls ? '.' + trimAscii(cls).split(/[\t\n\f\r ]+/).join('.') : ''}>`;
        }
        return $.kind(v) === 3 ? `#text ${JSON.stringify(dataOf(v))}` : nodeNameOf(v);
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
    count(label = 'default') { label = str(label); const n = (counts.get(label) || 0) + 1; counts.set(label, n); $.log('log', `${label}: ${n}`); },
    countReset(label = 'default') { counts.delete(str(label)); },
    time(label = 'default') { clocks.set(str(label), $.now()); },
    timeEnd(label = 'default') { label = str(label); if (clocks.has(label)) { $.log('log', `${label}: ${$.now() - clocks.get(label)} ms`); clocks.delete(label); } },
    timeLog(label = 'default') { label = str(label); if (clocks.has(label)) $.log('log', `${label}: ${$.now() - clocks.get(label)} ms`); },
  };
  expose('console', console);

  // ---- Window ----

  expose('btoa', (data) => {
    const out = $.btoa(str(data));
    if (out === null) fail('InvalidCharacterError', 'The string has a character outside of Latin-1');
    return out;
  });
  expose('atob', (data) => {
    const out = $.atob(str(data));
    if (out === null) fail('InvalidCharacterError', 'The string is not valid base64');
    return out;
  });

  // ---- The structured clone algorithm (HTML Standard, section 2.7) ----

  // `serialize` makes a list of records, one for each object, and `deserialize` makes the objects again.
  // A value in a record is a primitive value, `[index]` for an object, or `{ t, v }` for a primitive value that
  // JSON cannot hold. With `text`, the result has only values of JSON: the session history keeps it as text.
  // With `text`, an ImageBitmap is not a value of JSON: the session history (`true`) refuses it, and a message for a
  // window of another origin (`'message'`) has its pixels as text.
  // `transfer` is the list of the objects that move to the new owner: ArrayBuffer objects, message ports,
  // ImageBitmap objects, and OffscreenCanvas objects. Rust does the checks of the last two (`offscreen.rs`): a
  // bitmap that is not origin-clean does not go into a message.
  const viewTypes = new Set(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
    'Float16Array', 'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array', 'DataView'].filter((name) => typeof win[name] === 'function'));
  const errorTypes = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };
  const boxed = { Boolean, Number, String, BigInt };
  const ports = { is: () => false, move: null };
  // `net.js` sets the two functions. `parts(value)`: `[bytes, hold, type, name, lastModified]` of a Blob or a
  // File object (`name` is null for a Blob), or null. `make(bytes, hold, type, name, lastModified)`: a new object
  // with these bytes; `hold` undefined takes the bytes from the budget of the page.
  // `files(value)`: the files of a FileList, or null. `list(files)`: a new FileList, or null if a value is not a File.
  const blobs = { parts: () => null, make: null, files: () => null, list: () => null };
  // `crypto.js` sets the two functions. `is(value)`: the value is a CryptoKey. `make(key)`: gives the interface of this
  // realm to a key that Rust made.
  const keys = { is: () => false, make: null };
  // The text of a list of bytes for a record of the session history, and the bytes of such a text.
  // `$.btoa` reads the bytes of the buffer. A string with one character for each byte, and an array with one
  // string for each byte, filled the heap for a Blob of a few MiB.
  const base64Of = (bytes) => {
    const [, buffer, offset, length] = viewParts(bytes);
    return $.btoa(offset === 0 && length === bufferBytes.call(buffer) ? buffer : copyBuffer(bytes));
  };
  const bytesOf = (text) => new Uint8Array($.atob(text, true) || new ArrayBuffer(0));
  const transferOfBuffer = ArrayBuffer.prototype.transfer;
  // The cross-origin windows of this realm (`cross.js`). A window cannot be cloned.
  const crossWindows = new WeakSet();
  const noClone = (what) => fail('DataCloneError', `${what} cannot be cloned`);
  // `ready`, if it is there, gets the transfer list, the root, and the records before the transfer. It throws if
  // the message cannot go, and then each object stays with its owner.
  const serialize = (value, text, transfer, ready) => {
    const list = transfer === undefined || transfer === null ? [] : [...transfer];
    const moving = new Set();
    for (const x of list) {
      const image = x !== null && typeof x === 'object' && ($.isBitmap(x) || $.isOffscreen(x));
      const ok = x !== null && typeof x === 'object' && (image || ports.is(x) || (Object.prototype.toString.call(x) === '[object ArrayBuffer]' && !x.detached));
      if (!ok || moving.has(x) || text) noClone('A value of the transfer list');
      // A bitmap that is closed or not origin-clean, and a canvas that is detached or has a context, throw here.
      if (image && $.isBitmap(x)) $.bitmapCheck(x);
      else if (image) $.offscreenCheck(x);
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
      // A Blob and a File (HTML Standard, section 2.7.3; File API, section 4.3): the type, the name, the time, and
      // the bytes. In one heap the record has the bytes and the part of the budget of the object: a Blob does not
      // change, so the copy uses the same bytes. `packData` (`common.js`) gives the bytes to another heap. The
      // check comes before the tag: the tag of a Blob can be an own member of the script.
      const blob = blobs.parts(v);
      if (blob !== null) {
        const [bytes, hold, type, name, time] = blob;
        r.push(name === null ? 'Blob' : 'File', text ? base64Of(bytes) : bytes, text ? null : hold, type);
        if (name !== null) r.push(name, time);
        return [id];
      }
      // A CryptoKey (Web Cryptography API, section 13): in one heap the record has a new object with the same key.
      // `packData` (`common.js`) gives the key to another heap as bytes that no script gets.
      if (keys.is(v)) {
        r.push('CryptoKey', text ? base64Of(new Uint8Array($.keyPack(v))) : $.keyClone(v));
        return [id];
      }
      // An ImageBitmap (HTML Standard, section 8.10): in one heap the record has an object that shares the pixels.
      // `packData` (`common.js`) gives the pixels to another heap. An OffscreenCanvas only moves.
      if ($.isBitmap(v)) {
        if (text === true) noClone('An ImageBitmap in a state of the session history');
        if (moving.has(v)) r.push('ImageBitmap', v);
        else if (text) {
          const [buffer, width, height] = $.bitmapBytes(v, false);
          r.push('ImageBitmap', base64Of(new Uint8Array(buffer)), width, height);
        } else r.push('ImageBitmap', $.bitmapClone(v));
        return [id];
      }
      if ($.isOffscreen(v)) {
        if (!moving.has(v)) noClone('An OffscreenCanvas that is not in the transfer list');
        r.push('Offscreen', v);
        return [id];
      }
      const files = blobs.files(v);
      if (files !== null) {
        r.push('FileList', files.map(enc));
        return [id];
      }
      const tag = Object.prototype.toString.call(v).slice(8, -1);
      const entries = () => Object.keys(v).map((k) => [k, enc(v[k])]);
      switch (tag) {
        case 'Boolean': case 'Number': case 'String': case 'BigInt': r.push('Boxed', enc(boxed[tag].prototype.valueOf.call(v))); break;
        case 'Date': r.push('Date', enc(v.getTime())); break;
        case 'RegExp': r.push('RegExp', v.source, v.flags); break;
        case 'ArrayBuffer':
          if (v.detached) noClone('A detached ArrayBuffer');
          if (text) {
            r.push('ArrayBuffer', base64Of(new Uint8Array(v)));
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
            const [name, buffer, offset, , length] = viewParts(v);
            if (isDetached(buffer)) noClone('A view of a detached ArrayBuffer');
            r.push('View', name, enc(buffer), offset, length);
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
    if (ready) ready(list, root, records);
    const moved = new Map();
    const move = (x) => (ports.is(x) ? ports.move(x) : $.isBitmap(x) ? $.bitmapMove(x) : $.isOffscreen(x) ? $.offscreenMove(x) : x.transfer());
    for (const x of moving) moved.set(x, move(x));
    for (const r of records) {
      if (r[0] === 'Port' || r[0] === 'Offscreen' || ((r[0] === 'ArrayBuffer' || r[0] === 'ImageBitmap') && moved.has(r[1]))) r[1] = moved.get(r[1]);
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
          return (made[id] = bytesOf(r[1]).buffer);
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
        case 'Blob': case 'File': {
          const file = r[0] === 'File';
          if (typeof r[3] !== 'string' || (file && (typeof r[4] !== 'string' || typeof r[5] !== 'number'))) break;
          // A Uint8Array comes only from `serialize` in this heap: the new object uses its bytes and its part of
          // the budget. The bytes of another heap (an ArrayBuffer of `packData`, or a text) are new bytes.
          let bytes, hold;
          if (typedArrayName(r[1]) === 'Uint8Array') [bytes, hold] = [r[1], r[2]];
          else if (isArrayBuffer(r[1])) bytes = new Uint8Array(transferOfBuffer.call(r[1]));
          else if (typeof r[1] === 'string') bytes = bytesOf(r[1]);
          else break;
          return (made[id] = blobs.make(bytes, hold, r[3], file ? r[4] : null, file ? r[5] : 0));
        }
        case 'FileList': {
          const list = Array.isArray(r[1]) ? blobs.list(r[1].map(dec)) : null;
          if (list === null) break;
          return (made[id] = list);
        }
        case 'ImageBitmap':
          // An object of this heap, the bytes of another heap, or the text of a window of another origin. Rust
          // checks the size against the bytes.
          if ($.isBitmap(r[1])) return (made[id] = r[1]);
          if (isArrayBuffer(r[1])) return (made[id] = $.bitmapMake(r[1], r[2], r[3]));
          if (typeof r[1] === 'string') return (made[id] = $.bitmapMake(bytesOf(r[1]).buffer, r[2], r[3]));
          break;
        case 'Offscreen':
          if ($.isOffscreen(r[1])) return (made[id] = r[1]);
          break;
        case 'CryptoKey':
          // A key of this heap, the bytes of another heap, or a text. Rust checks the bytes.
          if (keys.is(r[1])) return (made[id] = keys.make(r[1]));
          if (isArrayBuffer(r[1])) return (made[id] = keys.make($.keyUnpack(r[1])));
          if (typeof r[1] === 'string') return (made[id] = keys.make($.keyUnpack(bytesOf(r[1]).buffer)));
          break;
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
  expose('structuredClone', (value, options) => {
    const transfer = member(options, 'transfer');
    return deserialize(serialize(value, false, transfer === undefined ? undefined : seq(transfer, objectItem)));
  });

  // The time origin of the global scope does not change. The page reads it at the first use after the bindings
  // (`$.timeOrigin` gives null while the page installs them).
  let timeOrigin = null;
  // The properties are on the object, not on the interface, as the properties of `navigator`.
  class Performance extends win.EventTarget {
    constructor() {
      if (arguments[0] !== secret) throw new TypeError('Illegal constructor');
      super();
    }
  }
  Object.defineProperty(Performance.prototype, Symbol.toStringTag, { value: 'Performance', configurable: true });
  handlerAccessor(Performance.prototype, 'resourcetimingbufferfull');
  expose('Performance', Performance);
  expose('performance', Object.defineProperties(new Performance(secret), Object.getOwnPropertyDescriptors({
    now: () => $.now(),
    get timeOrigin() {
      if (timeOrigin === null) timeOrigin = $.timeOrigin();
      return timeOrigin === null ? Date.now() : timeOrigin;
    },
    mark() {},
    measure() {},
    getEntriesByName: () => [],
    getEntriesByType: () => [],
  })));
  // The properties are on the object, not on the interface. A page finds the interface with `instanceof`.
  const navigatorName = dom ? 'Navigator' : 'WorkerNavigator';
  const Navigator = { [navigatorName]: class { constructor() { throw new TypeError('Illegal constructor'); } } }[navigatorName];
  expose(navigatorName, Navigator);
  const navigator = Object.assign(Object.create(Navigator.prototype), {
    userAgent: 'Mozilla/5.0 (Gloria)', appCodeName: 'Mozilla', appName: 'Netscape', appVersion: '5.0 (Gloria)', product: 'Gecko', platform: '',
    language: 'en-US', languages: Object.freeze(['en-US', 'en']), onLine: true, hardwareConcurrency: 1,
  });
  if (dom) Object.assign(navigator, { vendor: '', cookieEnabled: false });
  if (dom) Object.defineProperty(navigator, 'maxTouchPoints', { get() { return $.touchPoints(); }, enumerable: true, configurable: true });
  expose('navigator', navigator);

  // The values that the other parts of the bindings use.
  hooks.shared = { dom, P, serialize, deserialize, ports, blobs, keys, crossWindows, describe, secret, expose, mix, fail, DOMException, report, setTimer, soon, abortSignal, clearTimer, clearScriptTimer, dispatch, addListener, removeListener,
    handlerAccessor, isNode, viewParts, typedArrayName, isArrayBuffer, isSharedBuffer, isDetached, copyBuffer, reasonOf, isSignal, parentOf, connected, ownerOf, nodeNameOf, localNameOf, firstOf, lastOf, nextOf, previousOf, childNodesOf, childrenOf,
    parentElementOf, nodeValueOf, dataOf, setDataOf, textOf, setTextOf, listLength, listItem, listArray, tree, isAborted, follow, fill, props, CustomEvent, exposeEvents, str, usv, num, member, seq, record, callOperation, eventType, eventInit, objectItem, trimAscii, trimHttp };
  return hooks;
})
