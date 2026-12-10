//! Date.
//! The local time zone is the system time zone of the clock of the host (`clock.rs`). The default is UTC.
//! A named time zone needs the time zone data of the host.
//! The `toLocale*String` methods use `Intl.DateTimeFormat` (`intl/datetimeformat.rs`).
//! Not implemented: `Date.prototype.toTemporalInstant`.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::numconv;
use crate::value::*;

const MS_PER_DAY: f64 = 86_400_000.0;
const MS_PER_HOUR: f64 = 3_600_000.0;
const MS_PER_MINUTE: f64 = 60_000.0;
const MS_PER_SECOND: f64 = 1000.0;
const MAX_TIME: f64 = 8.64e15;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// The number of days before each month in a year that is not a leap year.
const MONTH_START: [f64; 12] = [0.0, 31.0, 59.0, 90.0, 120.0, 151.0, 181.0, 212.0, 243.0, 273.0, 304.0, 334.0];

// ---- Day and time arithmetic (ECMA-262, "Time Values and Time Range") ----

fn day(t: f64) -> f64 {
    (t / MS_PER_DAY).floor()
}

/// The modulo of the specification. The result is never -0.
fn modulo(a: f64, b: f64) -> f64 {
    a.rem_euclid(b) + 0.0
}

fn time_within_day(t: f64) -> f64 {
    modulo(t, MS_PER_DAY)
}

fn is_leap(y: f64) -> bool {
    y % 4.0 == 0.0 && (y % 100.0 != 0.0 || y % 400.0 == 0.0)
}

fn day_from_year(y: f64) -> f64 {
    365.0 * (y - 1970.0) + ((y - 1969.0) / 4.0).floor() - ((y - 1901.0) / 100.0).floor() + ((y - 1601.0) / 400.0).floor()
}

fn year_from_time(t: f64) -> f64 {
    let d = day(t);
    let mut y = (d / 365.2425).floor() + 1970.0;
    while day_from_year(y) > d {
        y -= 1.0;
    }
    while day_from_year(y + 1.0) <= d {
        y += 1.0;
    }
    y
}

/// The month (0 to 11) and the day of the month (1 to 31).
fn month_and_date(t: f64) -> (f64, f64) {
    let y = year_from_time(t);
    let d = day(t) - day_from_year(y);
    let leap = if is_leap(y) { 1.0 } else { 0.0 };
    for m in (0..12).rev() {
        let start = MONTH_START[m] + if m >= 2 { leap } else { 0.0 };
        if d >= start {
            return (m as f64, d - start + 1.0);
        }
    }
    (0.0, 1.0)
}

fn month_from_time(t: f64) -> f64 {
    month_and_date(t).0
}
fn date_from_time(t: f64) -> f64 {
    month_and_date(t).1
}
fn week_day(t: f64) -> f64 {
    modulo(day(t) + 4.0, 7.0)
}
fn hour_from_time(t: f64) -> f64 {
    modulo((t / MS_PER_HOUR).floor(), 24.0)
}
fn min_from_time(t: f64) -> f64 {
    modulo((t / MS_PER_MINUTE).floor(), 60.0)
}
fn sec_from_time(t: f64) -> f64 {
    modulo((t / MS_PER_SECOND).floor(), 60.0)
}
fn ms_from_time(t: f64) -> f64 {
    modulo(t, MS_PER_SECOND)
}

/// ToIntegerOrInfinity for a number.
fn to_int(n: f64) -> f64 {
    if n.is_nan() {
        0.0
    } else {
        n.trunc() + 0.0
    }
}

fn make_time(hour: f64, min: f64, sec: f64, ms: f64) -> f64 {
    if !(hour.is_finite() && min.is_finite() && sec.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    to_int(hour) * MS_PER_HOUR + to_int(min) * MS_PER_MINUTE + to_int(sec) * MS_PER_SECOND + to_int(ms)
}

fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && date.is_finite()) {
        return f64::NAN;
    }
    let (y, m, dt) = (to_int(year), to_int(month), to_int(date));
    let ym = y + (m / 12.0).floor();
    // A year this far from 1970 cannot give a time value in the permitted range.
    if ym.abs() > 400_000.0 {
        return f64::NAN;
    }
    let mn = modulo(m, 12.0) as usize;
    let leap = if mn >= 2 && is_leap(ym) { 1.0 } else { 0.0 };
    day_from_year(ym) + MONTH_START[mn] + leap + dt - 1.0
}

