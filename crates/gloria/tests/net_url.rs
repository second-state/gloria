//! Tests for `gloria::net::url` (the WHATWG URL Standard).

use gloria::net::url::*;

fn parse(input: &str) -> Result<String, ParseError> {
    Url::parse(input, None).map(|u| u.href())
}

fn parse_with(input: &str, base: &str) -> Result<String, ParseError> {
    let base = Url::parse(base, None).expect("the base URL parses");
    Url::parse(input, Some(&base)).map(|u| u.href())
}

#[test]
fn absolute_urls() {
    let table = [
        ("http://example.com", "http://example.com/"),
        ("HTTP://EXAMPLE.COM/a b?c d#e f", "http://example.com/a%20b?c%20d#e%20f"),
        ("http://user:pass@example.com:8080/p?q#f", "http://user:pass@example.com:8080/p?q#f"),
        ("http://example.com:80/", "http://example.com/"),
        ("https://example.com:443", "https://example.com/"),
        ("https://example.com:80/", "https://example.com:80/"),
        ("ws://example.com:80/x", "ws://example.com/x"),
        ("wss://example.com:443/x", "wss://example.com/x"),
        ("ftp://example.com:21/x", "ftp://example.com/x"),
        ("http://example.com:0080/", "http://example.com/"),
        ("http://example.com:/", "http://example.com/"),
        ("http:example.com", "http://example.com/"),
        ("http:/example.com", "http://example.com/"),
        ("http:///example.com", "http://example.com/"),
        ("http:\\\\example.com\\a\\b", "http://example.com/a/b"),
        ("  http://example.com/  ", "http://example.com/"),
        ("\u{0}\u{1f}http://example.com/\u{1}", "http://example.com/"),
        ("ht\ntp://exa\tmple.com/\r", "http://example.com/"),
        ("http://example.com/?a='b'", "http://example.com/?a=%27b%27"),
        ("foo://example.com/?a='b'", "foo://example.com/?a='b'"),
        ("http://example.com/?a=\"<b>\"", "http://example.com/?a=%22%3Cb%3E%22"),
        ("http://example.com/#a`b<c>\"d", "http://example.com/#a%60b%3Cc%3E%22d"),
        ("http://example.com/a^b{c}`d", "http://example.com/a%5Eb%7Bc%7D%60d"),
        ("http://example.com/\u{e9}?\u{e9}#\u{e9}", "http://example.com/%C3%A9?%C3%A9#%C3%A9"),
        ("http://example.com/%zz%41", "http://example.com/%zz%41"),
        ("http://example.com?x", "http://example.com/?x"),
        ("http://example.com#x", "http://example.com/#x"),
        ("http://example.com/?", "http://example.com/?"),
        ("http://example.com/#", "http://example.com/#"),
    ];
    for (input, expected) in table {
        assert_eq!(parse(input).as_deref(), Ok(expected), "input {input:?}");
    }
}

#[test]
fn credentials() {
    let table = [
        ("http://u@ser:p@ss@example.com/", "http://u%40ser:p%40ss@example.com/"),
        ("http://@example.com/", "http://example.com/"),
        ("http://:@example.com/", "http://example.com/"),
        ("http://:pass@example.com", "http://:pass@example.com/"),
        ("http://user:@example.com", "http://user@example.com/"),
        ("http://a:b:c@example.com", "http://a:b%3Ac@example.com/"),
        ("http://a b:c@example.com", "http://a%20b:c@example.com/"),
        ("http://us;er:pa=ss@example.com", "http://us%3Ber:pa%3Dss@example.com/"),
        ("foo://u:p@h/", "foo://u:p@h/"),
    ];
    for (input, expected) in table {
        assert_eq!(parse(input).as_deref(), Ok(expected), "input {input:?}");
    }
    let url = Url::parse("https://us%20er:p%40ss@example.com/", None).unwrap();
    assert_eq!(url.username(), "us%20er");
    assert_eq!(url.password(), "p%40ss");
    assert!(url.includes_credentials());
}

#[test]
fn failures() {
    let table = [
        ("", ParseError::RelativeWithoutBase),
        ("g", ParseError::RelativeWithoutBase),
        ("/path", ParseError::RelativeWithoutBase),
        ("//example.com", ParseError::RelativeWithoutBase),
        ("1http://example.com", ParseError::RelativeWithoutBase),
        ("http://", ParseError::HostMissing),
        ("http:/", ParseError::HostMissing),
        ("http://user@/", ParseError::HostMissing),
        ("http://user:pass@", ParseError::HostMissing),
        ("http://:80/", ParseError::HostMissing),
        ("http://example.com:99999", ParseError::InvalidPort),
        ("http://example.com:65536", ParseError::InvalidPort),
        ("http://example.com:8a", ParseError::InvalidPort),
        ("http://example.com:-1", ParseError::InvalidPort),
        ("foo://h:x/", ParseError::InvalidPort),
        ("http://a b/", ParseError::InvalidHost),
        ("http://a<b/", ParseError::InvalidHost),
        ("http://a%2Fb/", ParseError::InvalidHost),
        ("http://ex%ample.com/", ParseError::InvalidHost),
        ("http://a^b/", ParseError::InvalidHost),
        ("http://a|b/", ParseError::InvalidHost),
        ("http://%00/", ParseError::InvalidHost),
        ("foo://ho st/", ParseError::InvalidHost),
        ("foo://ho^st/", ParseError::InvalidHost),
        ("http://[::1/", ParseError::InvalidHost),
    ];
    for (input, expected) in table {
        assert_eq!(parse(input), Err(expected), "input {input:?}");
    }
    assert!(!Url::can_parse("g", None));
    assert!(Url::can_parse("a:b", None));
}

