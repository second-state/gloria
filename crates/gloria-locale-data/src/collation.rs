//! Collation defaults and tailorings.
//!
//! The engine calculates the root order. This module gives only the default of `ignorePunctuation` and the
//! tailorings that are expansions (the German phonebook order). CLDR JSON has no collation data: the table
//! comes from `scripts/locale_data/collation.py`.

use gloria_js::locale_data::*;

#[cfg_attr(feature = "all-locales", path = "tables/collation.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/collation.rs")]
mod tables;

use tables::COLLATIONS;

/// The collation types of the `co` key that a locale of the table has.
pub fn types() -> Vec<String> {
    let mut all: Vec<String> = COLLATIONS.iter().flat_map(|(_, _, list)| list.iter()).map(|(name, _)| name.to_string()).filter(|n| n != "search" && n != "standard").collect();
    all.sort();
    all.dedup();
    all
}

pub fn collation(locale: &str) -> Option<CollationData> {
    let chain = crate::core::chain(locale);
    let (_, ignore_punctuation, list) = chain.iter().find_map(|name| COLLATIONS.iter().find(|(l, _, _)| l == name))?;
    let tailorings: Vec<CollationTailoring> = list
        .iter()
        .map(|(name, pairs)| CollationTailoring { collation: name.to_string(), expansions: pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() })
        .collect();
    Some(CollationData {
        types: tailorings.iter().map(|t| t.collation.clone()).filter(|n| n != "search" && n != "standard").collect(),
        case_first: None,
        numeric: false,
        ignore_punctuation: *ignore_punctuation,
        tailorings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_and_thai() {
        let de = collation("de-AT").unwrap();
        assert_eq!(de.types, ["phonebk"]);
        assert!(de.tailorings.iter().any(|t| t.collation == "search"));
        assert!(collation("th").unwrap().ignore_punctuation);
        assert!(collation("en").is_none());
        assert_eq!(types(), ["phonebk"]);
    }
}
