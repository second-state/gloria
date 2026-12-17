//! Cookies: RFC 6265bis (draft-ietf-httpbis-rfc6265bis, "Cookies: HTTP State Management Mechanism").
//!
//! What this file implements:
//!
//! - Section 5.1.1: the cookie-date algorithm ([`parse_cookie_date`]).
//! - Section 5.1.3 and 5.1.4: domain matching, the default path, and path matching
//!   ([`domain_match`], [`default_path`], [`path_match`]).
//! - Section 5.6: the parser of a `Set-Cookie` header value ([`parse_set_cookie`]).
//! - Section 5.7: the storage model, with the replacement rules, the `__Secure-` and `__Host-`
//!   prefixes, the rule that keeps secure cookies, the `SameSite` rules, and the limits
//!   ([`CookieJar::set_from_header`]).
//! - Section 5.8.3: the retrieval algorithm and the `Cookie` header ([`CookieJar::cookie_header`]).
//! - The `document.cookie` getter and setter of the HTML Standard, as the "non-HTTP" API of the
//!   RFC ([`CookieJar::document_cookie`], [`CookieJar::set_document_cookie`]).
//! - A line format that keeps the jar on disk ([`CookieJar::serialize`], [`CookieJar::deserialize`]).
//!   This format is not from a standard.
//!
//! A connection is secure if its URL is trustworthy: `https`, `wss`, or this device (`http://localhost`), as in Chrome.
//! There is no clock in this file. Each function gets `now`, in seconds since 1970-01-01T00:00:00Z.
//! There is no public suffix list in this file. The caller supplies a predicate.
//!
//! Known gaps:
//!
//! - The "Lax-allowing-unsafe" mode (the two-minute exception for `POST`) is not implemented.
//! - Partitioned cookies (CHIPS) and the `Priority` attribute are not implemented.
//! - The length limits count the bytes of the UTF-8 string that the caller gives, not the
//!   octets of the header on the wire.
//! - Times have a resolution of one second. Cookies with the same creation time keep the
//!   order in which the jar stored them.

use super::url::{percent_decode, Host, Url};

/// The longest lifetime of a cookie: 400 days (section 5.5).
pub const MAX_COOKIE_AGE_SECONDS: i64 = 400 * 24 * 60 * 60;
/// The largest sum of the lengths of the name and the value (section 5.6).
pub const MAX_NAME_VALUE_LENGTH: usize = 4096;
/// The largest length of an attribute value (section 5.6).
pub const MAX_ATTRIBUTE_VALUE_LENGTH: usize = 1024;

/// The value of the `SameSite` attribute. `Default` means that the attribute is absent or unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    None,
    Lax,
    Strict,
    Default,
}

/// The result of the `Set-Cookie` parser: the name, the value, and the attributes.
/// For each attribute, the last occurrence wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSetCookie {
    pub name: String,
    pub value: String,
    /// The `Expires` attribute, in seconds since the Unix epoch.
    pub expires: Option<i64>,
    /// The `Max-Age` attribute, in seconds.
    pub max_age: Option<i64>,
    /// The `Domain` attribute, in lowercase, without one leading dot. It can be empty.
    pub domain: Option<String>,
    /// The `Path` attribute. `None` means the default path.
    pub path: Option<String>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
}

fn trim_wsp(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t')
}

fn has_forbidden_control(s: &str) -> bool {
    s.bytes().any(|b| b <= 0x08 || (0x0A..=0x1F).contains(&b) || b == 0x7F)
}

