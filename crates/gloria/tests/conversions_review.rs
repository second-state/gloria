//! Review tests of the conversion operations (js/convert.rs). The first test puts spies on `Object.prototype`
//! and `Array.prototype` and runs many functions of the bindings: a spy that a conversion calls with an object
//! that the script did not make is an object of the bindings that a script got.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";

fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>")));
    h.net.respond("GET", &format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"the data"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn settle(h: &mut Harness) {
    for _ in 0..12 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

/// The names that the bindings read with `member` and with `fill`, and the names of the callbacks.
const NAMES: &str = "abort attributeFilter attributeOldValue attributes autoAllocateChunkSize baseURL body box bubbles buffered byteLength cache cancel cancelable characterData characterDataOldValue childList clonable close colorSpace composed credentials data delegatesFocus detail disabled disabledFeatures duplex duration end endings entryTypes extends fatal flatten flush formAssociated hasUAVisualTransition headers height highWaterMark ignoreBOM integrity is2D keepalive key lastEventId lastModified left lengthComputable loaded media method mode name newURL newValue next observedAttributes oldURL oldValue origin persisted ports preventAbort preventCancel preventClose priority promise prototype pull readable readableType reason redirect referrer referrerPolicy return root rootMargin serializable serializableShadowRoots shadowRoots signal size slotAssignment source start startTime state status statusText storageArea stream subtree targetOrigin threshold timeout top total transfer transform type url value width window writable writableType write x y view screenX screenY clientX clientY ctrlKey shiftKey altKey metaKey button buttons relatedTarget movementX movementY deltaX deltaY deltaZ deltaMode pointerId pressure tiltX tiltY pointerType isPrimary code location repeat isComposing inputType submitter propertyName elapsedTime pseudoElement oldState newState animationName message filename lineno colno error connectedCallback disconnectedCallback adoptedCallback attributeChangedCallback handleEvent acceptNode done a b c d e f m11 m12 m13 m14 m21 m22 m23 m24 m31 m32 m33 m34 m41 m42 m43 m44 w z";

/// The spies. `M(o)` marks an object of the script. `leaks` gets a line for each object that is not marked.
fn spies() -> String {
    format!(
        "(() => {{
  const mine = new WeakSet(); globalThis.M = (o) => {{ mine.add(o); return o; }};
  const leaks = globalThis.leaks = [];
  const toS = Object.prototype.toString, keys = Object.keys, proto = Object.getPrototypeOf, isNode = (o) => typeof Node === 'function' && o instanceof Node, isEvent = (o) => o instanceof Event;
  const say = (o) => {{ try {{ const p = proto(o); return toS.call(o) + ' proto=' + (p === null ? 'null' : p === Object.prototype ? 'Object' : p === Array.prototype ? 'Array' : toS.call(p)) + ' keys=' + keys(o).join('|'); }} catch (e) {{ return 'unreadable'; }} }};
  const note = (where, o) => {{ if (globalThis.spying) globalThis.seen = (globalThis.seen || 0) + 1; if (globalThis.spying && o !== null && (typeof o === 'object' || typeof o === 'function') && !mine.has(o) && o !== globalThis && !isNode(o) && !isEvent(o)) leaks.push(where + ': ' + say(o) + ' at ' + String(new Error().stack).split('\\n').slice(2, 5).join(' / ')); }};
  for (const name of '{NAMES}'.split(' ')) {{
    if (Object.prototype.hasOwnProperty(name)) continue;
    Object.defineProperty(Object.prototype, name, {{ __proto__: null, get() {{ note('get ' + name, this); return undefined; }}, set(v) {{ Object.defineProperty(this, name, {{ __proto__: null, value: v, writable: true, enumerable: true, configurable: true }}); }}, configurable: true }});
  }}
  const iter = Array.prototype[Symbol.iterator], join = Array.prototype.join;
  Array.prototype[Symbol.iterator] = function () {{ note('Array iterator', this); return iter.call(this); }};
  Array.prototype.toString = function () {{ note('Array toString', this); return join.call(this); }};
  Object.prototype.toString = function () {{ note('toString', this); return toS.call(this); }};
  Object.prototype.valueOf = function () {{ note('valueOf', this); return this; }};
  Object.defineProperty(Object.prototype, Symbol.toPrimitive, {{ __proto__: null, get() {{ note('toPrimitive', this); return undefined; }}, configurable: true }});
  Object.defineProperty(Object.prototype, Symbol.asyncIterator, {{ __proto__: null, get() {{ note('asyncIterator', this); return undefined; }}, configurable: true }});
  globalThis.spying = true;
}})(); 0"
    )
}

