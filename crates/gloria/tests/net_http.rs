//! Tests for `gloria::net::mime` and `gloria::net::http`.

use gloria::net::http::*;
use gloria::net::mime::*;
use gloria::net::url::Url;

fn url(s: &str) -> Url {
    Url::parse(s, None).unwrap()
}

#[test]
fn mime_parse_and_serialize() {
    // (input, serialization)
    let table = [
        ("text/html", "text/html"),
        ("TEXT/HTML", "text/html"),
        (" \t\r\ntext/html \n", "text/html"),
        ("text/html;charset=utf-8", "text/html;charset=utf-8"),
        ("text/html; Charset=UTF-8", "text/html;charset=UTF-8"),
        ("text/html ; charset=utf-8", "text/html;charset=utf-8"),
        ("text/html;charset=\"utf-8\"", "text/html;charset=utf-8"),
        ("text/html;charset=\"utf-8", "text/html;charset=utf-8"),
        ("text/html;charset=\"a b\"", "text/html;charset=\"a b\""),
        ("text/html;charset=\"a\\\"b\\\\c\"", "text/html;charset=\"a\\\"b\\\\c\""),
        ("text/html;charset=\"a\\", "text/html;charset=\"a\\\\\""),
        ("text/html;charset=\"\"", "text/html;charset=\"\""),
        ("text/html;charset=\"utf-8\"junk;x=y", "text/html;charset=utf-8;x=y"),
        ("text/html;charset=utf-8;charset=gbk", "text/html;charset=utf-8"),
        ("text/html;charset=utf-8 ;x=1", "text/html;charset=utf-8;x=1"),
        ("text/html;charset", "text/html"),
        ("text/html;charset=", "text/html"),
        ("text/html;charset= ;x=1", "text/html;x=1"),
        ("text/html;=value;x=1", "text/html;x=1"),
        ("text/html;a b=c;x=1", "text/html;x=1"),
        ("text/html;;;x=1;", "text/html;x=1"),
        ("text/html;x=a\u{1}b;y=2", "text/html;y=2"),
        ("text/html;x=\u{e9}", "text/html;x=\"\u{e9}\""),
        ("text/html;x= a", "text/html;x=\" a\""),
        ("multipart/form-data; boundary=----X", "multipart/form-data;boundary=----X"),
        ("application/ld+json", "application/ld+json"),
        ("x/y;A=B;a=c", "x/y;a=B"),
        ("!#$%&'*+-.^_`|~/x", "!#$%&'*+-.^_`|~/x"),
    ];
    for (input, expected) in table {
        let mime = MimeType::parse(input).unwrap_or_else(|| panic!("input {input:?}"));
        assert_eq!(mime.serialize(), expected, "input {input:?}");
        assert_eq!(MimeType::parse(&mime.serialize()).as_ref(), Some(&mime), "round trip {input:?}");
    }
    let bad = ["", "text", "text/", "/html", "text/html/x;a=b x", "te xt/html", "text/ht ml", "text/;x=1", "text /html", "\u{e9}/x", "a/b/c d"];
    for input in bad {
        assert_eq!(MimeType::parse(input), None, "input {input:?}");
    }

    let mime = MimeType::parse("Text/HTML; Charset=\"GBK\"; q=1").unwrap();
    assert_eq!(mime.type_(), "text");
    assert_eq!(mime.subtype(), "html");
    assert_eq!(mime.essence(), "text/html");
    assert_eq!(mime.charset(), Some("GBK"));
    assert_eq!(mime.parameter("q"), Some("1"));
    assert_eq!(mime.parameter("missing"), None);
    assert_eq!(mime.parameters().len(), 2);
    assert_eq!(mime.to_string(), "text/html;charset=GBK;q=1");
    let mut mime = MimeType::new("text", "plain");
    mime.set_parameter("charset", "a");
    mime.set_parameter("charset", "b c");
    assert_eq!(mime.serialize(), "text/plain;charset=\"b c\"");
}

