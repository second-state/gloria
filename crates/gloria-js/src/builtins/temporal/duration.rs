//! Temporal.Duration.

use super::calendar::*;
use super::noniso::Calendar;
use super::diff::*;
use super::fields::{calendar_of_bag, calendar_of_text, datetime_from_fields, prepare, DATE_FIELDS, OFFSET, TIME_FIELDS, TIME_ZONE};
use super::options::*;
use super::parse::{parse_duration, parse_iso, parse_offset, Format};
use super::round::*;
use super::timezone::{from_identifier, interpret_offset, Disambiguation, OffsetBehaviour, OffsetOption, TimeZone};
use super::{arg, class, create, create_nt, getp, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalDurationPrototype";
const NAMES: [&str; 10] = ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds", "microseconds", "nanoseconds"];
/// The order in which a property bag is read (alphabetical): indexes into `NAMES`.
const READ_ORDER: [usize; 10] = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];

/// CreateTemporalDuration with the prototype of the realm.
pub fn new_duration(vm: &mut Vm, d: Dur) -> JsResult<Value> {
    if !is_valid(&d) {
        return vm.range_err("The duration is not valid");
    }
    Ok(create(vm, PROTO, TemporalData::Duration(d)))
}

fn this_duration(vm: &mut Vm, this: Value) -> JsResult<Dur> {
    match tdata(vm, this) {
        Some(TemporalData::Duration(d)) => Ok(d),
        _ => vm.type_err("The receiver is not a Temporal.Duration"),
    }
}

pub fn negate(d: &Dur) -> Dur {
    d.map(|v| 0.0 - v + 0.0)
}

/// ToTemporalPartialDurationRecord. A property that is not present is `None`.
fn partial_record(vm: &mut Vm, item: Value) -> JsResult<[Option<f64>; 10]> {
    if !item.is_object() {
        return vm.type_err("The duration must be an object");
    }
    let mut out = [None; 10];
    let mut any = false;
    for i in READ_ORDER {
        let v = getp(vm, item, NAMES[i])?;
        if !v.is_undefined() {
            out[i] = Some(to_int_if_integral(vm, v)?);
            any = true;
        }
    }
    if !any {
        return vm.type_err("The object has no duration properties");
    }
    Ok(out)
}

/// ToTemporalDuration.
pub fn to_duration(vm: &mut Vm, item: Value) -> JsResult<Dur> {
    if let Some(TemporalData::Duration(d)) = tdata(vm, item) {
        return Ok(d);
    }
    if !item.is_object() {
        let Some(s) = item.as_str() else { return vm.type_err("A duration must be a string or an object") };
        let s = vm.heap.str_to_rust(s);
        let Some(p) = parse_duration(&s) else { return vm.range_err("The duration text is not correct") };
        let d = p.values.map(|v| if v == 0.0 { 0.0 } else { v * p.sign });
        if !is_valid(&d) {
            return vm.range_err("The duration is not valid");
        }
        return Ok(d);
    }
    let d = partial_record(vm, item)?.map(|v| v.unwrap_or(0.0));
    if !is_valid(&d) {
        return vm.range_err("The duration is not valid");
    }
    Ok(d)
}

/// TemporalDurationToString.
pub fn duration_string(d: &Dur, digits: Digits) -> String {
    let int = |v: f64| format!("{:.0}", v.abs());
    let mut date = String::new();
    for (i, c) in ['Y', 'M', 'W', 'D'].into_iter().enumerate() {
        if d[i] != 0.0 {
            date.push_str(&int(d[i]));
            date.push(c);
        }
    }
    let mut time = String::new();
    for (i, c) in [(4, 'H'), (5, 'M')] {
        if d[i] != 0.0 {
            time.push_str(&int(d[i]));
            time.push(c);
        }
    }
    let zero_minutes_and_higher = d[..6].iter().all(|v| *v == 0.0);
    let seconds = (d[6] as i128 * 1_000_000_000 + d[7] as i128 * 1_000_000 + d[8] as i128 * 1000 + d[9] as i128).abs();
    if seconds != 0 || zero_minutes_and_higher || digits != Digits::Auto {
        time.push_str(&format!("{}{}S", seconds / 1_000_000_000, fraction_string((seconds % 1_000_000_000) as i64, digits)));
    }
    let mut out = String::new();
    if dur_sign(d) < 0 {
        out.push('-');
    }
    out.push('P');
    out.push_str(&date);
    if !time.is_empty() {
        out.push('T');
        out.push_str(&time);
    }
    out
}

