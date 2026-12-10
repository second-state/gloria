//! The text formats of Temporal: the ISO 8601 and RFC 9557 grammar of the specification, and the duration format.

use super::calendar::{days_in_month, Time};

struct Cur<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cur<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            return true;
        }
        false
    }
    fn at_end(&self) -> bool {
        self.i == self.s.len()
    }
    fn has_digits(&self, n: usize) -> bool {
        self.s.len() >= self.i + n && self.s[self.i..self.i + n].iter().all(u8::is_ascii_digit)
    }
    /// Exactly `n` digits.
    fn digits(&mut self, n: usize) -> Option<i64> {
        if !self.has_digits(n) {
            return None;
        }
        let v = self.s[self.i..self.i + n].iter().fold(0i64, |a, c| a * 10 + (c - b'0') as i64);
        self.i += n;
        Some(v)
    }
    fn two(&mut self, min: i64, max: i64) -> Option<i64> {
        self.digits(2).filter(|v| (min..=max).contains(v))
    }
    fn sign(&mut self) -> Option<i64> {
        if self.eat(b'+') {
            Some(1)
        } else if self.eat(b'-') {
            Some(-1)
        } else {
            None
        }
    }
    /// A fraction of 1 to 9 digits after `.` or `,`. The result is in units of 10^-9.
    fn fraction(&mut self) -> Option<i64> {
        if !matches!(self.peek(), Some(b'.' | b',')) {
            return Some(0);
        }
        self.i += 1;
        let start = self.i;
        let mut v = 0;
        while self.i - start < 9 && self.has_digits(1) {
            v = v * 10 + (self.s[self.i] - b'0') as i64;
            self.i += 1;
        }
        if self.i == start {
            return None;
        }
        Some(v * 10i64.pow(9 - (self.i - start) as u32))
    }
}

/// A UTC offset in a text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Offset {
    pub ns: i64,
    /// The text has a seconds part.
    pub has_seconds: bool,
}

/// The result of ParseISODateTime.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct IsoParse {
    pub year: Option<i64>,
    pub month: i64,
    pub day: i64,
    /// `None` when the text has no time (start of day).
    pub time: Option<Time>,
    pub z: bool,
    pub offset: Option<Offset>,
    /// The content of the time zone annotation.
    pub tz: Option<String>,
    pub calendar: Option<String>,
    /// The text is a year and month without a day, or a month and day without a year.
    pub short: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// TemporalDateTimeString[~Zoned]
    DateTime,
    /// TemporalDateTimeString[+Zoned]
    Zoned,
    Instant,
    Time,
    YearMonth,
    MonthDay,
}

fn year(c: &mut Cur) -> Option<i64> {
    match c.sign() {
        Some(s) => {
            let v = c.digits(6)?;
            if s < 0 && v == 0 {
                return None;
            }
            Some(s * v)
        }
        None => c.digits(4),
    }
}

