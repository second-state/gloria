//! Tests for `gloria::net::cookie` (RFC 6265bis).

use gloria::net::cookie::*;
use gloria::net::url::Url;

const NOW: i64 = 1_700_000_000;

fn url(s: &str) -> Url {
    Url::parse(s, None).unwrap()
}

fn no_psl(_: &str) -> bool {
    false
}

fn psl(domain: &str) -> bool {
    matches!(domain, "com" | "co.uk" | "uk")
}

const SAME: RequestContext<'static> = RequestContext::SAME_SITE;
const CROSS: RequestContext<'static> = RequestContext { same_site: false, top_level_navigation: false, method: "GET" };
const CROSS_NAV: RequestContext<'static> = RequestContext { same_site: false, top_level_navigation: true, method: "GET" };
const CROSS_NAV_POST: RequestContext<'static> =
    RequestContext { same_site: false, top_level_navigation: true, method: "POST" };

/// Stores a header from a same-site response.
fn set(jar: &mut CookieJar, header: &str, from: &str) -> bool {
    jar.set_from_header(header, &url(from), &SAME, NOW, &no_psl)
}

fn get(jar: &mut CookieJar, for_url: &str) -> String {
    jar.cookie_header(&url(for_url), &SAME, NOW).unwrap_or_default()
}

#[test]
fn set_cookie_parser() {
    let c = parse_set_cookie("SID=31d4d96e407aad42; Path=/; Secure; HttpOnly").unwrap();
    assert_eq!((c.name.as_str(), c.value.as_str()), ("SID", "31d4d96e407aad42"));
    assert_eq!(c.path.as_deref(), Some("/"));
    assert!(c.secure && c.http_only);
    assert_eq!(c.same_site, SameSite::Default);
    assert_eq!((c.expires, c.max_age, c.domain), (None, None, None));

    // (header, name, value)
    let table = [
        ("a=b", "a", "b"),
        ("  a  =  b  ; x", "a", "b"),
        ("a=b=c", "a", "b=c"),
        ("a=", "a", ""),
        ("=b", "", "b"),
        ("b", "", "b"),
        ("a=\"b c\"", "a", "\"b c\""),
        ("a=b\tc", "a", "b\tc"),
        ("", "", ""),
        ("a=b;;;", "a", "b"),
    ];
    for (header, name, value) in table {
        let c = parse_set_cookie(header).unwrap_or_else(|| panic!("header {header:?}"));
        assert_eq!((c.name.as_str(), c.value.as_str()), (name, value), "header {header:?}");
    }
    for header in ["a=b\u{0}", "a=b\nc", "a=b\u{7f}", "a\u{1}=b", "a=b; Path=/\r"] {
        assert_eq!(parse_set_cookie(header), None, "header {header:?}");
    }
    assert!(parse_set_cookie(&format!("a={}", "x".repeat(4095))).is_some());
    assert!(parse_set_cookie(&format!("a={}", "x".repeat(4096))).is_none());
}