/// Parses a `Set-Cookie` header value (section 5.6).
/// The result is `None` if the user agent must ignore the header.
pub fn parse_set_cookie(header: &str) -> Option<ParsedSetCookie> {
    if has_forbidden_control(header) {
        return None;
    }
    let (name_value, mut unparsed) = match header.find(';') {
        Some(pos) => (&header[..pos], &header[pos..]),
        None => (header, ""),
    };
    let (name, value) = match name_value.find('=') {
        Some(pos) => (&name_value[..pos], &name_value[pos + 1..]),
        None => ("", name_value),
    };
    let (name, value) = (trim_wsp(name), trim_wsp(value));
    if name.len() + value.len() > MAX_NAME_VALUE_LENGTH {
        return None;
    }
    let mut cookie = ParsedSetCookie {
        name: name.to_string(),
        value: value.to_string(),
        expires: None,
        max_age: None,
        domain: None,
        path: None,
        secure: false,
        http_only: false,
        same_site: SameSite::Default,
    };
    while !unparsed.is_empty() {
        unparsed = &unparsed[1..];
        let av = match unparsed.find(';') {
            Some(pos) => {
                let av = &unparsed[..pos];
                unparsed = &unparsed[pos..];
                av
            }
            None => std::mem::take(&mut unparsed),
        };
        let (attr_name, attr_value) = match av.find('=') {
            Some(pos) => (&av[..pos], &av[pos + 1..]),
            None => (av, ""),
        };
        let (attr_name, attr_value) = (trim_wsp(attr_name), trim_wsp(attr_value));
        if attr_value.len() > MAX_ATTRIBUTE_VALUE_LENGTH {
            continue;
        }
        match attr_name.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(time) = parse_cookie_date(attr_value) {
                    cookie.expires = Some(time);
                }
            }
            "max-age" => {
                if let Some(delta) = parse_max_age(attr_value) {
                    cookie.max_age = Some(delta);
                }
            }
            "domain" => {
                let domain = attr_value.strip_prefix('.').unwrap_or(attr_value);
                cookie.domain = Some(domain.to_ascii_lowercase());
            }
            "path" => {
                cookie.path = if attr_value.starts_with('/') { Some(attr_value.to_string()) } else { None };
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => {
                cookie.same_site = if attr_value.eq_ignore_ascii_case("none") {
                    SameSite::None
                } else if attr_value.eq_ignore_ascii_case("strict") {
                    SameSite::Strict
                } else if attr_value.eq_ignore_ascii_case("lax") {
                    SameSite::Lax
                } else {
                    SameSite::Default
                };
            }
            _ => {}
        }
    }
    Some(cookie)
}

