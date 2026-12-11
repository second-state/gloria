// The `Worker` interface (HTML Standard, section 10.2.6): a document, and a worker, make dedicated workers with it.
//
// A worker is an engine of its own. The owner loads the text of the script with the fetch algorithm of `net.js`
// and gives it to the page. A message goes to the other heap as text and bytes: the records of the structured
// clone as JSON text, and the bytes of the ArrayBuffer objects (`pack` and `unpack`). The page calls
// `hooks.workerEvent` for each message and each error of a worker of this owner.
//
// The value of the file is a function. `$` has the internal functions of Rust (`worker.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares. The file adds `pack` and `unpack` to `S`.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, dispatch, handlerAccessor, setTimer, transferOf, MessageEvent } = S;
  const { fetching, resolveUrl, documentParts, utf8Text, findHeader, HREF, PROTOCOL, ORIGIN } = S.net;
  const Event = win.Event, ErrorEvent = win.ErrorEvent, WeakRef = win.WeakRef, JSON = win.JSON;

  // ---- Messages ----

  // The text and the buffers of a message. A message port stays in its heap: it cannot go to a worker.
  const pack = (message, options) => {
    const transfer = transferOf(options);
    if (transfer.some((x) => S.ports.is(x))) fail('DataCloneError', 'A MessagePort cannot go to a worker or to the owner of a worker');
    const data = S.serialize(message, false, transfer);
    const buffers = [];
    for (const r of data.records) {
      if (r[0] === 'ArrayBuffer') {
        buffers.push(r[1]);
        r[1] = buffers.length - 1;
      }
    }
    return [JSON.stringify([data.root, data.records]), buffers];
  };
  const unpack = (text, buffers) => {
    const [root, records] = JSON.parse(text);
    for (const r of records) {
      if (r[0] === 'ArrayBuffer') r[1] = buffers[r[1]];
    }
    return S.deserialize({ root, records });
  };
  S.pack = pack;
  S.unpack = unpack;
  const full = () => fail('QuotaExceededError', 'Too many messages wait for the receiver');

  // ---- Worker ----

  // The workers of this owner, by their ids. The owner holds a `Worker` object for the page while the worker
  // can send a message (`hold`). After that it has only a weak reference: when no script has the object, the GC
  // frees it, and the page ends the worker (`hooks.workerSweep`).
  const live = new Map();
  const sameOrigin = (u) => {
    const doc = documentParts();
    if (!doc) return false;
    return doc[ORIGIN] !== 'null' ? u[ORIGIN] === doc[ORIGIN] : doc[PROTOCOL] === 'file:' && u[PROTOCOL] === 'file:';
  };

  class Worker extends win.EventTarget {
    #id = 0;
    // Stops the request for the script.
    #stop = null;
    constructor(url, options) {
      if (arguments.length === 0) throw new TypeError('The constructor needs the URL of a script');
      const o = options === undefined || options === null ? {} : options;
      const type = o.type === undefined ? 'classic' : String(o.type);
      if (type !== 'classic' && type !== 'module') throw new TypeError(`'${type}' is not a type of a worker`);
      const credentials = o.credentials === undefined ? 'same-origin' : String(o.credentials);
      if (!['omit', 'same-origin', 'include'].includes(credentials)) throw new TypeError(`'${credentials}' is not a credentials mode`);
      const name = o.name === undefined ? '' : String(o.name);
      const u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      // The script has the origin of the owner, or it is the text of a `data:` URL.
      if (u[PROTOCOL] !== 'data:' && !sameOrigin(u)) fail('SecurityError', `The script of a worker must have the origin of its owner: '${u[HREF]}'`);
      super();
      const failed = (text) => {
        $.log('error', text);
        setTimer(false, () => dispatch.call(this, new Event('error', { cancelable: true })), 0, []);
      };
      const id = $.workerCreate(u[HREF], type === 'module', name);
      if (typeof id !== 'number') return failed(`The page did not start the worker '${u[HREF]}'. ${id}`), this;
      if (id === 0) return;
      this.#id = id;
      live.set(id, { ref: new WeakRef(this), hold: this });
      const end = (reason) => {
        if (this.#id === 0) return;
        $.workerTerminate(id);
        live.delete(id);
        this.#id = 0;
        failed(`The script of the worker '${u[HREF]}' did not load: ${reason}`);
      };
      // False after `terminate()`.
      const started = () => this.#id !== 0;
      const loaded = () => { this.#stop = null; };
      let status = 0, final = u[HREF], contentType = '';
      // A classic worker sends the credentials to its own origin. A module worker has the mode of the options.
      this.#stop = fetching({ method: 'GET', url: u[HREF], headers: [], bytes: null, mode: 'same-origin', credentials: type === 'module' ? credentials : 'same-origin', redirect: 'follow', referrer: 'client' }, null, {
        response(info, raw) {
          status = raw.status;
          // The URL of the response keeps the fragment of the request if no redirect changed the URL.
          if (raw.url && raw.url !== u[HREF].split('#')[0]) final = raw.url;
          contentType = findHeader(raw.headers, 'content-type') || '';
        },
        done(bytes) {
          if (!(status >= 200 && status <= 299)) return end(`the status of the response is ${status}`);
          // A script from a server needs a JavaScript MIME type (HTML Standard, "fetch a classic worker script").
          if (/^https?:/i.test(final) && !$.scriptType(contentType)) return end(`'${contentType}' is not a JavaScript MIME type`);
          loaded();
          if (started()) $.workerStart(id, bytes === null ? '' : utf8Text(bytes), final);
        },
        fail(kind, message) { end(message); },
      });
    }
    postMessage(message, options) {
      const [text, buffers] = pack(message, options);
      if (this.#id !== 0 && !$.workerPost(this.#id, text, buffers)) full();
    }
    terminate() {
      if (this.#id === 0) return;
      if (this.#stop) this.#stop();
      this.#stop = null;
      $.workerTerminate(this.#id);
      live.delete(this.#id);
      this.#id = 0;
    }
    static {
      // The worker ended itself: the object does nothing after that.
      hooks.workerEvent = (id, kind, a, b, c, d) => {
        const entry = live.get(id);
        if (!entry) return;
        const worker = entry.hold || entry.ref.deref();
        if (kind === 'closed') {
          live.delete(id);
          if (worker) worker.#id = 0;
          return;
        }
        if (!worker) return;
        if (kind === 'message') {
          let data;
          try {
            data = unpack(a, b);
          } catch {
            dispatch.call(worker, new MessageEvent('messageerror', {}));
            return;
          }
          dispatch.call(worker, new MessageEvent('message', { data }));
        } else if (kind === 'error') {
          // An error that no script of the worker handled. If no listener of the owner cancels the event, the
          // owner reports the error as its own: the host gets it, or the owner of the owner.
          const event = new ErrorEvent('error', { message: a, filename: b, lineno: c, colno: d, cancelable: true });
          if (dispatch.call(worker, event)) $.scriptError(a, b, c, d, undefined);
        }
      };
    }
  }
  for (const kind of ['message', 'messageerror', 'error']) handlerAccessor(Worker.prototype, kind);
  Object.defineProperty(Worker.prototype, Symbol.toStringTag, { value: 'Worker', configurable: true });
  expose('Worker', Worker);

  hooks.workerHold = (id, strong) => {
    const entry = live.get(id);
    if (entry) entry.hold = strong ? entry.ref.deref() || null : null;
  };
  // The ids of the workers whose `Worker` object the GC freed.
  hooks.workerSweep = () => {
    const freed = [];
    for (const [id, entry] of live) {
      if (entry.hold === null && entry.ref.deref() === undefined) {
        freed.push(id);
        live.delete(id);
      }
    }
    return freed;
  };
})
