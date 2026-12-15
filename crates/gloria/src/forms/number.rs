//! The numbers of the `input` types `date`, `month`, `week`, `time`, `datetime-local`, `number`, and `range`:
//! the conversion between a value and a number, the minimum, the maximum, the allowed value step, and the step
//! base (HTML Standard, sections 4.10.5.1.7 to 4.10.5.1.14 and 4.10.5.3.7 to 4.10.5.3.8).
//!
//! The number of a date, of a week, of a time, and of a local date and time is a count of milliseconds. The
//! number of a month is a count of months. The origin is the start of 1970.

use crate::dom::{Dom, DomTree, NodeId};
use crate::microsyntax as m;

const DAY: f64 = 86_400_000.0;
/// The largest year that a JavaScript Date has. A value with a later year has no number.
const MAX_YEAR: u64 = 275_760;

/// True for a type whose value has a number.
pub fn has_number(ty: &str) -> bool {
    matches!(ty, "date" | "month" | "week" | "time" | "datetime-local" | "number" | "range")
}

/// True for a type whose value has a date or a time for `valueAsDate`.
pub fn has_date(ty: &str) -> bool {
    matches!(ty, "date" | "month" | "week" | "time")
}

/// The time value of a Date for the number of a value. Only the number of a month is not a time value.
pub fn to_time_value(ty: &str, v: f64) -> f64 {
    if ty != "month" {
        return v;
    }
    m::days_from_civil(1970 + (v / 12.0).floor() as i64, v.rem_euclid(12.0) as u32 + 1, 1) as f64 * DAY
}

/// The number of a value for the time value of a Date.
pub fn from_time_value(ty: &str, t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 8.64e15 {
        return t;
    }
    // The time of a Date is the time of its day in UTC.
    if ty == "time" {
        return t.rem_euclid(DAY);
    }
    if ty != "month" {
        return t;
    }
    let (year, month, _) = m::civil_from_days((t / DAY).floor() as i64);
    ((year - 1970) * 12 + i64::from(month) - 1) as f64
}

/// The weekday of a count of days from 1 January 1970: 0 is Monday.
fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

fn date_days((year, month, day): (u64, u32, u32)) -> Option<f64> {
    (year <= MAX_YEAR).then(|| m::days_from_civil(year as i64, month, day) as f64)
}

/// The algorithm to convert a string to a number of a type. `None` is an error.
pub fn to_number(ty: &str, text: &str) -> Option<f64> {
    match ty {
        "date" => Some(date_days(m::parse_date(text)?)? * DAY),
        "month" => {
            let (year, month) = m::parse_month(text)?;
            (year <= MAX_YEAR).then(|| (year as f64 - 1970.0) * 12.0 + f64::from(month) - 1.0)
        }
        "week" => {
            let (year, week) = m::parse_week(text)?;
            // Week 1 has 4 January. A week starts on Monday.
            let jan4 = date_days((year, 1, 4))? as i64;
            Some(((jan4 - weekday(jan4)) as f64 + 7.0 * (f64::from(week) - 1.0)) * DAY)
        }
        "time" => m::parse_time(text).map(f64::from),
        "datetime-local" => {
            let (date, ms) = m::parse_local_date_time(text)?;
            Some(date_days(date)? * DAY + f64::from(ms))
        }
        "number" | "range" => m::parse_float(text),
        _ => None,
    }
}

