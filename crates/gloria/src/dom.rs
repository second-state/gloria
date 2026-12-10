//! The DOM tree API and its storage.
//!
//! Style, layout, selector matching, and paint use only the functions of `Dom`. The fields of a node are private.
//! Thus the storage can move into the heap of the engine and these users do not change
//! (see docs/browser-design.md, section 3).

use crate::geom::Rect;
use crate::style::ComputedStyle;
use html5ever::{LocalName, QualName};
use std::rc::Rc;

/// The handle of a node. It stays valid while the document lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Doctype,
    Element,
    Text,
    Comment,
    /// The content of a `<template>` element.
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuirksMode {
    NoQuirks,
    LimitedQuirks,
    Quirks,
}

/// The states of an element that selectors can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ElementState(pub u8);

impl ElementState {
    pub const HOVER: ElementState = ElementState(1);
    pub const ACTIVE: ElementState = ElementState(2);
    pub const FOCUS: ElementState = ElementState(4);
    pub const CHECKED: ElementState = ElementState(8);
    pub const DISABLED: ElementState = ElementState(16);
    /// The element has the focus and the user agent shows a focus ring (`:focus-visible`).
    pub const FOCUS_VISIBLE: ElementState = ElementState(32);
    /// The element is the target of the fragment of the URL (`:target`).
    pub const TARGET: ElementState = ElementState(64);
    pub fn contains(self, other: ElementState) -> bool {
        self.0 & other.0 == other.0
    }
}

#[derive(Clone, Debug)]
pub struct Attr {
    pub name: QualName,
    pub value: String,
}

/// The pseudo-elements that have a style slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pseudo {
    Before,
    After,
}

#[derive(Debug)]
pub struct ElementData {
    pub name: QualName,
    pub attrs: Vec<Attr>,
    id: Option<String>,
    classes: Vec<String>,
    state: ElementState,
    template_contents: Option<NodeId>,
    /// The value of a text control after a change by the user or by a script. `None`: the value comes from the content.
    value: Option<String>,
    /// The selectedness of an `option` after a change. `None`: the selectedness comes from the `selected` attribute.
    selected: Option<bool>,
    /// The selection of a text control: the anchor and the focus, as byte offsets in the value.
    selection: (usize, usize),
}

impl ElementData {
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
    pub fn classes(&self) -> &[String] {
        &self.classes
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name.ns.is_empty() && &*a.name.local == name)
            .map(|a| a.value.as_str())
    }
    fn refresh(&mut self) {
        self.id = self.attr("id").map(str::to_string);
        self.classes = self
            .attr("class")
            .map(|c| c.split_ascii_whitespace().map(str::to_string).collect())
            .unwrap_or_default();
    }
}

enum NodeData {
    Document,
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element(Box<ElementData>),
    Text(String),
    Comment(String),
    Fragment,
}

struct Node {
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev: Option<NodeId>,
    next: Option<NodeId>,
    data: NodeData,
    style: Option<Rc<ComputedStyle>>,
    pseudo_styles: [Option<Rc<ComputedStyle>>; 2],
    layout_rect: Option<Rect>,
}

/// One document.
pub struct Dom {
    nodes: Vec<Node>,
    quirks: QuirksMode,
    /// A number that grows with each change to the tree, to an attribute, or to a state.
    version: u64,
}

impl Default for Dom {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Children<'a> {
    dom: &'a Dom,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let n = self.next?;
        self.next = self.dom.next_sibling(n);
        Some(n)
    }
}

impl Dom {
    pub fn new() -> Dom {
        let mut dom = Dom {
            nodes: Vec::new(),
            quirks: QuirksMode::NoQuirks,
            version: 0,
        };
        dom.alloc(NodeData::Document);
        dom
    }

    fn alloc(&mut self, data: NodeData) -> NodeId {
        self.nodes.push(Node {
            parent: None,
            first_child: None,
            last_child: None,
            prev: None,
            next: None,
            data,
            style: None,
            pseudo_styles: [None, None],
            layout_rect: None,
        });
        NodeId(self.nodes.len() as u32 - 1)
    }

    fn node(&self, n: NodeId) -> &Node {
        &self.nodes[n.0 as usize]
    }

    fn node_mut(&mut self, n: NodeId) -> &mut Node {
        &mut self.nodes[n.0 as usize]
    }

    pub fn document(&self) -> NodeId {
        NodeId(0)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn quirks_mode(&self) -> QuirksMode {
        self.quirks
    }

    pub fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks = mode;
    }

