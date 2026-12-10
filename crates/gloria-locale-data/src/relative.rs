//! Relative time patterns.

use gloria_js::locale_data::*;

#[cfg_attr(feature = "all-locales", path = "tables/relative.rs")]
#[cfg_attr(not(feature = "all-locales"), path = "tables_en_zh/relative.rs")]
mod tables;

use tables::RELATIVE_TIME;

/// Split a list of the table: the entries are separated by `|`, and an entry is `key=text`.
fn entries(list: &str) -> impl Iterator<Item = (&str, &str)> {
    list.split('|').filter_map(|entry| entry.split_once('='))
}

fn plural(list: &str) -> Vec<(PluralCategory, String)> {
    entries(list).filter_map(|(key, text)| Some((PluralCategory::from_name(key)?, text.to_string()))).collect()
}

pub fn relative_time(locale: &str, unit: &str, width: Width) -> Option<RelativeTimeData> {
    for name in crate::core::chain(locale) {
        let key = format!("{name} {unit}-{}", width.name());
        if let Ok(i) = RELATIVE_TIME.binary_search_by(|row| row.0.cmp(key.as_str())) {
            let (_, named, past, future) = RELATIVE_TIME[i];
            return Some(RelativeTimeData {
                named: entries(named).filter_map(|(key, text)| Some((key.parse().ok()?, text.to_string()))).collect(),
                past: plural(past),
                future: plural(future),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let en = relative_time("en-US", "day", Width::Long).unwrap();
        assert!(en.named.contains(&(-1, "yesterday".to_string())));
        assert!(en.past.contains(&(PluralCategory::One, "{0} day ago".to_string())));
        assert!(en.future.contains(&(PluralCategory::Other, "in {0} days".to_string())));
        assert!(relative_time("en-GB", "second", Width::Narrow).is_some());
        assert!(relative_time("tlh", "day", Width::Long).is_none());
        assert!(relative_time("en", "fortnight", Width::Long).is_none());
    }
}
