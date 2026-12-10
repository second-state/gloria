//! Time zones. The engine knows `UTC` and the fixed offsets. A named time zone needs the time zone data of the host
//! (`clock.rs`). Without that data a named time zone reports "not implemented".

use super::calendar::*;
use super::parse::{is_iana_name, parse_iso, parse_offset, Format};
use super::round::{round_to_increment, Mode};
use super::{tdata, TemporalData, R};
use crate::clock::{Lookup, Zones};
use crate::interp::{JsResult, Vm};
use crate::value::Value;

const NS_PER_SECOND: i128 = 1_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeZone {
    Utc,
    /// A fixed offset in minutes.
    Offset(i32),
    /// A named time zone: the index of the name in the list of the host.
    Named(u32),
}

/// The value of the `disambiguation` option.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Disambiguation {
    Compatible,
    Earlier,
    Later,
    Reject,
}

impl TimeZone {
    /// GetOffsetNanosecondsFor.
    pub fn offset_ns(self, z: &Zones, epoch_ns: i128) -> i128 {
        match self {
            TimeZone::Utc => 0,
            TimeZone::Offset(m) => m as i128 * 60_000_000_000,
            TimeZone::Named(i) => z.offset(i, epoch_ns.div_euclid(NS_PER_SECOND) as i64) as i128 * NS_PER_SECOND,
        }
    }
    /// The time zone identifier.
    pub fn id(self, z: &Zones) -> String {
        match self {
            TimeZone::Utc => "UTC".into(),
            TimeZone::Offset(m) => offset_string(m as i128 * 60_000_000_000),
            TimeZone::Named(i) => z.name(i).into(),
        }
    }
    /// TimeZoneEquals. Two names of one time zone are equal.
    pub fn same(self, z: &Zones, other: TimeZone) -> bool {
        let primary = |tz: TimeZone| match tz {
            TimeZone::Utc => Some("UTC"),
            TimeZone::Named(i) => Some(z.primary(i)),
            TimeZone::Offset(_) => None,
        };
        self == other || (primary(self).is_some() && primary(self) == primary(other))
    }
    /// GetISODateTimeFor.
    pub fn datetime_for(self, z: &Zones, epoch_ns: i128) -> (IsoDate, Time) {
        datetime_from_epoch_ns(epoch_ns + self.offset_ns(z, epoch_ns))
    }
    /// GetPossibleEpochNanoseconds: the instants that have this date and time in the time zone, in order.
    /// There is none in a gap, and there are two in an overlap.
    pub fn possible(self, z: &Zones, date: IsoDate, time: Time) -> R<Vec<i128>> {
        if date.year.abs() > 400_000 {
            return Err("The date is outside of the supported range");
        }
        let local = utc_epoch_ns(date, time);
        let mut out = Vec::with_capacity(2);
        match self {
            TimeZone::Named(_) => {
                // The offsets one day before and one day after are the offsets on the two sides of a transition.
                let before = self.offset_ns(z, local - NS_PER_DAY);
                let after = self.offset_ns(z, local + NS_PER_DAY);
                for offset in [before.max(after), before.min(after)] {
                    let candidate = local - offset;
                    if self.offset_ns(z, candidate) == offset && !out.contains(&candidate) {
                        out.push(candidate);
                    }
                }
            }
            _ => out.push(local - self.offset_ns(z, 0)),
        }
        if out.iter().any(|ns| !valid_epoch_ns(*ns)) {
            return Err("The instant is outside of the supported range");
        }
        Ok(out)
    }
    /// DisambiguatePossibleEpochNanoseconds.
    pub fn disambiguate(self, z: &Zones, possible: &[i128], date: IsoDate, time: Time, d: Disambiguation) -> R<i128> {
        if let [one] = possible {
            return Ok(*one);
        }
        if d == Disambiguation::Reject {
            return Err("The date and time are not unique in the time zone");
        }
        if let (Some(first), Some(last)) = (possible.first(), possible.last()) {
            return Ok(if d == Disambiguation::Later { *last } else { *first });
        }
        // The time is in a gap. Move it by the length of the gap.
        let local = utc_epoch_ns(date, time);
        let gap = self.offset_ns(z, local + NS_PER_DAY) - self.offset_ns(z, local - NS_PER_DAY);
        let shifted = if d == Disambiguation::Earlier { local - gap } else { local + gap };
        let (sd, st) = datetime_from_epoch_ns(shifted);
        let p = self.possible(z, sd, st)?;
        let pick = if d == Disambiguation::Earlier { p.first() } else { p.last() };
        pick.copied().ok_or("The date and time are not in the time zone")
    }
    /// GetEpochNanosecondsFor.
    pub fn epoch_ns_for(self, z: &Zones, date: IsoDate, time: Time, d: Disambiguation) -> R<i128> {
        let possible = self.possible(z, date, time)?;
        self.disambiguate(z, &possible, date, time, d)
    }
    /// GetStartOfDay. When midnight is in a gap, the day starts at the transition.
    pub fn start_of_day(self, z: &Zones, date: IsoDate) -> R<i128> {
        let possible = self.possible(z, date, MIDNIGHT)?;
        if let Some(first) = possible.first() {
            return Ok(*first);
        }
        let day_before = utc_epoch_ns(date, MIDNIGHT) - NS_PER_DAY;
        if !valid_epoch_ns(day_before) {
            return Err("The instant is outside of the supported range");
        }
        self.transition(z, day_before, true).ok_or("The day has no start in the time zone")
    }
    /// GetNamedTimeZoneNextTransition and GetNamedTimeZonePreviousTransition. `UTC` and the offsets have no transitions.
    pub fn transition(self, z: &Zones, epoch_ns: i128, next: bool) -> Option<i128> {
        let TimeZone::Named(i) = self else { return None };
        let limit = (NS_MAX / NS_PER_SECOND) as i64;
        let t = if next {
            z.transition(i, epoch_ns.div_euclid(NS_PER_SECOND) as i64, true, limit)?
        } else {
            // The first second that is not before the instant.
            let from = -(-epoch_ns).div_euclid(NS_PER_SECOND) as i64;
            z.transition(i, from, false, -limit)?
        };
        Some(t as i128 * NS_PER_SECOND)
    }
}

