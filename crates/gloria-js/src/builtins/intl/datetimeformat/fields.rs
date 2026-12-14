//! The values of the fields of a date and time, and the text of each field of a pattern.

use super::super::data::{DateTimeData, TimeZoneFormats, ZoneNameKind};
use super::super::host;
use super::pattern::Token;
use super::DateTimeFormat;
use crate::builtins::temporal::{Calendar, IsoDate, Time, TimeZone};
use crate::clock::Zones;
use crate::interp::Vm;

/// The values of a date and time in a calendar and a time zone.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// The year of the calendar. For the Chinese and Dangi calendars, this is the ISO year in which the year starts.
    pub year: i64,
    pub era: Option<&'static str>,
    /// The year in the era. It is equal to `year` for a calendar without eras.
    pub era_year: i64,
    /// The number of the month code.
    pub month_number: i64,
    /// True for a leap month (`M05L`).
    pub leap_month: bool,
    /// The position of the month in the year.
    pub month: i64,
    /// True when the year has a leap month.
    pub leap_year: bool,
    pub day: i64,
    /// Sunday is 0.
    pub weekday: usize,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub ms: i64,
    /// The instant in seconds since 1970, and the UTC offset in seconds. A value without a time zone has (0, 0).
    pub epoch_seconds: i64,
    pub offset_seconds: i64,
}

/// The fields of an ISO 8601 date and a time in a calendar. The error is the message of a RangeError.
pub fn fields(cal: Calendar, date: IsoDate, time: Time) -> Result<Fields, &'static str> {
    // The ISO 8601 calendar has the names of the Gregorian calendar.
    let cal = if cal.is_iso() { Calendar::Gregory } else { cal };
    let c = cal.date_of(date)?;
    let code = cal.month_code(c.year, c.month)?;
    let era = cal.era(c, date);
    Ok(Fields {
        year: c.year,
        era: era.map(|e| e.0),
        era_year: era.map_or(c.year, |e| e.1),
        month_number: code.number,
        leap_month: code.leap,
        month: c.month,
        leap_year: cal.months_in_year(c.year)? == 13,
        day: c.day,
        weekday: (date.day_of_week() % 7) as usize,
        hour: time.hour,
        minute: time.minute,
        second: time.second,
        ms: time.ms,
        epoch_seconds: 0,
        offset_seconds: 0,
    })
}

/// True for the minute, and true for the second, when a pattern has the field.
pub(super) fn exact_fields(tokens: &[Token]) -> (bool, bool) {
    let has = |letter: char| tokens.iter().any(|t| matches!(t, Token::Field(c, _) if *c == letter));
    (has('m'), has('s'))
}

/// The index of a width in the name lists: `long`, `short`, `narrow`.
pub(super) fn width(len: u8) -> usize {
    match len {
        4 => 0,
        5 => 2,
        _ => 1,
    }
}

fn named<'a>(list: &'a [(String, String)], key: &str) -> Option<&'a str> {
    list.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

impl DateTimeFormat {
    /// An integer with the digits of the numbering system, and with zeros before it up to `min` digits.
    fn number(&self, value: i64, min: usize) -> String {
        let text = format!("{:0min$}", value.unsigned_abs());
        let digits: String = text.chars().map(|c| self.digits[c as usize - '0' as usize]).collect();
        if value < 0 {
            format!("-{digits}")
        } else {
            digits
        }
    }

    fn is_lunisolar(&self) -> bool {
        matches!(self.cal, Calendar::Chinese | Calendar::Dangi)
    }

    fn month_text(&self, x: &Fields, len: u8, standalone: bool) -> String {
        let data: &DateTimeData = &self.data;
        if len <= 2 {
            let number = self.number(x.month_number, len as usize);
            let pattern = &data.leap_month_patterns[3];
            return match (x.leap_month, self.cal) {
                (false, _) => number,
                (true, Calendar::Hebrew) => self.month_text(x, 4, standalone),
                (true, _) if pattern.is_empty() => format!("{number}L"),
                (true, _) => pattern.replace("{0}", &number),
            };
        }
        let w = width(len);
        let names = if standalone && !data.standalone_months[w].is_empty() { &data.standalone_months[w] } else { &data.months[w] };
        let code = format!("M{:02}{}", x.month_number, if x.leap_month { "L" } else { "" });
        let index = match self.cal {
            // CLDR counts the 13 months of a leap year. The name 14 is the name of the month 7 in a leap year.
            Calendar::Hebrew if x.leap_month => 6,
            Calendar::Hebrew if x.month_number == 6 && x.leap_year && names.len() >= 14 => 14,
            Calendar::Hebrew if x.month_number >= 6 => x.month_number + 1,
            _ => x.month_number,
        };
        let Some(name) = names.get(index as usize - 1).filter(|n| !n.is_empty()) else { return code };
        if x.leap_month && self.is_lunisolar() {
            let pattern = &data.leap_month_patterns[w];
            return if pattern.is_empty() { code } else { pattern.replace("{0}", name) };
        }
        name.clone()
    }

