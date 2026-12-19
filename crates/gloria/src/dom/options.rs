//! The selectedness of the `option` elements (HTML Standard, sections 4.10.7 and 4.10.10). Each option keeps its own
//! state, because "no option" is a state too: after `selectedIndex = -1`, a drop-down list shows no option until its
//! list changes. The changes of the tree and of the attributes keep the state correct, as in Chrome (the cases are in
//! `crates/gloria-ref/tests/chrome/select-state.html`).
//!
//! A `select` element without `multiple` knows its selected option, so one change does not walk all options.

use super::*;

/// `n` or its nearest ancestor that is a `select` element.
fn select_around(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut cur = Some(n);
    while let Some(n) = cur.filter(|n| !dom.is_html(*n, "select")) {
        cur = dom.parent(n);
    }
    cur
}

fn multiple(dom: &Dom, select: NodeId) -> bool {
    dom.has_attr(select, "multiple")
}

/// True for a `select` with one row: one of its options is selected, if a script did not remove the selectedness.
fn drop_down(dom: &Dom, select: NodeId) -> bool {
    !multiple(dom, select) && dom.attr(select, "size").and_then(crate::microsyntax::parse_non_negative_integer).is_none_or(|s| s <= 1)
}

/// The options below a node in tree order, one after the other. An option of a `select` in a `select` belongs only to
/// the inner one.
pub(super) fn each_option(dom: &Dom, root: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(dom.next_in_tree(root, root, false), move |n| dom.next_in_tree(root, *n, dom.is_html(*n, "select"))).filter(|n| dom.is_html(*n, "option"))
}

/// The `select` element of an option. The walk counts as steps: a script can make it long.
fn owner(vm: &mut Vm, option: NodeId) -> Option<NodeId> {
    let (mut cur, mut steps) = (vm.parent(option), 1);
    while let Some(n) = cur.filter(|n| !vm.is_html(*n, "select")) {
        cur = vm.parent(n);
        steps += 1;
    }
    vm.steps += steps;
    cur
}

fn current(dom: &Dom, select: NodeId) -> Option<NodeId> {
    dom.element(select)?.current
}

fn put(vm: &mut Vm, option: NodeId, on: bool) {
    if let Some(e) = vm.element_mut(option).filter(|e| e.selected != on) {
        e.selected = on;
        note(vm, Change::Value(option));
    }
}

/// Makes `option` the only selected option of a `select` without `multiple`.
fn choose(vm: &mut Vm, select: NodeId, option: Option<NodeId>) {
    if let Some(old) = current(vm, select).filter(|o| Some(*o) != option) {
        put(vm, old, false);
    }
    if let Some(o) = option {
        put(vm, o, true);
    }
    if let Some(e) = vm.element_mut(select) {
        (e.current, e.none_chosen) = (option, false);
    }
}

/// A drop-down list without a selected option selects the first one that is not disabled.
fn choose_default(vm: &mut Vm, select: NodeId) {
    if current(vm, select).is_none() && drop_down(vm, select) {
        let mut steps = 0;
        let first = each_option(vm, select).inspect(|_| steps += 1).find(|o| !crate::forms::is_disabled(vm, *o));
        vm.steps += steps;
        choose(vm, select, first);
    }
}

/// The first selected option of a `select`.
pub(crate) fn selected(dom: &Dom, select: NodeId) -> Option<NodeId> {
    if multiple(dom, select) {
        each_option(dom, select).find(|o| dom.option_selected(*o))
    } else {
        current(dom, select)
    }
}

/// Selects an option, or removes its selectedness. `dirty`: the `selected` attribute has no effect after this.
pub(crate) fn set_option(vm: &mut Vm, option: NodeId, on: bool, dirty: bool) {
    if let Some(e) = vm.element_mut(option) {
        e.checked_dirty |= dirty;
    }
    let select = owner(vm, option).filter(|s| !multiple(vm, *s));
    match select {
        Some(s) if on => choose(vm, s, Some(option)),
        Some(s) if current(vm, s) == Some(option) => {
            choose(vm, s, None);
            choose_default(vm, s);
        }
        _ => put(vm, option, on),
    }
}

/// Selects one option of a `select` and removes the selectedness of the others. With `None`, no option is selected.
pub(crate) fn select_only(vm: &mut Vm, select: NodeId, option: Option<NodeId>) {
    if multiple(vm, select) {
        for o in vm.select_options(select) {
            put(vm, o, Some(o) == option);
        }
    } else {
        choose(vm, select, option);
    }
    if let Some(e) = vm.element_mut(select) {
        e.none_chosen = option.is_none();
    }
    if let Some(e) = option.and_then(|o| vm.element_mut(o)) {
        e.checked_dirty = true;
    }
}