#[test]
fn mime_groups() {
    // (input, image, audio or video, font, zip, archive, xml, html, scriptable, javascript, json)
    let table = [
        ("image/png", [true, false, false, false, false, false, false, false, false, false]),
        ("image/svg+xml", [true, false, false, false, false, true, false, true, false, false]),
        ("audio/mpeg", [false, true, false, false, false, false, false, false, false, false]),
        ("video/mp4", [false, true, false, false, false, false, false, false, false, false]),
        ("application/ogg", [false, true, false, false, false, false, false, false, false, false]),
        ("font/woff2", [false, false, true, false, false, false, false, false, false, false]),
        ("application/font-woff", [false, false, true, false, false, false, false, false, false, false]),
        ("application/vnd.ms-fontobject", [false, false, true, false, false, false, false, false, false, false]),
        ("application/zip", [false, false, false, true, true, false, false, false, false, false]),
        ("application/epub+zip", [false, false, false, true, false, false, false, false, false, false]),
        ("application/x-gzip", [false, false, false, false, true, false, false, false, false, false]),
        ("application/x-rar-compressed", [false, false, false, false, true, false, false, false, false, false]),
        ("text/xml", [false, false, false, false, false, true, false, true, false, false]),
        ("application/xml", [false, false, false, false, false, true, false, true, false, false]),
        ("application/xhtml+xml", [false, false, false, false, false, true, false, true, false, false]),
        ("text/html;charset=utf-8", [false, false, false, false, false, false, true, true, false, false]),
        ("application/pdf", [false, false, false, false, false, false, false, true, false, false]),
        ("text/javascript", [false, false, false, false, false, false, false, false, true, false]),
        ("application/javascript", [false, false, false, false, false, false, false, false, true, false]),
        ("application/x-javascript", [false, false, false, false, false, false, false, false, true, false]),
        ("text/ecmascript", [false, false, false, false, false, false, false, false, true, false]),
        ("text/javascript1.5", [false, false, false, false, false, false, false, false, true, false]),
        ("text/jscript", [false, false, false, false, false, false, false, false, true, false]),
        ("text/livescript", [false, false, false, false, false, false, false, false, true, false]),
        ("text/javascript1.6", [false; 10]),
        ("application/json", [false, false, false, false, false, false, false, false, false, true]),
        ("text/json", [false, false, false, false, false, false, false, false, false, true]),
        ("application/manifest+json", [false, false, false, false, false, false, false, false, false, true]),
        ("text/plain", [false; 10]),
        ("application/octet-stream", [false; 10]),
        ("application/jsonx", [false; 10]),
    ];
    for (input, expected) in table {
        let m = MimeType::parse(input).unwrap();
        let actual = [
            m.is_image(),
            m.is_audio_or_video(),
            m.is_font(),
            m.is_zip_based(),
            m.is_archive(),
            m.is_xml(),
            m.is_html(),
            m.is_scriptable(),
            m.is_javascript(),
            m.is_json(),
        ];
        assert_eq!(actual, expected, "input {input:?}");
    }
    assert!(is_javascript_mime_type_essence_match("Text/JavaScript"));
    assert!(is_javascript_mime_type_essence_match("application/ecmascript"));
    assert!(!is_javascript_mime_type_essence_match("text/javascript;charset=utf-8"));
    assert!(!is_javascript_mime_type_essence_match("module"));
    assert!(!is_javascript_mime_type_essence_match(" text/javascript"));
}

