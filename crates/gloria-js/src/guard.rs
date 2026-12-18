//! The stack guard: a limit for the stack of the thread, as an address.
//!
//! A recursive function calls `stack_low` at its entry. When the result is true, the function does not go deeper:
//! it gives the error or the result that its interface defines for input that is too deep.
//!
//! The limit belongs to the thread, not to an engine, because the stack belongs to the thread. The host states
//! the stack of its thread with `set_stack_budget`. Without that call, the guard takes `DEFAULT_STACK_BUDGET`
//! below the first check on the thread.
//!
//! The code is safe Rust: the address of a local variable is a number, and the guard only compares numbers.
//! The guard assumes that the stack grows to lower addresses. That is true on all platforms that Rust supports.

use std::cell::Cell;

/// The stack budget of a thread whose host did not call `set_stack_budget`. It is safe on a thread with a stack
/// of 1 MB or more: the main thread of each usual operating system, and a thread that Rust starts (2 MB).
/// A host with a smaller stack must state its stack.
/// A debug build has frames that are approximately eight times as large, so its default is for a thread that
/// Rust starts (2 MB): the scripts of the page must compile in the tests.
pub const DEFAULT_STACK_BUDGET: usize = if cfg!(debug_assertions) { 1536 << 10 } else { 512 << 10 };

/// The part of the budget that stays free when `stack_low` becomes true. It is for the code that runs between
/// two checks: the functions that do not recurse, one step of each recursive function, and the functions of the host.
/// The probe (`scripts/stack-probe.sh`) passes with a reserve of 16 KB and fails with 8 KB in a release build
/// for AArch64. A debug build passes with 24 KB and fails with 16 KB. `docs/js-engine-design.md` has the numbers.
/// A debug build has larger frames: its reserve is four times as large.
pub const STACK_RESERVE: usize = if cfg!(debug_assertions) { 192 << 10 } else { 48 << 10 };

/// No limit is recorded for the thread.
const UNSET: usize = usize::MAX;

thread_local! {
    /// The lowest address that a check accepts.
    static LIMIT: Cell<usize> = const { Cell::new(UNSET) };
    /// The bytes between the limit and the caller of `set_stack_budget`.
    static ROOM: Cell<usize> = const { Cell::new(0) };
}

/// The address of the top of the stack, approximately.
#[inline(always)]
pub fn stack_pos() -> usize {
    let x = 0u8;
    std::hint::black_box(&x) as *const u8 as usize
}

/// State the stack of the calling thread: `bytes` are free below the caller of this function.
/// The guard keeps `STACK_RESERVE` of them free. Call it again when the statement changes, for example on
/// a different thread: each thread has its own limit.
pub fn set_stack_budget(bytes: usize) {
    let room = bytes.saturating_sub(STACK_RESERVE);
    let limit = stack_pos().saturating_sub(room);
    LIMIT.with(|l| l.set(limit.clamp(1, UNSET - 1)));
    ROOM.with(|r| r.set(room));
}

/// Runs `f` with a limit at a fixed distance below the caller of this function: seven eighths of the room that the
/// budget gives. Thus a check in `f` becomes true at the same depth in `f` for each caller that has this distance
/// free, and the result of `f` does not depend on the frames above it. The other eighth is for these frames: a
/// script that calls `f` through a native function has its frames above `f`, and a host that calls `f` has fewer.
/// The limit only goes up, so `f` never gets more stack than before. A call in `f` keeps the limit of the outer call.
pub fn fixed_depth<R>(f: impl FnOnce() -> R) -> R {
    /// Puts the old limit back, also when `f` panics.
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMIT.with(|l| l.set(self.0));
        }
    }
    if LIMIT.with(|l| l.get()) == UNSET {
        set_stack_budget(DEFAULT_STACK_BUDGET);
    }
    let old = LIMIT.with(|l| l.get());
    let span = ROOM.with(|r| r.get()) / 8 * 7;
    LIMIT.with(|l| l.set(old.max(stack_pos().saturating_sub(span))));
    let _restore = Restore(old);
    f()
}

/// Less than the reserve is free: the caller must not go deeper.
#[inline(always)]
pub fn stack_low() -> bool {
    stack_pos() < LIMIT.with(|l| l.get()) && low_slow()
}

#[cold]
#[inline(never)]
fn low_slow() -> bool {
    if LIMIT.with(|l| l.get()) == UNSET {
        set_stack_budget(DEFAULT_STACK_BUDGET);
        return stack_low();
    }
    true
}

/// The bytes of stack that are free above the limit. The reserve is not included.
pub fn stack_remaining() -> usize {
    if LIMIT.with(|l| l.get()) == UNSET {
        set_stack_budget(DEFAULT_STACK_BUDGET);
    }
    stack_pos().saturating_sub(LIMIT.with(|l| l.get()))
}
