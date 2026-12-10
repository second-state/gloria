//! Property bags: read the calendar fields of an object and make a date or a time from them.
//! The only calendar is `iso8601`.

use super::calendar::*;
use super::options::{to_int_trunc, to_pos_int_trunc};
use super::parse::{is_annotation_value, parse_iso, parse_offset, Format};
use super::timezone::{to_time_zone, TimeZone};
use super::{getp, rg, tdata, TemporalData, R};
use crate::interp::{JsResult, Vm};
use crate::value::Value;

// One bit for each field. The order of the bits is the order in which the properties are read (alphabetical).
pub const DAY: u16 = 1;
pub const HOUR: u16 = 1 << 1;
pub const MICROSECOND: u16 = 1 << 2;
pub const MILLISECOND: u16 = 1 << 3;
pub const MINUTE: u16 = 1 << 4;
pub const MONTH: u16 = 1 << 5;
pub const MONTH_CODE: u16 = 1 << 6;
pub const NANOSECOND: u16 = 1 << 7;
pub const OFFSET: u16 = 1 << 8;
pub const SECOND: u16 = 1 << 9;
pub const TIME_ZONE: u16 = 1 << 10;
pub const YEAR: u16 = 1 << 11;
pub const DATE_FIELDS: u16 = YEAR | MONTH | MONTH_CODE | DAY;
pub const TIME_FIELDS: u16 = HOUR | MINUTE | SECOND | MILLISECOND | MICROSECOND | NANOSECOND;

const NAMES: [&str; 12] = ["day", "hour", "microsecond", "millisecond", "minute", "month", "monthCode", "nanosecond", "offset", "second", "timeZone", "year"];

/// The fields of a property bag. A field that the object does not have is `None`.
#[derive(Clone, Default)]
pub struct Fields {
    pub day: Option<f64>,
    pub month: Option<f64>,
    /// The month number of the month code.
    pub month_code: Option<f64>,
    pub year: Option<f64>,
    /// Hour, minute, second, millisecond, microsecond, nanosecond.
    pub time: [Option<f64>; 6],
    pub offset: Option<String>,
    pub time_zone: Option<TimeZone>,
}

/// ToMonthCode. The result is the month number of the month code. A leap month has 100 added.
fn month_code(vm: &mut Vm, v: Value) -> JsResult<f64> {
    let p = vm.to_primitive(v, "string")?;
    let Some(s) = p.as_str() else { return vm.type_err("The month code must be a string") };
    let s = vm.heap.str_to_rust(s);
    let b = s.as_bytes();
    let ok = (b.len() == 3 || (b.len() == 4 && b[3] == b'L')) && b[0] == b'M' && b[1].is_ascii_digit() && b[2].is_ascii_digit();
    let n = if ok { ((b[1] - b'0') * 10 + (b[2] - b'0')) as f64 } else { 0.0 };
    let leap = b.len() == 4;
    if !ok || (n == 0.0 && !leap) {
        return vm.range_err(&format!("The month code {s} is not correct"));
    }
    // A leap month is not in the ISO 8601 calendar. `resolve` rejects a number over 12.
    Ok(if leap { n + 100.0 } else { n })
}

/// PrepareCalendarFields. `required` is `None` for a partial object: then one field at least must be present.
pub fn prepare(vm: &mut Vm, obj: Value, names: u16, required: Option<u16>) -> JsResult<Fields> {
    let mut f = Fields::default();
    let mut any = false;
    for (i, name) in NAMES.iter().enumerate() {
        let bit = 1u16 << i;
        if names & bit == 0 {
            continue;
        }
        let v = getp(vm, obj, name)?;
        if v.is_undefined() {
            if required.is_some_and(|r| r & bit != 0) {
                return vm.type_err(&format!("The property {name} is required"));
            }
            continue;
        }
        any = true;
        match bit {
            DAY => f.day = Some(to_pos_int_trunc(vm, v)?),
            MONTH => f.month = Some(to_pos_int_trunc(vm, v)?),
            YEAR => f.year = Some(to_int_trunc(vm, v)?),
            MONTH_CODE => f.month_code = Some(month_code(vm, v)?),
            OFFSET => {
                let p = vm.to_primitive(v, "string")?;
                let Some(s) = p.as_str() else { return vm.type_err("The offset must be a string") };
                let s = vm.heap.str_to_rust(s);
                if parse_offset(&s, true).is_none() {
                    return vm.range_err("The offset is not correct");
                }
                f.offset = Some(s);
            }
            TIME_ZONE => f.time_zone = Some(to_time_zone(vm, v)?),
            _ => {
                let slot = match bit {
                    HOUR => 0,
                    MINUTE => 1,
                    SECOND => 2,
                    MILLISECOND => 3,
                    MICROSECOND => 4,
                    _ => 5,
                };
                f.time[slot] = Some(to_int_trunc(vm, v)?);
            }
        }
    }
    if required.is_none() && !any {
        return vm.type_err("The object has no Temporal fields");
    }
    Ok(f)
}

