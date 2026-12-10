//! The locales, their parents, the likely subtags, and the locale preferences.

use gloria_js::locale_data::LocaleInfo;

#[cfg_attr(feature = "all-locales", path = "tables/core.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/core.rs")]
mod tables;

pub use tables::LOCALES;
use tables::*;

/// Binary search in a table of pairs.
pub fn find<'a>(table: &'a [(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| table[i].1)
}

pub fn available_locales() -> Vec<String> {
    LOCALES.iter().chain(ALIASES.iter().map(|(name, _)| name)).map(|s| s.to_string()).collect()
}

pub fn likely_subtags(key: &str) -> Option<&'static str> {
    find(LIKELY, key)
}

/// A locale and its parents, the locale first. The items are locales that have data. An unknown locale gives an empty list.
/// A lookup tries each item in order, then the root data of the table.
pub fn chain(locale: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut current = match LOCALES.binary_search(&locale) {
        Ok(i) => Some(LOCALES[i]),
        Err(_) => find(ALIASES, locale),
    };
    while let Some(name) = current {
        out.push(name);
        current = find(PARENTS, name);
    }
    out
}

/// Split a base name into language, script, and region.
fn split(locale: &str) -> (&str, Option<&str>, Option<&str>) {
    let mut parts = locale.split('-');
    let language = parts.next().unwrap_or("und");
    let (mut script, mut region) = (None, None);
    for part in parts {
        if part.len() == 4 && script.is_none() && region.is_none() && part.as_bytes()[0].is_ascii_alphabetic() {
            script = Some(part);
        } else if region.is_none() && (part.len() == 2 || (part.len() == 3 && part.as_bytes()[0].is_ascii_digit())) {
            region = Some(part);
        } else {
            break;
        }
    }
    (language, script, region)
}

/// The likely script and region of a locale. The subtags of the locale win.
fn maximize(locale: &str) -> (String, Option<String>, Option<String>) {
    let (language, script, region) = split(locale);
    let mut keys = Vec::new();
    if let (Some(s), Some(r)) = (script, region) {
        keys.push(format!("{language}-{s}-{r}"));
    }
    if let Some(s) = script {
        keys.push(format!("{language}-{s}"));
    }
    if let Some(r) = region {
        keys.push(format!("{language}-{r}"));
    }
    keys.push(language.to_string());
    if let Some(s) = script {
        keys.push(format!("und-{s}"));
    }
    if let Some(r) = region {
        keys.push(format!("und-{r}"));
    }
    let found = keys.iter().find_map(|k| likely_subtags(k)).map(split);
    let pick = |own: Option<&str>, likely: Option<&str>| own.or(likely).map(str::to_string);
    match found {
        Some((l, s, r)) => (if language == "und" { l.to_string() } else { language.to_string() }, pick(script, s), pick(region, r)),
        None => (language.to_string(), script.map(str::to_string), region.map(str::to_string)),
    }
}

/// The collation types of a locale: `emoji` and `eor`, which each locale has, and the types of the collation table.
fn collations(locale: &str) -> Vec<String> {
    let (language, _, _) = split(locale);
    let mut all = vec!["emoji".to_string(), "eor".to_string()];
    let data = crate::collation::collation(locale).or_else(|| crate::collation::collation(language));
    all.extend(data.map(|d| d.types).unwrap_or_default().into_iter().filter(|t| t != "eor" && t != "emoji"));
    all
}

