//! Temporal.Now. The system time zone is UTC, as for `Date`. The host will supply the clock and the time zone later.

use super::plain_date::new_date;
use super::plain_date_time::new_date_time;
use super::plain_time::new_time;
use super::timezone::{to_time_zone, TimeZone};
use super::zoned_date_time::new_zoned;
use super::{arg, tag};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// SystemUTCEpochNanoseconds.
fn system_ns() -> i128 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

fn zone_argument(vm: &mut Vm, v: Value) -> JsResult<TimeZone> {
    if v.is_undefined() {
        return Ok(TimeZone::Utc);
    }
    to_time_zone(vm, v)
}

fn time_zone_id(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(vm.str("UTC"))
}

fn instant(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    super::instant::new_instant(vm, system_ns())
}

fn plain_date_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    let (d, t) = tz.datetime_for(system_ns());
    new_date_time(vm, d, t)
}

fn zoned_date_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    new_zoned(vm, system_ns(), tz)
}

fn plain_date_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    new_date(vm, tz.datetime_for(system_ns()).0)
}

fn plain_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    Ok(new_time(vm, tz.datetime_for(system_ns()).1))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let now = vm.new_object();
    tag(vm, now, "Temporal.Now");
    for (name, f) in [
        ("timeZoneId", time_zone_id as NativeFn),
        ("instant", instant),
        ("plainDateTimeISO", plain_date_time_iso),
        ("zonedDateTimeISO", zoned_date_time_iso),
        ("plainDateISO", plain_date_iso),
        ("plainTimeISO", plain_time_iso),
    ] {
        vm.method(now, name, 0, f);
    }
    vm.data(temporal, "Now", Value::obj(now), WC);
}
