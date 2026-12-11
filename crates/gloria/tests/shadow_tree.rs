//! Shadow trees, item 1: `attachShadow`, `ShadowRoot`, and the tree functions of the DOM with shadow trees.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The name of the error that a function throws.
const THROWS: &str = "const throws = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };";

#[test]
fn attach_shadow_makes_a_shadow_root() {
    let mut h = harness("<body><div id=a></div><div id=b></div><x-a id=c></x-a><input id=i><a id=l></a>");
    let out = eval(
        &mut h,
        &format!(
            "{THROWS}
         const $ = (id) => document.getElementById(id);
         const r = $('a').attachShadow({{ mode: 'open' }});
         const c = $('b').attachShadow({{ mode: 'closed', delegatesFocus: true, slotAssignment: 'manual', clonable: true, serializable: true }});
         const x = $('c').attachShadow({{ mode: 'open' }});
         return [
           r instanceof ShadowRoot, r instanceof DocumentFragment, r.nodeType, r.nodeName, String(r),
           r.host === $('a'), r.mode, r.delegatesFocus, r.slotAssignment, r.clonable, r.serializable,
           $('a').shadowRoot === r, $('b').shadowRoot, c.mode, c.host === $('b'), c.delegatesFocus, c.slotAssignment, c.clonable, c.serializable,
           x.host.localName, r.parentNode, r.ownerDocument === document,
           throws(() => $('a').attachShadow({{ mode: 'open' }})), throws(() => $('i').attachShadow({{ mode: 'open' }})),
           throws(() => $('l').attachShadow({{ mode: 'open' }})), throws(() => $('c').attachShadow()),
           throws(() => document.createElement('div').attachShadow({{ mode: 'x' }})), throws(() => document.createElement('div').attachShadow({{}})),
           throws(() => new ShadowRoot()), throws(() => ShadowRoot.prototype.host),
           throws(() => document.createElementNS('http://www.w3.org/2000/svg', 'div').attachShadow({{ mode: 'open' }})),
         ];"
        ),
    );
    assert_eq!(
        out,
        r##"[true,true,11,"#document-fragment","[object ShadowRoot]",true,"open",false,"named",false,false,true,null,"closed",true,true,"manual",true,true,"x-a",null,true,"NotSupportedError","NotSupportedError","NotSupportedError","TypeError","TypeError","TypeError","TypeError","TypeError","NotSupportedError"]"##
    );
}

#[test]
fn the_tree_functions_stop_at_a_shadow_root() {
    let mut h = harness("<body><div id=host><p id=light>light</p></div><p id=out></p>");
    let out = eval(
        &mut h,
        "const host = document.getElementById('host'), light = document.getElementById('light');
         const r = host.attachShadow({ mode: 'open' });
         r.innerHTML = '<span id=in class=c>shadow</span><div id=light>same id</div>';
         const inner = r.firstChild;
         const free = document.createElement('div');
         const fr = free.attachShadow({ mode: 'open' });
         fr.appendChild(document.createElement('b'));
         return [
           inner.getRootNode() === r, inner.getRootNode({ composed: true }) === document, r.getRootNode() === r,
           r.getRootNode({ composed: true }) === document, fr.firstChild.getRootNode({ composed: true }) === free, light.getRootNode() === document,
           inner.isConnected, r.isConnected, fr.isConnected, fr.firstChild.isConnected,
           host.contains(inner), r.contains(inner), document.contains(inner), document.contains(r),
           (host.compareDocumentPosition(inner) & 1) === 1, (r.compareDocumentPosition(inner) & 16) === 16,
           inner.parentNode === r, inner.parentElement, r.childNodes.length, host.childNodes.length, host.children.length,
           document.getElementById('in'), document.querySelector('.c'), document.querySelectorAll('span').length, host.querySelector('span'),
           document.getElementsByClassName('c').length, document.getElementsByTagName('span').length,
           document.getElementById('light') === light, r.getElementById('light') === r.lastChild, r.getElementById('in') === inner,
           r.querySelector('.c') === inner, r.querySelectorAll('span, div').length, r.querySelector('p'),
           inner.matches('.c'), inner.closest('div'), inner.closest('span') === inner, r.firstElementChild === inner, r.childElementCount,
           host.textContent, r.textContent, host.innerHTML, r.innerHTML, host.outerHTML.includes('shadow'),
         ];",
    );
    assert_eq!(
        out,
        r#"[true,true,true,true,true,true,true,true,false,false,false,true,false,false,true,true,true,null,2,1,1,null,null,0,null,0,0,true,true,true,true,2,null,true,null,true,true,2,"light","shadowsame id","<p id=\"light\">light</p>","<span id=\"in\" class=\"c\">shadow</span><div id=\"light\">same id</div>",false]"#
    );
}

