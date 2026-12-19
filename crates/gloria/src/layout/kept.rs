//! The intrinsic widths that stay after a layout pass (docs/browser-design.md, section 6, "The intrinsic widths
//! between passes").
//!
//! A table, a flex container, and a grid ask for the intrinsic widths of their children in each pass. The page keeps
//! the results of `LayoutCx::intrinsic_in` for the next pass. The key is the element of the box, the kind of the box,
//! and the inputs of the result that do not come from the box tree below the element: the definite height and the
//! state of the layout around the box (`Key`). A box without an element has no entry.
//!
//! An entry is correct while the boxes below its element are the same. The page removes the entries of an element and
//! of its ancestors when the element changes (`forget_around`): a change of the tree, a new style with another layout
//! (`dom::StyleLog`), and a new value. A change of a fact of the document clears the table (`page::KeptFacts`).
//! A box whose content comes from other elements (`LayoutBox::outside`) has no entry.

use crate::dom::{Dom, DomTree, NodeId};
use std::collections::{HashMap, HashSet};

/// The inputs of an intrinsic width that are not in the boxes below the element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    /// The kind of the box (`LayoutCx::kept_key`).
    pub tag: u8,
    /// The definite content-box height, as bits.
    pub height: Option<u32>,
    /// The state of the layout around the box (`LayoutCx::context`).
    pub context: u64,
}

/// The min-content and the max-content widths.
type Widths = (f32, f32);

/// The bytes of the list of an element in the table, and of one entry in it.
const NODE_BYTES: usize = std::mem::size_of::<(NodeId, Vec<(Key, Widths)>)>() + 8 + super::meter::BLOCK;
const ENTRY_BYTES: usize = std::mem::size_of::<(Key, Widths)>();

/// The kept intrinsic widths of the elements of one document.
#[derive(Default)]
pub(crate) struct KeptWidths {
    entries: HashMap<NodeId, Vec<(Key, Widths)>>,
    bytes: usize,
    /// The version of the tree (`DocumentData::tree_changes`) at the last removal of the nodes that left the document
    /// (`Page::forget_removed_nodes`).
    pub version: u64,
}

impl KeptWidths {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The bytes that the table holds.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn get(&self, node: NodeId, key: &Key) -> Option<(f32, f32)> {
        self.entries.get(&node)?.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    /// Adds an entry. The layout pass that runs counts its bytes.
    pub(crate) fn put(&mut self, node: NodeId, key: Key, value: (f32, f32)) {
        let mut added = 0;
        let list = self.entries.entry(node).or_insert_with(|| {
            added = NODE_BYTES;
            Vec::new()
        });
        let before = list.capacity();
        match list.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => list.push((key, value)),
        }
        added += (list.capacity() - before) * ENTRY_BYTES;
        self.bytes += added;
        super::meter::add(added);
    }

    /// Removes the entries of an element.
    pub(crate) fn forget(&mut self, node: NodeId) {
        if let Some(list) = self.entries.remove(&node) {
            let bytes = NODE_BYTES + list.capacity() * ENTRY_BYTES;
            self.bytes -= bytes;
            // In a pass: the entry goes away in the pass.
            super::meter::sub(bytes);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries = HashMap::new();
        self.bytes = 0;
    }

    /// Keeps only the entries of the elements for which `keep` is true.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        let mut bytes = self.bytes;
        self.entries.retain(|n, list| {
            let kept = keep(*n);
            if !kept {
                bytes -= NODE_BYTES + list.capacity() * ENTRY_BYTES;
            }
            kept
        });
        self.bytes = bytes;
    }

    /// All entries, for the check of `Page::check_incremental`.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (NodeId, Key, (f32, f32))> + '_ {
        self.entries.iter().flat_map(|(n, list)| list.iter().map(|(k, v)| (*n, *k, *v)))
    }

    /// Removes the entries of the nodes of `nodes` and of their ancestors. The boxes of an element are below its
    /// parent in the composed tree and below its slot in the flat tree: the walk goes up through both. `seen` has the
    /// nodes that an earlier walk of the same update reached; a walk stops at them.
    pub(crate) fn forget_around(&mut self, dom: &Dom, nodes: impl IntoIterator<Item = NodeId>, seen: &mut HashSet<NodeId>) {
        let mut work: Vec<NodeId> = nodes.into_iter().collect();
        while let Some(n) = work.pop() {
            if !seen.insert(n) {
                continue;
            }
            self.forget(n);
            let up = dom.composed_parent(n);
            work.extend(up);
            work.extend(dom.flat_parent(n).filter(|p| Some(*p) != up));
        }
    }

    /// Removes the entries of `n` and of the nodes below it in the composed tree.
    pub(crate) fn forget_below(&mut self, dom: &Dom, n: NodeId) {
        self.forget(n);
        if self.entries.is_empty() {
            return;
        }
        for d in dom.composed_descendants(n) {
            self.forget(d);
        }
    }
}