#[test]
fn set_cookie_attributes() {
    let c = parse_set_cookie("a=b; DOMAIN=.Example.COM; path=/x; SameSite=LAX; max-age=60").unwrap();
    assert_eq!(c.domain.as_deref(), Some("example.com"));
    assert_eq!(c.path.as_deref(), Some("/x"));
    assert_eq!(c.same_site, SameSite::Lax);
    assert_eq!(c.max_age, Some(60));

    let same_site = [
        ("a=b; SameSite=None", SameSite::None),
        ("a=b; SameSite=strict", SameSite::Strict),
        ("a=b; SameSite=Lax", SameSite::Lax),
        ("a=b; SameSite=foo", SameSite::Default),
        ("a=b; SameSite", SameSite::Default),
        ("a=b; SameSite=Strict; SameSite=bogus", SameSite::Default),
        ("a=b; SameSite=bogus; SameSite=Strict", SameSite::Strict),
    ];
    for (header, expected) in same_site {
        assert_eq!(parse_set_cookie(header).unwrap().same_site, expected, "header {header:?}");
    }
    let max_age = [
        ("a=b; Max-Age=0", Some(0)),
        ("a=b; Max-Age=-5", Some(-5)),
        ("a=b; Max-Age=", None),
        ("a=b; Max-Age=+5", None),
        ("a=b; Max-Age=5x", None),
        ("a=b; Max-Age=1.5", None),
        ("a=b; Max-Age=10; Max-Age=bad", Some(10)),
        ("a=b; Max-Age=10; Max-Age=20", Some(20)),
        ("a=b; Max-Age=99999999999999999999999", Some(i64::MAX)),
    ];
    for (header, expected) in max_age {
        assert_eq!(parse_set_cookie(header).unwrap().max_age, expected, "header {header:?}");
    }
    let path = [
        ("a=b; Path=/a/b", Some("/a/b")),
        ("a=b; Path=", None),
        ("a=b; Path=x", None),
        ("a=b; Path=/a; Path=x", None),
        ("a=b; Path=x; Path=/a", Some("/a")),
    ];
    for (header, expected) in path {
        assert_eq!(parse_set_cookie(header).unwrap().path.as_deref(), expected, "header {header:?}");
    }
    let domain = [
        ("a=b; Domain=example.com", Some("example.com")),
        ("a=b; Domain=..example.com", Some(".example.com")),
        ("a=b; Domain=", Some("")),
        ("a=b; Domain=a.com; Domain=B.com", Some("b.com")),
    ];
    for (header, expected) in domain {
        assert_eq!(parse_set_cookie(header).unwrap().domain.as_deref(), expected, "header {header:?}");
    }
    // An attribute value that is longer than 1024 bytes is ignored. The cookie stays.
    let long = format!("a=b; Path=/{}; Secure", "x".repeat(1024));
    let c = parse_set_cookie(&long).unwrap();
    assert_eq!(c.path, None);
    assert!(c.secure);
    let c = parse_set_cookie("a=b; Expires=Wed, 09 Jun 2021 10:18:14 GMT; expires=garbage").unwrap();
    assert_eq!(c.expires, Some(1_623_233_894));
}

#[test]
fn cookie_dates() {
    let ok = [
        ("Wed, 09 Jun 2021 10:18:14 GMT", 1_623_233_894),
        ("Thu, 01 Jan 1970 00:00:00 GMT", 0),
        ("Sunday, 06-Nov-94 08:49:37 GMT", 784_111_777),
        ("Sun Nov  6 08:49:37 1994", 784_111_777),
        ("06 nov 1994 8:49:37", 784_111_777),
        ("1994 NOVEMBER 6 08:49:37", 784_111_777),
        ("08:49:37 6 Novxyz 1994 junk", 784_111_777),
        ("Tue, 29 Feb 2000 12:00:00 GMT", 951_825_600),
        ("01 Jan 00 00:00:00", 946_684_800),
        ("01 Jan 69 00:00:00", 3_124_224_000),
        ("01 Jan 70 00:00:00", 0),
        ("31 Dec 1969 23:59:59", -1),
        ("1 Jan 1601 0:0:0", -11_644_473_600),
        ("Sat, 15-Apr-17 21:01:22 GMT", 1_492_290_082),
        ("01 Jan 2038 00:00:00x", 2_145_916_800),
    ];
    for (input, expected) in ok {
        assert_eq!(parse_cookie_date(input), Some(expected), "input {input:?}");
    }
    let bad = [
        "",
        "garbage",
        "Wed, 09 Jun 2021",
        "09 Jun 10:18:14",
        "Jun 2021 10:18:14",
        "32 Jun 2021 10:18:14",
        "31 Jun 2021 10:18:14",
        "29 Feb 2021 10:18:14",
        "0 Jun 2021 10:18:14",
        "09 Jun 1600 10:18:14",
        "09 Jun 2021 24:00:00",
        "09 Jun 2021 10:60:00",
        "09 Jun 2021 10:18:60",
        "09 Jun 2021 10:18",
        "09 Jun 2021 10:18:145",
        "09 Foo 2021 10:18:14",
        "09 Jun 20211 10:18:14",
    ];
    for input in bad {
        assert_eq!(parse_cookie_date(input), None, "input {input:?}");
    }
}

