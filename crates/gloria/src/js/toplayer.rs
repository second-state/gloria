//! The internal functions of the top layer (`popover.js`): the list of `crate::toplayer`, the focus of a popover and
//! of a dialog, and the calls of the hooks for the actions of the user.

use super::{arg, hook, node_arg, nv, this_el, with_core, R};
use crate::dom::{DomTree, NodeId, NodeKind};
use crate::fullscreen;
use crate::input::focus::is_focusable;
use crate::toplayer::{self, TopKind};
use gloria_js::{JsResult, ObjId, Value, Vm};

/// `$.topKind(node)`: the number of the kind (`TopKind::number`), or 0 for a node that is not in the top layer.
fn top_kind(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    if !vm.state(n).intersects(crate::dom::ElementState::IN_TOP) {
        return Ok(Value::num(0.0));
    }
    let kind = vm.doc_data(vm.document_of(n)).top.kind(n);
    Ok(Value::num(kind.map_or(0, TopKind::number) as f64))
}

fn top_add(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let kind = vm.to_number(arg(args, 1))? as usize;
    let source = match arg(args, 2) {
        Value::UNDEFINED | Value::NULL => None,
        v => Some(node_arg(vm, v)?),
    };
    if let Some(kind) = TopKind::from_number(kind).filter(|_| vm.is_connected(el)) {
        toplayer::add(vm, el, kind, source);
    }
    Ok(Value::UNDEFINED)
}

fn top_remove(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    toplayer::take_out(vm, el);
    Ok(Value::UNDEFINED)
}

/// A list for the bindings. A script controls its length, so it counts as steps of the task.
fn nodes(vm: &mut Vm, list: Vec<NodeId>) -> R {
    vm.tick(list.len() as u64)?;
    Ok(Value::obj(vm.new_array(list.into_iter().map(|n| n.value()).collect())))
}

/// `$.topList(kind)`: the elements of one kind in the document of the caller, from the lowest one.
fn top_list(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let kind = vm.to_number(arg(args, 0))? as usize;
    let list = TopKind::from_number(kind).map(|k| vm.document_data().top.of_kind(k)).unwrap_or_default();
    nodes(vm, list)
}

/// `$.openDialogs()`: the connected dialogs with the `open` attribute, in the order in which they opened.
fn open_dialogs(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let list = vm.document_data().top.dialogs();
    nodes(vm, list)
}

/// `$.popoverState(element)`: the state of the `popover` attribute, as a number of `TopKind`, or 0. The function is
/// also the brand check of an HTML element.
fn popover_state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    if !vm.element(el).is_some_and(|e| e.name.ns == html5ever::ns!(html)) {
        return vm.type_err("Illegal invocation");
    }
    Ok(Value::num(toplayer::popover_state(vm, el).map_or(0, TopKind::number) as f64))
}

fn take_popover_changes(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let list = vm.document_data_mut().top.take_changed();
    nodes(vm, list)
}

fn flat_parent(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    Ok(nv(vm.flat_parent_element(n)))
}

/// `$.composedContains(a, b)`: `b` is `a`, or it is in the tree below `a` with the shadow trees.
fn composed_contains(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (a, b) = (node_arg(vm, arg(args, 0))?, node_arg(vm, arg(args, 1))?);
    super::node::count_ancestors(vm, b)?;
    Ok(Value::bool(vm.composed_contains(a, b)))
}

/// `$.shadowHost(root)`: the host of a shadow root, or null.
fn shadow_host(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    Ok(nv(vm.shadow_host(n)))
}

/// `$.elementById(element, id)`: the first element with the ID in the tree of `element`.
fn element_by_id(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let id = super::string(vm, arg(args, 1))?;
    if id.is_empty() {
        return Ok(Value::NULL);
    }
    super::node::count_ancestors(vm, el)?;
    let root = vm.root_of(el);
    Ok(nv(crate::dom::id_element(vm, root, &id)?))
}

/// The element with the focus.
fn focused(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(nv(vm.document_data().focus))
}

/// The first element below `el` that `wanted` selects and that can have the focus. A host that delegates its focus
/// gives an element of its shadow tree.
fn focus_below(vm: &Vm, el: NodeId, wanted: impl Fn(NodeId) -> bool) -> Option<NodeId> {
    vm.descendants(el).into_iter().filter(|n| vm.is_element(*n) && wanted(*n)).find_map(|n| {
        if vm.shadow_root(n).is_some_and(|r| vm.shadow_data(r).is_some_and(|d| d.delegates_focus)) {
            return super::events::focus_target(vm, n).filter(|t| is_focusable(vm, *t));
        }
        is_focusable(vm, n).then_some(n)
    })
}

/// `$.focusArea(element, mode)`: the element that gets the focus. The mode 0 is the element, 1 is an element with
/// `autofocus` below it, and 2 is the focus delegate: such an element, or the first element that can have the focus.
fn focus_area(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let mode = vm.to_number(arg(args, 1))?;
    // Most popovers have no such element. Then the function needs no layout.
    let marked = |vm: &Vm, n: NodeId| vm.has_attr(n, "autofocus");
    let wanted = match mode {
        0.0 => marked(vm, el),
        _ => {
            let below = vm.descendants(el);
            vm.tick(below.len() as u64 * super::node::ANCESTOR_STEPS)?;
            mode == 2.0 || below.into_iter().any(|n| marked(vm, n))
        }
    };
    if !wanted {
        return Ok(Value::NULL);
    }
    // An element without a box cannot have the focus.
    with_core(vm, |vm, core| core.update_layout(vm));
    if mode == 0.0 {
        return Ok(if is_focusable(vm, el) { el.value() } else { Value::NULL });
    }
    let auto = focus_below(vm, el, |n| vm.has_attr(n, "autofocus"));
    Ok(nv(auto.or_else(|| if mode == 2.0 { focus_below(vm, el, |_| true) } else { None })))
}

