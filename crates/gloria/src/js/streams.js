// The Streams Standard: `ReadableStream`, `WritableStream`, `TransformStream`, their readers, writers, and
// controllers, the two queuing strategies, `TextEncoderStream`, and `TextDecoderStream`.
//
// The functions follow the algorithms of the standard, and their names are short forms of the names there
// (`rsCancel` is ReadableStreamCancel). The state of a stream is a plain object that only this file holds.
//
// Not implemented: readable byte streams (`type: 'bytes'`, BYOB readers) and the transfer of a stream with
// `postMessage`. The constructor of a byte stream throws a `NotSupportedError`.
//
// The value of the file is a function. `S.streams` gets the functions that the other parts of the bindings use.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, isAborted, reasonOf, isSignal, follow, str, num, member } = S;
  const Promise = win.Promise, U8 = win.Uint8Array, WeakMap = win.WeakMap, Symbol = win.Symbol;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const internal = {};
  const illegal = () => { throw new TypeError('Illegal constructor'); };

  // ---- Bytes ----

  const typedArrayName = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(U8.prototype), Symbol.toStringTag).get;
  // True for a Uint8Array of each realm.
  const isBytes = (v) => v !== null && typeof v === 'object' && typedArrayName.call(v) === 'Uint8Array';
  const bufferLength = Object.getOwnPropertyDescriptor(win.ArrayBuffer.prototype, 'byteLength').get;
  const sharedLength = typeof win.SharedArrayBuffer === 'function' ? Object.getOwnPropertyDescriptor(win.SharedArrayBuffer.prototype, 'byteLength').get : null;
  const isView = win.ArrayBuffer.isView;
  // The bytes of a `BufferSource` of each realm as a buffer that Rust can read: the buffer, or a copy of the
  // part that a view shows. `null`: the value is not a buffer and not a view.
  const bufferOf = (v) => {
    if (v === null || typeof v !== 'object') return null;
    if (isView(v)) return S.copyBuffer(v);
    for (const length of [bufferLength, sharedLength]) {
      try {
        if (length !== null) { length.call(v); return v; }
      } catch (e) {
        // The value is not a buffer of this kind.
      }
    }
    return null;
  };

  // ---- Promises ----

  // A promise with its functions. `pending` is false after the first call of one of them.
  const deferred = () => {
    const d = { pending: true };
    d.promise = new Promise((resolve, reject) => {
      d.resolve = (v) => { d.pending = false; resolve(v); };
      d.reject = (e) => { d.pending = false; reject(e); };
    });
    return d;
  };
  const settled = (promise) => ({ promise, pending: false, resolve() {}, reject() {} });
  const resolved = (v) => Promise.resolve(v);
  const rejected = (e) => Promise.reject(e);
  // A rejection of this promise is not an error that no code handled.
  const handled = (p) => { p.then(undefined, () => {}); return p; };
  const later = (f) => { resolved().then(f); };
  // Calls a function of the page. The result is a promise, also if the function throws.
  const promiseCall = (f, self, ...args) => {
    try {
      return resolved(Reflect.apply(f, self, args));
    } catch (e) {
      return rejected(e);
    }
  };
  // A dictionary of a script (an underlying source, a sink, a transformer, a strategy, options): `undefined`,
  // `null`, or an object. The members are read with `member` in the view of the script (`convert.rs`).
  const dictionary = (v, what) => {
    if (v !== undefined && v !== null && typeof v !== 'object' && typeof v !== 'function') throw new TypeError(`${what} is not an object`);
    return v;
  };
  // A callback function member of a dictionary of a script. The stream calls it later with the dictionary as
  // `this`, as the Streams Standard says.
  const method = (object, name) => {
    const f = member(object, name);
    if (f === undefined) return undefined;
    if (typeof f !== 'function') throw new TypeError(`'${name}' is not a function`);
    return f;
  };
  const one = () => 1;
  // The high water mark and the size function of a strategy of a script. The conversion of Web IDL comes at the
  // entry of the constructor; the check of the mark (`markOf`) comes later in the steps of the standard.
  const strategyOf = (strategy, defaultMark) => {
    strategy = dictionary(strategy, 'The strategy');
    const mark = member(strategy, 'highWaterMark');
    const hwm = mark === undefined ? defaultMark : num(mark);
    const size = member(strategy, 'size');
    if (size !== undefined && typeof size !== 'function') throw new TypeError("'size' is not a function");
    return [hwm, size === undefined ? one : (chunk) => size(chunk)];
  };
  const markOf = (hwm) => {
    if (hwm !== hwm || hwm < 0) throw new RangeError('The high water mark is not a number that is 0 or more');
    return hwm;
  };
  // The size of a chunk as the queue counts it. A RangeError: the size function gave no such number.
  // The value of a size function of a script is an `unrestricted double` (Web IDL).
  const sizeOf = (size) => {
    size = num(size);
    if (!(size >= 0) || size === Infinity) throw new RangeError('The size of a chunk is not a finite number that is 0 or more');
    return size;
  };

  // ---- ReadableStream: the stream and its controller ----

  const rsCanCloseOrEnqueue = (c) => !c.closeRequested && c.stream.state === 'readable';
  const rsDesired = (c) => (c.stream.state === 'errored' ? null : c.stream.state === 'closed' ? 0 : c.hwm - c.total);
  const rsShouldPull = (c) => {
    const s = c.stream;
    if (!rsCanCloseOrEnqueue(c) || !c.started) return false;
    if (s.reader && s.reader.reads.length > 0) return true;
    return rsDesired(c) > 0;
  };
  const rsCallPull = (c) => {
    if (!rsShouldPull(c)) return;
    if (c.pulling) { c.pullAgain = true; return; }
    c.pulling = true;
    c.pull().then(() => {
      c.pulling = false;
      if (c.pullAgain) { c.pullAgain = false; rsCallPull(c); }
    }, (e) => rsCtlError(c, e));
  };
  const rsCtlClear = (c) => { c.pull = c.cancel = c.size = undefined; };
  const rsClose = (s) => {
    s.state = 'closed';
    const r = s.reader;
    if (!r) return;
    r.closed.resolve(undefined);
    const reads = r.reads;
    r.reads = [];
    for (const q of reads) q.close();
  };
  const rsError = (s, e) => {
    s.state = 'errored';
    s.storedError = e;
    const r = s.reader;
    if (!r) return;
    r.closed.reject(e);
    handled(r.closed.promise);
    const reads = r.reads;
    r.reads = [];
    for (const q of reads) q.error(e);
  };
  const rsCtlClose = (c) => {
    if (!rsCanCloseOrEnqueue(c)) return;
    c.closeRequested = true;
    if (c.queue.length === 0) { rsCtlClear(c); rsClose(c.stream); }
  };
  const rsCtlError = (c, e) => {
    const s = c.stream;
    if (s.state !== 'readable') return;
    c.queue = [];
    c.total = 0;
    rsCtlClear(c);
    rsError(s, e);
  };
  const rsCtlEnqueue = (c, chunk) => {
    if (!rsCanCloseOrEnqueue(c)) return;
    const s = c.stream;
    if (s.reader && s.reader.reads.length > 0) {
      s.reader.reads.shift().chunk(chunk);
    } else {
      let size;
      try {
        size = sizeOf(c.size(chunk));
      } catch (e) {
        rsCtlError(c, e);
        throw e;
      }
      c.queue.push({ value: chunk, size });
      c.total += size;
    }
    rsCallPull(c);
  };
  const rsCancel = (s, reason) => {
    s.disturbed = true;
    if (s.state === 'closed') return resolved(undefined);
    if (s.state === 'errored') return rejected(s.storedError);
    rsClose(s);
    const c = s.ctl;
    c.queue = [];
    c.total = 0;
    const result = c.cancel(reason);
    rsCtlClear(c);
    return result.then(() => undefined);
  };
  // Gives the next chunk to a read request: `chunk`, `close`, and `error` are its three answers.
  const rsRead = (r, request) => {
    const s = r.stream;
    s.disturbed = true;
    if (s.state === 'closed') return request.close();
    if (s.state === 'errored') return request.error(s.storedError);
    const c = s.ctl;
    if (c.queue.length > 0) {
      const { value, size } = c.queue.shift();
      c.total = Math.max(0, c.total - size);
      if (c.closeRequested && c.queue.length === 0) { rsCtlClear(c); rsClose(s); } else rsCallPull(c);
      request.chunk(value);
    } else {
      r.reads.push(request);
      rsCallPull(c);
    }
  };
  const rsReadPromise = (r) => {
    const d = deferred();
    rsRead(r, { chunk: (value) => d.resolve({ value, done: false }), close: () => d.resolve({ value: undefined, done: true }), error: d.reject });
    return d.promise;
  };
  // Connects a new stream to its algorithms. `start` gets the controller object; `pull` and `cancel` give promises.
  const rsSetup = (s, start, pull, cancel, hwm, size) => {
    const c = { stream: s, queue: [], total: 0, started: false, closeRequested: false, pullAgain: false, pulling: false, hwm, size, pull, cancel };
    s.ctl = c;
    c.pub = new ReadableStreamDefaultController(internal, c);
    const result = start(c.pub);
    resolved(result).then(() => { c.started = true; rsCallPull(c); }, (e) => rsCtlError(c, e));
  };
  const rsNew = () => ({ state: 'readable', storedError: undefined, reader: null, disturbed: false, ctl: null, pub: null });
  // A stream of the bindings.
  const rsCreate = (start, pull, cancel, hwm = 1, size = one) => {
    const s = rsNew();
    new ReadableStream(internal, s);
    rsSetup(s, start, pull, cancel, hwm, size);
    return s;
  };

  // ---- ReadableStream: the reader ----

  const readerLocked = () => new TypeError('The stream has a reader');
  const readerReleased = () => new TypeError('The reader has no stream');
  const rdInit = (s) => {
    if (s.reader) throw readerLocked();
    const r = { stream: s, reads: [], closed: null };
    s.reader = r;
    if (s.state === 'readable') r.closed = deferred();
    else if (s.state === 'closed') r.closed = settled(resolved(undefined));
    else r.closed = settled(handled(rejected(s.storedError)));
    return r;
  };
  const rdRelease = (r) => {
    const s = r.stream;
    if (!s) return;
    const e = readerReleased();
    if (s.state === 'readable' && r.closed.pending) r.closed.reject(e); else r.closed = settled(rejected(e));
    handled(r.closed.promise);
    s.reader = null;
    r.stream = null;
    const reads = r.reads;
    r.reads = [];
    for (const q of reads) q.error(e);
  };

  let rsState, isReadable;
  class ReadableStreamDefaultController {
    #c;
    constructor(key, c) {
      if (key !== internal) illegal();
      this.#c = c;
    }
    get desiredSize() { return rsDesired(this.#c); }
    close() {
      if (!rsCanCloseOrEnqueue(this.#c)) throw new TypeError('The stream is closed, or it has an error');
      rsCtlClose(this.#c);
    }
    enqueue(chunk = undefined) {
      if (!rsCanCloseOrEnqueue(this.#c)) throw new TypeError('The stream is closed, or it has an error');
      rsCtlEnqueue(this.#c, chunk);
    }
    error(e = undefined) { rsCtlError(this.#c, e); }
  }
  tag(ReadableStreamDefaultController, 'ReadableStreamDefaultController');

  class ReadableStreamDefaultReader {
    #r;
    constructor(stream) {
      this.#r = rdInit(rsState(stream));
    }
    get closed() { return this.#r.closed.promise; }
    cancel(reason = undefined) {
      const r = this.#r;
      if (!r.stream) return rejected(readerReleased());
      return rsCancel(r.stream, reason);
    }
    read() {
      const r = this.#r;
      if (!r.stream) return rejected(readerReleased());
      return rsReadPromise(r);
    }
    releaseLock() { rdRelease(this.#r); }
  }
  tag(ReadableStreamDefaultReader, 'ReadableStreamDefaultReader');

  // ---- ReadableStream: the async iterator ----

  const AsyncIteratorPrototype = Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype);
  const iterators = new WeakMap();
  const iteratorOf = (v) => {
    const it = iterators.get(v);
    if (!it) throw new TypeError('The value is not an iterator of a ReadableStream');
    return it;
  };
  // The steps of one iterator run one after the other.
  const chain = (it, step) => {
    it.ongoing = it.ongoing ? it.ongoing.then(step, step) : promiseCall(step);
    return it.ongoing;
  };
  // The functions of this file do not nest deep: the parser must read the file on a thread with a small stack.
  const iteratorNext = (it) => {
    if (it.done) return { value: undefined, done: true };
    const d = deferred();
    const end = () => { it.done = true; rdRelease(it.reader); };
    const chunk = (value) => d.resolve({ value, done: false });
    const close = () => { end(); d.resolve({ value: undefined, done: true }); };
    const error = (e) => { end(); d.reject(e); };
    rsRead(it.reader, { chunk, close, error });
    return d.promise;
  };
  const iteratorReturn = (it, value) => {
    const last = { value, done: true };
    if (it.done) return last;
    it.done = true;
    const r = it.reader;
    if (it.preventCancel) { rdRelease(r); return last; }
    const result = rsCancel(r.stream, value);
    rdRelease(r);
    return result.then(() => last);
  };
  const ReadableStreamAsyncIteratorPrototype = Object.setPrototypeOf({
    next() {
      const it = iteratorOf(this);
      return chain(it, () => iteratorNext(it));
    },
    return(value = undefined) {
      const it = iteratorOf(this);
      return chain(it, () => iteratorReturn(it, value));
    },
  }, AsyncIteratorPrototype);
  Object.defineProperty(ReadableStreamAsyncIteratorPrototype, 'next', { enumerable: false });
  Object.defineProperty(ReadableStreamAsyncIteratorPrototype, 'return', { enumerable: false });

  // ---- WritableStream: the stream ----

  const CLOSE = {};
  const wsCloseQueuedOrInFlight = (s) => s.closeRequest !== undefined || s.inFlightClose !== undefined;
  const wsHasInFlight = (s) => s.inFlightWrite !== undefined || s.inFlightClose !== undefined;
  const wcClear = (c) => { c.write = c.close = c.abort = c.size = undefined; };
  const wcBackpressure = (c) => c.hwm - c.total <= 0;
  const wrEnsureReadyRejected = (w, e) => {
    if (w.ready.pending) w.ready.reject(e); else w.ready = settled(rejected(e));
    handled(w.ready.promise);
  };
  const wrEnsureClosedRejected = (w, e) => {
    if (w.closed.pending) w.closed.reject(e); else w.closed = settled(rejected(e));
    handled(w.closed.promise);
  };
  const wsRejectCloseAndClosed = (s) => {
    if (s.closeRequest !== undefined) {
      s.closeRequest.reject(s.storedError);
      s.closeRequest = undefined;
    }
    const w = s.writer;
    if (w) { w.closed.reject(s.storedError); handled(w.closed.promise); }
  };
  const wsFinishErroring = (s) => {
    s.state = 'errored';
    const c = s.ctl;
    c.queue = [];
    c.total = 0;
    const e = s.storedError;
    const requests = s.writeRequests;
    s.writeRequests = [];
    for (const request of requests) request.reject(e);
    const a = s.pendingAbort;
    if (a === undefined) return wsRejectCloseAndClosed(s);
    s.pendingAbort = undefined;
    if (a.wasErroring) {
      a.reject(e);
      return wsRejectCloseAndClosed(s);
    }
    const result = c.abort ? c.abort(a.reason) : resolved(undefined);
    wcClear(c);
    result.then(() => { a.resolve(undefined); wsRejectCloseAndClosed(s); }, (r) => { a.reject(r); wsRejectCloseAndClosed(s); });
  };
  const wsStartErroring = (s, reason) => {
    s.state = 'erroring';
    s.storedError = reason;
    const w = s.writer;
    if (w) wrEnsureReadyRejected(w, reason);
    if (!wsHasInFlight(s) && s.ctl.started) wsFinishErroring(s);
  };
  const wsDealWithRejection = (s, e) => {
    if (s.state === 'writable') wsStartErroring(s, e); else wsFinishErroring(s);
  };
  const wsUpdateBackpressure = (s, backpressure) => {
    const w = s.writer;
    if (w && backpressure !== s.backpressure) {
      if (backpressure) w.ready = deferred(); else w.ready.resolve(undefined);
    }
    s.backpressure = backpressure;
  };
  const wcErrorIfNeeded = (c, e) => {
    if (c.stream.state === 'writable') { wcClear(c); wsStartErroring(c.stream, e); }
  };
  const wcDequeue = (c) => {
    const { size } = c.queue.shift();
    c.total = Math.max(0, c.total - size);
  };
  const wcAdvance = (c) => {
    const s = c.stream;
    if (!c.started || s.inFlightWrite !== undefined) return;
    if (s.state === 'erroring') return wsFinishErroring(s);
    if (s.state !== 'writable' || c.queue.length === 0) return;
    const { value } = c.queue[0];
    if (value === CLOSE) {
      s.inFlightClose = s.closeRequest;
      s.closeRequest = undefined;
      wcDequeue(c);
      const result = c.close();
      wcClear(c);
      result.then(() => {
        s.inFlightClose.resolve(undefined);
        s.inFlightClose = undefined;
        if (s.state === 'erroring') {
          s.storedError = undefined;
          if (s.pendingAbort !== undefined) { s.pendingAbort.resolve(undefined); s.pendingAbort = undefined; }
        }
        s.state = 'closed';
        if (s.writer) s.writer.closed.resolve(undefined);
      }, (e) => {
        s.inFlightClose.reject(e);
        s.inFlightClose = undefined;
        if (s.pendingAbort !== undefined) { s.pendingAbort.reject(e); s.pendingAbort = undefined; }
        wsDealWithRejection(s, e);
      });
    } else {
      s.inFlightWrite = s.writeRequests.shift();
      c.write(value).then(() => {
        s.inFlightWrite.resolve(undefined);
        s.inFlightWrite = undefined;
        const state = s.state;
        wcDequeue(c);
        if (!wsCloseQueuedOrInFlight(s) && state === 'writable') wsUpdateBackpressure(s, wcBackpressure(c));
        wcAdvance(c);
      }, (e) => {
        if (s.state === 'writable') wcClear(c);
        s.inFlightWrite.reject(e);
        s.inFlightWrite = undefined;
        wsDealWithRejection(s, e);
      });
    }
  };
  const wsAbort = (s, reason) => {
    if (s.state === 'closed' || s.state === 'errored') return resolved(undefined);
    s.ctl.abortController.abort(reason);
    const state = s.state;
    if (state === 'closed' || state === 'errored') return resolved(undefined);
    if (s.pendingAbort !== undefined) return s.pendingAbort.promise;
    const wasErroring = state === 'erroring';
    const d = deferred();
    s.pendingAbort = { promise: d.promise, resolve: d.resolve, reject: d.reject, reason: wasErroring ? undefined : reason, wasErroring };
    if (!wasErroring) wsStartErroring(s, reason);
    return d.promise;
  };
  const wsClose = (s) => {
    if (s.state === 'closed' || s.state === 'errored') return rejected(new TypeError('The stream is closed, or it has an error'));
    const d = deferred();
    s.closeRequest = d;
    const w = s.writer;
    if (w && s.backpressure && s.state === 'writable') w.ready.resolve(undefined);
    const c = s.ctl;
    c.queue.push({ value: CLOSE, size: 0 });
    wcAdvance(c);
    return d.promise;
  };
  const wsSetup = (s, start, write, close, abort, hwm, size) => {
    const c = { stream: s, queue: [], total: 0, started: false, hwm, size, write, close, abort, abortController: new win.AbortController() };
    s.ctl = c;
    c.pub = new WritableStreamDefaultController(internal, c);
    wsUpdateBackpressure(s, wcBackpressure(c));
    const result = start(c.pub);
    resolved(result).then(() => { c.started = true; wcAdvance(c); }, (e) => { c.started = true; wsDealWithRejection(s, e); });
  };
  const wsNew = () => ({ state: 'writable', storedError: undefined, writer: null, ctl: null, writeRequests: [], inFlightWrite: undefined, closeRequest: undefined,
    inFlightClose: undefined, pendingAbort: undefined, backpressure: false, pub: null });
  const wsCreate = (start, write, close, abort, hwm = 1, size = one) => {
    const s = wsNew();
    new WritableStream(internal, s);
    wsSetup(s, start, write, close, abort, hwm, size);
    return s;
  };

  // ---- WritableStream: the writer ----

  const writerReleased = () => new TypeError('The writer has no stream');
  const wrInit = (s) => {
    if (s.writer) throw new TypeError('The stream has a writer');
    const w = { stream: s, ready: null, closed: null };
    s.writer = w;
    if (s.state === 'writable') {
      w.ready = !wsCloseQueuedOrInFlight(s) && s.backpressure ? deferred() : settled(resolved(undefined));
      w.closed = deferred();
    } else if (s.state === 'erroring') {
      w.ready = settled(handled(rejected(s.storedError)));
      w.closed = deferred();
    } else if (s.state === 'closed') {
      w.ready = settled(resolved(undefined));
      w.closed = settled(resolved(undefined));
    } else {
      w.ready = settled(handled(rejected(s.storedError)));
      w.closed = settled(handled(rejected(s.storedError)));
    }
    return w;
  };
  const wrRelease = (w) => {
    const s = w.stream;
    if (!s) return;
    const e = writerReleased();
    wrEnsureReadyRejected(w, e);
    wrEnsureClosedRejected(w, e);
    s.writer = null;
    w.stream = null;
  };
  const wrDesired = (s) => (s.state === 'errored' || s.state === 'erroring' ? null : s.state === 'closed' ? 0 : s.ctl.hwm - s.ctl.total);
  const wrWrite = (w, chunk) => {
    const s = w.stream, c = s.ctl;
    let size = 1;
    if (c.size !== undefined) {
      try {
        size = c.size(chunk);
      } catch (e) {
        wcErrorIfNeeded(c, e);
      }
    }
    if (s !== w.stream) return rejected(writerReleased());
    const state = s.state;
    if (state === 'errored') return rejected(s.storedError);
    if (wsCloseQueuedOrInFlight(s) || state === 'closed') return rejected(new TypeError('The stream is closed, or it closes now'));
    if (state === 'erroring') return rejected(s.storedError);
    const d = deferred();
    s.writeRequests.push(d);
    try {
      size = sizeOf(size);
    } catch (e) {
      wcErrorIfNeeded(c, e);
      return d.promise;
    }
    c.queue.push({ value: chunk, size });
    c.total += size;
    if (!wsCloseQueuedOrInFlight(s) && s.state === 'writable') wsUpdateBackpressure(s, wcBackpressure(c));
    wcAdvance(c);
    return d.promise;
  };
  // The close of a pipe: a stream that is closed already, or that closes, is not an error.
  const wrCloseWithErrorPropagation = (w) => {
    const s = w.stream;
    if (wsCloseQueuedOrInFlight(s) || s.state === 'closed') return resolved(undefined);
    if (s.state === 'errored') return rejected(s.storedError);
    return wsClose(s);
  };

  let wsState, isWritable;
  class WritableStreamDefaultController {
    #c;
    constructor(key, c) {
      if (key !== internal) illegal();
      this.#c = c;
    }
    get signal() { return this.#c.abortController.signal; }
    error(e = undefined) {
      const c = this.#c;
      if (c.stream.state !== 'writable') return;
      wcClear(c);
      wsStartErroring(c.stream, e);
    }
  }
  tag(WritableStreamDefaultController, 'WritableStreamDefaultController');

  class WritableStreamDefaultWriter {
    #w;
    constructor(stream) {
      this.#w = wrInit(wsState(stream));
    }
    get closed() { return this.#w.closed.promise; }
    get desiredSize() {
      const w = this.#w;
      if (!w.stream) throw writerReleased();
      return wrDesired(w.stream);
    }
    get ready() { return this.#w.ready.promise; }
    abort(reason = undefined) {
      const w = this.#w;
      if (!w.stream) return rejected(writerReleased());
      return wsAbort(w.stream, reason);
    }
    close() {
      const w = this.#w;
      if (!w.stream) return rejected(writerReleased());
      if (wsCloseQueuedOrInFlight(w.stream)) return rejected(new TypeError('The stream closes already'));
      return wsClose(w.stream);
    }
    releaseLock() { wrRelease(this.#w); }
    write(chunk = undefined) {
      const w = this.#w;
      if (!w.stream) return rejected(writerReleased());
      return wrWrite(w, chunk);
    }
  }
  tag(WritableStreamDefaultWriter, 'WritableStreamDefaultWriter');

  class WritableStream {
    #s;
    constructor(sink = undefined, strategy = undefined) {
      if (sink === internal) {
        this.#s = strategy;
        strategy.pub = this;
        return;
      }
      const source = sink === undefined || sink === null ? null : sink;
      // Web IDL converts the strategy (an argument) before the steps convert the sink. The members of a
      // dictionary come in the order of their names.
      const [hwm, size] = strategyOf(strategy, 1);
      const d = dictionary(sink, 'The sink');
      const abort = method(d, 'abort'), close = method(d, 'close'), start = method(d, 'start');
      const type = member(d, 'type');
      const write = method(d, 'write');
      if (type !== undefined) throw new RangeError('A sink has no type');
      markOf(hwm);
      const s = wsNew();
      this.#s = s;
      s.pub = this;
      wsSetup(s,
        (controller) => (start === undefined ? undefined : Reflect.apply(start, source, [controller])),
        (chunk) => (write === undefined ? resolved(undefined) : promiseCall(write, source, chunk, s.ctl.pub)),
        () => (close === undefined ? resolved(undefined) : promiseCall(close, source)),
        (reason) => (abort === undefined ? resolved(undefined) : promiseCall(abort, source, reason)),
        hwm, size);
    }
    get locked() { return Boolean(this.#s.writer); }
    abort(reason = undefined) {
      const s = this.#s;
      if (s.writer) return rejected(new TypeError('The stream has a writer'));
      return wsAbort(s, reason);
    }
    close() {
      const s = this.#s;
      if (s.writer) return rejected(new TypeError('The stream has a writer'));
      if (wsCloseQueuedOrInFlight(s)) return rejected(new TypeError('The stream closes already'));
      return wsClose(s);
    }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    static {
      isWritable = (v) => v !== null && typeof v === 'object' && #s in v;
      wsState = (v) => {
        if (!isWritable(v)) throw new TypeError('The value is not a WritableStream');
        return v.#s;
      };
    }
  }
  tag(WritableStream, 'WritableStream');

  // ---- The pipe ----

  // ReadableStreamPipeTo. The result is the promise of the pipe.
  const pipe = (source, dest, preventClose, preventAbort, preventCancel, signal) => {
    const reader = rdInit(source), writer = wrInit(dest);
    source.disturbed = true;
    let shuttingDown = false;
    let currentWrite = resolved(undefined);
    const done = deferred();
    const finalize = (isError, error) => {
      wrRelease(writer);
      rdRelease(reader);
      if (isError) done.reject(error); else done.resolve(undefined);
    };
    const writesFinish = () => {
      const last = currentWrite;
      return currentWrite.then(() => (last !== currentWrite ? writesFinish() : undefined));
    };
    // Stops the pipe. `action` gives a promise, or it is absent.
    const shutdown = (action, isError, error) => {
      if (shuttingDown) return;
      shuttingDown = true;
      const rest = () => {
        if (action === undefined) return finalize(isError, error);
        action().then(() => finalize(isError, error), (e) => finalize(true, e));
      };
      if (dest.state === 'writable' && !wsCloseQueuedOrInFlight(dest)) writesFinish().then(rest); else rest();
    };
    if (signal !== undefined) {
      const abort = () => {
        const error = reasonOf(signal);
        const actions = [];
        if (!preventAbort) actions.push(() => (dest.state === 'writable' ? wsAbort(dest, error) : resolved(undefined)));
        if (!preventCancel) actions.push(() => (source.state === 'readable' ? rsCancel(source, error) : resolved(undefined)));
        shutdown(() => Promise.all(actions.map((action) => action())), true, error);
      };
      if (isAborted(signal)) {
        abort();
        return done.promise;
      }
      follow(signal, abort);
    }
    const readOne = (resolve, reject) => {
      if (shuttingDown) return resolve(true);
      const chunk = (value) => {
        currentWrite = wrWrite(writer, value).then(undefined, () => {});
        resolve(false);
      };
      rsRead(reader, { chunk, close: () => resolve(true), error: reject });
    };
    const step = () => {
      if (shuttingDown) return resolved(true);
      return writer.ready.promise.then(() => new Promise(readOne));
    };
    const loop = (resolve, reject) => { step().then((end) => { if (end) resolve(); else loop(resolve, reject); }, reject); };
    const sourceError = (e) => shutdown(preventAbort ? undefined : () => wsAbort(dest, e), true, e);
    const destError = (e) => shutdown(preventCancel ? undefined : () => rsCancel(source, e), true, e);
    if (source.state === 'errored') sourceError(source.storedError); else reader.closed.promise.then(undefined, (e) => { if (source.state === 'errored') sourceError(e); });
    if (dest.state === 'errored') destError(dest.storedError); else writer.closed.promise.then(undefined, (e) => { if (dest.state === 'errored') destError(e); });
    const sourceClosed = () => shutdown(preventClose ? undefined : () => wrCloseWithErrorPropagation(writer));
    if (source.state === 'closed') sourceClosed(); else reader.closed.promise.then(() => sourceClosed(), () => {});
    if (wsCloseQueuedOrInFlight(dest) || dest.state === 'closed') destError(new TypeError('The destination of the pipe is closed'));
    handled(new Promise(loop));
    return done.promise;
  };
  // `StreamPipeOptions` of a script. The members come in the order of their names.
  const pipeOptions = (options) => {
    const o = dictionary(options, 'The options');
    const preventAbort = Boolean(member(o, 'preventAbort'));
    const preventCancel = Boolean(member(o, 'preventCancel'));
    const preventClose = Boolean(member(o, 'preventClose'));
    const signal = member(o, 'signal');
    if (signal !== undefined && !isSignal(signal)) throw new TypeError("'signal' is not an AbortSignal");
    return [preventClose, preventAbort, preventCancel, signal];
  };

  // ---- Tee ----

  // ReadableStreamDefaultTee: two streams that give the chunks of one stream.
  const tee = (s) => {
    const reader = rdInit(s);
    let reading = false, readAgain = false, canceled1 = false, canceled2 = false, reason1, reason2, b1, b2;
    const cancelled = deferred();
    const pull = () => {
      if (reading) { readAgain = true; return resolved(undefined); }
      reading = true;
      rsRead(reader, {
        chunk: (chunk) => later(() => {
          readAgain = false;
          if (!canceled1) rsCtlEnqueue(b1.ctl, chunk);
          if (!canceled2) rsCtlEnqueue(b2.ctl, chunk);
          reading = false;
          if (readAgain) pull();
        }),
        close: () => {
          reading = false;
          if (!canceled1) rsCtlClose(b1.ctl);
          if (!canceled2) rsCtlClose(b2.ctl);
          if (!canceled1 || !canceled2) cancelled.resolve(undefined);
        },
        error: () => { reading = false; },
      });
      return resolved(undefined);
    };
    const cancel1 = (reason) => {
      canceled1 = true;
      reason1 = reason;
      if (canceled2) cancelled.resolve(rsCancel(s, [reason1, reason2]));
      return cancelled.promise;
    };
    const cancel2 = (reason) => {
      canceled2 = true;
      reason2 = reason;
      if (canceled1) cancelled.resolve(rsCancel(s, [reason1, reason2]));
      return cancelled.promise;
    };
    b1 = rsCreate(() => undefined, pull, cancel1);
    b2 = rsCreate(() => undefined, pull, cancel2);
    reader.closed.promise.then(undefined, (e) => {
      rsCtlError(b1.ctl, e);
      rsCtlError(b2.ctl, e);
      if (!canceled1 || !canceled2) cancelled.resolve(undefined);
    });
    return [b1.pub, b2.pub];
  };

  // ---- ReadableStream: the interface ----

  class ReadableStream {
    #s;
    constructor(source = undefined, strategy = undefined) {
      if (source === internal) {
        this.#s = strategy;
        strategy.pub = this;
        return;
      }
      const self = source === undefined || source === null ? null : source;
      // Web IDL converts the strategy (an argument) before the steps convert the source. The members of a
      // dictionary come in the order of their names.
      const [hwm, size] = strategyOf(strategy, 1);
      const d = dictionary(source, 'The source');
      const chunkSize = member(d, 'autoAllocateChunkSize');
      if (chunkSize !== undefined) num(chunkSize);
      const cancel = method(d, 'cancel'), pull = method(d, 'pull'), start = method(d, 'start');
      const type = member(d, 'type');
      if (type !== undefined) {
        const name = str(type);
        if (name === 'bytes') fail('NotSupportedError', 'A readable byte stream is not implemented');
        throw new TypeError(`'${name}' is not a type of a ReadableStream`);
      }
      markOf(hwm);
      const s = rsNew();
      this.#s = s;
      s.pub = this;
      rsSetup(s,
        (controller) => (start === undefined ? undefined : Reflect.apply(start, self, [controller])),
        () => (pull === undefined ? resolved(undefined) : promiseCall(pull, self, s.ctl.pub)),
        (reason) => (cancel === undefined ? resolved(undefined) : promiseCall(cancel, self, reason)),
        hwm, size);
    }
    // A stream that gives the values of an iterable or of an async iterable.
    static from(iterable) {
      if (iterable === null || iterable === undefined) throw new TypeError('The value is not iterable');
      // The iterable is a value of the script: the reads of its methods see it as the script sees it.
      let make = member(Object(iterable), Symbol.asyncIterator);
      const sync = make === undefined || make === null;
      if (sync) make = member(Object(iterable), Symbol.iterator);
      if (typeof make !== 'function') throw new TypeError('The value is not iterable');
      const iterator = Reflect.apply(make, iterable, []);
      if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) throw new TypeError('The iterator is not an object');
      // The iterator and its results are objects of the script: the reads see them as the script sees them.
      const next = member(iterator, 'next');
      const object = (r) => {
        if (r === null || (typeof r !== 'object' && typeof r !== 'function')) throw new TypeError('The result of the iterator is not an object');
        return r;
      };
      const s = rsCreate(() => undefined,
        () => promiseCall(next, iterator).then((r) => {
          if (member(object(r), 'done')) return rsCtlClose(s.ctl);
          const value = member(r, 'value');
          // The values of an iterable that is not async can be promises.
          if (sync) return resolved(value).then((v) => rsCtlEnqueue(s.ctl, v));
          rsCtlEnqueue(s.ctl, value);
        }),
        (reason) => {
          let end;
          try {
            end = member(iterator, 'return');
          } catch (e) {
            return rejected(e);
          }
          if (end === undefined || end === null) return resolved(undefined);
          return promiseCall(end, iterator, reason).then((r) => { object(r); });
        }, 0);
      return s.pub;
    }
    get locked() { return Boolean(this.#s.reader); }
    cancel(reason = undefined) {
      const s = this.#s;
      if (s.reader) return rejected(readerLocked());
      return rsCancel(s, reason);
    }
    getReader(options = undefined) {
      const mode = member(dictionary(options, 'The options'), 'mode');
      if (mode === undefined) return new ReadableStreamDefaultReader(this);
      const name = str(mode);
      // A BYOB reader is only for a byte stream, and this stream is not one.
      if (name === 'byob') throw new TypeError('The stream is not a byte stream: it has no BYOB reader');
      throw new TypeError(`'${name}' is not a mode of a reader`);
    }
    pipeThrough(transform, options = undefined) {
      const s = this.#s;
      const t = dictionary(transform, 'The transform');
      const readable = member(t, 'readable'), writable = member(t, 'writable');
      if (!isReadable(readable)) throw new TypeError("'readable' is not a ReadableStream");
      const dest = wsState(writable);
      const [preventClose, preventAbort, preventCancel, signal] = pipeOptions(options);
      if (s.reader) throw readerLocked();
      if (dest.writer) throw new TypeError('The writable stream has a writer');
      handled(pipe(s, dest, preventClose, preventAbort, preventCancel, signal));
      return readable;
    }
    pipeTo(destination, options = undefined) {
      try {
        const s = this.#s;
        const dest = wsState(destination);
        const [preventClose, preventAbort, preventCancel, signal] = pipeOptions(options);
        if (s.reader) throw readerLocked();
        if (dest.writer) throw new TypeError('The writable stream has a writer');
        return pipe(s, dest, preventClose, preventAbort, preventCancel, signal);
      } catch (e) {
        return rejected(e);
      }
    }
    tee() { return tee(this.#s); }
    values(options = undefined) {
      const preventCancel = Boolean(member(dictionary(options, 'The options'), 'preventCancel'));
      const iterator = Object.create(ReadableStreamAsyncIteratorPrototype);
      iterators.set(iterator, { reader: rdInit(this.#s), preventCancel, done: false, ongoing: null });
      return iterator;
    }
    static {
      isReadable = (v) => v !== null && typeof v === 'object' && #s in v;
      rsState = (v) => {
        if (!isReadable(v)) throw new TypeError('The value is not a ReadableStream');
        return v.#s;
      };
    }
  }
  Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, { value: ReadableStream.prototype.values, writable: true, configurable: true });
  tag(ReadableStream, 'ReadableStream');

  // ---- TransformStream ----

  const tsSetBackpressure = (t, backpressure) => {
    if (t.change !== undefined) t.change.resolve(undefined);
    t.change = deferred();
    t.backpressure = backpressure;
  };
  const tsUnblockWrite = (t) => { if (t.backpressure) tsSetBackpressure(t, false); };
  const tcClear = (c) => { c.transform = c.flush = c.cancel = undefined; };
  const tsErrorWritableAndUnblockWrite = (t, e) => {
    tcClear(t.ctl);
    wcErrorIfNeeded(t.writable.ctl, e);
    tsUnblockWrite(t);
  };
  const tsError = (t, e) => {
    rsCtlError(t.readable.ctl, e);
    tsErrorWritableAndUnblockWrite(t, e);
  };
  const tcEnqueue = (t, chunk) => {
    const rc = t.readable.ctl;
    if (!rsCanCloseOrEnqueue(rc)) throw new TypeError('The readable side is closed, or it has an error');
    try {
      rsCtlEnqueue(rc, chunk);
    } catch (e) {
      tsErrorWritableAndUnblockWrite(t, e);
      throw t.readable.storedError;
    }
    if (!rsShouldPull(rc) !== t.backpressure) tsSetBackpressure(t, true);
  };
  const tcTransform = (t, chunk) => {
    const transform = t.ctl.transform;
    if (transform === undefined) return rejected(new TypeError('The transform stream ended'));
    return transform(chunk).then(undefined, (e) => { tsError(t, e); throw e; });
  };
  // The end of one side: `run` gives the promise of the algorithm of the transformer, and `done` and `failed`
  // are the steps after it. The three ends (close, abort, and cancel) share one promise.
  const tsFinish = (t, run, done, failed) => {
    const c = t.ctl;
    if (c.finish !== undefined) return c.finish.promise;
    c.finish = deferred();
    const result = run(c);
    tcClear(c);
    result.then(() => {
      try {
        done();
        c.finish.resolve(undefined);
      } catch (e) {
        c.finish.reject(e);
      }
    }, (e) => { failed(e); c.finish.reject(e); });
    return c.finish.promise;
  };
  const tsInit = (t, started, writableMark, writableSize, readableMark, readableSize) => {
    const rd = () => t.readable, wr = () => t.writable;
    t.writable = wsCreate(() => started,
      (chunk) => {
        if (!t.backpressure) return tcTransform(t, chunk);
        return t.change.promise.then(() => {
          if (wr().state === 'erroring') throw wr().storedError;
          return tcTransform(t, chunk);
        });
      },
      () => tsFinish(t, (c) => (c.flush ? c.flush() : resolved(undefined)), () => {
        if (rd().state === 'errored') throw rd().storedError;
        rsCtlClose(rd().ctl);
      }, (e) => rsCtlError(rd().ctl, e)),
      (reason) => tsFinish(t, (c) => (c.cancel ? c.cancel(reason) : resolved(undefined)), () => {
        if (rd().state === 'errored') throw rd().storedError;
        rsCtlError(rd().ctl, reason);
      }, (e) => rsCtlError(rd().ctl, e)),
      writableMark, writableSize);
    t.readable = rsCreate(() => started,
      () => { tsSetBackpressure(t, false); return t.change.promise; },
      (reason) => tsFinish(t, (c) => (c.cancel ? c.cancel(reason) : resolved(undefined)), () => {
        if (wr().state === 'errored') throw wr().storedError;
        wcErrorIfNeeded(wr().ctl, reason);
        tsUnblockWrite(t);
      }, (e) => { wcErrorIfNeeded(wr().ctl, e); tsUnblockWrite(t); }),
      readableMark, readableSize);
    tsSetBackpressure(t, true);
  };

  let tcState;
  class TransformStreamDefaultController {
    #t;
    constructor(key, t) {
      if (key !== internal) illegal();
      this.#t = t;
    }
    get desiredSize() { return rsDesired(this.#t.readable.ctl); }
    enqueue(chunk = undefined) { tcEnqueue(this.#t, chunk); }
    error(reason = undefined) { tsError(this.#t, reason); }
    terminate() {
      const t = this.#t;
      rsCtlClose(t.readable.ctl);
      tsErrorWritableAndUnblockWrite(t, new TypeError('The transform ended the stream'));
    }
    static { tcState = (c) => c.#t; }
  }
  tag(TransformStreamDefaultController, 'TransformStreamDefaultController');

  class TransformStream {
    #t;
    constructor(transformer = undefined, writableStrategy = undefined, readableStrategy = undefined) {
      const self = transformer === undefined || transformer === null ? null : transformer;
      // Web IDL converts the strategies (the arguments) before the steps convert the transformer. The members of
      // a dictionary come in the order of their names.
      const [writableMark, writableSize] = strategyOf(writableStrategy, 1);
      const [readableMark, readableSize] = strategyOf(readableStrategy, 0);
      const d = dictionary(transformer, 'The transformer');
      const cancel = method(d, 'cancel'), flush = method(d, 'flush');
      const readableType = member(d, 'readableType');
      const start = method(d, 'start'), transform = method(d, 'transform');
      if (readableType !== undefined || member(d, 'writableType') !== undefined) throw new RangeError('A transformer has no type for its sides');
      markOf(readableMark);
      markOf(writableMark);
      const t = { readable: null, writable: null, backpressure: undefined, change: undefined, ctl: null };
      this.#t = t;
      const started = deferred();
      tsInit(t, started.promise, writableMark, writableSize, readableMark, readableSize);
      const controller = new TransformStreamDefaultController(internal, t);
      t.ctl = {
        finish: undefined,
        transform: (chunk) => {
          if (transform !== undefined) return promiseCall(transform, self, chunk, controller);
          try {
            tcEnqueue(t, chunk);
            return resolved(undefined);
          } catch (e) {
            return rejected(e);
          }
        },
        flush: () => (flush === undefined ? resolved(undefined) : promiseCall(flush, self, controller)),
        cancel: (reason) => (cancel === undefined ? resolved(undefined) : promiseCall(cancel, self, reason)),
      };
      started.resolve(start === undefined ? undefined : Reflect.apply(start, self, [controller]));
    }
    get readable() { return this.#t.readable.pub; }
    get writable() { return this.#t.writable.pub; }
  }
  tag(TransformStream, 'TransformStream');

  // ---- The queuing strategies ----

  // GetV(chunk, "byteLength") in the view of the script: a script calls this function.
  const byteLength = function size(chunk) { return chunk === null || (typeof chunk !== 'object' && typeof chunk !== 'function') ? chunk.byteLength : member(chunk, 'byteLength'); };
  const count = function size() { return 1; };
  const strategy = (name, sizeFunction) => {
    const C = class {
      #mark;
      constructor(init) {
        const mark = member(init, 'highWaterMark');
        if (mark === undefined) throw new TypeError('The strategy needs its high water mark');
        this.#mark = num(mark);
      }
      get highWaterMark() { return this.#mark; }
      get size() { return sizeFunction; }
    };
    Object.defineProperty(C, 'name', { value: name, configurable: true });
    tag(C, name);
    expose(name, C);
  };
  strategy('ByteLengthQueuingStrategy', byteLength);
  strategy('CountQueuingStrategy', count);

  // ---- TextEncoderStream and TextDecoderStream ----

  class TextEncoderStream {
    #t;
    constructor() {
      const encoder = new win.TextEncoder();
      // A high surrogate at the end of a chunk waits for the start of the next chunk.
      let lead = '';
      // The transformer of the bindings has no prototype: the constructor reads its members in the view of the script.
      this.#t = new TransformStream({
        __proto__: null,
        transform(chunk, controller) {
          let text = lead + str(chunk);
          lead = '';
          const last = text.charCodeAt(text.length - 1);
          if (last >= 0xD800 && last <= 0xDBFF) {
            lead = text.slice(-1);
            text = text.slice(0, -1);
          }
          if (text !== '') controller.enqueue(encoder.encode(text));
        },
        flush(controller) {
          if (lead !== '') controller.enqueue(new U8([0xEF, 0xBF, 0xBD]));
        },
      });
    }
    get encoding() { return 'utf-8'; }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  tag(TextEncoderStream, 'TextEncoderStream');

  class TextDecoderStream {
    #t;
    #decoder;
    constructor(label = 'utf-8', options = undefined) {
      // The label and the members of `TextDecoderOptions` (in the order of their names) of the script.
      label = str(label);
      const fatal = Boolean(member(options, 'fatal')), ignoreBOM = Boolean(member(options, 'ignoreBOM'));
      const decoder = new win.TextDecoder(label, { __proto__: null, fatal, ignoreBOM });
      this.#decoder = decoder;
      this.#t = new TransformStream({
        __proto__: null,
        transform(chunk, controller) {
          const buffer = bufferOf(chunk);
          if (buffer === null) throw new TypeError('A chunk is not a buffer or a view of a buffer');
          const text = decoder.decode(buffer, { __proto__: null, stream: true });
          if (text !== '') controller.enqueue(text);
        },
        flush(controller) {
          const text = decoder.decode();
          if (text !== '') controller.enqueue(text);
        },
      });
    }
    get encoding() { return this.#decoder.encoding; }
    get fatal() { return this.#decoder.fatal; }
    get ignoreBOM() { return this.#decoder.ignoreBOM; }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  tag(TextDecoderStream, 'TextDecoderStream');

  expose('ReadableStream', ReadableStream);
  expose('ReadableStreamDefaultReader', ReadableStreamDefaultReader);
  expose('ReadableStreamDefaultController', ReadableStreamDefaultController);
  expose('WritableStream', WritableStream);
  expose('WritableStreamDefaultWriter', WritableStreamDefaultWriter);
  expose('WritableStreamDefaultController', WritableStreamDefaultController);
  expose('TransformStream', TransformStream);
  expose('TransformStreamDefaultController', TransformStreamDefaultController);
  expose('TextEncoderStream', TextEncoderStream);
  expose('TextDecoderStream', TextDecoderStream);

  // ---- The functions for the other parts of the bindings ----

  S.streams = {
    bufferOf,
    isReadable,
    // True if a body cannot use the stream: it has a reader, or a script read from it.
    unusable: (stream) => { const s = rsState(stream); return Boolean(s.reader) || s.disturbed; },
    disturbed: (stream) => rsState(stream).disturbed,
    tee: (stream) => tee(rsState(stream)),
    // A stream that gives bytes in parts of 64 KiB. `source` is a Uint8Array, or a function that gives a
    // promise of one. The stream does not ask for the bytes before the first read.
    fromBytes: (source) => {
      let bytes = typeof source === 'function' ? null : source;
      let at = 0;
      const part = () => {
        if (at < bytes.length) {
          const end = Math.min(at + 65536, bytes.length);
          rsCtlEnqueue(s.ctl, bytes.slice(at, end));
          at = end;
        }
        if (at >= bytes.length) rsCtlClose(s.ctl);
      };
      const s = rsCreate(() => undefined, () => {
        if (bytes !== null) return resolved(part());
        return resolved(source()).then((b) => { bytes = b; part(); });
      }, () => { bytes = new U8(0); return resolved(undefined); }, 0);
      return s.pub;
    },
    // A stream of the parts of a body that the network sends. `next` gives a promise of the next part (a
    // Uint8Array), or of `null` at the end. The stream asks for a part only when a reader wants one.
    // `cancel` stops the network.
    fromParts: (next, cancel) => {
      const s = rsCreate(() => undefined, () => resolved(next()).then((chunk) => {
        if (chunk === null) rsCtlClose(s.ctl);
        else rsCtlEnqueue(s.ctl, chunk);
      }), () => { cancel(); return resolved(undefined); }, 0);
      return s.pub;
    },
    // The stream of a body that a body function read: it is closed, and a script cannot use it as a body.
    used: () => {
      const s = rsCreate((controller) => controller.close(), () => resolved(undefined), () => resolved(undefined), 0);
      s.disturbed = true;
      return s.pub;
    },
    // All chunks of a stream of Uint8Array chunks: a promise of an array of them.
    readAll: async (stream) => {
      const s = rsState(stream);
      const reader = rdInit(s);
      const chunks = [];
      for (;;) {
        const { value, done } = await rsReadPromise(reader);
        if (done) return chunks;
        if (!isBytes(value)) {
          const e = new TypeError('A chunk of the body is not a Uint8Array');
          handled(rsCancel(s, e));
          throw e;
        }
        chunks.push(value);
      }
    },
    // The promise that settles when the readable side of a transform stream wants a chunk, or `null` if it
    // wants one now. A transformer that makes many chunks from one chunk waits for it between its chunks.
    wanted: (controller) => { const t = tcState(controller); return t.backpressure ? t.change.promise : null; },
  };
})