#[test]
fn tokens_and_quoted_strings() {
    assert!(is_http_token("Content-Type"));
    assert!(!is_http_token(""));
    assert!(!is_http_token("a b"));
    assert!(!is_http_token("a:b"));
    assert!(!is_http_token("a\u{e9}"));
    for c in "\"(),/:;<=>?@[\\]{} ".chars() {
        assert!(!is_http_token_code_point(c), "{c:?}");
    }
    assert!(is_http_quoted_string_token_code_point('\t'));
    assert!(is_http_quoted_string_token_code_point('\u{ff}'));
    assert!(!is_http_quoted_string_token_code_point('\u{7f}'));
    assert!(!is_http_quoted_string_token_code_point('\u{100}'));
    assert!(!is_http_quoted_string_token_code_point('\n'));

    // The examples of the Fetch Standard.
    let table = [
        ("\"\\", "\"\\", "\\", 2),
        ("\"Hello\" World", "\"Hello\"", "Hello", 7),
        ("\"Hello \\\\ World\\\"\"", "\"Hello \\\\ World\\\"\"", "Hello \\ World\"", 18),
    ];
    for (input, raw, value, end) in table {
        let chars: Vec<char> = input.chars().collect();
        let mut p = 0;
        assert_eq!(collect_http_quoted_string(&chars, &mut p, false), raw, "input {input:?}");
        assert_eq!(p, end);
        let mut p = 0;
        assert_eq!(collect_http_quoted_string(&chars, &mut p, true), value, "input {input:?}");
        assert_eq!(p, end);
    }
}

#[test]
fn bytes_and_base64() {
    assert_eq!(isomorphic_decode(&[0x41, 0xe9, 0xff]), "A\u{e9}\u{ff}");
    assert_eq!(isomorphic_encode("A\u{e9}\u{ff}"), Some(vec![0x41, 0xe9, 0xff]));
    assert_eq!(isomorphic_encode("\u{100}"), None);

    let ok: [(&str, &[u8]); 12] = [
        ("", b""),
        ("YQ==", b"a"),
        ("YQ", b"a"),
        ("YWI=", b"ab"),
        ("YWI", b"ab"),
        ("YWJj", b"abc"),
        (" Y W\tJ\nj\r\x0C", b"abc"),
        ("YR==", b"a"),
        ("+/+/", &[0xfb, 0xff, 0xbf]),
        ("aGVsbG8gd29ybGQ=", b"hello world"),
        ("AAAA", &[0, 0, 0]),
        ("YWJjZA", b"abcd"),
    ];
    for (input, expected) in ok {
        assert_eq!(forgiving_base64_decode(input).as_deref(), Some(expected), "input {input:?}");
    }
    for input in ["Y", "YQ=", "YQ===", "Y=Q=", "YWJj=", "YWJjZ", "YW-_", "=", "==", "YQ==YQ==", "\u{e9}"] {
        assert_eq!(forgiving_base64_decode(input), None, "input {input:?}");
    }
    let encode: [(&[u8], &str); 6] =
        [(b"", ""), (b"a", "YQ=="), (b"ab", "YWI="), (b"abc", "YWJj"), (b"abcd", "YWJjZA=="), (&[0xfb, 0xff, 0xbf], "+/+/")];
    for (input, expected) in encode {
        assert_eq!(base64_encode(input), expected);
        assert_eq!(forgiving_base64_decode(expected).as_deref(), Some(input));
    }
}

#[test]
fn methods() {
    assert!(is_method("GET") && is_method("M-SEARCH") && !is_method("") && !is_method("GE T"));
    for (method, forbidden) in [("CONNECT", true), ("trace", true), ("Track", true), ("GET", false), ("TRACER", false)] {
        assert_eq!(is_forbidden_method(method), forbidden, "{method}");
    }
    let table = [("get", "GET"), ("Post", "POST"), ("delete", "DELETE"), ("head", "HEAD"), ("options", "OPTIONS"), ("pUt", "PUT"), ("patch", "patch"), ("PATCH", "PATCH"), ("Chicken", "Chicken")];
    for (input, expected) in table {
        assert_eq!(normalize_method(input), expected);
    }
    for (method, safe) in [("GET", true), ("HEAD", true), ("POST", true), ("PUT", false), ("get", false), ("DELETE", false)] {
        assert_eq!(is_cors_safelisted_method(method), safe, "{method}");
    }
}