fn make_date(day: f64, time: f64) -> f64 {
    if !(day.is_finite() && time.is_finite()) {
        return f64::NAN;
    }
    let tv = day * MS_PER_DAY + time;
    if tv.is_finite() {
        tv
    } else {
        f64::NAN
    }
}

fn make_full_year(year: f64) -> f64 {
    if year.is_nan() {
        return f64::NAN;
    }
    let t = to_int(year);
    if (0.0..=99.0).contains(&t) {
        1900.0 + t
    } else {
        t
    }
}

fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > MAX_TIME {
        return f64::NAN;
    }
    to_int(t)
}

/// LocalTime: the time value plus the offset of the system time zone.
fn local_time(vm: &mut Vm, t: f64) -> JsResult<f64> {
    Ok(t + super::temporal::system_offset_ms(vm, t)?)
}

/// UTC: the time value of a local time in the system time zone.
fn utc(vm: &mut Vm, t: f64) -> JsResult<f64> {
    if !t.is_finite() {
        return Ok(f64::NAN);
    }
    super::temporal::system_utc_ms(vm, t)
}

/// The time now from the clock of the host, in milliseconds.
fn now(vm: &Vm) -> f64 {
    vm.zones.clock.now().div_euclid(1_000_000) as f64
}

// ---- Text formats ----

fn year_text(y: f64) -> String {
    format!("{}{:04}", if y < 0.0 { "-" } else { "" }, y.abs())
}

fn date_string(t: f64) -> String {
    let (m, d) = month_and_date(t);
    format!("{} {} {:02} {}", WEEKDAYS[week_day(t) as usize], MONTHS[m as usize], d, year_text(year_from_time(t)))
}

fn time_string(t: f64) -> String {
    format!("{:02}:{:02}:{:02} GMT", hour_from_time(t), min_from_time(t), sec_from_time(t))
}

/// TimeZoneString: the offset of the local time `t` of the time value `tv`. The name is present only for UTC.
fn time_zone_string(tv: f64, t: f64) -> String {
    let minutes = ((t - tv) / MS_PER_MINUTE).round();
    if minutes == 0.0 {
        return "+0000 (UTC)".into();
    }
    let a = minutes.abs();
    format!("{}{:02}{:02}", if minutes < 0.0 { '-' } else { '+' }, (a / 60.0).floor(), a % 60.0)
}

fn to_date_string(vm: &mut Vm, tv: f64) -> JsResult<String> {
    if tv.is_nan() {
        return Ok("Invalid Date".into());
    }
    let t = local_time(vm, tv)?;
    Ok(format!("{} {}{}", date_string(t), time_string(t), time_zone_string(tv, t)))
}

fn utc_string(tv: f64) -> String {
    if tv.is_nan() {
        return "Invalid Date".into();
    }
    let (m, d) = month_and_date(tv);
    format!("{}, {:02} {} {} {}", WEEKDAYS[week_day(tv) as usize], d, MONTHS[m as usize], year_text(year_from_time(tv)), time_string(tv))
}

fn iso_string(tv: f64) -> String {
    let y = year_from_time(tv);
    let (m, d) = month_and_date(tv);
    let year = if (0.0..=9999.0).contains(&y) { format!("{y:04}") } else { format!("{}{:06}", if y < 0.0 { "-" } else { "+" }, y.abs()) };
    format!("{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", m + 1.0, d, hour_from_time(tv), min_from_time(tv), sec_from_time(tv), ms_from_time(tv))
}

// ---- Date.parse ----

