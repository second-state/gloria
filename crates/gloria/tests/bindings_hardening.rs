//! The bindings do not see what a script of a page changes in the built-in objects and in the interfaces
//! (docs/browser-design.md, section 9, "The bindings are trusted code").
//!
//! The first test keeps the property for new code: it puts a function that reports each call in the place of
//! each method and each accessor of each built-in object and each interface, and it runs a broad set of
//! operations of the bindings. A binding that calls a function that a page can change makes a report.
//! The other tests are attacks: each one states the safe behavior.

mod common;
mod media_host;
mod sockets;

use common::Harness;
use gloria::host::ScriptedResponse;
use gloria::page::{InputEvent, TouchPhase};

const A: &str = "http://a.test";

/// A page without a document. Its network accepts each network stream and sends each message of a `WebSocket` back.
fn empty() -> Harness {
    let mut h = common::empty();
    h.page = sockets::echo_page(&h.net, &h.clock);
    h.page.set_media_host(Box::new(media_host::TestMedia::new(&h.clock)));
    h
}

fn settle(h: &mut Harness) {
    for _ in 0..12 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page(body: &str) -> Harness {
    let mut h = empty();
    serve(&mut h, body);
    h
}

fn serve(h: &mut Harness, body: &str) {
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>")));
    h.net.respond("GET", &format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"the data"));
    h.net.respond("GET", &format!("{A}/json"), ScriptedResponse::new(200, "application/json", b"{\"a\":[1,2,3]}"));
    h.net.respond("POST", &format!("{A}/post"), ScriptedResponse::new(200, "text/plain", b"posted"));
    h.net.respond("GET", &format!("{A}/events"), ScriptedResponse::new(200, "text/event-stream", b"retry: 5\nid: 3\ndata: one\n\nevent: named\ndata: two\n\n"));
    h.net.respond("GET", &format!("{A}/v.gm"), ScriptedResponse::new(200, "video/gmed", &media_host::gmed("0.4", 8, 8, 100)));
    h.net.respond("GET", &format!("{A}/t.vtt"), ScriptedResponse::new(200, "text/vtt", b"WEBVTT\n\nk\n00:00.000 --> 00:00.100 line:1\nfile"));
    h.net.respond("GET", &format!("{A}/worker.js"), ScriptedResponse::new(200, "text/javascript", b"onmessage = (e) => postMessage({ got: e.data, list: [1, 2] });"));
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html("<!doctype html><body><script>onmessage = (e) => e.source.postMessage({ echo: e.data }, '*');</script>"));
    h.page.navigate(&format!("{A}/"));
    settle(h);
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Puts a reporting function in the place of each function that a script can reach on the built-in objects,
/// on the interfaces, and on the window. The names in `NAMES` get an accessor on `Object.prototype`.
/// A call is a report (`hits`) if a function of the bindings makes it. The stack tells the caller: the scripts
/// of the page have a URL, and the bindings have none. A call from a script of the page, from a native
/// function that such a script called, or from a job of the engine is what the standards say.
///
/// `own(root)` gives the root and each node below it (also in its shadow trees) an own property for each name of
/// `OWN` and for each member of the interfaces of the node. An object that is not a node (a range, a style
/// declaration, a signal, a blob, a stream) gets an own property for each member of its prototypes. A method gets a function that reports the call and
/// calls the method of the prototype. Another member gets an accessor that reports the read or the write and
/// uses the accessor of the prototype. Thus the values stay true. The bindings must read the state of a node from Rust or with the getters of the start, and the state of
/// another object from its private names: a script can give an object its own properties, and an algorithm must
/// not run a function of the script.
const SWEEP: &str = r#"
var hits = '';
var own;
(() => {
  const apply = Reflect.apply, construct = Reflect.construct, ownKeys = Reflect.ownKeys;
  const getDesc = Object.getOwnPropertyDescriptor, define = Object.defineProperty, protoOf = Object.getPrototypeOf;
  const label = (k) => (typeof k === 'symbol' ? '@@' + k.description : k);
  // The stack of `note` has the lines "Error", `note`, the reporting function, and the caller of that function.
  // The line of a function of the bindings ends with "<anonymous>" or "<anonymous>)". The text is read by
  // index: each method of a string is a reporting function now.
  // The engine has proper tail calls in strict code, but not in trusted code (`Vm::tail_call`): a function of the
  // bindings that calls a member in the position of a tail call (`return o.m(x)`) keeps its line in the stack.
  let busy = false;
  const note = (name) => {
    if (busy) return;
    busy = true;
    const stack = new Error().stack;
    busy = false;
    let line = 0, end = -1;
    for (let i = 0; i < stack.length; i++) {
      if (stack[i] !== '\n') continue;
      if (line === 3) { end = i; break; }
      line++;
    }
    if (line < 3) return;
    if (end < 0) end = stack.length;
    if (stack[end - 1] === ')') end--;
    if (stack[end - 1] === '>') hits += name + ' ';
  };
  const wrap = (f, name) => {
    const w = function (...a) {
      note(name);
      return new.target ? construct(f, a, new.target === w ? f : new.target) : apply(f, this, a);
    };
    return w;
  };
  const seen = new Set();
  const work = [];
  const add = (o, name) => {
    if (o === null || (typeof o !== 'object' && typeof o !== 'function') || seen.has(o)) return;
    seen.add(o);
    work.push([o, name]);
  };
  // The objects: each constructor of the window with its prototype, each object of the window, the window
  // and its prototypes, and the built-in objects that have no name.
  const window = globalThis, document = globalThis.document;
  for (const k of ownKeys(window)) {
    const d = getDesc(window, k);
    if (!d || !('value' in d)) continue;
    const v = d.value;
    if (typeof v === 'function') {
      add(v, label(k));
      if (getDesc(v, 'prototype')) add(v.prototype, label(k) + '.prototype');
    } else if (v !== window && v !== document) {
      add(v, label(k));
    }
  }
  add(window, 'window');
  if (document) add(document, 'document');
  for (const [o, name] of [
    [protoOf([][Symbol.iterator]()), 'ArrayIterator'], [protoOf(new Map()[Symbol.iterator]()), 'MapIterator'],
    [protoOf(new Set()[Symbol.iterator]()), 'SetIterator'], [protoOf(''[Symbol.iterator]()), 'StringIterator'],
    [protoOf(protoOf([][Symbol.iterator]())), 'Iterator'], [protoOf(Int8Array), 'TypedArray'], [protoOf(Int8Array).prototype, 'TypedArray.prototype'],
    [protoOf(function* () {}), 'GeneratorFunction'], [protoOf(function* () {}).prototype, 'Generator'],
    [protoOf(async function () {}), 'AsyncFunction'], [protoOf(async function* () {}).prototype, 'AsyncGenerator'],
    [protoOf(/a/[Symbol.matchAll]('a')), 'RegExpStringIterator'],
  ]) add(o, name);
  // The getters of the start for `own`. They walk the tree without a report. A worker has no nodes.
  const nodes = typeof Node === 'function';
  const getter = (o, k) => (nodes ? getDesc(o.prototype, k).get : undefined);
  const firstChild = getter(globalThis.Node, 'firstChild'), nextSibling = getter(globalThis.Node, 'nextSibling');
  const nodeName = getter(globalThis.Node, 'nodeName'), shadowRoot = getter(globalThis.Element, 'shadowRoot');
  const content = getter(globalThis.HTMLTemplateElement, 'content'), childNodes = getter(globalThis.Node, 'childNodes');
  const isTemplate = (n) => nodes && n instanceof HTMLTemplateElement;
  const tagOf = Object.prototype.toString;
  for (let i = 0; i < work.length; i++) {
    let p = protoOf(work[i][0]);
    while (p !== null && !seen.has(p)) {
      add(p, work[i][1] + '.__proto__');
      p = protoOf(p);
    }
  }
  const changes = [];
  for (const [o, name] of work) {
    for (const k of ownKeys(o)) {
      const d = getDesc(o, k);
      // `NodeFilter` is a function without a prototype that has only constants.
      if (!d.configurable || k === 'NodeFilter') continue;
      // The constructors keep their names: a script of a page reaches them only through the window.
      if (k === 'constructor' || (o === window && typeof d.value === 'function' && getDesc(d.value, 'prototype'))) continue;
      const id = name + '.' + label(k);
      if (typeof d.value === 'function') changes.push([o, k, { __proto__: null, value: wrap(d.value, id), writable: d.writable, enumerable: d.enumerable, configurable: true }]);
      else if (d.get || d.set) changes.push([o, k, { __proto__: null, get: d.get && wrap(d.get, 'get:' + id), set: d.set && wrap(d.set, 'set:' + id), enumerable: d.enumerable, configurable: true }]);
    }
  }
  for (let i = 0; i < changes.length; i++) define(changes[i][0], changes[i][1], changes[i][2]);
  // An accessor on `Object.prototype` for each name that the bindings use.
  const names = NAMES;
  for (let i = 0; i < names.length; i++) {
    const k = names[i];
    if (getDesc(Object.prototype, k)) continue;
    define(Object.prototype, k, {
      __proto__: null,
      get() { note('get:Object.prototype.' + k); return undefined; },
      set(v) { note('set:Object.prototype.' + k); define(this, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }); },
      configurable: true,
    });
  }
  // The own properties of the nodes: the names of `OWN` and each member of the interfaces of the node. A method
  // gets a function that reports the call and calls the method of the prototype. Another member gets an
  // accessor that reports the read or the write and uses the prototype.
  const OWN = ['localName', 'nodeName', 'tagName', 'nodeType', 'isConnected', 'ownerDocument', 'parentNode', 'value', 'type', 'name', 'id', 'form', 'disabled', 'checked',
    'childNodes', 'children', 'firstChild', 'lastChild', 'nextSibling', 'previousSibling', 'parentElement', 'data', 'textContent', 'attributes',
    'contains', 'cloneNode', 'removeChild', 'insertBefore', 'appendChild', 'replaceChild', 'getRootNode', 'getClientRects', 'getBoundingClientRect',
    'selectedIndex', 'selectionStart', 'selectionEnd'];
  const lookup = (o, k) => {
    for (let p = protoOf(o); p !== null; p = protoOf(p)) {
      const d = getDesc(p, k);
      if (d) return d;
    }
    return undefined;
  };
  const namesOf = (n, isNode) => {
    const list = [];
    if (isNode) for (let i = 0; i < OWN.length; i++) list[list.length] = OWN[i];
    for (let p = protoOf(n); p !== null && p !== Object.prototype; p = protoOf(p)) {
      const keys = ownKeys(p);
      for (let i = 0; i < keys.length; i++) if (keys[i] !== 'constructor') list[list.length] = keys[i];
    }
    return list;
  };
  const member = (n, k, name) => {
    const id = 'own:' + name + '.' + label(k);
    const d = lookup(n, k);
    if (d !== undefined && typeof d.value === 'function') {
      define(n, k, {
        __proto__: null,
        value: function (...a) { note('call:' + id); return apply(lookup(this, k).value, this, a); },
        writable: true,
        configurable: true,
      });
      return;
    }
    define(n, k, {
      __proto__: null,
      get() { note('get:' + id); const d = lookup(this, k); return d === undefined ? undefined : d.get ? apply(d.get, this, []) : d.value; },
      set(v) { note('set:' + id); const d = lookup(this, k); if (d !== undefined && d.set) apply(d.set, this, [v]); },
      configurable: true,
    });
  };
  const objectName = (o) => apply(tagOf, o, []).slice(8, -1);
  own = (root) => {
    if (!(nodes && root instanceof Node)) {
      const names = namesOf(root, false), name = objectName(root);
      for (let i = 0; i < names.length; i++) if (!getDesc(root, names[i])) member(root, names[i], name);
      return root;
    }
    const stack = [root];
    while (stack.length > 0) {
      const n = stack.pop();
      const names = namesOf(n, true), name = apply(nodeName, n, []);
      for (let i = 0; i < names.length; i++) if (!getDesc(n, names[i])) member(n, names[i], name);
      // The list of the children is the same object at each read: a script can give it its own `length`.
      const list = apply(childNodes, n, []), listNames = namesOf(list, false);
      for (let i = 0; i < listNames.length; i++) if (!getDesc(list, listNames[i])) member(list, listNames[i], name + '.childNodes');
      for (let c = apply(firstChild, n, []); c !== null; c = apply(nextSibling, c, [])) stack.push(c);
      const shadow = n instanceof Element ? apply(shadowRoot, n, []) : null;
      if (shadow) stack.push(shadow);
      if (isTemplate(n)) stack.push(apply(content, n, []));
    }
    return root;
  };
})();
"#;

/// The operations of a worker. The worker sends `hits` and `out` to its owner at the end.
const WORKER_OPERATIONS: &str = r#"
var out = [];
var say = (line) => { out[out.length] = line; };
var D = (o) => { o.__proto__ = null; return o; };
var L = (...a) => { a[Symbol.iterator] = () => { let i = 0; return D({ next: () => D({ done: i >= a.length, value: a[i++] }) }); }; return a; };
var pair = (t) => D({ readable: t.readable, writable: t.writable });
onmessage = async (e) => {
  try {
    say('message ' + e.data.list.length + ' ' + e.ports.length);
    e.ports[0].postMessage({ back: [1, 2] });
    const r = await fetch('/data', D({ method: 'GET', headers: D({ 'x-w': '1' }) }));
    say('fetch ' + (await r.text()));
    const clone = structuredClone({ list: [1, { deep: true }], map: new Map([[1, 2]]), bytes: new Uint8Array([1, 2]) });
    say('clone ' + clone.list[1].deep + ' ' + clone.map.get(1) + ' ' + clone.bytes[1]);
    const channel = new MessageChannel();
    const got = new Promise((resolve) => { channel.port1.onmessage = (m) => resolve(m.data.x); });
    channel.port2.postMessage({ x: 5 });
    say('port ' + (await got));
    const bc = new BroadcastChannel('ops'), bc2 = new BroadcastChannel('ops');
    const heard = new Promise((resolve) => { bc2.onmessage = (m) => resolve(m.data.x[1] + ' ' + m.origin + ' ' + bc2.name); });
    bc.postMessage({ x: [1, 2] });
    say('broadcast ' + (await heard));
    bc.close();
    bc2.close();
    const ws = new WebSocket('/live', L('one', 'two')), heardWs = [];
    ws.binaryType = 'arraybuffer';
    const ended = new Promise((resolve) => { ws.onclose = (m) => resolve(m.code + ' ' + m.reason + ' ' + m.wasClean); });
    ws.onmessage = (m) => { heardWs[heardWs.length] = typeof m.data === 'string' ? m.data : m.data.byteLength; if (heardWs.length === 2) ws.close(3000, 'bye'); };
    ws.onopen = () => { ws.send('hi'); ws.send(new Uint8Array([1, 2, 3])); };
    say('socket ' + (await ended) + ' ' + heardWs[0] + ' ' + heardWs[1] + ' ' + ws.protocol + ' ' + ws.bufferedAmount);
    const source = new EventSource('/events', D({ withCredentials: true }));
    say('source ' + (await new Promise((resolve) => { source.addEventListener('named', (m) => resolve(m.data + ' ' + m.lastEventId + ' ' + m.origin)); })));
    source.close();
    await new Promise((resolve) => setTimeout(resolve, 0));
    say('blob ' + (await new Blob(L('hello')).slice(1, 3).text()));
    const wf = new File(L('wf'), 'w.txt', D({ type: 'a/b', lastModified: 2 }));
    const wfc = structuredClone(D({ f: wf })).f;
    say('blob clone ' + wfc.name + ' ' + wfc.type + ' ' + wfc.lastModified + ' ' + (await wfc.text()));
    const stream = new ReadableStream(D({ start(c) { c.enqueue('a'); c.close(); } }));
    say('read ' + (await stream.getReader().read()).value);
    const bytes = new ReadableStream(D({ type: 'bytes', start(c) { c.enqueue(new Uint8Array([7, 8])); c.close(); } }));
    const byob = (await bytes.getReader(D({ mode: 'byob' })).read(new Uint16Array(1))).value;
    say('byob ' + byob[0] + ' ' + (await new Blob(L('q')).stream().getReader(D({ mode: 'byob' })).read(new Uint8Array(4))).value[0]);
    const packed = new Blob(L('zzzzzzzzzz')).stream().pipeThrough(pair(new CompressionStream('gzip'))).pipeThrough(pair(new DecompressionStream('gzip')));
    say('gzip ' + (await new Response(packed).text()));
    const url = new URL('/p?a=1', location.href);
    say('url ' + url.searchParams.get('a') + ' ' + new TextDecoder().decode(new TextEncoder().encode('t')) + ' ' + crypto.getRandomValues(new Uint8Array(4)).length + ' ' + (performance.now() >= 0));
    const headers = new Headers(L(L('X-A', '1')));
    say('headers ' + headers.get('x-a') + ' ' + btoa('a'));
    // The keys of a worker. A worker has no nodes, and `own` gives its properties to the keys too.
    const cs = own(crypto.subtle), cz = new Uint8Array(16), cu = (...u) => L(...u);
    const ck = own(await cs.importKey('raw', cz, 'AES-CBC', true, cu('encrypt', 'decrypt', 'wrapKey', 'unwrapKey')));
    const cbc = D({ name: 'aes-cbc', iv: cz }), ce = await cs.encrypt(cbc, ck, cz);
    const ch = own(await cs.generateKey(D({ name: 'HMAC', hash: D({ name: 'SHA-256' }), length: 128 }), true, cu('sign', 'verify')));
    const cm = await cs.sign('HMAC', ch, cz);
    const cb = own(await cs.importKey('raw', cz, 'PBKDF2', false, cu('deriveBits', 'deriveKey')));
    const cp = D({ name: 'PBKDF2', hash: 'SHA-256', salt: cz, iterations: 60000 });
    const cd = own(await cs.deriveKey(cp, cb, D({ name: 'AES-GCM', length: 256 }), true, cu('encrypt', 'decrypt')));
    const cg = D({ name: 'AES-GCM', iv: cz, additionalData: cz, tagLength: 128 });
    const cj = await cs.exportKey('jwk', ck);
    cj.__proto__ = null;
    cj.key_ops = cu('encrypt');
    const ci = await cs.importKey('jwk', cj, 'AES-CBC', true, cu('encrypt'));
    const cw = await cs.wrapKey('jwk', ch, ck, cbc);
    const cv = await cs.unwrapKey('jwk', cw, ck, cbc, D({ name: 'HMAC', hash: 'SHA-256' }), false, cu('verify'));
    const cr = await cs.importKey('jwk', D({ kty: 'RSA', n: 'qLOyhK-OtQs4cDSoYPFGxJGfMYdjzWxVmMiuSBGh4KvEx-CwgtaTpef87Wdc9GaFEncsDLxkp0LGxjD1M8jMcvYq6DPEC_JYQumEu3i9v5fAEH1VvbZi9cTg-rmEXLUUjvc5LdOq_5OuHmtme7PUJHYW1PW6ENTP0ibeiNOfFvs', e: 'AQAB' }), D({ name: 'RSA-OAEP', hash: 'SHA-1' }), true, cu('encrypt'));
    const cf = await cs.importKey('raw', cz, 'HKDF', false, cu('deriveBits'));
    const cc = own(structuredClone(ck)), cx = new MessageChannel();
    const ca = new Promise((resolve) => { cx.port1.onmessage = (m) => resolve(m.data.k); });
    cx.port2.postMessage(D({ k: cd }));
    const co = own(await ca);
    let cerr = '';
    try { await cs.exportKey('raw', cv); } catch (e) { cerr = e.name; }
    say('subtle ' + ce.byteLength + ' ' + (await cs.decrypt(cbc, ck, ce)).byteLength + ' ' + cm.byteLength + ' ' + (await cs.verify('HMAC', cv, cm, cz)) + ' ' + (await cs.deriveBits(cp, cb, 64)).byteLength + ' ' +
      (await cs.decrypt(cg, co, await cs.encrypt(cg, cd, cz))).byteLength + ' ' + (await cs.exportKey('raw', ci)).byteLength + ' ' + (await cs.encrypt('RSA-OAEP', cr, cz)).byteLength + ' ' + (await cs.exportKey('spki', cr)).byteLength + ' ' +
      (await cs.deriveBits(D({ name: 'HKDF', hash: 'SHA-512', salt: cz, info: cz }), cf, 80)).byteLength + ' ' + cerr);
    say('key ' + cc.type + ' ' + cc.extractable + ' ' + cc.algorithm.name + ' ' + cc.algorithm.length + ' ' + cc.usages.length + ' ' + cr.algorithm.publicExponent.length + ' ' + cr.algorithm.hash.name + ' ' + (cc instanceof CryptoKey));
    // The canvas of a worker.
    const oc = new OffscreenCanvas(4, 4);
    const og = oc.getContext('2d', D({ alpha: true }));
    og.fillStyle = '#f00';
    og.fillRect(0, 0, 4, 4);
    og.setLineDash(L(1, 2));
    og.stroke(new Path2D('M0 0L4 4'));
    const obm = await createImageBitmap(oc, 0, 0, 2, 2, D({ resizeWidth: 4, resizeQuality: 'pixelated', imageOrientation: 'flipY' }));
    const obm2 = await createImageBitmap(await oc.convertToBlob(D({ type: 'image/png' })));
    const obm3 = await createImageBitmap(new ImageData(2, 2));
    og.drawImage(obm, 0, 0);
    og.fillStyle = og.createPattern(obm2, 'repeat');
    const ocl = structuredClone(D({ b: obm }), D({ transfer: L(obm) })).b;
    const oleaves = new OffscreenCanvas(3, 2);
    const omoved = structuredClone(oleaves, D({ transfer: L(oleaves) }));
    const orr = new OffscreenCanvas(2, 2).getContext('bitmaprenderer');
    orr.transferFromImageBitmap(oc.transferToImageBitmap());
    obm3.close();
    say('canvas ' + og.getImageData(0, 0, 1, 1).data[3] + ' ' + obm.width + ' ' + ocl.width + ' ' + obm2.height + ' ' + omoved.width + ' ' + orr.canvas.width + ' ' + obm3.width);
    const wff = new FontFace('Ops', new Uint8Array(L(0, 1, 0, 0)), D({ weight: 'bold' }));
    fonts.add(wff);
    fonts.onloadingdone = () => {};
    say('fonts ' + wff.status + ' ' + fonts.size + ' ' + fonts.has(wff) + ' ' + fonts.check('20px Ops', 'a') + ' ' + (await fonts.ready).size);
    fonts.clear();
    await databases();
    await platform();
    console.log('line', { a: 1 });
  } catch (error) {
    say('ERROR ' + error + ' ' + error.stack);
  }
  postMessage(D({ hits, out }));
};
"#;

