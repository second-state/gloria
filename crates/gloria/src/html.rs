//! HTML parsing and serialization. html5ever calls a `TreeSink`. The sink makes nodes through the DOM tree API.
//!
//! There are two users. The page parses a document in steps: the parser stops at each `</script>`, and the page
//! runs the script before the next step (`DocumentParser`). The bindings parse a fragment in one call (`innerHTML`).

use crate::dom::{Attr, Dom, DomTree, NodeId, NodeKind, QuirksMode};
use gloria_js::Engine;
use html5ever::interface::{ElemName, ElementFlags, NodeOrText, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::{BufferQueue, Tokenizer, TokenizerOpts};
use html5ever::TokenizerResult;
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName};
use std::borrow::Cow;
use std::cell::RefCell;

/// How a sink gets the DOM tree. html5ever gives the sink only a shared reference to itself.
trait Access {
    fn with<R>(&self, f: impl FnOnce(&mut Dom) -> R) -> R;
}

/// The sink borrows the tree for one call of the parser.
struct Borrowed<'a>(RefCell<&'a mut Dom>);

impl Access for Borrowed<'_> {
    fn with<R>(&self, f: impl FnOnce(&mut Dom) -> R) -> R {
        f(&mut self.0.borrow_mut())
    }
}

/// The sink holds the engine during one step of the document parser. Between two steps the page holds it.
struct Lent(RefCell<Option<Box<Engine>>>);

impl Access for Lent {
    fn with<R>(&self, f: impl FnOnce(&mut Dom) -> R) -> R {
        f(self.0.borrow_mut().as_mut().expect("the parser has the engine during a step").vm())
    }
}

struct Sink<A> {
    access: A,
    /// The node that the parser uses as the document.
    document: NodeId,
    /// The document keeps each node that the sink makes. A parser that stops for scripts needs this, because the GC
    /// can run between two steps and the parser holds handles of nodes that a script removed.
    keep: bool,
    /// The line of the token that the parser handles now. Only the parser of a document counts lines.
    line: std::cell::Cell<u32>,
}

/// The name of an element. It is a copy, because the sink cannot lend a reference from inside a `RefCell`.
#[derive(Debug)]
struct Name(QualName);

impl ElemName for Name {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

fn convert(attrs: Vec<Attribute>) -> Vec<Attr> {
    attrs.into_iter().map(|a| Attr { name: a.name, value: a.value.to_string() }).collect()
}

impl<A: Access> Sink<A> {
    fn made(&self, dom: &mut Dom, n: NodeId) -> NodeId {
        if self.keep {
            dom.document_data_mut().parser_nodes.push(n);
        }
        n
    }

    /// Appends a node or text to `parent` before `before`. Text joins the text node that is before the position.
    fn insert(&self, parent: NodeId, child: NodeOrText<NodeId>, before: Option<NodeId>) {
        self.access.with(|dom| match child {
            NodeOrText::AppendNode(n) => dom.insert_before(parent, n, before),
            NodeOrText::AppendText(text) => {
                let prev = match before {
                    Some(b) => dom.prev_sibling(b),
                    None => dom.last_child(parent),
                };
                match prev.filter(|p| dom.kind(*p) == NodeKind::Text) {
                    Some(p) => dom.append_text(p, &text),
                    None => {
                        let n = dom.create_text(&text);
                        self.made(dom, n);
                        dom.insert_before(parent, n, before);
                    }
                }
            }
        })
    }
}

impl<A: Access> TreeSink for Sink<A> {
    type Handle = NodeId;
    type Output = ();
    type ElemName<'b>
        = Name
    where
        Self: 'b;

    fn finish(self) {}

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn set_current_line(&self, line_number: u64) {
        self.line.set(line_number as u32);
    }

    fn get_document(&self) -> NodeId {
        self.document
    }

    fn elem_name<'b>(&'b self, target: &'b NodeId) -> Name {
        self.access.with(|dom| Name(dom.element(*target).expect("html5ever asks only for the names of elements").name.clone()))
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _flags: ElementFlags) -> NodeId {
        self.access.with(|dom| {
            let n = dom.create_element(name, convert(attrs));
            if self.keep {
                // A script and an event handler attribute report their errors with this line.
                dom.set_source_line(n, self.line.get());
            }
            self.made(dom, n)
        })
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.access.with(|dom| {
            let n = dom.create_comment(&text);
            self.made(dom, n)
        })
    }

