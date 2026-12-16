//! The top layer of a document (CSS Positioned Layout 4, section 3), and the inert elements (HTML Standard,
//! section 6.3).
//!
//! The elements of the top layer are the modal dialogs and the popovers that show. Their boxes are children of the
//! viewport, and they paint over the boxes of the document in the order in which they came. This module has the
//! list. The algorithms of popovers and dialogs run events, so they are in the bindings (`js/popover.js`).

use crate::dom::{self, Dom, DomTree, ElementState, NodeId};

/// The reason for which an element is in the top layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopKind {
    /// A `dialog` that `showModal` opened.
    Modal,
    /// A popover in the list of the auto popovers, in the list of the hint popovers, or in no list.
    Auto,
    Hint,
    Manual,
}

impl TopKind {
    /// The number of the kind for the bindings. Zero is an element that is not in the top layer.
    pub(crate) fn number(self) -> u8 {
        self as u8 + 1
    }

    pub(crate) fn from_number(n: usize) -> Option<TopKind> {
        [TopKind::Modal, TopKind::Auto, TopKind::Hint, TopKind::Manual].get(n.wrapping_sub(1)).copied()
    }

    fn state(self) -> ElementState {
        if self == TopKind::Modal { ElementState::MODAL } else { ElementState::POPOVER_OPEN }
    }
}

#[derive(Clone, Copy, Debug)]
struct TopItem {
    node: NodeId,
    kind: TopKind,
    /// The state of the `popover` attribute when the popover came. A hint popover can be in the list of the auto
    /// popovers.
    attr: Option<TopKind>,
    /// The button that opened the popover. The Tab key goes from it into the popover.
    source: Option<NodeId>,
}

/// The top layer of one document.
#[derive(Default)]
pub(crate) struct TopLayer {
    /// The elements, from the lowest one.
    items: Vec<TopItem>,
    /// The connected `dialog` elements with the `open` attribute, in the order in which they opened.
    dialogs: Vec<NodeId>,
    /// The popovers that show and whose `popover` attribute changed. The bindings hide them before a script
    /// continues (`js::boundary`).
    changed: Vec<NodeId>,
    /// The number of the close watchers that the scripts made (`CloseWatcher`).
    pub(crate) watchers: usize,
}

impl TopLayer {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.items.iter().flat_map(|i| [Some(i.node), i.source]).flatten().chain(self.dialogs.iter().copied()).chain(self.changed.iter().copied())
    }

    /// True if a press of the Escape key or of the mouse can close something.
    pub(crate) fn can_close(&self) -> bool {
        self.watchers > 0 || !self.dialogs.is_empty() || self.items.iter().any(|i| matches!(i.kind, TopKind::Auto | TopKind::Hint))
    }

    /// The elements of one kind, from the lowest one.
    pub(crate) fn of_kind(&self, kind: TopKind) -> Vec<NodeId> {
        self.items.iter().filter(|i| i.kind == kind).map(|i| i.node).collect()
    }

    pub(crate) fn kind(&self, n: NodeId) -> Option<TopKind> {
        self.items.iter().find(|i| i.node == n).map(|i| i.kind)
    }

    /// The popovers with the button that opened each one.
    pub fn sources(&self) -> Vec<(NodeId, NodeId)> {
        self.items.iter().filter_map(|i| Some((i.node, i.source?))).collect()
    }

    /// The place of an element in the top layer.
    pub(crate) fn place(&self, n: NodeId) -> Option<usize> {
        self.items.iter().position(|i| i.node == n)
    }

    pub(crate) fn dialogs(&self) -> &[NodeId] {
        &self.dialogs
    }

    pub(crate) fn has_changed(&self) -> bool {
        !self.changed.is_empty()
    }

    pub(crate) fn take_changed(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.changed)
    }

    fn modal(&self) -> Option<NodeId> {
        self.items.iter().rev().find(|i| i.kind == TopKind::Modal).map(|i| i.node)
    }
}

fn is_html(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html))
}

