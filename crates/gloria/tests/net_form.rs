//! Tests for `gloria::net::form` (the form submission encodings of the HTML Standard).

use gloria::net::form::*;
use gloria::net::url::Url;

fn url(s: &str) -> Url {
    Url::parse(s, None).unwrap()
}

fn login() -> Vec<Entry> {
    vec![Entry::text("user", "dragon"), Entry::text("pass word", "a&b=c \u{4f60}"), Entry::text("remember", "")]
}

#[test]
fn newlines() {
    let table = [
        ("", ""),
        ("abc", "abc"),
        ("a\nb", "a\r\nb"),
        ("a\rb", "a\r\nb"),
        ("a\r\nb", "a\r\nb"),
        ("\n\r", "\r\n\r\n"),
        ("\r\r\n\n", "\r\n\r\n\r\n"),
        ("a\n", "a\r\n"),
        ("\r", "\r\n"),
    ];
    for (input, expected) in table {
        assert_eq!(normalize_newlines(input), expected, "input {input:?}");
    }
}

#[test]
fn pairs_and_urlencoded() {
    let entries = vec![
        Entry::text("a\nb", "c\rd"),
        Entry::file("up\nload", "my file.txt", "text/plain", b"data"),
        Entry::text("e", "x+y"),
    ];
    let pairs = name_value_pairs(&entries);
    assert_eq!(
        pairs,
        [
            ("a\r\nb".to_string(), "c\r\nd".to_string()),
            ("up\r\nload".to_string(), "my file.txt".to_string()),
            ("e".to_string(), "x+y".to_string())
        ]
    );
    assert_eq!(encode_urlencoded(&entries), "a%0D%0Ab=c%0D%0Ad&up%0D%0Aload=my+file.txt&e=x%2By");
    assert_eq!(encode_urlencoded(&login()), "user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember=");
    assert_eq!(encode_urlencoded(&[]), "");
}

#[test]
fn text_plain() {
    assert_eq!(encode_text_plain(&login()), "user=dragon\r\npass word=a&b=c \u{4f60}\r\nremember=\r\n");
    let entries = [Entry::text("m", "line1\nline2"), Entry::file("f", "a.bin", "", b"\0")];
    assert_eq!(encode_text_plain(&entries), "m=line1\r\nline2\r\nf=a.bin\r\n");
    assert_eq!(encode_text_plain(&[]), "");
}

#[test]
fn multipart() {
    let entries = [
        Entry::text("field", "value\nwith newline"),
        Entry::text("quo\"te\r\nname", "\u{e9}"),
        Entry::file("upload", "we\"ird\nname.png", "image/png", &[0x89, b'P', b'N', b'G', b'\n']),
        Entry::file("empty", "", "", b""),
    ];
    let body = encode_multipart(&entries, "XYZ");
    let mut expected: Vec<u8> = Vec::new();
    expected.extend_from_slice(b"--XYZ\r\nContent-Disposition: form-data; name=\"field\"\r\n\r\nvalue\r\nwith newline\r\n");
    expected.extend_from_slice(
        "--XYZ\r\nContent-Disposition: form-data; name=\"quo%22te%0D%0Aname\"\r\n\r\n\u{e9}\r\n".as_bytes(),
    );
    expected.extend_from_slice(
        b"--XYZ\r\nContent-Disposition: form-data; name=\"upload\"; filename=\"we%22ird%0Aname.png\"\r\nContent-Type: image/png\r\n\r\n",
    );
    expected.extend_from_slice(&[0x89, b'P', b'N', b'G', b'\n']);
    expected.extend_from_slice(b"\r\n");
    expected.extend_from_slice(
        b"--XYZ\r\nContent-Disposition: form-data; name=\"empty\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n",
    );
    expected.extend_from_slice(b"--XYZ--\r\n");
    assert_eq!(body, expected);
    assert_eq!(encode_multipart(&[], "b"), b"--b--\r\n");

    let escapes = [("plain", "plain"), ("a\"b", "a%22b"), ("a\r\nb", "a%0D%0Ab"), ("100%", "100%"), ("a\\b;c", "a\\b;c")];
    for (input, expected) in escapes {
        assert_eq!(escape_multipart_name(input), expected, "input {input:?}");
    }
}

#[test]
fn boundary() {
    let mut n = 0u32;
    let mut counter = || {
        n += 1;
        n * 7
    };
    let boundary = generate_boundary(&mut counter);
    assert_eq!(boundary.len(), "----GloriaFormBoundary".len() + 16);
    assert!(boundary.starts_with("----GloriaFormBoundary"));
    assert!(boundary[22..].bytes().all(|b| b.is_ascii_alphanumeric()));
    assert_eq!(&boundary[22..], "HOVcjqx4BIPWdkry");
    let mut max = || u32::MAX;
    assert!(generate_boundary(&mut max)[22..].bytes().all(|b| b.is_ascii_alphanumeric()));
}