fn date_text(days: f64) -> Option<String> {
    let (year, month, day) = m::civil_from_days(days as i64);
    (1..=MAX_YEAR as i64).contains(&year).then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// A time string for a count of milliseconds after midnight. The seconds show only if they or the fraction are
/// not zero. `short` removes the zeros at the end of the fraction (the normalized form of a local date and time).
fn time_text(ms: f64, short: bool) -> String {
    let ms = ms as u32;
    let (h, min, s, f) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let mut out = format!("{h:02}:{min:02}");
    if s != 0 || f != 0 {
        out.push_str(&format!(":{s:02}"));
    }
    if f != 0 {
        let fraction = format!("{f:03}");
        out.push('.');
        out.push_str(if short { fraction.trim_end_matches('0') } else { &fraction });
    }
    out
}

/// The algorithm to convert a number to a string of a type. `None`: the type has no string for the number.
pub fn to_text(ty: &str, v: f64) -> Option<String> {
    // The largest time value of a JavaScript Date.
    if !v.is_finite() || v.abs() > 8.64e15 {
        return None;
    }
    match ty {
        "date" => date_text((v / DAY).floor()),
        "month" => {
            let v = v.floor();
            let year = 1970.0 + (v / 12.0).floor();
            (1.0..=MAX_YEAR as f64).contains(&year).then(|| format!("{:04}-{:02}", year as i64, v.rem_euclid(12.0) as u32 + 1))
        }
        "week" => {
            let days = (v / DAY).floor() as i64;
            // The Thursday of a week is in the week-year of the week.
            let thursday = days - weekday(days) + 3;
            let (year, _, _) = m::civil_from_days(thursday);
            let week = (thursday - m::days_from_civil(year, 1, 1)) / 7 + 1;
            (1..=MAX_YEAR as i64).contains(&year).then(|| format!("{year:04}-W{week:02}"))
        }
        "time" => (0.0..DAY).contains(&v).then(|| time_text(v.floor(), false)),
        "datetime-local" => {
            let days = (v / DAY).floor();
            Some(format!("{}T{}", date_text(days)?, time_text((v - days * DAY).floor(), true)))
        }
        "number" | "range" => Some(gloria_js::numconv::number_to_string(v + 0.0)),
        _ => None,
    }
}

/// The limits of the value of a control.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The allowed value step. `None`: the control has no step (`step=any`).
    pub step: Option<f64>,
    /// The step base.
    pub base: f64,
}

/// The limits of an `input` element of the type `ty`. The type must have a number (`has_number`).
pub fn limits(dom: &Dom, n: NodeId, ty: &str) -> Limits {
    // The default step, the step scale factor, and the default step base.
    let (default, scale, default_base) = match ty {
        "date" => (1.0, DAY, 0.0),
        "week" => (1.0, 7.0 * DAY, -3.0 * DAY),
        "time" | "datetime-local" => (60.0, 1000.0, 0.0),
        _ => (1.0, 1.0, 0.0),
    };
    let attr = |name: &str| dom.attr(n, name).and_then(|v| to_number(ty, v));
    let (mut min, mut max) = (attr("min"), attr("max"));
    let step = match dom.attr(n, "step") {
        Some(s) if s.eq_ignore_ascii_case("any") => None,
        s => Some(s.and_then(m::parse_float).filter(|s| *s > 0.0).unwrap_or(default) * scale),
    };
    let base = min.or_else(|| attr("value")).unwrap_or(default_base);
    if ty == "range" {
        min = min.or(Some(0.0));
        max = max.or(Some(100.0));
    }
    Limits { min, max, step, base }
}

impl Limits {
    /// The number of steps from the step base to a number.
    fn steps_to(&self, step: f64, v: f64) -> f64 {
        let r = (v - self.base) / step;
        // A number that is on a step in decimal digits (0.3 with the step 0.1) is on a step.
        if (r - r.round()).abs() <= 1e-9 * r.abs().max(1.0) { r.round() } else { r }
    }

    /// The number at `k` steps from the step base. The result has the decimal digits of the step and of the
    /// step base, so that 0.2 and one step of 0.1 give 0.3.
    fn at(&self, step: f64, k: f64) -> f64 {
        // The number of decimal digits that a number needs, or `None` for more than 17.
        let decimals = |x: f64| (0..=17).find(|d| format!("{x:.d$}").parse::<f64>() == Ok(x));
        let x = self.base + k * step;
        decimals(step).zip(decimals(self.base)).map(|(a, b)| a.max(b)).and_then(|d| format!("{x:.d$}").parse().ok()).unwrap_or(x)
    }

