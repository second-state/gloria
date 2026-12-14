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
fn a_namespaced_attribute_keeps_its_qualified_name() {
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
    assert_eq!(out, r#"[true,null,"x:Foo","urn:x",true,false,"id,x:Foo,Bar",true]"#);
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
    assert_eq!(out, r#"[null,"v",true,true,"<p id=\"p\" title=\"v\" x:lang=\"\"></p>","InvalidNodeTypeError",0]"#);
}

/// `Attr` inherits from `Node` (DOM, section 4.9.2): it is a node without a parent and without children.
#[test]
fn an_attr_is_a_node() {
    let mut h = harness("<body><p id=p title=t>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p'), a = p.getAttributeNode('title'), free = document.createAttributeNS('urn:x', 'x:Free');
         const own = ['nodeName', 'nodeValue', 'textContent', 'ownerDocument', 'parentNode', 'childNodes'].filter((n) => Object.prototype.hasOwnProperty.call(Attr.prototype, n));
         const kind = [a instanceof Node, a instanceof EventTarget, Object.getPrototypeOf(Attr.prototype) === Node.prototype, Object.getPrototypeOf(Attr) === Node, own.length,
                       a.nodeType, a.nodeType === Node.ATTRIBUTE_NODE, a.nodeName, free.nodeName, a.ownerDocument === document, free.ownerDocument === document];
         const links = [a.parentNode, a.parentElement, a.firstChild, a.lastChild, a.previousSibling, a.nextSibling, a.childNodes.length, a.childNodes === a.childNodes,
                        a.childNodes instanceof NodeList, a.childNodes[0], a.hasChildNodes(), a.isConnected, a.getRootNode() === a, a.getRootNode({ composed: true }) === a,
                        a.normalize(), a.isSameNode(a), a.isSameNode(p), p.isSameNode(a)];
         a.nodeValue = 'n';
         const n = p.getAttribute('title');
         a.textContent = 'c';
         const c = [p.getAttribute('title'), a.nodeValue, a.textContent];
         a.textContent = null;
         free.nodeValue = 'f';
         const values = [n, c, p.getAttribute('title'), free.value, free.textContent];
         free.nodeValue = null;
         values.push(free.value);
         let heard = '';
         a.addEventListener('ping', (e) => { heard += e.type + e.composedPath().length + (e.target === a) + (e.currentTarget === a); });
         p.addEventListener('ping', () => { heard += 'parent'; });
         const result = a.dispatchEvent(new Event('ping', { bubbles: true, composed: true }));
         return [kind, links, values, heard, result];",
    );
    assert_eq!(
        out,
        concat!(
            r#"[[true,true,true,true,0,2,true,"title","x:Free",true,true],[null,null,null,null,null,null,0,true,true,null,false,false,true,true,null,true,false,false],"#,
            r#"["n",["c","c","c"],"","f","f",""],"ping1truetrue",true]"#
        )
    );
}

/// An `Attr` object is never a child, and it cannot have children.
#[test]
fn an_attr_has_no_place_in_a_tree() {
    let mut h = harness("<body><div id=d><b></b></div>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const d = document.getElementById('d'), b = d.firstChild, t = document.createTextNode('t');
             d.setAttribute('x', '1');
             const a = d.getAttributeNode('x'), free = document.createAttribute('y');
             const errs = errors(() => d.appendChild(a), () => d.appendChild(free), () => a.appendChild(t), () => free.appendChild(t), () => d.insertBefore(free, b),
                                 () => d.insertBefore(free, t), () => d.insertBefore(t, a), () => a.insertBefore(t, null), () => d.replaceChild(free, b), () => d.replaceChild(t, a),
                                 () => a.replaceChild(t, b), () => a.removeChild(t), () => d.removeChild(a), () => d.append(free), () => d.prepend('x', free), () => b.before(free),
                                 () => b.replaceWith(free), () => document.createDocumentFragment().append(free), () => d.appendChild({{}}));
             return [errs, d.childNodes.length, b.parentNode === d, t.parentNode, a.contains(a), a.contains(d), d.contains(a), free.contains(null), d.contains(free)];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[["HierarchyRequestError","HierarchyRequestError","HierarchyRequestError","HierarchyRequestError","HierarchyRequestError","NotFoundError","NotFoundError","#,
            r#""HierarchyRequestError","HierarchyRequestError","NotFoundError","HierarchyRequestError","NotFoundError","NotFoundError","HierarchyRequestError","#,
            r#""HierarchyRequestError","HierarchyRequestError","HierarchyRequestError","HierarchyRequestError","TypeError"],1,true,null,true,false,false,false,false]"#
        )
    );
}

/// `cloneNode`, `isEqualNode`, `importNode`, and `adoptNode` of an `Attr` object.
#[test]
fn clone_compare_import_and_adopt_an_attr() {
    let mut h = harness("<body><p id=p title=t>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p'), a = p.getAttributeNode('title');
         const copy = a.cloneNode(), deep = a.cloneNode(true);
         const cloned = [copy !== a, copy.name, copy.value, copy.ownerElement, copy.ownerDocument === document, deep.value, a.ownerElement === p];
         const ns = document.createAttributeNS('urn:x', 'x:a'), ns2 = document.createAttributeNS('urn:x', 'y:a'), other = document.createAttributeNS('urn:y', 'x:a');
         ns.value = ns2.value = other.value = 'v';
         const nsCopy = ns.cloneNode();
         const equal = [copy.isEqualNode(a), a.isEqualNode(copy), ns.isEqualNode(ns2), ns.isEqualNode(other), [nsCopy.namespaceURI, nsCopy.prefix, nsCopy.localName, nsCopy.value],
                        a.isEqualNode(p), p.isEqualNode(a), a.isEqualNode(null)];
         copy.value = 'changed';
         equal.push(copy.isEqualNode(a), a.value);
         const x = document.implementation.createDocument(null, 'r', null);
         const imported = document.importNode(x.createAttribute('Q'));
         const adopted = x.createAttribute('w');
         const back = document.adoptNode(adopted);
         const kept = document.adoptNode(a);
         return [cloned, equal, [imported.name, imported.ownerDocument === document, back === adopted, adopted.ownerDocument === document, kept === a, a.ownerElement === p]];",
    );
    assert_eq!(
        out,
        r#"[[true,"title","t",null,true,"t",true],[true,true,true,false,["urn:x","x","a","v"],false,false,false,false,"t"],["Q",true,true,true,true,true]]"#
    );
}

/// `compareDocumentPosition` with attributes (DOM, section 4.4): an element contains its attributes and precedes
/// them, the attributes of an element precede its children, and the attributes of one element are in the order of
/// the attribute list.
#[test]
fn compare_document_position_with_attributes() {
    let mut h = harness("<body><div id=d a=1 b=2><i></i></div><s c=3></s>");
    let out = eval(
        &mut h,
        "const d = document.getElementById('d'), i = d.firstChild, s = d.nextSibling;
         const a = d.getAttributeNode('a'), b = d.getAttributeNode('b'), c = s.getAttributeNode('c');
         const free = document.createAttribute('f'), other = document.createAttribute('g'), lone = document.createElement('lone');
         const pos = (x, y) => x.compareDocumentPosition(y);
         const fixed = [pos(a, a), pos(a, b), pos(b, a), pos(d, a), pos(a, d), pos(a, i), pos(i, a), pos(a, c), pos(c, a), pos(document.body, a), pos(a, document.body), pos(s, a), pos(a, s)];
         // A disconnected pair has the bits 1 and 32, and one of 2 and 4, in an order that does not change.
         const loose = [[free, d], [free, other], [a, lone], [free, a]].map(([x, y]) => [pos(x, y) & 0x39, (pos(x, y) | pos(y, x)) & 6, pos(x, y) === pos(x, y)]);
         d.removeAttribute('a');
         return [fixed, loose, pos(a, d) & 0x39, pos(free, free)];",
    );
    assert_eq!(out, r#"[[0,36,34,20,10,4,2,4,2,20,10,2,4],[[33,6,true],[33,6,true],[33,6,true],[33,6,true]],33,0]"#);
}

/// `lookupNamespaceURI`, `lookupPrefix`, and `isDefaultNamespace` (DOM, section 4.4). An `Attr` object asks its
/// element.
#[test]
fn namespace_lookups() {
    let mut h = harness("<body><p id=p>text</p>");
    let out = eval(
        &mut h,
        "const XHTML = 'http://www.w3.org/1999/xhtml';
         const x = new DOMParser().parseFromString('<r xmlns=\"urn:d\" xmlns:p=\"urn:p\"><p:c><e xmlns=\"\"/></p:c></r>', 'application/xml');
         const r = x.documentElement, c = r.firstChild, e = c.firstChild;
         const t = x.createAttribute('t');
         r.setAttributeNode(t);
         const free = x.createAttribute('u');
         const look = (n) => [n.lookupNamespaceURI(null), n.lookupNamespaceURI(''), n.lookupNamespaceURI('p'), n.lookupNamespaceURI('xml'), n.lookupNamespaceURI('xmlns'),
                              n.lookupPrefix('urn:p'), n.lookupPrefix('urn:d'), n.lookupPrefix(null), n.isDefaultNamespace('urn:d'), n.isDefaultNamespace(null), n.isDefaultNamespace('')];
         const p = document.getElementById('p');
         return [look(t), look(free), look(x), look(c), look(e), look(x.createDocumentFragment()), [p.lookupNamespaceURI(null) === XHTML, p.firstChild.isDefaultNamespace(XHTML),
                 document.lookupPrefix(XHTML), document.implementation.createDocumentType('html', '', '').lookupNamespaceURI(null), document.createElementNS('urn:q', 'q:z').lookupPrefix('urn:q')]];",
    );
    assert_eq!(
        out,
        concat!(
            r#"[["urn:d","urn:d","urn:p","http://www.w3.org/XML/1998/namespace","http://www.w3.org/2000/xmlns/","p",null,null,true,false,false],"#,
            r#"[null,null,null,null,null,null,null,null,false,true,true],"#,
            r#"["urn:d","urn:d","urn:p","http://www.w3.org/XML/1998/namespace","http://www.w3.org/2000/xmlns/","p",null,null,true,false,false],"#,
            r#"["urn:d","urn:d","urn:p","http://www.w3.org/XML/1998/namespace","http://www.w3.org/2000/xmlns/","p",null,null,true,false,false],"#,
            r#"[null,null,"urn:p","http://www.w3.org/XML/1998/namespace","http://www.w3.org/2000/xmlns/","p",null,null,false,true,true],"#,
            r#"[null,null,null,null,null,null,null,null,false,true,true],[true,true,null,null,"q"]]"#
        )
    );
}

/// `getAttributeNodeNS`, `removeAttributeNode`, `getNamedItemNS`, `removeNamedItem`, and `removeNamedItemNS`.
#[test]
fn get_and_remove_attribute_nodes() {
    let mut h = harness("<body><p id=p title=t lang=en dir=ltr hidden><q id=q class=c></q>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const p = document.getElementById('p'), q = document.getElementById('q'), map = p.attributes;
             const records = [];
             const observer = new MutationObserver((list) => {{ for (const r of list) records.push(r.attributeName + '=' + r.oldValue); }});
             observer.observe(p, {{ attributes: true, attributeOldValue: true }});
             const title = p.getAttributeNode('title');
             const got = [p.getAttributeNodeNS(null, 'title') === title, p.getAttributeNodeNS('', 'title') === title, p.getAttributeNodeNS(undefined, 'missing'),
                          map.getNamedItemNS(null, 'title') === title, map.getNamedItemNS(null, 'TITLE'), map.getNamedItemNS(null, 'missing')];
             const removed = p.removeAttributeNode(title);
             const afterNode = [removed === title, title.ownerElement, title.value, p.hasAttribute('title'), map.length];
             const lang = map.getNamedItem('lang');
             const byName = map.removeNamedItem('LANG');
             const dir = map.getNamedItem('dir');
             const byNS = map.removeNamedItemNS(null, 'dir');
             const afterMap = [byName === lang, lang.ownerElement, lang.value, byNS === dir, dir.value, p.getAttributeNames().join()];
             const errs = errors(() => p.removeAttributeNode(title), () => p.removeAttributeNode(q.getAttributeNode('class')), () => p.removeAttributeNode(document.createAttribute('id')),
                                 () => p.removeAttributeNode(p), () => p.removeAttributeNode(null), () => map.removeNamedItem('title'), () => map.removeNamedItemNS(null, 'lang'),
                                 () => map.removeNamedItemNS('urn:x', 'missing'), () => map.setNamedItemNS(q.getAttributeNode('class')), () => map.getNamedItemNS.call(q.classList, null, 'id'),
                                 () => p.getAttributeNodeNS.call(document, null, 'id'));
             // The element takes back an attribute that it removed.
             const back = p.setAttributeNode(title);
             const taken = [back, title.ownerElement === p, p.getAttribute('title'), p.getAttributeNode('title') === title];
             records.push(...observer.takeRecords().map((r) => r.attributeName + '=' + r.oldValue));
             return [got, afterNode, afterMap, errs, taken, records];",
        ),
    );
    assert_eq!(
        out,
        concat!(
            r#"[[true,true,null,true,null,null],[true,null,"t",false,4],[true,null,"en",true,"ltr","id,hidden"],"#,
            r#"["NotFoundError","NotFoundError","NotFoundError","TypeError","TypeError","NotFoundError","NotFoundError","NotFoundError","InUseAttributeError","TypeError","TypeError"],"#,
            r#"[null,true,"t",true],["title=t","lang=en","dir=ltr","title=null"]]"#
        )
    );
}

/// The names of elements and attributes follow the DOM Standard of 2025 ("valid element local name", "valid
/// attribute local name", "valid namespace prefix", "valid doctype name"). The forbidden white space is ASCII
/// white space: U+000B and U+00A0 are permitted.
#[test]
fn names_follow_the_dom_standard() {
    let mut h = harness("<body><p id=p>");
    let out = eval(
        &mut h,
        &format!(
            "{ERRORS}
             const p = document.getElementById('p'), impl = document.implementation;
             const el = (name) => () => document.createElement(name), at = (name) => () => document.createAttribute(name);
             const elementNames = errors(el('a=b'), el('a<b'), el('a\\u000Bb'), el('a\\u00A0b'), el(':a'), el('_a'), el(':'), el('\\u00E9t\\u00E9'), el('\\u00B7a'), el('e\\u00E9-1.x_'),
                                         el(''), el('1a'), el('-a'), el('.a'), el('a b'), el('a\\tb'), el('a/b'), el('a>b'), el('a\\0b'), el('\\u00E9a=b'), el('_a b'), el('=a'));
             const attributeNames = errors(at('1a'), at('-'), at('a<b'), at('a\\u000Bb'), at('a:b'), at(''), at('a=b'), at('a b'), at('a\\rb'), at('a\\fb'), at('a/b'), at('a>b'), at('a\\0b'));
             const ns = (n, name) => () => document.createElementNS(n, name);
             const nsErrors = errors(ns('urn:x', 'p:a'), ns('urn:x', 'p:a:b'), ns('urn:x', 'p<:a'), ns('urn:x', '1a'), ns('urn:x', 'p:1a'), ns('urn:x', ':a'), ns('urn:x', 'a:'),
                                     ns('urn:x', 'p b:a'), ns(null, 'p:a'), ns('', 'p:a'), ns('urn:x', 'xml:a'), ns('http://www.w3.org/2000/xmlns/', 'a'), ns('urn:x', 'xmlns'),
                                     ns('http://www.w3.org/2000/xmlns/', 'xmlns'));
             const made = document.createElementNS('urn:x', 'p:a:b');
             const set = (f) => () => f(p);
             const attrErrors = errors(set((e) => e.setAttribute('a\\u000Bb', '1')), set((e) => e.setAttribute('1:a', '1')), set((e) => e.setAttribute('a b', '1')),
                                       set((e) => e.setAttribute('a=b', '1')), set((e) => e.toggleAttribute('a>b')), set((e) => e.toggleAttribute('2x')),
                                       set((e) => e.setAttributeNS('urn:x', 'q:Na', '1')), set((e) => e.setAttributeNS(null, 'q:a', '1')), set((e) => e.setAttributeNS('urn:x', 'q:a b', '1')),
                                       set((e) => e.setAttributeNS('urn:x', 'xmlns', '1')), set((e) => e.setAttributeNS.call(document, null, 'a b', '1')));
             const docErrors = errors(() => impl.createDocumentType('', '', ''), () => impl.createDocumentType('1a:b:c', '', ''), () => impl.createDocumentType('a\\u000Bb', '', ''),
                                      () => impl.createDocumentType('a b', '', ''), () => impl.createDocumentType('a>', '', ''), () => impl.createDocumentType('a\\0', '', ''),
                                      () => impl.createDocument('urn:x', 'a=b', null), () => impl.createDocument('urn:x', '1a', null), () => impl.createDocument(null, 'p:a', null),
                                      () => impl.createDocument('urn:x', '', null));
             const doctype = impl.createDocumentType('html', '', '');
             let kept = 'none';
             try {{ impl.createDocument(null, 'p:a', doctype); }} catch (e) {{ kept = e.name + ' ' + (doctype.ownerDocument === document) + ' ' + doctype.parentNode; }}
             return [elementNames, attributeNames, nsErrors, [made.prefix, made.localName, made.tagName], attrErrors, p.getAttributeNames().join(), docErrors, kept];",
        ),
    );
    let (ok, ice, nse) = ("\"ok\"", "\"InvalidCharacterError\"", "\"NamespaceError\"");
    let list = |items: &[(&str, usize)]| items.iter().flat_map(|(s, n)| std::iter::repeat_n(*s, *n)).collect::<Vec<_>>().join(",");
    let expected = [
        list(&[(ok, 10), (ice, 12)]),
        list(&[(ok, 5), (ice, 8)]),
        // `p<` is a valid namespace prefix.
        list(&[(ok, 3), (ice, 5), (nse, 5), (ok, 1)]),
        r#""p","a:b","p:a:b""#.to_string(),
        list(&[(ok, 2), (ice, 3), (ok, 2), (nse, 1), (ice, 1), (nse, 1), ("\"TypeError\"", 1)]),
    ];
    let docs = list(&[(ok, 3), (ice, 3), (ok, 1), (ice, 1), (nse, 1), (ok, 1)]);
    assert_eq!(
        out,
        format!("[[{}],[{}],[{}],[{}],[{}],\"id,a\\u000bb,1:a,2x,q:Na\",[{docs}],\"NamespaceError true null\"]", expected[0], expected[1], expected[2], expected[3], expected[4])
    );
}

/// An `Attr` object that a script holds stays alive with its listeners and its child list, also after its element
/// went away. Run with `GLORIA_GC_STRESS=1`.
#[test]
fn a_held_attr_survives_the_collector() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const make = () => { const el = document.createElement('p'); el.setAttribute('x', '1'); return el.getAttributeNode('x'); };
         const a = make(), free = document.createAttribute('y');
         free.value = 'kept';
         const list = a.childNodes;
         let heard = 0;
         a.addEventListener('ping', () => { heard++; });
         let junk = [];
         for (let i = 0; i < 20000; i++) junk.push({ i, s: 'x' + i });
         junk = null;
         a.dispatchEvent(new Event('ping'));
         a.ownerElement.removeAttribute('x');
         for (let i = 0; i < 20000; i++) junk = [i, 'y' + i];
         a.dispatchEvent(new Event('ping'));
         return [heard, a.value, a.ownerElement, a.childNodes === list, free.value, free.ownerDocument === document];",
    );
    assert_eq!(out, r#"[2,"1",null,true,"kept",true]"#);
}
