//! Temporal: dates and times for JavaScript.
//!
//! Limits of this implementation:
//! - The calendars are in `noniso.rs`. The Chinese and Dangi calendars have data for the years 1899 to 2100 and
//!   1899 to 2050. A date outside of these years reports "not implemented".
//! - The engine knows the time zones `UTC` and the fixed offsets (`+01:00`). The rules of a named time zone come
//!   from the host (`clock.rs`). Without them a named time zone reports "not implemented". It never gives a wrong result.
//! - `toLocaleString` gives the same text as `toString`.
//!
//! The records hold plain numbers. Totals of nanoseconds are `i128`, never `f64`.

/// A list of the instances of a getter function with a constant index.
macro_rules! fns {
    ($f:ident; $($i:literal),*) => {
        [$($f::<$i> as NativeFn),*]
    };
}

mod caldata;
mod calendar;
mod diff;
mod duration;
mod fields;
mod instant;
mod noniso;
mod now;
mod options;
mod parse;
mod plain_date;
mod plain_date_time;
mod plain_month_day;
mod plain_time;
mod plain_year_month;
mod round;
mod timezone;
mod zoned_date_time;

use crate::bigint::BigInt;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

pub(crate) use calendar::{datetime_from_epoch_ns, IsoDate, Time};
pub(crate) use noniso::Calendar;
pub(crate) use now::system_time_zone;
pub(crate) use timezone::{from_identifier as time_zone_from_identifier, TimeZone};

/// The identifiers of the calendars, without the second names.
pub(crate) fn calendar_ids() -> impl Iterator<Item = &'static str> {
    noniso::CALENDARS.iter().map(|c| c.id())
}

/// The internal slots of a Temporal object. A date is an ISO 8601 date. The calendar gives the fields of the date.
#[derive(Clone, Copy)]
pub enum TemporalData {
    /// Epoch nanoseconds.
    Instant(i128),
    /// Years, months, weeks, days, hours, minutes, seconds, milliseconds, microseconds, nanoseconds.
    Duration([f64; 10]),
    Date(IsoDate, Calendar),
    Time(Time),
    DateTime(IsoDate, Time, Calendar),
    YearMonth(IsoDate, Calendar),
    MonthDay(IsoDate, Calendar),
    Zoned(i128, TimeZone, Calendar),
}

/// The result of a function that can give a RangeError. The text is the message.
type R<T> = Result<T, &'static str>;

fn rg<T>(vm: &mut Vm, r: R<T>) -> JsResult<T> {
    match r {
        Ok(v) => Ok(v),
        Err(noniso::NO_DATA) => vm.unsupported(noniso::NO_DATA),
        Err(m) => vm.range_err(m),
    }
}

pub(crate) fn tdata(vm: &Vm, v: Value) -> Option<TemporalData> {
    match &vm.heap.obj(v.as_obj()?).kind {
        ObjectKind::Temporal(d) => Some(**d),
        _ => None,
    }
}

/// Create a Temporal object with the prototype from the realm.
fn create(vm: &mut Vm, proto: &'static str, d: TemporalData) -> Value {
    let p = vm.realm.intrinsics[proto];
    Value::obj(vm.heap.alloc_object(Value::obj(p), ObjectKind::Temporal(Box::new(d))))
}

/// Create a Temporal object with the prototype from `new_target`.
fn create_nt(vm: &mut Vm, new_target: Value, proto: &'static str, d: TemporalData) -> JsResult<Value> {
    let p = vm.realm.intrinsics[proto];
    Ok(Value::obj(vm.create_from_ctor(new_target, p, ObjectKind::Temporal(Box::new(d)))?))
}

fn getp(vm: &mut Vm, o: Value, name: &str) -> JsResult<Value> {
    let k = vm.key(name);
    vm.get_v(o, k)
}

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).copied().unwrap_or(Value::UNDEFINED)
}