    /// True if the limits are those of a time control whose maximum is less than its minimum: the range goes
    /// through midnight (HTML Standard, "has a reversed range").
    fn reversed(&self, ty: &str) -> bool {
        ty == "time" && self.min.zip(self.max).is_some_and(|(min, max)| max < min)
    }

    /// True if the control has a minimum or a maximum (the "range limitations" of `:in-range`).
    pub fn limited(&self) -> bool {
        self.min.is_some() || self.max.is_some()
    }

    /// The underflow and the overflow of a number.
    pub fn out_of_range(&self, ty: &str, v: f64) -> (bool, bool) {
        if self.reversed(ty) {
            let out = self.min.zip(self.max).is_some_and(|(min, max)| v > max && v < min);
            return (out, out);
        }
        (self.min.is_some_and(|min| v < min), self.max.is_some_and(|max| v > max))
    }

    /// The two numbers on a step around a number that is not on a step. `None`: the number is on a step, or the
    /// control has no step.
    pub fn step_mismatch(&self, v: f64) -> Option<(f64, f64)> {
        let step = self.step?;
        let r = self.steps_to(step, v);
        (r != r.round()).then(|| (self.at(step, r.floor()), self.at(step, r.ceil())))
    }
}

/// The type of the control has no number, or the control has no step (`step=any`): an `InvalidStateError` of
/// `stepUp()` and `stepDown()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoStep;

/// `stepUp(count)` and `stepDown(count)` of an `input` element (HTML Standard, section 4.10.5.4). `Ok(None)`: the
/// value stays.
pub fn step_by(dom: &Dom, n: NodeId, count: f64, up: bool) -> Result<Option<String>, NoStep> {
    let ty = super::input_type(dom, n);
    if !has_number(&ty) {
        return Err(NoStep);
    }
    let l = limits(dom, n, &ty);
    let step = l.step.ok_or(NoStep)?;
    if l.min.zip(l.max).is_some_and(|(min, max)| min > max) {
        return Ok(None);
    }
    let first = |min: f64| l.at(step, l.steps_to(step, min).ceil());
    let last = |max: f64| l.at(step, l.steps_to(step, max).floor());
    if l.min.zip(l.max).is_some_and(|(min, max)| first(min) > max) {
        return Ok(None);
    }
    let before = to_number(&ty, &super::value(dom, n)).unwrap_or(0.0);
    let r = l.steps_to(step, before);
    let mut v = if r != r.round() {
        l.at(step, if up { r.ceil() } else { r.floor() })
    } else {
        l.at(step, r + if up { count } else { -count })
    };
    if let Some(min) = l.min.filter(|min| v < *min) {
        v = first(min);
    }
    if let Some(max) = l.max.filter(|max| v > *max) {
        v = last(max);
    }
    if (up && v < before) || (!up && v > before) {
        return Ok(None);
    }
    Ok(to_text(&ty, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_and_its_text_agree() {
        for (ty, text, number) in [
            ("date", "1970-01-01", 0.0),
            ("date", "2024-02-29", 1_709_164_800_000.0),
            ("date", "0001-01-01", -62_135_596_800_000.0),
            ("month", "1969-12", -1.0),
            ("month", "2024-02", 649.0),
            ("week", "1970-W01", -259_200_000.0),
            ("week", "2020-W53", 1_609_113_600_000.0),
            ("week", "2021-W01", 1_609_718_400_000.0),
            ("time", "00:00", 0.0),
            ("time", "23:59:59.999", 86_399_999.0),
            ("datetime-local", "1969-12-31T23:59", -60_000.0),
            ("datetime-local", "2024-02-29T13:45:30.5", 1_709_214_330_500.0),
            ("number", "-1.5", -1.5),
        ] {
            assert_eq!(to_number(ty, text), Some(number), "{ty} {text}");
            assert_eq!(to_text(ty, number).as_deref(), Some(text), "{ty} {number}");
        }
        assert_eq!(to_number("date", "275761-01-01"), None);
        assert_eq!(to_text("time", 86_400_000.0), None);
        assert_eq!(to_text("date", f64::NAN), None);
        assert_eq!(to_text("date", -62_135_596_800_001.0), None);
    }
}
