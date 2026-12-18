//! The bindings of `Node`, `Element`, `Document`, and `CharacterData`: the tree, the attributes, and the lookups.

use super::collections::{self, Kind};
use super::{arg, define, dom_err, hook, js, node_arg, nv, opt_node_arg, opt_str, string, string_or_empty, this_el, this_node, trusted, R};
use crate::css::select::{parse_selectors, use_steps, with_steps, Impl, Matcher};
use crate::dom::{self, Attr, DomTree, NodeId, NodeKind, QuirksMode, ReadyState};
use gloria_js::{JsResult, ObjId, Value, Vm};
use html5ever::{LocalName, Namespace, Prefix, QualName};
use selectors::parser::SelectorList;
use std::collections::HashMap;

/// The slots of `JsData::slots` that the bindings use. The prelude uses the slots from `SLOT_PRELUDE`.
pub(crate) const SLOT_CHILD_NODES: usize = 0;
pub(crate) const SLOT_CHILDREN: usize = 1;
pub(crate) const SLOT_CLASS_LIST: usize = 2;
pub(crate) const SLOT_STYLE: usize = 3;
pub(crate) const SLOT_DATASET: usize = 4;
pub(crate) const SLOT_ATTRIBUTES: usize = 5;
/// The script of a `script` element started. It does not run a second time.
pub(crate) const SLOT_STARTED: usize = 6;
/// The `elements` of a form, or the `options` of a `select` element.
pub(crate) const SLOT_LIST: usize = 7;
/// The context object of a `canvas` element (`crate::canvas::Context`). The prelude does not use this slot.
pub(crate) const SLOT_CANVAS: usize = 12;

pub(crate) fn slot(vm: &Vm, target: Value, index: usize) -> Value {
    dom::js_data(vm, target).and_then(|d| d.slots.get(index).copied()).unwrap_or(Value::UNDEFINED)
}

pub(crate) fn set_slot(vm: &mut Vm, target: Value, index: usize, v: Value) {
    if let Some(d) = dom::js_data_mut(vm, target) {
        if d.slots.len() <= index {
            d.slots.resize(index + 1, Value::UNDEFINED);
        }
        d.slots[index] = v;
    }
}

/// The slot of the `indeterminate` property of an `input` element (`dom.js`).
const INDETERMINATE: usize = 9;

/// Sets the `indeterminate` property and the state for `:indeterminate`.
pub(crate) fn set_indeterminate(vm: &mut Vm, n: NodeId, on: bool) {
    if vm.state(n).contains(dom::ElementState::INDETERMINATE) != on {
        set_slot(vm, n.value(), INDETERMINATE, Value::bool(on));
        vm.set_state(n, dom::ElementState::INDETERMINATE, on);
    }
}

// ---- The changes of the tree, with the checks of the DOM Standard ----

/// Tells the observers about a change, if a `MutationObserver` exists.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record(
    vm: &mut Vm,
    kind: &str,
    target: NodeId,
    added: &[NodeId],
    removed: &[NodeId],
    prev: Option<NodeId>,
    next: Option<NodeId>,
    attr: Option<(&str, &str)>,
    old: Option<&str>,
) -> JsResult<()> {
    // A change of the tree can change the nodes of a slot.
    super::shadow::slot_signals(vm)?;
    if !js(vm).observing && !js(vm).custom {
        return Ok(());
    }
    mutation_record(vm, kind, target, added, removed, prev, next, attr, old)
}

/// The part of `record` for the observers and for the custom elements.
#[allow(clippy::too_many_arguments)]
fn mutation_record(
    vm: &mut Vm,
    kind: &str,
    target: NodeId,
    added: &[NodeId],
    removed: &[NodeId],
    prev: Option<NodeId>,
    next: Option<NodeId>,
    attr: Option<(&str, &str)>,
    old: Option<&str>,
) -> JsResult<()> {
    let (observing, custom) = (js(vm).observing, js(vm).custom);
    let kind = vm.str(kind);
    let (added_nodes, removed_nodes): (Vec<Value>, Vec<Value>) = (added.iter().map(|n| n.value()).collect(), removed.iter().map(|n| n.value()).collect());
    // The local name of the attribute and its namespace (null for no namespace).
    let (ns, attr) = match attr {
        Some((ns, local)) => (opt_str(vm, Some(ns).filter(|n| !n.is_empty())), vm.str(local)),
        None => (Value::NULL, Value::NULL),
    };
    let old = opt_str(vm, old);
    if observing {
        // `addedNodes` and `removedNodes` of a `MutationRecord` are static `NodeList` objects.
        let added = collections::new(vm, target.value(), Kind::Static(added_nodes.clone()));
        let removed = collections::new(vm, target.value(), Kind::Static(removed_nodes.clone()));
        hook(vm, "mutation", &[kind, target.value(), added, removed, nv(prev), nv(next), attr, old, ns])?;
    }
    let added = Value::obj(vm.new_array(added_nodes));
    let removed = Value::obj(vm.new_array(removed_nodes));
    let args = [kind, target.value(), added, removed, nv(prev), nv(next), attr, old, ns];
    // The reactions of custom elements wait until the function of the DOM returns to the script (`js::boundary`).
    if custom && hook(vm, "customReaction", &args)? == Value::TRUE {
        vm.request_boundary();
    }
    Ok(())
}

/// Tells the observers about the changes that a step of the parser made. The custom elements of the parser get their
/// reactions from the upgrade of the document.
pub(crate) fn parser_records(vm: &mut Vm, changes: Vec<crate::html::ParserChange>) -> JsResult<()> {
    use crate::html::ParserChange as C;
    for change in changes {
        if !js(vm).observing {
            return Ok(());
        }
        let (kind, target, added, removed, prev, next, attr, old) = match &change {
            C::Added { parent, node, prev, next } => ("childList", *parent, Some(*node), None, *prev, *next, None, None),
            C::Removed { parent, node, prev, next } => ("childList", *parent, None, Some(*node), *prev, *next, None, None),
            C::Text { node, old } => ("characterData", *node, None, None, None, None, None, Some(old.as_str())),
            C::Attribute { node, ns, name } => ("attributes", *node, None, None, None, None, Some((&**ns, &**name)), None),
        };
        count_text(vm, old)?;
        mutation_record(vm, kind, target, added.as_slice(), removed.as_slice(), prev, next, attr, old)?;
    }
    Ok(())
}

/// Tells the prelude that a node went from the document `old` to the document `new` (the "adopt" algorithm):
/// each custom element below the node gets an `adoptedCallback` reaction. The node has its new document already.
pub(crate) fn adopted(vm: &mut Vm, node: NodeId, old: NodeId, new: NodeId) -> JsResult<()> {
    if old != new && js(vm).custom && hook(vm, "customAdopted", &[node.value(), old.value(), new.value()])? == Value::TRUE {
        vm.request_boundary();
    }
    Ok(())
}

fn is_parent_kind(vm: &Vm, n: NodeId) -> bool {
    matches!(vm.kind(n), NodeKind::Document | NodeKind::Fragment | NodeKind::Element)
}

/// The steps of the task for one ancestor that a native function reads. The read of a node needs the time of
/// about 3 steps of the interpreter (`docs/performance.md`, "The DOM tree in a loop of a script").
pub(crate) const ANCESTOR_STEPS: u64 = 3;

/// Counts the ancestors of `n` as steps of the task. A native function that walks from a node to its root
/// calls this function: the time of the walk grows with the depth of the tree, and a script controls the depth.
pub(crate) fn count_ancestors(vm: &mut Vm, n: NodeId) -> JsResult<()> {
    let mut levels = 0;
    let mut cur = vm.composed_parent(n);
    while let Some(c) = cur {
        levels += 1;
        cur = vm.composed_parent(c);
    }
    vm.tick(levels * ANCESTOR_STEPS)
}

/// `DomTree::contains`, with the walk counted as steps of the task.
pub(crate) fn contains_counted(vm: &mut Vm, n: NodeId, other: NodeId) -> JsResult<bool> {
    let mut levels = 0;
    let mut cur = Some(other);
    while let Some(c) = cur {
        if c == n {
            break;
        }
        levels += 1;
        cur = vm.parent(c);
    }
    vm.tick(levels * ANCESTOR_STEPS)?;
    Ok(cur.is_some())
}

/// The checks before an insertion ("ensure pre-insert validity").
fn check_insert(vm: &mut Vm, parent: NodeId, node: NodeId, child: Option<NodeId>) -> JsResult<()> {
    if !is_parent_kind(vm, parent) {
        return dom_err(vm, "HierarchyRequestError", "This node cannot have children");
    }
    // A node without children contains only itself: the usual insertion does not walk the ancestors of the
    // parent. The walk for a node with children counts as steps of the task, so that the step budget ends a
    // script that moves a tree into a deep tree again and again.
    let contains = node == parent || (vm.first_child(node).is_some() && contains_counted(vm, node, parent)?);
    if contains {
        return dom_err(vm, "HierarchyRequestError", "The new child contains the parent");
    }
    if child.is_some_and(|c| vm.parent(c) != Some(parent)) {
        return dom_err(vm, "NotFoundError", "The reference node is not a child of this node");
    }
    check_kinds(vm, parent, node, child, None)
}

/// The part of the validity check that reads the kinds of the nodes. `node` goes before `child`, or it replaces `gone`.
/// A document has at most one doctype and one element, in this order.
fn check_kinds(vm: &mut Vm, parent: NodeId, node: NodeId, child: Option<NodeId>, gone: Option<NodeId>) -> JsResult<()> {
    let to_document = vm.kind(parent) == NodeKind::Document;
    match vm.kind(node) {
        NodeKind::Document => return dom_err(vm, "HierarchyRequestError", "A document cannot be a child"),
        NodeKind::Text if to_document => return dom_err(vm, "HierarchyRequestError", "A document cannot have a text child"),
        NodeKind::Doctype if !to_document => return dom_err(vm, "HierarchyRequestError", "Only a document can have a doctype"),
        _ => {}
    }
    if !to_document {
        return Ok(());
    }
    let elements = match vm.kind(node) {
        NodeKind::Element => 1,
        NodeKind::Fragment => {
            if vm.children(node).any(|c| vm.kind(c) == NodeKind::Text) {
                return dom_err(vm, "HierarchyRequestError", "A document cannot have a text child");
            }
            vm.children(node).filter(|c| vm.is_element(*c)).count()
        }
        _ => 0,
    };
    let doctype = vm.kind(node) == NodeKind::Doctype;
    if elements == 0 && !doctype {
        return Ok(());
    }
    let place = child.or(gone);
    let kinds: Vec<(NodeId, NodeKind)> = vm.children(parent).map(|c| (c, vm.kind(c))).collect();
    let at = place.and_then(|p| kinds.iter().position(|(c, _)| *c == p)).unwrap_or(kinds.len());
    let same = if doctype { NodeKind::Doctype } else { NodeKind::Element };
    if elements > 1 || kinds.iter().any(|(c, k)| *k == same && Some(*c) != gone) {
        return dom_err(vm, "HierarchyRequestError", "A document can have only one element child and one doctype");
    }
    // The child that `node` replaces does not count for the order.
    let wrong = if doctype { kinds[..at].iter().any(|(_, k)| *k == NodeKind::Element) } else { kinds[at..].iter().any(|(c, k)| *k == NodeKind::Doctype && Some(*c) != gone) };
    if wrong {
        return dom_err(vm, "HierarchyRequestError", "The doctype of a document is before its element");
    }
    Ok(())
}

