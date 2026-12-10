//! Internal duration records, differences, and the rounding of a duration relative to a date.
//! A time duration is a number of nanoseconds in an `i128`. These functions do not use the engine.

use super::calendar::*;
use super::noniso::Calendar;
use super::round::*;
use super::timezone::{Disambiguation, TimeZone};
use crate::clock::Zones;
use super::R;

/// The largest time duration: 2^53 seconds minus one nanosecond.
pub const MAX_TIME: i128 = 9_007_199_254_740_991_999_999_999;

pub type Dur = [f64; 10];

const UNIT_NS: [i128; 7] = [86_400_000_000_000, 3_600_000_000_000, 60_000_000_000, 1_000_000_000, 1_000_000, 1_000, 1];

/// An internal duration record: the date part and the time part have the same sign.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Internal {
    pub date: DateDuration,
    pub time: i128,
}

impl Internal {
    pub fn sign(&self) -> i64 {
        match self.date.sign() {
            0 => self.time.signum() as i64,
            s => s,
        }
    }
}

/// DurationSign.
pub fn dur_sign(d: &Dur) -> i64 {
    for v in d {
        if *v != 0.0 {
            return if *v < 0.0 { -1 } else { 1 };
        }
    }
    0
}

/// The days and the time units of a duration in nanoseconds. `None` when the total is too large.
fn time_total(d: &[f64]) -> Option<i128> {
    let mut total = 0i128;
    for (i, v) in d.iter().enumerate() {
        let unit = UNIT_NS[i + 7 - d.len()];
        if v.abs() > 9.1e24 / unit as f64 {
            return None;
        }
        total += *v as i128 * unit;
    }
    (total.abs() <= MAX_TIME).then_some(total)
}

/// IsValidDuration.
pub fn is_valid(d: &Dur) -> bool {
    if d.iter().any(|v| !v.is_finite()) || (d.iter().any(|v| *v < 0.0) && d.iter().any(|v| *v > 0.0)) {
        return false;
    }
    d[..3].iter().all(|v| v.abs() < 4_294_967_296.0) && time_total(&d[3..]).is_some()
}

fn check_date(d: DateDuration) -> R<DateDuration> {
    let limit = 4_294_967_296;
    if d.years.abs() >= limit || d.months.abs() >= limit || d.weeks.abs() >= limit || d.days.abs() as i128 * NS_PER_DAY > MAX_TIME {
        return Err("The duration is too large");
    }
    Ok(d)
}

/// ToInternalDurationRecord. The duration is valid.
pub fn to_internal(d: &Dur) -> Internal {
    Internal { date: DateDuration { years: d[0] as i64, months: d[1] as i64, weeks: d[2] as i64, days: d[3] as i64 }, time: time_total(&d[4..]).unwrap_or(0) }
}

/// ToInternalDurationRecordWith24HourDays. The duration is valid.
pub fn to_internal_24h(d: &Dur) -> Internal {
    Internal { date: DateDuration { years: d[0] as i64, months: d[1] as i64, weeks: d[2] as i64, days: 0 }, time: time_total(&d[3..]).unwrap_or(0) }
}

/// ToDateDurationRecordWithoutTime.
pub fn to_date_duration(d: &Dur) -> R<DateDuration> {
    let i = to_internal_24h(d);
    check_date(DateDuration { days: (i.time / NS_PER_DAY) as i64, ..i.date })
}

/// Add24HourDaysToTimeDuration.
pub fn add_days(time: i128, days: i64) -> R<i128> {
    check_time(time + days as i128 * NS_PER_DAY)
}

pub fn check_time(t: i128) -> R<i128> {
    if t.abs() > MAX_TIME {
        return Err("The duration is too large");
    }
    Ok(t)
}

