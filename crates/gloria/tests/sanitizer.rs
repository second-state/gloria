//! The HTML Sanitizer API: the attacks on the safe methods, the order of the conversions, and the limits. The page
//! `sanitizer.html` of `crates/gloria-ref/tests/chrome` compares the configurations and the trees with Chrome.

mod common;
mod policies;

use policies::*;
use std::time::Instant;

/// `unsafeIn(node)`: what a safe method must never leave in a tree, also in a `template` element and in a shadow tree.
const CHECK: &str = r#"globalThis.ran = [];
    globalThis.unsafeIn = (root) => {
      const bad = [], names = new Set(trustedTypes.getTypeMapping()['*'] ? Object.keys(trustedTypes.getTypeMapping()['*'].attributes) : []);
      if (names.size < 50) bad.push('no names');
      const walk = (n) => {
        if (n.nodeType === 1) {
          if (/^(script|iframe|frame|object|embed|base|use)$/.test(n.localName) && n.namespaceURI !== 'http://www.w3.org/1998/Math/MathML') bad.push(n.localName);
          for (const a of n.attributes) {
            if (names.has(a.name)) bad.push(a.name);
            if (/^(href|xlink:href|action|formaction)$/.test(a.name) && /^[\0- ]*j\s*a\s*v\s*a\s*s\s*c\s*r\s*i\s*p\s*t\s*:/i.test(a.value) && /^(a|area|form|button|input|base|mi|math)$/.test(n.localName) && !(a.name === 'xlink:href' && n.namespaceURI === 'http://www.w3.org/1999/xhtml')) bad.push(n.localName + ' ' + a.name);
          }
          if (n.shadowRoot) walk(n.shadowRoot);
          if (n.localName === 'template' && n.content) walk(n.content);
        }
        for (const c of n.childNodes) walk(c);
      };
      walk(root);
      return bad;
    };
    globalThis.fails = (f) => { try { return 'ok ' + f(); } catch (e) { return e.name ?? String(e); } }; 0;"#;

fn open_page(files: &[(&str, gloria::host::ScriptedResponse)]) -> Harness {
    let mut h = page("", "<div id=d></div>", files);
    eval(&mut h, &format!("{CHECK} return 0"));
    h
}

