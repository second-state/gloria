//! Temporal.PlainDate.

use super::calendar::*;
use super::diff::*;
use super::duration::{negate, new_duration, to_duration};
use super::fields::*;
use super::noniso::Calendar;
use super::options::*;
use super::parse::{parse_iso, Format};
use super::plain_time::to_time;
use super::round::*;
use super::timezone::{to_time_zone, Disambiguation};
use super::{arg, class, create, create_nt, getp, rg, tdata, value_of, TemporalData};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

const PROTO: &str = "TemporalPlainDatePrototype";

/// CreateTemporalDate with the prototype of the realm.
pub fn new_date(vm: &mut Vm, d: IsoDate, cal: Calendar) -> JsResult<Value> {
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok(create(vm, PROTO, TemporalData::Date(d, cal)))
}

fn this_date(vm: &mut Vm, this: Value) -> JsResult<(IsoDate, Calendar)> {
    match tdata(vm, this) {
        Some(TemporalData::Date(d, c)) => Ok((d, c)),
        _ => vm.type_err("The receiver is not a Temporal.PlainDate"),
    }
}

pub const DATE_GETTERS: [&str; 16] = [
    "calendarId",
    "era",
    "eraYear",
    "year",
    "month",
    "monthCode",
    "day",
    "dayOfWeek",
    "dayOfYear",
    "weekOfYear",
    "yearOfWeek",
    "daysInWeek",
    "daysInMonth",
    "daysInYear",
    "monthsInYear",
    "inLeapYear",
];

/// The value of the date getter with the index `i` in `DATE_GETTERS`.
pub fn date_field(vm: &mut Vm, cal: Calendar, d: IsoDate, i: usize) -> JsResult<Value> {
    let n = |v: i64| Value::num(v as f64);
    if !cal.is_iso() {
        return noniso_field(vm, cal, d, i);
    }
    Ok(match i {
        0 => vm.str("iso8601"),
        1 | 2 => Value::UNDEFINED,
        3 => n(d.year),
        4 => n(d.month),
        5 => vm.str(&format!("M{:02}", d.month)),
        6 => n(d.day),
        7 => n(d.day_of_week()),
        8 => n(d.day_of_year()),
        9 => n(d.week_of_year().0),
        10 => n(d.week_of_year().1),
        11 => n(7),
        12 => n(days_in_month(d.year, d.month)),
        13 => n(days_in_year(d.year)),
        14 => n(12),
        _ => Value::bool(is_leap(d.year)),
    })
}

/// `date_field` for a calendar other than ISO 8601. These calendars have no week numbers.
fn noniso_field(vm: &mut Vm, cal: Calendar, d: IsoDate, i: usize) -> JsResult<Value> {
    let n = |v: i64| Value::num(v as f64);
    let c = rg(vm, cal.date_of(d))?;
    let value = match i {
        0 => return Ok(vm.str(cal.id())),
        1 => return Ok(cal.era(c, d).map_or(Value::UNDEFINED, |(name, _)| vm.str(name))),
        2 => return Ok(cal.era(c, d).map_or(Value::UNDEFINED, |(_, year)| n(year))),
        3 => Ok(n(c.year)),
        4 => Ok(n(c.month)),
        5 => {
            let code = rg(vm, cal.month_code(c.year, c.month))?;
            return Ok(vm.str(&code.text()));
        }
        6 => Ok(n(c.day)),
        7 => Ok(n(d.day_of_week())),
        8 => cal.day_of_year(c).map(n),
        9 | 10 => Ok(Value::UNDEFINED),
        11 => Ok(n(7)),
        12 => cal.days_in_month(c.year, c.month).map(n),
        13 => cal.days_in_year(c.year).map(n),
        14 => cal.months_in_year(c.year).map(n),
        _ => cal.in_leap_year(c.year).map(Value::bool),
    };
    rg(vm, value)
}

