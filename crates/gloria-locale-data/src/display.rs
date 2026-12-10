//! Display names.
//!
//! A table is one locale and one kind of name. The short and narrow forms have tables of their own: a lookup
//! tries the table of the width first, then the table of the longer width. The size rule of the tables is in
//! `scripts/locale_data/display.py`: only some locales have the names of all codes.

use gloria_js::locale_data::*;

#[cfg_attr(feature = "all-locales", path = "tables/display.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/display.rs")]
mod tables;

use tables::{NAMES, PATTERNS};

/// The name of a code in one table of one locale.
fn entry(locale: &str, table: &str, code: &str) -> Option<&'static str> {
    let key = format!("{locale} {table}");
    let i = NAMES.binary_search_by(|row| row.0.cmp(key.as_str())).ok()?;
    NAMES[i].1.split('|').find_map(|e| e.strip_prefix(code)?.strip_prefix(':'))
}

/// The name of a code in the first of `tables` that has it, for a locale and its parents.
fn lookup(chain: &[&str], tables: &[&str], code: &str) -> Option<&'static str> {
    tables.iter().find_map(|table| chain.iter().find_map(|locale| entry(locale, table, code)))
}

pub fn display_name(locale: &str, kind: DisplayNameKind, width: Width, code: &str) -> Option<String> {
    let mut chain = crate::core::chain(locale);
    if chain.is_empty() {
        return None;
    }
    let long = width == Width::Long;
    let found = match kind {
        DisplayNameKind::Language => lookup(&chain, if long { &["language"] } else { &["language-short", "language"] }, code),
        DisplayNameKind::Region => lookup(&chain, if long { &["region"] } else { &["region-short", "region"] }, code),
        DisplayNameKind::Script => lookup(&chain, if long { &["script"] } else { &["script-short", "script"] }, code),
        DisplayNameKind::Calendar => lookup(&chain, &["calendar"], code),
        DisplayNameKind::DateTimeField => match width {
            Width::Long => lookup(&chain, &["field"], code),
            Width::Short => lookup(&chain, &["field-short", "field"], code),
            Width::Narrow => lookup(&chain, &["field-narrow", "field-short", "field"], code),
        },
        DisplayNameKind::Currency if long => lookup(&chain, &["currency"], code),
        DisplayNameKind::Currency => {
            // A currency that the locale has no name for has no symbol. A known currency without an entry has its code as the symbol.
            lookup(&chain, &["currency"], code)?;
            chain.push("und");
            let table = if width == Width::Short { "currency-symbol" } else { "currency-narrow" };
            Some(lookup(&chain, &[table], code).unwrap_or(code))
        }
    };
    found.map(str::to_string)
}

pub fn display_patterns(locale: &str) -> Option<DisplayPatterns> {
    crate::core::chain(locale).iter().find_map(|name| {
        let i = PATTERNS.binary_search_by(|row| row.0.cmp(name)).ok()?;
        Some(DisplayPatterns { locale_pattern: PATTERNS[i].1.to_string(), separator_pattern: PATTERNS[i].2.to_string() })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(locale: &str, kind: DisplayNameKind, width: Width, code: &str) -> Option<String> {
        display_name(locale, kind, width, code)
    }

    #[test]
    fn names() {
        assert_eq!(name("en-US", DisplayNameKind::Language, Width::Long, "fr").as_deref(), Some("French"));
        assert_eq!(name("en-GB", DisplayNameKind::Language, Width::Long, "en-US").as_deref(), Some("American English"));
        assert_eq!(name("en", DisplayNameKind::Language, Width::Short, "en-US").as_deref(), Some("US English"));
        assert_eq!(name("en", DisplayNameKind::Region, Width::Long, "DE").as_deref(), Some("Germany"));
        assert_eq!(name("zh-TW", DisplayNameKind::Region, Width::Long, "US").as_deref(), Some("美國"));
        assert_eq!(name("en", DisplayNameKind::Script, Width::Long, "Latn").as_deref(), Some("Latin"));
        assert_eq!(name("en", DisplayNameKind::Currency, Width::Long, "USD").as_deref(), Some("US Dollar"));
        assert_eq!(name("en", DisplayNameKind::Currency, Width::Short, "USD").as_deref(), Some("$"));
        assert_eq!(name("en", DisplayNameKind::Currency, Width::Narrow, "CAD").as_deref(), Some("$"));
        assert_eq!(name("en", DisplayNameKind::Currency, Width::Short, "CHF").as_deref(), Some("CHF"));
        assert_eq!(name("en", DisplayNameKind::Calendar, Width::Long, "gregory").as_deref(), Some("Gregorian Calendar"));
        assert_eq!(name("en", DisplayNameKind::DateTimeField, Width::Long, "weekOfYear").as_deref(), Some("week"));
        assert_eq!(name("en", DisplayNameKind::DateTimeField, Width::Short, "year").as_deref(), Some("yr."));
        assert_eq!(name("en", DisplayNameKind::Region, Width::Long, "QQ"), None);
        assert_eq!(name("tlh", DisplayNameKind::Region, Width::Long, "US"), None);
        assert_eq!(display_patterns("de").unwrap().locale_pattern, "{0} ({1})");
    }
}
