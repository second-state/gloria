//! Temporal.Instant.

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::options::*;
use super::parse::{parse_iso, Format};
use super::round::*;
use super::timezone::{offset_string, to_time_zone, TimeZone};
use super::{arg, big_to_i128, class, create, create_nt, getp, i128_to_big, rg, tdata, value_of, TemporalData};
use crate::clock::Zones;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalInstantPrototype";

pub fn new_instant(vm: &mut Vm, ns: i128) -> JsResult<Value> {
    if !valid_epoch_ns(ns) {
        return vm.range_err("The instant is outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::Instant(ns)))
}

fn this_instant(vm: &mut Vm, this: Value) -> JsResult<i128> {
    match tdata(vm, this) {
        Some(TemporalData::Instant(ns)) => Ok(ns),
        _ => vm.type_err("The receiver is not a Temporal.Instant"),
    }
}

/// ToBigInt, then the check of the limits of an Instant.
pub fn epoch_ns_argument(vm: &mut Vm, v: Value) -> JsResult<i128> {
    let b = vm.to_bigint(v)?;
    match big_to_i128(&vm.big(b)).filter(|ns| valid_epoch_ns(*ns)) {
        Some(ns) => Ok(ns),
        None => vm.range_err("The instant is outside of the supported range"),
    }
}

pub fn from_epoch_ms(vm: &mut Vm, ms: f64) -> JsResult<Value> {
    if !ms.is_finite() || ms.fract() != 0.0 {
        return vm.range_err("The number of milliseconds must be an integer");
    }
    if ms.abs() > 8.64e15 {
        return vm.range_err("The instant is outside of the supported range");
    }
    new_instant(vm, ms as i128 * 1_000_000)
}

/// ToTemporalInstant.
pub fn to_instant(vm: &mut Vm, item: Value) -> JsResult<i128> {
    let mut item = item;
    if item.is_object() {
        match tdata(vm, item) {
            Some(TemporalData::Instant(ns)) | Some(TemporalData::Zoned(ns, _, _)) => return Ok(ns),
            _ => {}
        }
        item = vm.to_primitive(item, "string")?;
    }
    let Some(s) = item.as_str() else { return vm.type_err("An instant must be a string or a Temporal object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::Instant]) else { return vm.range_err("The instant text is not correct") };
    let offset = if p.z { 0 } else { p.offset.map(|o| o.ns as i128).unwrap_or(0) };
    let ns = utc_epoch_ns(IsoDate::new(p.year.unwrap_or(0), p.month, p.day), p.time.unwrap_or(MIDNIGHT)) - offset;
    if !valid_epoch_ns(ns) {
        return vm.range_err("The instant is outside of the supported range");
    }
    Ok(ns)
}

/// RoundTemporalInstant.
pub fn round_instant(ns: i128, inc: i128, unit: Unit, mode: Mode) -> i128 {
    round_as_if_positive(ns, inc * unit.ns(), mode)
}

/// FormatDateTimeUTCOffsetRounded.
pub fn rounded_offset_string(offset_ns: i128) -> String {
    offset_string(round_to_increment(offset_ns, 60_000_000_000, Mode::HalfExpand))
}

/// TemporalInstantToString.
pub fn instant_string(z: &Zones, ns: i128, tz: Option<TimeZone>, digits: Digits) -> String {
    let zone = tz.unwrap_or(TimeZone::Utc);
    let (date, time) = zone.datetime_for(z, ns);
    let text = datetime_string(date, time, digits, super::noniso::Calendar::Iso, ShowCalendar::Never);
    match tz {
        None => format!("{text}Z"),
        Some(tz) => format!("{text}{}", rounded_offset_string(tz.offset_ns(z, ns))),
    }
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.Instant requires 'new'");
    }
    let ns = epoch_ns_argument(vm, arg(args, 0))?;
    create_nt(vm, nt, PROTO, TemporalData::Instant(ns))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let ns = to_instant(vm, arg(args, 0))?;
    new_instant(vm, ns)
}

fn from_epoch_milliseconds(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let ms = vm.to_number(arg(args, 0))?;
    from_epoch_ms(vm, ms)
}

fn from_epoch_nanoseconds(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let ns = epoch_ns_argument(vm, arg(args, 0))?;
    new_instant(vm, ns)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_instant(vm, arg(args, 0))?;
    let two = to_instant(vm, arg(args, 1))?;
    Ok(Value::int(one.cmp(&two) as i32))
}

// ---- The prototype ----

fn epoch_milliseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    Ok(Value::num(ns.div_euclid(1_000_000) as f64))
}

fn epoch_nanoseconds(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    Ok(i128_to_big(vm, ns))
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    if default_largest(&d).is_date() {
        return vm.range_err("A duration with date units cannot be added to an instant");
    }
    let r = rg(vm, add_instant(ns, to_internal_24h(&d).time))?;
    new_instant(vm, r)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let other = to_instant(vm, arg(args, 0))?;
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::Time, &[], Unit::Nanosecond, Unit::Second)?;
    let internal = rg(vm, difference_instant(ns, other, s.inc, s.smallest, s.mode))?;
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
    let ns = this_instant(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "smallestUnit")?;
    let inc = rounding_increment(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::HalfExpand)?;
    let smallest = unit_option(vm, opts, "smallestUnit", true)?;
    validate_unit(vm, smallest, Group::Time, false, false)?;
    let UnitOpt::Unit(unit) = smallest else { return vm.range_err("The smallest unit is required") };
    validate_increment(vm, inc, NS_PER_DAY / unit.ns(), true)?;
    new_instant(vm, round_instant(ns, inc, unit, mode))
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let other = to_instant(vm, arg(args, 0))?;
    Ok(Value::bool(ns == other))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let digits = fractional_digits(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    let tz = match opts {
        Opts::Obj(o) => getp(vm, o, "timeZone")?,
        _ => Value::UNDEFINED,
    };
    let o = to_string_precision(vm, digits, mode, smallest)?;
    let tz = if tz.is_undefined() { None } else { Some(to_time_zone(vm, tz)?) };
    let rounded = round_instant(ns, o.precision.inc, o.precision.unit, o.mode);
    if !valid_epoch_ns(rounded) {
        return vm.range_err("The instant is outside of the supported range");
    }
    let text = instant_string(&vm.zones, rounded, tz, o.precision.digits);
    Ok(vm.str(&text))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let text = instant_string(&vm.zones, ns, None, Digits::Auto);
    Ok(vm.str(&text))
}

fn to_zoned_date_time_iso(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ns = this_instant(vm, this)?;
    let tz = to_time_zone(vm, arg(args, 0))?;
    Ok(create(vm, "TemporalZonedDateTimePrototype", TemporalData::Zoned(ns, tz, super::noniso::Calendar::Iso)))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "Instant", 1, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "fromEpochMilliseconds", 1, from_epoch_milliseconds);
    vm.method(c, "fromEpochNanoseconds", 1, from_epoch_nanoseconds);
    vm.method(c, "compare", 2, compare);
    vm.getter(proto, "epochMilliseconds", epoch_milliseconds);
    vm.getter(proto, "epochNanoseconds", epoch_nanoseconds);
    for (name, len, f) in [
        ("add", 1, add as NativeFn),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<0>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toZonedDateTimeISO", 1, to_zoned_date_time_iso),
    ] {
        vm.method(proto, name, len, f);
    }
}
