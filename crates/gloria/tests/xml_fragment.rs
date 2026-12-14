//! The XML fragment parsing algorithm (HTML, 13.4 "Parsing XML fragments"): `innerHTML`, `outerHTML`,
//! `insertAdjacentHTML`, and `Range.createContextualFragment` parse XML when the context is in an XML document.
//! The parser declares the namespaces that are in scope on the context element. Input that is not well-formed
//! gives a "SyntaxError" and changes nothing.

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
            "const p = new DOMParser();
             const xml = (t) => p.parseFromString(t, 'application/xml');
             const fails = (f) => {{ try {{ f(); return 'no error'; }} catch (e) {{ return e.name + ' ' + (e instanceof DOMException); }} }};
             const names = (n) => [...n.childNodes].map((c) => c.nodeType === 1 ? c.namespaceURI + ' ' + c.prefix + ' ' + c.localName : c.nodeName + ' ' + c.nodeValue);
             {code}"
        ),
    )
}

#[test]
fn inner_html_uses_the_default_namespace_of_the_context() {
    let out = run(
        "const r = xml('<r xmlns=\"urn:d\"><c/></r>').documentElement;
         r.innerHTML = '<a><b/></a>t&lt;<![CDATA[x<y]]><!--c--><?pi d?>';
         return [names(r), names(r.firstChild), r.innerHTML];",
    );
    assert_eq!(
        out,
        r##"[["urn:d null a","#text t<x<y","#comment c","pi d"],["urn:d null b"],"<a xmlns=\"urn:d\"><b/></a>t&lt;x&lt;y<!--c--><?pi d?>"]"##
    );
}

#[test]
fn inner_html_uses_the_prefixes_of_the_ancestors() {
    let out = run(
        "const d = xml('<r xmlns:p=\"urn:p\" xmlns=\"urn:d\"><q:m xmlns:q=\"urn:q\"><c xmlns=\"\"/></q:m></r>');
         const c = d.documentElement.firstChild.firstChild;
         c.innerHTML = '<p:a q:k=\"v\"/><b/><q:e/>';
         const a = c.firstChild;
         const attr = a.attributes[0];
         const m = d.documentElement.firstChild;
         m.innerHTML = '<f/>';
         return [names(c), attr.namespaceURI + ' ' + attr.localName + ' ' + attr.value, names(m)];",
    );
    assert_eq!(out, r#"[["urn:p p a","null null b","urn:q q e"],"urn:q k v",["urn:d null f"]]"#);
}

#[test]
fn input_that_is_not_well_formed_is_a_syntax_error_and_changes_nothing() {
    let out = run(
        "const r = xml('<r><old/></r>').documentElement;
         const bad = ['<a>', '<a></b>', '</a>', 'a & b', '&nbsp;', '<x:a/>', '<a b=c/>', '<!DOCTYPE r>', '<?xml version=\"1.0\"?>', '<a/><', '<a k=\"1\" k=\"2\"/>'];
         const errors = bad.map((t) => fails(() => { r.innerHTML = t; }));
         const outer = fails(() => { r.firstChild.outerHTML = '<a>'; });
         const adjacent = fails(() => { r.firstChild.insertAdjacentHTML('afterend', '<a'); });
         return [errors, outer, adjacent, r.innerHTML];",
    );
    assert_eq!(
        out,
        r#"[["SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true","SyntaxError true"],"SyntaxError true","SyntaxError true","<old/>"]"#
    );
}

#[test]
fn outer_html_replaces_the_element_with_xml_nodes() {
    let out = run(
        "const d = xml('<r xmlns=\"urn:d\"><old/><z/></r>'), r = d.documentElement;
         r.firstChild.outerHTML = '<n1/>text<N2 k=\"v\"></N2>';
         const f = d.createDocumentFragment();
         const e = f.appendChild(d.createElement('e'));
         e.outerHTML = '<g/>';
         return [names(r), r.outerHTML, f.firstChild.namespaceURI, f.firstChild.ownerDocument === d];",
    );
    assert_eq!(
        out,
        r##"[["urn:d null n1","#text text","urn:d null N2","urn:d null z"],"<r xmlns=\"urn:d\"><n1/>text<N2 k=\"v\"/><z/></r>","http://www.w3.org/1999/xhtml",true]"##
    );
}

#[test]
fn insert_adjacent_html_and_create_contextual_fragment_parse_xml() {
    let out = run(
        "const d = xml('<r xmlns=\"urn:d\"><m xmlns=\"urn:m\"/></r>'), r = d.documentElement, m = r.firstChild;
         m.insertAdjacentHTML('beforebegin', '<a/>');
         m.insertAdjacentHTML('afterbegin', '<b/>');
         m.insertAdjacentHTML('beforeend', '<c/>');
         m.insertAdjacentHTML('afterend', '<e/>');
         const range = d.createRange();
         range.selectNodeContents(m);
         const f = range.createContextualFragment('<i/><script>x</script>');
         return [names(r), names(m), names(f), f.ownerDocument === d,
                 fails(() => range.createContextualFragment('<i>'))];",
    );
    assert_eq!(
        out,
        r#"[["urn:d null a","urn:m null m","urn:d null e"],["urn:m null b","urn:m null c"],["urn:m null i","urn:m null script"],true,"SyntaxError true"]"#
    );
}

#[test]
fn scripts_of_an_xml_fragment_do_not_run() {
    let out = run(
        "window.ran = 0;
         const x = p.parseFromString('<html xmlns=\"http://www.w3.org/1999/xhtml\"><body/></html>', 'application/xhtml+xml');
         x.body.innerHTML = '<script>window.ran = 1</script>';
         const script = x.body.firstChild;
         document.body.appendChild(script);
         return [window.ran, script.namespaceURI, script.isConnected];",
    );
    assert_eq!(out, r#"[0,"http://www.w3.org/1999/xhtml",true]"#);
}

#[test]
fn an_html_document_still_parses_html() {
    let out = run(
        "const div = document.createElement('div');
         div.innerHTML = '<P>a<br></p><x:y/>';
         const html = div.innerHTML;
         const errors = fails(() => { div.innerHTML = '<a>'; });
         const h = document.implementation.createHTMLDocument('');
         h.body.innerHTML = '<td>x';
         return [html, errors, h.body.innerHTML];",
    );
    assert_eq!(out, r#"["<p>a<br></p><x:y></x:y>","no error","x"]"#);
}
