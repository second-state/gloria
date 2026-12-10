//! Temporal.ZonedDateTime. The time zone is `UTC`, a fixed offset, or a name from the host (see `timezone.rs`).

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::*;
use super::noniso::Calendar;
use super::instant::{epoch_ns_argument, new_instant, round_instant, rounded_offset_string};
use super::options::*;
use super::parse::{parse_iso, parse_offset, Format};
use super::plain_date::{date_field, new_date, DATE_GETTERS};
use super::plain_date_time::{new_date_time, round_options};
use super::plain_time::{new_time, time_field, to_time, TIME_GETTERS};
use super::round::*;
use super::timezone::*;
use super::{arg, class, create, create_nt, i128_to_big, rg, tdata, value_of, TemporalData};
use crate::clock::Zones;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalZonedDateTimePrototype";

pub fn new_zoned(vm: &mut Vm, ns: i128, tz: TimeZone, cal: Calendar) -> JsResult<Value> {
    if !valid_epoch_ns(ns) {
        return vm.range_err("The instant is outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::Zoned(ns, tz, cal)))
}

fn this_zdt(vm: &mut Vm, this: Value) -> JsResult<(i128, TimeZone, Calendar)> {
    match tdata(vm, this) {
        Some(TemporalData::Zoned(ns, tz, c)) => Ok((ns, tz, c)),
        _ => vm.type_err("The receiver is not a Temporal.ZonedDateTime"),
    }
}

/// Read the three options of the conversion to a ZonedDateTime, in order.
fn read_options(vm: &mut Vm, options: Value, fallback: OffsetOption) -> JsResult<(Disambiguation, OffsetOption, bool)> {
    let opts = options_object(vm, options)?;
    let disambiguation = disambiguation(vm, opts)?;
    let offset = offset_option(vm, opts, fallback)?;
    let reject = overflow_reject(vm, opts)?;
    Ok((disambiguation, offset, reject))
}

/// ToTemporalZonedDateTime.
fn to_zoned(vm: &mut Vm, item: Value, options: Value) -> JsResult<(i128, TimeZone, Calendar)> {
    let (date, time, tz, offset, option, disambiguation, cal);
    let mut behaviour = OffsetBehaviour::Option;
    let mut match_minutes = false;
    if item.is_object() {
        if let Some(TemporalData::Zoned(ns, tz, c)) = tdata(vm, item) {
            read_options(vm, options, OffsetOption::Reject)?;
            return Ok((ns, tz, c));
        }
        cal = calendar_of_bag(vm, item)?;
        let f = prepare(vm, cal, item, DATE_FIELDS | TIME_FIELDS | OFFSET | TIME_ZONE, Some(TIME_ZONE))?;
        let (d, o, reject) = read_options(vm, options, OffsetOption::Reject)?;
        (disambiguation, option) = (d, o);
        let (d, t) = datetime_from_fields(vm, cal, &f, reject)?;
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
        cal = calendar_of_text(vm, &p.calendar)?;
        (disambiguation, option, _) = read_options(vm, options, OffsetOption::Reject)?;
        // An offset with seconds in the text must agree exactly.
        match_minutes = !p.offset.is_some_and(|o| o.has_seconds);
        date = IsoDate::new(p.year.unwrap_or(0), p.month, p.day);
        time = p.time;
    }
    if behaviour == OffsetBehaviour::Option && offset.is_none() {
        behaviour = OffsetBehaviour::Wall;
    }
    let ns = rg(vm, interpret_offset(&vm.zones, date, time, behaviour, offset.unwrap_or(0), tz, disambiguation, option, match_minutes))?;
    Ok((ns, tz, cal))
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
    let cal = calendar_argument(vm, arg(args, 2))?;
    create_nt(vm, nt, PROTO, TemporalData::Zoned(ns, tz, cal))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = to_zoned(vm, arg(args, 0), arg(args, 1))?;
    new_zoned(vm, ns, tz, cal)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    let two = to_zoned(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::int(one.0.cmp(&two.0) as i32))
}

// ---- The prototype ----

fn date_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let date = tz.datetime_for(&vm.zones, ns).0;
    date_field(vm, cal, date, I)
}

fn time_getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    Ok(time_field(tz.datetime_for(&vm.zones, ns).1, I))
}

