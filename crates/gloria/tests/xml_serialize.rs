//! The XML serialization of DOM Parsing and Serialization (section 3.2.1): `XMLSerializer`, and `innerHTML` and
//! `outerHTML` of an element of an XML document. The cases come from the steps of the standard: the namespace
//! prefix map, "generate a prefix", the declarations, and the checks of "require well-formed".

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn run(code: &str) -> String {
    let mut h = harness("<body>");
    eval(
        &mut h,
        &format!(
            "const s = new XMLSerializer(), p = new DOMParser();
             const XMLNS = 'http://www.w3.org/2000/xmlns/', XML = 'http://www.w3.org/XML/1998/namespace';
             const xml = (t) => p.parseFromString(t, 'application/xml');
             const fails = (f) => {{ try {{ f(); return 'no error'; }} catch (e) {{ return e.name; }} }};
             {code}"
        ),
    )
}

#[test]
fn an_attribute_in_a_namespace_without_a_prefix_gets_a_generated_prefix() {
    let out = run(
        "const d = document.implementation.createDocument(null, 'r', null), r = d.documentElement;
         r.setAttributeNS('urn:a', 'x', '1');
         const one = s.serializeToString(r);
         r.setAttributeNS('urn:b', 'y', '2');
         r.setAttributeNS('urn:a', 'z', '3');
         const c = r.appendChild(d.createElementNS(null, 'c'));
         c.setAttributeNS('urn:a', 'w', '4');
         c.setAttributeNS('urn:c', 'v', '5');
         return [one, s.serializeToString(r), r.outerHTML];",
    );
    let two = r#"<r xmlns:ns1=\"urn:a\" ns1:x=\"1\" xmlns:ns2=\"urn:b\" ns2:y=\"2\" ns1:z=\"3\"><c ns1:w=\"4\" xmlns:ns3=\"urn:c\" ns3:v=\"5\"/></r>"#;
    assert_eq!(out, format!(r#"["<r xmlns:ns1=\"urn:a\" ns1:x=\"1\"/>","{two}","{two}"]"#));
}

#[test]
fn an_element_without_a_declared_prefix_gets_a_declaration() {
    let out = run(
        "const x = xml('<a xmlns=\"urn:a\"/>'), a = x.documentElement;
         a.appendChild(x.createElementNS('urn:b', 'b'));
         a.appendChild(x.createElementNS(null, 'c'));
         const e = a.appendChild(x.createElementNS('urn:p', 'p:e'));
         e.appendChild(x.createElementNS('urn:p', 'f'));
         e.appendChild(x.createElementNS('urn:q', 'p:g'));
         // The prefix of the element is declared for another namespace on the element itself.
         const h = x.createElementNS('urn:p', 'p:h');
         h.setAttributeNS(XMLNS, 'xmlns:p', 'urn:other');
         return [s.serializeToString(x), s.serializeToString(h)];",
    );
    assert_eq!(
        out,
        r#"["<a xmlns=\"urn:a\"><b xmlns=\"urn:b\"/><c xmlns=\"\"/><p:e xmlns:p=\"urn:p\"><p:f/><p:g xmlns:p=\"urn:q\"/></p:e></a>","<ns1:h xmlns:ns1=\"urn:p\" xmlns:p=\"urn:other\"/>"]"#
    );
}

/// "Generate a prefix" skips a prefix that the prefix map or the element has already, as the browsers do
/// (DOM Parsing, issue 44). Each output parses again as XML.
#[test]
fn a_generated_prefix_does_not_collide() {
    let out = run(
        "const d = document.implementation.createDocument(null, null, null);
         const own = d.createElementNS(null, 'r');
         own.setAttributeNS(XMLNS, 'xmlns:ns1', 'urn:x');
         own.setAttributeNS('urn:a', 'a', '1');
         const x = xml('<r xmlns:ns1=\"urn:x\"><c/></r>');
         x.documentElement.firstChild.setAttributeNS('urn:a', 'a', '1');
         const named = d.createElementNS('urn:a', 'ns1:e');
         named.setAttributeNS('urn:b', 'b', '1');
         const element = d.createElementNS('urn:p', 'p:e');
         element.setAttributeNS('urn:q', 'p:x', '1');
         const later = d.createElementNS(null, 'r');
         later.setAttributeNS('urn:a', 'a', '1');
         later.setAttributeNS('urn:b', 'ns1:b', '2');
         const texts = [own, x, named, element, later].map((n) => s.serializeToString(n));
         const wellFormed = texts.every((t) => xml(t).getElementsByTagName('parsererror').length === 0);
         return [texts, wellFormed];",
    );
    assert_eq!(
        out,
        r#"[["<r xmlns:ns1=\"urn:x\" xmlns:ns2=\"urn:a\" ns2:a=\"1\"/>","<r xmlns:ns1=\"urn:x\"><c xmlns:ns2=\"urn:a\" ns2:a=\"1\"/></r>","<ns1:e xmlns:ns1=\"urn:a\" xmlns:ns2=\"urn:b\" ns2:b=\"1\"/>","<p:e xmlns:p=\"urn:p\" xmlns:ns1=\"urn:q\" ns1:x=\"1\"/>","<r xmlns:ns1=\"urn:a\" ns1:a=\"1\" xmlns:ns2=\"urn:b\" ns2:b=\"2\"/>"],true]"#
    );
}

#[test]
fn the_xml_prefix_is_never_declared() {
    let out = run(
        "const x = xml('<r xmlns:xml=\"http://www.w3.org/XML/1998/namespace\" xml:lang=\"en\"/>'), r = x.documentElement;
         r.setAttributeNS(XML, 'space', 'preserve');
         r.appendChild(x.createElementNS(XML, 'e'));
         return s.serializeToString(x);",
    );
    assert_eq!(out, r#""<r xml:lang=\"en\" xml:space=\"preserve\"><xml:e/></r>""#);
}

#[test]
fn a_redundant_declaration_is_dropped() {
    let out = run(
        "return [s.serializeToString(xml('<a xmlns:p=\"urn:p\"><p:b xmlns:p=\"urn:p\"/></a>')),
                 s.serializeToString(xml('<a xmlns=\"urn:a\"><b xmlns=\"urn:a\"/></a>')),
                 s.serializeToString(xml('<a xmlns:p=\"urn:p\"><b xmlns:p=\"urn:q\"><p:c/></b></a>'))];",
    );
    assert_eq!(
        out,
        r#"["<a xmlns:p=\"urn:p\"><p:b/></a>","<a xmlns=\"urn:a\"><b/></a>","<a xmlns:p=\"urn:p\"><b xmlns:p=\"urn:q\"><p:c/></b></a>"]"#
    );
}

#[test]
fn inner_and_outer_html_of_an_xml_document_are_xml() {
    let out = run(
        "const x = xml('<a xmlns=\"urn:a\" k=\"v\"><b/>t&amp;u</a>'), a = x.documentElement;
         const xh = p.parseFromString('<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><br/><p></p></body></html>', 'application/xhtml+xml');
         return [a.innerHTML, a.outerHTML, a.firstChild.outerHTML, xh.body.innerHTML,
                 document.createElement('br').outerHTML];",
    );
    assert_eq!(
        out,
        r#"["<b xmlns=\"urn:a\"/>t&amp;u","<a xmlns=\"urn:a\" k=\"v\"><b/>t&amp;u</a>","<b xmlns=\"urn:a\"/>","<br xmlns=\"http://www.w3.org/1999/xhtml\" /><p xmlns=\"http://www.w3.org/1999/xhtml\"></p>","<br>"]"#
    );
}

#[test]
fn inner_and_outer_html_require_well_formed_xml() {
    let out = run(
        "const x = xml('<r/>'), r = x.documentElement;
         const c = r.appendChild(x.createComment('a--b'));
         const comment = [fails(() => r.innerHTML), fails(() => r.outerHTML), s.serializeToString(r)];
         c.remove();
         r.appendChild(x.createComment('a-'));
         const end = fails(() => r.innerHTML);
         r.textContent = '\\u0001';
         const text = [fails(() => r.innerHTML), s.serializeToString(r)];
         r.textContent = '';
         r.setAttribute('xmlns', 'urn:x');
         const attr = [fails(() => r.outerHTML), s.serializeToString(r)];
         r.removeAttribute('xmlns');
         const colon = x.createElement('a:b');
         const name = [fails(() => colon.outerHTML), s.serializeToString(colon)];
         const decl = x.createElement('d');
         decl.setAttributeNS(XMLNS, 'xmlns:q', '');
         const empty = [fails(() => decl.outerHTML), s.serializeToString(decl)];
         const pi = x.createElement('e');
         pi.appendChild(x.createProcessingInstruction('xml', 'v'));
         const target = [fails(() => pi.innerHTML), s.serializeToString(pi)];
         return [comment, end, text, attr, name, empty, target, r.outerHTML];",
    );
    assert_eq!(
        out,
        r#"[["InvalidStateError","InvalidStateError","<r><!--a--b--></r>"],"InvalidStateError",["InvalidStateError","<r>\u0001</r>"],["InvalidStateError","<r xmlns=\"urn:x\"/>"],["InvalidStateError","<a:b/>"],["InvalidStateError","<d xmlns:q=\"\"/>"],["InvalidStateError","<e><?xml v?></e>"],"<r/>"]"#
    );
}

#[test]
fn a_deep_xml_tree_does_not_use_the_stack() {
    let out = run(
        "const x = xml('<a>'.repeat(20000) + '</a>'.repeat(20000)), a = x.documentElement;
         return [a.outerHTML.length, a.innerHTML.length, s.serializeToString(x).length];",
    );
    // 19999 elements with content (`<a>` and `</a>`) and one empty element (`<a/>`).
    assert_eq!(out, "[139997,139990,139997]");
}

#[test]
fn other_nodes() {
    let out = run(
        "const t = document.implementation.createDocumentType('r', '', 'a\"b');
         const u = document.implementation.createDocumentType('r', 'p', 's');
         let attr;
         try { attr = s.serializeToString(document.createAttribute('a')); } catch (e) { attr = e.name; }
         return [s.serializeToString(t), s.serializeToString(u), attr, s.serializeToString(document.createDocumentFragment())];",
    );
    assert_eq!(out, r#"["<!DOCTYPE r SYSTEM 'a\"b'>","<!DOCTYPE r PUBLIC \"p\" \"s\">","",""]"#);
}
