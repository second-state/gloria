//! The namespaces of attributes (DOM, section 4.9.2, "attribute list"). An attribute has a namespace, a prefix, and
//! a local name. The qualified-name functions find the first attribute whose qualified name matches, and the NS
//! functions find the attribute with the namespace and the local name.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const NAMES: &str = "const XLINK = 'http://www.w3.org/1999/xlink', XMLNS = 'http://www.w3.org/2000/xmlns/', XML = 'http://www.w3.org/XML/1998/namespace';
                     const parts = (a) => [a.namespaceURI, a.prefix, a.localName, a.name, a.value];
                     const all = (el) => Array.from(el.attributes, parts);";

#[test]
fn xml_document_attributes_keep_their_namespaces() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const x = new DOMParser().parseFromString('<r xmlns:p=\"urn:p\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"><e xlink:href=\"#a\" p:href=\"#b\" href=\"#c\" xml:lang=\"en\"/></r>', 'application/xml');
             const r = x.documentElement, e = r.firstChild;
             return [all(r), all(e), e.getAttribute('href'), e.getAttribute('xlink:href'), e.getAttribute('p:href'), e.getAttributeNS(XLINK, 'href'),
                     e.getAttributeNS('urn:p', 'href'), e.getAttributeNS(null, 'href'), e.getAttributeNS('', 'href'), e.getAttributeNS(XML, 'lang'),
                     e.hasAttributeNS(XLINK, 'href'), e.hasAttributeNS('urn:q', 'href'), e.hasAttribute('xlink:href'), e.getAttributeNames(),
                     e.getAttributeNodeNS('urn:p', 'href').value, e.attributes.getNamedItemNS(XLINK, 'href').name, e.attributes.getNamedItem('p:href').value,
                     e.lookupNamespaceURI('p'), e.lookupPrefix('urn:p'), e.attributes.getNamedItemNS(XLINK, 'href') === e.getAttributeNodeNS(XLINK, 'href')];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[[["http://www.w3.org/2000/xmlns/","xmlns","p","xmlns:p","urn:p"],["http://www.w3.org/2000/xmlns/","xmlns","xlink","xmlns:xlink","http://www.w3.org/1999/xlink"]],"#,
            r##"[["http://www.w3.org/1999/xlink","xlink","href","xlink:href","#a"],["urn:p","p","href","p:href","#b"],[null,null,"href","href","#c"],"##,
            r##"["http://www.w3.org/XML/1998/namespace","xml","lang","xml:lang","en"]],"#c","#a","#b","#a","#b","#c","#c","en",true,false,true,"##,
            r##"["xlink:href","p:href","href","xml:lang"],"#b","xlink:href","#b","urn:p","p",true]"##,
        )
    );
}

#[test]
fn svg_in_html_has_xlink_href() {
    let mut h = harness(r##"<body><svg><use xlink:href="#icon" href="#plain"/></svg>"##);
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const u = document.querySelector('use');
             return [all(u), u.getAttribute('xlink:href'), u.getAttributeNS(XLINK, 'href'), u.getAttribute('href'), u.outerHTML,
                     document.querySelector('svg').innerHTML];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r##"[[["http://www.w3.org/1999/xlink","xlink","href","xlink:href","#icon"],[null,null,"href","href","#plain"]],"#icon","#icon","#plain","##,
            r##""<use xlink:href=\"#icon\" href=\"#plain\"></use>","<use xlink:href=\"#icon\" href=\"#plain\"></use>"]"##,
        )
    );
}

