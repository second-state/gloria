//! Attack tests of the conversion operations (js/convert.rs; docs/browser-design.md, section 9, "The bindings are
//! trusted code", "The conversions of a value of a script"). A conversion runs code of the script in the middle
//! of a function of the bindings: a `toString`, a `valueOf`, a getter, an iterator. That code can change the
//! tree, remove the node, replace the built-in functions, and throw. Each test states the safe behavior.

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

/// The bindings work as before after the attacks: a page that a script builds, a request, a clone, and a
/// message. `spy` counts the calls of the functions that the attacks put in place of built-in functions.
const STILL_WORKS: &str = "(async () => { const h = new Headers({ a: 'b' }); const r = await fetch('/data'); const t = await r.text(); document.body.append('x', document.createElement('i')); const c = structuredClone({ list: [1, 2] }); const m = new MessageChannel(); const got = new Promise((resolve) => { m.port1.onmessage = (e) => resolve(e.data.n); }); m.port2.postMessage({ n: 3 }); globalThis.worked = h.get('a') + t + c.list.length + (await got); })(); 0";

fn still_works(h: &mut Harness) {
    eval(h, STILL_WORKS);
    assert_eq!(eval(h, "String(globalThis.worked) + ' ' + String(globalThis.spied || 0)"), "bthe data23 0");
}

/// A `toString` of an argument removes the node and empties the document. The functions of the tree convert
/// each argument before the first change, and they work on the tree that the callback left.
#[test]
fn a_conversion_that_changes_the_tree_does_not_break_a_function_of_the_tree() {
    let mut h = page("<div id=d><p id=p>P</p><b id=b>B</b></div>");
    // `append` converts the text before it inserts: the node `b` and the text go into `p`, which is not in the
    // document now.
    assert_eq!(
        eval(&mut h, "(() => { const p = document.getElementById('p'), b = document.getElementById('b'); p.append(b, { toString() { p.remove(); document.body.textContent = ''; return 'x'; } }); return p.textContent + ' ' + p.isConnected + ' ' + document.body.childNodes.length; })()"),
        "PBx false 0"
    );
    // `replaceChildren` with a node that the callback moved.
    assert_eq!(
        eval(&mut h, "(() => { const d = document.createElement('div'), a = document.createElement('a'); a.textContent = 'A'; d.append('old', a); d.replaceChildren(a, { toString() { a.remove(); d.append('late'); return 't'; } }); return d.textContent + ' ' + d.childNodes.length; })()"),
        "At 2"
    );
    // `before` of a node that the callback removed from its parent: the node has no parent, and nothing happens.
    assert_eq!(
        eval(&mut h, "(() => { const d = document.createElement('div'), x = d.appendChild(document.createElement('x')); x.before({ toString() { x.remove(); return 'y'; } }); return d.childNodes.length + ' ' + (x.parentNode === null); })()"),
        "0 true"
    );
    // `insertAdjacentText` with a position that removes the element.
    assert_eq!(
        eval(&mut h, "(() => { const d = document.createElement('div'), e = d.appendChild(document.createElement('e')); const r = e.insertAdjacentText({ toString() { e.remove(); return 'beforebegin'; } }, 't'); return String(r) + ' ' + d.childNodes.length; })()"),
        "undefined 0"
    );
    // `replaceData` and `splitText` with a number whose `valueOf` changes the text node.
    assert_eq!(
        eval(&mut h, "(() => { const t = document.createTextNode('abc'); t.replaceData(0, { valueOf() { t.data = ''; return 1; } }, 'z'); const u = document.createElement('p').appendChild(document.createTextNode('ab')); const v = u.splitText({ valueOf() { u.remove(); return 1; } }); return t.data + ' ' + u.data + v.data + ' ' + (u.parentNode === null); })()"),
        "z ab true"
    );
    // The members of the options of `observe` remove the target.
    assert_eq!(
        eval(&mut h, "(() => { const p = document.createElement('p'), d = p.appendChild(document.createElement('div')); const m = new MutationObserver(() => {}); m.observe(d, { get childList() { d.remove(); return true; } }); d.append('x'); return m.takeRecords().length + ' ' + (d.parentNode === null); })()"),
        "1 true"
    );
    still_works(&mut h);
}

