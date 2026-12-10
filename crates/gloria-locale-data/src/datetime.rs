//! The names and patterns of the calendars, and the names of the time zones.
//!
//! The table `DATES` has the fields of each locale and calendar. A field has a short name:
//! - `M.f.w`: the month names. `f` is the form in a date and `s` is the form without a date. `w`, `a`, and `n` are the
//!   widths wide, abbreviated, and narrow.
//! - `D.f.w`: the names of the days of the week, in the same way.
//! - `E.w`: the eras as `code=name`. `P.w`: the day periods as `identifier=name`.
//! - `L`: the patterns of a leap month. `Y`: the names of the years of the cycle of 60 years.
//! - `df`, `tf`: the patterns of the date styles and of the time styles. `dtf`, `dta`: the patterns that join them.
//! - `af`: the available formats as `skeleton=pattern`. `ai`: the append items.
//! - `if`: the interval formats as `skeleton/field=pattern`. `iff`: the interval fallback pattern.
//!
//! A field that a table does not have comes from another place. `field` has the order of the search.
//! `scripts/locale_data/datetime.py` has the same search (`Table.lookup`): keep the two the same.

use gloria_js::locale_data::{DateTimeData, TimeZoneFormats, ZoneNameKind};

use crate::core::chain;

#[cfg_attr(feature = "all-locales", path = "tables/dates.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/dates.rs")]
mod dates;
#[cfg_attr(feature = "all-locales", path = "tables/zones.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/zones.rs")]
mod zones;

type Rows = &'static [(&'static str, &'static [(&'static str, &'static str)])];

fn find(table: Rows, key: &str, name: &str) -> Option<&'static str> {
    let fields = table[table.binary_search_by(|(k, _)| (*k).cmp(key)).ok()?].1;
    fields.binary_search_by(|(k, _)| (*k).cmp(name)).ok().map(|i| fields[i].1)
}

/// The calendar that a calendar inherits from.
fn parent(calendar: &str) -> Option<&'static str> {
    match calendar {
        "gregory" => None,
        "generic" => Some("gregory"),
        "dangi" => Some("chinese"),
        _ => Some("generic"),
    }
}

/// The value of a field. The search is: the locale and its parents for the calendar, then the form of the field in a
/// date for a field that is the form without a date, then the calendar that the calendar inherits from.
fn field(locale: &str, calendar: &str, name: &str) -> &'static str {
    for l in chain(locale).into_iter().chain(["und"]) {
        if let Some(value) = find(dates::DATES, &format!("{l}/{calendar}"), name) {
            return value;
        }
    }
    if name.starts_with("M.s.") || name.starts_with("D.s.") {
        return field(locale, calendar, &name.replace(".s.", ".f."));
    }
    match parent(calendar) {
        Some(p) => field(locale, p, name),
        None => "",
    }
}

fn list(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\t').map(str::to_string).collect()
}

