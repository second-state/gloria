//! The events of a drag and drop operation (`js/transfer.js` has the classes). Rust owns the data of the operation:
//! each event gets a new `DataTransfer` object in the realm of its document, with the data that the document can
//! read at that time.

use super::{arg, hook, string};
use crate::budget::Charge;
use crate::dom::{DomTree, NodeId};
use crate::input::{DragContent, DropEffect, PickedFile};
use crate::page::DomEvent;
use gloria_js::heap::WEC;
use gloria_js::{JsResult, Value, Vm};

/// What the listeners of an event can do with the data.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Access {
    /// `dragstart`: the listeners set the data.
    Write,
    /// `drop`: the listeners read the data.
    Read,
    /// The other events: the listeners see the kinds and the types.
    Protected,
}

/// One event of a drag.
pub(crate) struct Fire {
    pub target: NodeId,
    pub event: DomEvent,
    pub access: Access,
    pub effect: DropEffect,
    /// The value of `effectAllowed`.
    pub allowed: &'static str,
    pub content: DragContent,
    /// The file control that takes the files of a drop if no listener cancels the event.
    pub files_to: Option<NodeId>,
}

/// The state of the `DataTransfer` object after the dispatch.
pub(crate) struct Fired {
    /// False if a listener canceled the event.
    pub go: bool,
    pub effect: DropEffect,
    pub allowed: &'static str,
    /// The data of a `dragstart` event.
    pub content: DragContent,
    /// The part of the Blob budget that `content` takes.
    pub charge: Option<Charge>,
    /// True if the file control `files_to` took the files.
    pub took_files: bool,
}

/// The values of `effectAllowed`.
const ALLOWED: [&str; 9] = ["none", "copy", "copyLink", "copyMove", "link", "linkMove", "move", "all", "uninitialized"];

/// Dispatches one event of a drag in the current realm. `None`: the page has no memory for the data that the
/// listeners of `dragstart` set.
pub(crate) fn fire(vm: &mut Vm, f: Fire) -> JsResult<Option<Fired>> {
    let protected = f.access == Access::Protected;
    let mut texts = Vec::new();
    for (kind, text) in &f.content.data {
        texts.push(vm.str(kind));
        texts.push(vm.str(if protected { "" } else { text }));
    }
    let texts = Value::obj(vm.new_array(texts));
    let files = if protected {
        let mut list = Vec::new();
        for file in &f.content.files {
            let parts = vec![vm.str(""), vm.str(&file.mime_type), Value::num(0.0), Value::NULL];
            list.push(Value::obj(vm.new_array(parts)));
        }
        Value::obj(vm.new_array(list))
    } else {
        crate::input::host_files(vm, f.content.files)?
    };
    let mode = match f.access {
        Access::Write => "read/write",
        Access::Read => "read-only",
        Access::Protected => "protected",
    };
    let (mode, effect, allowed) = (vm.str(mode), vm.str(f.effect.name()), vm.str(f.allowed));
    let transfer = hook(vm, "makeTransfer", &[mode, effect, allowed, texts, files])?;
    let init = f.event.init(vm);
    vm.data(init, "dataTransfer", transfer, WEC);
    let go = super::events::fire_with(vm, f.target.value(), f.event.interface, &f.event.kind, init, true)?;
    let effects = hook(vm, "transferEffects", &[transfer])?;
    let effects = super::net::list(vm, effects)?;
    let (effect, allowed) = (string(vm, arg(&effects, 0))?, string(vm, arg(&effects, 1))?);
    let mut out = Fired {
        go,
        effect: DropEffect::of_name(&effect),
        allowed: ALLOWED.iter().find(|a| **a == allowed).copied().unwrap_or("none"),
        content: DragContent::default(),
        charge: None,
        took_files: false,
    };
    let mut room = true;
    if go && f.access == Access::Write {
        let items = hook(vm, "transferItems", &[transfer])?;
        match read_items(vm, items)? {
            Some((content, charge)) => (out.content, out.charge) = (content, Some(charge)),
            None => room = false,
        }
    }
    if let Some(control) = f.files_to.filter(|n| go && vm.is_connected(*n) && crate::forms::input_type(vm, *n) == "file") {
        hook(vm, "droppedFiles", &[control.value(), transfer])?;
        out.took_files = true;
    }
    // A script that keeps the event reads no data after the dispatch.
    hook(vm, "closeTransfer", &[transfer])?;
    Ok(room.then_some(out))
}

/// Copies the data of a `dragstart` event out of the heap: the target of the drop can be in another document. `None`:
/// the Blob budget has no room.
fn read_items(vm: &mut Vm, items: Value) -> JsResult<Option<(DragContent, Charge)>> {
    let mut content = DragContent::default();
    let mut lists = Vec::new();
    let mut size = 0;
    for item in super::net::list(vm, items)? {
        let parts = super::net::list(vm, item)?;
        size += parts.iter().map(|v| vm.array_buffer_slice(*v).map_or(0, <[u8]>::len)).sum::<usize>();
        lists.push(parts);
    }
    let mut texts = Vec::new();
    for parts in lists {
        let kind = string(vm, arg(&parts, 0))?;
        let second = string(vm, arg(&parts, 1))?;
        size += kind.len() + second.len();
        texts.push((kind, second, parts));
    }
    let foreign = crate::frames::foreign_document(vm);
    let Some(held) = super::with_core(vm, |_, c| c.blob_held.clone()) else { return Ok(None) };
    let Some(charge) = Charge::take(&held, size, foreign) else { return Ok(None) };
    for (kind, second, parts) in texts {
        if parts.len() == 2 {
            content.data.push((kind, second));
        } else {
            let last_modified = vm.to_number(arg(&parts, 2))?;
            let bytes = vm.array_buffer_slice(arg(&parts, 3)).map(<[u8]>::to_vec).unwrap_or_default();
            content.files.push(PickedFile { name: second, mime_type: kind, last_modified, bytes });
        }
    }
    Ok(Some((content, charge)))
}
