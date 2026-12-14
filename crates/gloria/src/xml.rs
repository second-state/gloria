//! A parser and a serializer for XML documents (`DOMParser`, `XMLHttpRequest.responseXML`, `XMLSerializer`).
//!
//! The parser does not validate. It reads elements, attributes, text, CDATA sections, comments, processing
//! instructions, the five predefined entities, numeric character references, and namespaces by prefix.
//! It reads a document type declaration and skips its internal subset: an entity that the subset declares is an
//! error at its use. A CDATA section becomes a text node.

use crate::dom::{Attr, Dom, DomTree, NodeId, NodeKind};
use html5ever::{LocalName, Namespace, Prefix, QualName};

pub const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";
/// The namespace of the root element of a document that reports a parse error. Firefox uses the same name.
pub const PARSER_ERROR_NS: &str = "http://www.mozilla.org/newlayout/xml/parsererror.xml";

/// An error of the parser: the message, and the line and the column of the input. Both start at 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub message: String,
    pub line: u32,
    pub column: u32,
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    doc: NodeId,
    /// The namespace declarations that are in scope: the prefix (empty for the default namespace) and the name.
    scope: Vec<(String, String)>,
}

type Res<T> = Result<T, String>;

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == ':' || !c.is_ascii()
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.' || c == '\u{b7}'
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, s: &str) -> Res<()> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(format!("expected '{s}'"))
        }
    }

    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
        self.pos != start
    }

    /// Reads the text before `end` and the end mark.
    fn until(&mut self, end: &str, what: &str) -> Res<&'a str> {
        let rest = self.rest();
        match rest.find(end) {
            Some(i) => {
                self.pos += i + end.len();
                Ok(&rest[..i])
            }
            None => {
                self.pos = self.text.len();
                Err(format!("{what} has no end"))
            }
        }
    }

    fn name(&mut self) -> Res<&'a str> {
        let rest = self.rest();
        if !rest.chars().next().is_some_and(is_name_start) {
            return Err("expected a name".to_string());
        }
        let len = rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
        self.pos += len;
        Ok(&rest[..len])
    }

    /// Reads a reference after its `&`. Returns the character.
    fn reference(&mut self) -> Res<char> {
        let body = self.until(";", "the reference")?;
        let code = match body {
            "lt" => return Ok('<'),
            "gt" => return Ok('>'),
            "amp" => return Ok('&'),
            "apos" => return Ok('\''),
            "quot" => return Ok('"'),
            _ => match body.strip_prefix("#x") {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => body.strip_prefix('#').and_then(|dec| dec.parse::<u32>().ok()),
            },
        };
        match code.and_then(char::from_u32).filter(|c| *c != '\0') {
            Some(c) => Ok(c),
            None if body.starts_with('#') => Err(format!("the character reference '&{body};' is not valid")),
            None => Err(format!("the entity '&{body};' is not defined")),
        }
    }

    fn attribute_value(&mut self) -> Res<String> {
        let quote = match self.peek() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err("expected a quoted attribute value".to_string()),
        };
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else { return Err("the attribute value has no end".to_string()) };
            self.pos += c.len_utf8();
            match c {
                c if c == quote => return Ok(out),
                '<' => return Err("'<' is not allowed in an attribute value".to_string()),
                '&' => out.push(self.reference()?),
                '\t' | '\n' | '\r' => out.push(' '),
                c => out.push(c),
            }
        }
    }

    /// The namespace of a prefix. The empty prefix gives the default namespace.
    fn namespace(&self, prefix: &str) -> Option<&str> {
        match prefix {
            "xml" => Some(XML_NS),
            "xmlns" => Some(XMLNS_NS),
            _ => self.scope.iter().rev().find(|(p, _)| p == prefix).map(|(_, ns)| ns.as_str()),
        }
    }

    fn comment(&mut self, dom: &mut Dom, parent: NodeId) -> Res<()> {
        let text = self.until("-->", "the comment")?.to_string();
        let n = dom.create_comment_in(self.doc, &text);
        dom.append_child(parent, n);
        Ok(())
    }

    /// Reads a processing instruction after its `<?`.
    fn pi(&mut self, dom: &mut Dom, parent: NodeId) -> Res<()> {
        let target = self.name()?.to_string();
        if target.eq_ignore_ascii_case("xml") {
            return Err("the XML declaration is not at the start of the document".to_string());
        }
        let had_space = self.skip_space();
        let data = self.until("?>", "the processing instruction")?.to_string();
        if !had_space && !data.is_empty() {
            return Err("expected a space after the target of the processing instruction".to_string());
        }
        let n = dom.create_pi_in(self.doc, &target, &data);
        dom.append_child(parent, n);
        Ok(())
    }

    /// Reads a document type declaration after `<!DOCTYPE`.
    fn doctype(&mut self, dom: &mut Dom) -> Res<()> {
        self.skip_space();
        let name = self.name()?.to_string();
        self.skip_space();
        let (mut public_id, mut system_id) = (String::new(), String::new());
        if self.eat("PUBLIC") {
            self.skip_space();
            public_id = self.literal()?;
            self.skip_space();
            if matches!(self.peek(), Some('"' | '\'')) {
                system_id = self.literal()?;
            }
        } else if self.eat("SYSTEM") {
            self.skip_space();
            system_id = self.literal()?;
        }
        self.skip_space();
        if self.eat("[") {
            // The internal subset: the parser skips it. A quoted text and a comment can hold a `]`.
            loop {
                match self.peek() {
                    None => return Err("the document type declaration has no end".to_string()),
                    Some(']') => {
                        self.pos += 1;
                        break;
                    }
                    Some(q @ ('"' | '\'')) => {
                        self.pos += 1;
                        self.until(&q.to_string(), "the quoted text")?;
                    }
                    Some(_) if self.eat("<!--") => {
                        self.until("-->", "the comment")?;
                    }
                    Some(c) => self.pos += c.len_utf8(),
                }
            }
            self.skip_space();
        }
        self.expect(">")?;
        let n = dom.create_doctype_in(self.doc, &name, &public_id, &system_id);
        dom.append_child(self.doc, n);
        Ok(())
    }

    fn literal(&mut self) -> Res<String> {
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.pos += 1;
                Ok(self.until(&q.to_string(), "the quoted text")?.to_string())
            }
            _ => Err("expected a quoted text".to_string()),
        }
    }

    /// Reads an element after its `<`, with its content and its end tag.
    fn element(&mut self, dom: &mut Dom, parent: NodeId) -> Res<()> {
        // Elements nest without a limit in the input, so the parser keeps its own stack.
        struct Open {
            node: NodeId,
            name: String,
            scope: usize,
        }
        let mut open: Vec<Open> = Vec::new();
        let mut parent = parent;
        let mut text = String::new();
        loop {
            // The start tag. `self.pos` is after the `<`.
            let name = self.name()?.to_string();
            let scope = self.scope.len();
            let mut raw: Vec<(String, String)> = Vec::new();
            let empty = loop {
                let space = self.skip_space();
                if self.eat("/>") {
                    break true;
                }
                if self.eat(">") {
                    break false;
                }
                if !space {
                    return Err(format!("the start tag of '{name}' is not complete"));
                }
                let attr = self.name()?.to_string();
                self.skip_space();
                self.expect("=")?;
                self.skip_space();
                let value = self.attribute_value()?;
                if raw.iter().any(|(n, _)| *n == attr) {
                    return Err(format!("the attribute '{attr}' occurs two times"));
                }
                if attr == "xmlns" {
                    self.scope.push((String::new(), value.clone()));
                } else if let Some(prefix) = attr.strip_prefix("xmlns:") {
                    if value.is_empty() {
                        return Err(format!("the namespace of the prefix '{prefix}' is empty"));
                    }
                    self.scope.push((prefix.to_string(), value.clone()));
                }
                raw.push((attr, value));
            };
            let qualified = |p: &Parser, name: &str, is_attr: bool| -> Res<QualName> {
                let (prefix, local) = match name.split_once(':') {
                    Some((p, l)) if !p.is_empty() && !l.is_empty() && !l.contains(':') => (Some(p), l),
                    Some(_) => return Err(format!("the name '{name}' is not a qualified name")),
                    None => (None, name),
                };
                let ns = match prefix {
                    Some(prefix) => p.namespace(prefix).ok_or_else(|| format!("the prefix '{prefix}' has no namespace"))?,
                    // An attribute without a prefix has no namespace. `xmlns` is in the namespace of declarations.
                    None if is_attr => {
                        if name == "xmlns" {
                            XMLNS_NS
                        } else {
                            ""
                        }
                    }
                    None => p.namespace("").unwrap_or(""),
                };
                Ok(QualName::new(prefix.map(Prefix::from), Namespace::from(ns), LocalName::from(local)))
            };
            let element_name = qualified(self, &name, false)?;
            let mut attrs = Vec::with_capacity(raw.len());
            for (attr, value) in raw {
                let name = qualified(self, &attr, true)?;
                if attrs.iter().any(|a: &Attr| a.name.ns == name.ns && a.name.local == name.local) {
                    return Err(format!("the attribute '{attr}' occurs two times"));
                }
                attrs.push(Attr { name, value });
            }
            let node = dom.create_element_in(self.doc, element_name, attrs);
            dom.append_child(parent, node);
            if empty {
                self.scope.truncate(scope);
            } else {
                open.push(Open { node, name, scope });
                parent = node;
            }
            // The content, until the next start tag or the end of the first element.
            loop {
                let Some(top) = open.last() else { return Ok(()) };
                let rest = self.rest();
                let stop = rest.find(['<', '&']).unwrap_or(rest.len());
                text.push_str(&rest[..stop]);
                self.pos += stop;
                // The text before a node that is not text becomes one text node.
                let flush = |dom: &mut Dom, text: &mut String, doc: NodeId| {
                    if !text.is_empty() {
                        let n = dom.create_text_in(doc, text);
                        dom.append_child(parent, n);
                        text.clear();
                    }
                };
                if self.eat("&") {
                    text.push(self.reference()?);
                } else if self.eat("<![CDATA[") {
                    let data = self.until("]]>", "the CDATA section")?;
                    text.push_str(data);
                } else if self.eat("<!--") {
                    flush(dom, &mut text, self.doc);
                    self.comment(dom, parent)?;
                } else if self.eat("<?") {
                    flush(dom, &mut text, self.doc);
                    self.pi(dom, parent)?;
                } else if self.eat("</") {
                    flush(dom, &mut text, self.doc);
                    let end = self.name()?;
                    if end != top.name {
                        return Err(format!("the end tag '{end}' does not match the start tag '{}'", top.name));
                    }
                    self.skip_space();
                    self.expect(">")?;
                    self.scope.truncate(top.scope);
                    open.pop();
                    parent = match open.last() {
                        Some(o) => o.node,
                        None => return Ok(()),
                    };
                } else if self.eat("<") {
                    flush(dom, &mut text, self.doc);
                    break;
                } else {
                    return Err(format!("the element '{}' has no end tag", top.name));
                }
            }
        }
    }

    fn document(&mut self, dom: &mut Dom) -> Res<()> {
        if self.rest().starts_with("<?xml") && self.rest()[5..].starts_with([' ', '\t', '\n', '\r', '?']) {
            self.until("?>", "the XML declaration")?;
        }
        let mut has_root = false;
        let mut has_doctype = false;
        loop {
            self.skip_space();
            if self.rest().is_empty() {
                break;
            }
            if self.eat("<!--") {
                self.comment(dom, self.doc)?;
            } else if self.eat("<?") {
                self.pi(dom, self.doc)?;
            } else if self.eat("<!DOCTYPE") {
                if has_root || has_doctype {
                    return Err("the document type declaration is not before the root element".to_string());
                }
                has_doctype = true;
                self.doctype(dom)?;
            } else if self.eat("<") {
                if has_root {
                    return Err("the document has more than one root element".to_string());
                }
                has_root = true;
                self.element(dom, self.doc)?;
            } else {
                return Err(if has_root { "text after the root element".to_string() } else { "text before the root element".to_string() });
            }
        }
        if has_root {
            Ok(())
        } else {
            Err("the document has no root element".to_string())
        }
    }
}