/// Parses the value of `Max-Age`: an optional `-` and digits. A large number saturates.
fn parse_max_age(value: &str) -> Option<i64> {
    let (negative, digits) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    if value.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut n: i64 = 0;
    for b in digits.bytes() {
        n = n.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    Some(if negative { -n } else { n })
}

/// Reads one to `max` digits at the start of `s`. Gives the number and the remainder.
fn leading_digits(s: &[u8], min: usize, max: usize) -> Option<(u32, &[u8])> {
    let count = s.iter().take(max).take_while(|b| b.is_ascii_digit()).count();
    if count < min {
        return None;
    }
    let value = s[..count].iter().fold(0u32, |acc, b| acc * 10 + u32::from(b - b'0'));
    Some((value, &s[count..]))
}

fn not_followed_by_digit(rest: &[u8]) -> bool {
    rest.first().is_none_or(|b| !b.is_ascii_digit())
}

fn parse_time_token(token: &[u8]) -> Option<(u32, u32, u32)> {
    let (hour, rest) = leading_digits(token, 1, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (minute, rest) = leading_digits(rest, 1, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (second, rest) = leading_digits(rest, 1, 2)?;
    not_followed_by_digit(rest).then_some((hour, minute, second))
}

fn parse_month_token(token: &[u8]) -> Option<u32> {
    const MONTHS: [&[u8; 3]; 12] =
        [b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec"];
    let head = token.get(..3)?;
    MONTHS.iter().position(|m| head.eq_ignore_ascii_case(*m)).map(|i| i as u32 + 1)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// Gives the number of days from 1970-01-01 to the given date of the Gregorian calendar.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The cookie-date algorithm (section 5.1.1). The result is in seconds since the Unix epoch.
pub fn parse_cookie_date(input: &str) -> Option<i64> {
    let is_delimiter = |b: &u8| {
        matches!(*b, 0x09 | 0x20..=0x2F | 0x3B..=0x40 | 0x5B..=0x60 | 0x7B..=0x7E)
    };
    let mut time = None;
    let mut day = None;
    let mut month = None;
    let mut year = None;
    for token in input.as_bytes().split(is_delimiter).filter(|t| !t.is_empty()) {
        if time.is_none() {
            if let Some(t) = parse_time_token(token) {
                time = Some(t);
                continue;
            }
        }
        if day.is_none() {
            if let Some((d, rest)) = leading_digits(token, 1, 2) {
                if not_followed_by_digit(rest) {
                    day = Some(d);
                    continue;
                }
            }
        }
        if month.is_none() {
            if let Some(m) = parse_month_token(token) {
                month = Some(m);
                continue;
            }
        }
        if year.is_none() {
            if let Some((y, rest)) = leading_digits(token, 2, 4) {
                if not_followed_by_digit(rest) {
                    year = Some(i64::from(y));
                }
            }
        }
    }
    let ((hour, minute, second), day, month, mut year) = (time?, day?, month?, year?);
    if (70..=99).contains(&year) {
        year += 1900;
    } else if (0..=69).contains(&year) {
        year += 2000;
    }
    if day < 1 || day > days_in_month(year, month) || year < 1601 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))
}

fn is_ip_host(host: &str) -> bool {
    matches!(Host::parse(host, false), Ok(h) if h.is_ip_address())
}

/// Domain matching (section 5.1.3). `host` is a canonical host. `domain` is a cookie domain.
pub fn domain_match(host: &str, domain: &str) -> bool {
    if host == domain {
        return true;
    }
    match host.strip_suffix(domain) {
        Some(prefix) => !domain.is_empty() && prefix.ends_with('.') && !is_ip_host(host),
        None => false,
    }
}

/// The default path of a request path (section 5.1.4).
pub fn default_path(uri_path: &str) -> String {
    if !uri_path.starts_with('/') {
        return "/".to_string();
    }
    match uri_path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(pos) => uri_path[..pos].to_string(),
    }
}

/// Path matching (section 5.1.4).
pub fn path_match(request_path: &str, cookie_path: &str) -> bool {
    if request_path == cookie_path {
        return true;
    }
    match request_path.strip_prefix(cookie_path) {
        Some(rest) => cookie_path.ends_with('/') || rest.starts_with('/'),
        None => false,
    }
}

/// A cookie in the jar (section 5.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// The expiry time. `None` is a session cookie (the persistent flag is false).
    pub expiry: Option<i64>,
    pub creation_time: i64,
    pub last_access_time: i64,
}

impl Cookie {
    /// Tells whether the cookie is expired at `now`.
    pub fn is_expired(&self, now: i64) -> bool {
        self.expiry.is_some_and(|expiry| expiry <= now)
    }

    /// Tells whether the cookie stays after the end of the session.
    pub fn is_persistent(&self) -> bool {
        self.expiry.is_some()
    }
}

/// The properties of a request that the `SameSite` rules need. The caller computes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestContext<'a> {
    /// The request is a "same-site" request (section 5.2).
    pub same_site: bool,
    /// The request navigates a top-level browsing context.
    pub top_level_navigation: bool,
    /// The method of the request.
    pub method: &'a str,
}

impl RequestContext<'static> {
    /// A same-site `GET` request that is not a navigation.
    pub const SAME_SITE: RequestContext<'static> =
        RequestContext { same_site: true, top_level_navigation: false, method: "GET" };
}

fn is_secure_scheme(url: &Url) -> bool {
    crate::policy::potentially_trustworthy(url)
}

fn is_safe_method(method: &str) -> bool {
    ["GET", "HEAD", "OPTIONS", "TRACE"].iter().any(|m| method.eq_ignore_ascii_case(m))
}

fn request_path(url: &Url) -> String {
    if url.has_opaque_path() {
        "/".to_string()
    } else {
        url.pathname()
    }
}

fn has_prefix(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// A cookie store (section 5.5 to 5.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
    max_per_domain: usize,
    max_total: usize,
}

impl Default for CookieJar {
    fn default() -> Self {
        CookieJar::new()
    }
}

impl CookieJar {
    /// The default limit of cookies for one domain.
    pub const DEFAULT_MAX_PER_DOMAIN: usize = 180;
    /// The default limit of cookies in the jar.
    pub const DEFAULT_MAX_TOTAL: usize = 3000;

    /// Makes an empty jar with the default limits.
    pub fn new() -> CookieJar {
        CookieJar::with_limits(CookieJar::DEFAULT_MAX_PER_DOMAIN, CookieJar::DEFAULT_MAX_TOTAL)
    }

    /// Makes an empty jar with the given limits. The RFC recommends at least 50 and 3000.
    pub fn with_limits(max_per_domain: usize, max_total: usize) -> CookieJar {
        CookieJar { cookies: Vec::new(), max_per_domain, max_total }
    }

