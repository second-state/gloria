//! The microsyntaxes of HTML for numbers, dates, times, and colors in attribute values.
//!
//! HTML Standard, section 2.3.4 "Numbers", section 2.3.5 "Dates and times", and section 15.3.4 (the rules for
//! parsing a legacy font size). Each place of the browser that reads a number from an HTML attribute uses this
//! module. The "rules for parsing" functions are lenient: they skip ASCII white space at the start and ignore the
//! characters after the number. The "valid" functions check the strict syntax of a conforming value.
//!
//! The SVG renderer has its own number grammar (`crate::svg`).

/// The rules for parsing integers. A number that does not fit in `i64` saturates: a caller that has a smaller
/// range sees a value outside of its range.
pub fn parse_integer(text: &str) -> Option<i64> {
    let text = text.trim_ascii_start();
    let (negative, rest) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let digits = leading_digits(rest);
    if digits.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for b in digits.bytes() {
        let d = i64::from(b - b'0');
        value = value.saturating_mul(10);
        value = if negative { value.saturating_sub(d) } else { value.saturating_add(d) };
    }
    Some(value)
}

/// The rules for parsing non-negative integers. `"-0"` gives 0.
pub fn parse_non_negative_integer(text: &str) -> Option<i64> {
    parse_integer(text).filter(|v| *v >= 0)
}

/// The rules for parsing floating-point number values. The result is never -0. A value that rounds to an
/// infinity is an error.
pub fn parse_float(text: &str) -> Option<f64> {
    let text = text.trim_ascii_start();
    let (negative, rest) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let int = leading_digits(rest);
    let mut rest = &rest[int.len()..];
    let mut fraction = "";
    if int.is_empty() {
        // A full stop followed by a digit starts the fraction. Each other character is an error.
        match rest.strip_prefix('.') {
            Some(after) if after.starts_with(|c: char| c.is_ascii_digit()) => {}
            _ => return None,
        }
    }
    if let Some(after) = rest.strip_prefix('.') {
        fraction = leading_digits(after);
        rest = &after[fraction.len()..];
    }
    let mut exponent = String::new();
    if let Some(after) = rest.strip_prefix(['e', 'E']) {
        let (sign, after) = match after.as_bytes().first() {
            Some(b'-') => ("-", &after[1..]),
            Some(b'+') => ("", &after[1..]),
            _ => ("", after),
        };
        let digits = leading_digits(after);
        if !digits.is_empty() {
            exponent = format!("e{sign}{digits}");
        }
    }
    let int = if int.is_empty() { "0" } else { int };
    let value: f64 = format!("{}{int}.{fraction}0{exponent}", if negative { "-" } else { "" }).parse().ok()?;
    // Adding zero changes -0 to 0.
    value.is_finite().then_some(value + 0.0)
}

/// True for a valid integer: an optional `-` and one or more ASCII digits.
pub fn is_valid_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// True for a valid non-negative integer: one or more ASCII digits.
pub fn is_valid_non_negative_integer(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// True for a valid floating-point number: an optional `-`, digits with an optional fraction or only a fraction,
/// and an optional exponent. `"+1"`, `"1."`, `" 1"`, and `"1e"` are not valid.
pub fn is_valid_float(text: &str) -> bool {
    let rest = text.strip_prefix('-').unwrap_or(text);
    let int = leading_digits(rest);
    let mut rest = &rest[int.len()..];
    let mut fraction = "";
    if let Some(after) = rest.strip_prefix('.') {
        fraction = leading_digits(after);
        if fraction.is_empty() {
            return false;
        }
        rest = &after[fraction.len()..];
    }
    if int.is_empty() && fraction.is_empty() {
        return false;
    }
    if let Some(after) = rest.strip_prefix(['e', 'E']) {
        let after = after.strip_prefix(['-', '+']).unwrap_or(after);
        return is_valid_non_negative_integer(after);
    }
    rest.is_empty()
}

/// A valid floating-point number, as the number that it gives.
pub fn valid_float(text: &str) -> Option<f64> {
    if is_valid_float(text) { parse_float(text) } else { None }
}

/// The result of the rules for parsing dimension values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    /// A number of CSS pixels.
    Length(f64),
    /// A percentage.
    Percentage(f64),
}