#[test]
fn no_configuration_keeps_code_in_a_safe_method() {
    let mut h = open_page(&[]);
    let code = r##"
      const X = 'ran.push(1)', J = 'javascript:ran.push(1)';
      const texts = [
        `<script>${X}<\/script><img src=x onerror="${X}"><svg onload="${X}"><script>${X}<\/script><use href="#a"/></svg>`,
        `<a id=go href="${J}">x</a><a id=go2 href=" \tjava\nscript:ran.push(1)">x</a><a href="&#1;${J}">x</a><a href="JAVASCRIPT:ran.push(1)">x</a>`,
        `<svg><a id=go href="${J}" xlink:href="${J}"><text>x</text></a><a><animate attributeName="href" values="${J};${J}"/><set attributeName="xlink:href" to="${J}"/><animate attributeName=" href" to="${J}"/></a></svg>`,
        `<math><mi href="${J}" xlink:href="${J}">x</mi><mtext><script>${X}<\/script><img src=x onerror="${X}"></mtext><annotation-xml encoding="text/html"><img src=x onerror="${X}"><script>${X}<\/script></annotation-xml></math>`,
        `<form action="${J}"><button id=go formaction="${J}">x</button><input type=submit id=go2 formaction="${J}"></form>`,
        `<template><script>${X}<\/script><b onclick="${X}">x</b><template><script>${X}<\/script></template></template>`,
        `<div><template shadowrootmode=open><script>${X}<\/script><b onclick="${X}"><template><i onclick="${X}"></i></template></b><div><template shadowrootmode=open><i onclick="${X}">y</i></template></div></template></div>`,
        `<iframe srcdoc="<script>parent.ran.push(1)<\/script>"></iframe><object data="${J}"></object><embed src="${J}"><base href="${J}"><frameset onload="${X}"><frame src="${J}">`,
        `<math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=1 onerror=${X}&gt;">`, `<noscript><p title="</noscript><img src=x onerror=${X}>"></noscript>`,
        `<svg><foreignObject><iframe srcdoc=x></iframe><p onclick="${X}">x</p></foreignObject><style><img src=x onerror="${X}"></style></svg>`,
        `<b><script>${X}<\/script><b onclick="${X}"><iframe></iframe></b></b>`, `<details open ontoggle="${X}"><summary>x</summary></details><input autofocus onfocus="${X}"><body onload="${X}">`,
      ];
      const every = ['script', 'iframe', 'object', 'embed', 'base', 'frame', 'a', 'b', 'i', 'p', 'div', 'img', 'template', 'form', 'button', 'input', 'details', 'svg', { name: 'svg', namespace: 'http://www.w3.org/2000/svg' },
        { name: 'script', namespace: 'http://www.w3.org/2000/svg', attributes: ['href'] }, { name: 'use', namespace: 'http://www.w3.org/2000/svg' }, { name: 'a', namespace: 'http://www.w3.org/2000/svg' }];
      const configs = [undefined, 'default', null, {}, { elements: every }, { elements: every.map((e) => e.name ? e : { name: e, attributes: ['onclick', 'onerror', 'href'] }) }, { attributes: ['onclick', 'onerror', 'onload', 'href', 'action', 'formaction', 'shadowrootmode', 'id'] },
        { replaceWithChildrenElements: ['b', 'div', 'script', 'iframe', 'form', 'template'] }, { javascriptURLs: true, comments: true }, { removeElements: ['p'], removeAttributes: ['title'], javascriptURLs: true }];
      // A form that stays goes to the URL of the page.
      addEventListener('submit', (e) => e.preventDefault(), true);
      let trees = 0;
      for (const config of configs) {
        const own = typeof config === 'object' ? new Sanitizer(config) : undefined;
        for (const text of texts) {
          for (const sanitizer of [config, own]) {
            for (const unsafe of [unsafeIn((d.setHTML(text, { sanitizer }), d)), unsafeIn(Document.parseHTML(text, { sanitizer }))]) {
              trees++;
              if (unsafe.length) return [text, config, unsafe];
            }
            for (const e of d.querySelectorAll('*')) { e.click?.(); e.dispatchEvent(new Event('error')); e.dispatchEvent(new Event('click')); }
          }
        }
      }
      return trees"##;
    assert_eq!(eval(&mut h, code), "520");
    settle(&mut h);
    h.page.eval("d.setHTML('<svg><a id=go><animate attributeName=\" href\" to=\"javascript:ran.push(1)\" dur=\"1s\" fill=\"freeze\"/><text>x</text></a></svg>', { sanitizer: {} }); 0").unwrap();
    settle(&mut h);
    eval(&mut h, "document.getElementById('go').dispatchEvent(new MouseEvent('click', { bubbles: true })); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return ran"), "[]");
}

#[test]
fn an_attribute_that_is_no_event_handler_is_no_script() {
    // The sanitizer keeps `onfoo`, so an event with this name must not run it.
    let mut h = open_page(&[]);
    let code = "d.setHTML('<p onfoo=\"ran.push(1)\">x</p>', { sanitizer: {} }); const p = d.firstChild; p.dispatchEvent(new Event('foo')); const kept = p.hasAttribute('onfoo');
        d.innerHTML = '<p onfoo=\"ran.push(2)\" onclick=\"ran.push(3)\">'; d.firstChild.dispatchEvent(new Event('foo')); d.firstChild.click(); return [kept, ran]";
    assert_eq!(eval(&mut h, code), "[true,[3]]");
}

#[test]
fn a_removed_node_starts_no_request() {
    let mut h = open_page(&[]);
    let before = requests(&h).len();
    eval(&mut h, "d.setHTML('<img src=/a><iframe src=/b></iframe><link rel=stylesheet href=/c><style>@import \"/d\"</style><svg><image href=/e /></svg><video src=/f poster=/g></video><input type=image src=/h>'); Document.parseHTML('<img src=/i>', { sanitizer: {} }); return 0");
    settle(&mut h);
    assert_eq!(requests(&h).len(), before, "{:?}", requests(&h));
}

