//! The count of the bytes that one pass of the style or of the layout holds (docs/browser-design.md, section 9,
//! "The layout limit").
//!
//! A script controls how many boxes a document has, and one node of the DOM tree gives more bytes of style and
//! of layout than it has bytes in the heap. The page starts the meter before a pass and stops it after the
//! pass. The cascade adds the bytes of each computed style that it makes. Each box and each fragment adds its
//! bytes when the pass makes it and subtracts them when the pass drops it. If the pass holds more than its
//! limit, `over` is true from then on: the cascade makes no more styles, the tree builder makes no more boxes,
//! and `layout_box` makes empty fragments, so the pass ends quickly with little more memory.
//!
//! The meter is a value of the thread, as the stack limit is (`crate::guard`): the functions that make a box
//! or a fragment are many, and a pass has no value that all of them get. One thread runs one pass at a time.
//! Outside of a pass the functions do nothing.

use std::cell::Cell;

/// The estimate for one block of the system allocator.
pub(crate) const BLOCK: usize = 16;

/// The bytes of one computed style.
pub(crate) const STYLE: usize = std::mem::size_of::<crate::style::ComputedStyle>() + BLOCK;

#[derive(Clone, Copy)]
struct State {
    active: bool,
    held: usize,
    limit: usize,
    over: bool,
    /// The bytes of text that the substitution of `var()` made or gave to a parser.
    text: usize,
    /// The bytes by which the styles that took the place of a style are larger than the old styles, and by which
    /// they are smaller (`replace`).
    more: usize,
    less: usize,
}

/// The largest number of bytes of text that the substitution of `var()` makes in one pass, and the size of a text that
/// each pass can always make. The time of a pass is in proportion to the first number, and a page with small values has
/// no limit.
const PASS_TEXT: usize = 256 << 20;
const SMALL_TEXT: usize = 1024;

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State { active: false, held: 0, limit: 0, over: false, text: 0, more: 0, less: 0 }) };
}

/// Starts the count of a pass that can hold `limit` bytes.
pub(crate) fn begin(limit: usize) {
    STATE.with(|s| s.set(State { active: true, held: 0, limit, over: false, text: 0, more: 0, less: 0 }));
}

/// Stops the count. Returns the number of bytes that the results of the pass hold, and true if the pass held
/// more than its limit at some time.
pub(crate) fn end() -> (usize, bool) {
    STATE.with(|s| {
        let state = s.get();
        s.set(State { active: false, held: 0, limit: 0, over: false, text: 0, more: 0, less: 0 });
        (state.held, state.over)
    })
}

/// Runs a pass in a pass, or a pass outside of the passes of the page: the cascade of an SVG file. The count around it
/// goes on after it. Returns the result, the bytes that the result holds, and true if it held more than `limit`.
pub(crate) fn within<T>(limit: usize, f: impl FnOnce() -> T) -> (T, usize, bool) {
    let around = STATE.with(Cell::get);
    begin(limit);
    let out = f();
    let (bytes, over) = end();
    STATE.with(|s| s.set(around));
    (out, bytes, over)
}

/// A value with `bytes` bytes exists now.
#[inline]
pub(crate) fn add(bytes: usize) {
    STATE.with(|s| {
        let mut state = s.get();
        if state.active {
            state.held = state.held.saturating_add(bytes);
            state.over |= state.held > state.limit;
            s.set(state);
        }
    });
}

/// A value with `bytes` bytes went away.
#[inline]
pub(crate) fn sub(bytes: usize) {
    STATE.with(|s| {
        let mut state = s.get();
        if state.active {
            state.held = state.held.saturating_sub(bytes);
            s.set(state);
        }
    });
}

/// A style with `new` bytes took the place of a style with `old` bytes in a pass of the cascade for a part of the
/// document. The difference is not in the result of `end`: the page counts it when it knows that no layout pass follows
/// (`Core::count_patches`), and a layout pass counts each style again. Here the difference only stops a pass that makes
/// the styles larger than its limit.
#[inline]
pub(crate) fn replace(old: usize, new: usize) {
    STATE.with(|s| {
        let mut state = s.get();
        if state.active {
            state.more = state.more.saturating_add(new.saturating_sub(old));
            state.less = state.less.saturating_add(old.saturating_sub(new));
            state.over |= state.held.saturating_add(state.more) > state.limit.saturating_add(state.less);
            s.set(state);
        }
    });
}

/// The bytes that the pass holds now.
pub(crate) fn held() -> usize {
    STATE.with(|s| s.get().held)
}

/// True if the pass held more than its limit at some time. The result of such a pass is not used.
#[inline]
pub(crate) fn over() -> bool {
    STATE.with(|s| s.get().over)
}

/// The substitution of `var()` made `bytes` bytes of text, or a parser reads them.
pub(crate) fn text(bytes: usize) {
    crate::work::items(bytes as u64);
    crate::css::select::use_steps(bytes as u64);
    STATE.with(|s| {
        let mut state = s.get();
        if state.active {
            state.text = state.text.saturating_add(bytes);
            s.set(state);
        }
    });
}

/// The largest size of the next text of the substitution of `var()`. A larger text has no value.
pub(crate) fn text_room() -> usize {
    let out = !crate::css::select::use_steps(0);
    STATE.with(|s| if out || s.get().text > PASS_TEXT || s.get().over { SMALL_TEXT } else { usize::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_counts_what_exists_and_keeps_the_fact_that_it_was_over() {
        // Outside of a pass the count does nothing.
        add(100);
        assert!(!over());
        begin(1000);
        add(600);
        sub(200);
        add(600);
        assert!(!over());
        add(1);
        assert!(over());
        sub(900);
        assert_eq!(end(), (101, true));
        // A style that takes the place of a style counts for the limit only, with the difference of the two.
        begin(1000);
        add(500);
        replace(100, 500);
        assert!(!over());
        replace(300, 100);
        replace(100, 500);
        assert!(!over());
        replace(100, 500);
        assert_eq!(end(), (500, true));
        // The fact goes away with the next pass.
        begin(10);
        assert_eq!(end(), (0, false));
        assert!(!over());
    }
}
