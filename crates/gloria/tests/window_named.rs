//! Named access on the Window object (HTML Standard, section "Named access on the Window object";
//! docs/browser-design.md, section 12). The second part has the attack tests: a page must not give a name to the
//! bindings, and a document of another origin must not read a name. `frames_cross_origin.rs` has more of them.

mod common;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<script>function attempt(f) { try { const v = f(); return v === null ? 'null' : typeof v; } catch (e) { return 'throws ' + e.name; } }</script>";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn doc(body: &str) -> String {
    format!("<!doctype html><body>{TOOLS}{body}</body>")
}

/// A page at `http://a.test/` with the files of a test.
fn page(body: &str, files: &[(&str, &str)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(body)));
    for (url, body) in files {
        h.net.respond("GET", url, ScriptedResponse::html(&doc(body)));
    }
    h.page.navigate(&format!("{A}/"));
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

#[test]
fn an_id_gives_the_element() {
    let mut h = harness(&doc("<div id=box></div><p id='with space'></p><svg id=pic></svg><div id=''></div><div id=BOX title=upper></div>"));
    assert_eq!(
        eval(
            &mut h,
            "const b = document.getElementById('box');
             return [window.box === b, box === b, self['box'] === b, frames.box === b, 'box' in window, typeof box, window['with space'].tagName, typeof pic, BOX.title, '' in window, attempt(() => nothing), typeof nothing]"
        ),
        r#"[true,true,true,true,true,"object","P","undefined","upper",false,"throws ReferenceError","undefined"]"#
    );
}

#[test]
fn the_name_of_four_elements_gives_the_element() {
    let mut h = harness(&doc(
        "<form name=f1></form><img name=i1><embed name=e1><object name=o1></object><input name=in1><a name=a1></a><iframe id=fr></iframe><img name=''>",
    ));
    assert_eq!(
        eval(&mut h, "return [f1.tagName, i1.tagName, e1.tagName, o1.tagName, typeof in1, typeof a1, fr.tagName]"),
        r#"["FORM","IMG","EMBED","OBJECT","undefined","undefined","IFRAME"]"#
    );
}

#[test]
fn more_than_one_element_gives_a_live_collection() {
    let mut h = harness(&doc("<div id=dup></div><img name=dup><form id=dup name=dup></form><input name=dup>"));
    assert_eq!(
        eval(
            &mut h,
            "const c = dup, out = [c instanceof HTMLCollection, c.length, [...c].map((e) => e.tagName).join()];
             const p = document.body.appendChild(document.createElement('p')); p.id = 'dup';
             out.push(c.length, c[3] === p);
             while (c.length > 1) c[0].remove();
             out.push(dup === p, c.length);
             p.id = 'other';
             out.push(c.length, typeof dup, other === p);
             return out"
        ),
        r#"[true,3,"DIV,IMG,FORM",4,true,true,1,0,"undefined",true]"#
    );
}

#[test]
fn the_tree_decides_at_each_read() {
    let mut h = harness(&doc("<div id=host></div>"));
    assert_eq!(
        eval(
            &mut h,
            "const read = () => typeof made;
             const out = [read()];
             const e = document.createElement('i'); e.id = 'made';
             out.push(read());
             document.body.append(e); out.push(read());
             e.remove(); out.push(read());
             host.attachShadow({ mode: 'open' }).append(e); out.push(read());
             document.implementation.createHTMLDocument('').body.append(e); out.push(read());
             document.body.append(e); out.push(read());
             e.removeAttribute('id'); out.push(read());
             return out"
        ),
        r#"["undefined","undefined","object","undefined","undefined","undefined","object","undefined"]"#
    );
}

