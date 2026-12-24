//! A limit for one kind of memory that the scripts of a page control.
//!
//! A page has five budgets: the memory of the canvases (`Page::set_canvas_limit`), the messages that wait
//! (`Page::set_message_limit`; also the bodies of requests that the host did not send), the Blob objects with the
//! `blob:` URLs and the data of the `FontFace` objects (`Page::set_blob_limit`), the states of the session history (`Page::set_history_limit`),
//! and the images (`Page::set_image_limit`).
//! Each thing that holds bytes owns a `Charge`. The bytes go back to the budget when the `Charge` drops, so the
//! number of a budget is always the sum of the things that exist.

use std::cell::Cell;
use std::rc::Rc;

/// The largest number of bytes of all messages of a page that wait, if the host sets no other number
/// (`Page::set_message_limit`). The number is two times the limit of one receiver (`worker::MAX_QUEUE_BYTES`).
pub const DEFAULT_MESSAGE_BYTES: usize = 128 << 20;

/// The largest number of bytes of the Blob objects and of the `blob:` URLs of a page, if the host sets no other
/// number (`Page::set_blob_limit`).
pub const DEFAULT_BLOB_BYTES: usize = 256 << 20;

/// The largest number of bytes of the states of the session history of a page, if the host sets no other number
/// (`Page::set_history_limit`). One state has at most 16 MiB (`navigate::MAX_STATE_BYTES`), and a
/// `replaceState` holds the old state and the new state until the page does the action after the task. Thus the
/// default has room for two states of the largest size. Usual pages keep states of a few KiB. The session history
/// has its own budget because its entries stay when the page navigates: the states of an earlier site must not
/// take the memory of the messages and of the requests of the next site.
pub const DEFAULT_HISTORY_BYTES: usize = 32 << 20;

/// The largest number of bytes of the results of the layout of the documents of a page, if the host sets no
/// other number (`Page::set_layout_limit`).
pub const DEFAULT_LAYOUT_BYTES: usize = 256 << 20;

/// The largest number of bytes of the images of a page, if the host sets no other number (`Page::set_image_limit`).
/// The saved pages of the acceptance run need at most 162 MiB: one picture of 40 Mi pixels while its decoder works.
pub const DEFAULT_IMAGE_BYTES: usize = 256 << 20;

/// The memory of one kind of one page: the bytes that the page holds now, and the limit.
///
/// A document whose origin is not the origin of the document of the page is a foreign document. All foreign
/// documents and their workers together hold at most one half of the limit. Thus a frame of another origin
/// cannot take the memory that the page needs.
pub struct Budget {
    held: Cell<usize>,
    /// The part of `held` that the foreign documents hold.
    foreign: Cell<usize>,
    limit: Cell<usize>,
    /// The largest limit that a host can set.
    max: usize,
    /// The largest value of `held` since the start.
    peak: Cell<usize>,
}

/// A budget without room until the first `set_limit`.
impl Default for Budget {
    fn default() -> Budget {
        Budget::new(0, usize::MAX)
    }
}

impl Budget {
    /// A budget with the limit `limit`. A host can set a limit of at most `max`.
    pub fn new(limit: usize, max: usize) -> Budget {
        Budget { held: Cell::new(0), foreign: Cell::new(0), limit: Cell::new(limit.min(max)), max, peak: Cell::new(0) }
    }

    /// The number of bytes that the page holds now.
    pub fn get(&self) -> usize {
        self.held.get()
    }

    /// The largest number of bytes that the page held at one time. A host reads it to select a limit.
    pub fn peak(&self) -> usize {
        self.peak.get()
    }

    /// The number of bytes that the foreign documents hold now.
    pub fn foreign(&self) -> usize {
        self.foreign.get()
    }

    /// The limit in bytes.
    pub fn limit(&self) -> usize {
        self.limit.get()
    }

    /// The limit in bytes for the foreign documents: one half of the limit.
    pub fn foreign_limit(&self) -> usize {
        self.limit.get() / 2
    }

