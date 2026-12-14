//! `Attr` objects: `createAttribute`, `createAttributeNS`, an attribute without an element, `setAttributeNode`,
//! `setAttributeNodeNS`, `setNamedItem`, and one object for each attribute of an element (DOM, sections 4.5 and 4.9).

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The name of the exception of each call, or "ok".
const ERRORS: &str = "const errors = (...fs) => fs.map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } });";

#[test]
fn create_attribute_validates_and_lowercases_the_name() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const a = document.createAttribute('Data-X');
             const x = document.implementation.createDocument(null, 'root', null);
             const b = x.createAttribute('Data-X');
             const k = document.createAttribute('\\u212Aey');
             return [a instanceof Attr, a.name, a.localName, a.nodeName, a.value, a.ownerElement, a.ownerDocument === document, a.namespaceURI, a.prefix,
                     a.specified, b.name, b.ownerDocument === x, k.name === '\\u212Aey', document.createAttribute(':a:').name,
                     errors(() => document.createAttribute(''), () => document.createAttribute('a b'), () => document.createAttribute('a=b'),
                            () => document.createAttribute('a/b'), () => document.createAttribute('a>'), () => document.createAttribute('a\\0'),
                            () => document.createAttribute('1a'), () => document.createAttribute('-'), () => document.createAttribute.call(document.body, 'a'))];",
        ),
    );
    assert_eq!(
        out,
        r#"[true,"data-x","data-x","data-x","",null,true,null,null,true,"Data-X",true,true,":a:",["InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","ok","ok","TypeError"]]"#
    );
}

#[test]
fn create_attribute_ns_validates_and_extracts() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const XML = 'http://www.w3.org/XML/1998/namespace', XMLNS = 'http://www.w3.org/2000/xmlns/';
             const parts = (a) => [a.namespaceURI, a.prefix, a.localName, a.name];
             const make = (ns, name) => document.createAttributeNS(ns, name);
             return [parts(make('urn:x', 'p:Foo')), parts(make('', 'Foo')), parts(make(undefined, 'a')), parts(make(XML, 'xml:lang')),
                     parts(make(XMLNS, 'xmlns')), parts(make(XMLNS, 'xmlns:p')), parts(make('urn:x', 'a:b:c')), make('urn:x', 'p:q').ownerDocument === document,
                     errors(() => make('urn:x', ''), () => make('urn:x', ':a'), () => make('urn:x', 'a:'), () => make('urn:x', 'a b:c'), () => make('urn:x', 'p:a=b'),
                            () => make(null, 'p:a'), () => make('', 'p:a'), () => make('urn:x', 'xml:a'), () => make('urn:x', 'xmlns'),
                            () => make('urn:x', 'xmlns:a'), () => make(XMLNS, 'a'), () => make(XMLNS, 'p:a'), () => make(null, 'xmlns'))];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[["urn:x","p","Foo","p:Foo"],[null,null,"Foo","Foo"],[null,null,"a","a"],["http://www.w3.org/XML/1998/namespace","xml","lang","xml:lang"],"#,
            r#"["http://www.w3.org/2000/xmlns/",null,"xmlns","xmlns"],["http://www.w3.org/2000/xmlns/","xmlns","p","xmlns:p"],["urn:x","a","b:c","a:b:c"],true,"#,
            r#"["InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","InvalidCharacterError","NamespaceError","NamespaceError","#,
            r#""NamespaceError","NamespaceError","NamespaceError","NamespaceError","NamespaceError","NamespaceError"]]"#
        )
    );
}

#[test]
fn an_attribute_without_an_element_keeps_its_value() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const a = document.createAttribute('title');
         a.value = 'one';
         const before = [a.value, a.nodeValue, a.ownerElement];
         a.nodeValue = 2;
         return [before, a.value];",
    );
    assert_eq!(out, r#"[["one","one",null],"2"]"#);
}

#[test]
fn set_attribute_node_attaches_the_attribute() {
    let mut h = harness("<body><p id=p title=old>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const p = document.getElementById('p'), q = document.createElement('q');
             const old = p.getAttributeNode('title');
             const a = document.createAttribute('TITLE');
             a.value = 'new';
             const result = p.setAttributeNode(a);
             const attached = [result === old, a.ownerElement === p, p.getAttribute('title'), p.getAttributeNode('title') === a, p.getAttributeNode('TITLE') === a,
                               p.attributes.title === a, old.ownerElement, old.value, old.ownerDocument === document];
             const again = p.setAttributeNode(a) === a;
             a.value = 'changed';
             const live = p.getAttribute('title');
             const used = errors(() => q.setAttributeNode(a), () => q.attributes.setNamedItem(a), () => p.setAttributeNode({{}}), () => p.setAttributeNode(null));
             // The element removes the attribute: the object keeps its last value.
             p.removeAttribute('title');
             const removed = [a.ownerElement, a.value, p.hasAttribute('title')];
             a.value = 'free';
             const free = [p.hasAttribute('title'), a.value];
             // Another element takes it.
             const none = q.setAttributeNodeNS(a);
             const taken = [none, a.ownerElement === q, q.getAttribute('title'), q.attributes[0] === a, q.attributes.item(0) === a];
             const b = document.createAttribute('lang');
             b.value = 'en';
             const named = [q.attributes.setNamedItem(b), q.getAttribute('lang'), q.attributes.setNamedItemNS(b) === b, b.ownerElement === q];
             return [attached, again, live, used, removed, free, taken, named];",
        ),
    );
    assert_eq!(
        out,
        r#"[[true,true,"new",true,true,true,null,"old",true],true,"changed",["InUseAttributeError","InUseAttributeError","TypeError","TypeError"],[null,"changed",false],[false,"free"],[null,true,"free",true,true],[null,"en",true,true]]"#
    );
}

