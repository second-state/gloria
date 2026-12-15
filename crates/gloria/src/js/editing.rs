//! The native functions of `editing.js` and of `Selection`: the selection of a document, the clipboard events,
//! and the editing commands.

use super::{arg, hook, string, R};
use crate::dom::{DomTree, NodeId, NodeKind, Pos};
use gloria_js::heap::WEC;
use gloria_js::{JsResult, ObjId, Value, Vm};

fn doc_arg(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, v).filter(|n| vm.kind(*n) == NodeKind::Document) {
        Some(n) => Ok(n),
        None => vm.type_err("The argument is not a Document"),
    }
}

/// The offset of a boundary point in the units of the DOM: UTF-16 code units in a text node.
pub(crate) fn to_units(vm: &Vm, pos: Pos) -> usize {
    match vm.text(pos.node) {
        Some(text) => {
            let mut at = pos.offset.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            text[..at].encode_utf16().count()
        }
        None => pos.offset,
    }
}

/// The boundary point of a node and an offset in the units of the DOM.
pub(crate) fn from_units(vm: &Vm, node: NodeId, units: usize) -> Pos {
    match vm.text(node) {
        Some(text) => {
            let mut seen = 0;
            for (i, c) in text.char_indices() {
                if seen >= units {
                    return Pos::new(node, i);
                }
                seen += c.len_utf16();
            }
            Pos::new(node, text.len())
        }
        None => Pos::new(node, units.min(vm.node_length(node))),
    }
}

/// `$.selEpoch(document)`: a number that changes with each change of the selection of the document.
fn sel_epoch(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    Ok(Value::num(vm.doc_data(doc).selection_epoch as f64))
}

/// `$.selGet(document)`: `[anchorNode, anchorOffset, focusNode, focusOffset]`, or null.
fn sel_get(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some((anchor, focus)) = vm.selection_of(doc) else { return Ok(Value::NULL) };
    let values = vec![anchor.node.value(), Value::num(to_units(vm, anchor) as f64), focus.node.value(), Value::num(to_units(vm, focus) as f64)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.selSet(document, anchorNode, anchorOffset, focusNode, focusOffset)`: sets the selection of the document.
/// A null node removes the selection. Returns false if a node is not in the document: then the document has
/// no selection.
fn sel_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let (Some(a), Some(f)) = (NodeId::from_value(vm, arg(args, 1)), NodeId::from_value(vm, arg(args, 3))) else {
        vm.set_selection_of(doc, None);
        return Ok(Value::TRUE);
    };
    let (ao, fo) = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 4))?);
    let ok = [a, f].iter().all(|n| vm.is_connected(*n) && vm.document_of(*n) == doc) && vm.doc_data(doc).shown;
    let to = ok.then(|| (from_units(vm, a, ao.max(0.0) as usize), from_units(vm, f, fo.max(0.0) as usize)));
    vm.set_selection_of(doc, to);
    Ok(Value::bool(ok))
}

/// `$.selWatch(document)`: a script has the Range object of the selection. The page asks the bindings for the
/// state of that object before it reads the selection (`hooks.syncSelection`).
fn sel_watch(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    vm.doc_data_mut(doc).selection_watch = true;
    Ok(Value::UNDEFINED)
}

/// The result of a clipboard event: false if a listener canceled it, and the text and the HTML that the
/// listeners put into the event.
pub(crate) struct ClipboardResult {
    pub go: bool,
    pub text: String,
    pub html: String,
}

/// Dispatches a `copy`, `cut`, or `paste` event at a node. The event of a paste has the text and the HTML of
/// the clipboard; the listeners of the other events can put data into the event.
pub(crate) fn fire_clipboard(vm: &mut Vm, target: NodeId, kind: &str, text: &str, html: &str) -> JsResult<ClipboardResult> {
    let (k, t, h) = (vm.str(kind), vm.str(text), vm.str(html));
    let event = hook(vm, "makeClipboardEvent", &[k, t, h])?;
    let go = super::events::fire_made(vm, target.value(), event, true)?;
    let (plain, rich) = (vm.str("text/plain"), vm.str("text/html"));
    let text = hook(vm, "clipboardData", &[event, plain])?;
    let html = hook(vm, "clipboardData", &[event, rich])?;
    let (text, html) = (string(vm, text)?, string(vm, html)?);
    // A script that keeps the event reads no data after the dispatch.
    hook(vm, "closeClipboardEvent", &[event])?;
    Ok(ClipboardResult { go, text, html })
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("selEpoch", 1, sel_epoch), ("selGet", 1, sel_get), ("selSet", 5, sel_set), ("selWatch", 1, sel_watch)];
    for (name, length, func) in list {
        let f = Value::obj(vm.make_native(name, *length, *func, false));
        let key = vm.key(name);
        vm.heap.add_prop(internal, key, WEC, f, Value::UNDEFINED);
    }
}