    fn create_pi(&self, _target: StrTendril, data: StrTendril) -> NodeId {
        self.create_comment(data)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        self.insert(*parent, child, None);
    }

    fn append_based_on_parent_node(&self, element: &NodeId, prev_element: &NodeId, child: NodeOrText<NodeId>) {
        let has_parent = self.access.with(|dom| dom.parent(*element).is_some());
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, name: StrTendril, public_id: StrTendril, system_id: StrTendril) {
        self.access.with(|dom| {
            let n = dom.create_doctype(&name, &public_id, &system_id);
            self.made(dom, n);
            dom.append_child(self.document, n);
        })
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        self.access.with(|dom| dom.template_contents(*target).expect("the element is a template"))
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: html5ever::interface::QuirksMode) {
        use html5ever::interface::QuirksMode as Q;
        self.access.with(|dom| {
            dom.set_quirks_mode(match mode {
                Q::Quirks => QuirksMode::Quirks,
                Q::LimitedQuirks => QuirksMode::LimitedQuirks,
                Q::NoQuirks => QuirksMode::NoQuirks,
            })
        });
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let parent = self.access.with(|dom| dom.parent(*sibling));
        if let Some(parent) = parent {
            self.insert(parent, new_node, Some(*sibling));
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        self.access.with(|dom| dom.add_attrs_if_missing(*target, convert(attrs)));
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.access.with(|dom| dom.remove(*target));
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        self.access.with(|dom| {
            while let Some(c) = dom.first_child(*node) {
                dom.append_child(*new_parent, c);
            }
        });
    }
}

fn options(scripting: bool) -> ParseOpts {
    ParseOpts {
        tokenizer: TokenizerOpts::default(),
        tree_builder: TreeBuilderOpts { scripting_enabled: scripting, ..TreeBuilderOpts::default() },
    }
}

/// Parses an HTML document into an empty `Dom` in one call. No script runs.
///
/// Scripting is off for the parser: the content of `<noscript>` is parsed as elements.
pub fn parse_document(text: &str, dom: &mut Dom) {
    let document = dom.document();
    html5ever::parse_document(Sink { access: Borrowed(RefCell::new(dom)), document, keep: false, line: Default::default() }, options(false)).one(text);
}

/// Parses HTML text into a new `Dom`.
pub fn parse(text: &str) -> Dom {
    let mut dom = crate::dom::new_dom();
    parse_document(text, &mut dom);
    dom
}

/// Parses HTML text as the content of `context` (the fragment parsing algorithm of `innerHTML`).
/// Returns a new fragment node that has the nodes.
pub fn parse_fragment(dom: &mut Dom, context: NodeId, text: &str, scripting: bool) -> NodeId {
    let holder = dom.create_fragment();
    let result = dom.create_fragment();
    // A context that is not an element (a `DocumentFragment`) parses as the content of a `body`.
    let context = if dom.is_element(context) { context } else { dom.create_html_element("body") };
    let sink = Sink { access: Borrowed(RefCell::new(&mut *dom)), document: holder, keep: false, line: Default::default() };
    html5ever::driver::parse_fragment_for_element(sink, options(scripting), context, scripting, None).one(text);
    // The parser puts the nodes into an `html` element below the holder.
    if let Some(root) = dom.first_child(holder) {
        while let Some(c) = dom.first_child(root) {
            dom.append_child(result, c);
        }
    }
    result
}

/// What stopped a step of the document parser.
pub enum ParseStep {
    /// The parser read the end tag of this `script` element. The page runs the script, then it calls `step` again.
    Script(NodeId),
    /// The parser read all the input that it has.
    Input,
}

/// A parser of a document that stops at each script. The page owns it while the document loads.
pub struct DocumentParser {
    tokenizer: Tokenizer<TreeBuilder<NodeId, Sink<Lent>>>,
    input: BufferQueue,
}

impl DocumentParser {
    /// Makes a parser for the document of the engine. Scripting is on: the content of `<noscript>` is text.
    pub fn new(engine: &Engine) -> DocumentParser {
        let document = engine.vm_ref().document();
        let sink = Sink { access: Lent(RefCell::new(None)), document, keep: true, line: Default::default() };
        let opts = options(true);
        DocumentParser {
            tokenizer: Tokenizer::new(TreeBuilder::new(sink, opts.tree_builder), opts.tokenizer),
            input: BufferQueue::default(),
        }
    }