#[test]
fn a_namespaced_attribute_attaches_with_its_local_name() {
    let mut h = harness("<body><p id=p>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p');
         const a = document.createAttributeNS('urn:x', 'x:Foo');
         a.value = 'v';
         p.setAttributeNodeNS(a);
         const b = document.createAttributeNS(null, 'Bar');
         p.setAttributeNode(b);
         // An HTML element in an HTML document reads the names in lower case: 'Foo' is not 'foo'.
         return [p.attributes[1] === a, p.getAttributeNode('Foo'), a.name, a.namespaceURI, a.ownerElement === p, p.hasAttribute('bar'), p.getAttributeNames().join(),
                 b.ownerElement === p];",
    );
    assert_eq!(out, r#"[true,null,"x:Foo","urn:x",true,false,"id,Foo,Bar",true]"#);
}

#[test]
fn an_xml_document_makes_attributes_too() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const x = document.implementation.createDocument('urn:x', 'Root', null);
         const a = x.createAttribute('Mixed');
         a.value = '1';
         const r = x.documentElement;
         r.setAttributeNode(a);
         const n = x.createAttributeNS('urn:y', 'y:z');
         const moved = document.body.setAttributeNode(x.createAttribute('From-X'));
         return [a.name, a.ownerDocument === x, r.getAttribute('Mixed'), r.getAttributeNode('Mixed') === a, r.getAttribute('mixed'), n.prefix, n.ownerDocument === x,
                 moved, document.body.attributes[document.body.attributes.length - 1].ownerDocument === document, document.body.getAttributeNode('From-X'), new XMLSerializer().serializeToString(r)];",
    );
    assert_eq!(out, r#"["Mixed",true,"1",true,null,"y",true,null,true,null,"<Root xmlns=\"urn:x\" Mixed=\"1\"/>"]"#);
}

#[test]
fn one_object_for_each_attribute() {
    let mut h = harness("<body><p id=p a=1 b=2>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p');
         const a = p.attributes[1];
         const same = [a === p.getAttributeNode('a'), a === p.attributes.a, a === p.attributes.getNamedItem('A'), p.attributes[0] === p.attributes.item(0)];
         p.setAttribute('a', '3');
         const set = [a.value, a === p.getAttributeNode('a')];
         p.toggleAttribute('a');
         const gone = [a.ownerElement, a.value, p.getAttributeNode('a')];
         p.setAttribute('a', '4');
         return [same, set, gone, a.ownerElement, p.getAttributeNode('a') === a, p.getAttributeNode('a').value];",
    );
    assert_eq!(out, r#"[[true,true,true,true],["3",true],[null,"3",null],null,false,"4"]"#);
}

/// A script changes `Attr.prototype`, `Document.prototype`, `Element.prototype`, and `NamedNodeMap.prototype`, and
/// it gives an `Attr` object own properties. The bindings read the state of the attribute from Rust: the result
/// stays what the standard says.
#[test]
fn a_page_that_changes_the_prototypes_does_not_change_the_bindings() {
    let mut h = harness("<body><p id=p>");
    let out = eval(
        &mut h,
        "const create = Document.prototype.createAttribute, createNS = Document.prototype.createAttributeNS;
         const setNode = Element.prototype.setAttributeNode, setItem = NamedNodeMap.prototype.setNamedItem;
         const attributes = Object.getOwnPropertyDescriptor(Element.prototype, 'attributes').get;
         const value = Object.getOwnPropertyDescriptor(Attr.prototype, 'value'), owner = Object.getOwnPropertyDescriptor(Attr.prototype, 'ownerElement').get;
         let calls = 0;
         const fake = { get() { calls++; return 'id'; }, set() { calls++; }, configurable: true };
         for (const name of ['name', 'localName', 'value', 'nodeValue', 'ownerElement', 'namespaceURI', 'prefix', 'ownerDocument']) Object.defineProperty(Attr.prototype, name, fake);
         for (const [proto, names] of [[Document.prototype, ['createAttribute', 'createAttributeNS', 'createElement']],
                                       [Element.prototype, ['setAttribute', 'getAttribute', 'setAttributeNode', 'hasAttribute']],
                                       [NamedNodeMap.prototype, ['getNamedItem', 'setNamedItem', 'item']]]) {
           for (const name of names) proto[name] = () => { calls++; return null; };
         }
         const p = document.getElementById('p');
         const a = create.call(document, 'Title');
         Object.defineProperty(a, 'localName', { value: 'id' });
         Object.defineProperty(a, 'value', { value: 'own' });
         value.set.call(a, 'v');
         const old = setNode.call(p, a);
         const b = createNS.call(document, 'urn:x', 'x:lang');
         Object.defineProperty(b, 'ownerElement', { value: document.body });
         setItem.call(attributes.call(p), b);
         let rangeError = 'none';
         try { new StaticRange({ startContainer: a, startOffset: 0, endContainer: p, endOffset: 0 }); } catch (e) { rangeError = e.name; }
         return [old, value.get.call(a), owner.call(a) === p, owner.call(b) === p, p.outerHTML, rangeError, calls];",
    );
    assert_eq!(out, r#"[null,"v",true,true,"<p id=\"p\" title=\"v\" lang=\"\"></p>","InvalidNodeTypeError",0]"#);
}