#[test]
fn clone_node_copies_a_shadow_root_that_is_clonable() {
    let mut h = harness("<body><div id=a><i>x</i></div><div id=b><i>y</i></div>");
    let out = eval(
        &mut h,
        "const a = document.getElementById('a'), b = document.getElementById('b');
         a.attachShadow({ mode: 'open', clonable: true, delegatesFocus: true, serializable: true }).innerHTML = '<slot></slot><b>s</b>';
         b.attachShadow({ mode: 'open' }).innerHTML = '<b>s</b>';
         const deep = a.cloneNode(true), flat = a.cloneNode(false), other = b.cloneNode(true);
         const r = deep.shadowRoot;
         return [
           r !== null && r !== a.shadowRoot, r.innerHTML, r.mode, r.clonable, r.delegatesFocus, r.serializable, r.host === deep,
           deep.innerHTML, deep.firstChild.assignedSlot === r.firstChild,
           flat.shadowRoot !== null && flat.shadowRoot.innerHTML, flat.childNodes.length, other.shadowRoot, other.innerHTML,
           document.importNode(a, true).shadowRoot.innerHTML,
         ];",
    );
    assert_eq!(
        out,
        r#"[true,"<slot></slot><b>s</b>","open",true,true,true,true,"<i>x</i>",true,"<slot></slot><b>s</b>",0,null,"<i>y</i>","<slot></slot><b>s</b>"]"#
    );
}

#[test]
fn get_html_writes_the_shadow_roots_that_the_options_name() {
    let mut h = harness("<body><div id=a><i>x</i></div>");
    let out = eval(
        &mut h,
        &format!(
            "{THROWS}
         const a = document.getElementById('a');
         const r = a.attachShadow({{ mode: 'open', serializable: true, delegatesFocus: true }});
         r.innerHTML = '<p>s</p><div id=n></div>';
         const closed = r.lastChild.attachShadow({{ mode: 'closed' }});
         closed.innerHTML = '<u>c</u>';
         return [
           a.getHTML(), a.getHTML({{ serializableShadowRoots: true }}), a.getHTML({{ shadowRoots: [closed, r] }}),
           r.getHTML(), r.getHTML({{ shadowRoots: [closed] }}), document.body.getHTML({{ serializableShadowRoots: true }}).length > 60,
           throws(() => a.getHTML({{ shadowRoots: [a] }})), a.innerHTML, a.outerHTML,
         ];"
        ),
    );
    assert_eq!(
        out,
        r#"["<i>x</i>","<template shadowrootmode=\"open\" shadowrootdelegatesfocus=\"\" shadowrootserializable=\"\"><p>s</p><div id=\"n\"></div></template><i>x</i>","<template shadowrootmode=\"open\" shadowrootdelegatesfocus=\"\" shadowrootserializable=\"\"><p>s</p><div id=\"n\"><template shadowrootmode=\"closed\"><u>c</u></template></div></template><i>x</i>","<p>s</p><div id=\"n\"></div>","<p>s</p><div id=\"n\"><template shadowrootmode=\"closed\"><u>c</u></template></div>",true,"TypeError","<i>x</i>","<div id=\"a\"><i>x</i></div>"]"#
    );
}

#[test]
fn a_node_in_a_shadow_tree_stays_alive_through_the_host() {
    let mut h = harness("<body><div id=host></div>");
    eval(
        &mut h,
        "const r = document.getElementById('host').attachShadow({ mode: 'closed' });
         r.innerHTML = '<slot name=s></slot><p class=keep>text</p>';
         r.lastChild.mark = 'kept';
         r.mark = 'root';
         const light = document.createElement('b'); light.slot = 's'; light.mark = 'light';
         document.getElementById('host').appendChild(light);
         window.probe = new WeakRef(r);
         return 0;",
    );
    // The script has no reference to the shadow root. Only the host keeps it.
    h.page.gc();
    h.page.gc();
    let out = eval(
        &mut h,
        "const r = probe.deref();
         const light = document.getElementById('host').firstChild;
         return [r !== undefined && r.mark, r.lastChild.mark, r.host.id, light.assignedSlot, light.mark, r.firstChild.assignedNodes()[0] === light];",
    );
    assert_eq!(out, r#"["root","kept","host",null,"light",true]"#);
}
