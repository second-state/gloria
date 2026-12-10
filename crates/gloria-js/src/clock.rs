//! The host interfaces for time: the clock and the time zone data.
//!
//! The engine has the algorithms. It has no time zone rules. The host supplies them (docs/design.md, section 6).
//! Without a clock from the host, the engine reads the system clock and the system time zone is `UTC`.
//! Without time zone data from the host, a named time zone reports "not implemented".

use std::collections::HashMap;

/// The clock of the host.
pub trait Clock {
    /// The time now: the number of nanoseconds since 1970-01-01T00:00Z.
    fn now(&self) -> i128;
    /// The identifier of the system time zone: a name (`Europe/Vienna`), `UTC`, or an offset (`+01:00`).
    fn time_zone(&self) -> String;
}

/// The clock that the engine uses when the host gives none: the system clock, and the time zone `UTC`.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i128 {
        match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        }
    }
    fn time_zone(&self) -> String {
        "UTC".into()
    }
}

/// One time zone identifier of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeZoneName {
    /// The identifier, with the correct case: `Asia/Calcutta`.
    pub name: String,
    /// The primary identifier of the same time zone: `Asia/Kolkata`. For a primary identifier, this is equal to `name`.
    pub primary: String,
}

/// The time zone data of the host. All times are seconds since 1970-01-01T00:00Z.
/// `id` is always the `name` of an item of `identifiers`.
pub trait TimeZoneData {
    /// All identifiers that the host has rules for.
    fn identifiers(&self) -> Vec<TimeZoneName>;
    /// The UTC offset of the time zone at an instant, in seconds. `None` if the host has no rules for `id`.
    fn offset(&self, id: &str, epoch_seconds: i64) -> Option<i32>;
    /// The first instant after `epoch_seconds` at which the rules of the time zone change. `None` if there is none.
    fn next_transition(&self, id: &str, epoch_seconds: i64) -> Option<i64>;
    /// The last instant before `epoch_seconds` at which the rules of the time zone change. `None` if there is none.
    fn previous_transition(&self, id: &str, epoch_seconds: i64) -> Option<i64>;
}

/// The result of a search for a time zone name.
pub enum Lookup {
    /// The host gave no time zone data.
    NoData,
    /// The host has no time zone with this name.
    Unknown,
    /// The index of the name. `Zones::name` gives the name with the correct case.
    Found(u32),
}

/// The state of the engine for time: the clock, the time zone data, and the list of names from the host.
pub struct Zones {
    pub clock: Box<dyn Clock>,
    data: Option<Box<dyn TimeZoneData>>,
    /// The identifiers of the host. The engine reads them at the first use of a named time zone.
    names: Vec<TimeZoneName>,
    /// The index in `names` of each name in lower case.
    index: HashMap<String, u32>,
    loaded: bool,
}

impl Default for Zones {
    fn default() -> Zones {
        Zones { clock: Box::new(SystemClock), data: None, names: Vec::new(), index: HashMap::new(), loaded: false }
    }
}

/// The identifiers that ECMA-402 gives the primary identifier `UTC`.
fn is_utc_name(name: &str) -> bool {
    matches!(name, "UTC" | "Etc/UTC" | "Etc/GMT" | "GMT")
}

impl Zones {
    /// Set the time zone data. Call this before a script makes a named time zone.
    pub fn set_data(&mut self, data: Box<dyn TimeZoneData>) {
        self.data = Some(data);
        self.names.clear();
        self.index.clear();
        self.loaded = false;
    }

    pub fn has_data(&self) -> bool {
        self.data.is_some()
    }

    fn load(&mut self) {
        let Some(data) = &self.data else { return };
        self.loaded = true;
        self.names = data.identifiers();
        self.index = self.names.iter().enumerate().map(|(i, n)| (n.name.to_ascii_lowercase(), i as u32)).collect();
        // Follow a link to a link, and give all names of UTC the same primary identifier.
        for i in 0..self.names.len() {
            let mut primary = self.names[i].primary.clone();
            for _ in 0..4 {
                match self.index.get(&primary.to_ascii_lowercase()) {
                    Some(&j) if self.names[j as usize].primary != primary => primary = self.names[j as usize].primary.clone(),
                    _ => break,
                }
            }
            self.names[i].primary = if is_utc_name(&primary) { "UTC".into() } else { primary };
        }
    }

    /// Find a time zone name. The case of the letters has no effect.
    pub fn lookup(&mut self, id: &str) -> Lookup {
        if self.data.is_none() {
            return Lookup::NoData;
        }
        if !self.loaded {
            self.load();
        }
        match self.index.get(&id.to_ascii_lowercase()) {
            Some(&i) => Lookup::Found(i),
            None => Lookup::Unknown,
        }
    }

    /// All identifiers of the host. The list is empty when the host gave no time zone data.
    pub fn names(&mut self) -> &[TimeZoneName] {
        if self.data.is_some() && !self.loaded {
            self.load();
        }
        &self.names
    }

    pub fn name(&self, i: u32) -> &str {
        &self.names[i as usize].name
    }

    pub fn primary(&self, i: u32) -> &str {
        &self.names[i as usize].primary
    }

    /// The UTC offset in seconds of the time zone with the index `i`.
    pub fn offset(&self, i: u32, epoch_seconds: i64) -> i64 {
        let data = self.data.as_ref().expect("a named time zone needs time zone data");
        data.offset(self.name(i), epoch_seconds).unwrap_or(0) as i64
    }

    /// The nearest instant in the direction at which the UTC offset changes. A change of the rules that keeps the
    /// offset is not a transition. The search stops at `limit`.
    pub fn transition(&self, i: u32, epoch_seconds: i64, next: bool, limit: i64) -> Option<i64> {
        let data = self.data.as_ref().expect("a named time zone needs time zone data");
        let name = self.name(i);
        let mut at = epoch_seconds;
        // The number of steps has a limit, thus incorrect data from the host cannot stop the engine.
        for _ in 0..100_000 {
            let t = if next { data.next_transition(name, at)? } else { data.previous_transition(name, at)? };
            if (next && (t <= at || t > limit)) || (!next && (t >= at || t < limit)) {
                return None;
            }
            if data.offset(name, t) != data.offset(name, t - 1) {
                return Some(t);
            }
            at = t;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    struct FixedClock;

    impl Clock for FixedClock {
        fn now(&self) -> i128 {
            1_000_000_000_123_456_789
        }
        fn time_zone(&self) -> String {
            "+05:30".into()
        }
    }

    #[test]
    fn the_engine_reads_the_clock_of_the_host() {
        let mut e = Engine::new();
        e.set_clock(Box::new(FixedClock));
        assert_eq!(e.eval_script("Date.now()").unwrap(), "1000000000123");
        assert_eq!(e.eval_script("String(Temporal.Now.instant().epochNanoseconds)").unwrap(), "1000000000123456789");
        assert_eq!(e.eval_script("Temporal.Now.timeZoneId()").unwrap(), "+05:30");
        assert_eq!(e.eval_script("Temporal.Now.plainDateTimeISO().toString()").unwrap(), "2001-09-09T07:16:40.123456789");
    }

    #[test]
    fn the_default_time_zone_is_utc() {
        let mut e = Engine::new();
        assert_eq!(e.eval_script("Temporal.Now.timeZoneId()").unwrap(), "UTC");
    }
}