#[test]
fn a_variable_and_a_property_of_the_window_win() {
    let mut h = harness(&doc(
        "<div id=v></div><div id=fn></div><div id=lex></div><div id=set></div><div id=strict></div><div id=document></div><div id=name></div><div id=addEventListener></div><div id=toString></div><div id=fetch></div><div id=Array></div><div id=undefined></div>
         <script>var before = typeof v; var v; var after = typeof v; function fn() {} </script><script>let lex = 5;</script>",
    ));
    assert_eq!(
        eval(
            &mut h,
            "const out = [before, after, typeof fn, lex, window.lex.id];
             out.push(typeof set); set = 1; out.push(set, window.set, Object.hasOwn(window, 'set')); delete window.set; out.push(typeof set);
             (function () { 'use strict'; strict = 2; })(); out.push(strict);
             out.push(document.nodeType, typeof name, typeof addEventListener, typeof toString, typeof window.toString, typeof fetch, typeof Array, typeof undefined);
             return out"
        ),
        r#"["undefined","undefined","function",5,"lex","object",1,1,true,"object",2,9,"string","function","function","function","function","function","undefined"]"#
    );
}

#[test]
fn the_names_are_in_the_window_properties_object() {
    let mut h = harness(&doc("<div id=box></div><div id=document></div><div id=toString></div>"));
    assert_eq!(
        eval(
            &mut h,
            "const w = Object.getPrototypeOf(Window.prototype), d = Object.getOwnPropertyDescriptor(w, 'box');
             return [Object.getPrototypeOf(window) === Window.prototype, Object.getPrototypeOf(w) === EventTarget.prototype, Object.prototype.toString.call(w),
                     Object.hasOwn(window, 'box'), Object.hasOwn(w, 'box'), d.value === box, d.writable, d.enumerable, d.configurable,
                     Object.hasOwn(w, 'document'), Object.hasOwn(w, 'toString'), Object.keys(w).length, Reflect.ownKeys(w).length,
                     Reflect.defineProperty(w, 'box', { value: 1 }), Reflect.defineProperty(w, 'more', { value: 1 }), attempt(() => { 'use strict'; delete w.box; }), Reflect.deleteProperty(w, 'box'),
                     Reflect.setPrototypeOf(w, null), Reflect.set(w, 'more', 1), typeof w.more, typeof box, (() => { for (const k in window) if (k === 'box') return true; return false; })()]"
        ),
        r#"[true,true,"[object WindowProperties]",false,true,true,true,false,true,false,false,0,1,false,false,"throws TypeError",false,false,false,"undefined","object",false]"#
    );
}