/// The `acceptNode` of a filter changes the tree under the walker. The walker stops, and the tree is valid.
#[test]
fn a_filter_that_changes_the_tree_does_not_break_a_walker() {
    let mut h = page("<div id=d><i>1</i><i>2</i><i>3</i></div>");
    assert_eq!(
        eval(&mut h, "(() => { const d = document.getElementById('d'); let n = 0; const filter = { acceptNode(node) { n++; if (n < 50 && node !== d) { node.remove(); d.append(document.createElement('u')); } return 1; } }; const w = document.createTreeWalker(d, 1, filter); let steps = 0; while (w.nextNode() && steps < 100) steps++; const it = document.createNodeIterator(d, 1, filter); while (it.nextNode() && steps < 200) steps++; return (steps < 200) + ' ' + d.isConnected + ' ' + (d.childNodes.length > 0); })()"),
        "true true true"
    );
    still_works(&mut h);
}

/// A getter of a dictionary and an iterator of a sequence replace the built-in functions in the middle of a
/// conversion. The bindings after the conversion use the functions of the start.
#[test]
fn a_conversion_that_replaces_the_built_in_functions_does_not_reach_the_bindings() {
    let mut h = page("");
    let replace = "globalThis.spied = 0; const spy = function () { spied++; return 0; }; for (const p of [Array.prototype, Map.prototype, Set.prototype, Promise.prototype, Object.prototype, String.prototype, Function.prototype]) for (const k of ['push', 'set', 'get', 'add', 'then', 'toString', 'slice', 'call', 'apply', 'join', 'map', 'has']) if (k in p) p[k] = spy; Array.prototype[Symbol.iterator] = spy;";
    let attack = format!("globalThis.out = []; const params = new URLSearchParams({{ get a() {{ {replace} return 'v'; }} }}); out[out.length] = params.get('a'); 0");
    assert_eq!(eval(&mut h, &attack), "0");
    assert_eq!(eval(&mut h, "out[0]"), "v");
    let mut h = page("");
    let attack = format!("globalThis.out = []; let i = 0; const parts = {{ [Symbol.iterator]() {{ return {{ next() {{ if (i === 1) {{ {replace} }} return i < 3 ? {{ done: false, value: 'p' + i++ }} : {{ done: true }}; }} }}; }} }}; out[out.length] = new Blob(parts).size; 0");
    assert_eq!(eval(&mut h, &attack), "0");
    assert_eq!(eval(&mut h, "out[0]"), "6");
    // The functions of the script stay for the script: the bindings did not undo the change.
    assert_eq!(eval(&mut h, "spied = 0; [].push(1); spied"), "1");
    eval(&mut h, "spied = 0; 0");
    still_works(&mut h);
}

/// A conversion throws. The function of the bindings ends with the error before it changes its state, an
/// iterator gets its `return` call, and the next call works.
#[test]
fn a_conversion_that_throws_leaves_the_bindings_in_their_state() {
    let mut h = page("");
    assert_eq!(eval(&mut h, "(() => { try { new Headers({ get a() { throw new Error('mine'); } }); } catch (e) { return e.message; } })()"), "mine");
    assert_eq!(eval(&mut h, "new Headers({ a: 'b' }).get('a')"), "b");
    // `append` converts all arguments before it inserts the first one.
    assert_eq!(
        eval(&mut h, "(() => { const d = document.createElement('div'); try { d.append(document.createElement('i'), 'a', { toString() { throw new Error('t'); } }); } catch (e) { return d.childNodes.length + ' ' + e.message; } })()"),
        "0 t"
    );
    // A symbol is not a string: the conversion of an element of a sequence throws, and the iterator closes.
    assert_eq!(
        eval(&mut h, "(() => { let closed = false; const list = { [Symbol.iterator]() { let i = 0; return { next() { return { done: false, value: i++ === 0 ? ['a', 'b'] : [Symbol('s'), 'c'] }; }, return() { closed = true; return {}; } }; } }; try { new Headers(list); } catch (e) { return e.name + ' ' + closed; } })()"),
        "TypeError true"
    );
    // A record with an enumerable symbol key throws.
    assert_eq!(eval(&mut h, "(() => { try { new URLSearchParams({ [Symbol('s')]: 'v' }); } catch (e) { return e.name; } })()"), "TypeError");
    // The `next` of an iterator throws in the middle of a sequence.
    assert_eq!(
        eval(&mut h, "(() => { let i = 0; const parts = { [Symbol.iterator]() { return { next() { if (i++ === 1) throw new Error('next'); return { done: false, value: 'p' }; } }; } }; try { new Blob(parts); } catch (e) { return e.message + ' ' + new Blob(['ok']).size; } })()"),
        "next 2"
    );
    still_works(&mut h);
}