#[test]
fn set_attribute_ns_with_two_namespaces_and_one_local_name() {
    let mut h = harness("<body><div id=d></div>");
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const d = document.getElementById('d');
             d.removeAttribute('id');
             d.setAttributeNS('urn:a', 'a:x', '1');
             d.setAttributeNS('urn:b', 'b:x', '2');
             d.setAttribute('x', '3');
             const before = all(d);
             // The same namespace and local name with another prefix changes the value and keeps the prefix.
             d.setAttributeNS('urn:a', 'z:x', '4');
             const changed = all(d);
             // setAttribute with a qualified name changes the first attribute with that qualified name.
             d.setAttribute('b:x', '5');
             const reads = [d.getAttribute('x'), d.getAttribute('a:x'), d.getAttribute('b:x'), d.getAttributeNS('urn:a', 'x'), d.getAttributeNS('urn:b', 'x'),
                            d.getAttributeNS(null, 'x'), d.attributes.length, d.hasAttribute('z:x')];
             d.removeAttributeNS('urn:a', 'x');
             const afterNs = all(d);
             d.removeAttribute('b:x');
             const afterQ = all(d);
             d.toggleAttribute('x');
             const afterToggle = all(d);
             return [before, changed, reads, afterNs, afterQ, afterToggle];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[[["urn:a","a","x","a:x","1"],["urn:b","b","x","b:x","2"],[null,null,"x","x","3"]],"#,
            r#"[["urn:a","a","x","a:x","4"],["urn:b","b","x","b:x","2"],[null,null,"x","x","3"]],"#,
            r#"["3","4","5","4","5","3",3,false],"#,
            r#"[["urn:b","b","x","b:x","5"],[null,null,"x","x","3"]],[[null,null,"x","x","3"]],[]]"#,
        )
    );
}

#[test]
fn qualified_name_lookups_lowercase_only_for_html() {
    let mut h = harness("<body><div id=d></div><svg id=s></svg>");
    let out = eval(
        &mut h,
        "const d = document.getElementById('d'), s = document.getElementById('s');
         d.removeAttribute('id');
         d.setAttributeNS('urn:a', 'P:Foo', '1');
         s.setAttribute('viewBox', '0 0 1 1');
         return [d.getAttribute('P:Foo'), d.getAttribute('p:foo'), d.hasAttribute('P:Foo'), d.getAttributeNames(), d.attributes.getNamedItem('P:Foo'),
                 d.getAttributeNS('urn:a', 'Foo'), d.getAttributeNS('urn:a', 'foo'), s.getAttribute('viewBox'), s.getAttribute('viewbox'),
                 Object.getOwnPropertyNames(d.attributes)];",
    );
    assert_eq!(out, r#"[null,null,false,["P:Foo"],null,"1",null,"0 0 1 1",null,["0"]]"#);
}

#[test]
fn attribute_nodes_follow_the_namespace() {
    let mut h = harness("<body><div id=d></div>");
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const d = document.getElementById('d');
             d.removeAttribute('id');
             const a = document.createAttributeNS('urn:a', 'a:x'); a.value = '1';
             const b = document.createAttributeNS('urn:b', 'b:x'); b.value = '2';
             const c = document.createAttribute('x'); c.value = '3';
             const r = [d.setAttributeNode(a), d.setAttributeNodeNS(b), d.setAttributeNode(c), all(d), a.ownerElement === d, b.ownerElement === d];
             // The same namespace and local name: the new object takes the place of the old one, with its prefix.
             const a2 = document.createAttributeNS('urn:a', 'q:x'); a2.value = '4';
             const old = d.setAttributeNode(a2);
             r.push(old === a, a.ownerElement, a.value, all(d), d.getAttributeNodeNS('urn:a', 'x') === a2);
             a2.value = '5';
             r.push(d.getAttributeNS('urn:a', 'x'));
             r.push(d.removeAttributeNode(b) === b, b.ownerElement, b.value, all(d));
             r.push(d.attributes.removeNamedItemNS('urn:a', 'x') === a2, all(d));
             const e = (f) => {{ try {{ f(); return 'ok'; }} catch (x) {{ return x.name; }} }};
             r.push(e(() => d.attributes.removeNamedItemNS('urn:a', 'x')), d.attributes.removeNamedItem('x') === c, all(d));
             return r;",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[null,null,null,[["urn:a","a","x","a:x","1"],["urn:b","b","x","b:x","2"],[null,null,"x","x","3"]],true,true,"#,
            r#"true,null,"1",[["urn:a","q","x","q:x","4"],["urn:b","b","x","b:x","2"],[null,null,"x","x","3"]],true,"5","#,
            r#"true,null,"2",[["urn:a","q","x","q:x","5"],[null,null,"x","x","3"]],true,[[null,null,"x","x","3"]],"NotFoundError",true,[]]"#,
        )
    );
}