/// The result of GetTemporalRelativeToOption.
pub enum RelativeTo {
    None,
    Plain(IsoDate, Calendar),
    Zoned(i128, TimeZone, Calendar),
}

/// GetTemporalRelativeToOption.
pub fn relative_to(vm: &mut Vm, opts: Opts) -> JsResult<RelativeTo> {
    let v = opts.get(vm, "relativeTo")?;
    if v.is_undefined() {
        return Ok(RelativeTo::None);
    }
    let (date, time, tz, offset, cal, mut behaviour);
    behaviour = OffsetBehaviour::Option;
    let mut match_minutes = false;
    if v.is_object() {
        match tdata(vm, v) {
            Some(TemporalData::Zoned(ns, tz, c)) => return Ok(RelativeTo::Zoned(ns, tz, c)),
            Some(TemporalData::Date(d, c)) | Some(TemporalData::DateTime(d, _, c)) => return Ok(RelativeTo::Plain(d, c)),
            _ => {}
        }
        cal = calendar_of_bag(vm, v)?;
        let f = prepare(vm, cal, v, DATE_FIELDS | TIME_FIELDS | OFFSET | TIME_ZONE, Some(0))?;
        let (d, t) = datetime_from_fields(vm, cal, &f, false)?;
        (date, time, tz) = (d, Some(t), f.time_zone);
        offset = f.offset.as_deref().and_then(|s| parse_offset(s, true)).map(|o| o.ns as i128);
        if offset.is_none() {
            behaviour = OffsetBehaviour::Wall;
        }
    } else {
        let Some(s) = v.as_str() else { return vm.type_err("relativeTo must be a string or an object") };
        let s = vm.heap.str_to_rust(s);
        let Some(p) = parse_iso(&s, &[Format::Zoned, Format::DateTime]) else { return vm.range_err("The relativeTo text is not correct") };
        tz = match &p.tz {
            Some(id) => Some(from_identifier(vm, id)?),
            None => None,
        };
        offset = p.offset.map(|o| o.ns as i128);
        match_minutes = !p.offset.is_some_and(|o| o.has_seconds);
        if p.z {
            behaviour = OffsetBehaviour::Exact;
        } else if offset.is_none() {
            behaviour = OffsetBehaviour::Wall;
        }
        cal = calendar_of_text(vm, &p.calendar)?;
        date = IsoDate::new(p.year.unwrap_or(0), p.month, p.day);
        time = p.time;
    }
    let Some(tz) = tz else {
        if !date.within_limits() {
            return vm.range_err("The date is outside of the supported range");
        }
        return Ok(RelativeTo::Plain(date, cal));
    };
    let ns = rg(vm, interpret_offset(&vm.zones, date, time, behaviour, offset.unwrap_or(0), tz, Disambiguation::Compatible, OffsetOption::Reject, match_minutes))?;
    Ok(RelativeTo::Zoned(ns, tz, cal))
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.Duration requires 'new'");
    }
    let mut d = [0.0; 10];
    for (i, slot) in d.iter_mut().enumerate() {
        let v = arg(args, i);
        if !v.is_undefined() {
            *slot = to_int_if_integral(vm, v)?;
        }
    }
    if !is_valid(&d) {
        return vm.range_err("The duration is not valid");
    }
    create_nt(vm, nt, PROTO, TemporalData::Duration(d))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = to_duration(vm, arg(args, 0))?;
    new_duration(vm, d)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_duration(vm, arg(args, 0))?;
    let two = to_duration(vm, arg(args, 1))?;
    let opts = options_object(vm, arg(args, 2))?;
    let rel = relative_to(vm, opts)?;
    if one == two {
        return Ok(Value::ZERO);
    }
    let (l1, l2) = (default_largest(&one), default_largest(&two));
    let (i1, i2) = (to_internal(&one), to_internal(&two));
    let ord = |a: i128, b: i128| Value::int(a.cmp(&b) as i32);
    if let RelativeTo::Zoned(ns, tz, cal) = rel {
        if l1.is_date() || l2.is_date() {
            let a = rg(vm, add_zoned(&vm.zones, cal, ns, tz, &i1, false))?;
            let b = rg(vm, add_zoned(&vm.zones, cal, ns, tz, &i2, false))?;
            return Ok(ord(a, b));
        }
    }
    let (days1, days2);
    if l1.is_calendar() || l2.is_calendar() {
        let RelativeTo::Plain(date, cal) = rel else { return vm.range_err("A duration with years, months, or weeks needs relativeTo") };
        days1 = rg(vm, date_duration_days(&i1.date, cal, date))?;
        days2 = rg(vm, date_duration_days(&i2.date, cal, date))?;
    } else {
        (days1, days2) = (i1.date.days, i2.date.days);
    }
    let t1 = rg(vm, add_days(i1.time, days1))?;
    let t2 = rg(vm, add_days(i2.time, days2))?;
    Ok(ord(t1, t2))
}