    /// The identifier of the flexible day period of a time, for example `morning1`. `None` when the locale has no rules.
    /// `exact` is true when the minute and the second count: the pattern shows them. Without them, 12:30 is `noon`.
    pub(super) fn day_period(&self, x: &Fields, w: usize, exact: (bool, bool)) -> Option<&str> {
        let data: &DateTimeData = &self.data;
        let names = &data.day_periods[w];
        let minute = (x.hour * 60 + x.minute) as u16;
        if x.hour == 12 && (!exact.0 || x.minute == 0) && (!exact.1 || x.second == 0) && named(names, "noon").is_some() {
            return Some("noon");
        }
        data.day_period_rules
            .iter()
            .filter(|(name, _, _)| name != "noon" && name != "midnight" && name != "am" && name != "pm")
            .find(|(_, from, before)| if from <= before { *from <= minute && minute < *before } else { minute >= *from || minute < *before })
            .map(|(name, _, _)| name.as_str())
            .filter(|name| named(names, name).is_some())
    }

    /// The parts of one field of a pattern: the type of the part and the text.
    fn field(&self, vm: &Vm, letter: char, len: u8, x: &Fields, exact: (bool, bool), out: &mut Vec<(&'static str, String)>) {
        let data: &DateTimeData = &self.data;
        let w = width(len);
        let part = match letter {
            'G' => {
                let code = x.era.unwrap_or("");
                ("era", named(&data.eras[w], code).unwrap_or(code).to_string())
            }
            'y' | 'Y' | 'u' if self.is_lunisolar() => ("relatedYear", self.number(x.year, len as usize)),
            'y' | 'Y' | 'u' => {
                let year = if letter == 'u' { x.year } else { x.era_year };
                ("year", if len == 2 { self.number(year.rem_euclid(100), 2) } else { self.number(year, len as usize) })
            }
            'r' if self.is_lunisolar() => ("relatedYear", self.number(x.year, len as usize)),
            'r' => ("year", self.number(x.year, len as usize)),
            'U' => match data.cyclic_years.get((x.year - 4).rem_euclid(60) as usize) {
                Some(name) if self.is_lunisolar() => ("yearName", name.clone()),
                _ => ("relatedYear", self.number(x.year, 1)),
            },
            'M' | 'L' => ("month", self.month_text(x, len, letter == 'L')),
            'd' => ("day", self.number(x.day, len as usize)),
            'E' | 'c' | 'e' => {
                let names = if letter == 'c' && !data.standalone_weekdays[w].is_empty() { &data.standalone_weekdays[w] } else { &data.weekdays[w] };
                ("weekday", names.get(x.weekday).cloned().unwrap_or_else(|| ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][x.weekday].to_string()))
            }
            'a' | 'b' | 'B' => {
                let half = if x.hour < 12 { "am" } else { "pm" };
                let flexible = if letter == 'B' { self.day_period(x, w, exact) } else { None };
                let name = flexible.and_then(|p| named(&data.day_periods[w], p)).or_else(|| named(&data.day_periods[w], half));
                ("dayPeriod", name.map_or_else(|| half.to_ascii_uppercase(), str::to_string))
            }
            'h' => ("hour", self.number(if x.hour % 12 == 0 { 12 } else { x.hour % 12 }, len as usize)),
            'K' => ("hour", self.number(x.hour % 12, len as usize)),
            'H' => ("hour", self.number(x.hour, len as usize)),
            'k' => ("hour", self.number(if x.hour == 0 { 24 } else { x.hour }, len as usize)),
            'm' => ("minute", self.number(x.minute, len as usize)),
            's' => ("second", self.number(x.second, len as usize)),
            'S' => {
                let n = len.min(3) as u32;
                let mut text = self.number(x.ms / 10i64.pow(3 - n), n as usize);
                text.extend(std::iter::repeat_n(self.digits[0], len as usize - n as usize));
                ("fractionalSecond", text)
            }
            'z' | 'v' | 'O' | 'V' | 'Z' | 'X' | 'x' => ("timeZoneName", self.zone_name(vm, letter, len, x)),
            // A field that ECMA-402 does not have (a quarter, a week). No pattern of a format has one.
            _ => ("literal", String::new()),
        };
        out.push(part);
    }