#[test]
fn lookup_namespace_uri_sees_declarations_of_set_attribute_ns() {
    let mut h = harness("<body><div id=d><span></span></div>");
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const x = document.implementation.createDocument(null, 'root', null);
             const r = x.documentElement, c = r.appendChild(x.createElement('c'));
             r.setAttributeNS(XMLNS, 'xmlns:p', 'urn:p');
             r.setAttributeNS(XMLNS, 'xmlns', 'urn:default');
             const out = [c.lookupNamespaceURI('p'), c.lookupPrefix('urn:p'), c.isDefaultNamespace('urn:default'), c.lookupNamespaceURI(null),
                          r.getAttribute('xmlns:p'), r.getAttributeNS(XMLNS, 'p'), all(r)];
             r.removeAttributeNS(XMLNS, 'p');
             out.push(c.lookupNamespaceURI('p'));
             // A plain attribute 'xmlns:p' (no namespace) is not a declaration.
             r.setAttribute('xmlns:q', 'urn:q');
             out.push(c.lookupNamespaceURI('q'));
             return out;",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"["urn:p","p",true,"urn:default","urn:p","urn:p","#,
            r#"[["http://www.w3.org/2000/xmlns/","xmlns","p","xmlns:p","urn:p"],["http://www.w3.org/2000/xmlns/",null,"xmlns","xmlns","urn:default"]],null,null]"#,
        )
    );
}

#[test]
fn outer_html_serializes_the_attribute_namespaces() {
    let mut h = harness("<body><div id=d></div>");
    let out = eval(
        &mut h,
        &format!(
            "{NAMES}
             const d = document.getElementById('d');
             d.removeAttribute('id');
             d.setAttributeNS(XLINK, 'l:href', '#a');
             d.setAttributeNS(XML, 'xml:lang', 'en');
             d.setAttributeNS(XMLNS, 'xmlns:p', 'urn:p');
             d.setAttributeNS(XMLNS, 'xmlns', 'urn:d');
             d.setAttributeNS('urn:o', 'o:k', '1');
             d.setAttributeNS('urn:o', 'n', '2');
             return [d.outerHTML, d.cloneNode().outerHTML, d.isEqualNode(d.cloneNode()), all(d.cloneNode())];",
        ),
    );
    let tag = r##"<div xlink:href=\"#a\" xml:lang=\"en\" xmlns:p=\"urn:p\" xmlns=\"urn:d\" o:k=\"1\" n=\"2\"></div>"##;
    assert_eq!(
        out,
        format!(
            r##"["{tag}","{tag}",true,[["http://www.w3.org/1999/xlink","l","href","l:href","#a"],["http://www.w3.org/XML/1998/namespace","xml","lang","xml:lang","en"],["http://www.w3.org/2000/xmlns/","xmlns","p","xmlns:p","urn:p"],["http://www.w3.org/2000/xmlns/",null,"xmlns","xmlns","urn:d"],["urn:o","o","k","o:k","1"],["urn:o",null,"n","n","2"]]]"##
        )
    );
}

#[test]
fn is_equal_node_compares_namespaces() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const a = document.createElement('div'), b = document.createElement('div');
         a.setAttributeNS('urn:a', 'p:x', '1');
         b.setAttributeNS('urn:b', 'p:x', '1');
         const r = [a.isEqualNode(b)];
         b.removeAttributeNS('urn:b', 'x');
         b.setAttributeNS('urn:a', 'q:x', '1');
         r.push(a.isEqualNode(b));
         return r;",
    );
    assert_eq!(out, "[false,true]");
}