#[test]
fn header_names_and_values() {
    assert!(is_header_name("X-Custom_Header.1"));
    assert!(!is_header_name("") && !is_header_name("a b") && !is_header_name("a:") && !is_header_name("a\n"));
    let values: [(&[u8], bool); 9] = [
        (b"", true),
        (b"text/html", true),
        (b"a b\tc", true),
        (b"\xff\x01", true),
        (b" a", false),
        (b"a\t", false),
        (b"a\nb", false),
        (b"a\rb", false),
        (b"a\0b", false),
    ];
    for (value, expected) in values {
        assert_eq!(is_header_value(value), expected, "{value:?}");
    }
    let normalize: [(&[u8], &[u8]); 6] =
        [(b"  a b \t\r\n", b"a b"), (b"a", b"a"), (b"", b""), (b" \t", b""), (b"\na\n", b"a"), (b"a\x0c", b"a\x0c")];
    for (value, expected) in normalize {
        assert_eq!(normalize_header_value(value), expected, "{value:?}");
    }
    assert_eq!(combine_header_values::<&str>(&[]), None);
    assert_eq!(combine_header_values(&["a"]).as_deref(), Some("a"));
    assert_eq!(combine_header_values(&["a", "b, c", ""]).as_deref(), Some("a, b, c, "));

    // The examples of the Fetch Standard for "get, decode, and split".
    let split: [(&str, &[&str]); 9] = [
        ("nosniff,", &["nosniff", ""]),
        ("nosniff", &["nosniff"]),
        ("", &[""]),
        ("text/html;\", x/x", &["text/html;\", x/x"]),
        ("text/html;\"x, x/x", &["text/html;\"x, x/x"]),
        ("x/x;test=\"a,b\", text/html", &["x/x;test=\"a,b\"", "text/html"]),
        (" a ,\tb\t, c", &["a", "b", "c"]),
        ("\"a\\\",b\",c", &["\"a\\\",b\"", "c"]),
        ("a,,b", &["a", "", "b"]),
    ];
    for (input, expected) in split {
        assert_eq!(split_header_value(input), expected, "input {input:?}");
    }
}