fn date(c: &mut Cur) -> Option<(i64, i64, i64)> {
    let y = year(c)?;
    let (m, d);
    if c.eat(b'-') {
        m = c.two(1, 12)?;
        if !c.eat(b'-') {
            return None;
        }
        d = c.two(1, 31)?;
    } else {
        m = c.two(1, 12)?;
        d = c.two(1, 31)?;
    }
    if d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// Hours, then optional minutes and seconds. `leap` permits the second 60.
/// The result is hours, minutes, seconds, fraction, and "has seconds".
fn hms(c: &mut Cur, leap: bool, seconds: bool) -> Option<(i64, i64, i64, i64, bool)> {
    let h = c.two(0, 23)?;
    let (mut mi, mut s, mut f, mut has_s) = (0, 0, 0, false);
    let max_s = if leap { 60 } else { 59 };
    if c.peek() == Some(b':') {
        c.i += 1;
        mi = c.two(0, 59)?;
        if seconds && c.peek() == Some(b':') {
            c.i += 1;
            s = c.two(0, max_s)?;
            f = c.fraction()?;
            has_s = true;
        }
    } else if c.has_digits(2) {
        mi = c.two(0, 59)?;
        if seconds && c.has_digits(2) {
            s = c.two(0, max_s)?;
            f = c.fraction()?;
            has_s = true;
        }
    }
    Some((h, mi, s.min(59), f, has_s))
}

fn time(c: &mut Cur) -> Option<Time> {
    let (hour, minute, second, f, _) = hms(c, true, true)?;
    Some(Time { hour, minute, second, ms: f / 1_000_000, us: f / 1000 % 1000, ns: f % 1000 })
}

fn offset(c: &mut Cur, seconds: bool) -> Option<Offset> {
    let sign = c.sign()?;
    let (h, mi, s, f, has_seconds) = hms(c, false, seconds)?;
    Some(Offset { ns: sign * (((h * 60 + mi) * 60 + s) * 1_000_000_000 + f), has_seconds })
}

/// ParseDateTimeUTCOffset: the full text is a UTC offset.
pub fn parse_offset(s: &str, seconds: bool) -> Option<Offset> {
    let mut c = Cur { s: s.as_bytes(), i: 0 };
    let o = offset(&mut c, seconds)?;
    c.at_end().then_some(o)
}

/// TimeZoneIANAName.
pub fn is_iana_name(s: &str) -> bool {
    !s.is_empty()
        && s.split('/').all(|part| {
            let b = part.as_bytes();
            let lead = |c: u8| c.is_ascii_alphabetic() || c == b'.' || c == b'_';
            !b.is_empty() && lead(b[0]) && b.iter().all(|c| lead(*c) || c.is_ascii_digit() || *c == b'-' || *c == b'+')
        })
}

fn is_annotation_key(s: &[u8]) -> bool {
    let lead = |c: u8| c.is_ascii_lowercase() || c == b'_';
    !s.is_empty() && lead(s[0]) && s.iter().all(|c| lead(*c) || c.is_ascii_digit() || *c == b'-')
}

/// AnnotationValue.
pub fn is_annotation_value(s: &str) -> bool {
    !s.is_empty() && s.split('-').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric()))
}

/// The time zone annotation and the other annotations. The text must end after them.
fn annotations(c: &mut Cur, out: &mut IsoParse) -> Option<()> {
    let mut first = true;
    let (mut calendars, mut critical_calendar) = (0, false);
    while c.eat(b'[') {
        let critical = c.eat(b'!');
        let start = c.i;
        while c.peek()? != b']' {
            c.i += 1;
        }
        let body = &c.s[start..c.i];
        c.i += 1;
        match body.iter().position(|b| *b == b'=') {
            None => {
                let text = std::str::from_utf8(body).ok()?;
                if !first || !(parse_offset(text, false).is_some() || is_iana_name(text)) {
                    return None;
                }
                out.tz = Some(text.to_string());
            }
            Some(eq) => {
                let (key, value) = (&body[..eq], std::str::from_utf8(&body[eq + 1..]).ok()?);
                if !is_annotation_key(key) || !is_annotation_value(value) {
                    return None;
                }
                if key == b"u-ca" {
                    calendars += 1;
                    critical_calendar |= critical;
                    if out.calendar.is_none() {
                        out.calendar = Some(value.to_string());
                    }
                } else if critical {
                    return None;
                }
            }
        }
        first = false;
    }
    if calendars > 1 && critical_calendar {
        return None;
    }
    c.at_end().then_some(())
}

/// Date, then an optional time with an optional offset.
fn date_time(c: &mut Cur, out: &mut IsoParse, allow_z: bool, time_required: bool, offset_required: bool) -> Option<()> {
    let (y, m, d) = date(c)?;
    (out.year, out.month, out.day) = (Some(y), m, d);
    if matches!(c.peek(), Some(b'T' | b't' | b' ')) {
        c.i += 1;
        out.time = Some(time(c)?);
        if matches!(c.peek(), Some(b'Z' | b'z')) {
            if !allow_z {
                return None;
            }
            c.i += 1;
            out.z = true;
        } else if matches!(c.peek(), Some(b'+' | b'-')) {
            out.offset = Some(offset(c, true)?);
        }
    } else if time_required {
        return None;
    }
    if offset_required && !out.z && out.offset.is_none() {
        return None;
    }
    Some(())
}

