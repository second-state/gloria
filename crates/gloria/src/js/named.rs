//! Named access on the Window object (HTML Standard, section "Named access on the Window object";
//! docs/browser-design.md, section 12, "The names of a window").
//!
//! The prototype of `Window.prototype` is the named properties object of the window (Web IDL, section 3.7.4).
//! It calculates its properties: a child frame with the name, or the elements with the name. A name shows only
//! if no object on the prototype chain of the window has a property with that name, so a global variable and a
//! member of an interface win. The bindings do not see the names, as for a document and a form
//! (`collections::node_get_own`).

use super::collections::{self, Kind};
use super::with_core;
use crate::dom::{self, DomTree, NodeId, Table};
use crate::frames::{can_read, ensure_initial_realm, ensure_record, frame_of_document, frame_window};
use gloria_js::heap::{CONFIGURABLE, WRITABLE};
use gloria_js::{HostHooks, HostObject, ObjId, ObjectKind, Prop, PropKey, Tracer, Value, Vm};
use std::collections::HashMap;

/// The elements whose `name` attribute is a name of the window.
const NAMED: &[&str] = &["embed", "form", "img", "object"];

struct WindowNames {
    window: Value,
    document: Value,
}

impl HostObject for WindowNames {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.window);
        tracer.mark(self.document);
    }
    fn hooks(&self) -> Option<&'static HostHooks> {
        Some(&HOOKS)
    }
}

static HOOKS: HostHooks = HostHooks { get_own: Some(get_own), delete: Some(|_, _, _| Ok(Some(false))), ..HostHooks::NONE };

/// True if an element of the document tree has the name for the window: an HTML element with the id, or one of
/// four elements with the `name` attribute.
pub(super) fn has_name(vm: &Vm, n: NodeId, name: &str) -> bool {
    vm.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && (e.id() == Some(name) || (NAMED.iter().any(|t| e.is_html(t)) && e.attr("name") == Some(name))))
}

fn get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Prop> {
    if vm.heap.trusted {
        return None;
    }
    let name = match key {
        PropKey::Atom(a) => vm.heap.atom_to_rust(a),
        PropKey::Index(i) => i.to_string(),
        PropKey::Symbol(_) => return None,
    };
    let names = vm.host_data::<WindowNames>(Value::obj(o))?;
    let window = names.window.as_obj()?;
    let document = NodeId::from_value(vm, names.document)?;
    // Most names have no element. The tables of the document answer that without a walk of the tree.
    if name.is_empty() || [Table::Id, Table::Name].into_iter().all(|t| dom::indexed(vm, document, t, &name).next().is_none()) {
        return None;
    }
    if hidden(vm, window, o, key) {
        return None;
    }
    // Only a script of the origin of the document can reach this object. The check does not depend on that. A
    // document that the page unloaded gives no names.
    let page = dom::state(vm).page.as_deref()?;
    let frame = frame_of_document(vm, page, document)?;
    let realm = page.realm_of(frame)?;
    if !can_read(vm, frame) {
        return None;
    }
    // The value comes from the realm of the document, also for a script of another frame: `window.name`,
    // `window[0]`, and `contentWindow` give one object, and the prototype of a collection is of that realm.
    let from = vm.enter_realm(realm);
    let value = frame_value(vm, document, &name).or_else(|| element_value(vm, document, &name));
    vm.leave_realm(from);
    Some(Prop::Data { value: value?, flags: WRITABLE | CONFIGURABLE })
}

/// The named property visibility algorithm of Web IDL: true if the window or an object on its prototype chain has
/// the property. The names object is not in the search. No script runs: a proxy on the chain hides nothing.
fn hidden(vm: &Vm, window: ObjId, names: ObjId, key: PropKey) -> bool {
    let mut cur = Some(window);
    while let Some(o) = cur {
        if matches!(vm.heap.obj(o).kind, ObjectKind::Proxy { .. }) {
            return false;
        }
        if o != names && vm.heap.lookup(o, key).is_some() {
            return true;
        }
        cur = vm.heap.proto_of(o).as_obj();
    }
    false
}

/// The window of the first child frame with the name. The name is the `name` attribute of the `iframe` element: a
/// document of another origin cannot change it. `frame_window` decides which window the script gets.
fn frame_value(vm: &mut Vm, document: NodeId, name: &str) -> Option<Value> {
    let is_frame = |vm: &Vm, n: NodeId| dom::in_doc(vm, n) && vm.document_of(n) == document && vm.is_html(n, "iframe") && vm.attr(n, "name") == Some(name);
    let (mut element, more) = {
        let mut frames = dom::indexed(vm, document, Table::Name, name).filter(|n| is_frame(vm, *n));
        (frames.next()?, frames.next().is_some())
    };
    if more {
        // The first one in tree order is the answer: the walk finds it. The task pays for the walk.
        let mut steps = 0;
        let mut cur = vm.next_in_tree(document, document, false);
        while let Some(n) = cur.filter(|n| !is_frame(vm, *n)) {
            steps += 1;
            cur = vm.next_in_tree(document, n, false);
        }
        element = cur?;
        vm.steps += steps;
    }
    let id = with_core(vm, |vm, c| {
        let at = ensure_record(vm, c, element)?;
        ensure_initial_realm(vm, c, at, false)?;
        Some(c.frames[at].id)
    })??;
    frame_window(vm, id).ok().filter(|w| !w.is_null())
}

/// The element with the name, or a live collection if the document has more than one.
fn element_value(vm: &mut Vm, document: NodeId, name: &str) -> Option<Value> {
    let mut first: Option<NodeId> = None;
    let mut more = false;
    for t in [Table::Id, Table::Name] {
        for n in dom::indexed(vm, document, t, name) {
            if first != Some(n) && has_name(vm, n, name) && dom::in_doc(vm, n) && vm.document_of(n) == document {
                more |= first.is_some();
                first = first.or(Some(n));
            }
            if more {
                break;
            }
        }
    }
    let first = first?;
    Some(if more { collections::new(vm, document.value(), Kind::WindowNames(name.to_string())) } else { first.value() })
}

/// Puts the names object between `Window.prototype` and `EventTarget.prototype`.
pub(super) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    let data = WindowNames { window: Value::obj(vm.realm.global), document: vm.document().value() };
    let names = vm.new_host_object(protos["EventTarget"], Box::new(data));
    let (tag, text) = (PropKey::Symbol(vm.realm.sym_to_string_tag), vm.str("WindowProperties"));
    vm.heap.add_prop(names, tag, CONFIGURABLE, text, Value::UNDEFINED);
    // `[[DefineOwnProperty]]` and `[[SetPrototypeOf]]` of the object fail. An object that is not extensible does that.
    vm.heap.obj_mut(names).extensible = false;
    vm.heap.set_proto(protos["Window"], Value::obj(names));
}