    /// The cookies of the jar, in the order in which the jar stored them.
    pub fn cookies(&self) -> &[Cookie] {
        &self.cookies
    }

    /// Removes all cookies.
    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    /// Removes the session cookies (the cookies that are not persistent). Call this at the end
    /// of a session.
    pub fn remove_session_cookies(&mut self) {
        self.cookies.retain(Cookie::is_persistent);
    }

    /// Removes the cookies that are expired at `now`.
    pub fn remove_expired(&mut self, now: i64) {
        self.cookies.retain(|c| !c.is_expired(now));
    }

    /// Processes a `Set-Cookie` header value of a response to a request for `url` (section 5.7).
    /// The result tells whether the jar stored the cookie.
    ///
    /// `is_public_suffix` gets a `Domain` attribute value in lowercase.
    pub fn set_from_header(
        &mut self,
        header: &str,
        url: &Url,
        context: &RequestContext<'_>,
        now: i64,
        is_public_suffix: &dyn Fn(&str) -> bool,
    ) -> bool {
        let same_site_allowed = context.same_site || context.top_level_navigation;
        match parse_set_cookie(header) {
            Some(parsed) => self.store(parsed, url, true, same_site_allowed, now, is_public_suffix),
            None => false,
        }
    }

    /// The `document.cookie` setter. `same_site` tells whether the document is same-site with
    /// its top-level document. The result tells whether the jar stored the cookie.
    pub fn set_document_cookie(
        &mut self,
        value: &str,
        url: &Url,
        same_site: bool,
        now: i64,
        is_public_suffix: &dyn Fn(&str) -> bool,
    ) -> bool {
        match parse_set_cookie(value) {
            Some(parsed) => self.store(parsed, url, false, same_site, now, is_public_suffix),
            None => false,
        }
    }

    /// The storage model (section 5.7). `from_http` is false for the "non-HTTP" API.
    /// `same_site_allowed` is the result of the context check for a cookie whose `SameSite`
    /// value is not `None`.
    pub fn store(
        &mut self,
        parsed: ParsedSetCookie,
        url: &Url,
        from_http: bool,
        same_site_allowed: bool,
        now: i64,
        is_public_suffix: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.try_store(parsed, url, from_http, same_site_allowed, now, is_public_suffix) == Some(true)
    }

    /// The same as `store`. The result is `None` if the rules refuse the cookie, and `false` if the jar does not keep it:
    /// it is expired (a deletion), or a limit removed it.
    pub(crate) fn try_store(
        &mut self,
        parsed: ParsedSetCookie,
        url: &Url,
        from_http: bool,
        same_site_allowed: bool,
        now: i64,
        is_public_suffix: &dyn Fn(&str) -> bool,
    ) -> Option<bool> {
        let ParsedSetCookie { name, value, expires, max_age, domain, path, secure, http_only, same_site } = parsed;
        if name.is_empty() && value.is_empty() {
            return None;
        }
        if has_forbidden_control(&name) || has_forbidden_control(&value) {
            return None;
        }
        if name.len() + value.len() > MAX_NAME_VALUE_LENGTH {
            return None;
        }
        let latest = now.saturating_add(MAX_COOKIE_AGE_SECONDS);
        let expiry = match (max_age, expires) {
            (Some(delta), _) if delta <= 0 => Some(i64::MIN),
            (Some(delta), _) => Some(now.saturating_add(delta.min(MAX_COOKIE_AGE_SECONDS))),
            (None, Some(time)) => Some(time.min(latest)),
            (None, None) => None,
        };
        let request_host = url.hostname();
        let mut domain_attribute = domain.unwrap_or_default();
        if !domain_attribute.is_ascii() {
            return None;
        }
        if !domain_attribute.is_empty() && is_public_suffix(&domain_attribute) {
            if domain_attribute == request_host {
                domain_attribute.clear();
            } else {
                return None;
            }
        }
        let (host_only, domain) = if domain_attribute.is_empty() {
            (true, request_host)
        } else {
            if !domain_match(&request_host, &domain_attribute) {
                return None;
            }
            (false, domain_attribute)
        };
        let path_attribute_is_root = path.as_deref() == Some("/");
        let path = path.unwrap_or_else(|| default_path(&request_path(url)));
        let secure_scheme = is_secure_scheme(url);
        if secure && !secure_scheme {
            return None;
        }
        if http_only && !from_http {
            return None;
        }
        if !secure && !secure_scheme {
            let overlays_secure_cookie = self.cookies.iter().any(|c| {
                c.name == name
                    && c.secure
                    && !c.is_expired(now)
                    && (domain_match(&c.domain, &domain) || domain_match(&domain, &c.domain))
                    && path_match(&path, &c.path)
            });
            if overlays_secure_cookie {
                return None;
            }
        }
        if same_site != SameSite::None && !same_site_allowed {
            return None;
        }
        if same_site == SameSite::None && !secure {
            return None;
        }
        if has_prefix(&name, "__Secure-") && !secure {
            return None;
        }
        if has_prefix(&name, "__Host-") && !(secure && host_only && path_attribute_is_root) {
            return None;
        }
        if name.is_empty() && (has_prefix(&value, "__Secure-") || has_prefix(&value, "__Host-")) {
            return None;
        }
        let mut cookie = Cookie {
            name,
            value,
            domain,
            host_only,
            path,
            secure,
            http_only,
            same_site,
            expiry,
            creation_time: now,
            last_access_time: now,
        };
        let old = self.cookies.iter().position(|c| {
            c.name == cookie.name && c.domain == cookie.domain && c.host_only == cookie.host_only && c.path == cookie.path
        });
        match old {
            Some(index) => {
                if !from_http && self.cookies[index].http_only {
                    return None;
                }
                cookie.creation_time = self.cookies[index].creation_time;
                self.cookies[index] = cookie.clone();
            }
            None => self.cookies.push(cookie.clone()),
        }
        self.remove_expired(now);
        self.evict(&cookie.domain);
        Some(self.cookies.contains(&cookie))
    }