/// `$.checkInsert(parent, node)`: the checks before an insertion at the end.
fn internal_check_insert(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (parent, node) = (node_arg(vm, arg(args, 0))?, node_arg(vm, arg(args, 1))?);
    check_insert(vm, parent, node, None)?;
    Ok(Value::UNDEFINED)
}

/// Removes a node from its parent, with a record for the observers.
pub(crate) fn remove_node(vm: &mut Vm, node: NodeId) -> JsResult<()> {
    let Some(parent) = vm.parent(node) else { return Ok(()) };
    let (prev, next) = (vm.prev_sibling(node), vm.next_sibling(node));
    // The check of the focus walks from the element with the focus to its root. The count is before the
    // removal: a task that ends here leaves the tree as it was.
    if let Some(f) = vm.document_data().focus {
        count_ancestors(vm, f)?;
    }
    vm.tick(dom::ranges::count(vm, node))?;
    vm.remove(node);
    // A removed element cannot keep the focus.
    if let Some(f) = vm.document_data().focus {
        if vm.composed_contains(node, f) {
            // The hosts of the shadow trees around the element have the state too.
            let mut cur = Some(f);
            while let Some(n) = cur {
                vm.set_state(n, dom::ElementState::FOCUS, false);
                cur = vm.containing_shadow_root(n).and_then(|r| vm.shadow_host(r));
            }
            vm.document_data_mut().focus = None;
        }
    }
    record(vm, "childList", parent, &[], &[node], prev, next, None, None)
}

/// Inserts `node` into `parent` before `child` (the "pre-insert" algorithm). A fragment gives its children.
pub(crate) fn insert(vm: &mut Vm, parent: NodeId, node: NodeId, child: Option<NodeId>) -> JsResult<()> {
    check_insert(vm, parent, node, child)?;
    // The reference is the next sibling when the node is its own reference.
    let before = if child == Some(node) { vm.next_sibling(node) } else { child };
    let nodes: Vec<NodeId> = if vm.kind(node) == NodeKind::Fragment { vm.children(node).collect() } else { vec![node] };
    if vm.kind(node) == NodeKind::Fragment {
        for n in &nodes {
            vm.remove(*n);
        }
        record(vm, "childList", node, &[], &nodes, None, None, None, None)?;
    } else {
        remove_node(vm, node)?;
    }
    let prev = match before {
        Some(b) => vm.prev_sibling(b),
        None => vm.last_child(parent),
    };
    let document = vm.document_of(parent);
    for n in &nodes {
        let old = vm.document_of(*n);
        vm.insert_before(parent, *n, before);
        // The reaction of the adoption is before the reaction of the insertion.
        adopted(vm, *n, old, document)?;
    }
    record(vm, "childList", parent, &nodes, &[], prev, before, None, None)?;
    if vm.is_connected(parent) {
        for n in nodes {
            connected(vm, n)?;
        }
        // A script that had no text when it came into the document runs when it gets its text.
        if vm.is_html(parent, "script") {
            super::window::prepare_script(vm, parent)?;
        }
    }
    Ok(())
}

/// The steps for a tree that came into the document: a `script` element runs.
fn connected(vm: &mut Vm, root: NodeId) -> JsResult<()> {
    let mut scripts: Vec<NodeId> = Vec::new();
    if vm.is_html(root, "script") {
        scripts.push(root);
    }
    // The scripts of a shadow tree run too.
    let all = if vm.has_shadow_trees() { vm.composed_descendants(root) } else { vm.descendants(root) };
    scripts.extend(all.iter().copied().filter(|n| vm.is_html(*n, "script")));
    for s in scripts {
        super::window::prepare_script(vm, s)?;
    }
    let mut metas: Vec<NodeId> = Vec::new();
    if vm.is_html(root, "meta") {
        metas.push(root);
    }
    metas.extend(vm.descendants(root).into_iter().filter(|n| vm.is_html(*n, "meta")));
    drop(all);
    for m in metas {
        meta_refresh(vm, m);
    }
    Ok(())
}

/// A `meta` element with `http-equiv="refresh"` that a script put into the document, or whose attributes a script
/// set: the page starts the refresh after the task, as it does for an element of the parser.
fn meta_refresh(vm: &mut Vm, el: NodeId) {
    if !vm.is_connected(el) || !vm.attr(el, "http-equiv").is_some_and(|v| v.eq_ignore_ascii_case("refresh")) {
        return;
    }
    let Some(content) = vm.attr(el, "content").map(str::to_string) else { return };
    if let Some(c) = super::core(vm) {
        c.actions.push_back(crate::page::Action::Refresh(content));
    }
}

/// Replaces all children of `parent` with `node` (or with nothing).
pub(crate) fn replace_all(vm: &mut Vm, parent: NodeId, node: Option<NodeId>) -> JsResult<()> {
    let old: Vec<NodeId> = vm.children(parent).collect();
    for n in &old {
        vm.remove(*n);
    }
    if !old.is_empty() {
        record(vm, "childList", parent, &[], &old, None, None, None, None)?;
    }
    match node {
        Some(n) => insert(vm, parent, n, None),
        None => Ok(()),
    }
}

/// Sets the attribute without a namespace whose local name is `name`, with a record for the observers.
pub(crate) fn set_attribute(vm: &mut Vm, el: NodeId, name: &str, value: &str) -> JsResult<()> {
    set_attribute_ns(vm, el, QualName::new(None, html5ever::ns!(), LocalName::from(name)), value)
}

/// Sets the attribute with the namespace and the local name of `name` (`DomTree::set_attr_ns`), with a record
/// for the observers. All bindings set attributes with this function.
pub(crate) fn set_attribute_ns(vm: &mut Vm, el: NodeId, name: QualName, value: &str) -> JsResult<()> {
    let (ns, local) = (name.ns.clone(), name.local.clone());
    let old = vm.element(el).and_then(|e| e.attr_ns(&ns, &local)).map(str::to_string);
    count_text(vm, old.as_deref())?;
    count_text(vm, Some(value))?;
    // A new `type` of an `input` can set its `value` attribute (`forms::type_changed`).
    let old_value = (ns.is_empty() && &*local == "type").then(|| vm.attr(el, "value").map(str::to_string));
    vm.set_attr_ns(el, name, value);
    if ns.is_empty() {
        attribute_changed(vm, el, &local)?;
    }
    record(vm, "attributes", el, &[], &[], None, None, Some((&ns, &local)), old.as_deref())?;
    // The record of that change comes after the record of `type`. A value that is the same as before gets no record.
    match old_value {
        Some(before) if vm.attr(el, "value") != before.as_deref() => {
            record(vm, "attributes", el, &[], &[], None, None, Some(("", "value")), before.as_deref())
        }
        _ => Ok(()),
    }
}

/// Removes the attribute without a namespace whose local name is `name`, with a record for the observers.
pub(crate) fn remove_attribute(vm: &mut Vm, el: NodeId, name: &str) -> JsResult<()> {
    remove_attribute_ns(vm, el, "", name)
}

/// Removes the attribute with the namespace `ns` ("" for no namespace) and the local name `local`, with a record
/// for the observers.
pub(crate) fn remove_attribute_ns(vm: &mut Vm, el: NodeId, ns: &str, local: &str) -> JsResult<()> {
    let old = vm.element(el).and_then(|e| e.attr_ns(ns, local)).map(str::to_string);
    if vm.remove_attr_ns(el, ns, local) {
        if ns.is_empty() {
            attribute_changed(vm, el, local)?;
        }
        record(vm, "attributes", el, &[], &[], None, None, Some((ns, local)), old.as_deref())?;
    }
    Ok(())
}

fn attribute_changed(vm: &mut Vm, el: NodeId, name: &str) -> JsResult<()> {
    // The event handler of the attribute is compiled again at the next use.
    if let Some(kind) = name.strip_prefix("on") {
        if let Some(d) = dom::js_data_mut(vm, el.value()) {
            d.listeners.retain(|l| {
                let stale = l.handler && &*l.kind == kind;
                if stale {
                    l.removed.set(true);
                }
                !stale
            });
        }
    }
    if name == "src" && vm.is_html(el, "script") && vm.is_connected(el) {
        super::window::prepare_script(vm, el)?;
    }
    // An image loads when its `src` changes, also when the element is not in the document (`new Image()`, or an
    // element that a script made and did not insert yet). The element gets a `load` or an `error` event.
    if matches!(name, "src" | "srcset" | "sizes") && vm.is_html(el, "img") {
        // The page holds the element until its event. The GC must keep it in this task also.
        vm.document_data_mut().pinned.push(el);
        super::with_core(vm, |vm, c| c.script_image(vm, el));
    }
    // An image that waited for its lazy load starts it in the eager state (`crate::lazy`).
    if name == "loading" && vm.is_html(el, "img") {
        vm.document_data_mut().pinned.push(el);
        super::with_core(vm, |vm, c| c.loading_changed(vm, el));
    }
    if matches!(name, "content" | "http-equiv") && vm.is_html(el, "meta") {
        meta_refresh(vm, el);
    }
    Ok(())
}

pub(crate) fn html_name(vm: &Vm, n: NodeId, name: &str) -> String {
    // An HTML element in an HTML document has attribute names in lower case.
    if vm.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html)) && vm.doc_data(vm.document_of(n)).html {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

/// A valid attribute local name (DOM, section 1.4): at least one character, without ASCII white space, NULL,
/// '/', '=', and '>'. `setAttribute` and `toggleAttribute` check the qualified name with this rule.
fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '=' | '>'))
}

/// A valid element local name (DOM, section 1.4).
fn valid_element_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    if first.is_ascii_alphabetic() {
        return !name.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '>'));
    }
    let other = |c: char| matches!(c, ':' | '_') || c >= '\u{80}';
    other(first) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.') || other(c))
}

/// A valid namespace prefix (DOM, section 1.4).
fn valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty() && !prefix.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '>'))
}

// ---- Node ----

/// The data of `this` if it is an `Attr` object. An `Attr` is a node outside of each tree (DOM, section 4.9.2):
/// it has no parent and no children. The functions of `Node` check for it first.
fn attr_this(vm: &Vm, this: Value) -> Option<&collections::AttrRef> {
    collections::attr_data(vm, this)
}

fn node_type(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return Ok(Value::int(2));
    }
    let n = this_node(vm, this)?;
    Ok(Value::int(match vm.kind(n) {
        NodeKind::Element => 1,
        NodeKind::Text => 3,
        NodeKind::Comment => 8,
        NodeKind::Document => 9,
        NodeKind::Doctype => 10,
        NodeKind::Fragment => 11,
        NodeKind::ProcessingInstruction => 7,
    }))
}