#[test]
fn css_attribute_selectors_follow_the_namespace() {
    let mut h = harness(
        "<style>span { color: rgb(0, 0, 0) } [href] { color: rgb(0, 128, 0) } [*|title] { background-color: rgb(0, 0, 255) }</style>
         <body><span id=x>x</span><span id=y>y</span>",
    );
    let out = eval(
        &mut h,
        "const x = document.getElementById('x'), y = document.getElementById('y');
         x.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#a');
         y.setAttributeNS('urn:t', 't:title', 'a');
         const read = (e) => [getComputedStyle(e).color, getComputedStyle(e).backgroundColor];
         const r = [read(x), read(y), document.querySelectorAll('[href]').length, document.querySelectorAll('[*|href]').length,
                    document.querySelectorAll('[title]').length, document.querySelectorAll('[*|title]').length, x.matches('[*|href=\"#a\"]')];
         x.setAttribute('href', '#b');
         y.removeAttributeNS('urn:t', 'title');
         r.push(read(x), read(y));
         return r;",
    );
    assert_eq!(
        out,
        concat!(
            r#"[["rgb(0, 0, 0)","rgba(0, 0, 0, 0)"],["rgb(0, 0, 0)","rgb(0, 0, 255)"],0,1,0,1,true,"#,
            r#"["rgb(0, 128, 0)","rgba(0, 0, 0, 0)"],["rgb(0, 0, 0)","rgba(0, 0, 0, 0)"]]"#,
        )
    );
}

#[test]
fn mutation_records_have_the_attribute_namespace() {
    let mut h = harness("<body><div id=d></div>");
    let out = eval(
        &mut h,
        "const d = document.getElementById('d');
         const all = new MutationObserver(() => {}), filtered = new MutationObserver(() => {});
         all.observe(d, { attributes: true, attributeOldValue: true });
         filtered.observe(d, { attributeFilter: ['x'] });
         d.setAttributeNS('urn:a', 'a:x', '1');
         d.setAttributeNS('urn:a', 'a:x', '2');
         d.setAttribute('x', '3');
         d.removeAttributeNS('urn:a', 'x');
         const show = (r) => [r.attributeName, r.attributeNamespace, r.oldValue];
         return [all.takeRecords().map(show), filtered.takeRecords().map(show)];",
    );
    assert_eq!(
        out,
        r#"[[["x","urn:a",null],["x","urn:a","1"],["x",null,null],["x","urn:a","2"]],[["x",null,null]]]"#
    );
}

#[test]
fn attribute_changed_callback_gets_the_namespace() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const calls = [];
         class C extends HTMLElement {
           static observedAttributes = ['x'];
           attributeChangedCallback(...args) { calls.push(args); }
         }
         const e = document.createElement('x-ns');
         e.setAttributeNS('urn:a', 'a:x', '1');
         e.setAttribute('x', '2');
         customElements.define('x-ns', C);
         customElements.upgrade(e);
         e.setAttributeNS('urn:a', 'b:x', '3');
         e.removeAttributeNS('urn:a', 'x');
         return calls;",
    );
    assert_eq!(out, r#"[["x",null,"1","urn:a"],["x",null,"2",null],["x","1","3","urn:a"],["x","3",null,"urn:a"]]"#);
}

#[test]
fn dataset_reads_only_attributes_without_a_namespace() {
    let mut h = harness("<body><div id=d data-a=1></div>");
    let out = eval(
        &mut h,
        "const d = document.getElementById('d');
         d.setAttributeNS('urn:a', 'p:data-b', '2');
         return [Object.keys(d.dataset), d.dataset.b];",
    );
    assert_eq!(out, r#"[["a"],null]"#);
}
