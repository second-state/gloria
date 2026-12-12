// The network interfaces of scripts: `URL`, `URLSearchParams`, `Blob`, `File`, `FileReader`, `TextEncoder`,
// `TextDecoder`, `FormData`, `Headers`, `Request`, `Response`, `fetch`, `XMLHttpRequest`, and `navigator.sendBeacon`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`net.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { dom, secret, expose, fail, DOMException, report, setTimer, clearTimer, dispatch, handlerAccessor, isNode, isAborted, follow } = S;
  const Event = win.Event, EventTarget = win.EventTarget, Promise = win.Promise, U8 = win.Uint8Array, JSON = win.JSON;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const lower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
  const usv = (v) => String(v).toWellFormed();

  // ---- Bytes ----

  const isBuffer = (v) => v instanceof ArrayBuffer || (typeof SharedArrayBuffer === 'function' && v instanceof SharedArrayBuffer);
  // A copy of the bytes of a buffer or of a view.
  const copyBytes = (v) => (isBuffer(v) ? new U8(v.slice(0)) : new U8(v.buffer, v.byteOffset, v.byteLength).slice());
  // The ArrayBuffer that has exactly the bytes of a Uint8Array. Rust reads only such a buffer.
  const exact = (bytes) => (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength && bytes.buffer instanceof ArrayBuffer ? bytes.buffer : bytes.slice().buffer);
  const utf8 = (text) => new U8($.utf8Encode(text));
  const utf8Text = (bytes) => $.textDecode(exact(bytes), 'utf-8', false, false);
  const concat = (chunks) => {
    let size = 0;
    for (const c of chunks) size += c.length;
    const out = new U8(size);
    let at = 0;
    for (const c of chunks) { out.set(c, at); at += c.length; }
    return out;
  };

  // ---- URLSearchParams ----

  let paramsReset, paramsAttach, isParams;
  class URLSearchParams {
    #list = [];
    // The function of the URL that owns this object. It gets the new query.
    #owner = null;
    constructor(init = '') {
      if (init !== null && (typeof init === 'object' || typeof init === 'function')) {
        const iterator = init[Symbol.iterator];
        if (iterator !== undefined && iterator !== null) {
          if (typeof iterator !== 'function') throw new TypeError('The value is not iterable');
          for (const item of init) {
            const pair = [...item];
            if (pair.length !== 2) throw new TypeError('Each item must have a name and a value');
            this.#list.push([usv(pair[0]), usv(pair[1])]);
          }
        } else {
          for (const key of Reflect.ownKeys(init)) {
            const d = Reflect.getOwnPropertyDescriptor(init, key);
            if (d !== undefined && d.enumerable) {
              if (typeof key !== 'string') throw new TypeError('A name cannot be a symbol');
              this.#list.push([usv(key), usv(init[key])]);
            }
          }
        }
      } else {
        const text = usv(init);
        this.#list = $.formDecode(text[0] === '?' ? text.slice(1) : text);
      }
    }
    #changed() { if (this.#owner) this.#owner(this.toString()); }
    get size() { return this.#list.length; }
    append(name, value) { this.#list.push([usv(name), usv(value)]); this.#changed(); }
    delete(name, value) {
      name = usv(name);
      const v = value === undefined ? undefined : usv(value);
      this.#list = this.#list.filter((p) => !(p[0] === name && (v === undefined || p[1] === v)));
      this.#changed();
    }
    get(name) { name = usv(name); const p = this.#list.find((p) => p[0] === name); return p ? p[1] : null; }
    getAll(name) { name = usv(name); return this.#list.filter((p) => p[0] === name).map((p) => p[1]); }
    has(name, value) {
      name = usv(name);
      const v = value === undefined ? undefined : usv(value);
      return this.#list.some((p) => p[0] === name && (v === undefined || p[1] === v));
    }
    set(name, value) {
      name = usv(name); value = usv(value);
      const at = this.#list.findIndex((p) => p[0] === name);
      if (at < 0) this.#list.push([name, value]);
      else {
        this.#list[at][1] = value;
        this.#list = this.#list.filter((p, i) => i <= at || p[0] !== name);
      }
      this.#changed();
    }
    sort() {
      // The order is the order of the UTF-16 code units. The sort is stable.
      this.#list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      this.#changed();
    }
    forEach(callback, thisArg) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (let i = 0; i < this.#list.length; i++) callback.call(thisArg, this.#list[i][1], this.#list[i][0], this);
    }
    *entries() { for (let i = 0; i < this.#list.length; i++) yield [this.#list[i][0], this.#list[i][1]]; }
    *keys() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][0]; }
    *values() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][1]; }
    toString() { return $.formEncode(this.#list); }
    static {
      paramsReset = (p, query) => { p.#list = $.formDecode(query); };
      paramsAttach = (p, owner) => { p.#owner = owner; };
      isParams = (v) => v !== null && typeof v === 'object' && #list in v;
    }
  }
  Object.defineProperty(URLSearchParams.prototype, Symbol.iterator, { value: URLSearchParams.prototype.entries, writable: true, configurable: true });
  tag(URLSearchParams, 'URLSearchParams');
  expose('URLSearchParams', URLSearchParams);

  // ---- URL ----

  // The parts that `$.urlParse` gives, in its order.
  const HREF = 0, PROTOCOL = 1, USERNAME = 2, PASSWORD = 3, SEARCH = 8, HASH = 9, ORIGIN = 10;
  const urlParts = ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  // `blobType` reads the type that the constructor made valid: the `type` property of an object is a value of the page.
  let blobBytes, blobType, isBlob;
  class URL {
    #p;
    #params = null;
    constructor(url, base) {
      const p = $.urlParse(usv(url), base === undefined ? undefined : usv(base));
      if (p === null) throw new TypeError(`'${url}' is not a valid URL`);
      this.#p = p;
    }
    static canParse(url, base) { return $.urlParse(usv(url), base === undefined ? undefined : usv(base)) !== null; }
    static parse(url, base) { return URL.canParse(url, base) ? new URL(url, base) : null; }
    static createObjectURL(blob) {
      if (!isBlob(blob)) throw new TypeError('The argument is not a Blob');
      return $.blob('create', exact(blobBytes(blob)), blobType(blob));
    }
    static revokeObjectURL(url) { $.blob('revoke', String(url)); }
    #set(p) {
      this.#p = p;
      if (this.#params) paramsReset(this.#params, p[SEARCH].slice(1));
    }
    get href() { return this.#p[HREF]; }
    set href(v) {
      const p = $.urlParse(usv(v));
      if (p === null) throw new TypeError(`'${v}' is not a valid URL`);
      this.#set(p);
    }
    get origin() { return this.#p[ORIGIN]; }
    get searchParams() {
      if (!this.#params) {
        this.#params = new URLSearchParams(this.#p[SEARCH]);
        paramsAttach(this.#params, (query) => { this.#p = $.urlSet(this.#p[HREF], 'search', query); });
      }
      return this.#params;
    }
    toString() { return this.#p[HREF]; }
    toJSON() { return this.#p[HREF]; }
    static {
      urlParts.slice(1, 10).forEach((part, i) => Object.defineProperty(URL.prototype, part, {
        get() { return this.#p[i + 1]; },
        set(v) { this.#set($.urlSet(this.#p[HREF], part, usv(v))); },
        enumerable: true,
        configurable: true,
      }));
    }
  }
  tag(URL, 'URL');
  expose('URL', URL);
  expose('webkitURL', URL);

  // The URL of the document and the base URL of the document.
  // The URL that gives the origin of the document: a document with the URL `about:srcdoc` has the origin of the page.
  const documentParts = () => $.urlParse($.originURL());
  const baseHref = () => { const u = $.url(''); return u ? u[0] : undefined; };
  const resolveUrl = (input) => $.urlParse(usv(input), baseHref());

  // ---- Blob and File ----

  // The page counts the bytes of each Blob object (`Page::set_blob_limit`). A Blob object keeps the object of
  // `$.blobHold`: the bytes go back to the page when the collector frees the two. `$.blobHold` throws a
  // `RangeError` if the page has no memory for the bytes.
  const holdBytes = (size) => (size === 0 ? null : $.blobHold(size));
  class Blob {
    #bytes;
    #type;
    #hold;
    constructor(parts = [], options = {}) {
      if (parts === null || typeof parts !== 'object' || typeof parts[Symbol.iterator] !== 'function') throw new TypeError('The parts of a Blob are a sequence');
      const chunks = [];
      for (const part of parts) {
        if (part !== null && typeof part === 'object' && (isBuffer(part) || ArrayBuffer.isView(part))) chunks.push(copyBytes(part));
        else if (Blob.#is(part)) chunks.push(part.#bytes);
        else chunks.push(utf8(usv(part)));
      }
      let size = 0;
      for (const c of chunks) size += c.length;
      this.#hold = holdBytes(size);
      this.#bytes = concat(chunks);
      const type = options === null || options === undefined || options.type === undefined ? '' : String(options.type);
      this.#type = /[^\x20-\x7E]/.test(type) ? '' : lower(type);
    }
    get size() { return this.#bytes.length; }
    get type() { return this.#type; }
    slice(start = 0, end = this.#bytes.length, type = '') {
      const b = new Blob([], { type });
      const bytes = this.#bytes.slice(start, end);
      b.#hold = holdBytes(bytes.length);
      b.#bytes = bytes;
      return b;
    }
    text() { return Promise.resolve(utf8Text(this.#bytes)); }
    arrayBuffer() { return Promise.resolve(this.#bytes.slice().buffer); }
    bytes() { return Promise.resolve(this.#bytes.slice()); }
    // The stream is not a byte stream: it gives Uint8Array chunks, and it has no BYOB reader.
    stream() { return S.streams.fromBytes(this.#bytes); }
    static #is(v) { return v !== null && typeof v === 'object' && #bytes in v; }
    static {
      blobBytes = (b) => b.#bytes;
      blobType = (b) => b.#type;
      isBlob = (v) => Blob.#is(v);
    }
  }
  tag(Blob, 'Blob');
  let isFile;
  class File extends Blob {
    #name;
    #lastModified;
    constructor(bits, name, options = {}) {
      if (arguments.length < 2) throw new TypeError('A File needs its parts and its name');
      super(bits, options);
      this.#name = usv(name);
      const time = options === null || options === undefined || options.lastModified === undefined ? Date.now() : Number(options.lastModified);
      this.#lastModified = Number.isFinite(time) ? Math.trunc(time) : 0;
    }
    get name() { return this.#name; }
    get lastModified() { return this.#lastModified; }
    get webkitRelativePath() { return ''; }
    static { isFile = (v) => v !== null && typeof v === 'object' && #name in v; }
  }
  tag(File, 'File');
  expose('Blob', Blob);
  expose('File', File);

  // ---- ProgressEvent and FileReader ----

  class ProgressEvent extends Event {
    #f;
    constructor(type, init = {}) {
      super(type, init);
      const i = init === null || init === undefined ? {} : init;
      this.#f = { lengthComputable: Boolean(i.lengthComputable), loaded: Number(i.loaded) || 0, total: Number(i.total) || 0 };
    }
    get lengthComputable() { return this.#f.lengthComputable; }
    get loaded() { return this.#f.loaded; }
    get total() { return this.#f.total; }
  }
  tag(ProgressEvent, 'ProgressEvent');
  expose('ProgressEvent', ProgressEvent);
  const progress = (target, type, loaded, total) => dispatch.call(target, new ProgressEvent(type, { lengthComputable: total > 0, loaded, total }));
  const constants = (C, list) => {
    for (const [name, value] of list) {
      Object.defineProperty(C, name, { value, enumerable: true });
      Object.defineProperty(C.prototype, name, { value, enumerable: true });
    }
  };
  const base64 = (bytes) => {
    let binary = '';
    for (let i = 0; i < bytes.length; i += 4096) binary += String.fromCharCode.apply(null, bytes.subarray(i, i + 4096));
    return win.btoa(binary);
  };

  class FileReader extends EventTarget {
    #state = 0;
    #result = null;
    #error = null;
    #timer = 0;
    get readyState() { return this.#state; }
    get result() { return this.#result; }
    get error() { return this.#error; }
    #read(blob, convert) {
      if (!isBlob(blob)) throw new TypeError('The argument is not a Blob');
      if (this.#state === 1) fail('InvalidStateError', 'The reader reads a Blob now');
      this.#state = 1;
      this.#result = null;
      this.#error = null;
      const bytes = blobBytes(blob);
      // The read is one task after this one.
      this.#timer = setTimer(false, () => {
        this.#timer = 0;
        progress(this, 'loadstart', 0, bytes.length);
        if (this.#state !== 1) return;
        progress(this, 'progress', bytes.length, bytes.length);
        if (this.#state !== 1) return;
        this.#state = 2;
        try {
          this.#result = convert(bytes);
          progress(this, 'load', bytes.length, bytes.length);
        } catch (e) {
          this.#error = e;
          progress(this, 'error', 0, bytes.length);
        }
        if (this.#state !== 1) progress(this, 'loadend', bytes.length, bytes.length);
      }, 0, []);
    }
    readAsArrayBuffer(blob) { this.#read(blob, (bytes) => bytes.slice().buffer); }
    readAsText(blob, encoding) {
      this.#read(blob, (bytes) => {
        const fromType = ($.mime(blobType(blob)) || [])[1];
        const name = (encoding !== undefined && $.decoderName(String(encoding))) || (fromType && $.decoderName(fromType)) || 'utf-8';
        return $.textDecode(exact(bytes), name, false, false);
      });
    }
    readAsDataURL(blob) { this.#read(blob, (bytes) => `data:${blobType(blob) || 'application/octet-stream'};base64,${base64(bytes)}`); }
    readAsBinaryString(blob) {
      this.#read(blob, (bytes) => {
        let out = '';
        for (let i = 0; i < bytes.length; i += 4096) out += String.fromCharCode.apply(null, bytes.subarray(i, i + 4096));
        return out;
      });
    }
    abort() {
      if (this.#state !== 1) { this.#result = null; return; }
      if (this.#timer) clearTimer(this.#timer);
      this.#timer = 0;
      this.#state = 2;
      this.#result = null;
      progress(this, 'abort', 0, 0);
      if (this.#state !== 1) progress(this, 'loadend', 0, 0);
    }
  }
  constants(FileReader, [['EMPTY', 0], ['LOADING', 1], ['DONE', 2]]);
  for (const kind of ['loadstart', 'progress', 'load', 'abort', 'error', 'loadend']) handlerAccessor(FileReader.prototype, kind);
  tag(FileReader, 'FileReader');
  expose('FileReader', FileReader);

  // ---- TextEncoder and TextDecoder ----

  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(input = '') { return utf8(usv(input)); }
    encodeInto(source, destination) {
      if (!(destination instanceof U8)) throw new TypeError('The destination is not a Uint8Array');
      source = String(source);
      let read = 0, written = 0;
      // One code point at a time: a code point that does not fit is not written in part.
      for (const ch of source) {
        const bytes = utf8(ch.toWellFormed());
        if (written + bytes.length > destination.length) break;
        destination.set(bytes, written);
        written += bytes.length;
        read += ch.length;
      }
      return { read, written };
    }
  }
  tag(TextEncoder, 'TextEncoder');
  expose('TextEncoder', TextEncoder);

  class TextDecoder {
    #name;
    #fatal;
    #ignoreBOM;
    // The bytes of a character that is not complete, and true after the start of the stream.
    #rest = new U8(0);
    #started = false;
    constructor(label = 'utf-8', options = {}) {
      const name = $.encodingName(String(label));
      if (name === null) throw new RangeError(`The encoding '${label}' is not supported`);
      this.#name = name;
      this.#fatal = Boolean(options && options.fatal);
      this.#ignoreBOM = Boolean(options && options.ignoreBOM);
    }
    get encoding() { return this.#name; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#ignoreBOM; }
    decode(input, options = {}) {
      let bytes = input === undefined ? new U8(0) : copyBytes(input);
      const stream = Boolean(options && options.stream);
      if (this.#rest.length) bytes = concat([this.#rest, bytes]);
      this.#rest = new U8(0);
      if (stream) {
        const keep = TextDecoder.#incomplete(this.#name, bytes);
        if (keep) { this.#rest = bytes.slice(bytes.length - keep); bytes = bytes.subarray(0, bytes.length - keep); }
      }
      // The byte order mark is only at the start of the stream.
      const text = $.textDecode(exact(bytes), this.#name, this.#fatal, this.#ignoreBOM || this.#started);
      this.#started = stream && (this.#started || bytes.length > 0);
      if (text === null) throw new TypeError('The bytes are not valid for the encoding');
      return text;
    }
    // The number of bytes at the end that are the start of a character.
    static #incomplete(name, bytes) {
      const n = bytes.length;
      if (name === 'utf-16le' || name === 'utf-16be') return n % 2;
      if (name !== 'utf-8') return 0;
      for (let back = 1; back <= 3 && back <= n; back++) {
        const b = bytes[n - back];
        if ((b & 0xC0) === 0x80) continue;
        const need = b >= 0xF0 ? 4 : b >= 0xE0 ? 3 : b >= 0xC0 ? 2 : 1;
        return need > back ? back : 0;
      }
      return 0;
    }
  }
  tag(TextDecoder, 'TextDecoder');
  expose('TextDecoder', TextDecoder);

  // ---- FormData ----

  let formList, isFormData;
  // The value of an entry: a string, or a File.
  const entryValue = (value, fileName) => {
    if (!isBlob(value)) return usv(value);
    if (isFile(value) && fileName === undefined) return value;
    return new File([value], fileName === undefined ? 'blob' : fileName, { type: blobType(value), lastModified: isFile(value) ? value.lastModified : undefined });
  };
  class FormData {
    #list = [];
    constructor(form, submitter) {
      if (form === undefined) return;
      if (!isNode(form) || !$.isHtml(form, 'form')) throw new TypeError('The argument is not a form');
      for (const e of $.formEntries(form, submitter === undefined ? null : submitter)) {
        this.#list.push(e.length === 2 ? e : [e[0], new File([e[3]], e[1], { type: e[2] })]);
      }
    }
    append(name, value, fileName) { this.#list.push([usv(name), entryValue(value, fileName)]); }
    delete(name) { name = usv(name); this.#list = this.#list.filter((e) => e[0] !== name); }
    get(name) { name = usv(name); const e = this.#list.find((e) => e[0] === name); return e ? e[1] : null; }
    getAll(name) { name = usv(name); return this.#list.filter((e) => e[0] === name).map((e) => e[1]); }
    has(name) { name = usv(name); return this.#list.some((e) => e[0] === name); }
    set(name, value, fileName) {
      name = usv(name);
      const entry = [name, entryValue(value, fileName)];
      const at = this.#list.findIndex((e) => e[0] === name);
      if (at < 0) this.#list.push(entry);
      else {
        this.#list[at] = entry;
        this.#list = this.#list.filter((e, i) => i <= at || e[0] !== name);
      }
    }
    forEach(callback, thisArg) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (let i = 0; i < this.#list.length; i++) callback.call(thisArg, this.#list[i][1], this.#list[i][0], this);
    }
    *entries() { for (let i = 0; i < this.#list.length; i++) yield [this.#list[i][0], this.#list[i][1]]; }
    *keys() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][0]; }
    *values() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][1]; }
    static {
      formList = (f) => f.#list;
      isFormData = (v) => v !== null && typeof v === 'object' && #list in v;
    }
  }
  Object.defineProperty(FormData.prototype, Symbol.iterator, { value: FormData.prototype.entries, writable: true, configurable: true });
  tag(FormData, 'FormData');
  expose('FormData', FormData);
  // The entries of a FormData in the form that Rust reads.
  const nativeEntries = (data) => formList(data).map(([name, value]) => (typeof value === 'string' ? [name, value] : [name, value.name, blobType(value), exact(blobBytes(value))]));
  const formDataFrom = (entries) => {
    const data = new FormData();
    for (const e of entries) formList(data).push(e.length === 2 ? e : [e[0], new File([e[3]], e[1], { type: e[2] })]);
    return data;
  };

  // ---- Headers ----

  const headerValue = (value) => {
    const v = $.http('headerValue', String(value));
    if (v === null) throw new TypeError('The value of the header is not valid');
    return v;
  };
  const headerName = (name) => {
    name = String(name);
    if (!$.http('headerName', name)) throw new TypeError(`'${name}' is not a name of a header`);
    return name;
  };
  const findHeader = (list, name) => {
    name = lower(name);
    const values = list.filter((h) => lower(h[0]) === name).map((h) => h[1]);
    return values.length ? values.join(', ') : null;
  };
  let headerList, headersWith;
  class Headers {
    #list = [];
    // `none`, `request`, `request-no-cors`, `response`, or `immutable`.
    #guard = 'none';
    constructor(init) {
      if (init !== undefined) this.#fill(init);
    }
    #fill(init) {
      if (init === null || typeof init !== 'object') throw new TypeError('The headers are a sequence or a record');
      if (typeof init[Symbol.iterator] === 'function') {
        for (const item of init) {
          const pair = [...item];
          if (pair.length !== 2) throw new TypeError('Each header must have a name and a value');
          this.append(pair[0], pair[1]);
        }
      } else {
        for (const key of Reflect.ownKeys(init)) {
          const d = Reflect.getOwnPropertyDescriptor(init, key);
          if (d !== undefined && d.enumerable) {
            if (typeof key !== 'string') throw new TypeError('A name cannot be a symbol');
            this.append(key, init[key]);
          }
        }
      }
    }
    // True if the guard permits a change of this header.
    #permits(name, value) {
      if (this.#guard === 'immutable') throw new TypeError('The headers cannot change');
      if (this.#guard === 'request' || this.#guard === 'request-no-cors') {
        if ($.http('forbiddenRequest', name, value)) return false;
      }
      if (this.#guard === 'response' && $.http('forbiddenResponse', name)) return false;
      return true;
    }
    append(name, value) {
      name = headerName(name);
      value = headerValue(value);
      if (!this.#permits(name, value)) return;
      if (this.#guard === 'request-no-cors') {
        const old = findHeader(this.#list, name);
        if (!$.http('safelistedRequest', name, old === null ? value : `${old}, ${value}`)) return;
      }
      this.#list.push([name, value]);
    }
    delete(name) {
      name = headerName(name);
      if (!this.#permits(name, '')) return;
      const n = lower(name);
      this.#list = this.#list.filter((h) => lower(h[0]) !== n);
    }
    get(name) { return findHeader(this.#list, headerName(name)); }
    getSetCookie() { return this.#list.filter((h) => lower(h[0]) === 'set-cookie').map((h) => h[1]); }
    has(name) { const n = lower(headerName(name)); return this.#list.some((h) => lower(h[0]) === n); }
    set(name, value) {
      name = headerName(name);
      value = headerValue(value);
      if (!this.#permits(name, value)) return;
      if (this.#guard === 'request-no-cors' && !$.http('safelistedRequest', name, value)) return;
      const n = lower(name);
      const at = this.#list.findIndex((h) => lower(h[0]) === n);
      if (at < 0) this.#list.push([name, value]);
      else {
        this.#list[at] = [this.#list[at][0], value];
        this.#list = this.#list.filter((h, i) => i <= at || lower(h[0]) !== n);
      }
    }
    // The headers in the order of their names in lower case. One name has one item, but each `Set-Cookie` has its own.
    #sorted() {
      const names = [...new Set(this.#list.map((h) => lower(h[0])))].sort();
      const out = [];
      for (const n of names) {
        if (n === 'set-cookie') for (const h of this.#list) { if (lower(h[0]) === n) out.push([n, h[1]]); }
        else out.push([n, findHeader(this.#list, n)]);
      }
      return out;
    }
    forEach(callback, thisArg) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const [name, value] of this.#sorted()) callback.call(thisArg, value, name, this);
    }
    *entries() { yield* this.#sorted(); }
    *keys() { for (const h of this.#sorted()) yield h[0]; }
    *values() { for (const h of this.#sorted()) yield h[1]; }
    static {
      headerList = (h) => h.#list;
      headersWith = (list, guard) => {
        const h = new Headers();
        h.#guard = guard === 'immutable' ? 'none' : guard;
        if (Array.isArray(list)) { if (guard === 'immutable') h.#list = list.map((x) => [x[0], x[1]]); else for (const x of list) h.append(x[0], x[1]); } else if (list !== undefined) h.#fill(list);
        h.#guard = guard;
        return h;
      };
    }
  }
  Object.defineProperty(Headers.prototype, Symbol.iterator, { value: Headers.prototype.entries, writable: true, configurable: true });
  tag(Headers, 'Headers');
  expose('Headers', Headers);

  // ---- Bodies ----

  // The bytes and the content type of a body value.
  const extractBody = (value) => {
    if (typeof value === 'string') return [utf8(usv(value)), 'text/plain;charset=UTF-8'];
    if (isBlob(value)) return [blobBytes(value), blobType(value) || null];
    if (isParams(value)) return [utf8(value.toString()), 'application/x-www-form-urlencoded;charset=UTF-8'];
    if (isFormData(value)) {
      const [boundary, bytes] = $.multipartEncode(nativeEntries(value));
      return [new U8(bytes), `multipart/form-data; boundary=${boundary}`];
    }
    if (value !== null && typeof value === 'object' && (isBuffer(value) || ArrayBuffer.isView(value))) return [copyBytes(value), null];
    // Only a response takes a stream (its constructor reads it): the network gets the body of a request complete.
    // A stream of another document (of a frame) has the class of that document: no body takes it.
    if (S.streams.isReadable(value) || (value !== null && typeof value === 'object' && Object.prototype.toString.call(value) === '[object ReadableStream]')) {
      throw new TypeError('A ReadableStream as the body of a request, and a ReadableStream of another document as a body, are not implemented');
    }
    return [utf8(usv(value)), 'text/plain;charset=UTF-8'];
  };
  // The body of a request or of a response: `bytes` (or null for no body), `used`, and `wait` (a promise while the
  // network still sends the bytes). `stream` is the stream of the body: the stream that the script gave to the
  // constructor of a response, or the stream that `body` made from the bytes. After that, the stream is the body.
  const bodyUsed = (body) => body.used || (body.stream !== undefined && S.streams.disturbed(body.stream));
  const bodyStream = (body) => {
    if (body.stream === undefined) {
      if (body.bytes === null && !body.wait) return null;
      const wait = body.wait;
      body.stream = body.used ? S.streams.used() : S.streams.fromBytes(wait ? () => wait.then(() => body.bytes || new U8(0)) : body.bytes);
    }
    return body.stream;
  };
  const readBody = (body, headers, convert) => {
    if (bodyUsed(body)) return Promise.reject(new TypeError('The body is already used'));
    if (body.stream !== undefined) {
      if (S.streams.unusable(body.stream)) return Promise.reject(new TypeError('The stream of the body has a reader'));
      return S.streams.readAll(body.stream).then((chunks) => convert(concat(chunks), findHeader(headers, 'content-type')));
    }
    if (body.bytes !== null || body.wait) body.used = true;
    const finish = () => convert(body.bytes || new U8(0), findHeader(headers, 'content-type'));
    if (body.wait) return body.wait.then(finish);
    try {
      return Promise.resolve(finish());
    } catch (e) {
      return Promise.reject(e);
    }
  };
  const bodyAsFormData = (bytes, type) => {
    const mime = type === null ? null : $.mime(type);
    if (mime && mime[0] === 'application/x-www-form-urlencoded') return formDataFrom($.formDecode(utf8Text(bytes)));
    if (mime && mime[0] === 'multipart/form-data') {
      const boundary = /;\s*boundary=("([^"]*)"|[^;]*)/i.exec(type);
      const entries = boundary && $.multipartDecode(exact(bytes), boundary[2] !== undefined ? boundary[2] : boundary[1].trim());
      if (entries) return formDataFrom(entries);
    }
    throw new TypeError('The body is not form data');
  };
  // The body functions of `Request` and `Response`. `state(this)` gives `{ body, headers }`.
  const bodyMixin = (C, state) => {
    const read = (self, convert) => { const s = state(self); return readBody(s.body, s.headers, convert); };
    Object.defineProperties(C.prototype, {
      arrayBuffer: { value() { return read(this, (bytes) => bytes.slice().buffer); }, writable: true, enumerable: true, configurable: true },
      bytes: { value() { return read(this, (bytes) => bytes.slice()); }, writable: true, enumerable: true, configurable: true },
      blob: { value() { return read(this, (bytes, type) => new Blob([bytes], { type: type === null ? '' : ($.mime(type) || ['', '', ''])[2] })); }, writable: true, enumerable: true, configurable: true },
      formData: { value() { return read(this, bodyAsFormData); }, writable: true, enumerable: true, configurable: true },
      json: { value() { return read(this, (bytes) => JSON.parse(utf8Text(bytes))); }, writable: true, enumerable: true, configurable: true },
      text: { value() { return read(this, (bytes) => utf8Text(bytes)); }, writable: true, enumerable: true, configurable: true },
      bodyUsed: { get() { return bodyUsed(state(this).body); }, enumerable: true, configurable: true },
      // The stream gets the bytes when the network sent them all: a script does not get a part before that.
      body: { get() { return bodyStream(state(this).body); }, enumerable: true, configurable: true },
    });
  };
  const oneOf = (value, list, what) => {
    value = String(value);
    if (!list.includes(value)) throw new TypeError(`'${value}' is not a value of ${what}`);
    return value;
  };

  // ---- Request ----

  let requestState;
  class Request {
    #s;
    constructor(input, init = {}) {
      if (init === null || init === undefined) init = {};
      let s;
      let inherited = null;
      if (Request.#is(input)) {
        const from = input.#s;
        s = { ...from, headers: from.headers.map((h) => [h[0], h[1]]), body: { bytes: from.body.bytes, used: false, wait: null } };
        inherited = from;
      } else {
        const u = resolveUrl(input);
        if (u === null) throw new TypeError(`'${input}' is not a valid URL`);
        if (u[USERNAME] !== '' || u[PASSWORD] !== '') throw new TypeError('The URL of a request cannot have a user name or a password');
        s = { method: 'GET', url: u[HREF], headers: [], body: { bytes: null, used: false, wait: null }, mode: 'cors', credentials: 'same-origin', cache: 'default', redirect: 'follow',
          referrer: 'client', referrerPolicy: '', integrity: '', keepalive: false, signal: null };
      }
      if (init.referrer !== undefined) {
        const r = usv(init.referrer);
        if (r === '') s.referrer = '';
        else {
          const u = resolveUrl(r);
          if (u === null) throw new TypeError('The referrer is not a valid URL');
          const d = documentParts();
          s.referrer = d && u[ORIGIN] === d[ORIGIN] ? u[HREF] : 'client';
        }
      }
      if (init.referrerPolicy !== undefined) s.referrerPolicy = oneOf(init.referrerPolicy, ['', 'no-referrer', 'no-referrer-when-downgrade', 'same-origin', 'origin', 'strict-origin', 'origin-when-cross-origin', 'strict-origin-when-cross-origin', 'unsafe-url'], 'referrerPolicy');
      if (init.mode !== undefined) s.mode = oneOf(init.mode, ['same-origin', 'no-cors', 'cors'], 'mode');
      if (init.credentials !== undefined) s.credentials = oneOf(init.credentials, ['omit', 'same-origin', 'include'], 'credentials');
      if (init.cache !== undefined) s.cache = oneOf(init.cache, ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached'], 'cache');
      if (init.redirect !== undefined) s.redirect = oneOf(init.redirect, ['follow', 'error', 'manual'], 'redirect');
      if (init.integrity !== undefined) s.integrity = String(init.integrity);
      if (init.keepalive !== undefined) s.keepalive = Boolean(init.keepalive);
      if (init.method !== undefined) {
        const m = $.http('method', String(init.method));
        if (m === null || m === false) throw new TypeError(`'${init.method}' is not a method that a request can have`);
        s.method = m;
      }
      if (s.mode === 'no-cors' && !$.http('safelistedMethod', s.method)) throw new TypeError(`The method ${s.method} needs the mode cors`);
      let signal = inherited ? inherited.signal : null;
      if (init.signal !== undefined) {
        if (init.signal !== null && !(init.signal instanceof win.AbortSignal)) throw new TypeError('The signal is not an AbortSignal');
        signal = init.signal;
      }
      s.signal = win.AbortSignal.any(signal ? [signal] : []);
      const guard = s.mode === 'no-cors' ? 'request-no-cors' : 'request';
      s.headers = headerList(headersWith(init.headers !== undefined ? init.headers : s.headers, guard));
      const bodyless = s.method === 'GET' || s.method === 'HEAD';
      if (init.body !== undefined && init.body !== null) {
        if (bodyless) throw new TypeError(`A request with the method ${s.method} cannot have a body`);
        const [bytes, type] = extractBody(init.body);
        s.body = { bytes, used: false, wait: null };
        if (type !== null && findHeader(s.headers, 'content-type') === null) {
          const h = headersWith(s.headers, guard);
          h.append('Content-Type', type);
          s.headers = headerList(h);
        }
      } else if (inherited && inherited.body.bytes !== null) {
        if (bodyUsed(inherited.body)) throw new TypeError('The body of the request is already used');
        if (bodyless) throw new TypeError(`A request with the method ${s.method} cannot have a body`);
        // The new request takes the body.
        inherited.body.used = true;
      }
      this.#s = s;
      this.#headers = headersWith(s.headers, guard);
    }
    #headers;
    get method() { return this.#s.method; }
    get url() { return this.#s.url; }
    get headers() { return this.#headers; }
    get destination() { return ''; }
    get referrer() { return this.#s.referrer === 'client' ? 'about:client' : this.#s.referrer; }
    get referrerPolicy() { return this.#s.referrerPolicy; }
    get mode() { return this.#s.mode; }
    get credentials() { return this.#s.credentials; }
    get cache() { return this.#s.cache; }
    get redirect() { return this.#s.redirect; }
    get integrity() { return this.#s.integrity; }
    get keepalive() { return this.#s.keepalive; }
    get signal() { return this.#s.signal; }
    get duplex() { return 'half'; }
    clone() {
      if (bodyUsed(this.#s.body)) throw new TypeError('The body of the request is already used');
      return new Request(this, { body: this.#s.body.bytes === null ? undefined : this.#s.body.bytes });
    }
    static #is(v) { return v !== null && typeof v === 'object' && #s in v; }
    static {
      // The state of a request, with the headers that the script set last.
      requestState = (r) => ({ ...r.#s, headers: headerList(r.#headers) });
    }
  }
  bodyMixin(Request, requestState);
  tag(Request, 'Request');
  expose('Request', Request);

  // ---- Response ----

  let makeResponse, responseState;
  class Response {
    #s;
    constructor(body = null, init = {}) {
      if (init === null || init === undefined) init = {};
      const status = init.status === undefined ? 200 : Number(init.status) | 0;
      if (status < 200 || status > 599) throw new RangeError(`The status ${init.status} is not from 200 to 599`);
      const statusText = init.statusText === undefined ? '' : String(init.statusText);
      if (/[^\t\x20-\x7E\x80-\xFF]/.test(statusText)) throw new TypeError('The status text is not valid');
      const headers = headersWith(init.headers, 'response');
      let bytes = null, stream;
      if (body !== null && body !== undefined) {
        if ($.http('nullBody', status)) throw new TypeError(`A response with the status ${status} cannot have a body`);
        if (S.streams.isReadable(body)) {
          if (S.streams.unusable(body)) throw new TypeError('The stream has a reader, or a script read from it');
          stream = body;
        } else {
          const [b, type] = extractBody(body);
          bytes = b;
          if (type !== null && !headers.has('Content-Type')) headers.append('Content-Type', type);
        }
      }
      this.#s = { type: 'default', url: '', redirected: false, status, statusText, headers, body: { bytes, used: false, wait: null, stream } };
    }
    static error() { return makeResponse({ type: 'error', status: 0 }); }
    static redirect(url, status = 302) {
      const u = resolveUrl(url);
      if (u === null) throw new TypeError(`'${url}' is not a valid URL`);
      status = Number(status) | 0;
      if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError(`The status ${status} is not a redirect status`);
      return makeResponse({ status, headers: [['Location', u[HREF]]] });
    }
    static json(data, init = {}) {
      const text = JSON.stringify(data);
      if (text === undefined) throw new TypeError('The value has no JSON text');
      const r = new Response(text, init);
      if (!(init && init.headers !== undefined && new Headers(init.headers).has('Content-Type'))) r.#s.headers.set('Content-Type', 'application/json');
      return r;
    }
    get type() { return this.#s.type; }
    get url() { return this.#s.url; }
    get redirected() { return this.#s.redirected; }
    get status() { return this.#s.status; }
    get ok() { return this.#s.status >= 200 && this.#s.status <= 299; }
    get statusText() { return this.#s.statusText; }
    get headers() { return this.#s.headers; }
    clone() {
      const s = this.#s;
      if (bodyUsed(s.body) || (s.body.stream !== undefined && S.streams.unusable(s.body.stream))) throw new TypeError('The body of the response is already used');
      const copy = makeResponse({ type: s.type, url: s.url, redirected: s.redirected, status: s.status, statusText: s.statusText, headers: headerList(s.headers), bytes: s.body.bytes });
      if (s.body.wait) {
        // The two responses get the same bytes when the network sent them all.
        copy.#s.body.wait = s.body.wait.then(() => { copy.#s.body.bytes = s.body.bytes; });
      }
      // The two responses get the chunks of the stream.
      if (s.body.stream !== undefined) [s.body.stream, copy.#s.body.stream] = S.streams.tee(s.body.stream);
      return copy;
    }
    static {
      // A response of the network: its headers cannot change.
      makeResponse = (f) => {
        const r = new Response();
        r.#s = { type: f.type || 'default', url: f.url || '', redirected: Boolean(f.redirected), status: f.status, statusText: f.statusText || '',
          headers: headersWith(f.headers || [], 'immutable'), body: { bytes: f.bytes === undefined ? null : f.bytes, used: false, wait: null } };
        return r;
      };
      responseState = (r) => ({ body: r.#s.body, headers: headerList(r.#s.headers) });
    }
  }
  bodyMixin(Response, responseState);
  tag(Response, 'Response');
  expose('Response', Response);

  // ---- The fetch algorithm ----

  // The handlers of the requests that wait for the network, by the id of the request.
  const exchanges = new Map();
  // The entries of an import map as lines: the URL of the scope (empty for `imports`), a specifier, and its URL
  // (empty for an entry that blocks the specifier). The page keeps them (`Page::add_import_map`).
  hooks.importMap = (text, base) => {
    const map = JSON.parse(text);
    const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
    if (!isObject(map)) throw new TypeError('An import map must be an object.');
    if (map.integrity !== undefined) console.warn('not implemented: `integrity` of an import map');
    const lines = [];
    // A specifier that starts with `/`, `./`, or `../` is a URL relative to the base; each other one is a URL only if it is absolute.
    const urlLike = (s) => {
      const relative = s.startsWith('/') || s.startsWith('./') || s.startsWith('../');
      return URL.parse(s, relative ? base : undefined);
    };
    const add = (scope, entries, name) => {
      if (!isObject(entries)) throw new TypeError(`The ${name} of an import map must be an object.`);
      for (const [key, value] of Object.entries(entries)) {
        if (key === '' || /[\r\n]/.test(key)) continue;
        const from = urlLike(key)?.href ?? key;
        let to = typeof value === 'string' ? (urlLike(value)?.href ?? '') : '';
        if (from.endsWith('/') && !to.endsWith('/')) to = '';
        lines.push(scope, from, to);
      }
    };
    if (map.imports !== undefined) add('', map.imports, '`imports`');
    if (map.scopes !== undefined) {
      if (!isObject(map.scopes)) throw new TypeError('The `scopes` of an import map must be an object.');
      for (const [prefix, entries] of Object.entries(map.scopes)) {
        const scope = URL.parse(prefix, base);
        if (!isObject(entries)) throw new TypeError(`The scope \`${prefix}\` of an import map must be an object.`);
        if (scope) add(scope.href, entries, 'scope');
      }
    }
    return lines.join('\n');
  };
  // `import.meta` of a module of the page: `url`, and `resolve`, which gives the URL that `import` loads for a specifier.
  hooks.importMeta = (meta, url) => {
    meta.url = url;
    meta.resolve = {
      resolve(specifier) {
        return $.moduleResolve(`${specifier}`, url);
      },
    }.resolve;
  };
  hooks.netEvent = (id, kind, a, b, c) => {
    const handler = exchanges.get(id);
    if (!handler) return;
    try {
      handler(kind, a, b, c);
    } catch (e) {
      report(e);
    }
  };

  // One HTTP exchange. `on` gets `response` (status, headers, URL), and then `done` (an ArrayBuffer), `error` (a
  // message), or `timeout`. `sync` is `null`, or `{ limit }` for a request that waits in this call.
  // The result is a function that stops the exchange.
  const exchange = (sync, method, url, headers, bytes, credentials, referrer, on) => {
    const id = $.netStart(method, url, headers, bytes && bytes.length ? exact(bytes) : null, credentials, referrer);
    let open = true;
    const handler = (kind, a, b, c) => {
      if (!open) return;
      if (kind !== 'response') { open = false; exchanges.delete(id); }
      on(kind, a, b, c);
    };
    const cancel = () => {
      if (!open) return;
      open = false;
      exchanges.delete(id);
      $.netCancel(id);
    };
    if (sync) {
      for (const event of $.netWait(id, sync.limit)) handler(...event);
      cancel();
    } else {
      exchanges.set(id, handler);
    }
    return cancel;
  };

  const blocked = (url, origin, reason) => $.log('error', `The request to '${url}' from the origin '${origin}' is blocked by the CORS rules: ${reason}`);
  const splitList = (value) => (value === null ? [] : value.split(',').map((v) => v.trim()).filter((v) => v !== ''));
  const withoutFragment = (url) => { const at = url.indexOf('#'); return at < 0 ? url : url.slice(0, at); };

  // Runs the fetch algorithm of the Fetch Standard (sections 4.1 to 4.4, and the CORS protocol of section 3.2) for one
  // request. `req` has `method`, `url`, `headers`, `bytes`, `mode`, `credentials`, `redirect`, and `referrer`.
  // `cb.response(info, raw)` gets the filtered response: `type`, `status`, `headers`, `url`, `redirected`. `raw` has
  // the `status`, the `headers`, and the `url` of the response without the filter: only the page reads it, for
  // the script of a worker. `cb.done(bytes)` gets the body (`null` for an opaque response; with `req.script`, the
  // page gets the body of an opaque response also, to run it). `cb.fail(kind, message)` gets a network error;
  // `kind` is `network` or `timeout`. The result is a function that stops the request without a call of `cb`.
  const fetching = (req, sync, cb) => {
    const doc = documentParts();
    const origin = doc ? doc[ORIGIN] : 'null';
    const sameOrigin = (u) => (origin !== 'null' ? u[ORIGIN] === origin : Boolean(doc) && doc[PROTOCOL] === 'file:' && u[PROTOCOL] === 'file:');
    let { method, bytes } = req;
    let headers = req.headers.map((h) => [h[0], h[1]]);
    let stop = () => {};
    let finished = false;
    let redirects = 0;
    let redirected = false;
    // `basic`, `cors`, or `opaque`. It does not go back to `basic`.
    let tainting = 'basic';
    // True after a redirect from another origin to a third one: the `Origin` header is then `null`.
    let taintedOrigin = false;
    const failWith = (message, kind = 'network') => {
      if (finished) return;
      finished = true;
      stop();
      cb.fail(kind, message);
    };
    const include = req.credentials === 'include';
    const requestOrigin = () => (taintedOrigin ? 'null' : origin);
    // The CORS check of a response.
    const corsCheck = (url, responseHeaders) => {
      const allowed = findHeader(responseHeaders, 'access-control-allow-origin');
      if (allowed === null) { blocked(url, origin, 'the response has no Access-Control-Allow-Origin header'); return false; }
      if (!include && allowed === '*') return true;
      if (allowed !== requestOrigin()) { blocked(url, origin, `the Access-Control-Allow-Origin header is '${allowed}'`); return false; }
      if (!include) return true;
      if (findHeader(responseHeaders, 'access-control-allow-credentials') === 'true') return true;
      blocked(url, origin, 'the request has credentials and the response has no Access-Control-Allow-Credentials: true');
      return false;
    };
    const respond = (type, status, responseHeaders, url) => {
      let list = responseHeaders;
      if (type === 'basic') list = list.filter((h) => !$.http('forbiddenResponse', h[0]));
      else if (type === 'cors') {
        const exposed = splitList(findHeader(responseHeaders, 'access-control-expose-headers')).map(lower);
        const all = exposed.includes('*') && !include;
        list = list.filter((h) => (all ? !$.http('forbiddenResponse', h[0]) : $.http('exposed', h[0], exposed)));
      } else {
        // An opaque response and an opaque redirect response show nothing.
        cb.response({ type, status: 0, headers: [], url: '', redirected: false }, { status, headers: responseHeaders, url: withoutFragment(url) });
        return;
      }
      cb.response({ type, status, headers: list, url: withoutFragment(url), redirected }, { status, headers: responseHeaders, url: withoutFragment(url) });
    };
    const finish = (buffer) => {
      if (finished) return;
      finished = true;
      cb.done((tainting === 'opaque' && req.script !== true) || buffer === null ? null : new U8(buffer));
    };
    // A response that the page makes without the network.
    const local = (status, responseHeaders, url, buffer) => {
      respond('basic', status, responseHeaders, url);
      finish(buffer);
    };

    const step = (url) => {
      const u = $.urlParse(url);
      if (u === null) return failWith(`'${url}' is not a valid URL`);
      const scheme = u[PROTOCOL];
      if (scheme === 'data:') {
        const data = $.dataUrl(url);
        if (data === null) return failWith('The data URL is not valid');
        return local(200, [['Content-Type', data[0]]], url, data[1]);
      }
      if (scheme === 'blob:') {
        const data = method === 'GET' ? $.blob('get', url) : null;
        if (data === null) return failWith('The blob URL has no Blob');
        return local(200, [['Content-Type', data[0]], ['Content-Length', String(data[1].byteLength)]], url, data[1]);
      }
      if (sameOrigin(u) && tainting === 'basic') {
        // The response is a basic response.
      } else if (req.mode === 'same-origin') {
        return failWith(`The mode same-origin does not permit a request to '${url}'`);
      } else if (req.mode === 'no-cors') {
        if (req.redirect !== 'follow') return failWith('The mode no-cors needs the redirect mode follow');
        tainting = 'opaque';
      } else if (scheme !== 'http:' && scheme !== 'https:') {
        return failWith(`A request to another origin needs the scheme http or https: '${url}'`);
      } else {
        tainting = 'cors';
      }
      // Only a document of a local file reads a local file: a document of the web must not learn which files exist.
      if (scheme !== 'http:' && scheme !== 'https:' && !(scheme === 'file:' && Boolean(doc) && doc[PROTOCOL] === 'file:')) return failWith(`The page cannot load '${url}'`);
      const cors = tainting === 'cors';
      const credentials = include || (req.credentials === 'same-origin' && tainting === 'basic');
      const sent = headers.map((h) => [h[0], h[1]]);
      // The `Origin` header: on a CORS request, and on each request that is not GET or HEAD.
      if (cors) sent.push(['Origin', requestOrigin()]);
      else if (method !== 'GET' && method !== 'HEAD' && (scheme === 'http:' || scheme === 'https:')) {
        const downgrade = doc && doc[PROTOCOL] === 'https:' && scheme !== 'https:';
        sent.push(['Origin', req.mode !== 'cors' && downgrade ? 'null' : requestOrigin()]);
      }
      const send = () => {
        stop = exchange(sync, method, url, sent, bytes, credentials, req.referrer, (kind, a, b, c) => {
          if (finished) return;
          if (kind === 'error') return failWith(a);
          if (kind === 'timeout') return failWith('The request did not end in its time limit', 'timeout');
          if (kind === 'done') return finish($.http('nullBody', status) || method === 'HEAD' ? null : a);
          return onResponse(a, b, c || url);
        });
      };
      let status = 0;
      const onResponse = (code, responseHeaders, responseUrl) => {
        status = code;
        if (cors && !corsCheck(url, responseHeaders)) return failWith('The CORS check failed');
        // A host that follows redirects itself gives the last URL with the response. The page did not see that
        // redirect. A last URL of another origin gets the checks of a redirect to that origin here: if not, a
        // script reads the response as a response of its origin, and a worker gets the origin of that URL.
        if (tainting === 'basic') {
          const last = $.urlParse(responseUrl);
          if (last !== null && !sameOrigin(last)) {
            if (req.mode === 'same-origin') return failWith(`The mode same-origin does not permit a response from '${last[HREF]}'`);
            if (req.mode === 'no-cors') tainting = 'opaque';
            else if (!corsCheck(last[HREF], responseHeaders)) return failWith('The CORS check failed');
            else tainting = 'cors';
          }
        }
        const location = $.http('redirect', code) ? findHeader(responseHeaders, 'location') : null;
        if (location === null) return respond(tainting, code, responseHeaders, responseUrl);
        if (req.redirect === 'error') return failWith(`The response is a redirect, and the redirect mode is error: '${url}'`);
        stop();
        if (req.redirect === 'manual') {
          respond('opaqueredirect', 0, [], '');
          return finish(null);
        }
        let to = $.urlParse(location, responseUrl);
        if (to === null) return failWith(`The location of the redirect is not a valid URL: '${location}'`);
        // The fragment of the request stays if the location has none.
        if (to[HASH] === '' && u[HASH] !== '') to = $.urlSet(to[HREF], 'hash', u[HASH]);
        if (to[PROTOCOL] !== 'http:' && to[PROTOCOL] !== 'https:') return failWith(`The redirect goes to a URL that is not HTTP: '${to[HREF]}'`);
        if (++redirects > 20) return failWith('There are too many redirects');
        if (cors && (to[USERNAME] !== '' || to[PASSWORD] !== '')) return failWith('The redirect of a CORS request has a user name or a password');
        if (cors && to[ORIGIN] !== u[ORIGIN] && !sameOrigin(u)) taintedOrigin = true;
        if (((code === 301 || code === 302) && method === 'POST') || (code === 303 && method !== 'GET' && method !== 'HEAD')) {
          method = 'GET';
          bytes = null;
          headers = headers.filter((h) => !$.http('bodyHeader', h[0]));
        }
        if (to[ORIGIN] !== u[ORIGIN]) headers = headers.filter((h) => lower(h[0]) !== 'authorization');
        redirected = true;
        step(to[HREF]);
      };
      // The CORS-unsafe request header names, for the preflight.
      const unsafe = cors ? [...new Set(headers.filter((h) => !$.http('safelistedRequest', h[0], h[1])).map((h) => lower(h[0])))].sort() : [];
      if (!cors || ($.http('safelistedMethod', method) && unsafe.length === 0)) return send();
      // The CORS-preflight request.
      const preflight = [['Accept', '*/*'], ['Access-Control-Request-Method', method]];
      if (unsafe.length) preflight.push(['Access-Control-Request-Headers', unsafe.join(',')]);
      preflight.push(['Origin', requestOrigin()]);
      let preflightStatus = 0;
      let preflightHeaders = [];
      stop = exchange(sync, 'OPTIONS', url, preflight, null, false, req.referrer, (kind, a, b) => {
        if (finished) return;
        if (kind === 'error') return failWith(a);
        if (kind === 'timeout') return failWith('The request did not end in its time limit', 'timeout');
        if (kind === 'response') { preflightStatus = a; preflightHeaders = b; return; }
        if (!corsCheck(url, preflightHeaders)) return failWith('The CORS check of the preflight failed');
        if (!(preflightStatus >= 200 && preflightStatus <= 299)) {
          blocked(url, origin, `the preflight response has the status ${preflightStatus}`);
          return failWith('The preflight failed');
        }
        const methods = splitList(findHeader(preflightHeaders, 'access-control-allow-methods'));
        const names = splitList(findHeader(preflightHeaders, 'access-control-allow-headers')).map(lower);
        if (!methods.includes(method) && !$.http('safelistedMethod', method) && !(methods.includes('*') && !include)) {
          blocked(url, origin, `the preflight response does not permit the method ${method}`);
          return failWith('The preflight failed');
        }
        for (const name of unsafe) {
          if (!names.includes(name) && !(names.includes('*') && !include && name !== 'authorization')) {
            blocked(url, origin, `the preflight response does not permit the header ${name}`);
            return failWith('The preflight failed');
          }
        }
        send();
      });
    };
    step(req.url);
    return () => {
      if (finished) return;
      finished = true;
      stop();
    };
  };
  // The functions that the bindings of the workers use (`worker.js`, `scope.js`).
  S.net = { fetching, resolveUrl, documentParts, utf8Text, findHeader, HREF, PROTOCOL, ORIGIN };
  // The referrer for `$.netStart`: no referrer with the policy `no-referrer`.
  const referrerOf = (s) => (s.referrerPolicy === 'no-referrer' ? '' : s.referrer);

  expose('fetch', (input, init) => new Promise((resolve, reject) => {
    const s = requestState(new Request(input, init));
    const signal = s.signal;
    if (isAborted(signal)) return reject(signal.reason);
    let response = null;
    let body = null;
    let settle = null;
    const stop = fetching({ method: s.method, url: s.url, headers: s.headers, bytes: s.body.bytes, mode: s.mode, credentials: s.credentials, redirect: s.redirect, referrer: referrerOf(s) }, null, {
      response(info) {
        response = makeResponse(info);
        body = responseState(response).body;
        // The functions of the body wait for the end of the network.
        body.wait = new Promise((ok, no) => { settle = { ok, no }; });
        body.wait.catch(() => {});
        resolve(response);
      },
      done(bytes) {
        body.bytes = bytes;
        body.wait = null;
        settle.ok();
      },
      fail(kind, message) {
        const error = new TypeError(`The request failed: ${message}`);
        if (settle) settle.no(error); else reject(error);
      },
    });
    follow(signal, () => {
      stop();
      if (settle) settle.no(signal.reason); else reject(signal.reason);
    });
  }));

  // ---- XMLHttpRequest ----

  class XMLHttpRequestEventTarget extends EventTarget {}
  for (const kind of ['loadstart', 'progress', 'abort', 'error', 'load', 'timeout', 'loadend']) handlerAccessor(XMLHttpRequestEventTarget.prototype, kind);
  tag(XMLHttpRequestEventTarget, 'XMLHttpRequestEventTarget');
  class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
    }
  }
  tag(XMLHttpRequestUpload, 'XMLHttpRequestUpload');

  class XMLHttpRequest extends XMLHttpRequestEventTarget {
    #state = 0;
    #method = 'GET';
    #url = '';
    #async = true;
    #headers = [];
    #sent = false;
    #timeout = 0;
    #withCredentials = false;
    #upload = null;
    #responseType = '';
    #override = null;
    #status = 0;
    #responseURL = '';
    #responseHeaders = [];
    #bytes = null;
    // The value of `response` for this state, so that two reads give one object.
    #cache = undefined;
    #xml = undefined;
    #stop = null;
    #timer = 0;
    #change(state) {
      this.#state = state;
      dispatch.call(this, new Event('readystatechange'));
    }
    #end() {
      if (this.#stop) this.#stop();
      this.#stop = null;
      if (this.#timer) clearTimer(this.#timer);
      this.#timer = 0;
    }
    #reset() {
      this.#status = 0;
      this.#responseURL = '';
      this.#responseHeaders = [];
      this.#bytes = null;
      this.#cache = undefined;
      this.#xml = undefined;
    }
    open(method, url, async = true, user = null, password = null) {
      const m = $.http('method', String(method));
      if (m === null) fail('SyntaxError', `'${method}' is not a method`);
      if (m === false) fail('SecurityError', `The method ${method} is not permitted`);
      let u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      if (user !== null && user !== undefined) u = $.urlSet(u[HREF], 'username', String(user));
      if (password !== null && password !== undefined) u = $.urlSet(u[HREF], 'password', String(password));
      async = arguments.length < 3 ? true : Boolean(async);
      if (!async && (this.#timeout !== 0 || this.#responseType !== '')) fail('InvalidAccessError', 'A synchronous request cannot have a time limit or a response type');
      this.#end();
      this.#sent = false;
      this.#method = m;
      this.#url = u[HREF];
      this.#async = async;
      this.#headers = [];
      this.#reset();
      if (this.#state !== 1) this.#change(1);
    }
    setRequestHeader(name, value) {
      if (this.#state !== 1 || this.#sent) fail('InvalidStateError', 'The request is not open');
      name = String(name);
      const v = $.http('headerValue', String(value));
      if (!$.http('headerName', name) || v === null) fail('SyntaxError', 'The header is not valid');
      if ($.http('forbiddenRequest', name, v)) return;
      const n = lower(name);
      const old = this.#headers.find((h) => lower(h[0]) === n);
      if (old) old[1] = `${old[1]}, ${v}`;
      else this.#headers.push([name, v]);
    }
    get timeout() { return this.#timeout; }
    set timeout(v) {
      if (!this.#async && this.#state !== 0) fail('InvalidAccessError', 'A synchronous request cannot have a time limit');
      this.#timeout = Number(v) >>> 0;
    }
    get withCredentials() { return this.#withCredentials; }
    set withCredentials(v) {
      if ((this.#state !== 0 && this.#state !== 1) || this.#sent) fail('InvalidStateError', 'The request is sent');
      this.#withCredentials = Boolean(v);
    }
    get upload() {
      if (!this.#upload) this.#upload = new XMLHttpRequestUpload(secret);
      return this.#upload;
    }
    get readyState() { return this.#state; }
    get status() { return this.#status; }
    get statusText() { return ''; }
    get responseURL() { return this.#responseURL; }
    send(body = null) {
      if (this.#state !== 1 || this.#sent) fail('InvalidStateError', 'The request is not open');
      let bytes = null;
      const headers = this.#headers.map((h) => [h[0], h[1]]);
      if (body !== null && body !== undefined && this.#method !== 'GET' && this.#method !== 'HEAD') {
        let type;
        if (isNode(body) && body.nodeType === 9) {
          bytes = utf8(body.documentElement ? body.documentElement.outerHTML : '');
          type = 'text/html;charset=UTF-8';
        } else {
          [bytes, type] = extractBody(body);
        }
        if (type !== null && findHeader(headers, 'content-type') === null) headers.push(['Content-Type', type]);
      }
      const req = { method: this.#method, url: this.#url, headers, bytes, mode: 'cors', credentials: this.#withCredentials ? 'include' : 'same-origin', redirect: 'follow', referrer: 'client' };
      const upload = bytes !== null && bytes.length > 0 ? this.#upload : null;
      const size = bytes === null ? 0 : bytes.length;
      this.#reset();
      const gotResponse = (info) => {
        this.#status = info.status;
        this.#responseURL = info.url;
        this.#responseHeaders = info.headers;
      };
      if (!this.#async) {
        let error = null;
        this.#stop = fetching(req, { limit: this.#timeout }, {
          response: gotResponse,
          done: (b) => { this.#bytes = b || new U8(0); },
          fail: (kind, message) => { error = [kind, message]; },
        });
        this.#stop = null;
        if (error) {
          this.#reset();
          this.#state = 4;
          if (error[0] === 'timeout') fail('TimeoutError', error[1]);
          fail('NetworkError', `The request failed: ${error[1]}`);
        }
        this.#change(4);
        progress(this, 'load', this.#bytes.length, this.#bytes.length);
        progress(this, 'loadend', this.#bytes.length, this.#bytes.length);
        return;
      }
      this.#sent = true;
      progress(this, 'loadstart', 0, 0);
      if (upload) progress(upload, 'loadstart', 0, size);
      if (this.#state !== 1 || !this.#sent) return;
      // The end of a request that has no response: a network error, a time limit, or `abort`.
      const failed = (type) => {
        this.#end();
        this.#reset();
        this.#sent = false;
        this.#change(4);
        if (upload) { progress(upload, type, 0, 0); progress(upload, 'loadend', 0, 0); }
        progress(this, type, 0, 0);
        progress(this, 'loadend', 0, 0);
      };
      this.#abort = () => failed('abort');
      if (this.#timeout > 0) this.#timer = setTimer(false, () => { this.#timer = 0; failed('timeout'); }, this.#timeout, []);
      this.#stop = fetching(req, null, {
        response: (info) => {
          if (upload) { progress(upload, 'progress', size, size); progress(upload, 'load', size, size); progress(upload, 'loadend', size, size); }
          gotResponse(info);
          this.#change(2);
        },
        done: (b) => {
          this.#bytes = b || new U8(0);
          const length = this.#bytes.length;
          if (length > 0) {
            this.#change(3);
            progress(this, 'progress', length, length);
          }
          this.#end();
          this.#sent = false;
          this.#change(4);
          progress(this, 'load', length, length);
          progress(this, 'loadend', length, length);
        },
        fail: () => failed('error'),
      });
    }
    #abort = null;
    abort() {
      const active = (this.#state === 1 && this.#sent) || this.#state === 2 || this.#state === 3;
      if (active && this.#abort) this.#abort();
      else this.#end();
      if (this.#state === 4) {
        this.#state = 0;
        this.#reset();
      }
      this.#abort = null;
    }
    getResponseHeader(name) { return findHeader(this.#responseHeaders, String(name)); }
    getAllResponseHeaders() {
      const names = [...new Set(this.#responseHeaders.map((h) => lower(h[0])))].sort();
      return names.map((n) => `${n}: ${findHeader(this.#responseHeaders, n)}\r\n`).join('');
    }
    overrideMimeType(mime) {
      if (this.#state === 3 || this.#state === 4) fail('InvalidStateError', 'The response is loading or complete');
      this.#override = $.mime(String(mime)) ? String(mime) : 'application/octet-stream';
    }
    get responseType() { return this.#responseType; }
    set responseType(v) {
      v = String(v);
      if (!['', 'arraybuffer', 'blob', 'document', 'json', 'text'].includes(v)) return;
      if (this.#state === 3 || this.#state === 4) fail('InvalidStateError', 'The response is loading or complete');
      if (!this.#async && this.#state !== 0) fail('InvalidAccessError', 'A synchronous request cannot have a response type');
      this.#responseType = v;
    }
    // The MIME type of the response: `[essence, charset, serialized, kind]`.
    #mime() { return $.mime(this.#override !== null ? this.#override : findHeader(this.#responseHeaders, 'content-type') || '') || ['text/xml', null, 'text/xml', 'xml']; }
    #text() {
      if (this.#bytes === null) return '';
      const charset = this.#mime()[1];
      return $.textDecode(exact(this.#bytes), (charset && $.decoderName(charset)) || 'utf-8', false, false);
    }
    get responseText() {
      if (this.#responseType !== '' && this.#responseType !== 'text') fail('InvalidStateError', `The response type is '${this.#responseType}'`);
      if (this.#state !== 3 && this.#state !== 4) return '';
      if (this.#cache === undefined) this.#cache = this.#text();
      return this.#cache;
    }
    get response() {
      const type = this.#responseType;
      if (type === '' || type === 'text') return this.responseText;
      if (this.#state !== 4 || this.#bytes === null) return null;
      if (this.#cache !== undefined) return this.#cache;
      let value = null;
      if (type === 'arraybuffer') value = this.#bytes.slice().buffer;
      else if (type === 'blob') value = new Blob([this.#bytes], { type: findHeader(this.#responseHeaders, 'content-type') === null && this.#override === null ? '' : this.#mime()[2] });
      else if (type === 'json') { try { value = JSON.parse(utf8Text(this.#bytes)); } catch { value = null; } }
      else if (type === 'document') value = this.#document();
      this.#cache = value;
      return value;
    }
    // The document of the response (XMLHttpRequest Standard, "document response"). HTML text is parsed only for
    // the response type `document`. XML text that is not well-formed gives `null`. No script of the text runs.
    #document() {
      // A worker has no document.
      if (!dom || this.#state !== 4 || this.#bytes === null) return null;
      const [essence, , , kind] = this.#mime();
      if (kind !== 'xml' && !(kind === 'html' && this.#responseType === 'document')) return null;
      return S.parseDocument(this.#text(), kind === 'html' ? 'text/html' : essence, this.#responseURL || this.#url);
    }
    get responseXML() {
      if (this.#responseType !== '' && this.#responseType !== 'document') fail('InvalidStateError', `The response type is '${this.#responseType}'`);
      if (this.#responseType === 'document') return this.response;
      if (this.#xml === undefined) this.#xml = this.#document();
      return this.#xml;
    }
  }
  constants(XMLHttpRequest, [['UNSENT', 0], ['OPENED', 1], ['HEADERS_RECEIVED', 2], ['LOADING', 3], ['DONE', 4]]);
  handlerAccessor(XMLHttpRequest.prototype, 'readystatechange');
  tag(XMLHttpRequest, 'XMLHttpRequest');
  expose('XMLHttpRequestEventTarget', XMLHttpRequestEventTarget);
  expose('XMLHttpRequestUpload', XMLHttpRequestUpload);
  expose('XMLHttpRequest', XMLHttpRequest);

  // ---- document.cookie ----

  // The cookies of the page that a script can read: not the `HttpOnly` cookies. A worker has no `document.cookie`.
  if (dom) Object.defineProperty(win.Document.prototype, 'cookie', {
    get() { return $.cookie(); },
    set(v) { $.setCookie(String(v)); },
    enumerable: true,
    configurable: true,
  });

  // ---- navigator ----

  const languages = () => {
    const list = $.env()[1].split(',').map((item) => item.split(';')[0].trim()).filter((item) => item !== '' && item !== '*');
    return list.length ? list : ['en'];
  };
  let languageList = null;
  Object.defineProperties(win.navigator, {
    userAgent: { get: () => $.env()[0], enumerable: true, configurable: true },
    onLine: { get: () => $.env()[2], enumerable: true, configurable: true },
    language: { get: () => languages()[0], enumerable: true, configurable: true },
    languages: {
      // The same array until the languages change.
      get: () => {
        const now = languages();
        if (languageList === null || languageList.join() !== now.join()) languageList = Object.freeze(now);
        return languageList;
      },
      enumerable: true,
      configurable: true,
    },
  });
  // The navigator of a worker has no cookies and no `sendBeacon`.
  if (dom) Object.defineProperties(win.navigator, {
    cookieEnabled: { get: () => { const d = documentParts(); return Boolean(d) && (d[PROTOCOL] === 'http:' || d[PROTOCOL] === 'https:'); }, enumerable: true, configurable: true },
    sendBeacon: {
      value(url, data = null) {
        const u = resolveUrl(url);
        if (u === null || (u[PROTOCOL] !== 'http:' && u[PROTOCOL] !== 'https:')) throw new TypeError(`'${url}' is not an HTTP URL`);
        const headers = [];
        let bytes = null;
        let mode = 'no-cors';
        if (data !== null && data !== undefined) {
          const [b, type] = extractBody(data);
          bytes = b;
          if (type !== null) {
            headers.push(['Content-Type', type]);
            if (!$.http('safelistedRequest', 'Content-Type', type)) mode = 'cors';
          }
        }
        // The page sends the request and does not read the response.
        fetching({ method: 'POST', url: u[HREF], headers, bytes, mode, credentials: 'include', redirect: 'follow', referrer: 'client' }, null, { response() {}, done() {}, fail() {} });
        return true;
      },
      writable: true,
      enumerable: true,
      configurable: true,
    },
  });
})