#[test]
fn matching_rules() {
    let domain = [
        ("example.com", "example.com", true),
        ("www.example.com", "example.com", true),
        ("a.b.example.com", "example.com", true),
        ("example.com", "www.example.com", false),
        ("badexample.com", "example.com", false),
        ("example.com", "com", true),
        ("127.0.0.1", "127.0.0.1", true),
        ("127.0.0.1", "0.0.1", false),
        ("1.127.0.0.1", "127.0.0.1", true),
        ("[::1]", "[::1]", true),
        ("example.com", "", false),
    ];
    for (host, cookie_domain, expected) in domain {
        assert_eq!(domain_match(host, cookie_domain), expected, "{host} {cookie_domain}");
    }
    let path = [
        ("/", "/", true),
        ("/a", "/", true),
        ("/a/b", "/a", true),
        ("/a/b", "/a/", true),
        ("/a", "/a", true),
        ("/ab", "/a", false),
        ("/a", "/a/", false),
        ("/", "/a", false),
        ("/a/b/c", "/a/b", true),
    ];
    for (request, cookie, expected) in path {
        assert_eq!(path_match(request, cookie), expected, "{request} {cookie}");
    }
    let default = [
        ("", "/"),
        ("x", "/"),
        ("/", "/"),
        ("/a", "/"),
        ("/a/", "/a"),
        ("/a/b", "/a"),
        ("/a/b/", "/a/b"),
        ("/a/b/c.html", "/a/b"),
    ];
    for (input, expected) in default {
        assert_eq!(default_path(input), expected, "input {input:?}");
    }
}

#[test]
fn store_and_retrieve() {
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "a=1", "http://example.com/dir/page"));
    assert!(set(&mut jar, "b=2; Path=/", "http://example.com/dir/page"));
    assert!(set(&mut jar, "c=3; Domain=example.com; Path=/dir/sub", "http://www.example.com/"));
    let c = &jar.cookies()[0];
    assert_eq!((c.domain.as_str(), c.host_only, c.path.as_str()), ("example.com", true, "/dir"));
    assert_eq!((c.expiry, c.creation_time, c.last_access_time), (None, NOW, NOW));
    let c = &jar.cookies()[2];
    assert_eq!((c.domain.as_str(), c.host_only), ("example.com", false));

    // A longer path is first. Then an earlier creation time is first.
    assert_eq!(get(&mut jar, "http://example.com/dir/sub/x"), "c=3; a=1; b=2");
    assert_eq!(get(&mut jar, "http://example.com/dir/x"), "a=1; b=2");
    assert_eq!(get(&mut jar, "http://example.com/other"), "b=2");
    // A host-only cookie does not go to a subdomain.
    assert_eq!(get(&mut jar, "http://www.example.com/dir/sub/"), "c=3");
    assert_eq!(get(&mut jar, "http://example.org/dir/sub/"), "");
    assert_eq!(jar.cookie_header(&url("http://example.org/"), &SAME, NOW), None);
    // The port and the scheme do not isolate cookies.
    assert_eq!(get(&mut jar, "https://example.com:8443/other"), "b=2");

    // A cookie without a name gives only its value.
    assert!(set(&mut jar, "lonely", "http://example.com/"));
    assert_eq!(get(&mut jar, "http://example.com/other"), "b=2; lonely");
    assert!(!set(&mut jar, "", "http://example.com/"));
    assert!(!set(&mut jar, "=", "http://example.com/"));
}

#[test]
fn ordering_uses_creation_time() {
    let mut jar = CookieJar::new();
    let u = url("http://example.com/");
    jar.set_from_header("late=1; Path=/", &u, &SAME, NOW + 10, &no_psl);
    jar.set_from_header("early=1; Path=/", &u, &SAME, NOW, &no_psl);
    jar.set_from_header("deep=1; Path=/a/b", &u, &SAME, NOW + 20, &no_psl);
    assert_eq!(jar.cookie_header(&url("http://example.com/a/b"), &SAME, NOW + 30).unwrap(), "deep=1; early=1; late=1");
    // A replacement keeps the creation time of the old cookie.
    jar.set_from_header("early=2; Path=/", &u, &SAME, NOW + 40, &no_psl);
    assert_eq!(jar.cookie_header(&u, &SAME, NOW + 50).unwrap(), "early=2; late=1");
    let early = jar.cookies().iter().find(|c| c.name == "early").unwrap();
    assert_eq!((early.creation_time, early.last_access_time), (NOW, NOW + 50));
}

