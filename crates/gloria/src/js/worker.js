// The `Worker` interface (HTML Standard, section 10.2.6): a document, and a worker, make dedicated workers with it.
//
// A worker is an engine of its own. The owner loads the text of the script with the fetch algorithm of `net.js`
// and gives it to the page. A message goes to the other heap as text and bytes: the records of the structured
// clone as JSON text, and the bytes of the ArrayBuffer objects (`pack` and `unpack` of `common.js`). The page
// calls `hooks.workerEvent` for each message and each error of a worker of this owner.
//
// The value of the file is a function. `$` has the internal functions of Rust (`worker.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, dispatch, handlers, setTimer, messageEvent, pack, unpack, str, usv, member } = S;
  const { fetching, resolveUrl, documentParts, utf8Text, findHeader, HREF, PROTOCOL, ORIGIN } = S.net;
  const Event = win.Event, ErrorEvent = win.ErrorEvent, WeakRef = win.WeakRef;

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
    constructor(url, options = undefined) {
      if (arguments.length === 0) throw new TypeError('The constructor needs the URL of a script');
      // The URL, then the members of `WorkerOptions` in the order of their names, as the script sees them.
      url = usv($.trusted(2, url, 'Worker constructor', null));
      const credentialsValue = member(options, 'credentials');
      const credentials = credentialsValue === undefined ? 'same-origin' : str(credentialsValue);
      if (!['omit', 'same-origin', 'include'].includes(credentials)) throw new TypeError(`'${credentials}' is not a credentials mode`);
      const nameValue = member(options, 'name');
      const name = nameValue === undefined ? '' : str(nameValue);
      const typeValue = member(options, 'type');
      const type = typeValue === undefined ? 'classic' : str(typeValue);
      if (type !== 'classic' && type !== 'module') throw new TypeError(`'${type}' is not a type of a worker`);
      const u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      // The script has the origin of the owner, or it is the text of a `data:` URL.
      if (u[PROTOCOL] !== 'data:' && !sameOrigin(u)) fail('SecurityError', `The script of a worker must have the origin of its owner: '${u[HREF]}'`);
      super();
      const failed = (text) => {
        $.log('error', text);
        setTimer(false, () => dispatch.call(this, new Event('error', { __proto__: null, cancelable: true })), 0, []);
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
      this.#stop = fetching({ method: 'GET', url: u[HREF], headers: [], bytes: null, mode: 'same-origin', credentials: type === 'module' ? credentials : 'same-origin', redirect: 'follow', referrer: 'client', dest: 'worker', worker: id }, null, {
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
    postMessage(message, options = undefined) {
      const [text, buffers, ends, canvases] = pack(message, options);
      // A worker that ended takes each message and does nothing with it: the page closes the ports.
      if (!$.workerPost(this.#id, text, buffers, ends, canvases)) full();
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
          let data, ports;
          try {
            [data, ports] = unpack(a, b);
          } catch {
            dispatch.call(worker, messageEvent('messageerror', { __proto__: null }));
            return;
          }
          dispatch.call(worker, messageEvent('message', { __proto__: null, data, ports }));
        } else if (kind === 'error') {
          // An error that no script of the worker handled. If no listener of the owner cancels the event, the
          // owner reports the error as its own: the host gets it, or the owner of the owner.
          const event = new ErrorEvent('error', { __proto__: null, message: a, filename: b, lineno: c, colno: d, cancelable: true });
          if (dispatch.call(worker, event)) $.scriptError(a, b, c, d, undefined);
        }
      };
    }
  }
  handlers(Worker.prototype, ['message', 'messageerror', 'error']);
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