/// FormatUTCOffsetNanoseconds: `+HH:MM`, with seconds and a fraction when they are not zero.
pub fn offset_string(ns: i128) -> String {
    let sign = if ns < 0 { '-' } else { '+' };
    let a = ns.abs();
    let (h, m, s, f) = (a / 3_600_000_000_000, a / 60_000_000_000 % 60, a / 1_000_000_000 % 60, (a % 1_000_000_000) as i64);
    let mut out = format!("{sign}{h:02}:{m:02}");
    if s != 0 || f != 0 {
        out.push_str(&format!(":{s:02}{}", fraction_string(f, Digits::Auto)));
    }
    out
}

/// The time zone of a time zone identifier: an offset without seconds, or a name.
pub fn from_identifier(vm: &mut Vm, id: &str) -> JsResult<TimeZone> {
    if let Some(o) = parse_offset(id, false) {
        return Ok(TimeZone::Offset((o.ns / 60_000_000_000) as i32));
    }
    if !is_iana_name(id) {
        return vm.range_err("The time zone identifier is not correct");
    }
    if id.eq_ignore_ascii_case("UTC") {
        return Ok(TimeZone::Utc);
    }
    match vm.zones.lookup(id) {
        Lookup::Found(i) => Ok(TimeZone::Named(i)),
        Lookup::Unknown => vm.range_err(&format!("The time zone {id} is not known")),
        Lookup::NoData => vm.unsupported("Temporal: a named time zone (the host gave no time zone data)"),
    }
}

