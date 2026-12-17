//! Customized built-in elements: `customElements.define` with `extends`, the `is` attribute, the "is value" of
//! an element, the upgrade, the reactions, the serialization, and the copies.
//!
//! The last tests are attacks: a page changes the built-in objects and the interfaces, and the bindings give
//! the same results.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A button class that writes each reaction to `log`.
const CLASS: &str = "window.log = [];
    class XBtn extends HTMLButtonElement {
      static observedAttributes = ['a'];
      constructor() { super(); log.push('new ' + (this.id || '?')); this.made = true; }
      connectedCallback() { log.push('connected ' + this.id); }
      disconnectedCallback() { log.push('disconnected ' + this.id); }
      adoptedCallback(from, to) { log.push('adopted ' + (from === document) + ' ' + (to === document)); }
      attributeChangedCallback(name, old, value, ns) { log.push(`${name} ${old} ${value} ${ns}`); }
      get double() { return 2 * Number(this.getAttribute('a')); }
    }
    const errors = [];
    window.onerror = (m) => { errors.push(String(m)); return true; };
    const name = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };";

#[test]
fn the_parser_and_the_definition_upgrade_elements_with_an_is_attribute() {
    let mut h = harness(&format!(
        "<body><style>button:defined {{ color: rgb(1, 2, 3); }}</style>
         <button is=x-btn id=first a=1>one</button><button id=plain>two</button><div is=x-btn id=other></div>
         <script>{CLASS}
           const before = document.getElementById('first');
           window.early = [before.constructor === HTMLButtonElement, before.matches(':defined'), document.getElementById('plain').matches(':defined'),
             getComputedStyle(before).color];
           customElements.define('x-btn', XBtn, {{ extends: 'button' }});
           window.atDefine = [before instanceof XBtn, before instanceof HTMLButtonElement, before.localName, before.double, before.type, before.matches(':defined'),
             getComputedStyle(before).color, log.splice(0).join('|')];
         </script>
         <form id=f><button is=x-btn id=second name=n value=v></button></form><x-btn id=auto></x-btn>"
    ));
    assert_eq!(
        eval(
            &mut h,
            "const second = document.getElementById('second'), other = document.getElementById('other'), auto = document.getElementById('auto');
             return [early, atDefine, log.join('|'), second instanceof XBtn, second.form === document.getElementById('f'), document.getElementById('f').elements.length,
               other.constructor === HTMLDivElement, other.matches(':defined'), auto.constructor === HTMLElement, auto.matches(':defined'),
               document.getElementById('plain').constructor === HTMLButtonElement, errors];"
        ),
        r#"[[true,false,true,"rgb(0, 0, 0)"],[true,true,"button",2,"submit",true,"rgb(1, 2, 3)","new first|a null 1 null|connected first"],"new second|connected second",true,true,1,true,false,true,false,true,[]]"#
    );
}

#[test]
fn create_element_takes_the_is_member() {
    let mut h = harness(&format!("<body><div id=box></div><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const a = document.createElement('button', { is: 'x-btn' });
             const made = [a instanceof XBtn, a.made, a.localName, a.getAttribute('is'), a.outerHTML, a.matches(':defined'), log.splice(0).join('|')];
             const upper = document.createElement('BUTTON', { is: 'x-btn' }) instanceof XBtn;
             const ns = document.createElementNS('http://www.w3.org/1999/xhtml', 'button', { is: 'x-btn' });
             const svg = document.createElementNS('http://www.w3.org/2000/svg', 'button', { is: 'x-btn' });
             const div = document.createElement('div', { is: 'x-btn' });
             const none = document.createElement('button', { is: 'x-none' });
             const text = document.createElement('button', 'x-btn');
             const empty = document.createElement('button', {});
             log.splice(0);
             return [made, upper, ns instanceof XBtn, ns.outerHTML, svg.constructor === SVGElement, div.constructor === HTMLDivElement, div.outerHTML, div.matches(':defined'),
               none.constructor === HTMLButtonElement, none.outerHTML, none.matches(':defined'), text.constructor === HTMLButtonElement, text.outerHTML,
               empty.outerHTML, empty.matches(':defined'), document.createElement.length, document.createElementNS.length, errors];"
        ),
        r#"[[true,true,"button",null,"<button is=\"x-btn\"></button>",true,"new ?"],true,true,"<button is=\"x-btn\"></button>",true,true,"<div is=\"x-btn\"></div>",false,true,"<button is=\"x-none\"></button>",false,true,"<button></button>","<button></button>",true,1,2,[]]"#
    );
}

