// `WebSocket` (WebSockets Standard), `CloseEvent`, and `EventSource` (HTML Standard, "Server-sent events"), for a
// document and for a worker.
//
// The value of the file is a function. `$` has the internal functions of Rust (`sockets.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, setTimer, clearTimer, dispatch, handlerAccessor, str, usv, num, member, eventType, eventInit, messageEvent } = S;
  const { fetching, resolveUrl, baseHref, utf8, findHeader, exact, copyBytes, isBlob, blobBytes, constants, HREF, ORIGIN } = S.net;
  const Event = win.Event, EventTarget = win.EventTarget, U8 = win.Uint8Array;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // ---- CloseEvent ----

  class CloseEvent extends Event {
    #f;
    constructor(type, init) {
      super(eventType(arguments.length, type), eventInit(init));
      const code = member(init, 'code'), reason = member(init, 'reason'), wasClean = member(init, 'wasClean');
      this.#f = { wasClean: Boolean(wasClean), code: code === undefined ? 0 : num(code) & 0xFFFF, reason: reason === undefined ? '' : usv(reason) };
    }
    get wasClean() { return this.#f.wasClean; }
    get code() { return this.#f.code; }
    get reason() { return this.#f.reason; }
  }
  tag(CloseEvent, 'CloseEvent');
  expose('CloseEvent', CloseEvent);

  // ---- WebSocket ----

  // A socket is a record of Rust (`sockets.rs`): the object knows only the number of the record. Rust takes the
  // origin and the global scope of the socket from the caller, does the protocol, and gives the events
  // (`hooks.socketEvent`). `sockets` holds each socket that is not closed, so the GC does not free a socket that
  // can get an event.
  const sockets = new Map();
  let stateOf;
  const binaryTypes = ['blob', 'arraybuffer'];
  class WebSocket extends EventTarget {
    // `state` is the ready state. `extra` is the number of bytes of the messages that the script sent after the
    // end of the connection, and `left` is the number of bytes that did not go to the host before it.
    #s;
    constructor(url, protocols = undefined) {
      if (arguments.length < 1) throw new TypeError('A WebSocket needs a URL');
      url = usv(url);
      // The union of a string and a sequence of strings.
      let names = [];
      if (protocols !== undefined) {
        const object = protocols !== null && (typeof protocols === 'object' || typeof protocols === 'function');
        names = object ? $.sequence(protocols, 'string') : null;
        if (names === null) names = [str(protocols)];
      }
      const made = $.socketOpen(url, baseHref(), names);
      if (typeof made === 'string') fail('SyntaxError', made);
      super();
      this.#s = { id: made[0], url: made[1], origin: made[2], state: 0, protocol: '', binaryType: 'blob', extra: 0, left: 0 };
      // The number 0: the document is not active, and the socket gets no event.
      if (made[0] !== 0) sockets.set(made[0], this);
    }
    static { stateOf = (socket) => socket.#s; }
    get url() { return this.#s.url; }
    get readyState() { return this.#s.state; }
    get bufferedAmount() {
      const s = this.#s;
      return s.extra + (s.state === 3 ? s.left : $.socketBuffered(s.id));
    }
    get extensions() { this.#s; return ''; }
    get protocol() { return this.#s.protocol; }
    get binaryType() { return this.#s.binaryType; }
    set binaryType(v) {
      const s = this.#s;
      v = str(v);
      if (binaryTypes.includes(v)) s.binaryType = v;
    }
    send(data) {
      const s = this.#s;
      if (arguments.length < 1) throw new TypeError('The method send needs its data');
      const value = isBlob(data) ? exact(blobBytes(data)) : S.isArrayBuffer(data) || ArrayBuffer.isView(data) ? exact(copyBytes(data)) : usv(data);
      if (s.state === 0) fail('InvalidStateError', 'The WebSocket is not open');
      // A message after the end of the connection, or without memory for it, only counts.
      if (s.state !== 1 || !$.socketSend(s.id, value)) s.extra += typeof value === 'string' ? utf8(value).length : value.byteLength;
    }
    close(code = undefined, reason = undefined) {
      const s = this.#s;
      if (code !== undefined) {
        // `[Clamp] unsigned short`.
        const n = num(code);
        code = n > 0 ? Math.min(n, 65535) : 0;
        const low = Math.floor(code), part = code - low;
        code = part > 0.5 || (part === 0.5 && low % 2 === 1) ? low + 1 : low;
      }
      if (reason !== undefined) reason = usv(reason);
      if (code !== undefined && code !== 1000 && !(code >= 3000 && code <= 4999)) fail('InvalidAccessError', `The code ${code} is not 1000 and not in the range 3000 to 4999`);
      if (reason !== undefined && utf8(reason).length > 123) fail('SyntaxError', 'The reason is longer than 123 bytes');
      if (s.state >= 2) return;
      const connecting = s.state === 0;
      s.state = 2;
      // A Close frame has a reason only with a code.
      if (code === undefined && reason !== undefined && reason !== '') code = 1000;
      $.socketClose(s.id, connecting, code === undefined ? null : code, reason === undefined ? '' : reason);
    }
  }
  constants(WebSocket, [['CONNECTING', 0], ['OPEN', 1], ['CLOSING', 2], ['CLOSED', 3]]);
  for (const kind of ['open', 'message', 'error', 'close']) handlerAccessor(WebSocket.prototype, kind);
  tag(WebSocket, 'WebSocket');
  expose('WebSocket', WebSocket);
  // Rust gives an event to the socket `id` of this global scope (`Page::give_socket_events`), in a task of its own.
  hooks.socketEvent = (id, kind, a, b, c, d, e) => {
    const socket = sockets.get(id);
    if (socket === undefined) return;
    const s = stateOf(socket);
    if (kind === 'open') {
      if (s.state !== 0) return;
      s.state = 1;
      s.protocol = a;
      dispatch.call(socket, new Event('open'));
    } else if (kind === 'message') {
      if (s.state !== 1) return;
      let data = a;
      if (typeof a !== 'string' && s.binaryType === 'blob') {
        try {
          data = S.makeBlob([new U8(a)], '');
        } catch {
          // The page has no memory for a Blob object: the connection fails.
          s.state = 2;
          $.socketClose(id, true, null, '');
          return;
        }
      }
      dispatch.call(socket, messageEvent('message', { __proto__: null, data, origin: s.origin }));
    } else if (kind === 'closing') {
      s.state = 2;
    } else {
      sockets.delete(id);
      s.state = 3;
      s.left = a;
      if (b) dispatch.call(socket, new Event('error'));
      dispatch.call(socket, new CloseEvent('close', { __proto__: null, wasClean: c, code: d, reason: e }));
    }
  };

  // ---- EventSource ----

  // The reconnection time in milliseconds before the stream gives another one, the shortest time (a stream can ask
  // for 0), and the limit of the longer times after connections that failed one after the other.
  const RETRY = 3000, RETRY_LEAST = 100, RETRY_MOST = 60000;
  // The state of an EventSource is in an object (`s`): `target` is the EventSource, `state` is the ready state, and
  // `over` is true when the source gets no more bytes. Each event is a task of its own. The map of the timers or
  // the map of the exchanges holds the state, so the GC does not free a source that can get an event.
  const later = (s, f) => setTimer(false, () => { if (s.state !== 2) f(); }, 0, []);
  // "Fail the connection": the source does not connect again.
  const failed = (s, message) => {
    if (s.over) return;
    s.over = true;
    s.stop();
    $.log('error', `The EventSource of '${s.url}' failed: ${message}`);
    later(s, () => { s.state = 2; dispatch.call(s.target, new Event('error')); });
  };
  // "Reestablish the connection".
  const again = (s) => {
    if (s.over) return;
    later(s, () => {
      s.state = 0;
      dispatch.call(s.target, new Event('error'));
      if (s.state === 2) return;
      let delay = Math.max(s.retry, RETRY_LEAST);
      if (s.failures > 1) delay = Math.max(delay, Math.min(delay * 2 ** Math.min(s.failures - 1, 16), RETRY_MOST));
      s.timer = setTimer(false, () => { s.timer = 0; if (s.state === 0) connect(s); }, delay, []);
    });
  };
  const connect = (s) => {
    s.failures++;
    const headers = [['Accept', 'text/event-stream']];
    if (s.lastId !== '') headers.push(['Last-Event-ID', s.lastId]);
    const req = { method: 'GET', url: s.url, headers, bytes: null, mode: 'cors', credentials: s.include ? 'include' : 'same-origin', redirect: 'follow', referrer: 'client', cache: 'no-store', stream: true };
    let parser = null, origin = '', pull = null;
    const read = (bytes) => {
      if (s.over || parser === null) return;
      const got = $.eventStreamPush(parser, exact(bytes));
      if (got === null) return failed(s, 'the page has no memory for the event');
      if (got[0] !== null) s.lastId = got[0];
      if (got[1] !== null) s.retry = got[1];
      for (const [type, data, lastEventId] of got[2]) {
        later(s, () => dispatch.call(s.target, messageEvent(type, { __proto__: null, data, origin, lastEventId })));
      }
    };
    const pump = () => {
      for (let chunk = s.over ? null : pull(); chunk !== null; chunk = s.over ? null : pull()) read(chunk);
    };
    // The bytes of an event that is not complete go back to the page now, not at the next collection.
    const end = () => { if (parser !== null) $.eventStreamPush(parser, null); parser = null; };
    s.stop = end;
    const stop = fetching(req, null, {
      response: (info, raw, pullPart) => {
        const type = $.mime(findHeader(info.headers, 'content-type') || '');
        if (info.status !== 200) return failed(s, `the status of the response is ${info.status}, not 200`);
        if (!type || type[0] !== 'text/event-stream') return failed(s, 'the type of the response is not text/event-stream');
        s.failures = 0;
        parser = $.eventStream(s.lastId);
        pull = pullPart;
        const last = resolveUrl(info.url);
        origin = last === null ? 'null' : last[ORIGIN];
        later(s, () => { s.state = 1; dispatch.call(s.target, new Event('open')); });
        pump();
      },
      data: (chunk) => { read(chunk); pump(); },
      done: (bytes) => { if (bytes !== null) read(bytes); end(); again(s); },
      // A server that does not answer can answer later. A response that the rules of CORS refuse stays refused.
      fail: (kind, message) => { end(); if (kind === 'connection') again(s); else failed(s, message); },
    });
    s.stop = () => { stop(); end(); };
    if (s.over) s.stop();
  };
  class EventSource extends EventTarget {
    #s;
    constructor(url, init = undefined) {
      if (arguments.length < 1) throw new TypeError('An EventSource needs a URL');
      url = usv(url);
      const include = Boolean(member(init, 'withCredentials'));
      const u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      super();
      this.#s = { target: this, url: u[HREF], include, state: 0, over: false, lastId: '', retry: RETRY, failures: 0, timer: 0, stop: () => {} };
      connect(this.#s);
    }
    get url() { return this.#s.url; }
    get withCredentials() { return this.#s.include; }
    get readyState() { return this.#s.state; }
    close() {
      const s = this.#s;
      s.state = 2;
      s.over = true;
      if (s.timer !== 0) clearTimer(s.timer);
      s.timer = 0;
      s.stop();
    }
  }
  constants(EventSource, [['CONNECTING', 0], ['OPEN', 1], ['CLOSED', 2]]);
  for (const kind of ['open', 'message', 'error']) handlerAccessor(EventSource.prototype, kind);
  tag(EventSource, 'EventSource');
  expose('EventSource', EventSource);
})
