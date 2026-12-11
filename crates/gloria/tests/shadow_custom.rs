//! Shadow trees, item 6: custom elements with a shadow tree.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A custom element that makes its shadow tree in the constructor, with a custom element in the shadow tree.
const CLASSES: &str = "window.log = [];
    class XInner extends HTMLElement {
      constructor() { super(); log.push('new inner'); }
      connectedCallback() { log.push('inner connected ' + this.isConnected + ' ' + (this.getRootNode() instanceof ShadowRoot)); }
      disconnectedCallback() { log.push('inner disconnected'); }
    }
    class XOuter extends HTMLElement {
      static observedAttributes = ['label'];
      constructor() {
        super();
        log.push('new outer ' + this.id);
        this.attachShadow({ mode: 'open' }).innerHTML = '<style>:host { display: block; margin-left: 4px; } span { margin-left: 6px; }</style><span id=label></span><x-inner></x-inner><slot></slot>';
      }
      attributeChangedCallback(name, old, value) { this.shadowRoot.getElementById('label').textContent = value; }
      connectedCallback() { log.push('outer connected ' + this.id); }
      disconnectedCallback() { log.push('outer disconnected ' + this.id); }
    }";

#[test]
fn the_constructor_attaches_a_shadow_root_during_the_parse_and_the_upgrade() {
    let mut h = harness(&format!(
        "<body><x-outer id=early label=one>light</x-outer>
         <script>{CLASS}
           customElements.define('x-inner', XInner);
           customElements.define('x-outer', XOuter);
           window.upgraded = log.splice(0);
         </script>
         <x-outer id=late label=two><b>child</b></x-outer>",
        CLASS = CLASSES
    ));
    // The shadow tree of the host is in the document when the constructor fills it: the reactions of the inner
    // element run before the constructor of the host returns.
    let out = eval(
        &mut h,
        "const early = document.getElementById('early'), late = document.getElementById('late');
         return [
           upgraded, log.splice(0), early.shadowRoot.getElementById('label').textContent, late.shadowRoot.getElementById('label').textContent,
           early.shadowRoot.querySelector('x-inner') instanceof XInner, early.innerText, late.innerText,
           getComputedStyle(early).marginLeft, getComputedStyle(late.shadowRoot.getElementById('label')).marginLeft,
           document.querySelectorAll('x-inner').length, early.matches(':defined'), early.shadowRoot.querySelector('x-inner').matches(':defined'),
         ];",
    );
    assert_eq!(
        out,
        r#"[["new outer early","new inner","inner connected true true","outer connected early"],["new outer late","new inner","inner connected true true","outer connected late"],"one","two",true,"onelight","twochild","4px","6px",0,true,true]"#
    );
    h.page.check_incremental().unwrap();
}

#[test]
fn the_reactions_run_for_the_elements_of_a_shadow_tree() {
    let mut h = harness(&format!("<body><div id=box></div><script>{CLASSES} customElements.define('x-inner', XInner); customElements.define('x-outer', XOuter);</script>"));
    let out = eval(
        &mut h,
        "const box = document.getElementById('box');
         // An element of a shadow tree that is not in the document has no upgrade.
         const el = document.createElement('x-outer'); el.id = 'made';
         const made = log.splice(0);
         box.appendChild(el); const connected = log.splice(0);
         el.remove(); const removed = log.splice(0);
         box.innerHTML = '<x-outer id=parsed label=p></x-outer>'; const parsed = log.splice(0);
         const copy = box.firstChild.cloneNode(true); const cloned = [copy.shadowRoot !== null, copy.shadowRoot !== box.firstChild.shadowRoot, log.splice(0)];
         // An element in a shadow tree whose definition comes later.
         const host = document.createElement('div'); box.appendChild(host);
         host.attachShadow({ mode: 'open' }).innerHTML = '<x-late></x-late>';
         const before = host.shadowRoot.firstChild.constructor === HTMLElement;
         customElements.define('x-late', class extends HTMLElement { constructor() { super(); log.push('new late'); } connectedCallback() { log.push('late connected'); } });
         // `disabledFeatures` stops `attachShadow` for the elements of the class.
         customElements.define('x-plain', class extends HTMLElement { static disabledFeatures = ['internals', 'shadow']; });
         let disabled = 'no error';
         try { document.createElement('x-plain').attachShadow({ mode: 'open' }); } catch (e) { disabled = e.name; }
         return [made, connected, removed, parsed, cloned, before, log.splice(0), disabled];",
    );
    assert_eq!(
        out,
        r#"[["new outer "],["outer connected made","new inner","inner connected true true"],["outer disconnected made","inner disconnected"],["new outer parsed","new inner","inner connected true true","outer connected parsed"],[true,true,["new outer parsed"]],true,["new late","late connected"],"NotSupportedError"]"#
    );
}
