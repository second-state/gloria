// The Streams Standard: `ReadableStream`, `WritableStream`, `TransformStream`, their readers, writers, and
// controllers, the two queuing strategies, `TextEncoderStream`, and `TextDecoderStream`.
//
// The functions follow the algorithms of the standard, and their names are short forms of the names there
// (`rsCancel` is ReadableStreamCancel). The state of a stream is a plain object that only this file holds.
//
// A readable byte stream (`type: 'bytes'`) has a `ReadableByteStreamController`, a queue of byte chunks, and a
// list of pull-into descriptors; a `ReadableStreamBYOBReader` reads into a view of the page. The stream takes the
// buffer of each view that it gets (TransferArrayBuffer): the buffer of the script is then detached. The queue
// holds ArrayBuffer objects of the heap, so the heap limit counts its bytes.
//
// Not implemented: the transfer of a stream with `postMessage`.
//
// The value of the file is a function. `S.streams` gets the functions that the other parts of the bindings use.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, isAborted, reasonOf, isSignal, follow, str, num, member, viewParts, isDetached, isSharedBuffer } = S;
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
  // The views of the Web IDL type `ArrayBufferView`: the size of an element and the constructor of each type.
  const viewKinds = { __proto__: null };
  for (const [name, size] of [['Int8Array', 1], ['Uint8Array', 1], ['Uint8ClampedArray', 1], ['Int16Array', 2], ['Uint16Array', 2], ['Float16Array', 2],
    ['Int32Array', 4], ['Uint32Array', 4], ['Float32Array', 4], ['Float64Array', 8], ['BigInt64Array', 8], ['BigUint64Array', 8], ['DataView', 1]]) {
    if (typeof win[name] === 'function') viewKinds[name] = { ctor: win[name], size };
  }
  const resizable = Object.getOwnPropertyDescriptor(win.ArrayBuffer.prototype, 'resizable').get;
  // The conversion of a value of a script to an `ArrayBufferView` (not shared, not resizable). The result has the
  // parts of the view, read with the getters of the start: a script can give a view its own members.
  const viewArg = (v) => {
    if (v === null || typeof v !== 'object' || !isView(v)) throw new TypeError('The value is not a view of an ArrayBuffer');
    const [name, buffer, offset, length, count] = viewParts(v);
    if (isSharedBuffer(buffer)) throw new TypeError('The view is a view of a SharedArrayBuffer');
    if (resizable.call(buffer)) throw new TypeError('The view is a view of a resizable ArrayBuffer');
    return { name, buffer, offset, length, count };
  };
  // TransferArrayBuffer: a new buffer with the bytes, and the old buffer is detached.
  const transferFixed = win.ArrayBuffer.prototype.transferToFixedLength;
  const transfer = (buffer) => transferFixed.call(buffer);
  // CloneArrayBuffer: a new buffer with a copy of a part of a buffer.
  const cloneBuffer = (buffer, offset, length) => new U8(buffer, offset, length).slice().buffer;
  // `unsigned long long` with [EnforceRange] (Web IDL): an integer from 0 to 2^53 - 1.
  const enforceRange = (v) => {
    v = num(v);
    if (!Number.isFinite(v)) throw new TypeError('The number is not finite');
    v = Math.trunc(v);
    if (v < 0 || v > Number.MAX_SAFE_INTEGER) throw new TypeError('The number is out of range');
    return v === 0 ? 0 : v;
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
  // The high water mark and the size function of a strategy of a script, and true if the strategy has a size
  // function. The conversion of Web IDL comes at the entry of the constructor; the check of the mark (`markOf`)
  // comes later in the steps of the standard.
  const strategyOf = (strategy, defaultMark) => {
    strategy = dictionary(strategy, 'The strategy');
    const mark = member(strategy, 'highWaterMark');
    const hwm = mark === undefined ? defaultMark : num(mark);
    const size = member(strategy, 'size');
    if (size !== undefined && typeof size !== 'function') throw new TypeError("'size' is not a function");
    return [hwm, size === undefined ? one : (chunk) => size(chunk), size !== undefined];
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
    // The controller of a byte stream answers the reads of a BYOB reader.
    if (r.byob) return;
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
  // ReadableStreamDefaultControllerError, and ReadableByteStreamControllerError for a byte stream.
  const rsCtlError = (c, e) => {
    const s = c.stream;
    if (s.state !== 'readable') return;
    if (c.byte) rbClearPending(c);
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
    const r = s.reader;
    if (r && r.byob) {
      const reads = r.reads;
      r.reads = [];
      for (const q of reads) q.close(undefined);
    }
    const c = s.ctl;
    if (c.byte) rbClearPending(c);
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
    if (c.byte) return rbPullSteps(c, request);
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
  // A reader of a stream. The reads of a BYOB reader (`byob`) are read-into requests: their `close` gets a view.
  const rdInit = (s, byob = false) => {
    if (s.reader) throw readerLocked();
    if (byob && !s.ctl.byte) throw new TypeError('The stream is not a byte stream: it has no BYOB reader');
    const r = { stream: s, reads: [], closed: null, byob };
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
    const c = s.ctl;
    // The release steps of a byte controller: the first descriptor stays, and its bytes go to the queue.
    if (c.byte && c.pending.length > 0) {
      const first = c.pending[0];
      first.readerType = 'none';
      c.pending = [first];
    }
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

  // ---- ReadableStream: the byte controller ----

  // A pull-into descriptor has `buffer`, `bufferLength`, `offset`, `length`, `filled`, `min` (the minimum fill in
  // bytes), `elementSize`, `ctor` (the constructor of the view), and `readerType` ('default', 'byob', or 'none').
  // An entry of the queue has `buffer`, `offset`, and `length`.
  const rbInvalidateRequest = (c) => {
    const q = c.request;
    if (q === null) return;
    q.controller = undefined;
    q.view = null;
    c.request = null;
  };
  const rbClearPending = (c) => {
    rbInvalidateRequest(c);
    c.pending = [];
  };
  const rbShift = (c) => c.pending.shift();
  const rbEnqueueChunk = (c, buffer, offset, length) => {
    c.queue.push({ buffer, offset, length });
    c.total += length;
  };
  const rbEnqueueCloned = (c, buffer, offset, length) => {
    let clone;
    try {
      clone = cloneBuffer(buffer, offset, length);
    } catch (e) {
      rsCtlError(c, e);
      throw e;
    }
    rbEnqueueChunk(c, clone, 0, length);
  };
  const rbEnqueueDetachedPullInto = (c, d) => {
    if (d.filled > 0) rbEnqueueCloned(c, d.buffer, d.offset, d.filled);
    rbShift(c);
  };
  // ReadableByteStreamControllerFillPullIntoDescriptorFromQueue. True if the descriptor has its minimum fill.
  const rbFillFromQueue = (c, d) => {
    const maxCopy = Math.min(c.total, d.length - d.filled);
    const maxFilled = d.filled + maxCopy;
    let remaining = maxCopy, ready = false;
    const aligned = maxFilled - (maxFilled % d.elementSize);
    if (aligned >= d.min) {
      remaining = aligned - d.filled;
      ready = true;
    }
    while (remaining > 0) {
      const head = c.queue[0];
      const count = Math.min(remaining, head.length);
      new U8(d.buffer, d.offset + d.filled, count).set(new U8(head.buffer, head.offset, count));
      if (head.length === count) c.queue.shift();
      else {
        head.offset += count;
        head.length -= count;
      }
      c.total -= count;
      d.filled += count;
      remaining -= count;
    }
    return ready;
  };
  const rbConvert = (d) => new d.ctor(transfer(d.buffer), d.offset, d.filled / d.elementSize);
  // ReadableByteStreamControllerCommitPullIntoDescriptor: the view goes to the first read of the reader.
  const rbCommit = (s, d) => {
    const done = s.state === 'closed';
    const view = rbConvert(d);
    const q = s.reader.reads.shift();
    if (!done) q.chunk(view);
    else if (d.readerType === 'default') q.close();
    else q.close(view);
  };
  const rbProcessPullIntos = (c) => {
    const filled = [];
    while (c.pending.length > 0 && c.total > 0) {
      const d = c.pending[0];
      if (rbFillFromQueue(c, d)) {
        rbShift(c);
        filled.push(d);
      }
    }
    return filled;
  };
  const rbHandleDrain = (c) => {
    if (c.total === 0 && c.closeRequested) {
      rsCtlClear(c);
      rsClose(c.stream);
    } else rsCallPull(c);
  };
  const rbFillReadRequest = (c, request) => {
    const e = c.queue.shift();
    c.total -= e.length;
    rbHandleDrain(c);
    request.chunk(new U8(e.buffer, e.offset, e.length));
  };
  const rbClose = (c) => {
    const s = c.stream;
    if (c.closeRequested || s.state !== 'readable') return;
    if (c.total > 0) {
      c.closeRequested = true;
      return;
    }
    if (c.pending.length > 0 && c.pending[0].filled % c.pending[0].elementSize !== 0) {
      const e = new TypeError('The stream closes with a part of an element in the view of a read');
      rsCtlError(c, e);
      throw e;
    }
    rsCtlClear(c);
    rsClose(s);
  };
  // ReadableByteStreamControllerEnqueue. `v` has the parts of the view (`viewArg`).
  const rbEnqueue = (c, v) => {
    const s = c.stream;
    if (c.closeRequested || s.state !== 'readable') return;
    if (isDetached(v.buffer)) throw new TypeError('The buffer of the chunk is detached');
    const buffer = transfer(v.buffer);
    if (c.pending.length > 0) {
      const first = c.pending[0];
      if (isDetached(first.buffer)) throw new TypeError('The buffer of the request is detached');
      rbInvalidateRequest(c);
      first.buffer = transfer(first.buffer);
      if (first.readerType === 'none') rbEnqueueDetachedPullInto(c, first);
    }
    const r = s.reader;
    if (r && !r.byob) {
      while (r.reads.length > 0 && c.total > 0) rbFillReadRequest(c, r.reads.shift());
      if (r.reads.length === 0) rbEnqueueChunk(c, buffer, v.offset, v.length);
      else {
        if (c.pending.length > 0) rbShift(c);
        r.reads.shift().chunk(new U8(buffer, v.offset, v.length));
      }
    } else {
      rbEnqueueChunk(c, buffer, v.offset, v.length);
      if (r) for (const d of rbProcessPullIntos(c)) rbCommit(s, d);
    }
    rsCallPull(c);
  };
  // The [[PullSteps]] of a byte controller: a read of a default reader.
  const rbPullSteps = (c, request) => {
    if (c.total > 0) return rbFillReadRequest(c, request);
    const size = c.autoAllocate;
    if (size !== undefined) {
      let buffer;
      try {
        buffer = new win.ArrayBuffer(size);
      } catch (e) {
        return request.error(e);
      }
      c.pending.push({ buffer, bufferLength: size, offset: 0, length: size, filled: 0, min: 1, elementSize: 1, ctor: U8, readerType: 'default' });
    }
    c.stream.reader.reads.push(request);
    rsCallPull(c);
  };
  // ReadableByteStreamControllerPullInto: a read of a BYOB reader into the view `v` with at least `min` elements.
  const rbPullInto = (c, v, min, request) => {
    const s = c.stream;
    const { ctor, size } = viewKinds[v.name];
    let buffer;
    try {
      buffer = transfer(v.buffer);
    } catch (e) {
      return request.error(e);
    }
    const d = { buffer, bufferLength: bufferLength.call(buffer), offset: v.offset, length: v.length, filled: 0, min: min * size, elementSize: size, ctor, readerType: 'byob' };
    if (c.pending.length > 0) {
      c.pending.push(d);
      s.reader.reads.push(request);
      return;
    }
    if (s.state === 'closed') return request.close(new ctor(buffer, d.offset, 0));
    if (c.total > 0) {
      if (rbFillFromQueue(c, d)) {
        const view = rbConvert(d);
        rbHandleDrain(c);
        return request.chunk(view);
      }
      if (c.closeRequested) {
        const e = new TypeError('The stream closes with a part of an element for the view of a read');
        rsCtlError(c, e);
        return request.error(e);
      }
    }
    c.pending.push(d);
    s.reader.reads.push(request);
    rsCallPull(c);
  };
  const rbRespondInReadableState = (c, written, d) => {
    const s = c.stream;
    d.filled += written;
    if (d.readerType === 'none') {
      rbEnqueueDetachedPullInto(c, d);
      for (const f of rbProcessPullIntos(c)) rbCommit(s, f);
      return;
    }
    if (d.filled < d.min) return;
    rbShift(c);
    const remainder = d.filled % d.elementSize;
    if (remainder > 0) rbEnqueueCloned(c, d.buffer, d.offset + d.filled - remainder, remainder);
    d.filled -= remainder;
    const filled = rbProcessPullIntos(c);
    rbCommit(s, d);
    for (const f of filled) rbCommit(s, f);
  };
  const rbRespondInternal = (c, written) => {
    const first = c.pending[0];
    const s = c.stream;
    rbInvalidateRequest(c);
    if (s.state === 'closed') {
      if (first.readerType === 'none') rbShift(c);
      if (s.reader && s.reader.byob) {
        const filled = [];
        while (filled.length < s.reader.reads.length) filled.push(rbShift(c));
        for (const f of filled) rbCommit(s, f);
      }
    } else rbRespondInReadableState(c, written, first);
    rsCallPull(c);
  };
  const rbRespond = (c, written) => {
    const first = c.pending[0];
    if (c.stream.state === 'closed') {
      if (written !== 0) throw new TypeError('A closed stream takes no bytes');
    } else {
      if (written === 0) throw new TypeError('The response has no bytes');
      if (first.filled + written > first.length) throw new RangeError('The response has more bytes than the view');
    }
    first.buffer = transfer(first.buffer);
    rbRespondInternal(c, written);
  };
  const rbRespondWithNewView = (c, v) => {
    const first = c.pending[0];
    if (c.stream.state === 'closed') {
      if (v.length !== 0) throw new TypeError('A closed stream takes no bytes');
    } else if (v.length === 0) throw new TypeError('The view has no bytes');
    if (first.offset + first.filled !== v.offset) throw new RangeError('The view does not start at the first free byte of the request');
    if (first.bufferLength !== bufferLength.call(v.buffer)) throw new RangeError('The buffer of the view does not have the length of the buffer of the request');
    if (first.filled + v.length > first.length) throw new RangeError('The view has more bytes than the request');
    const written = v.length;
    first.buffer = transfer(v.buffer);
    rbRespondInternal(c, written);
  };
  // ReadableByteStreamControllerGetBYOBRequest: the internal record of the request, or null.
  const rbGetRequest = (c) => {
    if (c.request === null && c.pending.length > 0) {
      const first = c.pending[0];
      const q = { controller: c, view: new U8(first.buffer, first.offset + first.filled, first.length - first.filled), pub: null };
      q.pub = new ReadableStreamBYOBRequest(internal, q);
      c.request = q;
    }
    return c.request;
  };
  // Connects a new byte stream to its algorithms. `start` gets the controller object; `pull` and `cancel` give promises.
  const rbSetup = (s, start, pull, cancel, hwm, autoAllocate) => {
    const c = { stream: s, byte: true, queue: [], total: 0, started: false, closeRequested: false, pullAgain: false, pulling: false, hwm, size: undefined,
      pull, cancel, autoAllocate, pending: [], request: null };
    s.ctl = c;
    c.pub = new ReadableByteStreamController(internal, c);
    const result = start(c.pub);
    resolved(result).then(() => { c.started = true; rsCallPull(c); }, (e) => rsCtlError(c, e));
  };
  // A byte stream of the bindings.
  const rbCreate = (start, pull, cancel, hwm = 0, autoAllocate = undefined) => {
    const s = rsNew();
    new ReadableStream(internal, s);
    rbSetup(s, start, pull, cancel, hwm, autoAllocate);
    return s;
  };
  const closedOrErrored = () => new TypeError('The stream is closed, or it has an error');

  class ReadableByteStreamController {
    #c;
    constructor(key, c) {
      if (key !== internal) illegal();
      this.#c = c;
    }
    get byobRequest() {
      const q = rbGetRequest(this.#c);
      return q === null ? null : q.pub;
    }
    get desiredSize() { return rsDesired(this.#c); }
    close() {
      const c = this.#c;
      if (c.closeRequested) throw new TypeError('The stream closes already');
      if (c.stream.state !== 'readable') throw closedOrErrored();
      rbClose(c);
    }
    enqueue(chunk) {
      const c = this.#c;
      const v = viewArg(chunk);
      if (v.length === 0) throw new TypeError('The chunk has no bytes');
      if (bufferLength.call(v.buffer) === 0) throw new TypeError('The buffer of the chunk has no bytes');
      if (c.closeRequested) throw new TypeError('The stream closes already');
      if (c.stream.state !== 'readable') throw closedOrErrored();
      rbEnqueue(c, v);
    }
    error(e = undefined) { rsCtlError(this.#c, e); }
  }
  tag(ReadableByteStreamController, 'ReadableByteStreamController');

  class ReadableStreamBYOBRequest {
    #q;
    constructor(key, q) {
      if (key !== internal) illegal();
      this.#q = q;
    }
    get view() { return this.#q.view; }
    respond(bytesWritten) {
      const q = this.#q;
      const written = enforceRange(bytesWritten);
      if (q.controller === undefined) throw new TypeError('The request has no stream');
      if (isDetached(viewParts(q.view)[1])) throw new TypeError('The buffer of the request is detached');
      rbRespond(q.controller, written);
    }
    respondWithNewView(view) {
      const q = this.#q;
      const v = viewArg(view);
      if (q.controller === undefined) throw new TypeError('The request has no stream');
      if (isDetached(v.buffer)) throw new TypeError('The buffer of the view is detached');
      rbRespondWithNewView(q.controller, v);
    }
  }
  tag(ReadableStreamBYOBRequest, 'ReadableStreamBYOBRequest');

  // ReadableStreamBYOBReaderRead.
  const rbReaderRead = (r, v, min, request) => {
    const s = r.stream;
    s.disturbed = true;
    if (s.state === 'errored') request.error(s.storedError); else rbPullInto(s.ctl, v, min, request);
  };
  // The checks of `read` of a BYOB reader: the parts of the view and the minimum, or an error.
  const byobReadArgs = (view, options) => {
    const v = viewArg(view);
    const min = member(dictionary(options, 'The options'), 'min');
    const count = min === undefined ? 1 : enforceRange(min);
    if (v.length === 0) throw new TypeError('The view has no bytes');
    if (bufferLength.call(v.buffer) === 0) throw new TypeError('The buffer of the view has no bytes');
    if (isDetached(v.buffer)) throw new TypeError('The buffer of the view is detached');
    if (count === 0) throw new TypeError("'min' is 0");
    if (count > (v.name === 'DataView' ? v.length : v.count)) throw new RangeError("'min' is more than the length of the view");
    return [v, count];
  };

  class ReadableStreamBYOBReader {
    #r;
    constructor(stream) {
      this.#r = rdInit(rsState(stream), true);
    }
    get closed() { return this.#r.closed.promise; }
    cancel(reason = undefined) {
      const r = this.#r;
      if (!r.stream) return rejected(readerReleased());
      return rsCancel(r.stream, reason);
    }
    read(view, options = undefined) {
      let r, v, min;
      try {
        r = this.#r;
        [v, min] = byobReadArgs(view, options);
      } catch (e) {
        return rejected(e);
      }
      if (!r.stream) return rejected(readerReleased());
      const d = deferred();
      rbReaderRead(r, v, min, { chunk: (value) => d.resolve({ value, done: false }), close: (value) => d.resolve({ value, done: true }), error: d.reject });
      return d.promise;
    }
    releaseLock() { rdRelease(this.#r); }
  }
  tag(ReadableStreamBYOBReader, 'ReadableStreamBYOBReader');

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

  // ReadableByteStreamTee: two byte streams that give the bytes of one byte stream. A branch with a BYOB request
  // reads with a BYOB reader into the view of the request; the other branch gets a copy.
  const byteTee = (s) => {
    let reader = rdInit(s);
    let reading = false, again1 = false, again2 = false, canceled1 = false, canceled2 = false, reason1, reason2, b1, b2;
    const cancelled = deferred();
    const forwardError = (r) => {
      r.closed.promise.then(undefined, (e) => {
        if (r !== reader) return;
        rsCtlError(b1.ctl, e);
        rsCtlError(b2.ctl, e);
        if (!canceled1 || !canceled2) cancelled.resolve(undefined);
      });
    };
    // CloneAsUint8Array. An error (no memory) errors the two branches and cancels the stream.
    const copy = (chunk) => {
      try {
        const [, buffer, offset, length] = viewParts(chunk);
        return new U8(cloneBuffer(buffer, offset, length));
      } catch (e) {
        rsCtlError(b1.ctl, e);
        rsCtlError(b2.ctl, e);
        cancelled.resolve(rsCancel(s, e));
        return null;
      }
    };
    const pullAgain = () => {
      reading = false;
      if (again1) pull1(); else if (again2) pull2();
    };
    const parts = (view) => viewArg(view);
    const withDefault = () => {
      if (reader.byob) {
        rdRelease(reader);
        reader = rdInit(s);
        forwardError(reader);
      }
      rsRead(reader, {
        chunk: (chunk) => later(() => {
          again1 = again2 = false;
          let chunk2 = chunk;
          if (!canceled1 && !canceled2) {
            chunk2 = copy(chunk);
            if (chunk2 === null) return;
          }
          if (!canceled1) rbEnqueue(b1.ctl, parts(chunk));
          if (!canceled2) rbEnqueue(b2.ctl, parts(chunk2));
          pullAgain();
        }),
        close: () => {
          reading = false;
          if (!canceled1) rbClose(b1.ctl);
          if (!canceled2) rbClose(b2.ctl);
          if (b1.ctl.pending.length > 0) rbRespond(b1.ctl, 0);
          if (b2.ctl.pending.length > 0) rbRespond(b2.ctl, 0);
          if (!canceled1 || !canceled2) cancelled.resolve(undefined);
        },
        error: () => { reading = false; },
      });
    };
    const withByob = (view, second) => {
      if (!reader.byob) {
        rdRelease(reader);
        reader = rdInit(s, true);
        forwardError(reader);
      }
      const own = second ? b2 : b1, other = second ? b1 : b2;
      const canceled = () => (second ? [canceled2, canceled1] : [canceled1, canceled2]);
      rbReaderRead(reader, parts(view), 1, {
        chunk: (chunk) => later(() => {
          again1 = again2 = false;
          const [ownCanceled, otherCanceled] = canceled();
          if (!otherCanceled) {
            const clone = copy(chunk);
            if (clone === null) return;
            if (!ownCanceled) rbRespondWithNewView(own.ctl, parts(chunk));
            rbEnqueue(other.ctl, parts(clone));
          } else if (!ownCanceled) rbRespondWithNewView(own.ctl, parts(chunk));
          pullAgain();
        }),
        close: (chunk) => {
          reading = false;
          const [ownCanceled, otherCanceled] = canceled();
          if (!ownCanceled) rbClose(own.ctl);
          if (!otherCanceled) rbClose(other.ctl);
          if (chunk !== undefined) {
            if (!ownCanceled) rbRespondWithNewView(own.ctl, parts(chunk));
            if (!otherCanceled && other.ctl.pending.length > 0) rbRespond(other.ctl, 0);
          }
          if (!ownCanceled || !otherCanceled) cancelled.resolve(undefined);
        },
        error: () => { reading = false; },
      });
    };
    const pull = (c, second) => {
      reading = true;
      const q = rbGetRequest(c);
      if (q === null) withDefault(); else withByob(q.view, second);
      return resolved(undefined);
    };
    const pull1 = () => {
      if (reading) { again1 = true; return resolved(undefined); }
      return pull(b1.ctl, false);
    };
    const pull2 = () => {
      if (reading) { again2 = true; return resolved(undefined); }
      return pull(b2.ctl, true);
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
    b1 = rbCreate(() => undefined, pull1, cancel1);
    b2 = rbCreate(() => undefined, pull2, cancel2);
    forwardError(reader);
    return [b1.pub, b2.pub];
  };
  // ReadableStreamTee.
  const teeOf = (s) => (s.ctl.byte ? byteTee(s) : tee(s));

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
      const [mark, size, hasSize] = strategyOf(strategy, undefined);
      const d = dictionary(source, 'The source');
      let chunkSize = member(d, 'autoAllocateChunkSize');
      if (chunkSize !== undefined) chunkSize = enforceRange(chunkSize);
      const cancel = method(d, 'cancel'), pull = method(d, 'pull'), start = method(d, 'start');
      const type = member(d, 'type');
      const name = type === undefined ? undefined : str(type);
      if (name !== undefined && name !== 'bytes') throw new TypeError(`'${name}' is not a type of a ReadableStream`);
      const bytes = name === 'bytes';
      const s = rsNew();
      if (bytes) {
        if (hasSize) throw new RangeError('A byte stream has no size function');
        const hwm = markOf(mark === undefined ? 0 : mark);
        if (chunkSize === 0) throw new TypeError("'autoAllocateChunkSize' is 0");
        this.#s = s;
        s.pub = this;
        rbSetup(s,
          (controller) => (start === undefined ? undefined : Reflect.apply(start, self, [controller])),
          () => (pull === undefined ? resolved(undefined) : promiseCall(pull, self, s.ctl.pub)),
          (reason) => (cancel === undefined ? resolved(undefined) : promiseCall(cancel, self, reason)),
          hwm, chunkSize);
        return;
      }
      const hwm = markOf(mark === undefined ? 1 : mark);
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
      if (name === 'byob') return new ReadableStreamBYOBReader(this);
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
    tee() { return teeOf(this.#s); }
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
  expose('ReadableStreamBYOBReader', ReadableStreamBYOBReader);
  expose('ReadableByteStreamController', ReadableByteStreamController);
  expose('ReadableStreamBYOBRequest', ReadableStreamBYOBRequest);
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
    tee: (stream) => teeOf(rsState(stream)),
    // A byte stream that gives bytes in parts of 64 KiB. `source` is a Uint8Array, or a function that gives a
    // promise of one. The stream does not ask for the bytes before the first read.
    fromBytes: (source) => {
      let bytes = typeof source === 'function' ? null : source;
      let at = 0;
      const part = () => {
        if (at < bytes.length) {
          const end = Math.min(at + 65536, bytes.length);
          rbEnqueue(s.ctl, { buffer: bytes.slice(at, end).buffer, offset: 0, length: end - at });
          at = end;
        }
        if (at >= bytes.length) rbClose(s.ctl);
      };
      const s = rbCreate(() => undefined, () => {
        if (bytes !== null) return resolved(part());
        return resolved(source()).then((b) => { bytes = b; part(); });
      }, () => { bytes = new U8(0); return resolved(undefined); });
      return s.pub;
    },
    // A byte stream of the parts of a body that the network sends. `next` gives a promise of the next part (a
    // Uint8Array of the bindings), or of `null` at the end. The stream asks for a part only when a reader
    // wants one. `cancel` stops the network.
    fromParts: (next, cancel) => {
      const pull = () => resolved(next()).then((chunk) => {
        if (chunk === null) {
          rbClose(s.ctl);
          // The reads of a BYOB reader that wait get the end of the stream.
          if (s.ctl.pending.length > 0) rbRespond(s.ctl, 0);
          return undefined;
        }
        // A part without bytes gives a read nothing: ask for the next part.
        if (chunk.length === 0) return pull();
        return rbEnqueue(s.ctl, { buffer: chunk.buffer, offset: chunk.byteOffset, length: chunk.length });
      });
      const s = rbCreate(() => undefined, pull, () => { cancel(); return resolved(undefined); });
      return s.pub;
    },
    // The stream of a body that a body function read: it is closed, and a script cannot use it as a body.
    used: () => {
      const s = rbCreate(() => undefined, () => resolved(undefined), () => resolved(undefined));
      rbClose(s.ctl);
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
