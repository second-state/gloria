// The globals that need no document, and that a document and a worker have: the report of a promise that no code
// handles, `MessageEvent`, `MessageChannel`, `crypto`, and the marks and the measures of `performance`.
//
// A name here does its work, or it is not defined. `tests/dom_globals.rs` has the list of both groups.
//
// The value of the file is a function. `$` has the internal functions of Rust (`globals.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares. The file adds `transferOf` and
// `MessageEvent` to `S`.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, report, describe, setTimer, dispatch } = S;
  const Event = win.Event;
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

  // ---- MessageEvent ----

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

  // ---- MessageChannel ----

  // The two ports of a channel are in one thread. Each port has a state: the state of the other port, the
  // messages that wait, and the port object that owns the state now. A transfer gives the state to a new port
  // object, and the old object has no state after that.
  //
  // A port that goes to another heap (to a worker, or from one) cannot share a state with the other port. The
  // page then has a pipe with two ends (`worker.rs`, `End`). The state of a port with `remote` not 0 is the end
  // with that number: `postMessage` gives the message to the page, and the page calls `hooks.portMessage` for
  // each message that comes. `remotes` has the states of the ends of this global scope.
  const remotes = new Map();
  const full = () => fail('QuotaExceededError', 'Too many messages wait for the receiver');
  // The text, the buffers, and the ends of the ports of the records of `serialize`, for another heap.
  const packData = (data) => {
    const ends = data.ports.map((port) => S.ports.out(port));
    const buffers = [];
    for (const r of data.records) {
      if (r[0] === 'ArrayBuffer') {
        buffers.push(r[1]);
        r[1] = buffers.length - 1;
      } else if (r[0] === 'Port') {
        r[1] = ends[data.ports.indexOf(r[1])];
      }
    }
    return [win.JSON.stringify([data.root, data.records, ends]), buffers, ends];
  };
  // The records of a message of another heap. The ports of the message get port objects of this global scope.
  const unpackData = (text, buffers) => {
    const [root, records, ends] = win.JSON.parse(text);
    const ports = ends.map((end) => S.ports.arrive(end));
    for (const r of records) {
      if (r[0] === 'ArrayBuffer') r[1] = buffers[r[1]];
      else if (r[0] === 'Port') r[1] = ports[ends.indexOf(r[1])];
    }
    return { root, records, ports };
  };
  // A port that goes to another heap needs a pipe of the page, and the page has a limit for the pipes. `serialize`
  // calls this function before it moves a port: a message that the page cannot carry leaves each port, and each
  // ArrayBuffer, with its owner.
  const pipesReady = (list) => {
    let count = 0;
    for (const port of list) count += S.ports.pipes(port);
    if (!$.portRoom(count)) fail('DataCloneError', 'The page has too many message ports between a worker and its owner');
  };
  // A message for a worker, or for the owner of a worker: `[text, buffers, ends]`.
  S.pack = (message, options) => packData(S.serialize(message, false, transferOf(options), pipesReady));
  // The value and the ports of a message of another heap.
  S.unpack = (text, buffers) => {
    const data = unpackData(text, buffers);
    return [S.deserialize(data), data.ports];
  };
  hooks.portMessage = (end, text, buffers) => {
    const state = remotes.get(end);
    if (!state) return;
    let data;
    try {
      data = unpackData(text, buffers);
    } catch {
      if (state.owner !== null) dispatch.call(state.owner, new MessageEvent('messageerror', {}));
      return;
    }
    state.queue.push(data);
    if (state.started) deliver(state);
  };
  // The port of the other heap closed, or its global scope went away: the port has no other port now.
  hooks.portGone = (end) => {
    const state = remotes.get(end);
    if (!state) return;
    remotes.delete(end);
    state.remote = 0;
  };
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
      const data = S.serialize(message, false, transfer, s !== null && s.remote !== 0 ? pipesReady : undefined);
      if (s !== null && s.remote !== 0) {
        const [text, buffers, ends] = packData(data);
        if (!$.portPost(s.remote, text, buffers, ends)) full();
        return;
      }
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
      if (s.remote !== 0) {
        remotes.delete(s.remote);
        $.portClose(s.remote);
        s.remote = 0;
      }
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
      // The number of pipes that the page makes when a port goes to another heap: one for the port, and one
      // for each port of the messages that the port got and did not dispatch.
      S.ports.pipes = (port) => {
        const s = port.#s;
        if (s === null || s.remote !== 0) return 0;
        let count = 1;
        for (const data of s.queue) for (const p of data.ports) count += S.ports.pipes(p);
        return count;
      };
      // Gives a port to another heap. The result is the number of the end that the port object of that heap gets.
      S.ports.out = (port) => {
        const s = port.#s;
        if (s === null) fail('DataCloneError', 'The port was moved or closed');
        port.#s = null;
        s.owner = null;
        let end = s.remote;
        if (end !== 0) {
          // The port was an end already: the end goes on.
          remotes.delete(end);
          s.remote = 0;
        } else {
          const stays = $.portPipe();
          if (stays === 0) fail('DataCloneError', 'The page has too many message ports between a worker and its owner');
          end = stays + 1;
          const other = s.other;
          if (other === null) {
            $.portClose(stays);
          } else {
            // The other port stays here, and it is the other end of the pipe now.
            other.other = null;
            other.remote = stays;
            remotes.set(stays, other);
          }
          s.other = null;
        }
        // The messages that the port got and did not dispatch go with it.
        $.portLeave(end, s.queue.splice(0).map(packData));
        return end;
      };
      S.ports.arrive = (end) => {
        $.portHome(end);
        const s = { other: null, queue: [], started: false, owner: null, remote: end };
        remotes.set(end, s);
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
      const a = { other: null, queue: [], started: false, owner: null, remote: 0 };
      const b = { other: a, queue: [], started: false, owner: null, remote: 0 };
      a.other = b;
      this.#ports = [new MessagePort(secret, a), new MessagePort(secret, b)];
    }
    get port1() { return this.#ports[0]; }
    get port2() { return this.#ports[1]; }
  }
  tag(MessageChannel, 'MessageChannel');
  expose('MessageChannel', MessageChannel);

  // ---- crypto ----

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
    // A worker has no `performance.timing`.
    const timing = win.performance.timing;
    if (timing !== undefined && name in timing && name !== 'toJSON') return Math.max(0, timing[name] - timing.navigationStart);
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
})