/// The line and the column of a byte offset. Both start at 1. A column counts characters.
fn line_column(text: &str, pos: usize) -> (u32, u32) {
    let before = &text[..pos.min(text.len())];
    let line = before.matches('\n').count() as u32 + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() as u32 + 1;
    (line, column)
}

/// Parses XML text into the empty document `doc`. After an error, the document has only the nodes that the
/// parser made before the error: the caller removes them (see `parse_or_error_document`).
pub fn parse_into(dom: &mut Dom, doc: NodeId, text: &str) -> Result<(), XmlError> {
    // XML 1.0, section 2.11: a line end is one line feed.
    let normal;
    let text = if text.contains('\r') {
        normal = text.replace("\r\n", "\n").replace('\r', "\n");
        normal.as_str()
    } else {
        text
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = Parser { text, pos: 0, doc, scope: Vec::new() };
    parser.document(dom).map_err(|message| {
        let (line, column) = line_column(text, parser.pos);
        XmlError { message, line, column }
    })
}

/// Parses XML text into the empty document `doc`. After an error, the document has one `parsererror` element
/// with the message, as the documents of other browsers have.
pub fn parse_or_error_document(dom: &mut Dom, doc: NodeId, text: &str) -> Result<(), XmlError> {
    let result = parse_into(dom, doc, text);
    if let Err(error) = &result {
        while let Some(c) = dom.first_child(doc) {
            dom.remove(c);
        }
        let name = QualName::new(None, Namespace::from(PARSER_ERROR_NS), LocalName::from("parsererror"));
        let root = dom.create_element_in(doc, name, Vec::new());
        let message = format!("XML Parsing Error: {}\nLine Number {}, Column {}:", error.message, error.line, error.column);
        let text = dom.create_text_in(doc, &message);
        dom.append_child(root, text);
        dom.append_child(doc, root);
    }
    result
}

// ---- Serialization ----

fn escape(text: &str, attr: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '\t' if attr => out.push_str("&#9;"),
            '\n' if attr => out.push_str("&#10;"),
            '\r' if attr => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];

/// Writes the XML text of a node and of its descendants (`XMLSerializer.serializeToString`).
/// An element gets a namespace declaration when its namespace is not the namespace that its prefix has in scope.
pub fn serialize(dom: &Dom, n: NodeId, out: &mut String) {
    let mut scope: Vec<(String, String)> = vec![(String::new(), String::new())];
    // A list of work, not recursion: a tree has no depth limit.
    let mut work = vec![Work::Node(n)];
    while let Some(item) = work.pop() {
        match item {
            Work::Node(n) => write_node(dom, n, &mut scope, &mut work, out),
            Work::Close(name, mark) => {
                out.push_str("</");
                out.push_str(&name);
                out.push('>');
                scope.truncate(mark);
            }
        }
    }
}

/// One item of the work list of the serializer.
enum Work {
    Node(NodeId),
    /// The end tag of an element: its name, and the length of the namespace scope before the element.
    Close(String, usize),
}

/// Adds the children of `n` to the work list. The last item of the list is the first child.
fn push_children(dom: &Dom, n: NodeId, work: &mut Vec<Work>) {
    let at = work.len();
    work.extend(dom.children(n).map(Work::Node));
    work[at..].reverse();
}

fn in_scope<'a>(scope: &'a [(String, String)], prefix: &str) -> Option<&'a str> {
    match prefix {
        "xml" => Some(XML_NS),
        _ => scope.iter().rev().find(|(p, _)| p == prefix).map(|(_, ns)| ns.as_str()),
    }
}