fn tag_name_of(vm: &Vm, n: NodeId) -> String {
    let e = vm.element(n).expect("an element");
    let mut name = match &e.name.prefix {
        Some(p) => format!("{p}:{}", e.name.local),
        None => e.name.local.to_string(),
    };
    // An HTML element in an HTML document has its name in upper case.
    if e.name.ns == html5ever::ns!(html) && vm.doc_data(vm.document_of(n)).html {
        name.make_ascii_uppercase();
    }
    name
}

fn node_name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if let Some(a) = attr_this(vm, this) {
        let name = a.qualified_name();
        return Ok(vm.str(&name));
    }
    let n = this_node(vm, this)?;
    let name = match vm.kind(n) {
        NodeKind::Element => tag_name_of(vm, n),
        NodeKind::Text => "#text".to_string(),
        NodeKind::Comment => "#comment".to_string(),
        NodeKind::Document => "#document".to_string(),
        NodeKind::Doctype => vm.doctype(n).map(|d| d.0.to_string()).unwrap_or_default(),
        NodeKind::Fragment => "#document-fragment".to_string(),
        NodeKind::ProcessingInstruction => vm.pi_target(n).unwrap_or("").to_string(),
    };
    Ok(vm.str(&name))
}

fn node_value(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if let Some(a) = attr_this(vm, this) {
        let v = collections::attr_text(vm, a);
        return Ok(vm.str(&v));
    }
    let n = this_node(vm, this)?;
    let text = vm.text(n).map(str::to_string);
    Ok(opt_str(vm, text.as_deref()))
}

pub(crate) fn set_data(vm: &mut Vm, n: NodeId, text: &str) -> JsResult<()> {
    edit_data(vm, n, text, None)
}

/// Sets the text for a script that gives all of it: a boundary point of a range in the node goes to its start.
fn replace_data(vm: &mut Vm, n: NodeId, text: &str) -> JsResult<()> {
    let old = vm.text(n).map_or(0, str::len);
    edit_data(vm, n, text, Some((0, old, text.len())))
}

fn edit_data(vm: &mut Vm, n: NodeId, text: &str, edit: Option<dom::TextEdit>) -> JsResult<()> {
    vm.tick(dom::ranges::count(vm, n))?;
    let old = vm.text(n).map(str::to_string);
    vm.edit_text(n, text, edit);
    record(vm, "characterData", n, &[], &[], None, None, None, old.as_deref())
}

fn set_node_value(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        let text = string_or_empty(vm, arg(args, 0))?;
        collections::set_attr_text(vm, this, text)?;
        return Ok(Value::UNDEFINED);
    }
    let n = this_node(vm, this)?;
    if vm.text(n).is_some() {
        let text = string_or_empty(vm, arg(args, 0))?;
        replace_data(vm, n, &text)?;
    }
    Ok(Value::UNDEFINED)
}

fn text_content(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return node_value(vm, this, args);
    }
    let n = this_node(vm, this)?;
    match vm.kind(n) {
        NodeKind::Document | NodeKind::Doctype => Ok(Value::NULL),
        NodeKind::Text | NodeKind::Comment => {
            let t = vm.text(n).unwrap_or("").to_string();
            Ok(vm.str(&t))
        }
        _ => {
            let t = vm.text_content(n);
            Ok(vm.str(&t))
        }
    }
}

fn set_text_content(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return set_node_value(vm, this, args);
    }
    let n = this_node(vm, this)?;
    let text = string_or_empty(vm, arg(args, 0))?;
    match vm.kind(n) {
        NodeKind::Document | NodeKind::Doctype => {}
        NodeKind::Text | NodeKind::Comment => replace_data(vm, n, &text)?,
        _ => {
            let child = if text.is_empty() { None } else { Some(vm.create_text(&text)) };
            replace_all(vm, n, child)?;
        }
    }
    Ok(Value::UNDEFINED)
}

// An `Attr` object has no parent, no children, and no siblings.
macro_rules! link {
    ($name:ident, $f:ident) => {
        fn $name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
            if attr_this(vm, this).is_some() {
                return Ok(Value::NULL);
            }
            let n = this_node(vm, this)?;
            Ok(nv(vm.$f(n)))
        }
    };
}
link!(parent_node, parent);
link!(parent_element, parent_element);
link!(first_child, first_child);
link!(last_child, last_child);
link!(previous_sibling, prev_sibling);
link!(next_sibling, next_sibling);

fn owner_document(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if let Some(a) = attr_this(vm, this) {
        return Ok(collections::attr_document(vm, a));
    }
    let n = this_node(vm, this)?;
    Ok(nv(vm.owner_document(n)))
}

fn is_connected(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return Ok(Value::FALSE);
    }
    let n = this_node(vm, this)?;
    Ok(Value::bool(vm.in_document(n)))
}

fn has_child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return Ok(Value::FALSE);
    }
    let n = this_node(vm, this)?;
    Ok(Value::bool(vm.first_child(n).is_some()))
}

fn child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    if attr_this(vm, this).is_some() {
        return Ok(collections::cached(vm, this, SLOT_CHILD_NODES, Kind::Static(Vec::new())));
    }
    this_node(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_CHILD_NODES, Kind::ChildNodes))
}

/// A node argument of an insertion: `None` for an `Attr` object, which cannot be a child.
fn child_arg(vm: &mut Vm, v: Value) -> JsResult<Option<NodeId>> {
    if collections::attr_data(vm, v).is_some() {
        return Ok(None);
    }
    node_arg(vm, v).map(Some)
}

/// The parent of an insertion or of a removal: `None` for an `Attr` object, which cannot have children.
fn parent_this(vm: &mut Vm, this: Value) -> JsResult<Option<NodeId>> {
    if attr_this(vm, this).is_some() {
        return Ok(None);
    }
    this_node(vm, this).map(Some)
}

/// "Ensure pre-insert validity" (DOM, section 4.2.3) when the parent or the node is an `Attr` object.
fn insert_attr_err(vm: &mut Vm, parent: Option<NodeId>, child: Option<NodeId>) -> R {
    let Some(parent) = parent else { return dom_err(vm, "HierarchyRequestError", "This node cannot have children") };
    if child.is_some_and(|c| vm.parent(c) != Some(parent)) {
        return dom_err(vm, "NotFoundError", "The reference node is not a child of this node");
    }
    dom_err(vm, "HierarchyRequestError", "An attribute cannot be a child")
}

fn append_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = parent_this(vm, this)?;
    let node = child_arg(vm, arg(args, 0))?;
    let (Some(parent), Some(node)) = (parent, node) else { return insert_attr_err(vm, parent, None) };
    insert(vm, parent, node, None)?;
    Ok(node.value())
}

fn insert_before(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = parent_this(vm, this)?;
    let node = child_arg(vm, arg(args, 0))?;
    if args.len() < 2 {
        return vm.type_err("insertBefore needs 2 arguments");
    }
    // An `Attr` object is never a child: as the reference child, it is not a child of the parent.
    let attr_child = collections::attr_data(vm, arg(args, 1)).is_some();
    let child = if attr_child { None } else { opt_node_arg(vm, arg(args, 1))? };
    let (Some(parent), Some(node), false) = (parent, node, attr_child) else {
        if parent.is_some() && attr_child {
            return dom_err(vm, "NotFoundError", "The reference node is not a child of this node");
        }
        return insert_attr_err(vm, parent, child);
    };
    insert(vm, parent, node, child)?;
    Ok(node.value())
}

fn remove_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = parent_this(vm, this)?;
    let child = child_arg(vm, arg(args, 0))?;
    let (Some(parent), Some(child)) = (parent, child) else { return dom_err(vm, "NotFoundError", "The node is not a child of this node") };
    if vm.parent(child) != Some(parent) {
        return dom_err(vm, "NotFoundError", "The node is not a child of this node");
    }
    remove_node(vm, child)?;
    Ok(child.value())
}

fn replace_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = parent_this(vm, this)?;
    let node = child_arg(vm, arg(args, 0))?;
    let child = child_arg(vm, arg(args, 1))?;
    let Some(parent) = parent else { return insert_attr_err(vm, None, None) };
    let Some(child) = child else { return dom_err(vm, "NotFoundError", "The node is not a child of this node") };
    let Some(node) = node else { return insert_attr_err(vm, Some(parent), Some(child)) };
    if vm.parent(child) != Some(parent) {
        return dom_err(vm, "NotFoundError", "The node is not a child of this node");
    }
    if node != child {
        // The check runs for the tree without the old child, so a document can get a new root element.
        let next = if vm.next_sibling(child) == Some(node) { vm.next_sibling(node) } else { vm.next_sibling(child) };
        if !is_parent_kind(vm, parent) || node == parent || (vm.first_child(node).is_some() && contains_counted(vm, node, parent)?) {
            return dom_err(vm, "HierarchyRequestError", "The new child contains the parent");
        }
        // An error must leave the old child in its place.
        check_kinds(vm, parent, node, None, Some(child))?;
        remove_node(vm, child)?;
        insert(vm, parent, node, next)?;
    }
    Ok(child.value())
}

fn clone_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if let Some(a) = attr_this(vm, this) {
        let doc = NodeId::from_value(vm, collections::attr_document(vm, a)).expect("a document");
        return Ok(collections::clone_attr(vm, this, doc));
    }
    let n = this_node(vm, this)?;
    if vm.kind(n) == NodeKind::Document {
        let (html, content_type) = (vm.doc_data(n).html, vm.doc_data(n).content_type.clone());
        let copy = vm.create_document(html, &content_type);
        let quirks = vm.quirks_mode_of(n);
        vm.set_quirks_mode_of(copy, quirks);
        if vm.to_boolean(arg(args, 0)) {
            let mut child = vm.first_child(n);
            while let Some(c) = child {
                let made = vm.clone_node(c, true);
                vm.adopt(made, copy);
                vm.append_child(copy, made);
                child = vm.next_sibling(c);
            }
        }
        return Ok(copy.value());
    }
    let deep = vm.to_boolean(arg(args, 0));
    let copy = vm.clone_node(n, deep);
    load_images(vm, copy);
    Ok(copy.value())
}

fn contains(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    // An `Attr` object contains only itself, and no node contains it.
    if attr_this(vm, this).is_some() || collections::attr_data(vm, arg(args, 0)).is_some() {
        parent_this(vm, this)?;
        return Ok(Value::bool(vm.strict_equals(this, arg(args, 0))));
    }
    let n = this_node(vm, this)?;
    Ok(Value::bool(match opt_node_arg(vm, arg(args, 0))? {
        Some(other) => contains_counted(vm, n, other)?,
        None => false,
    }))
}

/// The path from the root to the node.
fn path(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let mut out = vec![n];
    let mut cur = n;
    while let Some(p) = vm.parent(cur) {
        out.push(p);
        cur = p;
    }
    out.reverse();
    out
}

