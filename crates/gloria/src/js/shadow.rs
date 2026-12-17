//! The bindings of shadow trees: `attachShadow`, `ShadowRoot`, and the slots. The classes are in `shadow.js`.

use super::{arg, core, dom_err, hook, node_arg, nv, string_or_empty, this_el, with_core, R};
use crate::dom::{DomTree, NodeId, NodeKind, ShadowData};
use crate::html::ShadowOptions;
use gloria_js::{ObjId, Value, Vm};

/// The values of an array of nodes.
fn nodes_of(vm: &mut Vm, list: Value) -> gloria_js::JsResult<Vec<NodeId>> {
    let Some(o) = list.as_obj() else { return Ok(Vec::new()) };
    let key = vm.key("length");
    let length = vm.get(o, key, list)?;
    let length = vm.to_number(length)? as u32;
    let mut out = Vec::new();
    for i in 0..length {
        let key = vm.key(&i.to_string());
        let v = vm.get(o, key, list)?;
        out.push(node_arg(vm, v)?);
    }
    Ok(out)
}

fn array(vm: &mut Vm, nodes: Vec<NodeId>) -> Value {
    Value::obj(vm.new_array(nodes.into_iter().map(NodeId::value).collect()))
}

/// `$.attachShadow(el, open, delegatesFocus, manual, clonable, serializable)`.
fn attach_shadow(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let flag = |vm: &mut Vm, i: usize| vm.to_boolean(arg(args, i));
    let mut data = ShadowData::new(el, flag(vm, 1));
    data.delegates_focus = flag(vm, 2);
    data.manual = flag(vm, 3);
    data.clonable = flag(vm, 4);
    data.serializable = flag(vm, 5);
    if !vm.can_be_shadow_host(el) {
        return dom_err(vm, "NotSupportedError", "The element cannot have a shadow root");
    }
    if let Some(root) = vm.shadow_root(el) {
        // A script can attach again the shadow root that the parser made. The root is empty after that.
        let old = vm.shadow_data(root).expect("a shadow root");
        if !old.declarative || old.open != data.open {
            return dom_err(vm, "NotSupportedError", "The element has a shadow root");
        }
        super::node::replace_all(vm, root, None)?;
        vm.shadow_data_mut(root).expect("a shadow root").declarative = false;
        return Ok(root.value());
    }
    Ok(vm.attach_shadow(data).value())
}

/// `$.shadowRoot(el)`: the shadow root of an element. The mode does not hide it.
fn shadow_root(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    Ok(nv(vm.shadow_root(n)))
}