fn try_format(s: &[u8], f: Format, alt: u8) -> Option<IsoParse> {
    let mut c = Cur { s, i: 0 };
    let mut out = IsoParse { month: 1, day: 1, ..Default::default() };
    match (f, alt) {
        (Format::DateTime, 0) | (Format::YearMonth, 1) | (Format::MonthDay, 1) => date_time(&mut c, &mut out, false, false, false)?,
        (Format::Time, 1) => date_time(&mut c, &mut out, false, true, false)?,
        (Format::Zoned, 0) => date_time(&mut c, &mut out, true, false, false)?,
        (Format::Instant, 0) => date_time(&mut c, &mut out, true, true, true)?,
        (Format::Time, 0) => {
            let designator = c.eat(b'T') || c.eat(b't');
            out.time = Some(time(&mut c)?);
            if matches!(c.peek(), Some(b'+' | b'-')) {
                out.offset = Some(offset(&mut c, true)?);
            }
            if !designator {
                // A text that is also a month-day or a year-month is not a time.
                let text = &s[..c.i];
                if short_month_day(text).is_some_and(|r| r.2 == text.len()) || short_year_month(text).is_some_and(|r| r.2 == text.len()) {
                    return None;
                }
            }
        }
        (Format::YearMonth, 0) => {
            let (y, m, used) = short_year_month(s)?;
            (out.year, out.month) = (Some(y), m);
            out.short = true;
            c.i = used;
        }
        (Format::MonthDay, 0) => {
            let (m, d, used) = short_month_day(s)?;
            (out.month, out.day) = (m, d);
            out.short = true;
            c.i = used;
        }
        _ => return None,
    }
    annotations(&mut c, &mut out)?;
    if f == Format::Zoned && out.tz.is_none() {
        return None;
    }
    Some(out)
}

/// DateSpecYearMonth at the start of the text. The result has the number of bytes that it used.
fn short_year_month(s: &[u8]) -> Option<(i64, i64, usize)> {
    let mut c = Cur { s, i: 0 };
    let y = year(&mut c)?;
    c.eat(b'-');
    let m = c.two(1, 12)?;
    Some((y, m, c.i))
}

/// DateSpecMonthDay at the start of the text. The day must be in the month in a leap year.
fn short_month_day(s: &[u8]) -> Option<(i64, i64, usize)> {
    let mut c = Cur { s, i: 0 };
    if c.eat(b'-') && !c.eat(b'-') {
        return None;
    }
    let m = c.two(1, 12)?;
    c.eat(b'-');
    let d = c.two(1, 31)?;
    if d > days_in_month(1972, m) {
        return None;
    }
    Some((m, d, c.i))
}

/// ParseISODateTime. The first format that matches gives the result.
pub fn parse_iso(s: &str, formats: &[Format]) -> Option<IsoParse> {
    for f in formats {
        for alt in 0..2 {
            if let Some(r) = try_format(s.as_bytes(), *f, alt) {
                return Some(r);
            }
        }
    }
    None
}

/// The result of ParseTemporalDurationString: the sign and the ten values. The values are not negative.
pub struct DurationParse {
    pub sign: f64,
    pub values: [f64; 10],
}

/// An integer of any length. The result is the nearest Number.
fn number(c: &mut Cur) -> Option<f64> {
    let start = c.i;
    while c.has_digits(1) {
        c.i += 1;
    }
    if c.i == start {
        return None;
    }
    std::str::from_utf8(&c.s[start..c.i]).ok()?.parse::<f64>().ok()
}