/// Writes the start of a node, and adds its children and its end tag to the work list.
fn write_node(dom: &Dom, n: NodeId, scope: &mut Vec<(String, String)>, work: &mut Vec<Work>, out: &mut String) {
    match dom.kind(n) {
        NodeKind::Element => {
            let e = dom.element(n).expect("an element");
            let mark = scope.len();
            let prefix = e.name.prefix.as_deref().unwrap_or("");
            let ns: &str = &e.name.ns;
            let name = if prefix.is_empty() { e.name.local.to_string() } else { format!("{prefix}:{}", e.name.local) };
            out.push('<');
            out.push_str(&name);
            // The declarations that the element has as attributes.
            let is_declaration = |a: &Attr| &*a.name.ns == XMLNS_NS || (a.name.ns.is_empty() && a.name.prefix.is_none() && &*a.name.local == "xmlns");
            let mut declared_own = false;
            for a in e.attrs.iter().filter(|a| is_declaration(a)) {
                let declared = if a.name.prefix.is_some() { a.name.local.to_string() } else { String::new() };
                // A declaration that gives the prefix of the element another namespace would change the element.
                if declared == prefix && a.value != ns {
                    continue;
                }
                declared_own |= declared == prefix;
                scope.push((declared, a.value.clone()));
            }
            if !declared_own && in_scope(scope, prefix) != Some(ns) {
                out.push_str(" xmlns");
                if !prefix.is_empty() {
                    out.push(':');
                    out.push_str(prefix);
                }
                out.push_str("=\"");
                escape(ns, true, out);
                out.push('"');
                scope.push((prefix.to_string(), ns.to_string()));
            }
            for a in &e.attrs {
                let attr_prefix = a.name.prefix.as_deref().unwrap_or("");
                if is_declaration(a) {
                    let declared = if a.name.prefix.is_some() { &*a.name.local } else { "" };
                    if declared == prefix && a.value != ns {
                        continue;
                    }
                } else if !a.name.ns.is_empty() && !attr_prefix.is_empty() && in_scope(scope, attr_prefix) != Some(&*a.name.ns) {
                    out.push_str(" xmlns:");
                    out.push_str(attr_prefix);
                    out.push_str("=\"");
                    escape(&a.name.ns, true, out);
                    out.push('"');
                    scope.push((attr_prefix.to_string(), a.name.ns.to_string()));
                }
                out.push(' ');
                if !attr_prefix.is_empty() {
                    out.push_str(attr_prefix);
                    out.push(':');
                }
                out.push_str(&a.name.local);
                out.push_str("=\"");
                escape(&a.value, true, out);
                out.push('"');
            }
            let content = dom.template_contents(n).unwrap_or(n);
            let html = e.name.ns == html5ever::ns!(html);
            if dom.first_child(content).is_none() && (!html || VOID.contains(&&*e.name.local)) {
                out.push_str(if html { " />" } else { "/>" });
                scope.truncate(mark);
            } else {
                out.push('>');
                work.push(Work::Close(name, mark));
                push_children(dom, content, work);
            }
        }
        NodeKind::Text => escape(dom.text(n).unwrap_or(""), false, out),
        NodeKind::Comment => {
            out.push_str("<!--");
            out.push_str(dom.text(n).unwrap_or(""));
            out.push_str("-->");
        }
        NodeKind::ProcessingInstruction => {
            out.push_str("<?");
            out.push_str(dom.pi_target(n).unwrap_or(""));
            out.push(' ');
            out.push_str(dom.text(n).unwrap_or(""));
            out.push_str("?>");
        }
        NodeKind::Doctype => {
            let (name, public_id, system_id) = dom.doctype(n).unwrap_or(("html", "", ""));
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            if !public_id.is_empty() {
                out.push_str(&format!(" PUBLIC \"{public_id}\""));
                if !system_id.is_empty() {
                    out.push_str(&format!(" \"{system_id}\""));
                }
            } else if !system_id.is_empty() {
                out.push_str(&format!(" SYSTEM \"{system_id}\""));
            }
            out.push('>');
        }
        NodeKind::Document | NodeKind::Fragment => push_children(dom, n, work),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Dom, NodeId, Result<(), XmlError>) {
        let mut dom = crate::dom::new_dom();
        let doc = dom.create_document(false, "application/xml");
        let r = parse_or_error_document(&mut dom, doc, text);
        (dom, doc, r)
    }

    fn round_trip(text: &str) -> String {
        let (dom, doc, r) = parse(text);
        assert_eq!(r, Ok(()), "{text}");
        let mut out = String::new();
        serialize(&dom, doc, &mut out);
        out
    }

    #[test]
    fn elements_attributes_and_text() {
        assert_eq!(round_trip("<?xml version=\"1.0\"?>\n<a x='1' y=\"&lt;&#65;&#x42;\"><b/>t&amp;u<![CDATA[<raw>]]></a>"), "<a x=\"1\" y=\"&lt;AB\"><b/>t&amp;u&lt;raw&gt;</a>");
        assert_eq!(round_trip("<!--c--><?pi some data?><r/>\n<!--d-->"), "<!--c--><?pi some data?><r/><!--d-->");
        assert_eq!(round_trip("<!DOCTYPE r [<!ENTITY e \"]>\">]><r a='b\nc'/>"), "<!DOCTYPE r><r a=\"b c\"/>");
        assert_eq!(round_trip("<!DOCTYPE r SYSTEM \"r.dtd\"><r/>"), "<!DOCTYPE r SYSTEM \"r.dtd\"><r/>");
    }

    #[test]
    fn namespaces() {
        let (dom, doc, r) = parse("<a xmlns='urn:a' xmlns:p='urn:p'><p:b p:x='1' y='2'/><c xmlns=''/></a>");
        assert_eq!(r, Ok(()));
        let a = dom.root_element_of(doc).unwrap();
        assert_eq!(&*dom.element(a).unwrap().name.ns, "urn:a");
        let b = dom.first_child(a).unwrap();
        let e = dom.element(b).unwrap();
        assert_eq!((&*e.name.ns, e.name.prefix.as_deref(), &*e.name.local), ("urn:p", Some("p"), "b"));
        assert_eq!(&*e.attrs[0].name.ns, "urn:p");
        assert_eq!(&*e.attrs[1].name.ns, "");
        let c = dom.next_sibling(b).unwrap();
        assert_eq!(&*dom.element(c).unwrap().name.ns, "");
        let mut out = String::new();
        serialize(&dom, doc, &mut out);
        assert_eq!(out, "<a xmlns=\"urn:a\" xmlns:p=\"urn:p\"><p:b p:x=\"1\" y=\"2\"/><c xmlns=\"\"/></a>");
    }

    #[test]
    fn errors_make_a_parsererror_document() {
        // The position is the place where the parser stopped: after the name of the wrong end tag, for example.
        for (text, line, column) in [
            ("<a><b></a>", 1, 10),
            ("<a>", 1, 4),
            ("<a x=1/>", 1, 6),
            ("<a x='1' x='2'/>", 1, 15),
            ("<a>&nbsp;</a>", 1, 10),
            ("<p:a/>", 1, 7),
            ("<a/><b/>", 1, 6),
            ("text", 1, 1),
            ("", 1, 1),
            ("<a>\n<b>\n</c>", 3, 4),
        ] {
            let (dom, doc, r) = parse(text);
            let e = r.expect_err(text);
            assert_eq!((e.line, e.column), (line, column), "{text}: {}", e.message);
            let root = dom.root_element_of(doc).unwrap();
            let name = &dom.element(root).unwrap().name;
            assert_eq!((&*name.ns, &*name.local), (PARSER_ERROR_NS, "parsererror"));
            assert!(dom.next_sibling(root).is_none() && dom.prev_sibling(root).is_none());
        }
    }

    #[test]
    fn deep_nesting_does_not_use_the_stack() {
        let depth = 200_000;
        let text = format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
        let (dom, doc, r) = parse(&text);
        assert_eq!(r, Ok(()));
        assert!(dom.root_element_of(doc).is_some());
    }
}
