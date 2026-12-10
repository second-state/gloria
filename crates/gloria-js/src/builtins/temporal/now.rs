//! Temporal.Now. The clock of the host gives the time and the system time zone (`clock.rs`).

use super::plain_date::new_date;
use super::plain_date_time::new_date_time;
use super::plain_time::new_time;
use super::timezone::{from_identifier, to_time_zone, TimeZone};
use super::zoned_date_time::new_zoned;
use super::{arg, tag};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// SystemUTCEpochNanoseconds.
fn system_ns(vm: &Vm) -> i128 {
    vm.zones.clock.now()
}

/// SystemTimeZoneIdentifier, as a time zone.
pub fn system_time_zone(vm: &mut Vm) -> JsResult<TimeZone> {
    let id = vm.zones.clock.time_zone();
    from_identifier(vm, &id)
}

fn zone_argument(vm: &mut Vm, v: Value) -> JsResult<TimeZone> {
    if v.is_undefined() {
        return system_time_zone(vm);
    }
    to_time_zone(vm, v)
}

fn time_zone_id(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let tz = system_time_zone(vm)?;
    let id = tz.id(&vm.zones);
    Ok(vm.str(&id))
}

fn instant(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let ns = system_ns(vm);
    super::instant::new_instant(vm, ns)
}

fn plain_date_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    let (d, t) = tz.datetime_for(&vm.zones, system_ns(vm));
    new_date_time(vm, d, t, super::noniso::Calendar::Iso)
}

fn zoned_date_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    let ns = system_ns(vm);
    new_zoned(vm, ns, tz, super::noniso::Calendar::Iso)
}

fn plain_date_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    let date = tz.datetime_for(&vm.zones, system_ns(vm)).0;
    new_date(vm, date, super::noniso::Calendar::Iso)
}

fn plain_time_iso(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let tz = zone_argument(vm, arg(args, 0))?;
    let time = tz.datetime_for(&vm.zones, system_ns(vm)).1;
    Ok(new_time(vm, time))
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
