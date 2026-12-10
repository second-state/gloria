//! Temporal.PlainMonthDay. The record is an ISO date with the reference year.

use super::calendar::*;
use super::fields::*;
use super::noniso::Calendar;
use super::options::*;
use super::parse::{parse_iso, Format};
use super::plain_date::{date_field, new_date};
use super::{arg, class, create, create_nt, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainMonthDayPrototype";

fn new_month_day(vm: &mut Vm, d: IsoDate, cal: Calendar) -> Value {
    create(vm, PROTO, TemporalData::MonthDay(d, cal))
}

fn this_md(vm: &mut Vm, this: Value) -> JsResult<(IsoDate, Calendar)> {
    match tdata(vm, this) {
        Some(TemporalData::MonthDay(d, c)) => Ok((d, c)),
        _ => vm.type_err("The receiver is not a Temporal.PlainMonthDay"),
    }
}

/// The fields of a month and day: the month code and the day.
fn md_fields(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<Fields> {
    Ok(Fields { year: None, ..date_fields(vm, cal, d)? })
}

/// ToTemporalMonthDay.
fn to_month_day(vm: &mut Vm, item: Value, options: Value) -> JsResult<(IsoDate, Calendar)> {
    if item.is_object() {
        if let Some(TemporalData::MonthDay(d, c)) = tdata(vm, item) {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            return Ok((d, c));
        }
        let cal = calendar_of_bag(vm, item)?;
        let f = prepare(vm, cal, item, DATE_FIELDS, Some(0))?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        return Ok((month_day_from_fields(vm, cal, &f, reject)?, cal));
    }
    let Some(s) = item.as_str() else { return vm.type_err("A month and day must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::MonthDay]) else { return vm.range_err("The month and day text is not correct") };
    let cal = calendar_of_text(vm, &p.calendar)?;
    if p.short && !cal.is_iso() {
        return vm.range_err("A month and day text without a year must have the ISO 8601 calendar");
    }
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    if cal.is_iso() {
        return Ok((IsoDate::new(1972, p.month, p.day), cal));
    }
    let d = IsoDate::new(p.year.unwrap_or(1972), p.month, p.day);
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok((month_day_of(vm, cal, d)?, cal))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainMonthDay requires 'new'");
    }
    let m = to_int_trunc(vm, arg(args, 0))?;
    let day = to_int_trunc(vm, arg(args, 1))?;
    let cal = calendar_argument(vm, arg(args, 2))?;
    let y = if arg(args, 3).is_undefined() { 1972.0 } else { to_int_trunc(vm, arg(args, 3))? };
    let d = rg(vm, regulate_date(y, m, day, true))?;
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    create_nt(vm, nt, PROTO, TemporalData::MonthDay(d, cal))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = to_month_day(vm, arg(args, 0), arg(args, 1))?;
    Ok(new_month_day(vm, d, cal))
}

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_md(vm, this)?;
    date_field(vm, cal, d, I)
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_md(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let mut f = md_fields(vm, cal, d)?;
    let partial = prepare(vm, cal, arg(args, 0), DATE_FIELDS, None)?;
    f.merge(cal, &partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = month_day_from_fields(vm, cal, &f, reject)?;
    Ok(new_month_day(vm, r, cal))
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let d = this_md(vm, this)?;
    let other = to_month_day(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(d == other))
}

/// TemporalMonthDayToString.
fn md_string(d: IsoDate, cal: Calendar, show: ShowCalendar) -> String {
    let mut s = format!("{:02}-{:02}", d.month, d.day);
    // The reference year is necessary to find the month and day in a calendar other than ISO 8601.
    if matches!(show, ShowCalendar::Always | ShowCalendar::Critical) || !cal.is_iso() {
        s = format!("{}-{s}", pad_year(d.year));
    }
    s + &calendar_annotation(cal, show)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_md(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    Ok(vm.str(&md_string(d, cal, show)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_md(vm, this)?;
    Ok(vm.str(&md_string(d, cal, ShowCalendar::Auto)))
}

fn to_plain_date(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_md(vm, this)?;
    if !arg(args, 0).is_object() {
        return vm.type_err("The argument must be an object");
    }
    let mut f = md_fields(vm, cal, d)?;
    let input = prepare(vm, cal, arg(args, 0), YEAR, Some(0))?;
    f.merge(cal, &input);
    let r = date_from_fields(vm, cal, &f, false)?;
    new_date(vm, r, cal)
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
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<5>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toPlainDate", 1, to_plain_date),
    ] {
        vm.method(proto, name, len, f);
    }
}
