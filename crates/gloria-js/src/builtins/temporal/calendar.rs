//! The ISO 8601 calendar: dates, times, and the text of them. These functions do not use the engine.

use super::noniso::Calendar;
use super::round::{round_as_if_positive, Mode, Unit};
use super::R;

pub const NS_PER_DAY: i128 = 86_400_000_000_000;
/// The largest epoch nanoseconds value of an Instant.
pub const NS_MAX: i128 = 8_640_000_000_000_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct IsoDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Time {
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub ms: i64,
    pub us: i64,
    pub ns: i64,
}

pub const MIDNIGHT: Time = Time { hour: 0, minute: 0, second: 0, ms: 0, us: 0, ns: 0 };
const NOON: Time = Time { hour: 12, minute: 0, second: 0, ms: 0, us: 0, ns: 0 };

impl Time {
    /// The nanoseconds since midnight.
    pub fn to_ns(self) -> i128 {
        ((((self.hour * 60 + self.minute) * 60 + self.second) as i128 * 1000 + self.ms as i128) * 1000 + self.us as i128) * 1000 + self.ns as i128
    }
    pub fn sub_second_ns(self) -> i64 {
        self.ms * 1_000_000 + self.us * 1000 + self.ns
    }
}

/// BalanceTime. The result is the number of days of overflow and the time in the day.
pub fn balance_time(ns: i128) -> (i64, Time) {
    let days = ns.div_euclid(NS_PER_DAY);
    let mut r = ns.rem_euclid(NS_PER_DAY) as i64;
    let mut part = |n: i64| {
        let v = r % n;
        r /= n;
        v
    };
    let (nano, us, ms, second, minute) = (part(1000), part(1000), part(1000), part(60), part(60));
    (days as i64, Time { hour: r, minute, second, ms, us, ns: nano })
}

pub fn is_leap(y: i64) -> bool {
    y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0)
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 => 28 + is_leap(y) as i64,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub fn days_in_year(y: i64) -> i64 {
    365 + is_leap(y) as i64
}

/// The number of days from 1970-01-01 to the date. The month is from 1 to 12. The day can be any integer.
pub fn epoch_days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + (d - 1)
}

pub fn date_from_epoch_days(z: i64) -> IsoDate {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    IsoDate { year: yoe + era * 400 + (month <= 2) as i64, month, day }
}

/// BalanceISOYearMonth.
pub fn balance_year_month(y: i64, m: i64) -> (i64, i64) {
    (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1)
}

impl IsoDate {
    pub fn new(year: i64, month: i64, day: i64) -> IsoDate {
        IsoDate { year, month, day }
    }
    pub fn epoch_days(self) -> i64 {
        epoch_days(self.year, self.month, self.day)
    }
    /// BalanceISODate with a change of the day.
    pub fn add_days(self, days: i64) -> IsoDate {
        date_from_epoch_days(self.epoch_days() + days)
    }
    /// Monday is 1. Sunday is 7.
    pub fn day_of_week(self) -> i64 {
        (self.epoch_days() + 3).rem_euclid(7) + 1
    }
    pub fn day_of_year(self) -> i64 {
        self.epoch_days() - epoch_days(self.year, 1, 1) + 1
    }
    /// The ISO week number and the year of that week.
    pub fn week_of_year(self) -> (i64, i64) {
        fn weeks(y: i64) -> i64 {
            let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
            if p(y) == 4 || p(y - 1) == 3 {
                53
            } else {
                52
            }
        }
        let week = (self.day_of_year() - self.day_of_week() + 10) / 7;
        if week < 1 {
            (weeks(self.year - 1), self.year - 1)
        } else if week > weeks(self.year) {
            (1, self.year + 1)
        } else {
            (week, self.year)
        }
    }
    /// ISODateWithinLimits.
    pub fn within_limits(self) -> bool {
        datetime_within_limits(self, NOON)
    }
    /// ISOYearMonthWithinLimits.
    pub fn year_month_within_limits(self) -> bool {
        !(self.year < -271_821 || self.year > 275_760 || (self.year == -271_821 && self.month < 4) || (self.year == 275_760 && self.month > 9))
    }
}

/// GetUTCEpochNanoseconds.
pub fn utc_epoch_ns(date: IsoDate, time: Time) -> i128 {
    date.epoch_days() as i128 * NS_PER_DAY + time.to_ns()
}

/// The date and time of an epoch nanoseconds value in UTC.
pub fn datetime_from_epoch_ns(ns: i128) -> (IsoDate, Time) {
    let (days, time) = balance_time(ns);
    (date_from_epoch_days(days), time)
}

/// ISODateTimeWithinLimits.
pub fn datetime_within_limits(date: IsoDate, time: Time) -> bool {
    if date.year.abs() > 400_000 {
        return false;
    }
    let ns = utc_epoch_ns(date, time);
    ns > -NS_MAX - NS_PER_DAY && ns < NS_MAX + NS_PER_DAY
}

pub fn valid_epoch_ns(ns: i128) -> bool {
    (-NS_MAX..=NS_MAX).contains(&ns)
}

/// A date duration. The four values have the same sign.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DateDuration {
    pub years: i64,
    pub months: i64,
    pub weeks: i64,
    pub days: i64,
}

impl DateDuration {
    pub fn sign(&self) -> i64 {
        for v in [self.years, self.months, self.weeks, self.days] {
            if v != 0 {
                return v.signum();
            }
        }
        0
    }
}

/// CalendarDateAdd for the ISO 8601 calendar. `Calendar::date_add` is the function for all calendars.
pub fn date_add(date: IsoDate, d: &DateDuration, reject: bool) -> R<IsoDate> {
    let (y, m) = balance_year_month(date.year + d.years, date.month + d.months);
    let dim = days_in_month(y, m);
    if reject && date.day > dim {
        return Err("The day is not in the month");
    }
    let r = IsoDate::new(y, m, date.day.min(dim)).add_days(d.days + 7 * d.weeks);
    if !r.within_limits() {
        return Err("The date is outside of the supported range");
    }
    Ok(r)
}