/// DateDurationDays.
fn date_duration_days(d: &DateDuration, cal: Calendar, date: IsoDate) -> super::R<i64> {
    let ymw = DateDuration { days: 0, ..*d };
    if ymw.sign() == 0 {
        return Ok(d.days);
    }
    let later = cal.date_add(date, &ymw, false)?;
    Ok(d.days + later.epoch_days() - date.epoch_days())
}

// ---- The prototype ----

fn field<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::num(this_duration(vm, this)?[I]))
}

fn sign(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::int(dur_sign(&this_duration(vm, this)?) as i32))
}

fn blank(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(dur_sign(&this_duration(vm, this)?) == 0))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let mut d = this_duration(vm, this)?;
    let partial = partial_record(vm, arg(args, 0))?;
    for i in 0..10 {
        if let Some(v) = partial[i] {
            d[i] = v;
        }
    }
    new_duration(vm, d)
}

fn negated(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    new_duration(vm, negate(&d))
}

fn abs(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    new_duration(vm, d.map(f64::abs))
}

/// AddDurations.
fn add_durations(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    let mut other = to_duration(vm, arg(args, 0))?;
    if subtract {
        other = negate(&other);
    }
    let largest = default_largest(&d).larger(default_largest(&other));
    if largest.is_calendar() {
        return vm.range_err("Durations with years, months, or weeks cannot be added without a relative date");
    }
    let time = rg(vm, check_time(to_internal_24h(&d).time + to_internal_24h(&other).time))?;
    let r = rg(vm, from_internal(&Internal { date: DateDuration::default(), time }, largest))?;
    new_duration(vm, r)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_durations(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_durations(vm, this, args, true)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "smallestUnit")?;
    let largest_opt = unit_option(vm, opts, "largestUnit", false)?;
    let rel = relative_to(vm, opts)?;
    let inc = rounding_increment(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::HalfExpand)?;
    let smallest_opt = unit_option(vm, opts, "smallestUnit", false)?;
    validate_unit(vm, smallest_opt, Group::DateTime, false, false)?;
    let smallest = match smallest_opt {
        UnitOpt::Unit(u) => u,
        _ => Unit::Nanosecond,
    };
    let existing_largest = default_largest(&d);
    let default_largest_unit = existing_largest.larger(smallest);
    let largest = match largest_opt {
        UnitOpt::Unit(u) => u,
        _ => default_largest_unit,
    };
    if smallest_opt == UnitOpt::Unset && largest_opt == UnitOpt::Unset {
        return vm.range_err("smallestUnit or largestUnit is required");
    }
    if largest.larger(smallest) != largest {
        return vm.range_err("The largest unit must not be smaller than the smallest unit");
    }
    if let Some(max) = smallest.max_increment() {
        validate_increment(vm, inc, max, false)?;
    }
    if inc > 1 && largest != smallest && smallest.is_date() {
        return vm.range_err("A rounding increment for a date unit needs the same largest unit");
    }
    match rel {
        RelativeTo::Zoned(ns, tz, cal) => {
            let target = rg(vm, add_zoned(&vm.zones, cal, ns, tz, &to_internal(&d), false))?;
            let internal = rg(vm, difference_zoned_rounded(&vm.zones, cal, ns, target, tz, largest, inc, smallest, mode))?;
            let largest = if largest.is_date() { Unit::Hour } else { largest };
            let r = rg(vm, from_internal(&internal, largest))?;
            new_duration(vm, r)
        }
        RelativeTo::Plain(date, cal) => {
            let internal = to_internal_24h(&d);
            let (days, target_time) = balance_time(internal.time);
            let date_duration = DateDuration { days, ..internal.date };
            let target_date = rg(vm, cal.date_add(date, &date_duration, false))?;
            let internal = rg(vm, difference_plain_rounded(&vm.zones, cal, (date, MIDNIGHT), (target_date, target_time), largest, inc, smallest, mode))?;
            let r = rg(vm, from_internal(&internal, largest))?;
            new_duration(vm, r)
        }
        RelativeTo::None => {
            if existing_largest.is_calendar() || largest.is_calendar() {
                return vm.range_err("A duration with years, months, or weeks needs relativeTo");
            }
            let internal = to_internal_24h(&d);
            let internal = if smallest == Unit::Day {
                let days = round_to_increment(internal.time, inc * NS_PER_DAY, mode) / NS_PER_DAY;
                Internal { date: DateDuration { days: days as i64, ..Default::default() }, time: 0 }
            } else {
                Internal { date: DateDuration::default(), time: rg(vm, round_time_duration(internal.time, inc, smallest, mode))? }
            };
            let r = rg(vm, from_internal(&internal, largest))?;
            new_duration(vm, r)
        }
    }
}