/// The names of the properties that the text of the bindings reads or writes, and the first array indexes.
fn names() -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/js");
    let mut set = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "js") {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = bytes[i].is_ascii_alphabetic() || bytes[i] == b'_';
            if !start {
                i += 1;
                continue;
            }
            let from = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            set.insert(text[from..i].to_string());
        }
    }
    for i in 0..10 {
        set.insert(i.to_string());
    }
    let list: Vec<String> = set.into_iter().map(|n| format!("'{n}'")).collect();
    format!("[{}]", list.join(","))
}

/// The operations of IndexedDB for a document and for a worker.
const DATABASE_OPERATIONS: &str = r#"
const databases = async () => {
  const on = (o, type) => new Promise((resolve) => { o['on' + type] = (e) => resolve(e); });
  const got = async (r) => { own(r); await on(r, 'success'); return r.result; };
  const open = indexedDB.open('ops', 3);
  open.onupgradeneeded = (e) => {
    const db = own(open.result);
    const s = own(db.createObjectStore('s', D({ keyPath: 'id', autoIncrement: true })));
    const i = own(s.createIndex('i', L('a', 'b'), D({ unique: true })));
    own(s.createIndex('tags', 'tags', D({ multiEntry: true })));
    i.name = 'pair';
    const gone = own(db.createObjectStore('gone', D({ keyPath: L('x', 'y') })));
    gone.createIndex('z', 'z');
    gone.deleteIndex('z');
    gone.name = 'gone2';
    db.deleteObjectStore('gone2');
    db.createObjectStore('out');
    say('db upgrade ' + e.oldVersion + e.newVersion + ' ' + s.name + s.keyPath + s.autoIncrement + s.indexNames.length + s.indexNames[0] + ' ' + i.keyPath[1] + i.unique + i.multiEntry + i.name + ' ' + (i.objectStore === s) + (s.transaction === open.transaction) + s.indexNames.contains('tags') + db.objectStoreNames.item(1));
  };
  const db = await got(open);
  const tx = own(db.transaction(L('s', 'out'), 'readwrite', D({ durability: 'relaxed' })));
  const s = own(tx.objectStore('s')), out = own(tx.objectStore('out'));
  say('db put ' + (await got(s.put({ a: 1, b: [2], tags: ['x', 'y'], m: new Map([[1, 2]]) }))) + (await got(s.add({ id: 'k', a: 2, tags: ['x'] }))) + (await got(out.put(new Uint8Array([1, 2]), [1, 'a', new Date(5), new Uint8Array([7]).buffer]))));
  const tags = own(s.index('tags')), range = own(IDBKeyRange.bound('x', 'y', false, true));
  say('db get ' + (await got(s.get(1))).m.get(1) + (await got(s.getKey('k'))) + (await got(s.getAll())).length + (await got(s.getAllKeys(range, 1))).length + (await got(tags.count(range))) + (await got(tags.getAllKeys(D({ query: range, count: 5, direction: 'prev' }))))[0] + (await got(tags.get('y'))).id + (await got(tags.getKey('y'))));
  const record = own((await got(tags.getAllRecords(D({ count: 1 }))))[0]);
  say('db record ' + record.key + record.primaryKey + record.value.a + ' ' + range.lower + range.upper + range.lowerOpen + range.upperOpen + range.includes('x') + IDBKeyRange.only(1).upper + IDBKeyRange.lowerBound(1).upper + IDBKeyRange.upperBound(L(1, 2)).upper[1] + indexedDB.cmp(L(1), L(1, 2)));
  const r = tags.openCursor(null, 'next');
  let c = own(await got(r));
  const seen = c.key + c.primaryKey + c.direction + c.value.a + (c.source === tags) + (c.request === r);
  c.continuePrimaryKey('x', 'k');
  c = await got(r);
  c.update({ id: 'k', a: 5 });
  say('db cursor ' + seen + ' ' + c.primaryKey + ' ' + (await got(s.get('k'))).a);
  const keys = out.openKeyCursor();
  const key = (await got(keys)).key;
  keys.result.advance(1);
  say('db key cursor ' + key[0] + key[1] + key[2].getTime() + new Uint8Array(key[3])[0] + ' ' + (await got(keys)));
  const c2 = await got(s.openCursor(1));
  await got(c2.delete());
  c2.continue();
  const bad = s.add({ id: 'k' });
  const failed = await on(bad, 'error');
  failed.preventDefault();
  say('db error ' + bad.error.name + ' ' + bad.readyState + (bad.source === s) + (bad.transaction === tx) + failed.bubbles);
  own(s.delete(range));
  s.clear();
  tx.commit();
  await on(tx, 'complete');
  say('db complete ' + tx.mode + tx.durability + tx.objectStoreNames.length + (tx.db === db) + tx.error);
  const undone = db.transaction('s', 'readwrite');
  const lost = undone.objectStore('s').put({});
  lost.onerror = () => {};
  undone.abort();
  const abort = await on(undone, 'abort');
  say('db abort ' + abort.bubbles + lost.error.name);
  db.onversionchange = (e) => { say('db versionchange ' + e.oldVersion + e.newVersion); };
  const two = indexedDB.open('ops', 4);
  const blocked = await on(two, 'blocked');
  two.onupgradeneeded = () => { own(two.result); own(two.transaction).objectStore('s').index('pair'); two.result.createObjectStore('late'); two.transaction.abort(); };
  db.close();
  await on(two, 'error');
  say('db blocked ' + blocked.newVersion + two.error.name);
  const list = await indexedDB.databases();
  const del = own(indexedDB.deleteDatabase('ops'));
  const end = await on(del, 'success');
  const ev = own(new IDBVersionChangeEvent('v', D({ oldVersion: 1, newVersion: 2, bubbles: true })));
  say('db delete ' + list.length + list[0].name + list[0].version + ' ' + end.oldVersion + end.newVersion + ' ' + ev.oldVersion + ev.newVersion + ev.bubbles);
  try { indexedDB.cmp(L(L({})), 1); } catch (e) { say('db throws ' + e.name); }
};
"#;

/// The lines of `DATABASE_OPERATIONS`.
const DATABASE_LINES: &[&str] = &[
    "db upgrade 03 sidtrue2pair btruefalsepair truetruetrues",
    "db get 2k202k11",
    "db record x11 xyfalsetruetrue1undefined2-1",
    "db cursor x1next1truetrue k 5",
    "db key cursor 1a57 null",
    "db error ConstraintError donetruetruetrue",
    "db complete readwriterelaxed2truenull",
    "db abort trueAbortError",
    "db versionchange 34",
    "db blocked 4AbortError",
    "db delete 1ops3 3null 12true",
    "db throws DataError",
];

/// The operations of `navigator.permissions` and of the scheduler for a document and for a worker.
const PLATFORM_OPERATIONS: &str = r#"
const platform = async () => {
  const status = own(await navigator.permissions.query(D({ name: 'persistent-storage' })));
  say('permission ' + status.name + ' ' + status.state);
  const c = own(new TaskController(D({ priority: 'background' }))), signal = own(c.signal);
  const any = own(TaskSignal.any(L(signal), D({ priority: signal })));
  signal.onprioritychange = (e) => { own(e); say('priority ' + e.previousPriority + ' ' + signal.priority + ' ' + any.priority); };
  const a = scheduler.postTask(async () => { await scheduler.yield(); say('task yield'); return 1; }, D({ signal }));
  const b = scheduler.postTask(() => 2, D({ priority: 'user-visible', delay: 1 }));
  c.setPriority('user-blocking');
  say('tasks ' + (await a) + (await b));
  const gone = scheduler.postTask(() => {}, D({ signal }));
  c.abort('over');
  try { await gone; } catch (e) { say('task ' + e + ' ' + any.aborted); }
  say('priority event ' + own(new TaskPriorityChangeEvent('p', D({ previousPriority: 'background' }))).previousPriority);
  const tt = trustedTypes, tp = own(tt.createPolicy('ops', D({ createHTML: (s, a) => s + a, createScript: (s) => s, createScriptURL: (s) => s })));
  const th = own(tp.createHTML('<i>t</i>', 'u')), ts = own(tp.createScript('1+2')), tu = own(tp.createScriptURL('/data'));
  say('trusted ' + tp.name + ' ' + th + ' ' + th.toJSON() + ' ' + tu + ' ' + tt.isHTML(th) + tt.isScript(th) + tt.isScriptURL(tu) + ' ' + eval(ts) + ' ' + tt.emptyHTML + tt.emptyScript + tt.defaultPolicy);
  say('trusted types ' + tt.getAttributeType('script', 'src') + ' ' + tt.getPropertyType('div', 'innerHTML') + ' ' + tt.getTypeMapping().iframe.properties.srcdoc);
  if (typeof document === 'object') {
    const td = document.createElement('div'), tr = td.attachShadow(D({ mode: 'open' }));
    own(td); own(tr);
    td.innerHTML = th; td.insertAdjacentHTML('beforeend', th); td.setAttribute('onclick', ts); tr.innerHTML = th; tr.setHTMLUnsafe(th); td.firstChild.outerHTML = th;
    const tf = document.createElement('iframe'), tc = document.createElement('script');
    tf.srcdoc = th; tc.src = tu; tc.text = ts; tc.textContent = ts; tc.innerText = ts;
    say('trusted sinks ' + td.innerHTML + ' ' + tr.innerHTML + ' ' + tf.srcdoc + ' ' + tc.getAttribute('src') + tc.text + ' ' + new DOMParser().parseFromString(th, 'text/html').body.innerHTML);
  }
  if (typeof document === 'object') {
    const sn = own(new Sanitizer(D({ elements: L('p', D({ name: 'b', attributes: L('title') })), attributes: L('id'), comments: true })));
    sn.allowElement(D({ name: 'i', removeAttributes: L('id') })); sn.removeElement('q'); sn.replaceElementWithChildren('u'); sn.allowAttribute('lang'); sn.removeAttribute('dir');
    sn.allowProcessingInstruction('x'); sn.removeProcessingInstruction(D({ target: 'x' })); sn.setComments(false); sn.setDataAttributes(false); sn.setJavascriptURLs(false); sn.removeUnsafe();
    const sg = sn.get(), sd = document.createElement('div'), sr = sd.attachShadow(D({ mode: 'open' })), st = '<p id=a class=b onclick=1>x<b title=t>y</b><u>z</u><!--c--><script>1<\/script>';
    own(sd); own(sr);
    sd.setHTML(st); sr.setHTML(st, D({ sanitizer: sn })); const s1 = sd.innerHTML; sd.setHTMLUnsafe(st, D({ sanitizer: D({ removeElements: L('script') }) }));
    say('sanitizer ' + sg.elements.length + sg.elements[0].name + sg.attributes.length + sg.replaceWithChildrenElements[0].name + ' ' + s1 + ' ' + sr.innerHTML + ' ' + sd.innerHTML + ' ' + Document.parseHTML(st, D({ sanitizer: 'default' })).body.innerHTML);
  }
  const up = own(new URLPattern(D({ pathname: '/:a/(\\d+)/*', baseURL: 'https://b.test' }), D({ ignoreCase: true })));
  const ur = up.exec(D({ pathname: '/X/12/y', baseURL: 'https://b.test/z' }));
  say('pattern ' + up.hostname + up.pathname + up.search + up.hasRegExpGroups + ' ' + ur.pathname.groups.a + ur.pathname.groups[0] + ur.hostname.input + ' ' + up.test('/x/a', 'https://b.test') + new URLPattern('/q', 'https://b.test').test('https://b.test/q'));
  performance.clearResourceTimings();
  performance.setResourceTimingBufferSize(0);
  performance.onresourcetimingbufferfull = (e) => {
    own(e);
    performance.onresourcetimingbufferfull = null;
    performance.setResourceTimingBufferSize(50);
    say('resource full ' + (e.target === performance));
  };
  new PerformanceObserver((l) => {
    const list = l.getEntriesByType('resource');
    for (let i = 0; i < list.length; i++) {
      const e = own(list[i]);
      if (e.name === location.origin + '/data#rt') say('resource ' + e.initiatorType + e.responseStatus + e.transferSize + e.toJSON().contentType + (e.duration >= 0));
    }
  }).observe(D({ type: 'resource', buffered: true }));
  if (typeof EventCounts === 'function') {
    const metricTypes = D({});
    for (const type of ['paint', 'largest-contentful-paint', 'layout-shift', 'event', 'first-input']) {
      const o = own(new PerformanceObserver((l) => {
        for (const e of l.getEntries()) {
          own(e);
          const n = e.element || e.target || (e.sources && e.sources[0] && own(e.sources[0]).node);
          if (n) own(n);
          JSON.stringify(e);
          if (metricTypes[e.entryType] === undefined) { metricTypes[e.entryType] = 1; say('metric ' + e.entryType); }
        }
      }));
      o.observe(D({ type, buffered: true, durationThreshold: 16 }));
      if (type === 'event') setTimeout(() => { o.takeRecords(); o.disconnect(); }, 5);
    }
    const counts = own(performance.eventCounts);
    counts.forEach((n, type) => n + type);
    say('metrics ' + counts.size + [...counts].length + counts.has('click') + (performance.interactionCount >= 0));
  }
  await (await fetch('/data#rt')).text();
  await scheduler.postTask(() => {}, D({ delay: 1 }));
  say('resource entries ' + performance.getEntriesByName(location.origin + '/data#rt', 'resource').length);
  // A module with `add`: a stream, a clone, and a message.
  const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 7, 1, 96, 2, 127, 127, 1, 127, 3, 2, 1, 0, 7, 7, 1, 3, 97, 100, 100, 0, 0, 10, 9, 1, 7, 0, 32, 0, 32, 1, 106, 11]);
  const wasm = (status) => own(new Response(bytes, D({ status, headers: D({ 'content-type': 'application/wasm' }) })));
  const made = await WebAssembly.instantiateStreaming(wasm(200));
  const compiled = own(await WebAssembly.compileStreaming(Promise.resolve(wasm(201))));
  const ends = new MessageChannel(), sent = new Promise((resolve) => { ends.port1.onmessage = (e) => resolve(e.data.m); });
  ends.port2.postMessage({ m: compiled });
  const add = (m) => new WebAssembly.Instance(m).exports.add(1, 2);
  say('wasm ' + made.instance.exports.add(2, 2) + add(structuredClone(compiled)) + add(await sent) + (await WebAssembly.compileStreaming(wasm(404)).catch((e) => e.name)));
};
"#;

/// The lines of `PLATFORM_OPERATIONS`.
const PLATFORM_LINES: &[&str] = &["permission persistent-storage denied", "priority background user-blocking background", "task yield", "tasks 12", "task over true", "priority event background", "trusted ops <i>t</i>u <i>t</i>u /data truefalsetrue 3 null", "trusted types TrustedScriptURL TrustedHTML TrustedHTML", "pattern b.test/:a/(\\d+)/**true X12b.test falsetrue", "resource full true", "resource fetch200308text/plaintrue", "resource entries 1", "wasm 433TypeError"];