#[test]
fn the_is_value_does_not_follow_the_attribute() {
    let mut h = harness(&format!("<body><div id=box></div><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const box = document.getElementById('box');
             // An attribute that a script sets gives no definition.
             const late = document.createElement('button');
             late.setAttribute('is', 'x-btn');
             box.appendChild(late);
             const a = [late.constructor === HTMLButtonElement, late.outerHTML, late.matches(':defined')];
             // The element keeps its definition and its value when the attribute changes.
             const b = document.createElement('button', { is: 'x-btn' });
             b.setAttribute('is', 'x-other');
             const copy = b.cloneNode();
             const c = [b instanceof XBtn, b.outerHTML, copy instanceof XBtn, copy.outerHTML];
             // The parser reads the attribute. The value stays when a script removes the attribute.
             box.innerHTML = '<button is=\"x-btn\" id=\"p\"></button>';
             const p = box.firstChild;
             p.removeAttribute('is');
             const d = [p instanceof XBtn, box.innerHTML, p.cloneNode() instanceof XBtn];
             // The value is text for the serializer.
             const q = document.createElement('p', { is: 'a\"<&' });
             return [a, c, d, q.outerHTML, errors];"
        ),
        r#"[[true,"<button is=\"x-btn\"></button>",true],[true,"<button is=\"x-other\"></button>",true,"<button is=\"x-other\"></button>"],[true,"<button is=\"x-btn\" id=\"p\"></button>",true],"<p is=\"a&quot;&lt;&amp;\"></p>",[]]"#
    );
}

