//! The bindings of `Node`, `Element`, `Document`, and `CharacterData`: the tree, the attributes, and the lookups.

use super::collections::{self, Kind};
use super::{arg, define, dom_err, hook, js, node_arg, nv, opt_node_arg, opt_str, string, string_or_empty, this_el, this_node, R};
use crate::css::select::{parse_selectors, Impl, Matcher};
use crate::dom::{self, Attr, DomTree, NodeId, NodeKind, QuirksMode, ReadyState};
use gloria_js::heap::WEC;
use gloria_js::{JsResult, ObjId, Value, Vm};
use html5ever::{LocalName, QualName};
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
    attr: Option<&str>,
    old: Option<&str>,
) -> JsResult<()> {
    // A change of the tree can change the nodes of a slot.
    super::shadow::slot_signals(vm)?;
    let (observing, custom) = (js(vm).observing, js(vm).custom);
    if !observing && !custom {
        return Ok(());
    }
    let kind = vm.str(kind);
    let (added_nodes, removed_nodes): (Vec<Value>, Vec<Value>) = (added.iter().map(|n| n.value()).collect(), removed.iter().map(|n| n.value()).collect());
    let (attr, old) = (opt_str(vm, attr), opt_str(vm, old));
    if observing {
        // `addedNodes` and `removedNodes` of a `MutationRecord` are static `NodeList` objects.
        let added = collections::new(vm, target.value(), Kind::Static(added_nodes.clone()));
        let removed = collections::new(vm, target.value(), Kind::Static(removed_nodes.clone()));
        hook(vm, "mutation", &[kind, target.value(), added, removed, nv(prev), nv(next), attr, old])?;
    }
    let added = Value::obj(vm.new_array(added_nodes));
    let removed = Value::obj(vm.new_array(removed_nodes));
    let args = [kind, target.value(), added, removed, nv(prev), nv(next), attr, old];
    // The reactions of custom elements wait until the function of the DOM returns to the script (`js::boundary`).
    if custom && hook(vm, "customReaction", &args)? == Value::TRUE {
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
    let to_document = vm.kind(parent) == NodeKind::Document;
    match vm.kind(node) {
        NodeKind::Document => return dom_err(vm, "HierarchyRequestError", "A document cannot be a child"),
        NodeKind::Text if to_document => return dom_err(vm, "HierarchyRequestError", "A document cannot have a text child"),
        NodeKind::Doctype if !to_document => return dom_err(vm, "HierarchyRequestError", "Only a document can have a doctype"),
        _ => {}
    }
    if to_document {
        let elements = |vm: &Vm, n: NodeId| vm.children(n).filter(|c| vm.is_element(*c) && *c != node).count();
        let new = match vm.kind(node) {
            NodeKind::Element => 1,
            NodeKind::Fragment => {
                if vm.children(node).any(|c| vm.kind(c) == NodeKind::Text) {
                    return dom_err(vm, "HierarchyRequestError", "A document cannot have a text child");
                }
                vm.children(node).filter(|c| vm.is_element(*c)).count()
            }
            _ => 0,
        };
        if new > 0 && elements(vm, parent) + new > 1 {
            return dom_err(vm, "HierarchyRequestError", "A document can have only one element child");
        }
    }
    Ok(())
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
    for n in &nodes {
        vm.insert_before(parent, *n, before);
    }
    record(vm, "childList", parent, &nodes, &[], prev, before, None, None)?;
    if vm.is_connected(parent) {
        for n in nodes {
            connected(vm, n)?;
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

/// Sets an attribute, with a record for the observers. All bindings set attributes with this function.
pub(crate) fn set_attribute(vm: &mut Vm, el: NodeId, name: &str, value: &str) -> JsResult<()> {
    let old = vm.attr(el, name).map(str::to_string);
    vm.set_attr(el, name, value);
    attribute_changed(vm, el, name)?;
    record(vm, "attributes", el, &[], &[], None, None, Some(name), old.as_deref())
}

pub(crate) fn remove_attribute(vm: &mut Vm, el: NodeId, name: &str) -> JsResult<()> {
    let old = vm.attr(el, name).map(str::to_string);
    if vm.remove_attr(el, name) {
        attribute_changed(vm, el, name)?;
        record(vm, "attributes", el, &[], &[], None, None, Some(name), old.as_deref())?;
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

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '=' | '>'))
}

// ---- Node ----

fn node_type(vm: &mut Vm, this: Value, _: &[Value]) -> R {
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
    let n = this_node(vm, this)?;
    let text = vm.text(n).map(str::to_string);
    Ok(opt_str(vm, text.as_deref()))
}

pub(crate) fn set_data(vm: &mut Vm, n: NodeId, text: &str) -> JsResult<()> {
    let old = vm.text(n).map(str::to_string);
    vm.set_text(n, text);
    record(vm, "characterData", n, &[], &[], None, None, None, old.as_deref())
}

fn set_node_value(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    if vm.text(n).is_some() {
        let text = string_or_empty(vm, arg(args, 0))?;
        set_data(vm, n, &text)?;
    }
    Ok(Value::UNDEFINED)
}

fn text_content(vm: &mut Vm, this: Value, _: &[Value]) -> R {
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
    let n = this_node(vm, this)?;
    let text = string_or_empty(vm, arg(args, 0))?;
    match vm.kind(n) {
        NodeKind::Document | NodeKind::Doctype => {}
        NodeKind::Text | NodeKind::Comment => set_data(vm, n, &text)?,
        _ => {
            let child = if text.is_empty() { None } else { Some(vm.create_text(&text)) };
            replace_all(vm, n, child)?;
        }
    }
    Ok(Value::UNDEFINED)
}

macro_rules! link {
    ($name:ident, $f:ident) => {
        fn $name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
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
link!(owner_document, owner_document);

fn is_connected(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    Ok(Value::bool(vm.in_document(n)))
}

fn has_child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    Ok(Value::bool(vm.first_child(n).is_some()))
}

fn child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_node(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_CHILD_NODES, Kind::ChildNodes))
}

fn append_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, arg(args, 0))?;
    insert(vm, parent, node, None)?;
    Ok(node.value())
}