#[test]
fn a_changed_built_in_object_does_not_change_the_result() {
    let mut h = open_page(&[]);
    let code = r#"
      const { defineProperty } = Object, clean = (f) => { const r = f(); return r; };
      for (const name of ['map', 'forEach', 'push', 'includes']) Array.prototype[name] = () => { ran.push(name); return []; };
      Array.prototype[Symbol.iterator] = function* () { ran.push('iterator'); };
      Element.prototype.removeAttribute = Element.prototype.remove = () => ran.push('tree');
      Sanitizer.prototype.get = () => ({}); Sanitizer.prototype.removeUnsafe = () => false;
      globalThis.Sanitizer = class { constructor() { ran.push('class'); } };
      d.setHTML('<p onclick=1>x<script>1<\/script><b>y</b>', { sanitizer: { removeElements: { [Symbol.iterator]() { let i = 0; return { next: () => ({ done: i++ > 0, value: 'b' }) }; } } } });
      const { innerHTML } = d;
      return [innerHTML, ran.length === 0]"#;
    assert_eq!(eval(&mut h, code), r#"["<p>x</p>",true]"#);
    // An own property of a `Sanitizer` object has no effect, and another object is a dictionary.
    let mut h = open_page(&[]);
    let code = "const s = new Sanitizer({ elements: ['p'] }); s.elements = ['b']; s.get = () => 1; d.setHTML('<p>x</p><b>y</b>', { sanitizer: s }); const one = d.innerHTML;
        const fake = Object.create(Sanitizer.prototype); return [one, fails(() => fake.get()), fails(() => fake.removeUnsafe()), fails(() => Sanitizer.prototype.allowElement.call({}, 'p')), (d.setHTML('<i onclick=1>z', { sanitizer: fake }), d.innerHTML)]";
    assert_eq!(eval(&mut h, code), r#"["<p>x</p>","TypeError","TypeError","TypeError","<i>z</i>"]"#);
}

#[test]
fn a_getter_that_throws_or_changes_the_tree() {
    let mut h = open_page(&[]);
    let code = r#"
      const d = document.getElementById('d'), log = []; d.innerHTML = '<u>old</u>';
      const no = { get sanitizer() { throw new RangeError('x'); } }, inner = { sanitizer: { get elements() { throw new RangeError('x'); } } };
      const a = [fails(() => d.setHTML('new', no)), fails(() => d.setHTMLUnsafe('new', no)), fails(() => d.setHTML('new', inner)), fails(() => Document.parseHTML('x', inner)), fails(() => d.setHTML('new', 5)), fails(() => d.setHTML('new', { sanitizer: 'no' })), fails(() => d.setHTML()), d.innerHTML];
      // The arguments change the tree: the element goes away, and its own content changes.
      const text = { toString() { log.push('text'); d.textContent = 'middle'; return '<b onclick=1>new</b>'; } };
      d.setHTML(text, { get sanitizer() { log.push('sanitizer'); d.remove(); return { get removeElements() { log.push('remove'); return ['i']; }, get attributes() { log.push('attributes'); } }; } });
      return [a, d.innerHTML, d.isConnected, log, fails(() => Element.prototype.setHTML.call({}, 'x')), fails(() => Element.prototype.setHTML.call(document, 'x')), fails(() => ShadowRoot.prototype.setHTML.call(document.createDocumentFragment(), 'x'))]"#;
    assert_eq!(
        eval(&mut h, code),
        r#"[["RangeError","RangeError","RangeError","RangeError","TypeError","TypeError","TypeError","<u>old</u>"],"<b>new</b>",false,["text","sanitizer","attributes","remove"],"TypeError","TypeError","TypeError"]"#
    );
}

#[test]
fn an_object_of_another_realm_keeps_its_configuration() {
    let mut h = open_page(&[]);
    eval(&mut h, "document.body.append(Object.assign(document.createElement('iframe'), { id: 'f' })); return 0");
    settle(&mut h);
    let code = "const W = f.contentWindow, s = new W.Sanitizer({ elements: ['p'] }); d.setHTML('<b>x</b><p>y</p>', { sanitizer: s });
        class Own extends Sanitizer { extra() { return 1; } } const o = new Own({ elements: ['p'] });
        return [d.innerHTML, s instanceof Sanitizer, s instanceof W.Sanitizer, Sanitizer.prototype.get.call(s).elements.length, o instanceof Own, o.extra(), o.get().elements.length, Reflect.construct(Sanitizer, [], Object).get === undefined]";
    assert_eq!(eval(&mut h, code), r#"["<p>y</p>",false,true,1,true,1,1,true]"#);
}

#[test]
fn trusted_types_do_not_apply_to_the_safe_methods() {
    let mut h = page("require-trusted-types-for 'script'", "<div id=d></div>", &[]);
    eval(&mut h, &format!("{CHECK} return 0"));
    let code = "const r = [fails(() => d.setHTML('<b>x</b>')), d.innerHTML, fails(() => Document.parseHTML('x').body.textContent), fails(() => d.setHTMLUnsafe('y')), fails(() => Document.parseHTMLUnsafe('y')), fails(() => d.setHTMLUnsafe('y', { sanitizer: 'default' }))];
        const P = trustedTypes.createPolicy('p', { createHTML: (s) => s }); d.setHTMLUnsafe(P.createHTML('<p onclick=1 id=x>'), { sanitizer: { removeAttributes: ['id'] } }); return [...r, d.innerHTML]";
    assert_eq!(eval(&mut h, code), r#"["ok undefined","<b>x</b>","ok x","TypeError","TypeError","TypeError","<p onclick=\"1\"></p>"]"#);
}

#[test]
fn a_script_element_does_not_change_in_a_safe_method() {
    let mut h = open_page(&[]);
    let code = "const s = document.createElement('script'), v = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.textContent = v.textContent = '1'; s.setHTML('ran.push(1)'); v.setHTML('ran.push(1)'); document.body.append(s, v);
        const u = document.createElement('template'); u.setHTML('<p onclick=1>x'); return [s.textContent, v.textContent, u.content.childNodes.length, u.childNodes.length, u.innerHTML, ran]";
    assert_eq!(eval(&mut h, code), r#"["1","1",1,0,"<p>x</p>",[]]"#);
    // The script of an unsafe method does not run, as with `innerHTML`.
    assert_eq!(eval(&mut h, "d.setHTMLUnsafe('<script>ran.push(1)</script>', { sanitizer: {} }); document.body.append(d.firstChild); return [document.body.lastChild.localName, ran]"), r#"["script",[]]"#);
}

#[test]
fn the_time_grows_with_the_size_of_the_text() {
    let mut h = open_page(&[]);
    let started = Instant::now();
    let code = r#"
      const all = { sanitizer: { replaceWithChildrenElements: ['b'], removeElements: ['i'] } }, n = 20000;
      d.setHTML('<b>'.repeat(n) + 'x<i>y</i>'.repeat(n), all); const deep = [d.childNodes.length, d.textContent.length];
      const p = Document.parseHTML('<b>'.repeat(n) + 'x<i>y</i>'.repeat(n), all).body; deep.push(p.childNodes.length, p.textContent.length);
      d.setHTML('<template>'.repeat(5000) + '<p onclick=1>', { sanitizer: {} });
      const s = new Sanitizer({ elements: Array.from({ length: 50000 }, (_, i) => 'e' + i) }); d.setHTML('<e49999 a>x</e49999>'.repeat(n), { sanitizer: s });
      return [...deep, d.childNodes.length, s.get().elements.length]"#;
    assert_eq!(eval(&mut h, code), "[1,20000,1,20000,20000,50000]");
    assert!(started.elapsed() < common::limit(20), "{:?}", started.elapsed());
}

#[test]
fn the_loops_count_steps_and_the_configuration_counts_in_the_heap() {
    let mut h = open_page(&[]);
    h.page.set_step_budget(3_000_000);
    let started = Instant::now();
    assert!(h.page.eval("globalThis.s = new Sanitizer({ elements: Array.from({ length: 20000 }, (_, i) => 'e' + i) }); 1").is_ok());
    assert!(h.page.eval("for (;;) s.removeAttribute('a'), s.allowAttribute('a')").is_err());
    assert!(started.elapsed() < common::limit(20), "{:?}", started.elapsed());
    let started = Instant::now();
    assert!(h.page.eval("const text = '<b>x</b>'.repeat(20000); for (;;) document.createElement('p').setHTML(text)").is_err());
    assert!(started.elapsed() < common::limit(20), "{:?}", started.elapsed());

    let mut h = open_page(&[]);
    h.page.set_heap_limit(32 << 20);
    let grown = h.page.eval("const keep = [], name = 'x'.repeat(1 << 20); for (let i = 0; i < 1000; i++) { const s = new Sanitizer({}); s.removeElement(name + i); keep.push(s); } keep.length");
    assert!(grown.is_err(), "{grown:?}");
}
