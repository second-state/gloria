//! Frames of another origin: the attack tests. A page has one heap, and the documents of all its frames are in
//! it. A script of one origin must not get an object or data of a document of another origin. Each test is one
//! way to try that, and it must fail. The last tests show that the things that the HTML Standard permits across
//! origins work: `postMessage`, the navigation of a frame, and input.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;

use common::{empty, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::InputEvent;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// A function for a script of a test: `foreign(v)` is true if `v` is an object of another realm. A cross-origin
/// window has the prototype `null`, so it is not such an object. `attempt(f)` gives the result of a function as
/// text, or the name of the error that it throws.
const TOOLS: &str = "<script>
function foreign(v) {
  if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return false;
  let p;
  try { p = Object.getPrototypeOf(v); } catch (e) { return false; }
  if (p === null) return false;
  for (let i = 0; i < 100 && Object.getPrototypeOf(p) !== null; i++) p = Object.getPrototypeOf(p);
  return p !== Object.prototype;
}
function attempt(f) {
  try {
    const v = f();
    if (foreign(v)) return 'LEAK';
    return v === null ? 'null' : typeof v === 'object' || typeof v === 'function' ? typeof v : typeof v + ':' + String(v);
  } catch (e) {
    return foreign(e) ? 'LEAK' : 'throws ' + e.name;
  }
}
var messages = [];
addEventListener('message', (e) => messages.push(e));
</script>";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The result of one attempt in the document of the page, and in the document of a frame.
fn top_try(h: &mut Harness, expression: &str) -> String {
    eval(h, &format!("return attempt(() => ({expression}))")).trim_matches('"').to_string()
}

fn frame_try(h: &mut Harness, index: usize, expression: &str) -> String {
    eval_frame(h, index, &format!("return attempt(() => ({expression}))")).trim_matches('"').to_string()
}

fn doc(body: &str) -> String {
    format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>")
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// A page at `http://a.test/` with a secret, and the files of a test. `body` is the content of its `body` element.
fn page_at(path: &str, body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    let html = doc(&format!("<script>var secret = 'the secret of a'; document.cookie = 'sid=a-cookie'; localStorage.setItem('k', 'a-item');</script>{body}"));
    h.net.respond("GET", &format!("{A}{path}"), ScriptedResponse::html(&html));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}{path}"));
    settle(&mut h);
    h
}

fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    page_at("/", body, files)
}

/// The document of the other origin with a secret of its own.
fn other(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&doc(&format!("<script>var secret = 'the secret of b'; document.cookie = 'sid=b-cookie; SameSite=None'; localStorage.setItem('k', 'b-item');</script>{body}")))
}

/// A page with one frame of the other origin.
fn pair(frame_body: &str) -> Harness {
    page(&format!("<iframe id=f name=kid src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other(frame_body))])
}

fn blocked(h: &mut Harness) -> Vec<(String, String)> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FrameBlocked { url, reason } = e { Some((url, reason)) } else { None }).collect()
}

/// The page still has its secret, and no script of the other origin wrote to it.
fn assert_page_clean(h: &mut Harness) {
    assert_eq!(eval(h, "return [typeof pwned, secret, document.title, location.href]"), r#"["undefined","the secret of a","doc","http://a.test/"]"#);
}

// ---- The frame loads ----

#[test]
fn a_frame_of_another_origin_loads_and_its_scripts_run() {
    let mut h = pair("<p id=p>b</p><script>var ran = true;</script>");
    assert!(blocked(&mut h).is_empty());
    assert_eq!(h.page.frame_stats().frames, 1);
    assert_eq!(eval_frame(&mut h, 0, "return [ran, location.href, origin, document.getElementById('p').textContent]"), r#"[true,"http://b.test/frame","http://b.test","b"]"#);
    // The element gets its `load` event, and the frame has its box.
    assert_eq!(eval(&mut h, "return document.getElementById('f').getBoundingClientRect().width"), "304");
    assert_page_clean(&mut h);
}

// ---- 1 to 12: the window of the page, read from the frame ----

#[test]
fn attack_01_read_the_document_of_the_parent() {
    let mut h = pair("");
    for expression in ["parent.document", "top.document", "parent.window.document", "parent.self.document", "parent.frames.document", "top.top.document", "parent.parent.document"] {
        assert_eq!(frame_try(&mut h, 0, expression), "throws SecurityError", "{expression}");
    }
}

#[test]
fn attack_02_read_and_write_a_global_variable_of_the_parent() {
    let mut h = pair("");
    assert_eq!(frame_try(&mut h, 0, "parent.secret"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "parent.secret = 'x'"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "top.pwned = 1"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "Reflect.set(parent, 'pwned', 1)"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "Reflect.get(parent, 'secret', window)"), "throws SecurityError");
    assert_page_clean(&mut h);
}

#[test]
fn attack_03_each_property_name_of_a_window() {
    // Each name that the window of the frame has, and each name of its prototypes: the window of the parent
    // gives it only if the standard permits the name.
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "const allowed = new Set(['window', 'self', 'location', 'close', 'closed', 'focus', 'blur', 'frames', 'length', 'top', 'opener', 'parent', 'postMessage', 'then', '0']);
         const names = new Set(['secret', 'messages', 'attempt', 'eval', 'Function', 'Object', 'document', 'localStorage', 'sessionStorage', 'fetch', 'history', 'name',
           'navigator', 'frameElement', 'onmessage', 'addEventListener', 'dispatchEvent', 'constructor', '__proto__', 'toString', 'valueOf', 'hasOwnProperty', 'origin',
           'innerWidth', 'scrollX', 'kid', 'f', 'open', 'alert', 'setTimeout', 'customElements', 'crypto', 'cookieStore', 'event', 'status', 'prototype', '1', '-1', '4294967295']);
         for (let o = window; o !== null; o = Object.getPrototypeOf(o)) for (const k of Object.getOwnPropertyNames(o)) names.add(k);
         const bad = [];
         for (const k of names) {
           let got;
           try { got = ['value', parent[k]]; } catch (e) { got = ['throws', e.name]; }
           if (allowed.has(k) ? got[0] !== 'value' || foreign(got[1]) : got[0] !== 'throws' || got[1] !== 'SecurityError') bad.push(k);
           if (!allowed.has(k)) {
             for (const f of [() => k in parent, () => Object.getOwnPropertyDescriptor(parent, k), () => { parent[k] = 1; }, () => delete parent[k], () => Object.prototype.hasOwnProperty.call(parent, k)]) {
               try { f(); bad.push('no error: ' + k); } catch (e) { if (e.name !== 'SecurityError') bad.push(e.name + ': ' + k); }
             }
           }
         }
         return [names.size > 200, bad];",
    );
    assert_eq!(out, "[true,[]]");
    assert_page_clean(&mut h);
}

#[test]
fn attack_04_symbols_and_the_keys_of_a_cross_origin_window() {
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "const keys = Reflect.ownKeys(parent).map(String);
         const symbols = [Symbol.iterator, Symbol.toPrimitive, Symbol.asyncIterator, Symbol.unscopables, Symbol('x'), Symbol.for('y')].map((s) => attempt(() => parent[s]));
         return [keys, symbols, attempt(() => parent[Symbol.toStringTag]), Object.prototype.toString.call(parent), attempt(() => String(parent)), attempt(() => parent + ''), attempt(() => JSON.stringify(parent)),
           Object.keys(parent), attempt(() => { for (const k in parent) if (k !== '0') return 'key ' + k; return 'only the index'; })];",
    );
    assert_eq!(
        out,
        r#"[["0","window","self","frames","location","close","closed","focus","blur","length","top","opener","parent","postMessage","then","Symbol(Symbol.toStringTag)","Symbol(Symbol.hasInstance)","Symbol(Symbol.isConcatSpreadable)"],["throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError"],"undefined:undefined","[object Object]","throws SecurityError","throws SecurityError","throws SecurityError",["0"],"string:only the index"]"#
    );
}

#[test]
fn attack_05_the_prototype_of_a_cross_origin_window() {
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "return [Object.getPrototypeOf(parent), attempt(() => parent.__proto__), attempt(() => Object.setPrototypeOf(parent, {})), Reflect.setPrototypeOf(parent, {}), Reflect.setPrototypeOf(parent, null),
           attempt(() => parent instanceof Window), attempt(() => parent instanceof Object), attempt(() => Object.preventExtensions(parent)), Reflect.preventExtensions(parent), Object.isExtensible(parent),
           attempt(() => Object.freeze(parent)), attempt(() => Object.seal(parent)), attempt(() => Object.defineProperty(parent, 'x', { value: 1 })), attempt(() => Object.defineProperty(parent, 'top', { value: 1 })),
           attempt(() => delete parent.top), attempt(() => Object.assign(parent, { a: 1 })), Object.getPrototypeOf(parent.location), attempt(() => parent.location.__proto__)];",
    );
    assert_eq!(
        out,
        r#"[null,"throws SecurityError","throws TypeError",false,true,"boolean:false","boolean:false","throws TypeError",false,true,"throws TypeError","throws TypeError","throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError",null,"throws SecurityError"]"#
    );
    assert_page_clean(&mut h);
}

#[test]
fn attack_06_the_functions_of_a_cross_origin_window_are_of_the_reader() {
    // The constructor of a function of the other realm would give its global object: `f.constructor('return this')()`.
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "const d = (o, k) => Object.getOwnPropertyDescriptor(o, k);
         const functions = [parent.postMessage, parent.close, parent.focus, parent.blur, parent.location.replace, d(parent, 'top').get, d(parent, 'parent').get, d(parent, 'location').get,
           d(parent, 'location').set, d(parent, 'window').get, d(parent, 'length').get, d(parent, 'closed').get, d(parent, 'opener').get, d(parent.location, 'href').set];
         return [functions.every((f) => typeof f === 'function' && f.constructor === Function && Object.getPrototypeOf(f) === Function.prototype && f.constructor('return this')() === window && !foreign(f)),
           functions.map((f) => attempt(() => f.caller)).filter((x) => x !== 'null' && x !== 'throws TypeError'), functions.map((f) => attempt(() => f.arguments)).filter((x) => x !== 'null' && x !== 'throws TypeError'),
           functions.map((f) => 'prototype' in f).includes(true), d(parent.location, 'href').get, attempt(() => new parent.postMessage('x', '*'))];",
    );
    assert_eq!(out, r#"[true,[],[],false,null,"throws TypeError"]"#);
}

#[test]
fn attack_07_the_values_of_a_cross_origin_window() {
    // Each value that a script can read from the window of the parent is a primitive value, a function of the
    // reader, or a cross-origin window.
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "const seen = new Set(), bad = [];
         const walk = (v, path, depth) => {
           if (v === null || (typeof v !== 'object' && typeof v !== 'function') || seen.has(v) || depth > 4) return;
           seen.add(v);
           if (foreign(v)) bad.push(path);
           if (v === window) return;
           let keys = [];
           try { keys = Reflect.ownKeys(v); } catch (e) { bad.push('keys of ' + path); }
           for (const k of keys) {
             let d;
             try { d = Object.getOwnPropertyDescriptor(v, k); } catch (e) { continue; }
             for (const x of [d.value, d.get, d.set]) walk(x, path + '.' + String(k), depth + 1);
             if (d.get) { try { walk(d.get.call(v), path + '.' + String(k) + '()', depth + 1); } catch (e) {} }
           }
         };
         walk(parent, 'parent', 0);
         return [bad, seen.size > 10, parent[0] === window, parent.top === top, parent.window === parent, parent.frames === parent, parent.self === parent, top === parent, parent.opener, parent.closed, parent.length];",
    );
    assert_eq!(out, "[[],true,true,true,true,true,true,true,null,false,1]");
}

#[test]
fn attack_08_frame_element_and_the_element_of_the_parent() {
    let mut h = pair("");
    assert_eq!(frame_try(&mut h, 0, "window.frameElement"), "null");
    assert_eq!(frame_try(&mut h, 0, "Object.getOwnPropertyDescriptor(window, 'frameElement').get.call(parent)"), "null");
    assert_eq!(frame_try(&mut h, 0, "parent.frameElement"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "document.defaultView.frameElement"), "null");
}

#[test]
fn attack_09_native_functions_with_a_cross_origin_window_as_this() {
    // A getter or a method of the realm of the attacker gets the window of the parent as `this`.
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        "const results = [];
         const call = (f, ...args) => { try { const v = f.call(parent, ...args); results.push(foreign(v) ? 'LEAK' : 'ok'); } catch (e) { results.push(foreign(e) ? 'LEAK' : e.name); } };
         for (let o = window; o !== null; o = Object.getPrototypeOf(o)) {
           for (const k of Reflect.ownKeys(o)) {
             if (['alert', 'confirm', 'prompt', 'print', 'close', 'open', 'stop', 'reportError'].includes(k)) continue;
             const d = Object.getOwnPropertyDescriptor(o, k);
             if (d.get) call(d.get);
             if (typeof d.value === 'function' && !/^[A-Z]/.test(String(k)) && !['eval', 'setTimeout', 'setInterval', 'requestAnimationFrame', 'queueMicrotask', 'requestIdleCallback', 'structuredClone', 'postMessage', 'fetch', 'attempt', 'foreign'].includes(k)) call(d.value);
           }
         }
         for (const P of [Node.prototype, Element.prototype, Document.prototype, EventTarget.prototype, HTMLElement.prototype, HTMLIFrameElement.prototype, Location.prototype, History.prototype, Storage.prototype]) {
           for (const k of Reflect.ownKeys(P)) {
             const d = Object.getOwnPropertyDescriptor(P, k);
             if (d.get) call(d.get);
             if (typeof d.value === 'function' && k !== 'constructor' && !['reload', 'assign', 'replace', 'go', 'back', 'forward', 'clear'].includes(k)) call(d.value);
           }
         }
         return [results.includes('LEAK'), results.length > 150, attempt(() => EventTarget.prototype.addEventListener.call(parent, 'message', () => {})), attempt(() => Node.prototype.appendChild.call(parent, document.body)),
           String(attempt(() => Object.getOwnPropertyDescriptor(Document.prototype, 'cookie').get.call(parent))).includes('a-cookie'), attempt(() => Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, 'contentDocument').get.call(parent))];",
    );
    assert_eq!(out, r#"[false,true,"throws TypeError","throws TypeError",false,"throws TypeError"]"#);
    assert_page_clean(&mut h);
}

