//! The parsers of `gloria::net` must not panic on any input. This test gives them many
//! pseudo-random strings that have the characters with a special meaning.

use gloria::net::{cookie, encoding, http, mime, url};

/// A linear congruential generator. The test must give the same strings on each run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
}

const PIECES: [&str; 64] = [
    "http", "https", "file", "data", "foo", "mailto", ":", "/", "//", "\\", "?", "#", "@", "[", "]", "::", ".", "..",
    "%2e", "%", "%zz", "%41", "0x", "08", "255", "65536", "a", "B", "c:", "C|", "xn--", "-", "=", ";", ",", " ", "\t",
    "\n", "\"", "'", "<", ">", "<!--", "-->", "<meta", "charset", "content", "http-equiv", "url", "base64", "text/html",
    "expires", "max-age", "domain", "path", "01 Jan 2030 00:00:00", "\u{e9}", "\u{4f60}", "\u{627}", "\u{301}", "\0",
    "\u{ff0e}", "1", "localhost",
];

#[test]
fn parsers_do_not_panic() {
    let mut rng = Lcg(0x676c_6f72_6961);
    let base = url::Url::parse("http://user:pw@example.com:81/a/b?q#f", None).unwrap();
    let file_base = url::Url::parse("file:///C:/a/b", None).unwrap();
    let mut jar = cookie::CookieJar::with_limits(4, 16);
    for _ in 0..20_000 {
        let count = rng.next() % 9;
        let input: String = (0..count).map(|_| PIECES[(rng.next() % 64) as usize]).collect();

        for base in [None, Some(&base), Some(&file_base)] {
            if let Ok(parsed) = url::Url::parse(&input, base) {
                // The serialization of a URL parses to the same URL.
                let href = parsed.href();
                let again = url::Url::parse(&href, None).unwrap_or_else(|e| panic!("{input:?} -> {href:?}: {e}"));
                assert_eq!(again.href(), href, "input {input:?}");
                let _ = parsed.origin().serialize();
                let _ = http::process_data_url(&parsed);
            }
        }
        let mut target = base.clone();
        target.set_protocol(&input);
        target.set_username(&input);
        target.set_password(&input);
        target.set_host(&input);
        target.set_hostname(&input);
        target.set_port(&input);
        target.set_pathname(&input);
        target.set_search(&input);
        target.set_hash(&input);
        let href = target.href();
        assert_eq!(url::Url::parse(&href, None).map(|u| u.href()).as_deref(), Ok(href.as_str()), "input {input:?}");

        let _ = url::Host::parse(&input, false);
        let _ = url::Host::parse(&input, true);
        let _ = url::punycode_decode(&input);
        let _ = url::punycode_encode(&input);
        let _ = url::parse_urlencoded(input.as_bytes());
        let _ = cookie::parse_cookie_date(&input);
        jar.set_from_header(&input, &base, &cookie::RequestContext::SAME_SITE, 1000, &|_| false);
        let _ = jar.cookie_header(&base, &cookie::RequestContext::SAME_SITE, 1001);
        let _ = mime::MimeType::parse(&input).map(|m| m.serialize());
        let _ = http::parse_refresh(&input);
        let _ = http::split_header_value(&input);
        let _ = http::forgiving_base64_decode(&input);
        let _ = http::is_cors_safelisted_request_header("range", input.as_bytes());
        let _ = encoding::prescan_meta_charset(input.as_bytes());
        let _ = encoding::extract_charset_from_meta_content(&input);
        let _ = encoding::decode(input.as_bytes(), encoding::Encoding::Utf16Le);
    }
    assert_eq!(cookie::CookieJar::deserialize(&jar.serialize(true)).cookies(), jar.cookies());
}