#[test]
fn a_frame_wins_over_an_element() {
    let mut h = page(
        "<div id=kid title=element></div><iframe id=f name=kid src=/inner></iframe><iframe id=g name=kid src=/inner></iframe><iframe id=late name=first></iframe><b id=two></b><b id=two></b>
         <script>document.body.insertAdjacentHTML('beforeend', '<iframe name=now></iframe>'); var now1 = typeof now, now2 = now === document.querySelector('[name=now]').contentWindow;</script>",
        &[(&format!("{A}/inner"), "<p id=inside></p>")],
    );
    assert_eq!(
        eval(
            &mut h,
            "const f = document.getElementById('f'), out = [now1, now2, kid === f.contentWindow, window.kid === kid, frames.kid === kid, Object.hasOwn(window, 'kid'), kid.inside.tagName];
             f.name = 'renamed'; out.push(renamed === f.contentWindow, kid === g.contentWindow);
             g.remove(); out.push(kid.title);
             kid = 7; out.push(kid, window.kid); delete window.kid; out.push(kid.title);
             return out"
        ),
        r#"["object",true,true,true,true,false,"P",true,true,"element",7,7,"element"]"#
    );
    // A script of the same origin reads the names of the window around it: the objects of that document.
    assert_eq!(eval_frame(&mut h, 0, "return [parent.late.tagName, parent.late instanceof parent.HTMLIFrameElement, typeof late, parent.renamed === window, parent.first === parent.late.contentWindow, parent.two instanceof parent.HTMLCollection, parent.two.length]"), r#"["IFRAME",true,"undefined",true,true,true,2]"#);
}

#[test]
fn a_frame_in_a_shadow_tree_has_no_name_on_the_window() {
    let mut h = page("<div id=host></div><script>host.attachShadow({ mode: 'open' }).innerHTML = '<iframe name=hidden1></iframe><form name=hidden2></form>';</script>", &[]);
    assert_eq!(eval(&mut h, "return [window.length, typeof hidden1, typeof hidden2]"), r#"[1,"undefined","undefined"]"#);
}

// ---- The attack tests ----

/// The names that the bindings could read from the global object, and the members of the interfaces.
const CLOBBER: &str = "const names = new Set();
 for (let o of [window, Window.prototype, EventTarget.prototype, Object.prototype, Node.prototype, Element.prototype, HTMLElement.prototype, Document.prototype, Array.prototype, Promise.prototype, Promise, Symbol]) for (const k of Reflect.ownKeys(o)) if (typeof k === 'string') names.add(k);
 for (const k of ['S', '$', 'hooks', 'win', 'get', 'set', 'value', 'done', 'next', 'then', 'composed', 'bubbles', 'detail', 'signal', 'body', 'headers', 'handleEvent', 'isTrusted', 'name', 'id']) names.add(k);";

#[test]
fn attack_the_bindings_do_not_see_the_names() {
    // One element for each name, with the names of globals that Gloria does not define too. The bindings work as before.
    let use_them = "const log = [];
        addEventListener('ping', (e) => log.push(e.type, e.detail)); dispatchEvent(new CustomEvent('ping', { detail: 3 }));
        const d = document.createElement('div'); d.innerHTML = '<b class=x>t</b>'; d.append('u'); document.body.append(d);
        log.push(d.querySelector('.x').textContent, d.outerHTML, getComputedStyle(d).display, new URL('/a?b=1', 'http://h.test').href, structuredClone({ a: [1] }).a[0]);
        log.push(new Headers({ a: 'b' }).get('a'), new FormData().has('x'), new DOMParser().parseFromString('<p>q', 'text/html').body.textContent, typeof new MutationObserver(() => {}).observe, new Blob(['ab']).size);
        log.push(String(getSelection()), history.length, location.pathname, typeof performance.now(), btoa('a'), new AbortController().signal.aborted);
        d.remove(); return log";
    let mut plain = harness(&doc(""));
    let expected = eval(&mut plain, use_them);
    let mut h = harness(&doc(""));
    let count = eval(&mut h, &format!("{CLOBBER} for (const k of ['SharedWorker', 'ServiceWorker', 'WebSocket', 'trustedTypes']) names.add(k); for (const n of names) {{ const e = document.createElement('div'); e.id = n; document.documentElement.append(e); }} return names.size > 500 && typeof S === 'object' && typeof hooks === 'object'"));
    assert_eq!(count, "true");
    assert_eq!(eval(&mut h, use_them), expected);
}

#[test]
fn attack_a_name_does_not_run_a_script() {
    // The check of the names reads the prototypes of the window. A proxy or a getter there does not run.
    let mut h = harness(&doc("<div id=box></div>"));
    assert_eq!(
        eval(
            &mut h,
            "const log = []; const w = Object.getPrototypeOf(Window.prototype);
             Object.setPrototypeOf(EventTarget.prototype, new Proxy({ __proto__: null }, { getOwnPropertyDescriptor(t, k) { log.push('own ' + String(k)); }, has(t, k) { log.push('has ' + String(k)); return false; }, getPrototypeOf() { log.push('proto'); return null; } }));
             const found = window.box.id;
             return [found, Object.getOwnPropertyDescriptor(w, 'box').enumerable, log]"
        ),
        r#"["box",false,[]]"#
    );
}

#[test]
fn attack_another_origin_gets_no_name() {
    let frame = format!("{B}/frame");
    let mut h = page(
        &format!("<div id=box></div><form name=login></form><iframe name=friend src=/inner></iframe><iframe id=f name=kid src='{frame}'></iframe>"),
        &[(&frame, "<div id=mine></div><img name=pic>"), (&format!("{A}/inner"), "<div id=deep></div>")],
    );
    for name in ["box", "login", "friend", "kid", "f"] {
        assert_eq!(eval_frame(&mut h, 1, &format!("return [attempt(() => parent.{name}), attempt(() => top['{name}']), attempt(() => parent.frames.{name}), attempt(() => '{name}' in parent), attempt(() => Object.getOwnPropertyDescriptor(parent, '{name}')), attempt(() => Reflect.get(Object.getPrototypeOf(Window.prototype), '{name}', parent))]")),
            r#"["throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError","throws SecurityError","undefined"]"#, "{name}");
    }
    for name in ["mine", "pic"] {
        assert_eq!(eval(&mut h, &format!("return [attempt(() => kid.{name}), attempt(() => '{name}' in kid), attempt(() => window.{name})]")), r#"["throws SecurityError","throws SecurityError","undefined"]"#, "{name}");
    }
    // The window of a frame of another origin is the cross-origin window, and it is one object.
    assert_eq!(eval(&mut h, "return [kid === document.getElementById('f').contentWindow, Object.getPrototypeOf(kid), attempt(() => kid.document), friend.deep.id]"), r#"[true,null,"throws SecurityError","deep"]"#);
    // The frame of the same origin gets the cross-origin window of the window around it.
    assert_eq!(eval_frame(&mut h, 0, "return [parent.kid === parent[1], Object.getPrototypeOf(parent.kid), attempt(() => parent.kid.mine), parent.box.id]"), r#"[true,null,"throws SecurityError","box"]"#);
}

#[test]
fn attack_the_name_of_a_frame_comes_from_its_element() {
    // A document of another origin that changes `window.name` does not get a property on the window around it.
    let frame = format!("{B}/frame");
    let mut h = page(&format!("<iframe name=kid src='{frame}'></iframe>"), &[(&frame, "<script>window.name = 'isAdmin';</script>")]);
    assert_eq!(eval(&mut h, "return [typeof isAdmin, typeof kid]"), r#"["undefined","object"]"#);
}

#[test]
fn attack_a_kept_properties_object_follows_its_document() {
    // The frame goes to another origin. A script that kept objects of the old window gets nothing of the new document.
    let frame = format!("{B}/frame");
    let mut h = page("<iframe id=f name=kid src=/inner></iframe>", &[(&frame, "<div id=mine></div><div id=deep title=b></div>"), (&format!("{A}/inner"), "<div id=deep title=a></div>")]);
    assert_eq!(eval(&mut h, "window.old = Object.getPrototypeOf(kid.Window.prototype); window.oldGlobal = kid.eval('globalThis'); return [old.deep.title, oldGlobal.deep.title]"), r#"["a","a"]"#);
    eval(&mut h, &format!("f.src = '{frame}'; return 1"));
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!(eval(&mut h, "return [attempt(() => kid.deep), attempt(() => old.mine), attempt(() => old.deep), attempt(() => oldGlobal.mine), attempt(() => oldGlobal.deep)]"), r#"["throws SecurityError","undefined","undefined","undefined","undefined"]"#);
}

#[test]
fn attack_an_object_below_the_window_does_not_go_into_a_cache() {
    // One instruction reads the name before and after the tree changes, through the window, through an object that
    // has the window as its prototype, and as a global variable.
    let mut h = harness(&doc(""));
    assert_eq!(
        eval(
            &mut h,
            "const child = Object.create(window), out = []; const read = () => [typeof window.hot, typeof child.hot, typeof hot].join();
             const e = document.createElement('i'); e.id = 'hot';
             for (let i = 0; i < 3; i++) { for (let k = 0; k < 50; k++) read(); out.push(read()); document.body.append(e); for (let k = 0; k < 50; k++) read(); out.push(read()); e.remove(); }
             document.body.append(e); window.hot = 1; out.push(read()); delete window.hot; out.push(read());
             Window.prototype.hot = 'p'; out.push(read()); delete Window.prototype.hot; out.push(read());
             EventTarget.prototype.hot = 'p'; out.push(read()); delete EventTarget.prototype.hot; out.push(read());
             child.hot = 1; out.push(read(), Object.hasOwn(child, 'hot'));
             return out"
        ),
        r#"["undefined,undefined,undefined","object,object,object","undefined,undefined,undefined","object,object,object","undefined,undefined,undefined","object,object,object","number,number,number","object,object,object","string,string,string","object,object,object","string,string,string","object,object,object","object,number,object",true]"#
    );
}
