//! Property bags: read the calendar fields of an object and make a date or a time from them.

use super::calendar::*;
use super::noniso::{CalDate, Calendar, MonthCode};
use super::options::{to_int_trunc, to_pos_int_trunc};
use super::parse::{is_annotation_value, parse_iso, parse_offset, Format};
use super::timezone::{to_time_zone, TimeZone};
use super::{getp, rg, tdata, TemporalData, R};
use crate::interp::{JsResult, Vm};
use crate::value::Value;

// One bit for each field. The order of the bits is the order in which the properties are read (alphabetical).
pub const DAY: u16 = 1;
pub const ERA: u16 = 1 << 1;
pub const ERA_YEAR: u16 = 1 << 2;
pub const HOUR: u16 = 1 << 3;
pub const MICROSECOND: u16 = 1 << 4;
pub const MILLISECOND: u16 = 1 << 5;
pub const MINUTE: u16 = 1 << 6;
pub const MONTH: u16 = 1 << 7;
pub const MONTH_CODE: u16 = 1 << 8;
pub const NANOSECOND: u16 = 1 << 9;
pub const OFFSET: u16 = 1 << 10;
pub const SECOND: u16 = 1 << 11;
pub const TIME_ZONE: u16 = 1 << 12;
pub const YEAR: u16 = 1 << 13;
pub const DATE_FIELDS: u16 = YEAR | MONTH | MONTH_CODE | DAY;
pub const TIME_FIELDS: u16 = HOUR | MINUTE | SECOND | MILLISECOND | MICROSECOND | NANOSECOND;

const NAMES: [&str; 14] =
    ["day", "era", "eraYear", "hour", "microsecond", "millisecond", "minute", "month", "monthCode", "nanosecond", "offset", "second", "timeZone", "year"];

/// The fields of a property bag. A field that the object does not have is `None`.
#[derive(Clone, Default)]
pub struct Fields {
    pub day: Option<f64>,
    pub era: Option<String>,
    pub era_year: Option<f64>,
    pub month: Option<f64>,
    /// The month number of the month code. A leap month has 100 added.
    pub month_code: Option<f64>,
    pub year: Option<f64>,
    /// Hour, minute, second, millisecond, microsecond, nanosecond.
    pub time: [Option<f64>; 6],
    pub offset: Option<String>,
    pub time_zone: Option<TimeZone>,
}

fn code_of(v: f64) -> MonthCode {
    MonthCode { number: v as i64 % 100, leap: v >= 100.0 }
}

fn code_value(c: MonthCode) -> f64 {
    (c.number + if c.leap { 100 } else { 0 }) as f64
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
    // The calendar decides later if it has the month.
    Ok(if leap { n + 100.0 } else { n })
}