#[test]
fn relative_references() {
    // The examples of RFC 3986, section 5.4, with the results of the URL Standard.
    let base = "http://a/b/c/d;p?q";
    let table = [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g/"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g#s", "http://a/b/c/g#s"),
        ("g?y#s", "http://a/b/c/g?y#s"),
        (";x", "http://a/b/c/;x"),
        ("g;x", "http://a/b/c/g;x"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../g", "http://a/g"),
        ("../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        (".g", "http://a/b/c/.g"),
        ("g..", "http://a/b/c/g.."),
        ("./../g", "http://a/b/g"),
        ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("g?y/./x", "http://a/b/c/g?y/./x"),
        ("g#s/../x", "http://a/b/c/g#s/../x"),
        ("http:g", "http://a/b/c/g"),
        ("http:/g", "http://a/g"),
        ("http://x/g", "http://x/g"),
        ("https:g", "https://g/"),
        ("\\g", "http://a/g"),
        ("\\\\g\\h", "http://g/h"),
        ("%2e%2E/g", "http://a/b/g"),
        (".%2e/%2e/g", "http://a/b/g"),
        ("foo:bar", "foo:bar"),
    ];
    for (input, expected) in table {
        assert_eq!(parse_with(input, base).as_deref(), Ok(expected), "input {input:?}");
    }
    assert_eq!(parse_with("/x", "http://u:p@h:81/a?q#f").as_deref(), Ok("http://u:p@h:81/x"));
    assert_eq!(parse_with("x", "http://u:p@h:81/a?q#f").as_deref(), Ok("http://u:p@h:81/x"));
    assert_eq!(parse_with("", "http://u:p@h:81/a?q#f").as_deref(), Ok("http://u:p@h:81/a?q"));
    assert_eq!(parse_with("//x", "foo://h/a").as_deref(), Ok("foo://x"));
    assert_eq!(parse_with("/x", "foo://h/a/b").as_deref(), Ok("foo://h/x"));
    assert_eq!(parse_with("x", "foo://h/a/b").as_deref(), Ok("foo://h/a/x"));
    assert_eq!(parse_with("\\x", "foo://h/a/b").as_deref(), Ok("foo://h/a/\\x"));
}

#[test]
fn path_normalization() {
    let table = [
        ("http://example.com/a/b/../c/./d", "http://example.com/a/c/d"),
        ("http://example.com/a/%2e%2E/b", "http://example.com/b"),
        ("http://example.com/a/..", "http://example.com/"),
        ("http://example.com/a/.", "http://example.com/a/"),
        ("http://example.com/a/%2E", "http://example.com/a/"),
        ("http://example.com/../../x", "http://example.com/x"),
        ("http://example.com/a//b", "http://example.com/a//b"),
        ("http://example.com/a/..?q", "http://example.com/?q"),
        ("http://example.com/a/..#f", "http://example.com/#f"),
        ("http://example.com/...", "http://example.com/..."),
        ("foo://h/a/../b", "foo://h/b"),
        ("foo://h/a\\..\\b", "foo://h/a\\..\\b"),
        ("foo:/a/b/../c", "foo:/a/c"),
        ("foo://h", "foo://h"),
        ("foo:///a", "foo:///a"),
        ("foo://", "foo://"),
        ("web+demo:/.//not-a-host/", "web+demo:/.//not-a-host/"),
        ("web+demo:/..//not-a-host/", "web+demo:/.//not-a-host/"),
    ];
    for (input, expected) in table {
        assert_eq!(parse(input).as_deref(), Ok(expected), "input {input:?}");
    }
}

#[test]
fn opaque_paths() {
    let table = [
        ("mailto:user@example.com", "mailto:user@example.com"),
        ("javascript:alert(1)", "javascript:alert(1)"),
        ("data:text/plain,hello world", "data:text/plain,hello world"),
        ("data:a b ?q", "data:a b%20?q"),
        ("data:x #f", "data:x%20#f"),
        ("data:x\u{e9}\"<>`{}", "data:x%C3%A9\"<>`{}"),
        ("about:blank", "about:blank"),
        ("tel:+1-555", "tel:+1-555"),
        ("urn:isbn:1?q#f", "urn:isbn:1?q#f"),
        ("a:\\b", "a:\\b"),
    ];
    for (input, expected) in table {
        let url = Url::parse(input, None).unwrap_or_else(|e| panic!("input {input:?}: {e}"));
        assert_eq!(url.href(), expected, "input {input:?}");
        assert!(url.has_opaque_path(), "input {input:?}");
        assert!(url.host_record().is_none());
    }
    assert_eq!(parse_with("#frag", "mailto:x").as_deref(), Ok("mailto:x#frag"));
    assert_eq!(parse_with("#frag", "mailto:x?q#old").as_deref(), Ok("mailto:x?q#frag"));
    assert_eq!(parse_with("y", "mailto:x"), Err(ParseError::RelativeWithoutBase));
    assert_eq!(parse_with("?y", "mailto:x"), Err(ParseError::RelativeWithoutBase));
    assert_eq!(parse_with("", "mailto:x"), Err(ParseError::RelativeWithoutBase));
}

#[test]
fn file_urls() {
    let table = [
        ("file:///C:/a/../b", "file:///C:/b"),
        ("file:///C|/a", "file:///C:/a"),
        ("file:///C:/..", "file:///C:/"),
        ("file:///C:/../..", "file:///C:/"),
        ("file://localhost/etc", "file:///etc"),
        ("file://LOCALHOST/etc", "file:///etc"),
        ("file://server/share", "file://server/share"),
        ("file:c:\\foo\\bar", "file:///c:/foo/bar"),
        ("file:/etc/passwd", "file:///etc/passwd"),
        ("file:etc", "file:///etc"),
        ("file://C:/x", "file:///C:/x"),
        ("file://C|/x", "file:///C:/x"),
        ("file:", "file:///"),
        ("file://", "file:///"),
        ("file:///", "file:///"),
        ("file:////x", "file:////x"),
        ("file:///a?q#f", "file:///a?q#f"),
        ("file://1.2.3.4/x", "file://1.2.3.4/x"),
    ];
    for (input, expected) in table {
        assert_eq!(parse(input).as_deref(), Ok(expected), "input {input:?}");
    }
    let base = "file:///C:/dir/x?q";
    let table = [
        ("/y", "file:///C:/y"),
        ("y", "file:///C:/dir/y"),
        ("D|/z", "file:///D:/z"),
        ("D:/z", "d:/z"),
        ("/D:/z", "file:///D:/z"),
        ("../../..", "file:///C:/"),
        ("?r", "file:///C:/dir/x?r"),
        ("#f", "file:///C:/dir/x?q#f"),
        ("", "file:///C:/dir/x?q"),
        ("//host/p", "file://host/p"),
        ("file:y", "file:///C:/dir/y"),
    ];
    for (input, expected) in table {
        assert_eq!(parse_with(input, base).as_deref(), Ok(expected), "input {input:?}");
    }
    assert_eq!(parse_with("/y", "file://host/dir/x").as_deref(), Ok("file://host/y"));
    assert_eq!(parse_with("file:///y", "http://a/").as_deref(), Ok("file:///y"));
    assert_eq!(parse("file://ho st/"), Err(ParseError::InvalidHost));
}

#[test]
fn ipv4_hosts() {
    let ok = [
        ("http://192.168.0.1/", "192.168.0.1"),
        ("http://0x7f.1/", "127.0.0.1"),
        ("http://0X7F.0.0.1/", "127.0.0.1"),
        ("http://0300.0250.0.1/", "192.168.0.1"),
        ("http://3232235521/", "192.168.0.1"),
        ("http://0xc0a80001/", "192.168.0.1"),
        ("http://1.2.3/", "1.2.0.3"),
        ("http://1.65536/", "1.1.0.0"),
        ("http://1.2.3.4./", "1.2.3.4"),
        ("http://0x.0x.0/", "0.0.0.0"),
        ("http://0/", "0.0.0.0"),
        ("http://4294967295/", "255.255.255.255"),
        ("http://%31%32%37.0.0.1/", "127.0.0.1"),
        ("http://\u{ff11}.2.3.4/", "1.2.3.4"),
        ("http://a.b.c.1a/", "a.b.c.1a"),
        ("http://1.2.3.4.com/", "1.2.3.4.com"),
        ("http://0x1g.com/", "0x1g.com"),
    ];
    for (input, expected) in ok {
        let url = Url::parse(input, None).unwrap_or_else(|e| panic!("input {input:?}: {e}"));
        assert_eq!(url.hostname(), expected, "input {input:?}");
    }
    let bad = [
        "http://256.1.1.1/",
        "http://1.2.3.4.5/",
        "http://0x100000000/",
        "http://4294967296/",
        "http://1.2.3.08/",
        "http://1.2.3.256/",
        "http://1.2.65536/",
        "http://foo.0x/",
        "http://foo.09/",
        "http://1..2/",
        "http://99999999999999999999/",
    ];
    for input in bad {
        assert_eq!(parse(input), Err(ParseError::InvalidHost), "input {input:?}");
    }
    assert_eq!(Host::parse("1.2.3.4", false), Ok(Host::Ipv4(0x0102_0304)));
    assert_eq!(Host::parse("1.2.3.4", true), Ok(Host::Opaque("1.2.3.4".to_string())));
}

#[test]
fn ipv6_hosts() {
    let ok = [
        ("[::1]", "[::1]"),
        ("[::]", "[::]"),
        ("[0:0:0:0:0:0:0:0]", "[::]"),
        ("[1::]", "[1::]"),
        ("[2001:DB8:0:0:1:0:0:1]", "[2001:db8::1:0:0:1]"),
        ("[1:0:0:2:0:0:0:3]", "[1:0:0:2::3]"),
        ("[1:0:2:0:3:0:4:0]", "[1:0:2:0:3:0:4:0]"),
        ("[1:2:3:4:5:6:7:8]", "[1:2:3:4:5:6:7:8]"),
        ("[::ffff:192.168.0.1]", "[::ffff:c0a8:1]"),
        ("[1:2:3:4:5:6:1.2.3.4]", "[1:2:3:4:5:6:102:304]"),
        ("[::0.0.0.0]", "[::]"),
        ("[0001:002:03::]", "[1:2:3::]"),
        ("[fe80::1]", "[fe80::1]"),
    ];
    for (input, expected) in ok {
        assert_eq!(Host::parse(input, false).map(|h| h.serialize()).as_deref(), Ok(expected), "input {input:?}");
        // A URL that is not special accepts an IPv6 address also.
        assert_eq!(Host::parse(input, true).map(|h| h.serialize()).as_deref(), Ok(expected), "input {input:?}");
    }
    let bad = [
        "[1:2:3]",
        "[::1",
        "[1::2::3]",
        "[:1]",
        "[1:]",
        "[1:2:3:4:5:6:7:8:9]",
        "[1:2:3:4:5:6:7::8]",
        "[::1.2.3]",
        "[::1.2.3.4.5]",
        "[::01.2.3.4]",
        "[::256.2.3.4]",
        "[1:2:3:4:5:6:7:1.2.3.4]",
        "[::.1.2.3]",
        "[g::]",
        "[12345::]",
        "[::1%eth0]",
        "[]",
    ];
    for input in bad {
        assert_eq!(Host::parse(input, false), Err(ParseError::InvalidHost), "input {input:?}");
    }
    assert_eq!(parse("http://[::1]:8080/x").as_deref(), Ok("http://[::1]:8080/x"));
    assert_eq!(parse("http://[2001:db8::1]").as_deref(), Ok("http://[2001:db8::1]/"));
    assert_eq!(parse("foo://[::1]:9/x").as_deref(), Ok("foo://[::1]:9/x"));
}

#[test]
fn domains_and_opaque_hosts() {
    let ok = [
        ("http://EXAMPLE.com/", "example.com"),
        ("http://ex%41mple.com/", "example.com"),
        ("http://a..b/", "a..b"),
        ("http://example.com./", "example.com."),
        ("http://a_b.c-d/", "a_b.c-d"),
        ("http://a!$&'()*+,;=b/", "a!$&'()*+,;=b"),
        ("foo://Example.COM/", "Example.COM"),
        ("foo://ho%20st/", "ho%20st"),
        ("foo://h\u{e9}/", "h%C3%A9"),
        ("foo://a!$&'()*+,;=b/", "a!$&'()*+,;=b"),
    ];
    for (input, expected) in ok {
        let url = Url::parse(input, None).unwrap_or_else(|e| panic!("input {input:?}: {e}"));
        assert_eq!(url.hostname(), expected, "input {input:?}");
    }
    for c in "\0\t\n\r #/:<>?@[\\]^|".chars() {
        assert!(is_forbidden_host_code_point(c), "{c:?}");
        assert!(is_forbidden_domain_code_point(c), "{c:?}");
    }
    for c in "\u{1}\u{1f}%\u{7f}".chars() {
        assert!(!is_forbidden_host_code_point(c), "{c:?}");
        assert!(is_forbidden_domain_code_point(c), "{c:?}");
    }
    for c in "a-_.!$&'()*+,;=~".chars() {
        assert!(!is_forbidden_domain_code_point(c), "{c:?}");
    }
    assert_eq!(Host::parse("", true), Ok(Host::Empty));
    assert_eq!(Host::parse("", false), Err(ParseError::InvalidHost));
    assert!(Host::Ipv4(1).is_ip_address());
    assert!(!Host::Domain("a".into()).is_ip_address());
}

#[test]
fn punycode() {
    // RFC 3492, section 7.1, and other known pairs.
    let table = [
        ("b\u{fc}cher", "bcher-kva"),
        ("m\u{fc}nchen", "mnchen-3ya"),
        ("3\u{5E74}B\u{7D44}\u{91D1}\u{516B}\u{5148}\u{751F}", "3B-ww4c5e180e575a65lsy2b"),
        ("\u{3072}\u{3068}\u{3064}\u{5C4B}\u{6839}\u{306E}\u{4E0B}2", "2-u9tlzr9756bt3uc0v"),
        ("Maji\u{3067}Koi\u{3059}\u{308B}5\u{79D2}\u{524D}", "MajiKoi5-783gue6qz075azm5e"),
        ("\u{305D}\u{306E}\u{30B9}\u{30D4}\u{30FC}\u{30C9}\u{3067}", "d9juau41awczczp"),
        ("Porqu\u{e9}nopuedensimplementehablarenEspa\u{f1}ol", "PorqunopuedensimplementehablarenEspaol-fmd56a"),
        ("-> $1.00 <-", "-> $1.00 <--"),
        ("\u{4E2D}\u{56FD}", "fiqs8s"),
        ("\u{4F8B}\u{3048}", "r8jz45g"),
        ("\u{30C6}\u{30B9}\u{30C8}", "zckzah"),
        ("abc", "abc-"),
        ("", ""),
    ];
    for (unicode, ascii) in table {
        assert_eq!(punycode_encode(unicode).as_deref(), Some(ascii), "encode {unicode:?}");
        assert_eq!(punycode_decode(ascii).as_deref(), Some(unicode), "decode {ascii:?}");
    }
    for bad in ["\u{e9}", "a-b!", "99999999999", "-a b"] {
        assert_eq!(punycode_decode(bad), None, "decode {bad:?}");
    }
}

#[test]
fn idna() {
    let ok = [
        ("example.com", "example.com"),
        ("EXAMPLE.Com", "example.com"),
        ("b\u{fc}cher.de", "xn--bcher-kva.de"),
        ("B\u{dc}CHER.de", "xn--bcher-kva.de"),
        ("fa\u{df}.de", "xn--fa-hia.de"),
        ("\u{4E2D}\u{56FD}", "xn--fiqs8s"),
        ("\u{4F8B}\u{3048}.\u{30C6}\u{30B9}\u{30C8}", "xn--r8jz45g.xn--zckzah"),
        ("xn--bcher-kva.de", "xn--bcher-kva.de"),
        ("XN--BCHER-KVA.de", "xn--bcher-kva.de"),
        ("\u{ff27}\u{ff2f}.com", "go.com"),
        ("example\u{3002}com", "example.com"),
        ("example\u{ff0e}com", "example.com"),
        ("a\u{ad}b.com", "ab.com"),
        ("a\u{200b}b.com", "ab.com"),
    ];
    for (input, expected) in ok {
        assert_eq!(domain_to_ascii(input).as_deref(), Ok(expected), "input {input:?}");
    }
    let invalid = [
        "",
        "xn--",
        "xn--abc-",
        "xn--\u{e9}",
        "xn--a b",
        "a b",
        "a%b",
        "\u{fffd}.com",
    ];
    for input in invalid {
        assert_eq!(domain_to_ascii(input), Err(ParseError::InvalidHost), "input {input:?}");
    }
    // These inputs need the UTS 46 table. The result is "not supported", never a wrong host.
    let unsupported = [
        "\u{627}\u{644}.com",    // Arabic (needs the Bidi rule)
        "x\u{301}.com",          // a combining mark (needs NFC)
        "\u{5d0}.com",           // Hebrew
        "\u{130}.com",           // a letter with a mapping of two code points
        "\u{149}.com",           // a letter with a compatibility mapping
        "a\u{200d}b.com",        // a joiner
        "\u{e01}.com",           // Thai
        "xn--mgbh0fb.com",       // Punycode of Arabic letters
        "\u{2122}.com",          // a symbol with a mapping
    ];
    for input in unsupported {
        assert_eq!(domain_to_ascii(input), Err(ParseError::IdnaNotSupported), "input {input:?}");
    }
    assert_eq!(parse("http://b\u{fc}cher.de/x").as_deref(), Ok("http://xn--bcher-kva.de/x"));
    assert_eq!(parse("http://%E4%B8%AD%E5%9B%BD/").as_deref(), Ok("http://xn--fiqs8s/"));
    assert_eq!(parse("http://\u{627}\u{644}.com/"), Err(ParseError::IdnaNotSupported));
    assert_eq!(domain_to_unicode("xn--bcher-kva.de"), "b\u{fc}cher.de");
    assert_eq!(domain_to_unicode("example.com"), "example.com");
}

#[test]
fn encode_sets() {
    use EncodeSet::*;
    // Each row: a code point and the sets that contain it, from the smallest set.
    let table: [(char, &[EncodeSet]); 20] = [
        ('\u{1f}', &[C0Control, Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('\u{7f}', &[C0Control, Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('\u{e9}', &[C0Control, Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        (' ', &[Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('"', &[Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('<', &[Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('>', &[Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('`', &[Fragment, Path, Userinfo, Component, FormUrlencoded]),
        ('#', &[Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded]),
        ('\'', &[SpecialQuery, FormUrlencoded]),
        ('?', &[Path, Userinfo, Component, FormUrlencoded]),
        ('^', &[Path, Userinfo, Component, FormUrlencoded]),
        ('{', &[Path, Userinfo, Component, FormUrlencoded]),
        ('}', &[Path, Userinfo, Component, FormUrlencoded]),
        ('/', &[Userinfo, Component, FormUrlencoded]),
        ('@', &[Userinfo, Component, FormUrlencoded]),
        ('|', &[Userinfo, Component, FormUrlencoded]),
        ('%', &[Component, FormUrlencoded]),
        ('+', &[Component, FormUrlencoded]),
        ('!', &[FormUrlencoded]),
    ];
    let all = [C0Control, Fragment, Query, SpecialQuery, Path, Userinfo, Component, FormUrlencoded];
    for (c, sets) in table {
        for set in all {
            assert_eq!(set.contains(c), sets.contains(&set), "{c:?} in {set:?}");
        }
    }
    for c in "*-._0aZ".chars() {
        for set in all {
            assert!(!set.contains(c), "{c:?} in {set:?}");
        }
    }
    for c in ":;=[\\]".chars() {
        assert!(!Path.contains(c) && Userinfo.contains(c), "{c:?}");
    }
    for c in "$&,".chars() {
        assert!(!Userinfo.contains(c) && Component.contains(c), "{c:?}");
    }
    for c in "()~".chars() {
        assert!(!Component.contains(c) && FormUrlencoded.contains(c), "{c:?}");
    }
    assert_eq!(percent_encode("a b/\u{e9}", Path), "a%20b/%C3%A9");
    assert_eq!(percent_encode("a b/\u{e9}", Component), "a%20b%2F%C3%A9");
    assert_eq!(percent_decode(b"%41%4a%4A%zz%4"), b"AJJ%zz%4");
    assert_eq!(percent_decode(b"%"), b"%");
    assert_eq!(percent_decode(b"100%25"), b"100%");
    assert_eq!(percent_decode_to_string("%E2%82%AC%FF"), "\u{20ac}\u{fffd}");
}

#[test]
fn getters() {
    let url = Url::parse("https://user:pw@example.com:8443/a/b?x=1#top", None).unwrap();
    assert_eq!(url.href(), "https://user:pw@example.com:8443/a/b?x=1#top");
    assert_eq!(url.to_string(), url.href());
    assert_eq!(url.protocol(), "https:");
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.username(), "user");
    assert_eq!(url.password(), "pw");
    assert_eq!(url.host(), "example.com:8443");
    assert_eq!(url.hostname(), "example.com");
    assert_eq!(url.port(), "8443");
    assert_eq!(url.port_number(), Some(8443));
    assert_eq!(url.pathname(), "/a/b");
    assert_eq!(url.search(), "?x=1");
    assert_eq!(url.hash(), "#top");
    assert_eq!(url.query(), Some("x=1"));
    assert_eq!(url.fragment(), Some("top"));
    assert_eq!(url.origin().serialize(), "https://example.com:8443");
    assert_eq!(url.serialize(true), "https://user:pw@example.com:8443/a/b?x=1");
    assert_eq!(url.path(), &Path::List(vec!["a".to_string(), "b".to_string()]));
    assert!(url.is_special());

    let url: Url = "http://example.com/?#".parse().unwrap();
    assert_eq!(url.host(), "example.com");
    assert_eq!(url.port(), "");
    assert_eq!(url.port_or_default(), Some(80));
    assert_eq!(url.search(), "");
    assert_eq!(url.hash(), "");
    assert_eq!(url.query(), Some(""));
    assert_eq!(url.fragment(), Some(""));

    let url = Url::parse("mailto:a@b", None).unwrap();
    assert_eq!(url.host(), "");
    assert_eq!(url.hostname(), "");
    assert_eq!(url.pathname(), "a@b");
    assert_eq!(url.path(), &Path::Opaque("a@b".to_string()));
    assert!(!url.is_special());
}

/// Runs one setter on a URL and gives the new `href`.
fn set(href: &str, setter: &str, value: &str) -> String {
    let mut url = Url::parse(href, None).unwrap_or_else(|e| panic!("href {href:?}: {e}"));
    match setter {
        "protocol" => url.set_protocol(value),
        "username" => url.set_username(value),
        "password" => url.set_password(value),
        "host" => url.set_host(value),
        "hostname" => url.set_hostname(value),
        "port" => url.set_port(value),
        "pathname" => url.set_pathname(value),
        "search" => url.set_search(value),
        "hash" => url.set_hash(value),
        other => panic!("unknown setter {other}"),
    }
    url.href()
}

#[test]
fn setters() {
    let table = [
        // protocol
        ("http://example.net", "protocol", "https", "https://example.net/"),
        ("http://example.net", "protocol", "HTTPS:", "https://example.net/"),
        ("http://example.net", "protocol", "https:foo : bar", "https://example.net/"),
        ("a://example.net", "protocol", "b", "b://example.net"),
        ("http://example.net", "protocol", "b", "http://example.net/"),
        ("ssh://me@example.net", "protocol", "http", "ssh://me@example.net"),
        ("mailto:x", "protocol", "http", "mailto:x"),
        ("mailto:x", "protocol", "tel", "tel:x"),
        ("http://example.net:443", "protocol", "https", "https://example.net/"),
        ("http://example.net:21", "protocol", "ftp", "ftp://example.net/"),
        ("file://localhost/", "protocol", "http", "file:///"),
        ("file:///x", "protocol", "https", "file:///x"),
        ("http://test@example.net", "protocol", "file", "http://test@example.net/"),
        ("http://example.net:8080", "protocol", "file", "http://example.net:8080/"),
        ("http://example.net", "protocol", "file", "file://example.net/"),
        ("http://example.net", "protocol", "", "http://example.net/"),
        ("http://example.net", "protocol", "1http", "http://example.net/"),
        ("http://example.net", "protocol", "ht tp", "http://example.net/"),
        ("http://example.net", "protocol", "ws\n", "ws://example.net/"),
        // username
        ("http://example.net", "username", "me", "http://me@example.net/"),
        ("http://:secret@example.net", "username", "me", "http://me:secret@example.net/"),
        ("http://me@example.net", "username", "", "http://example.net/"),
        ("http://example.net", "username", "a:b@c/d", "http://a%3Ab%40c%2Fd@example.net/"),
        ("http://example.net", "username", "%c3%89t\u{e9}", "http://%c3%89t%C3%A9@example.net/"),
        ("file:///home", "username", "me", "file:///home"),
        ("mailto:x", "username", "me", "mailto:x"),
        ("foo:///x", "username", "me", "foo:///x"),
        ("foo://h/x", "username", "me", "foo://me@h/x"),
        // password
        ("http://example.net", "password", "secret", "http://:secret@example.net/"),
        ("http://me:secret@example.net", "password", "", "http://me@example.net/"),
        ("http://me@example.net", "password", "p w", "http://me:p%20w@example.net/"),
        ("file:///home", "password", "x", "file:///home"),
        // host
        ("http://example.net:8080/p", "host", "example.com", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com:81", "http://example.com:81/p"),
        ("http://example.net:8080/p", "host", "example.com:80", "http://example.com/p"),
        ("http://example.net:8080/p", "host", "example.com:", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com:8081stuff", "http://example.com:8081/p"),
        ("http://example.net:8080/p", "host", "example.com:65536", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com/stuff", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com?stuff", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com#stuff", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "host", "example.com\\stuff", "http://example.com:8080/p"),
        ("http://example.net/p", "host", "[::1]:9", "http://[::1]:9/p"),
        ("http://example.net/p", "host", "0x7F.1", "http://127.0.0.1/p"),
        ("http://example.net/p", "host", "a b", "http://example.net/p"),
        ("http://example.net/p", "host", "", "http://example.net/p"),
        ("http://example.net/p", "host", ":80", "http://example.net/p"),
        ("mailto:x", "host", "example.com", "mailto:x"),
        ("view-source+http://example.net/foo", "host", "", "view-source+http:///foo"),
        ("foo://u@example.net/foo", "host", "", "foo://u@example.net/foo"),
        ("foo://example.net:8/foo", "host", "", "foo://example.net:8/foo"),
        ("file://y/", "host", "x:123", "file://y/"),
        ("file://y/", "host", "loc%41lhost", "file:///"),
        ("file://y/", "host", "x", "file://x/"),
        ("file:///p", "host", "", "file:///p"),
        // hostname
        ("http://example.net:8080/p", "hostname", "example.com", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "hostname", "example.com:81", "http://example.net:8080/p"),
        ("http://example.net:8080/p", "hostname", "example.com/x", "http://example.com:8080/p"),
        ("http://example.net:8080/p", "hostname", "", "http://example.net:8080/p"),
        ("http://example.net/p", "hostname", "[::1]", "http://[::1]/p"),
        ("mailto:x", "hostname", "example.com", "mailto:x"),
        ("foo://h/p", "hostname", "", "foo:///p"),
        // port
        ("http://example.net", "port", "8080", "http://example.net:8080/"),
        ("http://example.net:8080", "port", "", "http://example.net/"),
        ("http://example.net:8080", "port", "80", "http://example.net/"),
        ("https://example.net:8080", "port", "443", "https://example.net/"),
        ("https://example.net", "port", "80", "https://example.net:80/"),
        ("http://example.net", "port", "8080stuff", "http://example.net:8080/"),
        ("http://example.net", "port", "8080/x", "http://example.net:8080/"),
        ("http://example.net:8080", "port", "stuff", "http://example.net:8080/"),
        ("http://example.net:8080", "port", "65536", "http://example.net:8080/"),
        ("http://example.net:8080", "port", "-1", "http://example.net:8080/"),
        ("http://example.net", "port", "0", "http://example.net:0/"),
        ("http://example.net", "port", "65535", "http://example.net:65535/"),
        ("file:///x", "port", "80", "file:///x"),
        ("mailto:x", "port", "80", "mailto:x"),
        ("foo://h/x", "port", "12", "foo://h:12/x"),
        // pathname
        ("http://example.net/a?q#f", "pathname", "/b/../c d", "http://example.net/c%20d?q#f"),
        ("http://example.net/a?q#f", "pathname", "b", "http://example.net/b?q#f"),
        ("http://example.net/a?q#f", "pathname", "", "http://example.net/?q#f"),
        ("http://example.net/a", "pathname", "/a?b#c", "http://example.net/a%3Fb%23c"),
        ("http://example.net/a", "pathname", "\\x\\y", "http://example.net/x/y"),
        ("http://example.net/a", "pathname", "/%2e%2e/x/%2E", "http://example.net/x/"),
        ("file:///a", "pathname", "\\x\\y", "file:///x/y"),
        ("foo://h/a", "pathname", "\\b", "foo://h/\\b"),
        ("mailto:x", "pathname", "/y", "mailto:x"),
        (
            "unix:/run/foo.socket?timeout=10",
            "pathname",
            "/var/log/../run/bar.socket",
            "unix:/var/run/bar.socket?timeout=10",
        ),
        ("foo:/a", "pathname", "", "foo:/"),
        ("foo:/a", "pathname", "//b", "foo:/.//b"),
        ("foo://h/a", "pathname", "", "foo://h"),
        // search
        ("http://example.net/#f", "search", "?a=b c", "http://example.net/?a=b%20c#f"),
        ("http://example.net/#f", "search", "a", "http://example.net/?a#f"),
        ("http://example.net/?q#f", "search", "", "http://example.net/#f"),
        ("http://example.net/?q#f", "search", "?", "http://example.net/?#f"),
        ("http://example.net/", "search", "a#b", "http://example.net/?a%23b"),
        ("http://example.net/", "search", "??a", "http://example.net/??a"),
        ("http://example.net/", "search", "it's", "http://example.net/?it%27s"),
        ("foo://h/", "search", "it's", "foo://h/?it's"),
        ("mailto:x", "search", "s=1", "mailto:x?s=1"),
        // hash
        ("http://example.net/", "hash", "#x y", "http://example.net/#x%20y"),
        ("http://example.net/", "hash", "x", "http://example.net/#x"),
        ("http://example.net/#f", "hash", "", "http://example.net/"),
        ("http://example.net/#f", "hash", "#", "http://example.net/#"),
        ("http://example.net/", "hash", "##a`b", "http://example.net/##a%60b"),
        ("mailto:x", "hash", "f", "mailto:x#f"),
        ("http://example.net/?q", "hash", "a?b#c", "http://example.net/?q#a?b#c"),
    ];
    for (href, setter, value, expected) in table {
        assert_eq!(set(href, setter, value), expected, "{href:?}.{setter} = {value:?}");
    }
}

#[test]
fn href_setter_and_record_setters() {
    let mut url = Url::parse("http://example.net/a", None).unwrap();
    assert_eq!(url.set_href("nonsense"), Err(ParseError::RelativeWithoutBase));
    assert_eq!(url.href(), "http://example.net/a");
    assert_eq!(url.set_href(" https://Example.com/x "), Ok(()));
    assert_eq!(url.href(), "https://example.com/x");
    url.set_query(Some("a=1"));
    url.set_fragment(Some("f"));
    assert_eq!(url.href(), "https://example.com/x?a=1#f");
    url.set_query(None);
    url.set_fragment(None);
    assert_eq!(url.href(), "https://example.com/x");
}

#[test]
fn origins() {
    let table = [
        ("http://example.com:80/x", "http://example.com"),
        ("http://example.com:8080/x", "http://example.com:8080"),
        ("https://user:pw@example.com/", "https://example.com"),
        ("ws://example.com/", "ws://example.com"),
        ("wss://example.com:444/", "wss://example.com:444"),
        ("ftp://example.com/", "ftp://example.com"),
        ("http://[::1]:81/", "http://[::1]:81"),
        ("http://127.1/", "http://127.0.0.1"),
        ("file:///x", "null"),
        ("data:text/plain,x", "null"),
        ("about:blank", "null"),
        ("foo://h/", "null"),
        ("blob:https://example.com/uuid", "https://example.com"),
        ("blob:http://example.com:81/uuid", "http://example.com:81"),
        ("blob:ftp://example.com/uuid", "null"),
        ("blob:uuid", "null"),
    ];
    for (input, expected) in table {
        let url = Url::parse(input, None).unwrap();
        assert_eq!(url.origin().serialize(), expected, "input {input:?}");
    }
    let origin = |s: &str| Url::parse(s, None).unwrap().origin();
    assert!(origin("http://a.com/x").same_origin(&origin("http://a.com:80/y")));
    assert!(!origin("http://a.com/").same_origin(&origin("https://a.com/")));
    assert!(!origin("http://a.com/").same_origin(&origin("http://a.com:81/")));
    assert!(!origin("http://a.com/").same_origin(&origin("http://b.a.com/")));
    assert!(!origin("data:,x").same_origin(&origin("data:,x")));
    assert!(origin("data:,x").is_opaque());
}

#[test]
fn sites() {
    let psl = |d: &str| matches!(d, "com" | "uk" | "co.uk" | "github.io");
    let reg = |h: &str| registrable_domain(&Host::parse(h, false).unwrap(), &psl);
    let table = [
        ("example.com", Some("example.com")),
        ("www.example.com", Some("example.com")),
        ("a.b.example.com", Some("example.com")),
        ("com", None),
        ("co.uk", None),
        ("example.co.uk", Some("example.co.uk")),
        ("www.example.co.uk", Some("example.co.uk")),
        ("user.github.io", Some("user.github.io")),
        ("github.io", None),
        ("example.test", Some("example.test")),
        ("a.example.test", Some("example.test")),
        ("localhost", None),
        ("www.example.com.", Some("example.com.")),
        ("127.0.0.1", None),
        ("[::1]", None),
    ];
    for (host, expected) in table {
        assert_eq!(reg(host).as_deref(), expected, "host {host:?}");
    }
    let origin = |s: &str| Url::parse(s, None).unwrap().origin();
    let table = [
        // (a, b, schemelessly same site, same site)
        ("https://a.example.com/", "https://b.example.com:8443/", true, true),
        ("https://a.example.com/", "http://b.example.com/", true, false),
        ("https://example.com/", "https://example.com/", true, true),
        ("https://a.co.uk/", "https://b.co.uk/", false, false),
        ("https://x.a.co.uk/", "https://y.a.co.uk/", true, true),
        ("https://a.github.io/", "https://b.github.io/", false, false),
        ("https://example.com/", "https://example.org/", false, false),
        ("http://127.0.0.1/", "http://127.0.0.1:81/", true, true),
        ("http://127.0.0.1/", "http://127.0.0.2/", false, false),
        ("http://localhost/", "http://localhost:3000/", true, true),
        ("http://com/", "http://com/", true, true),
        ("http://com/", "http://a.com/", false, false),
        ("data:,a", "data:,a", false, false),
        ("data:,a", "https://example.com/", false, false),
    ];
    for (a, b, schemeless, same) in table {
        assert_eq!(origin(a).schemelessly_same_site(&origin(b), &psl), schemeless, "{a} {b}");
        assert_eq!(origin(a).same_site(&origin(b), &psl), same, "{a} {b}");
        assert_eq!(origin(b).same_site(&origin(a), &psl), same, "{b} {a}");
    }
}

#[test]
fn urlencoded() {
    let pairs = |input: &str| parse_urlencoded(input.as_bytes());
    let owned = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    };
    let table: [(&str, &[(&str, &str)]); 10] = [
        ("a=1&b=2", &[("a", "1"), ("b", "2")]),
        ("a=1&&b&", &[("a", "1"), ("b", "")]),
        ("=e&f=g=h", &[("", "e"), ("f", "g=h")]),
        ("d=%E4%BD%A0+x", &[("d", "\u{4f60} x")]),
        ("a+b=c+d", &[("a b", "c d")]),
        ("a%2Bb=%26%3D", &[("a+b", "&=")]),
        ("%zz=%4", &[("%zz", "%4")]),
        ("x=%ff", &[("x", "\u{fffd}")]),
        ("", &[]),
        ("=", &[("", "")]),
    ];
    for (input, expected) in table {
        assert_eq!(pairs(input), owned(expected), "input {input:?}");
    }
    assert_eq!(serialize_urlencoded(&[("a b", "c&d"), ("\u{e9}", "*-._~!'()")]), "a+b=c%26d&%C3%A9=*-._%7E%21%27%28%29");
    assert_eq!(serialize_urlencoded(&[("a", ""), ("", "b")]), "a=&=b");
    assert_eq!(serialize_urlencoded::<&str, &str>(&[]), "");
    assert_eq!(urlencoded_encode("a+b %\n"), "a%2Bb+%25%0A");
    let round = owned(&[("k 1", "v&1=\u{20ac}"), ("k+2", "%41")]);
    assert_eq!(parse_urlencoded(serialize_urlencoded(&round).as_bytes()), round);
}
