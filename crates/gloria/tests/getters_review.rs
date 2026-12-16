//! Attack tests of an independent review of the getters of the start: the bindings read the state of a node and
//! of a binding object without a public member that a script can give the object as an own property
//! (docs/browser-design.md, section 9, "The bindings are trusted code").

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

fn page() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><head></head><body><p id=x>t</p></body>"));
    h.net.respond("POST", &format!("{A}/post"), ScriptedResponse::new(200, "text/plain", b"posted"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

/// A definition of an item of a collection or of a name of `dataset` goes to the setter of the host. Before the
/// fix, the engine changed a property that is not in the shape, and the host process stopped with a panic.
#[test]
fn a_definition_of_an_item_of_a_collection_does_not_stop_the_host() {
    let mut h = page();
    let code = "const p = document.createElement('p'); p.append('a', 'b'); const e = document.createElement('div'); e.dataset.a = '1';
        const out = [Reflect.defineProperty(p.childNodes, '0', { value: 1 }), Reflect.defineProperty(p.childNodes, '1', { get() { return 1; } }),
            Reflect.defineProperty(e.dataset, 'a', { value: '2' }), e.getAttribute('data-a'), Reflect.defineProperty(e.dataset, 'a', { get() { return 1; } })];
        e.classList.add('c');
        out.push(Reflect.defineProperty(e.classList, '0', { value: 'x' }));
        try { Object.freeze(p.childNodes); out.push('frozen'); } catch (err) { out.push(err.name); }
        out.push(p.childNodes[0].data, e.dataset.a, e.className); out.join()";
    assert_eq!(eval(&mut h, code), "false,false,true,2,false,false,TypeError,a,2,c");
}

/// The list of the children of a node is the same object at each read, so a script can give it an own `length`
/// and an own item after its end. Before the fix, `Range`, `Selection`, and `isEqualNode` read them: a function
/// of the script ran in the algorithm, and it gave a false node.
#[test]
fn a_range_reads_the_children_without_the_members_of_the_list() {
    let mut h = page();
    let code = "let hit = 0; const p = document.createElement('p'); document.body.append(p);
        Object.defineProperty(p.childNodes, '1', { get() { hit++; return document.body; } });
        Object.defineProperty(p.childNodes, 'length', { get() { hit++; return 9; } });
        p.append('ab', 'cd');
        const r = new Range(); r.setStart(p, 1); r.insertNode(document.createElement('i'));
        const s = new Range(); s.selectNodeContents(p); const copy = s.cloneContents();
        getSelection().selectAllChildren(p); const text = getSelection().toString(); getSelection().removeAllRanges();
        const q = p.cloneNode(true);
        [hit, p.innerHTML, copy.childNodes.length, text, p.isEqualNode(q), q.isEqualNode(p), s.extractContents().childNodes.length, p.innerHTML].join()";
    assert_eq!(eval(&mut h, code), "0,ab<i></i>cd,3,abcd,true,true,3,");
}

/// HTML Standard, `requestSubmit`: a submitter that is not a submit button is a TypeError, and a submit button of
/// another form is a NotFoundError. Before the fix, a text field and a button of the type `button` submitted the
/// form, and the attributes `formaction` and `formmethod` of such an element went to the request.
#[test]
fn request_submit_accepts_only_a_submit_button_of_the_form() {
    let mut h = page();
    let code = "const f = document.createElement('form');
        f.innerHTML = '<input name=a><input type=submit><button type=button>b</button><button type=reset>r</button><button>s</button><button type=SUBMIT>t</button><fieldset></fieldset><output></output><input type=image>';
        document.body.append(f); globalThis.submits = 0; f.onsubmit = (e) => { submits++; e.preventDefault(); };
        const g = document.createElement('form'); g.innerHTML = '<button>x</button>';
        const out = [];
        for (const c of [...f.children, g.firstChild, 5, {}, document.createTextNode('t')]) { try { f.requestSubmit(c); out.push('ok'); } catch (e) { out.push(e.name); } }
        try { HTMLFormElement.prototype.requestSubmit.call(g.firstChild, null); } catch (e) { out.push(e.name); }
        Object.defineProperty(f.children[0], 'type', { value: 'submit' });
        try { f.requestSubmit(f.children[0]); out.push('ok'); } catch (e) { out.push(e.name); }
        out.join()";
    assert_eq!(eval(&mut h, code), "TypeError,ok,TypeError,TypeError,ok,ok,TypeError,TypeError,ok,NotFoundError,TypeError,TypeError,TypeError,TypeError,TypeError");
    assert_eq!(eval(&mut h, "String(submits)"), "4");
}

/// The other reads of a public member: `XMLHttpRequest.send` with a document, the title of a style sheet, and the
/// text of a text node in the console log. A script can give the object its own member.
#[test]
fn the_other_bindings_read_no_member_of_a_script() {
    let mut h = page();
    let code = "globalThis.hit = 0; const spy = { get() { hit++; return null; }, configurable: true };
        const d = document.implementation.createHTMLDocument('t'); Object.defineProperty(d, 'documentElement', spy);
        const x = new XMLHttpRequest(); x.open('POST', '/post'); x.send(d);
        const st = document.createElement('style'); st.title = 'T'; document.head.append(st); st.getAttribute = () => { hit++; return 'no'; };
        const title = document.styleSheets[0].title;
        const t = document.createTextNode('a'); Object.defineProperty(t, 'data', spy); console.log(t);
        hit + ' ' + title";
    assert_eq!(eval(&mut h, code), "0 T");
}

/// A method of a binding object that a script holds read a public member of `this`: `which` and `charCode` of a
/// keyboard event, `toString` of a token list and of `location`, `documentURI`, the default `toJSON` of the
/// geometry objects and of a performance entry, and `scaleSelf` of a matrix. Web IDL says that the default
/// `toJSON` uses the getters of the interface.
#[test]
fn a_method_of_a_binding_object_reads_no_own_member_of_this() {
    let mut h = page();
    let code = "globalThis.hit = 0; const spy = (v) => ({ get() { hit++; return v; }, configurable: true });
        const own = (o, names) => { for (const n of names) Object.defineProperty(o, n, spy('no')); return o; };
        const k = own(new KeyboardEvent('keypress', { key: 'a' }), ['keyCode', 'type']);
        const tokens = own(document.body.classList, ['value']); document.body.className = 'x y';
        const d = own(document.implementation.createHTMLDocument('t'), ['URL']);
        const r = own(new DOMRect(1, 2, 3, 4), ['x', 'y', 'width', 'height', 'top', 'right', 'bottom', 'left']);
        const p = own(new DOMPoint(1, 2), ['x', 'y', 'z', 'w']);
        const m = own(new DOMMatrix(), ['translateSelf', 'scaleSelf', 'a', 'm11', 'is2D', 'isIdentity']);
        m.scale3dSelf(2);
        const mark = own(performance.mark('m'), ['name', 'entryType', 'startTime', 'duration', 'detail']);
        const out = [k.which, k.charCode, String(tokens), d.documentURI === Object.getOwnPropertyDescriptor(Document.prototype, 'URL').get.call(d), JSON.stringify(r), JSON.stringify(p), JSON.stringify(m).length > 100, JSON.parse(JSON.stringify(m)).m11, JSON.stringify(mark).includes('\"name\":\"m\"')];
        hit + ' ' + out.join()";
    assert_eq!(eval(&mut h, code), r#"0 0,0,x y,true,{"x":1,"y":2,"width":3,"height":4,"top":2,"right":4,"bottom":6,"left":1},{"x":1,"y":2,"z":0,"w":1},true,2,true"#);
    let code = "globalThis.hit = 0; try { Object.defineProperty(location, 'href', { get() { hit++; return 'no'; } }); hit = 9; } catch (e) {} hit + ' ' + String(location) + ' ' + hit";
    assert_eq!(eval(&mut h, code), "0 http://a.test/ 0");
}

/// The performance timeline holds the entries that a script holds. Before the fix, `getEntriesByName`,
/// `measure`, `clearMarks`, and the observers read `name`, `entryType`, and `startTime` of the entries, and the
/// delivery to an observer called its `takeRecords`.
#[test]
fn the_performance_timeline_reads_the_entries_from_their_private_names() {
    let mut h = page();
    let code = "globalThis.hit = 0; globalThis.seen = ''; const spy = (v) => ({ get() { hit++; return v; }, configurable: true });
        const a = performance.mark('a', { startTime: 5 }); const b = performance.mark('b', { startTime: 9 });
        for (const n of ['name', 'entryType', 'startTime']) { Object.defineProperty(a, n, spy(n === 'startTime' ? 100 : 'x')); Object.defineProperty(b, n, spy(n === 'startTime' ? 0 : 'a')); }
        const o = new PerformanceObserver((list) => { seen += list.getEntries().length + list.getEntriesByName('c').length; });
        o.takeRecords = () => { hit++; return []; };
        o.observe({ type: 'mark' });
        performance.mark('c');
        const m = performance.measure('m', 'a', 'b');
        const out = [performance.getEntriesByName('a').length, performance.getEntriesByType('mark').length, Object.getOwnPropertyDescriptor(PerformanceEntry.prototype, 'duration').get.call(m)];
        performance.clearMarks('a');
        out.push(performance.getEntriesByType('mark').length); hit + ' ' + out.join()";
    assert_eq!(eval(&mut h, code), "0 1,3,4,2");
    assert_eq!(eval(&mut h, "seen + ' ' + hit"), "2 0");
}

/// A buffer source of a script: a script can give a typed array or a DataView its own `buffer`, `byteOffset`,
/// `byteLength`, `length`, or `set`, and a buffer its own `slice`. Before the fix, the copy of the bytes, the
/// digest, `getRandomValues`, `encodeInto`, the `ImageData` constructor, the compression streams, and
/// `structuredClone` read these members, and an object with the prototype of a typed array passed the check.
#[test]
fn a_buffer_source_is_read_with_the_getters_of_the_start() {
    let mut h = page();
    let code = "globalThis.hit = 0; const spy = (v) => ({ get() { hit++; return v; }, configurable: true });
        const view = (v) => { for (const n of ['buffer', 'byteOffset', 'byteLength', 'length']) Object.defineProperty(v, n, spy(n === 'buffer' ? new ArrayBuffer(64) : 1)); v.set = () => { hit++; }; v.slice = () => { hit++; return new ArrayBuffer(1); }; return v; };
        const a = view(new Uint8Array([104, 105])), b = view(new DataView(new Uint8Array([33]).buffer)), c = new Uint8Array([1, 2]).buffer; c.slice = () => { hit++; return new ArrayBuffer(9); };
        const out = [];
        out.push(new TextDecoder().decode(a) + new TextDecoder().decode(b), new Blob([a, b, c]).size);
        const into = view(new Uint8Array(3)); out.push(new TextEncoder().encodeInto('xyz!', into).written, into.join(''));
        const r = view(new Uint32Array(2)); crypto.getRandomValues(r);
        try { crypto.getRandomValues(Object.create(Uint8Array.prototype)); } catch (e) { out.push(e.name); }
        try { new ImageData(Object.create(Uint8ClampedArray.prototype), 1); } catch (e) { out.push(e.name); }
        out.push(new ImageData(view(new Uint8ClampedArray(8)), 1).height);
        try { new TextEncoder().encodeInto('a', Object.create(Uint8Array.prototype)); } catch (e) { out.push(e.name); }
        const cl = structuredClone(view(new Int16Array([1, 2, 3])));
        out.push(cl.constructor.name + cl.length);
        crypto.subtle.digest('SHA-256', a).then((d) => { globalThis.dig = d.byteLength; });
        hit + ' ' + out.join()";
    assert_eq!(eval(&mut h, code), "0 hi!,5,3,120121122,TypeError,TypeError,2,TypeError,Int16Array3");
    assert_eq!(eval(&mut h, "String(globalThis.dig) + ' ' + hit"), "32 0");
}

/// A brand check of a signal and of a path. `instanceof` reads the prototype chain: a proxy runs a function of
/// the script in the check, and an object with the prototype of the interface passes it. Before the fix, a
/// false signal in `pipeTo` passed the check, the pipe locked the two streams, and then the pipe threw: the
/// streams stayed locked.
#[test]
fn a_signal_and_a_path_have_a_brand_check() {
    let mut h = page();
    let code = "globalThis.hit = 0; const out = [];
        const trap = (proto) => new Proxy({}, { getPrototypeOf() { hit++; return proto; } });
        const rs = new ReadableStream(), ws = new WritableStream();
        rs.pipeTo(ws, { signal: Object.create(AbortSignal.prototype) }).catch((e) => { globalThis.piped = e.name + rs.locked + ws.locked; });
        try { rs.pipeThrough({ readable: new ReadableStream(), writable: new WritableStream() }, { signal: trap(AbortSignal.prototype) }); } catch (e) { out.push(e.name); }
        for (const signal of [Object.create(AbortSignal.prototype), trap(AbortSignal.prototype)]) { try { new Request('/r', { signal }); out.push('ok'); } catch (e) { out.push(e.name); } }
        const p = new Path2D();
        for (const q of [Object.create(Path2D.prototype), trap(Path2D.prototype)]) { try { p.addPath(q, { get a() { hit++; return 1; } }); out.push('ok'); } catch (e) { out.push(e.name); } }
        out.push(rs.locked); hit + ' ' + out.join()";
    assert_eq!(eval(&mut h, code), "0 TypeError,TypeError,TypeError,TypeError,TypeError,false");
    assert_eq!(eval(&mut h, "piped"), "TypeErrorfalsefalse");
}

/// A callback of a script with its own `call` and `apply`. Web IDL calls the function itself. Before the fix,
/// the bindings called `callback.call(...)`: the own member of the script ran in the place of the callback.
#[test]
fn a_callback_is_called_without_its_own_call_member() {
    let mut h = page();
    let code = "globalThis.hit = 0; globalThis.got = [];
        const cb = (name) => { const f = function (...a) { got.push(name + ':' + (this === globalThis ? 'w' : typeof this) + a.length); }; f.call = f.apply = () => { hit++; }; return f; };
        const p = document.createElement('p'); p.append('a', 'b');
        p.childNodes.forEach(cb('list'));
        new Headers([['a', '1']]).forEach(cb('headers'));
        new URLSearchParams('a=1').forEach(cb('params'));
        const fd = new FormData(); fd.append('a', '1'); fd.forEach(cb('form'));
        new MutationObserver(cb('mutation')).observe(p, { attributes: true }); p.title = 't';
        new ResizeObserver(cb('resize')).observe(document.body);
        new PerformanceObserver(cb('performance')).observe({ type: 'mark' }); performance.mark('m');
        requestAnimationFrame(cb('frame'));
        requestIdleCallback(cb('idle'));
        setTimeout(cb('timeout'), 0, 'x');
        const cv = document.createElement('canvas'); cv.width = cv.height = 1; cv.toBlob(cb('blob'));
        new ReadableStream({ start: cb('rs-start'), pull: cb('rs-pull') });
        new WritableStream({ start: cb('ws-start') });
        new TransformStream({ start: cb('ts-start') });
        const it = { [Symbol.iterator]: cb('from') };
        try { ReadableStream.from(it); } catch (e) { got.push('from ' + e.name); }
        0";
    eval(&mut h, code);
    let out = eval(&mut h, "hit + ' ' + got.sort().join()");
    assert_eq!(out, "0 blob:w1,form:w3,frame:w1,from TypeError,from:object0,headers:w3,idle:w1,list:w3,list:w3,mutation:object2,params:w3,performance:object2,resize:object2,rs-pull:object1,rs-start:object1,timeout:w1,ts-start:object1,ws-start:object1");
}

/// HTML Standard: `type` is an enumerated attribute. The match is ASCII case-insensitive, and the value is not
/// trimmed: `" reset "` is not a known type of a button (a submit button), and `" submit"` is not a known type of
/// an input (a text field). Before the fix, Rust trimmed the value and the `type` getter did not: a click reset
/// the form with the first button, and it submitted the form with the input, but `requestSubmit` disagreed.
/// The getter used `toLowerCase`, so the Kelvin sign made `checkbox`.
#[test]
fn the_type_of_a_button_and_of_an_input_is_not_trimmed() {
    let mut h = page();
    let code = "globalThis.log = []; const out = [];
        const f = document.createElement('form');
        f.innerHTML = '<button type=\" reset \">b</button><input type=\" submit\" name=s><input type=\"chec\\u212Abox\"><button type=RESET>r</button>';
        document.body.append(f);
        f.onsubmit = (e) => { log.push('submit ' + (e.submitter ? e.submitter.localName : null)); e.preventDefault(); };
        f.onreset = () => { log.push('reset'); };
        const [b, i, c, r] = f.children;
        out.push(b.type, i.type, c.type, r.type);
        b.click(); i.click(); c.click(); out.push(c.checked); r.click();
        try { f.requestSubmit(b); } catch (e) { out.push(e.name); }
        try { f.requestSubmit(i); } catch (e) { out.push(e.name); }
        out.join()";
    assert_eq!(eval(&mut h, code), "submit,text,text,reset,false,TypeError");
    assert_eq!(eval(&mut h, "log.sort().join()"), "reset,submit button,submit button");
}

/// The names of `createEvent` and the positions of `insertAdjacentHTML` are ASCII case-insensitive (DOM 4.5, 4.9):
/// `toLowerCase` maps the Kelvin sign to `k`, so a name with it matched before.
#[test]
fn the_names_of_create_event_are_ascii_case_insensitive() {
    let mut h = page();
    let code = "const out = [];
        out.push(document.createEvent('KEYBOARDEVENT').constructor.name);
        try { document.createEvent('\\u212AeyboardEvent'); out.push('made'); } catch (e) { out.push(e.name); }
        const d = document.createElement('div'); document.body.append(d);
        d.insertAdjacentHTML('BeforeEnd', '<i></i>'); out.push(d.firstChild.localName);
        out.join()";
    assert_eq!(eval(&mut h, code), "KeyboardEvent,NotSupportedError,i");
}
