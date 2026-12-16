//! The native functions of the properties that refer to elements: `ariaLabelledByElements` and the others (`custom.js`),
//! `popoverTargetElement`, and `commandForElement` (`popover.js`). HTML Standard, "reflecting content attributes in IDL
//! attributes", the types `Element` and `FrozenArray<Element>`.
//!
//! The elements that a script set are in the element (`dom::ElementData`). Each later write of the attribute removes
//! them, in the functions of the tree.

use super::{arg, nv, string, this_el, R};
use crate::dom::{DomTree, NodeId};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::{HashMap, HashSet};

/// The elements of `list` that are in the tree of `el`, or in a tree around it ("a descendant of any of the
/// shadow-including ancestors"). A document must not give an element of a shadow tree to the code outside.
fn in_scope(vm: &mut Vm, el: NodeId, list: Vec<NodeId>) -> JsResult<Vec<NodeId>> {
    let mut roots = HashSet::new();
    let mut from = Some(el);
    while let Some(n) = from {
        let root = root(vm, n)?;
        roots.insert(root);
        from = vm.shadow_host(root);
    }
    let mut out = Vec::with_capacity(list.len());
    for n in list {
        // The root of a tree is not a descendant of itself.
        let top = root(vm, n)?;
        if top != n && roots.contains(&top) {
            out.push(n);
        }
    }
    Ok(out)
}

/// The root of the tree of a node. The walk counts as steps.
fn root(vm: &mut Vm, n: NodeId) -> JsResult<NodeId> {
    let (mut top, mut levels) = (n, 1);
    while let Some(p) = vm.parent(top) {
        top = p;
        levels += 1;
    }
    vm.tick(levels)?;
    Ok(top)
}

/// The first element with each ID in the tree of `el`. Many IDs need one walk through the tree.
fn by_id(vm: &mut Vm, el: NodeId, ids: &[&str]) -> JsResult<Vec<NodeId>> {
    let root = root(vm, el)?;
    if ids.len() <= 2 && vm.document_of(el) == root {
        let mut out = Vec::new();
        for id in ids {
            out.extend(crate::dom::id_element(vm, root, id)?);
        }
        return Ok(out);
    }
    let mut first: HashMap<&str, Option<NodeId>> = ids.iter().map(|id| (*id, None)).collect();
    let mut steps = ids.len() as u64;
    let mut cur = vm.first_child(root);
    while let Some(n) = cur {
        steps += 1;
        if let Some(found) = vm.element(n).and_then(|e| e.id()).and_then(|id| first.get_mut(id)) {
            found.get_or_insert(n);
        }
        cur = vm.next_in_tree(root, n, false);
    }
    vm.tick(steps)?;
    Ok(ids.iter().filter_map(|id| first[id]).collect())
}

fn list_value(vm: &mut Vm, list: Vec<NodeId>) -> Value {
    Value::obj(vm.new_array(list.into_iter().map(|n| n.value()).collect()))
}

fn elements(vm: &mut Vm, v: Value) -> JsResult<Vec<NodeId>> {
    let values = super::net::list(vm, v)?;
    values.into_iter().map(|v| this_el(vm, v)).collect()
}

/// `$.elementRefs(element, attribute)`: the elements that a script set, or the elements whose IDs are in the attribute.
/// `null`: the element has no attribute.
fn element_refs(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let found = match vm.element(el).and_then(|e| e.references(&name)).map(<[NodeId]>::to_vec) {
        Some(set) => in_scope(vm, el, set)?,
        None => {
            let Some(text) = vm.attr(el, &name).map(str::to_string) else { return Ok(Value::NULL) };
            vm.tick(text.len() as u64 / super::BYTES_PER_STEP)?;
            let ids: Vec<&str> = text.split_ascii_whitespace().collect();
            by_id(vm, el, &ids)?
        }
    };
    Ok(list_value(vm, found))
}

/// `$.elementRef(element, attribute)`: the element that a script set, or the element whose ID is the value of the attribute.
fn element_ref(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let found = match vm.element(el).and_then(|e| e.references(&name)).map(<[NodeId]>::to_vec) {
        Some(set) => in_scope(vm, el, set)?,
        None => match vm.attr(el, &name).map(str::to_string) {
            Some(id) if !id.is_empty() => by_id(vm, el, &[&id])?,
            _ => Vec::new(),
        },
    };
    Ok(nv(found.first().copied()))
}

/// `$.setElementRefs(element, attribute, elements)`: the attribute gets the empty text. `null` removes it.
fn set_element_refs(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    if arg(args, 2).is_nullish() {
        super::node::remove_attribute(vm, el, &name)?;
        return Ok(Value::UNDEFINED);
    }
    let list = elements(vm, arg(args, 2))?;
    vm.heap_room(std::mem::size_of_val(&list[..]), "The page has no memory for the elements of the property")?;
    super::node::set_attribute(vm, el, &name, "")?;
    vm.set_references(el, &name, list);
    Ok(Value::UNDEFINED)
}

/// `$.elementsInScope(element, elements)`: the elements that `element` can refer to, for `ElementInternals`.
fn elements_in_scope(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let list = elements(vm, arg(args, 1))?;
    let found = in_scope(vm, el, list)?;
    Ok(list_value(vm, found))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "elementRefs", 2, element_refs);
    vm.method(internal, "elementRef", 2, element_ref);
    vm.method(internal, "setElementRefs", 3, set_element_refs);
    vm.method(internal, "elementsInScope", 2, elements_in_scope);
}
