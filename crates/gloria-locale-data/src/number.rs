//! Number symbols and patterns, currencies, and units.
//!
//! Limits of the tables (see `scripts/locale_data/number.py`):
//! - Only some languages have units. A locale without units gives "no data", and the engine uses its root patterns.
//! - All locales have the names of the major currencies. Only English and Chinese have the names of all currencies.

use gloria_js::locale_data::*;

use crate::core::{self, chain};

#[cfg_attr(feature = "all-locales", path = "tables/number.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/number.rs")]
#[allow(clippy::type_complexity)]
mod tables;

use tables::*;

/// One generated record: the symbols, the least number of digits for a group, the patterns, the short compact patterns,
/// the long compact patterns, the currency spacing, and the patterns of a currency name. The format of each text
/// is in `scripts/locale_data/number.py`.
pub struct Numbers(pub &'static str, pub u8, pub &'static str, pub &'static str, pub &'static str, pub &'static str, pub &'static str);

/// `category=text` items, separated by `|`. Items with a different key are ignored.
fn plural_map(text: &str) -> Vec<(PluralCategory, String)> {
    text.split('|').filter_map(|item| item.split_once('=')).filter_map(|(k, v)| Some((PluralCategory::from_name(k)?, v.to_string()))).collect()
}

fn compact(text: &str) -> Vec<CompactPattern> {
    let mut out = Vec::new();
    for item in text.split('|').filter(|i| !i.is_empty()) {
        let mut parts = item.splitn(3, ' ');
        let (Some(m), Some(c), Some(p)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if let (Ok(magnitude), Some(plural)) = (m.parse(), PluralCategory::from_name(c)) {
            out.push(CompactPattern { magnitude, plural, pattern: p.to_string() });
        }
    }
    out
}

fn record(locale: &str, system: &str) -> Option<&'static Numbers> {
    chain(locale).iter().find_map(|l| {
        let key = format!("{l}/{system}");
        NUMBERS.binary_search_by(|(k, _)| (*k).cmp(key.as_str())).ok().map(|i| &NUMBERS[i].1)
    })
}

/// The record of the numbering system. If the locale has no symbols for the system, the record of its default system.
pub fn numbers(locale: &str, numbering_system: &str) -> Option<NumberData> {
    let own = record(locale, numbering_system);
    let r = own.or_else(|| record(locale, &core::numbering_system(locale))).or_else(|| record(locale, "latn"))?;
    let mut symbols: Vec<&str> = r.0.split('|').collect();
    // The root locale of CLDR has separators for the Arabic digits. The JSON data does not have the root symbols.
    if own.is_none() && matches!(numbering_system, "arab" | "arabext") && symbols.len() == 11 {
        symbols[0] = "\u{66b}";
        symbols[1] = "\u{66c}";
    }
    let patterns: Vec<&str> = r.2.split('|').collect();
    if symbols.len() != 11 || patterns.len() != 6 {
        return None;
    }
    let s = |i: usize| symbols[i].to_string();
    Some(NumberData {
        decimal: s(0),
        group: s(1),
        percent_sign: s(2),
        plus_sign: s(3),
        minus_sign: s(4),
        exponential: s(5),
        per_mille: s(6),
        infinity: s(7),
        nan: s(8),
        approximately_sign: s(9),
        time_separator: s(10),
        minimum_grouping_digits: r.1,
        decimal_pattern: patterns[0].to_string(),
        percent_pattern: patterns[1].to_string(),
        scientific_pattern: patterns[2].to_string(),
        currency_pattern: patterns[3].to_string(),
        accounting_pattern: patterns[4].to_string(),
        compact_short: compact(r.3),
        compact_long: compact(r.4),
        range_pattern: patterns[5].to_string(),
        currency_spacing: r.5.to_string(),
        currency_name_patterns: plural_map(r.6),
    })
}

/// The number of fraction digits of a currency.
pub fn currency_digits(code: &str) -> u8 {
    CURRENCY_DIGITS.binary_search_by(|(k, _)| (*k).cmp(code)).map_or(2, |i| CURRENCY_DIGITS[i].1)
}