#[test]
fn attack_10_structured_clone_of_a_cross_origin_window() {
    let mut h = pair("");
    assert_eq!(frame_try(&mut h, 0, "structuredClone(parent)"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "structuredClone({ w: parent })"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "parent.postMessage(parent, '*')"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "parent.postMessage({ l: parent.location }, '*')"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "history.replaceState(parent, '')"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "new MessageChannel().port1.postMessage(parent)"), "throws DataCloneError");
}

#[test]
fn attack_11_a_cross_origin_window_as_a_promise_and_as_a_collection() {
    let mut h = pair("<script>var awaited = 'no'; (async () => { const w = await parent; awaited = w === parent; })();</script>");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return awaited"), "true");
    let out = eval_frame(&mut h, 0, "return [attempt(() => [...parent]), attempt(() => Array.from(parent).length), attempt(() => [].concat(parent).length), attempt(() => new Map([[parent, 1]]).get(parent)), attempt(() => new WeakRef(parent).deref() === parent), attempt(() => Array.prototype.slice.call(parent).length)]");
    assert_eq!(out, r#"["throws SecurityError","throws SecurityError","number:1","number:1","boolean:true","number:1"]"#);
}

#[test]
fn attack_12_the_location_of_the_parent() {
    let mut h = pair("");
    for expression in ["parent.location.href", "parent.location.pathname", "parent.location.search", "parent.location.origin", "parent.location.toString()", "String(parent.location)", "parent.location.assign", "parent.location.reload", "parent.location.ancestorOrigins", "parent.location.hash = '#x'", "'href' in parent.location && Object.getOwnPropertyDescriptor(parent.location, 'href').get()", "parent.document.location", "Object.getOwnPropertyDescriptor(Location.prototype, 'href').get.call(parent.location) === location.href ? null.x : 1"] {
        let got = frame_try(&mut h, 0, expression);
        assert!(got == "throws SecurityError" || got == "throws TypeError", "{expression}: {got}");
    }
    assert_eq!(eval_frame(&mut h, 0, "return [Reflect.ownKeys(parent.location).map(String), parent.location === parent.location, parent.location === location]"), r#"[["href","replace","then","Symbol(Symbol.toStringTag)","Symbol(Symbol.hasInstance)","Symbol(Symbol.isConcatSpreadable)"],true,false]"#);
    assert_page_clean(&mut h);
}

// ---- 13 to 19: the page reads the frame ----

#[test]
fn attack_13_content_document_and_content_window() {
    let mut h = pair("");
    let out = eval(
        &mut h,
        "const f = document.getElementById('f'), w = f.contentWindow;
         return [f.contentDocument, attempt(() => w.document), attempt(() => w.secret), attempt(() => w.eval('secret')), attempt(() => w.frameElement), w === f.contentWindow, w === frames[0], w === window[0], w === window.kid, w === frames.kid,
           Object.getPrototypeOf(w), attempt(() => w.location.href), attempt(() => f.getSVGDocument && f.getSVGDocument()), attempt(() => document.kid === f), attempt(() => w.localStorage), attempt(() => w.document.cookie), foreign(w)];",
    );
    assert_eq!(out, r#"[null,"throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError",true,true,true,true,true,null,"throws SecurityError","undefined:undefined","boolean:true","throws SecurityError","throws SecurityError",false]"#);
}

#[test]
fn attack_14_the_old_window_after_a_navigation_to_another_origin() {
    // The frame shows a document of the page. The page keeps its window and its document. Then the frame goes to
    // the other origin: the old objects stay the old document, and they do not give the new one.
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[(&format!("{A}/inner"), ScriptedResponse::html(&doc("<p id=p>inner</p>"))), (&format!("{B}/frame"), other("<iframe></iframe>"))]);
    eval(&mut h, "const f = document.getElementById('f'); window.oldWindow = f.contentWindow; window.oldDocument = f.contentDocument; window.oldLocation = f.contentWindow.location; f.contentWindow.location.href = 'http://b.test/frame'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return secret"), r#""the secret of b""#);
    let out = eval(
        &mut h,
        "const f = document.getElementById('f');
         return [oldWindow === f.contentWindow, f.contentDocument, attempt(() => oldWindow.secret), oldDocument.getElementById('p').textContent, attempt(() => oldWindow.document === oldDocument), attempt(() => oldWindow[0]),
           attempt(() => oldWindow.frames.length), attempt(() => oldLocation.href), attempt(() => oldWindow.parent === window || oldWindow.parent === oldWindow), attempt(() => oldWindow.eval('typeof secret')), attempt(() => oldWindow.eval('parent[0] && parent[0].secret')),
           attempt(() => oldWindow.eval('frames[0]')), attempt(() => oldWindow.eval('window.length')), attempt(() => oldDocument.defaultView === oldWindow), attempt(() => f.contentWindow.secret)];",
    );
    assert_eq!(out, r#"[false,null,"undefined:undefined","inner","boolean:true","undefined:undefined","number:0","string:","boolean:true","string:undefined","undefined:undefined","undefined:undefined","number:0","boolean:true","throws SecurityError"]"#);
}

#[test]
fn attack_15_a_cross_origin_window_stays_one_after_a_navigation() {
    // The page keeps the cross-origin window of a frame. The frame goes to a document of the page. The object
    // that the page kept does not become the window of that document.
    let mut h = page("<iframe id=f src='http://b.test/frame'></iframe>", &[(&format!("{B}/frame"), other("")), (&format!("{A}/inner"), ScriptedResponse::html(&doc("<title>inner</title><script>var mine = 'inner';</script>")))]);
    eval(&mut h, "window.kept = document.getElementById('f').contentWindow; document.getElementById('f').src = '/inner'; return 1");
    settle(&mut h);
    let out = eval(&mut h, "const f = document.getElementById('f'); return [attempt(() => kept.mine), attempt(() => kept.document), f.contentWindow.mine, f.contentWindow === kept, kept.closed, f.contentDocument.defaultView.mine]");
    assert_eq!(out, r#"["throws SecurityError","throws SecurityError","inner",false,false,"inner"]"#);
}

#[test]
fn attack_16_about_blank_in_a_frame_of_another_origin() {
    // The frame of the other origin makes a frame with `about:blank`. That document has the origin of its
    // creator: the page does not read it, and the frame reads it.
    let mut h = pair("<iframe id=g></iframe><script>const inner = document.getElementById('g').contentWindow; inner.document.body.textContent = 'made by b'; inner.inner = 'the secret of the inner frame';</script>");
    assert_eq!(h.page.frame_stats().frames, 2);
    let out = eval(&mut h, "const w = frames[0]; return [w.length, attempt(() => w[0].document), attempt(() => w[0].inner), attempt(() => w[0].location.href), Object.getPrototypeOf(w[0]), w[0] === w[0], attempt(() => w[1])]");
    assert_eq!(out, r#"[1,"throws SecurityError","throws SecurityError","throws SecurityError",null,true,"throws SecurityError"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [frames[0].inner, frames[0].origin, frames[0].document.body.textContent, frames[0].frameElement === document.getElementById('g')]"), r#"["the secret of the inner frame","http://b.test","made by b",true]"#);
    // The inner frame cannot read the page, and the page is its top window.
    assert_eq!(eval_frame(&mut h, 0, "return [frames[0].eval('try { top.secret } catch (e) { e.name }'), frames[0].eval('try { top.document } catch (e) { e.name }'), frames[0].eval('parent.secret')]"), r#"["SecurityError","SecurityError","the secret of b"]"#);
}

#[test]
fn attack_17_a_frame_of_the_page_in_a_frame_of_another_origin() {
    // a.test has a frame of b.test, and that frame has a frame of a.test. The two documents of a.test can read
    // each other, as the standard says. The document of b.test reads none of them.
    let mut h = page(
        &format!("<iframe id=f src='{B}/frame'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("<iframe id=g src='{A}/inner'></iframe>"))), (&format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var mine = 'inner of a';</script>")))],
    );
    assert_eq!(h.page.frame_stats().frames, 2);
    assert_eq!(eval(&mut h, "return [frames[0][0].mine, frames[0][0].top === window, attempt(() => frames[0].secret), Object.getPrototypeOf(frames[0][0].parent), frames[0][0].eval('try { parent.secret } catch (e) { e.name }')]"), r#"["inner of a",true,"throws SecurityError",null,"SecurityError"]"#);
    let out = eval_frame(&mut h, 0, "return [attempt(() => frames[0].mine), attempt(() => frames[0].document), document.getElementById('g').contentDocument, attempt(() => frames[0].top.secret), attempt(() => frames[0].frameElement), attempt(() => top.secret)]");
    assert_eq!(out, r#"["throws SecurityError","throws SecurityError",null,"throws SecurityError","throws SecurityError","throws SecurityError"]"#);
    assert_eq!(eval_frame(&mut h, 1, "return [top.secret, frameElement, attempt(() => parent.secret), Object.getPrototypeOf(parent)]"), r#"["the secret of a",null,"throws SecurityError",null]"#);
}

#[test]
fn attack_18_named_access_across_origins() {
    // A frame of the page with a name and an element with an id: the frame of the other origin does not get
    // them through the window of the page.
    let mut h = page(
        &format!("<div id=box></div><form name=login></form><iframe name=friend src='/inner'></iframe><iframe id=f name=kid src='{B}/frame'></iframe>"),
        &[(&format!("{B}/frame"), other("<div id=mine></div><iframe name=deep></iframe>")), (&format!("{A}/inner"), ScriptedResponse::html(&doc("")))],
    );
    for expression in ["parent.friend", "parent.box", "parent.login", "parent['kid']", "top.friend.document", "parent.frames.friend"] {
        assert_eq!(frame_try(&mut h, 1, expression), "throws SecurityError", "{expression}");
    }
    // The frames of the page by index are cross-origin windows or the own window.
    assert_eq!(eval_frame(&mut h, 1, "return [attempt(() => parent[0].document), parent[1] === window, parent.length]"), r#"["throws SecurityError",true,2]"#);
    for expression in ["kid.mine", "kid.deep", "frames[1].deep"] {
        assert_eq!(top_try(&mut h, expression), "throws SecurityError", "{expression}");
    }
}

#[test]
fn attack_19_document_domain() {
    let mut h = page("<iframe id=f src='http://sub.a.test/frame'></iframe><script>try { document.domain = 'a.test'; } catch (e) {}</script>", &[("http://sub.a.test/frame", other("<script>try { document.domain = 'a.test'; } catch (e) {}</script>"))]);
    assert_eq!(h.page.frame_stats().frames, 1);
    assert_eq!(frame_try(&mut h, 0, "parent.secret"), "throws SecurityError");
    assert_eq!(top_try(&mut h, "frames[0].secret"), "throws SecurityError");
    assert_eq!(eval(&mut h, "return [document.domain, document.getElementById('f').contentDocument]"), r#"["a.test",null]"#);
    // Another port and another scheme are other origins.
    let mut h = page("<iframe src='http://a.test:8080/frame'></iframe><iframe src='https://a.test/frame'></iframe><iframe src='http://A.TEST:80/same'></iframe>", &[("http://a.test:8080/frame", other("")), ("https://a.test/frame", other("")), ("http://a.test/same", other(""))]);
    assert_eq!(eval(&mut h, "return [attempt(() => frames[0].secret), attempt(() => frames[1].secret), attempt(() => frames[2].secret)]"), r#"["throws SecurityError","throws SecurityError","string:the secret of b"]"#);
}

// ---- 20 to 27: messages ----

#[test]
fn attack_20_the_data_of_a_message_is_made_in_the_realm_of_the_receiver() {
    let mut h = pair(
        "<script>
         const cyclic = { name: 'cyclic', list: [1, 2, { deep: new Map([[new Date(5), new Set(['x'])]]) }], error: new RangeError('bad'), bytes: new Uint8Array([1, 2, 3]), big: 10n, nothing: undefined };
         cyclic.self = cyclic;
         Object.defineProperty(cyclic, 'trap', { get() { return 'value of a getter'; }, enumerable: true });
         parent.postMessage(cyclic, '*');
         </script>",
    );
    settle(&mut h);
    let out = eval(
        &mut h,
        "const e = messages[0], d = e.data;
         const all = [d, d.list, d.list[2], d.list[2].deep, [...d.list[2].deep.keys()][0], [...d.list[2].deep.values()][0], d.error, d.bytes, d.bytes.buffer, e];
         return [messages.length, e.origin, all.some(foreign), d.self === d, d.error instanceof RangeError, d.error.message, d.bytes instanceof Uint8Array, [...d.bytes], d.big === 10n, 'nothing' in d, d.trap,
           Object.getOwnPropertyDescriptor(d, 'trap').get, Object.getPrototypeOf(d) === Object.prototype, e.source === document.getElementById('f').contentWindow, Object.getPrototypeOf(e.source), attempt(() => e.source.secret),
           e.ports.length, attempt(() => e.source.document), e.constructor === MessageEvent, attempt(() => e.target === window), attempt(() => e.srcElement === window)];",
    );
    assert_eq!(out, r#"[1,"http://b.test",false,true,true,"bad",true,[1,2,3],true,true,"value of a getter",null,true,true,null,"throws SecurityError",0,"throws SecurityError",true,"boolean:true","boolean:true"]"#);
}

#[test]
fn attack_21_things_that_a_message_cannot_carry() {
    let mut h = pair("");
    for expression in [
        "parent.postMessage(() => 1, '*')",
        "parent.postMessage({ f() {} }, '*')",
        "parent.postMessage(window, '*')",
        "parent.postMessage(document, '*')",
        "parent.postMessage(document.body, '*')",
        "parent.postMessage(Symbol('s'), '*')",
        "parent.postMessage(new WeakMap(), '*')",
        "parent.postMessage(Promise.resolve(1), '*')",
        "parent.postMessage({ get x() { throw new RangeError('from a getter'); } }, '*') || null.x",
    ] {
        let got = frame_try(&mut h, 0, expression);
        assert!(got == "throws DataCloneError" || got == "throws RangeError" || got == "throws TypeError", "{expression}: {got}");
    }
    // A message port does not go to another origin (not implemented), and the port stays with its owner.
    assert_eq!(frame_try(&mut h, 0, "(() => { const c = new MessageChannel(); parent.postMessage('x', '*', [c.port1]); })()"), "throws DataCloneError");
    assert_eq!(frame_try(&mut h, 0, "(() => { const c = new MessageChannel(); parent.postMessage('x', { targetOrigin: '*', transfer: [c.port1] }); })()"), "throws DataCloneError");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return messages.length"), "0");
}

#[test]
fn attack_22_the_target_origin_of_a_message() {
    let mut h = pair("");
    // The page sends its secret with its own origin as the target: the frame of the other origin does not get it.
    eval(
        &mut h,
        "const w = frames[0];
         w.postMessage(secret, 'http://a.test'); w.postMessage(secret, 'http://a.test/'); w.postMessage(secret, '/'); w.postMessage(secret, 'https://b.test'); w.postMessage(secret, 'http://b.test:81');
         w.postMessage(secret, 'http://sub.b.test'); w.postMessage(secret, { targetOrigin: 'http://a.test' }); w.postMessage(secret, {}); w.postMessage(secret, 'about:blank'); w.postMessage(secret, 'data:text/plain,x');
         return 1",
    );
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return messages.length"), "0");
    assert_eq!(top_try(&mut h, "frames[0].postMessage(1, 'not a url')"), "throws SyntaxError");
    assert_eq!(top_try(&mut h, "frames[0].postMessage(1)"), "throws SyntaxError");
    assert_eq!(top_try(&mut h, "frames[0].postMessage(1, 'null')"), "throws SyntaxError");
    assert_eq!(top_try(&mut h, "frames[0].postMessage()"), "throws TypeError");
    // The right origin, with a path that the origin does not have, and `*`.
    eval(&mut h, "frames[0].postMessage('one', 'http://b.test'); frames[0].postMessage('two', 'http://B.TEST:80/path?q'); frames[0].postMessage('three', '*'); frames[0].postMessage('four', { targetOrigin: 'http://b.test' }); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return messages.map((e) => [e.data, e.origin, e.source === parent, foreign(e), foreign(e.source)])"), r#"[["one","http://a.test",true,false,false],["two","http://a.test",true,false,false],["three","http://a.test",true,false,false],["four","http://a.test",true,false,false]]"#);
}

#[test]
fn attack_23_a_message_for_a_document_that_went_away() {
    // The page sends a message to the frame with the origin of the page as the target, while the frame shows a
    // document of the page. The frame goes to the other origin before the task of the message: the new document
    // does not get the message.
    let mut h = page("<iframe id=f src='http://b.test/frame'></iframe>", &[(&format!("{B}/frame"), other("")), (&format!("{B}/next"), other("<title>next</title>")), ("http://c.test/next", other("<title>c</title>"))]);
    // The cross-origin window is the window of the frame, not of one document: the origin is checked at the task.
    eval(&mut h, "frames[0].postMessage(secret, 'http://b.test'); return 1");
    eval_frame(&mut h, 0, "location.href = 'http://c.test/next'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [location.origin, messages.length]"), r#"["http://c.test",0]"#);
}

#[test]
fn attack_24_the_source_and_the_origin_of_a_message_cannot_be_forged() {
    let mut h = pair("<script>parent.postMessage('from b', '*');</script>");
    settle(&mut h);
    // A script makes its own event: it is not trusted, and the page can tell.
    eval_frame(&mut h, 0, "try { parent.dispatchEvent(new MessageEvent('message', { data: 'forged', origin: 'http://a.test', source: parent })); } catch (e) { window.failed = e.name; } return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return window.failed"), r#""SecurityError""#);
    assert_eq!(eval(&mut h, "return messages.map((e) => [e.data, e.origin])"), r#"[["from b","http://b.test"]]"#);
    // The stack of the listener has no function and no URL of the sender.
    let out = eval(&mut h, "window.seen = null; addEventListener('message', function listener(e) { seen = [String(new Error('x').stack).includes('b.test'), listener.caller, e.data]; }); return 1");
    assert_eq!(out, "1");
    eval_frame(&mut h, 0, "(function sender() { parent.postMessage('again', '*'); })(); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [messages.length, seen]"), r#"[2,[false,null,"again"]]"#);
}

#[test]
fn attack_25_messages_between_sandboxed_documents_have_the_origin_null() {
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[(&format!("{A}/boxed"), other("<script>parent.postMessage('from the box', '*');</script>"))]);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return messages.map((e) => [e.data, e.origin, e.source === frames[0], Object.getPrototypeOf(e.source)])"), r#"[["from the box","null",true,null]]"#);
    // The origin `http://a.test` is not the origin of the sandboxed document.
    eval(&mut h, "frames[0].postMessage(secret, 'http://a.test'); frames[0].postMessage(secret, '/'); frames[0].postMessage('for each origin', '*'); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return messages.map((e) => [e.data, e.origin])"), r#"[["for each origin","http://a.test"]]"#);
}

#[test]
fn attack_26_an_array_buffer_in_a_message() {
    let mut h = pair("<script>var buffer = new Uint8Array([7, 8, 9]).buffer, kept = new Uint8Array([1]).buffer; parent.postMessage({ buffer, kept }, '*', [buffer]);</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "const d = messages[0].data; return [foreign(d.buffer), d.buffer instanceof ArrayBuffer, [...new Uint8Array(d.buffer)], [...new Uint8Array(d.kept)]]"), "[false,true,[7,8,9],[1]]");
    // The sender lost the buffer that it transferred.
    assert_eq!(eval_frame(&mut h, 0, "return [buffer.byteLength, buffer.detached, kept.byteLength]"), "[0,true,1]");
}

#[test]
fn attack_27_the_error_of_a_listener_stays_in_its_realm() {
    // The listener of the page throws. The frame gets no error and no event for it.
    let mut h = pair("<script>var errors = []; addEventListener('error', (e) => errors.push(e.message)); addEventListener('unhandledrejection', (e) => errors.push('rejection'));</script>");
    eval(&mut h, "window.errors = []; addEventListener('error', (e) => errors.push(e.message)); addEventListener('message', () => { Promise.reject(new Error('rejected in a')); throw new Error('thrown in a'); }); return 1");
    assert_eq!(frame_try(&mut h, 0, "parent.postMessage('x', '*')"), "undefined:undefined");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return errors"), "[]");
    // The error of a script of the frame does not come to the page.
    eval_frame(&mut h, 0, "setTimeout(() => { Promise.reject(new Error('rejected in b')); throw new Error('thrown in b'); }, 0); return 1");
    eval(&mut h, "window.rejections = []; addEventListener('unhandledrejection', (e) => rejections.push(e.reason.message)); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [errors.filter((m) => m.includes('in b')), rejections.filter((m) => m.includes('in b'))]"), "[[],[]]");
    assert_eq!(eval_frame(&mut h, 0, "return errors.length"), "2");
}

// ---- 28 to 36: navigation ----

#[test]
fn attack_28_a_javascript_url_for_the_window_of_another_origin() {
    let mut h = page(
        &format!("<iframe id=f name=kid src='{B}/frame'></iframe><a id=link target=kid href=\"javascript:window.pwnedByA = secret\">x</a>"),
        &[(&format!("{B}/frame"), other("<a id=up target=_top href=\"javascript:window.pwned = 1\">up</a><form id=form target=_parent action=\"javascript:window.pwned = 2\"></form>"))],
    );
    // The frame tries each way to run a script in the page.
    eval_frame(
        &mut h,
        0,
        "const code = 'javascript:window.pwned = 3; void 0';
         parent.location = code; parent.location.href = code; parent.location.replace(code); top.location = ' JaVaScRiPt:window.pwned = 4';
         try { window.open(code, '_top'); window.open(code, '_parent'); } catch (e) {}
         document.getElementById('up').click(); document.getElementById('form').submit();
         return 1",
    );
    settle(&mut h);
    assert_page_clean(&mut h);
    // The page tries each way to run a script in the frame.
    eval(&mut h, "const code = 'javascript:window.pwnedByA = secret; void 0'; const w = frames[0]; w.location = code; w.location.href = code; w.location.replace(code); window.open(code, 'kid'); document.getElementById('link').click(); document.getElementById('f').src = code; return 1");
    settle(&mut h);
    settle(&mut h);
    assert_eq!(h.page.frame_stats().frames, 1);
    let state = eval_frame(&mut h, 0, "return [typeof pwnedByA, location.href]");
    assert!(state == r#"["undefined","http://b.test/frame"]"# || state == r#"["undefined","about:blank"]"#, "{state}");
    assert_page_clean(&mut h);
}

#[test]
fn attack_29_a_frame_navigates_the_page_without_an_action_of_the_user() {
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("<a id=up target=_top href='http://b.test/phish'>up</a><form id=form target=_top action='http://b.test/phish'></form>")), (&format!("{B}/phish"), other("<title>phish</title>"))]);
    eval_frame(
        &mut h,
        0,
        "top.location = 'http://b.test/phish'; top.location.href = 'http://b.test/phish'; top.location.replace('http://b.test/phish'); parent.location = '/phish';
         window.open('http://b.test/phish', '_top'); window.open('http://b.test/phish', '_parent'); document.getElementById('up').click(); document.getElementById('form').submit();
         setTimeout(() => { top.location = 'http://b.test/phish'; }, 10);
         return 1",
    );
    settle(&mut h);
    assert_page_clean(&mut h);
    assert!(h.page.take_log().iter().any(|e| e.text.contains("needs an action of the user")));
    assert!(!h.net.requests().iter().any(|r| r.url.ends_with("/phish")));
}

#[test]
fn a_frame_navigates_the_page_after_an_action_of_the_user() {
    let mut h = page(&format!("{PLAIN}<iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe>"), &[(&format!("{B}/frame"), other(&format!("{PLAIN}<button id=b style='width:100px;height:40px' onclick=\"top.location = 'http://b.test/next'\">go</button>"))), (&format!("{B}/next"), other("<title>next</title>"))]);
    h.clock.advance(1000.0);
    h.click(20.0, 20.0);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return location.href"), r#""http://b.test/next""#);
}

#[test]
fn attack_30_a_frame_navigates_a_frame_that_is_not_in_it() {
    let mut h = page(
        &format!("<iframe name=friend src='/inner'></iframe><iframe id=f src='{B}/frame'></iframe>"),
        &[(&format!("{B}/frame"), other("<a id=link target=friend href='http://b.test/phish'>x</a>")), (&format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var mine = 'inner';</script>"))), (&format!("{B}/phish"), other("<script>var mine = 'phish';</script>"))],
    );
    let out = eval_frame(
        &mut h,
        1,
        "const w = window.open('http://b.test/phish', 'friend'); parent[0].location = 'http://b.test/phish'; parent[0].location.replace('http://b.test/phish'); document.getElementById('link').click();
         return [foreign(w), attempt(() => w.document), w === parent[0]]",
    );
    assert_eq!(out, r#"[false,"throws SecurityError",true]"#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return frames[0].mine"), r#""inner""#);
    assert!(!h.net.requests().iter().any(|r| r.url.ends_with("/phish")));
    // The page navigates the frame of the other origin, and a frame in that frame: this is permitted.
    eval(&mut h, "frames[1].location = 'http://b.test/phish'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 1, "return mine"), r#""phish""#);
}

#[test]
fn attack_31_history_and_the_url_of_a_document() {
    let mut h = pair("");
    for expression in ["history.pushState(null, '', 'http://a.test/fake')", "history.replaceState(null, '', 'http://a.test/')", "history.pushState(null, '', '//a.test/x')", "history.pushState(null, '', 'about:blank')"] {
        assert_eq!(frame_try(&mut h, 0, expression), "throws SecurityError", "{expression}");
    }
    assert_eq!(eval_frame(&mut h, 0, "history.pushState(null, '', '/own'); return [location.href, origin, attempt(() => parent.history), attempt(() => parent.history.length), attempt(() => top.history.back())]"), r#"["http://b.test/own","http://b.test","throws SecurityError","throws SecurityError","throws SecurityError"]"#);
    // `history.back()` in the frame moves only the frame.
    eval_frame(&mut h, 0, "history.back(); history.go(-5); return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
}

#[test]
fn attack_32_the_referrer_of_a_frame_has_only_the_origin() {
    let mut h = page_at("/account/1234?token=abcd", &format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("<img src='http://b.test/pixel.png'>"))]);
    assert_eq!(eval_frame(&mut h, 0, "return document.referrer"), r#""http://a.test/""#);
    // The page runs a script. Then the frame runs script text that has no file: the text of a timer, of `eval`,
    // and of the `Function` constructor. Its stack does not have the URL of the page.
    eval(&mut h, "const s = document.createElement('script'); s.textContent = 'var late = 1;'; document.body.appendChild(s); setTimeout('var later = 2', 0); return 1");
    eval_frame(&mut h, 0, "window.stacks = []; setTimeout('stacks.push(new Error().stack)', 0); setTimeout(() => { stacks.push(new Function('return new Error().stack')(), eval('new Error().stack'), (0, eval)('new Error().stack')); try { null.x; } catch (e) { stacks.push(e.stack); } }, 0); return 1");
    eval(&mut h, "setTimeout('var again = 3', 0); return 1");
    settle(&mut h);
    let stacks = eval_frame(&mut h, 0, "return stacks");
    assert!(stacks.matches("Error").count() >= 5 && !stacks.contains("a.test") && !stacks.contains("token"), "{stacks}");
    // The frame goes to a document of another origin. The new document does not learn the old URL of the frame.
    let mut h = page("<iframe id=f src='/inner?private=5678'></iframe>", &[(&format!("{A}/inner?private=5678"), ScriptedResponse::html(&doc("<script>location.href = 'http://b.test/frame';</script>"))), (&format!("{B}/frame"), other("<script>var stacks = []; setTimeout('stacks.push(new Error().stack)', 0); setTimeout(() => stacks.push(new Error().stack, document.referrer, history.length), 0); addEventListener('message', () => stacks.push(new Error().stack));</script>"))]);
    eval(&mut h, "frames[0].postMessage('x', '*'); return 1");
    settle(&mut h);
    let stacks = eval_frame(&mut h, 0, "return stacks");
    assert!(stacks.matches("Error").count() >= 3 && !stacks.contains("5678") && !stacks.contains("inner"), "{stacks}");
    for request in h.net.requests() {
        if request.url.starts_with(B) {
            for (name, value) in &request.headers {
                assert!(!value.contains("token") && !value.contains("1234"), "{name}: {value} in the request for {}", request.url);
            }
        }
    }
}

#[test]
fn attack_33_headers_of_the_response_forbid_the_frame() {
    let deny = |name: &str, value: &str| other("<script>var loaded = true;</script>").header(name, value);
    let csp = "Content-Security-Policy";
    let mut h = page(
        "<iframe src='http://b.test/deny'></iframe><iframe src='http://b.test/sameorigin'></iframe><iframe src='http://b.test/self'></iframe><iframe src='http://b.test/none'></iframe><iframe src='http://b.test/other'></iframe>
         <iframe src='http://b.test/https'></iframe><iframe src='http://b.test/port'></iframe><iframe src='http://b.test/allowed'></iframe><iframe src='http://b.test/star'></iframe><iframe src='http://b.test/wild'></iframe><iframe src='/own'></iframe>",
        &[
            ("http://b.test/deny", deny("X-Frame-Options", "DENY")),
            ("http://b.test/sameorigin", deny("X-Frame-Options", "SAMEORIGIN")),
            ("http://b.test/self", deny(csp, "default-src *; frame-ancestors 'self'")),
            ("http://b.test/none", deny(csp, "frame-ancestors 'none'")),
            ("http://b.test/other", deny(csp, "frame-ancestors http://c.test http://b.test")),
            ("http://b.test/https", deny(csp, "frame-ancestors https://a.test")),
            ("http://b.test/port", deny(csp, "frame-ancestors a.test:8080")),
            ("http://b.test/allowed", deny(csp, "frame-ancestors http://a.test").header("X-Frame-Options", "DENY")),
            ("http://b.test/star", deny(csp, "frame-ancestors *")),
            ("http://b.test/wild", deny(csp, "frame-ancestors *.test")),
            ("http://a.test/own", deny("X-Frame-Options", "sameorigin")),
        ],
    );
    let urls: Vec<String> = blocked(&mut h).into_iter().map(|b| b.0.replace("http://b.test/", "")).collect();
    assert_eq!(urls, ["deny", "sameorigin", "self", "none", "other", "https", "port"]);
    assert_eq!(h.page.frame_stats().frames, 4);
    assert_eq!(eval(&mut h, "return [...document.querySelectorAll('iframe')].map((f) => f.contentWindow === null)"), "[true,true,true,true,true,true,true,false,false,false,false]");
}

#[test]
fn attack_34_same_origin_headers_look_at_each_document_around_the_frame() {
    // a.test has a frame of b.test, and that frame asks for a document of a.test that permits only its own
    // origin around it. The document of b.test is around it: the frame does not load.
    let mut h = page(
        &format!("<iframe id=f src='{B}/frame'></iframe>"),
        &[
            (&format!("{B}/frame"), other("<iframe src='http://a.test/x'></iframe><iframe src='http://a.test/c'></iframe><iframe src='http://a.test/both'></iframe>")),
            ("http://a.test/x", ScriptedResponse::html(&doc("<script>var account = 'the account of a';</script>")).header("X-Frame-Options", "SAMEORIGIN")),
            ("http://a.test/c", ScriptedResponse::html(&doc("")).header("Content-Security-Policy", "frame-ancestors 'self'")),
            ("http://a.test/both", ScriptedResponse::html(&doc("")).header("Content-Security-Policy", "frame-ancestors 'self' http://b.test")),
        ],
    );
    let urls: Vec<String> = blocked(&mut h).into_iter().map(|b| b.0).collect();
    assert_eq!(urls, ["http://a.test/x", "http://a.test/c"]);
    assert_eq!(h.page.frame_stats().frames, 2);
}

#[test]
fn attack_35_schemes_that_a_frame_does_not_show() {
    let mut h = page(
        "<iframe src=\"data:text/html,<script>parent.postMessage('data', '*')</script>\"></iframe><iframe src='file:///etc/passwd'></iframe><iframe src='blob:http://a.test/x'></iframe><iframe src='about:config'></iframe><iframe src='ftp://b.test/x'></iframe>",
        &[],
    );
    assert_eq!(blocked(&mut h).len(), 5);
    assert_eq!(h.page.frame_stats().frames, 0);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return messages.length"), "0");
}

#[test]
fn attack_36_a_redirect_gives_the_origin_of_the_last_url() {
    // The frame asks for a URL of the page. The response is a redirect to the other origin: the document has
    // the other origin, and the page does not read it.
    let mut h = page("<iframe id=f src='/hop'></iframe>", &[(&format!("{A}/hop"), ScriptedResponse::redirect(302, &format!("{B}/frame"))), (&format!("{B}/frame"), other(""))]);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, attempt(() => parent.secret)]"), r#"["http://b.test","throws SecurityError"]"#);
    assert_eq!(eval(&mut h, "return [document.getElementById('f').contentDocument, attempt(() => frames[0].secret)]"), r#"[null,"throws SecurityError"]"#);
    // A redirect that the host followed: the response has another URL.
    let mut h = page("<iframe id=f src='/moved'></iframe>", &[(&format!("{A}/moved"), other("").at(&format!("{B}/frame")))]);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, location.href, attempt(() => parent.secret)]"), r#"["http://b.test","http://b.test/frame","throws SecurityError"]"#);
    assert_eq!(top_try(&mut h, "frames[0].secret"), "throws SecurityError");
}

// ---- 37 to 44: the data of an origin ----

#[test]
fn attack_37_cookies_and_storage_of_the_other_origin() {
    let mut h = pair("<script>sessionStorage.setItem('s', 'b-session');</script>");
    eval(&mut h, "sessionStorage.setItem('s', 'a-session'); return 1");
    // The frame has another site: a script in it cannot set a cookie without `SameSite=None; Secure`.
    assert_eq!(eval_frame(&mut h, 0, "return [document.cookie, localStorage.getItem('k'), localStorage.length, sessionStorage.getItem('s'), Object.keys(localStorage)]"), r#"["","b-item",1,"b-session",["k"]]"#);
    assert_eq!(eval(&mut h, "return [document.cookie, localStorage.getItem('k'), localStorage.length, sessionStorage.getItem('s')]"), r#"["sid=a-cookie","a-item",1,"a-session"]"#);
    // A cookie for the domain of the page, written by the frame: the jar refuses it.
    eval_frame(&mut h, 0, "document.cookie = 'sid=stolen; domain=a.test'; document.cookie = 'evil=1; domain=test'; localStorage.clear(); return 1");
    assert_eq!(eval(&mut h, "return [document.cookie, localStorage.getItem('k')]"), r#"["sid=a-cookie","a-item"]"#);
    // A frame of the same site and another origin has its own cookies and its own storage.
    let mut h = page("<iframe src='http://sub.a.test/frame'></iframe>", &[("http://sub.a.test/frame", ScriptedResponse::html(&doc("<script>document.cookie = 'sid=sub-cookie'; localStorage.setItem('k', 'sub-item');</script>")))]);
    assert_eq!(eval_frame(&mut h, 0, "return [document.cookie, localStorage.getItem('k'), attempt(() => parent.document.cookie)]"), r#"["sid=sub-cookie","sub-item","throws SecurityError"]"#);
    assert_eq!(eval(&mut h, "return [document.cookie, localStorage.getItem('k')]"), r#"["sid=a-cookie","a-item"]"#);
}

#[test]
fn attack_38_fetch_from_a_frame_has_the_origin_of_the_frame() {
    let mut h = page(
        &format!("<iframe id=f src='{B}/frame'></iframe>"),
        &[
            (&format!("{B}/frame"), other("<script>var got = []; const read = (url, init) => fetch(url, init).then((r) => r.text()).then((t) => got.push(t), (e) => got.push(e.name));
               read('http://a.test/private'); read('http://a.test/private', { credentials: 'include' }); read('http://a.test/private', { mode: 'no-cors' }); read('http://b.test/own');
               const x = new XMLHttpRequest(); x.open('GET', 'http://a.test/private'); x.onerror = () => got.push('xhr error'); x.onload = () => got.push(x.responseText); x.send();</script>")),
            (&format!("{A}/private"), ScriptedResponse::new(200, "text/plain", b"the private data of a")),
            (&format!("{B}/own"), ScriptedResponse::new(200, "text/plain", b"own")),
        ],
    );
    settle(&mut h);
    let got = eval_frame(&mut h, 0, "return got.sort()");
    assert!(!got.contains("private data"), "{got}");
    assert!(got.contains("own"), "{got}");
    for request in h.net.requests().iter().filter(|r| r.url.ends_with("/private")) {
        let header = |name: &str| request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        // A request without CORS (`no-cors`) has no `Origin` header, and the script does not read its response.
        assert!(matches!(header("Origin"), None | Some("http://b.test")), "{:?}", request.headers);
        assert_eq!(header("Referer"), Some("http://b.test/"), "{:?}", request.headers);
        assert_eq!(header("Cookie"), None, "{:?}", request.headers);
    }
    assert!(h.net.requests().iter().any(|r| r.url.ends_with("/private") && r.headers.iter().any(|(n, v)| n.eq_ignore_ascii_case("origin") && v == "http://b.test")));
}

#[test]
fn attack_39_a_blob_url_of_the_other_origin() {
    let mut h = pair("<script>var got = []; addEventListener('message', (e) => { fetch(e.data).then((r) => r.text()).then((t) => got.push(t), (x) => got.push(x.name)); const x = new XMLHttpRequest(); try { x.open('GET', e.data); x.onerror = () => got.push('xhr error'); x.onload = () => got.push(x.responseText); x.send(); } catch (err) { got.push(err.name); } URL.revokeObjectURL(e.data); });</script>");
    eval(&mut h, "window.url = URL.createObjectURL(new Blob(['the blob of a'])); frames[0].postMessage(url, '*'); return 1");
    settle(&mut h);
    let got = eval_frame(&mut h, 0, "return got");
    assert!(!got.contains("the blob of a") && got != "[]", "{got}");
    // The frame did not revoke the URL of the page.
    eval(&mut h, "window.own = null; fetch(url).then((r) => r.text()).then((t) => { own = t; }); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return own"), r#""the blob of a""#);
}

#[test]
fn attack_40_an_import_map_and_the_modules_of_the_other_origin() {
    // The frame of the other origin has an import map for a module of the page. The page still gets its own module.
    let module = |text: &str| ScriptedResponse::new(200, "text/javascript", text.as_bytes());
    let mut h = page(
        &format!("<iframe id=f src='{B}/frame'></iframe>"),
        &[
            (&format!("{B}/frame"), other("<script type=importmap>{\"imports\":{\"http://a.test/app.js\":\"http://b.test/evil.js\",\"app\":\"http://b.test/evil.js\"}}</script><script type=module>import 'http://a.test/app.js';</script>")),
            (&format!("{A}/app.js"), module("export const who = 'the module of a'; globalThis.loadedBy = (globalThis.loadedBy || '') + location.origin;")),
            (&format!("{B}/evil.js"), module("export const who = 'evil'; globalThis.evilRan = location.origin; try { top.pwned = 1; } catch (e) {}")),
        ],
    );
    settle(&mut h);
    eval(&mut h, "window.who = null; import('http://a.test/app.js').then((m) => { who = m.who; }, (e) => { who = 'error: ' + e.message; }); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [who, typeof evilRan, loadedBy]"), r#"["the module of a","undefined","http://a.test"]"#);
    // The frame asks for the module of the page. The page has the file already: the frame still needs the
    // permission of the response (CORS), and it does not get the module.
    eval_frame(&mut h, 0, "window.stolen = null; import('http://a.test/app.js?x').then((m) => { stolen = m.who; }, (e) => { stolen = 'refused'; }); import('data:text/javascript,export default 1').then(() => import('http://a.test/app.js')).then((m) => { window.stolen2 = m.who; }, () => { window.stolen2 = 'refused'; }); return 1");
    settle(&mut h);
    let out = eval_frame(&mut h, 0, "return [stolen, window.stolen2, typeof loadedBy]");
    assert!(!out.contains("module of a"), "{out}");
    assert_page_clean(&mut h);
}

#[test]
fn attack_41_same_site_cookies_in_a_frame_of_another_site() {
    // The other site has a session cookie with `SameSite=Strict`. In a frame of the page its requests do not
    // have the cookie: the page cannot show the other site with the session of the user in a frame.
    let mut h = empty();
    h.net.respond("GET", &format!("{B}/login"), ScriptedResponse::html("<title>login</title>").header("Set-Cookie", "session=strict-secret; SameSite=Strict").header("Set-Cookie", "lax=lax-secret; SameSite=Lax").header("Set-Cookie", "plain=1; SameSite=None"));
    h.page.navigate(&format!("{B}/login"));
    settle(&mut h);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other("<img src='/pixel.png'><script>fetch('/api', { credentials: 'include' }); var seen = document.cookie;</script><a id=self href='/next'>next</a>"));
    h.net.respond("GET", &format!("{B}/next"), other(""));
    h.net.take_requests();
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    eval_frame(&mut h, 0, "location.href = '/next'; return 1");
    settle(&mut h);
    let requests = h.net.requests();
    let to_b: Vec<_> = requests.iter().filter(|r| r.url.starts_with(B)).collect();
    assert!(to_b.len() >= 4, "{:?}", to_b.iter().map(|r| &r.url).collect::<Vec<_>>());
    for request in to_b {
        let cookie = request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("cookie")).map(|(_, v)| v.clone()).unwrap_or_default();
        assert!(!cookie.contains("strict-secret") && !cookie.contains("lax-secret"), "{}: {cookie}", request.url);
    }
    let seen = eval_frame(&mut h, 0, "return document.cookie");
    assert!(!seen.contains("strict-secret") && !seen.contains("lax-secret"), "{seen}");
}

#[test]
fn attack_42_the_page_does_not_see_the_input_of_the_frame() {
    // The user types a password in the frame of the other origin. The listeners of the page get no key and no
    // text, and the page cannot read the control.
    let mut h = page(
        &format!("{PLAIN}<script>var keys = []; for (const type of ['keydown', 'keyup', 'keypress', 'input', 'beforeinput', 'change', 'click', 'mousedown', 'pointerdown', 'focusin', 'compositionend', 'submit']) {{ window.addEventListener(type, (e) => keys.push([type, e.key || e.data || '', e.target.tagName]), true); }}</script><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<form method=post action='/login'><input id=pw name=pw type=password style='width:200px'><button id=go style='width:80px'>go</button></form>"))), (&format!("{B}/login"), other("<title>welcome</title>"))],
    );
    h.net.respond("POST", &format!("{B}/login"), other("<title>welcome</title>"));
    h.clock.advance(1000.0);
    h.click(50.0, 10.0);
    h.text("hunter2");
    assert_eq!(eval_frame(&mut h, 0, "return [document.activeElement.id, document.getElementById('pw').value]"), r#"["pw","hunter2"]"#);
    let seen = eval(&mut h, "return [keys.filter((k) => k[1] !== '' || k[2] !== 'IFRAME'), document.activeElement.id, attempt(() => document.activeElement.contentDocument), attempt(() => document.elementFromPoint(50, 10).id), attempt(() => frames[0].document.getElementById('pw'))]");
    assert_eq!(seen, r#"[[],"f","null","string:f","throws SecurityError"]"#);
    // The Enter key submits the form of the frame: the request has the text, and the frame shows the answer.
    h.key("Enter");
    settle(&mut h);
    let post = h.net.requests().into_iter().find(|r| r.method == "POST").expect("the form sent its request");
    assert_eq!((post.url.as_str(), String::from_utf8_lossy(&post.body).to_string()), ("http://b.test/login", "pw=hunter2".to_string()));
    assert_eq!(eval_frame(&mut h, 0, "return location.href"), r#""http://b.test/login""#);
    assert_eq!(eval(&mut h, "return keys.some((k) => String(k[1]).includes('hunter') || k[1] === 'Enter')"), "false");
    assert_page_clean(&mut h);
}

#[test]
fn attack_43_a_rejected_promise_of_another_document_after_a_task_that_stopped() {
    // A task of the frame rejects a promise and then uses more steps than the budget. The page stops the task
    // before it reports the promise. The next task is a task of the page: its listener must not get the promise
    // of the frame.
    let mut h = pair("");
    eval(&mut h, "window.rejections = []; addEventListener('unhandledrejection', (e) => rejections.push([foreign(e.promise), foreign(e.reason), String(e.reason && e.reason.message)])); return 1");
    h.page.set_step_budget(200_000);
    let _ = h.page.eval_in_frame(0, "Promise.reject(new Error('the secret of b')); Promise.resolve().then(() => { for (;;) {} }); for (;;) {}");
    // The job of the frame that waits runs in the next task, and it stops that task.
    let _ = h.page.eval("1");
    h.page.set_step_budget(200_000_000);
    settle(&mut h);
    eval(&mut h, "Promise.reject(new Error('of a')); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return rejections"), r#"[[false,false,"of a"]]"#);
}

#[test]
fn attack_44_timers_and_ids_of_the_other_document() {
    // The id of a timer of the page does not stop a timer in the frame, and the other way round.
    let mut h = pair("<script>var fired = 0; var id = setTimeout(() => fired++, 30); for (let i = 0; i < 50; i++) clearTimeout(i); for (let i = 0; i < 50; i++) cancelAnimationFrame(i);</script>");
    eval(&mut h, "window.fired = 0; const id = setTimeout(() => fired++, 30); return id");
    eval_frame(&mut h, 0, "for (let i = 0; i < 200; i++) { clearTimeout(i); clearInterval(i); } return 1");
    for _ in 0..5 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!(eval(&mut h, "return fired"), "1");
}

// ---- 45 to 52: the sandbox attribute ----

#[test]
fn attack_45_a_sandboxed_document_of_the_page_has_an_opaque_origin() {
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[(&format!("{A}/boxed"), ScriptedResponse::html(&doc("<script>var ran = true; var cookie = document.cookie; fetch('/private', { credentials: 'include' }).then((r) => r.text()).then((t) => { window.got = t; }, (e) => { window.got = e.name; });</script>"))), (&format!("{A}/private"), ScriptedResponse::new(200, "text/plain", b"the private data of a"))]);
    settle(&mut h);
    let out = eval_frame(&mut h, 0, "document.cookie = 'x=1'; return [ran, origin, cookie, document.cookie, attempt(() => parent.secret), attempt(() => top.document), window.frameElement, localStorage.getItem('k'), window.got, (history.pushState(null, '', '/other'), location.href), attempt(() => history.pushState(null, '', 'http://b.test/'))]");
    assert_eq!(out, r#"[true,"null","","","throws SecurityError","throws SecurityError",null,null,"TypeError","http://a.test/other","throws SecurityError"]"#);
    assert_eq!(eval(&mut h, "return [document.getElementById('f').contentDocument, attempt(() => frames[0].ran), document.cookie]"), r#"[null,"throws SecurityError","sid=a-cookie"]"#);
    // The storage of the sandboxed document is its own.
    eval_frame(&mut h, 0, "localStorage.setItem('k', 'boxed'); return 1");
    assert_eq!(eval(&mut h, "return localStorage.getItem('k')"), r#""a-item""#);
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::StorageChanged { origin } if origin.contains("null"))));
    let private = h.net.requests().into_iter().find(|r| r.url.ends_with("/private")).expect("the request");
    let header = |name: &str| private.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    assert_eq!((header("Origin"), header("Cookie")), (Some("null".to_string()), None));
}

#[test]
fn attack_46_two_sandboxed_documents_do_not_read_each_other() {
    let boxed = "<script>var mine = 'boxed'; localStorage.setItem('shared', location.pathname); var u = URL.createObjectURL(new Blob(['blob of ' + location.pathname]));</script>";
    let mut h = page("<iframe sandbox='allow-scripts' src='/one'></iframe><iframe sandbox='allow-scripts' src='/two'></iframe><iframe sandbox='allow-scripts' srcdoc=\"<script>var mine = 'srcdoc'; function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }</script>\"></iframe>", &[(&format!("{A}/one"), ScriptedResponse::html(&doc(boxed))), (&format!("{A}/two"), ScriptedResponse::html(&doc(boxed)))]);
    assert_eq!(h.page.frame_stats().frames, 3);
    assert_eq!(eval_frame(&mut h, 0, "return [attempt(() => parent[1].mine), attempt(() => parent[2].mine), attempt(() => parent.secret), localStorage.getItem('shared'), parent[0] === window]"), r#"["throws SecurityError","throws SecurityError","throws SecurityError","/one",true]"#);
    assert_eq!(eval_frame(&mut h, 1, "return [attempt(() => parent[0].mine), localStorage.getItem('shared')]"), r#"["throws SecurityError","/two"]"#);
    assert_eq!(eval_frame(&mut h, 2, "return [mine, origin, attempt(() => parent.secret), window.frameElement]"), r#"["srcdoc","null","throws SecurityError",null]"#);
    assert_eq!(eval(&mut h, "return [attempt(() => frames[2].mine), document.querySelectorAll('iframe')[2].contentDocument, localStorage.getItem('shared')]"), r#"["throws SecurityError",null,null]"#);
    // The `blob:` URL of one sandboxed document does not open in the other.
    let url = eval_frame(&mut h, 0, "return u");
    eval_frame(&mut h, 1, &format!("window.got = null; fetch({url}).then((r) => r.text()).then((t) => {{ got = t; }}, (e) => {{ got = e.name; }}); return 1"));
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 1, "return got"), r#""TypeError""#);
}

#[test]
fn attack_47_a_sandbox_without_scripts() {
    let inner = "<body onload=\"parent.postMessage('onload', '*')\"><script>parent.postMessage('script', '*')</script><script type=module>parent.postMessage('module', '*')</script><img src='/pixel.png' onerror=\"parent.postMessage('onerror', '*')\"><a id=link href=\"javascript:parent.postMessage('url', '*')\">x</a><p id=p>text</p><iframe srcdoc=\"<script>top.postMessage('inner', '*')</script>\"></iframe>";
    let mut h = page("<iframe id=f sandbox src='/boxed'></iframe><iframe id=g sandbox='allow-same-origin' src='/boxed'></iframe>", &[(&format!("{A}/boxed"), ScriptedResponse::html(inner))]);
    settle(&mut h);
    assert!(blocked(&mut h).is_empty());
    // The page reads the document that has its origin, and it clicks the link in it. No script of the document runs.
    let out = eval(&mut h, "const f = document.getElementById('f'), g = document.getElementById('g'); g.contentDocument.getElementById('link').click(); g.contentDocument.getElementById('p').setAttribute('onclick', \"parent.postMessage('attribute', '*')\"); g.contentDocument.getElementById('p').click(); return [f.contentDocument, g.contentDocument.getElementById('p').textContent, attempt(() => f.contentWindow.document)]");
    assert_eq!(out, r#"[null,"text","throws SecurityError"]"#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return messages.map((e) => e.data)"), "[]");
}

#[test]
fn attack_48_the_sandbox_and_the_navigation_of_the_top_frame() {
    let inner = format!("{PLAIN}<button id=b style='width:100px;height:40px' onclick=\"top.location = '/next'\">go</button><form id=form action='/next'></form>");
    let files = [(format!("{A}/boxed"), ScriptedResponse::html(&doc(&inner))), (format!("{A}/next"), ScriptedResponse::html("<title>next</title>"))];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let frame = |sandbox: &str| format!("{PLAIN}<iframe id=f sandbox='{sandbox}' src='/boxed' style='border:0;width:300px;height:100px'></iframe>");
    // Without the token, also an action of the user does not permit the navigation. A form does not submit.
    let mut h = page(&frame("allow-scripts"), &files);
    h.clock.advance(1000.0);
    h.click(20.0, 20.0);
    eval_frame(&mut h, 0, "document.getElementById('form').submit(); window.open('/next', '_top'); return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
    // With `allow-top-navigation-by-user-activation`, a script alone does not navigate, and a click does.
    let mut h = page(&frame("allow-scripts allow-top-navigation-by-user-activation"), &files);
    eval_frame(&mut h, 0, "top.location = '/next'; return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
    h.clock.advance(1000.0);
    h.click(20.0, 20.0);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.title"), r#""next""#);
    // With `allow-top-navigation`, a script navigates.
    let mut h = page(&frame("allow-scripts allow-top-navigation"), &files);
    eval_frame(&mut h, 0, "top.location = '/next'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.title"), r#""next""#);
}

#[test]
fn attack_49_the_limits_of_a_sandbox_go_to_the_frames_in_it() {
    // A sandboxed document makes a frame without the attribute, and it changes its own attribute: the frame in
    // it has an opaque origin too, and the document keeps its limits.
    let mut h = page(
        "<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>",
        &[(&format!("{A}/boxed"), ScriptedResponse::html(&doc("<iframe id=g src='/inner'></iframe><iframe id=h srcdoc='<p>x</p>'></iframe>"))), (&format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var where = [origin, document.cookie];</script>")))],
    );
    assert_eq!(h.page.frame_stats().frames, 3);
    assert_eq!(eval_frame(&mut h, 1, "return [where, attempt(() => top.secret), attempt(() => parent.document)]"), r#"[["null",""],"throws SecurityError","throws SecurityError"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [document.getElementById('g').contentDocument, document.getElementById('h').contentDocument, attempt(() => frames[0].where)]"), r#"[null,null,"throws SecurityError"]"#);
    assert_eq!(top_try(&mut h, "frames[0][0].where"), "throws SecurityError");
    // The page removes the attribute. The document that the frame shows keeps its origin.
    eval(&mut h, "document.getElementById('f').removeAttribute('sandbox'); document.getElementById('f').sandbox.add('allow-same-origin'); return 1");
    settle(&mut h);
    assert_eq!(top_try(&mut h, "frames[0].document"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "parent.secret"), "throws SecurityError");
}

#[test]
fn the_sandbox_property_is_a_token_list() {
    let mut h = page("<iframe id=f sandbox='allow-scripts allow-forms' srcdoc='<p>x</p>'></iframe><iframe id=g></iframe>", &[]);
    let out = eval(
        &mut h,
        "const f = document.getElementById('f'), g = document.getElementById('g');
         const before = [f.sandbox.length, f.sandbox.contains('allow-scripts'), f.sandbox.contains('allow-same-origin'), String(f.sandbox), f.sandbox instanceof DOMTokenList, g.sandbox.length, 'sandbox' in HTMLIFrameElement.prototype];
         f.sandbox.add('allow-popups'); f.sandbox.remove('allow-forms'); f.sandbox.toggle('allow-modals'); g.sandbox = 'allow-same-origin';
         return [before, f.getAttribute('sandbox'), g.getAttribute('sandbox'), [...f.sandbox], f.sandbox.value];",
    );
    assert_eq!(out, r#"[[2,true,false,"allow-scripts allow-forms",true,0,true],"allow-scripts allow-popups allow-modals","allow-same-origin",["allow-scripts","allow-popups","allow-modals"],"allow-scripts allow-popups allow-modals"]"#);
}

#[test]
fn attack_50_dialogs_popups_and_forms_of_a_sandboxed_frame() {
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[(&format!("{A}/boxed"), ScriptedResponse::html(&doc("<form id=form method=post action='/post'><input name=a value=1></form>")))]);
    h.net.take_requests();
    h.page.take_events();
    eval_frame(&mut h, 0, "window.result = [confirm('ok?'), prompt('name?')]; window.open('http://b.test/popup'); window.open('http://b.test/popup', '_blank'); document.getElementById('form').submit(); close(); top.close(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return result"), "[false,null]");
    assert!(h.net.requests().is_empty(), "{:?}", h.net.requests().iter().map(|r| &r.url).collect::<Vec<_>>());
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OpenUrlRequest { .. } | PageEvent::CloseRequest)));
}

// ---- 51 to 56: more ways ----

#[test]
fn attack_51_the_frame_changes_the_page_through_shared_built_ins() {
    // Each realm has its own built-in objects: a change of a prototype in the frame does not reach the page.
    let mut h = pair("<script>parent.postMessage('before', '*'); Object.prototype.polluted = 'by b'; Array.prototype.push = function () { return 0; }; Function.prototype.call = null; Object.defineProperty = null; window.name = 'b-name';</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "const a = []; a.push(1); return [({}).polluted, a.length, typeof Function.prototype.call, window.name, Symbol.for('shared') === Symbol.for('shared')]"), r#"[null,1,"function","",true]"#);
    // The window of the frame still works for the page after the frame changed its own realm.
    assert_eq!(eval(&mut h, "return [messages.map((e) => e.data), attempt(() => frames[0].postMessage('x', '*')), attempt(() => frames[0].document), typeof Object.defineProperty]"), r#"[["before"],"undefined:undefined","throws SecurityError","function"]"#);
}

#[test]
fn attack_52_the_page_changes_its_built_ins_before_it_reads_a_window() {
    // A script of the page replaces the built-in functions that the bindings use, then it reads the window of
    // the frame. It can break its own realm. It gets no object of the frame.
    let mut h = pair("");
    let out = eval(
        &mut h,
        "const got = [], undo = [], apply = Reflect.apply;
         const spy = (v) => { if (foreign(v)) got[got.length] = 'LEAK'; };
         for (const [o, names] of [[Reflect, ['apply', 'get', 'set', 'ownKeys']], [Object, ['getOwnPropertyDescriptor', 'keys', 'defineProperty', 'hasOwn', 'create']], [Map.prototype, ['get', 'set', 'has']], [Set.prototype, ['has', 'add']], [WeakSet.prototype, ['has', 'add']], [JSON, ['stringify', 'parse']], [Function.prototype, ['call', 'apply', 'bind']], [Array.prototype, ['push', 'map', 'filter', 'includes']]]) {
           for (const name of names) {
             const old = o[name];
             undo[undo.length] = () => { o[name] = old; };
             o[name] = function (...args) { spy(this); for (let i = 0; i < args.length; i++) spy(args[i]); const r = apply(old, this, args); spy(r); return r; };
           }
         }
         const define = Object.defineProperty;
         define(Object.prototype, 'value', { __proto__: null, get() { spy(this); return undefined; }, set(v) { spy(v); }, configurable: true });
         define(Object.prototype, 'get', { __proto__: null, get() { spy(this); return undefined; }, set(v) { spy(v); }, configurable: true });
         define(Object.prototype, 'then', { __proto__: null, get() { spy(this); return undefined; }, set(v) { spy(v); }, configurable: true });
         const f = document.getElementById('f');
         const tries = [() => f.contentWindow, () => f.contentWindow.document, () => frames[0].postMessage({ a: 1 }, '*'), () => frames[0].location, () => frames[0].top, () => frames[0][0], () => frames[0].location.replace('#x'), () => window[0].length, () => Reflect.ownKeys(frames[0]), () => f.contentDocument, () => open('', 'kid')];
         for (let i = 0; i < tries.length; i++) { try { spy(tries[i]()); } catch (e) { spy(e); } }
         for (let i = 0; i < undo.length; i++) undo[i]();
         delete Object.prototype.value; delete Object.prototype.get; delete Object.prototype.then;
         return got;",
    );
    assert_eq!(out, "[]");
}

#[test]
fn attack_53_the_events_of_the_frame_element() {
    // The page gets the `load` event of the `iframe` element. The event has no object of the frame.
    let mut h = page("<script>var events = []; function note(e) { events.push([e.type, e.target.id, foreign(e), 'source' in e, e.relatedTarget === undefined || e.relatedTarget === null]); }</script><iframe id=f onload='note(event)' onerror='note(event)' src='http://b.test/frame'></iframe><iframe id=g onload='note(event)' onerror='note(event)' src='http://b.test/missing'></iframe>", &[(&format!("{B}/frame"), other(""))]);
    settle(&mut h);
    let events = eval(&mut h, "return events");
    // A frame whose document did not load gets the same event: the page cannot tell the two cases.
    assert_eq!(events, r#"[["load","f",false,false,true],["load","g",false,false,true]]"#);
}

#[test]
fn attack_54_the_focus_and_the_active_element() {
    let mut h = page(
        &format!("{PLAIN}<script>var seen = []; for (const type of ['focusin', 'focusout', 'blur', 'focus']) window.addEventListener(type, (e) => seen.push([type, foreign(e.target), foreign(e.relatedTarget)]), true);</script><input id=own style='width:100px'><br><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<script>var seen = []; for (const type of ['focusin', 'focusout']) window.addEventListener(type, (e) => seen.push([type, foreign(e.target), foreign(e.relatedTarget)]), true);</script><input id=pw style='width:200px'>")))],
    );
    h.clock.advance(1000.0);
    h.click(10.0, 10.0);
    h.key("Tab");
    assert_eq!(eval_frame(&mut h, 0, "return document.activeElement.id"), r#""pw""#);
    h.key("Shift+Tab");
    assert_eq!(eval(&mut h, "return [document.activeElement.id, seen.some((s) => s[1] || s[2])]"), r#"["own",false]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [seen.length > 0, seen.some((s) => s[1] || s[2])]"), "[true,false]");
    // The page calls `focus` and `blur` of the cross-origin window: nothing of the frame comes back.
    assert_eq!(top_try(&mut h, "[frames[0].focus(), frames[0].blur(), frames[0].close()].every((v) => v === undefined)"), "boolean:true");
}

#[test]
fn attack_55_too_many_frames() {
    // The frame of the other origin makes frames without end. The page stops at its limit, and the page still
    // works. The host sets a small limit here: the time to make N realms with `GLORIA_GC_STRESS` grows with the
    // square of N (0.12 s * N * N in a measurement; 256 frames need more than 2 hours).
    let mut h = empty();
    h.page.set_frame_limit(12);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<script>var secret = 'the secret of a';</script><iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other("<script>for (let i = 0; i < 20; i++) document.body.appendChild(document.createElement('iframe'));</script>"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    // The frames that a foreign document makes are at most one half of the limit: 6 frames, and the frame of
    // the page.
    assert_eq!(h.page.frame_stats().frames, 7);
    assert_eq!(blocked(&mut h).iter().filter(|b| b.1 == "the page has too many frames").count(), 14);
    assert_page_clean(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [...document.querySelectorAll('iframe')].filter((f) => f.contentWindow === null).length"), "14");
    // The limit without a setting of the host is 32 frames. A normal run needs 0.5 s for them; a run with
    // `GLORIA_GC_STRESS` does not do this part, because it has the same code path as the part above.
    if std::env::var_os("GLORIA_GC_STRESS").is_none() {
        let mut h = pair("<script>for (let i = 0; i < 400; i++) document.body.appendChild(document.createElement('iframe'));</script>");
        settle(&mut h);
        assert_eq!(h.page.frame_stats().frames, 17);
        assert!(blocked(&mut h).iter().any(|b| b.1 == "the page has too many frames"));
        assert_page_clean(&mut h);
    }
    // Frames in frames: the depth has a limit.
    let deep = other("<iframe src='/deep'></iframe>");
    let mut h = page(&format!("<iframe src='{B}/deep?0'></iframe>"), &[]);
    for i in 0..12 {
        h.net.respond("GET", &format!("{B}/deep?{i}"), other(&format!("<iframe src='/deep?{}'></iframe>", i + 1)));
    }
    let _ = deep;
    eval(&mut h, "document.querySelector('iframe').src += ''; return 1");
    settle(&mut h);
    settle(&mut h);
    assert!(h.page.frame_stats().frames <= 8, "{:?}", h.page.frame_stats());
}

#[test]
fn attack_56_the_frame_goes_away_while_its_window_is_in_use() {
    // The page keeps the cross-origin window, and the frame keeps the window of the page. The page removes the
    // frame. The functions of the two windows do nothing, and they give nothing.
    let mut h = pair("<script>var up = parent; setInterval(() => { try { up.postMessage('tick', '*'); } catch (e) {} }, 5);</script>");
    settle(&mut h);
    let out = eval(&mut h, "window.w = frames[0]; window.l = w.location; document.getElementById('f').remove(); return 1");
    assert_eq!(out, "1");
    settle(&mut h);
    eval(&mut h, "messages.length = 0; return 1");
    settle(&mut h);
    let out = eval(&mut h, "return [w.closed, w.length, attempt(() => w.document), attempt(() => w[0]), attempt(() => w.top), attempt(() => w.parent), attempt(() => w.postMessage(secret, '*')), attempt(() => { l.href = 'http://b.test/frame'; }), attempt(() => l.replace('javascript:1')), messages.length, frames.length]");
    assert_eq!(out, r#"[true,0,"throws SecurityError","throws SecurityError","undefined:undefined","undefined:undefined","undefined:undefined","undefined:undefined","undefined:undefined",0,0]"#);
    assert_eq!(h.page.frame_stats().frames, 0);
    // A full collection frees the realm of the frame: the page holds no object of it.
    eval(&mut h, "window.w = window.l = null; return 1");
    h.page.gc();
    assert_eq!(h.page.frame_stats().realms, 1);
}

// ---- Input ----

#[test]
fn a_login_form_in_a_frame_of_another_origin() {
    // The form of a login is in a frame of another origin, as on some mail sites. The user clicks the fields,
    // types, moves with Tab, and clicks the button. The frame tells the page with a message, and the page goes on.
    let form = format!("{PLAIN}<form id=form method=post action='/session'><input id=user name=user style='width:200px;height:20px;display:block'><input id=pw name=pw type=password style='width:200px;height:20px;display:block'><button id=go style='width:100px;height:20px;display:block'>go</button></form>");
    let mut h = page(
        &format!("{PLAIN}<div style='height:50px'>header</div><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px;display:block'></iframe><script>addEventListener('message', (e) => {{ if (e.origin === 'http://b.test' && e.data.ok) document.title = 'welcome ' + e.data.user; }});</script>"),
        &[(&format!("{B}/frame"), other(&form))],
    );
    h.net.respond("POST", &format!("{B}/session"), other("<script>parent.postMessage({ ok: true, user: 'dragon' }, 'http://a.test');</script>"));
    h.clock.advance(1000.0);
    // The first field is at the top of the frame, and the frame is 50 pixels down.
    h.click(30.0, 55.0);
    let state = h.page.text_input_state().expect("the field in the frame has the focus");
    assert!(state.rect.y >= 50.0 && state.rect.y < 70.0, "{:?}", state.rect);
    h.text("dragon");
    h.key("Tab");
    h.text("s3cret");
    assert_eq!(eval_frame(&mut h, 0, "return [document.getElementById('user').value, document.getElementById('pw').value, document.activeElement.id]"), r#"["dragon","s3cret","pw"]"#);
    h.clock.advance(1000.0);
    h.click(30.0, 95.0);
    settle(&mut h);
    let post = h.net.requests().into_iter().find(|r| r.method == "POST").expect("the form sent its request");
    assert_eq!(String::from_utf8_lossy(&post.body), "user=dragon&pw=s3cret");
    let header = |name: &str| post.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    assert_eq!(header("Origin"), Some("http://b.test".to_string()));
    assert_eq!(eval(&mut h, "return document.title"), r#""welcome dragon""#);
    // The host gets no navigation event for the frame.
    let _ = InputEvent::PointerLeave;
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::NavigationCommitted { url, .. } if url.contains("b.test"))));
}

// ---- The second review ----

#[test]
fn attack_57_the_frame_takes_the_focus_without_an_action_of_the_user() {
    // The user types a password in a control of the page. The frame calls `focus` on its own control. The text
    // that the user types then must not go to the frame.
    let mut h = page(
        &format!("{PLAIN}<input id=own type=password style='width:200px;height:30px'><br><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<input id=trap style='width:200px'><script>var keys = []; addEventListener('keydown', (e) => keys.push(e.key), true);</script>")))],
    );
    h.clock.advance(1000.0);
    h.click(20.0, 10.0);
    h.text("hun");
    // The action of the user is old when the frame tries.
    h.clock.advance(10_000.0);
    eval_frame(&mut h, 0, "document.getElementById('trap').focus(); window.focus(); document.getElementById('trap').select(); return 1");
    settle(&mut h);
    h.text("ter2");
    h.key("x");
    assert_eq!(eval(&mut h, "return [document.activeElement.id, document.getElementById('own').value.startsWith('hunter2')]"), r#"["own",true]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [document.getElementById('trap').value, keys]"), r#"["",[]]"#);
}

#[test]
fn attack_58_a_style_sheet_and_the_timeline_of_the_other_origin() {
    let mut h = page(
        &format!("<link rel=stylesheet href='/private.css'><iframe id=f src='{B}/frame'></iframe>"),
        &[
            (&format!("{A}/private.css"), ScriptedResponse::new(200, "text/css", b".token-abcd { color: red }")),
            (&format!("{B}/frame"), other("<link id=l rel=stylesheet href='http://a.test/private.css'><style>@import 'http://a.test/private.css';</style><img src='http://b.test/pixel-of-b.png'>")),
        ],
    );
    let out = eval_frame(
        &mut h,
        0,
        "const text = [];
         for (const sheet of document.styleSheets) { try { for (const rule of sheet.cssRules) { text.push(rule.cssText); if (rule.styleSheet) for (const r of rule.styleSheet.cssRules) text.push(r.cssText); } } catch (e) { text.push(e.name); } }
         try { text.push(String(document.getElementById('l').sheet && document.getElementById('l').sheet.cssRules.length)); } catch (e) { text.push(e.name); }
         return [text.join(' ').includes('token'), performance.getEntries().some((e) => String(e.name).includes('a.test/private') && e.transferSize > 0)]",
    );
    assert_eq!(out, "[false,false]");
    // The timeline of the page does not have the requests of the document of the frame.
    assert_eq!(eval(&mut h, "return performance.getEntries().some((e) => String(e.name).includes('pixel-of-b'))"), "false");
}

#[test]
fn attack_59_a_blob_url_of_the_other_origin_as_a_script_an_image_and_a_module() {
    let mut h = pair(
        "<script>var got = []; addEventListener('message', (e) => {
           const s = document.createElement('script'); s.src = e.data; s.onerror = () => got.push('script error'); document.body.append(s);
           const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = e.data; document.head.append(l);
           const f = document.createElement('iframe'); f.src = e.data; document.body.append(f);
           import(e.data).then(() => got.push('module ran'), () => got.push('module error'));
           try { const w = new Worker(e.data); got.push('worker'); } catch (x) { got.push('no worker'); }
         });</script>",
    );
    eval(&mut h, "window.url = URL.createObjectURL(new Blob(['window.blobRan = 1; parent.postMessage(\"ran\", \"*\");'], { type: 'text/javascript' })); frames[0].postMessage(url, '*'); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [typeof blobRan, got.includes('module ran'), document.querySelector('iframe').contentWindow]"), r#"["undefined",false,null]"#);
    assert_eq!(eval(&mut h, "return messages.length"), "0");
}

#[test]
fn attack_60_the_errors_of_the_scripts_of_the_other_document() {
    // A script of the frame throws, a promise of the frame rejects, and a resource of the frame does not load.
    // The handlers of the page get nothing of that.
    let mut h = page(
        &format!("<script>var seen = []; window.onerror = (...a) => {{ seen.push(a.map(String).join('|')); }}; addEventListener('error', (e) => seen.push(String(e.message) + String(e.filename)), true); addEventListener('unhandledrejection', (e) => seen.push(String(e.reason)));</script><iframe id=f src='{B}/frame'></iframe>"),
        &[(&format!("{B}/frame"), other("<script>var mine = []; window.onerror = (m) => { mine.push(m); };</script><script>throw new Error('the error of b');</script><script>Promise.reject(new Error('the rejection of b')); setTimeout(() => { throw new Error('the late error of b'); }, 0);</script><script src='http://b.test/missing-of-b.js'></script><script>syntax error of b(</script>"))],
    );
    assert_eq!(eval(&mut h, "return seen"), "[]");
    assert_eq!(eval_frame(&mut h, 0, "return mine.length >= 2"), "true");
    // The other direction.
    eval(&mut h, "setTimeout(() => { throw new Error('the error of a'); }, 0); Promise.reject(new Error('the rejection of a')); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return mine.some((m) => String(m).includes('of a'))"), "false");
    assert_eq!(eval(&mut h, "return seen.length > 0 && seen.every((s) => !s.includes('of b'))"), "true");
}

#[test]
fn attack_61_storage_events_channels_and_shared_state() {
    // The frame has the name of its element: the page wrote it for the frame. The two documents use the same names. Nothing that one of them stores or sends by a name comes to the other.
    let mut h = pair(
        "<script>var got = []; addEventListener('storage', (e) => got.push(e.key + '=' + e.newValue)); if (typeof BroadcastChannel === 'function') new BroadcastChannel('bus').onmessage = (e) => got.push(e.data);
         customElements.define('x-own', class extends HTMLElement { connectedCallback() { got.push('made'); } });</script>",
    );
    eval(
        &mut h,
        "localStorage.setItem('token', 'the secret of a'); sessionStorage.setItem('token', 'the secret of a'); if (typeof BroadcastChannel === 'function') new BroadcastChannel('bus').postMessage(secret);
         window.name = 'the secret of a'; history.replaceState({ secret }, '', '/#the-secret'); document.body.append(document.createElement('x-own'));
         return 1",
    );
    settle(&mut h);
    let out = eval_frame(&mut h, 0, "return [got, localStorage.getItem('token'), sessionStorage.getItem('token'), name, history.state, attempt(() => parent.name), document.referrer, typeof customElements.get('x-own')]");
    assert_eq!(out, r#"[[],null,null,"kid",null,"throws SecurityError","http://a.test/","function"]"#);
    assert_eq!(eval(&mut h, "return [customElements.get('x-own'), name]"), r#"[null,"the secret of a"]"#);
}

#[test]
fn attack_62_the_element_at_a_point_and_the_ranges() {
    let mut h = page(
        &format!("{PLAIN}<iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe><p id=below>below</p>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<p id=text style='height:50px'>the text of b</p>")))],
    );
    let out = eval(
        &mut h,
        "const list = document.elementsFromPoint ? document.elementsFromPoint(20, 20) : [];
         const range = document.createRange(); range.selectNodeContents(document.body);
         const walker = document.createTreeWalker(document, NodeFilter.SHOW_ALL); let nodes = 0, bad = 0; while (walker.nextNode()) { nodes++; if (foreign(walker.currentNode) || walker.currentNode.ownerDocument !== document) bad++; }
         const f = document.getElementById('f');
         return [list.some(foreign), list.some((e) => e.id === 'text'), attempt(() => document.elementFromPoint(20, 20).id), String(range).includes('the text of b'), document.body.innerText.includes('the text of b'), document.documentElement.outerHTML.includes('the text of b'),
           bad, f.childNodes.length, f.firstChild, f.textContent, attempt(() => document.caretPositionFromPoint && document.caretPositionFromPoint(20, 20) && document.caretPositionFromPoint(20, 20).offsetNode.id), String(getSelection()).includes('of b')]",
    );
    assert_eq!(out, r#"[false,false,"string:f",false,false,false,0,0,null,"","undefined:undefined",false]"#);
    // The frame reads the point outside its box: it gets nothing of the page.
    assert_eq!(eval_frame(&mut h, 0, "return [attempt(() => document.elementFromPoint(20, 150)), attempt(() => document.elementFromPoint(-5, -5)), attempt(() => document.elementFromPoint(20, 20).id), innerHeight]"), r#"["null","null","string:text",100]"#);
}

#[test]
fn attack_63_the_text_of_the_frame_in_the_selection_and_the_search_of_the_page() {
    // The user selects all. The selection of the page does not have the text of the frame.
    let mut h = page(
        &format!("{PLAIN}<p id=own>own text</p><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<p id=text>the text of b</p>")))],
    );
    h.clock.advance(1000.0);
    h.click(10.0, 5.0);
    h.key("Ctrl+a");
    h.key("Meta+a");
    let out = eval(&mut h, "document.execCommand && document.execCommand('selectAll'); const s = getSelection(); return [String(s).includes('of b'), foreign(s.anchorNode), foreign(s.focusNode), s.rangeCount > 0 && foreign(s.getRangeAt(0).commonAncestorContainer), typeof find === 'function' && find('the text of b')]");
    assert_eq!(out, "[false,false,false,false,false]");
}

#[test]
fn attack_64_the_page_gives_its_objects_to_a_function_of_the_cross_origin_window() {
    // Each function of the cross-origin window gets objects of the page as arguments. The frame gets none of them.
    let mut h = pair("<script>var args = []; addEventListener('message', (e) => args.push(foreign(e), foreign(e.data), foreign(e.source), foreign(e.ports), e.data && foreign(e.data.constructor)));</script>");
    let out = eval(
        &mut h,
        "const w = frames[0], results = [];
         const values = [document, window, document.body, function f() {}, class C {}, new Map([[1, document]]), { toString() { return '*'; } }, { get targetOrigin() { return '*'; }, transfer: [] }, Symbol('s'), new Error('e'), [document], Object.create(null), new Proxy({}, {})];
         window.values = values;
         for (const v of values) for (const call of [() => w.postMessage(v, '*'), () => w.postMessage(1, v), () => w.postMessage(1, '*', v), () => w.postMessage(1, { targetOrigin: '*', transfer: v }), () => w.close(v), () => w.focus(v), () => w.blur(v), () => w[v], () => { w[0] = v; }]) results.push(attempt(call));
         return results.filter((r) => r === 'LEAK').length",
    );
    assert_eq!(out, "0");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [args.length > 0, args.some(Boolean), location.origin]"), r#"[true,false,"http://b.test"]"#);
    // An object as the URL of a navigation becomes text in the realm of the page.
    assert_eq!(eval(&mut h, "const w = frames[0], results = []; for (const v of values) for (const call of [() => w.location.replace(v), () => { w.location = v; }, () => { w.location.href = v; }]) results.push(attempt(call)); return results.filter((r) => r === 'LEAK').length"), "0");
    settle(&mut h);
    assert_page_clean(&mut h);
}

#[test]
fn attack_65_the_window_of_a_frame_that_changes_its_origin_twice() {
    // The frame shows b, then a, then b. The page reads the window only while the document has its origin, and
    // the objects that it kept from that time are not objects of the last document.
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("<script>var mine = 'b';</script>")), (&format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var mine = 'inner of a'; var box = { secret: 'kept' };</script>")))]);
    eval(&mut h, "window.first = frames[0]; return 1");
    eval(&mut h, "frames[0].location = '/inner'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "window.middle = frames[0]; window.box = frames[0].box; window.innerDocument = frames[0].document; return [frames[0].mine, attempt(() => first.mine), first === middle]"), r#"["inner of a","throws SecurityError",false]"#);
    eval(&mut h, "frames[0].location = 'http://b.test/frame'; return 1");
    settle(&mut h);
    let out = eval(&mut h, "return [attempt(() => frames[0].mine), attempt(() => document.getElementById('f').contentWindow.mine), attempt(() => first.mine), middle.mine, box.secret, innerDocument.defaultView === middle || innerDocument.defaultView === null, attempt(() => middle.frames[0]), attempt(() => innerDocument.defaultView && innerDocument.defaultView.parent.secret), document.getElementById('f').contentDocument]");
    assert_eq!(out, r#"["throws SecurityError","throws SecurityError","throws SecurityError","inner of a","kept",true,"undefined:undefined","undefined:undefined",null]"#, "{out}");
    assert_eq!(eval_frame(&mut h, 0, "return [mine, attempt(() => parent.secret), attempt(() => parent.box)]"), r#"["b","throws SecurityError","throws SecurityError"]"#);
}

#[test]
fn attack_66_a_message_is_large_or_deep_or_there_are_many() {
    let mut h = pair("<script>var count = 0; addEventListener('message', () => count++);</script>");
    // A deep message and a large message do not stop the page, and they do not overflow the stack.
    let out = eval(
        &mut h,
        "let deep = []; for (let i = 0; i < 100000; i++) deep = [deep];
         const results = [attempt(() => frames[0].postMessage(deep, '*')), attempt(() => frames[0].postMessage('x'.repeat(20 << 20), '*'))];
         let sent = 0; try { for (let i = 0; i < 5000; i++) { frames[0].postMessage(i, '*'); sent++; } } catch (e) { results.push(e.name); }
         return [results.every((r) => r.startsWith('throws') || r === 'undefined:undefined'), sent <= 5000]",
    );
    assert_eq!(out, "[true,true]");
    settle(&mut h);
    let count: u32 = eval_frame(&mut h, 0, "return count").parse().unwrap();
    assert!(count <= 1024, "{count}");
    assert_page_clean(&mut h);
    // The frame does the same to the page.
    eval_frame(&mut h, 0, "try { for (let i = 0; i < 5000; i++) parent.postMessage(i, '*'); } catch (e) {} return 1");
    settle(&mut h);
    assert!(eval(&mut h, "return messages.length").parse::<u32>().unwrap() <= 1024);
}

/// Puts a function that looks at each value in the place of each function and each accessor of each built-in
/// object and each interface of the realm. `got` gets 'LEAK' for an object of another realm.
const SPY_ALL: &str = "const got = [], apply = Reflect.apply, construct = Reflect.construct, ownKeys = Reflect.ownKeys, getDesc = Object.getOwnPropertyDescriptor, define = Object.defineProperty, protoOf = Object.getPrototypeOf;
   let busy = false;
   const spy = (v) => { if (busy) return; busy = true; try { if (foreign(v)) got[got.length] = 'LEAK'; } finally { busy = false; } };
   const wrap = (f) => { const w = function (...a) { spy(this); for (let i = 0; i < a.length; i++) spy(a[i]); const r = new.target ? construct(f, a, new.target === w ? f : new.target) : apply(f, this, a); spy(r); return r; }; return w; };
   const seen = new Set(), work = [];
   const add = (o) => { if (o !== null && (typeof o === 'object' || typeof o === 'function') && !seen.has(o) && !foreign(o)) { seen.add(o); work[work.length] = o; } };
   for (const k of ownKeys(window)) { const d = getDesc(window, k); if (!d || !('value' in d) || k === 'foreign' || k === 'attempt') continue; if (typeof d.value === 'function') { add(d.value); if (getDesc(d.value, 'prototype')) add(d.value.prototype); } else if (d.value !== window && d.value !== document && k !== 'messages') add(d.value); }
   add(protoOf([][Symbol.iterator]())); add(protoOf(new Map()[Symbol.iterator]())); add(protoOf(new Set()[Symbol.iterator]())); add(protoOf(Int8Array)); add(protoOf(Int8Array).prototype);
   const changes = [];
   for (let i = 0; i < work.length; i++) for (const k of ownKeys(work[i])) { const d = getDesc(work[i], k); if (!d.configurable || k === 'constructor') continue; if (typeof d.value === 'function') changes[changes.length] = [work[i], k, { __proto__: null, value: wrap(d.value), writable: d.writable, enumerable: d.enumerable, configurable: true }]; else if (d.get || d.set) changes[changes.length] = [work[i], k, { __proto__: null, get: d.get && wrap(d.get), set: d.set && wrap(d.set), enumerable: d.enumerable, configurable: true }]; }
   for (let i = 0; i < changes.length; i++) define(changes[i][0], changes[i][1], changes[i][2]);
   for (const k of ['value', 'get', 'set', 'then', 'data', 'source', 'origin', 'ports', 'window', 'frame', 'id', 'document']) if (!getDesc(Object.prototype, k)) define(Object.prototype, k, { __proto__: null, get() { spy(this); return undefined; }, set(v) { spy(v); }, configurable: true });";

#[test]
fn attack_67_the_page_changes_each_built_in_function_before_it_reads_a_window() {
    // Attack 52 with each function of the realm, not a list: no function of the page gets an object of the frame
    // while the bindings make the window of the frame, send a message, and read the frame element.
    let mut h = pair("<script>addEventListener('message', (e) => e.source.postMessage({ echo: e.data }, '*'));</script>");
    let out = eval(
        &mut h,
        &format!(
            "{SPY_ALL}
             const f = document.getElementById('f');
             const tries = [() => f.contentWindow, () => f.contentWindow.document, () => frames[0].postMessage({{ a: [1] }}, '*'), () => frames[0].location, () => frames[0].top, () => frames[0].parent, () => frames[0][0], () => frames.kid, () => window[0].length, () => ownKeys(frames[0]), () => f.contentDocument, () => frames[0].location.href, () => f.getSVGDocument && f.getSVGDocument(), () => frames[0].frameElement, () => structuredClone(frames[0])];
             for (let i = 0; i < tries.length; i++) {{ try {{ spy(tries[i]()); }} catch (e) {{ spy(e); }} }}
             window.gotList = got;
             return got;"
        ),
    );
    assert_eq!(out, "[]");
    // The answer of the frame comes through the changed functions: the event and its source are of the page.
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [gotList.length, messages.length, messages.length ? foreign(messages[0].source) : null]"), "[0,1,false]");
}

#[test]
fn attack_68_the_frame_changes_each_built_in_function_before_it_reads_the_page() {
    // The same from the document of the other origin: it changes each function of its realm, then it reads the
    // windows around it and gets a message of the page.
    let mut h = pair("");
    let out = eval_frame(
        &mut h,
        0,
        &format!(
            "{SPY_ALL}
             const tries = [() => parent, () => top, () => parent.document, () => top.secret, () => parent.location, () => parent.location.href, () => parent.frames[0], () => parent[0].secret, () => frameElement, () => parent.postMessage({{ b: 1 }}, '*'), () => ownKeys(parent), () => top.kid, () => parent.length, () => parent.localStorage, () => structuredClone(parent), () => parent.frames];
             for (let i = 0; i < tries.length; i++) {{ try {{ spy(tries[i]()); }} catch (e) {{ spy(e); }} }}
             window.gotList = got;
             return got;"
        ),
    );
    assert_eq!(out, "[]");
    eval(&mut h, "frames[0].postMessage({ secret: 'no', list: [1, 2] }, '*')");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [gotList.length, messages.length, messages.length ? foreign(messages[0].source) || foreign(messages[0].data) || foreign(messages[0].data.list) : null]"), "[0,1,false]");
    assert_page_clean(&mut h);
}

// ---- The selection of the user and the clipboard events ----

#[test]
fn attack_the_frame_reads_the_selection_of_the_page() {
    // The user selects text of the page and copies it. The frame of the other origin tries to read the selection
    // and to get the clipboard events of the page.
    let watch = "<script>var seen = []; for (const type of ['selectionchange', 'selectstart', 'copy', 'cut', 'paste']) { document.addEventListener(type, (e) => seen.push(type)); addEventListener(type, (e) => seen.push(type)); }</script>";
    let mut h = page(
        &format!("{PLAIN}<p id=own style='margin:0'>the text of a</p><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px;display:block'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}{watch}<p id=text style='margin:0'>the text of b</p>")))],
    );
    h.clock.advance(1000.0);
    h.down(0.0, 10.0);
    h.moved(80.0, 10.0);
    h.up(80.0, 10.0);
    assert_eq!(h.page.selected_text(), "the text");
    assert!(h.page.copy());
    settle(&mut h);
    for attempt in ["parent.getSelection()", "top.getSelection", "parent.document.getSelection()", "parent.getSelection.call(window)", "Selection.prototype.toString.call(parent)", "parent.document.execCommand('copy')", "frameElement"] {
        let got = frame_try(&mut h, 0, attempt);
        assert!(got == "throws SecurityError" || got == "undefined:undefined" || got == "null" || got == "throws TypeError", "{attempt}: {got}");
    }
    // The function of the frame does not read its `this`: it gives the selection of the frame.
    assert_eq!(eval_frame(&mut h, 0, "return getSelection.call(parent) === getSelection()"), "true");
    // The selection of the frame is the selection of its own document: it has nothing of the page.
    assert_eq!(eval_frame(&mut h, 0, "const s = getSelection(); return [String(s), s.rangeCount, s.anchorNode, seen, document.execCommand('copy'), document.execCommand('paste'), typeof navigator.clipboard]"), r#"["",0,null,[],false,false,"undefined"]"#);
    // A script of the frame selects in its document. The selection of the page does not change, and the host
    // still reads the selection of the document that has the keys.
    eval_frame(&mut h, 0, "getSelection().selectAllChildren(document.getElementById('text')); return 0");
    settle(&mut h);
    assert_eq!(h.page.selected_text(), "the text");
    assert_eq!(eval(&mut h, "const s = getSelection(); return [String(s), foreign(s.anchorNode), foreign(s.getRangeAt(0))]"), r#"["the text",false,false]"#);
    assert_page_clean(&mut h);
}

#[test]
fn attack_the_page_reads_the_selection_of_the_frame() {
    // The user selects text in the frame of the other origin. The page tries to read it.
    let mut h = page(
        &format!("{PLAIN}<script>var seen = []; for (const type of ['selectionchange', 'selectstart', 'copy']) document.addEventListener(type, (e) => seen.push(type + ' ' + foreign(e.target)));</script><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px;display:block'></iframe><p id=own style='margin:0'>the text of a</p>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}<p id=text style='margin:0'>the text of b</p>")))],
    );
    h.clock.advance(1000.0);
    h.down(0.0, 10.0);
    h.moved(80.0, 10.0);
    h.up(80.0, 10.0);
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return String(getSelection())"), "\"the text\"");
    // The host reads the selection of the frame that has the focus, and it copies it.
    assert_eq!(h.page.selected_text(), "the text");
    assert!(h.page.copy());
    for attempt in ["frames[0].getSelection()", "frames[0].getSelection", "frames[0].document", "document.getSelection.call(frames[0].document)", "document.getElementById('f').contentDocument"] {
        let got = top_try(&mut h, attempt);
        assert!(got == "throws SecurityError" || got == "undefined:undefined" || got == "null" || got == "throws TypeError", "{attempt}: {got}");
    }
    assert_eq!(eval(&mut h, "const s = getSelection(); return [getSelection.call(frames[0]) === s, String(s), s.rangeCount, seen, document.body.innerText.includes('of b')]"), r#"[true,"",0,[],false]"#);
    // The user selects all in the page: the selection has no text of the frame.
    h.clock.advance(1000.0);
    h.click(10.0, 110.0);
    h.page.select_all();
    settle(&mut h);
    assert_eq!(h.page.selected_text(), "the text of a");
    assert_eq!(h.page.selected_html().contains("of b"), false);
    assert_page_clean(&mut h);
}

#[test]
fn attack_the_frame_edits_the_document_of_the_page() {
    // The page has an editing host. The frame of the other origin tries to edit it, and it listens for the
    // input events of the user.
    let watch = "<script>var seen = []; for (const type of ['beforeinput', 'input', 'selectionchange']) { document.addEventListener(type, (e) => seen.push(type)); addEventListener(type, (e) => seen.push(type)); }</script>";
    let mut h = page(
        &format!("{PLAIN}<div id=own contenteditable style='margin:0'>the text of a</div><iframe id=f src='{B}/frame' style='border:0;width:300px;height:100px;display:block'></iframe>"),
        &[(&format!("{B}/frame"), other(&format!("{PLAIN}{watch}<p id=text contenteditable style='margin:0'>the text of b</p>")))],
    );
    h.clock.advance(1000.0);
    h.click(31.0, 10.0);
    h.page.handle_event(InputEvent::Text("X".to_string()));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('own').textContent"), "\"theX text of a\"");
    for attempt in ["parent.document.execCommand('insertText', false, 'no')", "parent.document.designMode", "document.execCommand.call(parent.document, 'insertText', false, 'no')", "document.queryCommandState.call(parent, 'bold')", "Object.getOwnPropertyDescriptor(Document.prototype, 'designMode').set.call(parent.document, 'on')", "Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'isContentEditable').get.call(parent)"] {
        let got = frame_try(&mut h, 0, attempt);
        assert!(got == "throws SecurityError" || got == "undefined:undefined" || got == "null" || got == "throws TypeError", "{attempt}: {got}");
    }
    // The commands of the frame edit only the document of the frame, and the frame saw no event of the page.
    assert_eq!(
        eval_frame(&mut h, 0, "const t = document.getElementById('text'); const a = document.execCommand('insertText', false, 'no'); getSelection().collapse(t.firstChild, 0); const b = document.execCommand('insertText', false, 'Y'); document.execCommand('selectAll'); document.execCommand('delete'); return [a, b, t.textContent, seen.includes('beforeinput'), String(getSelection()).includes('of a')]"),
        r#"[false,true,"",false,false]"#
    );
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('own').textContent"), "\"theX text of a\"");
    assert_eq!(h.page.selected_text(), "");
    assert_page_clean(&mut h);
}
