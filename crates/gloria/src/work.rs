//! Counts of work for the tests of time (`tests/dom_time.rs`, `tests/layout_time.rs`, and others). A time depends on the
//! load of the machine. A count does not: a test compares the counts of two sizes of the same input.
//! A host does not need this module.

use std::cell::Cell;

thread_local! {
    static NODES: Cell<u64> = const { Cell::new(0) };
    static BOXES: Cell<u64> = const { Cell::new(0) };
    static LAYOUTS: Cell<u64> = const { Cell::new(0) };
    static LINES: Cell<u64> = const { Cell::new(0) };
    static INTRINSICS: Cell<u64> = const { Cell::new(0) };
    static STYLES: Cell<u64> = const { Cell::new(0) };
    static ITEMS: Cell<u64> = const { Cell::new(0) };
    static WORKER_STEPS: Cell<u64> = const { Cell::new(0) };
    static HITS: Cell<u64> = const { Cell::new(0) };
    static INSTALLS: Cell<u64> = const { Cell::new(0) };
    static SEARCHES: Cell<u64> = const { Cell::new(0) };
    static SHEETS: Cell<u64> = const { Cell::new(0) };
}

/// A function read a node of a DOM tree.
#[inline]
pub(crate) fn node() {
    NODES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// Runs a check of a debug build. Its reads of nodes do not count, so that a debug build has the counts of a release build.
pub(crate) fn uncounted<T>(check: impl FnOnce() -> T) -> T {
    let before = NODES.with(Cell::get);
    let out = check();
    NODES.with(|c| c.set(before));
    out
}

/// The layout made the fragment of a box (`LayoutCx::make_box`), or it asked for the intrinsic widths of a box
/// (`LayoutCx::intrinsic`).
#[inline]
pub(crate) fn layout_box() {
    BOXES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The layout computed the intrinsic widths of a box: no result of this pass or of a pass before it was there
/// (`LayoutCx::intrinsic_in`).
#[inline]
pub(crate) fn intrinsic() {
    INTRINSICS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The inline layout built a line box (`layout::inline::build_line`).
#[inline]
pub(crate) fn line() {
    LINES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The layout of a full document started (`layout::layout_document`).
#[inline]
pub(crate) fn layout() {
    LAYOUTS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The cascade computes the style of an element.
#[inline]
pub(crate) fn style() {
    STYLES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// A loop of Rust code over data of a script did `n` units of work: the messages that a queue reads, the bytes
/// that a search compares, the units of work of a draw on a canvas (`canvas::paint::Work`), or the steps of the
/// styles and of the drawings of SVG (`svg::inline::Store`).
#[inline]
pub(crate) fn items(n: u64) {
    ITEMS.with(|c| c.set(c.get().wrapping_add(n)));
}

/// A task of a worker used `n` steps of the engine (`worker_task.rs`).
#[inline]
pub(crate) fn worker_step(n: u64) {
    WORKER_STEPS.with(|c| c.set(c.get().wrapping_add(n)));
}

/// The page tested which element is at a point (`page::Core::hit_path`).
#[inline]
pub(crate) fn hit() {
    HITS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The page put the bindings into the realm of a document (`js::install`).
#[inline]
pub(crate) fn install() {
    INSTALLS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The page parsed the text of a style sheet of a document (`Core::parse_sheet`).
#[inline]
pub(crate) fn sheet() {
    SHEETS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The page walked the fragment tree for the paint metrics (`metrics::Search`).
#[inline]
pub(crate) fn search() {
    SEARCHES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The number of reads of a node of a DOM tree on this thread.
pub fn nodes() -> u64 {
    NODES.with(Cell::get)
}

/// The number of intrinsic widths that the layout computed on this thread (`intrinsic`).
pub fn intrinsics() -> u64 {
    INTRINSICS.with(Cell::get)
}

/// The number of fragments of boxes that the layout made on this thread, plus the number of its questions for
/// the intrinsic widths of a box.
pub fn boxes() -> u64 {
    BOXES.with(Cell::get)
}

/// The number of line boxes that the inline layout built on this thread, also for an intrinsic width.
pub fn lines() -> u64 {
    LINES.with(Cell::get)
}

/// The number of layouts of full documents on this thread.
pub fn layouts() -> u64 {
    LAYOUTS.with(Cell::get)
}

/// The number of the styles of elements that the cascade computed on this thread.
pub fn styles() -> u64 {
    STYLES.with(Cell::get)
}

/// The number of tests on this thread that found the element at a point (`hit`).
pub fn hits() -> u64 {
    HITS.with(Cell::get)
}

/// The number of times on this thread that the page put the bindings into the realm of a document (`install`).
pub fn installs() -> u64 {
    INSTALLS.with(Cell::get)
}

/// The number of style sheets of documents that the page parsed on this thread (`sheet`).
pub fn sheets() -> u64 {
    SHEETS.with(Cell::get)
}

/// The number of walks of the fragment tree for the paint metrics on this thread (`search`).
pub fn searches() -> u64 {
    SEARCHES.with(Cell::get)
}

/// The units of work of the loops that call `items` on this thread.
pub fn items_done() -> u64 {
    ITEMS.with(Cell::get)
}

/// The steps of the engine that the tasks of workers used on this thread.
pub fn worker_steps() -> u64 {
    WORKER_STEPS.with(Cell::get)
}