    /// The parts of a pattern for a value.
    pub(super) fn parts(&self, vm: &Vm, tokens: &[Token], x: &Fields) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let exact = exact_fields(tokens);
        for token in tokens {
            match token {
                // CLDR has U+202F before the day period. Web content expects a space, and the browsers write a space.
                Token::Literal(text) => out.push(("literal", text.replace('\u{202f}', " "))),
                Token::Field(letter, len) => self.field(vm, *letter, *len, x, exact, &mut out),
            }
        }
        out
    }

    /// The UTC offset in the format of the locale: `GMT+1` (short) or `GMT+01:00` (long).
    fn offset_text(&self, vm: &Vm, seconds: i64, long: bool) -> String {
        let formats = host(vm).time_zone_formats(&self.data_locale).unwrap_or_else(TimeZoneFormats::root);
        if seconds == 0 {
            return formats.gmt_zero_format;
        }
        let (positive, negative) = formats.hour_format.split_once(';').unwrap_or(("+HH:mm", "-HH:mm"));
        let pattern = if seconds < 0 { negative } else { positive };
        let a = seconds.abs();
        let (h, m, s) = (a / 3600, a / 60 % 60, a % 60);
        // The text before the hours, and the text between the hours and the minutes.
        let sign: String = pattern.chars().take_while(|c| *c != 'H').collect();
        let separator: String = pattern.chars().skip_while(|c| *c != 'H').skip_while(|c| *c == 'H').take_while(|c| *c != 'm').collect();
        let mut text = format!("{sign}{}", self.number(h, if long { 2 } else { 1 }));
        if long || m != 0 || s != 0 {
            text.push_str(&format!("{separator}{}", self.number(m, 2)));
        }
        if s != 0 {
            text.push_str(&format!("{separator}{}", self.number(s, 2)));
        }
        formats.gmt_format.replace("{0}", &text)
    }

    fn zone_name(&self, vm: &Vm, letter: char, len: u8, x: &Fields) -> String {
        let long = len >= 4;
        let offset = self.offset_text(vm, x.offset_seconds, long);
        let id = match self.tz {
            TimeZone::Utc => "UTC".to_string(),
            TimeZone::Named(i) => vm.zones.primary(i).to_string(),
            TimeZone::Offset(_) => return offset,
        };
        let kind = match (letter, long) {
            ('z', _) => {
                let daylight = is_daylight(&vm.zones, self.tz, x.epoch_seconds);
                match (long, daylight) {
                    (true, false) => ZoneNameKind::LongStandard,
                    (true, true) => ZoneNameKind::LongDaylight,
                    (false, false) => ZoneNameKind::ShortStandard,
                    (false, true) => ZoneNameKind::ShortDaylight,
                }
            }
            ('v', true) => ZoneNameKind::LongGeneric,
            ('v', false) => ZoneNameKind::ShortGeneric,
            _ => return offset,
        };
        host(vm).time_zone_name(&self.data_locale, &id, x.epoch_seconds, kind).filter(|n| !n.is_empty()).unwrap_or(offset)
    }
}

/// True when the time zone has daylight saving time at an instant. The time zone data of the host has no value for
/// this. Thus the rule is: the UTC offset decreases at the next transition, and that transition is less than 300 days away.
fn is_daylight(z: &Zones, tz: TimeZone, epoch_seconds: i64) -> bool {
    let TimeZone::Named(i) = tz else { return false };
    let limit = epoch_seconds.saturating_add(300 * 86_400);
    match z.transition(i, epoch_seconds, true, limit) {
        Some(t) => z.offset(i, t) < z.offset(i, epoch_seconds),
        None => false,
    }
}