#[test]
fn forbidden_and_safelisted_headers() {
    let forbidden = [
        ("Accept-Charset", ""),
        ("accept-encoding", ""),
        ("Access-Control-Request-Headers", ""),
        ("Access-Control-Request-Method", ""),
        ("Connection", ""),
        ("CONTENT-LENGTH", ""),
        ("Cookie", ""),
        ("Cookie2", ""),
        ("Date", ""),
        ("DNT", ""),
        ("Expect", ""),
        ("Host", ""),
        ("Keep-Alive", ""),
        ("Origin", ""),
        ("Referer", ""),
        ("Set-Cookie", ""),
        ("TE", ""),
        ("Trailer", ""),
        ("Transfer-Encoding", ""),
        ("Upgrade", ""),
        ("Via", ""),
        ("Proxy-Authorization", ""),
        ("proxy-", ""),
        ("Sec-Fetch-Mode", ""),
        ("SEC-x", ""),
        ("X-HTTP-Method", "TRACE"),
        ("X-HTTP-Method-Override", "get, connect"),
        ("x-method-override", "Track"),
    ];
    for (name, value) in forbidden {
        assert!(is_forbidden_request_header(name, value), "{name}: {value}");
    }
    let allowed = [
        ("Accept", ""),
        ("Authorization", ""),
        ("Content-Type", ""),
        ("User-Agent", ""),
        ("X-Requested-With", ""),
        ("Section", ""),
        ("Proxy", ""),
        ("X-HTTP-Method", "GET"),
        ("X-HTTP-Method-Override", "POST, PUT"),
        ("X-Method-Override", "\"TRACE\""),
        ("Cookies", ""),
    ];
    for (name, value) in allowed {
        assert!(!is_forbidden_request_header(name, value), "{name}: {value}");
    }
    assert!(is_forbidden_response_header_name("set-cookie"));
    assert!(is_forbidden_response_header_name("Set-Cookie2"));
    assert!(!is_forbidden_response_header_name("Cookie"));
    for name in ["Content-Encoding", "content-language", "Content-Location", "Content-Type"] {
        assert!(is_request_body_header_name(name));
    }
    assert!(!is_request_body_header_name("Content-Length"));

    for name in ["Cache-Control", "content-language", "Content-Length", "Content-Type", "Expires", "Last-Modified", "Pragma"] {
        assert!(is_cors_safelisted_response_header_name(name, &[]), "{name}");
    }
    assert!(!is_cors_safelisted_response_header_name("X-Custom", &[]));
    assert!(is_cors_safelisted_response_header_name("x-custom", &["X-Custom"]));
    assert!(!is_cors_safelisted_response_header_name("Set-Cookie", &["Set-Cookie"]));

    let long = "a".repeat(129);
    let table: [(&str, &str, bool); 30] = [
        ("Accept", "text/html,*/*;q=0.8", true),
        ("accept", "text/html\t", true),
        ("Accept", "a(b)", false),
        ("Accept", "a\"b", false),
        ("Accept", "a\x01", false),
        ("Accept", "a\x7f", false),
        ("Accept", &long, false),
        ("Accept-Language", "en-US,en;q=0.9, *", true),
        ("Accept-Language", "en_US", false),
        ("Content-Language", "zh-CN", true),
        ("Content-Language", "zh/CN", false),
        ("Content-Type", "text/plain", true),
        ("Content-Type", "text/plain;charset=UTF-8", true),
        ("content-type", "TEXT/PLAIN", true),
        ("Content-Type", "application/x-www-form-urlencoded", true),
        ("Content-Type", "multipart/form-data; boundary=x", true),
        ("Content-Type", "application/json", false),
        ("Content-Type", "text/plain; charset=\"x\"", false),
        ("Content-Type", "text", false),
        ("Content-Type", "", false),
        ("Range", "bytes=0-", true),
        ("Range", "bytes=0-100", true),
        ("Range", "bytes=100-100", true),
        ("Range", "bytes=101-100", false),
        ("Range", "bytes=-100", false),
        ("Range", "bytes=0-100,200-300", false),
        ("Range", "bytes= 0-100", false),
        ("Range", "items=0-1", false),
        ("Authorization", "x", false),
        ("X-Custom", "x", false),
    ];
    for (name, value, expected) in table {
        assert_eq!(is_cors_safelisted_request_header(name, value.as_bytes()), expected, "{name}: {value:?}");
    }
    assert!(is_cors_safelisted_request_header("Range", b"bytes=0009-10"));
    assert!(!is_cors_safelisted_request_header("Range", b"bytes=99999999999999999999999-10"));
}

#[test]
fn content_type_and_length() {
    // (header values, serialization of the result)
    let table: [(&[&str], Option<&str>); 13] = [
        (&[], None),
        (&["text/html"], Some("text/html")),
        (&["text/html;charset=gbk"], Some("text/html;charset=gbk")),
        (&["text/plain;charset=gbk", "text/html"], Some("text/html")),
        (&["text/html;charset=gbk", "text/html"], Some("text/html;charset=gbk")),
        (&["text/html;charset=gbk;x=1", "text/html;y=2"], Some("text/html;y=2;charset=gbk")),
        (&["text/html;charset=gbk, text/html;charset=utf-8"], Some("text/html;charset=utf-8")),
        (&["text/html", "*/*"], Some("text/html")),
        (&["text/html", "garbage"], Some("text/html")),
        (&["text/html;charset=gbk", "text/plain", "text/html"], Some("text/html")),
        (&["text/html;x=\"a,b\", text/plain"], Some("text/plain")),
        (&["garbage"], None),
        (&["*/*"], None),
    ];
    for (values, expected) in table {
        assert_eq!(extract_mime_type(values).map(|m| m.serialize()).as_deref(), expected, "{values:?}");
    }

    let table: [(&[&str], ContentLength); 12] = [
        (&[], ContentLength::None),
        (&["42"], ContentLength::Length(42)),
        (&["0"], ContentLength::Length(0)),
        (&["42", "42"], ContentLength::Length(42)),
        (&["42, 42"], ContentLength::Length(42)),
        (&["42", "43"], ContentLength::Failure),
        (&["42,042"], ContentLength::Failure),
        (&["42,"], ContentLength::Failure),
        (&[""], ContentLength::None),
        (&["-1"], ContentLength::None),
        (&["4 2"], ContentLength::None),
        (&["99999999999999999999999999"], ContentLength::None),
    ];
    for (values, expected) in table {
        assert_eq!(extract_content_length(values), expected, "{values:?}");
    }
}