    /// The number of bytes that a document can take now. `foreign` is true for a foreign document.
    pub fn room(&self, foreign: bool) -> usize {
        let room = self.limit().saturating_sub(self.get());
        if foreign {
            room.min(self.foreign_limit().saturating_sub(self.foreign()))
        } else {
            room
        }
    }

    /// True if the page holds more than the limit, or, for a foreign document, if the foreign documents hold more
    /// than their part.
    pub(crate) fn is_over(&self, foreign: bool) -> bool {
        self.get() > self.limit() || (foreign && self.foreign() > self.foreign_limit())
    }

    /// Counts `bytes` that exist now, without a check of the limit (`crate::count::Counter`).
    pub(crate) fn grow(&self, bytes: usize, foreign: bool) {
        if foreign {
            self.foreign.set(self.foreign().saturating_add(bytes));
        }
        self.held.set(self.get().saturating_add(bytes));
        // The allocation that goes above the limit ends its pass, and the page frees what the pass made: the peak
        // is the largest count that the page kept.
        if !self.is_over(foreign) {
            self.peak.set(self.peak.get().max(self.get()));
        }
    }

    /// Takes `bytes` out of the count.
    pub(crate) fn shrink(&self, bytes: usize, foreign: bool) {
        if foreign {
            self.foreign.set(self.foreign().saturating_sub(bytes));
        }
        self.held.set(self.get().saturating_sub(bytes));
    }

    /// The limit and the peak, for `restore`. The budget has its largest limit until then.
    pub(crate) fn suspend(&self) -> (usize, usize) {
        let state = (self.limit(), self.peak());
        self.limit.set(self.max);
        state
    }

    pub(crate) fn restore(&self, state: (usize, usize)) {
        self.limit.set(state.0);
        self.peak.set(state.1);
    }

    /// Sets the limit. It is at most the largest limit of the budget. Memory that the page holds already stays.
    pub fn set_limit(&self, bytes: usize) {
        self.limit.set(bytes.min(self.max));
    }
}

/// A part of a budget. The part goes back when the value drops.
pub struct Charge {
    held: Rc<Budget>,
    bytes: usize,
    foreign: bool,
}

impl std::fmt::Debug for Charge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Charge({})", self.bytes)
    }
}

impl Charge {
    /// Takes `bytes` from a budget. `foreign` is true for a foreign document: its bytes must also fit in the
    /// part of the foreign documents. `None`: the page has no memory for the bytes.
    pub fn take(held: &Rc<Budget>, bytes: usize, foreign: bool) -> Option<Charge> {
        if held.get().saturating_add(bytes) > held.limit() {
            return None;
        }
        if foreign && held.foreign().saturating_add(bytes) > held.foreign_limit() {
            return None;
        }
        Some(Charge::force(held, bytes, foreign))
    }

    /// Counts `bytes` in a budget without a check of the limit. This is for bytes that the page holds already
    /// in another place, and that it cannot refuse.
    pub fn force(held: &Rc<Budget>, bytes: usize, foreign: bool) -> Charge {
        if foreign {
            held.foreign.set(held.foreign().saturating_add(bytes));
        }
        held.held.set(held.get().saturating_add(bytes));
        held.peak.set(held.peak.get().max(held.get()));
        Charge { held: held.clone(), bytes, foreign }
    }
}

impl Charge {
    /// The number of bytes of the part.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// True if the part belongs to a foreign document.
    pub fn foreign(&self) -> bool {
        self.foreign
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.held.held.set(self.held.get().saturating_sub(self.bytes));
        if self.foreign {
            self.held.foreign.set(self.held.foreign().saturating_sub(self.bytes));
        }
    }
}

/// True if a budget holds more than the number `over`. The number then grows by one part of the limit, so the
/// answer comes again only after the memory grew by one more part.
///
/// The collector counts objects, and one object can own many bytes of a budget. The bindings ask the collector to
/// run when this function says true. Without the request, the objects that a script dropped keep their bytes.
pub(crate) fn much_memory(held: usize, limit: usize, over: &mut usize) -> bool {
    let step = limit / 8;
    if held + step < *over {
        // A collection freed memory.
        *over = (held + step).max(limit / 2);
    }
    if held > *over {
        *over = held + step;
        return true;
    }
    false
}