/// ToTemporalDate. The function reads `overflow` from `options` at the correct step.
pub fn to_date(vm: &mut Vm, item: Value, options: Value) -> JsResult<(IsoDate, Calendar)> {
    if item.is_object() {
        let d = match tdata(vm, item) {
            Some(TemporalData::Date(d, c)) | Some(TemporalData::DateTime(d, _, c)) => Some((d, c)),
            Some(TemporalData::Zoned(ns, tz, c)) => Some((tz.datetime_for(&vm.zones, ns).0, c)),
            _ => None,
        };
        if let Some(d) = d {
            let opts = options_object(vm, options)?;
            overflow_reject(vm, opts)?;
            return Ok(d);
        }
        let cal = calendar_of_bag(vm, item)?;
        let f = prepare(vm, cal, item, DATE_FIELDS, Some(0))?;
        let opts = options_object(vm, options)?;
        let reject = overflow_reject(vm, opts)?;
        return Ok((date_from_fields(vm, cal, &f, reject)?, cal));
    }
    let Some(s) = item.as_str() else { return vm.type_err("A date must be a string or an object") };
    let s = vm.heap.str_to_rust(s);
    let Some(p) = parse_iso(&s, &[Format::DateTime]) else { return vm.range_err("The date text is not correct") };
    let cal = calendar_of_text(vm, &p.calendar)?;
    let opts = options_object(vm, options)?;
    overflow_reject(vm, opts)?;
    let d = IsoDate::new(p.year.unwrap_or(0), p.month, p.day);
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok((d, cal))
}

/// The shared part of `since` and `until` for a date difference with rounding to a calendar unit.
pub fn date_difference(vm: &mut Vm, cal: Calendar, one: IsoDate, two: IsoDate, s: &DiffSettings, no_round: Unit) -> JsResult<Internal> {
    let date = rg(vm, cal.date_until(one, two, s.largest))?;
    let mut dur = Internal { date, time: 0 };
    if s.smallest != no_round || s.inc != 1 {
        let rel = Relative::plain(&vm.zones, cal, one, MIDNIGHT);
        dur = rg(vm, round_relative(dur, utc_epoch_ns(two, MIDNIGHT), &rel, s.largest, s.inc, s.smallest, s.mode))?;
    }
    Ok(dur)
}

// ---- The constructor and its functions ----

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor Temporal.PlainDate requires 'new'");
    }
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    let d = to_int_trunc(vm, arg(args, 2))?;
    let cal = calendar_argument(vm, arg(args, 3))?;
    let date = rg(vm, regulate_date(y, m, d, true))?;
    if !date.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    create_nt(vm, nt, PROTO, TemporalData::Date(date, cal))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, cal) = to_date(vm, arg(args, 0), arg(args, 1))?;
    new_date(vm, d, cal)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let one = to_date(vm, arg(args, 0), Value::UNDEFINED)?.0;
    let two = to_date(vm, arg(args, 1), Value::UNDEFINED)?.0;
    Ok(Value::int(one.cmp(&two) as i32))
}

// ---- The prototype ----

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_date(vm, this)?;
    date_field(vm, cal, d, I)
}

fn to_plain_year_month(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_date(vm, this)?;
    let first = first_of_month(vm, cal, d)?;
    super::plain_year_month::new_year_month(vm, first, cal)
}

fn to_plain_month_day(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (d, cal) = this_date(vm, this)?;
    let reference = month_day_of(vm, cal, d)?;
    Ok(create(vm, "TemporalPlainMonthDayPrototype", TemporalData::MonthDay(reference, cal)))
}

fn add_duration(vm: &mut Vm, this: Value, args: &[Value], subtract: bool) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    let mut d = to_duration(vm, arg(args, 0))?;
    if subtract {
        d = negate(&d);
    }
    let dd = rg(vm, to_date_duration(&d))?;
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = rg(vm, cal.date_add(date, &dd, reject))?;
    new_date(vm, r, cal)
}

fn add(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, false)
}