/// The operations. Each one puts a line into `out`. `P(...)` marks the callbacks of the page.
/// A value that a function converts (js/convert.rs) has its members and its iterator as own properties:
/// `D(...)` is a dictionary without a prototype, `L(...)` is a list with an iterator of its own, and
/// `pair(...)` is the pair of `pipeThrough` with own members. The standards say that a conversion reads
/// `Object.prototype` and calls the iterator of the script, and that is not a call that the bindings chose.
/// A call that a conversion of a value of the bindings makes is a report.
const OPERATIONS: &str = r#"
var out = [];
var P = (f) => f;
var say = (line) => { out[out.length] = line; };
var D = (o) => { o.__proto__ = null; return o; };
var L = (...a) => { a[Symbol.iterator] = () => { let i = 0; return D({ next: () => D({ done: i >= a.length, value: a[i++] }) }); }; return a; };
var pair = (t) => D({ readable: t.readable, writable: t.writable });
var members = () => {
  const mouse = own(document.createEvent('MouseEvents'));
  mouse.initMouseEvent('click', true, true, window, 1, 2, 3, 4, 5, true, false, true, false, 0, null);
  const key = own(document.createEvent('KeyboardEvent'));
  key.initKeyboardEvent('keydown', true, true, window, 'a', 0, true, false, false, false);
  const ui = own(document.createEvent('UIEvent'));
  ui.initUIEvent('x', true, true, window, 4);
  const custom = own(document.createEvent('CustomEvent'));
  custom.initCustomEvent('y', true, true, 'detail');
  const message = own(document.createEvent('MessageEvent'));
  message.initMessageEvent('message', false, false, 'data', 'o', 'id', null, L());
  const stored = own(document.createEvent('StorageEvent'));
  stored.initStorageEvent('storage', false, false, 'k', 'a', 'b', 'u', null);
  const text = own(document.createEvent('TextEvent')), composed = own(document.createEvent('CompositionEvent'));
  text.initTextEvent('textInput', true, true, window, 'abc');
  composed.initCompositionEvent('compositionstart', true, true, window, 'de');
  const written = own(document.implementation.createHTMLDocument('w'));
  written.open(); written.write('<p>a', 1); written.writeln('b'); written.close();
  const openFrame = own(document.createElement('iframe'));
  document.body.append(openFrame);
  const inner = own(openFrame.contentDocument);
  inner.open(); inner.write('<b>c'); inner.writeln('d'); inner.close();
  say('members write ' + written.readyState + written.documentElement.innerHTML + inner.readyState + inner.documentElement.innerHTML);
  openFrame.remove();
  say('members init ' + mouse.clientX + mouse.ctrlKey + mouse.shiftKey + mouse.layerX + mouse.which + ' ' + key.key + key.ctrlKey + ' ' + ui.detail + ' ' + custom.detail + ' ' + message.data + message.origin + ' ' + stored.key + stored.newValue + ' ' + text.data + composed.data);
  const wheel = own(new WheelEvent('wheel', D({ deltaY: 3, deltaMode: 1 }))), pointer = own(new PointerEvent('pointermove', D({ tiltX: 10, predictedEvents: L(new PointerEvent('a')) })));
  const over = own(new MouseEvent('mouseover', D({ relatedTarget: document.body })));
  document.documentElement.dispatchEvent(over);
  say('members events ' + wheel.wheelDelta + wheel.wheelDeltaY + ' ' + pointer.tiltX + (pointer.altitudeAngle > 1) + pointer.getPredictedEvents().length + ' ' + over.fromElement.tagName + (over.toElement === null));
  const form = own(document.createElement('form'));
  form.innerHTML = '<input type=radio name=zg value=1 checked><input type=radio name=zg value=2><input id=zin value=abcdef><select id=zse><option id=o1>a</option><option>b</option></select><label for=zin>l</label>';
  document.body.append(form);
  const group = own(form.elements.zg), field = own(form.elements.zin), select = own(form.elements.zse), options = own(select.options);
  group.value = '2';
  field.setSelectionRange(1, 3, 'backward');
  field.setRangeText('XY', 2, 4, 'select');
  options.add(new Option('c', 'd'), 0);
  options.length = 2;
  options[2] = new Option('e');
  options.remove(1);
  options.selectedIndex = 1;
  say('members form ' + group.value + group.length + ' ' + field.value + field.selectionStart + field.selectionEnd + field.selectionDirection + ' ' + select.value + options.length + options.item(0).value + (options.namedItem('o1') === null) + ' ' + field.labels.length + field.validity.valid + ' ' + form.elements.namedItem('zg').length);
  for (const x of options) own(x);
  form.remove();
  const quad = own(DOMQuad.fromRect(D({ x: 1, y: 2, width: 3, height: 4 }))), square = own(DOMRect.fromRect(D({ x: 5, width: 6 })));
  const bounds = own(new DOMQuad(D({ x: 1 }), D({ x: 2, y: 3 }))).getBounds();
  say('members rects ' + quad.p3.x + quad.p3.y + quad.toJSON().p1.x + ' ' + square.right + square.toJSON().width + ' ' + bounds.width + bounds.height);
  const copy = own(document.cloneNode(false)), caret = own(document.caretPositionFromPoint(5, 5)), style = own(document.createElement('style'));
  style.textContent = 'zz { top: 0 }';
  document.head.append(style);
  style.disabled = true;
  say('members document ' + copy.nodeType + copy.childNodes.length + ' ' + (caret.offsetNode !== null) + caret.offset + ' ' + style.disabled + style.sheet.disabled + ' ' + (document.lastModified.length > 10) + document.anchors.length + document.applets.length);
  style.remove();
  history.scrollRestoration = 'manual';
  say('members window ' + history.scrollRestoration + ' ' + new QuotaExceededError('m', D({ quota: 4, requested: 5 })).requested + ' ' + navigator.plugins.length + navigator.mimeTypes.length + navigator.languages.length);
  const copies = structuredClone(L(own(new DOMRect(1, 2, 3, 4)), quad, own(new DOMMatrix(L(1, 2, 3, 4, 5, 6))), own(new ImageData(1, 2)), own(new QuotaExceededError('m', D({ quota: 4 })))));
  say('members clone ' + copies[0].right + copies[1].p3.x + copies[2].e + copies[3].height + copies[3].data.length + copies[4].quota + copies[4].requested);
  const script = own(document.createElement('script'));
  const was = script.async;
  script.async = false;
  say('members script ' + was + script.async + ' ' + (document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mi').tabIndex));
  const make = (name) => own(document.createElementNS('http://www.w3.org/2000/svg', name));
  const blur = make('feGaussianBlur'), matrix = make('feConvolveMatrix'), group2 = make('g');
  blur.setStdDeviation(1, 2);
  blur.in1.baseVal = 'SourceAlpha';
  matrix.orderX.baseVal = 5;
  matrix.preserveAlpha.baseVal = true;
  matrix.edgeMode.baseVal = 2;
  matrix.kernelMatrix.baseVal.appendItem(matrix.ownerSVGElement === null ? make('svg').createSVGNumber() : null);
  const languages = own(group2.systemLanguage);
  languages.appendItem('en');
  languages.appendItem('de');
  say('members svg ' + blur.stdDeviationY.baseVal + blur.getAttribute('in') + blur.width.baseVal.valueAsString + ' ' + matrix.getAttribute('order') + matrix.getAttribute('edgeMode') + matrix.preserveAlpha.animVal + matrix.kernelMatrix.baseVal.numberOfItems + ' ' + group2.getAttribute('systemLanguage') + languages.getItem(1) + languages.length);
};
try {
  // The DOM tree.
  own(document);
  const div = own(document.createElement('div'));
  div.id = 'made';
  div.innerHTML = '<p class="a b">text <b>bold</b></p><input name=q value=1>';
  own(div);
  document.body.appendChild(div);
  say('dom ' + div.querySelector('p').classList.contains('b') + ' ' + div.children.length + ' ' + document.getElementById('made').textContent);
  div.firstChild.classList.add('c');
  div.firstChild.dataset.key = 'v';
  div.firstChild.style.color = 'red';
  div.insertAdjacentHTML('beforeend', '<span>s</span>');
  div.append('t', document.createElement('i'), 5);
  div.title = 7;
  say('dom2 ' + div.childNodes.length + ' ' + getComputedStyle(div.firstChild).color + ' ' + div.firstChild.getBoundingClientRect().width);
  // Events.
  let events = '';
  div.addEventListener('ping', P((e) => { events += e.type + e.detail.n; }), D({ once: true }));
  div.dispatchEvent(new CustomEvent('ping', D({ detail: { n: 1 }, bubbles: true })));
  div.addEventListener('pong', D({ handleEvent: P((e) => { events += e.type + e.bubbles; }) }), D({ capture: true, once: true }));
  div.dispatchEvent(new Event('pong', D({ bubbles: true })));
  div.dispatchEvent(new MouseEvent('pong', D({ clientX: 1 })));
  div.onclick = P(() => { events += 'click'; });
  div.click();
  const ac = new AbortController();
  ac.signal.addEventListener('abort', P(() => { events += 'abort'; }));
  ac.abort();
  say('events ' + events);
  // Timers and microtasks.
  setTimeout(P(() => say('timeout')), 0);
  queueMicrotask(P(() => say('microtask')));
  requestAnimationFrame(P(() => say('frame')));
  // The structured clone.
  const cycle = { list: [1, 2, { deep: true }], map: new Map([[1, { a: 1 }]]), set: new Set([1]), date: new Date(5), re: /x/g, bytes: new Uint8Array([1, 2, 3]), err: new RangeError('r') };
  cycle.self = cycle;
  const clone = structuredClone(cycle);
  say('clone ' + (clone.self === clone) + ' ' + clone.list[2].deep + ' ' + clone.map.get(1).a + ' ' + clone.set.has(1) + ' ' + clone.date.getTime() + ' ' + clone.bytes[2] + ' ' + clone.err.message);
  const buffer = new ArrayBuffer(8);
  const moved = structuredClone(buffer, D({ transfer: L(buffer) }));
  say('transfer ' + moved.byteLength + ' ' + buffer.byteLength);
  // Messages.
  const channel = new MessageChannel();
  channel.port1.onmessage = P((e) => say('port ' + e.data.x[1] + ' ' + e.ports.length));
  const extra = new MessageChannel();
  channel.port2.postMessage({ x: [1, 2] }, L(extra.port1));
  addEventListener('message', P((e) => { if (e.data && e.data.self) say('window message ' + e.data.self + ' ' + e.origin); }));
  postMessage({ self: 1 }, '*');
  const bc1 = new BroadcastChannel('ops'), bc2 = new BroadcastChannel('ops');
  bc2.onmessage = P((e) => { say('broadcast ' + e.data.x[1] + ' ' + e.origin + ' ' + bc2.name); bc1.close(); bc2.close(); });
  bc1.postMessage({ x: [1, 2] });
  // Sockets.
  {
    const socket = own(new WebSocket('/live', L('one', 'two')));
    let socketText = '';
    socket.onopen = P((e) => { socket.send('hi'); socket.send(new Uint8Array([1, 2, 3])); socket.send(new Blob(L('blob'))); socketText += socket.bufferedAmount > 0; });
    socket.onmessage = P((e) => {
      socketText += ' ' + (typeof e.data === 'string' ? e.data : e.data.size === undefined ? e.data.byteLength : e.data.size);
      if (e.data.size === 3) socket.binaryType = 'arraybuffer';
      if (e.data.byteLength === 4) socket.close(3000, 'bye');
    });
    socket.onclose = P((e) => { socket.send('late'); say('socket ' + socketText + ' ' + e.code + ' ' + e.reason + ' ' + e.wasClean + ' ' + socket.protocol + ' ' + socket.bufferedAmount + ' ' + socket.readyState + ' ' + socket.url); });
    const socketBad = own(new WebSocket('ws://refused.test/'));
    socketBad.onerror = P(() => say('socket error ' + socketBad.readyState));
    const closeEvent = new CloseEvent('close', D({ code: 4, reason: 'r', wasClean: true }));
    say('close event ' + closeEvent.code + closeEvent.reason + closeEvent.wasClean);
    const events = own(new EventSource('/events', D({ withCredentials: true })));
    let sourceText = '', sourceErrors = 0;
    events.onopen = P(() => { sourceText += 'open' + events.readyState; });
    events.onmessage = P((e) => { sourceText += ' ' + e.data + e.lastEventId + e.origin; });
    events.addEventListener('named', P((e) => { sourceText += ' ' + e.data + ' '; }));
    events.onerror = P(() => { if (++sourceErrors === 2) { events.close(); say('source ' + sourceText + events.readyState + ' ' + events.url); } });
  }
  // Media.
  {
    const film = own(document.createElement('video'));
    const words = own(new VTTCue(0.1, 0.2, '<v Ann>a</v> <b>b</b>&amp;'));
    let film1 = '';
    film.muted = true;
    film.volume = 0.5;
    film.defaultPlaybackRate = film.playbackRate = 1;
    film.preload = 'auto';
    const lines = own(film.addTextTrack('captions', 'l', 'en'));
    own(film.textTracks).onaddtrack = P((e) => { film1 += e.track.kind; });
    lines.mode = 'showing';
    words.id = 'w';
    words.align = 'left';
    words.line = words.position = 1;
    lines.addCue(words);
    words.startTime = 0.15;
    words.onenter = P(() => { film1 += ' enter' + lines.activeCues.length; });
    lines.oncuechange = P(() => { film1 += ' change'; });
    const file = own(document.createElement('track'));
    file.src = '/t.vtt';
    file.default = true;
    file.onload = P(() => { film1 += ' file' + file.readyState + file.track.cues[0].text + file.track.cues.getCueById('k').line; });
    film.appendChild(file);
    file.track.mode = 'hidden';
    film.requestVideoFrameCallback(P((now, data) => { film1 += ' frame' + data.width; }));
    film.onended = P(() => { say('media' + film1 + ' ' + film.currentTime + ' ' + film.ended + ' ' + own(film.played).end(0) + ' ' + film.buffered.length + ' ' + film.seekable.start(0) + ' ' + film.getVideoPlaybackQuality().droppedVideoFrames); });
    film.src = '/v.gm';
    film.play().then(P(() => { film1 += ' play'; }));
    say('media cue ' + own(words.getCueAsHTML()).textContent + ' ' + lines.cues.length + ' ' + film.textTracks.length + ' ' + film.canPlayType('video/gmed') + ' ' + new TrackEvent('x', D({ track: lines })).track.label);
    const broken = own(new Audio('/none.gm'));
    broken.onerror = P(() => say('media error ' + broken.error.code + ' ' + broken.error.message.length));
    broken.play().catch(P((e) => say('media play ' + e.name)));
    lines.removeCue(words);
    lines.addCue(words);
  }
  // URL.
  const url = new URL('/p?a=1&b=2#h', location.href);
  url.searchParams.append('c', '3');
  let pairs = '';
  for (const [k, v] of url.searchParams) pairs += k + v;
  say('url ' + url.href + ' ' + pairs + ' ' + new URLSearchParams(D({ x: '1' })).toString() + ' ' + new URLSearchParams(L(L('y', '2'))).toString());
  // The network.
  const headers = new Headers(L(L('X-A', '1')));
  headers.append('x-b', '2');
  let seen = '';
  headers.forEach(P((v, k) => { seen += k + v; }));
  say('headers ' + seen + ' ' + headers.get('x-a'));
  fetch('/data').then(P((r) => r.text())).then(P((t) => say('fetch ' + t)));
  fetch('/data', D({ referrerPolicy: 'origin', referrer: '/from' })).then(P((r) => r.text())).then(P((t) => say('policy ' + t)));
  fetch('/data').then(P((r) => r.body.getReader().read())).then(P((x) => say('part ' + x.value.length)));
  fetch('/data', D({ integrity: 'sha256-6y6m3hp6rCaTxRIBlKAayi+jRitqJ7EVgvT9MUpYCsc=' })).then(P((r) => r.text())).then(P((t) => say('integrity ' + t)));
  fetch(new Request('/json', D({ headers: D({ accept: 'application/json' }) }))).then(P((r) => r.json())).then(P((j) => say('json ' + j.a.length)));
  fetch('/post', D({ method: 'POST', body: new Blob(L('a', new Uint8Array([98])), D({ type: 'text/plain' })) })).then(P((r) => r.arrayBuffer())).then(P((b) => say('post ' + b.byteLength)));
  const form = new FormData();
  form.append('k', 'v');
  form.append('f', new File(L('x'), 'n.txt', D({ lastModified: 5 })));
  fetch('/post', D({ method: 'POST', body: form })).then(P((r) => r.blob())).then(P((b) => b.text())).then(P((t) => say('form ' + t)));
  const xhr = new XMLHttpRequest();
  xhr.open('GET', '/data');
  xhr.setRequestHeader('X-C', '1');
  xhr.onload = P(() => say('xhr ' + xhr.status + ' ' + xhr.responseText + ' ' + xhr.getAllResponseHeaders().length));
  xhr.send();
  const response = new Response('body', D({ status: 201, headers: D({ a: 'b' }) }));
  response.clone().text().then(P((t) => say('response ' + t + ' ' + response.status + ' ' + response.headers.get('a'))));
  // Blob objects and readers.
  const blob = new Blob(L('hello ', 'blob'));
  blob.slice(1, 4).text().then(P((t) => say('blob ' + t + ' ' + blob.size)));
  const blobUrl = URL.createObjectURL(blob);
  fetch(blobUrl).then(P((r) => r.text())).then(P((t) => { say('blob url ' + t); URL.revokeObjectURL(blobUrl); }));
  const reader = new FileReader();
  reader.onload = P(() => say('reader ' + reader.result));
  reader.readAsText(blob);
  // Streams and compression.
  const stream = new ReadableStream(D({ start: P((c) => { c.enqueue('a'); c.enqueue('b'); c.close(); }) }));
  const [left, right] = stream.tee();
  const through = left.pipeThrough(pair(new TransformStream(D({ transform: P((chunk, c) => c.enqueue(chunk + chunk)) }))));
  const sink = [];
  through.pipeTo(new WritableStream(D({ write: P((chunk) => { sink[sink.length] = chunk; }) }))).then(P(() => say('pipe ' + sink[0] + sink[1])));
  const r2 = right.getReader();
  r2.read().then(P((x) => say('read ' + x.value + ' ' + x.done)));
  const packed = new Blob(L('zzzzzzzzzz')).stream().pipeThrough(pair(new CompressionStream('gzip'))).pipeThrough(pair(new DecompressionStream('gzip')));
  new Response(packed).text().then(P((t) => say('gzip ' + t)));
  say('text ' + new TextDecoder('utf-8', D({ fatal: true })).decode(new TextEncoder().encode('é'), D({ stream: false })) + ' ' + btoa('a') + atob('YQ=='));
  const gbk = new TextDecoder('gbk');
  say('gbk ' + gbk.decode(new Uint8Array([0xD6]), D({ stream: true })) + gbk.decode(new Uint8Array([0xD0])) + ' ' + gbk.encoding);
  // Storage, cookies, and the session history.
  localStorage.setItem('k', 'v');
  sessionStorage.k2 = 'v2';
  document.cookie = 'c=1';
  history.pushState({ n: [1] }, '', '/pushed');
  history.replaceState({ n: [2] }, '', '/replaced');
  say('state ' + localStorage.getItem('k') + localStorage.length + sessionStorage.getItem('k2') + ' ' + document.cookie + ' ' + history.state.n[0] + ' ' + location.pathname);
  history.replaceState(D({ b: new Blob(L('hb')), a: new Uint8Array(L(5, 6)).buffer }), '');
  say('state blob ' + history.state.b.size + ' ' + new Uint8Array(history.state.a)[1]);
  // Navigations to a fragment are done in the call.
  location.hash = 'hx';
  const fragmentLink = own(document.createElement('a'));
  fragmentLink.href = '#hy';
  document.body.append(fragmentLink);
  fragmentLink.click();
  fragmentLink.remove();
  location.href = '#ha';
  location.assign('#hb');
  location.replace('#hz');
  say('fragment ' + location.hash + ' ' + history.state);
  // Custom elements and shadow trees.
  let reactions = '';
  customElements.define('x-one', class extends HTMLElement {
    static get observedAttributes() { return L('a'); }
    static disabledFeatures = undefined;
    static formAssociated = false;
    adoptedCallback() {}
    constructor() { super(); reactions += 'new '; }
    connectedCallback() { reactions += 'in '; }
    disconnectedCallback() { reactions += 'out '; }
    attributeChangedCallback(name, was, now) { reactions += name + now + ' '; }
  });
  const one = own(document.createElement('x-one'));
  one.setAttribute('a', '1');
  document.body.appendChild(one);
  one.remove();
  div.insertAdjacentHTML('beforeend', '<x-one a=2></x-one>');
  customElements.whenDefined('x-one').then(P(() => say('defined')));
  say('custom ' + reactions);
  // A customized built-in element.
  let built = '';
  class XBuilt extends HTMLButtonElement {
    static get observedAttributes() { return L('a'); }
    static disabledFeatures = undefined;
    static formAssociated = false;
    constructor() { super(); built += 'new '; }
    connectedCallback() { built += 'in '; }
    disconnectedCallback() { built += 'out '; }
    adoptedCallback() { built += 'adopted '; }
    attributeChangedCallback(name, was, now) { built += name + now + ' '; }
  }
  customElements.define('x-built', XBuilt, D({ extends: 'button' }));
  const built1 = own(document.createElement('button', D({ is: 'x-built' })));
  built1.setAttribute('a', '1');
  document.body.appendChild(built1);
  const builtDoc = document.implementation.createHTMLDocument('');
  builtDoc.body.appendChild(built1);
  document.adoptNode(built1);
  const built2 = own(new XBuilt());
  const built3 = own(built1.cloneNode(true));
  div.insertAdjacentHTML('beforeend', '<button is=x-built a=2></button>');
  const built4 = own(document.createElementNS('http://www.w3.org/1999/xhtml', 'button', D({ is: 'x-built' })));
  const built5 = own(document.createElement('div'));
  built5.innerHTML = '<button is=x-built></button>';
  customElements.upgrade(own(built5));
  let builtError = '';
  try { built2.attachInternals(); } catch (e) { builtError = e.name; }
  say('built ' + built + built1.outerHTML + ' ' + built2.outerHTML + ' ' + built4.localName + ' ' + customElements.getName(XBuilt) + ' ' + (customElements.get('x-built') === XBuilt) + ' ' +
    (built3.constructor === XBuilt) + ' ' + (built5.firstChild.constructor === XBuilt) + ' ' + builtError);
  // A form-associated custom element.
  class XFace extends HTMLElement {
    static formAssociated = true;
    static disabledFeatures = undefined;
    static observedAttributes = undefined;
    constructor() { super(); this.i = this.attachInternals(); }
    connectedCallback() {}
    disconnectedCallback() {}
    adoptedCallback() {}
    attributeChangedCallback() {}
    formStateRestoreCallback() {}
    formAssociatedCallback(form) { say('face form ' + (form && form.localName)); }
    formResetCallback() { say('face reset'); }
    formDisabledCallback(off) { say('face disabled ' + off); }
  }
  customElements.define('x-face', XFace);
  const faceForm = own(document.createElement('form'));
  const face = own(document.createElement('x-face'));
  face.setAttribute('name', 'fc');
  faceForm.appendChild(face);
  const faceData = new FormData();
  faceData.append('fd', new File(L('f'), 'f.txt'));
  face.i.setFormValue('v', 'state');
  face.i.setValidity(D({ valueMissing: true }), 'missing', undefined);
  face.i.states.add('on');
  face.i.ariaLabel = 'label';
  face.i.ariaOwnsElements = L(face);
  const arp = own(document.createElement('p')), arb = own(document.createElement('b'));
  arb.id = 'arb';
  document.body.append(arp, arb);
  arp.ariaOwnsElements = L(arb, face);
  arp.ariaActiveDescendantElement = arb;
  arp.ariaLabel = 'aria label';
  arp.setAttribute('aria-details', 'arb none');
  say('aria ' + arp.ariaOwnsElements.length + (arp.ariaOwnsElements[0] === arb) + (arp.ariaOwnsElements === arp.ariaOwnsElements) + (arp.ariaActiveDescendantElement === arb) + arp.getAttribute('aria-label') + (arp.ariaDetailsElements[0] === arb) +
    face.i.ariaOwnsElements.length + (face.i.ariaOwnsElements === face.i.ariaOwnsElements) + arp.ariaControlsElements);
  arp.remove();
  arb.remove();
  let faceStates = '';
  face.i.states.forEach(P((v) => { faceStates += v; }));
  say('face ' + face.i.form.localName + ' ' + face.i.willValidate + ' ' + face.i.validity.valueMissing + ' ' + face.i.validationMessage + ' ' +
    face.i.checkValidity() + ' ' + face.i.reportValidity() + ' ' + face.matches(':state(on)') + ' ' + faceStates + ' ' + [...face.i.states.values()].length + ' ' +
    face.i.labels.length + ' ' + face.i.shadowRoot + ' ' + face.i.ariaLabel + ' ' + faceForm.elements.length + ' ' + faceForm.checkValidity());
  face.i.setValidity(D({}));
  face.i.setFormValue(faceData);
  say('face entries ' + [...new FormData(faceForm).keys()].length);
  face.i.states.delete('on');
  face.i.states.clear();
  faceForm.reset();
  face.setAttribute('disabled', '');
  face.remove();
  const host = document.createElement('div');
  const root = host.attachShadow(D({ mode: 'open' }));
  root.innerHTML = '<slot name=s></slot><style>:host { color: blue }</style>';
  host.innerHTML = '<b slot=s>x</b>';
  own(host);
  document.body.appendChild(host);
  root.firstChild.addEventListener('slotchange', P(() => say('slotchange')));
  host.appendChild(document.createElement('i')).slot = 's';
  const sheet = new CSSStyleSheet();
  sheet.replaceSync('b { color: green }');
  root.adoptedStyleSheets = L(sheet);
  say('shadow ' + root.firstChild.assignedNodes().length + ' ' + host.firstChild.assignedSlot.name + ' ' + host.shadowRoot.host.localName + ' ' + root.adoptedStyleSheets.length);
  say('points ' + (document.elementsFromPoint(1, 1).length > 0) + ' ' + (root.elementsFromPoint(1, 1).length > 0) + ' ' + (root.elementFromPoint(1, 1) === document.elementFromPoint(1, 1)));
  const xpr = document.evaluate('//h:body | //h:html', document, D({ lookupNamespaceURI: () => 'http://www.w3.org/1999/xhtml' }), 7), xpe = document.createExpression('//body/@*', null);
  const xpi = new XPathEvaluator().evaluate('//body', document.body, null, 0, null), xpn = xpi.iterateNext();
  say('xpath ' + xpr.snapshotLength + xpr.snapshotItem(1).nodeName + xpr.resultType + xpr.invalidIteratorState + (xpn === document.body) + xpi.iterateNext() + ' ' + (xpe.evaluate(document, 9, xpr).singleNodeValue !== undefined)
    + typeof xpe.evaluate(document, 2).stringValue + document.evaluate('1 + 1', document).numberValue + new XPathEvaluator().createExpression('true()').evaluate(document).booleanValue + (document.createNSResolver(document) === document));
  // A policy and its violation. The policy forbids only the `base` element.
  const ro = own(new ReportingObserver(P((l, o) => {
    for (let i = 0; i < l.length; i++) {
      const r = own(l[i]), b = own(r.body), j = r.toJSON();
      say('report ' + [r.type, r.url, b.effectiveDirective, b.blockedURL, b.documentURL, b.disposition, b.statusCode, b.originalPolicy, b.lineNumber, b.sourceFile, b.sample + b.referrer, j.body.statusCode, b.toJSON().columnNumber, l.length, o === ro, o.takeRecords().length]);
    }
    o.disconnect();
  }), D({ buffered: true, types: L('csp-violation') })));
  ro.observe();
  document.onsecuritypolicyviolation = P((e) => { own(e); say('violation ' + [e.effectiveDirective, e.blockedURI, e.documentURI, e.disposition, e.statusCode, e.originalPolicy]); });
  const violation = own(new SecurityPolicyViolationEvent('v', D({ blockedURI: 'u', lineNumber: 3, disposition: 'report' })));
  say('violation event ' + violation.blockedURI + violation.lineNumber + violation.disposition);
  const policy = own(document.createElement('meta'));
  policy.httpEquiv = 'Content-Security-Policy';
  policy.content = "base-uri 'none'";
  document.head.appendChild(policy);
  const base = own(document.createElement('base'));
  base.href = 'http://b.test/';
  base.nonce = 'n';
  document.head.appendChild(base);
  say('nonce ' + base.nonce);
  // The observers and the walkers.
  new MutationObserver(P((records) => say('mutation ' + records.length + ' ' + records[0].type))).observe(div, D({ childList: true, attributes: true, subtree: true, attributeFilter: L('title', 'id') }));
  div.setAttribute('title', 't');
  new ResizeObserver(P((entries) => say('resize ' + entries.length))).observe(div);
  new IntersectionObserver(P((entries) => say('intersection ' + entries.length))).observe(div);
  const walker = document.createTreeWalker(div, NodeFilter.SHOW_ELEMENT);
  let walked = 0;
  while (walker.nextNode()) walked++;
  const iterator = document.createNodeIterator(div, NodeFilter.SHOW_ELEMENT, D({ acceptNode: P(() => NodeFilter.FILTER_ACCEPT) }));
  while (iterator.nextNode()) walked++;
  const range = own(document.createRange());
  range.selectNodeContents(div.firstChild);
  say('walk ' + walked + ' ' + range.toString() + ' ' + getSelection().rangeCount);
  // The traversals, the ranges, the methods of the tree, the tables, the select elements, and the observers, with
  // nodes that have own members.
  const g = document.createElement('div');
  g.innerHTML = '<p id=g1>one <b>two</b> three</p><p id=g2>four<i>five</i></p><table><tbody><tr><td>c</td></tr></tbody></table>' +
    '<select><optgroup><option>x</option><option value=y>y</option></optgroup></select><dialog>d</dialog><svg><g></g></svg>';
  document.body.appendChild(g);
  own(g);
  const g1 = g.querySelector('#g1'), g2 = g.querySelector('#g2');
  const tw = document.createTreeWalker(g, NodeFilter.SHOW_ALL, D({ acceptNode: P(() => NodeFilter.FILTER_ACCEPT) }));
  let steps = '';
  tw.firstChild(); tw.firstChild(); steps += tw.currentNode.nodeName + ',';
  tw.nextSibling(); steps += tw.currentNode.nodeName + ',';
  tw.previousSibling(); tw.parentNode(); tw.lastChild(); steps += tw.currentNode.nodeName + ',';
  tw.currentNode = g1.firstChild;
  tw.nextNode(); tw.nextNode(); steps += tw.currentNode.nodeName + ',';
  tw.previousNode(); tw.previousNode(); steps += tw.currentNode.nodeName;
  const ni = document.createNodeIterator(g, NodeFilter.SHOW_TEXT);
  let texts = 0;
  while (ni.nextNode()) texts++;
  while (ni.previousNode()) texts++;
  say('traversal ' + steps + ' ' + texts);
  const r = own(document.createRange());
  r.setStart(g1.firstChild, 2);
  r.setEnd(g2.firstChild, 2);
  const rr = own(r.cloneRange());
  rr.setStartBefore(g1);
  rr.setEndAfter(g2);
  say('range ' + r.toString() + ' ' + r.commonAncestorContainer.nodeName + ' ' + r.cloneContents().childNodes.length + ' ' + r.getClientRects().length + ' ' +
    r.intersectsNode(g1) + ' ' + r.comparePoint(g1, 0) + ' ' + r.isPointInRange(g2, 1) + ' ' + r.compareBoundaryPoints(Range.START_TO_END, rr) + ' ' +
    (r.getBoundingClientRect().width >= 0) + ' ' + r.createContextualFragment('<u>u</u>').firstChild.nodeName);
  own(getSelection()).selectAllChildren(g2);
  say('selection ' + getSelection().containsNode(g2.firstChild) + ' ' + getSelection().toString());
  getSelection().removeAllRanges();
  const cut = r.extractContents();
  r.insertNode(document.createElement('hr'));
  own(g);
  const r3 = own(document.createRange());
  r3.selectNodeContents(g2);
  r3.surroundContents(document.createElement('em'));
  r3.selectNode(g2.firstChild);
  r3.deleteContents();
  say('range2 ' + cut.childNodes.length + ' ' + g.textContent);
  own(g);
  const k = g.querySelector('b') || g.querySelector('hr');
  k.before('x');
  k.after('y');
  k.replaceWith(own(document.createElement('s')));
  g1.append('p q');
  own(g);
  g1.lastChild.splitText(1);
  own(g);
  g1.insertAdjacentText('afterend', 't');
  g1.insertAdjacentHTML('beforebegin', '<a>z</a>');
  g1.insertAdjacentElement('afterbegin', own(document.createElement('span')));
  g2.innerText = 'a\nb';
  own(g);
  say('tree ' + g1.lastChild.wholeText + ' ' + g1.isEqualNode(g1.cloneNode(true)) + ' ' + (g1.offsetParent !== undefined) + ' ' + g1.offsetTop + ' ' + g2.childNodes.length + ' ' +
    g.querySelector('g').ownerSVGElement.nodeName + ' ' + g1.tabIndex + ' ' + g.querySelector('select').tabIndex);
  g.querySelector('dialog').showModal();
  g.querySelector('dialog').close('v');
  // The files of a file control.
  const picker = own(document.createElement('input'));
  picker.type = 'file';
  picker.name = 'file';
  const upload = document.createElement('form');
  upload.append(picker);
  say('files ' + picker.files.length + ' ' + picker.value + ' ' + picker.files.item(0) + ' ' + new FormData(upload).get('file').size);
  picker.files = picker.files;
  picker.value = '';
  let names = 0;
  for (const f of structuredClone(picker.files)) names++;
  // The popovers, the commands of the buttons, the dialogs, and the close watchers.
  const top = document.createElement('div');
  top.innerHTML = '<div id=pop popover><button popovertarget=pop2>in</button><input autofocus></div><div id=pop2 popover>2</div><div id=pop3 popover=hint>3</div>' +
    '<button id=inv popovertarget=pop>b</button><button id=com type=button commandfor=mod command=show-modal value=z>c</button><dialog id=mod closedby=any><form method=dialog><button value=f>x</button></form></dialog>';
  document.body.appendChild(top);
  own(top);
  const pop = top.querySelector('#pop'), pop2 = top.querySelector('#pop2'), pop3 = top.querySelector('#pop3'), inv = top.querySelector('#inv'), com = top.querySelector('#com'), mod = top.querySelector('#mod');
  for (const t of ['beforetoggle', 'toggle', 'command', 'cancel', 'close']) top.addEventListener(t, P((e) => say(t + ' ' + e.target.id + ' ' + (e.newState || e.command) + ' ' + (e.source && e.source.id))), true);
  print();
  // The full screen: the host of this test does not support it.
  top.requestFullscreen(D({ navigationUI: 'hide' })).catch(P((e) => say('fullscreen ' + e.name)));
  document.exitFullscreen().catch(P((e) => say('exit ' + e.name)));
  say('fullscreen ' + document.fullscreenEnabled + ' ' + document.fullscreenElement + ' ' + document.fullscreen);
  pop.showPopover();
  pop2.showPopover(D({ source: pop.firstChild }));
  pop3.togglePopover(true);
  pop.togglePopover(D({ force: false }));
  inv.click();
  say('popover ' + pop.matches(':popover-open') + ' ' + pop.popover + ' ' + inv.popoverTargetElement.id + ' ' + inv.popoverTargetAction);
  pop.popover = 'manual';
  pop.hidePopover();
  inv.popoverTargetElement = own(pop2);
  inv.popoverTargetAction = 'show';
  com.click();
  say('command ' + mod.open + ' ' + mod.matches(':modal') + ' ' + mod.closedBy + ' ' + com.command + ' ' + com.type + ' ' + com.commandForElement.id);
  mod.requestClose('r');
  com.commandForElement = own(pop3);
  com.command = 'toggle-popover';
  com.click();
  say('dialog ' + mod.returnValue + ' ' + mod.open + ' ' + pop3.matches(':popover-open'));
  say(new CommandEvent('command', D({ command: '--x', source: com })).command + new ToggleEvent('toggle', D({ newState: 'open', source: com })).source.id);
  const tries = own(new CSSStyleSheet());
  tries.replaceSync('@position-try --t { top: anchor(bottom); position-area: top }');
  const option = own(tries.cssRules[0]);
  own(option.style).left = 'anchor(left)';
  say(option.name + ' ' + option.cssText + ' ' + option.style.positionArea);
  tries.replaceSync('@function --f(--a <length>: 1px, --b) returns type(<length>) { --c: 1px; @media all { result: var(--a) } result: 2px }');
  const fun = own(tries.cssRules[0]), part = own(fun.cssRules[0]);
  say(fun.name + ' ' + fun.returnType + ' ' + fun.getParameters().map((p) => p.name + p.type + p.defaultValue).join());
  own(part.style).setProperty('--c', '3px');
  fun.insertRule('@supports (top: 0) { --d: 4px }', 1);
  fun.deleteRule(2);
  say(part.cssText + ' ' + fun.cssText);
  tries.replaceSync('@font-feature-values One { @styleset { a: 1 2 } }');
  const namesRule = own(tries.cssRules[0]), setNames = own(namesRule.styleset);
  setNames.set('b', L(3, 4));
  setNames.set('c', '5');
  namesRule.fontFamily = 'Two, Three';
  namesRule.swash.set('s', 1);
  say('own feature values ' + [setNames.size, setNames.get('a').length, setNames.has('b'), setNames.delete('a'), [...setNames.keys()].length, [...setNames].length, namesRule.fontFamily, namesRule.type, namesRule.cssText].join('|'));
  setNames.forEach((v, k) => say('feature ' + k + v.length));
  setNames.clear();
  const watch = own(new CloseWatcher(D({ signal: new AbortController().signal })));
  watch.oncancel = P((e) => say('watcher cancel ' + e.cancelable));
  watch.onclose = P(() => say('watcher close'));
  watch.requestClose();
  new CloseWatcher().destroy();
  top.inert = true;
  top.inert = false;
  g1.lastChild.remove();
  const table = g.querySelector('table');
  table.insertRow();
  table.createTHead();
  table.createCaption();
  table.createTFoot();
  table.createTBody();
  own(g);
  table.rows[0].insertCell();
  say('table ' + table.rows.length + ' ' + table.rows[1].rowIndex + ' ' + table.rows[1].sectionRowIndex + ' ' + table.rows[0].cells[1].cellIndex + ' ' + table.tHead.nodeName + ' ' + table.caption.nodeName);
  table.deleteCaption();
  table.deleteRow(0);
  const sel = g.querySelector('select');
  sel.add(own(new Option('z', 'z')), 0);
  sel.add(own(new Option('w', 'w')), sel.options[1]);
  sel.value = 'y';
  say('select ' + sel.selectedIndex + ' ' + sel.value + ' ' + sel.options[3].index + ' ' + sel.options[3].selected + ' ' + sel.options[3].text + ' ' + sel.options[3].label + ' ' + sel.selectedOptions.length + ' ' + sel.length);
  sel.selectedIndex = 0;
  const sr = own(document.createRange());
  sr.selectNodeContents(g2);
  const selection = getSelection();
  selection.removeAllRanges();
  selection.addRange(sr);
  selection.collapse(g2, 0);
  selection.extend(g2, 1);
  const extended = selection.toString();
  selection.setBaseAndExtent(g1, 0, g2, 1);
  say('selection2 ' + extended + ' ' + selection.anchorNode.nodeName + ' ' + selection.focusOffset + ' ' + selection.isCollapsed + ' ' + selection.type + ' ' + selection.direction + ' ' +
    selection.getRangeAt(0).toString().length + ' ' + selection.containsNode(g1, true) + ' ' + selection.rangeCount);
  own(selection.getRangeAt(0));
  selection.collapseToEnd();
  selection.collapseToStart();
  selection.selectAllChildren(g1);
  selection.deleteFromDocument();
  selection.empty();
  own(g);
  new ResizeObserver(P((entries) => say('resize g ' + entries.length))).observe(g1);
  new IntersectionObserver(P((entries) => say('intersection g ' + entries.length)), D({ root: g })).observe(g1);
  // The objects of the bindings that a script holds, with own members, given back to the bindings.
  const od = own(document.createElement('div'));
  od.innerHTML = '<p class="a b" style="color: red" title=t>x</p>';
  document.body.appendChild(od);
  own(od);
  const op = od.firstChild;
  const style = own(op.style);
  style.color = 'blue';
  style.setProperty('margin', '1px');
  style.removeProperty('margin');
  const tokens = own(op.classList);
  tokens.add('c');
  tokens.remove('a');
  tokens.toggle('d');
  tokens.replace('b', 'e');
  const attrs = own(op.attributes);
  const attr = own(attrs.getNamedItem('title'));
  attr.value = 'u';
  const computed = own(getComputedStyle(op));
  say('objects ' + style.cssText + ' ' + tokens.value + ' ' + [...tokens].length + ' ' + attrs.length + ' ' + op.getAttribute('title') + ' ' + computed.getPropertyValue('color') + ' ' +
    op.getAttributeNode('title').value + ' ' + op.hasAttribute('title'));
  const attrNode = own(document.createAttribute('Lang'));
  attrNode.value = 'en';
  const replaced = op.setAttributeNode(attrNode);
  const attrNodeNS = own(document.createAttributeNS('urn:x', 'x:dir'));
  attrs.setNamedItem(attrNodeNS);
  op.setAttributeNodeNS(own(document.createAttributeNS(null, 'data-n')));
  attrs.setNamedItemNS(own(document.createAttribute('data-m')));
  op.removeAttribute('lang');
  say('attr nodes ' + replaced + ' ' + attrNode.value + ' ' + attrNode.ownerElement + ' ' + attrNodeNS.ownerElement.tagName + ' ' + attrNodeNS.ownerDocument.nodeType + ' ' + attrs.length);
  // An `Attr` object is a node.
  const n1 = own(op.getAttributeNodeNS(null, 'data-n'));
  const n2 = own(attrs.getNamedItemNS(null, 'data-m'));
  n1.nodeValue = 'nv';
  n2.textContent = 'tc';
  const attrCopy = own(n1.cloneNode());
  let attrEvents = 0;
  n1.addEventListener('own', P(() => { attrEvents++; }));
  n1.dispatchEvent(new Event('own'));
  let attrError = '';
  try { od.appendChild(n1); } catch (e) { attrError = e.name; }
  say('attr as node ' + n1.nodeType + ' ' + n1.nodeName + ' ' + n1.parentNode + ' ' + n1.childNodes.length + ' ' + n1.isEqualNode(attrCopy) + ' ' + n1.compareDocumentPosition(n2) + ' ' +
    op.compareDocumentPosition(n1) + ' ' + n1.contains(n1) + ' ' + n1.getRootNode().nodeType + ' ' + attrEvents + ' ' + attrError + ' ' + document.importNode(n1).value + ' ' +
    n1.lookupNamespaceURI(null) + ' ' + op.lookupPrefix('urn:none') + ' ' + document.isDefaultNamespace('http://www.w3.org/1999/xhtml'));
  op.setAttributeNS('urn:x', 'x:ns', 'v');
  const nsRead = op.getAttributeNS('urn:x', 'ns') + ' ' + op.hasAttributeNS('urn:x', 'ns');
  op.removeAttributeNS('urn:none', 'ns');
  const removedNode = op.removeAttributeNode(n1);
  const removedItem = attrs.removeNamedItem('data-m');
  const removedNS = attrs.removeNamedItemNS('urn:x', 'ns');
  say('attr removed ' + (removedNode === n1) + ' ' + removedItem.value + ' ' + removedNS.value + ' ' + attrs.length + ' ' + op.hasAttribute('data-n') + ' ' + nsRead);
  let ownEvents = '';
  od.addEventListener('own', P((e) => { own(e); ownEvents += e.type; }));
  od.addEventListener('own', P((e) => { ownEvents += e.detail; e.preventDefault(); }));
  const ownEvent = own(new CustomEvent('own', D({ detail: 1, cancelable: true })));
  say('own event ' + od.dispatchEvent(ownEvent) + ' ' + ownEvents + ' ' + ownEvent.defaultPrevented);
  const ac2 = new AbortController();
  const signal = own(ac2.signal);
  const any = own(AbortSignal.any(L(signal)));
  fetch('/data', D({ signal })).then(P(() => say('signal fetch'))).catch(P((e) => say('signal ' + e.name)));
  ac2.abort();
  say('abort ' + signal.aborted + ' ' + any.aborted + ' ' + signal.reason.name);
  const req = own(new Request('/data', D({ headers: D({ 'x-o': '1' }) })));
  const h2 = own(req.headers);
  fetch(req).then(P((r) => r.text())).then(P((t) => say('own request ' + t + ' ' + h2.get('x-o') + ' ' + req.headers.get('x-o'))));
  fetch(new Request(req)).then(P((r) => own(r).text())).then(P((t) => say('own request copy ' + t)));
  const params = own(new URLSearchParams('a=1&b=2'));
  const u2 = own(new URL('/q', location.href));
  u2.search = '?x=1';
  say('own url ' + params.toString() + ' ' + new URL('r', u2.href).href + ' ' + own(u2.searchParams).get('x'));
  fetch('/post', D({ method: 'POST', body: params })).then(P((r) => r.text())).then(P((t) => say('own params ' + t)));
  const fd = own(new FormData());
  fd.append('k', 'v');
  const b2 = own(new Blob(L('own blob')));
  fd.append('b', b2, 'b.txt');
  say('own form ' + new URLSearchParams(L(L('k', fd.get('k')))).toString() + ' ' + [...fd.keys()].length);
  fetch('/post', D({ method: 'POST', body: fd })).then(P((r) => r.text())).then(P((t) => say('own form post ' + t)));
  new Blob(L(b2, 'x')).text().then(P((t) => say('own blob ' + t)));
  const ofc = own(new File(L('of'), 'o.txt', D({ type: 'c/d', lastModified: 4 })));
  const ocl = structuredClone(D({ list: L(b2, ofc) })).list;
  Promise.all(ocl.map(P((x) => x.text()))).then(P((t) => say('own blob clone ' + t.join() + ' ' + ocl[1].name + ' ' + ocl[1].lastModified + ' ' + ocl[1].type)));
  b2.slice(4).text().then(P((t) => say('own slice ' + t)));
  const b2url = URL.createObjectURL(b2);
  fetch(b2url).then(P((r) => r.text())).then(P((t) => { say('own blob url ' + t); URL.revokeObjectURL(b2url); }));
  const reader2 = new FileReader();
  reader2.onload = P(() => say('own reader ' + reader2.result));
  reader2.readAsText(b2);
  new Response(b2).text().then(P((t) => say('own response blob ' + t)));
  fetch('/post', D({ method: 'POST', body: b2 })).then(P((r) => r.text())).then(P((t) => say('own blob post ' + t)));
  const res2 = own(new Response('r2'));
  own(res2.clone()).text().then(P((t) => say('own response ' + t)));
  const rs = own(new ReadableStream(D({ start: P((c) => { c.enqueue(new Uint8Array([104, 105])); c.close(); }) })));
  new Response(rs).text().then(P((t) => say('own stream ' + t)));
  const ts = own(new TransformStream());
  own(ts.readable);
  own(ts.writable);
  const ws = own(new WritableStream(D({ write: P(() => {}) })));
  const rs2 = own(new ReadableStream(D({ start: P((c) => { c.enqueue('s'); c.close(); }) })));
  rs2.pipeThrough(pair(ts)).pipeTo(ws).then(P(() => say('own pipe')));
  const rs3 = own(new ReadableStream(D({ start: P((c) => { c.enqueue('t'); c.close(); }) })));
  const reader3 = own(rs3.getReader());
  reader3.read().then(P((x) => { say('own read ' + x.value); reader3.releaseLock(); }));
  // Byte streams: the views, the controller, the request, and the readers have own members.
  const bs = own(new ReadableStream(D({ type: 'bytes', pull: P((c) => {
    own(c);
    const q = own(c.byobRequest);
    own(q.view);
    q.view[0] = 104;
    q.view[1] = 105;
    q.respond(2);
    c.enqueue(own(new Uint8Array([33])));
    c.close();
  }) })));
  const br = own(bs.getReader(D({ mode: 'byob' })));
  br.read(own(new Uint8Array(4)), D({ min: 2 })).then(P((x) => {
    say('own byob ' + x.value[0] + ' ' + x.value[1] + ' ' + x.done);
    return br.read(own(new DataView(new ArrayBuffer(2))));
  })).then(P((x) => { say('own byob2 ' + x.value.getUint8(0) + ' ' + x.value.byteLength); return br.read(own(new Uint8Array(1))); }))
    .then(P((x) => { say('own byob3 ' + x.done + ' ' + x.value.byteLength); br.releaseLock(); }));
  const bs2 = own(new ReadableStream(D({ type: 'bytes', autoAllocateChunkSize: 8, pull: P((c) => {
    const q = own(c.byobRequest);
    const v = own(new Uint8Array(q.view.buffer, q.view.byteOffset, 1));
    v[0] = 107;
    q.respondWithNewView(v);
    c.close();
  }) })));
  own(bs2.getReader()).read().then(P((x) => say('own auto ' + x.value[0] + ' ' + x.value.byteLength)));
  const [bt1, bt2] = own(new Blob(L('ab')).stream()).tee();
  new Response(own(bt1)).text().then(P((t) => say('own byte tee ' + t)));
  own(own(bt2).getReader(D({ mode: 'byob' }))).read(own(new Uint8Array(1))).then(P((x) => say('own byte tee2 ' + x.value[0])));
  const mc = new MessageChannel(), mc2 = new MessageChannel();
  own(mc.port1);
  own(mc.port2);
  own(mc2.port1);
  mc.port1.onmessage = P((e) => say('own port ' + e.data + ' ' + e.ports.length));
  mc.port2.postMessage(1, L(mc2.port1));
  const cv = own(document.createElement('canvas'));
  cv.width = cv.height = 2;
  const ctx = own(cv.getContext('2d'));
  const grad = own(ctx.createLinearGradient(0, 0, 2, 0));
  grad.addColorStop(0, 'red');
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, 2, 2);
  const pth = own(new Path2D('M0 0L2 2'));
  ctx.stroke(pth);
  const imageData = own(ctx.getImageData(0, 0, 1, 1));
  ctx.putImageData(imageData, 1, 1);
  ctx.filter = 'blur(1px) drop-shadow(1px 1px currentColor)';
  ctx.drawImage(cv, 0, 0);
  ctx.filter = 'none';
  const pattern = own(ctx.createPattern(cv, 'repeat'));
  ctx.fillStyle = pattern;
  say('own canvas ' + ctx.isPointInPath(pth, 0, 0) + ' ' + imageData.data[0] + ' ' + (ctx.fillStyle === pattern) + ' ' + (cv.toDataURL().length > 0));
  const sh = own(new CSSStyleSheet());
  sh.replaceSync('p { color: green }');
  sh.insertRule('i { color: red }', 0);
  own(sh.cssRules[0]);
  document.adoptedStyleSheets = L(sh);
  say('own sheet ' + sh.cssRules.length + ' ' + document.adoptedStyleSheets.length + ' ' + sh.cssRules[0].cssText);
  document.adoptedStyleSheets = L();
  const partRange = own(document.createRange());
  partRange.setStart(op.firstChild, 0);
  partRange.setEnd(op.firstChild, 1);
  say('own rects ' + [...op.getClientRects(), ...partRange.getClientRects(), partRange.getBoundingClientRect()].map(P((r) => own(r).height)).join(' '));
  // The names of the window. A name of an element is not a property of the window for the bindings.
  const named = ['namedOne', 'namedTwo', 'namedTwo', 'document', '$', 'S', 'hooks'].map(P((id) => { const e = own(document.createElement('i')); e.id = id; document.body.append(e); return e; }));
  say('window names ' + [window.namedOne === named[0], namedTwo.length, window.document === document, 'namedNone' in window].join(' '));
  for (let i = 0; i < named.length; i++) named[i].remove();
  const ruleSheet = own(new CSSStyleSheet());
  ruleSheet.replaceSync('b, i { color: red; margin: 1px 2px; @starting-style { color: blue } }');
  const styleRule = own(ruleSheet.cssRules[0]), blockStyle = own(styleRule.style);
  blockStyle.color = 'blue';
  blockStyle.setProperty('padding', '1px', 'important');
  blockStyle.removeProperty('margin-top');
  styleRule.selectorText = 'u';
  const lineOf = P((text) => text.replace(/\s+/g, ' '));
  say('own style rule ' + styleRule.selectorText + ' ' + lineOf(styleRule.cssText) + ' ' + blockStyle.length + ' ' + blockStyle[0] + ' ' + [...blockStyle].length + ' ' + blockStyle.item(1) + ' ' + blockStyle.getPropertyPriority('padding') + ' ' +
    (blockStyle.parentRule === styleRule));
  styleRule.style = 'border: 1px solid red';
  say('own style rule2 ' + blockStyle.cssText + ' ' + blockStyle.borderTop + ' ' + blockStyle.webkitTransform + blockStyle.cssFloat);
  say('own computed ' + (computed.length > 100) + ' ' + computed[0] + ' ' + computed.item(1) + ' ' + computed.margin + ' ' + computed.borderTop + ' ' + computed.getPropertyValue('inset') + ' ' + computed.marginInlineStart);
  const lsh = own(new CSSStyleSheet());
  lsh.replaceSync('@import url(x.css) layer(i); @layer a, b; @layer a { p { color: red } }');
  const lb = own(lsh.cssRules[1]);
  say('own layer rules ' + lsh.cssRules.length + ' ' + own(lsh.cssRules[0]).nameList.length + ' ' + lb.name + ' ' + own(lb.cssRules[0]).parentRule.name);
  const ssh = own(new CSSStyleSheet());
  ssh.replaceSync('@starting-style { p { color: red } }');
  const sb = own(ssh.cssRules[0]);
  say('own starting rule ' + sb.cssRules.length + ' ' + (own(sb.cssRules[0]).parentRule === sb));
  const scopeSheet = own(new CSSStyleSheet());
  scopeSheet.replaceSync('@scope (p) to (.x) { b { color: red } }');
  const scopeRule = own(scopeSheet.cssRules[0]);
  say('own scope rule ' + scopeRule.start + ' ' + scopeRule.end + ' ' + scopeRule.insertRule('> i { top: 0 }', 1) + ' ' + scopeRule.cssRules.length);
  own(scopeRule.cssRules[1]).selectorText = ':scope > u';
  scopeRule.deleteRule(0);
  say('own scope rule2 ' + scopeRule.cssText + ' ' + CSS.supports('selector(a:has(b))') + CSS.supports('font-format(woff2)'));
  CSS.registerProperty({ name: '--own-length', syntax: '<length>', inherits: false, initialValue: '2px' });
  scopeSheet.replaceSync('@property --own-number { syntax: "<number>"; inherits: true; initial-value: 1 }');
  const propertyRule = own(scopeSheet.cssRules[0]);
  say('own property rule ' + [propertyRule.name, propertyRule.syntax, propertyRule.inherits, propertyRule.initialValue, propertyRule.cssText].join());
  scopeSheet.replaceSync('@container own (width > 1px) { b { color: red } }');
  const containerRule = own(scopeSheet.cssRules[0]);
  say('own container rule ' + [containerRule.conditionText, containerRule.containerName, containerRule.containerQuery, containerRule.insertRule('i { top: 0 }', 1), containerRule.cssRules.length].join());
  containerRule.deleteRule(0);
  const csh = own(new CSSStyleSheet());
  csh.replaceSync('@layer l { @counter-style cs { system: cyclic; symbols: a b; suffix: ")" } }');
  const cr = own(own(csh.cssRules[0]).cssRules[0]);
  cr.suffix = '"]"';
  cr.system = 'numeric';
  cr.name = 'renamed';
  say('own counter rule ' + [cr.name, cr.system, cr.symbols, cr.additiveSymbols, cr.negative, cr.prefix, cr.suffix, cr.range, cr.pad, cr.speakAs, cr.fallback, cr.type].join('|') + ' ' + lineOf(csh.cssRules[0].cssText));
  const rsh = own(new CSSStyleSheet());
  rsh.replaceSync('@namespace z "u"; @media print, screen { p { top: 0 } } @supports (top:0) { p { top: 0 } } @keyframes kf { from { top: 0 } 50% { top: 1px } } @font-face { font-family: zz; src: url(z.ttf) } @page a:first { margin: 1px } p { top: 0; b { top: 1px } left: 0 }');
  const [nsRule, mediaRule, supportsRule, framesRule, faceRule, pageRule, nestRule] = [...rsh.cssRules].map(P((r) => own(r)));
  const ruleMedia = own(mediaRule.media);
  ruleMedia.appendMedium('(width > 1px)');
  ruleMedia.deleteMedium('print');
  say('own media rule ' + [mediaRule.conditionText, ruleMedia.length, ruleMedia.item(1), ruleMedia[0], String(ruleMedia), mediaRule.insertRule('i { }', 1), lineOf(mediaRule.cssText)].join('|'));
  mediaRule.deleteRule(0);
  ruleMedia.mediaText = 'all';
  mediaRule.media = 'tv';
  framesRule.appendRule('to { top: 2px }');
  framesRule.deleteRule('50%');
  framesRule.name = 'a b';
  const oneFrame = own(framesRule.findRule('to'));
  oneFrame.keyText = '90%';
  oneFrame.style.left = '1px';
  say('own rules ' + [nsRule.namespaceURI, nsRule.prefix, supportsRule.conditionText, framesRule.name, framesRule.length, framesRule[1] === oneFrame, lineOf(framesRule.cssText), own(faceRule.style).getPropertyValue('src'), faceRule.cssText, pageRule.selectorText, pageRule.cssText].join('|'));
  pageRule.selectorText = ':left';
  nestRule.insertRule('> u { }', 1);
  const nestedPart = own(nestRule.cssRules[2]);
  nestedPart.style.left = '3px';
  own(nestRule.cssRules[0]).selectorText = '+ b';
  say('own nested rules ' + [nestRule.cssRules.length, nestedPart.parentRule === nestRule, nestedPart.parentStyleSheet === rsh, lineOf(nestRule.cssText)].join('|'));
  nestRule.deleteRule(0);
  const impStyle = document.createElement('style');
  impStyle.textContent = '@import "data:text/css,h6{top:0}" screen; @page { top: 0; @top-left { left: 1px } }';
  document.head.append(impStyle);
  const impSheet = own(impStyle.sheet), impList = own(impSheet.cssRules), impRule = own(impList.item(0)), impOf = own(impRule.styleSheet);
  impOf.insertRule('h6 { left: 0 }', 1);
  own(impOf.cssRules[0]).style.top = '5px';
  impRule.media = 'all';
  own(impSheet.media).appendMedium('tv');
  own(impSheet.media).appendMedium('screen');
  const marginRule = own(own(impList[1]).cssRules[0]);
  marginRule.style.right = '2px';
  marginRule.style = 'left: 4px';
  impList[1].insertRule('@top-right { top: 0 }', 1);
  impList[1].deleteRule(1);
  say('own import ' + [impOf.ownerRule === impRule, impOf.parentStyleSheet === impSheet, impOf.ownerNode, impOf.media.mediaText, impOf.href, impSheet.ownerRule, impSheet.media.mediaText, impList.length, [...impList].length, marginRule.name, lineOf(impList[1].cssText), impOf.cssRules.length].join('|'));
  impStyle.remove();
  const ac3 = new AbortController();
  let listened = '';
  od.addEventListener('lone', P(() => { listened += 'l'; }), D({ signal: own(ac3.signal) }));
  od.dispatchEvent(new Event('lone'));
  ac3.abort();
  od.dispatchEvent(new Event('lone'));
  const ac4 = new AbortController();
  const rs4 = new ReadableStream(D({ pull: P(() => {}) }));
  rs4.pipeTo(new WritableStream(), D({ signal: own(ac4.signal) })).catch(P((e) => say('own pipe abort ' + e.name)));
  ac4.abort();
  const p2 = own(new Path2D());
  p2.addPath(pth);
  const m = own(new DOMMatrix());
  const p3 = own(new Path2D());
  p3.addPath(p2, m);
  ctx.setTransform(m);
  const rect = own(op.getBoundingClientRect());
  say('own more ' + listened + ' ' + rect.width + ' ' + m.a);
  own(od.style).cssText = 'color: red';
  new XMLSerializer().serializeToString(od);
  new ResizeObserver(P((entries) => { own(entries[0]); say('own resize ' + entries[0].target.nodeName); })).observe(op);
  new MutationObserver(P((records) => { own(records[0]); say('own mutation ' + records[0].type); })).observe(op, D({ attributes: true }));
  op.setAttribute('lang', 'en');
  const ioe = own(new IntersectionObserverEntry(D({ time: 1, rootBounds: null, boundingClientRect: D({ width: 2 }), intersectionRect: D({}), isIntersecting: true, intersectionRatio: 1, target: op })));
  say('own entry ' + ioe.boundingClientRect.width + ' ' + ioe.target.nodeName + ' ' + ioe.rootBounds + ' ' + ioe.isIntersecting);
  // Documents.
  const parsed = new DOMParser().parseFromString('<a><b/></a>', 'application/xml');
  const made = own(document.implementation.createHTMLDocument('t'));
  own(parsed);
  say('documents ' + parsed.documentElement.localName + ' ' + made.title + ' ' + new XMLSerializer().serializeToString(parsed));
  const template = document.createElement('template');
  template.innerHTML = '<p>in</p>';
  own(template);
  say('template ' + template.content.firstChild.localName + ' ' + document.importNode(template.content, true).childNodes.length);
  // A selection with a range of the script, and the paths of `surroundContents` and `insertNode` for a text
  // boundary and for a node that has a parent.
  const rg = own(document.createElement('div'));
  rg.innerHTML = '<p>ab</p><p>cd</p>';
  document.body.appendChild(rg);
  own(rg);
  const rgr = own(document.createRange());
  rgr.setStart(rg.firstChild.firstChild, 1);
  rgr.setEnd(rg.firstChild.firstChild, 2);
  const rgs = getSelection();
  rgs.removeAllRanges();
  rgs.addRange(rgr);
  say('selection3 ' + rgs.anchorNode.nodeName + ' ' + rgs.anchorOffset + ' ' + rgs.focusNode.nodeName + ' ' + rgs.focusOffset + ' ' + rgs.isCollapsed + ' ' + rgs.type + ' ' + rgs.direction);
  say('selection5 ' + rgs.toString() + ' ' + rgs.containsNode(rg.firstChild) + ' ' + rgs.containsNode(rg.firstChild, true));
  rgs.deleteFromDocument();
  rgs.removeAllRanges();
  rgs.addRange(rgr);
  rgs.extend(rg.lastChild, 0);
  rgs.setPosition(rg.lastChild, 0);
  say('selection4 ' + rgs.anchorNode.nodeName + ' ' + rgs.type);
  rgs.modify('extend', 'backward', 'character');
  rgs.modify('move', 'right', 'lineboundary');
  const srs = own(new StaticRange(D({ startContainer: rg.firstChild, startOffset: 1, endContainer: rg.lastChild, endOffset: 0 })));
  const hg = own(new Highlight(srs)), hgr = own(CSS.highlights);
  hg.add(rgr).priority = 2;
  hg.type = 'grammar-error';
  hgr.set('ops', hg).set('ops2', hg);
  let hgs = '';
  hg.forEach((r, k, h) => { hgs += r === k && h === hg ? 'r' : 'x'; });
  hgr.forEach((h, name, all) => { hgs += name + (h === hg && all === hgr); });
  say('highlights ' + hg.size + hg.has(srs) + hg.priority + hg.type + ' ' + hgr.size + hgr.has('ops') + (hgr.get('ops') === hg) + ' ' + hgs + ' ' + hg.entries().next().value.length + hg.keys().next().done
    + hg.values().next().done + hgr.entries().next().value[0] + hgr.keys().next().value + hgr.values().next().done + hgr.highlightsFromPoint(1, 1, D({ shadowRoots: L() })).length);
  hg.delete(srs); hgr.delete('ops2'); hg.clear(); hgr.clear();
  say('highlights ' + hg.size + hgr.size);
  const sre = own(new InputEvent('beforeinput', D({ targetRanges: L(srs) })));
  const idt = own(new DataTransfer());
  idt.setData('text/plain', 'q');
  const idi = own(idt.items), idf = own(new File(L('abc'), 'd.txt'));
  const idv = own(idi.add(idf)), ids = own(idi.add('s', 'a/b'));
  ids.getAsString(() => 0);
  say('transfer items ' + idi.length + ' ' + idv.kind + idv.type + ' ' + idv.getAsFile().size + ' ' + ids.kind + ids.type + ' ' + idt.files.length + ' ' + idt.types.length + ' ' + idt.getData('url'));
  idi.remove(2);
  idt.setData('x/y', 'q');
  idt.clearData('x/y');
  idt.setDragImage(rg, 0, 0);
  const dge = own(new DragEvent('drop', D({ dataTransfer: idt, clientX: 3 })));
  say('drag ' + dge.dataTransfer.items.length + ' ' + dge.clientX + ' ' + rg.draggable);
  rg.draggable = false;
  idi.clear();
  idt.setData('text/plain', 'q');
  say('input transfer ' + own(new InputEvent('input', D({ dataTransfer: idt }))).dataTransfer.getData('text/plain'));
  const cme = own(new CompositionEvent('compositionupdate', D({ data: 'ni', bubbles: true })));
  say('composition ' + cme.data + ' ' + cme.bubbles + ' ' + cme.detail);
  say('static range ' + srs.startContainer.nodeName + ' ' + srs.startOffset + ' ' + srs.endOffset + ' ' + srs.collapsed + ' ' + sre.getTargetRanges().length + ' ' + rgr.collapsed);
  rgs.removeAllRanges();
  rgr.surroundContents(own(document.createElement('u')));
  rgr.collapse(true);
  rgr.insertNode(rg.lastChild);
  rg.prepend('z');
  rg.replaceChildren(...rg.childNodes);
  say('range3 ' + rg.innerHTML);
  // The members of the character data, of the documents that a script made, and of the other binding objects.
  const tx = own(document.createTextNode('abc'));
  const txLength = tx.length, txPart = tx.substringData(1, 1);
  tx.appendData('d'); tx.insertData(0, 'x'); tx.deleteData(0, 1); tx.replaceData(0, 1, 'y');
  console.log(tx);
  const md = own(document.implementation.createHTMLDocument('m'));
  const xd = own(new DOMParser().parseFromString('<a/>', 'application/xml'));
  say('data ' + txLength + ' ' + txPart + ' ' + tx.data + ' ' + (md.documentURI === md.URL) + ' ' + md.defaultView + ' ' + md.doctype.name + ' ' +
    md.importNode(tx).data + ' ' + md.adoptNode(document.createElement('i')).nodeName + ' ' + xd.createCDATASection('c').data);
  // The XML fragment parser: the setters of an element of an XML document.
  const xr = own(xd.documentElement);
  xr.innerHTML = '<b/>';
  own(xr.firstChild).outerHTML = '<c/>';
  xr.insertAdjacentHTML('beforeend', '<d/>');
  const xg = own(xd.createRange());
  xg.selectNodeContents(xr);
  say('xml fragment ' + xr.innerHTML + ' ' + xg.createContextualFragment('<e/>').firstChild.nodeName);
  const mx = new XMLHttpRequest();
  mx.open('POST', '/post');
  mx.onload = P(() => say('xhr document ' + mx.responseText));
  mx.send(md);
  const mxx = new XMLHttpRequest();
  mxx.open('POST', '/post');
  mxx.onload = P(() => say('xhr xml document ' + mxx.responseText));
  mxx.send(xd);
  const titled = own(document.createElement('style'));
  titled.title = 'T';
  document.head.appendChild(titled);
  say('sheet title ' + titled.sheet.title);
  const ac5 = new AbortController();
  ac5.abort();
  fetch('/data', D({ signal: own(ac5.signal) })).catch(P((e) => say('aborted fetch ' + e.name)));
  const kev = own(new KeyboardEvent('keypress', D({ key: 'a' })));
  const gm = own(new DOMMatrix());
  gm.scale3dSelf(2);
  say('members ' + kev.which + ' ' + kev.charCode + ' ' + String(own(op.classList)) + ' ' + JSON.stringify(own(new DOMRect(1, 2, 3, 4))).length + ' ' +
    JSON.stringify(own(new DOMPoint(1))).length + ' ' + JSON.parse(JSON.stringify(gm)).m11 + ' ' + JSON.stringify(own(performance.mark('pm'))).includes('pm') + ' ' +
    ctx.createImageData(own(new ImageData(2, 1))).width);
  const late = own(document.createElement('x-late'));
  late.setAttribute('b', '1');
  document.body.appendChild(late);
  customElements.define('x-late', class extends HTMLElement {
    static get observedAttributes() { return L('b'); }
    static disabledFeatures = undefined;
    static formAssociated = false;
    adoptedCallback() {}
    connectedCallback() {}
    disconnectedCallback() {}
    attributeChangedCallback(name, was, now) { say('upgrade ' + name + now); }
  });
  const sf = own(document.createElement('form'));
  sf.innerHTML = '<button>s</button><input name=t>';
  own(sf);
  document.body.appendChild(sf);
  sf.addEventListener('submit', P((e) => { e.preventDefault(); say('submit ' + (e.submitter === sf.firstChild)); }));
  sf.requestSubmit(sf.firstChild);
  try { sf.requestSubmit(sf.lastChild); } catch (e) { say('submitter ' + e.name); }
  // Canvas.
  const canvas = own(document.createElement('canvas'));
  canvas.width = canvas.height = 4;
  const cx = canvas.getContext('2d');
  cx.fillStyle = '#f00';
  cx.fillRect(0, 0, 4, 4);
  const gradient = cx.createLinearGradient(0, 0, 4, 0);
  gradient.addColorStop(0, 'red');
  cx.setLineDash([1, 2]);
  const path = new Path2D('M0 0L4 4');
  cx.stroke(path);
  say('canvas ' + cx.getImageData(0, 0, 1, 1).data[0] + ' ' + canvas.toDataURL().length + ' ' + cx.getLineDash().length);
  canvas.toBlob(P((b) => say('canvas blob ' + b.type)));
  // The SVG DOM.
  {
  const sv = own(document.createElement('div'));
  sv.innerHTML = '<svg width=100 height=50 viewBox="0 0 100 50"><g transform="translate(1 2)"><rect x=1 y=2 width="10%" height=1em /><polygon points="0,0 4,0 4,3"/></g><path d="M0 0H10"/><text x="1 2" y=20>ab</text><linearGradient id=sg href=#x></linearGradient><marker orient=45 /><set attributeName=x to=2 /></svg>';
  document.body.appendChild(sv);
  own(sv);
  const [svg, sg, srect, spoly, spath, stext, sgrad, smark] = L(sv.firstChild, sv.querySelector('g'), sv.querySelector('rect'), sv.querySelector('polygon'), sv.querySelector('path'), sv.querySelector('text'), sv.querySelector('linearGradient'), sv.querySelector('marker'));
  const six = (m) => { own(m); return m.a + ',' + m.b + ',' + m.c + ',' + m.d + ',' + m.e + ',' + m.f; };
  const slen = own(own(srect.width).baseVal);
  slen.value = 20;
  slen.convertToSpecifiedUnits(5);
  slen.newValueSpecifiedUnits(2, 30);
  const st = own(own(sg.transform).baseVal), st0 = own(st.getItem(0));
  st0.setTranslate(3, 4);
  const strans = own(svg.createSVGTransform());
  strans.setRotate(90, 0, 0);
  st.appendItem(strans);
  st.insertItemBefore(own(svg.createSVGTransformFromMatrix(own(svg.createSVGMatrix()))), 0);
  st.replaceItem(own(svg.createSVGTransform()), 0);
  st.removeItem(0);
  say('svg lists ' + slen.value + ' ' + slen.valueAsString + ' ' + sg.getAttribute('transform') + ' ' + six(st0.matrix) + ' ' + six(own(st.consolidate()).matrix) + ' ' + st.numberOfItems + ' ' + [...st].length);
  const sp = own(spoly.points), sp1 = own(sp.getItem(1));
  sp1.x = 5;
  const spt = own(svg.createSVGPoint());
  sp.appendItem(spt);
  spt.y = 9;
  say('svg points ' + spoly.getAttribute('points') + ' ' + own(spt.matrixTransform(own(svg.getScreenCTM()))).y.toFixed(0).length + ' ' + (spoly.animatedPoints === sp));
  const sbox = own(own(svg.viewBox).baseVal);
  sbox.width = 50;
  own(svg.preserveAspectRatio).baseVal.align = 1;
  own(srect.className).baseVal = 'k';
  own(sgrad.href).baseVal = '#y';
  own(smark.orientAngle).baseVal.newValueSpecifiedUnits(2, 30);
  smark.setOrientToAuto();
  const snum = own(svg.createSVGNumber()), sang = own(svg.createSVGAngle()), slen2 = own(svg.createSVGLength());
  snum.value = 3; sang.valueAsString = '3rad'; slen2.valueAsString = '2cm';
  say('svg values ' + svg.getAttribute('viewBox') + ' ' + svg.getAttribute('preserveAspectRatio') + ' ' + srect.getAttribute('class') + ' ' + sgrad.getAttribute('href') + ' ' + smark.getAttribute('orient') + ' ' + snum.value + ' ' + sang.unitType + ' ' + slen2.unitType);
  const sb = own(sg.getBBox()), spp = own(spath.getPointAtLength(4));
  say('svg geometry ' + sb.width + ' ' + six(srect.getCTM()) + ' ' + spath.getTotalLength() + ' ' + spp.x + ' ' + spath.isPointInFill(D({ x: 4, y: 0 })) + ' ' + spath.isPointInStroke(D({ x: 1, y: 0 })) + ' ' + srect.ownerSVGElement.nodeName + ' ' + srect.viewportElement.nodeName + ' ' + srect.nearestViewportElement.nodeName + ' ' + srect.farthestViewportElement.nodeName + ' ' + own(srect.getBoundingClientRect()).height);
  own(own(stext.x).baseVal).getItem(1).value = 7;
  say('svg text ' + stext.getAttribute('x') + ' ' + stext.getNumberOfChars() + ' ' + stext.getComputedTextLength() + ' ' + stext.getSubStringLength(0, 1) + ' ' + own(stext.getStartPositionOfChar(1)).x + ' ' + own(stext.getEndPositionOfChar(0)).x + ' ' + own(stext.getExtentOfChar(0)).width + ' ' + stext.getRotationOfChar(0) + ' ' + stext.getCharNumAtPosition(D({ x: 2, y: 20 })) + ' ' + own(stext.textLength).baseVal.value + ' ' + svg.getElementById('sg').nodeName);
  try { st.getItem(9); } catch (e) { say('svg error ' + e.name); }
  const sset = own(svg.lastChild);
  svg.pauseAnimations(); svg.setCurrentTime(2); sset.beginElement(); sset.beginElementAt(1); sset.endElement(); sset.endElementAt(1);
  say('svg clock ' + svg.getCurrentTime() + ' ' + svg.animationsPaused() + ' ' + sset.targetElement.nodeName);
  sset.setAttribute('href', '#sg');
  svg.unpauseAnimations();
  say('svg target ' + sset.targetElement.nodeName);
  }
  // OffscreenCanvas and ImageBitmap.
  const oc = own(new OffscreenCanvas(4, 4));
  const og = own(oc.getContext('2d', D({ alpha: true })));
  og.fillStyle = '#f00';
  og.fillRect(0, 0, 4, 4);
  og.stroke(path);
  og.drawImage(canvas, 0, 0);
  cx.drawImage(oc, 0, 0);
  oc.convertToBlob(D({ type: 'image/png' })).then(P((b) => createImageBitmap(own(b)))).then(P((b) => say('offscreen blob ' + b.width)));
  createImageBitmap(oc, 0, 0, 2, 2, D({ resizeWidth: 4, resizeQuality: 'pixelated', imageOrientation: 'flipY' })).then(P((b) => {
    own(b);
    cx.drawImage(b, 0, 0);
    cx.createPattern(b, 'repeat');
    const copy = structuredClone(D({ b })).b;
    const moved = structuredClone(b, D({ transfer: L(b) }));
    const renderer = own(own(document.createElement('canvas')).getContext('bitmaprenderer'));
    renderer.transferFromImageBitmap(moved);
    copy.close();
    say('bitmap ' + b.width + ' ' + copy.width + ' ' + moved.width + ' ' + renderer.canvas.width);
  }));
  createImageBitmap(own(new ImageData(2, 2))).then(P((b) => say('bitmap data ' + b.width)));
  createImageBitmap(canvas).then(P((b) => say('bitmap canvas ' + b.height)));
  const placeholder = own(document.createElement('canvas'));
  const controlled = own(placeholder.transferControlToOffscreen());
  const movedCanvas = structuredClone(controlled, D({ transfer: L(controlled) }));
  movedCanvas.width = 5;
  movedCanvas.getContext('2d').fillRect(0, 0, 1, 1);
  say('offscreen ' + og.getImageData(0, 0, 1, 1).data[0] + ' ' + oc.transferToImageBitmap().width + ' ' + controlled.width + ' ' + movedCanvas.width + ' ' + placeholder.width);
  // Fonts.
  const ff = own(new FontFace('Ops', new Uint8Array(L(0, 1, 0, 0)), D({ weight: 'bold', unicodeRange: 'U+0-7F' })));
  const ffu = own(new FontFace('OpsUrl', 'url(data:font/ttf;base64,AAEAAKq7)', D({ style: 'italic' })));
  const fonts = own(document.fonts);
  fonts.add(ff);
  fonts.add(ffu);
  ff.weight = '300';
  ffu.family = 'OpsUrl2';
  let fontEach = 0;
  fonts.forEach(P(() => { fontEach++; }));
  fonts.onloadingdone = P(() => {});
  ffu.load().catch(P((e) => say('font load ' + e.name + ' ' + ffu.status)));
  fonts.load('20px OpsUrl2', 'a').catch(P((e) => say('fonts load ' + e.name)));
  say('fonts ' + ff.status + ' ' + ff.weight + ' ' + ffu.style + ' ' + fonts.size + ' ' + fonts.has(ff) + ' ' + fontEach + ' ' + [...fonts.values()].length + ' ' +
    [...fonts.entries()].length + ' ' + [...fonts].length + ' ' + fonts.check('20px Ops', 'a') + ' ' + fonts.check('20px Nothing'));
  fonts.ready.then(P((set) => say('fonts ready ' + set.size)));
  fonts.delete(ffu);
  fonts.clear();
  const fev = own(new FontFaceSetLoadEvent('loadingdone', D({ fontfaces: L(ff) })));
  say('font event ' + fev.fontfaces.length + ' ' + (fev.fontfaces[0] === ff));
  // Animations.
  const animEl = own(document.createElement('div'));
  document.body.append(animEl);
  const anim = own(animEl.animate(L(D({ opacity: '0', easing: 'ease-in' }), D({ opacity: '1', offset: 1 })), D({ duration: 1000, fill: 'both', id: 'ops', composite: 'add' })));
  const effect = own(anim.effect);
  anim.onfinish = P((e) => say('animation finish ' + anim.playState + ' ' + e.currentTime));
  anim.ready.then(P(() => say('animation ready ' + anim.pending)));
  anim.finished.then(P(() => say('animation finished')));
  effect.updateTiming(D({ duration: 500, easing: 'steps(2)' }));
  effect.setKeyframes(D({ width: L('10px', '20px'), offset: L(0, 1) }));
  effect.composite = 'replace';
  const anim2 = own(new Animation(own(new KeyframeEffect(animEl, null, 100)), own(document.timeline)));
  anim2.effect = own(new KeyframeEffect(effect));
  anim2.play();
  anim2.pause();
  anim2.reverse();
  anim2.updatePlaybackRate(2);
  anim2.playbackRate = 1;
  anim2.currentTime = 10;
  anim2.startTime = 0;
  anim2.persist();
  anim2.id = 'two';
  anim2.oncancel = P((e) => say('animation cancel ' + e.type));
  const sheetEl = document.createElement('style');
  sheetEl.textContent = '@keyframes opsk { to { opacity: 0 } } .opsk { animation: opsk 1s; transition: height 1s }';
  document.head.append(sheetEl);
  animEl.style.height = '10px';
  animEl.className = 'opsk';
  const cssAnim = own(animEl.getAnimations()[0]);
  animEl.style.height = '50px';
  const cssMove = own(animEl.getAnimations()[0]);
  cssAnim.effect.updateTiming(D({ iterations: 2 }));
  say('animations ' + anim.id + ' ' + anim.playState + ' ' + effect.getTiming().duration + ' ' + effect.getComputedTiming().progress + ' ' + effect.getKeyframes().length + ' ' + effect.target.localName + ' ' +
    effect.pseudoElement + ' ' + animEl.getAnimations(D({ subtree: true })).length + ' ' + document.getAnimations().length + ' ' + (anim.timeline === document.timeline) + ' ' + typeof document.timeline.currentTime + ' ' +
    anim2.replaceState + ' ' + anim2.id + ' ' + (new DocumentTimeline(D({ originTime: 5 })) instanceof AnimationTimeline) + ' ' + cssAnim.animationName + ' ' + cssAnim.effect.getKeyframes().length + ' ' +
    cssAnim.effect.getTiming().iterations + ' ' + cssMove.transitionProperty + ' ' + cssMove.effect.getKeyframes()[1].height);
  anim2.commitStyles();
  anim2.cancel();
  anim.finish();
  cssMove.cancel();
  const playback = own(new AnimationPlaybackEvent('finish', D({ currentTime: 1, timelineTime: 2 })));
  say('animation event ' + playback.currentTime + ' ' + playback.timelineTime);
  const pseudoAnim = own(animEl.animate(D({ opacity: L('0', '1') }), D({ duration: 100, pseudoElement: ':Before', iterationComposite: 'accumulate' })));
  const pseudoEffect = own(pseudoAnim.effect);
  const pseudoFirst = pseudoEffect.pseudoElement;
  pseudoEffect.pseudoElement = '::after';
  const pseudoIteration = pseudoEffect.iterationComposite;
  pseudoEffect.iterationComposite = 'replace';
  const pseudoStyle = own(getComputedStyle(animEl, '::BEFORE'));
  say('pseudo ' + pseudoFirst + ' ' + pseudoEffect.pseudoElement + ' ' + animEl.getAnimations().includes(pseudoAnim) + ' ' + animEl.getAnimations(D({ subtree: true })).includes(pseudoAnim) + ' [' +
    pseudoStyle.getPropertyValue('color') + '] ' + own(new KeyframeEffect(pseudoEffect)).pseudoElement + ' ' + pseudoIteration + ' ' + pseudoEffect.iterationComposite);
  pseudoAnim.cancel();
  // The small globals.
  const bytes = crypto.getRandomValues(new Uint8Array(4));
  crypto.subtle.digest('SHA-256', new Uint8Array([1])).then(P((d) => say('digest ' + d.byteLength)));
  (async () => {
    try {
  const cs = own(crypto.subtle), cz = new Uint8Array(16), cu = (...u) => L(...u);
      const ck = own(await cs.importKey('raw', cz, 'AES-CBC', true, cu('encrypt', 'decrypt', 'wrapKey', 'unwrapKey')));
      const cbc = D({ name: 'aes-cbc', iv: cz }), ce = await cs.encrypt(cbc, ck, cz);
      const ch = own(await cs.generateKey(D({ name: 'HMAC', hash: D({ name: 'SHA-256' }), length: 128 }), true, cu('sign', 'verify')));
      const cm = await cs.sign('HMAC', ch, cz);
      const cb = own(await cs.importKey('raw', cz, 'PBKDF2', false, cu('deriveBits', 'deriveKey')));
      const cp = D({ name: 'PBKDF2', hash: 'SHA-256', salt: cz, iterations: 60000 });
      const cd = own(await cs.deriveKey(cp, cb, D({ name: 'AES-GCM', length: 256 }), true, cu('encrypt', 'decrypt')));
      const cg = D({ name: 'AES-GCM', iv: cz, additionalData: cz, tagLength: 128 });
      const cj = await cs.exportKey('jwk', ck);
      cj.__proto__ = null;
      cj.key_ops = cu('encrypt');
      const ci = await cs.importKey('jwk', cj, 'AES-CBC', true, cu('encrypt'));
      const cw = await cs.wrapKey('jwk', ch, ck, cbc);
      const cv = await cs.unwrapKey('jwk', cw, ck, cbc, D({ name: 'HMAC', hash: 'SHA-256' }), false, cu('verify'));
      const cr = await cs.importKey('jwk', D({ kty: 'RSA', n: 'qLOyhK-OtQs4cDSoYPFGxJGfMYdjzWxVmMiuSBGh4KvEx-CwgtaTpef87Wdc9GaFEncsDLxkp0LGxjD1M8jMcvYq6DPEC_JYQumEu3i9v5fAEH1VvbZi9cTg-rmEXLUUjvc5LdOq_5OuHmtme7PUJHYW1PW6ENTP0ibeiNOfFvs', e: 'AQAB' }), D({ name: 'RSA-OAEP', hash: 'SHA-1' }), true, cu('encrypt'));
      const cf = await cs.importKey('raw', cz, 'HKDF', false, cu('deriveBits'));
      const cc = own(structuredClone(ck)), cx = new MessageChannel();
      const ca = new Promise((resolve) => { cx.port1.onmessage = (m) => resolve(m.data.k); });
      cx.port2.postMessage(D({ k: cd }));
      const co = own(await ca);
      let cerr = '';
      try { await cs.exportKey('raw', cv); } catch (e) { cerr = e.name; }
      say('subtle ' + ce.byteLength + ' ' + (await cs.decrypt(cbc, ck, ce)).byteLength + ' ' + cm.byteLength + ' ' + (await cs.verify('HMAC', cv, cm, cz)) + ' ' + (await cs.deriveBits(cp, cb, 64)).byteLength + ' ' +
        (await cs.decrypt(cg, co, await cs.encrypt(cg, cd, cz))).byteLength + ' ' + (await cs.exportKey('raw', ci)).byteLength + ' ' + (await cs.encrypt('RSA-OAEP', cr, cz)).byteLength + ' ' + (await cs.exportKey('spki', cr)).byteLength + ' ' +
        (await cs.deriveBits(D({ name: 'HKDF', hash: 'SHA-512', salt: cz, info: cz }), cf, 80)).byteLength + ' ' + cerr);
      say('key ' + cc.type + ' ' + cc.extractable + ' ' + cc.algorithm.name + ' ' + cc.algorithm.length + ' ' + cc.usages.length + ' ' + cr.algorithm.publicExponent.length + ' ' + cr.algorithm.hash.name + ' ' + (cc instanceof CryptoKey));
    } catch (e) {
      say('ERROR subtle ' + e + ' ' + e.stack);
    }
  })();
  console.log('line %s', 'x', { a: [1] }, new Error('e'));
  say('small ' + bytes.length + ' ' + crypto.randomUUID().length + ' ' + (performance.now() >= 0) + ' ' + matchMedia('(min-width: 1px)').matches + ' ' + navigator.userAgent.length + ' ' + CSS.supports('color', 'red'));
  reportError(new Error('reported'));
  // A worker and a frame.
  const worker = new Worker('/worker.js');
  worker.onmessage = P((e) => { say('worker ' + e.data.got.q + ' ' + e.data.list.length); worker.terminate(); });
  worker.postMessage({ q: 7 });
  const frame = own(document.createElement('iframe'));
  frame.src = '/frame';
  frame.onload = P(() => frame.contentWindow.postMessage('to frame', '*'));
  addEventListener('message', P((e) => { if (e.data && e.data.echo) say('frame ' + e.data.echo); }));
  document.body.appendChild(frame);
  // A form.
  const f = document.createElement('form');
  f.innerHTML = '<label for=fa>A</label><input id=fa name=a value=1 required pattern=[0-9]><select name=s><option value=o selected>o</select><textarea name=t>x</textarea><button name=b value=v>b</button>';
  own(f);
  document.body.appendChild(f);
  const entries = [];
  for (const [k, v] of new FormData(f)) entries[entries.length] = L(k, v);
  const input = f.querySelector('input');
  // The event `formdata` and `showPicker`.
  f.addEventListener('formdata', P((e) => { e.formData.append('later', new File(L('abc'), 'n')); }));
  const madeList = new FormData(f, f.querySelector('button'));
  say('formdata ' + [...madeList.keys()].length + ' ' + madeList.get('later').size + ' ' + (new FormDataEvent('formdata', D({ formData: madeList })).formData === madeList));
  for (const el of L(input, f.querySelector('select'))) {
    let name = '';
    try { el.showPicker(); } catch (e) { name = e.name; }
    say('picker ' + name);
  }
  say('supports ' + HTMLScriptElement.supports('module') + HTMLScriptElement.supports('x'));
  say('form ' + f.elements.length + ' ' + f.checkValidity() + ' ' + f.reportValidity() + ' ' + new FormData(f).get('s') + ' ' + new URLSearchParams(L(...entries)).toString());
  say('controls ' + input.labels.length + ' ' + (f.querySelector('label').control === input) + ' ' + input.validity.valid + ' ' + input.validationMessage.length + ' ' + input.value + ' ' +
    f.querySelector('select').value + ' ' + f.querySelector('option').selected + ' ' + f.querySelector('option').index + ' ' + f.querySelector('textarea').textLength + ' ' + input.form.localName);
  // The numbers of the `input` types.
  const num_nf = document.createElement('form');
  num_nf.innerHTML = '<datalist id=dl><option>d</option></datalist><input type=number min=1 max=9 step=2 value=4 list=dl><input type=date value=2024-02-29>' +
    '<input type=week><input type=text pattern=a+ value=ab>';
  own(num_nf);
  document.body.appendChild(num_nf);
  const num_ni = num_nf.querySelectorAll('input'), num_nn = num_ni[0], num_nd = num_ni[1], num_nw = num_ni[2], num_nt = num_ni[3];
  num_nn.stepUp();
  num_nd.stepDown(2);
  num_nw.valueAsDate = num_nd.valueAsDate;
  num_nn.valueAsNumber = num_nn.valueAsNumber + 2;
  say('numbers ' + num_nn.value + ' ' + num_nd.value + ' ' + num_nw.value + ' ' + num_nn.validity.stepMismatch + ' ' + num_nt.validity.patternMismatch + ' ' + num_nn.willValidate + ' ' +
    num_nn.list.localName + ' ' + num_nn.matches(':in-range') + ' ' + num_nf.matches(':invalid'));
  // The elements of the forms that are not controls, and the other element interfaces.
  const ef = document.createElement('form');
  ef.innerHTML = '<fieldset><legend>L</legend><label>M <meter min=0 max=10 low=2 high=8 optimum=5 value=4></meter></label><output for=a>o</output>' +
    '<object data=/x></object><select><option>s</option></select></fieldset><progress value=1 max=4></progress><datalist><option>d</option></datalist>' +
    '<map><area></map><table><colgroup span=2></colgroup></table><q cite=/c></q>';
  own(ef);
  document.body.appendChild(ef);
  const fs = ef.querySelector('fieldset'), meter = ef.querySelector('meter'), output = ef.querySelector('output'), progress = ef.querySelector('progress');
  meter.value = 6;
  output.defaultValue = 'dv';
  output.value = 'now';
  output.setCustomValidity('x');
  progress.max = 8;
  say('elements ' + fs.elements.length + ' ' + fs.type + ' ' + ef.querySelector('legend').form.localName + ' ' + ef.querySelector('label').form + ' ' +
    ef.querySelector('option').form.localName + ' ' + [meter.value, meter.min, meter.max, meter.low, meter.high, meter.optimum].join() + ' ' + meter.labels.length + ' ' +
    output.htmlFor.value + ' ' + output.defaultValue + ' ' + output.value + ' ' + output.validity.customError + ' ' + output.checkValidity() + ' ' + output.form.localName + ' ' +
    progress.position + ' ' + ef.querySelector('datalist').options.length + ' ' + ef.querySelector('map').areas.length + ' ' + ef.querySelector('colgroup').span + ' ' +
    ef.querySelector('q').cite + ' ' + ef.querySelector('object').data + ' ' + ef.querySelector('object').form.localName);
  ef.reset();
  say('output reset ' + output.value + ' ' + output.defaultValue);
  // The reflected numbers (`$.parseNumber`) and a change of the type of an input.
  const nums = document.createElement('div');
  nums.innerHTML = '<table><tr><td colspan=0 rowspan=70000>c</td></tr></table><input maxlength=-1 size=0 value=a><textarea cols=0></textarea><ol start=" 3"><li value=x></li></ol>' +
    '<img width=5px hspace=-1><pre width=80></pre><span tabindex=" 2"></span><button tabindex=x></button><input type=image width=6>';
  own(nums);
  const td = nums.querySelector('td'), numInput = nums.querySelector('input'), ta = nums.querySelector('textarea'), img = nums.querySelector('img');
  let numErrors = '';
  try { numInput.size = 0; } catch (e) { numErrors += e.name; }
  try { numInput.maxLength = -1; } catch (e) { numErrors += ' ' + e.name; }
  ta.cols = 0;
  img.width = -1;
  const imageButton = nums.querySelector('input[type=image]');
  imageButton.height = 9;
  nums.querySelector('span').tabIndex = 4;
  numInput.value = 'typed';
  numInput.type = 'hidden';
  say('numbers ' + [td.colSpan, td.rowSpan, numInput.maxLength, numInput.size, ta.cols, ta.getAttribute('cols'), nums.querySelector('ol').start, nums.querySelector('li').value,
    img.getAttribute('width'), img.hspace, nums.querySelector('pre').width, nums.querySelector('span').tabIndex, nums.querySelector('button').tabIndex,
    numInput.getAttribute('value'), imageButton.width, imageButton.height, numInput.width].join() + ' ' + numErrors);
  // The iterable members of a node list and of a token list, and the members of the links.
  const lists = own(document.createElement('div'));
  lists.innerHTML = '<a href="http://a.test/x/y?q=1#h" rel="next prev">a</a><area href="/z" rel=r><link rel=icon>';
  own(lists);
  const nl = lists.childNodes, la = lists.firstChild, tl = own(la.relList);
  let listed = '';
  nl.forEach(P((n, i) => { listed += i; }));
  for (const e of nl.entries()) listed += e[0];
  for (const i of nl.keys()) listed += i;
  for (const n of nl.values()) listed += n.nodeName[0];
  for (const n of nl) listed += n.nodeName.length;
  tl.forEach(P((t, i) => { listed += t[0] + i; }));
  for (const e of tl.entries()) listed += e[1][0];
  for (const i of tl.keys()) listed += i;
  for (const t of tl.values()) listed += t[1];
  say('lists ' + listed);
  say('links ' + la.protocol + ' ' + la.host + ' ' + la.hostname + ' ' + la.port + ' ' + la.pathname + ' ' + la.search + ' ' + la.hash + ' ' + la.origin + ' ' + String(la) + ' ' +
    la.relList.length + ' ' + nl[1].pathname + ' ' + nl[1].relList.length + ' ' + String(nl[1]) + ' ' + nl[2].relList.length + ' ' + la.text);
  la.text = 'b';
  say('link text ' + la.text);
  const dt = own(new DataTransfer());
  dt.setData('text', 'p');
  dt.setData('text/html', '<b>h</b>');
  dt.dropEffect = 'copy';
  dt.effectAllowed = 'all';
  const ce = own(new ClipboardEvent('copy', D({ clipboardData: dt, bubbles: true })));
  say('clipboard ' + dt.types.length + ' ' + dt.types[1] + ' ' + dt.getData('text/plain') + ' ' + ce.clipboardData.getData('text/html') + ' ' + dt.dropEffect + ' ' + dt.effectAllowed + ' ' + (ce.clipboardData === dt) + ' ' + ce.bubbles);
  dt.clearData('text/html');
  dt.setDragImage(document.body, 0, 0);
  say('clipboard2 ' + dt.types.length + ' ' + dt.types[0]);
  dt.clearData();
  say('clipboard3 ' + dt.types.length + ' ' + new ClipboardEvent('paste').clipboardData);
  const ed = own(document.createElement('div'));
  document.body.appendChild(ed);
  ed.contentEditable = 'true';
  ed.appendChild(document.createTextNode('abcd'));
  let edits = '';
  ed.addEventListener('input', P((e) => { edits += e.inputType + e.getTargetRanges().length + (e.data === null ? '' : e.data) + ','; }));
  getSelection().collapse(ed.firstChild, 2);
  const ran = [document.execCommand('insertText', false, 'x y'), document.execCommand('insertHTML', false, '<i>h</i>'), document.execCommand('delete'), document.execCommand('forwardDelete'),
    document.execCommand('insertParagraph'), document.execCommand('insertLineBreak'), document.execCommand('undo'), document.execCommand('redo'), document.execCommand('copy'), document.execCommand('nothing')];
  getSelection().setBaseAndExtent(ed.firstChild, 0, ed.firstChild, 2);
  document.execCommand('bold');
  document.execCommand('italic');
  document.execCommand('underline');
  let ranText = '';
  for (let i = 0; i < ran.length; i++) ranText += ran[i] ? 1 : 0;
  say('edit ' + ranText + ' ' + ed.isContentEditable + ' ' + ed.contentEditable + ' ' + ed.tabIndex + ' ' + ed.innerHTML + ' ' + edits + ' ' + document.queryCommandSupported('bold') + ' ' +
    document.queryCommandEnabled('bold') + ' ' + document.queryCommandState('bold') + ' ' + document.queryCommandValue('italic') + ' ' + document.queryCommandIndeterm('bold') + ' ' + document.designMode);
  document.execCommand('strikeThrough');
  document.execCommand('superscript');
  document.execCommand('foreColor', false, 'red');
  document.execCommand('backColor', false, '#ff0');
  document.execCommand('fontName', false, 'serif');
  document.execCommand('fontSize', false, '4');
  document.execCommand('createLink', false, 'http://a.test/');
  document.execCommand('unlink');
  document.execCommand('removeFormat');
  document.execCommand('formatBlock', false, 'p');
  document.execCommand('insertUnorderedList');
  document.execCommand('indent');
  document.execCommand('outdent');
  document.execCommand('insertOrderedList');
  document.execCommand('justifyCenter');
  document.execCommand('styleWithCSS', false, 'false');
  document.execCommand('defaultParagraphSeparator', false, 'div');
  say('edit3 ' + document.queryCommandValue('foreColor') + ' ' + document.queryCommandValue('formatBlock') + ' ' + document.queryCommandState('justifyCenter') + ' ' + document.queryCommandValue('fontSize'));
  document.execCommand('insertHorizontalRule');
  document.execCommand('insertImage', false, 'x.png');
  document.execCommand('undo');
  document.execCommand('undo');
  document.execCommand('undo');
  document.execCommand('undo');
  document.execCommand('undo');
  document.execCommand('selectAll');
  document.designMode = 'on';
  ed.contentEditable = 'inherit';
  say('edit2 ' + getSelection().toString().length + ' ' + document.designMode + ' ' + ed.isContentEditable + ' ' + ed.contentEditable);
  document.designMode = 'off';
  ed.remove();
  // The members of the events of `createEvent`, of the controls, of the rectangles, of the documents, and of the SVG filters.
  members();
  // The sheet of a `link` element.
  const styleLink = own(document.createElement('link'));
  styleLink.rel = 'stylesheet';
  styleLink.href = 'data:text/css,u{top:0}';
  document.head.append(styleLink);
  const linkSheet = own(styleLink.sheet);
  say('link sheet ' + linkSheet.insertRule('s { top: 0 }', 1) + ' ' + linkSheet.cssRules.length + ' ' + linkSheet.href + ' ' + linkSheet.disabled + ' ' + (document.styleSheets[document.styleSheets.length - 1] === linkSheet));
  linkSheet.disabled = true;
  linkSheet.deleteRule(0);
  styleLink.remove();
  own(visualViewport);
  visualViewport.onresize = P(() => say('visual resize'));
  say('visual ' + [visualViewport.offsetTop, visualViewport.pageTop, visualViewport.scale].join(' ') + ' ' + (visualViewport.width === innerWidth));
  visualViewport.dispatchEvent(new Event('resize'));
  const media = own(matchMedia('(min-width: 9000px)'));
  media.onchange = P(() => say('no change'));
  media.addListener(P((e) => say('media ' + e.matches + ' ' + e.media)));
  media.dispatchEvent(own(new MediaQueryListEvent('change', D({ media: 'm', matches: true }))));
  say('media list ' + media.matches + ' ' + media.media);
  // The scroll of an element. The events come in the next frame.
  const scroller = own(document.createElement('div'));
  scroller.style.cssText = 'height:20px;overflow:auto';
  scroller.innerHTML = '<p style="height:500px;margin:0"></p>';
  document.body.append(scroller);
  scroller.onscroll = P(() => say('scrolled'));
  scroller.onscrollend = P(() => say('scroll end'));
  scroller.scrollTo(0, 10);
  scroller.scrollBy(D({ top: 5 }));
  scroller.scroll(D({ left: 5 }));
  scroller.scrollTop += 1;
  say('scroll ' + scroller.scrollTop + ' ' + scroller.scrollLeft);
  say('visible ' + scroller.checkVisibility() + ' ' + scroller.checkVisibility(D({ checkOpacity: true, visibilityProperty: true })));
  // The touch events of a script and of the host, and the capture of a pointer.
  const pad = own(document.createElement('div'));
  document.body.prepend(pad);
  pad.style.height = '40px';
  const touch = new Touch(D({ identifier: 3, target: pad, clientX: 4 }));
  pad.addEventListener('touchmove', P((e) => say('touch ' + e.touches.length + e.targetTouches.length + ' ' + e.touches[0].clientX + ' ' + e.touches.item(0).target.tagName + ' ' + [...e.changedTouches].length + ' ' + e.shiftKey)), D({ once: true }));
  pad.dispatchEvent(new TouchEvent('touchmove', D({ touches: L(touch), changedTouches: L(touch), shiftKey: true, bubbles: true })));
  try { pad.setPointerCapture(77); } catch (e) { say('capture ' + e.name + ' ' + pad.hasPointerCapture(77)); }
  const finger = own(document.createElement('div'));
  const fingerRoot = finger.attachShadow(D({ mode: 'open' }));
  fingerRoot.innerHTML = '<p style="margin:0;height:40px"></p>';
  pad.append(finger);
  databases().catch(P((e) => say('ERROR ' + e + ' ' + e.stack)));
  platform().catch(P((e) => say('ERROR ' + e + ' ' + e.stack)));
  const navigation = own(performance.getEntriesByType('navigation')[0]);
  say('navigation ' + navigation.type + navigation.responseStatus + navigation.toJSON().entryType + performance.timing.domContentLoadedEventStart);
  // The host continues after the tap: the full screen, a search that shows hidden content, print, and the Escape key.
  const full = document.createElement('div');
  full.innerHTML = '<div popover>p</div><p hidden=until-found>hay needle</p><details><summary>s</summary>needle</details><a download=n>l</a><map><area download=m></map><iframe allow=fullscreen allowfullscreen></iframe>';
  document.body.append(full);
  own(full);
  const hid = full.children[1], area = full.querySelector('area'), box = full.querySelector('iframe');
  for (const v of [true, undefined, 'UNTIL-FOUND', D({ toString: () => 'until-found' })]) { hid.hidden = v; say('hidden ' + hid.hidden + ' ' + hid.getAttribute('hidden')); }
  area.download = 'a'; box.allow = 'fullscreen'; box.allowFullscreen = true;
  say('reflect ' + full.querySelector('a').download + area.download + box.allow + box.allowFullscreen);
  say('visual2 ' + [visualViewport.offsetLeft, visualViewport.pageLeft, visualViewport.height === innerHeight].join(' '));
  for (const k of ['beforematch', 'beforeprint', 'afterprint', 'contextmenu']) addEventListener(k, P((e) => say(k + ' ' + e.isTrusted)));
  document.onfullscreenchange = P(() => say('fullscreenchange ' + (document.fullscreenElement === full) + ' ' + full.matches(':fullscreen') + ' ' + full.firstChild.matches(':popover-open')));
  pad.addEventListener('click', P(() => {
    full.firstChild.showPopover();
    full.requestFullscreen().then(P(() => say('full ' + document.fullscreen)), P((e) => say('ERROR ' + e)));
  }), D({ once: true }));
  for (const k of ['touchstart', 'touchend', 'gotpointercapture', 'mouseenter', 'click']) pad.addEventListener(k, P((e) => say('finger ' + k + ' ' + (e.touches ? e.touches.length + ' ' + e.changedTouches[0].target.tagName + ' ' + e.changedTouches[0].pageX : e.pointerType))));
} catch (e) {
  say('ERROR ' + e + ' ' + e.stack);
}
"#;

/// Runs the operations as a script file of the page, after the file of the sweep if `sweep` is true.
fn operations(sweep: bool) -> (String, String) {
    let mut h = empty();
    h.page.set_touch_points(5);
    let sweep_text = if sweep { SWEEP.replace("NAMES", &names()) } else { "var hits = ''; var own = (n) => n;".to_string() };
    h.net.respond("GET", &format!("{A}/sweep.js"), ScriptedResponse::new(200, "text/javascript", sweep_text.as_bytes()));
    h.net.respond("GET", &format!("{A}/operations.js"), ScriptedResponse::new(200, "text/javascript", format!("{DATABASE_OPERATIONS}{PLATFORM_OPERATIONS}{OPERATIONS}").as_bytes()));
    serve(&mut h, "<script src=/sweep.js></script><script src=/operations.js></script>");
    settle(&mut h);
    settle(&mut h);
    h.page.set_fullscreen_supported(true);
    for phase in [TouchPhase::Start, TouchPhase::End] {
        h.page.handle_event(InputEvent::Touch { id: 1, x: 12.0, y: 12.0, phase });
    }
    // The host takes the list: the entries of the paint and of the input come.
    h.page.display_list();
    settle(&mut h);
    h.page.display_list();
    h.page.set_fullscreen(true);
    settle(&mut h);
    h.page.begin_print();
    h.page.find("needle", Default::default());
    settle(&mut h);
    h.page.find_next(false);
    settle(&mut h);
    h.page.end_find(true);
    h.page.end_print();
    h.key("ContextMenu");
    h.key("Escape");
    settle(&mut h);
    let hits = eval(&mut h, "hits");
    let out = eval(&mut h, "var text = ''; for (var i = 0; i < out.length; i++) text += out[i] + '\\n'; text");
    (hits, out)
}

#[test]
fn the_bindings_call_no_function_that_a_page_changed() {
    let (_, plain) = operations(false);
    assert!(!plain.contains("ERROR"), "{plain}");
    for line in ["violation base-uri,http://b.test/,http://a.test/replaced,enforce,200,base-uri 'none'", "report csp-violation,http://a.test/replaced,base-uri,http://b.test/,http://a.test/replaced,enforce,200,base-uri 'none',,,,200,,1,true,0", "violation event u3report", "nonce n", "built new a1 in out adopted adopted new new a1 new a2 in new new <button is=\"x-built\" a=\"1\"></button> <button is=\"x-built\"></button> button x-built true true true NotSupportedError", "socket true hi 3 4 3000 bye true one 4 3 ws://a.test/live", "socket error 3", "close event 4rtrue", "media cue a b& 1 2 maybe l", "media error 4 33", "media play NotAllowedError", "mediacaptionssubtitles file2file1 frame8 play enter1 change change 0.4 true 0.4 1 0 0",
        "points true true true", "aria 1truetruetruearia labeltrue1truenull", "xpath 2BODY7falsetruenull truestring2truetrue",
        "source open1 one3http://a.test two open1 one3http://a.test two 2 http://a.test/events", "fetch the data", "integrity the data", "part 8", "policy the data", "gbk 中 gbk", "xhr 200 the data 26", "worker 7 2", "frame to frame", "gzip zzzzzzzzzz", "pipe aabb", "port 2 1", "broadcast 2 http://a.test ops", "timeout", "mutation 1 attributes", "face entries 1", "face reset", "face disabled true", "face form null",
        "face form form", "face form true true missing false false true on 1 0 null label 1 false", "formdata 5 3 true", "picker NotAllowedError", "supports truefalse", "form 4 true true o a=1&s=o&t=x",
        "controls 1 true true 0 1 o true 0 1 form", "numbers 7 2024-02-27 2024-W09 false true true datalist true true", "elements 3 fieldset form null form 6,0,10,2,8,5 1 a dv now true true form 0.125 1 1 2 http://a.test/c http://a.test/x form", "output reset dv dv",
        "numbers 1,65534,-1,20,20,20,3,0,0,0,80,4,0,typed,6,9,0 IndexSizeError IndexSizeError",
        "traversal #text,B,#text,#text,#text 18", "range e two threefo DIV 2 5 true -1 false 1 true U",
        "selection true fourfive", "range2 2 oncxyd", "tree onp q true true 100 3 svg -1 0", "table 2 1 1 1 THEAD CAPTION", "select 3 y 3 true y y 1 4",
        "resize g 1", "intersection g 1", "selection2 a P 1 false Range forward 7 true 1",
        "objects color: blue; e c d 3 3 u rgb(0, 0, 255) u true", "attr nodes null en null P 9 6",
        "attr as node 2 data-n null 0 true 36 20 true 2 1 HierarchyRequestError nv http://www.w3.org/1999/xhtml null true", "attr removed true tc v 4 false v true", "own event false own1 true", "abort true true AbortError", "own url a=1&b=2 http://a.test/r 1",
        "own form k=v 2", "own canvas true 22 true true", "own sheet 2 1 i { color: red; }", "own rects 16 16 16", "window names true 2 true false", "own style rule u u { color: blue; margin-right: 2px; margin-bottom: 1px; margin-left: 2px; padding: 1px !important; @starting-style { color: blue; } } 8 color 8 margin-right important true", "own media rule screen, (width > 1px)|2|(width > 1px)|screen|screen, (width > 1px)|1|@media screen, (width > 1px) { p { top: 0px; } i { } }", "own rules u|z|(top:0)|a b|2|true|@keyframes a\\ b { 0% { top: 0px; } 90% { top: 2px; left: 1px; } }|url(\"z.ttf\")|@font-face { font-family: zz; src: url(\"z.ttf\"); }|a:first|@page a:first { margin: 1px; }", "own nested rules 3|true|true|p { top: 0px; & + b { top: 1px; } & > u { } left: 3px; }",
        "own style rule2 border: 1px solid red; 1px solid red ", "svg lists 30 30% translate(3 4) rotate(90) 1,0,0,1,3,4 6.123233995736766e-17,1,-1,6.123233995736766e-17,3,4 1 1", "svg points 0 0 5 0 4 3 0 9 3 true", "svg values 0 0 50 50 none meet k #y auto 3 3 6", "svg geometry 16 1.2246468525851679e-16,1,-2,6.123234262925839e-17,6,4 10 4 true true svg svg svg svg 15", "svg text 1 7 2 16 8 7 9 8 0 0 16 linearGradient", "svg error IndexSizeError", "own computed true accent-color align-content 16px 0px 0px none rgb(0, 0, 255) auto 0px", "own layer rules 2 2 a a", "own starting rule 1 true", "own counter rule renamed|cyclic|a b||||\"]\"|||||11 @layer l { @counter-style renamed { system: cyclic; symbols: a b; suffix: \"]\"; } }", "own more l 384 1",
        "own mutation attributes", "own blob own blobx", "own blob clone own blob,of o.txt 4 c/d", "state blob 2 6", "fragment #hz null", "own slice blob", "own response blob own blob",
        "own response r2", "own read t", "own blob url own blob", "own stream hi",
        "own import true|true||all|data:text/css,h6{top:0}||tv, screen|2|2|top-left|@page { top: 0px; @top-left { left: 4px; } }|2",
        "own byob 104 105 false", "own byob2 33 1", "own byob3 true 0", "own auto 107 1", "own byte tee ab", "own byte tee2 97",
        "own pipe abort AbortError", "own pipe", "own reader own blob", "own port 1 1",
        "own resize P", "own entry 2 P null true", "own request the data 1 1", "own request copy the data", "own params posted",
        "own form post posted", "own blob post posted", "data 3 b ybcd true null html ybcd I c", "xml fragment <c/><d/> e", "xhr document posted", "xhr xml document posted", "sheet title T",
        "aborted fetch AbortError", "members 0 0 e c d 72 25 2 true 2", "upgrade b1", "submit true", "submitter TypeError",
        "selection3 #text 1 #text 2 false Range forward", "selection4 P Caret", "static range P 1 0 false 1 true", "highlights 2true2grammar-error 2truetrue rropstrueops2true 2falsefalseopsopsfalse0", "highlights 00", "selection5 b false true", "range3 z<p>a<p>cd</p><u></u></p>",
        "fonts error 300 italic 2 true 2 2 2 2 false true", "font load NetworkError error", "fonts load NetworkError", "fonts ready 0", "font event 1 true", "lists 012012012AAL144n0p1np01er", "clipboard 2 text/html p <b>h</b> copy all true true", "clipboard2 1 text/plain", "clipboard3 0 null", "edit 1111111100 true true 0 <b><i><u>ab</u></i></b>x y<div><br>d</div> insertText0x y,insertHTML0,deleteContentBackward0,deleteContentForward0,insertParagraph0,insertLineBreak0,historyUndo0,historyRedo0,formatBold0,formatItalic0,formatUnderline0, true true true true false off",
        "members init 4truetrue41 true 4 detail datao kb abcde", "members events 33 10true1 BODYfalse", "members form 22 abXYef24none e2dtrue 1true 2", "members rects 461 116 23", "members document 90 true0 truetrue true00", "members window manual 5 001", "members clone 445284null", "members script truefalse -1", "members svg 2SourceAlpha100% 5 3wraptrue1 en,dede2",
        "edit2 8 on true inherit", "link sheet 1 2 data:text/css,u{top:0} false true", "visual 0 0 1 true", "visual resize", "no change", "media true m", "media list false (min-width: 9000px)", "scroll 16 0", "visible true true", "scrolled", "scroll end", "touch 10 4 DIV 1 true", "capture NotFoundError false", "finger touchstart 1 DIV 12", "finger gotpointercapture touch", "finger touchend 0 DIV 12", "finger mouseenter undefined", "finger click touch", "hidden true ", "hidden false null", "hidden until-found until-found", "reflect nafullscreentrue", "visual2 0 0 true", "full true", "fullscreenchange true true false", "fullscreenchange false false false",
        "beforeprint true", "beforematch true", "afterprint true", "contextmenu true",
        "links http: a.test a.test  /x/y ?q=1 #h http://a.test http://a.test/x/y?q=1#h 2 /z 1 http://a.test/z 1 a", "link text b",
        "animations ops running 500 0 2 div null 4 4 true number persisted two true opsk 1 2 height 50px", "animation event 1 2", "pseudo ::before ::after false true [rgb(0, 0, 0)] ::after accumulate replace", "animation ready false", "animation finished", "animation cancel cancel", "animation finish finished 500",
        "subtle 32 16 32 true 8 16 16 128 162 10 InvalidAccessError", "key secret true AES-CBC 128 4 3 SHA-1 true",
        "metrics 3636truetrue", "metric paint", "metric largest-contentful-paint", "metric first-input", "trusted sinks <i>t</i>uu<i>t</i>u <i>t</i>u <i>t</i>u /data1+2 <i>t</i>u"] {
        assert!(plain.lines().any(|l| l == line), "the line '{line}' is not in:\n{plain}");
    }
    for line in DATABASE_LINES.iter().chain(PLATFORM_LINES) {
        assert!(plain.lines().any(|l| l == *line), "the line '{line}' is not in:\n{plain}");
    }
    let (hits, swept) = operations(true);
    // The first words are sufficient to find the binding.
    let mut list: Vec<&str> = hits.split(' ').filter(|w| !w.is_empty()).collect();
    list.sort_unstable();
    list.dedup();
    assert!(list.is_empty(), "the bindings called {} functions that a page can change: {}", list.len(), list.join(" "));
    let mut a: Vec<&str> = plain.lines().collect();
    let mut b: Vec<&str> = swept.lines().collect();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "the operations give the same lines with the changed functions");
}