/// True if `a` is before `b` in tree order. The two nodes are in the same tree.
pub(crate) fn precedes(vm: &Vm, a: NodeId, b: NodeId) -> bool {
    let (pa, pb) = (path(vm, a), path(vm, b));
    let common = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
    match (pa.get(common), pb.get(common)) {
        (None, _) => true,
        (_, None) => false,
        (Some(x), Some(y)) => {
            let mut cur = vm.next_sibling(*x);
            while let Some(c) = cur {
                if c == *y {
                    return true;
                }
                cur = vm.next_sibling(c);
            }
            false
        }
    }
}

/// The namespace ("" for no namespace) and the local name of an attribute.
type AttrKey = (String, String);

/// A node for `compareDocumentPosition`: the node, or the element of an `Attr` object, and the namespace and the
/// local name of the attribute. An `Attr` object without an element has no node.
fn position_node(vm: &mut Vm, v: Value, this: bool) -> JsResult<(Option<NodeId>, Option<AttrKey>)> {
    if let Some(a) = collections::attr_data(vm, v) {
        return Ok((a.element(vm), Some((a.ns().to_string(), a.local().to_string()))));
    }
    let n = if this { this_node(vm, v)? } else { node_arg(vm, v)? };
    Ok((Some(n), None))
}

/// `compareDocumentPosition` (DOM, section 4.4), with the steps for the attributes.
fn compare_document_position(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let other = arg(args, 0);
    let (node2, attr2) = position_node(vm, this, true)?;
    let (node1, attr1) = position_node(vm, other, false)?;
    if vm.strict_equals(this, other) {
        return Ok(Value::int(0));
    }
    // Disconnected, implementation specific, and an order that does not change.
    let id = |v: Value| v.as_obj().map_or(0, |o| o.0);
    let disconnected = 1 | 32 | if id(this) < id(other) { 4 } else { 2 };
    let (Some(node1), Some(node2)) = (node1, node2) else { return Ok(Value::int(disconnected)) };
    if let (Some(attr1), Some(attr2)) = (&attr1, &attr2) {
        if node1 == node2 {
            // Two attributes of one element: the order of the attribute list.
            let is = |a: &Attr, key: &AttrKey| *a.name.ns == *key.0 && *a.name.local == *key.1;
            for a in &vm.element(node2).expect("an element").attrs {
                if is(a, attr1) {
                    return Ok(Value::int(32 | 2));
                }
                if is(a, attr2) {
                    return Ok(Value::int(32 | 4));
                }
            }
        }
    }
    count_ancestors(vm, node1)?;
    count_ancestors(vm, node2)?;
    let bits = if vm.root_of(node1) != vm.root_of(node2) {
        disconnected
    } else if node1 == node2 {
        // One of the two is an attribute of the other: the element contains its attribute and precedes it.
        if attr2.is_some() { 8 | 2 } else { 16 | 4 }
    } else if attr1.is_none() && vm.contains(node1, node2) {
        8 | 2
    } else if attr2.is_none() && vm.contains(node2, node1) {
        16 | 4
    } else if precedes(vm, node1, node2) {
        2
    } else {
        4
    };
    Ok(Value::int(bits))
}

fn normalize(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let Some(root) = parent_this(vm, this)? else { return Ok(Value::UNDEFINED) };
    let texts: Vec<NodeId> = vm.descendants(root).into_iter().filter(|n| vm.kind(*n) == NodeKind::Text).collect();
    for t in texts {
        if vm.parent(t).is_none() {
            continue;
        }
        let mut text = vm.text(t).unwrap_or("").to_string();
        let old = text.len();
        // An empty node goes away, also before a node with text (DOM Standard, "normalize").
        if old == 0 {
            remove_node(vm, t)?;
            continue;
        }
        let mut joined = Vec::new();
        let mut next = vm.next_sibling(t);
        while let Some(n) = next.filter(|n| vm.kind(*n) == NodeKind::Text) {
            joined.push((n, text.len()));
            text.push_str(vm.text(n).unwrap_or(""));
            next = vm.next_sibling(n);
        }
        if text.len() > old {
            edit_data(vm, t, &text, Some((old, 0, text.len() - old)))?;
        }
        let ranges = dom::ranges::count(vm, t);
        for (n, at) in joined {
            if ranges > 0 {
                vm.tick(ranges + at as u64 / 64)?;
                dom::ranges::before_join(vm, t, text[..at].encode_utf16().count() as u32, n);
            }
            remove_node(vm, n)?;
        }
    }
    Ok(Value::UNDEFINED)
}

fn is_same_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    parent_this(vm, this)?;
    Ok(Value::bool(vm.strict_equals(this, arg(args, 0))))
}

fn get_root_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = parent_this(vm, this)?;
    // `{ composed: true }`: the root of the tree that has each shadow tree below its host.
    let composed = match arg(args, 0).as_obj() {
        Some(o) => {
            let key = vm.key("composed");
            let v = vm.get(o, key, arg(args, 0))?;
            vm.to_boolean(v)
        }
        None => false,
    };
    // An `Attr` object is the root of its own tree.
    let Some(n) = n else { return Ok(this) };
    count_ancestors(vm, n)?;
    Ok(if composed { vm.composed_root(n) } else { vm.root_of(n) }.value())
}

/// The element where "locate a namespace" and "locate a namespace prefix" start (DOM, section 4.4): the element,
/// the document element of a document, the element of an `Attr` object, or the parent element of another node.
fn lookup_start(vm: &mut Vm, this: Value) -> JsResult<Option<NodeId>> {
    if let Some(a) = attr_this(vm, this) {
        return Ok(a.element(vm));
    }
    let n = this_node(vm, this)?;
    let start = match vm.kind(n) {
        NodeKind::Element => Some(n),
        NodeKind::Document => vm.children(n).find(|c| vm.is_element(*c)),
        NodeKind::Doctype | NodeKind::Fragment => None,
        _ => vm.parent_element(n),
    };
    if let Some(s) = start {
        count_ancestors(vm, s)?;
    }
    Ok(start)
}

/// "Locate a namespace" (DOM, section 4.4) from the element `start`.
fn locate_namespace(vm: &Vm, start: Option<NodeId>, prefix: Option<&str>) -> Option<String> {
    let mut cur = start;
    while let Some(el) = cur {
        match prefix {
            Some("xml") => return Some(XML_NS.to_string()),
            Some("xmlns") => return Some(XMLNS_NS.to_string()),
            _ => {}
        }
        let e = vm.element(el).expect("an element");
        if !e.name.ns.is_empty() && e.name.prefix.as_deref() == prefix {
            return Some(e.name.ns.to_string());
        }
        // The declaration `xmlns:prefix="…"`, or `xmlns="…"` for no prefix.
        let declares = |a: &&Attr| {
            &*a.name.ns == XMLNS_NS
                && match prefix {
                    Some(p) => a.name.prefix.as_deref() == Some("xmlns") && &*a.name.local == p,
                    None => a.name.prefix.is_none() && &*a.name.local == "xmlns",
                }
        };
        if let Some(a) = e.attrs.iter().find(declares) {
            return (!a.value.is_empty()).then(|| a.value.clone());
        }
        cur = vm.parent_element(el);
    }
    None
}

/// "Locate a namespace prefix" (DOM, section 4.4) from the element `start`.
fn locate_prefix(vm: &Vm, start: Option<NodeId>, ns: &str) -> Option<String> {
    let mut cur = start;
    while let Some(el) = cur {
        let e = vm.element(el).expect("an element");
        if &*e.name.ns == ns {
            if let Some(p) = &e.name.prefix {
                return Some(p.to_string());
            }
        }
        if let Some(a) = e.attrs.iter().find(|a| a.name.prefix.as_deref() == Some("xmlns") && a.value == ns) {
            return Some(a.name.local.to_string());
        }
        cur = vm.parent_element(el);
    }
    None
}

/// A `DOMString?` argument, with `null` for the empty string.
fn nonempty_arg(vm: &mut Vm, v: Value) -> JsResult<Option<String>> {
    if v.is_nullish() {
        return Ok(None);
    }
    Ok(Some(string(vm, v)?).filter(|s| !s.is_empty()))
}

fn lookup_namespace_uri(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let prefix = nonempty_arg(vm, arg(args, 0))?;
    let start = lookup_start(vm, this)?;
    let ns = locate_namespace(vm, start, prefix.as_deref());
    Ok(opt_str(vm, ns.as_deref()))
}

fn lookup_prefix(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let ns = nonempty_arg(vm, arg(args, 0))?;
    let start = lookup_start(vm, this)?;
    let prefix = ns.and_then(|ns| locate_prefix(vm, start, &ns));
    Ok(opt_str(vm, prefix.as_deref()))
}

fn is_default_namespace(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let ns = nonempty_arg(vm, arg(args, 0))?;
    let start = lookup_start(vm, this)?;
    Ok(Value::bool(locate_namespace(vm, start, None) == ns))
}

/// `new Text(data)`.
pub(crate) fn text_constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    node_constructor(vm, |vm| {
        let data = data_arg(vm, args)?;
        Ok(vm.create_text(&data))
    })
}

/// `new Comment(data)`.
pub(crate) fn comment_constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    node_constructor(vm, |vm| {
        let data = data_arg(vm, args)?;
        Ok(vm.create_comment(&data))
    })
}

/// `new Document()`: an XML document without an element.
pub(crate) fn document_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    node_constructor(vm, |vm| Ok(vm.create_document(false, "application/xml")))
}

/// `new DocumentFragment()`.
pub(crate) fn fragment_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    node_constructor(vm, |vm| Ok(vm.create_fragment()))
}

fn data_arg(vm: &mut Vm, args: &[Value]) -> JsResult<String> {
    if arg(args, 0).is_undefined() { Ok(String::new()) } else { string(vm, arg(args, 0)) }
}

fn node_constructor(vm: &mut Vm, make: impl FnOnce(&mut Vm) -> JsResult<NodeId>) -> R {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("The constructor needs 'new'");
    }
    let n = make(vm)?;
    // A subclass gives its own prototype.
    let key = vm.key("prototype");
    if let Some(p) = nt.as_obj().and_then(|o| vm.get(o, key, nt).ok()).filter(|p| p.is_object()) {
        vm.heap.set_proto(ObjId(n.0), p);
    }
    Ok(n.value())
}

// ---- ParentNode and the element siblings ----

fn children(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_node(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_CHILDREN, Kind::Children))
}

fn first_element_child(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    Ok(nv(vm.children(n).find(|c| vm.is_element(*c))))
}

fn last_element_child(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let mut cur = vm.last_child(n);
    while let Some(c) = cur.filter(|c| !vm.is_element(*c)) {
        cur = vm.prev_sibling(c);
    }
    Ok(nv(cur))
}

fn child_element_count(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    Ok(Value::int(vm.children(n).filter(|c| vm.is_element(*c)).count() as i32))
}

fn previous_element_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let mut cur = vm.prev_sibling(n);
    while let Some(c) = cur.filter(|c| !vm.is_element(*c)) {
        cur = vm.prev_sibling(c);
    }
    Ok(nv(cur))
}

