//! The bindings of the pointers: the capture of a pointer (Pointer Events, section 4), and the functions that the
//! Touch Events need (`touch.js`). The state of the pointers is in `dom::PointerState`; `input/touch.rs` and
//! `input/pointer.rs` change it and dispatch the events.

use super::{arg, define, dom_err, this_el, R};
use crate::dom::{self, DomTree, NodeId};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::HashMap;

/// The pointer with the id of the first argument, or a `NotFoundError`. Only the pointers of the document of the
/// caller are in the list: a script learns nothing about a finger in another document.
fn pointer(vm: &mut Vm, args: &[Value]) -> JsResult<usize> {
    let id = vm.to_number(arg(args, 0))?;
    match vm.document_data().pointers.iter().position(|p| p.id as f64 == id) {
        Some(at) => Ok(at),
        None => dom_err(vm, "NotFoundError", "No active pointer has this id"),
    }
}

fn set_capture(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let at = pointer(vm, args)?;
    // The pointers of `document_data` belong to the document of the script: an element of another document is
    // not in the tree of that document.
    if !vm.is_connected(el) || vm.composed_root(el) != vm.document() {
        return dom_err(vm, "InvalidStateError", "The element is not in the document of the pointer");
    }
    let p = &mut vm.document_data_mut().pointers[at];
    // A pointer without a button that is down is not captured.
    if p.down {
        p.pending = Some(el);
    }
    Ok(Value::UNDEFINED)
}

fn release_capture(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let at = pointer(vm, args)?;
    let p = &mut vm.document_data_mut().pointers[at];
    if p.pending == Some(el) {
        p.pending = None;
    }
    Ok(Value::UNDEFINED)
}

fn has_capture(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let id = vm.to_number(arg(args, 0))?;
    Ok(Value::bool(vm.document_data().pointers.iter().any(|p| p.id as f64 == id && p.pending == Some(el))))
}

/// `$.touchPoints()`: the number of `Page::set_touch_points`.
fn touch_points(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(Value::num(dom::state(vm).touch_points as f64))
}

/// `$.retarget(target, against)`: a target as a listener of `against` sees it. `against` is a node, or another
/// value for the window.
fn retarget(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let Some(n) = NodeId::from_value(vm, arg(args, 0)) else { return Ok(arg(args, 0)) };
    let against = NodeId::from_value(vm, arg(args, 1)).unwrap_or_else(|| vm.document());
    Ok(super::events::retarget(vm, n, against).value())
}

/// `$.isTarget(value)`: the value is an event target.
fn is_target(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    Ok(Value::bool(dom::js_data_mut(vm, arg(args, 0)).is_some()))
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    define(
        vm,
        protos["Element"],
        &[("setPointerCapture", 1, set_capture), ("releasePointerCapture", 1, release_capture), ("hasPointerCapture", 1, has_capture)],
        &[],
    );
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "touchPoints", 0, touch_points);
    vm.method(internal, "retarget", 2, retarget);
    vm.method(internal, "isTarget", 1, is_target);
}
