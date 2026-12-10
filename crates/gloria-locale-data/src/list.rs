//! List patterns.

use gloria_js::locale_data::*;

#[cfg_attr(feature = "all-locales", path = "tables/list.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/list.rs")]
mod tables;

use tables::LIST_PATTERNS;

pub fn list_patterns(locale: &str, kind: ListKind, width: Width) -> Option<ListPatterns> {
    let letter = match kind {
        ListKind::Conjunction => "c",
        ListKind::Disjunction => "d",
        ListKind::Unit => "u",
    };
    for name in crate::core::chain(locale) {
        let key = format!("{name} {letter}-{}", width.name());
        if let Ok(i) = LIST_PATTERNS.binary_search_by(|row| row.0.cmp(key.as_str())) {
            let (_, start, middle, end, pair) = LIST_PATTERNS[i];
            return Some(ListPatterns { start: start.into(), middle: middle.into(), end: end.into(), pair: pair.into() });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let en = list_patterns("en-US", ListKind::Conjunction, Width::Long).unwrap();
        assert_eq!((en.end.as_str(), en.pair.as_str()), ("{0}, and {1}", "{0} and {1}"));
        let gb = list_patterns("en-GB", ListKind::Conjunction, Width::Long).unwrap();
        assert_eq!(gb.end, "{0} and {1}");
        assert!(list_patterns("tlh", ListKind::Unit, Width::Narrow).is_none());
    }
}
