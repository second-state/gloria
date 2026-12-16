//! The ranges of scripts: `Range` and `StaticRange` (DOM Standard, section 5).
//!
//! The boundary points of a range are in Rust, in a host object that the `Range` object of the script holds. The heap
//! has a list with a weak reference to each live range, and a change of the tree moves the boundary points of these
//! ranges. A heap without a `Range` object has no list, and a change of the tree then costs nothing more.

use super::{node, state, state_mut, DomTree, NodeId};
use gloria_js::{Handle, HostObject, Tracer, Value, Vm};
use std::cell::Cell;

/// One boundary point.
#[derive(Clone, Copy, Debug)]
struct End {
    node: NodeId,
    place: Place,
}

#[derive(Clone, Copy, Debug)]
enum Place {
    /// A place in the text of a node, in UTF-16 code units, and each offset of a range that is not live.
    Units(u32),
    /// A place after a child, or before the first child (`super::Boundary::Child`).
    After(Option<NodeId>),
}

/// The host data of a range.
struct RangeData {
    ends: [End; 2],
    /// The offset of each end with the form `Place::After`, and the version of the tree for which it is correct.
    offsets: [Cell<(u64, u32)>; 2],
    /// The number of changes that a script made. A change of the tree does not count.
    edits: u32,
}

impl HostObject for RangeData {
    fn trace(&self, tracer: &mut Tracer) {
        for end in &self.ends {
            tracer.mark(end.node.value());
            if let Place::After(Some(child)) = end.place {
                tracer.mark(child.value());
            }
        }
    }
}

/// The weak references to the live ranges of the heap.
struct LiveRanges {
    refs: Vec<Value>,
    /// The length at which the references without a target go away.
    limit: usize,
}

const FIRST_LIMIT: usize = 64;

impl HostObject for LiveRanges {
    fn heap_size(&self) -> usize {
        self.refs.capacity() * std::mem::size_of::<Value>()
    }
    fn trace(&self, tracer: &mut Tracer) {
        for r in &self.refs {
            tracer.mark(*r);
        }
    }
}

/// The boundary points of a new range: the start and the end, each with a node and an offset.
pub(crate) type Points = [(NodeId, u32); 2];

/// Makes the host object of a range.
pub(crate) fn new(vm: &mut Vm, points: Points, live: bool) -> Value {
    let ends = points.map(|p| if live { end(vm, p) } else { End { node: p.0, place: Place::Units(p.1) } });
    let proto = vm.realm.object_proto;
    let range = Value::obj(vm.new_host_object(proto, Box::new(RangeData { ends, offsets: Default::default(), edits: 0 })));
    if live {
        add(vm, range);
    }
    range
}

fn add(vm: &mut Vm, range: Value) {
    let list = match state(vm).ranges {
        Some(list) => list,
        None => {
            let proto = vm.realm.object_proto;
            let list = Value::obj(vm.new_host_object(proto, Box::new(LiveRanges { refs: Vec::new(), limit: FIRST_LIMIT })));
            let list = vm.root(list);
            state_mut(vm).ranges = Some(list);
            list
        }
    };
    let weak = vm.new_weak(range);
    let list = vm.handle_value(list);
    let Some(LiveRanges { refs, limit }) = vm.host_data::<LiveRanges>(list) else { return };
    let kept = (refs.len() >= *limit).then(|| refs.iter().copied().filter(|r| vm.weak_target(*r).is_some()).collect::<Vec<_>>());
    let Some(all) = vm.host_data_mut::<LiveRanges>(list) else { return };
    if let Some(kept) = kept {
        all.refs = kept;
        all.limit = (all.refs.len() * 2).max(FIRST_LIMIT);
    }
    all.refs.push(weak);
    vm.note_host_bytes(std::mem::size_of::<Value>());
}

fn end(vm: &Vm, (node, offset): (NodeId, u32)) -> End {
    let place = match vm.text(node) {
        Some(_) => Place::Units(offset),
        None => Place::After(offset.checked_sub(1).and_then(|i| vm.child_at(node, i as usize).or(vm.last_child(node)))),
    };
    End { node, place }
}

/// True if the value is the host object of a range.
pub(crate) fn is_range(vm: &Vm, range: Value) -> bool {
    vm.host_data::<RangeData>(range).is_some()
}

/// One boundary point of a range.
pub(crate) fn point(vm: &Vm, range: Value, which: usize) -> Option<(NodeId, u32)> {
    let data = vm.host_data::<RangeData>(range)?;
    let End { node, place } = data.ends[which];
    let offset = match place {
        Place::Units(offset) => offset,
        Place::After(None) => 0,
        Place::After(Some(child)) => {
            let version = state(vm).structure_version + 1;
            let (seen, offset) = data.offsets[which].get();
            if seen == version {
                offset
            } else {
                let offset = vm.index_of(child) as u32 + 1;
                data.offsets[which].set((version, offset));
                offset
            }
        }
    };
    Some((node, offset))
}