#[test]
fn a_script_constructs_a_customized_built_in_element() {
    let mut h = harness(&format!("<body><form id=f></form><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const b = new XBtn();
             const made = [b.localName, b instanceof XBtn, b instanceof HTMLButtonElement, b.made, b.outerHTML, b.ownerDocument === document, log.splice(0).join('|')];
             b.id = 'b';
             b.setAttribute('a', '4');
             const f = document.getElementById('f');
             f.appendChild(b);
             window.submits = 0;
             f.addEventListener('submit', (e) => { submits++; e.preventDefault(); });
             b.click();
             const submitter = b.form === f;
             setTimeout(() => b.remove());
             return [made, b.double, b.type, submitter, log.join('|'),
               name(() => new HTMLButtonElement()), name(() => HTMLButtonElement()), name(() => Reflect.construct(HTMLDivElement, [], XBtn)),
               name(() => Reflect.construct(HTMLElement, [], XBtn)), Reflect.construct(HTMLButtonElement, [], XBtn) instanceof XBtn, errors];"
        ),
        r#"[["button",true,true,true,"<button is=\"x-btn\"></button>",true,"new ?"],8,"submit",true,"a null 4 null|connected b","TypeError","TypeError","TypeError","TypeError",true,[]]"#
    );
    // The click of a script submits the form after the task.
    h.clock.advance(10.0);
    h.settle();
    assert_eq!(eval(&mut h, "return [submits, log.join('|')];"), r#"[1,"a null 4 null|connected b|disconnected b"]"#);
}

#[test]
fn define_checks_the_name_of_the_extended_element() {
    let mut h = harness(&format!("<body><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const d = (n, c, o) => name(() => customElements.define(n, c, o));
             const out = [
               d('x-a', class extends HTMLElement {}, { extends: 'x-b' }),
               d('x-a', class extends HTMLElement {}, { extends: 'nosuch' }),
               d('x-a', class extends HTMLElement {}, { extends: 'BUTTON' }),
               d('x-a', class extends HTMLElement {}, { extends: 'bgsound' }),
               d('x-a', class extends HTMLElement {}, { extends: '' }),
               d('x-a', class extends HTMLElement {}, { extends: null }),
               d('button', class extends HTMLButtonElement {}, { extends: 'button' }),
               d('x-a', class extends HTMLElement {}, { get extends() { throw new RangeError('r'); } }),
               customElements.get('x-a') === undefined,
               // An element with the interface HTMLElement.
               d('x-section', class extends HTMLElement { connectedCallback() { log.push('section'); } }, { extends: 'section' }),
               d('x-btn', XBtn, { extends: 'button' }),
               d('x-btn', class extends HTMLButtonElement {}, { extends: 'button' }),
               d('x-btn2', XBtn, { extends: 'button' }),
               d('x-q', class extends HTMLQuoteElement {}, { extends: 'q' }),
               d('x-quote', class extends HTMLQuoteElement {}, { extends: 'blockquote' }),
             ];
             const s = document.createElement('section', { is: 'x-section' });
             document.body.appendChild(s);
             return [out, s.outerHTML, log.join('|'), new (customElements.get('x-section'))().localName, document.createElement('q', { is: 'x-q' }).constructor === customElements.get('x-q'),
               new (customElements.get('x-quote'))().localName, errors];"
        ),
        r#"[["NotSupportedError","NotSupportedError","NotSupportedError","NotSupportedError","NotSupportedError","NotSupportedError","SyntaxError","RangeError",true,"no error","no error","NotSupportedError","NotSupportedError","no error","no error"],"<section is=\"x-section\"></section>","section","section",true,"blockquote",[]]"#
    );
}

#[test]
fn the_constructor_must_extend_the_interface_of_the_element() {
    let mut h = harness(&format!("<body><button is=x-bad id=parsed></button><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "// The class extends another interface than the definition names.
             class Bad extends HTMLDivElement {}
             customElements.define('x-bad', Bad, { extends: 'button' });
             const parsed = document.getElementById('parsed');
             const made = document.createElement('button', { is: 'x-bad' });
             // An autonomous definition with the class of a built-in element.
             class Auto extends HTMLButtonElement {}
             customElements.define('x-auto', Auto);
             const auto = document.createElement('x-auto');
             // A customized built-in definition with a class that extends only HTMLElement.
             class Plain extends HTMLElement {}
             customElements.define('x-plain', Plain, { extends: 'button' });
             return [parsed.constructor === HTMLButtonElement, made.constructor === HTMLButtonElement, made.matches(':defined'), name(() => new Bad()),
               auto.constructor === HTMLElement, name(() => new Auto()), name(() => new Plain()), document.createElement('button', { is: 'x-plain' }).constructor === HTMLButtonElement,
               errors.length, errors.every((m) => m.includes('TypeError'))];"
        ),
        "[true,true,false,\"TypeError\",true,\"TypeError\",\"TypeError\",true,4,true]"
    );
}

#[test]
fn the_registry_knows_a_customized_built_in_element() {
    let mut h = harness(&format!("<body><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "window.defined = [];
             customElements.whenDefined('x-btn').then((c) => defined.push(c === XBtn));
             const loose = document.createElement('div');
             loose.innerHTML = '<p><button is=x-btn id=l></button></p>';
             const early = document.createElement('button', { is: 'x-btn' });
             customElements.define('x-btn', XBtn, { extends: 'button' });
             const l = loose.firstChild.firstChild;
             const before = [l instanceof XBtn, early instanceof XBtn];
             customElements.upgrade(loose);
             customElements.upgrade(early);
             document.body.appendChild(document.createElement('button', { is: 'x-btn' })).remove();
             return [before, l instanceof XBtn, early instanceof XBtn, customElements.get('x-btn') === XBtn, customElements.getName(XBtn), customElements.get('button') === undefined,
               log.join('|'), errors];"
        ),
        r#"[[false,false],true,true,true,"x-btn",true,"new l|new ?|new ?|connected |disconnected ",[]]"#
    );
    assert_eq!(eval(&mut h, "return defined;"), "[true]");
}

#[test]
fn an_element_that_waits_in_the_document_is_upgraded_at_the_definition() {
    let mut h = harness(&format!("<body><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const b = document.createElement('button', { is: 'x-btn' });
             b.id = 'w';
             b.setAttribute('a', '3');
             document.body.appendChild(b);
             const before = [b.constructor === HTMLButtonElement, b.matches(':defined')];
             customElements.define('x-btn', XBtn, { extends: 'button' });
             return [before, b instanceof XBtn, b.matches(':defined'), log.join('|'), errors];"
        ),
        r#"[[true,false],true,true,"new w|a null 3 null|connected w",[]]"#
    );
}

#[test]
fn the_adopted_callback_runs_for_each_kind_of_custom_element() {
    let mut h = harness(&format!("<body><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});</script>"));
    assert_eq!(
        eval(
            &mut h,
            "class XAuto extends HTMLElement {
               adoptedCallback(from, to) { log.push('auto adopted ' + (from === document) + ' ' + (to === other)); }
               disconnectedCallback() { log.push('auto disconnected'); }
             }
             customElements.define('x-auto', XAuto);
             const other = document.implementation.createHTMLDocument('');
             const b = document.createElement('button', { is: 'x-btn' });
             b.id = 'b';
             const wrap = document.createElement('div');
             wrap.append(b, document.createElement('x-auto'));
             document.body.appendChild(wrap);
             log.splice(0);
             // An insertion into a node of another document adopts the tree.
             other.body.appendChild(wrap);
             const first = log.splice(0).join('|');
             const kept = [b instanceof XBtn, b.ownerDocument === other];
             // `adoptNode` of the first document.
             document.adoptNode(b);
             const second = log.splice(0).join('|');
             // A move in one document is not an adoption.
             document.body.appendChild(b);
             document.body.appendChild(b);
             return [first, kept, second, log.join('|'), errors];"
        ),
        r#"["disconnected b|auto disconnected|adopted true false|auto adopted true true",[true,true],"adopted false true","connected b|disconnected b|connected b",[]]"#
    );
}

