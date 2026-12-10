//! Temporal.ZonedDateTime. The time zone is `UTC` or a fixed offset (see `timezone.rs`).

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::*;
use super::instant::{epoch_ns_argument, new_instant, round_instant, rounded_offset_string};
use super::options::*;
use super::parse::{parse_iso, parse_offset, Format};
use super::plain_date::{date_field, new_date, DATE_GETTERS};
use super::plain_date_time::{new_date_time, round_options};
use super::plain_time::{new_time, time_field, to_time, TIME_GETTERS};
use super::round::*;
use super::timezone::*;
use super::{arg, class, create, create_nt, i128_to_big, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalZonedDateTimePrototype";

pub fn new_zoned(vm: &mut Vm, ns: i128, tz: TimeZone) -> JsResult<Value> {
    if !valid_epoch_ns(ns) {
        return vm.range_err("The instant is outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::Zoned(ns, tz)))
}

fn this_zdt(vm: &mut Vm, this: Value) -> JsResult<(i128, TimeZone)> {
    match tdata(vm, this) {
        Some(TemporalData::Zoned(ns, tz)) => Ok((ns, tz)),
        _ => vm.type_err("The receiver is not a Temporal.ZonedDateTime"),
    }
}

/// Read the three options of the conversion to a ZonedDateTime, in order.
fn read_options(vm: &mut Vm, options: Value, fallback: OffsetOption) -> JsResult<(OffsetOption, bool)> {
    let opts = options_object(vm, options)?;
    disambiguation(vm, opts)?;
    let offset = offset_option(vm, opts, fallback)?;
    let reject = overflow_reject(vm, opts)?;
    Ok((offset, reject))
}

/// ToTemporalZonedDateTime.
fn to_zoned(vm: &mut Vm, item: Value, options: Value) -> JsResult<(i128, TimeZone)> {
    let (date, time, tz, offset, option);
    let mut behaviour = OffsetBehaviour::Option;
    if item.is_object() {
        if let Some(TemporalData::Zoned(ns, tz)) = tdata(vm, item) {
            read_options(vm, options, OffsetOption::Reject)?;
            return Ok((ns, tz));
        }
        calendar_of_bag(vm, item)?;
        let f = prepare(vm, item, DATE_FIELDS | TIME_FIELDS | OFFSET | TIME_ZONE, Some(TIME_ZONE))?;
        let (o, reject) = read_options(vm, options, OffsetOption::Reject)?;
        option = o;
        let (d, t) = datetime_from_fields(vm, &f, reject)?;
        (date, time) = (d, Some(t));
        tz = f.time_zone.unwrap_or(TimeZone::Utc);
        offset = f.offset.as_deref().and_then(|s| parse_offset(s, true)).map(|o| o.ns as i128);
    } else {
        let Some(s) = item.as_str() else { return vm.type_err("A zoned date and time must be a string or an object") };
        let s = vm.heap.str_to_rust(s);
        let Some(p) = parse_iso(&s, &[Format::Zoned]) else { return vm.range_err("The zoned date and time text is not correct") };
        tz = from_identifier(vm, p.tz.as_deref().unwrap_or(""))?;
        offset = p.offset.map(|o| o.ns as i128);
        if p.z {
            behaviour = OffsetBehaviour::Exact;
        }
        canonicalize_calendar(vm, p.calendar.as_deref().unwrap_or("iso8601"))?;
        option = read_options(vm, options, OffsetOption::Reject)?.0;
        date = IsoDate::new(p.year.unwrap_or(0), p.month, p.day);
        time = p.time;
    }
    if behaviour == OffsetBehaviour::Option && offset.is_none() {
        behaviour = OffsetBehaviour::Wall;
    }
    let ns = rg(vm, interpret_offset(date, time, behaviour, offset.unwrap_or(0), tz, option))?;
    Ok((ns, tz))
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.ZonedDateTime requires 'new'");
    }
    let ns = epoch_ns_argument(vm, arg(args, 0))?;
    let Some(s) = arg(args, 1).as_str() else { return vm.type_err("The time zone must be a string") };
    let s = vm.heap.str_to_rust(s);
    let tz = from_identifier(vm, &s)?;
    calendar_argument(vm, arg(args, 2))?;
    create_nt(vm, nt, PROTO, TemporalData::Zoned(ns, tz))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = to_zoned(vm, arg(args, 0), arg(args, 1))?;
    new_zoned(vm, ns, tz)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    let two = to_zoned(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::int(one.0.cmp(&two.0) as i32))
}

// ---- The prototype ----

fn date_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    Ok(date_field(vm, tz.datetime_for(ns).0, I))
}

fn time_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    Ok(time_field(tz.datetime_for(ns).1, I))
}

