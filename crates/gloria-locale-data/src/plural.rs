//! Plural rules.

use gloria_js::locale_data::*;

use crate::core::chain;

#[cfg_attr(feature = "all-locales", path = "tables/plural.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/plural.rs")]
mod tables;

use tables::PLURALS;

fn rules(text: &str) -> Vec<(PluralCategory, String)> {
    text.split('|').filter_map(|item| item.split_once('=')).filter_map(|(k, v)| Some((PluralCategory::from_name(k)?, v.to_string()))).collect()
}

pub fn plural_rules(locale: &str) -> Option<PluralData> {
    let (_, cardinal, ordinal, ranges) = chain(locale).iter().find_map(|l| PLURALS.binary_search_by(|(k, _, _, _)| (*k).cmp(l)).ok().map(|i| PLURALS[i]))?;
    let ranges = ranges
        .split(',')
        .filter_map(|item| {
            let mut parts = item.split(' ').map(PluralCategory::from_name);
            Some((parts.next()??, parts.next()??, parts.next()??))
        })
        .collect();
    Some(PluralData { cardinal: rules(cardinal), ordinal: rules(ordinal), ranges })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        let en = plural_rules("en-GB").unwrap();
        assert_eq!(en.cardinal, vec![(PluralCategory::One, "i = 1 and v = 0".to_string())]);
        assert_eq!(en.ordinal.len(), 3);
        assert!(en.ranges.contains(&(PluralCategory::One, PluralCategory::Other, PluralCategory::Other)));
        assert!(plural_rules("ja").unwrap().cardinal.is_empty());
        assert!(plural_rules("tlh").is_none());
    }
}