/// A sequence without an end does not hold the page: the step budget of the task ends it, and the next task
/// works.
#[test]
fn a_sequence_without_an_end_ends_at_the_step_budget() {
    let mut h = page("");
    h.page.set_step_budget(2_000_000);
    let r = h.page.eval("new Blob({ [Symbol.iterator]() { return { next() { return { done: false, value: 'a' }; } }; } }); 'done'");
    assert!(r.is_err(), "{r:?}");
    settle(&mut h);
    still_works(&mut h);
}

/// A conversion calls back into the same function: the inner call ends first, as in a browser.
#[test]
fn a_conversion_that_calls_the_same_function_again_works() {
    let mut h = page("");
    assert_eq!(
        eval(&mut h, "(() => { const d = document.createElement('div'); d.append({ toString() { d.append('inner'); return 'outer'; } }); return d.textContent; })()"),
        "innerouter"
    );
    assert_eq!(
        eval(&mut h, "(() => { const p = new URLSearchParams(); p.append({ toString() { p.append('i', '1'); return 'o'; } }, '2'); return p.toString(); })()"),
        "i=1&o=2"
    );
    still_works(&mut h);
}

/// Web IDL converts each element of a sequence when the iterator gives it, and each argument before the steps
/// of the function. `L(log, values)` is an iterable that writes `next` to the log for each step, and `T(log,
/// text)` is a value whose `toString` writes `str`.
#[test]
fn each_conversion_runs_in_the_order_of_web_idl() {
    let mut h = page("<input id=i value=abcdef><p id=p>text</p>");
    eval(
        &mut h,
        "globalThis.L = (log, values) => ({ [Symbol.iterator]() { let i = 0; return { next() { log.push('next' + i); return i < values.length ? { done: false, value: values[i++] } : { done: true }; } }; } });
         globalThis.T = (log, text) => ({ toString() { log.push('str'); return text; }, valueOf() { log.push('num'); return 0.5; } });
         globalThis.order = (f) => { const log = []; try { f(log); } catch (e) { log.push(e.name); } return log.join(); }; 0",
    );
    let cases = [
        // An element of a sequence of a union or of an interface type is converted or checked at once.
        ("new File(L(log, [T(log, 'a'), T(log, 'b')]), 'n')", "next0,str,next1,str,next2"),
        ("new DOMMatrix(L(log, [T(log), 0, 0, 1, 0, 0]))", "next0,num,next1,next2,next3,next4,next5,next6"),
        ("new IntersectionObserver(() => {}, { threshold: L(log, [T(log), 1]) })", "next0,num,next1,next2"),
        ("new MessageEvent('m', { ports: L(log, [1, 2]) })", "next0,TypeError"),
        ("AbortSignal.any(L(log, [1, 2]))", "next0,TypeError"),
        ("document.adoptedStyleSheets = L(log, [1, 2])", "next0,TypeError"),
        ("structuredClone(0, { transfer: L(log, [1, 2]) })", "next0,TypeError"),
        // The arguments and the members before the steps.
        ("new Headers().append('bad name', T(log, 'v'))", "str,TypeError"),
        ("new ImageData(new Uint8ClampedArray(0), T(log))", "num,InvalidStateError"),
        ("document.createElement('div', { get is() { log.push('is'); return 'x'; } })", "is"),
        ("document.importNode(p, { get selfOnly() { log.push('selfOnly'); return true; } }).childNodes.length || log.push('shallow')", "selfOnly,shallow"),
        ("p.focus({ get preventScroll() { log.push('preventScroll'); } })", "preventScroll"),
        ("p.scrollIntoView({ get block() { log.push('block'); return 'center'; } })", "block"),
        ("p.scrollIntoView({ block: 'middle' })", "TypeError"),
        ("i.setSelectionRange(T(log), T(log), T(log, 'forward'))", "num,num,str"),
        ("getComputedStyle(p, T(log, '::before'))", "str"),
        ("getComputedStyle({}, T(log, '::before'))", "TypeError"),
        ("DOMMatrix.fromFloat32Array(new Float64Array(6))", "TypeError"),
        ("DOMMatrix.fromFloat64Array({ length: 6, __proto__: Float64Array.prototype })", "TypeError"),
        ("console.count(T(log, 'c')); console.timeLog(T(log, 'none'))", "str,str"),
    ];
    let mut fails = Vec::new();
    for (code, want) in cases {
        let got = eval(&mut h, &format!("order((log) => {{ const p = document.getElementById('p'), i = document.getElementById('i'); {code}; }})"));
        if got != want {
            fails.push(format!("{code}: {got} (want {want})"));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
    assert_eq!(eval(&mut h, "DOMMatrix.fromFloat64Array(new Float64Array([1, 0, 0, 1, 5, 6])).e"), "5");
    still_works(&mut h);
}

/// `postMessage` to a window of another origin: the getters of the message run before the check for a
/// detached buffer (StructuredSerializeWithTransfer). A getter that detaches a buffer of the list gives a
/// DataCloneError, and the message does not go.
#[test]
fn a_cross_origin_message_checks_the_buffers_after_the_serialization() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><iframe src='http://b.test/f'></iframe>"));
    h.net.respond("GET", "http://b.test/f", ScriptedResponse::html("<!doctype html><script>onmessage = (e) => { parent.postMessage('got', '*'); };</script>"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    let out = eval(
        &mut h,
        "(() => { const b = new ArrayBuffer(8); const message = { get x() { structuredClone(0, { transfer: [b] }); return 1; } };
           try { frames[0].postMessage(message, '*', [b]); return 'sent'; } catch (e) { return e.name; } })()",
    );
    assert_eq!(out, "DataCloneError");
    let out = eval(&mut h, "(() => { const fake = { [Symbol.toStringTag]: 'ArrayBuffer', detached: false, transfer() { globalThis.called = 1; } }; try { frames[0].postMessage(1, '*', [fake]); return 'sent'; } catch (e) { return e.name + ' ' + globalThis.called; } })()");
    assert_eq!(out, "DataCloneError undefined");
    assert_eq!(eval(&mut h, "(() => { const b = new ArrayBuffer(8); frames[0].postMessage({ b }, '*', [b]); return b.detached; })()"), "true");
}

/// The page makes the events of the user from a dictionary of Rust, and the constructors take its values
/// without a conversion (`fill` in `prelude.js`). A member that Rust does not give gets its default from the
/// bindings: a getter of the script on `Object.prototype` does not give the value, and it does not run.
#[test]
fn an_event_of_the_page_gets_its_defaults_from_the_bindings() {
    let mut h = page("<div id=d style='width:100px;height:100px'>D</div><input id=i>");
    eval(
        &mut h,
        "globalThis.got = []; globalThis.ran = 0;
for (const n of ['width', 'height', 'pressure', 'tiltX', 'tiltY', 'relatedTarget', 'movementX', 'movementY', 'view', 'detail', 'location', 'repeat', 'isComposing', 'deltaZ', 'data', 'shiftKey'])
  Object.defineProperty(Object.prototype, n, { get() { ran++; return 'script'; }, configurable: true });
const line = (e, names) => got.push(e.type + ' ' + e.constructor.name + ' ' + names.map((n) => String(e[n])).join(' '));
const d = document.getElementById('d'), i = document.getElementById('i');
const mouse = ['clientX', 'clientY', 'relatedTarget', 'movementX', 'view', 'detail', 'button', 'buttons', 'ctrlKey', 'composed', 'isTrusted'];
d.addEventListener('pointermove', (e) => line(e, [...mouse, 'pointerType', 'pointerId', 'isPrimary', 'width', 'height', 'pressure', 'tiltX']));
d.addEventListener('mousemove', (e) => line(e, mouse));
i.addEventListener('focus', (e) => line(e, ['relatedTarget', 'detail', 'view']));
i.addEventListener('keydown', (e) => line(e, ['key', 'code', 'location', 'repeat', 'isComposing', 'shiftKey', 'keyCode']));
0",
    );
    h.moved(50.0, 50.0);
    eval(&mut h, "document.getElementById('i').focus(); 0");
    h.key("a");
    assert_eq!(
        eval(&mut h, "got.join('\\n') + '\\nran ' + ran"),
        "pointermove PointerEvent 50 50 null 0 null 0 0 0 false true true mouse 1 true 1 1 0 0
mousemove MouseEvent 50 50 null 0 null 0 0 0 false true true
focus FocusEvent null 0 null
keydown KeyboardEvent a KeyA 0 false false false 65
ran 0"
    );
}
