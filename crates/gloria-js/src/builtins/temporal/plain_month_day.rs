//! Temporal.PlainMonthDay. The record is an ISO date with the reference year.

use super::calendar::*;
use super::fields::*;
use super::options::*;
use super::parse::{parse_iso, Format};
use super::plain_date::{date_field, new_date};
use super::{arg, class, create, create_nt, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainMonthDayPrototype";

fn new_month_day(vm: &mut Vm, d: IsoDate) -> Value {
    create(vm, PROTO, TemporalData::MonthDay(d))
}

fn this_md(vm: &mut Vm, this: Value) -> JsResult<IsoDate> {
    match tdata(vm, this) {
        Some(TemporalData::MonthDay(d)) => Ok(d),
        _ => vm.type_err("The receiver is not a Temporal.PlainMonthDay"),
    }
}

/// The fields of a month and day: the month code and the day.
fn md_fields(d: IsoDate) -> Fields {
    Fields { month_code: Some(d.month as f64), day: Some(d.day as f64), ..Default::default() }
}

/// ToTemporalMonthDay.
fn to_month_day(vm: &mut Vm, item: Value, options: Value) -> JsResult<IsoDate> {
    if item.is_object() {
        if let Some(TemporalData::MonthDay(d)) = tdata(vm, item) {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            return Ok(d);
        }
        calendar_of_bag(vm, item)?;
        let f = prepare(vm, item, DATE_FIELDS, Some(0))?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        return month_day_from_fields(vm, &f, reject);
    }
    let Some(s) = item.as_str() else { return vm.type_err("A month and day must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::MonthDay]) else { return vm.range_err("The month and day text is not correct") };
    canonicalize_calendar(vm, p.calendar.as_deref().unwrap_or("iso8601"))?;
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    Ok(IsoDate::new(1972, p.month, p.day))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainMonthDay requires 'new'");
    }
    let m = to_int_trunc(vm, arg(args, 0))?;
    let day = to_int_trunc(vm, arg(args, 1))?;
    calendar_argument(vm, arg(args, 2))?;
    let y = if arg(args, 3).is_undefined() { 1972.0 } else { to_int_trunc(vm, arg(args, 3))? };
    let d = rg(vm, regulate_date(y, m, day, true))?;
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    create_nt(vm, nt, PROTO, TemporalData::MonthDay(d))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = to_month_day(vm, arg(args, 0), arg(args, 1))?;
    Ok(new_month_day(vm, d))
}

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    Ok(date_field(vm, d, I))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let mut f = md_fields(d);
    let partial = prepare(vm, arg(args, 0), DATE_FIELDS, None)?;
    f.merge(&partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = month_day_from_fields(vm, &f, reject)?;
    Ok(new_month_day(vm, r))
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    let other = to_month_day(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(d == other))
}

/// TemporalMonthDayToString.
fn md_string(d: IsoDate, show: ShowCalendar) -> String {
    let mut s = format!("{:02}-{:02}", d.month, d.day);
    if matches!(show, ShowCalendar::Always | ShowCalendar::Critical) {
        s = format!("{}-{s}", pad_year(d.year));
    }
    s + calendar_annotation(show)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    Ok(vm.str(&md_string(d, show)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    Ok(vm.str(&md_string(d, ShowCalendar::Auto)))
}

fn to_plain_date(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    if !arg(args, 0).is_object() {
        return vm.type_err("The argument must be an object");
    }
    let mut f = md_fields(d);
    let input = prepare(vm, arg(args, 0), YEAR, Some(0))?;
    f.merge(&input);
    let r = date_from_fields(vm, &f, false)?;
    new_date(vm, r)
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "PlainMonthDay", 2, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.getter(proto, "calendarId", getter::<0>);
    vm.getter(proto, "monthCode", getter::<5>);
    vm.getter(proto, "day", getter::<6>);
    for (name, len, f) in [
        ("with", 1, with as NativeFn),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, to_json),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toPlainDate", 1, to_plain_date),
    ] {
        vm.method(proto, name, len, f);
    }
}