fn next_element_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let mut cur = vm.next_sibling(n);
    while let Some(c) = cur.filter(|c| !vm.is_element(*c)) {
        cur = vm.next_sibling(c);
    }
    Ok(nv(cur))
}

fn selectors_of(vm: &mut Vm, text: &str) -> JsResult<SelectorList<Impl>> {
    super::count_css(vm, text.len())?;
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    match parse_selectors(&mut parser) {
        Ok(list) => Ok(list),
        Err(_) => dom_err(vm, "SyntaxError", &format!("'{text}' is not a valid selector")),
    }
}

/// Gives `f` a function that tells if an element matches the selectors `text`, with the scope `scope`. The work counts
/// as steps: the text for each element, and each move of the matcher from one element to another (`:has()` goes to
/// each descendant).
fn select<T>(vm: &mut Vm, scope: NodeId, text: &str, f: impl FnOnce(&Vm, &mut dyn FnMut(NodeId) -> bool) -> T) -> JsResult<T> {
    let list = selectors_of(vm, text)?;
    let mut matcher = Matcher::new();
    matcher.set_scope(Some(scope));
    let steps = if vm.step_limit() == 0 { u64::MAX } else { vm.step_limit().saturating_sub(vm.steps) };
    let each = text.len() as u64 / 16 + 1;
    let (out, left) = with_steps(steps, || {
        let dom = &*vm;
        f(dom, &mut |n| use_steps(each) && list.slice().iter().any(|s| matcher.matches(s, dom, n, None)))
    });
    // One more step than the task has ends it.
    vm.tick(steps - left + (left == 0) as u64)?;
    Ok(out)
}

fn query_selector(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let found = select(vm, root, &text, |vm, matches| {
        // The walk stops at the first element that matches.
        let mut cur = vm.first_child(root);
        while let Some(n) = cur {
            if vm.is_element(n) && matches(n) {
                break;
            }
            cur = vm.next_in_tree(root, n, false);
        }
        cur
    })?;
    Ok(nv(found))
}

fn query_selector_all(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let found: Vec<Value> = select(vm, root, &text, |vm, matches| {
        vm.descendants(root).into_iter().filter(|n| vm.is_element(*n) && matches(*n)).map(NodeId::value).collect()
    })?;
    Ok(collections::new(vm, this, Kind::Static(found)))
}

fn matches(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    Ok(Value::bool(select(vm, el, &text, |_, matches| matches(el))?))
}

fn closest(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let found = select(vm, el, &text, |vm, matches| {
        let mut cur = Some(el);
        while let Some(e) = cur.filter(|e| !matches(*e)) {
            cur = vm.parent_element(e);
        }
        cur
    })?;
    Ok(nv(found))
}

fn get_element_by_id(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let id = string(vm, arg(args, 0))?;
    Ok(nv(crate::dom::id_element(vm, root, &id)?))
}

fn get_elements_by_tag_name(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    Ok(collections::new(vm, this, Kind::Tag(name)))
}

/// `getElementsByTagNameNS`. `*` is each namespace or each name.
fn get_elements_by_tag_name_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    let ns = if arg(args, 0).is_null() { String::new() } else { string(vm, arg(args, 0))? };
    let name = string(vm, arg(args, 1))?;
    Ok(collections::new(vm, this, Kind::TagNs(ns, name)))
}

fn get_elements_by_class_name(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    let names = string(vm, arg(args, 0))?;
    Ok(collections::new(vm, this, Kind::Class(names.split_ascii_whitespace().map(str::to_string).collect())))
}

fn get_elements_by_name(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    Ok(collections::new(vm, this, Kind::Name(name)))
}

// ---- Element ----

fn tag_name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = tag_name_of(vm, el);
    Ok(vm.str(&name))
}

fn local_name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = vm.local_name(el).expect("an element").to_string();
    Ok(vm.str(&name))
}

fn prefix(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let prefix = vm.element(el).expect("an element").name.prefix.as_ref().map(|p| p.to_string());
    Ok(opt_str(vm, prefix.as_deref()))
}

fn namespace_uri(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = vm.element(el).expect("an element").name.ns.to_string();
    Ok(if ns.is_empty() { Value::NULL } else { vm.str(&ns) })
}

/// Counts the copies of the value of an attribute as steps: a script can read or write a long value in a loop.
fn count_text(vm: &mut Vm, text: Option<&str>) -> JsResult<()> {
    match text {
        Some(t) if t.len() >= 64 => vm.tick(t.len() as u64 / 32),
        _ => Ok(()),
    }
}

fn get_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let name = html_name(vm, el, &name);
    let value = vm.element(el).expect("an element").find_qualified(&name).map(|a| a.value.clone());
    count_text(vm, value.as_deref())?;
    Ok(opt_str(vm, value.as_deref()))
}

fn set_attribute_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let value = trusted::Input::read(vm, arg(args, 1), false)?;
    if !valid_attribute_name(&name) {
        return dom_err(vm, "InvalidCharacterError", "The attribute name is not valid");
    }
    let name = html_name(vm, el, &name);
    let value = trusted::attribute(vm, el, "", &name, value)?;
    // The first attribute with the qualified name changes. Else the element gets an attribute without a
    // namespace (DOM, section 4.9, `setAttribute`).
    match vm.element(el).expect("an element").find_qualified(&name).map(|a| a.name.clone()) {
        Some(q) => set_attribute_ns(vm, el, q, &value)?,
        None => set_attribute(vm, el, &name, &value)?,
    }
    Ok(Value::UNDEFINED)
}

fn remove_attribute_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if let Some((ns, local)) = collections::attr_by_name(vm, el, &name) {
        remove_attribute_ns(vm, el, &ns, &local)?;
    }
    Ok(Value::UNDEFINED)
}

fn has_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let name = html_name(vm, el, &name);
    Ok(Value::bool(vm.element(el).expect("an element").find_qualified(&name).is_some()))
}

fn get_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = collections::namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    let value = vm.element(el).expect("an element").attr_ns(&ns, &local).map(str::to_string);
    count_text(vm, value.as_deref())?;
    Ok(opt_str(vm, value.as_deref()))
}

fn set_attribute_ns_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = if arg(args, 0).is_nullish() { None } else { Some(string(vm, arg(args, 0))?) };
    let name = string(vm, arg(args, 1))?;
    let value = trusted::Input::read(vm, arg(args, 2), false)?;
    let (ns, prefix, local) = validate_and_extract(vm, ns, &name, false)?;
    let ns = ns.unwrap_or_default();
    let value = trusted::attribute(vm, el, &ns, &local, value)?;
    // "Set an attribute value": an attribute that exists keeps its prefix.
    let prefix = match vm.element(el).expect("an element").find_ns(&ns, &local) {
        Some(a) => a.name.prefix.clone(),
        None => prefix.map(|p| Prefix::from(&*p)),
    };
    set_attribute_ns(vm, el, QualName::new(prefix, Namespace::from(ns), LocalName::from(local)), &value)?;
    Ok(Value::UNDEFINED)
}

fn remove_attribute_ns_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = collections::namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    remove_attribute_ns(vm, el, &ns, &local)?;
    Ok(Value::UNDEFINED)
}

fn has_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = collections::namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    Ok(Value::bool(vm.element(el).expect("an element").find_ns(&ns, &local).is_some()))
}

fn toggle_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_attribute_name(&name) {
        return dom_err(vm, "InvalidCharacterError", "The attribute name is not valid");
    }
    let name = html_name(vm, el, &name);
    let found = collections::attr_by_name(vm, el, &name);
    let want = if arg(args, 1).is_undefined() { found.is_none() } else { vm.to_boolean(arg(args, 1)) };
    match found {
        None if want => set_attribute(vm, el, &name, "")?,
        Some((ns, local)) if !want => remove_attribute_ns(vm, el, &ns, &local)?,
        _ => {}
    }
    Ok(Value::bool(want))
}

fn get_attribute_names(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let names: Vec<String> = vm.element(el).expect("an element").attrs.iter().map(Attr::qualified_name).collect();
    let values = names.iter().map(|n| vm.str(n)).collect();
    Ok(Value::obj(vm.new_array(values)))
}

fn has_attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    Ok(Value::bool(!vm.element(el).expect("an element").attrs.is_empty()))
}

/// The fragment serializing algorithm: HTML for a node of an HTML document, and XML that must be well-formed
/// for a node of an XML document. `outer` serializes the node itself, as the child of a fictional node.
fn serialize_fragment(vm: &mut Vm, n: NodeId, outer: bool) -> R {
    let mut out = String::new();
    if vm.doc_data(vm.document_of(n)).html {
        if outer {
            crate::html::serialize_node(vm, n, &mut out);
        } else {
            crate::html::serialize_children(vm, n, &mut out);
        }
    } else {
        let result = if outer { crate::xml::serialize(vm, n, true, &mut out) } else { crate::xml::serialize_children(vm, n, true, &mut out) };
        if let Err(crate::xml::NotWellFormed(message)) = result {
            return dom_err(vm, "InvalidStateError", &format!("The node is not well-formed XML: {message}"));
        }
    }
    Ok(vm.str(&out))
}

fn inner_html(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    serialize_fragment(vm, n, false)
}

/// The fragment parsing algorithm (DOM Parsing): HTML for a context of an HTML document, and XML for a context
/// of an XML document (`crate::xml::parse_fragment`). XML that is not well-formed throws a "SyntaxError". The
/// scripts of the fragment do not run.
pub(crate) fn parse_fragment_for(vm: &mut Vm, context: NodeId, text: &str) -> JsResult<NodeId> {
    let fragment = if vm.doc_data(vm.document_of(context)).html {
        crate::html::parse_fragment(vm, context, text, true)
    } else {
        match crate::xml::parse_fragment(vm, context, text) {
            Ok(f) => f,
            Err(e) => {
                let message = format!("The text is not well-formed XML: {} (line {}, column {})", e.message, e.line, e.column);
                return dom_err(vm, "SyntaxError", &message);
            }
        }
    };
    stop_scripts(vm, fragment);
    Ok(fragment)
}

/// The scripts of a fragment that the parser made from a text do not run, also in the contents of its `template`
/// elements and in its shadow trees (HTML Standard: the fragment parser makes them "already started").
pub(crate) fn stop_scripts(vm: &mut Vm, fragment: NodeId) {
    let mut roots = vec![fragment];
    while let Some(root) = roots.pop() {
        for n in vm.composed_descendants(root) {
            roots.extend(vm.template_contents(n));
            if vm.is_html(n, "script") {
                set_slot(vm, n.value(), SLOT_STARTED, Value::TRUE);
            }
        }
    }
}

/// As `parse_fragment_for`, for a script: the images of the fragment load. The nodes of a template go into its contents,
/// which load nothing. The paste does not use this function: an element that `commands::sanitize` removes must get no
/// event, because its event handler is a script of the clipboard.
fn script_fragment(vm: &mut Vm, context: NodeId, text: &str) -> JsResult<NodeId> {
    let fragment = parse_fragment_for(vm, context, text)?;
    if !vm.is_html(context, "template") {
        load_images(vm, fragment);
    }
    Ok(fragment)
}

