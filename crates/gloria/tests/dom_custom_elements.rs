//! Custom elements: `customElements`, the upgrade of an element, and the reactions.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A class that writes each reaction to `log`.
const CLASS: &str = "window.log = [];
    class XItem extends HTMLElement {
      static observedAttributes = ['a', 'b'];
      constructor() { super(); log.push('new ' + (this.id || '?')); this.made = true; }
      connectedCallback() { log.push('connected ' + this.id); }
      disconnectedCallback() { log.push('disconnected ' + this.id); }
      attributeChangedCallback(name, old, value, ns) { log.push(`${name} ${old} ${value} ${ns}`); }
      get double() { return 2 * Number(this.getAttribute('a')); }
    }";

#[test]
fn the_parser_and_the_definition_upgrade_elements() {
    let mut h = harness(&format!(
        "<body><x-item id=first a=1 c=9></x-item>
         <script>{CLASS}
           const before = document.getElementById('first');
           window.early = [before instanceof HTMLElement, before.constructor === HTMLElement, before.made, before.matches('x-item')];
           customElements.define('x-item', XItem);
           window.atDefine = [before instanceof XItem, before.made, before.double, log.splice(0).join('|')];
         </script>
         <x-item id=second b=2><x-item id=inner></x-item></x-item>
         <script>window.second = [document.getElementById('second') instanceof XItem, log.splice(0).join('|')];</script>
         <x-item id=last></x-item>"
    ));
    assert_eq!(
        eval(&mut h, "return [early, atDefine, second, log.join('|'), document.getElementById('last').made];"),
        r#"[[true,true,null,true],[true,true,2,"new first|a null 1 null|connected first"],[true,"new second|b null 2 null|connected second|new inner|connected inner"],"new last|connected last",true]"#
    );
}

#[test]
fn a_script_makes_and_moves_custom_elements() {
    let mut h = harness(&format!("<body><div id=box></div><script>{CLASS} customElements.define('x-item', XItem);</script>"));
    let out = eval(
        &mut h,
        "const box = document.getElementById('box');
         const a = document.createElement('x-item');
         const made = [a instanceof XItem, a.made, a.isConnected, log.splice(0).join('|')];
         a.id = 'a'; a.setAttribute('a', '5'); a.setAttribute('c', '1'); a.setAttribute('a', '6'); a.removeAttribute('a');
         const attrs = log.splice(0).join('|');
         box.appendChild(a);
         document.body.appendChild(a);
         a.remove();
         const moved = log.splice(0).join('|');
         const b = new XItem();
         const direct = [b.localName, b instanceof XItem, b.made, b.ownerDocument === document, log.splice(0).join('|')];
         box.innerHTML = '<p><x-item id=h a=1></x-item></p>';
         const parsed = [box.firstChild.firstChild instanceof XItem, log.splice(0).join('|')];
         const copy = box.firstChild.cloneNode(true);
         const cloned = [copy.firstChild instanceof XItem, copy.firstChild !== box.firstChild.firstChild, log.splice(0).join('|')];
         box.textContent = '';
         const cleared = log.splice(0).join('|');
         // An element in a tree that is not in the document is upgraded when the tree comes into the document.
         const t = document.createElement('template'); t.innerHTML = '<x-item id=t></x-item>';
         const inert = [t.content.firstChild instanceof XItem, log.length];
         box.appendChild(t.content.cloneNode(true));
         const live = [box.firstChild instanceof XItem, log.splice(0).join('|')];
         const parsedDoc = new DOMParser().parseFromString('<x-item id=p></x-item>', 'text/html');
         return [made, attrs, moved, direct, parsed, cloned, cleared, inert, live, parsedDoc.body.firstChild instanceof XItem, log.length];",
    );
    assert_eq!(
        out,
        r#"[[true,true,false,"new ?"],"a null 5 null|a 5 6 null|a 6 null null","connected a|disconnected a|connected a|disconnected a",["x-item",true,true,true,"new ?"],[true,"new h|a null 1 null|connected h"],[true,true,"new h|a null 1 null"],"disconnected h",[false,0],[true,"new t|connected t"],false,0]"#
    );
}