fn pairs(text: &str) -> Vec<(String, String)> {
    text.split('\t').filter_map(|item| item.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn four(text: &str) -> [String; 4] {
    let mut items = text.split('\t').map(str::to_string);
    std::array::from_fn(|_| items.next().unwrap_or_default())
}

/// The minutes of a `hh:mm` text.
fn minutes(text: &str) -> u16 {
    let (h, m) = text.split_once(':').unwrap_or((text, "0"));
    h.parse::<u16>().unwrap_or(0) * 60 + m.parse::<u16>().unwrap_or(0)
}

/// The name of a calendar of ECMA-402 in the table.
fn table_calendar(calendar: &str) -> &str {
    match calendar {
        "iso8601" => "gregory",
        "ethioaa" => "ethiopic",
        c if c.starts_with("islamic") => "islamic",
        c => c,
    }
}

pub fn date_time(locale: &str, calendar: &str) -> Option<DateTimeData> {
    let cal = table_calendar(calendar);
    let get = |name: &str| field(locale, cal, name);
    let widths = |prefix: &str| ["w", "a", "n"].map(|w| get(&format!("{prefix}.{w}")));
    let language = locale.split('-').next().unwrap_or(locale);
    let rules = crate::core::find(dates::DAY_PERIOD_RULES, language).or_else(|| crate::core::find(dates::DAY_PERIOD_RULES, "und")).unwrap_or("");
    let mut interval_formats = Vec::new();
    for (key, pattern) in pairs(get("if")) {
        if let Some((skeleton, different)) = key.split_once('/') {
            if let Some(c) = different.chars().next() {
                interval_formats.push((skeleton.to_string(), c, pattern));
            }
        }
    }
    Some(DateTimeData {
        months: widths("M.f").map(list),
        standalone_months: widths("M.s").map(list),
        leap_month_patterns: four(get("L")),
        weekdays: widths("D.f").map(list),
        standalone_weekdays: widths("D.s").map(list),
        eras: widths("E").map(pairs),
        day_periods: widths("P").map(pairs),
        day_period_rules: pairs(rules).into_iter().filter_map(|(name, range)| range.split_once('-').map(|(from, before)| (name, minutes(from), minutes(before)))).collect(),
        cyclic_years: list(get("Y")),
        date_formats: four(get("df")),
        time_formats: four(get("tf")),
        date_time_formats: four(get("dtf")),
        date_time_style_formats: four(get("dta")),
        available_formats: pairs(get("af")),
        append_items: pairs(get("ai")),
        interval_formats,
        interval_fallback: get("iff").to_string(),
    })
}

fn zone_field(locale: &str, name: &str) -> Option<&'static str> {
    chain(locale).into_iter().chain(["und"]).find_map(|l| find(zones::ZONE_NAMES, l, name))
}

pub fn time_zone_formats(locale: &str) -> Option<TimeZoneFormats> {
    let root = TimeZoneFormats::root();
    let get = |name: &str, fallback: String| zone_field(locale, name).map_or(fallback, str::to_string);
    Some(TimeZoneFormats { gmt_format: get("gmt", root.gmt_format), gmt_zero_format: get("gmt0", root.gmt_zero_format), hour_format: get("hour", root.hour_format) })
}

pub fn time_zone_name(locale: &str, time_zone: &str, epoch_seconds: i64, kind: ZoneNameKind) -> Option<String> {
    let zone = if time_zone == "UTC" { "Etc/UTC" } else { crate::core::find(zones::ZONE_ALIASES, time_zone).unwrap_or(time_zone) };
    let index = match kind {
        ZoneNameKind::LongGeneric => 0,
        ZoneNameKind::LongStandard => 1,
        ZoneNameKind::LongDaylight => 2,
        ZoneNameKind::ShortGeneric => 3,
        ZoneNameKind::ShortStandard => 4,
        ZoneNameKind::ShortDaylight => 5,
    };
    let pick = |names: &'static str| -> Option<String> {
        let names: Vec<&str> = names.split('\t').collect();
        let name = names.get(index).copied().unwrap_or("");
        if !name.is_empty() {
            return Some(name.to_string());
        }
        // A zone without daylight saving time has no generic name: its standard name is the name for all of the year.
        let no_daylight = names.get(index + 2).is_some_and(|n| n.is_empty());
        let standard = names.get(index + 1).copied().unwrap_or("");
        (index % 3 == 0 && no_daylight && !standard.is_empty()).then(|| standard.to_string())
    };
    if let Some(name) = zone_field(locale, &format!("z/{zone}")).and_then(pick) {
        return Some(name);
    }
    let uses = zones::METAZONES[zones::METAZONES.binary_search_by(|(k, _)| (*k).cmp(zone)).ok()?].1;
    let (metazone, _, _) = uses.iter().find(|(_, from, to)| *from <= epoch_seconds && epoch_seconds < *to)?;
    zone_field(locale, &format!("m/{metazone}")).and_then(pick)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let en = date_time("en", "gregory").unwrap();
        assert_eq!(en.months[0][0], "January");
        assert_eq!(en.standalone_months[1][11], "Dec");
        assert_eq!(en.weekdays[0][0], "Sunday");
        assert_eq!(en.eras[1], [("bce".to_string(), "BC".to_string()), ("ce".to_string(), "AD".to_string())]);
        assert_eq!(en.date_formats[0], "EEEE, MMMM d, y");
        assert!(en.available_formats.contains(&("yMMMd".to_string(), "MMM d, y".to_string())));
        assert!(en.interval_formats.iter().any(|(s, c, p)| s == "yMMMd" && *c == 'd' && p.starts_with("MMM d")));
        assert!(en.day_period_rules.contains(&("morning1".to_string(), 0, 720)));
        let gb = date_time("en-GB", "gregory").unwrap();
        assert_eq!(gb.months[0][0], "January");
        assert_eq!(gb.date_formats[3], "dd/MM/y");
    }

    #[test]
    fn other_calendars() {
        let hebrew = date_time("en", "hebrew").unwrap();
        assert_eq!((hebrew.months[0][5].as_str(), hebrew.months[0][13].as_str()), ("Adar I", "Adar II"));
        assert_eq!(hebrew.weekdays[0][1], "Monday");
        let japanese = date_time("en", "japanese").unwrap();
        assert!(japanese.eras[1].contains(&("reiwa".to_string(), "Reiwa".to_string())));
        assert!(japanese.eras[1].contains(&("ce".to_string(), "AD".to_string())));
        assert_eq!(date_time("zh", "chinese").unwrap().cyclic_years[35], "己亥");
        assert_eq!(date_time("en", "islamic-umalqura").unwrap().months[0][0], "Muharram");
        assert_eq!(date_time("en", "dangi").unwrap().leap_month_patterns[3], "{0}bis");
    }

    #[test]
    fn zones() {
        assert_eq!(time_zone_name("en", "UTC", 0, ZoneNameKind::LongStandard).as_deref(), Some("Coordinated Universal Time"));
        assert_eq!(time_zone_name("en", "America/Los_Angeles", 0, ZoneNameKind::ShortDaylight).as_deref(), Some("PDT"));
        assert_eq!(time_zone_name("en", "Asia/Kolkata", 0, ZoneNameKind::LongGeneric).as_deref(), Some("India Standard Time"));
        assert_eq!(time_zone_name("en", "Europe/London", 1_000_000_000, ZoneNameKind::LongDaylight).as_deref(), Some("British Summer Time"));
        assert_eq!(time_zone_formats("fr").unwrap().gmt_format, "UTC{0}");
    }
}
