//! Temporal: dates and times for JavaScript.
//!
//! Limits of this implementation:
//! - The only calendar is `iso8601`. Another calendar identifier gives a RangeError.
//! - The time zones are `UTC` and the fixed offsets (`+01:00`). The engine has no time zone database.
//!   A named time zone reports "not implemented". It never gives a wrong result.
//! - `toLocaleString` gives the same text as `toString`.
//!
//! The records hold plain numbers. Totals of nanoseconds are `i128`, never `f64`.

/// A list of the instances of a getter function with a constant index.
macro_rules! fns {
    ($f:ident; $($i:literal),*) => {
        [$($f::<$i> as NativeFn),*]
    };
}

mod calendar;
mod diff;
mod duration;
mod fields;
mod instant;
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

use calendar::{IsoDate, Time};
use timezone::TimeZone;

/// The internal slots of a Temporal object. The calendar is always `iso8601`, thus it is not here.
#[derive(Clone, Copy)]
pub enum TemporalData {
    /// Epoch nanoseconds.
    Instant(i128),
    /// Years, months, weeks, days, hours, minutes, seconds, milliseconds, microseconds, nanoseconds.
    Duration([f64; 10]),
    Date(IsoDate),
    Time(Time),
    DateTime(IsoDate, Time),
    YearMonth(IsoDate),
    MonthDay(IsoDate),
    Zoned(i128, TimeZone),
}

/// The result of a function that can give a RangeError. The text is the message.
type R<T> = Result<T, &'static str>;

fn rg<T>(vm: &mut Vm, r: R<T>) -> JsResult<T> {
    match r {
        Ok(v) => Ok(v),
        Err(m) => vm.range_err(m),
    }
}

fn tdata(vm: &Vm, v: Value) -> Option<TemporalData> {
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