fn insert_before(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, arg(args, 0))?;
    if args.len() < 2 {
        return vm.type_err("insertBefore needs 2 arguments");
    }
    let child = opt_node_arg(vm, arg(args, 1))?;
    insert(vm, parent, node, child)?;
    Ok(node.value())
}

fn remove_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = this_node(vm, this)?;
    let child = node_arg(vm, arg(args, 0))?;
    if vm.parent(child) != Some(parent) {
        return dom_err(vm, "NotFoundError", "The node is not a child of this node");
    }
    remove_node(vm, child)?;
    Ok(child.value())
}

fn replace_child(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, arg(args, 0))?;
    let child = node_arg(vm, arg(args, 1))?;
    if vm.parent(child) != Some(parent) {
        return dom_err(vm, "NotFoundError", "The node is not a child of this node");
    }
    if node != child {
        // The check runs for the tree without the old child, so a document can get a new root element.
        let next = if vm.next_sibling(child) == Some(node) { vm.next_sibling(node) } else { vm.next_sibling(child) };
        if !is_parent_kind(vm, parent) || node == parent || (vm.first_child(node).is_some() && contains_counted(vm, node, parent)?) {
            return dom_err(vm, "HierarchyRequestError", "The new child contains the parent");
        }
        remove_node(vm, child)?;
        insert(vm, parent, node, next)?;
    }
    Ok(child.value())
}

fn clone_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    if vm.kind(n) == NodeKind::Document {
        return dom_err(vm, "NotSupportedError", "A document cannot be cloned");
    }
    let deep = vm.to_boolean(arg(args, 0));
    Ok(vm.clone_node(n, deep).value())
}

fn contains(vm: &mut Vm, this: Value, args: &[Value]) -> R {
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

fn compare_document_position(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let a = this_node(vm, this)?;
    let b = node_arg(vm, arg(args, 0))?;
    count_ancestors(vm, a)?;
    count_ancestors(vm, b)?;
    let bits = if a == b {
        0
    } else if vm.root_of(a) != vm.root_of(b) {
        // Disconnected, implementation specific, and an order that does not change.
        1 | 32 | if a < b { 4 } else { 2 }
    } else if vm.contains(b, a) {
        8 | 2
    } else if vm.contains(a, b) {
        16 | 4
    } else if precedes(vm, b, a) {
        2
    } else {
        4
    };
    Ok(Value::int(bits))
}

fn normalize(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let texts: Vec<NodeId> = vm.descendants(root).into_iter().filter(|n| vm.kind(*n) == NodeKind::Text).collect();
    for t in texts {
        if vm.parent(t).is_none() {
            continue;
        }
        let mut text = vm.text(t).unwrap_or("").to_string();
        while let Some(next) = vm.next_sibling(t).filter(|n| vm.kind(*n) == NodeKind::Text) {
            text.push_str(vm.text(next).unwrap_or(""));
            remove_node(vm, next)?;
        }
        if text.is_empty() {
            remove_node(vm, t)?;
        } else if vm.text(t) != Some(text.as_str()) {
            set_data(vm, t, &text)?;
        }
    }
    Ok(Value::UNDEFINED)
}

fn is_same_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    Ok(Value::bool(vm.strict_equals(this, arg(args, 0))))
}

