//! Temporal.PlainDateTime.

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::*;
use super::noniso::Calendar;
use super::options::*;
use super::parse::{parse_iso, Format};
use super::plain_date::{date_field, new_date, DATE_GETTERS};
use super::plain_time::{new_time, read_to_string_options, time_field, to_time_or_midnight, TIME_GETTERS};
use super::round::*;
use super::timezone::to_time_zone;
use super::{arg, class, create, create_nt, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainDateTimePrototype";

/// CreateTemporalDateTime with the prototype of the realm.
pub fn new_date_time(vm: &mut Vm, d: IsoDate, t: Time, cal: Calendar) -> JsResult<Value> {
    if !datetime_within_limits(d, t) {
        return vm.range_err("The date and time are outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::DateTime(d, t, cal)))
}

fn this_dt(vm: &mut Vm, this: Value) -> JsResult<(IsoDate, Time, Calendar)> {
    match tdata(vm, this) {
        Some(TemporalData::DateTime(d, t, c)) => Ok((d, t, c)),
        _ => vm.type_err("The receiver is not a Temporal.PlainDateTime"),
    }
}

/// ToTemporalDateTime. The function reads `overflow` from `options` at the correct step.
pub fn to_date_time(vm: &mut Vm, item: Value, options: Value) -> JsResult<(IsoDate, Time, Calendar)> {
    if item.is_object() {
        let dt = match tdata(vm, item) {
            Some(TemporalData::DateTime(d, t, c)) => Some((d, t, c)),
            Some(TemporalData::Zoned(ns, tz, c)) => {
                let (d, t) = tz.datetime_for(&vm.zones, ns);
                Some((d, t, c))
            }
            Some(TemporalData::Date(d, c)) => Some((d, MIDNIGHT, c)),
            _ => None,
        };
        if let Some((d, t, c)) = dt {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            if !datetime_within_limits(d, t) {
                return vm.range_err("The date and time are outside of the supported range");
            }
            return Ok((d, t, c));
        }
        let cal = calendar_of_bag(vm, item)?;
        let f = prepare(vm, cal, item, DATE_FIELDS | TIME_FIELDS, Some(0))?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        let (d, t) = datetime_from_fields(vm, cal, &f, reject)?;
        if !datetime_within_limits(d, t) {
            return vm.range_err("The date and time are outside of the supported range");
        }
        return Ok((d, t, cal));
    }
    let Some(s) = item.as_str() else { return vm.type_err("A date and time must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::DateTime]) else { return vm.range_err("The date and time text is not correct") };
    let cal = calendar_of_text(vm, &p.calendar)?;
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    let (d, t) = (IsoDate::new(p.year.unwrap_or(0), p.month, p.day), p.time.unwrap_or(MIDNIGHT));
    if !datetime_within_limits(d, t) {
        return vm.range_err("The date and time are outside of the supported range");
    }
    Ok((d, t, cal))
}

/// The options of `round` for a PlainDateTime and a ZonedDateTime: the increment, the mode, and the unit.
pub fn round_options(vm: &mut Vm, v: Value) -> JsResult<(i128, Mode, Unit)> {
    let opts = round_to_param(vm, v, "smallestUnit")?;
    let inc = rounding_increment(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::HalfExpand)?;
    let smallest = unit_option(vm, opts, "smallestUnit", true)?;
    validate_unit(vm, smallest, Group::Time, false, true)?;
    let UnitOpt::Unit(unit) = smallest else { return vm.range_err("The smallest unit is required") };
    if unit == Unit::Day {
        validate_increment(vm, inc, 1, true)?;
    } else {
        validate_increment(vm, inc, unit.max_increment().unwrap_or(1), false)?;
    }
    Ok((inc, mode, unit))
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainDateTime requires 'new'");
    }
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    let d = to_int_trunc(vm, arg(args, 2))?;
    let mut t = [0.0; 6];
    for (i, slot) in t.iter_mut().enumerate() {
        if !arg(args, 3 + i).is_undefined() {
            *slot = to_int_trunc(vm, arg(args, 3 + i))?;
        }
    }
    let cal = calendar_argument(vm, arg(args, 9))?;
    let date = rg(vm, regulate_date(y, m, d, true))?;
    let time = rg(vm, regulate_time(t, true))?;
    if !datetime_within_limits(date, time) {
        return vm.range_err("The date and time are outside of the supported range");
    }
    create_nt(vm, nt, PROTO, TemporalData::DateTime(date, time, cal))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, t, cal) = to_date_time(vm, arg(args, 0), arg(args, 1))?;
    new_date_time(vm, d, t, cal)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d1, t1, _) = to_date_time(vm, arg(args, 0), Value::UNDEFINED)?;
    let (d2, t2, _) = to_date_time(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::int((d1, t1).cmp(&(d2, t2)) as i32))
}

// ---- The prototype ----

fn date_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, _, cal) = this_dt(vm, this)?;
    date_field(vm, cal, d, I)
}

