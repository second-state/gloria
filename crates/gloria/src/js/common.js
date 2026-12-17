// The globals that need no document, and that a document and a worker have: the report of a promise that no code
// handles, `MessageEvent`, `MessageChannel`, and the marks and the measures of `performance`.
//
// A name here does its work, or it is not defined. `tests/dom_globals.rs` has the list of both groups.
//
// The value of the file is a function. `$` has the internal functions of Rust (`globals.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares. The file adds `transferOf`,
// `MessageEvent`, and `messageEvent` to `S`.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { needs, mix, secret, expose, fail, report, describe, setTimer, soon, dispatch, str, usv, num, member, seq, eventType, eventInit, objectItem, exposeEvents } = S;
  const Event = win.Event;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- A promise that is rejected and that no code handles ----

  class PromiseRejectionEvent extends Event {
    #f;
    constructor(type, init) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      const promise = member(init, 'promise');
      if (promise === undefined) throw new TypeError('The event needs its promise');
      const reason = member(init, 'reason');
      super(t, base);
      this.#f = [promise, reason];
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
      handled = !dispatch.call(win, new PromiseRejectionEvent('unhandledrejection', { __proto__: null, promise, reason, cancelable: true }));
    } catch (e) {
      report(e);
    }
    if (!handled) {
      const [url, lineno, colno, stack] = $.errorSite(reason) || [$.documentURL(), 0, 0, undefined];
      $.scriptError('Uncaught (in promise) ' + describe(reason), url, lineno, colno, stack);
    }
  };

  // ---- SecurityPolicyViolationEvent ----

  // The names of the attributes, and the conversion of each member (`SecurityPolicyViolationEventInit`).
  const violationFields = {
    __proto__: null, documentURI: usv, referrer: usv, blockedURI: usv, violatedDirective: str, effectiveDirective: str, originalPolicy: str,
    sourceFile: usv, sample: str, disposition: str, statusCode: (v) => num(v) & 0xFFFF, lineNumber: (v) => num(v) >>> 0, columnNumber: (v) => num(v) >>> 0,
  };
  class SecurityPolicyViolationEvent extends Event {
    #f;
    constructor(type, init = undefined) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      const f = { __proto__: null, disposition: 'enforce', statusCode: 0, lineNumber: 0, columnNumber: 0 };
      // The members of the dictionary, in the order of their names.
      for (const name of Object.keys(violationFields).sort()) {
        const value = member(init, name);
        if (value !== undefined) f[name] = violationFields[name](value);
        else if (f[name] === undefined) f[name] = '';
      }
      if (f.disposition !== 'enforce' && f.disposition !== 'report') throw new TypeError(`'${f.disposition}' is not a disposition`);
      super(t, base);
      this.#f = f;
    }
    get documentURI() { return this.#f.documentURI; }
    get referrer() { return this.#f.referrer; }
    get blockedURI() { return this.#f.blockedURI; }
    get effectiveDirective() { return this.#f.effectiveDirective; }
    get violatedDirective() { return this.#f.violatedDirective; }
    get originalPolicy() { return this.#f.originalPolicy; }
    get sourceFile() { return this.#f.sourceFile; }
    get sample() { return this.#f.sample; }
    get disposition() { return this.#f.disposition; }
    get statusCode() { return this.#f.statusCode; }
    get lineNumber() { return this.#f.lineNumber; }
    get columnNumber() { return this.#f.columnNumber; }
  }
  exposeEvents({ SecurityPolicyViolationEvent });

  // ---- ReportingObserver ----

  // The Reporting API (https://w3c.github.io/reporting/). Gloria makes one type of report: `csp-violation`. Rust calls
  // `hooks.violationReport` in the task of the `securitypolicyviolation` event, with the dictionary of the event.
  const MAX_REPORTS = 100;
  let bodyParts;
  class ReportBody {
    #parts;
    constructor(key, parts) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#parts = parts;
    }
    static { bodyParts = (body) => body.#parts; }
    toJSON() { return { ...this.#parts }; }
  }
  class CSPViolationReportBody extends ReportBody {
    get documentURL() { return bodyParts(this).documentURL; }
    get referrer() { return bodyParts(this).referrer; }
    get blockedURL() { return bodyParts(this).blockedURL; }
    get effectiveDirective() { return bodyParts(this).effectiveDirective; }
    get originalPolicy() { return bodyParts(this).originalPolicy; }
    get sourceFile() { return bodyParts(this).sourceFile; }
    get sample() { return bodyParts(this).sample; }
    get disposition() { return bodyParts(this).disposition; }
    get statusCode() { return bodyParts(this).statusCode; }
    get lineNumber() { return bodyParts(this).lineNumber; }
    get columnNumber() { return bodyParts(this).columnNumber; }
    toJSON() { return { ...bodyParts(this) }; }
  }
  const enumerable = (C) => {
    for (const name of Object.getOwnPropertyNames(C.prototype)) if (name !== 'constructor') Object.defineProperty(C.prototype, name, { enumerable: true });
    tag(C, C.name);
  };
  // The interface of a report has no name in the global object, as in Chrome. The first report makes it.
  let makeReport = (...args) => {
    class Report {
      #type;
      #url;
      #body;
      constructor(type, url, body) {
        this.#type = type;
        this.#url = url;
        this.#body = body;
      }
      get type() { return this.#type; }
      get url() { return this.#url; }
      get body() { return this.#body; }
      toJSON() { return { type: this.#type, url: this.#url, body: { ...bodyParts(this.#body) } }; }
    }
    enumerable(Report);
    delete Report.prototype.constructor;
    makeReport = (type, url, body) => new Report(type, url, body);
    return makeReport(...args);
  };
  // The last reports for the observers with `buffered`, and the observers in the order of `observe`.
  let buffer = [], observers = [], addReport;
  class ReportingObserver {
    #callback;
    #types;
    #buffered;
    #queue = [];
    #waits = false;
    constructor(callback, options = undefined) {
      needs(arguments, 1);
      if (typeof callback !== 'function') throw new TypeError('The observer needs a function');
      this.#callback = callback;
      this.#buffered = Boolean(member(options, 'buffered'));
      const types = member(options, 'types');
      this.#types = types === undefined ? [] : seq(types, 'string');
    }
    static {
      addReport = (observer, r, type) => {
        if (observer.#types.length !== 0 && !observer.#types.includes(type)) return;
        observer.#queue.push(r);
        if (observer.#waits) return;
        observer.#waits = true;
        soon(() => observer.#run());
      };
    }
    #take() {
      const list = this.#queue;
      this.#queue = [];
      return list;
    }
    #run() {
      this.#waits = false;
      const list = this.#take();
      if (list.length !== 0) Reflect.apply(this.#callback, this, [list, this]);
    }
    observe() {
      this.#waits;
      if (observers.includes(this)) return;
      observers.push(this);
      if (!this.#buffered) return;
      this.#buffered = false;
      for (const [r, type] of buffer) addReport(this, r, type);
    }
    disconnect() {
      this.#waits;
      observers = observers.filter((o) => o !== this);
    }
    takeRecords() { return this.#take(); }
  }
  for (const C of [ReportBody, CSPViolationReportBody, ReportingObserver]) enumerable(C);
  expose('ReportingObserver', ReportingObserver);
  expose('ReportBody', ReportBody);
  if (S.dom) expose('CSPViolationReportBody', CSPViolationReportBody);
  hooks.violationReport = (v) => {
    const { documentURI, referrer, blockedURI, effectiveDirective, originalPolicy, sample, disposition, statusCode } = v;
    const body = new CSPViolationReportBody(secret, {
      sourceFile: v.sourceFile || null, lineNumber: v.lineNumber || null, columnNumber: v.columnNumber || null, documentURL: documentURI, referrer, blockedURL: blockedURI,
      effectiveDirective, originalPolicy, sample, disposition, statusCode,
    });
    const type = 'csp-violation', r = makeReport(type, documentURI, body);
    buffer.push([r, type]);
    if (buffer.length > MAX_REPORTS) buffer.shift();
    for (const o of observers) addReport(o, r, type);
  };

  // ---- MessageEvent ----

  // `messageEvent(type, fields)` makes a `MessageEvent` for the bindings: `fields` is a dictionary of the bindings
  // without a prototype (`data`, `origin`, `source`, `ports`). The constructor converts the dictionary of a script,
  // and it must not get a list of the bindings: the iterator of the script reads the list of `ports`.
  let messageEvent, isPort;
  class MessageEvent extends Event {
    #f;
    constructor(type, init = undefined) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      // The members of `MessageEventInit`, in the order of the standard.
      const data = member(init, 'data');
      const lastEventId = member(init, 'lastEventId');
      const lastText = lastEventId === undefined ? '' : str(lastEventId);
      const origin = member(init, 'origin');
      const originText = origin === undefined ? '' : usv(origin);
      const ports = member(init, 'ports');
      const portList = ports === undefined ? [] : seq(ports, (p) => { if (!isPort(p)) throw new TypeError('A value of ports is not a MessagePort'); return p; });
      const source = member(init, 'source');
      super(t, base);
      this.#f = { data: data === undefined ? null : data, origin: originText, lastEventId: lastText, source: source === undefined ? null : source, ports: Object.freeze(portList) };
    }
    static {
      messageEvent = (type, i) => {
        const e = new MessageEvent(type);
        e.#f = { data: i.data === undefined ? null : i.data, origin: i.origin === undefined ? '' : i.origin, lastEventId: i.lastEventId === undefined ? '' : i.lastEventId, source: i.source === undefined ? null : i.source,
          ports: Object.freeze(i.ports === undefined ? [] : [...i.ports]) };
        return e;
      };
    }
    initMessageEvent(type, bubbles = false, cancelable = false, data = null, origin = '', lastEventId = '', source = null, ports = undefined) {
      this.#f;
      needs(arguments, 1);
      [type, origin, lastEventId] = [str(type), usv(origin), str(lastEventId)];
      ports = ports === undefined ? [] : seq(ports, (p) => { if (!isPort(p)) throw new TypeError('A value of ports is not a MessagePort'); return p; });
      if ($.setEvent(this, type, bubbles, cancelable)) this.#f = { data, origin, lastEventId, source, ports: Object.freeze(ports) };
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
  // The argument is a value of a script: the union of `sequence<object>` and a dictionary with `transfer`.
  // The result is a new list.
  const transferOf = (options) => {
    if (options === undefined || options === null) return [];
    if (typeof options !== 'object') throw new TypeError('The options are not an object');
    const list = $.sequence(options, objectItem);
    if (list !== null) return list;
    const transfer = member(options, 'transfer');
    return transfer === undefined ? [] : seq(transfer, objectItem);
  };
  S.transferOf = transferOf;
  S.MessageEvent = MessageEvent;
  S.messageEvent = messageEvent;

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
  // The largest number of an end. A text with this number in the place of each end is at least as long as the
  // text with the true numbers.
  const LONGEST_END = 4294967295;
  // A record of a Blob or a File has its bytes in the place 1 and its part of the budget in the place 2.
  const isBlobRecord = (r) => r[0] === 'Blob' || r[0] === 'File';
  // A record of a message of another heap whose place 1 is the number of a buffer.
  const inBuffer = (r) => r[0] === 'ArrayBuffer' || r[0] === 'ImageBitmap' || r[0] === 'CryptoKey' || r[0] === 'Module' || isBlobRecord(r);
  // The records of `serialize` for a text before the transfer: each port is `LONGEST_END`, and each ArrayBuffer,
  // each CryptoKey, each module, and the bytes of each Blob are a number. The records do not change.
  const trialRecords = (records) => {
    let buffer = 0;
    return records.map((r) => {
      const image = r[0] === 'ImageBitmap', canvas = r[0] === 'Offscreen';
      if (r[0] !== 'ArrayBuffer' && r[0] !== 'Port' && r[0] !== 'CryptoKey' && r[0] !== 'Module' && !isBlobRecord(r) && !image && !canvas) return r;
      const copy = r.slice();
      copy[1] = r[0] === 'Port' || canvas ? LONGEST_END : buffer++;
      if (isBlobRecord(r)) copy[2] = null;
      // The width and the height of a bitmap are in its record for another heap.
      if (image) copy[2] = copy[3] = LONGEST_END;
      return copy;
    });
  };
  // The buffer of the bytes of a Blob record. The bytes of a Blob object fill their buffer, and the page copies
  // the buffer, so the message makes no copy here.
  const blobBuffer = (bytes) => {
    const [, buffer, offset, length] = S.viewParts(bytes);
    return offset === 0 && length === new win.Uint8Array(buffer).length ? buffer : S.copyBuffer(bytes);
  };
  S.blobBuffer = blobBuffer;
  // Makes each text that `packData` makes for a message: the text of the message, and the text of each message that
  // waits in a port of the message (and in the ports of those messages). `JSON.stringify` throws a RangeError for a
  // text that is too long.
  const trialTexts = (root, records, ports) => {
    win.JSON.stringify([root, trialRecords(records), ports.map(() => LONGEST_END)]);
    for (const port of ports) for (const queued of S.ports.queue(port)) trialTexts(queued.root, queued.records, queued.ports);
  };
  // The text, the buffers, the ends of the ports, and the numbers of the canvases of the records of `serialize`,
  // for another heap. `pipesReady` made each text before the transfer, so the texts do not throw here.
  // The pixels of an ImageBitmap go as a buffer; the object of the record was made for the message, and it is
  // closed here. An OffscreenCanvas becomes a record of the page (`$.offscreenLeave`).
  const packData = (data) => {
    const buffers = [];
    const portRecords = [];
    const canvases = [];
    for (const r of data.records) {
      if (r[0] === 'ArrayBuffer') {
        buffers.push(r[1]);
        r[1] = buffers.length - 1;
      } else if (isBlobRecord(r)) {
        buffers.push(blobBuffer(r[1]));
        r[1] = buffers.length - 1;
        r[2] = null;
      } else if (r[0] === 'Port') {
        portRecords.push([r, data.ports.indexOf(r[1])]);
        r[1] = LONGEST_END;
      } else if (r[0] === 'ImageBitmap') {
        const [buffer, width, height] = $.bitmapBytes(r[1], true);
        buffers.push(buffer);
        [r[1], r[2], r[3]] = [buffers.length - 1, width, height];
      } else if (r[0] === 'CryptoKey') {
        buffers.push($.keyPack(r[1]));
        r[1] = buffers.length - 1;
      } else if (r[0] === 'Module') {
        buffers.push($.wasmPack(r[1]));
        r[1] = buffers.length - 1;
      } else if (r[0] === 'Offscreen') {
        r[1] = $.offscreenLeave(r[1]);
        canvases.push(r[1]);
      }
    }
    if (data.ports.length === 0) return [win.JSON.stringify([data.root, data.records, []]), buffers, [], canvases];
    const ends = data.ports.map((port) => S.ports.out(port));
    for (const [r, i] of portRecords) r[1] = ends[i];
    return [win.JSON.stringify([data.root, data.records, ends]), buffers, ends, canvases];
  };
  // The records of a message of another heap. The ports of the message get port objects of this global scope.
  const unpackData = (text, buffers) => {
    const [root, records, ends] = win.JSON.parse(text);
    const ports = ends.map((end) => S.ports.arrive(end));
    for (const r of records) {
      if (inBuffer(r)) r[1] = buffers[r[1]];
      else if (r[0] === 'Port') r[1] = ports[ends.indexOf(r[1])];
      // The page gives the canvas only to the global scope that gets the message, and only one time.
      else if (r[0] === 'Offscreen') r[1] = $.offscreenArrive(r[1]);
    }
    return { root, records, ports };
  };
  // `serialize` calls this function with the transfer list and the records before the transfer. If the function
  // throws, the message does not go, and each port and each ArrayBuffer stays with its owner. A port that goes to
  // another heap needs a pipe of the page, and the page has a limit for the pipes. The texts of the message and of
  // the messages that wait in its ports must not be too long for `JSON.stringify` (`trialTexts`).
  const pipesReady = (list, root, records) => {
    const portList = list.filter(S.ports.is);
    let count = 0;
    for (const port of portList) count += S.ports.pipes(port);
    if (!$.portRoom(count)) fail('DataCloneError', 'The page has too many message ports between a worker and its owner');
    if (list.length !== 0) trialTexts(root, records, portList);
  };
  // A message for a worker, or for the owner of a worker: `[text, buffers, ends, canvases]`.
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
      if (state.owner !== null) dispatch.call(state.owner, messageEvent('messageerror', { __proto__: null }));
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
        dispatch.call(state.owner, messageEvent('messageerror', { __proto__: null }));
        return;
      }
      dispatch.call(state.owner, messageEvent('message', { __proto__: null, data: value, ports: data.ports }));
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
    static { isPort = (v) => v !== null && typeof v === 'object' && #s in v; }
    postMessage(message, options = undefined) {
      const transfer = transferOf(options);
      if (transfer.includes(this)) fail('DataCloneError', 'A port cannot be in its own transfer list');
      const s = this.#s;
      // The other port is in the transfer list: the message has no receiver after the transfer.
      const lost = s !== null && s.other !== null && transfer.includes(s.other.owner);
      const data = S.serialize(message, false, transfer, s !== null && s.remote !== 0 ? pipesReady : undefined);
      if (s !== null && s.remote !== 0) {
        const [text, buffers, ends, canvases] = packData(data);
        if (!$.portPost(s.remote, text, buffers, ends, canvases)) full();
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
    set onmessage(f) { $.setHandler(this, 'message', f); MessagePort.prototype.start.call(this); }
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
      // The messages that a port got and did not dispatch. They go with the port to another heap.
      S.ports.queue = (port) => {
        const s = port.#s;
        return s === null ? [] : s.queue;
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
        // The messages that the port got and did not dispatch go with it. If the page has no room for them, the
        // end is closed, and the other port learns it.
        if (!$.portLeave(end, s.queue.splice(0).map(packData))) full();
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
  S.handlers(MessagePort.prototype, ['messageerror']);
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

  // ---- BroadcastChannel ----

  // A channel is a record of Rust (`broadcast.rs`): the object knows only the number of the record. Rust takes the
  // origin and the global scope of the channel from the caller, and it gives each message to each other open
  // channel with the same name and the same origin (`hooks.broadcast`). A message is text and bytes, as a message
  // to a worker is. `channels` holds each open channel of this global scope, so the GC does not free a channel
  // that can get a message.
  const channels = new Map();
  class BroadcastChannel extends win.EventTarget {
    #c;
    constructor(name) {
      if (arguments.length < 1) throw new TypeError('A BroadcastChannel needs a name');
      const text = str(name);
      super();
      const id = $.channelOpen(text);
      if (typeof id === 'string') fail('QuotaExceededError', id);
      // The number 0: the document is not active, and the channel gets and sends nothing.
      this.#c = { id, name: text, closed: false };
      if (id !== 0) channels.set(id, this);
    }
    get name() { return this.#c.name; }
    postMessage(message) {
      if (arguments.length < 1) throw new TypeError('The method postMessage needs a message');
      const c = this.#c;
      if (c.closed) fail('InvalidStateError', 'The channel is closed');
      const [text, buffers] = packData(S.serialize(message, false, [], undefined));
      if (!$.channelPost(c.id, text, buffers)) full();
    }
    close() {
      const c = this.#c;
      if (c.closed) return;
      c.closed = true;
      channels.delete(c.id);
      $.channelClose(c.id);
    }
  }
  S.handlers(BroadcastChannel.prototype, ['message']);
  S.handlers(BroadcastChannel.prototype, ['messageerror']);
  tag(BroadcastChannel, 'BroadcastChannel');
  expose('BroadcastChannel', BroadcastChannel);
  // The records of a message of a channel. A message of a channel has no port.
  const channelData = (text, buffers) => {
    const [root, records] = win.JSON.parse(text);
    for (const r of records) {
      if (inBuffer(r)) r[1] = buffers[r[1]];
      else if (r[0] === 'Port' || r[0] === 'Offscreen') throw new TypeError('A message of a channel has no port and no canvas');
    }
    return { root, records, ports: [] };
  };
  // A record of a database is text and bytes as a message of a channel is (`indexeddb.js`).
  S.packData = packData;
  S.channelData = channelData;
  // Rust gives a message to the channel `id` of this global scope (`Page::give_broadcasts`). A channel that closed
  // gets nothing. `deserialize` makes only plain values from the text.
  hooks.broadcast = (id, text, buffers, origin) => {
    const channel = channels.get(id);
    if (channel === undefined) return;
    let value;
    try {
      value = S.deserialize(channelData(text, buffers));
    } catch {
      dispatch.call(channel, messageEvent('messageerror', { __proto__: null, origin }));
      return;
    }
    dispatch.call(channel, messageEvent('message', { __proto__: null, data: value, origin }));
  };

  // ---- User Timing and PerformanceObserver ----
  //
  // The page records the marks and the measures of scripts, the resources that the document or the worker loads,
  // the navigation of a document, and the metrics of the paint and the input of a document (`crate::metrics`). A
  // `PerformanceObserver` of another entry type (`longtask`, and the others) gets no entries.

  // The state of an entry: a script holds the entries, and it can give an entry its own `name` or `entryType`.
  let entryOf;
  class PerformanceEntry {
    #v;
    static { entryOf = (e) => e.#v; }
    constructor(key, v) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#v = v;
    }
    get name() { return this.#v.name; }
    get entryType() { return this.#v.entryType; }
    get startTime() { return this.#v.startTime; }
    get duration() { return this.#v.duration; }
    toJSON() { const v = this.#v; return { name: v.name, entryType: v.entryType, startTime: v.startTime, duration: v.duration, detail: v.detail }; }
  }
  class PerformanceMark extends PerformanceEntry {
    constructor(name, options = undefined) {
      if (arguments.length === 0) throw new TypeError('A mark needs a name');
      const text = str(name);
      // The members of `PerformanceMarkOptions`, in the order of the standard.
      const detail = member(options, 'detail');
      const given = member(options, 'startTime');
      const startTime = given === undefined ? $.now() : num(given);
      if (!(startTime >= 0)) throw new TypeError('The start time of a mark is not a time');
      super(secret, { name: text, entryType: 'mark', startTime, duration: 0, detail: detail === undefined ? null : win.structuredClone(detail) });
    }
    get detail() { return entryOf(this).detail; }
  }
  class PerformanceMeasure extends PerformanceEntry { get detail() { return entryOf(this).detail; } }
  for (const C of [PerformanceEntry, PerformanceMark, PerformanceMeasure]) { tag(C, C.name); expose(C.name, C); }

  const timeline = [];
  // The entries of a list with a type, or with a name and a type, of a script.
  const byType = (list, type) => {
    const t = str(type);
    return list.filter((e) => entryOf(e).entryType === t);
  };
  const byName = (list, name, type) => {
    const n = str(name);
    const t = type === undefined ? undefined : str(type);
    return list.filter((e) => entryOf(e).name === n && (t === undefined || entryOf(e).entryType === t));
  };
  const performanceObservers = new Set();
  // The types of `$.metricEntries`, in the order of the bits of `$.metricWatch`. The entries of the types in `buffers` are
  // only for an observer: `buffered` gives them, and `performance.getEntries` does not.
  const metricTypes = S.dom ? ['paint', 'largest-contentful-paint', 'layout-shift', 'event', 'first-input'] : [];
  const buffers = { __proto__: null, 'largest-contentful-paint': [], 'layout-shift': [], event: [] };
  const supported = Object.freeze([...metricTypes, ...(S.dom ? ['navigation'] : []), 'mark', 'measure', 'resource'].sort());
  // The shortest duration in milliseconds of an event with an entry: the default value and the smallest value.
  const SLOW = 104, LEAST = 16;
  class PerformanceObserverEntryList {
    #list;
    constructor(key, list) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#list = list;
    }
    getEntries() { return [...this.#list]; }
    getEntriesByType(type) { return byType(this.#list, type); }
    getEntriesByName(name, type = undefined) { return byName(this.#list, name, type); }
  }
  class PerformanceObserver {
    #callback; #types = new Set(); #records = []; #due = false; #least = SLOW;
    static get supportedEntryTypes() { return supported; }
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      this.#callback = callback;
    }
    observe(options = undefined) {
      // The members of `PerformanceObserverInit`, in the order of the standard.
      const buffered = !!member(options, 'buffered');
      const threshold = member(options, 'durationThreshold');
      const least = threshold === undefined ? SLOW : Math.max(LEAST, num(threshold));
      const types = member(options, 'entryTypes');
      const entryTypes = types === undefined ? undefined : seq(types, 'string');
      const given = member(options, 'type');
      const type = given === undefined ? undefined : str(given);
      if ((entryTypes === undefined) === (type === undefined)) throw new TypeError('The options need `entryTypes` or `type`, and not the two');
      const asked = entryTypes === undefined ? [type] : entryTypes;
      // The entries before this call are not new for the observer.
      if (asked.includes('resource')) takeResources();
      const metric = asked.some((t) => metricTypes.includes(t));
      if (metric) takeMetrics();
      if (type === 'event') this.#least = least;
      for (const t of asked) {
        if (supported.includes(t)) this.#types.add(t);
      }
      if (this.#types.size !== 0) performanceObservers.add(this);
      if (type !== undefined && buffered) for (const e of buffers[type] || timeline) if (entryOf(e).entryType === type && entryOf(e).ready !== false) PerformanceObserver.#give(this, e);
      if (metric) PerformanceObserver.#watch();
    }
    disconnect() {
      performanceObservers.delete(this);
      const metric = metricTypes.some((t) => this.#types.has(t));
      this.#types.clear();
      this.#records = [];
      this.#least = SLOW;
      if (metric) PerformanceObserver.#watch();
    }
    // Tells the page which metrics the observers want.
    static #watch() {
      let types = 0, least = Infinity;
      for (const o of performanceObservers) {
        metricTypes.forEach((t, i) => { if (o.#types.has(t)) types |= 1 << i; });
        if (o.#types.has('event')) least = Math.min(least, o.#least);
      }
      $.metricWatch(types, least);
    }
    static #give(o, entry) {
      const e = entryOf(entry);
      if (e.entryType !== 'event' || e.duration >= o.#least) PerformanceObserver.#add(o, entry);
    }
    takeRecords() { const r = this.#records; this.#records = []; return r; }
    static #add(o, entry) {
      o.#records.push(entry);
      if (o.#due) return;
      o.#due = true;
      setTimer(false, () => {
        o.#due = false;
        const records = o.#records;
        o.#records = [];
        if (records.length !== 0) Reflect.apply(o.#callback, o, [new PerformanceObserverEntryList(secret, records), o]);
      }, 0, []);
    }
    // `known`: the entry is in the timeline already.
    static queue(entry, known = false) {
      if (!known) timeline.push(entry);
      for (const o of [...performanceObservers]) if (o.#types.has(entryOf(entry).entryType)) PerformanceObserver.#give(o, entry);
      return entry;
    }
  }
  const queueEntry = PerformanceObserver.queue;
  delete PerformanceObserver.queue;
  for (const C of [PerformanceObserver, PerformanceObserverEntryList]) { tag(C, C.name); expose(C.name, C); }

  // The members of `PerformanceResourceTiming`, in the order of `$.resourceEntries` (`js/timing.rs`). Rust decides which
  // facts a script gets: the bindings add nothing.
  const resourceMembers = ['initiatorType', 'nextHopProtocol', 'deliveryType', 'renderBlockingStatus', 'contentType', 'workerStart', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart',
    'secureConnectionStart', 'connectEnd', 'requestStart', 'responseStart', 'responseEnd', 'transferSize', 'encodedBodySize', 'decodedBodySize', 'responseStatus'];
  const getters = (C, names, read) => {
    for (const name of names) Object.defineProperty(C.prototype, name, { get() { return read(this, name); }, enumerable: true, configurable: true });
  };
  class PerformanceResourceTiming extends PerformanceEntry {
    // A function that gives the values of `resourceMembers`.
    #facts;
    constructor(key, state, facts) {
      super(key, state);
      this.#facts = facts;
    }
    static { getters(this, resourceMembers, (e, name) => e.#facts()[resourceMembers.indexOf(name)]); }
    toJSON() {
      const facts = this.#facts(), v = entryOf(this), out = { name: v.name, entryType: v.entryType, startTime: v.startTime, duration: v.duration };
      resourceMembers.forEach((name, i) => { out[name] = facts[i]; });
      return out;
    }
  }
  tag(PerformanceResourceTiming, 'PerformanceResourceTiming');
  expose('PerformanceResourceTiming', PerformanceResourceTiming);

  // The buffer of the resource entries (Resource Timing, section 4.5). `timeline` has `resources` of them. The
  // entries that come while the buffer is full wait in `late` until the task of the event `resourcetimingbufferfull`.
  let resources = 0, room = 250, late = [], isFull = false;
  const bufferFull = () => {
    while (late.length !== 0) {
      const before = late.length;
      if (resources >= room) dispatch.call(S.performance, new Event('resourcetimingbufferfull'));
      const moved = late.splice(0, Math.max(0, room - resources));
      resources += moved.length;
      for (const entry of moved) timeline.push(entry);
      if (late.length >= before) late = [];
    }
    isFull = false;
  };
  function takeResources() {
    for (const [name, startTime, duration, ...facts] of $.resourceEntries()) {
      const entry = new PerformanceResourceTiming(secret, { name, entryType: 'resource', startTime, duration, detail: undefined }, () => facts);
      if (!isFull && resources < room) {
        timeline.push(entry);
        resources++;
      } else {
        if (!isFull) soon(bufferFull);
        isFull = true;
        late.push(entry);
      }
      queueEntry(entry, true);
    }
  }
  // Rust calls it in a task when there are new entries and a script read the entries before, or when many entries wait.
  hooks.resourceEntries = takeResources;

  // The metrics of the document (Paint Timing, Largest Contentful Paint, Layout Instability, Event Timing). Rust gives the
  // facts of each entry. An entry does not keep its nodes alive, and it gives only a node of the tree of the document.
  let takeMetrics = () => {};
  if (S.dom) {
    const WeakRef = win.WeakRef, rect = ([x, y, w, h]) => new win.DOMRectReadOnly(x, y, w, h);
    const refTo = (n) => (n === null ? null : new WeakRef(n));
    const nodeOf = (ref) => {
      const n = ref === null ? undefined : ref.deref();
      return n !== undefined && $.inThisDocument(n) ? n : null;
    };
    // The members of a class with their names. `toJSON` has the members that are not in `hidden`.
    const entryClass = (C, names, hidden = []) => {
      const { factsOf } = C;
      getters(C, names, (e, name) => { const v = factsOf(e)[names.indexOf(name)]; return hidden.includes(name) ? nodeOf(v) : v; });
      mix(C.prototype, {
        toJSON() {
          const facts = factsOf(this), v = entryOf(this), out = { name: v.name, entryType: v.entryType, startTime: v.startTime, duration: v.duration };
          names.forEach((name, i) => { if (!hidden.includes(name)) out[name] = facts[i]; });
          return out;
        },
      });
      delete C.factsOf;
      tag(C, C.name);
      expose(C.name, C);
    };
    class PerformancePaintTiming extends PerformanceEntry {
      #facts; constructor(key, state, facts) { super(key, state); this.#facts = facts; }
      static factsOf(e) { return e.#facts; }
    }
    class LargestContentfulPaint extends PerformanceEntry {
      #facts; constructor(key, state, facts) { super(key, state); this.#facts = facts; }
      static factsOf(e) { return e.#facts; }
    }
    class LayoutShift extends PerformanceEntry {
      #facts; constructor(key, state, facts) { super(key, state); this.#facts = facts; }
      static factsOf(e) { return e.#facts; }
    }
    class PerformanceEventTiming extends PerformanceEntry {
      #facts; constructor(key, state, facts) { super(key, state); this.#facts = facts; }
      static factsOf(e) { return e.#facts; }
    }
    class LayoutShiftAttribution {
      #facts;
      constructor(key, facts) {
        if (key !== secret) throw new TypeError('Illegal constructor');
        const [node, before, after] = facts;
        this.#facts = [refTo(node), rect(before), rect(after)];
      }
      get node() { return nodeOf(this.#facts[0]); }
      get previousRect() { return this.#facts[1]; }
      get currentRect() { return this.#facts[2]; }
      toJSON() { return { previousRect: this.#facts[1], currentRect: this.#facts[2] }; }
    }
    tag(LayoutShiftAttribution, 'LayoutShiftAttribution');
    expose('LayoutShiftAttribution', LayoutShiftAttribution);
    entryClass(PerformancePaintTiming, ['paintTime', 'presentationTime']);
    entryClass(LargestContentfulPaint, ['renderTime', 'loadTime', 'size', 'id', 'url', 'element', 'paintTime', 'presentationTime'], ['element']);
    entryClass(LayoutShift, ['value', 'hadRecentInput', 'lastInputTime', 'sources']);
    entryClass(PerformanceEventTiming, ['processingStart', 'processingEnd', 'cancelable', 'target', 'interactionId'], ['target']);
    const make = (type, state, f) => {
      if (type === 'paint') return new PerformancePaintTiming(secret, state, f);
      if (type === 'layout-shift') {
        f[3] = Object.freeze(f[3].map((s) => new LayoutShiftAttribution(secret, s)));
        return new LayoutShift(secret, state, f);
      }
      if (type === 'largest-contentful-paint') {
        const [element, size, loadTime, paintTime, presentationTime, id, url] = f;
        return new LargestContentfulPaint(secret, state, [presentationTime, loadTime, size, id, url, refTo(element), paintTime, presentationTime]);
      }
      return new PerformanceEventTiming(secret, state, [f[0], f[1], f[2], refTo(f[3]), f[4]]);
    };
    takeMetrics = () => {
      for (const [entryType, name, startTime, duration, ...facts] of $.metricEntries()) {
        const entry = make(entryType, { name, entryType, startTime, duration, detail: undefined }, facts);
        const buffer = buffers[entryType];
        if (buffer === undefined) {
          queueEntry(entry);
        } else {
          if (buffer.length < 150 && (entryType !== 'event' || duration >= SLOW)) buffer.push(entry);
          queueEntry(entry, true);
        }
      }
    };
    hooks.metricEntries = () => takeMetrics();

    // The numbers of the events. The map is a copy at the time of the call.
    const counts = () => {
      const list = $.eventCounts(), map = new Map();
      for (let i = 0; i + 1 < list.length; i += 2) map.set(list[i], list[i + 1]);
      return map;
    };
    class EventCounts {
      #own;
      constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
      get size() { this.#own; return counts().size; }
      entries() { this.#own; return counts().entries(); }
      keys() { this.#own; return counts().keys(); }
      values() { this.#own; return counts().values(); }
      get(type) { this.#own; needs(arguments, 1); return counts().get(str(type)); }
      has(type) { this.#own; needs(arguments, 1); return counts().has(str(type)); }
      forEach(callback, thisArg = undefined) {
        this.#own;
        if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
        for (const [type, n] of counts()) Reflect.apply(callback, thisArg, [n, type, this]);
      }
    }
    Object.defineProperty(EventCounts.prototype, Symbol.iterator, { value: EventCounts.prototype.entries, writable: true, configurable: true });
    tag(EventCounts, 'EventCounts');
    expose('EventCounts', EventCounts);
    let eventCounts;
    mix(win.Performance.prototype, {
      get eventCounts() { timed(this); return eventCounts = eventCounts || new EventCounts(secret); },
      get interactionCount() { timed(this); return $.eventCounts().at(-1); },
    });
  }

  // The navigation of the document. `times` has the times that `globals.js` records, as numbers of `performance.now()`.
  // The document starts with its response, so the times before it are 0, and the page gives no number of redirects
  // and no sizes. An observer gets the entry after the `load` event: `S.navigationEnds` tells it.
  if (S.dom) {
    let facts = null;
    const fact = (i) => (facts = facts || $.navigationFacts())[i];
    const texts = ['navigation', '', '', 'non-blocking', ''];
    const navigation = () => resourceMembers.map((name, i) => (i < texts.length ? texts[i] : name === 'responseStatus' ? fact(1) : 0));
    const zero = ['unloadEventStart', 'unloadEventEnd'];
    const recorded = ['domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd'];
    class PerformanceNavigationTiming extends PerformanceResourceTiming {
      #times;
      constructor(key, times, state) {
        super(key, state, navigation);
        this.#times = times;
      }
      static {
        getters(this, zero, (e) => { e.#times; return 0; });
        getters(this, recorded, (e, name) => e.#times[name] || 0);
      }
      get type() { this.#times; return fact(0); }
      get redirectCount() { this.#times; return 0; }
      toJSON() {
        const times = this.#times, out = super.toJSON();
        for (const name of zero) out[name] = 0;
        for (const name of recorded) out[name] = times[name] || 0;
        return Object.assign(out, { type: fact(0), redirectCount: 0 });
      }
    }
    tag(PerformanceNavigationTiming, 'PerformanceNavigationTiming');
    expose('PerformanceNavigationTiming', PerformanceNavigationTiming);
    // `times` is an object that changes while the document loads.
    S.navigationKind = () => fact(0);
    S.navigationEntry = (times) => {
      const state = { get name() { return fact(2); }, entryType: 'navigation', startTime: 0, get duration() { return times.loadEventEnd || 0; }, detail: undefined, ready: false };
      const entry = new PerformanceNavigationTiming(secret, times, state);
      timeline.unshift(entry);
      S.navigationEnds = () => {
        // A script can dispatch `load` too.
        if (state.ready) return;
        state.ready = true;
        queueEntry(entry, true);
      };
    };
  }

  // The time of a mark, or of an attribute of `performance.timing`, for `measure`.
  // `v` is a converted value: a number or a string.
  const markTime = (v) => {
    if (typeof v === 'number') return v;
    const name = v;
    const mark = timeline.findLast((e) => entryOf(e).entryType === 'mark' && entryOf(e).name === name);
    if (mark !== undefined) return entryOf(mark).startTime;
    // A worker has no `performance.timing`.
    const time = S.timeOf === undefined ? null : S.timeOf(name);
    if (time !== null) return Math.max(0, time - S.timeOf('navigationStart'));
    fail('SyntaxError', `The mark '${name}' does not exist`);
  };
  // A member `start` or `end` of `PerformanceMeasureOptions`: `(DOMString or DOMHighResTimeStamp)`.
  const timePoint = (v) => (v === undefined ? undefined : typeof v === 'number' ? v : str(v));
  const clear = (type, name) => {
    const n = name === undefined ? undefined : str(name);
    for (let i = timeline.length - 1; i >= 0; i--) {
      const e = entryOf(timeline[i]);
      if (e.entryType === type && (n === undefined || e.name === n)) timeline.splice(i, 1);
    }
  };
  const allEntries = () => {
    takeResources();
    takeMetrics();
    return [...timeline].sort((a, b) => entryOf(a).startTime - entryOf(b).startTime);
  };
  const timed = (v) => { if (v !== S.performance) throw new TypeError('Illegal invocation'); };
  // The members of `toJSON` that only a document has.
  S.performanceParts = () => ({});
  mix(win.Performance.prototype, {
    mark(name, options = undefined) { timed(this); return queueEntry(arguments.length === 0 ? new PerformanceMark() : new PerformanceMark(name, options)); },
    measure(name, startOrOptions = undefined, endMark = undefined) {
      timed(this);
      if (arguments.length === 0) throw new TypeError('A measure needs a name');
      const text = str(name);
      // The conversion of the arguments: the members of `PerformanceMeasureOptions` in the order of the standard,
      // or the name of the start mark.
      let o = null, startName;
      if (startOrOptions !== null && typeof startOrOptions === 'object') {
        const detail = member(startOrOptions, 'detail');
        const duration = member(startOrOptions, 'duration');
        const given = { __proto__: null, detail, duration: duration === undefined ? undefined : num(duration) };
        given.end = timePoint(member(startOrOptions, 'end'));
        given.start = timePoint(member(startOrOptions, 'start'));
        // An object without `start`, `end`, `duration`, and `detail` is the same as no options.
        if (given.detail !== undefined || given.duration !== undefined || given.end !== undefined || given.start !== undefined) o = given;
      } else if (startOrOptions !== undefined && startOrOptions !== null) {
        startName = str(startOrOptions);
      }
      const endName = endMark === undefined ? undefined : str(endMark);
      if (o !== null && (endName !== undefined || (o.start === undefined && o.end === undefined) || (o.start !== undefined && o.end !== undefined && o.duration !== undefined))) {
        throw new TypeError('The options of the measure are not valid');
      }
      let end;
      if (endName !== undefined) end = markTime(endName);
      else if (o !== null && o.end !== undefined) end = markTime(o.end);
      else if (o !== null && o.duration !== undefined) end = markTime(o.start) + o.duration;
      else end = $.now();
      let startTime = 0;
      if (o !== null && o.start !== undefined) startTime = markTime(o.start);
      else if (o !== null && o.duration !== undefined) startTime = end - o.duration;
      else if (startName !== undefined) startTime = markTime(startName);
      const detail = o === null || o.detail === undefined ? null : win.structuredClone(o.detail);
      return queueEntry(new PerformanceMeasure(secret, { name: text, entryType: 'measure', startTime, duration: end - startTime, detail }));
    },
    clearMarks(name = undefined) { timed(this); clear('mark', name); },
    clearMeasures(name = undefined) { timed(this); clear('measure', name); },
    clearResourceTimings() {
      timed(this);
      takeResources();
      clear('resource');
      resources = 0;
    },
    setResourceTimingBufferSize(size) {
      timed(this);
      if (arguments.length === 0) throw new TypeError('The buffer needs a size');
      const n = num(size) >>> 0;
      takeResources();
      room = n;
    },
    getEntries() { timed(this); return allEntries(); },
    getEntriesByType(type) { timed(this); type = str(type); return byType(allEntries(), type); },
    getEntriesByName(name, type = undefined) { timed(this); return byName(allEntries(), name, type); },
  });
})