/// ISODateSurpasses.
fn surpasses(sign: i64, y: i64, m: i64, d: i64, two: IsoDate) -> bool {
    let c = (y, m, d).cmp(&(two.year, two.month, two.day)) as i64;
    sign * c == 1
}

/// CalendarDateUntil for the ISO 8601 calendar.
pub fn date_until(one: IsoDate, two: IsoDate, largest: Unit) -> DateDuration {
    let sign = -(one.cmp(&two) as i64);
    if sign == 0 {
        return DateDuration::default();
    }
    let (mut years, mut months) = (0, 0);
    if largest <= Unit::Month {
        let mut candidate = two.year - one.year;
        if candidate != 0 {
            candidate -= sign;
        }
        while !surpasses(sign, one.year + candidate, one.month, one.day, two) {
            years = candidate;
            candidate += sign;
        }
        let mut candidate = sign;
        let mut im = balance_year_month(one.year + years, one.month + candidate);
        while !surpasses(sign, im.0, im.1, one.day, two) {
            months = candidate;
            candidate += sign;
            im = balance_year_month(im.0, im.1 + sign);
        }
        if largest == Unit::Month {
            months += years * 12;
            years = 0;
        }
    }
    let (y, m) = balance_year_month(one.year + years, one.month + months);
    let constrained = IsoDate::new(y, m, one.day.min(days_in_month(y, m)));
    let mut days = two.epoch_days() - constrained.epoch_days();
    let mut weeks = 0;
    if largest == Unit::Week {
        weeks = days / 7;
        days %= 7;
    }
    DateDuration { years, months, weeks, days }
}

/// RoundTime. The result is the number of days of overflow and the time.
pub fn round_time(time: Time, inc: i128, unit: Unit, mode: Mode) -> (i64, Time) {
    balance_time(round_as_if_positive(time.to_ns(), inc * unit.ns(), mode))
}

/// RoundISODateTime.
pub fn round_datetime(date: IsoDate, time: Time, inc: i128, unit: Unit, mode: Mode) -> (IsoDate, Time) {
    let (days, time) = round_time(time, inc, unit, mode);
    (date.add_days(days), time)
}

// ---- Text ----

/// PadISOYear.
pub fn pad_year(y: i64) -> String {
    if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else {
        format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs())
    }
}

pub fn date_string(d: IsoDate) -> String {
    format!("{}-{:02}-{:02}", pad_year(d.year), d.month, d.day)
}

/// The number of digits after the seconds in a text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Digits {
    Auto,
    /// The text stops after the minutes.
    Minute,
    Fixed(u8),
}

/// FormatFractionalSeconds.
pub fn fraction_string(sub_second_ns: i64, digits: Digits) -> String {
    let mut s = format!("{sub_second_ns:09}");
    match digits {
        Digits::Auto => {
            while s.ends_with('0') {
                s.pop();
            }
        }
        Digits::Fixed(n) => s.truncate(n as usize),
        Digits::Minute => s.clear(),
    }
    if s.is_empty() {
        s
    } else {
        format!(".{s}")
    }
}

/// TimeRecordToString.
pub fn time_string(t: Time, digits: Digits) -> String {
    let hm = format!("{:02}:{:02}", t.hour, t.minute);
    if digits == Digits::Minute {
        return hm;
    }
    format!("{hm}:{:02}{}", t.second, fraction_string(t.sub_second_ns(), digits))
}

/// The value of the `calendarName` option.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShowCalendar {
    Auto,
    Always,
    Never,
    Critical,
}

/// FormatCalendarAnnotation.
pub fn calendar_annotation(cal: Calendar, show: ShowCalendar) -> String {
    match show {
        ShowCalendar::Never => String::new(),
        ShowCalendar::Auto if cal.is_iso() => String::new(),
        ShowCalendar::Auto | ShowCalendar::Always => format!("[u-ca={}]", cal.id()),
        ShowCalendar::Critical => format!("[!u-ca={}]", cal.id()),
    }
}

/// ISODateTimeToString.
pub fn datetime_string(date: IsoDate, time: Time, digits: Digits, cal: Calendar, show: ShowCalendar) -> String {
    format!("{}T{}{}", date_string(date), time_string(time, digits), calendar_annotation(cal, show))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_days_round_trip() {
        assert_eq!(epoch_days(1970, 1, 1), 0);
        assert_eq!(epoch_days(2000, 3, 1), 11_017);
        for z in [-100_000_000, -719_468, -1, 0, 59, 11_016, 100_000_000] {
            assert_eq!(date_from_epoch_days(z).epoch_days(), z);
        }
        assert_eq!(IsoDate::new(2024, 1, 31).add_days(1), IsoDate::new(2024, 2, 1));
    }

    #[test]
    fn weeks() {
        assert_eq!(IsoDate::new(1976, 11, 18).day_of_week(), 4);
        assert_eq!(IsoDate::new(2021, 1, 1).week_of_year(), (53, 2020));
        assert_eq!(IsoDate::new(2019, 12, 30).week_of_year(), (1, 2020));
    }

    #[test]
    fn until() {
        let d = date_until(IsoDate::new(2021, 1, 31), IsoDate::new(2021, 2, 28), Unit::Month);
        assert_eq!((d.months, d.days), (0, 28));
        let d = date_until(IsoDate::new(2021, 3, 31), IsoDate::new(2019, 2, 28), Unit::Year);
        assert_eq!((d.years, d.months, d.days), (-2, -1, 0));
    }
}