    /// Adds text to the end of the input.
    pub fn push(&mut self, text: &str) {
        if !text.is_empty() {
            self.input.push_back(StrTendril::from_slice(text));
        }
    }

    /// Adds text at the place where the parser reads next (`document.write`).
    pub fn push_front(&mut self, text: &str) {
        if !text.is_empty() {
            self.input.push_front(StrTendril::from_slice(text));
        }
    }

    fn lend<R>(&mut self, engine: Box<Engine>, f: impl FnOnce(&mut Self) -> R) -> (Box<Engine>, R) {
        *self.tokenizer.sink.sink.access.0.borrow_mut() = Some(engine);
        let r = f(self);
        let engine = self.tokenizer.sink.sink.access.0.borrow_mut().take().expect("the sink has the engine");
        (engine, r)
    }

    /// Parses until a script ends or the input is empty. The parser holds the engine during the call.
    pub fn step(&mut self, engine: Box<Engine>) -> (Box<Engine>, ParseStep) {
        self.lend(engine, |p| loop {
            match p.tokenizer.feed(&p.input) {
                TokenizerResult::Script(node) => break ParseStep::Script(node),
                TokenizerResult::Done => break ParseStep::Input,
                // The input is text that is already decoded: a `meta` element does not change the encoding.
                TokenizerResult::EncodingIndicator(_) => {}
            }
        })
    }

    /// Tells the parser that the input has no more text.
    pub fn end(&mut self, engine: Box<Engine>) -> Box<Engine> {
        self.lend(engine, |p| p.tokenizer.end()).0
    }
}

// ---- Serialization ----

fn escape(text: &str, attr: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '"' if attr => out.push_str("&quot;"),
            '<' if !attr => out.push_str("&lt;"),
            '>' if !attr => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];
const RAW_TEXT: &[&str] = &["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext", "noscript"];

/// Writes the HTML text of the children of a node (the fragment serializing algorithm).
pub fn serialize_children(dom: &Dom, n: NodeId, out: &mut String) {
    let n = dom.template_contents(n).unwrap_or(n);
    let raw = dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && RAW_TEXT.contains(&&*e.name.local));
    for c in dom.children(n) {
        if raw && dom.kind(c) == NodeKind::Text {
            out.push_str(dom.text(c).unwrap_or(""));
        } else {
            serialize_node(dom, c, out);
        }
    }
}

/// Writes the HTML text of a node and of its descendants.
pub fn serialize_node(dom: &Dom, n: NodeId, out: &mut String) {
    match dom.kind(n) {
        NodeKind::Element => {
            let e = dom.element(n).expect("an element");
            let name: &str = &e.name.local;
            out.push('<');
            out.push_str(name);
            for a in &e.attrs {
                out.push(' ');
                if let Some(p) = &a.name.prefix {
                    out.push_str(p);
                    out.push(':');
                }
                out.push_str(&a.name.local);
                out.push_str("=\"");
                escape(&a.value, true, out);
                out.push('"');
            }
            out.push('>');
            if e.name.ns == html5ever::ns!(html) && VOID.contains(&name) {
                return;
            }
            serialize_children(dom, n, out);
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
        NodeKind::Text => escape(dom.text(n).unwrap_or(""), false, out),
        NodeKind::Comment => {
            out.push_str("<!--");
            out.push_str(dom.text(n).unwrap_or(""));
            out.push_str("-->");
        }
        NodeKind::Doctype => {
            out.push_str("<!DOCTYPE ");
            out.push_str(dom.doctype(n).map(|d| d.0).unwrap_or("html"));
            out.push('>');
        }
        NodeKind::Document | NodeKind::Fragment => serialize_children(dom, n, out),
    }
}