#[test]
fn a_copy_of_a_customized_built_in_element_is_upgraded() {
    let mut h = harness(&format!("<body><div id=box><button is=x-btn id=p a=1><i>t</i></button></div><template id=t><button is=x-btn id=t1></button></template><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});</script>"));
    assert_eq!(
        eval(
            &mut h,
            "log.splice(0);
             const box = document.getElementById('box');
             const made = document.createElement('button', { is: 'x-btn' });
             const shallow = made.cloneNode();
             const deep = box.cloneNode(true);
             const a = [shallow instanceof XBtn, shallow !== made, shallow.outerHTML, deep.firstChild instanceof XBtn, deep.innerHTML, log.splice(0).join('|')];
             // The content of a template is in another document: no upgrade there, an upgrade for the copy.
             const t = document.getElementById('t');
             const inert = t.content.firstChild;
             const imported = document.importNode(t.content, true);
             const b = [inert.constructor === HTMLButtonElement, imported.firstChild instanceof XBtn, t.innerHTML, log.splice(0).join('|')];
             // The XML parser reads the attribute too.
             const xml = new DOMParser().parseFromString('<button xmlns=\"http://www.w3.org/1999/xhtml\" is=\"x-btn\" id=\"x\"/>', 'application/xhtml+xml');
             const c = [xml.documentElement.constructor === HTMLButtonElement, document.importNode(xml.documentElement, true) instanceof XBtn, log.splice(0).join('|')];
             return [a, b, c, errors];"
        ),
        r#"[[true,true,"<button is=\"x-btn\"></button>",true,"<button is=\"x-btn\" id=\"p\" a=\"1\"><i>t</i></button>","new ?|new ?|new p|a null 1 null"],[true,true,"<button is=\"x-btn\" id=\"t1\"></button>","new t1"],[true,true,"new x"],[]]"#
    );
}

