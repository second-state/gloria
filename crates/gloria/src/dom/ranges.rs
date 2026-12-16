//! The ranges of scripts: `Range` and `StaticRange` (DOM Standard, section 5).
//!
//! The boundary points of a range are in Rust, in a host object that the `Range` object of the script holds. Each
//! document has a list with a weak reference to each live range whose boundary points are in its nodes, also in nodes
//! that are not in its tree. A change of a tree moves the boundary points of the ranges of its document. A document
//! without a `Range` object has no list, and a change of the tree then costs nothing more.
//!
//! The list belongs to the document, not to the heap: the ranges of a frame do not take the time and the steps of the
//! changes of another document. The two boundary points of a live range are always in one tree, so a range has one
//! document.

use super::{node, node_mut, state, state_mut, DomTree, NodeData, NodeId};
use gloria_js::{HostObject, Tracer, Value, Vm};
use std::cell::Cell;
use std::collections::HashMap;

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
    /// For a live range: the document whose list has the range, and the number of the entry that counts. An older entry
    /// stays in its list until the list drops it, but a change of the tree does not read it.
    home: Option<(NodeId, u32)>,
}

impl HostObject for RangeData {
    fn heap_size(&self) -> usize {
        std::mem::size_of::<RangeData>()
    }
    fn trace(&self, tracer: &mut Tracer) {
        for end in &self.ends {
            tracer.mark(end.node.value());
            if let Place::After(Some(child)) = end.place {
                tracer.mark(child.value());
            }
        }
    }
}

/// The live ranges of a document: a weak reference to each one, and the number of the entry (`RangeData::home`).
struct LiveRanges {
    refs: Vec<(Value, u32)>,
    /// The length at which the references without a target go away.
    limit: usize,
}

const FIRST_LIMIT: usize = 64;

