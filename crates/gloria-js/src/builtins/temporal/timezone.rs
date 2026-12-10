//! Time zones. The engine knows `UTC` and the fixed offsets. A named time zone needs a time zone database.
//! The host will supply one later. Until then a named time zone reports "not implemented".

use super::calendar::*;
use super::parse::{is_iana_name, parse_iso, parse_offset, Format};
use super::{tdata, TemporalData, R};
use crate::interp::{JsResult, Vm};
use crate::value::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeZone {
    Utc,
    /// A fixed offset in minutes.
    Offset(i32),
}

impl TimeZone {
    /// GetOffsetNanosecondsFor. The offset does not change with time.
    pub fn offset_ns(self) -> i128 {
        match self {
            TimeZone::Utc => 0,
            TimeZone::Offset(m) => m as i128 * 60_000_000_000,
        }
    }
    /// The time zone identifier.
    pub fn id(self) -> String {
        match self {
            TimeZone::Utc => "UTC".into(),
            TimeZone::Offset(_) => offset_string(self.offset_ns()),
        }
    }
    /// GetISODateTimeFor.
    pub fn datetime_for(self, epoch_ns: i128) -> (IsoDate, Time) {
        datetime_from_epoch_ns(epoch_ns + self.offset_ns())
    }
    /// GetEpochNanosecondsFor. A fixed offset has one result for each date and time, thus there is no disambiguation.
    pub fn epoch_ns_for(self, date: IsoDate, time: Time) -> R<i128> {
        if date.year.abs() > 400_000 {
            return Err("The date is outside of the supported range");
        }
        let ns = utc_epoch_ns(date, time) - self.offset_ns();
        if !valid_epoch_ns(ns) {
            return Err("The instant is outside of the supported range");
        }
        Ok(ns)
    }
    /// GetStartOfDay.
    pub fn start_of_day(self, date: IsoDate) -> R<i128> {
        self.epoch_ns_for(date, MIDNIGHT)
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
    vm.unsupported("Temporal: a named time zone (the engine has no time zone database)")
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
    if let Some(TemporalData::Zoned(_, tz)) = tdata(vm, v) {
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
pub fn interpret_offset(date: IsoDate, time: Option<Time>, behaviour: OffsetBehaviour, offset_ns: i128, tz: TimeZone, option: OffsetOption) -> R<i128> {
    let Some(time) = time else { return tz.start_of_day(date) };
    if behaviour == OffsetBehaviour::Wall || (behaviour == OffsetBehaviour::Option && option == OffsetOption::Ignore) {
        return tz.epoch_ns_for(date, time);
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
    let candidate = tz.epoch_ns_for(date, time)?;
    // The offset of a time zone here is a number of minutes. Thus the match to the minute is the same as the exact match.
    if tz.offset_ns() == offset_ns || option == OffsetOption::Prefer {
        return Ok(candidate);
    }
    Err("The offset does not agree with the time zone")
}