/// The same check for the bindings that only a secure context has. The operations run after a click of the user.
#[test]
fn the_bindings_of_a_secure_context_call_no_function_that_a_page_changed() {
    let code = r#"
var out = [];
var say = (line) => { out[out.length] = line; };
var D = (o) => { o.__proto__ = null; return o; };
var L = (...a) => { a[Symbol.iterator] = () => { let i = 0; return D({ next: () => D({ done: i >= a.length, value: a[i++] }) }); }; return a; };
// The Navigation API: it needs no secure context, but its operations move the page.
const moves = async () => {
  const nav = own(navigation), start = own(nav.currentEntry);
  const wait = () => new Promise((done) => setTimeout(done, 1));
  const what = (e) => e.navigationType + ' ' + e.destination.url + ' ' + e.destination.index + e.destination.key.length + e.destination.id.length + e.destination.sameDocument + e.destination.getState() +
    e.canIntercept + e.cancelable + e.userInitiated + e.hashChange + e.info + e.sourceElement + e.formData + e.downloadRequest + e.hasUAVisualTransition + e.signal.aborted;
  nav.oncurrententrychange = (e) => { own(e); say('nav change ' + e.navigationType + ' ' + e.from.url); };
  nav.onnavigatesuccess = (e) => { own(e); say('nav success'); };
  nav.onnavigateerror = (e) => { own(e); say('nav error ' + e.error + ' ' + e.message); };
  nav.onnavigate = (e) => { own(e); own(e.destination); own(e.signal); say('nav ' + what(e)); };
  nav.updateCurrentEntry(D({ state: 'one' }));
  say('nav start ' + start.url + start.index + start.sameDocument + start.getState() + nav.entries().length + nav.canGoBack + nav.canGoForward + nav.activation.navigationType + nav.activation.from + (nav.activation.entry === start));
  const first = own(nav.navigate('#1', D({ state: 2, info: 'i' })));
  say('nav first ' + own(await first.committed).index + (await first.finished).getState());
  own(nav.currentEntry).ondispose = (e) => { own(e); say('nav dispose ' + e.target.getState()); };
  nav.onnavigate = (e) => {
    own(e);
    e.intercept(D({
      async precommitHandler(c) { own(c); c.redirect('/two', D({ state: 'r' })); c.addHandler(() => say('nav added')); },
      async handler() { const t = own(nav.transition); say('nav handler ' + t.navigationType + t.from.index + t.to.url + typeof t.committed + typeof t.finished); await wait(); },
      focusReset: 'manual', scroll: 'manual',
    }));
  };
  say('nav two ' + (await nav.navigate('#2', D({ history: 'replace' })).finished).url);
  nav.onnavigate = (e) => { e.intercept(D({ async handler() { own(e); e.scroll(); throw 'bad'; } })); };
  try { await own(nav.reload(D({ state: 5 }))).finished; } catch (e) { say('nav reload ' + e + nav.currentEntry.getState()); }
  nav.onnavigate = (e) => e.preventDefault();
  try { await nav.navigate('/three').committed; } catch (e) { say('nav canceled ' + e.name); }
  nav.onnavigate = null;
  await nav.back().finished;
  await nav.forward().finished;
  await nav.traverseTo(start.key).finished;
  try { await nav.traverseTo('none').finished; } catch (e) { say('nav none ' + e.name); }
  let seen;
  nav.onnavigate = (e) => { seen = e; e.preventDefault(); };
  history.pushState(1, '', '#x');
  const made = own(new NavigateEvent('n', D({ destination: own(seen).destination, signal: own(new AbortController()).signal, canIntercept: true, sourceElement: document.body, navigationType: 'reload' })));
  try { made.intercept(D({})); } catch (e) { say('nav made ' + e.name + what(made)); }
  say('nav change ' + own(new NavigationCurrentEntryChangeEvent('c', D({ from: start, navigationType: 'push' }))).from.index);
};
onclick = async () => {
  try {
    const board = own(navigator.clipboard);
    await board.writeText('one');
    say('text ' + (await board.readText()));
    const blob = own(new Blob(L('<b>two</b>'), D({ type: 'text/html' })));
    const item = own(new ClipboardItem(D({ 'text/plain': 'two', 'text/html': blob }), D({ presentationStyle: 'inline' })));
    await board.write(L(item));
    const got = (await board.read())[0];
    const html = await got.getType('text/html');
    say('item ' + got.types.length + ' ' + html.type + ' ' + (await html.text()) + ' ' + item.presentationStyle + ' ' + ClipboardItem.supports('text/html'));
    try { await board.write(L(item, item)); } catch (e) { say('two ' + e.name); }
    try { await item.getType('a/b'); } catch (e) { say('type ' + e.name); }
    const moved = own(new PointerEvent('pointermove', D({ coalescedEvents: L(new PointerEvent('a')) })));
    say('coalesced ' + moved.getCoalescedEvents().length);
    const storage = own(navigator.storage), locks = own(navigator.locks);
    say('storage ' + (await storage.estimate()).usage + (await storage.persisted()) + (await storage.persist()));
    const c = own(new AbortController());
    const first = locks.request('a', D({ mode: 'shared' }), async (lock) => {
      own(lock);
      const waits = locks.request('a', D({ signal: c.signal }), () => {});
      const q = await locks.query();
      say('locks ' + lock.name + lock.mode + q.held.length + q.pending[0].mode);
      c.abort('why');
      try { await waits; } catch (e) { say('lock ' + e); }
      return locks.request('a', D({ ifAvailable: true }), (l) => 'busy ' + l);
    });
    say('lock ' + (await first));
    const lost = locks.request('b', () => new Promise(() => {}));
    say('steal ' + (await locks.request('b', D({ steal: true }), () => 'mine')));
    try { await lost; } catch (e) { say('stolen ' + e.name); }
    const jar = own(cookieStore);
    const turn = new Promise((done) => { jar.onchange = (e) => { own(e); done('cookie ' + e.changed[0].name + e.changed[0].value + e.changed[0].path + e.deleted.length); }; });
    await jar.set(D({ name: 'a', value: '1', path: '/', expires: null, sameSite: 'lax' }));
    say(await turn);
    jar.onchange = null;
    await jar.set('b', '2');
    const cookies = await jar.getAll(D({ url: location.href }));
    say('cookies ' + cookies.length + cookies[1].name + (await jar.get('a')).sameSite + (await jar.get(D({ name: 'c' }))));
    await jar.delete('a');
    await jar.delete(D({ name: 'b', domain: null }));
    try { await jar.get(); } catch (e) { say('cookie ' + e.name); }
    const turned = own(new CookieChangeEvent('c', D({ changed: L(D({ name: 'x', expires: 5 })), deleted: L() })));
    say('cookie ' + turned.changed[0].expires + turned.deleted.length + (await jar.getAll()).length);
    await moves();
  } catch (e) {
    say('ERROR ' + e + ' ' + e.stack);
  }
};
"#;
    for sweep in [false, true] {
        let mut h = empty();
        let sweep_text = if sweep { SWEEP.replace("NAMES", &names()) } else { "var hits = ''; var own = (n) => n;".to_string() };
        h.net.respond("GET", "https://a.test/sweep.js", ScriptedResponse::new(200, "text/javascript", sweep_text.as_bytes()));
        h.net.respond("GET", "https://a.test/operations.js", ScriptedResponse::new(200, "text/javascript", code.as_bytes()));
        h.net.respond("GET", "https://a.test/", ScriptedResponse::html("<!doctype html><body><p>text</p><script src=/sweep.js></script><script src=/operations.js></script>"));
        h.page.navigate("https://a.test/");
        settle(&mut h);
        h.click(20.0, 20.0);
        settle(&mut h);
        settle(&mut h);
        let out = eval(&mut h, "var text = ''; for (var i = 0; i < out.length; i++) text += out[i] + '\\n'; text");
        assert_eq!(out, "text one\nitem 2 text/html <b>two</b> inline true\ntwo NotAllowedError\ntype NotFoundError\ncoalesced 1\nstorage 0falsefalse\nlocks ashared1exclusive\nlock why\nlock busy null\nsteal mine\nstolen AbortError\ncookie a1/0\ncookies 2blaxnull\ncookie TypeError\ncookie 500\nnav change null https://a.test/\nnav start https://a.test/0trueone1falsefalsepushnulltrue\nnav push https://a.test/#1 -100true2truetruefalsetrueinullnullnullfalsefalse\nnav change push https://a.test/\nnav success\nnav first 12\nnav change replace https://a.test/#1\nnav dispose 2\nnav handler replace-1https://a.test/twoobjectobject\nnav added\nnav success\nnav two https://a.test/two\nnav change reload https://a.test/two\nnav error bad Uncaught bad\nnav reload bad5\nnav error AbortError: The navigation was aborted Uncaught AbortError: The navigation was aborted\nnav canceled AbortError\nnav change traverse https://a.test/two\nnav success\nnav change traverse https://a.test/\nnav success\nnav change traverse https://a.test/two\nnav success\nnav none InvalidStateError\nnav error AbortError: The navigation was aborted Uncaught AbortError: The navigation was aborted\nnav made SecurityErrorreload https://a.test/#x -100trueundefinedtruefalsefalsefalseundefined[object HTMLBodyElement]nullnullfalsefalse\nnav change 0\n", "sweep: {sweep}");
        assert_eq!(eval(&mut h, "hits"), "");
    }
}