/// `$.focusAny(element)`: a dialog without an element for the focus gets the focus.
fn focus_any(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    if vm.is_connected(el) {
        super::events::set_focus(vm, Some(el), false)?;
    }
    Ok(Value::UNDEFINED)
}

/// `$.closeWatchers(count)`: the number of the `CloseWatcher` objects that can close.
fn close_watchers(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let count = vm.to_number(arg(args, 0))?;
    vm.document_data_mut().top.watchers = count as usize;
    Ok(Value::UNDEFINED)
}

/// `$.activatedAt()`: the time of the last action of the user in the document, or -Infinity.
fn activated_at(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(Value::num(super::core(vm).map_or(f64::NEG_INFINITY, |c| c.activated)))
}

/// `$.activation()`: 0 if the user did no action in the document, 1 after an action, and 2 while the action is new
/// (HTML, "transient activation").
fn activation(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let state = super::core(vm).map_or(0, |c| match c.hosts.clock.now() - c.activated {
        t if t <= crate::page::ACTIVATION_MS => 2,
        t if t.is_finite() => 1,
        _ => 0,
    });
    Ok(Value::num(state as f64))
}

/// `$.documentActive()`: the page shows the document of the caller.
fn document_active(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(Value::bool(super::core(vm).is_some()))
}

/// `$.buttonState(element)`: 0 for a button without a form owner, 1 for a button of a form that does not change the
/// form, 2 for a button that submits or resets its form, and 3 for a disabled button.
fn button_state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let state = if crate::forms::is_disabled(vm, el) {
        3
    } else if crate::forms::form_owner(vm, el).is_none() {
        0
    } else if crate::forms::is_submit_button(vm, el) || vm.attr(el, "type").is_some_and(|t| t.eq_ignore_ascii_case("reset")) {
        2
    } else {
        1
    };
    Ok(Value::num(state as f64))
}

/// The work after a call of a script or at the end of a task: the popovers whose `popover` attribute changed hide.
pub(crate) fn popover_signals(vm: &mut Vm) -> JsResult<()> {
    if vm.document_data().top.has_changed() {
        hook(vm, "popoverChanges", &[])?;
    }
    Ok(())
}

/// The activation behavior of a button that names a popover or the target of a command. `target` is the target of
/// the `click` event.
pub(crate) fn invoke_button(vm: &mut Vm, el: NodeId, target: Value) -> JsResult<()> {
    if (vm.is_html(el, "button") || vm.is_html(el, "input")) && (vm.has_attr(el, "popovertarget") || vm.has_attr(el, "commandfor")) {
        hook(vm, "invokeButton", &[el.value(), target])?;
    }
    Ok(())
}

/// `$.fullscreenAsk(node)`: `requestFullscreen` of an element, or `exitFullscreen` of a document. The result is the
/// number of the call for `hooks.fullscreenDone`, or 0 if the call fails now.
fn fullscreen_ask(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    if !vm.is_element(n) && vm.kind(n) != NodeKind::Document {
        return vm.type_err("Illegal invocation");
    }
    Ok(Value::num(with_core(vm, |vm, c| fullscreen::ask(vm, c, n)).unwrap_or(0).into()))
}

/// `$.fullscreenEnabled(document)`.
fn fullscreen_enabled(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    if vm.kind(n) != NodeKind::Document {
        return vm.type_err("Illegal invocation");
    }
    Ok(Value::bool(n == vm.document() && with_core(vm, |vm, c| fullscreen::enabled(vm, c)).unwrap_or(false)))
}

/// `$.fullscreenElement(root)`: the element on the full screen as a document or a shadow tree sees it, or null.
fn fullscreen_element(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let root = node_arg(vm, arg(args, 0))?;
    if vm.kind(root) != NodeKind::Document && vm.shadow_host(root).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let Some(n) = fullscreen::element_of(vm, vm.document_of(root)) else { return Ok(Value::NULL) };
    super::node::count_ancestors(vm, n)?;
    Ok(nv(Some(super::events::retarget(vm, n, root)).filter(|n| vm.root_of(*n) == root)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[super::Method] = &[
        ("topKind", 1, top_kind),
        ("topAdd", 3, top_add),
        ("topRemove", 1, top_remove),
        ("topList", 1, top_list),
        ("openDialogs", 0, open_dialogs),
        ("popoverState", 1, popover_state),
        ("takePopoverChanges", 0, take_popover_changes),
        ("flatParent", 1, flat_parent),
        ("composedContains", 2, composed_contains),
        ("shadowHost", 1, shadow_host),
        ("elementById", 2, element_by_id),
        ("focused", 0, focused),
        ("focusArea", 2, focus_area),
        ("focusAny", 1, focus_any),
        ("closeWatchers", 1, close_watchers),
        ("activatedAt", 0, activated_at),
        ("activation", 0, activation),
        ("documentActive", 0, document_active),
        ("buttonState", 1, button_state),
        ("fullscreenAsk", 1, fullscreen_ask),
        ("fullscreenEnabled", 1, fullscreen_enabled),
        ("fullscreenElement", 1, fullscreen_element),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
