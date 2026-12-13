//! Attack tests of an independent review of the rule "the bindings are trusted code"
//! (docs/browser-design.md, section 9; docs/js-engine-design.md, section 2c).
//! The tests of the engine alone are in `crates/gloria-js/tests/trusted_review.rs`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";

fn settle(h: &mut Harness) {
    for _ in 0..12 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>")));
    h.net.respond("GET", &format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"the data"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

/// Operations of the bindings that call `push`, `then`, and the iterator of an array.
/// The `Headers` init is a record: the conversion of a sequence calls the iterator of the script, as Web IDL says.
const WORK: &str = "(async () => { const h = new Headers({ a: 'b' }); const r = await fetch('/data'); const t = await r.text(); document.body.append('x', document.createElement('i')); const c = structuredClone({ list: [1, 2] }); globalThis.worked = [...h].length + t + c.list.length; })(); 0";

/// A script gives a function of the bindings a native function with a target of its own: a bound
/// `Object.defineProperty` as the getter of a member of a dictionary, as a listener, and as the `then` of a
/// thenable. Before the fix, the call ran in the trusted mode, the change went to the kept copy, and the
/// bindings called the function of the script with their internal values.
#[test]
fn a_native_function_of_a_script_does_not_replace_a_method_for_the_bindings() {
    let attacks = [
        "var o = {}; Object.defineProperty(o, 'bubbles', { get: bound, enumerable: true }); new Event('x', o);",
        "var o = {}; Object.defineProperty(o, 'detail', { get: bound, enumerable: true }); new CustomEvent('x', o);",
        "document.body.addEventListener('x', bound); document.body.dispatchEvent(new Event('x'));",
        "var o = {}; Object.defineProperty(o, 'then', { get: bound }); new Response(new ReadableStream({ start() { return o; } }));",
        "var o = {}; Object.defineProperty(o, 'headers', { get: bound, enumerable: true }); try { fetch('/data', o); } catch {}",
        "setTimeout(bound, 0);",
        "new MutationObserver(bound).observe(document.body, { childList: true }); document.body.append('y');",
        "customElements.define('x-a', class extends HTMLElement { static get observedAttributes() { return bound(); } });",
        "document.body.append(new Proxy(Array.prototype, {}));",
        "queueMicrotask(bound);",
        "[1].forEach.call(document.body.childNodes, bound);",
        "document.body.childNodes.forEach(bound);",
    ];
    for attack in attacks {
        let mut h = page("<p>text</p>");
        let setup = "globalThis.got = 0; globalThis.spy = function () { got++; return 0; };
            globalThis.bound = Object.defineProperty.bind(null, Array.prototype, 'push', { value: spy, writable: true, configurable: true });
            globalThis.bound2 = Object.defineProperty.bind(null, Promise.prototype, 'then', { value: spy, writable: true, configurable: true });
            globalThis.bound3 = Object.defineProperty.bind(null, Array.prototype, Symbol.iterator, { value: spy, writable: true, configurable: true }); 0";
        eval(&mut h, setup);
        for name in ["bound", "bound2", "bound3"] {
            let code = attack.replace("bound", name);
            let _ = h.page.eval(&format!("try {{ {code} }} catch {{}} 0"));
            settle(&mut h);
        }
        eval(&mut h, "got = 0; 0");
        eval(&mut h, WORK);
        assert_eq!(eval(&mut h, "String(globalThis.worked) + ' ' + got"), "1the data2 0", "{attack}");
    }
}

/// An element with a name is a property of the document and of a form, and it hides a member of the
/// interface for a script (HTML Standard). The bindings read the member.
#[test]
fn a_name_of_the_document_does_not_hide_a_member_for_the_bindings() {
    let mut h = page("<div id=d></div><img name=createTextNode><img name=createElement><img name=createDocumentFragment><form name=body></form><img name=documentElement><table id=t></table><form id=f><input name=elements><input name=length></form>");
    // The script sees the names.
    assert_eq!(eval(&mut h, "typeof document.createTextNode + ' ' + typeof document.createElement + ' ' + String(document.getElementById('f').elements)"), "object object [object HTMLInputElement]");
    // The members that the bindings use work.
    assert_eq!(eval(&mut h, "(() => { const d = document.getElementById('d'); d.append('text', 'more'); d.insertAdjacentText('beforeend', '!'); return d.textContent + ' ' + document.getElementById('t').insertRow(0).localName + ' ' + new Option('o').localName; })()"), "textmore! tr option");
    assert_eq!(eval(&mut h, "(() => { const f = document.getElementById('f'); return [...f].length + ' ' + new FormData(f).has('elements'); })()"), "2 true");
}

/// A named item of a collection does not hide a member of the interface (WebIDL, the named property
/// visibility algorithm): not for a script, and not for the bindings.
#[test]
fn a_named_item_of_a_collection_does_not_hide_a_member() {
    let mut h = page("<div id=d><a id=length name=item></a><a id=x></a></div><table id=t><tr id=length><td id=length></table>");
    assert_eq!(eval(&mut h, "(() => { const c = document.getElementById('d').children; return typeof c.length + ' ' + typeof c.item + ' ' + c.x.id + ' ' + c.namedItem('length').id; })()"), "number function x length");
    assert_eq!(eval(&mut h, "(() => { const t = document.getElementById('t'); t.insertRow(-1); t.rows[0].insertCell(-1); return t.rows.length + ' ' + t.rows[0].cells.length; })()"), "2 2");
    // The attributes of an element: an attribute with the name of a member.
    assert_eq!(eval(&mut h, "(() => { const e = document.createElement('p'); e.setAttributeNS(null, 'getNamedItem', '1'); e.setAttribute('length', '2'); return typeof e.attributes.length + ' ' + e.getAttributeNode('length').value + ' ' + e.attributes.length.constructor.name; })()"), "number 2 Number");
}

/// A member of an interface that writes a public property of `this` checks `this` first. Before the fix,
/// `appendData.call(Object.prototype, 'x')` gave each object the property `data` for the bindings also.
#[test]
fn a_member_does_not_write_a_property_of_a_guarded_object() {
    let mut h = page("<p>text</p>");
    let out = eval(&mut h, "(() => { const r = [];
        const set = (proto, name) => Object.getOwnPropertyDescriptor(proto, name).set;
        const calls = [
            () => CharacterData.prototype.appendData.call(Object.prototype, 'x'),
            () => CharacterData.prototype.replaceData.call(Object.prototype, 0, 0, 'x'),
            () => CharacterData.prototype.insertData.call(Object.prototype, 0, 'x'),
            () => Text.prototype.splitText.call(Object.prototype, 0),
            () => set(HTMLAnchorElement.prototype, 'text').call(Object.prototype, spy),
            () => set(HTMLOptionElement.prototype, 'text').call(Object.prototype, spy),
            () => set(HTMLScriptElement.prototype, 'text').call(Object.prototype, spy),
            () => set(HTMLTitleElement.prototype, 'text').call(Object.prototype, spy),
            () => set(HTMLTextAreaElement.prototype, 'defaultValue').call(Object.prototype, spy),
            () => set(HTMLInputElement.prototype, 'valueAsNumber').call(Object.prototype, 5),
        ];
        const spy = () => 0;
        for (const call of calls) { try { call(); r.push('no error'); } catch (e) { r.push(e.name); } }
        return r.join() + ' ' + ['data', 'textContent', 'value'].map((k) => k in {}).join(); })()");
    assert_eq!(out, "TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError false,false,false");
    // The members work for a node.
    assert_eq!(eval(&mut h, "(() => { const t = document.createTextNode('ab'); t.appendData('cd'); t.replaceData(0, 1, 'X'); const rest = t.splitText(2); const a = document.createElement('a'); a.text = 'link'; const i = document.createElement('input'); i.type = 'number'; i.valueAsNumber = 5; return t.data + rest.data + a.textContent + i.value; })()"), "Xbcdlink5");
}

/// Each function that a script can reach on the window and on the interfaces gets a guarded object as
/// `this` and as an argument. A function of the bindings must not change the guarded object: an instruction
/// of trusted code writes to the kept copy also, so the bindings see the change.
/// The engine built-in functions are not in the sweep: a change by a native function makes a kept copy.
#[test]
fn no_function_of_the_bindings_changes_a_guarded_object_of_a_script() {
    let mut h = page("<div id=d></div>");
    let count: usize = eval(&mut h, FUZZ).parse().unwrap();
    assert!(count > 2000, "the sweep found {count} functions");
    for _ in 0..count / 20 + 2 {
        let state = h.page.eval("typeof Z === 'undefined' ? 'the window went away' : Z.step(20)").unwrap();
        assert_ne!(state, "the window went away");
        settle(&mut h);
    }
    let found = eval(&mut h, "Z.at + '\\n' + Z.found.join('\\n')");
    let mut lines = found.lines();
    assert_eq!(lines.next().unwrap().parse::<usize>().unwrap(), count);
    // What stays is what the standards say, in the view of the script only: a replaceable attribute of the
    // window becomes a data property of the window, and three built-in functions of the engine (the setter
    // of `stack`, `Error.captureStackTrace`, and the setters of `Iterator.prototype`) define a property.
    let bad: Vec<&str> = lines
        .filter(|line| {
            let (name, change) = line.split_once(" => ").unwrap();
            let replaceable = name.strip_prefix("set ").is_some_and(|n| change == format!("window @{n}"));
            let engine = name.ends_with(".captureStackTrace") || name.ends_with(".stack") || name.ends_with(".__proto__.__proto__.constructor") || name.ends_with(".__proto__.__proto__.Symbol(Symbol.toStringTag)");
            !replaceable && !engine
        })
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The difference on purpose ("the bindings do not see a property that a script added to `Object.prototype`")
/// is for the internal work of the bindings only. A Web IDL conversion of a value of a script (ToString, a member
/// of a dictionary, the method of a callback interface, the iterator of a sequence, a record) sees the objects of
/// the script as the script sees them, in a function of Rust and in a function of the bindings (js/convert.rs).
#[test]
fn the_conversions_of_the_bindings_see_what_a_script_changed() {
    let mut h = page("<p>text</p>");
    // `toString` of `Object.prototype`: `textContent` (Rust), `append` and `title` (bindings), a record.
    assert_eq!(
        eval(&mut h, "(() => { const old = Object.prototype.toString; Object.prototype.toString = () => 'mine'; const d = document.createElement('div'); d.textContent = {}; d.append({}); d.title = {}; const u = new URLSearchParams({ a: {} }).get('a'); Object.prototype.toString = old; return d.textContent + ' ' + d.title + ' ' + u; })()"),
        "minemine mine mine"
    );
    // A member of a dictionary that `Object.prototype` has: `Event` (Rust), `CustomEvent` and `Request` (bindings).
    assert_eq!(
        eval(&mut h, "(() => { Object.prototype.bubbles = true; Object.prototype.detail = 7; Object.prototype.method = 'POST'; const r = [new Event('x', {}).bubbles, new CustomEvent('x', {}).detail, new Request('/data', {}).method, new CustomEvent('x', {}).bubbles]; delete Object.prototype.bubbles; delete Object.prototype.detail; delete Object.prototype.method; return r.join(' '); })()"),
        "true 7 POST true"
    );
    // A callback interface: `handleEvent` (Rust) and `acceptNode` (bindings) are read from `Object.prototype`.
    assert_eq!(
        eval(&mut h, "(() => { let n = 0; Object.prototype.handleEvent = () => { n++; }; Object.prototype.acceptNode = () => { n++; return 1; }; const d = document.createElement('div'); d.addEventListener('x', {}); d.dispatchEvent(new Event('x')); try { document.createTreeWalker(document.body, 1, {}).nextNode(); } catch {} delete Object.prototype.handleEvent; delete Object.prototype.acceptNode; return n; })()"),
        "2"
    );
    // The headers of a `Request`, and the signal of `fetch`.
    assert_eq!(
        eval(&mut h, "(() => { Object.prototype.headers = { 'x-a': '1' }; const v = new Request('/data', {}).headers.get('x-a'); delete Object.prototype.headers; Object.prototype.signal = AbortSignal.abort(); globalThis.fetched = 'wait'; fetch('/data', {}).then(() => { fetched = 'ok'; }, (e) => { fetched = e.name; }); delete Object.prototype.signal; return v; })()"),
        "1"
    );
    assert_eq!(eval(&mut h, "fetched"), "AbortError");
    // A sequence uses the iterator of the script: `URLSearchParams`, `Headers`, and `Blob`.
    assert_eq!(
        eval(&mut h, "(() => { const old = Array.prototype[Symbol.iterator]; Array.prototype[Symbol.iterator] = function* () { yield* old.call(this); if (this.length === 2) return; yield ['k', 'v']; }; const r = [new URLSearchParams([]).toString(), [...new Headers([])].length, new Headers({ b: 2 }).get('b')]; Array.prototype[Symbol.iterator] = old; return r.join(' '); })()"),
        "k=v 1 2"
    );
    // The options of `addEventListener`.
    assert_eq!(
        eval(&mut h, "(() => { let n = 0; Object.prototype.once = true; const d = document.createElement('div'); d.addEventListener('x', () => { n++; }, {}); delete Object.prototype.once; d.dispatchEvent(new Event('x')); d.dispatchEvent(new Event('x')); return n; })()"),
        "1"
    );
    // The options of `MutationObserver.observe`.
    assert_eq!(
        eval(&mut h, "(() => { Object.prototype.childList = true; const d = document.createElement('div'); const m = new MutationObserver(() => {}); m.observe(d, {}); delete Object.prototype.childList; d.append('a'); return m.takeRecords().length; })()"),
        "1"
    );
    // The options of `TextDecoder`, and the transfer list of `structuredClone`.
    assert_eq!(
        eval(&mut h, "(() => { Object.prototype.fatal = true; const f = new TextDecoder('utf-8', {}).fatal; delete Object.prototype.fatal; const b = new ArrayBuffer(8); Object.prototype.transfer = [b]; const c = structuredClone(b, {}); delete Object.prototype.transfer; return f + ' ' + b.byteLength + ' ' + c.byteLength; })()"),
        "true 0 8"
    );
}

const FUZZ: &str = r#"
(() => {
  const ES = new Set(['Object','Function','Array','String','Number','Boolean','Symbol','BigInt','Math','JSON','Reflect','Promise','Proxy','Map','Set','WeakMap','WeakSet','WeakRef','FinalizationRegistry','Date','RegExp','Error','EvalError','RangeError','ReferenceError','SyntaxError','TypeError','URIError','AggregateError','SuppressedError','ArrayBuffer','SharedArrayBuffer','DataView','Atomics','Intl','Temporal','Iterator','DisposableStack','AsyncDisposableStack','ShadowRealm','eval','parseInt','parseFloat','isNaN','isFinite','decodeURI','decodeURIComponent','encodeURI','encodeURIComponent','escape','unescape','Int8Array','Uint8Array','Uint8ClampedArray','Int16Array','Uint16Array','Int32Array','Uint32Array','Float16Array','Float32Array','Float64Array','BigInt64Array','BigUint64Array','globalThis']);
  const SKIP = /location|Location|close|open|write|history|History|alert|confirm|prompt|print|navigate|reload|submit|stop|importScripts|Worker|postMessage|requestSubmit|click/;
  const fns = [], seen = new Set(), work = [];
  const add = (o, name) => { if (o === null || (typeof o !== 'object' && typeof o !== 'function') || seen.has(o)) return; seen.add(o); work.push([o, name]); };
  for (const k of Reflect.ownKeys(window)) { if (typeof k !== 'string' || ES.has(k)) continue; const d = Object.getOwnPropertyDescriptor(window, k); if (d && 'value' in d) { if (typeof d.value === 'function') fns.push([d.value, k]); add(d.value, k); } else if (d) { if (d.get) fns.push([d.get, 'get ' + k]); if (d.set) fns.push([d.set, 'set ' + k]); } }
  for (const p of [Object.getPrototypeOf(window), Object.getPrototypeOf(Object.getPrototypeOf(window))]) add(p, 'Window.prototype');
  for (let i = 0; i < work.length; i++) {
    const [o, name] = work[i];
    if (o === window || o === Object.prototype || o === Function.prototype) continue;
    let keys; try { keys = Reflect.ownKeys(o); } catch { continue; }
    for (const k of keys) {
      let d; try { d = Object.getOwnPropertyDescriptor(o, k); } catch { continue; }
      if (!d) continue;
      const n = name + '.' + String(k);
      if ('value' in d) { if (typeof d.value === 'function' && !seen.has(d.value)) fns.push([d.value, n]); add(d.value, n); }
      else { if (d.get && !seen.has(d.get)) { seen.add(d.get); fns.push([d.get, 'get ' + n]); } if (d.set && !seen.has(d.set)) { seen.add(d.set); fns.push([d.set, 'set ' + n]); } }
    }
    const p = Object.getPrototypeOf(o); if (p && p !== Object.prototype && p !== Function.prototype) add(p, name + '.__proto__');
  }
  const A = Array.prototype, M = Math, W = window, O = Object.prototype, PP = Promise.prototype, D = document;
  const canaries = [['Array.prototype', A], ['Math', M], ['window', W], ['Object.prototype', O], ['Promise.prototype', PP], ['document', D], ['Function.prototype', Function.prototype], ['Element.prototype', Element.prototype]];
  const snap = () => canaries.map(([, o]) => { const ks = Reflect.ownKeys(o); const out = [Object.getPrototypeOf(o), ks.length]; for (let i = 0; i < ks.length; i++) { const d = Object.getOwnPropertyDescriptor(o, ks[i]); out.push(ks[i], d.value, d.get, d.set, d.writable, d.enumerable, d.configurable); } return out; });
  const diff = (a, b) => { const r = []; for (let i = 0; i < a.length; i++) { if (a[i].length !== b[i].length) { const had = new Set(); for (let j = 2; j < a[i].length; j += 7) had.add(a[i][j]); const extra = []; for (let j = 2; j < b[i].length; j += 7) if (!had.has(b[i][j])) extra.push(String(b[i][j])); r.push(canaries[i][0] + ' keys +' + extra.join('+')); continue; } for (let j = 0; j < a[i].length; j++) if (!Object.is(a[i][j], b[i][j])) { r.push(canaries[i][0] + ' @' + String(j < 2 ? 'proto' : a[i][j - ((j - 2) % 7)])); break; } } return r; };
  const Z = { at: 0, found: [], names: () => fns.map((f) => f[1]) };
  Z.step = (n) => {
    if (!Z.base) Z.base = snap();
    const end = Math.min(fns.length, Z.at + n);
    for (; Z.at < end; Z.at++) {
      const [f, name] = fns[Z.at];
      if (SKIP.test(name)) continue;
      for (const t of [A, M, W]) {
        for (const args of [[], [O, PP, D], ['k', O], ['k', 'v', 1], [() => 0, O]]) {
          try { Reflect.apply(f, t, args); } catch {}
        }
        try { Reflect.construct(f, [t, O]); } catch {}
      }
      const now = snap(), d = diff(Z.base, now);
      if (d.length) { Z.found.push(name + ' => ' + d.join(',')); Z.base = now; }
    }
    return Z.at + '/' + fns.length + ' ' + Z.found.length;
  };

  Object.defineProperty(window, 'Z', { value: Z, configurable: true });
  return fns.length;
})()
"#;
