// The global scope of a dedicated worker (HTML Standard, section 10.2.1): `postMessage`, `close`, `importScripts`,
// `location`, `navigator`, `name`, and the event handlers. The worker evaluates this file one time, after the
// parts of the bindings that need no document. The global scope has no node and no `document`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`worker.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const self = globalThis;
  const { secret, expose, fail, handlerAccessor, messageEvent, pack, unpack, usv } = S;
  const { fetching, resolveUrl, documentParts, utf8Text, findHeader, HREF, PROTOCOL, ORIGIN } = S.net;

  // The attributes of a global scope are properties of the global object (WebIDL, `[Global]`): `var onmessage`
  // of a script then sets the handler.
  for (const kind of ['message', 'messageerror', 'error', 'unhandledrejection', 'rejectionhandled', 'online', 'offline', 'languagechange']) handlerAccessor(self, kind);
  const attribute = (key, get) => Object.defineProperty(self, key, { get, enumerable: true, configurable: true });

  // ---- Messages ----

  expose('postMessage', (message, options) => {
    const [text, buffers, ends, canvases] = pack(message, options);
    if (!$.workerSend(text, buffers, ends, canvases)) fail('QuotaExceededError', 'Too many messages wait for the owner of the worker');
  });
  // The page calls this function for each message of the owner: one task for one message. The page dispatches
  // the event itself, so that the task can run in slices (`worker_task.rs`).
  hooks.workerMessageEvent = (text, buffers) => {
    let data, ports;
    try {
      [data, ports] = unpack(text, buffers);
    } catch {
      return messageEvent('messageerror', { __proto__: null });
    }
    return messageEvent('message', { __proto__: null, data, ports });
  };
  expose('close', () => { $.workerClose(); });

  // ---- importScripts ----

  // The function loads each script in the call: the page waits for the network (`$.netSync`), as it does for a
  // synchronous XMLHttpRequest. A script of another origin loads also, as a `script` element of a document does.
  const sameOrigin = (url) => {
    const d = documentParts(), u = resolveUrl(url);
    return Boolean(d) && u !== null && d[ORIGIN] !== 'null' && u[ORIGIN] === d[ORIGIN];
  };
  expose('importScripts', (...urls) => {
    // Web IDL converts each URL of the script before the steps.
    const strings = [];
    for (let i = 0; i < urls.length; i++) strings[i] = usv(urls[i]);
    if ($.workerInfo()[1]) throw new TypeError('A module worker has no importScripts: it uses import');
    const targets = strings.map((url) => {
      const u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      return u[HREF];
    });
    for (const url of targets) {
      let source = null, final = url, status = 0, contentType = '', muted = false, reason = 'the request did not end';
      // True while the request did not leave the origin of the worker.
      let own = sameOrigin(url);
      fetching({ method: 'GET', url, headers: [], bytes: null, mode: 'no-cors', credentials: 'include', redirect: 'follow', referrer: 'client', script: true, dest: 'script' }, { limit: 0 }, {
        response(info, raw) {
          muted = info.type === 'opaque';
          if (muted) own = false;
          status = raw.status;
          if (raw.url) final = raw.url;
          contentType = findHeader(raw.headers, 'content-type') || '';
        },
        done(bytes) {
          if (!(status >= 200 && status <= 299)) reason = `the status of the response is ${status}`;
          else if (/^https?:/i.test(final) && !$.scriptType(contentType)) reason = `'${contentType}' is not a JavaScript MIME type`;
          else source = bytes === null ? '' : utf8Text(bytes);
        },
        fail(kind, message) { reason = message; },
      });
      // The reason has the status, the type, or the network error of the response. The worker must not get them
      // for a response of another origin: a script reads only the fact that such a script did not load.
      if (source === null) fail('NetworkError', own ? `The script '${url}' did not load: ${reason}` : `The script '${url}' of another origin did not load`);
      if (!muted) {
        $.workerRun(source, final);
        continue;
      }
      // A script of another origin that the worker cannot read: its error does not go to the caller, because the
      // error can have a part of the text (HTML Standard, "muted errors").
      try {
        $.workerRun(source, final);
      } catch {
        fail('NetworkError', `The script '${url}' of another origin did not run to its end`);
      }
    }
  });

  // ---- location, navigator, and small values ----

  class WorkerLocation {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    toString() { return Reflect.get(WorkerLocation.prototype, 'href', this); }
  }
  ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'].forEach((part, i) => Object.defineProperty(WorkerLocation.prototype, part, {
    get() { const u = $.url(); return u ? u[i] : i === 0 ? $.documentURL() : ''; },
    enumerable: true,
    configurable: true,
  }));
  Object.defineProperty(WorkerLocation.prototype, Symbol.toStringTag, { value: 'WorkerLocation', configurable: true });
  expose('WorkerLocation', WorkerLocation);
  const location = new WorkerLocation(secret);
  attribute('location', () => location);
  attribute('name', () => $.workerInfo()[0]);
  attribute('origin', () => { const d = documentParts(); return d ? d[ORIGIN] : 'null'; });
  attribute('isSecureContext', () => { const d = documentParts(); return Boolean(d) && d[PROTOCOL] === 'https:'; });
  for (const key of ['navigator', 'performance', 'crypto', 'console']) Object.defineProperty(self, key, { enumerable: true });
})