#[test]
fn replacement_and_deletion() {
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "a=1", "http://example.com/"));
    assert!(set(&mut jar, "a=2", "http://example.com/"));
    assert_eq!(jar.cookies().len(), 1);
    // A different path or domain makes a different cookie.
    assert!(set(&mut jar, "a=3; Path=/x", "http://example.com/"));
    assert!(set(&mut jar, "a=4; Domain=example.com", "http://example.com/"));
    assert_eq!(jar.cookies().len(), 3);
    assert_eq!(get(&mut jar, "http://example.com/x"), "a=3; a=2; a=4");
    // Max-Age=0 and an old Expires date remove the cookie.
    assert!(!set(&mut jar, "a=; Max-Age=0", "http://example.com/"));
    assert!(!set(&mut jar, "a=; Path=/x; Expires=Thu, 01 Jan 1970 00:00:00 GMT", "http://example.com/"));
    assert_eq!(get(&mut jar, "http://example.com/x"), "a=4");
    jar.clear();
    assert!(jar.cookies().is_empty());
}

#[test]
fn expiry() {
    let mut jar = CookieJar::new();
    set(&mut jar, "session=1", "http://example.com/");
    set(&mut jar, "short=1; Max-Age=60", "http://example.com/");
    set(&mut jar, "date=1; Expires=Wed, 15 Nov 2023 00:00:00 GMT", "http://example.com/");
    set(&mut jar, "both=1; Max-Age=120; Expires=Thu, 01 Jan 1970 00:00:00 GMT", "http://example.com/");
    set(&mut jar, "forever=1; Max-Age=9999999999", "http://example.com/");
    set(&mut jar, "far=1; Expires=Fri, 01 Jan 2100 00:00:00 GMT", "http://example.com/");
    let expiry = |jar: &CookieJar, name: &str| jar.cookies().iter().find(|c| c.name == name).unwrap().expiry;
    assert_eq!(expiry(&jar, "session"), None);
    assert_eq!(expiry(&jar, "short"), Some(NOW + 60));
    assert_eq!(expiry(&jar, "date"), Some(1_700_006_400));
    // Max-Age wins over Expires.
    assert_eq!(expiry(&jar, "both"), Some(NOW + 120));
    // The limit is 400 days.
    assert_eq!(expiry(&jar, "forever"), Some(NOW + MAX_COOKIE_AGE_SECONDS));
    assert_eq!(expiry(&jar, "far"), Some(NOW + MAX_COOKIE_AGE_SECONDS));

    let u = url("http://example.com/");
    assert_eq!(jar.cookie_header(&u, &SAME, NOW + 59).unwrap(), "session=1; short=1; date=1; both=1; forever=1; far=1");
    // An expired cookie does not go out, also before the jar removes it.
    assert_eq!(jar.cookie_header(&u, &SAME, NOW + 60).unwrap(), "session=1; date=1; both=1; forever=1; far=1");
    assert_eq!(jar.cookies().len(), 6);
    jar.remove_expired(NOW + 7000);
    let names: Vec<&str> = jar.cookies().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["session", "forever", "far"]);
    assert!(jar.cookies()[1].is_persistent());
    jar.remove_session_cookies();
    assert_eq!(jar.cookies().len(), 2);
}