struct Scanner<'a> {
    s: &'a [u8],
    pos: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            return true;
        }
        false
    }
    /// Read exactly `n` decimal digits.
    fn digits(&mut self, n: usize) -> Option<f64> {
        let end = self.pos + n;
        let part = self.s.get(self.pos..end)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.pos = end;
        Some(part.iter().fold(0.0, |v, c| v * 10.0 + (c - b'0') as f64))
    }
    /// Read one or more decimal digits. Return the value and the number of digits.
    fn number(&mut self) -> Option<(f64, usize)> {
        let start = self.pos;
        let mut v = 0.0;
        while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
            v = v * 10.0 + (c - b'0') as f64;
            self.pos += 1;
        }
        (self.pos > start).then_some((v, self.pos - start))
    }
    fn skip_spaces(&mut self) {
        while self.eat(b' ') {}
    }
    fn word(&mut self) -> &[u8] {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.pos += 1;
        }
        &self.s[start..self.pos]
    }
}

fn days_in_month(y: f64, m: f64) -> f64 {
    match m as u32 {
        2 => {
            if is_leap(y) {
                29.0
            } else {
                28.0
            }
        }
        4 | 6 | 9 | 11 => 30.0,
        _ => 31.0,
    }
}

/// The Date Time String Format (the simplified ISO 8601 format of ECMA-262).
/// The second result is true for a local time: a form with a time and without an offset.
fn parse_iso(s: &[u8]) -> Option<(f64, bool)> {
    let mut sc = Scanner { s, pos: 0 };
    let year = match sc.peek()? {
        sign @ (b'+' | b'-') => {
            sc.pos += 1;
            let y = sc.digits(6)?;
            if sign == b'-' {
                // The year 0 has no negative form.
                if y == 0.0 {
                    return None;
                }
                -y
            } else {
                y
            }
        }
        _ => sc.digits(4)?,
    };
    let (mut month, mut date) = (1.0, 1.0);
    if sc.eat(b'-') {
        month = sc.digits(2)?;
        if sc.eat(b'-') {
            date = sc.digits(2)?;
        }
    }
    if !(1.0..=12.0).contains(&month) || date < 1.0 || date > days_in_month(year, month) {
        return None;
    }
    let (mut h, mut mi, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
    let mut offset = 0.0;
    let mut local = false;
    if sc.eat(b'T') {
        h = sc.digits(2)?;
        if !sc.eat(b':') {
            return None;
        }
        mi = sc.digits(2)?;
        if sc.eat(b':') {
            sec = sc.digits(2)?;
            if sc.eat(b'.') {
                let (v, n) = sc.number()?;
                // Only the milliseconds are kept.
                ms = (v * 1000.0 / 10f64.powi(n as i32)).floor();
            }
        }
        if h > 24.0 || mi > 59.0 || sec > 59.0 || (h == 24.0 && (mi != 0.0 || sec != 0.0 || ms != 0.0)) {
            return None;
        }
        // A date-time form without an offset is a local time.
        if !sc.eat(b'Z') {
            local = !matches!(sc.peek(), Some(b'+' | b'-'));
            if let Some(sign @ (b'+' | b'-')) = sc.peek() {
                sc.pos += 1;
                let oh = sc.digits(2)?;
                if !sc.eat(b':') {
                    return None;
                }
                let om = sc.digits(2)?;
                if oh > 23.0 || om > 59.0 {
                    return None;
                }
                offset = (oh * 60.0 + om) * MS_PER_MINUTE * if sign == b'-' { -1.0 } else { 1.0 };
            }
        }
    }
    if sc.pos != s.len() {
        return None;
    }
    Some((make_date(make_day(year, month - 1.0, date), make_time(h, mi, sec, ms)) - offset, local))
}

/// The formats of `toString` and `toUTCString`, and forms near them:
/// `[Tue[,]] Feb 01 2022 [10:00[:00]] [GMT|UTC|Z][+0000] [(UTC)]` and `[Tue[,]] 01 Feb 2022 ...`.
/// The second result is true for a local time: a form without `GMT`, `UTC`, `Z`, and an offset.
fn parse_legacy(s: &[u8]) -> Option<(f64, bool)> {
    let mut sc = Scanner { s, pos: 0 };
    let mut month = None;
    let mut date = None;
    let mut year = None;
    let mut time = None;
    let mut offset = 0.0;
    let mut local = true;
    loop {
        sc.skip_spaces();
        let Some(c) = sc.peek() else { break };
        if c.is_ascii_alphabetic() {
            let w = sc.word().to_ascii_lowercase();
            if let Some(m) = MONTHS.iter().position(|m| m.to_ascii_lowercase().as_bytes() == w) {
                if month.replace(m as f64).is_some() {
                    return None;
                }
            } else if WEEKDAYS.iter().any(|d| d.to_ascii_lowercase().as_bytes() == w) {
                sc.eat(b',');
            } else if matches!(w.as_slice(), b"gmt" | b"utc" | b"z") {
                local = false;
            } else {
                return None;
            }
        } else if c == b'(' {
            while sc.peek()? != b')' {
                sc.pos += 1;
            }
            sc.pos += 1;
        } else if c == b'+' || c == b'-' {
            sc.pos += 1;
            let (v, n) = sc.number()?;
            let sign = if c == b'-' { -1.0 } else { 1.0 };
            if time.is_some() && n == 4 {
                local = false;
                offset = sign * ((v / 100.0).floor() * 60.0 + v % 100.0) * MS_PER_MINUTE;
            } else if time.is_none() && year.is_none() && date.is_some() && month.is_some() {
                year = Some(sign * v);
            } else {
                return None;
            }
        } else if c.is_ascii_digit() {
            let (v, n) = sc.number()?;
            if sc.eat(b':') {
                let mi = sc.digits(2)?;
                let sec = if sc.eat(b':') { sc.digits(2)? } else { 0.0 };
                if n > 2 || v > 24.0 || mi > 59.0 || sec > 59.0 || time.replace(make_time(v, mi, sec, 0.0)).is_some() {
                    return None;
                }
            } else if date.is_none() && n <= 2 {
                date = Some(v);
            } else if year.is_none() {
                year = Some(v);
            } else {
                return None;
            }
        } else {
            return None;
        }
    }
    let (year, month, date) = (year?, month?, date?);
    if !(1.0..=31.0).contains(&date) {
        return None;
    }
    Some((make_date(make_day(year, month, date), time.unwrap_or(0.0)) - offset, local))
}

fn parse_date(vm: &mut Vm, s: &[u16]) -> JsResult<f64> {
    let s = numconv::trim(s);
    if s.iter().any(|c| *c > 0x7F) {
        return Ok(f64::NAN);
    }
    let bytes: Vec<u8> = s.iter().map(|c| *c as u8).collect();
    let t = match parse_iso(&bytes).or_else(|| parse_legacy(&bytes)) {
        Some((t, true)) => utc(vm, t)?,
        Some((t, false)) => t,
        None => f64::NAN,
    };
    Ok(time_clip(t))
}

// ---- The constructor and its functions ----

fn date_value(vm: &Vm, v: Value) -> Option<f64> {
    match v.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::Date(t)) => Some(*t),
        _ => None,
    }
}