#[test]
fn a_customized_built_in_element_has_no_internals_and_no_form_reaction() {
    let mut h = harness(&format!("<body><form id=f><fieldset id=fs><input is=x-in id=i name=n value=v></fieldset></form><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "let read = '';
             class XIn extends HTMLInputElement {
               static get formAssociated() { read += 'fa '; return true; }
               constructor() { super(); this.error = name(() => this.attachInternals()); }
               get formResetCallback() { read += 'reset '; return () => log.push('reset'); }
               formAssociatedCallback() { log.push('associated'); }
               formDisabledCallback() { log.push('disabled'); }
               formStateRestoreCallback() { log.push('restore'); }
             }
             customElements.define('x-in', XIn, { extends: 'input' });
             const i = document.getElementById('i'), f = document.getElementById('f');
             i.value = 'changed';
             document.getElementById('fs').disabled = true;
             document.getElementById('fs').disabled = false;
             f.reset();
             document.body.appendChild(i);
             f.appendChild(i);
             const plain = document.createElement('button', { is: 'x-none' });
             return [i instanceof XIn, i.error, read, i.value, new FormData(f).get('n'), log.join('|'), name(() => plain.attachInternals()),
               name(() => document.createElement('button').attachInternals()), errors];"
        ),
        r#"[true,"NotSupportedError","fa reset ","v","v","","NotSupportedError","NotSupportedError",[]]"#
    );
}

#[test]
fn disabled_features_of_a_customized_built_in_element() {
    let mut h = harness(&format!("<body><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "class NoShadow extends HTMLDivElement { static disabledFeatures = ['shadow']; }
             customElements.define('x-div', NoShadow, { extends: 'div' });
             class Open extends HTMLParagraphElement {}
             customElements.define('x-p', Open, { extends: 'p' });
             return [name(() => new NoShadow().attachShadow({ mode: 'open' })), name(() => document.createElement('div', { is: 'x-div' }).attachShadow({ mode: 'open' })),
               name(() => document.createElement('div').attachShadow({ mode: 'open' })), name(() => document.createElement('div', { is: 'x-p' }).attachShadow({ mode: 'open' })),
               name(() => new Open().attachShadow({ mode: 'open' })), errors];"
        ),
        r#"["NotSupportedError","NotSupportedError","no error","no error","no error",[]]"#
    );
}

// ---- Attacks ----