/// TemporalDurationFromInternal.
pub fn from_internal(i: &Internal, largest: Unit) -> R<Dur> {
    let sign = i.time.signum() as f64;
    let mut ns = i.time.abs();
    let mut out = [0i128; 7];
    // Start at the nanoseconds and move the overflow to the larger units, up to `largest`.
    let first = (largest.max(Unit::Day) as usize) - 3;
    let steps = [24, 60, 60, 1000, 1000, 1000];
    for idx in (first..7).rev() {
        if idx == first {
            out[idx] = ns;
        } else {
            out[idx] = ns % steps[idx - 1];
            ns /= steps[idx - 1];
        }
    }
    let mut d = [i.date.years as f64, i.date.months as f64, i.date.weeks as f64, i.date.days as f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for idx in 0..7 {
        d[3 + idx] += sign * out[idx] as f64;
    }
    for v in d.iter_mut() {
        *v += 0.0;
    }
    if !is_valid(&d) {
        return Err("The duration is too large");
    }
    Ok(d)
}

/// DefaultTemporalLargestUnit.
pub fn default_largest(d: &Dur) -> Unit {
    for (i, v) in d.iter().enumerate() {
        if *v != 0.0 {
            return UNITS[i];
        }
    }
    Unit::Nanosecond
}

/// TotalTimeDuration.
pub fn total_time(time: i128, unit: Unit) -> f64 {
    ratio_to_f64(time, unit.ns())
}

/// RoundTimeDuration.
pub fn round_time_duration(time: i128, inc: i128, unit: Unit, mode: Mode) -> R<i128> {
    check_time(round_to_increment(time, inc * unit.ns(), mode))
}

/// DifferenceISODateTime.
pub fn difference_datetime(cal: Calendar, d1: IsoDate, t1: Time, d2: IsoDate, t2: Time, largest: Unit) -> R<Internal> {
    let mut time = t2.to_ns() - t1.to_ns();
    let time_sign = time.signum() as i64;
    let date_sign = d1.cmp(&d2) as i64;
    let mut adjusted = d2;
    if time_sign == date_sign {
        adjusted = adjusted.add_days(time_sign);
        time = add_days(time, -time_sign)?;
    }
    let date_largest = largest.larger(Unit::Day);
    let mut date = cal.date_until(d1, adjusted, date_largest)?;
    if largest != date_largest {
        time = add_days(time, date.days)?;
        date.days = 0;
    }
    Ok(Internal { date, time })
}

/// The date and time that a duration is relative to, and the time zone for a ZonedDateTime.
#[derive(Clone, Copy)]
pub struct Relative<'a> {
    pub cal: Calendar,
    pub date: IsoDate,
    pub time: Time,
    pub tz: Option<TimeZone>,
    /// The instant of the relative date and time.
    pub origin_ns: i128,
    pub zones: &'a Zones,
}