fn words(text: &str) -> Vec<String> {
    text.split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// The default numbering system of a locale. The locale can be any base name.
pub fn numbering_system(locale: &str) -> String {
    numbering(NUMBERING, locale)
}

/// The numbering system of a locale in a table of numbering systems.
fn numbering(table: &'static [(&'static str, &'static str)], locale: &str) -> String {
    let (language, script, region) = split(locale);
    let mut names = vec![locale.to_string()];
    if let (Some(s), Some(r)) = (script, region) {
        names.push(format!("{language}-{s}-{r}"));
    }
    if let Some(r) = region {
        names.push(format!("{language}-{r}"));
    }
    if let Some(s) = script {
        names.push(format!("{language}-{s}"));
    }
    names.push(language.to_string());
    for name in names {
        let chain = chain(&name);
        if !chain.is_empty() {
            return chain.iter().find_map(|l| find(table, l)).unwrap_or("latn").to_string();
        }
    }
    "latn".to_string()
}

/// The preferences of a locale. The locale can be any base name: the region comes from the likely subtags if it is not given.
pub fn locale_info(locale: &str) -> LocaleInfo {
    let (language, script, region) = maximize(locale);
    let region = region.unwrap_or_else(|| "001".to_string());
    let by_region = |table: &'static [(&'static str, &'static str)]| find(table, &region).or_else(|| find(table, "001")).unwrap_or("");
    let hours = find(HOUR_CYCLES, &format!("{language}-{region}")).unwrap_or_else(|| by_region(HOUR_CYCLES));
    let first_day = |r: &str| FIRST_DAY.binary_search_by(|(k, _)| (*k).cmp(r)).ok().map(|i| FIRST_DAY[i].1);
    let weekend = |r: &str| WEEKEND.binary_search_by(|(k, _, _)| (*k).cmp(r)).ok().map(|i| (WEEKEND[i].1, WEEKEND[i].2));
    let (start, end) = weekend(&region).or_else(|| weekend("001")).unwrap_or((6, 7));
    let mut days = Vec::new();
    let mut day = start;
    loop {
        days.push(day);
        if day == end {
            break;
        }
        day = day % 7 + 1;
    }
    days.sort();
    // The default numbering system, then the native numbering system: a locale uses the two.
    let mut numbering_systems = vec![numbering_system(locale)];
    let native = numbering(NATIVE_NUMBERING, locale);
    if !numbering_systems.contains(&native) {
        numbering_systems.push(native);
    }
    LocaleInfo {
        numbering_systems,
        calendars: words(by_region(CALENDARS)),
        collations: collations(locale),
        hour_cycles: words(hours),
        time_zones: words(find(TIME_ZONES, &region).unwrap_or("")),
        right_to_left: script.and_then(|s| match s.as_str() {
            s if RTL_SCRIPTS.contains(&s) => Some(true),
            s if LTR_SCRIPTS.contains(&s) => Some(false),
            _ => None,
        }),
        first_day: first_day(&region).or_else(|| first_day("001")).unwrap_or(1),
        weekend: days,
    }
}

/// The lists for `Intl.supportedValuesOf` that this crate has.
pub fn supported_values(key: &str) -> Option<Vec<String>> {
    match key {
        "calendar" => {
            Some(ALL_CALENDARS.iter().map(|s| s.to_string()).collect())
        }
        "collation" => {
            let mut all = crate::collation::types();
            all.extend(["emoji".to_string(), "eor".to_string()]);
            Some(all)
        }
        "timeZone" => {
            let mut all: Vec<String> = TIME_ZONES.iter().flat_map(|(_, list)| words(list)).collect();
            all.extend(FIXED_ZONES.iter().map(|s| s.to_string()));
            all.push("UTC".to_string());
            Some(all)
        }
        "currency" => Some(crate::number::currency_codes()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains() {
        assert_eq!(chain("en-GB"), ["en-GB", "en-001", "en"]);
        assert_eq!(chain("zh-TW"), ["zh-Hant"]);
        assert_eq!(chain("en-US"), ["en"]);
        assert!(chain("tlh").is_empty());
    }

    #[test]
    fn info() {
        let us = locale_info("en-US");
        assert_eq!((us.first_day, us.weekend.clone()), (7, vec![6, 7]));
        assert_eq!(us.hour_cycles[0], "h12");
        assert_eq!(locale_info("ar").right_to_left, Some(true));
        assert_eq!(locale_info("tlh").right_to_left, None);
        assert_eq!(locale_info("ar-EG").numbering_systems, ["arab"]);
        assert_eq!(locale_info("ar").numbering_systems, ["latn", "arab"]);
        assert_eq!(locale_info("en").numbering_systems, ["latn"]);
        assert_eq!(locale_info("de").first_day, 1);
    }
}