#[test]
fn domain_rules() {
    let mut jar = CookieJar::new();
    let from = "http://www.example.com/";
    assert!(set(&mut jar, "a=1; Domain=example.com", from));
    assert!(set(&mut jar, "b=1; Domain=.www.example.com", from));
    assert!(!set(&mut jar, "c=1; Domain=other.com", from));
    assert!(!set(&mut jar, "d=1; Domain=sub.www.example.com", from));
    assert!(!set(&mut jar, "e=1; Domain=\u{e9}.com", from));
    // An empty Domain attribute gives a host-only cookie.
    assert!(set(&mut jar, "f=1; Domain=", from));
    assert!(jar.cookies().iter().find(|c| c.name == "f").unwrap().host_only);

    // A public suffix is not a valid Domain, unless it is the host itself.
    let mut jar = CookieJar::new();
    assert!(!jar.set_from_header("a=1; Domain=com", &url("http://example.com/"), &SAME, NOW, &psl));
    assert!(!jar.set_from_header("a=1; Domain=co.uk", &url("http://a.co.uk/"), &SAME, NOW, &psl));
    assert!(jar.set_from_header("a=1; Domain=a.co.uk", &url("http://a.co.uk/"), &SAME, NOW, &psl));
    assert!(jar.set_from_header("b=1; Domain=com", &url("http://com/"), &SAME, NOW, &psl));
    let b = jar.cookies().iter().find(|c| c.name == "b").unwrap();
    assert_eq!((b.domain.as_str(), b.host_only), ("com", true));
    // Without the predicate, the jar accepts the suffix. The caller must supply the list.
    assert!(jar.set_from_header("c=1; Domain=com", &url("http://example.com/"), &SAME, NOW, &no_psl));

    // An IP address has only host-only cookies or an exact Domain.
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "a=1", "http://192.168.1.1/"));
    assert!(set(&mut jar, "b=1; Domain=192.168.1.1", "http://192.168.1.1/"));
    assert!(!set(&mut jar, "c=1; Domain=168.1.1", "http://192.168.1.1/"));
    assert_eq!(get(&mut jar, "http://192.168.1.1/login"), "a=1; b=1");
    assert_eq!(get(&mut jar, "http://10.192.168.1.1.example/"), "");
}

#[test]
fn secure_rules() {
    let mut jar = CookieJar::new();
    assert!(!set(&mut jar, "a=1; Secure", "http://example.com/"));
    assert!(set(&mut jar, "a=1; Secure", "https://example.com/"));
    assert_eq!(get(&mut jar, "http://example.com/"), "");
    assert_eq!(get(&mut jar, "https://example.com/"), "a=1");
    assert_eq!(get(&mut jar, "wss://example.com/"), "a=1");
    // A response without TLS cannot write over a secure cookie ("leave secure cookies alone").
    assert!(!set(&mut jar, "a=2", "http://example.com/"));
    assert!(!set(&mut jar, "a=2; Domain=example.com", "http://www.example.com/"));
    assert!(!set(&mut jar, "a=2; Path=/deep", "http://example.com/"));
    assert!(set(&mut jar, "other=2", "http://example.com/"));
    assert!(set(&mut jar, "a=2", "http://example.org/"));
    assert!(set(&mut jar, "a=3", "https://example.com/"));
    assert_eq!(get(&mut jar, "https://example.com/"), "a=3; other=2");
    // A secure cookie with a longer path does not block a cookie for a shorter path.
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "a=1; Secure; Path=/deep", "https://example.com/"));
    assert!(set(&mut jar, "a=2; Path=/", "http://example.com/"));
}

#[test]
fn prefixes() {
    let https = "https://example.com/dir/";
    let http = "http://example.com/dir/";
    // (header, request URL, stored)
    let table = [
        ("__Secure-a=1; Secure", https, true),
        ("__Secure-a=1", https, false),
        ("__Secure-a=1; Secure", http, false),
        ("__secure-a=1", https, false),
        ("__Secure-a=1; Secure; Domain=example.com", https, true),
        ("__Host-a=1; Secure; Path=/", https, true),
        ("__Host-a=1; Secure", https, false),
        ("__Host-a=1; Secure; Path=/dir", https, false),
        ("__Host-a=1; Path=/", https, false),
        ("__Host-a=1; Secure; Path=/; Domain=example.com", https, false),
        ("__Host-a=1; Secure; Path=/", http, false),
        ("__HOST-a=1; Path=/", https, false),
        ("=__Secure-a", https, false),
        ("__Host-a", https, false),
        ("x=__Host-a", https, true),
    ];
    for (header, from, stored) in table {
        let mut jar = CookieJar::new();
        assert_eq!(set(&mut jar, header, from), stored, "header {header:?} from {from}");
    }
}

