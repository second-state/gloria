//! The top layer of a document (CSS Positioned Layout 4, section 3), and the inert elements (HTML Standard,
//! section 6.3).
//!
//! The elements of the top layer are the modal dialogs, the popovers that show, and the elements on the full screen. Their boxes are children of the
//! viewport, and they paint over the boxes of the document in the order in which they came. This module has the
//! list. The algorithms of popovers and dialogs run events, so they are in the bindings (`js/popover.js`).

use crate::dom::{self, Dom, DomTree, ElementState, NodeId};
use std::collections::{BTreeMap, HashMap};

/// The reason for which an element is in the top layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopKind {
    /// A `dialog` that `showModal` opened.
    Modal,
    /// A popover in the list of the auto popovers, in the list of the hint popovers, or in no list.
    Auto,
    Hint,
    Manual,
    /// An element on the full screen (`crate::fullscreen`). The bindings cannot add this kind.
    Fullscreen,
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
        match self {
            TopKind::Modal => ElementState::MODAL,
            TopKind::Fullscreen => ElementState::FULLSCREEN_LAYER,
            _ => ElementState::POPOVER_OPEN,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TopItem {
    kind: TopKind,
    /// The state of the `popover` attribute when the popover came. A hint popover can be in the list of the auto
    /// popovers.
    attr: Option<TopKind>,
    /// The button that opened the popover. The Tab key goes from it into the popover.
    source: Option<NodeId>,
    /// A script asked for the full screen for this element, and not only for an element of the frame in it.
    own: bool,
}

/// Elements in the order in which they came. A script can put many elements into a list, so each operation for one
/// element needs a time that does not grow with the list.
#[derive(Default)]
struct Ordered {
    next: usize,
    nodes: BTreeMap<usize, NodeId>,
    places: HashMap<NodeId, usize>,
}

impl Ordered {
    /// Adds an element at the end. An element of the list keeps its place.
    fn add(&mut self, n: NodeId) {
        if let std::collections::hash_map::Entry::Vacant(e) = self.places.entry(n) {
            self.nodes.insert(*e.insert(self.next), n);
            self.next += 1;
        }
    }

    fn remove(&mut self, n: NodeId) {
        if let Some(at) = self.places.remove(&n) {
            self.nodes.remove(&at);
        }
    }

    fn iter(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.values().copied()
    }
}

/// The top layer of one document.
#[derive(Default)]
pub(crate) struct TopLayer {
    /// The elements, from the lowest one.
    order: Ordered,
    items: HashMap<NodeId, TopItem>,
    /// The elements of each kind (`TopKind::index`).
    kinds: [Ordered; 5],
    /// The elements that closed and that a transition of `overlay` can keep in the top layer. They have a place in
    /// `order`, and they are not in `items` and `kinds`.
    leaving: Ordered,
    /// The topmost element on the full screen left the document.
    left: bool,
    /// The connected `dialog` elements with the `open` attribute, in the order in which they opened.
    dialogs: Ordered,
    /// The popovers that show and whose `popover` attribute changed. The bindings hide them before a script
    /// continues (`js::boundary`).
    changed: Vec<NodeId>,
    /// The number of the close watchers that the scripts made (`CloseWatcher`).
    pub(crate) watchers: usize,
}

impl TopLayer {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.items.iter().flat_map(|(n, i)| [Some(*n), i.source]).flatten().chain(self.leaving.iter()).chain(self.dialogs.iter()).chain(self.changed.iter().copied())
    }

    /// True if a press of the Escape key or of the mouse can close something.
    pub(crate) fn can_close(&self) -> bool {
        self.watchers > 0 || [&self.dialogs, &self.kinds[TopKind::Auto as usize], &self.kinds[TopKind::Hint as usize]].iter().any(|l| !l.nodes.is_empty())
    }

    /// The elements of one kind, from the lowest one.
    pub(crate) fn of_kind(&self, kind: TopKind) -> Vec<NodeId> {
        self.kinds[kind as usize].iter().collect()
    }

    /// The topmost element on the full screen.
    pub(crate) fn fullscreen(&self) -> Option<NodeId> {
        self.kinds[TopKind::Fullscreen as usize].nodes.last_key_value().map(|(_, n)| *n)
    }

    pub(crate) fn fullscreen_count(&self) -> usize {
        self.kinds[TopKind::Fullscreen as usize].nodes.len()
    }

    pub(crate) fn is_own_fullscreen(&self, n: NodeId) -> bool {
        self.items.get(&n).is_some_and(|i| i.own)
    }

    pub(crate) fn take_left(&mut self) -> bool {
        std::mem::take(&mut self.left)
    }

    pub(crate) fn kind(&self, n: NodeId) -> Option<TopKind> {
        self.items.get(&n).map(|i| i.kind)
    }

    /// The popovers with the button that opened each one.
    pub fn sources(&self) -> Vec<(NodeId, NodeId)> {
        self.order.iter().filter_map(|n| Some((n, self.items.get(&n)?.source?))).collect()
    }

    /// The place of an element in the top layer.
    pub(crate) fn place(&self, n: NodeId) -> Option<usize> {
        self.order.places.get(&n).copied()
    }

    pub(crate) fn dialogs(&self) -> Vec<NodeId> {
        self.dialogs.iter().collect()
    }

    pub(crate) fn has_changed(&self) -> bool {
        !self.changed.is_empty()
    }

    pub(crate) fn take_changed(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.changed)
    }

    fn modal(&self) -> Option<NodeId> {
        self.kinds[TopKind::Modal as usize].nodes.last_key_value().map(|(_, n)| *n)
    }

    fn take(&mut self, n: NodeId) {
        self.order.remove(n);
        self.leaving.remove(n);
        if let Some(i) = self.items.remove(&n) {
            self.kinds[i.kind as usize].remove(n);
        }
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
    let top = &mut dom.doc_data_mut(document).top;
    top.items.insert(n, TopItem { kind, attr, source, own: false });
    top.order.add(n);
    top.kinds[kind as usize].add(n);
    dom.set_state(n, kind.state(), true);
}