fn time_zone_id(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, tz) = this_zdt(vm, this)?;
    Ok(vm.str(&tz.id()))
}

fn epoch_milliseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _) = this_zdt(vm, this)?;
    Ok(Value::num(ns.div_euclid(1_000_000) as f64))
}

fn epoch_nanoseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _) = this_zdt(vm, this)?;
    Ok(i128_to_big(vm, ns))
}

fn hours_in_day(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let today = tz.datetime_for(ns).0;
    let start = rg(vm, tz.start_of_day(today))?;
    let end = rg(vm, tz.start_of_day(today.add_days(1)))?;
    Ok(Value::num(total_time(end - start, Unit::Hour)))
}

fn offset_nanoseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, tz) = this_zdt(vm, this)?;
    Ok(Value::num(tz.offset_ns() as f64))
}

fn offset(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, tz) = this_zdt(vm, this)?;
    Ok(vm.str(&offset_string(tz.offset_ns())))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let (date, time) = tz.datetime_for(ns);
    let mut f = Fields::from_date(date);
    f.set_time(time);
    f.offset = Some(offset_string(tz.offset_ns()));
    let partial = prepare(vm, arg(args, 0), DATE_FIELDS | TIME_FIELDS | OFFSET, None)?;
    f.merge(&partial);
    let (option, reject) = read_options(vm, arg(args, 1), OffsetOption::Prefer)?;
    let (d, t) = datetime_from_fields(vm, &f, reject)?;
    let offset_ns = f.offset.as_deref().and_then(|s| parse_offset(s, true)).map(|o| o.ns as i128).unwrap_or(0);
    let r = rg(vm, interpret_offset(d, Some(t), OffsetBehaviour::Option, offset_ns, tz, option))?;
    new_zoned(vm, r, tz)
}

fn with_plain_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let date = tz.datetime_for(ns).0;
    let r = if arg(args, 0).is_undefined() {
        rg(vm, tz.start_of_day(date))?
    } else {
        let t = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
        rg(vm, tz.epoch_ns_for(date, t))?
    };
    new_zoned(vm, r, tz)
}

fn with_time_zone(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, _) = this_zdt(vm, this)?;
    let tz = to_time_zone(vm, arg(args, 0))?;
    new_zoned(vm, ns, tz)
}

fn with_calendar(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    to_calendar(vm, arg(args, 0))?;
    new_zoned(vm, ns, tz)
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = rg(vm, add_zoned(ns, tz, &to_internal(&d), reject))?;
    new_zoned(vm, r, tz)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let (other, other_tz) = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::DateTime, &[], Unit::Nanosecond, Unit::Hour)?;
    let mut d;
    if !s.largest.is_date() {
        let internal = rg(vm, difference_instant(ns, other, s.inc, s.smallest, s.mode))?;
        d = rg(vm, from_internal(&internal, s.largest))?;
    } else {
        if tz != other_tz {
            return vm.range_err("A difference in days or larger units needs the same time zone");
        }
        if ns == other {
            return new_duration(vm, [0.0; 10]);
        }
        let internal = rg(vm, difference_zoned_rounded(ns, other, tz, s.largest, s.inc, s.smallest, s.mode))?;
        d = rg(vm, from_internal(&internal, Unit::Hour))?;
    }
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
    let (ns, tz) = this_zdt(vm, this)?;
    let (inc, mode, unit) = round_options(vm, arg(args, 0))?;
    if unit == Unit::Nanosecond && inc == 1 {
        return new_zoned(vm, ns, tz);
    }
    let (date, time) = tz.datetime_for(ns);
    let r = if unit == Unit::Day {
        let start = rg(vm, tz.start_of_day(date))?;
        let end = rg(vm, tz.start_of_day(date.add_days(1)))?;
        round_to_increment(ns - start, end - start, mode) + start
    } else {
        let (d, t) = round_datetime(date, time, inc, unit, mode);
        rg(vm, interpret_offset(d, Some(t), OffsetBehaviour::Option, tz.offset_ns(), tz, OffsetOption::Prefer))?
    };
    new_zoned(vm, r, tz)
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let zdt = this_zdt(vm, this)?;
    let other = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(zdt == other))
}