fn get_root_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    // `{ composed: true }`: the root of the tree that has each shadow tree below its host.
    let composed = match arg(args, 0).as_obj() {
        Some(o) => {
            let key = vm.key("composed");
            let v = vm.get(o, key, arg(args, 0))?;
            vm.to_boolean(v)
        }
        None => false,
    };
    count_ancestors(vm, n)?;
    Ok(if composed { vm.composed_root(n) } else { vm.root_of(n) }.value())
}

/// `new Text(data)`, `new Comment(data)`, `new DocumentFragment()`.
pub(crate) fn node_constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    if vm.new_target.is_undefined() {
        return vm.type_err("The constructor needs 'new'");
    }
    let nt = vm.new_target;
    let name_key = vm.key("name");
    let name = vm.get(vm.callee.as_obj().expect("a function"), name_key, vm.callee)?;
    let name = string(vm, name)?;
    let data = if arg(args, 0).is_undefined() { String::new() } else { string(vm, arg(args, 0))? };
    let n = match name.as_str() {
        "Text" => vm.create_text(&data),
        "Comment" => vm.create_comment(&data),
        _ => vm.create_fragment(),
    };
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
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    match parse_selectors(&mut parser) {
        Ok(list) => Ok(list),
        Err(_) => dom_err(vm, "SyntaxError", &format!("'{text}' is not a valid selector")),
    }
}

fn matches_any(vm: &Vm, matcher: &mut Matcher, list: &SelectorList<Impl>, n: NodeId) -> bool {
    list.slice().iter().any(|s| matcher.matches(s, vm, n, None))
}

fn query_selector(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let list = selectors_of(vm, &text)?;
    let mut matcher = Matcher::new();
    // The walk stops at the first element that matches.
    let mut cur = vm.first_child(root);
    while let Some(n) = cur {
        if vm.is_element(n) && matches_any(vm, &mut matcher, &list, n) {
            break;
        }
        cur = vm.next_in_tree(root, n, false);
    }
    Ok(nv(cur))
}

fn query_selector_all(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let list = selectors_of(vm, &text)?;
    let mut matcher = Matcher::new();
    let found: Vec<Value> = vm
        .descendants(root)
        .into_iter()
        .filter(|n| vm.is_element(*n) && matches_any(vm, &mut matcher, &list, *n))
        .map(NodeId::value)
        .collect();
    Ok(collections::new(vm, this, Kind::Static(found)))
}

fn matches(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let list = selectors_of(vm, &text)?;
    Ok(Value::bool(matches_any(vm, &mut Matcher::new(), &list, el)))
}

fn closest(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    let list = selectors_of(vm, &text)?;
    let mut matcher = Matcher::new();
    count_ancestors(vm, el)?;
    let mut cur = Some(el);
    while let Some(e) = cur {
        if matches_any(vm, &mut matcher, &list, e) {
            return Ok(e.value());
        }
        cur = vm.parent_element(e);
    }
    Ok(Value::NULL)
}

fn get_element_by_id(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let root = this_node(vm, this)?;
    let id = string(vm, arg(args, 0))?;
    Ok(nv(vm.element_by_id(root, &id)))
}

fn get_elements_by_tag_name(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_node(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    Ok(collections::new(vm, this, Kind::Tag(name)))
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

fn get_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let name = html_name(vm, el, &name);
    let value = vm.attr(el, &name).map(str::to_string);
    Ok(opt_str(vm, value.as_deref()))
}

fn set_attribute_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let value = string(vm, arg(args, 1))?;
    if !valid_name(&name) {
        return dom_err(vm, "InvalidCharacterError", "The attribute name is not valid");
    }
    let name = html_name(vm, el, &name);
    set_attribute(vm, el, &name, &value)?;
    Ok(Value::UNDEFINED)
}