/// The images of new nodes of the document that the page shows load, also if no script puts them into the tree.
pub(crate) fn load_images(vm: &mut Vm, root: NodeId) {
    if vm.document_of(root) != vm.document() {
        return;
    }
    let mut nodes = vm.composed_descendants(root);
    nodes.push(root);
    for n in nodes {
        if vm.is_html(n, "img") && (vm.has_attr(n, "src") || vm.has_attr(n, "srcset")) {
            // The page holds the element until its event, as in `attribute_changed`.
            vm.document_data_mut().pinned.push(n);
            super::with_core(vm, |vm, c| c.script_image(vm, n));
        }
    }
}

fn set_inner_html(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let sink = if vm.shadow_host(n).is_some() { "ShadowRoot innerHTML" } else { "Element innerHTML" };
    let text = trusted::accept(vm, trusted::Kind::Html, arg(args, 0), true, sink, Some(n))?;
    // The context of the parser for a shadow root is its host.
    let context = vm.shadow_host(n).unwrap_or(n);
    let fragment = script_fragment(vm, context, &text)?;
    let target = vm.template_contents(n).unwrap_or(n);
    replace_all(vm, target, Some(fragment))?;
    Ok(Value::UNDEFINED)
}

fn outer_html(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_el(vm, this)?;
    serialize_fragment(vm, n, true)
}

fn set_outer_html(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_el(vm, this)?;
    let text = trusted::accept(vm, trusted::Kind::Html, arg(args, 0), true, "Element outerHTML", Some(n))?;
    let Some(parent) = vm.parent(n) else { return Ok(Value::UNDEFINED) };
    if vm.kind(parent) == NodeKind::Document {
        return dom_err(vm, "NoModificationAllowedError", "The parent is a document");
    }
    let fragment = script_fragment(vm, parent, &text)?;
    let next = vm.next_sibling(n);
    remove_node(vm, n)?;
    insert(vm, parent, fragment, next)?;
    Ok(Value::UNDEFINED)
}

/// `$.parseFragment(context, text)`: the nodes of the text, as a fragment. `insertAdjacentHTML` and
/// `Range.createContextualFragment` use it. A context that is not an element, and an `html` element of an HTML
/// document, become a new `body` element of the document of the context.
fn parse_fragment(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let mut context = node_arg(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    // `createContextualFragment`: the scripts run when a script puts them into the document (HTML Standard, 8.5.7), and
    // Trusted Types permitted the text.
    let runs = vm.to_boolean(arg(args, 2));
    let doc = vm.document_of(context);
    if !vm.is_element(context) || (vm.doc_data(doc).html && vm.is_html(context, "html")) {
        context = vm.create_element_in(doc, QualName::new(None, html5ever::ns!(html), LocalName::from("body")), Vec::new());
    }
    let fragment = script_fragment(vm, context, &text)?;
    if runs {
        for n in vm.descendants(fragment) {
            if vm.is_html(n, "script") {
                set_slot(vm, n.value(), SLOT_STARTED, Value::FALSE);
                trusted::trust_script(vm, n);
            }
        }
    }
    Ok(fragment.value())
}

fn class_list(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_el(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_CLASS_LIST, Kind::Tokens("class")))
}

fn set_class_list(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    set_attribute(vm, el, "class", &text)?;
    Ok(Value::UNDEFINED)
}

fn attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_el(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_ATTRIBUTES, Kind::Attrs))
}

fn dataset(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_el(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_DATASET, Kind::Dataset))
}

fn style(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_el(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_STYLE, Kind::Style))
}

fn set_style(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    collections::set_element_css(vm, el, arg(args, 0))
}

/// The nonce of an element. The `nonce` attribute can be empty (`dom::ElementPolicy`).
fn nonce(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = vm.element(el).and_then(|e| e.policy.nonce.as_deref()).unwrap_or("").to_string();
    Ok(vm.str(&text))
}

fn set_nonce(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    vm.set_nonce(el, &text);
    Ok(Value::UNDEFINED)
}

// ---- CharacterData ----

fn data(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    match vm.text(n).map(str::to_string) {
        Some(t) => Ok(vm.str(&t)),
        None => vm.type_err("Illegal invocation"),
    }
}

fn set_data_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    if vm.text(n).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let text = string_or_empty(vm, arg(args, 0))?;
    replace_data(vm, n, &text)?;
    Ok(Value::UNDEFINED)
}

/// `$.editData(node, text, offset, count)`: the text of a node after the replacement of `count` code units at
/// `offset`. The ranges follow the replacement.
fn internal_edit_data(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    let (offset, count) = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 3))?);
    let Some(old) = vm.text(n).map(str::len) else { return vm.type_err("The node has no text") };
    let units = |v: f64| v.clamp(0.0, u32::MAX as f64) as usize;
    let start = super::editing::from_units(vm, n, units(offset)).offset;
    let end = super::editing::from_units(vm, n, units(offset + count)).offset;
    // A text that is not the result of the replacement has no edit: half of a surrogate pair, for example.
    let edit = text.len().checked_sub(old - (end - start)).map(|added| (start, end - start, added));
    let edit = edit.filter(|e| text.is_char_boundary(e.0) && text.is_char_boundary(e.0 + e.2));
    edit_data(vm, n, &text, edit)?;
    Ok(Value::UNDEFINED)
}

// ---- Ranges ----

/// The boundary points of four arguments: a node and an offset for the start, and the same for the end.
fn points_arg(vm: &mut Vm, args: &[Value]) -> JsResult<dom::ranges::Points> {
    let mut out = [(NodeId(0), 0); 2];
    for (i, p) in out.iter_mut().enumerate() {
        let node = node_arg(vm, arg(args, 2 * i))?;
        *p = (node, vm.to_number(arg(args, 2 * i + 1))?.clamp(0.0, u32::MAX as f64) as u32);
    }
    Ok(out)
}

/// `$.newRange(live, start, startOffset, end, endOffset)`: the host object of a `Range` or of a `StaticRange`.
fn internal_new_range(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let live = vm.to_boolean(arg(args, 0));
    let points = points_arg(vm, args.get(1..).unwrap_or_default())?;
    Ok(dom::ranges::new(vm, points, live))
}

/// `$.setRange(range, start, startOffset, end, endOffset)`.
fn internal_set_range(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let points = points_arg(vm, args.get(1..).unwrap_or_default())?;
    // The bindings checked that the offset is not larger than the number of children.
    let walks: u64 = points.iter().filter(|p| vm.text(p.0).is_none()).map(|p| u64::from(p.1)).sum();
    vm.tick(walks)?;
    dom::ranges::set(vm, arg(args, 0), points);
    Ok(Value::UNDEFINED)
}

/// `$.rangeNode(range, end)` and `$.rangeOffset(range, end)`: one boundary point. `end` is 0 or 1.
fn internal_range_node(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let which = vm.to_boolean(arg(args, 1)) as usize;
    Ok(dom::ranges::point(vm, arg(args, 0), which).map_or(Value::NULL, |p| p.0.value()))
}

fn internal_range_offset(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let which = vm.to_boolean(arg(args, 1)) as usize;
    let offset = dom::ranges::point(vm, arg(args, 0), which).map_or(0, |p| p.1);
    Ok(Value::num(f64::from(offset)))
}

/// `$.rangeEdits(range)`: the number of the changes that a script made to the range.
fn internal_range_edits(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::num(f64::from(dom::ranges::edits(vm, arg(args, 0)))))
}

/// `$.splitRanges(text, offset, rest)`: the ranges after `Text.splitText` made the node `rest`.
fn internal_split_ranges(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (n, rest) = (node_arg(vm, arg(args, 0))?, node_arg(vm, arg(args, 2))?);
    let at = vm.to_number(arg(args, 1))? as u32;
    vm.tick(dom::ranges::count(vm, n))?;
    dom::ranges::after_split(vm, n, at, rest);
    Ok(Value::UNDEFINED)
}

// ---- Document ----

pub(crate) fn this_doc(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, this).filter(|n| vm.kind(*n) == NodeKind::Document) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

fn create_element(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_element_name(&name) {
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid element name"));
    }
    // An HTML document makes an HTML element with a name in lower case. An XML document makes an element
    // without a namespace, except an XHTML document.
    let data = vm.doc_data(doc);
    let (local, ns) = if data.html {
        (name.to_ascii_lowercase(), html5ever::ns!(html))
    } else if data.content_type == "application/xhtml+xml" {
        (name, html5ever::ns!(html))
    } else {
        (name, html5ever::ns!())
    };
    Ok(vm.create_element_in(doc, QualName::new(None, ns, LocalName::from(local)), Vec::<Attr>::new()).value())
}

fn create_element_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let ns = if arg(args, 0).is_nullish() { None } else { Some(string(vm, arg(args, 0))?) };
    let name = string(vm, arg(args, 1))?;
    let (ns, prefix, local) = validate_and_extract(vm, ns, &name, true)?;
    let ns = html5ever::Namespace::from(ns.as_deref().unwrap_or(""));
    let name = QualName::new(prefix.map(html5ever::Prefix::from), ns, LocalName::from(local));
    Ok(vm.create_element_in(doc, name, Vec::<Attr>::new()).value())
}

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

fn create_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_attribute_name(&name) {
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid attribute name"));
    }
    let local = if vm.doc_data(doc).html { name.to_ascii_lowercase() } else { name };
    Ok(super::collections::new_attr(vm, doc, None, None, local))
}

fn create_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let ns = if arg(args, 0).is_nullish() { None } else { Some(string(vm, arg(args, 0))?) };
    let name = string(vm, arg(args, 1))?;
    let (ns, prefix, local) = validate_and_extract(vm, ns, &name, false)?;
    Ok(super::collections::new_attr(vm, doc, ns, prefix, local))
}

/// "Validate and extract" (DOM, section 1.4) with the context "element" or "attribute": the namespace, the
/// prefix, and the local name.
pub(crate) fn validate_and_extract(vm: &mut Vm, ns: Option<String>, name: &str, element: bool) -> JsResult<(Option<String>, Option<String>, String)> {
    let ns = ns.filter(|n| !n.is_empty());
    // The prefix is the text before the first ':'. The local name can contain more ':'.
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, name),
    };
    let valid_local = if element { valid_element_name(local) } else { valid_attribute_name(local) };
    if prefix.is_some_and(|p| !valid_prefix(p)) || !valid_local {
        let what = if element { "element" } else { "attribute" };
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid {what} name"));
    }
    let ns_is = |want: &str| ns.as_deref() == Some(want);
    if (prefix.is_some() && ns.is_none())
        || (prefix == Some("xml") && !ns_is(XML_NS))
        || ((name == "xmlns" || prefix == Some("xmlns")) && !ns_is(XMLNS_NS))
        || (ns_is(XMLNS_NS) && name != "xmlns" && prefix != Some("xmlns"))
    {
        return dom_err(vm, "NamespaceError", &format!("The namespace does not agree with '{name}'"));
    }
    Ok((ns, prefix.map(str::to_string), local.to_string()))
}

