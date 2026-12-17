//! The CORS-preflight cache (Fetch Standard, section 4.9; docs/browser-design.md, section 9, "The CORS-preflight
//! cache").
//!
//! A page has one cache: its documents, its frames, and its workers share it (`Core::preflights`). Only Rust adds
//! an entry: the page checks the response of a preflight that it sent (`Core::fetch_event`), and it adds the methods
//! and the header names that the response permits. The key of an entry comes from `Core` when the preflight starts:
//! the partition of the HTTP cache (the origin of the top document), the origin of the document, the URL, and the
//! credentials mode. Thus a script of one origin cannot make a request of another origin skip its preflight. The
//! bindings only ask if the cache permits a request (`$.preflightCached`), and they clear the entries of a URL after
//! a network error (`$.preflightClear`), as the standard says.

use crate::keepalive::find_header;
use crate::net::http;

/// The largest number of entries. A new entry removes the oldest one.
pub(crate) const MAX_ENTRIES: usize = 256;
/// The largest max-age in seconds. Chrome has the same limit: 2 hours.
pub(crate) const MAX_AGE_SECONDS: u64 = 7200;
/// The max-age in seconds without an `Access-Control-Max-Age` header, or with a value that is not valid.
pub(crate) const DEFAULT_MAX_AGE_SECONDS: u64 = 5;
/// The page keeps no entry for a longer URL, and no entry for a longer method or header name.
const MAX_URL_BYTES: usize = 2048;
const MAX_NAME_BYTES: usize = 256;

/// The key of an entry. `origin` is the serialized origin of a document: never `null`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Key {
    pub(crate) partition: Option<String>,
    pub(crate) origin: String,
    pub(crate) url: String,
}

/// What an entry permits. `*` is the wildcard.
#[derive(PartialEq, Eq, Debug)]
enum Item {
    Method(String),
    Header(String),
}

struct Entry {
    key: Key,
    credentials: bool,
    item: Item,
    /// The time of the Clock in milliseconds at which the entry goes away.
    expires: f64,
}

/// What the response of a preflight permits.
pub(crate) struct Allowed {
    methods: Vec<String>,
    names: Vec<String>,
    max_age: u64,
}

#[derive(Default)]
pub(crate) struct PreflightCache {
    entries: Vec<Entry>,
}

impl PreflightCache {
    /// True if the entries permit a request without a preflight (Fetch Standard, "HTTP fetch"): an entry for the
    /// method (or a CORS-safelisted method), and an entry for each CORS-unsafe header name.
    pub(crate) fn covers(&mut self, key: &Key, include: bool, method: &str, names: &[String], now: f64) -> bool {
        self.entries.retain(|e| e.expires > now);
        let matches = |e: &Entry| e.key == *key && (e.credentials || !include);
        let method_ok = http::is_cors_safelisted_method(method) || self.entries.iter().any(|e| matches(e) && matches!(&e.item, Item::Method(m) if m == method || m == "*"));
        method_ok
            && names.iter().all(|name| {
                self.entries.iter().any(|e| matches(e) && matches!(&e.item, Item::Header(h) if h.eq_ignore_ascii_case(name) || (h == "*" && !name.eq_ignore_ascii_case("authorization"))))
            })
    }

    /// Adds the entries of a preflight response that passed `check` (Fetch Standard, "CORS-preflight fetch").
    /// An entry that is there gets the new max-age. A `*` with credentials is not a wildcard, so it gives no entry.
    pub(crate) fn store(&mut self, key: &Key, include: bool, allowed: &Allowed, now: f64) {
        if key.url.len() > MAX_URL_BYTES {
            return;
        }
        let expires = now + (allowed.max_age * 1000) as f64;
        let methods = allowed.methods.iter().map(|m| Item::Method(m.clone()));
        let names = allowed.names.iter().map(|n| Item::Header(n.to_ascii_lowercase()));
        for item in methods.chain(names) {
            let (Item::Method(name) | Item::Header(name)) = &item;
            if name.len() > MAX_NAME_BYTES || (include && name == "*") {
                continue;
            }
            if let Some(e) = self.entries.iter_mut().find(|e| e.key == *key && e.credentials == include && e.item == item) {
                e.expires = expires;
                continue;
            }
            if allowed.max_age == 0 {
                continue;
            }
            if self.entries.len() >= MAX_ENTRIES {
                self.entries.retain(|e| e.expires > now);
            }
            if self.entries.len() >= MAX_ENTRIES {
                self.entries.remove(0);
            }
            self.entries.push(Entry { key: key.clone(), credentials: include, item, expires });
        }
        self.entries.retain(|e| e.expires > now);
    }