/// Puts an element on the full screen. `own`: a script asked for this element.
pub(crate) fn add_fullscreen(dom: &mut Dom, n: NodeId, own: bool) {
    add(dom, n, TopKind::Fullscreen, None);
    let document = dom.document_of(n);
    if let Some(i) = dom.doc_data_mut(document).top.items.get_mut(&n) {
        i.own = own;
    }
    if dom.parent(n) == Some(document) {
        dom.set_state(n, ElementState(ElementState::FULLSCREEN_LAYER.0 ^ ElementState::FULLSCREEN.0), false);
    }
}

/// Takes an element out of the top layer of its document.
pub(crate) fn take_out(dom: &mut Dom, n: NodeId) {
    let document = dom.document_of(n);
    dom.doc_data_mut(document).top.take(n);
    dom.set_state(n, ElementState::IN_TOP, false);
}

/// A modal dialog or a popover closes. A transition of `overlay` can keep it in the top layer for a time (CSS Positioned
/// Layout 4, section 3.3). The next cascade pass knows the transitions, and then `settle` takes the other elements out. A
/// script does not see the element in the top layer any more, and the user cannot use it.
pub(crate) fn leave(dom: &mut Dom, n: NodeId) {
    let shows = crate::css::properties::has_discrete_transitions() && dom.style(n).is_some_and(|s| s.display != crate::style::Display::None);
    let document = dom.document_of(n);
    let top = &mut dom.doc_data_mut(document).top;
    let Some(kind) = top.kind(n).filter(|k| shows && *k != TopKind::Fullscreen) else { return take_out(dom, n) };
    top.items.remove(&n);
    top.kinds[kind as usize].remove(n);
    top.leaving.add(n);
    dom.set_state(n, ElementState::LEAVING, true);
}

/// The work after a cascade pass: an element that closed stays in the top layer only while its style has
/// `overlay: auto`. Returns true if an element went out, and then the styles need one more pass.
pub(crate) fn settle(dom: &mut Dom) -> bool {
    let leaving = &dom.document_data().top.leaving;
    if leaving.nodes.is_empty() {
        return false;
    }
    let out: Vec<NodeId> = leaving.iter().filter(|n| dom.style(*n).is_none_or(|s| s.overlay == crate::style::Overlay::None)).collect();
    out.iter().for_each(|n| take_out(dom, *n));
    !out.is_empty()
}

/// The work after a node left the tree of `document`: the top layer loses the elements `gone`, which went with the
/// node. A popover that goes away closes the popovers that came after it in its list. No event tells it.
pub(crate) fn after_remove(dom: &mut Dom, document: NodeId, gone: Vec<NodeId>) {
    for n in gone {
        let top = &mut dom.doc_data_mut(document).top;
        top.left |= top.fullscreen() == Some(n);
        let mut closed = vec![n];
        if let Some(kind) = top.kind(n).filter(|k| matches!(k, TopKind::Auto | TopKind::Hint)) {
            let list = &top.kinds[kind as usize];
            closed.extend(list.nodes.range(list.places[&n] + 1..).map(|(_, n)| *n));
        }
        for n in closed {
            dom.doc_data_mut(document).top.take(n);
            dom.set_state(n, ElementState::IN_TOP, false);
        }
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
    if open {
        dialogs.add(n);
    } else {
        dialogs.remove(n);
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
    // The list can have an element two times: the second time, the element does not show any more.
    if top.items.get(&n).is_some_and(|i| i.attr != state) && top.changed.last() != Some(&n) {
        top.changed.push(n);
        dom.vm_mut().request_boundary();
    }
}

/// True if the document of the page can have inert elements.
pub(crate) fn can_have_inert(dom: &Dom) -> bool {
    let top = &dom.document_data().top;
    dom::has_inert(dom) || top.modal().is_some() || !top.leaving.nodes.is_empty()
}

/// True if the user cannot use the node: the node or an ancestor of it in the flat tree has the `inert` attribute,
/// it closed and is still in the top layer, or a modal dialog that does not contain the node blocks the document.
pub(crate) fn is_inert(dom: &Dom, n: NodeId) -> bool {
    InertNodes::default().has(dom, n)
}

/// The answers of `is_inert` for many nodes of one tree that does not change. Each ancestor is read one time.
#[derive(Default)]
pub(crate) struct InertNodes(HashMap<NodeId, bool>);

impl InertNodes {
    pub(crate) fn has(&mut self, dom: &Dom, n: NodeId) -> bool {
        let top = &dom.doc_data(dom.document_of(n)).top;
        let (modal, leaving) = (top.modal(), &top.leaving.places);
        let attrs = dom::has_inert(dom);
        if modal.is_none() && !attrs && leaving.is_empty() {
            return false;
        }
        let mut path = Vec::new();
        let mut at = Some(n);
        let inert = loop {
            let Some(x) = at else { break modal.is_some() };
            if let Some(known) = self.0.get(&x) {
                break *known;
            }
            path.push(x);
            if leaving.contains_key(&x) || (attrs && is_html(dom, x) && dom.has_attr(x, "inert")) {
                break true;
            }
            if modal == Some(x) {
                // The content of the dialog is not inert, also if the dialog is in an element with `inert`.
                break false;
            }
            at = dom.flat_parent_element(x);
        };
        self.0.extend(path.into_iter().map(|x| (x, inert)));
        inert
    }
}
