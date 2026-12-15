//! The internal functions of `ElementInternals` and of the form-associated custom elements (`custom.js`).
//!
//! The state of an element is in the element (`dom::CustomData`): the form algorithms of `forms.rs` read it, and
//! `:state()` reads the custom states. The bindings keep only the objects of a script (the `ElementInternals`
//! object, the `CustomStateSet`).

use super::{arg, hook, net, nv, opt_node_arg, string, this_el, R};
use crate::dom::{self, DomTree, FormValue, NodeId};
use crate::net::form::Entry;
use gloria_js::heap::WEC;
use gloria_js::{JsResult, ObjId, Value, Vm};

/// The text of the `RangeError` when the heap has no room for the state of an element.
const NO_MEMORY: &str = "The page has no memory for the state of the element";

/// The bits of all validity flags (`dom::VALIDITY_FLAGS`).
const ALL_FLAGS: u16 = (1 << dom::VALIDITY_FLAGS.len()) - 1;

/// The parts of the reset of a form that are in the bindings. The function resets the `output` elements of the form,
/// and it queues the `formResetCallback` reactions of the form-associated custom elements of the form. The reactions
/// run at the boundary (`js::boundary`) or at the end of the task.
pub(crate) fn queue_form_resets(vm: &mut Vm, form: NodeId) -> JsResult<()> {
    // The reset algorithm of an `output` element replaces its children. The bindings keep its default value override.
    let outputs: Vec<NodeId> = crate::forms::owned_by_form(vm, form).into_iter().filter(|n| vm.is_html(*n, "output")).collect();
    for el in outputs {
        hook(vm, "outputReset", &[el.value()])?;
    }
    for el in crate::forms::form_associated_controls(vm, form) {
        hook(vm, "formReset", &[el.value()])?;
    }
    vm.request_boundary();
    Ok(())
}

/// True if `n` is a shadow-including descendant of `of`. The walk counts as steps of the task.
fn shadow_including_descendant(vm: &mut Vm, n: NodeId, of: NodeId) -> JsResult<bool> {
    let mut levels = 0;
    let mut cur = vm.composed_parent(n);
    while let Some(c) = cur {
        if c == of {
            break;
        }
        levels += 1;
        cur = vm.composed_parent(c);
    }
    vm.tick(levels * super::node::ANCESTOR_STEPS)?;
    Ok(cur.is_some())
}

fn entry_bytes(e: &Entry) -> usize {
    e.name.len()
        + match &e.value {
            crate::net::form::EntryValue::Text(t) => t.len(),
            crate::net::form::EntryValue::File(f) => f.name.len() + f.content_type.len() + f.bytes.len(),
        }
}

