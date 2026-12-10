//! The storage of a SharedArrayBuffer, and the waiter list of `Atomics.wait`, `Atomics.waitAsync`, and `Atomics.notify`.
//!
//! Each engine has its own heap, and a heap stays on one thread. The only data that two engines share is a
//! `SharedBlock`. All its data is behind a mutex. Thus the module needs no `unsafe`.
//!
//! Lock order: `waiters` first, then `bytes`. No code holds the lock of a `Signal` together with one of these.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lock a mutex. A panic on another thread does not make the data invalid, because each critical section is small.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The bytes of one SharedArrayBuffer. Each engine that has the buffer holds one `Arc` to the block.
#[derive(Default)]
pub struct SharedBlock {
    /// The bytes. The length only grows. Thus a bounds check stays valid after the lock is released.
    pub bytes: Mutex<Vec<u8>>,
    /// The agents that wait on an element of this block, in the sequence in which they started to wait.
    waiters: Mutex<VecDeque<Arc<Waiter>>>,
}

/// The object on which the thread of one engine sleeps.
#[derive(Default)]
pub struct Signal {
    lock: Mutex<()>,
    cv: Condvar,
    /// The host sets this to stop the engine. A wait that sees it ends immediately.
    pub cancelled: AtomicBool,
}

impl Signal {
    /// Wake the thread that sleeps on this signal.
    pub fn wake(&self) {
        let _guard = lock(&self.lock);
        self.cv.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Sleep until `ready` is true, the engine is cancelled, or the time is `deadline`. The result is the last value of `ready`.
    /// A thread that changes the result of `ready` must call `wake` after the change.
    pub fn wait_until(&self, deadline: Option<Instant>, mut ready: impl FnMut() -> bool) -> bool {
        let mut guard = lock(&self.lock);
        loop {
            if ready() {
                return true;
            }
            if self.is_cancelled() {
                return false;
            }
            let timeout = match deadline {
                Some(d) => match d.checked_duration_since(Instant::now()) {
                    Some(left) if !left.is_zero() => left,
                    _ => return false,
                },
                // A thread wakes each hour to check `ready` again. This is only a safety measure.
                None => Duration::from_secs(3600),
            };
            guard = self.cv.wait_timeout(guard, timeout).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// One entry of a waiter list.
pub struct Waiter {
    /// The position of the element in the block, in bytes.
    index: usize,
    /// 0 while the agent waits. `notify` writes the sequence number of the notification.
    notified: AtomicU64,
    signal: Arc<Signal>,
}

impl Waiter {
    /// The sequence number of the notification. `None` while the agent waits.
    pub fn notified(&self) -> Option<u64> {
        match self.notified.load(Ordering::SeqCst) {
            0 => None,
            n => Some(n),
        }
    }
}

/// The source of the sequence numbers of notifications. An engine uses them to settle promises in the sequence of the notifications.
static NOTIFY_SEQ: AtomicU64 = AtomicU64::new(1);

impl SharedBlock {
    pub fn new(bytes: Vec<u8>) -> Arc<SharedBlock> {
        Arc::new(SharedBlock { bytes: Mutex::new(bytes), waiters: Mutex::default() })
    }

    /// Add a waiter for the element at `index` if `still_equal` is true. The check and the insertion are one
    /// critical section of the waiter list. Thus no notification can come between them.
    pub fn add_waiter(&self, index: usize, signal: &Arc<Signal>, still_equal: impl FnOnce(&[u8]) -> bool) -> Option<Arc<Waiter>> {
        let mut waiters = lock(&self.waiters);
        if !still_equal(&lock(&self.bytes)) {
            return None;
        }
        let w = Arc::new(Waiter { index, notified: AtomicU64::new(0), signal: signal.clone() });
        waiters.push_back(w.clone());
        Some(w)
    }

    /// Remove a waiter after its timeout. The result is false if a notification removed it first.
    pub fn remove_waiter(&self, w: &Arc<Waiter>) -> bool {
        let mut waiters = lock(&self.waiters);
        if w.notified().is_some() {
            return false;
        }
        waiters.retain(|x| !Arc::ptr_eq(x, w));
        true
    }

    /// Wake at most `count` waiters of the element at `index`, the oldest first. The result is the number of waiters.
    pub fn notify(&self, index: usize, count: u64) -> u64 {
        let mut woken = Vec::new();
        {
            let mut waiters = lock(&self.waiters);
            let mut i = 0;
            while i < waiters.len() && (woken.len() as u64) < count {
                if waiters[i].index == index {
                    let w = waiters.remove(i).expect("the index is in range");
                    w.notified.store(NOTIFY_SEQ.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
                    woken.push(w);
                } else {
                    i += 1;
                }
            }
        }
        for w in &woken {
            w.signal.wake();
        }
        woken.len() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_wakes_the_oldest_waiters_of_one_index() {
        let block = SharedBlock::new(vec![0; 16]);
        let signal = Arc::new(Signal::default());
        let a = block.add_waiter(0, &signal, |_| true).unwrap();
        let b = block.add_waiter(4, &signal, |_| true).unwrap();
        let c = block.add_waiter(0, &signal, |_| true).unwrap();
        assert!(block.add_waiter(0, &signal, |_| false).is_none());
        assert_eq!(block.notify(0, 1), 1);
        assert!(a.notified().is_some() && b.notified().is_none() && c.notified().is_none());
        assert!(!block.remove_waiter(&a));
        assert!(block.remove_waiter(&c));
        assert_eq!(block.notify(0, u64::MAX), 0);
        assert_eq!(block.notify(4, u64::MAX), 1);
    }

    #[test]
    fn a_notification_from_a_second_thread_ends_a_wait() {
        let block = SharedBlock::new(vec![0; 4]);
        let signal = Arc::new(Signal::default());
        let w = block.add_waiter(0, &signal, |_| true).unwrap();
        let other = block.clone();
        let t = std::thread::spawn(move || other.notify(0, 1));
        assert!(signal.wait_until(None, || w.notified().is_some()));
        assert_eq!(t.join().unwrap(), 1);
    }

    #[test]
    fn a_wait_ends_at_its_deadline() {
        let signal = Signal::default();
        let start = Instant::now();
        assert!(!signal.wait_until(Some(start + Duration::from_millis(20)), || false));
        assert!(start.elapsed() >= Duration::from_millis(20));
    }
}