/// TemporalZonedDateTimeToString.
fn zoned_string(ns: i128, tz: TimeZone, digits: Digits, show: ShowCalendar, show_tz: usize, show_offset: bool) -> String {
    let (date, time) = tz.datetime_for(ns);
    let mut s = datetime_string(date, time, digits, ShowCalendar::Never);
    if show_offset {
        s.push_str(&rounded_offset_string(tz.offset_ns()));
    }
    match show_tz {
        0 => s.push_str(&format!("[{}]", tz.id())),
        2 => s.push_str(&format!("[!{}]", tz.id())),
        _ => {}
    }
    s + calendar_annotation(show)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    let digits = fractional_digits(vm, opts)?;
    let show_offset = choice(vm, opts, "offset", &["auto", "never"], 0)? == 0;
    let mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    let show_tz = choice(vm, opts, "timeZoneName", &["auto", "never", "critical"], 0)?;
    let o = to_string_precision(vm, digits, mode, smallest)?;
    let rounded = round_instant(ns, o.precision.inc, o.precision.unit, o.mode);
    Ok(vm.str(&zoned_string(rounded, tz, o.precision.digits, show, show_tz, show_offset)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    Ok(vm.str(&zoned_string(ns, tz, Digits::Auto, ShowCalendar::Auto, 0, true)))
}

fn start_of_day(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let r = rg(vm, tz.start_of_day(tz.datetime_for(ns).0))?;
    new_zoned(vm, r, tz)
}

fn get_time_zone_transition(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    this_zdt(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "direction")?;
    match string_option(vm, opts, "direction")?.as_deref() {
        Some("next" | "previous") => {}
        Some(_) => return vm.range_err("The direction must be next or previous"),
        None => return vm.range_err("The option direction is required"),
    }
    // UTC and the fixed offsets have no transitions.
    Ok(Value::NULL)
}

fn to_instant(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _) = this_zdt(vm, this)?;
    new_instant(vm, ns)
}

fn to_plain_date(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    new_date(vm, tz.datetime_for(ns).0)
}

fn to_plain_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    Ok(new_time(vm, tz.datetime_for(ns).1))
}

fn to_plain_date_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz) = this_zdt(vm, this)?;
    let (d, t) = tz.datetime_for(ns);
    new_date_time(vm, d, t)
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "ZonedDateTime", 2, ctor, PROTO);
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
    for (name, f) in [
        ("timeZoneId", time_zone_id as NativeFn),
        ("epochMilliseconds", epoch_milliseconds),
        ("epochNanoseconds", epoch_nanoseconds),
        ("hoursInDay", hours_in_day),
        ("offsetNanoseconds", offset_nanoseconds),
        ("offset", offset),
    ] {
        vm.getter(proto, name, f);
    }
    for (name, len, f) in [
        ("with", 1, with as NativeFn),
        ("withPlainTime", 0, with_plain_time),
        ("withTimeZone", 1, with_time_zone),
        ("withCalendar", 1, with_calendar),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, to_json),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("startOfDay", 0, start_of_day),
        ("getTimeZoneTransition", 1, get_time_zone_transition),
        ("toInstant", 0, to_instant),
        ("toPlainDate", 0, to_plain_date),
        ("toPlainTime", 0, to_plain_time),
        ("toPlainDateTime", 0, to_plain_date_time),
    ] {
        vm.method(proto, name, len, f);
    }
}