// ---- Attacks ----

/// The start of each attack: `seen` gets each value that a changed function of a built-in object receives.
const SPY: &str = "var seen = []; var spy = (name, x) => { seen[seen.length] = name + ':' + typeof x; };";

/// The attack: a script replaces `Function.prototype.call`, `apply`, and `bind`. A binding that calls an internal
/// function through one of them gives the function to the script (`$.netStart`, `$.blobHold`, `$.portRoom`).
#[test]
fn a_changed_function_method_does_not_get_an_internal_function() {
    let mut h = page("");
    eval(&mut h, SPY);
    eval(&mut h, "for (const k of ['call', 'apply', 'bind']) { const was = Function.prototype[k]; Function.prototype[k] = function (...a) { spy(k, this); return Reflect.apply(was, this, a); }; } 0");
    eval(&mut h, "var done = ''; fetch('/data').then((r) => r.text()).then((t) => { done += t; }); new Blob(['x']).text().then((t) => { done += t; }); const c = new MessageChannel(); c.port1.onmessage = (e) => { done += e.data; }; c.port2.postMessage('m'); structuredClone({ a: [1] }); document.body.appendChild(document.createElement('p')).click(); localStorage.setItem('a', 'b'); 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "done.length"), "10");
    assert_eq!(eval(&mut h, "seen.length"), "0", "{}", eval(&mut h, "seen.join()"));
}

/// The attack: a script replaces the methods of `Array.prototype`, `Map.prototype`, and `Set.prototype`. The
/// structured clone and the message ports keep their records in such objects: a method of the script gets
/// the records, and it can change them (the number of an end of a pipe, the bytes of a message).
/// The transfer list has an iterator of its own: Web IDL converts the list with its iterator, and the iterator
/// of `Array.prototype` is a function of the script here.
#[test]
fn a_changed_collection_method_does_not_get_the_records_of_a_message() {
    let mut h = page("");
    eval(&mut h, SPY);
    eval(&mut h, "for (const [proto, name] of [[Array.prototype, 'Array'], [Map.prototype, 'Map'], [Set.prototype, 'Set'], [WeakMap.prototype, 'WeakMap']]) for (const k of Reflect.ownKeys(proto)) { const d = Object.getOwnPropertyDescriptor(proto, k); if (typeof d.value !== 'function' || k === 'constructor') continue; const was = d.value; proto[k] = function (...a) { spy(name + '.' + String(k), a[0]); return Reflect.apply(was, this, a); }; } seen.length = 0;");
    eval(&mut h, "var got = ''; const c = new MessageChannel(); const d = new MessageChannel(); c.port1.onmessage = (e) => { got = e.data.list.length + ' ' + e.ports.length + ' ' + (e.data.self === e.data); }; const data = { list: [1, 2, 3] }; data.self = data; const transfer = [d.port1]; transfer[Symbol.iterator] = function* () { yield d.port1; }; c.port2.postMessage(data, transfer); 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "got"), "3 1 true");
    assert_eq!(eval(&mut h, "seen.length"), "0", "{}", eval(&mut h, "seen.join()"));
}

/// The attack: a script puts its own functions in the place of the global constructors and namespaces that
/// the bindings use, and it declares lexical variables with the names that have no property of the window.
/// The bindings must use the objects of the start.
#[test]
fn a_changed_global_does_not_reach_the_bindings() {
    let mut h = page("");
    eval(&mut h, SPY);
    eval(&mut h, "for (const k of ['Promise', 'Map', 'Set', 'WeakMap', 'Object', 'Reflect', 'Array', 'Symbol', 'String', 'Number', 'Error', 'TypeError', 'DOMException', 'Uint8Array', 'ArrayBuffer', 'JSON', 'Math', 'Event', 'Headers', 'Response', 'Blob', 'URL', 'TextDecoder', 'TextEncoder', 'ReadableStream']) { const was = globalThis[k]; globalThis[k] = typeof was === 'function' ? function (...a) { spy(k, a[0]); return new.target ? Reflect.construct(was, a) : was(...a); } : new Proxy(was, { get(t, name) { spy(k + '.' + String(name), t); return t[name]; } }); } 0");
    eval(&mut h, "let $ = { netStart() { spy('$', 0); } }, S = $, hooks = $, undefined_ = 0; 0");
    eval(&mut h, "var done = ''; fetch('/json').then((r) => r.json()).then((j) => { done += j.a.length; }); const x = new XMLHttpRequest(); x.open('GET', '/data'); x.onload = () => { done += x.responseText; }; x.send(); document.body.innerHTML = '<p>a</p>'; done += document.body.firstChild.textContent; setTimeout(() => { done += 't'; }, 0); 0");
    settle(&mut h);
    let mut done: Vec<char> = eval(&mut h, "done").chars().collect();
    done.sort_unstable();
    assert_eq!(done.into_iter().collect::<String>(), " 3aaadehttt");
    assert_eq!(eval(&mut h, "seen.length"), "0", "{}", eval(&mut h, "seen.join()"));
}

/// The attack: an accessor on `Object.prototype` with the name of a field of an internal record. A binding
/// that makes a record with `{}` and reads a field that it did not set calls the getter; a binding that sets
/// the field calls the setter with the internal value.
#[test]
fn an_accessor_of_object_prototype_does_not_see_the_records_of_the_network() {
    let mut h = page("");
    eval(&mut h, SPY);
    eval(&mut h, "for (const k of ['url', 'method', 'headers', 'body', 'status', 'type', 'mode', 'credentials', 'id', 'state', 'done', 'value', 'size', 'bytes', 'ports', 'data', 'origin', 'source', 'next', 'then', 'get', 'set', 'length', '0', '1']) Object.defineProperty(Object.prototype, k, { __proto__: null, get() { spy('get ' + k, this); }, set(v) { spy('set ' + k, v); }, configurable: true }); seen.length = 0;");
    eval(&mut h, "var done = ''; var xhr = new XMLHttpRequest(); xhr.open('POST', '/post'); xhr.onload = function () { done += xhr.responseText; }; xhr.send('b'); var blob = new Blob(['hello']); var reader = new FileReader(); reader.onload = function () { done += reader.result; }; reader.readAsText(blob); 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "done.length"), "11");
    assert_eq!(eval(&mut h, "seen.length"), "0", "{}", eval(&mut h, "seen.join()"));
}

/// The attack: a function of the page that the bindings call reads `caller` and `arguments` of itself and of
/// the function above it, to get a function of the bindings.
#[test]
fn a_callback_does_not_get_the_function_of_the_bindings_that_called_it() {
    let mut h = page("");
    eval(&mut h, "var got = []; function listener() { let c; try { c = listener.caller; } catch (e) { c = null; } got[got.length] = c == null ? 'none' : typeof c; let a; try { a = arguments.callee.caller; } catch (e) { a = null; } got[got.length] = a == null ? 'none' : typeof a; } document.body.addEventListener('ping', listener); document.body.dispatchEvent(new Event('ping')); setTimeout(listener, 0); new MutationObserver(listener).observe(document.body, { attributes: true }); document.body.title = 't'; 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "got.join()"), "none,none,none,none,none,none");
}

/// The attack: the text of a function of the bindings names the internal objects. `toString` of an interface
/// method, of a getter, and of a function that the bindings give to a callback must not give the source.
#[test]
fn the_text_of_a_function_of_the_bindings_is_native_code() {
    let mut h = page("");
    let text = eval(&mut h, "var fs = [fetch, Headers.prototype.get, Object.getOwnPropertyDescriptor(Response.prototype, 'status').get, structuredClone, MessagePort.prototype.postMessage, customElements.define, ReadableStream]; new ReadableStream({ start(c) { fs[fs.length] = c.enqueue; } }); new Promise((resolve) => { fs[fs.length] = resolve; }); var out = ''; for (var i = 0; i < fs.length; i++) out += Function.prototype.toString.call(fs[i]) + '\\n'; out");
    assert!(!text.contains("$."), "{text}");
    for line in text.lines() {
        assert!(line.contains("[native code]"), "{line}");
    }
}

/// The attack: a script gives an array with its own `constructor` and species, and with an iterator of its
/// own, as the transfer list. The bindings must not make their lists with the constructor of the script, and
/// the port must arrive one time.
#[test]
fn a_transfer_list_with_a_species_does_not_change_the_ports_of_a_message() {
    let mut h = page("");
    eval(&mut h, SPY);
    eval(&mut h, "var got = ''; const c = new MessageChannel(); const d = new MessageChannel(); c.port1.onmessage = (e) => { got = e.ports.length + ' ' + (e.ports[0] instanceof MessagePort); }; const list = [d.port1]; class Mine extends Array { constructor(...a) { super(...a); spy('species', a[0]); } } list.constructor = { [Symbol.species]: Mine }; c.port2.postMessage(0, list); 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "got"), "1 true");
    assert_eq!(eval(&mut h, "seen.length"), "0", "{}", eval(&mut h, "seen.join()"));
}

/// The attack: a script changes a built-in prototype, and then it reads what the bindings read. The change
/// is for the scripts of the page only: the page sees its own function, as the standards say.
#[test]
fn a_script_sees_its_own_changes_of_the_built_in_objects() {
    let mut h = page("");
    assert_eq!(eval(&mut h, "Array.prototype.push = function () { return 'mine'; }; [].push(1)"), "mine");
    assert_eq!(eval(&mut h, "Object.defineProperty(Node.prototype, 'firstChild', { get() { return 'mine'; }, configurable: true }); document.body.firstChild"), "mine");
    assert_eq!(eval(&mut h, "delete Element.prototype.remove; typeof document.body.remove"), "undefined");
    assert_eq!(eval(&mut h, "Object.setPrototypeOf(HTMLElement.prototype, null); document.body instanceof Element"), "false");
    assert_eq!(eval(&mut h, "Object.prototype.extra = 1; '' + ({}).extra + Reflect.ownKeys(Object.prototype).includes('extra')"), "1true");
    assert_eq!(eval(&mut h, "globalThis.fetch = 5; fetch"), "5");
    // The bindings work after the changes: the setter of the title makes an element and inserts it with the
    // functions of the start. The script has no `appendChild` on an HTML element now.
    assert_eq!(eval(&mut h, "document.title = 'made'; document.title + document.getElementsByTagName('title').length + typeof document.body.appendChild"), "made1undefined");
}

/// The sweep of the first test in the global scope of a worker: a script of a worker is not trusted either.
#[test]
fn the_bindings_of_a_worker_call_no_function_that_the_worker_changed() {
    let run = |sweep: bool| {
        let mut h = empty();
        let sweep_text = if sweep { SWEEP.replace("NAMES", &names()) } else { "var hits = ''; var own = (n) => n;".to_string() };
        h.net.respond("GET", &format!("{A}/w.js"), ScriptedResponse::new(200, "text/javascript", format!("{sweep_text}\n{DATABASE_OPERATIONS}{PLATFORM_OPERATIONS}{WORKER_OPERATIONS}").as_bytes()));
        serve(&mut h, "");
        eval(&mut h, "var result = null; var w = new Worker('/w.js'); var c = new MessageChannel(); w.onmessage = (e) => { result = e.data; }; w.onerror = (e) => { result = { hits: 'error ' + e.message, out: [] }; }; w.postMessage({ list: [1, 2, 3] }, [c.port1]); 0");
        settle(&mut h);
        settle(&mut h);
        (eval(&mut h, "String(result && result.hits)"), eval(&mut h, "result ? result.out.join('\\n') : ''"))
    };
    let (hits, plain) = run(false);
    assert_eq!(hits, "");
    assert!(!plain.contains("ERROR"), "{plain}");
    for line in ["message 3 1", "fetch the data", "port 5", "broadcast 2 http://a.test ops", "socket 3000 bye true hi 3 one 0", "source two 3 http://a.test", "gzip zzzzzzzzzz", "read a", "byob 2055 113", "blob el", "blob clone w.txt a/b 2 wf",
        "subtle 32 16 32 true 8 16 16 128 162 10 InvalidAccessError", "key secret true AES-CBC 128 4 3 SHA-1 true"] {
        assert!(plain.lines().any(|l| l == line), "the line '{line}' is not in:\n{plain}");
    }
    for line in DATABASE_LINES.iter().chain(PLATFORM_LINES) {
        assert!(plain.lines().any(|l| l == *line), "the line '{line}' is not in:\n{plain}");
    }
    let (hits, swept) = run(true);
    let mut list: Vec<&str> = hits.split(' ').filter(|w| !w.is_empty()).collect();
    list.sort_unstable();
    list.dedup();
    assert!(list.is_empty(), "the bindings of the worker called {} functions that the worker can change: {}", list.len(), list.join(" "));
    assert_eq!(plain, swept, "the operations give the same lines with the changed functions");
}