fn this_time(vm: &mut Vm, this: Value) -> JsResult<f64> {
    match date_value(vm, this) {
        Some(t) => Ok(t),
        None => vm.type_err("Date.prototype method called on incompatible receiver"),
    }
}

fn set_this_time(vm: &mut Vm, this: Value, t: f64) -> Value {
    if let Some(o) = this.as_obj() {
        vm.heap.obj_mut(o).kind = ObjectKind::Date(t);
    }
    Value::num(t)
}

/// Convert the arguments from `first` to numbers, in order. A position without an argument gives `None`.
fn numbers<const N: usize>(vm: &mut Vm, args: &[Value], first: usize) -> JsResult<[Option<f64>; N]> {
    let mut out = [None; N];
    for (i, slot) in out.iter_mut().enumerate() {
        if let Some(a) = args.get(first + i) {
            *slot = Some(vm.to_number(*a)?);
        }
    }
    Ok(out)
}

/// The time value of the fields: year, month, date, hours, minutes, seconds, milliseconds.
fn from_fields(f: [Option<f64>; 7]) -> f64 {
    let v = |i: usize, default: f64| f[i].unwrap_or(default);
    let yr = make_full_year(v(0, f64::NAN));
    make_date(make_day(yr, v(1, 0.0), v(2, 1.0)), make_time(v(3, 0.0), v(4, 0.0), v(5, 0.0), v(6, 0.0)))
}