fn subtract(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    add_duration(vm, this, args, true)
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    check_partial(vm, arg(args, 0))?;
    let mut f = date_fields(vm, cal, date)?;
    let partial = prepare(vm, cal, arg(args, 0), DATE_FIELDS, None)?;
    f.merge(cal, &partial);
    let opts = options_object(vm, arg(args, 1))?;
    let reject = overflow_reject(vm, opts)?;
    let r = date_from_fields(vm, cal, &f, reject)?;
    new_date(vm, r, cal)
}

fn with_calendar(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, _) = this_date(vm, this)?;
    let cal = to_calendar(vm, arg(args, 0))?;
    new_date(vm, date, cal)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    let (other, other_cal) = to_date(vm, arg(args, 0), Value::UNDEFINED)?;
    if cal != other_cal {
        return vm.range_err("The two dates have different calendars");
    }
    let opts = options_object(vm, arg(args, 1))?;
    let s = difference_settings(vm, since, opts, Group::Date, &[], Unit::Day, Unit::Day)?;
    if date == other {
        return new_duration(vm, [0.0; 10]);
    }
    let dur = date_difference(vm, cal, date, other, &s, Unit::Day)?;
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
    let date = this_date(vm, this)?;
    let other = to_date(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(date == other))
}

fn to_plain_date_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    let time = super::plain_time::to_time_or_midnight(vm, arg(args, 0))?;
    super::plain_date_time::new_date_time(vm, date, time, cal)
}

fn to_zoned_date_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    let item = arg(args, 0);
    let (tz, mut time) = (item, Value::UNDEFINED);
    let tz = if item.is_object() {
        let like = getp(vm, item, "timeZone")?;
        if like.is_undefined() {
            to_time_zone(vm, tz)?
        } else {
            let tz = to_time_zone(vm, like)?;
            time = getp(vm, item, "plainTime")?;
            tz
        }
    } else {
        to_time_zone(vm, tz)?
    };
    let ns = if time.is_undefined() {
        rg(vm, tz.start_of_day(&vm.zones, date))?
    } else {
        let t = to_time(vm, time, Value::UNDEFINED)?;
        if !datetime_within_limits(date, t) {
            return vm.range_err("The date and time are outside of the supported range");
        }
        rg(vm, tz.epoch_ns_for(&vm.zones, date, t, Disambiguation::Compatible))?
    };
    Ok(create(vm, "TemporalZonedDateTimePrototype", TemporalData::Zoned(ns, tz, cal)))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    let opts = options_object(vm, arg(args, 0))?;
    let show = show_calendar(vm, opts)?;
    Ok(vm.str(&format!("{}{}", date_string(date), calendar_annotation(cal, show))))
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (date, cal) = this_date(vm, this)?;
    Ok(vm.str(&format!("{}{}", date_string(date), calendar_annotation(cal, ShowCalendar::Auto))))
}

pub fn install(vm: &mut Vm, temporal: ObjId) {
    let (c, proto) = class(vm, temporal, "PlainDate", 3, ctor, PROTO);
    vm.method(c, "from", 1, from);
    vm.method(c, "compare", 2, compare);
    let getters: [NativeFn; 16] = fns!(getter; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    for (name, f) in DATE_GETTERS.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    for (name, len, f) in [
        ("toPlainYearMonth", 0, to_plain_year_month as NativeFn),
        ("toPlainMonthDay", 0, to_plain_month_day),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("with", 1, with),
        ("withCalendar", 1, with_calendar),
        ("until", 1, until),
        ("since", 1, since),
        ("equals", 1, equals),
        ("toPlainDateTime", 0, to_plain_date_time),
        ("toZonedDateTime", 1, to_zoned_date_time),
        ("toString", 0, to_string),
        ("toLocaleString", 0, crate::builtins::intl::datetimeformat::temporal_to_locale_string::<1>),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
    ] {
        vm.method(proto, name, len, f);
    }
}
