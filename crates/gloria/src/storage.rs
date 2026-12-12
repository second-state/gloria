//! The data of `localStorage` and `sessionStorage`: one list of items for each origin. HTML Standard, section 12.2.
//!
//! The page owns the data. A host saves the data of `localStorage` with `Page::storage` and gives it back with
//! `Page::set_storage`, as it does for the cookie jar.

use std::collections::BTreeMap;

/// The largest size of the items of one origin: the sum of the lengths of the keys and of the values, in UTF-16
/// code units.
pub const STORAGE_QUOTA: usize = 5 * 1024 * 1024;

/// The items of each origin, in the order in which a script added them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebStorage {
    areas: BTreeMap<String, Vec<(String, String)>>,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

impl WebStorage {
    pub fn new() -> WebStorage {
        WebStorage::default()
    }

    /// The origins that have items, and their items. An origin is the text `scheme://host:port`.
    pub fn areas(&self) -> impl Iterator<Item = (&str, &[(String, String)])> {
        self.areas.iter().map(|(origin, items)| (origin.as_str(), items.as_slice()))
    }

    /// Removes the areas of the documents with an opaque origin (the keys `null#...` of `js::state`).
    pub(crate) fn drop_opaque(&mut self) {
        self.areas.retain(|origin, _| !origin.starts_with("null#"));
    }

    /// The items of one origin.
    pub fn items(&self, origin: &str) -> &[(String, String)] {
        self.areas.get(origin).map_or(&[], |items| items.as_slice())
    }

    /// Replaces the items of one origin. An empty list removes the origin.
    pub fn set_items(&mut self, origin: &str, items: Vec<(String, String)>) {
        if items.is_empty() {
            self.areas.remove(origin);
        } else {
            self.areas.insert(origin.to_string(), items);
        }
    }

    pub fn get(&self, origin: &str, key: &str) -> Option<&str> {
        self.items(origin).iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Sets an item. The result is false if the items of the origin would be larger than the quota: nothing changes.
    pub fn set(&mut self, origin: &str, key: &str, value: &str) -> bool {
        let used: usize = self.items(origin).iter().filter(|(k, _)| k != key).map(|(k, v)| units(k) + units(v)).sum();
        if used + units(key) + units(value) > STORAGE_QUOTA {
            return false;
        }
        let items = self.areas.entry(origin.to_string()).or_default();
        match items.iter_mut().find(|(k, _)| k == key) {
            Some(item) => item.1 = value.to_string(),
            None => items.push((key.to_string(), value.to_string())),
        }
        true
    }

    pub fn remove(&mut self, origin: &str, key: &str) {
        if let Some(items) = self.areas.get_mut(origin) {
            items.retain(|(k, _)| k != key);
            if items.is_empty() {
                self.areas.remove(origin);
            }
        }
    }

    pub fn clear(&mut self, origin: &str) {
        self.areas.remove(origin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quota_stops_a_large_item() {
        let mut s = WebStorage::new();
        assert!(s.set("http://a.test", "k", "v"));
        let big = "x".repeat(STORAGE_QUOTA);
        assert!(!s.set("http://a.test", "big", &big));
        assert_eq!(s.items("http://a.test"), [("k".to_string(), "v".to_string())]);
        // Another origin has its own quota. A new value for a key replaces the old size.
        assert!(s.set("http://b.test", "k", &big[..STORAGE_QUOTA - 1]));
        assert!(s.set("http://b.test", "k", "small"));
        s.remove("http://a.test", "k");
        assert_eq!(s.areas().count(), 1);
    }
}