fn remove_attribute_native(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let name = html_name(vm, el, &name);
    remove_attribute(vm, el, &name)?;
    Ok(Value::UNDEFINED)
}

fn has_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let name = html_name(vm, el, &name);
    Ok(Value::bool(vm.has_attr(el, &name)))
}

fn toggle_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_name(&name) {
        return dom_err(vm, "InvalidCharacterError", "The attribute name is not valid");
    }
    let name = html_name(vm, el, &name);
    let has = vm.has_attr(el, &name);
    let want = if arg(args, 1).is_undefined() { !has } else { vm.to_boolean(arg(args, 1)) };
    if want && !has {
        set_attribute(vm, el, &name, "")?;
    } else if !want && has {
        remove_attribute(vm, el, &name)?;
    }
    Ok(Value::bool(want))
}

fn get_attribute_names(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let names: Vec<String> = vm.element(el).expect("an element").attrs.iter().map(|a| a.name.local.to_string()).collect();
    let values = names.iter().map(|n| vm.str(n)).collect();
    Ok(Value::obj(vm.new_array(values)))
}

fn has_attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let el = this_el(vm, this)?;
    Ok(Value::bool(!vm.element(el).expect("an element").attrs.is_empty()))
}

fn inner_html(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let mut out = String::new();
    crate::html::serialize_children(vm, n, &mut out);
    Ok(vm.str(&out))
}

fn set_inner_html(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_node(vm, this)?;
    let text = string_or_empty(vm, arg(args, 0))?;
    // The context of the parser for a shadow root is its host.
    let context = vm.shadow_host(n).unwrap_or(n);
    let fragment = crate::html::parse_fragment(vm, context, &text, true);
    // The scripts of `innerHTML` do not run.
    for s in vm.descendants(fragment) {
        if vm.is_html(s, "script") {
            super::node::set_slot(vm, s.value(), SLOT_STARTED, Value::TRUE);
        }
    }
    let target = vm.template_contents(n).unwrap_or(n);
    replace_all(vm, target, Some(fragment))?;
    Ok(Value::UNDEFINED)
}

fn outer_html(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let n = this_el(vm, this)?;
    let mut out = String::new();
    crate::html::serialize_node(vm, n, &mut out);
    Ok(vm.str(&out))
}

fn set_outer_html(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let n = this_el(vm, this)?;
    let text = string_or_empty(vm, arg(args, 0))?;
    let Some(parent) = vm.parent(n) else { return Ok(Value::UNDEFINED) };
    if vm.kind(parent) == NodeKind::Document {
        return dom_err(vm, "NoModificationAllowedError", "The parent is a document");
    }
    let fragment = crate::html::parse_fragment(vm, parent, &text, true);
    let next = vm.next_sibling(n);
    remove_node(vm, n)?;
    insert(vm, parent, fragment, next)?;
    Ok(Value::UNDEFINED)
}

/// `$.parseFragment(context, text)`: the nodes of HTML text, as a fragment. `insertAdjacentHTML` uses it.
fn parse_fragment(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let context = node_arg(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    let fragment = crate::html::parse_fragment(vm, context, &text, true);
    for s in vm.descendants(fragment) {
        if vm.is_html(s, "script") {
            set_slot(vm, s.value(), SLOT_STARTED, Value::TRUE);
        }
    }
    Ok(fragment.value())
}

fn class_list(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_el(vm, this)?;
    Ok(collections::cached(vm, this, SLOT_CLASS_LIST, Kind::Tokens("class")))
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
    let text = string(vm, arg(args, 0))?;
    set_attribute(vm, el, "style", &text)?;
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
    set_data(vm, n, &text)?;
    Ok(Value::UNDEFINED)
}

// ---- Document ----

fn this_doc(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, this).filter(|n| vm.kind(*n) == NodeKind::Document) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

fn create_element(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_name(&name) || name.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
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
    let ns = if arg(args, 0).is_nullish() { String::new() } else { string(vm, arg(args, 0))? };
    let name = string(vm, arg(args, 1))?;
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(html5ever::Prefix::from(p)), l),
        None => (None, name.as_str()),
    };
    if !valid_name(local) {
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid element name"));
    }
    let name = QualName::new(prefix, html5ever::Namespace::from(ns.as_str()), LocalName::from(local));
    Ok(vm.create_element_in(doc, name, Vec::<Attr>::new()).value())
}

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