/// Many functions of the bindings, with dictionaries and lists of the script (marked). `new Headers(headers)` is
/// not in the list: the pairs that the iterator of `Headers` gives are new arrays, and the conversion of each pair
/// calls `Array.prototype[Symbol.iterator]` of the script, as Web IDL says.
const EXERCISE: &str = "globalThis.errs = []; globalThis.step = async (name, f) => { try { await f(); } catch (e) { errs[errs.length] = name + ': ' + e.name + ' ' + e.message; } };
(async () => {
  const d = document.body;
  await step('events of rust', () => { const i = document.createElement('input'); d.appendChild(i); i.focus(); i.blur(); i.click(); const det = document.createElement('details'); d.appendChild(det); det.open = true; });
  await step('messages', () => { postMessage(M({ a: 1 }), '*'); const c = new MessageChannel(); c.port1.onmessage = () => {}; c.port2.postMessage(M({ a: 1 })); });
  await step('history', () => { history.pushState(M({ s: 1 }), ''); location.hash = '#x'; });
  await step('rejection', () => { Promise.reject(M(new Error('r'))); });
  await step('error', () => { setTimeout(() => { throw M(new Error('e')); }, 0); });
  await step('fetch', async () => { const r = await fetch('/data'); const c = r.clone(); await c.blob(); const rd = r.body.getReader(); await rd.read(); });
  await step('request', async () => { const q = new Request('/data', M({ method: 'POST', body: 'b', headers: M({ a: 'b' }) })); q.clone(); await fetch(q); });
  await step('response', async () => { Response.json(M({ a: 1 })); Response.redirect('http://a.test/x'); Response.error(); const r = new Response('t', M({ status: 201, headers: M([M(['a', 'b'])]) })); await r.text(); });
  await step('xhr', () => new Promise((res) => { const x = new XMLHttpRequest(); x.open('GET', '/data'); x.responseType = 'blob'; x.onloadend = res; x.onprogress = () => {}; x.send(); }));
  await step('reader', () => new Promise((res) => { const f = new FileReader(); f.onloadend = res; f.readAsText(new Blob(M(['abc']), M({ type: 'text/plain' }))); }));
  await step('blob', async () => { const b = new Blob(M(['a', new Uint8Array(2)])); await b.slice(0, 1, 'x').text(); await new Response(b.stream()).text(); new File(M(['a']), 'n', M({ lastModified: 1 })); });
  await step('form data', () => { const fd = new FormData(); fd.append('f', new Blob(M(['x'])), 'n'); fd.append('g', 'v'); const form = document.createElement('form'); form.innerHTML = '<input name=a value=b>'; new FormData(form); });
  await step('streams', async () => {
    const enc = new Blob(M(['hello'])).stream().pipeThrough(new CompressionStream('gzip')).pipeThrough(new DecompressionStream('gzip')).pipeThrough(new TextDecoderStream());
    await new Response(enc.pipeThrough(new TextEncoderStream())).text();
    const t = ReadableStream.from(M(['x', 'y'])).tee(), a = t[0], b = t[1]; await a.pipeTo(new WritableStream(M({ write() {} }))); for await (const v of b) {}
    const rs = new ReadableStream(M({ pull(c) { c.close(); } }), new CountQueuingStrategy(M({ highWaterMark: 1 }))); await rs.getReader().read();
    new ByteLengthQueuingStrategy(M({ highWaterMark: 1 })).size(new Uint8Array(1));
  });
  await step('canvas', () => new Promise((res) => { const c = document.createElement('canvas'); const x = c.getContext('2d'); x.fillRect(0, 0, 1, 1); x.setTransform(x.getTransform()); x.roundRect(0, 0, 4, 4, M([1, M({ x: 1, y: 1 })])); x.putImageData(x.getImageData(0, 0, 1, 1), 0, 0); new DOMPoint(1, 2).matrixTransform(new DOMMatrix().translate(1, 1)); DOMMatrix.fromMatrix(M({ a: 1 })); c.toBlob(res); }));
  await step('urls', () => { const u = new URL('http://a.test/?a=b'); u.searchParams.append('c', 'd'); new URLSearchParams(M([M(['a', 'b'])])); new URLSearchParams(M({ a: 'b' })); });
  await step('headers', () => { const h = new Headers(M({ a: 'b' })); h.append('c', 'd'); });
  await step('performance', () => { performance.mark('a', M({ detail: M({}) })); performance.measure('m', M({ start: 'a' })); new PerformanceObserver(() => {}).observe(M({ entryTypes: M(['mark']) })); });
  await step('clone', () => { structuredClone(M({ a: M([1]) }), M({ transfer: M([]) })); });
  await step('signals', () => { const ac = new AbortController(); AbortSignal.any(M([ac.signal])); AbortSignal.timeout(1); ac.abort(); });
  await step('custom', () => { class C extends HTMLElement { connectedCallback() {} } M(C); M(C.prototype); customElements.define('x-a', C); d.appendChild(document.createElement('x-a')); });
  await step('shadow', () => { const h = document.createElement('div'); d.appendChild(h); h.attachShadow(M({ mode: 'open' })).innerHTML = '<slot></slot>'; h.getHTML(M({})); h.shadowRoot.firstChild.assignedNodes(M({})); });
  await step('observers', () => { new IntersectionObserver(() => {}, M({ threshold: M([0, 1]) })).observe(d); new ResizeObserver(() => {}).observe(d, M({})); new MutationObserver(() => {}).observe(d, M({ childList: true, attributeFilter: M(['a']) })); });
  await step('walker', () => { const w = document.createTreeWalker(d, 0xFFFFFFFF, M({ acceptNode() { return 1; } })); w.nextNode(); });
  await step('workers', () => { const w = new Worker('data:text/javascript,postMessage(1);onmessage=()=>postMessage(2)', M({ type: 'classic' })); w.onmessage = () => {}; w.postMessage(M({ a: 1 })); });
  await step('events', () => { new CustomEvent('c', M({ detail: 1 })); new MessageEvent('m', M({ ports: M([]) })); new ErrorEvent('e', M({})); new MouseEvent('m', M({})); new PopStateEvent('p', M({})); new ProgressEvent('p', M({})); document.createEvent('CustomEvent'); });
  await step('dom', () => { d.append('a', document.createElement('b')); const t = document.createTextNode('abc'); t.replaceData(0, 1, 'z'); d.classList.add('k'); d.scrollTo(M({ left: 0, top: 0 })); scrollTo(M({ top: 0 })); const r = document.createRange(); r.setStart(d, 0); r.comparePoint(d, 0); new DOMRect(1, 2, 3, 4); DOMRect.fromRect(M({})); });
  await step('text', () => { new TextDecoder('utf-8', M({ fatal: false })).decode(new Uint8Array(1), M({ stream: true })); new TextEncoder().encodeInto('a', new Uint8Array(4)); btoa('a'); });
  await step('sheets', () => { const s = new CSSStyleSheet(M({ media: 'all' })); s.replaceSync('p{}'); s.insertRule('a{}', 0); document.adoptedStyleSheets = M([s]); });
  globalThis.exercised = true;
})(); 0";