/// Finds the selected option again after a change of each option (a form reset) or of `multiple`. `first`: the first
/// selected option stays, not the last one.
pub(crate) fn settle(vm: &mut Vm, select: NodeId, first: bool) {
    if let Some(e) = vm.element_mut(select) {
        (e.current, e.none_chosen) = (None, false);
    }
    if multiple(vm, select) {
        return;
    }
    let chosen: Vec<NodeId> = each_option(vm, select).filter(|o| vm.option_selected(*o)).collect();
    let keep = if first { chosen.first() } else { chosen.last() }.copied();
    for o in chosen.into_iter().filter(|o| Some(*o) != keep) {
        put(vm, o, false);
    }
    choose(vm, select, keep);
    choose_default(vm, select);
}

/// The `select` without `multiple` whose list of options changes when `child` comes into `parent` or goes away, and the
/// options of `child`.
fn touched(vm: &Vm, parent: NodeId, child: NodeId) -> Option<(NodeId, Vec<NodeId>)> {
    let option = vm.is_html(child, "option");
    if !state(vm).has_options || !option && (vm.first_child(child).is_none() || vm.is_html(child, "select")) {
        return None;
    }
    let select = select_around(vm, parent).filter(|s| !multiple(vm, *s))?;
    // An option in an option is an option of the `select` too (`each_option`).
    let options: Vec<NodeId> = option.then_some(child).into_iter().chain(each_option(vm, child)).collect();
    (!options.is_empty()).then_some((select, options))
}

pub(super) fn after_insert(vm: &mut Vm, parent: NodeId, child: NodeId) {
    let Some((select, options)) = touched(vm, parent, child) else { return };
    for o in &options {
        if vm.option_selected(*o) {
            choose(vm, select, Some(*o));
        }
    }
    if current(vm, select).is_some() || !drop_down(vm, select) {
        return;
    }
    if vm.element(select).is_some_and(|e| e.none_chosen) {
        choose_default(vm, select);
    } else if let Some(o) = options.into_iter().find(|o| !crate::forms::is_disabled(vm, *o)) {
        // Each option of before is disabled, so a long list needs no walk for each insertion.
        choose(vm, select, Some(o));
    }
}

/// `child` was in `parent`. An option that goes away keeps its state.
pub(super) fn after_remove(vm: &mut Vm, parent: NodeId, child: NodeId) {
    let Some((select, options)) = touched(vm, parent, child) else { return };
    let gone = current(vm, select).is_some_and(|c| options.contains(&c));
    let Some(e) = vm.element_mut(select) else { return };
    if gone || e.none_chosen {
        (e.current, e.none_chosen) = (None, false);
        choose_default(vm, select);
    }
}

/// An element got the attribute `key`, or lost it.
pub(super) fn after_attr(vm: &mut Vm, n: NodeId, key: &str, had: bool) {
    let has = vm.has_attr(n, key);
    match key {
        "selected" if had != has && vm.is_html(n, "option") && !vm.element(n).is_some_and(|e| e.checked_dirty) => set_option(vm, n, has, false),
        "disabled" if had != has && vm.is_html(n, "option") => {
            if let Some(s) = owner(vm, n) {
                choose_default(vm, s);
            }
        }
        "multiple" if had != has && vm.is_html(n, "select") => settle(vm, n, true),
        "size" if vm.is_html(n, "select") => choose_default(vm, n),
        _ => {}
    }
}

/// Compares the selected option of a `select` with the states of its options (`check_tree_tables`).
pub(super) fn check(vm: &Vm, select: NodeId) -> Result<(), String> {
    let Some(e) = vm.element(select).filter(|e| e.is_html("select")) else { return Ok(()) };
    let on: Vec<NodeId> = each_option(vm, select).filter(|o| vm.option_selected(*o)).collect();
    let right = if multiple(vm, select) { e.current.is_none() } else { on == e.current.into_iter().collect::<Vec<_>>() };
    let missing = drop_down(vm, select) && on.is_empty() && !e.none_chosen && each_option(vm, select).any(|o| !crate::forms::is_disabled(vm, o));
    if !right || missing {
        return Err(format!("the select {select:?} knows the option {:?}; the selected options are {on:?}", e.current));
    }
    Ok(())
}