fn set_attribute_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    super::collections::set_attr_node(vm, el, arg(args, 0))
}

fn create_text_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    Ok(vm.create_text_in(doc, &text).value())
}

fn create_comment(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    Ok(vm.create_comment_in(doc, &text).value())
}

fn create_document_fragment(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(vm.create_fragment_in(doc).value())
}

fn create_processing_instruction(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let target = string(vm, arg(args, 0))?;
    let data = string(vm, arg(args, 1))?;
    if !valid_attribute_name(&target) || data.contains("?>") {
        return dom_err(vm, "InvalidCharacterError", "The target or the data of the processing instruction is not valid");
    }
    Ok(vm.create_pi_in(doc, &target, &data).value())
}

fn document_element(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(nv(vm.root_element_of(doc)))
}

fn child_of_root(vm: &Vm, doc: NodeId, names: &[&str]) -> Option<NodeId> {
    let root = vm.root_element_of(doc)?;
    vm.children(root).find(|c| names.iter().any(|n| vm.is_html(*c, n)))
}

fn head(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(nv(child_of_root(vm, doc, &["head"])))
}

fn body(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(nv(child_of_root(vm, doc, &["body", "frameset"])))
}

fn set_body(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let new = node_arg(vm, arg(args, 0))?;
    if !vm.is_html(new, "body") && !vm.is_html(new, "frameset") {
        return dom_err(vm, "HierarchyRequestError", "The new body is not a body element");
    }
    let Some(root) = vm.root_element_of(doc) else {
        return dom_err(vm, "HierarchyRequestError", "The document has no root element");
    };
    match child_of_root(vm, doc, &["body", "frameset"]) {
        Some(old) if old == new => {}
        Some(old) => {
            let next = vm.next_sibling(old);
            remove_node(vm, old)?;
            insert(vm, root, new, next)?;
        }
        None => insert(vm, root, new, None)?,
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn title_element(vm: &Vm, doc: NodeId) -> Option<NodeId> {
    vm.descendants(doc).into_iter().find(|n| vm.is_html(*n, "title"))
}

fn title(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let text = title_element(vm, doc).map(|t| vm.text_content(t)).unwrap_or_default();
    let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    Ok(vm.str(&text))
}

fn set_title(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let element = match title_element(vm, doc) {
        Some(t) => t,
        None => {
            let Some(head) = child_of_root(vm, doc, &["head"]) else { return Ok(Value::UNDEFINED) };
            let t = vm.create_element_in(doc, QualName::new(None, html5ever::ns!(html), LocalName::from("title")), Vec::new());
            insert(vm, head, t, None)?;
            t
        }
    };
    let child = vm.create_text_in(doc, &text);
    replace_all(vm, element, Some(child))?;
    Ok(Value::UNDEFINED)
}

fn active_element(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    // For an element in a shadow tree, the document shows the host.
    let focus = vm.doc_data(doc).focus.filter(|f| vm.composed_root(*f) == doc).map(|f| super::events::retarget(vm, f, doc));
    Ok(nv(focus.or_else(|| child_of_root(vm, doc, &["body"]))))
}

fn current_script(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(nv(vm.doc_data(doc).current_script))
}

fn ready_state(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    // A document that the page does not show has no load: it is complete, if `document.open` did not open it.
    if !vm.doc_data(doc).shown {
        let opened = vm.doc_data(doc).opened.is_some();
        return Ok(vm.str(if opened { "loading" } else { "complete" }));
    }
    Ok(vm.str(match vm.doc_data(doc).ready_state {
        ReadyState::Loading => "loading",
        ReadyState::Interactive => "interactive",
        ReadyState::Complete => "complete",
    }))
}

fn compat_mode(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(vm.str(if vm.quirks_mode_of(doc) == QuirksMode::Quirks { "BackCompat" } else { "CSS1Compat" }))
}

fn content_type(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let text = vm.doc_data(doc).content_type.clone();
    Ok(vm.str(&text))
}

fn doctype(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    Ok(nv(vm.children(doc).find(|c| vm.kind(*c) == NodeKind::Doctype)))
}

// ---- The internal functions of the prelude ----

/// `$.insert(parent, node, before)`.
fn internal_insert(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let parent = parent_this(vm, arg(args, 0))?;
    let node = child_arg(vm, arg(args, 1))?;
    let before = opt_node_arg(vm, arg(args, 2))?;
    let (Some(parent), Some(node)) = (parent, node) else { return insert_attr_err(vm, parent, before) };
    insert(vm, parent, node, before)?;
    Ok(Value::UNDEFINED)
}

/// `$.remove(node)`.
fn internal_remove(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let node = node_arg(vm, arg(args, 0))?;
    remove_node(vm, node)?;
    Ok(Value::UNDEFINED)
}

/// `$.kind(value)`: the node type of a node, or 0 for another value. The prelude uses it as a brand check.
fn internal_kind(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    if NodeId::from_value(vm, arg(args, 0)).is_some() || attr_this(vm, arg(args, 0)).is_some() {
        return node_type(vm, arg(args, 0), &[]);
    }
    Ok(Value::int(0))
}

/// `$.attrList(el)`: the attribute list of an element as `[namespace, localName, value, ...]`, with null for no
/// namespace.
fn internal_attr_list(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let attrs: Vec<(String, String, String)> =
        vm.element(el).expect("an element").attrs.iter().map(|a| (a.name.ns.to_string(), a.name.local.to_string(), a.value.clone())).collect();
    let mut parts = Vec::with_capacity(attrs.len() * 3);
    for (ns, local, value) in attrs {
        parts.push(opt_str(vm, Some(ns.as_str()).filter(|n| !n.is_empty())));
        parts.push(vm.str(&local));
        parts.push(vm.str(&value));
    }
    Ok(Value::obj(vm.new_array(parts)))
}

/// `$.isHtml(node, name)`.
fn internal_is_html(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 1))?;
    Ok(Value::bool(NodeId::from_value(vm, arg(args, 0)).is_some_and(|n| vm.is_html(n, &name))))
}

/// `$.isStyle(node)`: true for a `style` element of HTML or of SVG.
/// `$.forceAsync(script)` and `$.clearForceAsync(script)`: the "force async" flag of a script element.
fn internal_force_async(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    Ok(Value::bool(vm.force_async(el)))
}

fn internal_clear_force_async(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    vm.clear_force_async(el);
    Ok(Value::UNDEFINED)
}

fn internal_is_style(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    Ok(Value::bool(NodeId::from_value(vm, arg(args, 0)).is_some_and(|n| vm.is_html(n, "style") || crate::svg::inline::is_svg(vm, n, "style"))))
}

/// `$.parseNumber(text, kind)`: the number that a microsyntax of HTML gives for the text, or null for an error.
/// `kind` 0 is the rules for parsing integers, 1 the rules for parsing non-negative integers, and 2 the rules for
/// parsing floating-point number values (`crate::microsyntax`). The reflected attributes use it, so that the
/// bindings and Rust read a number in the same way.
fn internal_parse_number(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    use crate::microsyntax as m;
    let text = string(vm, arg(args, 0))?;
    let n = match arg(args, 1).as_int() {
        Some(0) => m::parse_integer(&text).map(|v| v as f64),
        Some(1) => m::parse_non_negative_integer(&text).map(|v| v as f64),
        _ => m::parse_float(&text),
    };
    Ok(n.map_or(Value::NULL, Value::num))
}

/// `$.attr(el, name)` and `$.setAttr(el, name, value)`: an attribute by its exact name. `null` removes it.
fn internal_attr(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let value = vm.attr(el, &name).map(str::to_string);
    count_text(vm, value.as_deref())?;
    Ok(opt_str(vm, value.as_deref()))
}

fn internal_set_attr(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    if arg(args, 2).is_null() {
        remove_attribute(vm, el, &name)?;
    } else {
        let value = string(vm, arg(args, 2))?;
        set_attribute(vm, el, &name, &value)?;
    }
    Ok(Value::UNDEFINED)
}

fn internal_slot(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let index = vm.to_number(arg(args, 1))? as usize;
    Ok(slot(vm, arg(args, 0), index))
}

fn internal_set_slot(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let index = vm.to_number(arg(args, 1))? as usize;
    match NodeId::from_value(vm, arg(args, 0)) {
        Some(n) if index == INDETERMINATE && vm.is_html(n, "input") => {
            let on = vm.to_boolean(arg(args, 2));
            set_indeterminate(vm, n, on);
        }
        _ => set_slot(vm, arg(args, 0), index, arg(args, 2)),
    }
    Ok(Value::UNDEFINED)
}

/// `$.setSheetRules(el, source, rules, media, imports)`: a script changed the sheet of a `style` element or of a `link`
/// element. `source` is the number that `$.styleSheetNumber` or `$.linkSheet` gave. `rules` is a list of
/// `$.ruleTexts`, or `null` for the rules of the source. `media` is the text in the place of the attribute, or `null`.
/// `imports` has the path and the rules of each imported sheet that a script changed: a path is the indexes of the
/// `@import` rules with a space between them.
fn internal_set_sheet_rules(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let source = string(vm, arg(args, 1))?;
    let rules = super::sheets::rules_of(vm, arg(args, 2));
    let media = if arg(args, 3).is_nullish() { None } else { Some(string(vm, arg(args, 3))?) };
    let mut imports = Vec::new();
    if arg(args, 4).is_object() {
        let list = vm.array_elems(arg(args, 4));
        for pair in list.as_chunks::<2>().0 {
            let path = import_path(vm, pair[0])?;
            imports.extend(super::sheets::rules_of(vm, pair[1]).map(|rules| (path, rules)));
        }
    }
    dom::set_sheet_edit(vm, el, dom::SheetEdit::new(source, rules, media, imports));
    Ok(Value::UNDEFINED)
}

fn import_path(vm: &mut Vm, v: Value) -> Result<Vec<u32>, Value> {
    let text = string(vm, v)?;
    Ok(text.split_ascii_whitespace().filter_map(|n| n.parse().ok()).collect())
}

/// `$.styleSheetNumber(style)`: the number of the sheet of a `style` element. A new content makes a new number.
fn internal_style_sheet_number(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let number = dom::sheet_number(vm, el).to_string();
    Ok(vm.str(&number))
}

/// `$.importSheet(el, path)`: what `$.linkSheet` gives, for a sheet that the sheet of an element imports, or `null` if
/// the file is not there.
fn internal_import_sheet(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let path = import_path(vm, arg(args, 1))?;
    if !vm.is_connected(el) {
        return Ok(Value::NULL);
    }
    let sheet = super::with_core(vm, |vm, c| c.import_sheet(vm, el, &path)).flatten();
    Ok(sheet_entry(vm, sheet))
}

fn sheet_entry(vm: &mut Vm, sheet: Option<crate::page::LinkSheet>) -> Value {
    let Some(sheet) = sheet else { return Value::NULL };
    let (id, href) = (vm.str(&sheet.id.to_string()), vm.str(&sheet.href));
    Value::obj(vm.new_array(vec![id, href, Value::bool(sheet.readable)]))
}