#[test]
fn no_object_of_the_bindings_reaches_a_spy_of_the_script() {
    let mut h = page("<p id=p>text</p>");
    h.net.respond("POST", &format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"posted"));
    eval(&mut h, &spies());
    eval(&mut h, EXERCISE);
    for _ in 0..10 {
        h.clock.advance(50.0);
        h.settle();
    }
    // Events of the user that Rust makes.
    h.page.eval("var input = document.createElement('input'); input.id = 'i'; document.body.appendChild(input); 0").unwrap();
    settle(&mut h);
    h.click_id("i");
    h.text("ab");
    h.key("Tab");
    settle(&mut h);
    // A control: the spies see an object that the script did not mark.
    assert_eq!(eval(&mut h, "(() => { const n = leaks.length; const probe = {}; probe.data; const found = leaks.length - n; leaks.length = n; return found + ' ' + (seen > 100); })()"), "1 true");
    let report = eval(&mut h, "globalThis.spying = false; String(globalThis.exercised) + '\\n' + errs.join('\\n') + '\\n--\\n' + [...new Set(leaks)].join('\\n')");
    println!("{report}");
    let leaks = report.split("\n--\n").nth(1).unwrap_or("");
    assert!(report.starts_with("true"), "{report}");
    assert_eq!(leaks, "", "objects of the bindings reached a spy:\n{leaks}");
}

/// Web IDL converts the arguments before the steps. A `valueOf` of the width that detaches the buffer: the
/// constructor then reads the length of the detached data (0), and it throws an InvalidStateError.
#[test]
fn image_data_converts_the_width_before_it_reads_the_data() {
    let mut h = page("");
    let out = eval(
        &mut h,
        "(() => { const a = new Uint8ClampedArray(16); try { const d = new ImageData(a, { valueOf() { structuredClone(0, { transfer: [a.buffer] }); return 2; } }); return 'made ' + d.width + 'x' + d.height + ' data ' + d.data.length; } catch (e) { return e.name; } })()",
    );
    assert_eq!(out, "InvalidStateError");
}