/// Gives a live range new boundary points for a script.
pub(crate) fn set(vm: &mut Vm, range: Value, points: Points) {
    let ends = points.map(|p| end(vm, p));
    if let Some(data) = vm.host_data_mut::<RangeData>(range) {
        data.ends = ends;
        data.offsets = Default::default();
        data.edits = data.edits.wrapping_add(1);
    }
    state_mut(vm).range_edits += 1;
}

/// The number of changes that a script made to a range.
pub(crate) fn edits(vm: &Vm, range: Value) -> u32 {
    vm.host_data::<RangeData>(range).map_or(0, |r| r.edits)
}

/// The number of live ranges that a change of the tree reads. A native function counts them as steps.
pub(crate) fn count(vm: &Vm) -> u64 {
    let list = state(vm).ranges.map(|h| vm.handle_value(h));
    list.and_then(|l| vm.host_data::<LiveRanges>(l)).map_or(0, |l| l.refs.len() as u64)
}

/// Gives each boundary point of each live range to `fix`, and stores the result.
fn for_each(vm: &mut Vm, fix: impl Fn(&Vm, End) -> Option<End>) {
    let Some(list) = state(vm).ranges else { return };
    let list = vm.handle_value(list);
    for i in 0.. {
        let Some(weak) = vm.host_data::<LiveRanges>(list).and_then(|l| l.refs.get(i)).copied() else { return };
        let Some(range) = vm.weak_target(weak) else { continue };
        let Some(ends) = vm.host_data::<RangeData>(range).map(|r| r.ends) else { continue };
        let new = ends.map(|e| fix(vm, e));
        if new.iter().any(Option::is_some) {
            if let Some(data) = vm.host_data_mut::<RangeData>(range) {
                data.ends = [new[0].unwrap_or(ends[0]), new[1].unwrap_or(ends[1])];
                data.offsets = Default::default();
            }
        }
    }
}

/// After the node `n` left its parent: a boundary point in `n` or after `n` is now at the place of `n` (DOM Standard,
/// "remove").
pub(super) fn after_remove(vm: &mut Vm, n: NodeId, parent: NodeId, prev: Option<NodeId>) {
    if state(vm).ranges.is_none() {
        return;
    }
    let leaf = node(vm, n).first_child.is_none();
    for_each(vm, |vm, e| {
        let inside = || std::iter::successors(Some(e.node), |c| node(vm, *c).parent).any(|c| c == n);
        let moves = match e.place {
            Place::After(Some(child)) if child == n => true,
            _ if leaf => e.node == n,
            _ => inside(),
        };
        moves.then_some(End { node: parent, place: Place::After(prev) })
    });
}

/// A change of the text of a node in UTF-16 code units: `removed` units at `start` became `added` units.
pub(super) fn after_text(vm: &mut Vm, n: NodeId, (start, removed, added): (usize, usize, usize)) {
    let (start, removed, added) = (start as u32, removed as u32, added as u32);
    for_each(vm, |_, e| match e.place {
        Place::Units(at) if e.node == n && at > start => {
            let at = if at <= start + removed { start } else { at - removed + added };
            Some(End { node: n, place: Place::Units(at) })
        }
        _ => None,
    });
}

/// `Text.splitText` put the text of `n` from `at` on into the node `rest` after `n` (DOM Standard, "split a Text node").
/// The text of `n` did not change yet.
pub(crate) fn after_split(vm: &mut Vm, n: NodeId, at: u32, rest: NodeId) {
    for_each(vm, |_, e| match e.place {
        Place::Units(offset) if e.node == n && offset > at => Some(End { node: rest, place: Place::Units(offset - at) }),
        Place::After(Some(child)) if child == n => Some(End { node: e.node, place: Place::After(Some(rest)) }),
        _ => None,
    });
}

/// `Node.normalize` adds the text of `next` to the end of `n`, which had `length` units. `next` is in the tree.
pub(crate) fn before_join(vm: &mut Vm, n: NodeId, length: u32, next: NodeId) {
    for_each(vm, |vm, e| match e.place {
        Place::Units(offset) if e.node == next => Some(End { node: n, place: Place::Units(length + offset) }),
        // The place between the two nodes is now a place in the text.
        Place::After(Some(child)) if child == n && node(vm, n).next == Some(next) => Some(End { node: n, place: Place::Units(length) }),
        _ => None,
    });
}

/// True if a live range has a boundary point in the node.
pub(super) fn touches(vm: &Vm, n: NodeId) -> bool {
    let Some(list) = state(vm).ranges.map(|h| vm.handle_value(h)) else { return false };
    let Some(list) = vm.host_data::<LiveRanges>(list) else { return false };
    list.refs.iter().filter_map(|r| vm.host_data::<RangeData>(vm.weak_target(*r)?)).any(|r| r.ends.iter().any(|e| e.node == n))
}

/// The handle of the list of the live ranges.
pub(super) type List = Option<Handle>;
