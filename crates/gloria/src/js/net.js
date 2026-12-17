// The network interfaces of scripts: `URL`, `URLSearchParams`, `Blob`, `File`, `FileReader`, `TextEncoder`,
// `TextDecoder`, `FormData`, `Headers`, `Request`, `Response`, `fetch`, `XMLHttpRequest`, and `navigator.sendBeacon`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`net.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { dom, secret, expose, fail, DOMException, report, setTimer, soon, clearTimer, dispatch, handlers, isNode, isAborted, reasonOf, isSignal, follow, str, usv, num, member, seq, record, eventType, eventInit, trimHttp } = S;
  const Event = win.Event, EventTarget = win.EventTarget, Promise = win.Promise, U8 = win.Uint8Array, JSON = win.JSON;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const lower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());

  // ---- Bytes ----

  const isBuffer = (v) => S.isArrayBuffer(v) || S.isSharedBuffer(v);
  // A copy of the bytes of a buffer or of a view ("get a copy of the bytes held by the buffer source"). A
  // detached buffer holds no bytes: a conversion callback of a script can detach it before the copy.
  const copyBytes = (v) => new U8(S.copyBuffer(v));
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

  let paramsReset, paramsAttach, isParams, paramsText;
  class URLSearchParams {
    #list = [];
    // The function of the URL that owns this object. It gets the new query.
    #owner = null;
    constructor(init = '') {
      // The union of a sequence of pairs, a record, and a string (`js/convert.rs`).
      if (init !== null && (typeof init === 'object' || typeof init === 'function')) {
        const list = $.sequence(init, 'strings');
        if (list !== null) {
          for (const pair of list) {
            if (pair.length !== 2) throw new TypeError('Each item must have a name and a value');
            this.#list.push([pair[0].toWellFormed(), pair[1].toWellFormed()]);
          }
        } else {
          for (const [key, value] of record(init, 'string')) this.#list.push([key.toWellFormed(), value.toWellFormed()]);
        }
      } else {
        const text = usv(init);
        this.#list = $.formDecode(text[0] === '?' ? text.slice(1) : text);
      }
    }
    #changed() { if (this.#owner) this.#owner(this.toString()); }
    get size() { return this.#list.length; }
    append(name, value) { this.#list.push([usv(name), usv(value)]); this.#changed(); }
    delete(name, value = undefined) {
      name = usv(name);
      const v = value === undefined ? undefined : usv(value);
      this.#list = this.#list.filter((p) => !(p[0] === name && (v === undefined || p[1] === v)));
      this.#changed();
    }
    get(name) { name = usv(name); const p = this.#list.find((p) => p[0] === name); return p ? p[1] : null; }
    getAll(name) { name = usv(name); return this.#list.filter((p) => p[0] === name).map((p) => p[1]); }
    has(name, value = undefined) {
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
    forEach(callback, thisArg = undefined) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (let i = 0; i < this.#list.length; i++) Reflect.apply(callback, thisArg, [this.#list[i][1], this.#list[i][0], this]);
    }
    *entries() { for (let i = 0; i < this.#list.length; i++) yield [this.#list[i][0], this.#list[i][1]]; }
    *keys() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][0]; }
    *values() { for (let i = 0; i < this.#list.length; i++) yield this.#list[i][1]; }
    toString() { return $.formEncode(this.#list); }
    static {
      paramsReset = (p, query) => { p.#list = $.formDecode(query); };
      paramsAttach = (p, owner) => { p.#owner = owner; };
      isParams = (v) => v !== null && typeof v === 'object' && #list in v;
      paramsText = (p) => $.formEncode(p.#list);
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
  let blobBytes, blobType, isBlob, holdOf;
  class URL {
    #p;
    #params = null;
    constructor(url, base = undefined) {
      url = usv(url);
      const p = $.urlParse(url, base === undefined ? undefined : usv(base));
      if (p === null) throw new TypeError(`'${url}' is not a valid URL`);
      this.#p = p;
    }
    static canParse(url, base = undefined) { return $.urlParse(usv(url), base === undefined ? undefined : usv(base)) !== null; }
    static parse(url, base = undefined) {
      url = usv(url);
      base = base === undefined ? undefined : usv(base);
      return URL.canParse(url, base) ? new URL(url, base) : null;
    }
    static createObjectURL(blob) {
      if (!isBlob(blob)) throw new TypeError('The argument is not a Blob');
      return $.blob('create', exact(blobBytes(blob)), blobType(blob));
    }
    static revokeObjectURL(url) { $.blob('revoke', usv(url)); }
    #set(p) {
      this.#p = p;
      if (this.#params) paramsReset(this.#params, p[SEARCH].slice(1));
    }
    get href() { return this.#p[HREF]; }
    set href(v) {
      v = usv(v);
      const p = $.urlParse(v);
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

  // The URL Pattern Standard: `url_pattern.rs` has the parser and the match.
  const PATTERN_PARTS = ['protocol', 'username', 'password', 'hostname', 'port', 'pathname', 'search', 'hash'];
  // A `URLPatternInput` as an array for Rust: a string, or the nine members of a `URLPatternInit`. The second item is
  // the value for `inputs` of the result.
  const patternInput = (v) => {
    if (v !== null && v !== undefined && typeof v !== 'object' && typeof v !== 'function') { v = usv(v); return [v, v]; }
    const parts = [], shown = {};
    for (const key of ['baseURL', 'hash', 'hostname', 'password', 'pathname', 'port', 'protocol', 'search', 'username']) {
      let text = member(v, key);
      if (text !== undefined) text = shown[key] = usv(text);
      parts[key === 'baseURL' ? 8 : PATTERN_PARTS.indexOf(key)] = text;
    }
    return [parts, shown];
  };
  class URLPattern {
    #p;
    constructor(input = undefined, base = undefined, options = undefined) {
      const [given] = patternInput(input), count = arguments.length;
      // With two arguments, the second one is the base URL or the options.
      if (count === 2 && (base === undefined || base === null || typeof base === 'object' || typeof base === 'function')) { options = base; base = undefined; } else if (count > 1) base = usv(base);
      this.#p = $.urlPattern(given, base, !!member(options, 'ignoreCase'));
    }
    #match(input, base) {
      const [given, shown] = patternInput(input);
      if (base !== undefined) base = usv(base);
      return [$.urlPatternExec(this.#p[0], given, base), base === undefined ? [shown] : [shown, base]];
    }
    test(input = undefined, baseURL = undefined) { return this.#match(input, baseURL)[0] !== null; }
    exec(input = undefined, baseURL = undefined) {
      const [found, inputs] = this.#match(input, baseURL);
      if (found === null) return null;
      const result = {};
      // The order of the members of a dictionary.
      for (const part of ['hash', 'hostname', 'inputs', 'password', 'pathname', 'port', 'protocol', 'search', 'username']) {
        if (part === 'inputs') { result.inputs = inputs; continue; }
        const list = found[PATTERN_PARTS.indexOf(part)], groups = {};
        for (let j = 1; j < list.length; j += 2) Object.defineProperty(groups, list[j], { __proto__: null, value: list[j + 1], writable: true, enumerable: true, configurable: true });
        result[part] = { groups, input: list[0] };
      }
      return result;
    }
    get hasRegExpGroups() { return this.#p[9]; }
    static {
      PATTERN_PARTS.forEach((part, i) => Object.defineProperty(URLPattern.prototype, part, { get() { return this.#p[i + 1]; }, enumerable: true, configurable: true }));
    }
  }
  tag(URLPattern, 'URLPattern');
  expose('URLPattern', URLPattern);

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
  // The key of the constructions of the bindings: they give the chunks and the type that they converted. A
  // construction can give `shared` instead of the chunks: `[bytes, hold]`, a Uint8Array that no script holds and
  // the object of `$.blobHold` for it (the structured clone).
  const made = {};
  // The conversion of a `BlobPart` (`(BufferSource or Blob or USVString)`) when the iterator gives it.
  const blobPart = (part) => {
    if (part !== null && typeof part === 'object' && (isBuffer(part) || ArrayBuffer.isView(part) || isBlob(part))) return part;
    return usv(part);
  };
  // The parts of a sequence of a script, converted. `blobBytes` gives their bytes after the conversion of the options.
  const blobParts = (parts) => seq(parts, blobPart);
  const partBytes = (parts) => parts.map((part) => (typeof part === 'string' ? utf8(part) : isBlob(part) ? blobBytes(part) : copyBytes(part)));
  // The members of a `BlobPropertyBag` of a script. The result is the type.
  const blobOptions = (options) => {
    const endings = member(options, 'endings');
    if (endings !== undefined) oneOf(endings, ['transparent', 'native'], 'endings');
    const type = member(options, 'type');
    return type === undefined ? '' : str(type);
  };
  class Blob {
    #bytes;
    #type;
    #hold;
    constructor(parts = undefined, options) {
      let chunks, type, shared;
      if (parts === made) [chunks, type, shared] = options;
      else {
        const list = parts === undefined ? [] : blobParts(parts);
        type = blobOptions(options);
        chunks = partBytes(list);
      }
      if (shared) {
        this.#bytes = shared[0];
        this.#hold = shared[1];
      } else {
        let size = 0;
        for (const c of chunks) size += c.length;
        this.#hold = holdBytes(size);
        this.#bytes = concat(chunks);
      }
      this.#type = /[^\x20-\x7E]/.test(type) ? '' : lower(type);
    }
    get size() { return this.#bytes.length; }
    get type() { return this.#type; }
    slice(start = undefined, end, contentType) {
      start = start === undefined ? 0 : num(start);
      end = end === undefined ? this.#bytes.length : num(end);
      const type = contentType === undefined ? '' : str(contentType);
      return makeBlob([this.#bytes.slice(start, end)], type);
    }
    text() { return Promise.resolve(utf8Text(this.#bytes)); }
    arrayBuffer() { return Promise.resolve(this.#bytes.slice().buffer); }
    bytes() { return Promise.resolve(this.#bytes.slice()); }
    // A byte stream of Uint8Array chunks: a BYOB reader can read it.
    stream() { return S.streams.fromBytes(this.#bytes); }
    static #is(v) { return v !== null && typeof v === 'object' && #bytes in v; }
    static {
      blobBytes = (b) => b.#bytes;
      blobType = (b) => b.#type;
      isBlob = (v) => Blob.#is(v);
      holdOf = (b) => b.#hold;
    }
  }
  tag(Blob, 'Blob');
  let isFile, fileTime, fileName;
  class File extends Blob {
    #name;
    #lastModified;
    constructor(bits, name, options = undefined) {
      let chunks, fileName, type, time, shared;
      if (bits === made) [chunks, fileName, type, time, shared] = name;
      else {
        if (arguments.length < 2) throw new TypeError('A File needs its parts and its name');
        const list = blobParts(bits);
        fileName = usv(name);
        type = blobOptions(options);
        const t = member(options, 'lastModified');
        time = t === undefined ? Date.now() : num(t);
        chunks = partBytes(list);
      }
      super(made, [chunks, type, shared]);
      this.#name = fileName;
      this.#lastModified = Number.isFinite(time) ? Math.trunc(time) : 0;
    }
    get name() { return this.#name; }
    get lastModified() { return this.#lastModified; }
    get lastModifiedDate() { return new Date(this.#lastModified); }
    get webkitRelativePath() { return ''; }
    static {
      isFile = (v) => v !== null && typeof v === 'object' && #name in v;
      fileTime = (f) => f.#lastModified;
      fileName = (f) => f.#name;
    }
  }
  // A Blob or a File of the bindings: the chunks are Uint8Array objects that no other object uses.
  const makeBlob = (chunks, type) => new Blob(made, [chunks, type]);
  const makeFile = (chunks, name, type, time) => new File(made, [chunks, name, type, time === undefined ? Date.now() : time]);
  // `canvas.js` makes the Blob of `toBlob` with it.
  S.makeBlob = makeBlob;
  // The structured clone (`serialize` and `deserialize` of `prelude.js`). The state comes from the private names,
  // so an object with the members of a Blob is not a Blob. A Blob of another realm of the heap (a frame with the
  // same origin) has the brand of its own realm: Rust asks that realm (`$.realmBlob`, `hooks.blobParts`).
  const cloneParts = (v) => (isBlob(v) ? [blobBytes(v), holdOf(v), blobType(v), isFile(v) ? fileName(v) : null, isFile(v) ? fileTime(v) : 0] : null);
  hooks.blobParts = cloneParts;
  S.blobs.parts = (v) => (isBlob(v) ? cloneParts(v) : $.realmBlob(v));
  // The text of a Blob, or `null` for another value, and a Blob with a text.
  S.blobs.read = (v) => { const p = S.blobs.parts(v); return p === null ? null : utf8Text(p[0]); };
  S.blobs.ofText = (text, type) => makeBlob([utf8(text)], type);
  S.blobs.make = (bytes, hold, type, name, time) => {
    const shared = [bytes, hold === undefined ? holdBytes(bytes.length) : hold];
    return name === null ? new Blob(made, [null, type, shared]) : new File(made, [null, name, type, time, shared]);
  };
  tag(File, 'File');
  // The list of the files of a file control or of a drag. The files are `File` objects of the bindings.
  let filesOf;
  class FileList {
    #items;
    constructor(key, items) {
      if (key !== made) throw new TypeError('Illegal constructor');
      this.#items = items;
      for (let i = 0; i < items.length; i++) Object.defineProperty(this, i, { value: items[i], enumerable: true, configurable: true });
    }
    get length() { return this.#items.length; }
    item(i) { return this.#items[num(i) >>> 0] ?? null; }
    static { filesOf = (v) => (v !== null && typeof v === 'object' && #items in v ? v.#items : null); }
  }
  Object.defineProperty(FileList.prototype, Symbol.iterator, { value: Array.prototype.values, writable: true, configurable: true });
  tag(FileList, 'FileList');
  expose('FileList', FileList);
  S.blobs.files = filesOf;
  S.blobs.list = (items) => (items.every(isFile) ? new FileList(made, items) : null);
  S.files = {
    of: filesOf,
    list: (items) => new FileList(made, items),
    // A file of the host: the buffer has its bytes, and no script holds it.
    fromHost: (name, type, time, buffer) => new File(made, [null, name, type, time, [new U8(buffer), holdBytes(buffer.byteLength)]]),
    // The files as `$.setFiles` reads them.
    native: (items) => items.map((f) => [f, fileName(f), blobType(f), exact(blobBytes(f))]),
  };
  expose('Blob', Blob);
  expose('File', File);

  // ---- ProgressEvent and FileReader ----

  class ProgressEvent extends Event {
    #f;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), eventInit(init));
      const lengthComputable = member(init, 'lengthComputable'), loaded = member(init, 'loaded'), total = member(init, 'total');
      this.#f = { lengthComputable: Boolean(lengthComputable), loaded: loaded === undefined ? 0 : num(loaded) || 0, total: total === undefined ? 0 : num(total) || 0 };
    }
    get lengthComputable() { return this.#f.lengthComputable; }
    get loaded() { return this.#f.loaded; }
    get total() { return this.#f.total; }
  }
  tag(ProgressEvent, 'ProgressEvent');
  expose('ProgressEvent', ProgressEvent);
  const progress = (target, type, loaded, total) => dispatch.call(target, new ProgressEvent(type, { __proto__: null, lengthComputable: total > 0, loaded, total }));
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
    readAsText(blob, encoding = undefined) {
      if (!isBlob(blob)) throw new TypeError('The argument is not a Blob');
      const label = encoding === undefined ? undefined : str(encoding);
      this.#read(blob, (bytes) => {
        const fromType = ($.mime(blobType(blob)) || [])[1];
        const name = (label !== undefined && $.decoderName(label)) || (fromType && $.decoderName(fromType)) || 'utf-8';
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
  handlers(FileReader.prototype, ['loadstart', 'progress', 'load', 'abort', 'error', 'loadend']);
  tag(FileReader, 'FileReader');
  expose('FileReader', FileReader);

  // ---- TextEncoder and TextDecoder ----

  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(input = '') { return utf8(usv(input)); }
    encodeInto(source, destination) {
      source = str(source);
      if (!ArrayBuffer.isView(destination) || S.typedArrayName(destination) !== 'Uint8Array') throw new TypeError('The destination is not a Uint8Array');
      // A script can give the array its own `length` or `set`.
      const room = S.viewParts(destination)[4];
      let read = 0, written = 0;
      // One code point at a time: a code point that does not fit is not written in part.
      for (const ch of source) {
        const bytes = utf8(ch.toWellFormed());
        if (written + bytes.length > room) break;
        U8.prototype.set.call(destination, bytes, written);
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
    // The decoder of Rust. It keeps the bytes of a character that is not complete.
    #state;
    constructor(label = undefined, options) {
      label = label === undefined ? 'utf-8' : str(label);
      const fatal = Boolean(member(options, 'fatal'));
      const ignoreBOM = Boolean(member(options, 'ignoreBOM'));
      const state = $.textDecoder(label);
      if (state === null) throw new RangeError(`The encoding '${label}' is not supported`);
      this.#state = state;
      this.#name = $.encodingName(label);
      this.#fatal = fatal;
      this.#ignoreBOM = ignoreBOM;
    }
    get encoding() { return this.#name; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#ignoreBOM; }
    decode(input = undefined, options) {
      // Web IDL converts the two arguments before the steps copy the bytes.
      if (input !== undefined && !isBuffer(input) && !ArrayBuffer.isView(input)) throw new TypeError('The input is not a buffer or a view');
      const stream = Boolean(member(options, 'stream'));
      const state = this.#state;
      const bytes = input === undefined ? new ArrayBuffer(0) : S.copyBuffer(input);
      const text = $.textDecoderRun(state, bytes, stream, this.#fatal, this.#ignoreBOM);
      if (text === null) throw new TypeError('The bytes are not valid for the encoding');
      return text;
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
    return makeFile([blobBytes(value)], fileName === undefined ? 'blob' : usv(fileName), blobType(value), isFile(value) ? fileTime(value) : undefined);
  };
  class FormData {
    #list = [];
    constructor(form = undefined, submitter) {
      if (form === undefined) return;
      if (!isNode(form) || !$.isHtml(form, 'form')) throw new TypeError('The argument is not a form');
      if (submitter === undefined) submitter = null;
      S.checkSubmitter(form, submitter);
      const data = constructList(form, submitter, 0, 0);
      if (data === null) fail('InvalidStateError', 'The form constructs its entry list now');
      // A copy: the object of the event stays with its listeners.
      this.#list = formList(data).map((e) => [e[0], e[1]]);
    }
    append(name, value, fileName = undefined) { this.#list.push([usv(name), entryValue(value, fileName)]); }
    delete(name) { name = usv(name); this.#list = this.#list.filter((e) => e[0] !== name); }
    get(name) { name = usv(name); const e = this.#list.find((e) => e[0] === name); return e ? e[1] : null; }
    getAll(name) { name = usv(name); return this.#list.filter((e) => e[0] === name).map((e) => e[1]); }
    has(name) { name = usv(name); return this.#list.some((e) => e[0] === name); }
    set(name, value, fileName = undefined) {
      name = usv(name);
      const entry = [name, entryValue(value, fileName)];
      const at = this.#list.findIndex((e) => e[0] === name);
      if (at < 0) this.#list.push(entry);
      else {
        this.#list[at] = entry;
        this.#list = this.#list.filter((e, i) => i <= at || e[0] !== name);
      }
    }
    forEach(callback, thisArg = undefined) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (let i = 0; i < this.#list.length; i++) Reflect.apply(callback, thisArg, [this.#list[i][1], this.#list[i][0], this]);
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
  const nativeEntries = (data) => formList(data).map(([name, value]) => (typeof value === 'string' ? [name, value] : [name, fileName(value), blobType(value), exact(blobBytes(value))]));
  // For `ElementInternals.setFormValue` (`custom.js`): the entries of a FormData, and the entry of a File.
  S.isFile = (v) => isFile(v);
  S.isFormData = (v) => isFormData(v);
  S.formDataEntries = nativeEntries;
  S.fileEntry = (name, file) => [name, fileName(file), blobType(file), exact(blobBytes(file))];
  const formDataFrom = (entries) => {
    const data = new FormData();
    for (const e of entries) formList(data).push(e.length === 2 ? e : [e[0], makeFile([copyBytes(e[3])], e[1], e[2])]);
    return data;
  };

  // ---- FormDataEvent ----

  // HTML Standard, "constructing the entry list": the FormData after the listeners of `formdata`, or null if the form
  // constructs a list already.
  let constructList;
  if (dom) {
    class FormDataEvent extends Event {
      #data;
      constructor(type, init) {
        const t = eventType(arguments.length, type);
        if (arguments.length < 2) throw new TypeError('The constructor needs 2 arguments');
        const base = eventInit(init), data = member(init, 'formData');
        if (!isFormData(data)) throw new TypeError("The member 'formData' is not a FormData");
        super(t, base);
        this.#data = data;
      }
      get formData() { return this.#data; }
    }
    S.exposeEvents({ FormDataEvent });
    constructList = (form, submitter, x, y) => {
      const entries = $.formEntries(form, submitter, x, y);
      if (entries === null) return null;
      const data = formDataFrom(entries);
      try {
        dispatch.call(form, new FormDataEvent('formdata', { __proto__: null, bubbles: true, formData: data }));
      } finally {
        $.formEntriesDone(form);
      }
      return data;
    };
    let lastList = null;
    // For the submission (`Page::submit_now`). Rust reads the bytes of a File from the heap.
    hooks.formEntries = (form, submitter, x, y) => {
      const data = constructList(form, submitter, x, y);
      lastList = data;
      return data === null ? null : nativeEntries(data).map((e, i) => (e.length === 2 ? e : [...e, formList(data)[i][1]]));
    };
    // The form of the last call navigates this document: `NavigateEvent.formData` gives its list (`navigation.js`). The
    // form that waited before it sends nothing.
    hooks.formSent = () => { S.sentForm = lastList; };
  }

  // ---- Headers ----

  // The conversion of a `ByteString`: ToString, and each code unit is at most 0xFF.
  const byteString = (v) => {
    const t = str(v);
    if (/[^\x00-\xFF]/.test(t)) throw new TypeError('The text has a character above U+00FF');
    return t;
  };
  // The steps check a name and a value of a header after the conversion of each argument.
  const headerValue = (value) => {
    const v = $.http('headerValue', value);
    if (v === null) throw new TypeError('The value of the header is not valid');
    return v;
  };
  const headerName = (name) => {
    if (!$.http('headerName', name)) throw new TypeError(`'${name}' is not a name of a header`);
    return name;
  };
  const findHeader = (list, name) => {
    name = lower(name);
    const values = list.filter((h) => lower(h[0]) === name).map((h) => h[1]);
    return values.length ? values.join(', ') : null;
  };
  // `HeadersInit` of a script: the union of a sequence of pairs and a record, as a list of pairs of strings.
  const headersInit = (init) => {
    if (init === null || (typeof init !== 'object' && typeof init !== 'function')) throw new TypeError('The headers are a sequence or a record');
    const list = $.sequence(init, 'strings');
    return list !== null ? list : record(init, 'string');
  };
  let headerList, headersWith;
  class Headers {
    #list = [];
    // `none`, `request`, `request-no-cors`, `response`, or `immutable`.
    #guard = 'none';
    constructor(init = undefined) {
      if (init !== undefined) this.#fill(headersInit(init));
    }
    // `pairs` is a list of the bindings (`headersInit`).
    #fill(pairs) {
      for (const pair of pairs) {
        if (pair.length !== 2) throw new TypeError('Each header must have a name and a value');
        this.append(pair[0], pair[1]);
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
      [name, value] = [byteString(name), byteString(value)];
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
      name = headerName(byteString(name));
      if (!this.#permits(name, '')) return;
      const n = lower(name);
      this.#list = this.#list.filter((h) => lower(h[0]) !== n);
    }
    get(name) { return findHeader(this.#list, headerName(byteString(name))); }
    getSetCookie() { return this.#list.filter((h) => lower(h[0]) === 'set-cookie').map((h) => h[1]); }
    has(name) { const n = lower(headerName(byteString(name))); return this.#list.some((h) => lower(h[0]) === n); }
    set(name, value) {
      [name, value] = [byteString(name), byteString(value)];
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
    forEach(callback, thisArg = undefined) {
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const [name, value] of this.#sorted()) Reflect.apply(callback, thisArg, [value, name, this]);
    }
    *entries() { yield* this.#sorted(); }
    *keys() { for (const h of this.#sorted()) yield h[0]; }
    *values() { for (const h of this.#sorted()) yield h[1]; }
    static {
      headerList = (h) => h.#list;
      // `list` is a list of pairs of the bindings, or `undefined`.
      headersWith = (list, guard) => {
        const h = new Headers();
        h.#guard = guard === 'immutable' ? 'none' : guard;
        if (list !== undefined) { if (guard === 'immutable') h.#list = list.map((x) => [x[0], x[1]]); else h.#fill(list); }
        h.#guard = guard;
        return h;
      };
    }
  }
  Object.defineProperty(Headers.prototype, Symbol.iterator, { value: Headers.prototype.entries, writable: true, configurable: true });
  tag(Headers, 'Headers');
  expose('Headers', Headers);

  // ---- Bodies ----

  // The conversion of a `BodyInit` of a script: the object of an interface that a body takes, or a string.
  const bodyInit = (value) => {
    if (value !== null && (typeof value === 'object' || typeof value === 'function')) {
      if (isBlob(value) || isParams(value) || isFormData(value) || isBuffer(value) || ArrayBuffer.isView(value) || S.streams.isReadable(value)) return value;
      if (Object.prototype.toString.call(value) === '[object ReadableStream]') return value;
    }
    return usv(value);
  };
  // The bytes and the content type of a body value that `bodyInit` converted.
  const extractBody = (value) => {
    if (typeof value === 'string') return [utf8(usv(value)), 'text/plain;charset=UTF-8'];
    if (isBlob(value)) return [blobBytes(value), blobType(value) || null];
    if (isParams(value)) return [utf8(paramsText(value)), 'application/x-www-form-urlencoded;charset=UTF-8'];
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
      // The body of a response that the network still sends: the stream gives its parts when they come.
      if (!body.used && wait && body.next !== undefined) body.stream = S.streams.fromParts(body.next, body.stop);
      else body.stream = body.used ? S.streams.used() : S.streams.fromBytes(wait ? () => wait.then(() => body.bytes || new U8(0)) : body.bytes);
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
      // Fetch Standard: the `boundary` parameter of the MIME type.
      const entries = mime[4] !== null && $.multipartDecode(exact(bytes), mime[4]);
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
      blob: { value() { return read(this, (bytes, type) => makeBlob([bytes], type === null ? '' : ($.mime(type) || ['', '', ''])[2])); }, writable: true, enumerable: true, configurable: true },
      formData: { value() { return read(this, bodyAsFormData); }, writable: true, enumerable: true, configurable: true },
      json: { value() { return read(this, (bytes) => JSON.parse(utf8Text(bytes))); }, writable: true, enumerable: true, configurable: true },
      text: { value() { return read(this, (bytes) => utf8Text(bytes)); }, writable: true, enumerable: true, configurable: true },
      bodyUsed: { get() { return bodyUsed(state(this).body); }, enumerable: true, configurable: true },
      // The stream gets the bytes when the network sent them all: a script does not get a part before that.
      body: { get() { return bodyStream(state(this).body); }, enumerable: true, configurable: true },
    });
  };
  // An enumeration value of a script.
  const oneOf = (value, list, what) => {
    value = str(value);
    if (!list.includes(value)) throw new TypeError(`'${value}' is not a value of ${what}`);
    return value;
  };

  // ---- Request ----

  // The members of a `RequestInit` of a script, converted, in the order of Web IDL.
  const requestInit = (init) => {
    const r = { __proto__: null };
    let v = member(init, 'body');
    r.body = v === undefined || v === null ? v : bodyInit(v);
    v = member(init, 'cache');
    if (v !== undefined) r.cache = oneOf(v, ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached'], 'cache');
    v = member(init, 'credentials');
    if (v !== undefined) r.credentials = oneOf(v, ['omit', 'same-origin', 'include'], 'credentials');
    v = member(init, 'duplex');
    if (v !== undefined) oneOf(v, ['half'], 'duplex');
    v = member(init, 'headers');
    if (v !== undefined) r.headers = headersInit(v);
    v = member(init, 'integrity');
    if (v !== undefined) r.integrity = str(v);
    v = member(init, 'keepalive');
    if (v !== undefined) r.keepalive = Boolean(v);
    v = member(init, 'method');
    if (v !== undefined) r.method = str(v);
    v = member(init, 'mode');
    if (v !== undefined) r.mode = oneOf(v, ['same-origin', 'no-cors', 'cors'], 'mode');
    v = member(init, 'priority');
    if (v !== undefined) oneOf(v, ['high', 'low', 'auto'], 'priority');
    v = member(init, 'redirect');
    if (v !== undefined) r.redirect = oneOf(v, ['follow', 'error', 'manual'], 'redirect');
    v = member(init, 'referrer');
    if (v !== undefined) r.referrer = usv(v);
    v = member(init, 'referrerPolicy');
    if (v !== undefined) r.referrerPolicy = oneOf(v, ['', 'no-referrer', 'no-referrer-when-downgrade', 'same-origin', 'origin', 'strict-origin', 'origin-when-cross-origin', 'strict-origin-when-cross-origin', 'unsafe-url'], 'referrerPolicy');
    r.signal = member(init, 'signal');
    v = member(init, 'window');
    if (v !== undefined && v !== null) throw new TypeError('The window of a request must be null');
    return r;
  };
  let requestState;
  class Request {
    #s;
    constructor(input, init = undefined) {
      if (!Request.#is(input)) input = usv(input);
      init = requestInit(init);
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
        const r = init.referrer;
        if (r === '') s.referrer = '';
        else {
          const u = resolveUrl(r);
          if (u === null) throw new TypeError('The referrer is not a valid URL');
          const d = documentParts();
          s.referrer = d && u[ORIGIN] === d[ORIGIN] ? u[HREF] : 'client';
        }
      }
      if (init.referrerPolicy !== undefined) s.referrerPolicy = init.referrerPolicy;
      if (init.mode !== undefined) s.mode = init.mode;
      if (init.credentials !== undefined) s.credentials = init.credentials;
      if (init.cache !== undefined) s.cache = init.cache;
      if (init.redirect !== undefined) s.redirect = init.redirect;
      if (init.integrity !== undefined) s.integrity = init.integrity;
      if (init.keepalive !== undefined) s.keepalive = init.keepalive;
      if (init.method !== undefined) {
        const m = $.http('method', init.method);
        if (m === null || m === false) throw new TypeError(`'${init.method}' is not a method that a request can have`);
        s.method = m;
      }
      if (s.cache === 'only-if-cached' && s.mode !== 'same-origin') throw new TypeError('The cache mode only-if-cached needs the mode same-origin');
      if (s.mode === 'no-cors' && !$.http('safelistedMethod', s.method)) throw new TypeError(`The method ${s.method} needs the mode cors`);
      let signal = inherited ? inherited.signal : null;
      if (init.signal !== undefined) {
        if (init.signal !== null && !isSignal(init.signal)) throw new TypeError('The signal is not an AbortSignal');
        signal = init.signal;
      }
      // The signal of the request follows the signal of the init. `AbortSignal.any` would convert a list of the bindings.
      const controller = new win.AbortController();
      if (signal) {
        if (isAborted(signal)) controller.abort(reasonOf(signal));
        else follow(signal, () => controller.abort(reasonOf(signal)));
      }
      s.signal = controller.signal;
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
      return new Request(this, { __proto__: null, body: this.#s.body.bytes === null ? undefined : this.#s.body.bytes });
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

  // The state of a response from a body and a `ResponseInit` of a script. `json` is true for `Response.json`:
  // the body is JSON text.
  const responseFrom = (body, init, json) => {
    if (body !== null && body !== undefined) body = bodyInit(body);
    const h = member(init, 'headers');
    const pairs = h === undefined ? undefined : headersInit(h);
    const code = member(init, 'status');
    const status = code === undefined ? 200 : num(code) | 0;
    const text = member(init, 'statusText');
    const statusText = text === undefined ? '' : str(text);
    if (status < 200 || status > 599) throw new RangeError(`The status ${status} is not from 200 to 599`);
    if (/[^\t\x20-\x7E\x80-\xFF]/.test(statusText)) throw new TypeError('The status text is not valid');
    const headers = headersWith(pairs, 'response');
    let bytes = null, stream;
    if (body !== null && body !== undefined) {
      if ($.http('nullBody', status)) throw new TypeError(`A response with the status ${status} cannot have a body`);
      if (S.streams.isReadable(body)) {
        if (S.streams.unusable(body)) throw new TypeError('The stream has a reader, or a script read from it');
        stream = body;
      } else {
        const [b, type] = extractBody(body);
        bytes = b;
        const contentType = json ? 'application/json' : type;
        if (contentType !== null && !headers.has('Content-Type')) headers.append('Content-Type', contentType);
      }
    }
    return { type: 'default', url: '', redirected: false, status, statusText, headers, body: { bytes, used: false, wait: null, stream } };
  };
  let makeResponse, responseState;
  class Response {
    #s;
    constructor(body = null, init) {
      this.#s = responseFrom(body, init, false);
    }
    static error() { return makeResponse({ type: 'error', status: 0 }); }
    static redirect(url, status = 302) {
      url = usv(url);
      status = num(status) | 0;
      const u = resolveUrl(url);
      if (u === null) throw new TypeError(`'${url}' is not a valid URL`);
      if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError(`The status ${status} is not a redirect status`);
      return makeResponse({ status, headers: [['Location', u[HREF]]] });
    }
    static json(data, init = undefined) {
      const text = JSON.stringify(data);
      if (text === undefined) throw new TypeError('The value has no JSON text');
      const r = new Response();
      r.#s = responseFrom(text, init, true);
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
      // The two responses read the parts of a body that the network still sends from one stream.
      if (s.body.wait && s.body.next !== undefined) bodyStream(s.body);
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
      // The bytes of the module of `WebAssembly.compileStreaming` and `instantiateStreaming` (WebAssembly Web API,
      // section 5). `source` is the argument of the script: a response, or a promise for one. The check of the type reads
      // the header, not the MIME type: a parameter is an error.
      hooks.wasmSource = (source) => new Promise((resolve) => { resolve(source); }).then((r) => {
        if (r === null || typeof r !== 'object' || !(#s in r)) throw new TypeError('The source of a WebAssembly module is not a Response');
        const { type, status, headers, body } = r.#s, list = headerList(headers);
        if (type === 'opaque' || type === 'opaqueredirect' || type === 'error') throw new TypeError('The response is not readable: its server does not permit it with CORS');
        if (status < 200 || status > 299) throw new TypeError(`The response has the status ${status}`);
        const mime = findHeader(list, 'content-type');
        if (mime === null || lower(S.trimHttp(mime)) !== 'application/wasm') throw new TypeError("The response does not have the MIME type 'application/wasm'");
        return readBody(body, list, (bytes) => bytes);
      });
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
        return $.moduleResolve(str(specifier), url);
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
  // `keep`: false, true for a `keepalive` request, or the body of the `keepalive` request after this preflight.
  // `kept`: for a `keepalive` request, the state of the fetch: the page goes on with it when the document went
  // away (`keepalive.rs`).
  // `more`: `[policy, mode, destination, chain, cache, stream, worker, timing]` for `$.netStart`.
  const exchange = (sync, method, url, headers, bytes, credentials, referrer, on, keep = false, kept = null, more = null) => {
    const body = bytes && bytes.length ? exact(bytes) : null;
    const id = sync ? $.netSync(method, url, headers, body, credentials, referrer, keep, kept, more, sync.limit) : $.netStart(method, url, headers, body, credentials, referrer, keep, kept, more);
    if (id === -1) {
      on('error', 'The keepalive requests of the document that are not complete have more than 64 KiB of bodies', 'keepalive');
      return () => {};
    }
    if (id === -2) {
      on('error', 'The page has no memory for the body of the request', 'memory');
      return () => {};
    }
    if (id === -3 || id === -4) {
      on('error', id === -3 ? 'The security policies of the page do not permit the request' : 'The page has too many open connections', 'refused');
      return () => {};
    }
    let open = true;
    const handler = (kind, a, b, c) => {
      if (!open) return;
      if (kind !== 'response' && kind !== 'data') { open = false; exchanges.delete(id); }
      on(kind, a, b, c);
    };
    if (sync) {
      // The request is at its end, or `document.open()` took it away.
      if (typeof id === 'object') for (const event of id) handler(...event);
      open = false;
      return () => {};
    }
    const cancel = () => {
      if (!open) return;
      open = false;
      exchanges.delete(id);
      $.netCancel(id);
    };
    exchanges.set(id, handler);
    // The bytes of the body that the network sent until now (an ArrayBuffer), or `null`: then the next
    // bytes come as the event `data`.
    cancel.pull = () => (open ? $.netPull(id) : null);
    return cancel;
  };

  const blocked = (url, origin, reason) => $.log('error', `The request to '${url}' from the origin '${origin}' is blocked by the CORS rules: ${reason}`);
  // "Get, decode, and split" of the Fetch Standard removes the HTTP tab or space.
  const splitList = (value) => (value === null ? [] : value.split(',').map(trimHttp).filter((v) => v !== ''));
  const withoutFragment = (url) => { const at = url.indexOf('#'); return at < 0 ? url : url.slice(0, at); };

  // Runs the fetch algorithm of the Fetch Standard (sections 4.1 to 4.4, and the CORS protocol of section 3.2) for one
  // request. `req` has `method`, `url`, `headers`, `bytes`, `mode`, `credentials`, `redirect`, `referrer`, and
  // `keepalive` (optional). `stream` (optional): true for the connection of an `EventSource`. It gets no CORS
  // preflight: only the page adds its headers. An error of the network then has the kind `connection`.
  // `cb.response` gets also `pull`: a function that gives the bytes of the body that the network sent until now
  // (a Uint8Array), or `null`; after `null`, `cb.data(bytes)` gets the next bytes one time, if `cb` has it. After
  // a call of `pull`, `cb.done` gets only the bytes that `pull` and `cb.data` did not give. An opaque response
  // and a response with integrity metadata give no part.
  // `cb.response(info, raw, pull)` gets the filtered response: `type`, `status`, `headers`, `url`, `redirected`. `raw` has
  // the `status`, the `headers`, and the `url` of the response without the filter: only the page reads it, for
  // the script of a worker. `cb.done(bytes)` gets the body (`null` for an opaque response; with `req.script`, the
  // page gets the body of an opaque response also, to run it). `cb.fail(kind, message)` gets a network error;
  // `kind` is `network`, `timeout`, `refused` (the policies of the page), or `keepalive` (the bodies of the `keepalive` requests of the document are over
  // their limit; the page calls `cb.fail` before `fetching` returns). The result is a function that stops the
  // request without a call of `cb`.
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
    // The response is an opaque redirect.
    let manual = false;
    // `basic`, `cors`, or `opaque`. It does not go back to `basic`.
    let tainting = 'basic';
    // True after a redirect from another origin to a third one: the `Origin` header is then `null`.
    let taintedOrigin = false;
    // The record of the fetch for the performance timeline (`resource_timing.rs`), or 0.
    const timing = $.timingStart(req.url, req.initiator === undefined ? 'other' : req.initiator, req.mode === 'cors' ? req.credentials === 'include' : null);
    const ended = (failed) => { if (timing !== 0) $.timingEnd(timing, failed); };
    // The result of a request that ends before the network gets it. With `req.later`, it comes in a task of its own: a
    // script can add its listeners after `send()`.
    let starting = req.later === true;
    const inTask = (step) => {
      if (!starting) return false;
      soon(() => { if (!finished) step(); });
      return true;
    };
    // The URL and the origin of the last CORS request with a preflight, or null. A network error clears the entries
    // of the CORS-preflight cache for them (Fetch Standard, "clear cache entries").
    let preflighted = null;
    const failWith = (message, kind = 'network') => {
      if (finished || inTask(() => failWith(message, kind))) return;
      finished = true;
      if (preflighted !== null) $.preflightClear(preflighted[0], preflighted[1]);
      ended(true);
      stop();
      cb.fail(kind, message);
    };
    const include = req.credentials === 'include';
    const policy = req.referrerPolicy === undefined ? '' : req.referrerPolicy;
    // The destination of the request (`worker` or `script`), and the URLs of the requests before a redirect:
    // Rust calculates the `Sec-Fetch-*` headers from them.
    const dest = req.dest === undefined ? '' : req.dest;
    const chain = [];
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
        give({ type, status: 0, headers: [], url: '', redirected: false }, { status, headers: responseHeaders, url: withoutFragment(url) });
        return;
      }
      give({ type, status, headers: list, url: withoutFragment(url), redirected }, { status, headers: responseHeaders, url: withoutFragment(url) });
    };
    // With integrity metadata, the response waits for the check of its body (Fetch Standard, "main fetch"):
    // a script gets no status and no header of a body that fails the check.
    const integrity = req.integrity === undefined ? '' : req.integrity;
    let held = null;
    const pull = () => {
      if (finished || tainting === 'opaque' || integrity !== '' || stop.pull === undefined) return null;
      const buffer = stop.pull();
      return buffer === null ? null : new U8(buffer);
    };
    const give = (info, raw) => {
      if (integrity === '') cb.response(info, raw, pull);
      else held = [info, raw];
    };
    const finish = (buffer) => {
      if (finished) return;
      if (integrity !== '') {
        // An opaque response and a response without a body have no bytes for the check.
        if (tainting === 'opaque' || buffer === null || held === null || !$.integrity(integrity, buffer)) {
          $.log('error', `The response of '${req.url}' does not have a digest of the integrity metadata '${integrity}'`);
          return failWith('The integrity check failed');
        }
        cb.response(held[0], held[1], pull);
      }
      finished = true;
      ended(manual);
      cb.done((tainting === 'opaque' && req.script !== true) || buffer === null ? null : new U8(buffer));
    };
    // A response that the page makes without the network.
    const local = (status, responseHeaders, url, buffer) => {
      if (inTask(() => local(status, responseHeaders, url, buffer))) return;
      respond('basic', status, responseHeaders, url);
      finish(buffer);
    };

    const step = (asked) => {
      // The Content Security Policy and the rules for mixed content. They can change `http` to `https`.
      const url = $.netCheck(asked, dest, chain.length === 0 ? asked : chain[0], chain.length);
      if (url === null) return failWith(`The security policies of the page do not permit the request to '${req.url}'`, 'refused');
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
      // The state of the fetch for the page (`kept_fetch` in `net.rs`). `unsafe` is the list of the preflight.
      const kept = (preflight, unsafe) => (req.keepalive === true
        ? [preflight, method, headers, bytes && bytes.length ? exact(bytes) : null, req.mode, req.credentials, req.redirect, tainting, taintedOrigin, redirects, unsafe]
        : null);
      const send = () => {
        stop = exchange(sync, method, url, sent, bytes, credentials, req.referrer, (kind, a, b, c) => {
          if (finished) return;
          if (kind === 'error') return failWith(a, b || (req.stream === true ? 'connection' : 'network'));
          if (kind === 'timeout') return failWith('The request did not end in its time limit', 'timeout');
          if (kind === 'done') return finish($.http('nullBody', status) || method === 'HEAD' ? null : a);
          if (kind === 'data') return cb.data === undefined ? undefined : cb.data(new U8(a));
          return onResponse(a, b, c || url);
        }, req.keepalive === true, kept(false, []), [policy, req.mode, dest, chain, req.cache === undefined ? '' : req.cache, req.stream === true, req.worker, timing]);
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
          manual = true;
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
        chain.push(url);
        step(to[HREF]);
      };
      // The CORS-unsafe request header names, for the preflight.
      const unsafe = cors && req.stream !== true ? [...new Set(headers.filter((h) => !$.http('safelistedRequest', h[0], h[1])).map((h) => lower(h[0])))].sort() : [];
      if (!cors || ($.http('safelistedMethod', method) && unsafe.length === 0)) return send();
      preflighted = [url, requestOrigin()];
      // Rust decides if the CORS-preflight cache permits the request without a preflight.
      if ($.preflightCached(url, requestOrigin(), method, unsafe, include)) return send();
      // The CORS-preflight request.
      const preflight = [['Accept', '*/*'], ['Access-Control-Request-Method', method]];
      if (unsafe.length) preflight.push(['Access-Control-Request-Headers', unsafe.join(',')]);
      preflight.push(['Origin', requestOrigin()]);
      let preflightStatus = 0;
      let preflightHeaders = [];
      // The preflight of a `keepalive` request holds the bytes of its body in the limit.
      const keep = req.keepalive === true ? (bytes && bytes.length ? exact(bytes) : true) : false;
      stop = exchange(sync, 'OPTIONS', url, preflight, null, false, req.referrer, (kind, a, b) => {
        if (finished) return;
        if (kind === 'error') return failWith(a, b || 'network');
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
      }, keep, kept(true, unsafe), [policy, 'cors', dest, chain, undefined, undefined, undefined, undefined, include ? 'preflight-include' : 'preflight']);
    };
    step(req.url);
    starting = false;
    return () => {
      if (finished) return;
      finished = true;
      ended(true);
      stop();
    };
  };
  // The functions that the bindings of the workers and of the sockets use (`worker.js`, `scope.js`, `sockets.js`).
  S.net = { fetching, resolveUrl, baseHref, documentParts, utf8, utf8Text, findHeader, exact, copyBytes, isBlob, blobBytes, constants, HREF, PROTOCOL, ORIGIN };

  expose('fetch', (input, init = undefined) => new Promise((resolve, reject) => {
    const s = requestState(new Request(input, init));
    const signal = s.signal;
    if (isAborted(signal)) return reject(reasonOf(signal));
    let response = null;
    let body = null;
    let settle = null;
    // The stream of the body reads the body in parts: `streaming` is true after its first read. `waiting` is the
    // read that waits for the network, `rest` has the last bytes, and `failure` is the error of the request.
    let streaming = false;
    let waiting = null;
    let ended = false;
    let rest = null;
    let failure = null;
    const failed = (error) => {
      failure = error;
      if (waiting) { const w = waiting; waiting = null; w.no(error); }
      if (settle) settle.no(error); else reject(error);
    };
    const stop = fetching({ method: s.method, url: s.url, headers: s.headers, bytes: s.body.bytes, mode: s.mode, credentials: s.credentials, redirect: s.redirect, referrer: s.referrer, referrerPolicy: s.referrerPolicy, keepalive: s.keepalive, integrity: s.integrity, cache: s.cache, initiator: 'fetch' }, null, {
      response(info, raw, pull) {
        response = makeResponse(info);
        body = responseState(response).body;
        // The functions of the body wait for the end of the network.
        body.wait = new Promise((ok, no) => { settle = { ok, no }; });
        body.wait.catch(() => {});
        // The next part of the body for its stream, or `null` at the end.
        body.next = () => {
          streaming = true;
          if (failure !== null) return Promise.reject(failure);
          if (ended) { const last = rest; rest = null; return Promise.resolve(last !== null && last.length ? last : null); }
          const chunk = pull();
          if (chunk !== null) return Promise.resolve(chunk);
          return new Promise((ok, no) => { waiting = { ok, no }; });
        };
        // A cancel of the stream stops the request.
        body.stop = () => { if (!ended && failure === null) { failure = new TypeError('The stream of the body was canceled'); stop(); } };
        resolve(response);
      },
      data(chunk) {
        if (waiting) { const w = waiting; waiting = null; w.ok(chunk); }
      },
      done(bytes) {
        ended = true;
        // After a read of the stream, the stream has the body. Before it, the functions of the body have it.
        if (!streaming) body.bytes = bytes;
        if (waiting) { const w = waiting; waiting = null; w.ok(bytes !== null && bytes.length ? bytes : null); } else rest = bytes;
        body.wait = null;
        settle.ok();
      },
      fail(kind, message) {
        failed(new TypeError(`The request failed: ${message}`));
      },
    });
    follow(signal, () => {
      stop();
      failed(reasonOf(signal));
    });
  }));

  // ---- XMLHttpRequest ----

  class XMLHttpRequestEventTarget extends EventTarget {
    constructor() { if (new.target === XMLHttpRequestEventTarget) throw new TypeError('Illegal constructor'); super(); }
  }
  handlers(XMLHttpRequestEventTarget.prototype, ['loadstart', 'progress', 'abort', 'error', 'load', 'timeout', 'loadend']);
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
    // The parts of the body while the network sends it, or null.
    #parts = null;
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
      this.#parts = null;
      this.#cache = undefined;
      this.#xml = undefined;
    }
    open(method, url, async = true, user = null, password = null) {
      method = str(method);
      url = usv(url);
      async = arguments.length < 3 ? true : Boolean(async);
      user = user === null || user === undefined ? null : usv(user);
      password = password === null || password === undefined ? null : usv(password);
      const m = $.http('method', method);
      if (m === null) fail('SyntaxError', `'${method}' is not a method`);
      if (m === false) fail('SecurityError', `The method ${method} is not permitted`);
      let u = resolveUrl(url);
      if (u === null) fail('SyntaxError', `'${url}' is not a valid URL`);
      if (user !== null) u = $.urlSet(u[HREF], 'username', user);
      if (password !== null) u = $.urlSet(u[HREF], 'password', password);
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
      name = str(name);
      value = str(value);
      if (this.#state !== 1 || this.#sent) fail('InvalidStateError', 'The request is not open');
      const v = $.http('headerValue', value);
      if (!$.http('headerName', name) || v === null) fail('SyntaxError', 'The header is not valid');
      if ($.http('forbiddenRequest', name, v)) return;
      const n = lower(name);
      const old = this.#headers.find((h) => lower(h[0]) === n);
      if (old) old[1] = `${old[1]}, ${v}`;
      else this.#headers.push([name, v]);
    }
    get timeout() { return this.#timeout; }
    set timeout(v) {
      v = num(v) >>> 0;
      if (!this.#async && this.#state !== 0) fail('InvalidAccessError', 'A synchronous request cannot have a time limit');
      this.#timeout = v;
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
      // `(Document or XMLHttpRequestBodyInit)?`: another node converts to a string.
      if (body !== null && body !== undefined && !(isNode(body) && $.kind(body) === 9)) body = bodyInit(body);
      if (this.#state !== 1 || this.#sent) fail('InvalidStateError', 'The request is not open');
      let bytes = null;
      const headers = this.#headers.map((h) => [h[0], h[1]]);
      if (body !== null && body !== undefined && this.#method !== 'GET' && this.#method !== 'HEAD') {
        let type;
        if (isNode(body) && $.kind(body) === 9) {
          // XHR, "send()": the whole document, serialized without "require well-formed", converted, and encoded.
          const [text, html] = $.serializeDocument(body);
          bytes = utf8(text);
          type = html ? 'text/html;charset=UTF-8' : 'application/xml;charset=UTF-8';
        } else {
          [bytes, type] = extractBody(body);
        }
        if (type !== null && findHeader(headers, 'content-type') === null) headers.push(['Content-Type', type]);
      }
      const req = { method: this.#method, url: this.#url, headers, bytes, mode: 'cors', credentials: this.#withCredentials ? 'include' : 'same-origin', redirect: 'follow', referrer: 'client', initiator: 'xmlhttprequest', later: this.#async };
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
      // The parts of the body that the network sent until now. Each part gives a `progress` event.
      const parts = [];
      let loaded = 0;
      let pull = () => null;
      const part = (chunk) => {
        parts.push(chunk);
        loaded += chunk.length;
        this.#parts = parts;
        this.#cache = undefined;
        // The total is the `Content-Length` of the response, if it has one that fits.
        const length = Number(findHeader(this.#responseHeaders, 'content-length'));
        this.#change(3);
        progress(this, 'progress', loaded, Number.isInteger(length) && length >= loaded ? length : 0);
      };
      const pump = () => {
        for (let chunk = pull(); chunk !== null; chunk = pull()) part(chunk);
      };
      this.#stop = fetching(req, null, {
        response: (info, raw, pullPart) => {
          if (upload) { progress(upload, 'progress', size, size); progress(upload, 'load', size, size); progress(upload, 'loadend', size, size); }
          gotResponse(info);
          this.#change(2);
          pull = pullPart;
          pump();
        },
        data: (chunk) => {
          part(chunk);
          pump();
        },
        done: (b) => {
          const last = b || new U8(0);
          this.#bytes = parts.length ? concat([...parts, last]) : last;
          this.#parts = null;
          this.#cache = undefined;
          const length = this.#bytes.length;
          if (last.length > 0) {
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
    getResponseHeader(name) { return findHeader(this.#responseHeaders, str(name)); }
    getAllResponseHeaders() {
      const names = [...new Set(this.#responseHeaders.map((h) => lower(h[0])))].sort();
      return names.map((n) => `${n}: ${findHeader(this.#responseHeaders, n)}\r\n`).join('');
    }
    overrideMimeType(mime) {
      mime = str(mime);
      if (this.#state === 3 || this.#state === 4) fail('InvalidStateError', 'The response is loading or complete');
      this.#override = $.mime(mime) ? mime : 'application/octet-stream';
    }
    get responseType() { return this.#responseType; }
    set responseType(v) {
      v = str(v);
      if (!['', 'arraybuffer', 'blob', 'document', 'json', 'text'].includes(v)) return;
      if (this.#state === 3 || this.#state === 4) fail('InvalidStateError', 'The response is loading or complete');
      if (!this.#async && this.#state !== 0) fail('InvalidAccessError', 'A synchronous request cannot have a response type');
      this.#responseType = v;
    }
    // The MIME type of the response: `[essence, charset, serialized, kind]`.
    #mime() { return $.mime(this.#override !== null ? this.#override : findHeader(this.#responseHeaders, 'content-type') || '') || ['text/xml', null, 'text/xml', 'xml']; }
    #text() {
      // While the network sends the body, the text is the text of the parts until now.
      const bytes = this.#bytes === null && this.#parts !== null ? concat(this.#parts) : this.#bytes;
      if (bytes === null) return '';
      const charset = this.#mime()[1];
      return $.textDecode(exact(bytes), (charset && $.decoderName(charset)) || 'utf-8', false, false);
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
      else if (type === 'blob') value = makeBlob([this.#bytes], findHeader(this.#responseHeaders, 'content-type') === null && this.#override === null ? '' : this.#mime()[2]);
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
  handlers(XMLHttpRequest.prototype, ['readystatechange']);
  tag(XMLHttpRequest, 'XMLHttpRequest');
  expose('XMLHttpRequestEventTarget', XMLHttpRequestEventTarget);
  expose('XMLHttpRequestUpload', XMLHttpRequestUpload);
  expose('XMLHttpRequest', XMLHttpRequest);

  // ---- document.cookie ----

  // The cookies of the page that a script can read: not the `HttpOnly` cookies. A worker has no `document.cookie`.
  if (dom) Object.defineProperty(win.Document.prototype, 'cookie', {
    get() { return $.cookie(); },
    set(v) { $.setCookie(usv(v)); },
    enumerable: true,
    configurable: true,
  });

  // ---- navigator ----

  const languages = () => {
    const list = $.env()[1].split(',').map((item) => trimHttp(item.split(';')[0])).filter((item) => item !== '' && item !== '*');
    return list.length ? list : ['en'];
  };
  let languageList = null;
  const own = S.theNavigator;
  const appVersion = () => $.env()[0].replace(/^Mozilla\//, '');
  S.onNavigator({
    get appCodeName() { own(this); return 'Mozilla'; },
    get appName() { own(this); return 'Netscape'; },
    get appVersion() { own(this); return appVersion(); },
    get platform() { own(this); return ''; },
    get product() { own(this); return 'Gecko'; },
    get hardwareConcurrency() { own(this); return 1; },
    get userAgent() { own(this); return $.env()[0]; },
    get onLine() { own(this); return $.env()[2]; },
    get language() { own(this); return languages()[0]; },
    // The same array until the languages change.
    get languages() {
      own(this);
      const now = languages();
      if (languageList === null || languageList.join() !== now.join()) languageList = Object.freeze(now);
      return languageList;
    },
  });
  let plugins, mimeTypes, activation;
  if (dom) {
    class MimeTypeArray {
      #own = true;
      constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
      get length() { this.#own; return 0; }
      item(index) { this.#own; num(index); return null; }
      namedItem(name) { this.#own; str(name); return null; }
    }
    class PluginArray {
      #own = true;
      constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
      get length() { this.#own; return 0; }
      item(index) { this.#own; num(index); return null; }
      namedItem(name) { this.#own; str(name); return null; }
      refresh() { this.#own; }
    }
    class UserActivation {
      #own = true;
      constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
      get hasBeenActive() { this.#own; return $.activation() > 0; }
      get isActive() { this.#own; return $.activation() > 1; }
    }
    for (const C of [MimeTypeArray, PluginArray]) S.mix(C.prototype, { [Symbol.iterator]: Array.prototype.values });
    for (const C of [MimeTypeArray, PluginArray, UserActivation]) { tag(C, C.name); expose(C.name, C); }
    mimeTypes = new MimeTypeArray(secret);
    plugins = new PluginArray(secret);
    activation = new UserActivation(secret);
  }
  // The navigator of a worker has no cookies and no `sendBeacon`.
  if (dom) S.onNavigator({
    get productSub() { own(this); return '20030107'; },
    get vendor() { own(this); return ''; },
    get vendorSub() { own(this); return ''; },
    get doNotTrack() { own(this); return null; },
    get webdriver() { own(this); return false; },
    get maxTouchPoints() { own(this); return $.touchPoints(); },
    // Gloria has no viewer for PDF files, so the two lists are empty (HTML, 8.10.1.6).
    get pdfViewerEnabled() { own(this); return false; },
    get plugins() { own(this); return plugins; },
    get mimeTypes() { own(this); return mimeTypes; },
    get userActivation() { own(this); return activation; },
    get cookieEnabled() { own(this); const d = documentParts(); return Boolean(d) && (d[PROTOCOL] === 'http:' || d[PROTOCOL] === 'https:'); },
    sendBeacon(url, data = null) {
      own(this);
      url = usv(url);
      if (data !== null && data !== undefined) data = bodyInit(data);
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
      // The page sends the request and does not read the response. The request outlives the document. The
      // result is false if the bodies of the `keepalive` requests of the document would be over 64 KiB, or if
      // the page has no memory for the body.
      let refused = false;
      fetching({ method: 'POST', url: u[HREF], headers, bytes, mode, credentials: 'include', redirect: 'follow', referrer: 'client', keepalive: true, initiator: 'beacon' }, null, {
        response() {},
        done() {},
        fail(kind) { if (kind === 'keepalive' || kind === 'memory') refused = true; },
      });
      return !refused;
    },
  });
})