fn time_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(time_field(this_dt(vm, this)?.1, I))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let mut f = date_fields(vm, cal, date)?;
    f.set_time(time);
    let partial = prepare(vm, cal, arg(args, 0), DATE_FIELDS | TIME_FIELDS, None)?;
    f.merge(cal, &partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let (d, t) = datetime_from_fields(vm, cal, &f, reject)?;
    new_date_time(vm, d, t, cal)
}

fn with_plain_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, _, cal) = this_dt(vm, this)?;
    let time = to_time_or_midnight(vm, arg(args, 0))?;
    new_date_time(vm, date, time, cal)
}

fn with_calendar(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, time, _) = this_dt(vm, this)?;
    let cal = to_calendar(vm, arg(args, 0))?;
    new_date_time(vm, date, time, cal)
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let internal = to_internal_24h(&d);
    let (days, t) = balance_time(time.to_ns() + internal.time);
    let dd = DateDuration { days, ..internal.date };
    let r = rg(vm, cal.date_add(date, &dd, reject))?;
    new_date_time(vm, r, t, cal)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    let (d2, t2, other_cal) = to_date_time(vm, arg(args, 0), Value::UNDEFINED)?;
    if cal != other_cal {
        return vm.range_err("The two dates have different calendars");
    }
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::DateTime, &[], Unit::Nanosecond, Unit::Day)?;
    if (date, time) == (d2, t2) {
        return new_duration(vm, [0.0; 10]);
    }
    let internal = rg(vm, difference_plain_rounded(&vm.zones, cal, (date, time), (d2, t2), s.largest, s.inc, s.smallest, s.mode))?;
    let mut d = rg(vm, from_internal(&internal, s.largest))?;
    if since {
        d = negate(&d);
    }
    new_duration(vm, d)
}

fn until(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    difference(vm, this, args, false)
}

fn since(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    difference(vm, this, args, true)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    let (inc, mode, unit) = round_options(vm, arg(args, 0))?;
    let (d, t) = round_datetime(date, time, inc, unit, mode);
    new_date_time(vm, d, t, cal)
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let dt = this_dt(vm, this)?;
    let other = to_date_time(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(dt == other))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    let (digits, mode, smallest) = read_to_string_options(vm, opts)?;
    let o = to_string_precision(vm, digits, mode, smallest)?;
    let (d, t) = round_datetime(date, time, o.precision.inc, o.precision.unit, o.mode);
    if !datetime_within_limits(d, t) {
        return vm.range_err("The date and time are outside of the supported range");
    }
    Ok(vm.str(&datetime_string(d, t, o.precision.digits, cal, show)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    Ok(vm.str(&datetime_string(date, time, Digits::Auto, cal, ShowCalendar::Auto)))
}

fn to_zoned_date_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, time, cal) = this_dt(vm, this)?;
    let tz = to_time_zone(vm, arg(args, 0))?;
    let opts = options_object(vm, arg(args, 1))?;
    let disambiguation = disambiguation(vm, opts)?;
    let ns = rg(vm, tz.epoch_ns_for(&vm.zones, date, time, disambiguation))?;
    Ok(create(vm, "TemporalZonedDateTimePrototype", TemporalData::Zoned(ns, tz, cal)))
}

fn to_plain_date(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (date, _, cal) = this_dt(vm, this)?;
    new_date(vm, date, cal)
}

fn to_plain_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, time, _) = this_dt(vm, this)?;
    Ok(new_time(vm, time))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "PlainDateTime", 3, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "compare", 2, compare);
    let getters: [NativeFn; 16] = fns!(date_getter; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    for (name, f) in DATE_GETTERS.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    let getters: [NativeFn; 6] = fns!(time_getter; 0, 1, 2, 3, 4, 5);
    for (name, f) in TIME_GETTERS.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    for (name, len, f) in [
        ("with", 1, with as NativeFn),
        ("withPlainTime", 0, with_plain_time),
        ("withCalendar", 1, with_calendar),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<3>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toZonedDateTime", 1, to_zoned_date_time),
        ("toPlainDate", 0, to_plain_date),
        ("toPlainTime", 0, to_plain_time),
    ] {
        vm.method(proto, name, len, f);
    }
}