/// Create a constructor and its prototype, and attach the constructor to the `Temporal` object.
fn class(vm: &mut Vm, temporal: ObjId, name: &str, length: u32, ctor: NativeFn, proto_key: &'static str) -> (ObjId, ObjId) {
    let proto = vm.new_object();
    vm.realm.intrinsics.insert(proto_key, proto);
    let c = vm.make_native(name, length, ctor, true);
    vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
    tag(vm, proto, &format!("Temporal.{name}"));
    vm.data(temporal, name, Value::obj(c), WC);
    (c, proto)
}

fn tag(vm: &mut Vm, o: ObjId, text: &str) {
    let t = vm.str(text);
    let sym = vm.realm.sym_to_string_tag;
    vm.heap.add_prop(o, PropKey::Symbol(sym), CONFIGURABLE, t, Value::UNDEFINED);
}

/// `valueOf` of each Temporal type.
fn value_of(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.type_err("A Temporal object has no primitive value. Use compare() or equals()")
}

/// The value of a BigInt, when it is small enough for the limits of Temporal.
fn big_to_i128(b: &BigInt) -> Option<i128> {
    if b.bit_length() > 120 {
        return None;
    }
    b.to_string_radix(10).parse().ok()
}

fn i128_to_big(vm: &mut Vm, v: i128) -> Value {
    let text: Vec<u16> = v.to_string().encode_utf16().collect();
    let b = BigInt::from_js_string(&text).expect("a decimal integer");
    vm.new_bigint(b)
}

pub(crate) fn instant_from_epoch_ms(vm: &mut Vm, ms: f64) -> JsResult<Value> {
    instant::from_epoch_ms(vm, ms)
}

/// ToTemporalDuration, for `Intl.DurationFormat`: the ten fields of a duration string or of a `Temporal.Duration`.
pub(crate) fn duration_fields(vm: &mut Vm, item: Value) -> JsResult<[f64; 10]> {
    duration::to_duration(vm, item)
}

/// The UTC offset of the system time zone at a time value of `Date`, in milliseconds.
pub(crate) fn system_offset_ms(vm: &mut Vm, t: f64) -> JsResult<f64> {
    let tz = now::system_time_zone(vm)?;
    Ok((tz.offset_ns(&vm.zones, t as i128 * 1_000_000) / 1_000_000) as f64)
}

/// The time value of a local time in the system time zone: the `UTC(t)` of ECMA-262. In a gap, the offset is
/// the offset before the gap. In an overlap, the result is the first of the two instants.
pub(crate) fn system_utc_ms(vm: &mut Vm, t: f64) -> JsResult<f64> {
    let tz = now::system_time_zone(vm)?;
    if !matches!(tz, TimeZone::Named(_)) {
        return Ok(t - (tz.offset_ns(&vm.zones, 0) / 1_000_000) as f64);
    }
    // A local time this far from the limit cannot give a time value in the permitted range.
    if !t.is_finite() || t.abs() > 8.64e15 + 2.0 * 86_400_000.0 {
        return Ok(f64::NAN);
    }
    let (date, time) = calendar::datetime_from_epoch_ns(t.floor() as i128 * 1_000_000);
    match tz.epoch_ns_for(&vm.zones, date, time, timezone::Disambiguation::Compatible) {
        Ok(ns) => Ok(ns.div_euclid(1_000_000) as f64),
        Err(_) => Ok(f64::NAN),
    }
}

pub fn install(vm: &mut Vm) {
    let temporal = vm.new_object();
    tag(vm, temporal, "Temporal");
    duration::install(vm, temporal);
    instant::install(vm, temporal);
    plain_time::install(vm, temporal);
    plain_date::install(vm, temporal);
    plain_date_time::install(vm, temporal);
    plain_year_month::install(vm, temporal);
    plain_month_day::install(vm, temporal);
    zoned_date_time::install(vm, temporal);
    now::install(vm, temporal);
    let g = vm.realm.global;
    vm.data(g, "Temporal", Value::obj(temporal), WC);
}