    /// Removes cookies until the jar obeys its limits (section 5.7, the last steps).
    /// The jar removes the cookie with the earliest last-access time first. For the limit of
    /// one domain, it removes cookies that are not secure before secure cookies.
    fn evict(&mut self, domain: &str) {
        loop {
            let in_domain = self.cookies.iter().filter(|c| c.domain == domain).count();
            if in_domain <= self.max_per_domain {
                break;
            }
            let victim = self
                .cookies
                .iter()
                .enumerate()
                .filter(|(_, c)| c.domain == domain)
                .min_by_key(|(_, c)| (c.secure, c.last_access_time))
                .map(|(i, _)| i);
            match victim {
                Some(index) => self.cookies.remove(index),
                None => break,
            };
        }
        while self.cookies.len() > self.max_total {
            let victim = self.cookies.iter().enumerate().min_by_key(|(_, c)| c.last_access_time).map(|(i, _)| i);
            match victim {
                Some(index) => self.cookies.remove(index),
                None => break,
            };
        }
    }

    /// The retrieval algorithm (section 5.8.3). It gives the indexes of the cookies in the
    /// order of the `Cookie` header, and it sets their last-access time.
    fn retrieve(&mut self, url: &Url, http: bool, context: &RequestContext<'_>, now: i64) -> Vec<usize> {
        let host = url.hostname();
        let path = request_path(url);
        let secure_scheme = is_secure_scheme(url);
        let lax_allowed = http && context.top_level_navigation && is_safe_method(context.method);
        let mut list: Vec<usize> = (0..self.cookies.len())
            .filter(|&i| {
                let c = &self.cookies[i];
                let domain_ok = if c.host_only { host == c.domain } else { domain_match(&host, &c.domain) };
                let same_site_ok = context.same_site
                    || match c.same_site {
                        SameSite::None => true,
                        SameSite::Lax | SameSite::Default => lax_allowed,
                        SameSite::Strict => false,
                    };
                domain_ok
                    && path_match(&path, &c.path)
                    && (!c.secure || secure_scheme)
                    && (!c.http_only || http)
                    && same_site_ok
                    && !c.is_expired(now)
            })
            .collect();
        // The sort is stable. Thus cookies with equal keys keep the order of the jar.
        list.sort_by(|&a, &b| {
            let (a, b) = (&self.cookies[a], &self.cookies[b]);
            b.path.len().cmp(&a.path.len()).then(a.creation_time.cmp(&b.creation_time))
        });
        for &i in &list {
            self.cookies[i].last_access_time = now;
        }
        list
    }