impl Fields {
    /// The fields of a date.
    pub fn from_date(d: IsoDate) -> Fields {
        Fields { year: Some(d.year as f64), month: Some(d.month as f64), month_code: Some(d.month as f64), day: Some(d.day as f64), ..Default::default() }
    }
    pub fn set_time(&mut self, t: Time) {
        self.time = [t.hour, t.minute, t.second, t.ms, t.us, t.ns].map(|v| Some(v as f64));
    }
    /// CalendarMergeFields.
    pub fn merge(&mut self, other: &Fields) {
        if other.month.is_some() || other.month_code.is_some() {
            self.month = other.month;
            self.month_code = other.month_code;
        }
        self.day = other.day.or(self.day);
        self.year = other.year.or(self.year);
        for i in 0..6 {
            self.time[i] = other.time[i].or(self.time[i]);
        }
        if other.offset.is_some() {
            self.offset = other.offset.clone();
        }
    }
}

/// CalendarResolveFields. The result is the month.
fn resolve(vm: &mut Vm, f: &Fields, need_year: bool, need_day: bool) -> JsResult<f64> {
    if need_year && f.year.is_none() {
        return vm.type_err("The property year is required");
    }
    if need_day && f.day.is_none() {
        return vm.type_err("The property day is required");
    }
    if f.month_code.is_some_and(|c| !(1.0..=12.0).contains(&c)) {
        return vm.range_err("The month code is not in the ISO 8601 calendar");
    }
    match (f.month, f.month_code) {
        (None, None) => vm.type_err("The property month or monthCode is required"),
        (Some(m), Some(c)) if m != c => vm.range_err("The month and the month code do not agree"),
        (Some(m), _) => Ok(m),
        (None, Some(c)) => Ok(c),
    }
}

/// RegulateISODate. The year can be any integer; the result has the year in a range that the limits check can use.
pub fn regulate_date(y: f64, m: f64, d: f64, reject: bool) -> R<IsoDate> {
    // The leap year rule has a period of 400 years.
    let leap_year = (y % 400.0) as i64;
    let year = y.clamp(-1e9, 1e9) as i64;
    if reject {
        if !(1.0..=12.0).contains(&m) || d < 1.0 || d > days_in_month(leap_year, m as i64) as f64 {
            return Err("The date is not correct");
        }
        return Ok(IsoDate::new(year, m as i64, d as i64));
    }
    let m = m.clamp(1.0, 12.0) as i64;
    Ok(IsoDate::new(year, m, d.clamp(1.0, days_in_month(leap_year, m) as f64) as i64))
}

/// RegulateTime.
pub fn regulate_time(v: [f64; 6], reject: bool) -> R<Time> {
    let max = [23.0, 59.0, 59.0, 999.0, 999.0, 999.0];
    let mut out = [0i64; 6];
    for i in 0..6 {
        if reject && !(0.0..=max[i]).contains(&v[i]) {
            return Err("The time is not correct");
        }
        out[i] = v[i].clamp(0.0, max[i]) as i64;
    }
    Ok(Time { hour: out[0], minute: out[1], second: out[2], ms: out[3], us: out[4], ns: out[5] })
}

/// CalendarDateFromFields.
pub fn date_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    let m = resolve(vm, f, true, true)?;
    let d = rg(vm, regulate_date(f.year.unwrap_or(0.0), m, f.day.unwrap_or(1.0), reject))?;
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok(d)
}