/// PrepareCalendarFields. `required` is `None` for a partial object: then one field at least must be present.
/// A calendar with eras also reads `era` and `eraYear` when `names` has the year.
pub fn prepare(vm: &mut Vm, cal: Calendar, obj: Value, names: u16, required: Option<u16>) -> JsResult<Fields> {
    let names = if cal.has_eras() && names & YEAR != 0 { names | ERA | ERA_YEAR } else { names };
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
            ERA => f.era = Some(vm.to_rust_string(v)?),
            ERA_YEAR => f.era_year = Some(to_int_trunc(vm, v)?),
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

/// ISODateToFields: the year, the month code, and the day of a date in a calendar.
pub fn date_fields(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<Fields> {
    let c = rg(vm, cal.date_of(d))?;
    let code = rg(vm, cal.month_code(c.year, c.month))?;
    Ok(Fields { year: Some(c.year as f64), month_code: Some(code_value(code)), day: Some(c.day as f64), ..Default::default() })
}

impl Fields {
    pub fn set_time(&mut self, t: Time) {
        self.time = [t.hour, t.minute, t.second, t.ms, t.us, t.ns].map(|v| Some(v as f64));
    }
    /// CalendarMergeFields.
    pub fn merge(&mut self, cal: Calendar, other: &Fields) {
        if other.month.is_some() || other.month_code.is_some() {
            self.month = other.month;
            self.month_code = other.month_code;
        }
        if cal.has_eras() && (other.year.is_some() || other.era.is_some() || other.era_year.is_some()) {
            // The year, the era, and the year in the era give the same data. Thus the new fields replace all of them.
            self.year = other.year;
            self.era = other.era.clone();
            self.era_year = other.era_year;
        } else {
            self.year = other.year.or(self.year);
        }
        self.day = other.day.or(self.day);
        for i in 0..6 {
            self.time[i] = other.time[i].or(self.time[i]);
        }
        if other.offset.is_some() {
            self.offset = other.offset.clone();
        }
    }
}

/// CalendarResolveFields for the ISO 8601 calendar. The result is the month.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Date,
    YearMonth,
    MonthDay,
}

/// The ISO date of a month code and a day for a PlainMonthDay. Without `reject`, a month or a day that never
/// occurs becomes the nearest month or day that occurs.
fn reference_date(vm: &mut Vm, cal: Calendar, mut code: MonthCode, mut day: i64, reject: bool) -> JsResult<IsoDate> {
    let lunisolar = matches!(cal, Calendar::Chinese | Calendar::Dangi);
    let longest = if lunisolar { 30 } else { 31 };
    if day > longest {
        if reject {
            return vm.range_err("The day is not in the month");
        }
        day = longest;
    }
    loop {
        if let Some(d) = rg(vm, cal.reference_date(code, day))? {
            return Ok(d);
        }
        if reject || day <= 1 {
            return vm.range_err("The calendar has no year with this month and day");
        }
        if code.leap && lunisolar {
            code.leap = false;
        } else {
            day -= 1;
        }
    }
}

/// CalendarResolveFields and CalendarDateToISO for a calendar other than ISO 8601.
fn noniso_from_fields(vm: &mut Vm, cal: Calendar, f: &Fields, kind: Kind, reject: bool) -> JsResult<IsoDate> {
    // The errors for absent fields come before the errors for incorrect values.
    if f.era.is_some() != f.era_year.is_some() {
        return vm.type_err("The properties era and eraYear must be together");
    }
    let has_year = f.year.is_some() || f.era.is_some();
    if kind != Kind::MonthDay && !has_year {
        return vm.type_err("The property year is required");
    }
    if kind != Kind::YearMonth && f.day.is_none() {
        return vm.type_err("The property day is required");
    }
    if f.month.is_none() && f.month_code.is_none() {
        return vm.type_err("The property month or monthCode is required");
    }
    // A month without a month code is a position in a year. Thus it needs the year.
    if kind == Kind::MonthDay && !has_year && (f.month_code.is_none() || f.month.is_some()) {
        return vm.type_err("The property year is required with the property month");
    }
    let code = f.month_code.map(code_of);
    if code.is_some_and(|c| !cal.valid_code(c)) {
        return vm.range_err("The month code is not in the calendar");
    }
    let int = |v: f64| v.clamp(-1e9, 1e9) as i64;
    let year = match (&f.era, f.era_year) {
        (Some(era), Some(era_year)) => {
            let Some(y) = cal.year_of_era(era, int(era_year)) else { return vm.range_err(&format!("The era {era} is not in the calendar")) };
            if f.year.is_some_and(|v| int(v) != y) {
                return vm.range_err("The year and the year in the era do not agree");
            }
            Some(y)
        }
        _ => f.year.map(int),
    };
    let day = if kind == Kind::YearMonth { 1 } else { int(f.day.unwrap_or(1.0)) };
    let Some(year) = year else {
        return reference_date(vm, cal, code.unwrap_or(MonthCode { number: 1, leap: false }), day, reject);
    };
    if year.abs() > 500_000 {
        return vm.range_err("The date is outside of the supported range");
    }
    let month = match code {
        Some(c) => {
            let position = rg(vm, cal.ordinal(year, c))?;
            if f.month.is_some_and(|m| Some(int(m)) != position) {
                return vm.range_err("The month and the month code do not agree");
            }
            rg(vm, cal.ordinal_constrain(year, c, reject))?
        }
        None => {
            let (m, count) = (int(f.month.unwrap_or(1.0)), rg(vm, cal.months_in_year(year))?);
            if reject && m > count {
                return vm.range_err("The month is not in the year");
            }
            m.min(count)
        }
    };
    let length = rg(vm, cal.days_in_month(year, month))?;
    if reject && day > length {
        return vm.range_err("The day is not in the month");
    }
    let day = day.min(length);
    if kind == Kind::MonthDay {
        let code = rg(vm, cal.month_code(year, month))?;
        return reference_date(vm, cal, code, day, reject);
    }
    rg(vm, cal.to_iso(CalDate { year, month, day }))
}

/// CalendarDateFromFields.
pub fn date_from_fields(vm: &mut Vm, cal: Calendar, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    let d = if cal.is_iso() {
        let m = resolve(vm, f, true, true)?;
        rg(vm, regulate_date(f.year.unwrap_or(0.0), m, f.day.unwrap_or(1.0), reject))?
    } else {
        noniso_from_fields(vm, cal, f, Kind::Date, reject)?
    };
    if !d.within_limits() {
        return vm.range_err("The date is outside of the supported range");
    }
    Ok(d)
}

/// CalendarYearMonthFromFields. The result is the first day of the month.
pub fn year_month_from_fields(vm: &mut Vm, cal: Calendar, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    let d = if cal.is_iso() {
        let m = resolve(vm, f, true, false)?;
        rg(vm, regulate_date(f.year.unwrap_or(0.0), m, 1.0, reject))?
    } else {
        noniso_from_fields(vm, cal, f, Kind::YearMonth, reject)?
    };
    if !d.year_month_within_limits() {
        return vm.range_err("The year and month are outside of the supported range");
    }
    Ok(d)
}

/// CalendarMonthDayFromFields. The year of the result is the reference year.
pub fn month_day_from_fields(vm: &mut Vm, cal: Calendar, f: &Fields, reject: bool) -> JsResult<IsoDate> {
    if !cal.is_iso() {
        return noniso_from_fields(vm, cal, f, Kind::MonthDay, reject);
    }
    let m = resolve(vm, f, false, true)?;
    let d = rg(vm, regulate_date(f.year.unwrap_or(1972.0), m, f.day.unwrap_or(1.0), reject))?;
    Ok(IsoDate::new(1972, d.month, d.day))
}

/// The first day of the month of a date in a calendar: the reference date of a PlainYearMonth.
pub fn first_of_month(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<IsoDate> {
    let c = rg(vm, cal.date_of(d))?;
    rg(vm, cal.to_iso(CalDate { day: 1, ..c }))
}

/// The reference date of a PlainMonthDay for the month and day of a date in a calendar.
pub fn month_day_of(vm: &mut Vm, cal: Calendar, d: IsoDate) -> JsResult<IsoDate> {
    if cal.is_iso() {
        return Ok(IsoDate::new(1972, d.month, d.day));
    }
    let c = rg(vm, cal.date_of(d))?;
    let code = rg(vm, cal.month_code(c.year, c.month))?;
    reference_date(vm, cal, code, c.day, false)
}

/// The time of the fields. A field that is not present is 0.
pub fn time_from_fields(vm: &mut Vm, f: &Fields, reject: bool) -> JsResult<Time> {
    rg(vm, regulate_time(f.time.map(|v| v.unwrap_or(0.0)), reject))
}

/// InterpretTemporalDateTimeFields.
pub fn datetime_from_fields(vm: &mut Vm, cal: Calendar, f: &Fields, reject: bool) -> JsResult<(IsoDate, Time)> {
    let d = date_from_fields(vm, cal, f, reject)?;
    Ok((d, time_from_fields(vm, f, reject)?))
}

/// CanonicalizeCalendar.
pub fn canonicalize_calendar(vm: &mut Vm, id: &str) -> JsResult<Calendar> {
    match Calendar::from_id(id) {
        Some(c) => Ok(c),
        None => vm.range_err(&format!("The calendar {id} is not supported")),
    }
}

/// The calendar of the annotation of a text. A text without the annotation has the ISO 8601 calendar.
pub fn calendar_of_text(vm: &mut Vm, annotation: &Option<String>) -> JsResult<Calendar> {
    match annotation {
        Some(id) => canonicalize_calendar(vm, id),
        None => Ok(Calendar::Iso),
    }
}

/// The `calendar` argument of a constructor: `undefined` or a calendar identifier.
pub fn calendar_argument(vm: &mut Vm, v: Value) -> JsResult<Calendar> {
    if v.is_undefined() {
        return Ok(Calendar::Iso);
    }
    let Some(s) = v.as_str() else { return vm.type_err("The calendar must be a string") };
    let s = vm.heap.str_to_rust(s);
    canonicalize_calendar(vm, &s)
}

/// The calendar of an object with a calendar: each Temporal type except Instant, Duration, and PlainTime.
fn calendar_of(vm: &Vm, v: Value) -> Option<Calendar> {
    match tdata(vm, v)? {
        TemporalData::Date(_, c) | TemporalData::DateTime(_, _, c) | TemporalData::MonthDay(_, c) | TemporalData::YearMonth(_, c) | TemporalData::Zoned(_, _, c) => Some(c),
        _ => None,
    }
}

/// ToTemporalCalendarIdentifier.
pub fn to_calendar(vm: &mut Vm, v: Value) -> JsResult<Calendar> {
    if let Some(c) = calendar_of(vm, v) {
        return Ok(c);
    }
    let Some(s) = v.as_str() else { return vm.type_err("A calendar must be a string or a Temporal object with a calendar") };
    let s = vm.heap.str_to_rust(s);
    let formats = [Format::Zoned, Format::DateTime, Format::Instant, Format::Time, Format::MonthDay, Format::YearMonth];
    match parse_iso(&s, &formats) {
        Some(p) => calendar_of_text(vm, &p.calendar),
        None if is_annotation_value(&s) => canonicalize_calendar(vm, &s),
        None => vm.range_err("The calendar text is not correct"),
    }
}

/// GetTemporalCalendarIdentifierWithISODefault.
pub fn calendar_of_bag(vm: &mut Vm, item: Value) -> JsResult<Calendar> {
    if let Some(c) = calendar_of(vm, item) {
        return Ok(c);
    }
    let c = getp(vm, item, "calendar")?;
    if c.is_undefined() {
        return Ok(Calendar::Iso);
    }
    to_calendar(vm, c)
}

/// IsPartialTemporalObject. An argument of `with` that is not a partial object gives a TypeError.
pub fn check_partial(vm: &mut Vm, v: Value) -> JsResult<()> {
    if !v.is_object() {
        return vm.type_err("The argument must be an object");
    }
    if calendar_of(vm, v).is_some() || matches!(tdata(vm, v), Some(TemporalData::Time(_))) {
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