/// The rules for parsing dimension values: ASCII digits with an optional fraction, then `%` for a percentage. The
/// characters after the number do not count, so `"100px"` and `"100abc"` give a length of 100. A sign is an error.
pub fn parse_dimension(text: &str) -> Option<Dimension> {
    let text = text.trim_ascii_start();
    let int = leading_digits(text);
    if int.is_empty() {
        return None;
    }
    let mut rest = &text[int.len()..];
    let mut fraction = "";
    if let Some(after) = rest.strip_prefix('.') {
        fraction = leading_digits(after);
        if fraction.is_empty() {
            return Some(Dimension::Length(int.parse().ok()?));
        }
        rest = &after[fraction.len()..];
    }
    let value: f64 = format!("{int}.{fraction}0").parse().ok().filter(|v: &f64| v.is_finite())?;
    Some(if rest.starts_with('%') { Dimension::Percentage(value) } else { Dimension::Length(value) })
}

/// The rules for parsing nonzero dimension values: zero is an error.
pub fn parse_nonzero_dimension(text: &str) -> Option<Dimension> {
    parse_dimension(text).filter(|d| !matches!(d, Dimension::Length(0.0) | Dimension::Percentage(0.0)))
}

/// The rules for parsing a legacy font size (the `size` attribute of `font`): 1 to 7, or `None` for no
/// presentational hint. `+n` and `-n` are relative to 3.
pub fn parse_legacy_font_size(text: &str) -> Option<u8> {
    let text = text.trim_ascii_start();
    let (mode, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (0, text),
    };
    let value = parse_non_negative_integer(leading_digits(rest))?;
    let value = match mode {
        1 => value.saturating_add(3),
        -1 => 3 - value.min(3),
        _ => value,
    };
    Some(value.clamp(1, 7) as u8)
}

/// True for a valid simple color: `#` and six ASCII hex digits.
pub fn is_valid_simple_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// The ASCII digits at the start of the text.
fn leading_digits(text: &str) -> &str {
    &text[..text.bytes().take_while(u8::is_ascii_digit).count()]
}

/// Reads exactly `n` ASCII digits at the start of the text.
fn digits_of(text: &str, n: usize) -> Option<(u32, &str)> {
    let part = text.get(..n)?;
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((part.parse().ok()?, &text[n..]))
}

/// A year of four or more digits that is greater than zero.
fn year_of(text: &str) -> Option<(u64, &str)> {
    let digits = leading_digits(text);
    if digits.len() < 4 {
        return None;
    }
    // A year with very many digits is valid. The value only matters for leap years and weeks.
    let tail = &digits[digits.len().saturating_sub(4)..];
    let all_zero = digits.bytes().all(|b| b == b'0');
    let year: u64 = if digits.len() > 18 { tail.parse::<u64>().ok()? + 10_000 } else { digits.parse().ok()? };
    (!all_zero).then_some((year, &text[digits.len()..]))
}