/// The state of the `popover` attribute of an element. `None`: the element is not a popover.
pub(crate) fn popover_state(dom: &Dom, n: NodeId) -> Option<TopKind> {
    if !is_html(dom, n) {
        return None;
    }
    let value = dom.attr(n, "popover")?;
    Some(if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        TopKind::Auto
    } else if value.eq_ignore_ascii_case("hint") {
        TopKind::Hint
    } else {
        TopKind::Manual
    })
}

/// Puts an element on the top of the top layer of its document.
pub(crate) fn add(dom: &mut Dom, n: NodeId, kind: TopKind, source: Option<NodeId>) {
    take_out(dom, n);
    let document = dom.document_of(n);
    let attr = popover_state(dom, n);
    dom.doc_data_mut(document).top.items.push(TopItem { node: n, kind, attr, source });
    dom.set_state(n, kind.state(), true);
}

/// Takes an element out of the top layer of its document.
pub(crate) fn take_out(dom: &mut Dom, n: NodeId) {
    let document = dom.document_of(n);
    dom.doc_data_mut(document).top.items.retain(|i| i.node != n);
    dom.set_state(n, ElementState::TOP_LAYER, false);
}

/// The work after a node left the tree of `document`: the top layer loses the elements that are not connected. A
/// popover that goes away closes the popovers that came after it in its list. No event tells it.
pub(crate) fn after_remove(dom: &mut Dom, document: NodeId) {
    let items = &dom.doc_data(document).top.items;
    let mut gone = Vec::new();
    let mut closed: Vec<TopKind> = Vec::new();
    for i in items {
        if !dom.is_connected(i.node) {
            gone.push(i.node);
            if matches!(i.kind, TopKind::Auto | TopKind::Hint) {
                closed.push(i.kind);
            }
        } else if closed.contains(&i.kind) {
            gone.push(i.node);
        }
    }
    for n in gone {
        dom.doc_data_mut(document).top.items.retain(|i| i.node != n);
        dom.set_state(n, ElementState::TOP_LAYER, false);
    }
}

/// The `open` attribute of an element changed, or the element came into a document or went out of it.
pub(crate) fn dialog_changed(dom: &mut Dom, n: NodeId) {
    if !dom.is_html(n, "dialog") {
        return;
    }
    let open = dom.is_connected(n) && dom.has_attr(n, "open");
    let document = dom.document_of(n);
    let dialogs = &mut dom.doc_data_mut(document).top.dialogs;
    if !open {
        dialogs.retain(|x| *x != n);
    } else if !dialogs.contains(&n) {
        dialogs.push(n);
    }
}

/// The `popover` attribute of an element changed. A popover that shows hides if its attribute has a new state.
pub(crate) fn popover_attr_changed(dom: &mut Dom, n: NodeId) {
    if !dom.state(n).contains(ElementState::POPOVER_OPEN) {
        return;
    }
    let state = popover_state(dom, n);
    let document = dom.document_of(n);
    let top = &mut dom.doc_data_mut(document).top;
    if top.items.iter().any(|i| i.node == n && i.attr != state) && !top.changed.contains(&n) {
        top.changed.push(n);
        dom.vm_mut().request_boundary();
    }
}

/// True if the document of the page can have inert elements.
pub(crate) fn can_have_inert(dom: &Dom) -> bool {
    dom::has_inert(dom) || dom.document_data().top.modal().is_some()
}

/// True if the user cannot use the node: the node or an ancestor of it in the flat tree has the `inert` attribute,
/// or a modal dialog that does not contain the node blocks the document.
pub(crate) fn is_inert(dom: &Dom, n: NodeId) -> bool {
    let modal = dom.doc_data(dom.document_of(n)).top.modal();
    let attrs = dom::has_inert(dom);
    if modal.is_none() && !attrs {
        return false;
    }
    let mut at = Some(n);
    while let Some(x) = at {
        if attrs && is_html(dom, x) && dom.has_attr(x, "inert") {
            return true;
        }
        if modal == Some(x) {
            // The content of the dialog is not inert, also if the dialog is in an element with `inert`.
            return false;
        }
        at = dom.flat_parent_element(x);
    }
    modal.is_some()
}