/// Changes that a page can make to the built-in objects and to the interfaces. Each replacement records its
/// call in `seen` and fails. The script keeps the functions that the test itself needs.
const CHANGES: &str = "window.seen = []; window.log = []; window.errors = [];
    const add = (list, v) => { list[list.length] = v; };
    window.onerror = (m) => { add(errors, m); return true; };
    class XBtn extends HTMLButtonElement {
      static observedAttributes = { 0: 'a', length: 1, [Symbol.iterator]() { let i = 0; return { next: () => ({ done: i > 0, value: this[i++] }) }; } };
      constructor() { super(); add(log, 'new'); }
      connectedCallback() { add(log, 'connected'); }
      disconnectedCallback() { add(log, 'disconnected'); }
      adoptedCallback(from, to) { add(log, 'adopted ' + (from === document) + ' ' + (to === document)); }
      attributeChangedCallback(name, old, value) { add(log, name + ' ' + old + ' ' + value); }
    }
    const defineProperty = Object.defineProperty, call = Function.prototype.call.bind(Function.prototype.call);
    const create = Document.prototype.createElement, append = Node.prototype.appendChild, setAttribute = Element.prototype.setAttribute;
    const outer = Object.getOwnPropertyDescriptor(Element.prototype, 'outerHTML').get, clone = Node.prototype.cloneNode, adopt = Document.prototype.adoptNode;
    const byId = Document.prototype.getElementById, join = Array.prototype.join;
    const other = document.implementation.createHTMLDocument('');
    const bad = (label) => function () { add(seen, label); throw new Error('changed ' + label); };
    for (const key of ['construct', 'apply', 'ownKeys', 'getPrototypeOf', 'setPrototypeOf', 'get', 'has']) Reflect[key] = bad('Reflect.' + key);
    for (const key of ['setPrototypeOf', 'getPrototypeOf', 'getOwnPropertyDescriptor', 'defineProperty', 'create', 'keys']) Object[key] = bad('Object.' + key);
    for (const key of ['get', 'set', 'has', 'delete']) { Map.prototype[key] = bad('Map.' + key); WeakMap.prototype[key] = bad('WeakMap.' + key); }
    for (const key of ['has', 'add']) Set.prototype[key] = bad('Set.' + key);
    for (const key of ['push', 'shift', 'includes', 'concat', 'filter', 'find', 'join']) Array.prototype[key] = bad('Array.' + key);
    RegExp.prototype.test = bad('RegExp.test');
    RegExp.prototype.exec = bad('RegExp.exec');
    Function.prototype.call = bad('Function.call');
    Function.prototype.apply = bad('Function.apply');
    String.prototype.includes = bad('String.includes');
    for (const face of [Element, Node, Document, HTMLElement, HTMLButtonElement]) {
      for (const key of ['localName', 'isConnected', 'ownerDocument', 'getAttributeNS', 'getAttribute', 'createElement', 'createElementNS', 'cloneNode', 'namespaceURI', 'nodeType']) {
        if (key in face.prototype) defineProperty(face.prototype, key, { get: bad(face.name + '.' + key), configurable: true });
      }
    }
    Array.prototype[Symbol.iterator] = bad('Array.iterator');";

#[test]
fn changed_built_in_objects_do_not_change_the_upgrade() {
    let mut h = harness(&format!("<body><button is=x-btn id=parsed a=1></button><script>{CHANGES}</script>"));
    let out = h
        .page
        .eval(
            "customElements.define('x-btn', XBtn, { extends: 'button' });
             var parsed = call(byId, document, 'parsed');
             var made = call(create, document, 'button', { is: 'x-btn' });
             call(setAttribute, made, 'a', '2');
             call(append, document.body, made);
             call(adopt, other, made);
             var copy = call(clone, made, false);
             var direct = new XBtn();
             var is = (o) => o.__proto__ === XBtn.prototype;
             '' + is(parsed) + is(made) + is(direct) + is(copy) + ' ' + call(outer, made) + ' ' + call(join, log, '|') + ' ' + seen.length + ' ' + errors.length",
        )
        .unwrap();
    assert_eq!(
        out,
        "truetruetruefalse <button is=\"x-btn\" a=\"2\"></button> new|a null 1|connected|new|a null 2|connected|disconnected|adopted true false|new 0 0"
    );
}

#[test]
fn a_member_of_object_prototype_does_not_make_a_customized_built_in_element() {
    let mut h = harness(&format!(
        "<body><div id=box></div><script>{CLASS} customElements.define('x-btn', XBtn, {{ extends: 'button' }});
           Object.prototype.is = 'x-btn'; Object.prototype.extends = 'button'; Object.prototype.localName = 'button'; Object.prototype.name = 'x-btn';</script>"
    ));
    assert_eq!(
        eval(
            &mut h,
            "const box = document.getElementById('box');
             const a = document.createElement('button');
             box.innerHTML = '<button></button>';
             const text = document.createElement('button', 'x');
             // An autonomous definition: the inherited `extends` is what WebIDL reads for a dictionary of the script,
             // but a call without a dictionary has no member.
             class Auto extends HTMLElement {}
             customElements.define('x-auto', Auto);
             const auto = document.createElement('x-auto');
             return [a.constructor === HTMLButtonElement, a.outerHTML, box.innerHTML, box.firstChild.constructor === HTMLButtonElement, text.outerHTML,
               auto instanceof Auto, auto.outerHTML, new Auto().localName, name(() => a.attachInternals()), log.join('|'), errors];"
        ),
        r#"[true,"<button></button>","<button></button>",true,"<button></button>",true,"<x-auto></x-auto>","x-auto","NotSupportedError","",[]]"#
    );
}