#[test]
fn location() {
    let response = url("http://portal.test/a/b?q");
    let table = [
        ("/login", None, "http://portal.test/login"),
        ("login?x=1", None, "http://portal.test/a/login?x=1"),
        ("https://other.test/", None, "https://other.test/"),
        ("//other.test/p", None, "http://other.test/p"),
        ("/login", Some("frag"), "http://portal.test/login#frag"),
        ("/login#own", Some("frag"), "http://portal.test/login#own"),
        ("/login#", Some("frag"), "http://portal.test/login#"),
        ("", Some("f"), "http://portal.test/a/b?q#f"),
    ];
    for (value, fragment, expected) in table {
        assert_eq!(parse_location(value, &response, fragment).map(|u| u.href()).as_deref(), Ok(expected), "{value:?}");
    }
    assert!(parse_location("http://", &response, None).is_err());
}

#[test]
fn refresh() {
    let some = |delay: u64, url: Option<&str>| Some(Refresh { delay_seconds: delay, url: url.map(str::to_string) });
    let table = [
        ("0", some(0, None)),
        ("5", some(5, None)),
        ("  5  ", some(5, None)),
        ("5;", some(5, None)),
        ("5,", some(5, None)),
        ("5 ;  ", some(5, None)),
        ("5.9", some(5, None)),
        ("5.9.1.2", some(5, None)),
        (".5", some(0, None)),
        (".", some(0, None)),
        ("0; url=http://portal.test/login", some(0, Some("http://portal.test/login"))),
        ("0;URL=http://portal.test/login", some(0, Some("http://portal.test/login"))),
        ("0;url = /login", some(0, Some("/login"))),
        ("0, url=/login", some(0, Some("/login"))),
        ("0 url=/login", some(0, Some("/login"))),
        ("3;/login", some(3, Some("/login"))),
        ("3 /login", some(3, Some("/login"))),
        ("3; UrL='/login'; x", some(3, Some("/login"))),
        ("3; url=\"/a b\"junk", some(3, Some("/a b"))),
        ("3; url='/login", some(3, Some("/login"))),
        ("3; '/login'x", some(3, Some("/login"))),
        ("3; \"/login", some(3, Some("/login"))),
        ("3; url=/a'b", some(3, Some("/a'b"))),
        ("3; url", some(3, Some("url"))),
        ("3; ur=/x", some(3, Some("ur=/x"))),
        ("3; url/x", some(3, Some("url/x"))),
        ("3; urlx=/y", some(3, Some("urlx=/y"))),
        ("3; u", some(3, Some("u"))),
        ("3; url=", some(3, Some(""))),
        ("3;;x", some(3, Some(";x"))),
        ("1.5; url=x", some(1, Some("x"))),
        ("99999999999999999999999999", some(u64::MAX, None)),
        ("\t\n\x0c\r 7\t;\nurl\r=\x0c/x", some(7, Some("/x"))),
        ("", None),
        ("   ", None),
        ("x", None),
        ("-1", None),
        ("+1", None),
        ("5x", None),
        ("5:url=/x", None),
        ("url=/x", None),
        ("5.5x", None),
    ];
    for (input, expected) in table {
        assert_eq!(parse_refresh(input), expected, "input {input:?}");
    }
    let document = url("http://portal.test/a/page");
    let target = |input: &str| parse_refresh(input).unwrap().target(&document).map(|u| u.href());
    assert_eq!(target("0; url=login?x").as_deref(), Ok("http://portal.test/a/login?x"));
    assert_eq!(target("0").as_deref(), Ok("http://portal.test/a/page"));
    assert_eq!(target("0; url=").as_deref(), Ok("http://portal.test/a/page"));
    assert!(target("0; url=http://").is_err());
}

