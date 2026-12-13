//! The times that a script reads (docs/browser-design.md, section 9, "The precision of time").
//!
//! A precise clock lets a script measure how long an operation takes: a timing side channel. Each time that a
//! script reads is a step of one grid of 0.1 ms (High Resolution Time, "coarsen time", for a context that is not
//! cross-origin isolated). All documents and workers of a page use the same grid: two clocks with an offset that
//! is not a whole number of steps would give a finer clock together.
//!
//! The edges of the steps are not at fixed places. With fixed edges, a script spins until the time changes, and
//! then it counts the turns of a loop to the next edge: the count tells the place of the clock in its step, with
//! the precision of one turn. Thus the edge of each step moves by an amount from 0 to 0.1 ms, as in Chromium for a
//! context that is not cross-origin isolated. A hash of the number of the step and of a secret of the page gives
//! the amount. A script does not know the secret, so the count of turns between two edges does not tell where the
//! clock is in a step.

use crate::host::Clock;
use std::cell::Cell;
use std::rc::Rc;

/// The number of steps in one millisecond: the precision is 0.1 ms.
pub(crate) const STEPS_PER_MS: f64 = 10.0;

/// One step in nanoseconds, for the clock of the engine.
const STEP_NS: i128 = 100_000;

/// A change of the offset between the wall clock and the Clock of the host that is larger than this (1 ms) is a
/// change of the wall clock: the engine clock takes the new offset.
const WALL_JUMP_NS: i128 = 1_000_000;

/// The clock of a page for its scripts: the Clock of the host on one grid of 0.1 ms with edges that move.
#[derive(Clone)]
pub(crate) struct ScriptTime {
    host: Rc<dyn Clock>,
    /// The secret of the page, from the Entropy interface of the host.
    key: [u64; 2],
    /// The offset of the wall clock of the engines from the Clock of the host in nanoseconds, a whole number of
    /// steps. All engines of the page share it (`EngineClock`).
    wall_offset: Rc<Cell<Option<i128>>>,
}

impl ScriptTime {
    pub(crate) fn new(host: Rc<dyn Clock>, key: [u64; 2]) -> ScriptTime {
        ScriptTime { host, key, wall_offset: Rc::new(Cell::new(None)) }
    }

    /// The place of the edge of step `k` in the step: a part of a step from 0 to 1.
    fn edge(&self, k: i64) -> f64 {
        let h = mix(mix(k as u64 ^ self.key[0]) ^ self.key[1]);
        (h >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The number of the step at a time of the Clock of the host. The function does not go back when the time
    /// grows: the edge of step `k` is in step `k` of a plain grid, so the edges are in order.
    pub(crate) fn step_at(&self, ms: f64) -> i64 {
        let x = ms * STEPS_PER_MS;
        let k = x.floor();
        let n = k as i64;
        if x - k >= self.edge(n) {
            n
        } else {
            n - 1
        }
    }

    /// The time now as a script sees it, in milliseconds of the Clock of the host: a whole number of steps.
    pub(crate) fn now_ms(&self) -> f64 {
        self.step_at(self.host.now()) as f64 / STEPS_PER_MS
    }

    /// The time of the Clock of the host at which `now_ms` reaches `ms` or more. The term 1e-7 (0.1 nanoseconds)
    /// keeps the time in the step after the rounding of the division.
    pub(crate) fn wake_for(&self, ms: f64) -> f64 {
        let k = (ms * STEPS_PER_MS - 1e-6).ceil() as i64;
        (k as f64 + self.edge(k)) / STEPS_PER_MS + 1e-7
    }

    /// The wall clock of an engine on the grid of the page: the time of the step now plus the offset of the wall
    /// clock, floored to a step. `wall` is the time of the wall clock of the engine in nanoseconds.
    fn wall_ns(&self, wall: i128) -> i128 {
        let host = self.host.now();
        let raw = wall - (host * 1e6) as i128;
        let offset = match self.wall_offset.get() {
            Some(o) if raw - o > -WALL_JUMP_NS && raw - o < STEP_NS + WALL_JUMP_NS => o,
            _ => {
                let o = raw.div_euclid(STEP_NS) * STEP_NS;
                self.wall_offset.set(Some(o));
                o
            }
        };
        self.step_at(host) as i128 * STEP_NS + offset
    }
}

/// The finalizer of SplitMix64: a hash of 64 bits.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Rounds a difference of two times of the grid to a whole number of steps: a subtraction of two floating-point
/// numbers can give a small error.
pub(crate) fn whole_steps(ms: f64) -> f64 {
    (ms * STEPS_PER_MS).round() / STEPS_PER_MS
}

/// The clock that the page gives to an engine (`Date`, `Temporal.Now`): the wall clock of the host setup on the
/// grid of the page (`ScriptTime::wall_ns`). `Page` puts it in the place of the clock that the host set.
pub(crate) struct EngineClock {
    pub(crate) wall: Box<dyn gloria_js::clock::Clock>,
    pub(crate) time: ScriptTime,
}

impl gloria_js::clock::Clock for EngineClock {
    fn now(&self) -> i128 {
        self.time.wall_ns(self.wall.now())
    }
    fn time_zone(&self) -> String {
        self.wall.time_zone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Cell<f64>);

    impl Clock for Fixed {
        fn now(&self) -> f64 {
            self.0.get()
        }
    }

    /// The time does not go back, each value is a whole number of steps, and the place of each edge in its step
    /// changes from step to step.
    #[test]
    fn the_steps_are_in_order_and_the_edges_move() {
        let time = ScriptTime::new(Rc::new(Fixed(Cell::new(0.0))), [1, 2]);
        let mut last = i64::MIN;
        let mut edges = Vec::new();
        for i in 0..100_000 {
            let ms = 5_000.0 + i as f64 * 0.001;
            let k = time.step_at(ms);
            assert!(k >= last, "{ms}");
            if k != last && last != i64::MIN {
                edges.push(((ms * 1000.0).round() as i64) % 100);
            }
            last = k;
        }
        assert!(edges.len() > 900);
        let (min, max) = (edges.iter().min().unwrap(), edges.iter().max().unwrap());
        assert!(*min < 10 && *max > 90, "{min} {max}");
        // `wake_for` gives the first time of the step.
        for ms in [5.0, 5.05, 123.4] {
            let at = time.wake_for(ms);
            assert!(time.step_at(at) as f64 / STEPS_PER_MS >= ms - 1e-9);
            assert!((time.step_at(at - 1e-5) as f64) / STEPS_PER_MS < ms - 1e-9);
        }
    }
}
