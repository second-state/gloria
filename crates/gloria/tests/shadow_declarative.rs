//! Shadow trees, item 3: a `template` element with `shadowrootmode` makes a shadow root in the parser.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_parser_makes_a_shadow_root_from_a_template() {
    let mut h = harness(
        "<body><div id=a><template shadowrootmode=open shadowrootdelegatesfocus shadowrootclonable shadowrootserializable>
           <style>p { margin-left: 9px; }</style><p id=p>shadow <slot></slot></p></template><b id=light>light</b></div>
         <div id=b><template shadowrootmode=closed><i>closed</i></template></div>
         <div id=c><template shadowrootmode=other><i>template</i></template></div>
         <div id=d><template shadowrootmode=open><u>first</u></template><template shadowrootmode=open><u>second</u></template></div>
         <a id=e><template shadowrootmode=open><u>not a host</u></template></a>
         <div id=f><p><template shadowrootmode=open><u>nested</u></template></p></div>
         <script>window.early = document.getElementById('a').shadowRoot !== null;</script>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const r = $('a').shadowRoot;
         return [
           early, r.mode, r.delegatesFocus, r.clonable, r.serializable, r.host === $('a'), $('a').children.length, $('a').querySelector('template'),
           r.getElementById('p').textContent, getComputedStyle(r.getElementById('p')).marginLeft, $('light').assignedSlot !== null,
           $('a').innerText, $('b').shadowRoot, $('b').children.length, $('b').innerText,
           $('c').shadowRoot, $('c').firstChild.localName, $('c').firstChild.content.firstChild.localName,
           $('d').shadowRoot.innerHTML, $('d').children.length, $('d').firstElementChild.content.textContent,
           $('e').firstChild.localName, $('f').shadowRoot, $('f').firstChild.shadowRoot.innerHTML,
           $('a').getHTML({ serializableShadowRoots: true }).startsWith('<template shadowrootmode=\"open\" shadowrootdelegatesfocus=\"\" shadowrootserializable=\"\" shadowrootclonable=\"\">'),
         ];",
    );
    assert_eq!(
        out,
        r#"[true,"open",true,true,true,true,1,null,"shadow ","9px",true,"shadow light",null,0,"closed",null,"template","i","<u>first</u>",1,"second","template",null,"<u>nested</u>",true]"#
    );
    h.page.check_incremental().unwrap();
}

#[test]
fn inner_html_makes_no_shadow_root_and_set_html_unsafe_makes_one() {
    let mut h = harness("<body><div id=a></div><div id=b></div><div id=c></div>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const text = '<section><template shadowrootmode=open><i>in</i><slot></slot></template><b>light</b></section>';
         $('a').innerHTML = text;
         $('b').setHTMLUnsafe(text);
         $('c').insertAdjacentHTML('beforeend', text);
         const parsed = new DOMParser().parseFromString(text, 'text/html');
         const unsafe = Document.parseHTMLUnsafe(text);
         const root = $('c').attachShadow({ mode: 'open' });
         root.setHTMLUnsafe('<div><template shadowrootmode=closed>x</template></div>');
         const shadowInner = $('b').firstChild.shadowRoot;
         shadowInner.innerHTML = '<div><template shadowrootmode=open>y</template></div>';
         return [
           $('a').firstChild.shadowRoot, $('a').firstChild.firstChild.localName,
           $('b').firstChild.shadowRoot !== null, $('b').firstChild.children.length, $('b').innerText,
           $('c').firstChild.shadowRoot, parsed.body.firstChild.shadowRoot, unsafe.body.firstChild.shadowRoot.innerHTML,
           unsafe instanceof Document, root.firstChild.childNodes.length, root.firstChild.shadowRoot,
           shadowInner.firstChild.shadowRoot, shadowInner.firstChild.firstChild.localName,
         ];",
    );
    assert_eq!(out, r#"[null,"template",true,1,"",null,null,"<i>in</i><slot></slot>",true,0,null,null,"template"]"#);
}

#[test]
fn a_script_attaches_again_the_shadow_root_of_the_parser() {
    let mut h = harness(
        "<body><x-card id=a><template shadowrootmode=open><p>from the parser</p></template><b>light</b></x-card>
         <x-card id=b><template shadowrootmode=closed><p>closed</p></template></x-card>
         <script>
           window.log = [];
           customElements.define('x-card', class extends HTMLElement {
             constructor() {
               super();
               const before = this.shadowRoot && this.shadowRoot.textContent;
               let root, error = 'no error';
               try { root = this.attachShadow({ mode: 'open' }); } catch (e) { error = e.name; }
               log.push([this.id, before, error, root ? root.childNodes.length : -1, root === this.shadowRoot]);
               if (root) root.innerHTML = '<em>from the script</em><slot></slot>';
             }
           });
         </script>",
    );
    let out = eval(
        &mut h,
        "const a = document.getElementById('a');
         let again = 'no error';
         try { a.attachShadow({ mode: 'open' }); } catch (e) { again = e.name; }
         return [log, a.innerText, again];",
    );
    // The second root of the parser has the mode `closed`: `attachShadow` with the mode `open` is an error.
    assert_eq!(
        out,
        r#"[[["a","from the parser","no error",0,true],["b",null,"NotSupportedError",-1,false]],"from the scriptlight","NotSupportedError"]"#
    );
}

#[test]
fn document_write_and_a_slow_document_make_shadow_roots() {
    let mut h = harness(
        "<body><script>document.write('<div id=w><template shadowrootmode=open><b>written</b></template></div>');</script>
         <div id=s><template shadowrootmode=open><script>window.ran = document.currentScript === null ? 'no current script' : 'ran';</script><i>after</i></template></div>",
    );
    let out = eval(
        &mut h,
        "return [document.getElementById('w').shadowRoot.innerHTML, window.ran, document.getElementById('s').shadowRoot.lastChild.localName];",
    );
    assert_eq!(out, r#"["<b>written</b>","ran","i"]"#);
}