    pub fn kind(&self, n: NodeId) -> NodeKind {
        match self.node(n).data {
            NodeData::Document => NodeKind::Document,
            NodeData::Doctype { .. } => NodeKind::Doctype,
            NodeData::Element(_) => NodeKind::Element,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Comment(_) => NodeKind::Comment,
            NodeData::Fragment => NodeKind::Fragment,
        }
    }

    pub fn parent(&self, n: NodeId) -> Option<NodeId> {
        self.node(n).parent
    }
    pub fn first_child(&self, n: NodeId) -> Option<NodeId> {
        self.node(n).first_child
    }
    pub fn last_child(&self, n: NodeId) -> Option<NodeId> {
        self.node(n).last_child
    }
    pub fn prev_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.node(n).prev
    }
    pub fn next_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.node(n).next
    }
    pub fn children(&self, n: NodeId) -> Children<'_> {
        Children {
            dom: self,
            next: self.first_child(n),
        }
    }

    /// The parent, if the parent is an element.
    pub fn parent_element(&self, n: NodeId) -> Option<NodeId> {
        self.parent(n)
            .filter(|p| self.kind(*p) == NodeKind::Element)
    }

    pub fn element(&self, n: NodeId) -> Option<&ElementData> {
        match &self.node(n).data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn is_element(&self, n: NodeId) -> bool {
        matches!(self.node(n).data, NodeData::Element(_))
    }

    pub fn local_name(&self, n: NodeId) -> Option<&LocalName> {
        self.element(n).map(|e| &e.name.local)
    }

    /// True if the node is an HTML element with this name.
    pub fn is_html(&self, n: NodeId, name: &str) -> bool {
        self.element(n)
            .is_some_and(|e| e.name.ns == html5ever::ns!(html) && &*e.name.local == name)
    }

    pub fn attr(&self, n: NodeId, name: &str) -> Option<&str> {
        self.element(n)?.attr(name)
    }

    pub fn has_attr(&self, n: NodeId, name: &str) -> bool {
        self.attr(n, name).is_some()
    }

    /// The text of a text node or of a comment.
    pub fn text(&self, n: NodeId) -> Option<&str> {
        match &self.node(n).data {
            NodeData::Text(t) | NodeData::Comment(t) => Some(t),
            _ => None,
        }
    }

    /// The text of all text nodes below the node, in tree order.
    pub fn text_content(&self, n: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(n, &mut out);
        out
    }

    fn collect_text(&self, n: NodeId, out: &mut String) {
        if let NodeData::Text(t) = &self.node(n).data {
            out.push_str(t);
        }
        for c in self.children(n) {
            self.collect_text(c, out);
        }
    }

    pub fn doctype(&self, n: NodeId) -> Option<(&str, &str, &str)> {
        match &self.node(n).data {
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => Some((name, public_id, system_id)),
            _ => None,
        }
    }

    pub fn state(&self, n: NodeId) -> ElementState {
        self.element(n).map(|e| e.state).unwrap_or_default()
    }

    pub fn template_contents(&self, n: NodeId) -> Option<NodeId> {
        self.element(n)?.template_contents
    }

    /// The root element (`<html>`).
    pub fn root_element(&self) -> Option<NodeId> {
        self.children(self.document()).find(|c| self.is_element(*c))
    }

    /// All nodes below `n` in tree order. `n` is not included.
    pub fn descendants(&self, n: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(n).collect();
        stack.reverse();
        while let Some(c) = stack.pop() {
            out.push(c);
            let at = stack.len();
            stack.extend(self.children(c));
            stack[at..].reverse();
        }
        out
    }

    // The style slot and the layout slot.

    pub fn style(&self, n: NodeId) -> Option<&Rc<ComputedStyle>> {
        self.node(n).style.as_ref()
    }
    pub fn set_style(&mut self, n: NodeId, style: Option<Rc<ComputedStyle>>) {
        self.node_mut(n).style = style;
    }
    pub fn pseudo_style(&self, n: NodeId, pseudo: Pseudo) -> Option<&Rc<ComputedStyle>> {
        self.node(n).pseudo_styles[pseudo as usize].as_ref()
    }
    pub fn set_pseudo_style(
        &mut self,
        n: NodeId,
        pseudo: Pseudo,
        style: Option<Rc<ComputedStyle>>,
    ) {
        self.node_mut(n).pseudo_styles[pseudo as usize] = style;
    }
    /// The border box of the first box of the node, in page coordinates without scroll offsets.
    pub fn layout_rect(&self, n: NodeId) -> Option<Rect> {
        self.node(n).layout_rect
    }
    pub fn set_layout_rect(&mut self, n: NodeId, rect: Option<Rect>) {
        self.node_mut(n).layout_rect = rect;
    }

    // Changes.

    pub fn create_element(&mut self, name: QualName, attrs: Vec<Attr>) -> NodeId {
        let mut e = ElementData {
            name,
            attrs,
            id: None,
            classes: Vec::new(),
            state: ElementState::default(),
            template_contents: None,
            value: None,
            selected: None,
            selection: (0, 0),
        };
        e.refresh();
        if e.attr("checked").is_some() {
            e.state.0 |= ElementState::CHECKED.0;
        }
        if e.attr("disabled").is_some() {
            e.state.0 |= ElementState::DISABLED.0;
        }
        let is_template = e.name.ns == html5ever::ns!(html) && &*e.name.local == "template";
        let id = self.alloc(NodeData::Element(Box::new(e)));
        if is_template {
            let contents = self.alloc(NodeData::Fragment);
            if let NodeData::Element(e) = &mut self.node_mut(id).data {
                e.template_contents = Some(contents);
            }
        }
        id
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.alloc(NodeData::Text(text.to_string()))
    }

    pub fn create_comment(&mut self, text: &str) -> NodeId {
        self.alloc(NodeData::Comment(text.to_string()))
    }

    pub fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        self.alloc(NodeData::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    /// Adds text to the end of a text node.
    pub fn append_text(&mut self, n: NodeId, text: &str) {
        if let NodeData::Text(t) = &mut self.node_mut(n).data {
            t.push_str(text);
            self.version += 1;
        }
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.insert_before(parent, child, None);
    }

    /// Puts `child` into `parent` before the node `before`, or at the end. The function removes `child` from its old parent first.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) {
        self.remove(child);
        let prev = match before {
            Some(b) => self.node(b).prev,
            None => self.node(parent).last_child,
        };
        {
            let c = self.node_mut(child);
            c.parent = Some(parent);
            c.prev = prev;
            c.next = before;
        }
        match prev {
            Some(p) => self.node_mut(p).next = Some(child),
            None => self.node_mut(parent).first_child = Some(child),
        }
        match before {
            Some(b) => self.node_mut(b).prev = Some(child),
            None => self.node_mut(parent).last_child = Some(child),
        }
        self.version += 1;
    }

    /// Removes the node from its parent. The node keeps its children.
    pub fn remove(&mut self, n: NodeId) {
        let (parent, prev, next) = {
            let node = self.node(n);
            (node.parent, node.prev, node.next)
        };
        let Some(parent) = parent else { return };
        match prev {
            Some(p) => self.node_mut(p).next = next,
            None => self.node_mut(parent).first_child = next,
        }
        match next {
            Some(x) => self.node_mut(x).prev = prev,
            None => self.node_mut(parent).last_child = prev,
        }
        let node = self.node_mut(n);
        node.parent = None;
        node.prev = None;
        node.next = None;
        self.version += 1;
    }

    pub fn set_attr(&mut self, n: NodeId, name: &str, value: &str) {
        if let NodeData::Element(e) = &mut self.node_mut(n).data {
            match e
                .attrs
                .iter_mut()
                .find(|a| a.name.ns.is_empty() && &*a.name.local == name)
            {
                Some(a) => a.value = value.to_string(),
                None => e.attrs.push(Attr {
                    name: QualName::new(None, html5ever::ns!(), LocalName::from(name)),
                    value: value.to_string(),
                }),
            }
            e.refresh();
            self.version += 1;
        }
    }

    /// Adds the attributes that the element does not have. The HTML parser uses this function.
    pub fn add_attrs_if_missing(&mut self, n: NodeId, attrs: Vec<Attr>) {
        if let NodeData::Element(e) = &mut self.node_mut(n).data {
            for a in attrs {
                if !e.attrs.iter().any(|x| x.name == a.name) {
                    e.attrs.push(a);
                }
            }
            e.refresh();
            self.version += 1;
        }
    }

    pub fn remove_attr(&mut self, n: NodeId, name: &str) {
        if let NodeData::Element(e) = &mut self.node_mut(n).data {
            let before = e.attrs.len();
            e.attrs.retain(|a| !(a.name.ns.is_empty() && &*a.name.local == name));
            if e.attrs.len() != before {
                e.refresh();
                self.version += 1;
            }
        }
    }

    // The state of form controls.

    fn element_mut(&mut self, n: NodeId) -> Option<&mut ElementData> {
        match &mut self.node_mut(n).data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// The value of a form control. An `input` has its changed value or its `value` attribute. A `textarea` has its
    /// changed value or its text content. A `select` has the value of its first selected option.
    /// An `option` has its `value` attribute or its text.
    pub fn control_value(&self, n: NodeId) -> String {
        let Some(e) = self.element(n) else { return String::new() };
        if let Some(v) = &e.value {
            return v.clone();
        }
        if self.is_html(n, "textarea") {
            self.text_content(n)
        } else if self.is_html(n, "select") {
            let options = self.select_options(n);
            self.selected_index(n).and_then(|i| options.get(i)).map(|o| self.control_value(*o)).unwrap_or_default()
        } else if self.is_html(n, "option") {
            match e.attr("value") {
                Some(v) => v.to_string(),
                None => self.text_content(n).split_ascii_whitespace().collect::<Vec<_>>().join(" "),
            }
        } else {
            e.attr("value").unwrap_or("").to_string()
        }
    }

    /// Sets the value of a text control. The value does not come from the content after this call.
    pub fn set_control_value(&mut self, n: NodeId, value: &str) {
        if let Some(e) = self.element_mut(n) {
            if e.value.as_deref() != Some(value) {
                e.value = Some(value.to_string());
                self.version += 1;
            }
        }
    }

    /// True if the user or a script changed the value of the text control.
    pub fn has_changed_value(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.value.is_some())
    }

    /// Makes the value of a text control come from the content again. A form reset uses this function.
    pub fn reset_control_value(&mut self, n: NodeId) {
        if let Some(e) = self.element_mut(n) {
            if e.value.take().is_some() || e.selected.take().is_some() {
                self.version += 1;
            }
        }
    }

    /// The checkedness of a check box or of a radio button.
    pub fn checked(&self, n: NodeId) -> bool {
        self.state(n).contains(ElementState::CHECKED)
    }

    pub fn set_checked(&mut self, n: NodeId, on: bool) {
        self.set_state(n, ElementState::CHECKED, on);
    }

    /// The `option` elements of a `select`, in tree order.
    pub fn select_options(&self, select: NodeId) -> Vec<NodeId> {
        self.descendants(select).into_iter().filter(|n| self.is_html(*n, "option")).collect()
    }

    /// The selectedness of an `option`.
    pub fn option_selected(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.selected.unwrap_or_else(|| e.attr("selected").is_some()))
    }

    pub fn set_option_selected(&mut self, n: NodeId, on: bool) {
        if self.option_selected(n) != on {
            if let Some(e) = self.element_mut(n) {
                e.selected = Some(on);
                self.version += 1;
            }
        }
    }

    /// The index of the first selected option of a `select`. A drop-down list without a selected option shows its
    /// first option that is not disabled.
    pub fn selected_index(&self, select: NodeId) -> Option<usize> {
        let options = self.select_options(select);
        if let Some(i) = options.iter().position(|o| self.option_selected(*o)) {
            return Some(i);
        }
        let list_box = self.has_attr(select, "multiple")
            || self.attr(select, "size").and_then(|s| s.trim().parse::<u32>().ok()).is_some_and(|s| s > 1);
        if list_box {
            return None;
        }
        options.iter().position(|o| !self.has_attr(*o, "disabled")).or(if options.is_empty() { None } else { Some(0) })
    }

    /// Selects one option of a `select` and removes the selectedness of the others. `None` selects no option.
    pub fn set_selected_index(&mut self, select: NodeId, index: Option<usize>) {
        for (i, o) in self.select_options(select).into_iter().enumerate() {
            self.set_option_selected(o, Some(i) == index);
        }
    }

    /// The selection of a text control: the anchor and the focus, as byte offsets in the value.
    /// The two are equal when the selection is only a caret.
    pub fn selection(&self, n: NodeId) -> (usize, usize) {
        self.element(n).map(|e| e.selection).unwrap_or_default()
    }

    /// Sets the selection of a text control. The function does not change the version: the tree is the same.
    pub fn set_selection(&mut self, n: NodeId, anchor: usize, focus: usize) {
        if let Some(e) = self.element_mut(n) {
            e.selection = (anchor, focus);
        }
    }

    pub fn set_state(&mut self, n: NodeId, state: ElementState, on: bool) {
        if let NodeData::Element(e) = &mut self.node_mut(n).data {
            let old = e.state;
            if on {
                e.state.0 |= state.0;
            } else {
                e.state.0 &= !state.0;
            }
            if old != e.state {
                self.version += 1;
            }
        }
    }
}