fn time_zone_id(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, tz, _) = this_zdt(vm, this)?;
    let id = tz.id(&vm.zones);
    Ok(vm.str(&id))
}

fn epoch_milliseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _, _) = this_zdt(vm, this)?;
    Ok(Value::num(ns.div_euclid(1_000_000) as f64))
}

fn epoch_nanoseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _, _) = this_zdt(vm, this)?;
    Ok(i128_to_big(vm, ns))
}

fn hours_in_day(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    let today = tz.datetime_for(&vm.zones, ns).0;
    let start = rg(vm, tz.start_of_day(&vm.zones, today))?;
    let end = rg(vm, tz.start_of_day(&vm.zones, today.add_days(1)))?;
    Ok(Value::num(total_time(end - start, Unit::Hour)))
}

fn offset_nanoseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    Ok(Value::num(tz.offset_ns(&vm.zones, ns) as f64))
}

fn offset(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    let text = offset_string(tz.offset_ns(&vm.zones, ns));
    Ok(vm.str(&text))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let (date, time) = tz.datetime_for(&vm.zones, ns);
    let mut f = date_fields(vm, cal, date)?;
    f.set_time(time);
    f.offset = Some(offset_string(tz.offset_ns(&vm.zones, ns)));
    let partial = prepare(vm, cal, arg(args, 0), DATE_FIELDS | TIME_FIELDS | OFFSET, None)?;
    f.merge(cal, &partial);
    let (disambiguation, option, reject) = read_options(vm, arg(args, 1), OffsetOption::Prefer)?;
    let (d, t) = datetime_from_fields(vm, cal, &f, reject)?;
    let offset_ns = f.offset.as_deref().and_then(|s| parse_offset(s, true)).map(|o| o.ns as i128).unwrap_or(0);
    let r = rg(vm, interpret_offset(&vm.zones, d, Some(t), OffsetBehaviour::Option, offset_ns, tz, disambiguation, option, false))?;
    new_zoned(vm, r, tz, cal)
}

fn with_plain_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let date = tz.datetime_for(&vm.zones, ns).0;
    let r = if arg(args, 0).is_undefined() {
        rg(vm, tz.start_of_day(&vm.zones, date))?
    } else {
        let t = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
        rg(vm, tz.epoch_ns_for(&vm.zones, date, t, Disambiguation::Compatible))?
    };
    new_zoned(vm, r, tz, cal)
}

fn with_time_zone(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, _, cal) = this_zdt(vm, this)?;
    let tz = to_time_zone(vm, arg(args, 0))?;
    new_zoned(vm, ns, tz, cal)
}

fn with_calendar(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    let cal = to_calendar(vm, arg(args, 0))?;
    new_zoned(vm, ns, tz, cal)
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = rg(vm, add_zoned(&vm.zones, cal, ns, tz, &to_internal(&d), reject))?;
    new_zoned(vm, r, tz, cal)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let (other, other_tz, other_cal) = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    if cal != other_cal {
        return vm.range_err("The two dates have different calendars");
    }
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::DateTime, &[], Unit::Nanosecond, Unit::Hour)?;
    let mut d;
    if !s.largest.is_date() {
        let internal = rg(vm, difference_instant(ns, other, s.inc, s.smallest, s.mode))?;
        d = rg(vm, from_internal(&internal, s.largest))?;
    } else {
        if !tz.same(&vm.zones, other_tz) {
            return vm.range_err("A difference in days or larger units needs the same time zone");
        }
        if ns == other {
            return new_duration(vm, [0.0; 10]);
        }
        let internal = rg(vm, difference_zoned_rounded(&vm.zones, cal, ns, other, tz, s.largest, s.inc, s.smallest, s.mode))?;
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
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let (inc, mode, unit) = round_options(vm, arg(args, 0))?;
    if unit == Unit::Nanosecond && inc == 1 {
        return new_zoned(vm, ns, tz, cal);
    }
    let (date, time) = tz.datetime_for(&vm.zones, ns);
    let r = if unit == Unit::Day {
        // The result is always the start of this day or the start of the next day. When midnight occurs two times,
        // the instant can be after the start of the next day.
        let start = rg(vm, tz.start_of_day(&vm.zones, date))?;
        let end = rg(vm, tz.start_of_day(&vm.zones, date.add_days(1)))?;
        if pick_r2(unsigned_mode(mode, false), ns == start, ((ns - start) * 2).cmp(&(end - start)), true) {
            end
        } else {
            start
        }
    } else {
        let (d, t) = round_datetime(date, time, inc, unit, mode);
        let offset = tz.offset_ns(&vm.zones, ns);
        rg(vm, interpret_offset(&vm.zones, d, Some(t), OffsetBehaviour::Option, offset, tz, Disambiguation::Compatible, OffsetOption::Prefer, false))?
    };
    new_zoned(vm, r, tz, cal)
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let (other, other_tz, other_cal) = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(ns == other && tz.same(&vm.zones, other_tz) && cal == other_cal))
}

