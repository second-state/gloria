//! HTML parsing and serialization. html5ever calls a `TreeSink`. The sink makes nodes through the DOM tree API.
//!
//! There are two users. The page parses a document in steps: the parser stops at each `</script>`, and the page
//! runs the script before the next step (`DocumentParser`). The bindings parse a fragment in one call (`innerHTML`).

use crate::dom::{Attr, Dom, DomTree, NodeId, NodeKind, QuirksMode};
use crate::xml::{XML_NS, XMLNS_NS};
use gloria_js::Vm;
use html5ever::interface::{ElemName, ElementFlags, NodeOrText, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::{BufferQueue, Tokenizer, TokenizerOpts};
use html5ever::TokenizerResult;
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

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

/// The sink holds the VM during one step of the document parser (see `DocumentParser::lend`).
struct Lent(RefCell<Option<Box<Vm>>>);

impl Access for Lent {
    fn with<R>(&self, f: impl FnOnce(&mut Dom) -> R) -> R {
        f(self.0.borrow_mut().as_mut().expect("the parser has the VM during a step"))
    }
}

struct Sink<A> {
    access: A,
    /// The node that the parser uses as the document.
    document: NodeId,
    /// The owner document of the nodes that the sink makes.
    owner: NodeId,
    /// The document keeps each node that the sink makes. A parser that stops for scripts needs this, because the GC
    /// can run between two steps and the parser holds handles of nodes that a script removed.
    keep: bool,
    /// The line of the token that the parser handles now. Only the parser of a document counts lines.
    line: std::cell::Cell<u32>,
    limit: Limit,
    /// A `template` element with `shadowrootmode` makes a shadow root (a declarative shadow root). The parser of
    /// a document does this, and the parser of `setHTMLUnsafe`. The parser of `innerHTML` does not.
    shadow: bool,
    /// The shadow root that each such `template` element made. The parser puts the content of the element there.
    shadow_roots: RefCell<HashMap<NodeId, NodeId>>,
    /// The changes of the tree, if an observer of a script wants them (`DocumentParser::observe`).
    changes: RefCell<Option<Vec<ParserChange>>>,
}

/// The values of the fields of a sink that are the same for each parser.
macro_rules! sink {
    ($access:expr, $document:expr, $owner:expr, $keep:expr, $shadow:expr) => {
        Sink {
            access: $access,
            document: $document,
            owner: $owner,
            keep: $keep,
            line: std::cell::Cell::new(1),
            limit: Default::default(),
            shadow: $shadow,
            shadow_roots: Default::default(),
            changes: Default::default(),
        }
    };
}

/// The largest depth of a node that the parser inserts. The root element has the depth 1. An element that the
/// text nests deeper becomes a child of its ancestor at depth `MAX_DEPTH` - 1. Other browsers have the same
/// limit of 512 for the elements that are open.
pub const MAX_DEPTH: u32 = 512;

/// The data of the depth limit of a sink.
#[derive(Default)]
struct Limit {
    /// The parent of the last insertion and its depth. Most insertions have the same parent or a child of it.
    last: Cell<Option<(NodeId, u32)>>,
    /// The `template` element of each template content that the parser asked for. The content has no parent.
    hosts: RefCell<HashMap<NodeId, NodeId>>,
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
            dom.doc_data_mut(self.owner).parser_nodes.push(n);
        }
        n
    }

    /// The parent of `n`. For the content of a `template` element, it is the element.
    fn above(&self, dom: &Dom, n: NodeId) -> Option<NodeId> {
        dom.parent(n).or_else(|| self.limit.hosts.borrow().get(&n).copied())
    }

    /// Applies the depth limit to the insertion of a node into `parent` before `before`: returns the place of
    /// the insertion.
    fn limited(&self, dom: &Dom, parent: NodeId, before: Option<NodeId>) -> (NodeId, Option<NodeId>) {
        let depth = match self.limit.last.get() {
            Some((p, d)) if p == parent => d,
            Some((p, d)) if dom.parent(parent) == Some(p) => d + 1,
            _ => {
                let mut d = 0;
                let mut cur = Some(parent);
                while let Some(c) = cur {
                    d += 1;
                    cur = self.above(dom, c);
                }
                d
            }
        };
        self.limit.last.set(Some((parent, depth)));
        if depth < MAX_DEPTH {
            return (parent, before);
        }
        let mut place = parent;
        for _ in MAX_DEPTH - 1..depth {
            match self.above(dom, place) {
                Some(p) => place = p,
                None => break,
            }
        }
        (place, None)
    }

    /// Notes that a node has its new place now.
    fn note_added(&self, dom: &Dom, n: NodeId) {
        if let (Some(changes), Some(parent)) = (self.changes.borrow_mut().as_mut(), dom.parent(n)) {
            changes.push(ParserChange::Added { parent, node: n, prev: dom.prev_sibling(n), next: dom.next_sibling(n) });
        }
    }

    /// Notes that a node leaves its place now, if it has one.
    fn note_removed(&self, dom: &Dom, n: NodeId) {
        if let (Some(changes), Some(parent)) = (self.changes.borrow_mut().as_mut(), dom.parent(n)) {
            changes.push(ParserChange::Removed { parent, node: n, prev: dom.prev_sibling(n), next: dom.next_sibling(n) });
        }
    }

    /// Notes that a text node gets more text now. The tokenizer gives one text in more than one part: the parts are one
    /// change.
    fn note_text(&self, dom: &Dom, n: NodeId) {
        if let Some(changes) = self.changes.borrow_mut().as_mut() {
            let same = matches!(changes.last(), Some(ParserChange::Added { node, .. } | ParserChange::Text { node, .. }) if *node == n);
            if !same {
                changes.push(ParserChange::Text { node: n, old: dom.text(n).unwrap_or_default().to_string() });
            }
        }
    }

    /// Appends a node or text to `parent` before `before`. Text joins the text node that is before the position.
    fn insert(&self, parent: NodeId, child: NodeOrText<NodeId>, before: Option<NodeId>) {
        self.access.with(|dom| match child {
            NodeOrText::AppendNode(n) => {
                // A node that has a parent or children moves: the recorded depth can be wrong after that.
                if dom.parent(n).is_some() || dom.first_child(n).is_some() {
                    self.limit.last.set(None);
                }
                let (parent, before) = self.limited(dom, parent, before);
                self.note_removed(dom, n);
                dom.insert_before(parent, n, before);
                self.note_added(dom, n);
            }
            NodeOrText::AppendText(text) => {
                let prev = match before {
                    Some(b) => dom.prev_sibling(b),
                    None => dom.last_child(parent),
                };
                match prev.filter(|p| dom.kind(*p) == NodeKind::Text) {
                    Some(p) => {
                        self.note_text(dom, p);
                        dom.append_text(p, &text)
                    }
                    None => {
                        let n = dom.create_text_in(self.owner, &text);
                        self.made(dom, n);
                        dom.insert_before(parent, n, before);
                        self.note_added(dom, n);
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

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        self.access.with(|dom| {
            let n = dom.create_element_in(self.owner, name, convert(attrs));
            dom.clear_force_async(n);
            if self.keep {
                // A script and an event handler attribute report their errors with this line.
                dom.set_source_line(n, self.line.get());
                if dom.is_html(n, "link") || dom.is_html(n, "style") {
                    dom.doc_data_mut(self.owner).parsed_sheets = true;
                }
            }
            if flags.had_duplicate_attributes {
                dom.set_duplicate_attributes(n);
            }
            self.made(dom, n)
        })
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.access.with(|dom| {
            let n = dom.create_comment_in(self.owner, &text);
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
            let n = dom.create_doctype_in(self.owner, &name, &public_id, &system_id);
            self.made(dom, n);
            dom.append_child(self.document, n);
            self.note_added(dom, n);
        })
    }

    fn is_mathml_annotation_xml_integration_point(&self, n: &NodeId) -> bool {
        self.access.with(|dom| {
            let encoding = dom.element(*n).filter(|e| e.name.ns == html5ever::ns!(mathml) && &*e.name.local == "annotation-xml").and_then(|e| e.attr("encoding"));
            encoding.is_some_and(|v| v.eq_ignore_ascii_case("text/html") || v.eq_ignore_ascii_case("application/xhtml+xml"))
        })
    }

    fn allow_declarative_shadow_roots(&self, _intended_parent: &NodeId) -> bool {
        self.shadow
    }

    fn attach_declarative_shadow(&self, location: &NodeId, template: &NodeId, attrs: &[Attribute]) -> bool {
        let value = |name: &str| attrs.iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string());
        let root = self.access.with(|dom| {
            if !dom.can_be_shadow_host(*location) || dom.shadow_root(*location).is_some() {
                return None;
            }
            let mut data = crate::dom::ShadowData::new(*location, value("shadowrootmode").as_deref() == Some("open"));
            data.delegates_focus = value("shadowrootdelegatesfocus").is_some();
            data.clonable = value("shadowrootclonable").is_some();
            data.serializable = value("shadowrootserializable").is_some();
            data.declarative = true;
            Some(dom.attach_shadow(data))
        });
        let Some(root) = root else { return false };
        self.shadow_roots.borrow_mut().insert(*template, root);
        self.limit.hosts.borrow_mut().insert(root, *location);
        self.limit.last.set(None);
        true
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        if let Some(root) = self.shadow_roots.borrow().get(target) {
            return *root;
        }
        let contents = self.access.with(|dom| dom.template_contents(*target).expect("the element is a template"));
        self.limit.hosts.borrow_mut().insert(contents, *target);
        contents
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: html5ever::interface::QuirksMode) {
        use html5ever::interface::QuirksMode as Q;
        let mode = match mode {
            Q::Quirks => QuirksMode::Quirks,
            Q::LimitedQuirks => QuirksMode::LimitedQuirks,
            Q::NoQuirks => QuirksMode::NoQuirks,
        };
        // The parser of a fragment has a holder in the place of the document: its mode is not the mode of a document.
        self.access.with(|dom| {
            if dom.kind(self.document) == NodeKind::Document {
                dom.set_quirks_mode_of(self.document, mode);
            }
        });
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let parent = self.access.with(|dom| dom.parent(*sibling));
        if let Some(parent) = parent {
            self.insert(parent, new_node, Some(*sibling));
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        self.access.with(|dom| {
            if let Some(changes) = self.changes.borrow_mut().as_mut() {
                let new = attrs.iter().filter(|a| dom.element(*target).is_some_and(|e| e.attr_ns(&a.name.ns, &a.name.local).is_none()));
                changes.extend(new.map(|a| ParserChange::Attribute { node: *target, ns: a.name.ns.clone(), name: a.name.local.clone() }));
            }
            dom.add_attrs_if_missing(*target, convert(attrs))
        });
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.limit.last.set(None);
        self.access.with(|dom| {
            self.note_removed(dom, *target);
            dom.remove(*target)
        });
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        self.limit.last.set(None);
        self.access.with(|dom| {
            while let Some(c) = dom.first_child(*node) {
                self.note_removed(dom, c);
                dom.append_child(*new_parent, c);
                self.note_added(dom, c);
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
    parse_into_with(text, dom, document, true);
}

/// Parses an HTML document into the empty document `document` (`DOMParser`). No script runs.
pub fn parse_into(text: &str, dom: &mut Dom, document: NodeId) {
    parse_into_with(text, dom, document, false);
}

/// The same. With `shadow`, a `template` element with `shadowrootmode` makes a shadow root (`parseHTMLUnsafe`).
pub fn parse_into_with(text: &str, dom: &mut Dom, document: NodeId, shadow: bool) {
    let sink = sink!(Borrowed(RefCell::new(dom)), document, document, false, shadow);
    html5ever::parse_document(sink, options(false)).one(text);
}

/// Parses HTML text into a new `Dom`.
pub fn parse(text: &str) -> Dom {
    let mut dom = crate::dom::new_dom();
    parse_document(text, &mut dom);
    dom
}

/// Parses HTML text as the content of `context` (the fragment parsing algorithm of `innerHTML`).
/// Returns a new fragment node that has the nodes. The nodes have the owner document of `context`.
pub fn parse_fragment(dom: &mut Dom, context: NodeId, text: &str, scripting: bool) -> NodeId {
    parse_fragment_with(dom, context, text, scripting, false)
}

/// The same. With `shadow`, a `template` element with `shadowrootmode` makes a shadow root (`setHTMLUnsafe`).
pub fn parse_fragment_with(dom: &mut Dom, context: NodeId, text: &str, scripting: bool, shadow: bool) -> NodeId {
    let owner = dom.document_of(context);
    let holder = dom.create_fragment_in(owner);
    let result = dom.create_fragment_in(owner);
    // A context that is not an element (a `DocumentFragment`) parses as the content of a `body`.
    let context = if dom.is_element(context) {
        context
    } else {
        dom.create_element_in(owner, QualName::new(None, html5ever::ns!(html), LocalName::from("body")), Vec::new())
    };
    let sink = sink!(Borrowed(RefCell::new(&mut *dom)), holder, owner, false, shadow);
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
    /// The text of `document.write` that the parser did not read: one queue for each script of the parser that
    /// runs now. The last queue belongs to the innermost script. The parser reads it first.
    writes: Vec<BufferQueue>,
    /// A `script` element with `src` that came from the text of `document.write`. The parser reads no more text
    /// before the page ran it.
    blocked: Option<NodeId>,
    /// A VM that is in the place of the VM of the page during a step. html5ever gives the sink only a shared
    /// reference to itself, so the sink must own the VM that it changes. The parser gets only a reference to the
    /// VM of the page (a native function has no more). Thus a step swaps the two VMs, and swaps them back.
    spare: Option<Box<Vm>>,
    /// `document.open` made the parser, and `document.close` did not end it. The first queue of `writes` is the
    /// place for the text of `document.write` while no script of the parser runs.
    opened: bool,
    /// `document.close` ran in a script of the parser: the parser ends after the script.
    closing: bool,
    /// The number of bytes of `document.write` that can be in the parser: the text that waits, and the text of a token
    /// that has no end. It is zero when the parser read all the text and the text changed the tree.
    held: usize,
    /// The bytes that the parser of a script holds: the text that waits, and the token that has no end.
    charge: Option<crate::budget::Charge>,
}

/// A change that a step of the parser made, for the `MutationObserver` objects.
pub(crate) enum ParserChange {
    Added { parent: NodeId, node: NodeId, prev: Option<NodeId>, next: Option<NodeId> },
    Removed { parent: NodeId, node: NodeId, prev: Option<NodeId>, next: Option<NodeId> },
    /// Text came to the end of a text node. `old` is the text before the step.
    Text { node: NodeId, old: String },
    Attribute { node: NodeId, ns: Namespace, name: LocalName },
}

impl DocumentParser {
    /// The changes of the steps since the last call, if `observe` was true before the steps.
    pub(crate) fn take_changes(&mut self) -> Vec<ParserChange> {
        self.tokenizer.sink.sink.changes.take().unwrap_or_default()
    }

    /// Says if the parser keeps its changes: a script has an observer.
    pub(crate) fn observe(&mut self, on: bool) {
        *self.tokenizer.sink.sink.changes.borrow_mut() = on.then(Vec::new);
    }

    /// Makes a parser for the document of the VM. Scripting is on: the content of `<noscript>` is text.
    /// `spare` is a VM that the parser uses as a place holder (see the field). `into_spare` gives it back.
    pub fn new(vm: &Vm, spare: Box<Vm>) -> DocumentParser {
        let document = vm.document();
        let sink = sink!(Lent(RefCell::new(None)), document, document, true, true);
        let opts = options(true);
        DocumentParser {
            tokenizer: Tokenizer::new(TreeBuilder::new(sink, opts.tree_builder), opts.tokenizer),
            input: BufferQueue::default(),
            writes: Vec::new(),
            blocked: None,
            spare: Some(spare),
            opened: false,
            closing: false,
            held: 0,
            charge: None,
        }
    }

    /// Makes the parser of `document.open` for a document. `scripting`: a page shows the document, so its scripts run.
    /// `shadow` says if a `template` element of the text makes a shadow root. The parser needs `set_spare` before a step.
    pub(crate) fn opened(document: NodeId, scripting: bool, shadow: bool) -> DocumentParser {
        let sink = sink!(Lent(RefCell::new(None)), document, document, true, shadow);
        let opts = options(scripting);
        DocumentParser {
            tokenizer: Tokenizer::new(TreeBuilder::new(sink, opts.tree_builder), opts.tokenizer),
            input: BufferQueue::default(),
            writes: vec![BufferQueue::default()],
            blocked: None,
            spare: None,
            opened: true,
            closing: false,
            held: 0,
            charge: None,
        }
    }

    /// True until `document.close` ends a parser that `document.open` made: the parser waits for more text.
    pub(crate) fn is_open(&self) -> bool {
        self.opened
    }

    /// `document.close`: the parser gets no more text. While a script of the parser runs, the parser ends after it.
    pub(crate) fn close(&mut self) {
        if self.opened {
            self.closing = true;
            self.end_open();
        }
    }

    /// Ends the place for the text of `document.write` after `document.close`, if no script of the parser runs: the
    /// rest of the text goes to the input.
    pub(crate) fn end_open(&mut self) {
        if self.closing && !self.script_runs() {
            (self.opened, self.closing) = (false, false);
            self.leave_script();
        }
    }

    /// Counts the bytes that the parser holds, with `more` new bytes. False: the budget has no room for them.
    pub(crate) fn hold(&mut self, budget: &std::rc::Rc<crate::budget::Budget>, more: usize, foreign: bool) -> bool {
        let bytes = self.held + more;
        // A short text has no charge: most calls give one.
        if self.charge.as_ref().map_or(0, |c| c.bytes()) == bytes || (self.charge.is_none() && bytes < 1024) {
            return true;
        }
        self.charge = None;
        self.charge = crate::budget::Charge::take(budget, bytes, foreign);
        self.charge.is_some()
    }

    /// Gives the parser the VM that it needs for its steps (see the field).
    pub(crate) fn set_spare(&mut self, spare: Box<Vm>) {
        self.spare = Some(spare);
    }

    /// Takes that VM. The parser makes no step before `set_spare`.
    pub(crate) fn take_spare(&mut self) -> Option<Box<Vm>> {
        self.spare.take()
    }

    pub fn into_spare(self) -> Box<Vm> {
        self.spare.expect("the parser has its spare VM between two steps")
    }

    /// Adds text to the end of the input.
    pub fn push(&mut self, text: &str) {
        if !text.is_empty() {
            self.input.push_back(StrTendril::from_slice(text));
        }
    }

    fn lend<R>(&mut self, vm: &mut Vm, f: impl FnOnce(&mut Self) -> R) -> R {
        let mut held = self.spare.take().expect("a step of the parser does not start in a step");
        std::mem::swap(&mut *held, vm);
        *self.tokenizer.sink.sink.access.0.borrow_mut() = Some(held);
        let r = f(self);
        let mut held = self.tokenizer.sink.sink.access.0.borrow_mut().take().expect("the sink has the VM");
        std::mem::swap(&mut *held, vm);
        self.spare = Some(held);
        r
    }

    /// Reads one queue until a script ends or the queue is empty.
    fn feed(&mut self, vm: &mut Vm, queue: &BufferQueue) -> ParseStep {
        let version = vm.version();
        let step = self.lend(vm, |p| loop {
            match p.tokenizer.feed(queue) {
                TokenizerResult::Script(node) => break ParseStep::Script(node),
                TokenizerResult::Done => break ParseStep::Input,
                // The input is text that is already decoded: a `meta` element does not change the encoding.
                TokenizerResult::EncodingIndicator(_) => {}
            }
        });
        if matches!(step, ParseStep::Input) && vm.version() != version {
            self.held = 0;
        }
        step
    }

    /// Parses until a script ends or the input is empty. The parser of `document.open` reads the text of
    /// `document.write` that waited for a script.
    pub fn step(&mut self, vm: &mut Vm) -> ParseStep {
        if self.opened {
            let queue = self.writes.pop().expect("an open parser has a place for the text");
            let step = self.feed(vm, &queue);
            self.writes.push(queue);
            return step;
        }
        let input = std::mem::take(&mut self.input);
        let step = self.feed(vm, &input);
        self.input = input;
        step
    }

    /// Tells the parser that the input has no more text.
    pub fn end(&mut self, vm: &mut Vm) {
        self.lend(vm, |p| p.tokenizer.end());
    }

    // `document.write`. The text of a call goes to the place where the parser reads next (the insertion point):
    // the parser reads it before the call returns, so the script sees the new nodes.

    /// A script of the parser starts. Its `document.write` calls add text before the text that the parser has now.
    pub fn enter_script(&mut self) {
        self.writes.push(BufferQueue::default());
    }

    /// The script of `enter_script` ended. Text that the parser did not read (a script of the text must load
    /// first) goes to the script around it, or to the front of the input.
    pub fn leave_script(&mut self) {
        let Some(rest) = self.writes.pop() else { return };
        let mut parts = Vec::new();
        while let Some(part) = rest.pop_front() {
            parts.push(part);
        }
        let target = self.writes.last().unwrap_or(&self.input);
        for part in parts.into_iter().rev() {
            target.push_front(part);
        }
    }

    /// True if a script of the parser runs now.
    pub(crate) fn script_runs(&self) -> bool {
        self.writes.len() > self.opened as usize
    }

    /// True while a script of the parser runs, and for an open parser of `document.open`: `document.write` adds text
    /// for the parser.
    pub fn in_script(&self) -> bool {
        !self.writes.is_empty()
    }

    /// Adds the text of `document.write` at the insertion point.
    pub fn write(&mut self, text: &str) {
        if let (Some(queue), false) = (self.writes.last(), text.is_empty()) {
            queue.push_back(StrTendril::from_slice(text));
            self.held += text.len();
        }
    }

    /// Reads the text of `document.write`. Returns a `script` element whose end tag the parser read: the caller
    /// runs it and calls the function again. Returns `None` when the text is read, or when a script blocks the parser.
    pub fn step_written(&mut self, vm: &mut Vm) -> Option<NodeId> {
        if self.blocked.is_some() {
            return None;
        }
        let queue = self.writes.pop()?;
        let step = self.feed(vm, &queue);
        self.writes.push(queue);
        match step {
            ParseStep::Script(node) => Some(node),
            ParseStep::Input => None,
        }
    }

    /// Stops the parser until the page ran this script (see `blocked`).
    pub fn block_on(&mut self, script: NodeId) {
        self.blocked = Some(script);
    }

    /// True if a script blocks the parser.
    pub(crate) fn is_blocked(&self) -> bool {
        self.blocked.is_some()
    }

    /// Takes the script that blocks the parser.
    pub fn take_blocked(&mut self) -> Option<NodeId> {
        self.blocked.take()
    }
}

// ---- Serialization ----

pub(crate) fn escape(text: &str, attr: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '"' if attr => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];
const RAW_TEXT: &[&str] = &["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext", "noscript"];

/// Writes text with the character references of the serializer.
pub(crate) fn escape_text(text: &str, out: &mut String) {
    escape(text, false, out);
}

/// Writes the start tag of an element with its attributes.
pub(crate) fn open_tag(dom: &Dom, n: NodeId, out: &mut String) {
    let Some(e) = dom.element(n) else { return };
    let name: &str = &e.name.local;
    out.push('<');
    out.push_str(name);
    // An element that `createElement` made with an `is` member has no `is` attribute.
    if let Some(is) = crate::dom::is_value(dom, n).filter(|_| !e.attrs.iter().any(|a| a.name.ns.is_empty() && &*a.name.local == "is")) {
        out.push_str(" is=\"");
        escape(is, true, out);
        out.push('"');
    }
    for a in &e.attrs {
        out.push(' ');
        // The serialized name of an attribute (HTML, section 13.3, "serializing HTML fragments").
        let prefix = match &*a.name.ns {
            "" => None,
            XML_NS => Some("xml"),
            XMLNS_NS if &*a.name.local == "xmlns" => None,
            XMLNS_NS => Some("xmlns"),
            XLINK_NS => Some("xlink"),
            _ => a.name.prefix.as_deref(),
        };
        if let Some(p) = prefix {
            out.push_str(p);
            out.push(':');
        }
        out.push_str(&a.name.local);
        out.push_str("=\"");
        escape(&a.value, true, out);
        out.push('"');
    }
    out.push('>');
}

/// Writes the end tag of an element. A void element has none.
pub(crate) fn close_tag(dom: &Dom, n: NodeId, out: &mut String) {
    let Some(e) = dom.element(n) else { return };
    let name: &str = &e.name.local;
    if e.name.ns == html5ever::ns!(html) && VOID.contains(&name) {
        return;
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

/// One item of the work list of the serializer. The serializer does not recurse: a tree has no depth limit.
enum Work {
    /// A node. The flag is true for a child of an element whose text is raw (`script`, `style`).
    Node(NodeId, bool),
    /// The end tag of an element.
    Close(NodeId),
    /// A shadow root, as a `template` element.
    Shadow(NodeId),
    /// The end tag of that `template` element.
    CloseShadow,
}

/// Which shadow roots the serializer writes, as `template` elements with `shadowrootmode` (`getHTML`).
#[derive(Default)]
pub struct ShadowOptions {
    /// Each shadow root that is serializable.
    pub serializable: bool,
    /// These shadow roots.
    pub roots: Vec<NodeId>,
}

/// Adds the children of `n` to the work list. The last item of the list is the first child.
fn push_children(dom: &Dom, n: NodeId, work: &mut Vec<Work>, shadow: Option<&ShadowOptions>) {
    let n = dom.template_contents(n).unwrap_or(n);
    let root = shadow.and_then(|o| {
        let root = dom.shadow_root(n)?;
        let data = dom.shadow_data(root)?;
        ((o.serializable && data.serializable) || o.roots.contains(&root)).then_some(root)
    });
    let raw = dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && RAW_TEXT.contains(&&*e.name.local));
    let at = work.len();
    work.extend(root.map(Work::Shadow));
    work.extend(dom.children(n).map(|c| Work::Node(c, raw)));
    work[at..].reverse();
}

/// Writes the HTML text of the children of a node (the fragment serializing algorithm).
pub fn serialize_children(dom: &Dom, n: NodeId, out: &mut String) {
    serialize_children_with(dom, n, out, None);
}

/// The same, with the shadow roots that the options name (`getHTML`).
pub fn serialize_children_with(dom: &Dom, n: NodeId, out: &mut String, shadow: Option<&ShadowOptions>) {
    let mut work = Vec::new();
    push_children(dom, n, &mut work, shadow);
    serialize_work(dom, work, out, shadow);
}

/// Writes the HTML text of a node and of its descendants.
pub fn serialize_node(dom: &Dom, n: NodeId, out: &mut String) {
    serialize_work(dom, vec![Work::Node(n, false)], out, None);
}

fn serialize_work(dom: &Dom, mut work: Vec<Work>, out: &mut String, shadow: Option<&ShadowOptions>) {
    while let Some(item) = work.pop() {
        let (n, raw) = match item {
            Work::Node(n, raw) => (n, raw),
            Work::Shadow(root) => {
                let data = dom.shadow_data(root).expect("a shadow root");
                out.push_str(if data.open { "<template shadowrootmode=\"open\"" } else { "<template shadowrootmode=\"closed\"" });
                for (on, name) in [(data.delegates_focus, "delegatesfocus"), (data.serializable, "serializable"), (data.clonable, "clonable")] {
                    if on {
                        out.push_str(" shadowroot");
                        out.push_str(name);
                        out.push_str("=\"\"");
                    }
                }
                out.push('>');
                work.push(Work::CloseShadow);
                push_children(dom, root, &mut work, shadow);
                continue;
            }
            Work::CloseShadow => {
                out.push_str("</template>");
                continue;
            }
            Work::Close(n) => {
                out.push_str("</");
                out.push_str(&dom.element(n).expect("an element").name.local);
                out.push('>');
                continue;
            }
        };
        match dom.kind(n) {
            NodeKind::Element => {
                let e = dom.element(n).expect("an element");
                let name: &str = &e.name.local;
                open_tag(dom, n, out);
                if e.name.ns == html5ever::ns!(html) && VOID.contains(&name) {
                    continue;
                }
                work.push(Work::Close(n));
                push_children(dom, n, &mut work, shadow);
            }
            NodeKind::Text if raw => out.push_str(dom.text(n).unwrap_or("")),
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
            NodeKind::ProcessingInstruction => {
                out.push_str("<?");
                out.push_str(dom.pi_target(n).unwrap_or(""));
                out.push(' ');
                out.push_str(dom.text(n).unwrap_or(""));
                out.push('>');
            }
            NodeKind::Document | NodeKind::Fragment => push_children(dom, n, &mut work, shadow),
        }
    }
}