    fn cookie_string(&self, list: &[usize]) -> String {
        let mut out = String::new();
        for (n, &i) in list.iter().enumerate() {
            let c = &self.cookies[i];
            if n > 0 {
                out.push_str("; ");
            }
            if !c.name.is_empty() {
                out.push_str(&c.name);
                out.push('=');
            }
            out.push_str(&c.value);
        }
        out
    }

    /// Builds the value of the `Cookie` request header for `url`. The result is `None` if no
    /// cookie matches.
    pub fn cookie_header(&mut self, url: &Url, context: &RequestContext<'_>, now: i64) -> Option<String> {
        let list = self.retrieve(url, true, context, now);
        if list.is_empty() {
            None
        } else {
            Some(self.cookie_string(&list))
        }
    }

    /// The `document.cookie` getter: the cookies for `url` without the `HttpOnly` cookies.
    /// `same_site` tells whether the document is same-site with its top-level document.
    pub fn document_cookie(&mut self, url: &Url, same_site: bool, now: i64) -> String {
        let context = RequestContext { same_site, top_level_navigation: false, method: "GET" };
        let list = self.retrieve(url, false, &context, now);
        self.cookie_string(&list)
    }

    /// The cookies for `url` that a script can see, in the order of `document_cookie`.
    pub(crate) fn script_cookies(&mut self, url: &Url, same_site: bool, now: i64) -> Vec<Cookie> {
        let context = RequestContext { same_site, top_level_navigation: false, method: "GET" };
        self.retrieve(url, false, &context, now).into_iter().map(|i| self.cookies[i].clone()).collect()
    }

    /// Writes the jar as text: one header line, then one line for each cookie.
    /// If `include_session` is false, the result has only the persistent cookies.
    ///
    /// The fields of a line have a tab between them: domain, host-only flag, path, secure flag,
    /// http-only flag, SameSite, expiry time (or `-`), creation time, last-access time, name,
    /// value. The text fields have `%`, tab, CR, and LF as percent escapes.
    pub fn serialize(&self, include_session: bool) -> String {
        let escape = |s: &str| s.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D");
        let flag = |b: bool| if b { "1" } else { "0" };
        let mut out = String::from("# gloria cookie jar 1\n");
        for c in self.cookies.iter().filter(|c| include_session || c.is_persistent()) {
            let same_site = match c.same_site {
                SameSite::None => "none",
                SameSite::Lax => "lax",
                SameSite::Strict => "strict",
                SameSite::Default => "default",
            };
            let expiry = c.expiry.map_or_else(|| "-".to_string(), |e| e.to_string());
            let fields = [
                escape(&c.domain),
                flag(c.host_only).to_string(),
                escape(&c.path),
                flag(c.secure).to_string(),
                flag(c.http_only).to_string(),
                same_site.to_string(),
                expiry,
                c.creation_time.to_string(),
                c.last_access_time.to_string(),
                escape(&c.name),
                escape(&c.value),
            ];
            out.push_str(&fields.join("\t"));
            out.push('\n');
        }
        out
    }

    /// Reads the text that [`CookieJar::serialize`] wrote. The jar has the default limits.
    /// The function ignores a line that it cannot read.
    pub fn deserialize(text: &str) -> CookieJar {
        let mut jar = CookieJar::new();
        jar.cookies = text.lines().filter_map(parse_jar_line).collect();
        jar
    }
}

fn parse_jar_line(line: &str) -> Option<Cookie> {
    if line.starts_with('#') {
        return None;
    }
    let fields: Vec<&str> = line.split('\t').collect();
    let [domain, host_only, path, secure, http_only, same_site, expiry, creation, access, name, value] = fields[..]
    else {
        return None;
    };
    let unescape = |s: &str| String::from_utf8(percent_decode(s.as_bytes())).ok();
    let flag = |s: &str| match s {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    Some(Cookie {
        name: unescape(name)?,
        value: unescape(value)?,
        domain: unescape(domain)?,
        host_only: flag(host_only)?,
        path: unescape(path)?,
        secure: flag(secure)?,
        http_only: flag(http_only)?,
        same_site: match same_site {
            "none" => SameSite::None,
            "lax" => SameSite::Lax,
            "strict" => SameSite::Strict,
            "default" => SameSite::Default,
            _ => return None,
        },
        expiry: if expiry == "-" { None } else { Some(expiry.parse().ok()?) },
        creation_time: creation.parse().ok()?,
        last_access_time: access.parse().ok()?,
    })
}