/// TemporalZonedDateTimeToString.
#[allow(clippy::too_many_arguments)]
fn zoned_string(z: &Zones, ns: i128, tz: TimeZone, cal: Calendar, digits: Digits, show: ShowCalendar, show_tz: usize, show_offset: bool) -> String {
    let (date, time) = tz.datetime_for(z, ns);
    let mut s = datetime_string(date, time, digits, cal, ShowCalendar::Never);
    if show_offset {
        s.push_str(&rounded_offset_string(tz.offset_ns(z, ns)));
    }
    match show_tz {
        0 => s.push_str(&format!("[{}]", tz.id(z))),
        2 => s.push_str(&format!("[!{}]", tz.id(z))),
        _ => {}
    }
    s + &calendar_annotation(cal, show)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    let digits = fractional_digits(vm, opts)?;
    let show_offset = choice(vm, opts, "offset", &["auto", "never"], 0)? == 0;
    let mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    let show_tz = choice(vm, opts, "timeZoneName", &["auto", "never", "critical"], 0)?;
    let o = to_string_precision(vm, digits, mode, smallest)?;
    let rounded = round_instant(ns, o.precision.inc, o.precision.unit, o.mode);
    let text = zoned_string(&vm.zones, rounded, tz, cal, o.precision.digits, show, show_tz, show_offset);
    Ok(vm.str(&text))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let text = zoned_string(&vm.zones, ns, tz, cal, Digits::Auto, ShowCalendar::Auto, 0, true);
    Ok(vm.str(&text))
}

fn start_of_day(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let date = tz.datetime_for(&vm.zones, ns).0;
    let r = rg(vm, tz.start_of_day(&vm.zones, date))?;
    new_zoned(vm, r, tz, cal)
}

fn get_time_zone_transition(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "direction")?;
    let next = match string_option(vm, opts, "direction")?.as_deref() {
        Some("next") => true,
        Some("previous") => false,
        Some(_) => return vm.range_err("The direction must be next or previous"),
        None => return vm.range_err("The option direction is required"),
    };
    // UTC and the fixed offsets have no transitions.
    match tz.transition(&vm.zones, ns, next) {
        Some(t) => new_zoned(vm, t, tz, cal),
        None => Ok(Value::NULL),
    }
}

fn to_instant(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, _, _) = this_zdt(vm, this)?;
    new_instant(vm, ns)
}

fn to_plain_date(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let date = tz.datetime_for(&vm.zones, ns).0;
    new_date(vm, date, cal)
}

fn to_plain_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, _) = this_zdt(vm, this)?;
    let time = tz.datetime_for(&vm.zones, ns).1;
    Ok(new_time(vm, time))
}

fn to_plain_date_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ns, tz, cal) = this_zdt(vm, this)?;
    let (d, t) = tz.datetime_for(&vm.zones, ns);
    new_date_time(vm, d, t, cal)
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
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<6>),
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
