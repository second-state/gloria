//! The collation data: the root collation of CLDR and the tailorings of the locales.
//!
//! CLDR JSON has no collation data. `scripts/locale_data/collation.py` compiles the files of `common/uca` and
//! `common/collation` of unicode-org/cldr into the tables that the engine reads.
//! The small set of tables has the default order of `en` and `zh` (pinyin), and it has no `stroke`, `zhuyin`, and `emoji`.

use gloria_js::locale_data::*;

#[cfg_attr(feature = "all-locales", path = "tables/collation.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/collation.rs")]
mod tables;

use tables::{COLLATIONS, SHARED};

pub use tables::ROOT;

/// A collation type and its changes to the root order. `None` is the root order.
type Row = (&'static str, Option<&'static CollationTable>);

/// The collation types of a locale, with `standard` and `search`.
fn rows(locale: &str) -> impl Iterator<Item = &'static Row> {
    let own = crate::core::chain(locale).iter().find_map(|name| COLLATIONS.iter().find(|(l, _)| l == name));
    own.map_or(&[][..], |(_, list)| *list).iter().chain(SHARED)
}

/// The names for the `co` key: the first is not special, and each name is there one time.
fn names(rows: impl Iterator<Item = &'static Row>) -> Vec<String> {
    let mut all: Vec<String> = rows.map(|(name, _)| name.to_string()).filter(|n| n != "search" && n != "standard").collect();
    all.sort();
    all.dedup();
    all
}

/// The collation types of all locales.
pub fn all_types() -> Vec<String> {
    names(COLLATIONS.iter().flat_map(|(_, list)| list.iter()).chain(SHARED))
}

/// The collation types of a locale.
pub fn types(locale: &str) -> Vec<String> {
    names(rows(locale))
}

/// The tailoring of one type. `None` is the root order.
pub fn table(locale: &str, collation: &str) -> Option<&'static CollationTable> {
    rows(locale).find(|(name, _)| *name == collation).and_then(|(_, table)| *table)
}

#[cfg(all(test, feature = "all-locales"))]
mod tests {
    use super::*;

    #[test]
    fn the_types_of_a_locale() {
        assert_eq!(types("de-AT"), ["emoji", "eor", "phonebk"]);
        assert_eq!(types("en"), ["emoji", "eor"]);
        assert!(table("th", "standard").unwrap().shifted);
        assert!(table("en", "standard").is_none());
        assert!(table("en", "search").is_some());
        // The two names of the default order of `zh` are one table.
        assert!(std::ptr::eq(table("zh", "standard").unwrap(), table("zh", "pinyin").unwrap()));
        assert!(std::ptr::eq(table("zh-Hant-HK", "standard").unwrap(), table("zh", "stroke").unwrap()));
        assert!(all_types().iter().any(|t| t == "zhuyin"));
    }
}