pub fn parse_duration(s: &str) -> Option<DurationParse> {
    let mut c = Cur { s: s.as_bytes(), i: 0 };
    let sign = c.sign().unwrap_or(1) as f64;
    if !(c.eat(b'P') || c.eat(b'p')) {
        return None;
    }
    let mut v = [0f64; 10];
    let mut any = false;
    let mut next = 0;
    while c.has_digits(1) {
        let n = number(&mut c)?;
        let idx = match c.peek()?.to_ascii_uppercase() {
            b'Y' => 0,
            b'M' => 1,
            b'W' => 2,
            b'D' => 3,
            _ => return None,
        };
        if idx < next {
            return None;
        }
        c.i += 1;
        next = idx + 1;
        v[idx] = n;
        any = true;
    }
    if c.eat(b'T') || c.eat(b't') {
        let mut next = 4;
        let mut any_time = false;
        let mut fraction_seen = false;
        while c.has_digits(1) {
            if fraction_seen {
                return None;
            }
            let n = number(&mut c)?;
            let has_fraction = matches!(c.peek(), Some(b'.' | b','));
            let f = c.fraction()?;
            let idx = match c.peek()?.to_ascii_uppercase() {
                b'H' => 4,
                b'M' => 5,
                b'S' => 6,
                _ => return None,
            };
            if idx < next {
                return None;
            }
            c.i += 1;
            next = idx + 1;
            v[idx] = n;
            any_time = true;
            if has_fraction {
                fraction_seen = true;
                // The fraction in nanoseconds of the smaller units.
                let mut ns = f * [3600, 60, 1][idx - 4];
                if idx == 4 {
                    v[5] = (ns / 60_000_000_000) as f64;
                    ns %= 60_000_000_000;
                }
                if idx <= 5 {
                    v[6] = (ns / 1_000_000_000) as f64;
                    ns %= 1_000_000_000;
                }
                v[7] = (ns / 1_000_000) as f64;
                v[8] = (ns / 1000 % 1000) as f64;
                v[9] = (ns % 1000) as f64;
            }
        }
        if !any_time {
            return None;
        }
        any = true;
    }
    (any && c.at_end()).then_some(DurationParse { sign, values: v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_times() {
        let p = parse_iso("1976-11-18T15:23:30.123456789+01:00[Europe/Vienna][u-ca=iso8601]", &[Format::Zoned]).unwrap();
        assert_eq!((p.year, p.month, p.day), (Some(1976), 11, 18));
        assert_eq!(p.time.unwrap().ns, 789);
        assert_eq!(p.offset.unwrap().ns, 3_600_000_000_000);
        assert_eq!(p.tz.as_deref(), Some("Europe/Vienna"));
        assert_eq!(p.calendar.as_deref(), Some("iso8601"));
        assert!(parse_iso("1976-11-18T15:23Z", &[Format::DateTime]).is_none());
        assert!(parse_iso("1976-11-18T15:23Z", &[Format::Instant]).is_some());
        assert!(parse_iso("19761118T152330", &[Format::DateTime]).is_some());
        assert!(parse_iso("1976-1118", &[Format::DateTime]).is_none());
        assert!(parse_iso("-000000-01-01", &[Format::DateTime]).is_none());
        assert!(parse_iso("2021-02-29", &[Format::DateTime]).is_none());
        assert!(parse_iso("2021-01-01[!foo=bar]", &[Format::DateTime]).is_none());
    }

    #[test]
    fn times_and_short_forms() {
        assert!(parse_iso("1214", &[Format::Time]).is_none());
        assert!(parse_iso("T1214", &[Format::Time]).is_some());
        assert!(parse_iso("1314", &[Format::Time]).is_some());
        assert!(parse_iso("0230", &[Format::Time]).is_some());
        assert!(parse_iso("0229", &[Format::Time]).is_none());
        assert!(parse_iso("2021-12", &[Format::Time]).is_none());
        assert_eq!(parse_iso("2021-12", &[Format::YearMonth]).unwrap().month, 12);
        assert_eq!(parse_iso("--12-25", &[Format::MonthDay]).unwrap().day, 25);
        assert!(parse_iso("02-30", &[Format::MonthDay]).is_none());
    }

    #[test]
    fn durations() {
        let d = parse_duration("-P1Y2M3W4DT5H6M7.5S").unwrap();
        assert_eq!(d.sign, -1.0);
        assert_eq!(d.values, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 500.0, 0.0, 0.0]);
        assert_eq!(parse_duration("PT1.5H").unwrap().values[5], 30.0);
        assert!(parse_duration("P").is_none());
        assert!(parse_duration("PT").is_none());
        assert!(parse_duration("PT1.5H2M").is_none());
        assert!(parse_duration("P1M1Y").is_none());
    }
}