/// `$.linkSheet(link)`: the number of the load, the URL, and the readability of the sheet of a `link` element, or
/// `null` if the element has no sheet.
fn internal_link_sheet(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    if !vm.is_html(el, "link") || !vm.is_connected(el) {
        return Ok(Value::NULL);
    }
    let sheet = super::with_core(vm, |vm, c| c.link_sheet(vm, el)).flatten();
    Ok(sheet_entry(vm, sheet))
}

/// `$.linkSheetText(id)`: the text of the sheet with the number that `$.linkSheet` gave, or `null` if the document
/// must not read it. The numbers are the numbers of one document.
fn internal_link_sheet_text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = string(vm, arg(args, 0))?;
    let text = id.parse().ok().and_then(|id| super::with_core(vm, |_, c| c.link_sheet_text(id).map(str::to_string)).flatten());
    Ok(text.map_or(Value::NULL, |t| vm.str(&t)))
}

/// `$.control(el, what)` and `$.setControl(el, what, value)`: the state of a form control.
fn internal_control(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let what = string(vm, arg(args, 1))?;
    Ok(match what.as_str() {
        "value" => {
            let v = crate::forms::value(vm, el);
            vm.str(&v)
        }
        "checked" => Value::bool(vm.checked(el)),
        "selected" => Value::bool(vm.option_selected(el)),
        "form" => nv(vm.form_owner(el)),
        "customValidity" => {
            let v = vm.custom_validity(el).unwrap_or("").to_string();
            vm.str(&v)
        }
        "dirty" => Value::bool(vm.has_changed_value(el)),
        _ => Value::UNDEFINED,
    })
}

fn internal_set_control(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let what = string(vm, arg(args, 1))?;
    match what.as_str() {
        "value" => {
            let mut v = string_or_empty(vm, arg(args, 2))?;
            if vm.is_html(el, "input") {
                v = crate::forms::sanitize(vm, el, &v);
            }
            let old = vm.control_value(el);
            let v = if vm.is_html(el, "textarea") { dom::lines(v) } else { v };
            vm.set_control_value(el, &v);
            // A new value puts the text entry cursor at the end of the text, and no text is selected (HTML Standard,
            // sections 4.10.5.4 and 4.10.11). The same value keeps the selection.
            if v != old && crate::input::text_control_kind(vm, el).is_some() {
                vm.set_selection(el, v.len(), v.len());
            }
        }
        "checked" => {
            let on = vm.to_boolean(arg(args, 2));
            vm.set_checked(el, on);
        }
        "selected" => {
            let on = vm.to_boolean(arg(args, 2));
            vm.set_option_selected(el, on);
        }
        // The constructor `Option`: the `selected` attribute can change the selectedness after it.
        "firstSelected" => {
            let on = vm.to_boolean(arg(args, 2));
            dom::options::set_option(vm, el, on, false);
        }
        "customValidity" => {
            let v = string_or_empty(vm, arg(args, 2))?;
            vm.set_custom_validity(el, &v);
        }
        _ => {}
    }
    Ok(Value::UNDEFINED)
}

/// `$.descendants(node)`: all descendants in tree order, as an array.
fn internal_descendants(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let all = vm.descendants(n).into_iter().map(NodeId::value).collect();
    Ok(Value::obj(vm.new_array(all)))
}

/// `$.setObserving(on)`.
fn internal_set_observing(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    super::js_mut(vm).observing = vm.to_boolean(arg(args, 0));
    Ok(Value::UNDEFINED)
}

/// `$.setCustom()`: the document has the definition of a custom element.
fn internal_set_custom(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    super::js_mut(vm).custom = true;
    Ok(Value::UNDEFINED)
}

/// `$.templateContent(el)`.
fn internal_template_content(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    Ok(nv(vm.template_contents(el)))
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    define(
        vm,
        protos["Node"],
        &[
            ("hasChildNodes", 0, has_child_nodes),
            ("appendChild", 1, append_child),
            ("insertBefore", 2, insert_before),
            ("removeChild", 1, remove_child),
            ("replaceChild", 2, replace_child),
            ("cloneNode", 0, clone_node),
            ("contains", 1, contains),
            ("compareDocumentPosition", 1, compare_document_position),
            ("normalize", 0, normalize),
            ("isSameNode", 1, is_same_node),
            ("getRootNode", 0, get_root_node),
            ("lookupNamespaceURI", 1, lookup_namespace_uri),
            ("lookupPrefix", 1, lookup_prefix),
            ("isDefaultNamespace", 1, is_default_namespace),
        ],
        &[
            ("nodeType", node_type, None),
            ("nodeName", node_name, None),
            ("nodeValue", node_value, Some(set_node_value)),
            ("textContent", text_content, Some(set_text_content)),
            ("parentNode", parent_node, None),
            ("parentElement", parent_element, None),
            ("firstChild", first_child, None),
            ("lastChild", last_child, None),
            ("previousSibling", previous_sibling, None),
            ("nextSibling", next_sibling, None),
            ("ownerDocument", owner_document, None),
            ("isConnected", is_connected, None),
            ("childNodes", child_nodes, None),
        ],
    );
    for name in ["Document", "DocumentFragment", "Element"] {
        define(
            vm,
            protos[name],
            &[("querySelector", 1, query_selector), ("querySelectorAll", 1, query_selector_all)],
            &[
                ("children", children, None),
                ("firstElementChild", first_element_child, None),
                ("lastElementChild", last_element_child, None),
                ("childElementCount", child_element_count, None),
            ],
        );
    }
    for name in ["Element", "CharacterData"] {
        define(
            vm,
            protos[name],
            &[],
            &[("previousElementSibling", previous_element_sibling, None), ("nextElementSibling", next_element_sibling, None)],
        );
    }
    define(
        vm,
        protos["Element"],
        &[
            ("getAttribute", 1, get_attribute),
            ("setAttribute", 2, set_attribute_native),
            ("removeAttribute", 1, remove_attribute_native),
            ("hasAttribute", 1, has_attribute),
            ("toggleAttribute", 1, toggle_attribute),
            ("getAttributeNames", 0, get_attribute_names),
            ("hasAttributes", 0, has_attributes),
            ("getAttributeNS", 2, get_attribute_ns),
            ("setAttributeNS", 3, set_attribute_ns_native),
            ("removeAttributeNS", 2, remove_attribute_ns_native),
            ("hasAttributeNS", 2, has_attribute_ns),
            ("setAttributeNode", 1, set_attribute_node),
            ("setAttributeNodeNS", 1, set_attribute_node),
            ("matches", 1, matches),
            ("webkitMatchesSelector", 1, matches),
            ("closest", 1, closest),
            ("getElementsByTagName", 1, get_elements_by_tag_name),
            ("getElementsByTagNameNS", 2, get_elements_by_tag_name_ns),
            ("getElementsByClassName", 1, get_elements_by_class_name),
        ],
        &[
            ("tagName", tag_name, None),
            ("localName", local_name, None),
            ("namespaceURI", namespace_uri, None),
            ("prefix", prefix, None),
            ("innerHTML", inner_html, Some(set_inner_html)),
            ("outerHTML", outer_html, Some(set_outer_html)),
            ("classList", class_list, Some(set_class_list)),
            ("attributes", attributes, None),
        ],
    );
    define(vm, protos["HTMLElement"], &[], &[("dataset", dataset, None), ("style", style, Some(set_style)), ("nonce", nonce, Some(set_nonce))]);
    define(vm, protos["MathMLElement"], &[], &[("dataset", dataset, None), ("style", style, Some(set_style)), ("nonce", nonce, Some(set_nonce))]);
    define(vm, protos["SVGElement"], &[], &[("dataset", dataset, None), ("style", style, Some(set_style)), ("nonce", nonce, Some(set_nonce))]);
    define(vm, protos["CharacterData"], &[], &[("data", data, Some(set_data_native))]);
    define(vm, protos["DocumentFragment"], &[("getElementById", 1, get_element_by_id)], &[]);
    define(vm, protos["ShadowRoot"], &[], &[("innerHTML", inner_html, Some(set_inner_html))]);
    define(
        vm,
        protos["Document"],
        &[
            ("createElement", 1, create_element),
            ("createElementNS", 2, create_element_ns),
            ("createAttribute", 1, create_attribute),
            ("createAttributeNS", 2, create_attribute_ns),
            ("createTextNode", 1, create_text_node),
            ("createComment", 1, create_comment),
            ("createDocumentFragment", 0, create_document_fragment),
            ("createProcessingInstruction", 2, create_processing_instruction),
            ("getElementById", 1, get_element_by_id),
            ("getElementsByTagName", 1, get_elements_by_tag_name),
            ("getElementsByTagNameNS", 2, get_elements_by_tag_name_ns),
            ("getElementsByClassName", 1, get_elements_by_class_name),
            ("getElementsByName", 1, get_elements_by_name),
        ],
        &[
            ("documentElement", document_element, None),
            ("head", head, None),
            ("body", body, Some(set_body)),
            ("title", title, Some(set_title)),
            ("activeElement", active_element, None),
            ("currentScript", current_script, None),
            ("readyState", ready_state, None),
            ("compatMode", compat_mode, None),
            ("contentType", content_type, None),
            ("doctype", doctype, None),
        ],
    );
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("insert", 3, internal_insert),
        ("checkInsert", 2, internal_check_insert),
        ("remove", 1, internal_remove),
        ("editData", 4, internal_edit_data),
        ("newRange", 5, internal_new_range),
        ("setRange", 5, internal_set_range),
        ("rangeNode", 2, internal_range_node),
        ("rangeOffset", 2, internal_range_offset),
        ("rangeEdits", 1, internal_range_edits),
        ("splitRanges", 3, internal_split_ranges),
        ("kind", 1, internal_kind),
        ("isHtml", 2, internal_is_html),
        ("forceAsync", 1, internal_force_async),
        ("clearForceAsync", 1, internal_clear_force_async),
        ("isStyle", 1, internal_is_style),
        ("attr", 2, internal_attr),
        ("attrList", 1, internal_attr_list),
        ("setAttr", 3, internal_set_attr),
        ("parseNumber", 2, internal_parse_number),
        ("slot", 2, internal_slot),
        ("setSlot", 3, internal_set_slot),
        ("setSheetRules", 5, internal_set_sheet_rules),
        ("styleSheetNumber", 1, internal_style_sheet_number),
        ("importSheet", 2, internal_import_sheet),
        ("linkSheet", 1, internal_link_sheet),
        ("linkSheetText", 1, internal_link_sheet_text),
        ("control", 2, internal_control),
        ("setControl", 3, internal_set_control),
        ("descendants", 1, internal_descendants),
        ("setObserving", 1, internal_set_observing),
        ("setCustom", 0, internal_set_custom),
        ("templateContent", 1, internal_template_content),
        ("parseFragment", 2, parse_fragment),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
