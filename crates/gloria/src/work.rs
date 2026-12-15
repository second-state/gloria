//! Counts of work for the tests of time (`tests/dom_time.rs`, `tests/layout_time.rs`). A time depends on the
//! load of the machine. A count does not: a test compares the counts of two sizes of the same input.
//! A host does not need this module.

use std::cell::Cell;

thread_local! {
    static NODES: Cell<u64> = const { Cell::new(0) };
    static BOXES: Cell<u64> = const { Cell::new(0) };
}

/// A function read a node of a DOM tree.
#[inline]
pub(crate) fn node() {
    NODES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The layout made the fragment of a box (`LayoutCx::make_box`), or it asked for the intrinsic widths of a box
/// (`LayoutCx::intrinsic`).
#[inline]
pub(crate) fn layout_box() {
    BOXES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The number of reads of a node of a DOM tree on this thread.
pub fn nodes() -> u64 {
    NODES.with(Cell::get)
}

/// The number of fragments of boxes that the layout made on this thread, plus the number of its questions for
/// the intrinsic widths of a box.
pub fn boxes() -> u64 {
    BOXES.with(Cell::get)
}