#[test]
fn attributes() {
    let methods = [
        ("", Some(FormMethod::Get)),
        ("get", Some(FormMethod::Get)),
        ("POST", Some(FormMethod::Post)),
        ("Post", Some(FormMethod::Post)),
        ("put", Some(FormMethod::Get)),
        ("DIALOG", None),
    ];
    for (value, expected) in methods {
        assert_eq!(FormMethod::from_attribute(value), expected, "value {value:?}");
    }
    let enctypes = [
        ("", FormEnctype::Urlencoded),
        ("application/x-www-form-urlencoded", FormEnctype::Urlencoded),
        ("MULTIPART/form-data", FormEnctype::Multipart),
        ("text/plain", FormEnctype::TextPlain),
        ("application/json", FormEnctype::Urlencoded),
    ];
    for (value, expected) in enctypes {
        assert_eq!(FormEnctype::from_attribute(value), expected, "value {value:?}");
    }
}

#[test]
fn submission_get() {
    // (action, expected URL): GET replaces the query and keeps the fragment.
    let table = [
        ("http://portal.test/login", "http://portal.test/login?user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember="),
        ("https://portal.test/login?old=1#top", "https://portal.test/login?user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember=#top"),
        ("file:///search.html?x", "file:///search.html?user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember="),
        ("data:text/html,x?y", "data:text/html,x?user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember="),
        ("ftp://host/file?x", "ftp://host/file?x"),
        ("javascript:go()", "javascript:go()"),
        ("mailto:a@b?subject=s", "mailto:a@b?user=dragon&pass%20word=a%26b%3Dc%20%E4%BD%A0&remember="),
    ];
    for (action, expected) in table {
        for enctype in [FormEnctype::Urlencoded, FormEnctype::Multipart, FormEnctype::TextPlain] {
            let submission = build_submission(&url(action), FormMethod::Get, enctype, &login(), "B");
            assert_eq!(submission.url.href(), expected, "action {action}");
            assert_eq!(submission.method, FormMethod::Get);
            assert_eq!(submission.body, None);
        }
    }
    // An empty entry list gives an empty query.
    let submission = build_submission(&url("http://h/p?q"), FormMethod::Get, FormEnctype::Urlencoded, &[], "B");
    assert_eq!(submission.url.href(), "http://h/p?");
}

#[test]
fn submission_post() {
    let action = url("http://portal.test/login?next=1#f");
    let s = build_submission(&action, FormMethod::Post, FormEnctype::Urlencoded, &login(), "B");
    assert_eq!(s.url.href(), "http://portal.test/login?next=1#f");
    assert_eq!(s.method, FormMethod::Post);
    let body = s.body.unwrap();
    assert_eq!(body.content_type, "application/x-www-form-urlencoded");
    assert_eq!(body.bytes, b"user=dragon&pass+word=a%26b%3Dc+%E4%BD%A0&remember=");

    let s = build_submission(&action, FormMethod::Post, FormEnctype::Multipart, &login(), "B0");
    let body = s.body.unwrap();
    assert_eq!(body.content_type, "multipart/form-data; boundary=B0");
    assert_eq!(body.bytes, encode_multipart(&login(), "B0"));

    let s = build_submission(&action, FormMethod::Post, FormEnctype::TextPlain, &login(), "B");
    let body = s.body.unwrap();
    assert_eq!(body.content_type, "text/plain");
    assert_eq!(body.bytes, encode_text_plain(&login()).into_bytes());

    // POST to a scheme without a body: the navigation goes to the action URL.
    for action in ["ftp://host/file?x", "javascript:go()", "data:text/html,x?y", "file:///a?b"] {
        let s = build_submission(&url(action), FormMethod::Post, FormEnctype::Urlencoded, &login(), "B");
        assert_eq!((s.url.href().as_str(), s.method, s.body), (action, FormMethod::Get, None));
    }

    // Mail as body.
    let entries = [Entry::text("a", "1 2"), Entry::text("b", "x\ny")];
    let table = [
        ("mailto:a@b", FormEnctype::Urlencoded, "mailto:a@b?body=a=1+2&b=x%0D%0Ay"),
        ("mailto:a@b?subject=s", FormEnctype::Multipart, "mailto:a@b?subject=s&body=a=1+2&b=x%0D%0Ay"),
        ("mailto:a@b?", FormEnctype::TextPlain, "mailto:a@b?body=a=1%202%0D%0Ab=x%0D%0Ay%0D%0A"),
    ];
    for (action, enctype, expected) in table {
        let s = build_submission(&url(action), FormMethod::Post, enctype, &entries, "B");
        assert_eq!((s.url.href().as_str(), s.method, s.body), (expected, FormMethod::Get, None));
    }
}