fn date_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        let text = to_date_string(vm, now(vm))?;
        return Ok(vm.str(&text));
    }
    let dv = match args.len() {
        0 => now(vm),
        1 => {
            let tv = match date_value(vm, args[0]) {
                Some(t) => t,
                None => {
                    let p = vm.to_primitive(args[0], "default")?;
                    match p.as_str() {
                        Some(s) => {
                            let d = vm.heap.str_data(s).clone();
                            parse_date(vm, &d)?
                        }
                        None => vm.to_number(p)?,
                    }
                }
            };
            time_clip(tv)
        }
        _ => {
            let local = from_fields(numbers(vm, args, 0)?);
            time_clip(utc(vm, local)?)
        }
    };
    let default = vm.realm.intrinsics["DatePrototype"];
    Ok(Value::obj(vm.create_from_ctor(nt, default, ObjectKind::Date(dv))?))
}

fn date_now(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::num(now(vm)))
}

fn date_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    Ok(Value::num(parse_date(vm, &s)?))
}

fn date_utc(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let f: [Option<f64>; 7] = numbers(vm, args, 0)?;
    Ok(Value::num(time_clip(from_fields(f))))
}

// ---- Getters ----

macro_rules! getter {
    ($name:ident, $local:expr, $f:expr) => {
        fn $name(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
            let t = this_time(vm, this)?;
            if t.is_nan() {
                return Ok(Value::NAN);
            }
            let t = if $local { local_time(vm, t)? } else { t };
            let f: fn(f64) -> f64 = $f;
            Ok(Value::num(f(t)))
        }
    };
}

getter!(get_date, true, date_from_time);
getter!(get_day, true, week_day);
getter!(get_full_year, true, year_from_time);
getter!(get_hours, true, hour_from_time);
getter!(get_milliseconds, true, ms_from_time);
getter!(get_minutes, true, min_from_time);
getter!(get_month, true, month_from_time);
getter!(get_seconds, true, sec_from_time);
getter!(get_utc_date, false, date_from_time);
getter!(get_utc_day, false, week_day);
getter!(get_utc_full_year, false, year_from_time);
getter!(get_utc_hours, false, hour_from_time);
getter!(get_utc_milliseconds, false, ms_from_time);
getter!(get_utc_minutes, false, min_from_time);
getter!(get_utc_month, false, month_from_time);
getter!(get_utc_seconds, false, sec_from_time);
getter!(get_year, true, |t| year_from_time(t) - 1900.0);

fn get_timezone_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    Ok(Value::num((t - local_time(vm, t)?) / MS_PER_MINUTE + 0.0))
}

fn get_time(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::num(this_time(vm, this)?))
}

// ---- Setters ----

/// Shared by the setters of the time fields. `first` is the field of the first argument: 0 hours, 1 minutes, 2 seconds, 3 milliseconds.
fn set_time_fields<const N: usize>(vm: &mut Vm, this: Value, args: &[Value], first: usize, local: bool) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let mut given: [Option<f64>; N] = numbers(vm, args, 0)?;
    if args.is_empty() {
        given[0] = Some(f64::NAN);
    }
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    let t = if local { local_time(vm, t)? } else { t };
    let mut f = [hour_from_time(t), min_from_time(t), sec_from_time(t), ms_from_time(t)];
    for (i, g) in given.iter().enumerate() {
        if let Some(g) = g {
            f[first + i] = *g;
        }
    }
    let date = make_date(day(t), make_time(f[0], f[1], f[2], f[3]));
    let u = time_clip(if local { utc(vm, date)? } else { date });
    Ok(set_this_time(vm, this, u))
}