/// ParseTemporalTimeZoneString, then the time zone of the result.
pub fn from_string(vm: &mut Vm, s: &str) -> JsResult<TimeZone> {
    if parse_offset(s, false).is_some() || is_iana_name(s) {
        return from_identifier(vm, s);
    }
    let formats = [Format::Zoned, Format::DateTime, Format::Instant, Format::Time, Format::MonthDay, Format::YearMonth];
    let Some(p) = parse_iso(s, &formats) else { return vm.range_err("The time zone text is not correct") };
    if let Some(tz) = p.tz {
        return from_identifier(vm, &tz);
    }
    if p.z {
        return Ok(TimeZone::Utc);
    }
    match p.offset {
        Some(o) if !o.has_seconds => Ok(TimeZone::Offset((o.ns / 60_000_000_000) as i32)),
        Some(_) => vm.range_err("The offset of a time zone cannot have seconds"),
        None => vm.range_err("The text has no time zone"),
    }
}

/// ToTemporalTimeZoneIdentifier.
pub fn to_time_zone(vm: &mut Vm, v: Value) -> JsResult<TimeZone> {
    if let Some(TemporalData::Zoned(_, tz, _)) = tdata(vm, v) {
        return Ok(tz);
    }
    let Some(s) = v.as_str() else { return vm.type_err("A time zone must be a string or a Temporal.ZonedDateTime") };
    let s = vm.heap.str_to_rust(s);
    from_string(vm, &s)
}

/// How InterpretISODateTimeOffset uses the offset of the input.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OffsetBehaviour {
    /// Use the offset together with the `offset` option.
    Option,
    /// The input has `Z`: the date and time are in UTC.
    Exact,
    /// The input has no offset.
    Wall,
}

/// The value of the `offset` option.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OffsetOption {
    Prefer,
    Use,
    Ignore,
    Reject,
}

/// InterpretISODateTimeOffset. `time` is `None` for the start of the day.
/// `match_minutes` is true for a text: then an offset that is equal after rounding to the minute also agrees.
#[allow(clippy::too_many_arguments)]
pub fn interpret_offset(
    z: &Zones,
    date: IsoDate,
    time: Option<Time>,
    behaviour: OffsetBehaviour,
    offset_ns: i128,
    tz: TimeZone,
    disambiguation: Disambiguation,
    option: OffsetOption,
    match_minutes: bool,
) -> R<i128> {
    let Some(time) = time else { return tz.start_of_day(z, date) };
    if behaviour == OffsetBehaviour::Wall || (behaviour == OffsetBehaviour::Option && option == OffsetOption::Ignore) {
        return tz.epoch_ns_for(z, date, time, disambiguation);
    }
    if behaviour == OffsetBehaviour::Exact || option == OffsetOption::Use {
        if date.year.abs() > 400_000 {
            return Err("The date is outside of the supported range");
        }
        let ns = utc_epoch_ns(date, time) - offset_ns;
        if !valid_epoch_ns(ns) {
            return Err("The instant is outside of the supported range");
        }
        return Ok(ns);
    }
    // CheckISODaysRange for the date of the wall-clock time.
    if date.year.abs() > 400_000 || date.epoch_days().abs() > 100_000_000 {
        return Err("The date is outside of the supported range");
    }
    let utc = utc_epoch_ns(date, time);
    let possible = tz.possible(z, date, time)?;
    for candidate in &possible {
        let candidate_offset = utc - candidate;
        if candidate_offset == offset_ns {
            return Ok(*candidate);
        }
        if match_minutes && round_to_increment(candidate_offset, 60_000_000_000, Mode::HalfExpand) == offset_ns {
            return Ok(*candidate);
        }
    }
    if option == OffsetOption::Reject {
        return Err("The offset does not agree with the time zone");
    }
    tz.disambiguate(z, &possible, date, time, disambiguation)
}