/// `importNode` upgrades the elements of the copy. When the copy comes into the document, an element sees the
/// class of the element after it in its `connectedCallback`.
#[test]
fn import_node_upgrades_the_copy() {
    let mut h = harness("<body><div id=box></div><template id=t><x-tab></x-tab><x-panel></x-panel></template>");
    let out = eval(
        &mut h,
        "const log = [];
         class Panel extends HTMLElement {}
         class Tab extends HTMLElement { connectedCallback() { log.push(this.nextElementSibling instanceof Panel); } }
         customElements.define('x-panel', Panel);
         customElements.define('x-tab', Tab);
         const copy = document.importNode(document.getElementById('t').content, true);
         log.push(copy.firstElementChild instanceof Tab, copy.lastElementChild instanceof Panel);
         document.getElementById('box').appendChild(copy);
         // A document that the page does not show upgrades nothing.
         const other = document.implementation.createHTMLDocument('');
         log.push(other.importNode(document.getElementById('t').content, true).firstElementChild instanceof Tab);
         return log;",
    );
    assert_eq!(out, "[true,true,true,false]");
}

#[test]
fn the_registry() {
    let mut h = harness("<body><x-late id=late></x-late>");
    h.page
        .eval(
            "window.out = {};
             customElements.whenDefined('x-late').then((c) => { out.when = [c === Late, document.getElementById('late') instanceof Late]; });
             customElements.whenDefined('nohyphen').catch((e) => { out.invalid = e.name; });
             class Late extends HTMLElement {}
             window.Late = Late;
             customElements.define('x-late', Late);
             customElements.whenDefined('x-late').then((c) => { out.again = c === Late; }); 0",
        )
        .unwrap();
    h.settle();
    let out = eval(
        &mut h,
        "const errors = [];
         const attempt = (f) => { try { f(); errors.push('no error'); } catch (e) { errors.push(e.name); } };
         attempt(() => customElements.define('x-late', class extends HTMLElement {}));
         attempt(() => customElements.define('x-other', Late));
         attempt(() => customElements.define('div', class extends HTMLElement {}));
         attempt(() => customElements.define('X-upper', class extends HTMLElement {}));
         attempt(() => customElements.define('font-face', class extends HTMLElement {}));
         attempt(() => customElements.define('x-fn', () => {}));
         attempt(() => customElements.define('x-button', class extends HTMLElement {}, { extends: 'x-other' }));
         attempt(() => new HTMLElement());
         attempt(() => HTMLElement());
         attempt(() => new (class extends HTMLElement {})());
         attempt(() => new CustomElementRegistry());
         attempt(() => new HTMLDivElement());
         // The error of a constructor goes to the error handler, and the element stays an HTMLElement.
         const seen = [];
         window.onerror = (m) => { seen.push(m); return true; };
         customElements.define('x-bad', class extends HTMLElement { constructor() { super(); throw new Error('bad constructor'); } });
         const bad = document.createElement('x-bad');
         customElements.define('x-cb', class extends HTMLElement { connectedCallback() { throw new Error('bad reaction'); } });
         document.body.appendChild(document.createElement('x-cb'));
         const root = document.createElement('div'); root.innerHTML = '<x-late></x-late>';
         const before = root.firstChild instanceof Late;
         customElements.upgrade(root);
         return [out, errors, customElements.get('x-late') === Late, customElements.get('x-none'), customElements.getName(Late), customElements.getName(Object),
                 bad.localName, seen.length, seen.every((m) => /bad/.test(m)), before, root.firstChild instanceof Late,
                 Object.prototype.toString.call(customElements), customElements instanceof CustomElementRegistry,
                 document.createElement('x-unknown') instanceof HTMLElement, document.createElement('x-unknown') instanceof HTMLUnknownElement];",
    );
    assert_eq!(
        out,
        r#"[{"invalid":"SyntaxError","when":[true,true],"again":true},["NotSupportedError","NotSupportedError","SyntaxError","SyntaxError","SyntaxError","TypeError","NotSupportedError","TypeError","TypeError","TypeError","TypeError","TypeError"],true,null,"x-late",null,"x-bad",2,true,false,true,"[object CustomElementRegistry]",true,true,false]"#
    );
}
