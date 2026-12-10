//! HTML parsing. html5ever calls a `TreeSink`. The sink makes nodes through the DOM tree API.

use crate::dom::{Attr, Dom, DomTree, NodeId, NodeKind, QuirksMode};
use html5ever::interface::{ElemName, ElementFlags, NodeOrText, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName};
use std::borrow::Cow;
use std::cell::RefCell;

struct Sink<'a> {
    dom: RefCell<&'a mut Dom>,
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
    attrs
        .into_iter()
        .map(|a| Attr {
            name: a.name,
            value: a.value.to_string(),
        })
        .collect()
}

impl Sink<'_> {
    /// Appends a node or text to `parent` before `before`. Text joins the text node that is before the position.
    fn insert(&self, parent: NodeId, child: NodeOrText<NodeId>, before: Option<NodeId>) {
        let mut dom = self.dom.borrow_mut();
        match child {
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
                        dom.insert_before(parent, n, before);
                    }
                }
            }
        }
    }
}

impl TreeSink for Sink<'_> {
    type Handle = NodeId;
    type Output = ();
    type ElemName<'b>
        = Name
    where
        Self: 'b;

    fn finish(self) {}

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        self.dom.borrow().document()
    }

    fn elem_name<'b>(&'b self, target: &'b NodeId) -> Name {
        Name(
            self.dom
                .borrow()
                .element(*target)
                .expect("html5ever asks only for the names of elements")
                .name
                .clone(),
        )
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> NodeId {
        self.dom.borrow_mut().create_element(name, convert(attrs))
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.dom.borrow_mut().create_comment(&text)
    }

    fn create_pi(&self, _target: StrTendril, data: StrTendril) -> NodeId {
        self.dom.borrow_mut().create_comment(&data)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        self.insert(*parent, child, None);
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let has_parent = self.dom.borrow().parent(*element).is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        let mut dom = self.dom.borrow_mut();
        let n = dom.create_doctype(&name, &public_id, &system_id);
        let doc = dom.document();
        dom.append_child(doc, n);
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        self.dom
            .borrow()
            .template_contents(*target)
            .expect("the element is a template")
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: html5ever::interface::QuirksMode) {
        use html5ever::interface::QuirksMode as Q;
        self.dom.borrow_mut().set_quirks_mode(match mode {
            Q::Quirks => QuirksMode::Quirks,
            Q::LimitedQuirks => QuirksMode::LimitedQuirks,
            Q::NoQuirks => QuirksMode::NoQuirks,
        });
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let parent = self.dom.borrow().parent(*sibling);
        if let Some(parent) = parent {
            self.insert(parent, new_node, Some(*sibling));
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        self.dom
            .borrow_mut()
            .add_attrs_if_missing(*target, convert(attrs));
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.dom.borrow_mut().remove(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let mut dom = self.dom.borrow_mut();
        while let Some(c) = dom.first_child(*node) {
            dom.append_child(*new_parent, c);
        }
    }
}

/// Parses an HTML document into an empty `Dom`.
///
/// Scripting is off for the parser: the content of `<noscript>` is parsed as elements, because scripts do not run.
pub fn parse_document(text: &str, dom: &mut Dom) {
    let mut opts = ParseOpts::default();
    opts.tree_builder.scripting_enabled = false;
    html5ever::parse_document(
        Sink {
            dom: RefCell::new(dom),
        },
        opts,
    )
    .one(text);
}

/// Parses HTML text into a new `Dom`.
pub fn parse(text: &str) -> Dom {
    let mut dom = crate::dom::new_dom();
    parse_document(text, &mut dom);
    dom
}