/// `TextDecoder.decode(input, options)`: Web IDL converts `options` before the steps copy the bytes of `input`.
/// A getter of `stream` that changes the bytes: the decoder decodes the new bytes.
#[test]
fn text_decoder_converts_the_options_before_it_copies_the_bytes() {
    let mut h = page("");
    let out = eval(&mut h, "(() => { const b = new Uint8Array([97]); return new TextDecoder().decode(b, { get stream() { b[0] = 98; return false; } }); })()");
    assert_eq!(out, "b");
}

/// A sequence of Web IDL converts each element when the iterator gives it: the `toString` of a part runs
/// before the next `next`.
#[test]
fn blob_parts_convert_each_part_when_the_iterator_gives_it() {
    let mut h = page("");
    let out = eval(
        &mut h,
        "(() => { const log = []; let i = 0; const parts = { [Symbol.iterator]() { return { next() { log.push('next' + i); return i < 2 ? { done: false, value: { toString() { log.push('str'); return 'p'; } }, _: i++ } : { done: true }; } }; } }; new Blob(parts); return log.join(); })()",
    );
    assert_eq!(out, "next0,str,next1,str,next2");
}

/// `MessageEvent` with `ports` that are not `MessagePort` objects: `sequence<MessagePort>` is a TypeError.
#[test]
fn message_event_checks_each_port() {
    let mut h = page("");
    let out = eval(&mut h, "(() => { try { return new MessageEvent('m', { ports: [1, {}] }).ports.length; } catch (e) { return e.name; } })()");
    assert_eq!(out, "TypeError");
}

/// The bytes of one foreign frame after a full collection: the size of its realm and its bindings.
#[test]
#[ignore = "a measurement"]
fn measure_the_bytes_of_a_foreign_frame() {
    let mut h = empty();
    h.page.set_heap_limit(64 << 20);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<iframe id=f src='http://b.test/frame'></iframe>"));
    h.net.respond("GET", "http://b.test/frame", ScriptedResponse::html(""));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h.page.gc();
    let heap = h.page.heap_memory();
    println!("MEASURE foreign_bytes={} bytes={}", heap.foreign_bytes, heap.bytes);
}

/// The same spies in a dedicated worker: the bindings of a worker (`prelude.js`, `net.js`, `common.js`,
/// `streams.js`, `scope.js`) convert the values of its scripts.
#[test]
fn no_object_of_the_bindings_of_a_worker_reaches_a_spy() {
    let mut h = page("");
    h.net.respond("GET", &format!("{A}/w.js"), ScriptedResponse::new(200, "text/javascript", format!("{}\n{WORKER}", spies()).as_bytes()));
    eval(&mut h, "globalThis.got = ''; const w = new Worker('/w.js'); w.onmessage = (e) => { if (typeof e.data === 'string') got = e.data; }; w.postMessage({ a: 1 }); 0");
    for _ in 0..20 {
        h.clock.advance(50.0);
        h.settle();
    }
    let report = eval(&mut h, "got");
    println!("{report}");
    assert!(report.starts_with("done"), "{report}");
    assert!(!report.contains("--\n") || report.ends_with("--\n"), "objects of the bindings reached a spy:\n{report}");
}