/// CalendarYearMonthFromFields. The day of the result is 1.
pub fn year_month_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    let m = resolve(vm, f, true, false)?;
    let d = rg(vm, regulate_date(f.year.unwrap_or(0.0), m, 1.0, reject))?;
    if !d.year_month_within_limits() {
        return vm.range_err("The year and month are outside of the supported range");
    }
    Ok(d)
}

/// CalendarMonthDayFromFields. The year of the result is the reference year 1972.
pub fn month_day_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    let m = resolve(vm, f, false, true)?;
    let d = rg(vm, regulate_date(f.year.unwrap_or(1972.0), m, f.day.unwrap_or(1.0), reject))?;
    Ok(IsoDate::new(1972, d.month, d.day))
}

/// The time of the fields. A field that is not present is 0.
pub fn time_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<Time> {
    rg(vm, regulate_time(f.time.map(|v| v.unwrap_or(0.0)), reject))
}

/// InterpretTemporalDateTimeFields.
pub fn datetime_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<(IsoDate, Time)> {
    let d = date_from_fields(vm, f, reject)?;
    Ok((d, time_from_fields(vm, f, reject)?))
}

/// CanonicalizeCalendar. Only `iso8601` is a calendar of the engine.
pub fn canonicalize_calendar(vm: &mut Vm, id: &str) -> JsResult<()> {
    if id.eq_ignore_ascii_case("iso8601") {
        return Ok(());
    }
    vm.range_err(&format!("The calendar {id} is not supported"))
}

/// The `calendar` argument of a constructor: `undefined` or a calendar identifier.
pub fn calendar_argument(vm: &mut Vm, v: Value) -> JsResult<()> {
    if v.is_undefined() {
        return Ok(());
    }
    let Some(s) = v.as_str() else { return vm.type_err("The calendar must be a string") };
    let s = vm.heap.str_to_rust(s);
    canonicalize_calendar(vm, &s)
}

/// True for an object with a calendar: each Temporal type except Instant, Duration, and PlainTime.
fn has_calendar(vm: &Vm, v: Value) -> bool {
    matches!(
        tdata(vm, v),
        Some(TemporalData::Date(_) | TemporalData::DateTime(..) | TemporalData::MonthDay(_) | TemporalData::YearMonth(_) | TemporalData::Zoned(..))
    )
}

/// ToTemporalCalendarIdentifier.
pub fn to_calendar(vm: &mut Vm, v: Value) -> JsResult<()> {
    if has_calendar(vm, v) {
        return Ok(());
    }
    let Some(s) = v.as_str() else { return vm.type_err("A calendar must be a string or a Temporal object with a calendar") };
    let s = vm.heap.str_to_rust(s);
    let formats = [Format::Zoned, Format::DateTime, Format::Instant, Format::Time, Format::MonthDay, Format::YearMonth];
    match parse_iso(&s, &formats) {
        Some(p) => canonicalize_calendar(vm, p.calendar.as_deref().unwrap_or("iso8601")),
        None if is_annotation_value(&s) => canonicalize_calendar(vm, &s),
        None => vm.range_err("The calendar text is not correct"),
    }
}

/// GetTemporalCalendarIdentifierWithISODefault.
pub fn calendar_of_bag(vm: &mut Vm, item: Value) -> JsResult<()> {
    if has_calendar(vm, item) {
        return Ok(());
    }
    let c = getp(vm, item, "calendar")?;
    if c.is_undefined() {
        return Ok(());
    }
    to_calendar(vm, c)
}

/// IsPartialTemporalObject. An argument of `with` that is not a partial object gives a TypeError.
pub fn check_partial(vm: &mut Vm, v: Value) -> JsResult<()> {
    if !v.is_object() {
        return vm.type_err("The argument must be an object");
    }
    if has_calendar(vm, v) || matches!(tdata(vm, v), Some(TemporalData::Time(_))) {
        return vm.type_err("The argument must not be a Temporal object");
    }
    if !getp(vm, v, "calendar")?.is_undefined() {
        return vm.type_err("The argument must not have a calendar property");
    }
    if !getp(vm, v, "timeZone")?.is_undefined() {
        return vm.type_err("The argument must not have a timeZone property");
    }
    Ok(())
}