#[test]
fn http_only_and_document_cookie() {
    let mut jar = CookieJar::new();
    let u = url("https://example.com/app/");
    assert!(set(&mut jar, "sid=secret; HttpOnly; Path=/", "https://example.com/app/"));
    assert!(set(&mut jar, "theme=dark; Path=/", "https://example.com/app/"));
    assert_eq!(get(&mut jar, "https://example.com/app/"), "sid=secret; theme=dark");
    assert_eq!(jar.document_cookie(&u, true, NOW), "theme=dark");

    // The setter cannot make an HttpOnly cookie, and it cannot replace one.
    assert!(!jar.set_document_cookie("x=1; HttpOnly", &u, true, NOW, &no_psl));
    assert!(!jar.set_document_cookie("sid=stolen; Path=/", &u, true, NOW, &no_psl));
    assert!(jar.set_document_cookie("lang=en", &u, true, NOW, &no_psl));
    assert!(jar.set_document_cookie("theme=light; Path=/", &u, true, NOW, &no_psl));
    assert_eq!(jar.document_cookie(&u, true, NOW), "lang=en; theme=light");
    assert_eq!(get(&mut jar, "https://example.com/app/"), "lang=en; sid=secret; theme=light");
    // HTTP can replace a cookie that a script made.
    assert!(set(&mut jar, "lang=fr; HttpOnly", "https://example.com/app/"));
    assert_eq!(jar.document_cookie(&u, true, NOW), "theme=light");
    // The setter removes a cookie with Max-Age=0.
    assert!(!jar.set_document_cookie("theme=; Path=/; Max-Age=0", &u, true, NOW, &no_psl));
    assert_eq!(jar.document_cookie(&u, true, NOW), "");

    // A document in a cross-site frame gets and sets only SameSite=None cookies.
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "lax=1", "https://example.com/app/"));
    assert!(set(&mut jar, "none=1; SameSite=None; Secure", "https://example.com/app/"));
    assert_eq!(jar.document_cookie(&u, false, NOW), "none=1");
    assert!(!jar.set_document_cookie("x=1", &u, false, NOW, &no_psl));
    assert!(jar.set_document_cookie("y=1; SameSite=None; Secure", &u, false, NOW, &no_psl));
}

#[test]
fn same_site_rules() {
    let u = url("https://example.com/");
    let mut jar = CookieJar::new();
    assert!(set(&mut jar, "strict=1; SameSite=Strict", "https://example.com/"));
    assert!(set(&mut jar, "lax=1; SameSite=Lax", "https://example.com/"));
    assert!(set(&mut jar, "default=1", "https://example.com/"));
    assert!(set(&mut jar, "none=1; SameSite=None; Secure", "https://example.com/"));
    // SameSite=None needs Secure.
    assert!(!set(&mut jar, "bad=1; SameSite=None", "https://example.com/"));

    let table = [
        (SAME, "strict=1; lax=1; default=1; none=1"),
        (CROSS, "none=1"),
        (CROSS_NAV, "lax=1; default=1; none=1"),
        (CROSS_NAV_POST, "none=1"),
        (RequestContext { same_site: false, top_level_navigation: true, method: "head" }, "lax=1; default=1; none=1"),
        (RequestContext { same_site: true, top_level_navigation: true, method: "POST" }, "strict=1; lax=1; default=1; none=1"),
    ];
    for (context, expected) in table {
        assert_eq!(jar.cookie_header(&u, &context, NOW).unwrap(), expected, "context {context:?}");
    }

    // A cross-site response sets a SameSite cookie only if it is a top-level navigation.
    let table = [
        ("a=1", CROSS, false),
        ("a=1; SameSite=Lax", CROSS, false),
        ("a=1; SameSite=Strict", CROSS, false),
        ("a=1; SameSite=None; Secure", CROSS, true),
        ("a=1", CROSS_NAV, true),
        ("a=1; SameSite=Strict", CROSS_NAV, true),
        ("a=1; SameSite=Strict", CROSS_NAV_POST, true),
        ("a=1; SameSite=Strict", SAME, true),
    ];
    for (header, context, stored) in table {
        let mut jar = CookieJar::new();
        assert_eq!(jar.set_from_header(header, &u, &context, NOW, &no_psl), stored, "{header:?} {context:?}");
    }
}