const WORKER: &str = "globalThis.errs = []; const step = async (name, f) => { try { await f(); } catch (e) { errs[errs.length] = name + ': ' + e.name + ' ' + e.message; } };
onmessage = () => {};
(async () => {
  await step('fetch', async () => { const r = await fetch('/data'); await r.clone().blob(); await r.body.getReader().read(); });
  await step('request', async () => { const q = new Request('/data', M({ method: 'GET', headers: M({ a: 'b' }) })); q.clone(); Response.json(M({ a: 1 })); await new Response('t', M({ status: 201 })).text(); });
  await step('blob', async () => { const b = new Blob(M(['a', new Uint8Array(2)]), M({ type: 'x' })); await b.slice(0, 1).text(); new File(M(['a']), 'n', M({})); const fd = new FormData(); fd.append('f', b, 'n'); });
  await step('streams', async () => { const s = new Blob(M(['hello'])).stream().pipeThrough(new CompressionStream('gzip')).pipeThrough(new DecompressionStream('gzip')).pipeThrough(new TextDecoderStream()); await new Response(s.pipeThrough(new TextEncoderStream())).text(); const t = ReadableStream.from(M(['x'])).tee(); await t[0].pipeTo(new WritableStream(M({ write() {} }))); });
  await step('text', () => { new TextDecoder('utf-8', M({})).decode(new Uint8Array(1), M({ stream: true })); new URLSearchParams(M({ a: 'b' })); new URL('http://a.test/?q'); });
  await step('clone', () => { structuredClone(M({ a: 1 }), M({ transfer: M([]) })); const c = new MessageChannel(); c.port1.onmessage = () => {}; c.port2.postMessage(M({ a: 1 }), M([])); });
  await step('events', () => { new MessageEvent('m', M({ data: 1 })); new CustomEvent('c', M({})); new ErrorEvent('e', M({})); AbortSignal.any(M([new AbortController().signal])); performance.mark('a', M({})); });
  await step('timers', () => { setTimeout('0', 0); setTimeout(() => { throw M(new Error('e')); }, 0); Promise.reject(M(new Error('r'))); });
  await new Promise((r) => setTimeout(r, 50));
  globalThis.spying = false;
  postMessage('done\\n' + errs.join('\\n') + '\\n--\\n' + [...new Set(leaks)].join('\\n'));
})();";

/// s31 of `frames_review.rs`, with a record of each round: the count of `OutOfMemory` events and the bytes of
/// the foreign documents. Run it at the base commit and at the branch.
#[test]
#[ignore = "a measurement"]
fn s31_probe_rounds() {
    use gloria::navigate::PageEvent;
    const MIB: usize = 1 << 20;
    let mut h = empty();
    h.page.set_heap_limit(64 * MIB);
    h.net.respond("GET", "http://a.test/", ScriptedResponse::html("<!doctype html><title>doc</title><body><iframe id=f src='http://b.test/frame'></iframe></body>"));
    h.net.respond("GET", "http://b.test/frame", ScriptedResponse::html("<!doctype html><title>doc</title><body></body>"));
    h.page.navigate("http://a.test/");
    for _ in 0..12 {
        h.clock.advance(20.0);
        h.settle();
    }
    let _ = h.page.eval_in_frame(0, "var hold = []; var timer = setInterval(() => { for (;;) hold.push(new Array(4096).fill(1.5)); }, 1); 1");
    let mut line = String::new();
    for _ in 0..12 {
        h.clock.advance(5.0);
        h.page.pump();
        let n = h.page.take_events().iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count();
        let m = h.page.heap_memory();
        line += &format!("[{n} {:.2}MiB] ", m.foreign_bytes as f64 / MIB as f64);
    }
    println!("S31 {line}");
}

/// `new Response(view, init)`: Web IDL converts `init` before the steps copy the bytes of the view. A getter
/// that detaches the buffer: the response has an empty body ("get a copy of the bytes held by
/// the buffer source" of a detached buffer is an empty byte sequence).
#[test]
fn response_with_a_body_that_a_getter_detaches() {
    let mut h = page("");
    eval(&mut h, "globalThis.out = ''; (async () => { try { const v = new Uint8Array([97, 98]); const r = new Response(v, { get status() { structuredClone(0, { transfer: [v.buffer] }); return 200; } }); out = 'body=' + (await r.text()); } catch (e) { out = e.name + ' ' + e.message; } })(); 0");
    assert_eq!(eval(&mut h, "out"), "body=");
}

/// `Headers.append(name, value)`: Web IDL converts the two ByteString arguments before the steps validate the
/// name. A name that is not valid: the `toString` of the value runs, then the function throws.
#[test]
fn headers_convert_the_value_before_they_check_the_name() {
    let mut h = page("");
    let out = eval(&mut h, "(() => { let called = false; try { new Headers().append('bad name', { toString() { called = true; return 'v'; } }); } catch (e) { return e.name + ' ' + called; } })()");
    assert_eq!(out, "TypeError true");
}

/// `console.count(label)`: the label is a DOMString. Two objects with the same text are one label.
#[test]
fn console_count_converts_its_label() {
    let mut h = page("");

    let log = { let _ = h.page.take_log(); h.page.eval("console.count({ toString() { return 'L'; } }); console.count({ toString() { return 'L'; } }); 0").unwrap(); h.page.take_log() }.into_iter().map(|l| l.text).collect::<Vec<_>>().join("|");
    assert_eq!(log, "L: 1|L: 2");
}
