//! The steps that an operation of a database can use.
//!
//! The work of an operation counts as steps of its task (`Vm::tick`), but the operation runs in `State`, which has no
//! VM. The bindings give it the steps that the task has left. An operation that needs more stops with `OVER`, and the
//! bindings then end the task, so the transaction aborts (`js::idb::with_fuel`).

use super::store::Failure;
use std::cell::Cell;

/// The failure of an operation that has no more steps. No script sees it: the task ends.
pub(crate) const OVER: Failure = "AbortError";

/// The bytes of a text that one step reads. The read looks at each byte, so a step has fewer bytes than a step that
/// copies bytes (`js::BYTES_PER_STEP`).
const BYTES_PER_STEP: u64 = 16;

pub(crate) struct Fuel {
    /// In bytes, so that many short reads count too.
    left: Cell<u64>,
    all: u64,
    empty: Cell<bool>,
}

impl Fuel {
    pub(crate) fn new(steps: u64) -> Fuel {
        let all = steps.saturating_mul(BYTES_PER_STEP);
        Fuel { left: Cell::new(all), all, empty: Cell::new(false) }
    }

    /// Counts a read of `n` bytes of a text.
    pub(crate) fn bytes(&self, n: usize) -> Result<(), Failure> {
        match self.left.get().checked_sub(n as u64) {
            Some(left) => {
                self.left.set(left);
                Ok(())
            }
            None => {
                self.left.set(0);
                self.empty.set(true);
                Err(OVER)
            }
        }
    }

    pub(crate) fn steps(&self, n: usize) -> Result<(), Failure> {
        self.bytes(n.saturating_mul(BYTES_PER_STEP as usize))
    }

    /// True if an operation needed more steps than there were.
    pub(crate) fn is_empty(&self) -> bool {
        self.empty.get()
    }

    /// The steps that the operations used.
    pub(crate) fn used(&self) -> u64 {
        (self.all - self.left.get()).div_ceil(BYTES_PER_STEP)
    }
}