fn create_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if !valid_name(&name) {
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid attribute name"));
    }
    let local = if vm.doc_data(doc).html { name.to_ascii_lowercase() } else { name };
    Ok(super::collections::new_attr(vm, doc, None, None, local))
}

fn create_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let ns = if arg(args, 0).is_nullish() { None } else { Some(string(vm, arg(args, 0))?) };
    let name = string(vm, arg(args, 1))?;
    let (ns, prefix, local) = validate_and_extract(vm, ns, &name)?;
    Ok(super::collections::new_attr(vm, doc, ns, prefix, local))
}

/// "Validate and extract" (DOM, section 1.4) with the context "attribute": the namespace, the prefix, and the
/// local name.
fn validate_and_extract(vm: &mut Vm, ns: Option<String>, name: &str) -> JsResult<(Option<String>, Option<String>, String)> {
    let ns = ns.filter(|n| !n.is_empty());
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, name),
    };
    // A valid namespace prefix: at least one character, without ASCII whitespace, NULL, '/', and '>'.
    if prefix.is_some_and(|p| p.is_empty() || p.contains(|c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '>'))) || !valid_name(local) {
        return dom_err(vm, "InvalidCharacterError", &format!("'{name}' is not a valid attribute name"));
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
    if !valid_name(&target) || data.contains("?>") {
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
    // A document that the page does not show has no load: it is complete.
    if !vm.doc_data(doc).shown {
        return Ok(vm.str("complete"));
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

/// `document.write`: the parser reads the text before the call returns, so the script sees the new nodes.
/// An inline script in the text runs in the call. A script with `src` in the text stops the parser: it reads
/// the rest of the text after the page ran that script.
fn write(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let doc = this_doc(vm, this)?;
    let mut text = String::new();
    for a in args {
        text.push_str(&string(vm, *a)?);
    }
    // A call after the end of the parse, or in a script that the parser did not start, would replace the
    // document. This is not implemented: the call does nothing.
    if doc != vm.document() || !super::core(vm).is_some_and(|c| c.parser.as_ref().is_some_and(|p| p.in_script())) {
        return Ok(Value::UNDEFINED);
    }
    let mut first = true;
    loop {
        // The parser leaves the state of the page for the step: the step changes the tree through the VM.
        let Some(mut parser) = super::core(vm).and_then(|c| c.parser.take()) else { break };
        if std::mem::take(&mut first) {
            parser.write(&text);
        }
        let script = parser.step_written(vm);
        let blocks = script.is_some_and(|s| {
            let ty = vm.attr(s, "type").map(|t| t.trim_ascii().to_ascii_lowercase());
            let classic = ty.as_deref().is_none_or(|t| t.is_empty() || crate::net::mime::is_javascript_mime_type_essence_match(t));
            classic && vm.has_attr(s, "src") && !vm.has_attr(s, "async") && !vm.has_attr(s, "defer") && vm.is_connected(s)
        });
        match script {
            Some(s) if blocks => parser.block_on(s),
            Some(_) => parser.enter_script(),
            None => {}
        }
        if let Some(c) = super::core(vm) {
            c.parser = Some(parser);
        }
        let Some(script) = script.filter(|_| !blocks) else { break };
        let result = super::window::prepare_script(vm, script);
        if let Some(p) = super::core(vm).and_then(|c| c.parser.as_mut()) {
            p.leave_script();
        }
        result?;
    }
    Ok(Value::UNDEFINED)
}

fn writeln(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let mut all = args.to_vec();
    all.push(vm.str("\n"));
    write(vm, this, &all)
}

fn doc_collection(vm: &mut Vm, this: Value, kind: Kind) -> R {
    this_doc(vm, this)?;
    Ok(collections::new(vm, this, kind))
}

fn forms(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    doc_collection(vm, this, Kind::Tags(&["form"], false))
}
fn images(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    doc_collection(vm, this, Kind::Tags(&["img"], false))
}
fn links(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    doc_collection(vm, this, Kind::Tags(&["a", "area"], true))
}
fn scripts(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    doc_collection(vm, this, Kind::Tags(&["script"], false))
}

// ---- The internal functions of the prelude ----

/// `$.insert(parent, node, before)`.
fn internal_insert(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let parent = node_arg(vm, arg(args, 0))?;
    let node = node_arg(vm, arg(args, 1))?;
    let before = opt_node_arg(vm, arg(args, 2))?;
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
    match NodeId::from_value(vm, arg(args, 0)) {
        Some(_) => node_type(vm, arg(args, 0), &[]),
        None => Ok(Value::int(0)),
    }
}

/// `$.isHtml(node, name)`.
fn internal_is_html(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 1))?;
    Ok(Value::bool(NodeId::from_value(vm, arg(args, 0)).is_some_and(|n| vm.is_html(n, &name))))
}

/// `$.attr(el, name)` and `$.setAttr(el, name, value)`: an attribute by its exact name. `null` removes it.
fn internal_attr(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let value = vm.attr(el, &name).map(str::to_string);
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
    set_slot(vm, arg(args, 0), index, arg(args, 2));
    Ok(Value::UNDEFINED)
}

/// `$.setSheetRules(style, source, rules)`: a script changed the rules of the sheet of a `style` element.
fn internal_set_sheet_rules(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let (source, rules) = (string(vm, arg(args, 1))?, string(vm, arg(args, 2))?);
    vm.set_sheet_rules(el, &source, &rules);
    Ok(Value::UNDEFINED)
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
            vm.set_control_value(el, &v);
        }
        "checked" => {
            let on = vm.to_boolean(arg(args, 2));
            vm.set_checked(el, on);
        }
        "selected" => {
            let on = vm.to_boolean(arg(args, 2));
            if on {
                // One option of a `select` without `multiple` is selected.
                let select = {
                    let mut cur = vm.parent(el);
                    while let Some(p) = cur.filter(|p| !vm.is_html(*p, "select")) {
                        cur = vm.parent(p);
                    }
                    cur
                };
                if let Some(s) = select.filter(|s| !vm.has_attr(*s, "multiple")) {
                    for o in vm.select_options(s) {
                        if vm.option_selected(o) {
                            vm.set_option_selected(o, false);
                        }
                    }
                }
            }
            vm.set_option_selected(el, on);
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
            ("setAttributeNode", 1, set_attribute_node),
            ("setAttributeNodeNS", 1, set_attribute_node),
            ("matches", 1, matches),
            ("webkitMatchesSelector", 1, matches),
            ("closest", 1, closest),
            ("getElementsByTagName", 1, get_elements_by_tag_name),
            ("getElementsByClassName", 1, get_elements_by_class_name),
        ],
        &[
            ("tagName", tag_name, None),
            ("localName", local_name, None),
            ("namespaceURI", namespace_uri, None),
            ("prefix", prefix, None),
            ("innerHTML", inner_html, Some(set_inner_html)),
            ("outerHTML", outer_html, Some(set_outer_html)),
            ("classList", class_list, None),
            ("attributes", attributes, None),
        ],
    );
    define(vm, protos["HTMLElement"], &[], &[("dataset", dataset, None), ("style", style, Some(set_style))]);
    define(vm, protos["SVGElement"], &[], &[("dataset", dataset, None), ("style", style, Some(set_style))]);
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
            ("getElementsByClassName", 1, get_elements_by_class_name),
            ("getElementsByName", 1, get_elements_by_name),
            ("write", 0, write),
            ("writeln", 0, writeln),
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
            ("forms", forms, None),
            ("images", images, None),
            ("links", links, None),
            ("scripts", scripts, None),
        ],
    );
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("insert", 3, internal_insert),
        ("remove", 1, internal_remove),
        ("kind", 1, internal_kind),
        ("isHtml", 2, internal_is_html),
        ("attr", 2, internal_attr),
        ("setAttr", 3, internal_set_attr),
        ("slot", 2, internal_slot),
        ("setSlot", 3, internal_set_slot),
        ("setSheetRules", 3, internal_set_sheet_rules),
        ("control", 2, internal_control),
        ("setControl", 3, internal_set_control),
        ("descendants", 1, internal_descendants),
        ("setObserving", 1, internal_set_observing),
        ("setCustom", 0, internal_set_custom),
        ("templateContent", 1, internal_template_content),
        ("parseFragment", 2, parse_fragment),
    ];
    for (name, length, func) in list {
        let f = Value::obj(vm.make_native(name, *length, *func, false));
        let key = vm.key(name);
        vm.heap.add_prop(internal, key, WEC, f, Value::UNDEFINED);
    }
}