    /// Removes the entries of a key, for both credentials modes (Fetch Standard, "clear cache entries").
    pub(crate) fn clear(&mut self, key: &Key) {
        self.entries.retain(|e| e.key != *key);
    }
}

/// The parts of a list of the CORS headers (`splitList` of `net.js`).
pub(crate) fn split_list(value: Option<String>) -> Vec<String> {
    value.map(|v| v.split(',').map(|p| crate::ascii::trim_http_tab_space(p).to_string()).filter(|p| !p.is_empty()).collect()).unwrap_or_default()
}

/// The CORS check of a response (Fetch Standard, section 4.10; `corsCheck` of `net.js`). `origin` is the serialized
/// origin of the request.
pub(crate) fn cors_ok(headers: &[(String, String)], origin: &str, include: bool) -> bool {
    let Some(allowed) = find_header(headers, "access-control-allow-origin") else { return false };
    if !include && allowed == "*" {
        return true;
    }
    if allowed != origin {
        return false;
    }
    !include || find_header(headers, "access-control-allow-credentials").as_deref() == Some("true")
}

/// The checks of the response of a preflight (Fetch Standard, "CORS-preflight fetch"). `names` are the
/// CORS-unsafe request-header names of the request, in lower case. The result is what the response permits, or
/// `None` if the request must not go.
pub(crate) fn check(status: u16, headers: &[(String, String)], origin: &str, include: bool, method: &str, names: &[String]) -> Option<Allowed> {
    if !cors_ok(headers, origin, include) || !(200..=299).contains(&status) {
        return None;
    }
    let methods = split_list(find_header(headers, "access-control-allow-methods"));
    let allowed: Vec<String> = split_list(find_header(headers, "access-control-allow-headers")).iter().map(|n| n.to_ascii_lowercase()).collect();
    let star = |list: &[String]| list.iter().any(|m| m == "*") && !include;
    if !methods.iter().any(|m| m == method) && !http::is_cors_safelisted_method(method) && !star(&methods) {
        return None;
    }
    if !names.iter().all(|name| allowed.contains(name) || (star(&allowed) && name != "authorization")) {
        return None;
    }
    Some(Allowed { methods, names: allowed, max_age: max_age(headers) })
}

/// The value of `Access-Control-Max-Age` in seconds, at most `MAX_AGE_SECONDS`. A missing header, a list, and a
/// value that is not a delta-seconds value give `DEFAULT_MAX_AGE_SECONDS`.
fn max_age(headers: &[(String, String)]) -> u64 {
    let values = split_list(find_header(headers, "access-control-max-age"));
    match values.as_slice() {
        [one] if one.bytes().all(|b| b.is_ascii_digit()) => one.bytes().fold(0u64, |n, b| n.saturating_mul(10).saturating_add(u64::from(b - b'0'))).min(MAX_AGE_SECONDS),
        _ => DEFAULT_MAX_AGE_SECONDS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_max_age() {
        assert_eq!(max_age(&h(&[])), 5);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", "600")])), 600);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", " 0 ")])), 0);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", "99999999999999999999999")])), MAX_AGE_SECONDS);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", "1.5")])), 5);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", "-1")])), 5);
        assert_eq!(max_age(&h(&[("Access-Control-Max-Age", "1"), ("Access-Control-Max-Age", "2")])), 5);
    }

    #[test]
    fn a_wildcard_with_credentials_gives_no_entry() {
        let key = Key { partition: None, origin: "http://a.test".into(), url: "http://b.test/".into() };
        let mut cache = PreflightCache::default();
        let allowed = Allowed { methods: vec!["*".into()], names: vec!["*".into()], max_age: 600 };
        cache.store(&key, true, &allowed, 0.0);
        assert!(cache.entries.is_empty());
        cache.store(&key, false, &allowed, 0.0);
        assert!(cache.covers(&key, false, "PUT", &["x-a".into()], 1.0));
        assert!(!cache.covers(&key, false, "PUT", &["authorization".into()], 1.0));
        assert!(!cache.covers(&key, true, "PUT", &[], 1.0));
        assert!(!cache.covers(&key, false, "PUT", &[], 600_000.0));
    }
}
