//! Locale data for `Intl`: an implementation of `gloria_js::LocaleData` from tables.
//!
//! This crate has data and lookup code only. `scripts/gen-locale-data.py` generates the files in `tables/` from
//! Unicode CLDR (the data has the Unicode License V3). The list of locales is in `scripts/locale_data/common.py`.
//! The engine does not depend on this crate. A host that wants this data gives `Cldr` to `Engine::set_locale_data`.
//!
//! Each service has one module with the lookup code and one generated table file.
//! A table has the data of a locale only where it is different from the data of the parent locale.
//! `core::chain` gives a locale and its parents: a lookup uses the first locale of the chain that has an entry.

pub mod collation;
pub mod core;
pub mod datetime;
pub mod display;
pub mod list;
pub mod number;
pub mod plural;
pub mod relative;

use gloria_js::locale_data::*;

/// The data source: all locales of the tables.
pub struct Cldr;

impl LocaleData for Cldr {
    fn available_locales(&self) -> Vec<String> {
        core::available_locales()
    }

    fn default_locale(&self) -> String {
        "en-US".to_string()
    }

    fn likely_subtags(&self, key: &str) -> Option<String> {
        core::likely_subtags(key).map(str::to_string)
    }

    fn locale_info(&self, locale: &str) -> Option<LocaleInfo> {
        Some(core::locale_info(locale))
    }

    fn supported_values(&self, key: &str) -> Option<Vec<String>> {
        core::supported_values(key)
    }

    fn numbers(&self, locale: &str, numbering_system: &str) -> Option<NumberData> {
        number::numbers(locale, numbering_system)
    }

    fn currency(&self, locale: &str, currency: &str) -> Option<CurrencyData> {
        number::currency(locale, currency)
    }

    fn unit(&self, locale: &str, unit: &str, width: Width) -> Option<UnitData> {
        number::unit(locale, unit, width)
    }

    fn plural_rules(&self, locale: &str) -> Option<PluralData> {
        plural::plural_rules(locale)
    }

    fn list_patterns(&self, locale: &str, kind: ListKind, width: Width) -> Option<ListPatterns> {
        list::list_patterns(locale, kind, width)
    }

    fn relative_time(&self, locale: &str, unit: &str, width: Width) -> Option<RelativeTimeData> {
        relative::relative_time(locale, unit, width)
    }

    fn display_name(&self, locale: &str, kind: DisplayNameKind, width: Width, code: &str) -> Option<String> {
        display::display_name(locale, kind, width, code)
    }

    fn display_patterns(&self, locale: &str) -> Option<DisplayPatterns> {
        display::display_patterns(locale)
    }

    fn collation_types(&self, locale: &str) -> Option<Vec<String>> {
        Some(collation::types(locale))
    }

    fn collation_root(&self) -> Option<&'static CollationRoot> {
        Some(&collation::ROOT)
    }

    fn collation_table(&self, locale: &str, collation: &str) -> Option<&'static CollationTable> {
        collation::table(locale, collation)
    }

    fn date_time(&self, locale: &str, calendar: &str) -> Option<DateTimeData> {
        datetime::date_time(locale, calendar)
    }

    fn time_zone_formats(&self, locale: &str) -> Option<TimeZoneFormats> {
        datetime::time_zone_formats(locale)
    }

    fn time_zone_name(&self, locale: &str, time_zone: &str, epoch_seconds: i64, kind: ZoneNameKind) -> Option<String> {
        datetime::time_zone_name(locale, time_zone, epoch_seconds, kind)
    }
}