#[test]
fn a_changed_prototype_of_an_interface_does_not_change_the_check_of_the_constructor() {
    let mut h = harness(&format!("<body><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "// The page makes the two interfaces look the same. The function that `super()` calls decides.
             Object.setPrototypeOf(HTMLDivElement, HTMLButtonElement);
             Object.setPrototypeOf(HTMLDivElement.prototype, HTMLButtonElement.prototype);
             Object.defineProperty(HTMLDivElement, 'name', { value: 'HTMLButtonElement' });
             Object.defineProperty(HTMLDivElement, Symbol.hasInstance, { value: () => true });
             class Bad extends HTMLDivElement {}
             customElements.define('x-bad', Bad, { extends: 'button' });
             const made = document.createElement('button', { is: 'x-bad' });
             // A class that changes its parent after the definition.
             class Turn extends HTMLButtonElement {}
             customElements.define('x-turn', Turn, { extends: 'button' });
             const good = new Turn();
             Object.setPrototypeOf(Turn, HTMLDivElement);
             // An own `localName` and an own `is` of an element.
             const fake = document.createElement('div');
             Object.defineProperty(fake, 'localName', { value: 'button' });
             fake.is = 'x-turn';
             fake.setAttribute('is', 'x-turn');
             document.body.appendChild(fake);
             customElements.upgrade(fake);
             // The prototype of the class is not an object: the element gets the prototype of the interface.
             function Odd() { return Reflect.construct(HTMLButtonElement, [], new.target); }
             Odd.prototype = Object.create(HTMLButtonElement.prototype);
             customElements.define('x-odd2', Odd, { extends: 'button' });
             Odd.prototype = 7;
             const odd = new Odd();
             return [made.constructor === HTMLButtonElement, name(() => new Bad()), good.localName, name(() => new Turn()),
               Object.getPrototypeOf(fake) === HTMLDivElement.prototype, fake.outerHTML, Object.getPrototypeOf(odd) === HTMLButtonElement.prototype, odd.outerHTML, errors.length];"
        ),
        r#"[true,"TypeError","button","TypeError",true,"<div is=\"x-turn\"></div>",true,"<button is=\"x-odd2\"></button>",1]"#
    );
}

#[test]
fn a_reaction_of_a_customized_built_in_element_does_not_run_in_the_insertion() {
    let mut h = harness(&format!("<body><div id=box></div><script>{CLASS}</script>"));
    assert_eq!(
        eval(
            &mut h,
            "const box = document.getElementById('box');
             const order = [];
             class Mover extends HTMLLIElement {
               connectedCallback() { order.push('connected ' + this.id + ' ' + box.childNodes.length); if (this.id === 'a') box.textContent = ''; }
               disconnectedCallback() { order.push('disconnected ' + this.id); }
             }
             customElements.define('x-li', Mover, { extends: 'li' });
             const f = document.createDocumentFragment();
             for (const id of ['a', 'b', 'c']) f.appendChild(document.createElement('li', { is: 'x-li' })).id = id;
             box.appendChild(f);
             // The first reaction runs after the insertion of the three elements.
             return [order[0], order.length, box.childNodes.length, errors];"
        ),
        r#"["connected a 3",6,0,[]]"#
    );
}
