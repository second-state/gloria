//! Temporal.PlainTime.

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::{check_partial, prepare, time_from_fields, Fields, TIME_FIELDS};
use super::options::*;
use super::parse::{parse_iso, Format};
use super::round::*;
use super::{arg, class, create, create_nt, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainTimePrototype";

pub fn new_time(vm: &mut Vm, t: Time) -> Value {
    create(vm, PROTO, TemporalData::Time(t))
}

fn this_time(vm: &mut Vm, this: Value) -> JsResult<Time> {
    match tdata(vm, this) {
        Some(TemporalData::Time(t)) => Ok(t),
        _ => vm.type_err("The receiver is not a Temporal.PlainTime"),
    }
}

pub const TIME_GETTERS: [&str; 6] = ["hour", "minute", "second", "millisecond", "microsecond", "nanosecond"];

/// The value of the time getter with the index `i` in `TIME_GETTERS`.
pub fn time_field(t: Time, i: usize) -> Value {
    Value::int([t.hour, t.minute, t.second, t.ms, t.us, t.ns][i] as i32)
}

/// ToTemporalTime. `options` is the options argument; the function reads `overflow` from it at the correct step.
pub fn to_time(vm: &mut Vm, item: Value, options: Value) -> JsResult<Time> {
    if item.is_object() {
        let t = match tdata(vm, item) {
            Some(TemporalData::Time(t)) | Some(TemporalData::DateTime(_, t, _)) => Some(t),
            Some(TemporalData::Zoned(ns, tz, _)) => Some(tz.datetime_for(&vm.zones, ns).1),
            _ => None,
        };
        if let Some(t) = t {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            return Ok(t);
        }
        let f = prepare(vm, super::noniso::Calendar::Iso, item, TIME_FIELDS, None)?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        return time_from_fields(vm, &f, reject);
    }
    let Some(s) = item.as_str() else { return vm.type_err("A time must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::Time]) else { return vm.range_err("The time text is not correct") };
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    Ok(p.time.unwrap_or(MIDNIGHT))
}

/// ToTimeRecordOrMidnight.
pub fn to_time_or_midnight(vm: &mut Vm, item: Value) -> JsResult<Time> {
    if item.is_undefined() {
        return Ok(MIDNIGHT);
    }
    to_time(vm, item, Value::UNDEFINED)
}

/// The shared part of the `toString` methods with a time: read the three options in order.
pub fn read_to_string_options(vm: &mut Vm, opts: Opts) -> JsResult<(Option<u8>, Mode, UnitOpt)> {
    let digits = fractional_digits(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    Ok((digits, mode, smallest))
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainTime requires 'new'");
    }
    let mut v = [0.0; 6];
    for (i, slot) in v.iter_mut().enumerate() {
        if !arg(args, i).is_undefined() {
            *slot = to_int_trunc(vm, arg(args, i))?;
        }
    }
    let t = rg(vm, super::fields::regulate_time(v, true))?;
    create_nt(vm, nt, PROTO, TemporalData::Time(t))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let t = to_time(vm, arg(args, 0), arg(args, 1))?;
    Ok(new_time(vm, t))
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    let two = to_time(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::int(one.cmp(&two) as i32))
}

// ---- The prototype ----

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(time_field(this_time(vm, this)?, I))
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let (_, r) = balance_time(t.to_ns() + to_internal(&d).time);
    Ok(new_time(vm, r))
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let partial = prepare(vm, super::noniso::Calendar::Iso, arg(args, 0), TIME_FIELDS, None)?;
    let mut f = Fields::default();
    f.set_time(t);
    f.merge(super::noniso::Calendar::Iso, &partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = time_from_fields(vm, &f, reject)?;
    Ok(new_time(vm, r))
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let other = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::Time, &[], Unit::Nanosecond, Unit::Hour)?;
    let time = rg(vm, round_time_duration(other.to_ns() - t.to_ns(), s.inc, s.smallest, s.mode))?;
    let mut d = rg(vm, from_internal(&Internal { date: DateDuration::default(), time }, s.largest))?;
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
    let t = this_time(vm, this)?;
    let opts = round_to_param(vm, arg(args, 0), "smallestUnit")?;
    let inc = rounding_increment(vm, opts)?;
    let mode = rounding_mode(vm, opts, Mode::HalfExpand)?;
    let smallest = unit_option(vm, opts, "smallestUnit", true)?;
    validate_unit(vm, smallest, Group::Time, false, false)?;
    let UnitOpt::Unit(unit) = smallest else { return vm.range_err("The smallest unit is required") };
    validate_increment(vm, inc, unit.max_increment().unwrap_or(1), false)?;
    let (_, r) = round_time(t, inc, unit, mode);
    Ok(new_time(vm, r))
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let other = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(t == other))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let (digits, mode, smallest) = read_to_string_options(vm, opts)?;
    let o = to_string_precision(vm, digits, mode, smallest)?;
    let (_, r) = round_time(t, o.precision.inc, o.precision.unit, o.mode);
    Ok(vm.str(&time_string(r, o.precision.digits)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    Ok(vm.str(&time_string(t, Digits::Auto)))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "PlainTime", 0, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "compare", 2, compare);
    let getters: [NativeFn; 6] = [getter::<0>, getter::<1>, getter::<2>, getter::<3>, getter::<4>, getter::<5>];
    for (name, f) in TIME_GETTERS.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    for (name, len, f) in [
        ("add", 1, add as NativeFn),
        ("subtract", 1, subtract),
        ("with", 1, with),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<2>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
    ] {
        vm.method(proto, name, len, f);
    }
}
