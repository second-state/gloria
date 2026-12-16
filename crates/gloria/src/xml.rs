//! A parser and a serializer for XML documents (`DOMParser`, `XMLHttpRequest.responseXML`, `XMLSerializer`).
//!
//! The parser does not validate. It reads elements, attributes, text, CDATA sections, comments, processing
//! instructions, the five predefined entities, numeric character references, and namespaces by prefix.
//! It reads a document type declaration and skips its internal subset: an entity that the subset declares is an
//! error at its use. A CDATA section becomes a text node.

use crate::dom::{Attr, Dom, DomTree, NodeId, NodeKind};
use html5ever::{LocalName, Namespace, Prefix, QualName};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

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

/// An element whose end tag the parser did not read.
struct Open {
    node: NodeId,
    name: String,
    /// The size of the scope before the start tag.
    scope: usize,
}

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
        self.nodes(dom, parent, false)
    }

    /// Reads nodes into `root`. Without `fragment`, the input starts after the `<` of one element, and the
    /// function stops after its end tag. With `fragment`, the input is content (XML 1.0, production 43) until
    /// its end.
    fn nodes(&mut self, dom: &mut Dom, root: NodeId, fragment: bool) -> Res<()> {
        // Elements nest without a limit in the input, so the parser keeps its own stack.
        let mut open: Vec<Open> = Vec::new();
        let mut parent = root;
        let mut text = String::new();
        let mut start_tag = !fragment;
        loop {
            if start_tag {
                if let Some(o) = self.start_tag(dom, parent)? {
                    parent = o.node;
                    open.push(o);
                }
            }
            start_tag = true;
            // The content, until the next start tag or the end of the first element.
            loop {
                let top = open.last();
                if top.is_none() && !fragment {
                    return Ok(());
                }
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
                    let Some(top) = top else { return Err(format!("the end tag '{end}' has no start tag")) };
                    if end != top.name {
                        return Err(format!("the end tag '{end}' does not match the start tag '{}'", top.name));
                    }
                    self.skip_space();
                    self.expect(">")?;
                    self.scope.truncate(top.scope);
                    open.pop();
                    parent = match open.last() {
                        Some(o) => o.node,
                        None if fragment => root,
                        None => return Ok(()),
                    };
                } else if self.eat("<") {
                    flush(dom, &mut text, self.doc);
                    break;
                } else if let Some(top) = top {
                    return Err(format!("the element '{}' has no end tag", top.name));
                } else {
                    // The end of the input of a fragment.
                    flush(dom, &mut text, self.doc);
                    return Ok(());
                }
            }
        }
    }

    /// Reads a start tag after its `<` and appends its element to `parent`. Gives the open element if the
    /// element has content.
    fn start_tag(&mut self, dom: &mut Dom, parent: NodeId) -> Res<Option<Open>> {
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
        dom.clear_force_async(node);
        dom.append_child(parent, node);
        if empty {
            self.scope.truncate(scope);
            Ok(None)
        } else {
            Ok(Some(Open { node, name, scope }))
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

/// The XML fragment parsing algorithm (HTML, 13.4 "Parsing XML fragments"): parses `text` as the content of an
/// element that declares the namespaces in scope on `context`. Gives a new fragment of the document of `context`
/// with the nodes. A context that is not an element is a `body` element of the HTML namespace. An error gives no
/// fragment: the nodes that the parser made are garbage.
pub fn parse_fragment(dom: &mut Dom, context: NodeId, text: &str) -> Result<NodeId, XmlError> {
    let normal;
    let text = if text.contains('\r') {
        normal = text.replace("\r\n", "\n").replace('\r', "\n");
        normal.as_str()
    } else {
        text
    };
    let doc = dom.document_of(context);
    let result = dom.create_fragment_in(doc);
    let scope = if dom.is_element(context) { in_scope(dom, context) } else { vec![(String::new(), html5ever::ns!(html).to_string())] };
    let mut parser = Parser { text, pos: 0, doc, scope };
    match parser.nodes(dom, result, true) {
        Ok(()) => Ok(result),
        Err(message) => {
            let (line, column) = line_column(text, parser.pos);
            Err(XmlError { message, line, column })
        }
    }
}

/// The namespace declarations in scope on an element, from the outermost (DOM, "locate a namespace"): for the
/// element and each ancestor element, its `xmlns` attributes, then the prefix and the namespace of its name.
fn in_scope(dom: &Dom, el: NodeId) -> Vec<(String, String)> {
    let mut chain = vec![el];
    while let Some(p) = dom.parent_element(*chain.last().expect("one element")) {
        chain.push(p);
    }
    let mut scope = Vec::new();
    for e in chain.into_iter().rev() {
        let data = dom.element(e).expect("an element");
        for a in data.attrs.iter().filter(|a| &*a.name.ns == XMLNS_NS) {
            match &a.name.prefix {
                None if &*a.name.local == "xmlns" => scope.push((String::new(), a.value.clone())),
                Some(p) if &**p == "xmlns" && !a.value.is_empty() => scope.push((a.name.local.to_string(), a.value.clone())),
                _ => {}
            }
        }
        if !data.name.ns.is_empty() {
            let prefix = data.name.prefix.as_ref().map(|p| p.to_string()).unwrap_or_default();
            scope.push((prefix, data.name.ns.to_string()));
        }
    }
    scope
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
//
// DOM Parsing and Serialization, section 3.2.1, "XML serialization". The names of the variables are the names of
// the standard. A namespace that is null in the standard is the empty string here, except for the local default
// namespace, which can be null and the empty string.

/// The error of the serializer when the caller requires well-formed XML (`innerHTML` and `outerHTML` of a node of
/// an XML document). The bindings throw an `InvalidStateError` with the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWellFormed(pub &'static str);

type Ser<T> = Result<T, NotWellFormed>;

/// The namespace prefix map: for each namespace, a list of prefixes. The map of an element is a copy of the map of
/// its parent. The serializer visits the nodes in tree order, so one map with an undo list does the work of the
/// copies: `reset` gives the map of the parent again.
struct PrefixMap {
    /// For each namespace: the prefixes in order, and the number of times that each prefix is in the list.
    lists: HashMap<String, (Vec<String>, HashMap<String, u32>)>,
    /// The number of times that each prefix is in a list, for all namespaces.
    used: HashMap<String, u32>,
    /// The namespace of each `add`, in order.
    undo: Vec<String>,
}

impl PrefixMap {
    fn new() -> PrefixMap {
        let mut map = PrefixMap { lists: HashMap::new(), used: HashMap::new(), undo: Vec::new() };
        map.add("xml", XML_NS);
        map
    }

    /// "Add" a prefix to the map for a namespace.
    fn add(&mut self, prefix: &str, ns: &str) {
        let (list, counts) = self.lists.entry(ns.to_string()).or_default();
        list.push(prefix.to_string());
        *counts.entry(prefix.to_string()).or_default() += 1;
        *self.used.entry(prefix.to_string()).or_default() += 1;
        self.undo.push(ns.to_string());
    }

    /// The prefix "is found in" the map for the namespace.
    fn has(&self, prefix: &str, ns: &str) -> bool {
        self.lists.get(ns).is_some_and(|(_, counts)| counts.contains_key(prefix))
    }

    /// The prefix is in the list of a namespace.
    fn uses(&self, prefix: &str) -> bool {
        self.used.contains_key(prefix)
    }

    /// "Retrieving a preferred prefix string".
    fn preferred(&self, preferred: Option<&str>, ns: &str) -> Option<String> {
        let (list, counts) = self.lists.get(ns)?;
        match preferred {
            Some(p) if counts.contains_key(p) => Some(p.to_string()),
            _ => list.last().cloned(),
        }
    }

    fn mark(&self) -> usize {
        self.undo.len()
    }

    /// Removes the prefixes that were added after `mark`.
    fn reset(&mut self, mark: usize) {
        while self.undo.len() > mark {
            let ns = self.undo.pop().expect("an entry");
            let Some((list, counts)) = self.lists.get_mut(&ns) else { continue };
            if let Some(prefix) = list.pop() {
                for counts in [counts, &mut self.used] {
                    if let Some(count) = counts.get_mut(&prefix) {
                        *count -= 1;
                        if *count == 0 {
                            counts.remove(&prefix);
                        }
                    }
                }
            }
            if list.is_empty() {
                self.lists.remove(&ns);
            }
        }
    }
}

/// The state of one serialization.
struct Serializer<'a> {
    dom: &'a Dom,
    map: PrefixMap,
    prefix_index: u32,
    require_well_formed: bool,
    out: &'a mut String,
}

/// One item of the work list of the serializer.
enum Work {
    /// A node, and the namespace that it inherits (the context namespace).
    Node(NodeId, Rc<str>),
    /// The end tag of an element: its qualified name, and the mark of the prefix map before the element.
    Close(String, usize),
}

/// Writes the XML serialization of a node ("produce an XML serialization"; `XMLSerializer.serializeToString` and
/// `outerHTML`). With `require_well_formed`, a node that XML cannot show gives an error.
pub fn serialize(dom: &Dom, n: NodeId, require_well_formed: bool, out: &mut String) -> Result<(), NotWellFormed> {
    Serializer::new(dom, require_well_formed, out).run(vec![Work::Node(n, Rc::from(""))])
}

/// Writes the XML serialization of the children of a node, or of the content of a `template` element
/// (`innerHTML` of a node of an XML document). Each child starts with the null namespace and a new prefix map.
pub fn serialize_children(dom: &Dom, n: NodeId, require_well_formed: bool, out: &mut String) -> Result<(), NotWellFormed> {
    let n = if is_html_template(dom, n) { dom.template_contents(n).unwrap_or(n) } else { n };
    let mut work = Vec::new();
    push_children(dom, n, &Rc::from(""), &mut work);
    Serializer::new(dom, require_well_formed, out).run(work)
}

fn is_html_template(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && &*e.name.local == "template")
}

/// Adds the children of `n` to the work list. The last item of the list is the first child.
fn push_children(dom: &Dom, n: NodeId, inherited: &Rc<str>, work: &mut Vec<Work>) {
    let at = work.len();
    work.extend(dom.children(n).map(|c| Work::Node(c, inherited.clone())));
    work[at..].reverse();
}

/// The `Name` production of XML 1.0.
fn is_xml_name(name: &str) -> bool {
    let start = |c: char| {
        matches!(c, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}')
    };
    let mut chars = name.chars();
    chars.next().is_some_and(start)
        && chars.all(|c| start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'))
}

/// The text matches the `Char` production of XML 1.0 in each character.
fn is_xml_chars(text: &str) -> bool {
    text.chars().all(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'))
}

/// The `PubidChar` production of XML 1.0.
fn is_pubid_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || " \r\n-'()+,./:=?;!*#@$_%".contains(c)
}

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
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "menuitem", "meta",
    "param", "source", "track", "wbr",
];

impl<'a> Serializer<'a> {
    fn new(dom: &'a Dom, require_well_formed: bool, out: &'a mut String) -> Serializer<'a> {
        Serializer { dom, map: PrefixMap::new(), prefix_index: 1, require_well_formed, out }
    }

    /// A list of work, not recursion: a tree has no depth limit.
    fn run(&mut self, mut work: Vec<Work>) -> Ser<()> {
        while let Some(item) = work.pop() {
            match item {
                Work::Node(n, inherited) => self.node(n, inherited, &mut work)?,
                Work::Close(name, mark) => {
                    self.out.push_str("</");
                    self.out.push_str(&name);
                    self.out.push('>');
                    self.map.reset(mark);
                }
            }
        }
        Ok(())
    }

    fn check(&self, ok: bool, message: &'static str) -> Ser<()> {
        if self.require_well_formed && !ok {
            return Err(NotWellFormed(message));
        }
        Ok(())
    }

    /// "Serializing an attribute value".
    fn attr_value(&mut self, value: &str) -> Ser<()> {
        self.check(is_xml_chars(value), "an attribute value has a character that XML does not allow")?;
        escape(value, true, self.out);
        Ok(())
    }

    /// "Generate a prefix". The standard takes the next `ns` + index without a check (DOM Parsing, issue 44).
    /// As Chrome and Firefox do, this skips a prefix that the prefix map has for a namespace or that the element
    /// declares, so that an element never declares one prefix two times.
    fn generate_prefix(&mut self, ns: &str, local_prefixes: &HashMap<String, String>) -> String {
        loop {
            let prefix = format!("ns{}", self.prefix_index);
            self.prefix_index += 1;
            if !self.map.uses(&prefix) && !local_prefixes.contains_key(&prefix) {
                self.map.add(&prefix, ns);
                return prefix;
            }
        }
    }

    /// The XML serialization algorithm for one node. An element adds its children and its end tag to the work list.
    fn node(&mut self, n: NodeId, inherited: Rc<str>, work: &mut Vec<Work>) -> Ser<()> {
        let dom = self.dom;
        match dom.kind(n) {
            NodeKind::Element => self.element(n, inherited, work)?,
            NodeKind::Document => {
                self.check(dom.root_element_of(n).is_some(), "the document has no document element")?;
                push_children(dom, n, &inherited, work);
            }
            NodeKind::Fragment => push_children(dom, n, &inherited, work),
            NodeKind::Text => {
                let text = dom.text(n).unwrap_or("");
                self.check(is_xml_chars(text), "a text node has a character that XML does not allow")?;
                escape(text, false, self.out);
            }
            NodeKind::Comment => {
                let data = dom.text(n).unwrap_or("");
                self.check(is_xml_chars(data) && !data.contains("--") && !data.ends_with('-'), "a comment is not well-formed XML")?;
                self.out.push_str("<!--");
                self.out.push_str(data);
                self.out.push_str("-->");
            }
            NodeKind::ProcessingInstruction => {
                let target = dom.pi_target(n).unwrap_or("");
                let data = dom.text(n).unwrap_or("");
                self.check(!target.contains(':') && !target.eq_ignore_ascii_case("xml"), "the target of a processing instruction is not allowed")?;
                self.check(is_xml_chars(data) && !data.contains("?>"), "the data of a processing instruction is not well-formed XML")?;
                self.out.push_str("<?");
                self.out.push_str(target);
                self.out.push(' ');
                self.out.push_str(data);
                self.out.push_str("?>");
            }
            NodeKind::Doctype => {
                let (name, public_id, system_id) = dom.doctype(n).unwrap_or(("html", "", ""));
                self.check(public_id.chars().all(is_pubid_char), "the public id of a document type is not well-formed XML")?;
                self.check(is_xml_chars(system_id) && !(system_id.contains('"') && system_id.contains('\'')), "the system id of a document type is not well-formed XML")?;
                let quoted = |id: &str| if id.contains('"') { format!("'{id}'") } else { format!("\"{id}\"") };
                self.out.push_str("<!DOCTYPE ");
                self.out.push_str(name);
                if !public_id.is_empty() {
                    self.out.push_str(" PUBLIC ");
                    self.out.push_str(&quoted(public_id));
                }
                if !system_id.is_empty() {
                    if public_id.is_empty() {
                        self.out.push_str(" SYSTEM");
                    }
                    self.out.push(' ');
                    self.out.push_str(&quoted(system_id));
                }
                self.out.push('>');
            }
        }
        Ok(())
    }

    /// "XML serializing an Element node". The end tag and the children go into the work list.
    fn element(&mut self, n: NodeId, mut inherited: Rc<str>, work: &mut Vec<Work>) -> Ser<()> {
        let dom = self.dom;
        let e = dom.element(n).expect("an element");
        let local: &str = &e.name.local;
        self.check(!local.contains(':') && is_xml_name(local), "the local name of an element is not well-formed XML")?;
        self.out.push('<');
        let qualified;
        let mut ignore_namespace_definition_attribute = false;
        let mark = self.map.mark();
        let mut local_prefixes: HashMap<String, String> = HashMap::new();
        let local_default_namespace = self.record_namespace_information(e, &mut local_prefixes);
        let ns: &str = &e.name.ns;
        if *inherited == *ns {
            if local_default_namespace.is_some() {
                ignore_namespace_definition_attribute = true;
            }
            qualified = if ns == XML_NS { format!("xml:{local}") } else { local.to_string() };
            self.out.push_str(&qualified);
        } else {
            let mut prefix = e.name.prefix.as_deref().map(str::to_string);
            let mut candidate_prefix = self.map.preferred(prefix.as_deref(), ns);
            if prefix.as_deref() == Some("xmlns") {
                self.check(false, "an element has the prefix xmlns")?;
                candidate_prefix = prefix.clone();
            }
            if let Some(candidate) = candidate_prefix {
                qualified = format!("{candidate}:{local}");
                if let Some(d) = local_default_namespace.as_deref().filter(|d| *d != XML_NS) {
                    inherited = Rc::from(d);
                }
                self.out.push_str(&qualified);
            } else if let Some(p) = prefix.take() {
                let p = if local_prefixes.contains_key(&p) { self.generate_prefix(ns, &local_prefixes) } else { p };
                self.map.add(&p, ns);
                // Not in the standard: the element declares the prefix, so an attribute must not declare it again
                // for another namespace (DOM Parsing, issue 44; the browsers do the same).
                local_prefixes.insert(p.clone(), ns.to_string());
                qualified = format!("{p}:{local}");
                self.out.push_str(&qualified);
                self.out.push_str(" xmlns:");
                self.out.push_str(&p);
                self.out.push_str("=\"");
                self.attr_value(ns)?;
                self.out.push('"');
                if let Some(d) = local_default_namespace.as_deref() {
                    inherited = Rc::from(d);
                }
            } else if local_default_namespace.is_none() || local_default_namespace.as_deref() != (!ns.is_empty()).then_some(ns) {
                // A local default namespace of the empty string is not the null namespace of the element here.
                ignore_namespace_definition_attribute = true;
                qualified = local.to_string();
                inherited = Rc::from(ns);
                self.out.push_str(&qualified);
                self.out.push_str(" xmlns=\"");
                self.attr_value(ns)?;
                self.out.push('"');
            } else {
                qualified = local.to_string();
                inherited = Rc::from(ns);
                self.out.push_str(&qualified);
            }
        }
        self.attributes(e, &mut local_prefixes, ignore_namespace_definition_attribute)?;
        let html = e.name.ns == html5ever::ns!(html);
        let leaf = dom.first_child(n).is_none() && (!html || VOID.contains(&local));
        if leaf {
            self.out.push_str(if html { " />" } else { "/>" });
            self.map.reset(mark);
            return Ok(());
        }
        self.out.push('>');
        work.push(Work::Close(qualified, mark));
        let content = if html && local == "template" { dom.template_contents(n).unwrap_or(n) } else { n };
        push_children(dom, content, &inherited, work);
        Ok(())
    }

    /// "Recording the namespace information": the declarations of the element go into the prefix map and into the
    /// local prefixes map. The result is the local default namespace.
    fn record_namespace_information(&mut self, e: &crate::dom::ElementData, local_prefixes: &mut HashMap<String, String>) -> Option<String> {
        let mut default_namespace_attr_value = None;
        for a in e.attrs.iter().filter(|a| &*a.name.ns == XMLNS_NS) {
            if a.name.prefix.is_none() {
                default_namespace_attr_value = Some(a.value.clone());
                continue;
            }
            let prefix_definition: &str = &a.name.local;
            let namespace_definition = a.value.as_str();
            if namespace_definition == XML_NS || self.map.has(prefix_definition, namespace_definition) {
                continue;
            }
            self.map.add(prefix_definition, namespace_definition);
            local_prefixes.insert(prefix_definition.to_string(), namespace_definition.to_string());
        }
        default_namespace_attr_value
    }

    /// "Serializing an element's attributes".
    fn attributes(&mut self, e: &crate::dom::ElementData, local_prefixes: &mut HashMap<String, String>, ignore_namespace_definition_attribute: bool) -> Ser<()> {
        let mut localname_set: HashSet<(&str, &str)> = HashSet::new();
        for a in &e.attrs {
            let attribute_namespace: &str = &a.name.ns;
            let local: &str = &a.name.local;
            self.check(localname_set.insert((attribute_namespace, local)), "an element has two attributes with one name")?;
            let mut candidate_prefix = None;
            if !attribute_namespace.is_empty() {
                let prefix = a.name.prefix.as_deref();
                candidate_prefix = self.map.preferred(prefix, attribute_namespace);
                if attribute_namespace == XMLNS_NS {
                    let skip = a.value == XML_NS
                        || (prefix.is_none() && ignore_namespace_definition_attribute)
                        || (prefix.is_some()
                            && local_prefixes.get(local) != Some(&a.value)
                            && self.map.has(local, &a.value));
                    if skip {
                        continue;
                    }
                    self.check(a.value != XMLNS_NS, "a declaration names the XMLNS namespace")?;
                    self.check(!a.value.is_empty(), "a declaration of a prefix has no namespace")?;
                    if prefix == Some("xmlns") {
                        candidate_prefix = Some("xmlns".to_string());
                    }
                } else if candidate_prefix.is_none() {
                    let candidate = match prefix {
                        Some(p) if !local_prefixes.contains_key(p) => p.to_string(),
                        _ => self.generate_prefix(attribute_namespace, local_prefixes),
                    };
                    self.map.add(&candidate, attribute_namespace);
                    local_prefixes.insert(candidate.clone(), attribute_namespace.to_string());
                    self.out.push_str(" xmlns:");
                    self.out.push_str(&candidate);
                    self.out.push_str("=\"");
                    self.attr_value(attribute_namespace)?;
                    self.out.push('"');
                    candidate_prefix = Some(candidate);
                }
            }
            self.out.push(' ');
            if let Some(candidate) = candidate_prefix {
                self.out.push_str(&candidate);
                self.out.push(':');
            }
            self.check(
                !local.contains(':') && is_xml_name(local) && !(local == "xmlns" && attribute_namespace.is_empty()),
                "the local name of an attribute is not well-formed XML",
            )?;
            self.out.push_str(local);
            self.out.push_str("=\"");
            self.attr_value(&a.value)?;
            self.out.push('"');
        }
        Ok(())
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
        serialize(&dom, doc, false, &mut out).expect("no check");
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
        serialize(&dom, doc, false, &mut out).expect("no check");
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