/// `$.internals(what, element, ...)`.
fn internals(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    if what == "isHtmlElement" {
        let html = NodeId::from_value(vm, arg(args, 1)).and_then(|n| vm.element(n)).is_some_and(|e| e.name.ns == html5ever::ns!(html));
        return Ok(Value::bool(html));
    }
    let el = this_el(vm, arg(args, 1))?;
    Ok(match what.as_str() {
        // The element is a form-associated custom element now.
        "associate" => {
            if let Some(c) = dom::custom_data_mut(vm, el) {
                c.form_associated = true;
            }
            dom::note_custom(vm, el);
            Value::UNDEFINED
        }
        "associated" => Value::bool(crate::forms::is_form_associated(vm, el)),
        // `[form owner, disabled]`.
        "state" => {
            super::node::count_ancestors(vm, el)?;
            // The bindings ask for each change of the tree. If more than one element has the id of the `form`
            // attribute, the search for the form walks the document: the walk counts as steps.
            if dom::in_doc(vm, el) && vm.attr(el, "form").is_some_and(|id| dom::id_count(vm, vm.document_of(el), id) > 1) {
                let nodes = vm.live_nodes() as u64;
                vm.tick(nodes)?;
            }
            let owner = vm.form_owner(el);
            let disabled = crate::forms::is_disabled(vm, el);
            Value::obj(vm.new_array(vec![nv(owner), Value::bool(disabled)]))
        }
        "barred" => {
            super::node::count_ancestors(vm, el)?;
            Value::bool(crate::forms::is_barred(vm, el))
        }
        // `mode`: 0 for null, 1 for one string or file (the entry has an empty name), 2 for the entries of a FormData.
        "setValue" => {
            let mode = vm.to_number(arg(args, 2))?;
            let mut entries = net::entries_of(vm, arg(args, 3))?;
            let bytes: usize = entries.iter().map(entry_bytes).sum();
            vm.heap_room(bytes, NO_MEMORY)?;
            let value = match mode as u8 {
                1 if !entries.is_empty() => FormValue::One(entries.swap_remove(0).value),
                2 => FormValue::List(entries),
                _ => FormValue::None,
            };
            if let Some(c) = dom::custom_data_mut(vm, el) {
                c.value = value;
            }
            vm.note_host_bytes(bytes);
            Value::UNDEFINED
        }
        // The flags, the message, and the anchor of `setValidity`. The result is false if the anchor is not a
        // shadow-including descendant of the element: the flags and the message are set, and the anchor is not.
        "setValidity" => {
            let bits = (vm.to_number(arg(args, 2))? as u32 as u16) & ALL_FLAGS;
            let message = string(vm, arg(args, 3))?;
            let anchor = opt_node_arg(vm, arg(args, 4))?;
            vm.heap_room(message.len(), NO_MEMORY)?;
            let size = message.len();
            if let Some(c) = dom::custom_data_mut(vm, el) {
                c.validity = bits;
                c.message = message;
            }
            // `:valid` and `:invalid` read the flags.
            dom::note_custom(vm, el);
            vm.note_host_bytes(size);
            let ok = match anchor {
                Some(a) => shadow_including_descendant(vm, a, el)?,
                None => true,
            };
            if ok {
                if let Some(c) = dom::custom_data_mut(vm, el) {
                    c.anchor = anchor;
                }
            }
            Value::bool(ok)
        }
        // `[flags, message]`.
        "validity" => {
            let (bits, message) = dom::custom_data(vm, el).map_or((0, String::new()), |c| (c.validity, c.message.clone()));
            let message = vm.str(&message);
            Value::obj(vm.new_array(vec![Value::int(bits as i32), message]))
        }
        // The validation anchor, or `null` if it is not a shadow-including descendant of the element now.
        "anchor" => {
            if let Some(anchor) = dom::custom_data(vm, el).and_then(|c| c.anchor) {
                super::node::count_ancestors(vm, anchor)?;
            }
            nv(crate::forms::validation_anchor(vm, el))
        }
        // `op` is `add`, `delete`, or `clear`. The bindings keep the set of the script; this is the copy for `:state()`.
        "states" => {
            let op = string(vm, arg(args, 2))?;
            let name = if op == "clear" { String::new() } else { string(vm, arg(args, 3))? };
            if op == "clear" {
                let len = dom::custom_data(vm, el).map_or(0, |c| c.states.len());
                vm.tick(len as u64 / 16)?;
            }
            if op == "add" {
                vm.heap_room(name.len(), NO_MEMORY)?;
            }
            let size = name.len();
            let Some(c) = dom::custom_data_mut(vm, el) else { return Ok(Value::UNDEFINED) };
            let changed = match op.as_str() {
                "add" => c.states.insert(name),
                "delete" => c.states.remove(&name),
                "clear" => !std::mem::take(&mut c.states).is_empty(),
                _ => false,
            };
            if changed {
                if op == "add" {
                    vm.note_host_bytes(size);
                }
                dom::note_custom(vm, el);
            }
            Value::UNDEFINED
        }
        _ => Value::UNDEFINED,
    })
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let f = Value::obj(vm.make_native("internals", 5, internals, false));
    let key = vm.key("internals");
    vm.heap.add_prop(internal, key, WEC, f, Value::UNDEFINED);
}
