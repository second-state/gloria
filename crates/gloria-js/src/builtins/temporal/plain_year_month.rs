//! Temporal.PlainYearMonth. The record is an ISO date with the reference day.

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::*;
use super::noniso::Calendar;
use super::options::*;
use super::parse::{parse_iso, Format};
use super::plain_date::{date_difference, date_field, new_date};
use super::round::*;
use super::{arg, class, create, create_nt, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainYearMonthPrototype";

/// CreateTemporalYearMonth with the prototype of the realm.
pub fn new_year_month(vm: &mut Vm, d: IsoDate, cal: Calendar) -> JsResult<Value> {
    if !d.year_month_within_limits() {
        return vm.range_err("The year and month are outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::YearMonth(d, cal)))
}

fn this_ym(vm: &mut Vm, this: Value) -> JsResult<(IsoDate, Calendar)> {
    match tdata(vm, this) {
        Some(TemporalData::YearMonth(d, c)) => Ok((d, c)),
        _ => vm.type_err("The receiver is not a Temporal.PlainYearMonth"),
    }
}

/// The fields of a year and month: no day.
fn ym_fields(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<Fields> {
    Ok(Fields { day: None, ..date_fields(vm, cal, d)? })
}

/// ToTemporalYearMonth.
fn to_year_month(vm: &mut Vm, item: Value, options: Value) -> JsResult<(IsoDate, Calendar)> {
    if item.is_object() {
        if let Some(TemporalData::YearMonth(d, c)) = tdata(vm, item) {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            return Ok((d, c));
        }
        let cal = calendar_of_bag(vm, item)?;
        let f = prepare(vm, cal, item, YEAR | MONTH | MONTH_CODE, Some(0))?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        return Ok((year_month_from_fields(vm, cal, &f, reject)?, cal));
    }
    let Some(s) = item.as_str() else { return vm.type_err("A year and month must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::YearMonth]) else { return vm.range_err("The year and month text is not correct") };
    let cal = calendar_of_text(vm, &p.calendar)?;
    if p.short && !cal.is_iso() {
        return vm.range_err("A year and month text without a day must have the ISO 8601 calendar");
    }
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    let mut d = IsoDate::new(p.year.unwrap_or(0), p.month, 1);
    if !d.year_month_within_limits() {
        return vm.range_err("The year and month are outside of the supported range");
    }
    if !cal.is_iso() {
        d = first_of_month(vm, cal, IsoDate::new(d.year, d.month, p.day))?;
    }
    Ok((d, cal))
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainYearMonth requires 'new'");
    }
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    let cal = calendar_argument(vm, arg(args, 2))?;
    let day = if arg(args, 3).is_undefined() { 1.0 } else { to_int_trunc(vm, arg(args, 3))? };
    let d = rg(vm, regulate_date(y, m, day, true))?;
    if !d.year_month_within_limits() {
        return vm.range_err("The year and month are outside of the supported range");
    }
    create_nt(vm, nt, PROTO, TemporalData::YearMonth(d, cal))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = to_year_month(vm, arg(args, 0), arg(args, 1))?;
    new_year_month(vm, d, cal)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_year_month(vm, arg(args, 0), Value::UNDEFINED)?.0;
    let two = to_year_month(vm, arg(args, 1), Value::UNDEFINED)?.0;
    Ok(Value::int(one.cmp(&two) as i32))
}

// ---- The prototype ----

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_ym(vm, this)?;
    date_field(vm, cal, d, I)
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_ym(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let mut f = ym_fields(vm, cal, d)?;
    let partial = prepare(vm, cal, arg(args, 0), YEAR | MONTH | MONTH_CODE, None)?;
    f.merge(cal, &partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = year_month_from_fields(vm, cal, &f, reject)?;
    new_year_month(vm, r, cal)
}

/// The first day of the month as a date. A RangeError when that day is outside of the limits of a date.
fn first_day(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<IsoDate> {
    let first = first_of_month(vm, cal, d)?;
    if !first.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok(first)
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let (ym, cal) = this_ym(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let date = first_day(vm, cal, ym)?;
    let internal = to_internal(&d);
    if internal.date.weeks != 0 || internal.date.days != 0 || internal.time != 0 {
        return vm.range_err("Only years and months can be added to a year and month");
    }
    let added = rg(vm, cal.date_add(date, &internal.date, reject))?;
    let first = first_of_month(vm, cal, added)?;
    new_year_month(vm, first, cal)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let (ym, cal) = this_ym(vm, this)?;
    let (other, other_cal) = to_year_month(vm, arg(args, 0), Value::UNDEFINED)?;
    if cal != other_cal {
        return vm.range_err("The two dates have different calendars");
    }
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::Date, &[Unit::Week, Unit::Day], Unit::Month, Unit::Year)?;
    if ym == other {
        return new_duration(vm, [0.0; 10]);
    }
    let this_date = first_day(vm, cal, ym)?;
    let other_date = first_day(vm, cal, other)?;
    let mut dur = date_difference(vm, cal, this_date, other_date, &s, Unit::Month)?;
    dur.date.weeks = 0;
    dur.date.days = 0;
    let mut d = rg(vm, from_internal(&dur, Unit::Day))?;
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

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let ym = this_ym(vm, this)?;
    let other = to_year_month(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(ym == other))
}

/// TemporalYearMonthToString.
fn ym_string(d: IsoDate, cal: Calendar, show: ShowCalendar) -> String {
    let mut s = format!("{}-{:02}", pad_year(d.year), d.month);
    // The reference day is necessary to find the month in a calendar other than ISO 8601.
    if matches!(show, ShowCalendar::Always | ShowCalendar::Critical) || !cal.is_iso() {
        s.push_str(&format!("-{:02}", d.day));
    }
    s + &calendar_annotation(cal, show)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ym, cal) = this_ym(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    Ok(vm.str(&ym_string(ym, cal, show)))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (ym, cal) = this_ym(vm, this)?;
    Ok(vm.str(&ym_string(ym, cal, ShowCalendar::Auto)))
}

fn to_plain_date(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (ym, cal) = this_ym(vm, this)?;
    if !arg(args, 0).is_object() {
        return vm.type_err("The argument must be an object");
    }
    let mut f = ym_fields(vm, cal, ym)?;
    let input = prepare(vm, cal, arg(args, 0), DAY, Some(0))?;
    f.merge(cal, &input);
    let d = date_from_fields(vm, cal, &f, false)?;
    new_date(vm, d, cal)
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "PlainYearMonth", 2, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "compare", 2, compare);
    for (name, f) in [
        ("calendarId", getter::<0> as NativeFn),
        ("era", getter::<1>),
        ("eraYear", getter::<2>),
        ("year", getter::<3>),
        ("month", getter::<4>),
        ("monthCode", getter::<5>),
        ("daysInYear", getter::<13>),
        ("daysInMonth", getter::<12>),
        ("monthsInYear", getter::<14>),
        ("inLeapYear", getter::<15>),
    ] {
        vm.getter(proto, name, f);
    }
    for (name, len, f) in [
        ("with", 1, with as NativeFn),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("equals", 1, equals),
        ("toString", 0, to_string),
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<4>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toPlainDate", 1, to_plain_date),
    ] {
        vm.method(proto, name, len, f);
    }
}