pub fn currency_codes() -> Vec<String> {
    CURRENCY_CODES.iter().map(|s| s.to_string()).collect()
}

/// The data of a currency. A currency without an entry has its code as the symbol and no name.
pub fn currency(locale: &str, code: &str) -> Option<CurrencyData> {
    let mut data = CurrencyData { symbol: code.to_string(), narrow_symbol: code.to_string(), names: Vec::new(), digits: currency_digits(code) };
    let entry = chain(locale).iter().find_map(|l| {
        let list = CURRENCIES.binary_search_by(|(k, _)| (*k).cmp(l)).ok().map(|i| CURRENCIES[i].1)?;
        list.binary_search_by(|(k, _)| (*k).cmp(code)).ok().map(|i| list[i].1)
    });
    if let Some(text) = entry.filter(|t| !t.is_empty()) {
        let mut parts = text.splitn(3, '|');
        let symbol = parts.next().unwrap_or("");
        let narrow = parts.next().unwrap_or("");
        if !symbol.is_empty() {
            data.symbol = symbol.to_string();
        }
        data.narrow_symbol = if narrow.is_empty() { data.symbol.clone() } else { narrow.to_string() };
        data.names = plural_map(parts.next().unwrap_or(""));
    }
    Some(data)
}

fn width_index(width: Width) -> usize {
    match width {
        Width::Long => 0,
        Width::Short => 1,
        Width::Narrow => 2,
    }
}

pub fn unit(locale: &str, unit: &str, width: Width) -> Option<UnitData> {
    let chain = chain(locale);
    let texts = chain.iter().find_map(|l| {
        let list = UNITS.binary_search_by(|(k, _)| (*k).cmp(l)).ok().map(|i| UNITS[i].1)?;
        list.binary_search_by(|(k, _)| (*k).cmp(unit)).ok().map(|i| &list[i].1)
    })?;
    let mut index = width_index(width);
    if index == 2 && texts[2].is_empty() {
        index = 1;
    }
    let text = texts[index];
    let patterns = plural_map(text);
    if patterns.is_empty() {
        return None;
    }
    let per_unit_pattern = text.split('|').find_map(|item| item.strip_prefix("per=")).map(str::to_string);
    let per = chain.iter().find_map(|l| PER.binary_search_by(|(k, _)| (*k).cmp(l)).ok().map(|i| PER[i].1[width_index(width)]));
    Some(UnitData { patterns, per_unit_pattern, compound_per_pattern: per.unwrap_or("{0}/{1}").to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        let en = numbers("en-US", "latn").unwrap();
        assert_eq!((en.decimal.as_str(), en.group.as_str()), (".", ","));
        assert_eq!(en.compact_short[0], CompactPattern { magnitude: 3, plural: PluralCategory::Other, pattern: "0K".into() });
        let de = numbers("de", "latn").unwrap();
        assert_eq!((de.decimal.as_str(), de.group.as_str()), (",", "."));
        assert_eq!(numbers("en", "arab").unwrap().decimal, "\u{66b}");
        assert!(numbers("tlh", "latn").is_none());
        assert_eq!(currency("en", "JPY").unwrap().digits, 0);
        assert_eq!(currency("en", "USD").unwrap().symbol, "$");
        assert_eq!(currency("en-GB", "USD").unwrap().symbol, "US$");
        assert_eq!(currency("ja", "USD").unwrap().names, vec![(PluralCategory::Other, "米ドル".to_string())]);
        let km = unit("en", "kilometer-per-hour", Width::Short).unwrap();
        assert_eq!(km.patterns, vec![(PluralCategory::Other, "{0} km/h".to_string())]);
        assert_eq!(unit("en", "hour", Width::Long).unwrap().per_unit_pattern.as_deref(), Some("{0} per hour"));
        assert_eq!(unit("en", "kilometer", Width::Narrow).unwrap().patterns[0].1, "{0}km");
    }
}