#[test]
fn data_urls() {
    // (URL, serialization of the MIME type, body)
    let table: [(&str, &str, &[u8]); 21] = [
        ("data:,hello", "text/plain;charset=US-ASCII", b"hello"),
        ("data:text/html,<p>hi</p>", "text/html", b"<p>hi</p>"),
        ("data:text/plain;charset=utf-8,%E4%BD%A0", "text/plain;charset=utf-8", "\u{4f60}".as_bytes()),
        ("data:;charset=utf-8,x", "text/plain;charset=utf-8", b"x"),
        ("data:;base64,aGk=", "text/plain;charset=US-ASCII", b"hi"),
        ("data:text/plain;base64,aGk", "text/plain", b"hi"),
        ("data:text/plain;BASE64,aGk=", "text/plain", b"hi"),
        ("data:text/plain;charset=x; base64,aGk=", "text/plain;charset=x", b"hi"),
        ("data:text/plain;base64,a%47k%3D", "text/plain", b"hi"),
        ("data:text/plain;base64, a G k = ", "text/plain", b"hi"),
        ("data:text/plain;base64;x=1,aGk=", "text/plain;x=1", b"aGk="),
        ("data:text/plain base64,aGk=", "text/plain;charset=US-ASCII", b"aGk="),
        ("data:base64,aGk=", "text/plain;charset=US-ASCII", b"aGk="),
        ("data:garbage,x", "text/plain;charset=US-ASCII", b"x"),
        ("data: text/html ,x", "text/html", b"x"),
        ("data:image/png;base64,iVBORw==", "image/png", &[0x89, 0x50, 0x4e, 0x47]),
        ("data:,a,b#frag", "text/plain;charset=US-ASCII", b"a,b"),
        ("data:,%zz%41%00", "text/plain;charset=US-ASCII", b"%zzA\0"),
        ("data:,", "text/plain;charset=US-ASCII", b""),
        ("data:text/html;charset=\"a,b\",x", "text/html;charset=a", b"b\",x"),
        ("DATA:TEXT/HTML,X", "text/html", b"X"),
    ];
    for (input, mime, body) in table {
        let data = process_data_url(&url(input)).unwrap_or_else(|| panic!("input {input:?}"));
        assert_eq!(data.mime_type.serialize(), mime, "input {input:?}");
        assert_eq!(data.body, body, "input {input:?}");
    }
    for input in ["data:text/plain", "data:", "data:;base64,a", "data:;base64,aGk==", "data:;base64,a!b=", "http://example.com/,x"] {
        assert_eq!(process_data_url(&url(input)), None, "input {input:?}");
    }
}

#[test]
fn statuses() {
    for status in [101, 103, 204, 205, 304] {
        assert!(is_null_body_status(status), "{status}");
    }
    for status in [100, 200, 206, 301, 404] {
        assert!(!is_null_body_status(status), "{status}");
    }
    for (status, ok) in [(199, false), (200, true), (204, true), (299, true), (300, false), (404, false), (0, false)] {
        assert_eq!(is_ok_status(status), ok, "{status}");
    }
    for status in [301, 302, 303, 307, 308] {
        assert!(is_redirect_status(status), "{status}");
    }
    for status in [300, 304, 305, 306, 200, 309] {
        assert!(!is_redirect_status(status), "{status}");
    }
    let table = [
        (301, "POST", true),
        (302, "POST", true),
        (301, "PUT", false),
        (301, "GET", false),
        (303, "POST", true),
        (303, "PUT", true),
        (303, "GET", false),
        (303, "HEAD", false),
        (307, "POST", false),
        (308, "POST", false),
    ];
    for (status, method, expected) in table {
        assert_eq!(redirect_changes_method_to_get(status, method), expected, "{status} {method}");
    }
}