fn is_leap(year: u64) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// The number of days of a month of the proleptic Gregorian calendar.
pub fn days_in_month(year: u64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A month string: `YYYY-MM`.
fn month_of(text: &str) -> Option<(u64, u32, &str)> {
    let (year, rest) = year_of(text)?;
    let (month, rest) = digits_of(rest.strip_prefix('-')?, 2)?;
    (1..=12).contains(&month).then_some((year, month, rest))
}

/// A date string: `YYYY-MM-DD`. The result is the year, the month, the day, and the text after the date.
fn date_of(text: &str) -> Option<(u64, u32, u32, &str)> {
    let (year, month, rest) = month_of(text)?;
    let (day, rest) = digits_of(rest.strip_prefix('-')?, 2)?;
    (1..=days_in_month(year, month)).contains(&day).then_some((year, month, day, rest))
}

/// A time string that is all of the text: `HH:MM`, with optional seconds and one to three digits of a fraction.
/// The result is the hour, the minute, the second, and the fraction (an empty string for a part that is not there).
fn time_of(text: &str) -> Option<(&str, &str, &str, &str)> {
    let (hour, rest) = digits_of(text, 2)?;
    let (minute, mut rest) = digits_of(rest.strip_prefix(':')?, 2)?;
    if hour > 23 || minute > 59 {
        return None;
    }
    let (mut second, mut fraction) = ("", "");
    if let Some(after) = rest.strip_prefix(':') {
        let (s, after) = digits_of(after, 2)?;
        if s > 59 {
            return None;
        }
        second = &rest[1..3];
        rest = after;
        if let Some(after) = rest.strip_prefix('.') {
            fraction = leading_digits(after);
            if fraction.is_empty() || fraction.len() > 3 {
                return None;
            }
            rest = &after[fraction.len()..];
        }
    }
    rest.is_empty().then_some((&text[..2], &text[3..5], second, fraction))
}

/// True for a valid month string (`2024-02`).
pub fn is_valid_month(text: &str) -> bool {
    month_of(text).is_some_and(|(_, _, rest)| rest.is_empty())
}

/// True for a valid date string (`2024-02-29`).
pub fn is_valid_date(text: &str) -> bool {
    parse_date(text).is_some()
}

/// The year, the month, and the day of a valid date string.
pub fn parse_date(text: &str) -> Option<(u64, u32, u32)> {
    date_of(text).filter(|d| d.3.is_empty()).map(|(y, m, d, _)| (y, m, d))
}

/// The year and the month of a valid month string.
pub fn parse_month(text: &str) -> Option<(u64, u32)> {
    month_of(text).filter(|m| m.2.is_empty()).map(|(y, m, _)| (y, m))
}

/// The number of weeks of a week-year: 53 if 1 January is a Thursday, or a Wednesday in a leap year.
pub fn weeks_in_year(year: u64) -> u32 {
    // The weekday of 1 January (0 is Monday), from the Gregorian calendar.
    let y = (year - 1) % 400;
    let jan1 = (y + y / 4 - y / 100 + y / 400) % 7;
    if jan1 == 3 || (jan1 == 2 && is_leap(year)) { 53 } else { 52 }
}

/// The week-year and the week of a valid week string.
pub fn parse_week(text: &str) -> Option<(u64, u32)> {
    let (year, rest) = year_of(text)?;
    let (week, rest) = rest.strip_prefix("-W").and_then(|r| digits_of(r, 2))?;
    (rest.is_empty() && (1..=weeks_in_year(year)).contains(&week)).then_some((year, week))
}

/// The milliseconds after midnight of a valid time string.
pub fn parse_time(text: &str) -> Option<u32> {
    let (hour, minute, second, fraction) = time_of(text)?;
    let n = |part: &str| part.parse::<u32>().unwrap_or(0);
    // One to three digits of a fraction: "5" is 500 ms.
    let ms = n(&format!("{fraction:0<3}"));
    Some(((n(hour) * 60 + n(minute)) * 60 + n(second)) * 1000 + ms)
}

/// The date and the milliseconds after midnight of a valid local date and time string.
pub fn parse_local_date_time(text: &str) -> Option<((u64, u32, u32), u32)> {
    let at = text.find(['T', ' '])?;
    Some((parse_date(&text[..at])?, parse_time(&text[at + 1..])?))
}

/// The number of days from 1 January 1970 to a date of the proleptic Gregorian calendar.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year, the month, and the day of a number of days from 1 January 1970.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// True for a valid week string (`2024-W09`). Week 53 is valid only in a year that has 53 weeks.
pub fn is_valid_week(text: &str) -> bool {
    parse_week(text).is_some()
}

/// True for a valid time string (`13:45`, `13:45:30`, `13:45:30.5`).
pub fn is_valid_time(text: &str) -> bool {
    time_of(text).is_some()
}

/// The valid normalized local date and time string for a valid local date and time string: the separator is
/// `T`, and the time has no zero seconds and no zeros at the end of its fraction. `None` if the text is not valid.
pub fn normalize_local_date_time(text: &str) -> Option<String> {
    let at = text.find(['T', ' '])?;
    let (date, time) = (&text[..at], &text[at + 1..]);
    if !is_valid_date(date) {
        return None;
    }
    let (hour, minute, second, fraction) = time_of(time)?;
    let fraction = fraction.trim_end_matches('0');
    let mut out = format!("{date}T{hour}:{minute}");
    if !fraction.is_empty() {
        out.push_str(&format!(":{second}.{fraction}"));
    } else if !second.is_empty() && second != "00" {
        out.push_str(&format!(":{second}"));
    }
    Some(out)
}
