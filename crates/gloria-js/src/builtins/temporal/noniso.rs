//! The calendars other than ISO 8601. These functions do not use the engine.
//!
//! A calendar is a rule that gives the first day of each year and the number of days in each month.
//! All other values come from these two functions. Most calendars have an arithmetic rule.
//! The Chinese, Dangi, and Umm al-Qura calendars use the tables in `caldata.rs`.
//! The tables have the years 1899 to 2100 (Chinese) and 1899 to 2050 (Dangi). They are exact.
//! A year of the Chinese or Dangi calendar that is not in the table is a year of a mean calendar (`mean_year`).

use super::caldata::*;
use super::calendar::{self as iso, DateDuration, IsoDate};
use super::round::Unit;
use super::R;

const RANGE: &str = "The date is outside of the supported range";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Calendar {
    Iso,
    Buddhist,
    Chinese,
    Coptic,
    Dangi,
    Ethioaa,
    Ethiopic,
    Gregory,
    Hebrew,
    Indian,
    IslamicCivil,
    IslamicTbla,
    IslamicUmalqura,
    Japanese,
    Persian,
    Roc,
}

use Calendar::*;

const IDS: [(&str, Calendar); 18] = [
    ("iso8601", Iso),
    ("buddhist", Buddhist),
    ("chinese", Chinese),
    ("coptic", Coptic),
    ("dangi", Dangi),
    ("ethioaa", Ethioaa),
    ("ethiopic", Ethiopic),
    ("gregory", Gregory),
    ("hebrew", Hebrew),
    ("indian", Indian),
    ("islamic-civil", IslamicCivil),
    ("islamic-tbla", IslamicTbla),
    ("islamic-umalqura", IslamicUmalqura),
    ("japanese", Japanese),
    ("persian", Persian),
    ("roc", Roc),
    // The aliases of Unicode Technical Standard 35.
    ("islamicc", IslamicCivil),
    ("ethiopic-amete-alem", Ethioaa),
];

/// All calendars, in the order of their identifiers.
pub const CALENDARS: [Calendar; 16] =
    [Buddhist, Chinese, Coptic, Dangi, Ethioaa, Ethiopic, Gregory, Hebrew, Indian, IslamicCivil, IslamicTbla, IslamicUmalqura, Iso, Japanese, Persian, Roc];

/// A date in a calendar. The month is the position of the month in the year.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CalDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

/// A month code. `M05L` is the leap month after `M05`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct MonthCode {
    pub number: i64,
    pub leap: bool,
}

impl MonthCode {
    pub fn text(self) -> String {
        format!("M{:02}{}", self.number, if self.leap { "L" } else { "" })
    }
}

/// How an era gives the year of the calendar.
#[derive(Clone, Copy)]
enum EraYear {
    /// The year is the era year plus this value.
    Plus(i64),
    /// The year is this value minus the era year.
    Minus(i64),
}