fn total(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "unit")?;
    let rel = relative_to(vm, opts)?;
    let unit = unit_option(vm, opts, "unit", true)?;
    validate_unit(vm, unit, Group::DateTime, false, false)?;
    let UnitOpt::Unit(unit) = unit else { return vm.range_err("The unit is required") };
    let total = match rel {
        RelativeTo::Zoned(ns, tz, cal) => {
            let target = rg(vm, add_zoned(&vm.zones, cal, ns, tz, &to_internal(&d), false))?;
            rg(vm, difference_zoned_total(&vm.zones, cal, ns, target, tz, unit))?
        }
        RelativeTo::Plain(date, cal) => {
            let internal = to_internal_24h(&d);
            let (days, target_time) = balance_time(internal.time);
            let date_duration = DateDuration { days, ..internal.date };
            let target_date = rg(vm, cal.date_add(date, &date_duration, false))?;
            rg(vm, difference_plain_total(&vm.zones, cal, date, MIDNIGHT, target_date, target_time, unit))?
        }
        RelativeTo::None => {
            if default_largest(&d).is_calendar() || unit.is_calendar() {
                return vm.range_err("A duration with years, months, or weeks needs relativeTo");
            }
            total_time(to_internal_24h(&d).time, unit)
        }
    };
    Ok(Value::num(total))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let digits = fractional_digits(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    validate_unit(vm, smallest, Group::Time, false, false)?;
    if matches!(smallest, UnitOpt::Unit(Unit::Hour | Unit::Minute)) {
        return vm.range_err("The smallest unit cannot be the hour or the minute");
    }
    let p = seconds_precision(smallest, digits);
    if p.unit == Unit::Nanosecond && p.inc == 1 {
        return Ok(vm.str(&duration_string(&d, p.digits)));
    }
    let largest = default_largest(&d);
    let internal = to_internal(&d);
    let time = rg(vm, round_time_duration(internal.time, p.inc, p.unit, mode))?;
    let rounded = rg(vm, from_internal(&Internal { date: internal.date, time }, largest.larger(Unit::Second)))?;
    Ok(vm.str(&duration_string(&rounded, p.digits)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_duration(vm, this)?;
    Ok(vm.str(&duration_string(&d, Digits::Auto)))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "Duration", 0, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "compare", 2, compare);
    let getters: [NativeFn; 10] = [field::<0>, field::<1>, field::<2>, field::<3>, field::<4>, field::<5>, field::<6>, field::<7>, field::<8>, field::<9>];
    for (name, f) in NAMES.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    vm.getter(proto, "sign", sign);
    vm.getter(proto, "blank", blank);
    for (name, len, f) in [
        ("with", 1, with as NativeFn),
        ("negated", 0, negated),
        ("abs", 0, abs),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("round", 1, round),
        ("total", 1, total),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("toLocaleString", 0, crate::builtins::intl::durationformat::temporal_duration_to_locale_string),
        ("valueOf", 0, value_of),
    ] {
        vm.method(proto, name, len, f);
    }
}