#[test]
fn limits_and_eviction() {
    let mut jar = CookieJar::with_limits(3, 5);
    let a = url("https://a.example/");
    for (i, header) in ["k1=1", "k2=1; Secure", "k3=1"].iter().enumerate() {
        assert!(jar.set_from_header(header, &a, &SAME, NOW + i as i64, &no_psl));
    }
    // The jar removes the cookie that is not secure and has the earliest last access.
    assert!(jar.set_from_header("k4=1", &a, &SAME, NOW + 10, &no_psl));
    let names = |jar: &CookieJar| jar.cookies().iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&jar), ["k2", "k3", "k4"]);
    // An access changes the order of eviction.
    let mut jar = CookieJar::with_limits(3, 5);
    for (i, header) in ["k1=1; Path=/", "k2=1; Path=/two", "k3=1; Path=/three"].iter().enumerate() {
        jar.set_from_header(header, &a, &SAME, NOW + i as i64, &no_psl);
    }
    assert_eq!(jar.cookie_header(&a, &SAME, NOW + 5).unwrap(), "k1=1");
    jar.set_from_header("k4=1", &a, &SAME, NOW + 7, &no_psl);
    assert_eq!(names(&jar), ["k1", "k3", "k4"]);
    // Only secure cookies: the earliest last access goes.
    let mut jar = CookieJar::with_limits(2, 5);
    for (i, header) in ["s1=1; Secure", "s2=1; Secure", "s3=1; Secure"].iter().enumerate() {
        jar.set_from_header(header, &a, &SAME, NOW + i as i64, &no_psl);
    }
    assert_eq!(names(&jar), ["s2", "s3"]);
    // The total limit.
    let mut jar = CookieJar::with_limits(3, 5);
    for i in 0..8 {
        let host = url(&format!("https://h{i}.example/"));
        assert!(jar.set_from_header("k=1", &host, &SAME, NOW + i, &no_psl));
    }
    let domains: Vec<&str> = jar.cookies().iter().map(|c| c.domain.as_str()).collect();
    assert_eq!(domains, ["h3.example", "h4.example", "h5.example", "h6.example", "h7.example"]);
    // An expired cookie goes before a live cookie.
    let mut jar = CookieJar::with_limits(2, 5);
    jar.set_from_header("old=1; Max-Age=5", &a, &SAME, NOW, &no_psl);
    jar.set_from_header("k1=1", &a, &SAME, NOW + 1, &no_psl);
    jar.set_from_header("k2=1", &a, &SAME, NOW + 6, &no_psl);
    assert_eq!(names(&jar), ["k1", "k2"]);
}

#[test]
fn persistence() {
    let mut jar = CookieJar::new();
    set(&mut jar, "session=1", "https://example.com/a/b");
    set(&mut jar, "keep=va\tl%ue; Max-Age=600; Secure; HttpOnly; SameSite=Strict; Domain=example.com; Path=/p", "https://www.example.com/");
    set(&mut jar, "none=1; Max-Age=600; Secure; SameSite=None", "https://example.com/");
    set(&mut jar, "lax=1; Max-Age=600; SameSite=Lax", "https://example.com/");
    set(&mut jar, "novalue; Max-Age=600", "https://example.com/");

    let text = jar.serialize(true);
    assert!(text.starts_with("# gloria cookie jar 1\n"));
    assert_eq!(text.lines().count(), 6);
    let restored = CookieJar::deserialize(&text);
    assert_eq!(restored.cookies(), jar.cookies());
    assert_eq!(CookieJar::deserialize(&restored.serialize(true)), restored);

    let persistent = CookieJar::deserialize(&jar.serialize(false));
    let names: Vec<&str> = persistent.cookies().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["keep", "none", "lax", ""]);
    let keep = &persistent.cookies()[0];
    assert_eq!(keep.value, "va\tl%ue");
    assert_eq!((keep.domain.as_str(), keep.host_only, keep.path.as_str()), ("example.com", false, "/p"));
    assert!(keep.secure && keep.http_only);
    assert_eq!(keep.same_site, SameSite::Strict);
    assert_eq!(keep.expiry, Some(NOW + 600));

    // The reader ignores lines that it cannot read.
    let text = "# comment\n\nnot a cookie\nexample.com\t1\t/\t0\t0\tweird\t-\t1\t1\ta\tb\nexample.com\t1\t/\t0\t0\tlax\t-\t1\t2\ta\tb\n";
    let jar = CookieJar::deserialize(text);
    assert_eq!(jar.cookies().len(), 1);
    assert_eq!(jar.cookies()[0].last_access_time, 2);
    assert_eq!(CookieJar::deserialize("").cookies().len(), 0);
    assert_eq!(CookieJar::default(), CookieJar::new());
}