type Era = (&'static str, EraYear);

const GREGORY_ERAS: [Era; 2] = [("ce", EraYear::Plus(0)), ("bce", EraYear::Minus(1))];
/// The eras of Japan from 1873, and the ISO date of the first day of each.
const JAPANESE_ERAS: [(Era, IsoDate); 5] = [
    (("reiwa", EraYear::Plus(2018)), IsoDate { year: 2019, month: 5, day: 1 }),
    (("heisei", EraYear::Plus(1988)), IsoDate { year: 1989, month: 1, day: 8 }),
    (("showa", EraYear::Plus(1925)), IsoDate { year: 1926, month: 12, day: 25 }),
    (("taisho", EraYear::Plus(1911)), IsoDate { year: 1912, month: 7, day: 30 }),
    (("meiji", EraYear::Plus(1867)), IsoDate { year: 1873, month: 1, day: 1 }),
];

/// The record of a year of the Chinese or Dangi calendar that the table does not have.
///
/// The table comes from astronomy. No such calculation is valid for all years of Temporal (the years -271821 to
/// 275760). Thus a year outside of the table is a year of a mean calendar: a month is one mean synodic month, and a
/// year starts at the last new moon that is not after a fixed point of the mean Gregorian year. The leap month is
/// the month that has no mean major solar term. The mean calendar continues the table at its two ends.
/// A date in such a year can be one or two days, or one month, from the date that an almanac gives.
fn mean_year(table: &[u32], y: i64) -> u32 {
    // The mean synodic month and the mean year of the Gregorian calendar, in seconds.
    const MONTH: i64 = 2_551_443;
    const YEAR: i64 = 31_556_952;
    const DAY: i64 = 86_400;
    let (anchor_year, anchor) = if y < FIRST_LUNISOLAR_YEAR {
        (FIRST_LUNISOLAR_YEAR, iso::epoch_days(FIRST_LUNISOLAR_YEAR, 1, 1) + (table[0] >> 17) as i64)
    } else {
        // The day after the last day of the table.
        let last = table[table.len() - 1];
        let last_year = FIRST_LUNISOLAR_YEAR + table.len() as i64 - 1;
        let months = if (last >> 13) & 15 != 0 { 13 } else { 12 };
        let days: i64 = (0..months).map(|m| 29 + ((last >> m) & 1) as i64).sum();
        (last_year + 1, iso::epoch_days(last_year, 1, 1) + (last >> 17) as i64 + days)
    };
    // The fixed point of the year is day 50 (February 20), the latest day on which a year of the table starts.
    // `phase` is the time from the anchor to that point. It is less than one month, thus the anchor starts a year.
    let phase = (50 - (anchor - iso::epoch_days(anchor_year, 1, 1))).clamp(0, 29) * DAY;
    let first_month = |year: i64| ((year - anchor_year) * YEAR + phase).div_euclid(MONTH);
    let day = |month: i64| anchor + (month * MONTH).div_euclid(DAY);
    // The number of mean major solar terms before the month.
    let terms = |month: i64| -((phase - month * MONTH) * 12).div_euclid(YEAR);
    let (first, next) = (first_month(y), first_month(y + 1));
    let mut bits = ((day(first) - iso::epoch_days(y, 1, 1)) as u32) << 17;
    for m in 0..next - first {
        if day(first + m + 1) - day(first + m) == 30 {
            bits |= 1 << m;
        }
        if next - first == 13 && (bits >> 13) & 15 == 0 && terms(first + m + 1) == terms(first + m) {
            bits |= (m as u32 + 1) << 13;
        }
    }
    bits
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// The number of days from the first day of the Hebrew year 1 to the first day of the year `y`, before the last rule.
fn hebrew_elapsed(y: i64) -> i64 {
    let months = floor_div(235 * y - 234, 19);
    let parts = 12084 + 13753 * months;
    let day = months * 29 + floor_div(parts, 25920);
    day + ((3 * (day + 1)).rem_euclid(7) < 3) as i64
}

fn hebrew_new_year(y: i64) -> i64 {
    let (before, this, after) = (hebrew_elapsed(y - 1), hebrew_elapsed(y), hebrew_elapsed(y + 1));
    let delay = if after - this == 356 {
        2
    } else if this - before == 382 {
        1
    } else {
        0
    };
    -2_092_590 + this + delay
}

fn islamic_start(epoch: i64, y: i64) -> i64 {
    epoch + (y - 1) * 354 + floor_div(3 + 11 * y, 30)
}

impl Calendar {
    /// The calendar of an identifier. The comparison ignores the case of ASCII letters.
    pub fn from_id(id: &str) -> Option<Calendar> {
        IDS.iter().find(|(name, _)| name.eq_ignore_ascii_case(id)).map(|(_, c)| *c)
    }

    pub fn id(self) -> &'static str {
        IDS.iter().find(|(_, c)| *c == self).map(|(name, _)| *name).unwrap_or("iso8601")
    }

    pub fn is_iso(self) -> bool {
        self == Iso
    }

    /// The year of the calendar minus the ISO year, for a calendar that has the months of the ISO calendar.
    fn iso_offset(self) -> Option<i64> {
        match self {
            Iso | Gregory | Japanese => Some(0),
            Buddhist => Some(543),
            Roc => Some(-1911),
            _ => None,
        }
    }

    fn lunisolar_table(self) -> Option<&'static [u32]> {
        match self {
            Chinese => Some(&CHINESE),
            Dangi => Some(&DANGI),
            _ => None,
        }
    }

    /// True when the table of the calendar has the year.
    fn in_lunisolar_table(self, y: i64) -> bool {
        self.lunisolar_table().is_some_and(|t| (FIRST_LUNISOLAR_YEAR..FIRST_LUNISOLAR_YEAR + t.len() as i64).contains(&y))
    }

    /// The record of a year, in the format of the table. A year that the table does not have comes from `mean_year`.
    fn lunisolar_year(self, y: i64) -> u32 {
        let table = self.lunisolar_table().expect("a calendar with a table");
        match usize::try_from(y - FIRST_LUNISOLAR_YEAR).ok().and_then(|i| table.get(i)) {
            Some(bits) => *bits,
            None => mean_year(table, y),
        }
    }

    fn umalqura_year(y: i64) -> Option<u16> {
        usize::try_from(y - FIRST_UMALQURA_YEAR).ok().and_then(|i| UMALQURA.get(i)).copied()
    }

    /// The number of days from 1970-01-01 to the first day of the year.
    fn year_start(self, y: i64) -> R<i64> {
        if y.abs() > 600_000 {
            return Err(RANGE);
        }
        Ok(match self {
            Iso | Gregory | Japanese | Buddhist | Roc => iso::epoch_days(y - self.iso_offset().unwrap_or(0), 1, 1),
            Chinese | Dangi => iso::epoch_days(y, 1, 1) + (self.lunisolar_year(y) >> 17) as i64,
            Coptic => -615_558 + 365 * (y - 1) + floor_div(y, 4),
            Ethiopic => -716_367 + 365 * (y - 1) + floor_div(y, 4),
            Ethioaa => -716_367 + 365 * (y - 5501) + floor_div(y - 5500, 4),
            Hebrew => hebrew_new_year(y),
            Indian => iso::epoch_days(y + 78, 3, 22 - iso::is_leap(y + 78) as i64),
            IslamicCivil => islamic_start(-492_148, y),
            IslamicTbla => islamic_start(-492_149, y),
            IslamicUmalqura => {
                // Outside of the table, the calendar is the civil calendar. The two agree at the two ends of the table.
                let in_table = (y - FIRST_UMALQURA_YEAR).clamp(0, UMALQURA.len() as i64) as usize;
                if y < FIRST_UMALQURA_YEAR || in_table == UMALQURA.len() {
                    islamic_start(-492_148, y)
                } else {
                    let days: i64 = UMALQURA[..in_table].iter().map(|bits| 348 + bits.count_ones() as i64).sum();
                    islamic_start(-492_148, FIRST_UMALQURA_YEAR) + days
                }
            }
            Persian => {
                let correction = PERSIAN_NOT_LEAP.binary_search(&(y - 1)).is_ok() as i64;
                -492_268 + 365 * (y - 1) + floor_div(8 * y + 21, 33) - correction
            }
        })
    }

    /// The position in the year of the leap month, or 0 when the year has no leap month.
    fn leap_month(self, y: i64) -> R<i64> {
        Ok(match self {
            Hebrew if (7 * y + 1).rem_euclid(19) < 7 => 6,
            Chinese | Dangi => ((self.lunisolar_year(y) >> 13) & 15) as i64,
            _ => 0,
        })
    }

    pub fn months_in_year(self, y: i64) -> R<i64> {
        Ok(match self {
            Coptic | Ethiopic | Ethioaa => 13,
            Hebrew | Chinese | Dangi => 12 + (self.leap_month(y)? != 0) as i64,
            _ => 12,
        })
    }

    pub fn days_in_year(self, y: i64) -> R<i64> {
        match self {
            Chinese | Dangi => {
                let mut days = 0;
                for m in 1..=self.months_in_year(y)? {
                    days += self.days_in_month(y, m)?;
                }
                Ok(days)
            }
            _ => Ok(self.year_start(y + 1)? - self.year_start(y)?),
        }
    }

    /// The number of days in the month at the position `m`.
    pub fn days_in_month(self, y: i64, m: i64) -> R<i64> {
        Ok(match self {
            Iso | Gregory | Japanese | Buddhist | Roc => iso::days_in_month(y - self.iso_offset().unwrap_or(0), m),
            Chinese | Dangi => 29 + ((self.lunisolar_year(y) >> (m - 1)) & 1) as i64,
            Coptic | Ethiopic | Ethioaa if m < 13 => 30,
            Coptic | Ethiopic | Ethioaa => self.days_in_year(y)? - 360,
            Hebrew => {
                let length = self.days_in_year(y)?;
                // The position of the month in a year that has no leap month.
                let common = if length > 360 && m >= 6 { m - 1 } else { m };
                match (common, m) {
                    (2, _) => 29 + (length % 10 == 5) as i64,
                    (3, _) => 30 - (length % 10 == 3) as i64,
                    // The leap month has 30 days. The position 6 is the leap month in a leap year.
                    (5, 6) => 30,
                    (c, _) if c <= 5 => 30 - (c % 2 == 0) as i64,
                    (c, _) => 29 + (c % 2 == 1) as i64,
                }
            }
            Indian if m == 1 => 30 + iso::is_leap(y + 78) as i64,
            Indian => 30 + (m <= 6) as i64,
            IslamicUmalqura if Self::umalqura_year(y).is_some() => 29 + ((Self::umalqura_year(y).unwrap_or(0) >> (m - 1)) & 1) as i64,
            IslamicCivil | IslamicTbla | IslamicUmalqura if m == 12 => self.days_in_year(y)? - 325,
            IslamicCivil | IslamicTbla | IslamicUmalqura => 29 + m % 2,
            Persian if m == 12 => self.days_in_year(y)? - 336,
            Persian => 30 + (m <= 6) as i64,
        })
    }

    pub fn in_leap_year(self, y: i64) -> R<bool> {
        Ok(match self {
            Hebrew | Chinese | Dangi => self.leap_month(y)? != 0,
            IslamicCivil | IslamicTbla | IslamicUmalqura => self.days_in_year(y)? == 355,
            _ => self.days_in_year(y)? == 366,
        })
    }

    /// The month code of the month at the position `m`.
    pub fn month_code(self, y: i64, m: i64) -> R<MonthCode> {
        let leap = self.leap_month(y)?;
        Ok(if leap == 0 || m < leap {
            MonthCode { number: m, leap: false }
        } else {
            MonthCode { number: m - 1, leap: m == leap }
        })
    }

    /// The position in the year of the month with a month code. `None` when the year does not have the month.
    pub fn ordinal(self, y: i64, code: MonthCode) -> R<Option<i64>> {
        let leap = self.leap_month(y)?;
        let m = match (code.leap, leap) {
            (true, l) if l == code.number + 1 => l,
            (true, _) => return Ok(None),
            (false, l) if l != 0 && code.number >= l => code.number + 1,
            (false, _) => code.number,
        };
        Ok((m <= self.months_in_year(y)?).then_some(m))
    }

    /// The position of the month with a month code, or of the month that replaces it in a year without it.
    /// With `reject`, a month that the year does not have is an error.
    pub fn ordinal_constrain(self, y: i64, code: MonthCode, reject: bool) -> R<i64> {
        if let Some(m) = self.ordinal(y, code)? {
            return Ok(m);
        }
        if reject {
            return Err("The year does not have the month of the month code");
        }
        // The month after the leap month of the Hebrew calendar replaces it. In the Chinese and Dangi calendars,
        // the month before the leap month replaces it.
        let number = if self == Hebrew { code.number + 1 } else { code.number };
        Ok(self.ordinal(y, MonthCode { number, leap: false })?.unwrap_or(1))
    }

    /// True when some year of the calendar can have the month code.
    pub fn valid_code(self, code: MonthCode) -> bool {
        let numbers = if matches!(self, Coptic | Ethiopic | Ethioaa) { 13 } else { 12 };
        (1..=numbers).contains(&code.number)
            && match self {
                Hebrew => !code.leap || code.number == 5,
                Chinese | Dangi => true,
                _ => !code.leap,
            }
    }

    /// The date in the calendar of an ISO date.
    pub fn date_of(self, d: IsoDate) -> R<CalDate> {
        if let Some(offset) = self.iso_offset() {
            return Ok(CalDate { year: d.year + offset, month: d.month, day: d.day });
        }
        let e = d.epoch_days();
        let mut year = match self {
            Indian => d.year - 78,
            Persian => d.year - 621,
            Coptic => d.year - 283,
            Ethiopic => d.year - 7,
            Ethioaa => d.year + 5493,
            Hebrew => d.year + 3761,
            Chinese | Dangi => d.year,
            _ => floor_div((e + 492_148) * 30, 10_631) + 1,
        };
        while self.year_start(year)? > e {
            year -= 1;
        }
        while e - self.year_start(year)? >= self.days_in_year(year)? {
            year += 1;
        }
        let mut day = e - self.year_start(year)? + 1;
        let mut month = 1;
        loop {
            let length = self.days_in_month(year, month)?;
            if day <= length {
                break;
            }
            day -= length;
            month += 1;
        }
        Ok(CalDate { year, month, day })
    }

    /// The number of days from 1970-01-01 to a date of the calendar. The day can be any integer.
    pub fn epoch_days(self, c: CalDate) -> R<i64> {
        let mut e = self.year_start(c.year)? + c.day - 1;
        for m in 1..c.month {
            e += self.days_in_month(c.year, m)?;
        }
        Ok(e)
    }

    pub fn to_iso(self, c: CalDate) -> R<IsoDate> {
        let e = self.epoch_days(c)?;
        if e.abs() > 110_000_000 {
            return Err(RANGE);
        }
        Ok(iso::date_from_epoch_days(e))
    }

    pub fn day_of_year(self, c: CalDate) -> R<i64> {
        Ok(self.epoch_days(c)? - self.year_start(c.year)? + 1)
    }

    // ---- Eras ----

    fn eras(self) -> &'static [Era] {
        match self {
            Gregory | Japanese => &GREGORY_ERAS,
            Roc => &[("roc", EraYear::Plus(0)), ("broc", EraYear::Minus(1))],
            Buddhist => &[("be", EraYear::Plus(0))],
            Coptic | Hebrew => &[("am", EraYear::Plus(0))],
            Ethioaa => &[("aa", EraYear::Plus(0))],
            Ethiopic => &[("am", EraYear::Plus(0)), ("aa", EraYear::Plus(-5500))],
            Indian => &[("shaka", EraYear::Plus(0))],
            Persian => &[("ap", EraYear::Plus(0))],
            IslamicCivil | IslamicTbla | IslamicUmalqura => &[("ah", EraYear::Plus(0)), ("bh", EraYear::Minus(1))],
            Iso | Chinese | Dangi => &[],
        }
    }

    pub fn has_eras(self) -> bool {
        !self.eras().is_empty()
    }

    /// True when an era of the calendar can start on a day that is not the first day of a year.
    pub fn has_mid_year_eras(self) -> bool {
        self == Japanese
    }

    /// The era and the year in the era of a date. `None` for a calendar without eras.
    pub fn era(self, c: CalDate, d: IsoDate) -> Option<(&'static str, i64)> {
        if self == Japanese {
            if let Some(((name, EraYear::Plus(k)), _)) = JAPANESE_ERAS.iter().find(|(_, start)| d >= *start) {
                return Some((name, c.year - k));
            }
        }
        let eras = self.eras();
        let (name, rule) = *eras.first()?;
        // The second era is for the years before the year 1.
        let (name, rule) = if c.year < 1 && eras.len() > 1 { eras[1] } else { (name, rule) };
        Some((
            name,
            match rule {
                EraYear::Plus(k) => c.year - k,
                EraYear::Minus(k) => k - c.year,
            },
        ))
    }

    /// The year of the calendar for an era and a year in the era. `None` when the calendar does not have the era.
    pub fn year_of_era(self, era: &str, era_year: i64) -> Option<i64> {
        let era = match era {
            "ad" if matches!(self, Gregory | Japanese) => "ce",
            "bc" if matches!(self, Gregory | Japanese) => "bce",
            other => other,
        };
        let japanese = JAPANESE_ERAS.iter().map(|(e, _)| e).filter(|_| self == Japanese);
        let (_, rule) = self.eras().iter().chain(japanese).find(|(name, _)| *name == era)?;
        Some(match rule {
            EraYear::Plus(k) => era_year + k,
            EraYear::Minus(k) => k - era_year,
        })
    }

    // ---- Arithmetic ----

    /// The year and the position of the month, when the position can be outside of the year.
    fn balance_month(self, mut y: i64, mut m: i64) -> R<(i64, i64)> {
        if !matches!(self, Hebrew | Chinese | Dangi) {
            let n = self.months_in_year(y)?;
            return Ok((y + (m - 1).div_euclid(n), (m - 1).rem_euclid(n) + 1));
        }
        if m.abs() > 8_000_000 {
            return Err(RANGE);
        }
        while m < 1 {
            y -= 1;
            m += self.months_in_year(y)?;
        }
        while m > self.months_in_year(y)? {
            m -= self.months_in_year(y)?;
            y += 1;
        }
        Ok((y, m))
    }

    /// The date after the addition of years and months: the year, the position of the month, and the day.
    /// The day is the smaller of `day` and the number of days in the month.
    fn add_months(self, c: CalDate, code: MonthCode, years: i64, months: i64, reject: bool) -> R<CalDate> {
        let y0 = c.year.saturating_add(years);
        if y0.abs() > 600_000 {
            return Err(RANGE);
        }
        let m0 = self.ordinal_constrain(y0, code, reject)?;
        let (year, month) = self.balance_month(y0, m0.saturating_add(months))?;
        if year.abs() > 600_000 {
            return Err(RANGE);
        }
        let length = self.days_in_month(year, month)?;
        if reject && c.day > length {
            return Err("The day is not in the month");
        }
        Ok(CalDate { year, month, day: c.day.min(length) })
    }

    /// CalendarDateAdd.
    pub fn date_add(self, date: IsoDate, d: &DateDuration, reject: bool) -> R<IsoDate> {
        if self.is_iso() {
            return iso::date_add(date, d, reject);
        }
        let c = self.date_of(date)?;
        let code = self.month_code(c.year, c.month)?;
        let added = self.add_months(c, code, d.years, d.months, reject)?;
        let e = self.epoch_days(added)?.saturating_add(d.days.saturating_add(d.weeks.saturating_mul(7)));
        if e.abs() > 110_000_000 {
            return Err(RANGE);
        }
        let r = iso::date_from_epoch_days(e);
        if !r.within_limits() {
            return Err(RANGE);
        }
        Ok(r)
    }

    /// CalendarDateUntil.
    pub fn date_until(self, one: IsoDate, two: IsoDate, largest: Unit) -> R<DateDuration> {
        if self.is_iso() {
            return Ok(iso::date_until(one, two, largest));
        }
        let sign = -(one.cmp(&two) as i64);
        if sign == 0 {
            return Ok(DateDuration::default());
        }
        let (c1, c2) = (self.date_of(one)?, self.date_of(two)?);
        let code1 = self.month_code(c1.year, c1.month)?;
        let code2 = self.month_code(c2.year, c2.month)?;
        // NonISODateSurpasses for a duration of years and months. The day is not constrained to the month.
        // The first comparison uses the month codes: a leap month is after the month with the same number.
        // The second comparison uses the month that replaces a leap month in a year without it.
        let surpasses = |years: i64, months: i64| -> R<bool> {
            let y0 = c1.year + years;
            if sign * ((y0, code1, c1.day).cmp(&(c2.year, code2, c2.day)) as i64) == 1 {
                return Ok(true);
            }
            let m0 = self.ordinal_constrain(y0, code1, false)?;
            let (y, m) = self.balance_month(y0, m0 + months)?;
            Ok(sign * ((y, m, c1.day).cmp(&(c2.year, c2.month, c2.day)) as i64) == 1)
        };
        let (mut years, mut months) = (0, 0);
        if largest == Unit::Year {
            let mut candidate = c2.year - c1.year;
            if candidate != 0 {
                candidate -= sign;
            }
            while !surpasses(candidate, 0)? {
                years = candidate;
                candidate += sign;
            }
        }
        if largest <= Unit::Month {
            let mut candidate = sign;
            if largest == Unit::Month {
                // Start near the result: a year has 12 months at least.
                let skip = (c2.year - c1.year - sign) * 12;
                if skip * sign > 0 {
                    months = skip;
                    candidate = skip + sign;
                }
            }
            while !surpasses(years, candidate)? {
                months = candidate;
                candidate += sign;
            }
        }
        let start = self.epoch_days(self.add_months(c1, code1, years, months, false)?)?;
        let mut days = two.epoch_days() - start;
        let mut weeks = 0;
        if largest == Unit::Week {
            weeks = days / 7;
            days %= 7;
        }
        Ok(DateDuration { years, months, weeks, days })
    }

    /// The ISO date of the month and day for a PlainMonthDay: the latest date that is not after 1972-12-31.
    /// A leap month of the Chinese or Dangi calendar that did not occur before 1973 gives the first date after 1972,
    /// for the days 1 to 29 only. `None` when no year has the month with the day.
    pub fn reference_date(self, code: MonthCode, day: i64) -> R<Option<IsoDate>> {
        let limit = IsoDate::new(1972, 12, 31);
        let last = self.date_of(limit)?.year;
        let later = matches!(self, Chinese | Dangi) && code.leap && day <= 29;
        let years = (last - 120..=last).rev().map(|y| (y, false)).chain((last..last + 200).map(|y| (y, true)).filter(|_| later));
        let mut after_table = false;
        for (year, after) in years {
            if after_table && !after {
                continue;
            }
            // Only a year of the table can be the reference year: the other years are not exact.
            if matches!(self, Chinese | Dangi) && !self.in_lunisolar_table(year) {
                if after {
                    break;
                }
                after_table = true;
                continue;
            }
            let Some(month) = self.ordinal(year, code)? else { continue };
            if day > self.days_in_month(year, month)? {
                continue;
            }
            let d = self.to_iso(CalDate { year, month, day })?;
            if (d <= limit) != after {
                return Ok(Some(d));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(cal: Calendar, y: i64, m: i64, d: i64) -> (i64, i64, i64) {
        let c = cal.date_of(IsoDate::new(y, m, d)).unwrap();
        assert_eq!(cal.to_iso(c).unwrap(), IsoDate::new(y, m, d));
        (c.year, c.month, c.day)
    }

    #[test]
    fn known_dates() {
        // The values are from the ICU library.
        assert_eq!(date(Hebrew, 2023, 1, 1), (5783, 4, 8));
        assert_eq!(date(Hebrew, 2024, 3, 15), (5784, 7, 5));
        assert_eq!(date(IslamicCivil, 2024, 7, 2), (1445, 12, 25));
        assert_eq!(date(IslamicTbla, 2024, 7, 2), (1445, 12, 26));
        assert_eq!(date(IslamicUmalqura, 2023, 4, 1), (1444, 9, 10));
        assert_eq!(date(Persian, 2024, 3, 20), (1403, 1, 1));
        assert_eq!(date(Coptic, 2023, 9, 12), (1740, 1, 1));
        assert_eq!(date(Ethiopic, 2023, 9, 12), (2016, 1, 1));
        assert_eq!(date(Ethioaa, 2023, 9, 12), (7516, 1, 1));
        assert_eq!(date(Indian, 2024, 3, 21), (1946, 1, 1));
        assert_eq!(date(Chinese, 2023, 4, 1), (2023, 3, 11));
        assert_eq!(date(Chinese, 2024, 2, 10), (2024, 1, 1));
        assert_eq!(date(Dangi, 2024, 2, 9), (2023, 13, 30));
        assert_eq!(date(Roc, 2024, 2, 9), (113, 2, 9));
        assert_eq!(date(Buddhist, 2024, 2, 9), (2567, 2, 9));
    }

    #[test]
    fn each_day_of_some_years_converts_back() {
        for cal in IDS.iter().map(|(_, c)| *c) {
            let mut before = cal.date_of(IsoDate::new(1969, 12, 31)).unwrap();
            for e in 0..2000 {
                let d = iso::date_from_epoch_days(e);
                let c = cal.date_of(d).unwrap();
                assert_eq!(cal.to_iso(c).unwrap(), d, "{cal:?}");
                assert!(c > before, "{cal:?}");
                before = c;
            }
        }
    }

    #[test]
    fn month_codes() {
        // The Hebrew year 5784 is a leap year. The Chinese year 2023 has a leap month after the month 2.
        assert_eq!(Hebrew.month_code(5784, 6).unwrap().text(), "M05L");
        assert_eq!(Hebrew.month_code(5784, 7).unwrap().text(), "M06");
        assert_eq!(Hebrew.ordinal(5783, MonthCode { number: 5, leap: true }).unwrap(), None);
        assert_eq!(Hebrew.ordinal_constrain(5783, MonthCode { number: 5, leap: true }, false).unwrap(), 6);
        assert_eq!(Chinese.month_code(2023, 3).unwrap().text(), "M02L");
        assert_eq!(Chinese.ordinal(2023, MonthCode { number: 3, leap: false }).unwrap(), Some(4));
        assert_eq!(Chinese.ordinal_constrain(2024, MonthCode { number: 2, leap: true }, false).unwrap(), 2);
    }

    #[test]
    fn lunisolar_years_outside_of_the_table() {
        for cal in [Chinese, Dangi] {
            let end = FIRST_LUNISOLAR_YEAR + cal.lunisolar_table().unwrap().len() as i64;
            // The mean years continue the table at its two ends, and each year starts in its ISO year.
            let ranges = [-250_100..-249_900, -100..100, 1700..FIRST_LUNISOLAR_YEAR + 2, end - 2..end + 300, 249_900..250_100];
            for y in ranges.into_iter().flatten() {
                let days = cal.days_in_year(y).unwrap();
                assert_eq!(cal.year_start(y).unwrap() + days, cal.year_start(y + 1).unwrap(), "{y}");
                let offset = cal.lunisolar_year(y) >> 17;
                assert!((15..=55).contains(&offset), "{y} {offset}");
                let leap = cal.leap_month(y).unwrap();
                assert_eq!(leap != 0, days > 360, "{y}");
                assert!(leap == 0 || (2..=13).contains(&leap), "{y}");
            }
            // A date outside of the table goes to the calendar and back.
            for d in [IsoDate::new(1, 1, 1), IsoDate::new(1403, 6, 30), IsoDate::new(-5738, 2, 28), IsoDate::new(250_000, 12, 31)] {
                let c = cal.date_of(d).unwrap();
                assert_eq!(cal.to_iso(c).unwrap(), d);
            }
        }
        // For this year the mean calendar gives the date of the almanac.
        assert_eq!(Chinese.to_iso(CalDate { year: 1800, month: 1, day: 1 }).unwrap(), IsoDate::new(1800, 1, 25));
    }

    #[test]
    fn hebrew_year_after_a_long_leap_year() {
        // The ICU library, release 77, starts the year 5807 one day late. The molad is on a Sunday.
        assert_eq!(Hebrew.to_iso(CalDate { year: 5807, month: 1, day: 1 }).unwrap(), IsoDate::new(2046, 10, 1));
        assert_eq!(Hebrew.days_in_year(5806).unwrap(), 384);
    }

    #[test]
    fn eras() {
        let era = |cal: Calendar, y, m, d| {
            let iso = IsoDate::new(y, m, d);
            cal.era(cal.date_of(iso).unwrap(), iso).unwrap()
        };
        assert_eq!(era(Japanese, 2019, 4, 30), ("heisei", 31));
        assert_eq!(era(Japanese, 2019, 5, 1), ("reiwa", 1));
        assert_eq!(era(Japanese, 1872, 12, 31), ("ce", 1872));
        assert_eq!(era(Gregory, 0, 1, 1), ("bce", 1));
        assert_eq!(era(Roc, 1911, 1, 1), ("broc", 1));
        assert_eq!(Japanese.year_of_era("showa", 64), Some(1989));
        assert_eq!(Gregory.year_of_era("bc", 44), Some(-43));
        assert_eq!(Gregory.year_of_era("reiwa", 1), None);
        assert_eq!(Ethiopic.year_of_era("aa", 5500), Some(0));
    }

    #[test]
    fn arithmetic() {
        let d = |y, m, d| IsoDate::new(y, m, d);
        // One year after the leap month Adar I is the month Adar.
        let adar1 = Hebrew.to_iso(CalDate { year: 5784, month: 6, day: 1 }).unwrap();
        let next = Hebrew.date_add(adar1, &DateDuration { years: 1, ..Default::default() }, false).unwrap();
        assert_eq!(Hebrew.date_of(next).unwrap(), CalDate { year: 5785, month: 6, day: 1 });
        // The Hebrew year 5784 has 13 months.
        let until = Hebrew.date_until(d(2023, 9, 16), d(2024, 10, 3), Unit::Month).unwrap();
        assert_eq!((until.months, until.days), (13, 0));
        let until = Hebrew.date_until(d(2023, 9, 16), d(2024, 10, 3), Unit::Year).unwrap();
        assert_eq!((until.years, until.months, until.days), (1, 0, 0));
        let back = Hebrew.date_until(d(2024, 10, 3), d(2023, 9, 16), Unit::Year).unwrap();
        assert_eq!((back.years, back.months, back.days), (-1, 0, 0));
    }

    #[test]
    fn reference_dates() {
        let code = |number, leap| MonthCode { number, leap };
        assert_eq!(Hebrew.reference_date(code(5, true), 1).unwrap().map(|d| d.year), Some(1970));
        assert_eq!(Chinese.reference_date(code(3, true), 30).unwrap().map(|d| d.year), Some(1955));
        assert_eq!(Chinese.reference_date(code(2, true), 30).unwrap(), None);
        assert_eq!(Chinese.reference_date(code(9, true), 1).unwrap().map(|d| d.year), Some(2014));
        assert_eq!(Chinese.reference_date(code(11, true), 29).unwrap().map(|d| d.year), Some(2034));
        assert_eq!(Gregory.reference_date(code(2, false), 29).unwrap(), Some(IsoDate::new(1972, 2, 29)));
    }
}