impl<'a> Relative<'a> {
    /// A plain date and time.
    pub fn plain(zones: &'a Zones, cal: Calendar, date: IsoDate, time: Time) -> Relative<'a> {
        Relative { cal, date, time, tz: None, origin_ns: utc_epoch_ns(date, time), zones }
    }
    /// The date and time of an instant in a time zone.
    pub fn zoned(zones: &'a Zones, cal: Calendar, ns: i128, tz: TimeZone) -> Relative<'a> {
        let (date, time) = tz.datetime_for(zones, ns);
        Relative { cal, date, time, tz: Some(tz), origin_ns: ns, zones }
    }
    /// The epoch nanoseconds of the relative date and time plus a date duration.
    fn epoch_after(&self, d: &DateDuration) -> R<i128> {
        // The relative date and time can be the second of two equal wall-clock times. Thus do not convert it again.
        if d.sign() == 0 {
            return Ok(self.origin_ns);
        }
        let date = self.cal.date_add(self.date, d, false)?;
        match self.tz {
            None => Ok(utc_epoch_ns(date, self.time)),
            Some(tz) => tz.epoch_ns_for(self.zones, date, self.time, Disambiguation::Compatible),
        }
    }
}

struct Nudge {
    duration: Internal,
    nudged_epoch_ns: i128,
    expanded: bool,
}

/// The window of NudgeToCalendarUnit: two multiples of the increment and the durations and instants of them.
struct Window {
    r1: i64,
    start_duration: DateDuration,
    end_duration: DateDuration,
    start_ns: i128,
    end_ns: i128,
}

/// ComputeNudgeWindow. `shift` moves the window one increment away from zero.
fn nudge_window(sign: i64, dur: &Internal, rel: &Relative, inc: i128, unit: Unit, shift: bool) -> R<Window> {
    let step = inc as i64 * sign;
    let d = dur.date;
    let trunc = |v: i64| round_to_increment(v as i128, inc, Mode::Trunc) as i64 + if shift { step } else { 0 };
    let (r1, start_duration, end_duration);
    match unit {
        Unit::Year => {
            r1 = trunc(d.years);
            start_duration = DateDuration { years: r1, ..Default::default() };
            end_duration = DateDuration { years: r1 + step, ..Default::default() };
        }
        Unit::Month => {
            r1 = trunc(d.months);
            start_duration = DateDuration { years: d.years, months: r1, ..Default::default() };
            end_duration = DateDuration { years: d.years, months: r1 + step, ..Default::default() };
        }
        Unit::Week => {
            let years_months = DateDuration { years: d.years, months: d.months, ..Default::default() };
            let weeks_start = rel.cal.date_add(rel.date, &years_months, false)?;
            let weeks_end = weeks_start.add_days(d.days);
            let until = rel.cal.date_until(weeks_start, weeks_end, Unit::Week)?;
            r1 = trunc(d.weeks + until.weeks);
            start_duration = DateDuration { weeks: r1, ..years_months };
            end_duration = DateDuration { weeks: r1 + step, ..years_months };
        }
        _ => {
            r1 = trunc(d.days);
            start_duration = DateDuration { days: r1, ..d };
            end_duration = DateDuration { days: r1 + step, ..d };
        }
    }
    let start_duration = check_date(start_duration)?;
    let end_duration = check_date(end_duration)?;
    let start_ns = rel.epoch_after(&start_duration)?;
    let end_ns = rel.epoch_after(&end_duration)?;
    Ok(Window { r1, start_duration, end_duration, start_ns, end_ns })
}

/// NudgeToCalendarUnit. The result has the total of the duration in the unit.
fn nudge_to_calendar_unit(sign: i64, dur: &Internal, dest: i128, rel: &Relative, inc: i128, unit: Unit, mode: Mode) -> R<(Nudge, f64)> {
    let inside = |w: &Window| if sign > 0 { w.start_ns <= dest && dest <= w.end_ns } else { w.end_ns <= dest && dest <= w.start_ns };
    let mut w = nudge_window(sign, dur, rel, inc, unit, false)?;
    let mut expanded = false;
    if !inside(&w) {
        // The date arithmetic constrained a day. The destination is in the next window.
        w = nudge_window(sign, dur, rel, inc, unit, true)?;
        expanded = true;
    }
    let (num, den) = (dest - w.start_ns, w.end_ns - w.start_ns);
    if den == 0 {
        return Err("The rounding of the duration has no result");
    }
    let (r1, inc64) = (w.r1, inc as i64);
    // total = r1 + (num / den) * inc * sign, with exact arithmetic.
    let total = match (r1 as i128).checked_mul(den).and_then(|a| num.checked_mul(inc * sign as i128).and_then(|b| a.checked_add(b))) {
        Some(n) => ratio_to_f64(n, den),
        None => r1 as f64 + ratio_to_f64(num, den) * (inc64 * sign) as f64,
    };
    let umode = unsigned_mode(mode, sign < 0);
    let to_r2 = if num == den { true } else { pick_r2(umode, num == 0, (num.abs() * 2).cmp(&den.abs()), (r1.abs() / inc64) % 2 == 0) };
    let nudge = if to_r2 {
        Nudge { duration: Internal { date: w.end_duration, time: 0 }, nudged_epoch_ns: w.end_ns, expanded: true }
    } else {
        Nudge { duration: Internal { date: w.start_duration, time: 0 }, nudged_epoch_ns: w.start_ns, expanded }
    };
    Ok((nudge, total))
}

/// NudgeToZonedTime.
fn nudge_to_zoned_time(sign: i64, dur: &Internal, rel: &Relative, tz: TimeZone, inc: i128, unit: Unit, mode: Mode) -> R<Nudge> {
    let start = rel.cal.date_add(rel.date, &dur.date, false)?;
    let end = start.add_days(sign);
    let start_ns = tz.epoch_ns_for(rel.zones, start, rel.time, Disambiguation::Compatible)?;
    let end_ns = tz.epoch_ns_for(rel.zones, end, rel.time, Disambiguation::Compatible)?;
    let day_span = end_ns - start_ns;
    let unit_length = unit.ns();
    let mut rounded = check_time(round_to_increment(dur.time, inc * unit_length, mode))?;
    let beyond = rounded - day_span;
    let (expanded, day_delta, nudged);
    if beyond.signum() as i64 != -sign {
        expanded = true;
        day_delta = sign;
        rounded = check_time(round_to_increment(beyond, inc * unit_length, mode))?;
        nudged = rounded + end_ns;
    } else {
        expanded = false;
        day_delta = 0;
        nudged = rounded + start_ns;
    }
    let date = check_date(DateDuration { days: dur.date.days + day_delta, ..dur.date })?;
    Ok(Nudge { duration: Internal { date, time: rounded }, nudged_epoch_ns: nudged, expanded })
}

/// NudgeToDayOrTime.
fn nudge_to_day_or_time(dur: &Internal, dest: i128, largest: Unit, inc: i128, unit: Unit, mode: Mode) -> R<Nudge> {
    let time = add_days(dur.time, dur.date.days)?;
    let rounded = check_time(round_to_increment(time, inc * unit.ns(), mode))?;
    let diff = rounded - time;
    let whole_days = time / NS_PER_DAY;
    let rounded_whole_days = rounded / NS_PER_DAY;
    let day_delta = (rounded_whole_days - whole_days).signum();
    let expanded = day_delta == time.signum();
    let nudged = diff + dest;
    let (mut days, mut remainder) = (0, rounded);
    if largest.is_date() {
        days = rounded_whole_days as i64;
        remainder = rounded - rounded_whole_days * NS_PER_DAY;
    }
    let date = check_date(DateDuration { days, ..dur.date })?;
    Ok(Nudge { duration: Internal { date, time: remainder }, nudged_epoch_ns: nudged, expanded })
}

/// BubbleRelativeDuration.
fn bubble(sign: i64, mut dur: Internal, nudged: i128, rel: &Relative, largest: Unit, smallest: Unit) -> R<Internal> {
    if smallest == largest {
        return Ok(dur);
    }
    let mut idx = smallest as usize;
    while idx > largest as usize {
        idx -= 1;
        let unit = UNITS[idx];
        if unit == Unit::Week && largest != Unit::Week {
            continue;
        }
        let d = dur.date;
        let end_duration = match unit {
            Unit::Year => DateDuration { years: d.years + sign, ..Default::default() },
            Unit::Month => DateDuration { years: d.years, months: d.months + sign, ..Default::default() },
            Unit::Week => DateDuration { years: d.years, months: d.months, weeks: d.weeks + sign, days: 0 },
            _ => DateDuration { days: d.days + sign, ..d },
        };
        let end_duration = check_date(end_duration)?;
        let end_ns = rel.epoch_after(&end_duration)?;
        if (nudged - end_ns).signum() as i64 != -sign {
            dur = Internal { date: end_duration, time: 0 };
        } else {
            break;
        }
    }
    Ok(dur)
}

/// RoundRelativeDuration.
pub fn round_relative(dur: Internal, dest: i128, rel: &Relative, largest: Unit, inc: i128, smallest: Unit, mode: Mode) -> R<Internal> {
    let irregular = smallest.is_calendar() || (rel.tz.is_some() && smallest == Unit::Day);
    let sign = if dur.sign() < 0 { -1 } else { 1 };
    let nudge = if irregular {
        nudge_to_calendar_unit(sign, &dur, dest, rel, inc, smallest, mode)?.0
    } else if let Some(tz) = rel.tz {
        nudge_to_zoned_time(sign, &dur, rel, tz, inc, smallest, mode)?
    } else {
        nudge_to_day_or_time(&dur, dest, largest, inc, smallest, mode)?
    };
    if nudge.expanded && smallest != Unit::Week {
        return bubble(sign, nudge.duration, nudge.nudged_epoch_ns, rel, largest, smallest.larger(Unit::Day));
    }
    Ok(nudge.duration)
}

/// TotalRelativeDuration.
pub fn total_relative(dur: Internal, dest: i128, rel: &Relative, unit: Unit) -> R<f64> {
    if unit.is_calendar() || (rel.tz.is_some() && unit == Unit::Day) {
        let sign = if dur.sign() < 0 { -1 } else { 1 };
        return Ok(nudge_to_calendar_unit(sign, &dur, dest, rel, 1, unit, Mode::Trunc)?.1);
    }
    Ok(total_time(add_days(dur.time, dur.date.days)?, unit))
}

/// DifferencePlainDateTimeWithRounding.
#[allow(clippy::too_many_arguments)]
pub fn difference_plain_rounded(z: &Zones, cal: Calendar, from: (IsoDate, Time), to: (IsoDate, Time), largest: Unit, inc: i128, smallest: Unit, mode: Mode) -> R<Internal> {
    let ((d1, t1), (d2, t2)) = (from, to);
    if (d1, t1) == (d2, t2) {
        return Ok(Internal::default());
    }
    if !datetime_within_limits(d1, t1) || !datetime_within_limits(d2, t2) {
        return Err("The date and time are outside of the supported range");
    }
    let diff = difference_datetime(cal, d1, t1, d2, t2, largest)?;
    if smallest == Unit::Nanosecond && inc == 1 {
        return Ok(diff);
    }
    let rel = Relative::plain(z, cal, d1, t1);
    round_relative(diff, utc_epoch_ns(d2, t2), &rel, largest, inc, smallest, mode)
}

/// DifferencePlainDateTimeWithTotal.
pub fn difference_plain_total(z: &Zones, cal: Calendar, d1: IsoDate, t1: Time, d2: IsoDate, t2: Time, unit: Unit) -> R<f64> {
    if (d1, t1) == (d2, t2) {
        return Ok(0.0);
    }
    if !datetime_within_limits(d1, t1) || !datetime_within_limits(d2, t2) {
        return Err("The date and time are outside of the supported range");
    }
    let diff = difference_datetime(cal, d1, t1, d2, t2, unit)?;
    if unit == Unit::Nanosecond {
        return Ok(diff.time as f64);
    }
    let rel = Relative::plain(z, cal, d1, t1);
    total_relative(diff, utc_epoch_ns(d2, t2), &rel, unit)
}

/// DifferenceZonedDateTime.
pub fn difference_zoned(z: &Zones, cal: Calendar, ns1: i128, ns2: i128, tz: TimeZone, largest: Unit) -> R<Internal> {
    if ns1 == ns2 {
        return Ok(Internal::default());
    }
    let (start_date, start_time) = tz.datetime_for(z, ns1);
    let (end_date, end_time) = tz.datetime_for(z, ns2);
    // On one date the difference is a time. The wall-clock times can have the opposite order near a transition.
    if start_date == end_date {
        return Ok(Internal { date: DateDuration::default(), time: ns2 - ns1 });
    }
    let sign: i64 = if ns2 - ns1 < 0 { 1 } else { -1 };
    // One day for the order of the wall-clock times, and one day when the date is in a gap of the time zone.
    let max_correction = 2;
    let mut correction = 0;
    let mut time = end_time.to_ns() - start_time.to_ns();
    if time.signum() as i64 == sign {
        correction += 1;
    }
    let mut intermediate = end_date;
    let mut success = false;
    while correction <= max_correction && !success {
        intermediate = end_date.add_days(correction * sign);
        let intermediate_ns = tz.epoch_ns_for(z, intermediate, start_time, Disambiguation::Compatible)?;
        time = ns2 - intermediate_ns;
        if time.signum() as i64 != sign {
            success = true;
        }
        correction += 1;
    }
    if !success {
        return Err("The difference has no result");
    }
    let date = cal.date_until(start_date, intermediate, largest.larger(Unit::Day))?;
    Ok(Internal { date, time })
}

/// DifferenceInstant.
pub fn difference_instant(ns1: i128, ns2: i128, inc: i128, smallest: Unit, mode: Mode) -> R<Internal> {
    Ok(Internal { date: DateDuration::default(), time: round_time_duration(ns2 - ns1, inc, smallest, mode)? })
}

/// DifferenceZonedDateTimeWithRounding.
#[allow(clippy::too_many_arguments)]
pub fn difference_zoned_rounded(z: &Zones, cal: Calendar, ns1: i128, ns2: i128, tz: TimeZone, largest: Unit, inc: i128, smallest: Unit, mode: Mode) -> R<Internal> {
    if !largest.is_date() {
        return difference_instant(ns1, ns2, inc, smallest, mode);
    }
    let diff = difference_zoned(z, cal, ns1, ns2, tz, largest)?;
    if smallest == Unit::Nanosecond && inc == 1 {
        return Ok(diff);
    }
    round_relative(diff, ns2, &Relative::zoned(z, cal, ns1, tz), largest, inc, smallest, mode)
}

/// DifferenceZonedDateTimeWithTotal.
pub fn difference_zoned_total(z: &Zones, cal: Calendar, ns1: i128, ns2: i128, tz: TimeZone, unit: Unit) -> R<f64> {
    if !unit.is_date() {
        return Ok(total_time(ns2 - ns1, unit));
    }
    let diff = difference_zoned(z, cal, ns1, ns2, tz, unit)?;
    total_relative(diff, ns2, &Relative::zoned(z, cal, ns1, tz), unit)
}

/// AddZonedDateTime.
pub fn add_zoned(z: &Zones, cal: Calendar, ns: i128, tz: TimeZone, dur: &Internal, reject: bool) -> R<i128> {
    let start = if dur.date.sign() == 0 {
        ns
    } else {
        let (date, time) = tz.datetime_for(z, ns);
        let added = cal.date_add(date, &dur.date, reject)?;
        if !datetime_within_limits(added, time) {
            return Err("The date and time are outside of the supported range");
        }
        tz.epoch_ns_for(z, added, time, Disambiguation::Compatible)?
    };
    add_instant(start, dur.time)
}

/// AddInstant.
pub fn add_instant(ns: i128, time: i128) -> R<i128> {
    let r = ns + time;
    if !valid_epoch_ns(r) {
        return Err("The instant is outside of the supported range");
    }
    Ok(r)
}