/// Shared by the setters of the date fields. `first` is the field of the first argument: 0 year, 1 month, 2 date.
fn set_date_fields<const N: usize>(vm: &mut Vm, this: Value, args: &[Value], first: usize, local: bool) -> JsResult<Value> {
    let mut t = this_time(vm, this)?;
    let mut given: [Option<f64>; N] = numbers(vm, args, 0)?;
    if args.is_empty() {
        given[0] = Some(f64::NAN);
    }
    if t.is_nan() {
        // Only the setters of the year can change an invalid date.
        if first != 0 {
            return Ok(Value::NAN);
        }
        t = 0.0;
    } else if local {
        t = local_time(vm, t)?;
    }
    let (m, d) = month_and_date(t);
    let mut f = [year_from_time(t), m, d];
    for (i, g) in given.iter().enumerate() {
        if let Some(g) = g {
            f[first + i] = *g;
        }
    }
    let date = make_date(make_day(f[0], f[1], f[2]), time_within_day(t));
    let u = time_clip(if local { utc(vm, date)? } else { date });
    Ok(set_this_time(vm, this, u))
}

macro_rules! setter {
    ($name:ident, $shared:ident, $n:literal, $first:literal, $local:literal) => {
        fn $name(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
            $shared::<$n>(vm, this, args, $first, $local)
        }
    };
}

setter!(set_hours, set_time_fields, 4, 0, true);
setter!(set_minutes, set_time_fields, 3, 1, true);
setter!(set_seconds, set_time_fields, 2, 2, true);
setter!(set_milliseconds, set_time_fields, 1, 3, true);
setter!(set_utc_hours, set_time_fields, 4, 0, false);
setter!(set_utc_minutes, set_time_fields, 3, 1, false);
setter!(set_utc_seconds, set_time_fields, 2, 2, false);
setter!(set_utc_milliseconds, set_time_fields, 1, 3, false);
setter!(set_full_year, set_date_fields, 3, 0, true);
setter!(set_month, set_date_fields, 2, 1, true);
setter!(set_date, set_date_fields, 1, 2, true);
setter!(set_utc_full_year, set_date_fields, 3, 0, false);
setter!(set_utc_month, set_date_fields, 2, 1, false);
setter!(set_utc_date, set_date_fields, 1, 2, false);

fn set_time(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    this_time(vm, this)?;
    let t = vm.to_number(arg(args, 0))?;
    Ok(set_this_time(vm, this, time_clip(t)))
}

fn set_year(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    let y = vm.to_number(arg(args, 0))?;
    let t = if t.is_nan() { 0.0 } else { local_time(vm, t)? };
    let (m, d) = month_and_date(t);
    let date = make_date(make_day(make_full_year(y), m, d), time_within_day(t));
    let u = time_clip(utc(vm, date)?);
    Ok(set_this_time(vm, this, u))
}

// ---- Conversions to text ----

macro_rules! to_text {
    ($name:ident, $f:expr) => {
        fn $name(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
            let tv = this_time(vm, this)?;
            let f: fn(&mut Vm, f64) -> JsResult<String> = $f;
            let s = if tv.is_nan() { "Invalid Date".to_string() } else { f(vm, tv)? };
            Ok(vm.str(&s))
        }
    };
}

to_text!(to_string, to_date_string);
to_text!(to_date_string_method, |vm, tv| Ok(date_string(local_time(vm, tv)?)));
to_text!(to_time_string, |vm, tv| {
    let t = local_time(vm, tv)?;
    Ok(format!("{}{}", time_string(t), time_zone_string(tv, t)))
});
to_text!(to_utc_string, |_, tv| Ok(utc_string(tv)));

fn to_iso_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let tv = this_time(vm, this)?;
    if tv.is_nan() {
        return vm.range_err("Invalid time value");
    }
    Ok(vm.str(&iso_string(tv)))
}

fn to_temporal_instant(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let tv = this_time(vm, this)?;
    super::temporal::instant_from_epoch_ms(vm, tv)
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = Value::obj(vm.to_object(this)?);
    let tv = vm.to_primitive(o, "number")?;
    if tv.as_num().is_some_and(|n| !n.is_finite()) {
        return Ok(Value::NULL);
    }
    let k = vm.key("toISOString");
    let f = vm.get_v(o, k)?;
    vm.call(f, o, &[])
}