impl HostObject for LiveRanges {
    fn heap_size(&self) -> usize {
        self.refs.capacity() * std::mem::size_of::<(Value, u32)>()
    }
    fn trace(&self, tracer: &mut Tracer) {
        for (r, _) in &self.refs {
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
    let range = Value::obj(vm.new_host_object(proto, Box::new(RangeData { ends, offsets: Default::default(), edits: 0, home: None })));
    if live {
        let weak = vm.new_weak(range);
        add(vm, range, weak, points[0].0);
    }
    range
}

/// The list of a document.
fn list_of(vm: &Vm, document: NodeId) -> Option<Value> {
    match &node(vm, document).data {
        NodeData::Document(d) => d.ranges,
        _ => None,
    }
}

/// The ranges of the document of `n`.
fn refs_of(vm: &Vm, n: NodeId) -> &[(Value, u32)] {
    list_of(vm, vm.document_of(n)).and_then(|l| vm.host_data::<LiveRanges>(l)).map_or(&[], |l| &l.refs)
}

/// The range of an entry of the list of `document`, if the entry counts.
fn target(vm: &Vm, (weak, number): (Value, u32), document: NodeId) -> Option<(Value, &RangeData)> {
    let range = vm.weak_target(weak)?;
    let data = vm.host_data::<RangeData>(range)?;
    (data.home == Some((document, number))).then_some((range, data))
}

/// Puts a live range into the list of the document of `n`. The older entry of the range does not count after it.
fn add(vm: &mut Vm, range: Value, weak: Value, n: NodeId) {
    let document = vm.document_of(n);
    let list = match list_of(vm, document) {
        Some(list) => list,
        None => {
            let proto = vm.realm.object_proto;
            let list = Value::obj(vm.new_host_object(proto, Box::new(LiveRanges { refs: Vec::new(), limit: FIRST_LIMIT })));
            if let NodeData::Document(d) = &mut node_mut(vm, document).data {
                d.ranges = Some(list);
            }
            list
        }
    };
    let Some(data) = vm.host_data_mut::<RangeData>(range) else { return };
    let number = data.home.map_or(0, |h| h.1.wrapping_add(1));
    data.home = Some((document, number));
    let Some(LiveRanges { refs, limit }) = vm.host_data::<LiveRanges>(list) else { return };
    let kept = (refs.len() >= *limit).then(|| refs.iter().copied().filter(|r| target(vm, *r, document).is_some()).collect::<Vec<_>>());
    let Some(all) = vm.host_data_mut::<LiveRanges>(list) else { return };
    if let Some(kept) = kept {
        all.refs = kept;
        all.limit = (all.refs.len() * 2).max(FIRST_LIMIT);
    }
    all.refs.push((weak, number));
    vm.note_host_bytes(std::mem::size_of::<(Value, u32)>());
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

/// A boundary point without the index of a child: a script can make the search for an index slow.
pub(crate) enum Mark {
    /// A place in the text of a node, in UTF-16 code units, or the offset of a range that is not live.
    Units(u32),
    /// The place after a child, or before the first child.
    After(Option<NodeId>),
}

/// The boundary points of a range, and true if the range is live: then the start is not after the end.
pub(crate) fn marks(vm: &Vm, range: Value) -> Option<([(NodeId, Mark); 2], bool)> {
    let data = vm.host_data::<RangeData>(range)?;
    let mark = |e: End| match e.place {
        Place::Units(at) => (e.node, Mark::Units(at)),
        Place::After(child) => (e.node, Mark::After(child)),
    };
    Some((data.ends.map(mark), data.home.is_some()))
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
    let mut home = None;
    if let Some(data) = vm.host_data_mut::<RangeData>(range) {
        data.ends = ends;
        data.offsets = Default::default();
        data.edits = data.edits.wrapping_add(1);
        home = data.home;
    }
    if home.is_some_and(|h| h.0 != vm.document_of(points[0].0)) {
        let weak = vm.new_weak(range);
        add(vm, range, weak, points[0].0);
    }
    state_mut(vm).range_edits += 1;
}

/// The number of changes that a script made to a range.
pub(crate) fn edits(vm: &Vm, range: Value) -> u32 {
    vm.host_data::<RangeData>(range).map_or(0, |r| r.edits)
}

/// The number of ranges that a change of `n` reads. A native function that changes the tree in a loop counts them as steps
/// before the change.
pub(crate) fn count(vm: &Vm, n: NodeId) -> u64 {
    refs_of(vm, n).len() as u64
}

/// Gives each boundary point of each live range of the document of `n` to `fix`, and stores the result. The work counts as
/// steps of the task, and `fix` adds its own work to its last argument.
fn for_each(vm: &mut Vm, n: NodeId, mut fix: impl FnMut(&Vm, End, &mut u64) -> Option<End>) {
    let document = vm.document_of(n);
    let Some(list) = list_of(vm, document) else { return };
    let mut steps = 0;
    for i in 0.. {
        let Some(entry) = vm.host_data::<LiveRanges>(list).and_then(|l| l.refs.get(i)).copied() else { break };
        steps += 1;
        let Some((range, data)) = target(vm, entry, document) else { continue };
        let ends = data.ends;
        let new = ends.map(|e| fix(vm, e, &mut steps));
        if new.iter().any(Option::is_some) {
            if let Some(data) = vm.host_data_mut::<RangeData>(range) {
                data.ends = [new[0].unwrap_or(ends[0]), new[1].unwrap_or(ends[1])];
                data.offsets = Default::default();
            }
        }
    }
    vm.steps = vm.steps.saturating_add(steps);
}

/// After the node `n` left its parent: a boundary point in `n` or after `n` is now at the place of `n` (DOM Standard,
/// "remove").
pub(super) fn after_remove(vm: &mut Vm, n: NodeId, parent: NodeId, prev: Option<NodeId>) {
    let leaf = node(vm, n).first_child.is_none();
    // For the nodes that the walks visited: true if `n` contains the node. Many ranges can be in one deep tree.
    let mut known: HashMap<NodeId, bool> = HashMap::new();
    let mut path = Vec::new();
    for_each(vm, n, |vm, e, steps| {
        let moves = match e.place {
            Place::After(Some(child)) if child == n => true,
            _ if leaf || e.node == n => e.node == n,
            // `n` is in no document now.
            _ if node(vm, e.node).in_doc => false,
            _ => {
                let mut at = Some(e.node);
                let inside = loop {
                    let Some(c) = at else { break false };
                    if c == n {
                        break true;
                    }
                    if let Some(k) = known.get(&c) {
                        break *k;
                    }
                    path.push(c);
                    at = node(vm, c).parent;
                };
                *steps += path.len() as u64;
                known.extend(path.drain(..).map(|c| (c, inside)));
                inside
            }
        };
        moves.then_some(End { node: parent, place: Place::After(prev) })
    });
}

/// After nodes of the document `old` got another document: their ranges go to the list of that document.
pub(super) fn after_adopt(vm: &mut Vm, old: NodeId) {
    let Some(list) = list_of(vm, old) else { return };
    let len = refs_of(vm, old).len();
    vm.steps = vm.steps.saturating_add(len as u64);
    for i in 0..len {
        let Some(entry) = vm.host_data::<LiveRanges>(list).and_then(|l| l.refs.get(i)).copied() else { return };
        let Some((range, data)) = target(vm, entry, old) else { continue };
        let n = data.ends[0].node;
        if vm.document_of(n) != old {
            add(vm, range, entry.0, n);
        }
    }
}

/// A change of the text of a node in UTF-16 code units: `removed` units at `start` became `added` units.
pub(super) fn after_text(vm: &mut Vm, n: NodeId, (start, removed, added): (usize, usize, usize)) {
    let (start, removed, added) = (start as u32, removed as u32, added as u32);
    for_each(vm, n, |_, e, _| match e.place {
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
    for_each(vm, n, |_, e, _| match e.place {
        Place::Units(offset) if e.node == n && offset > at => Some(End { node: rest, place: Place::Units(offset - at) }),
        Place::After(Some(child)) if child == n => Some(End { node: e.node, place: Place::After(Some(rest)) }),
        _ => None,
    });
}

/// `Node.normalize` adds the text of `next` to the end of `n`, which had `length` units. `next` is in the tree.
pub(crate) fn before_join(vm: &mut Vm, n: NodeId, length: u32, next: NodeId) {
    for_each(vm, n, |vm, e, _| match e.place {
        Place::Units(offset) if e.node == next => Some(End { node: n, place: Place::Units(length + offset) }),
        // The place between the two nodes is now a place in the text.
        Place::After(Some(child)) if child == n && node(vm, n).next == Some(next) => Some(End { node: n, place: Place::Units(length) }),
        _ => None,
    });
}

/// True if a live range has a boundary point in the node.
pub(super) fn touches(vm: &Vm, n: NodeId) -> bool {
    let document = vm.document_of(n);
    refs_of(vm, n).iter().filter_map(|r| target(vm, *r, document)).any(|(_, r)| r.ends.iter().any(|e| e.node == n))
}