/// `$.shadowInfo(node)`: `[host, open, delegatesFocus, manual, clonable, serializable]` for a shadow root.
/// The result is `null` for each other node.
fn shadow_info(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let Some(d) = vm.shadow_data(n) else { return Ok(Value::NULL) };
    let values = vec![d.host.value(), Value::bool(d.open), Value::bool(d.delegates_focus), Value::bool(d.manual), Value::bool(d.clonable), Value::bool(d.serializable)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.assignedSlot(node)`: the slot of a node. The mode of the shadow root does not hide it.
fn assigned_slot(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    Ok(nv(vm.assigned_slot(n)))
}

/// Adds the nodes that a slot shows: its assigned nodes, or its children. A slot in the list gives its nodes in
/// its place (DOM Standard, "find flattened slottables").
fn flattened(vm: &Vm, slot: NodeId, out: &mut Vec<NodeId>) {
    if crate::guard::stack_low() || vm.containing_shadow_root(slot).is_none() {
        return;
    }
    let assigned = vm.assigned_nodes(slot);
    let nodes: Vec<NodeId> = if assigned.is_empty() {
        vm.children(slot).filter(|c| matches!(vm.kind(*c), NodeKind::Element | NodeKind::Text)).collect()
    } else {
        assigned.to_vec()
    };
    for n in nodes {
        if vm.is_html(n, "slot") && vm.containing_shadow_root(n).is_some() {
            flattened(vm, n, out);
        } else {
            out.push(n);
        }
    }
}

/// `$.assignedNodes(slot, flatten)`.
fn assigned_nodes(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let slot = this_el(vm, arg(args, 0))?;
    let nodes = if vm.to_boolean(arg(args, 1)) {
        let mut out = Vec::new();
        flattened(vm, slot, &mut out);
        out
    } else {
        vm.assigned_nodes(slot).to_vec()
    };
    Ok(array(vm, nodes))
}

/// `$.assign(slot, nodes)`: the nodes of `slot.assign()`.
fn assign(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let slot = this_el(vm, arg(args, 0))?;
    let nodes = nodes_of(vm, arg(args, 1))?;
    vm.set_manual_slot(slot, nodes);
    slot_signals(vm)?;
    Ok(Value::UNDEFINED)
}

/// `$.composedDescendants(node)`: the descendants and the nodes of the shadow trees below the node.
fn composed_descendants(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let all = vm.composed_descendants(n);
    Ok(array(vm, all))
}

/// `$.takeSlotSignals()`: the slots that wait for their `slotchange` event.
fn take_slot_signals(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let slots = vm.take_slot_signals();
    Ok(array(vm, slots))
}

/// `$.takeDetailsToggles()`: the `details` elements that wait for their `toggle` event. The list has two entries
/// for each element: the element, and true if it was open before the change.
fn take_details_toggles(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let toggles = vm.take_details_toggles();
    Ok(Value::obj(vm.new_array(toggles.into_iter().flat_map(|(n, was_open)| [n.value(), Value::bool(was_open)]).collect())))
}

/// Tells the prelude that a `details` element waits for its `toggle` event. The prelude dispatches the events in
/// a task.
pub(crate) fn details_signals(vm: &mut Vm) -> gloria_js::JsResult<()> {
    if vm.has_details_toggles() {
        hook(vm, "detailsSignal", &[])?;
    }
    Ok(())
}

/// Tells the prelude that a slot waits for its `slotchange` event. The prelude dispatches the events in a
/// microtask, as it does for the records of a `MutationObserver`.
pub(crate) fn slot_signals(vm: &mut Vm) -> gloria_js::JsResult<()> {
    if vm.has_slot_signals() {
        hook(vm, "slotSignal", &[])?;
    }
    Ok(())
}

/// `$.getHTML(node, serializableShadowRoots, shadowRoots)`.
fn get_html(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let options = ShadowOptions { serializable: vm.to_boolean(arg(args, 1)), roots: nodes_of(vm, arg(args, 2))? };
    let mut out = String::new();
    crate::html::serialize_children_with(vm, n, &mut out, Some(&options));
    Ok(vm.str(&out))
}

/// `$.setHTMLUnsafe(node, text)`: the same as the setter of `innerHTML`, and a `template` element with
/// `shadowrootmode` makes a shadow root.
fn set_html_unsafe(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let text = string_or_empty(vm, arg(args, 1))?;
    let context = vm.shadow_host(n).unwrap_or(n);
    let fragment = crate::html::parse_fragment_with(vm, context, &text, true, true);
    super::node::stop_scripts(vm, fragment);
    if !vm.is_html(context, "template") {
        super::node::load_images(vm, fragment);
    }
    let target = vm.template_contents(n).unwrap_or(n);
    super::node::replace_all(vm, target, Some(fragment))?;
    Ok(Value::UNDEFINED)
}

/// `$.shadowActive(root)`: the element with the focus as the shadow tree sees it, or `null`.
fn shadow_active(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let root = node_arg(vm, arg(args, 0))?;
    let focus = vm.document_data().focus.map(|f| super::events::retarget(vm, f, root));
    Ok(nv(focus.filter(|f| vm.root_of(*f) == root)))
}

/// True if the layout of the current document has the tree of `root`. The root can be in the document of a frame.
fn in_layout(vm: &Vm, root: NodeId) -> bool {
    vm.is_connected(root) && vm.document_of(root) == vm.document()
}

/// `$.shadowHit(root, x, y)`: the element at a point of the viewport as the shadow tree sees it, or `null`.
fn shadow_hit(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let root = node_arg(vm, arg(args, 0))?;
    let (x, y) = (vm.to_number(arg(args, 1))? as f32, vm.to_number(arg(args, 2))? as f32);
    if core(vm).is_none() || !in_layout(vm, root) {
        return Ok(Value::NULL);
    }
    let hit = with_core(vm, |vm, c| {
        c.update_layout(vm);
        c.hit_steps.set(0);
        (c.point_of_script(x, y).and_then(|(x, y)| c.hit_test(vm, x, y)), c.hit_steps.get())
    });
    let (hit, steps) = hit.unwrap_or_default();
    vm.tick(steps)?;
    let el = hit.and_then(|n| if vm.is_element(n) { Some(n) } else { vm.flat_parent_element(n) });
    Ok(nv(el.map(|e| super::events::retarget(vm, e, root))))
}

/// `$.hitList(root, x, y)`: the elements at a point of the viewport, from the top, as a document or as a shadow tree
/// sees them (CSSOM View 1, `elementsFromPoint`). Two entries after each other for one element are one entry, as in
/// Chrome: a pseudo-element is its element, and a shadow tree is its host.
fn hit_list(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let root = node_arg(vm, arg(args, 0))?;
    let (x, y) = (vm.to_number(arg(args, 1))? as f32, vm.to_number(arg(args, 2))? as f32);
    let mut out = Vec::new();
    if in_layout(vm, root) {
        let found = with_core(vm, |vm, c| {
            c.update_layout(vm);
            c.hit_steps.set(0);
            (c.point_of_script(x, y).map(|(x, y)| c.hit_list(vm, x, y)).unwrap_or_default(), c.hit_steps.get())
        });
        let (found, steps) = found.unwrap_or_default();
        vm.tick(steps)?;
        for n in found {
            let el = if vm.is_element(n) { Some(n) } else { vm.flat_parent_element(n) };
            out.extend(el.map(|e| super::events::retarget(vm, e, root)));
        }
        out.dedup();
    }
    Ok(array(vm, out))
}

/// `$.setAdopted(root, list)`: the adopted style sheets of a document or of a shadow root. The list has the
/// media query and the rules of each sheet (`$.ruleTexts`): `[media, rules, media, rules, ...]`.
fn set_adopted(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let root = node_arg(vm, arg(args, 0))?;
    let mut sheets = Vec::new();
    for pair in vm.array_elems(arg(args, 1)).as_chunks::<2>().0 {
        let media = string_or_empty(vm, pair[0])?;
        let Some(rules) = super::sheets::rules_of(vm, pair[1]) else { continue };
        sheets.push(crate::dom::AdoptedSheet { media: std::rc::Rc::from(media.trim_ascii()), version: rules.version(), rules });
    }
    crate::dom::set_adopted_sheets(vm, root, sheets);
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("attachShadow", 6, attach_shadow),
        ("shadowRoot", 1, shadow_root),
        ("shadowInfo", 1, shadow_info),
        ("assignedSlot", 1, assigned_slot),
        ("assignedNodes", 2, assigned_nodes),
        ("assign", 2, assign),
        ("composedDescendants", 1, composed_descendants),
        ("takeSlotSignals", 0, take_slot_signals),
        ("takeDetailsToggles", 0, take_details_toggles),
        ("getHTML", 3, get_html),
        ("setHTMLUnsafe", 2, set_html_unsafe),
        ("shadowActive", 1, shadow_active),
        ("shadowHit", 3, shadow_hit),
        ("hitList", 3, hit_list),
        ("setAdopted", 2, set_adopted),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