fn to_primitive(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("Date.prototype[Symbol.toPrimitive] called on non-object") };
    let hint = match arg(args, 0).as_str() {
        Some(s) => vm.heap.str_to_rust(s),
        None => String::new(),
    };
    let order = match hint.as_str() {
        "string" | "default" => [vm.names.to_string, vm.names.value_of],
        "number" => [vm.names.value_of, vm.names.to_string],
        _ => return vm.type_err("Invalid hint"),
    };
    // OrdinaryToPrimitive.
    for name in order {
        let m = vm.get(o, PropKey::Atom(name), this)?;
        if vm.is_callable(m) {
            let r = vm.call(m, this, &[])?;
            if !r.is_object() {
                return Ok(r);
            }
        }
    }
    vm.type_err("Cannot convert object to primitive value")
}

/// `toLocaleString` (`K` is 0), `toLocaleDateString` (1), and `toLocaleTimeString` (2).
fn to_locale_string<const K: u8>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let t = this_time(vm, this)?;
    super::intl::datetimeformat::date_to_locale_string(vm, t, args, K)
}

pub fn install(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.realm.intrinsics.insert("DatePrototype", proto);
    let c = vm.make_ctor("Date", 7, date_ctor, proto);
    vm.method(c, "now", 0, date_now);
    vm.method(c, "parse", 1, date_parse);
    vm.method(c, "UTC", 7, date_utc);
    for (name, len, f) in [
        ("getDate", 0, get_date as NativeFn),
        ("getDay", 0, get_day),
        ("getFullYear", 0, get_full_year),
        ("getHours", 0, get_hours),
        ("getMilliseconds", 0, get_milliseconds),
        ("getMinutes", 0, get_minutes),
        ("getMonth", 0, get_month),
        ("getSeconds", 0, get_seconds),
        ("getTime", 0, get_time),
        ("getTimezoneOffset", 0, get_timezone_offset),
        ("getUTCDate", 0, get_utc_date),
        ("getUTCDay", 0, get_utc_day),
        ("getUTCFullYear", 0, get_utc_full_year),
        ("getUTCHours", 0, get_utc_hours),
        ("getUTCMilliseconds", 0, get_utc_milliseconds),
        ("getUTCMinutes", 0, get_utc_minutes),
        ("getUTCMonth", 0, get_utc_month),
        ("getUTCSeconds", 0, get_utc_seconds),
        ("getYear", 0, get_year),
        ("setDate", 1, set_date),
        ("setFullYear", 3, set_full_year),
        ("setHours", 4, set_hours),
        ("setMilliseconds", 1, set_milliseconds),
        ("setMinutes", 3, set_minutes),
        ("setMonth", 2, set_month),
        ("setSeconds", 2, set_seconds),
        ("setTime", 1, set_time),
        ("setUTCDate", 1, set_utc_date),
        ("setUTCFullYear", 3, set_utc_full_year),
        ("setUTCHours", 4, set_utc_hours),
        ("setUTCMilliseconds", 1, set_utc_milliseconds),
        ("setUTCMinutes", 3, set_utc_minutes),
        ("setUTCMonth", 2, set_utc_month),
        ("setUTCSeconds", 2, set_utc_seconds),
        ("setYear", 1, set_year),
        ("toDateString", 0, to_date_string_method),
        ("toISOString", 0, to_iso_string),
        ("toJSON", 1, to_json),
        ("toTemporalInstant", 0, to_temporal_instant),
        ("toLocaleDateString", 0, to_locale_string::<1>),
        ("toLocaleString", 0, to_locale_string::<0>),
        ("toLocaleTimeString", 0, to_locale_string::<2>),
        ("toString", 0, to_string),
        ("toTimeString", 0, to_time_string),
        ("valueOf", 0, get_time),
    ] {
        vm.method(proto, name, len, f);
    }
    // `toGMTString` is the same function object as `toUTCString`.
    let f = vm.method(proto, "toUTCString", 0, to_utc_string);
    vm.data(proto, "toGMTString", f, WC);
    let sym = vm.realm.sym_to_primitive;
    vm.method_sym(proto, sym, "[Symbol.toPrimitive]", 1, to_primitive, CONFIGURABLE);
}
