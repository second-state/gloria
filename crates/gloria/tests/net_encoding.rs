//! Tests for `gloria::net::encoding` (the Encoding Standard and the prescan of the HTML Standard).

use gloria::net::encoding::*;

const UTF8: Option<EncodingLookup> = Some(EncodingLookup::Supported(Encoding::Utf8));
const W1252: Option<EncodingLookup> = Some(EncodingLookup::Supported(Encoding::Windows1252));
const GBK: Option<EncodingLookup> = Some(EncodingLookup::NotSupported("GBK"));

#[test]
fn labels() {
    let supported = [
        ("utf-8", Encoding::Utf8),
        ("UTF8", Encoding::Utf8),
        (" \t\n\x0c\rUtf-8 ", Encoding::Utf8),
        ("unicode-1-1-utf-8", Encoding::Utf8),
        ("x-unicode20utf8", Encoding::Utf8),
        ("iso-8859-1", Encoding::Windows1252),
        ("ISO_8859-1:1987", Encoding::Windows1252),
        ("latin1", Encoding::Windows1252),
        ("l1", Encoding::Windows1252),
        ("ascii", Encoding::Windows1252),
        ("us-ascii", Encoding::Windows1252),
        ("ansi_x3.4-1968", Encoding::Windows1252),
        ("windows-1252", Encoding::Windows1252),
        ("cp1252", Encoding::Windows1252),
        ("x-cp1252", Encoding::Windows1252),
        ("utf-16", Encoding::Utf16Le),
        ("utf-16le", Encoding::Utf16Le),
        ("unicode", Encoding::Utf16Le),
        ("ucs-2", Encoding::Utf16Le),
        ("utf-16be", Encoding::Utf16Be),
        ("unicodefffe", Encoding::Utf16Be),
    ];
    for (label, expected) in supported {
        assert_eq!(encoding_for_label(label), Some(EncodingLookup::Supported(expected)), "label {label:?}");
    }
    let unsupported = [
        ("gbk", "GBK"),
        ("GB2312", "GBK"),
        ("chinese", "GBK"),
        ("x-gbk", "GBK"),
        ("gb18030", "gb18030"),
        ("big5", "Big5"),
        ("Big5-HKSCS", "Big5"),
        ("shift_jis", "Shift_JIS"),
        ("sjis", "Shift_JIS"),
        ("windows-31j", "Shift_JIS"),
        ("euc-jp", "EUC-JP"),
        ("iso-2022-jp", "ISO-2022-JP"),
        ("euc-kr", "EUC-KR"),
        ("ks_c_5601-1987", "EUC-KR"),
        ("windows-949", "EUC-KR"),
        ("iso-8859-2", "ISO-8859-2"),
        ("latin2", "ISO-8859-2"),
        ("iso-8859-5", "ISO-8859-5"),
        ("iso-8859-8-i", "ISO-8859-8-I"),
        ("logical", "ISO-8859-8-I"),
        ("iso-8859-9", "windows-1254"),
        ("latin5", "windows-1254"),
        ("iso-8859-11", "windows-874"),
        ("tis-620", "windows-874"),
        ("iso-8859-15", "ISO-8859-15"),
        ("koi8-r", "KOI8-R"),
        ("koi8-u", "KOI8-U"),
        ("windows-1250", "windows-1250"),
        ("windows-1251", "windows-1251"),
        ("cp1256", "windows-1256"),
        ("macintosh", "macintosh"),
        ("x-mac-cyrillic", "x-mac-cyrillic"),
        ("ibm866", "IBM866"),
        ("iso-2022-kr", "replacement"),
        ("hz-gb-2312", "replacement"),
        ("x-user-defined", "x-user-defined"),
    ];
    for (label, name) in unsupported {
        let found = encoding_for_label(label);
        assert_eq!(found, Some(EncodingLookup::NotSupported(name)), "label {label:?}");
        assert_eq!(found.unwrap().name(), name);
    }
    for label in ["", "utf-7", "utf-32", "iso-8859-12", "utf 8", "u\u{a0}tf-8", "\u{a0}utf-8", "none", "utf-8\0"] {
        assert_eq!(encoding_for_label(label), None, "label {label:?}");
    }
    assert_eq!(Encoding::Utf8.name(), "UTF-8");
    assert_eq!(Encoding::Utf16Be.name(), "UTF-16BE");
    assert_eq!(Encoding::Utf16Le.name(), "UTF-16LE");
    assert_eq!(Encoding::Windows1252.name(), "windows-1252");
    assert_eq!(UTF8.unwrap().name(), "UTF-8");
}

#[test]
fn utf8() {
    // (bytes, result). The invalid sequences are the cases of the Unicode Standard, table 3-8,
    // and of the Encoding Standard: one U+FFFD for each maximal subpart.
    let table: [(&[u8], &str); 22] = [
        (b"", ""),
        (b"abc", "abc"),
        (b"\xE4\xBD\xA0\xE5\xA5\xBD", "\u{4f60}\u{597d}"),
        (b"\xF0\x9F\x98\x80", "\u{1f600}"),
        (b"\xFF", "\u{fffd}"),
        (b"a\x80b", "a\u{fffd}b"),
        (b"\xC0\xAF", "\u{fffd}\u{fffd}"),
        (b"\xC1\xBF", "\u{fffd}\u{fffd}"),
        (b"\xE0\x80\xAF", "\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xE0\xA0", "\u{fffd}"),
        (b"\xE4\xBD", "\u{fffd}"),
        (b"\xE4\xBDa", "\u{fffd}a"),
        (b"\xED\xA0\x80", "\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xF0\x9F\x98", "\u{fffd}"),
        (b"\xF0\x9F\x98a", "\u{fffd}a"),
        (b"\xF0\x80\x80\x80", "\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xF4\x90\x80\x80", "\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xF5\x80", "\u{fffd}\u{fffd}"),
        (b"\x61\xF1\x80\x80\xE1\x80\xC2\x62\x80\x63\x80\xBF\x64", "a\u{fffd}\u{fffd}\u{fffd}b\u{fffd}c\u{fffd}\u{fffd}d"),
        (b"\xC2\xA9\xC2", "\u{a9}\u{fffd}"),
        (b"\xEF\xBF\xBD", "\u{fffd}"),
        (b"\x00\x7F", "\0\u{7f}"),
    ];
    for (bytes, expected) in table {
        assert_eq!(utf8_decode_without_bom(bytes), expected, "bytes {bytes:x?}");
        assert_eq!(decode_without_bom_handling(bytes, Encoding::Utf8), expected, "bytes {bytes:x?}");
        let valid = !expected.contains('\u{fffd}') || bytes == b"\xEF\xBF\xBD";
        assert_eq!(utf8_decode_without_bom_or_fail(bytes).is_some(), valid, "bytes {bytes:x?}");
    }
    assert_eq!(utf8_decode(b"\xEF\xBB\xBFabc"), "abc");
    assert_eq!(utf8_decode(b"abc"), "abc");
    assert_eq!(utf8_decode(b"\xEF\xBB\xBF\xEF\xBB\xBFabc"), "\u{feff}abc");
    assert_eq!(utf8_decode_without_bom(b"\xEF\xBB\xBFabc"), "\u{feff}abc");
    assert_eq!(utf8_decode_without_bom_or_fail(b"\xEF\xBB\xBFabc").as_deref(), Some("\u{feff}abc"));
}

#[test]
fn utf16() {
    let table: [(&[u8], &str); 12] = [
        (b"", ""),
        (b"a\0b\0", "ab"),
        (&[0x60, 0x4F, 0x7D, 0x59], "\u{4f60}\u{597d}"),
        (&[0x3D, 0xD8, 0x00, 0xDE], "\u{1f600}"),
        (&[0x3D, 0xD8], "\u{fffd}"),
        (&[0x3D, 0xD8, 0x61, 0x00], "\u{fffd}a"),
        (&[0x00, 0xDE, 0x61, 0x00], "\u{fffd}a"),
        (&[0x3D, 0xD8, 0x3D, 0xD8, 0x00, 0xDE], "\u{fffd}\u{1f600}"),
        (&[0x61, 0x00, 0x62], "a\u{fffd}"),
        (&[0x61], "\u{fffd}"),
        (&[0x3D, 0xD8, 0x00], "\u{fffd}"),
        (&[0xFF, 0xFE, 0x61, 0x00], "\u{feff}a"),
    ];
    for (le, expected) in table {
        assert_eq!(decode_without_bom_handling(le, Encoding::Utf16Le), expected, "bytes {le:x?}");
        // The same code units in the other byte order.
        let mut be = le.to_vec();
        for pair in be.as_chunks_mut::<2>().0 {
            pair.swap(0, 1);
        }
        assert_eq!(decode_without_bom_handling(&be, Encoding::Utf16Be), expected, "bytes {be:x?}");
    }
}

#[test]
fn windows_1252() {
    let all: Vec<u8> = (0..=255).collect();
    let decoded: Vec<char> = decode_without_bom_handling(&all, Encoding::Windows1252).chars().collect();
    assert_eq!(decoded.len(), 256);
    for (byte, c) in decoded.iter().enumerate() {
        if !(0x80..=0x9f).contains(&byte) {
            assert_eq!(*c as usize, byte);
        }
    }
    let high: String = decoded[0x80..0xA0].iter().collect();
    assert_eq!(
        high,
        "\u{20AC}\u{81}\u{201A}\u{192}\u{201E}\u{2026}\u{2020}\u{2021}\u{2C6}\u{2030}\u{160}\u{2039}\u{152}\u{8D}\u{17D}\u{8F}\
         \u{90}\u{2018}\u{2019}\u{201C}\u{201D}\u{2022}\u{2013}\u{2014}\u{2DC}\u{2122}\u{161}\u{203A}\u{153}\u{9D}\u{17E}\u{178}"
    );
    assert_eq!(decode_without_bom_handling(b"caf\xE9 \x93x\x94 \x80", Encoding::Windows1252), "caf\u{e9} \u{201c}x\u{201d} \u{20ac}");
}

#[test]
fn bom_and_decode() {
    assert_eq!(sniff_bom(b"\xEF\xBB\xBFx"), Some((Encoding::Utf8, 3)));
    assert_eq!(sniff_bom(b"\xFE\xFF\0x"), Some((Encoding::Utf16Be, 2)));
    assert_eq!(sniff_bom(b"\xFF\xFEx\0"), Some((Encoding::Utf16Le, 2)));
    for bytes in [&b""[..], b"\xEF\xBB", b"\xFE", b"\xFF", b"abc", b"\xBF\xBB\xEF"] {
        assert_eq!(sniff_bom(bytes), None, "bytes {bytes:x?}");
    }
    // The byte order mark wins over the fallback encoding.
    let table: [(&[u8], Encoding, &str, Encoding); 7] = [
        (b"\xEF\xBB\xBFcaf\xC3\xA9", Encoding::Windows1252, "caf\u{e9}", Encoding::Utf8),
        (b"\xFF\xFEa\0", Encoding::Utf8, "a", Encoding::Utf16Le),
        (b"\xFE\xFF\0a", Encoding::Utf8, "a", Encoding::Utf16Be),
        (b"caf\xE9", Encoding::Windows1252, "caf\u{e9}", Encoding::Windows1252),
        (b"caf\xE9", Encoding::Utf8, "caf\u{fffd}", Encoding::Utf8),
        (b"a\0", Encoding::Utf16Le, "a", Encoding::Utf16Le),
        (b"", Encoding::Utf8, "", Encoding::Utf8),
    ];
    for (bytes, fallback, text, used) in table {
        assert_eq!(decode(bytes, fallback), (text.to_string(), used), "bytes {bytes:x?}");
    }
}

#[test]
fn meta_content() {
    let table = [
        ("text/html; charset=utf-8", Some("utf-8")),
        ("text/html;charset=GBK", Some("GBK")),
        ("charset=gbk", Some("gbk")),
        ("CHARSET = gbk ; x", Some("gbk")),
        ("text/html; charset=\"gbk\"", Some("gbk")),
        ("text/html; charset='gb 2312' x", Some("gb 2312")),
        ("text/html; charset=\"gbk", None),
        ("text/html; charset='gbk", None),
        ("text/html; charset=gbk;foo", Some("gbk")),
        ("text/html; charset=gbk foo", Some("gbk")),
        ("text/html; charset", None),
        ("text/html; charset=", None),
        ("text/html; charset gbk; charset=big5", Some("big5")),
        ("charsetcharset=x", Some("x")),
        ("xcharset=x", Some("x")),
        ("text/html", None),
        ("", None),
        ("charset=\u{e9}t\u{e9} x", Some("\u{e9}t\u{e9}")),
        ("charset=;", Some("")),
    ];
    for (content, expected) in table {
        assert_eq!(extract_charset_from_meta_content(content).as_deref(), expected, "content {content:?}");
    }
}

#[test]
fn prescan() {
    let table: [(&str, Option<EncodingLookup>); 43] = [
        ("<meta charset=utf-8>", UTF8),
        ("<META CHARSET=\"GBK\">", GBK),
        ("<meta charset='gb2312'>", GBK),
        ("<meta charset = gbk >", GBK),
        ("<meta charset=gbk/>", None),
        ("<meta charset=\"gbk\"/>", GBK),
        ("<meta/charset=gbk>", GBK),
        ("<!DOCTYPE html><html><head><title>x</title><meta charset=gbk></head>", GBK),
        ("<meta http-equiv=\"Content-Type\" content=\"text/html; charset=gb2312\">", GBK),
        ("<meta content=\"text/html; charset=gbk\" http-equiv=content-type>", GBK),
        ("<meta content=\"text/html; charset=gbk\">", None),
        ("<meta http-equiv=refresh content=\"0; charset=gbk\">", None),
        ("<meta http-equiv=content-type content=\"text/html\">", None),
        ("<meta name=x content='charset=gbk'><meta charset=big5>", Some(EncodingLookup::NotSupported("Big5"))),
        ("<meta charset=bogus><meta charset=gbk>", GBK),
        ("<meta charset=bogus content='charset=gbk' http-equiv=content-type>", None),
        ("<meta content='charset=gbk' charset=utf-8>", UTF8),
        ("<meta charset=gbk charset=utf-8>", GBK),
        ("<meta charset=utf-16>", UTF8),
        ("<meta charset=utf-16be>", UTF8),
        ("<meta charset=x-user-defined>", W1252),
        ("<meta charset=iso-8859-1>", W1252),
        ("<!-- <meta charset=gbk> --><meta charset=utf-8>", UTF8),
        ("<!--><meta charset=gbk>", GBK),
        ("<!---><meta charset=gbk>", GBK),
        ("<!-- <meta charset=gbk>", None),
        ("<script src=\"a>b\" data-x='<meta charset=gbk>'></script><meta charset=utf-8>", UTF8),
        ("<p title=<meta charset=gbk>>", None),
        ("</p x='<meta charset=gbk>'><meta charset=utf-8>", UTF8),
        ("<!foo <meta charset=gbk> ><meta charset=utf-8>", UTF8),
        ("<?php <meta charset=gbk> ?><meta charset=utf-8>", UTF8),
        ("</ <meta charset=gbk>", None),
        ("< meta charset=gbk>", None),
        ("<metax charset=gbk>", None),
        ("<meta", None),
        ("<meta charset=gbk", None),
        ("<meta charset=", None),
        ("", None),
        ("plain text, charset=gbk", None),
        ("<a b=c d e = f g='h' i=\"j\"><meta charset=gbk>", GBK),
        ("<meta\tcharset\n=\x0cgbk\r>", GBK),
        ("<meta = charset=gbk>", GBK),
        ("<meta x charset=gbk>", GBK),
    ];
    for (input, expected) in table {
        assert_eq!(prescan_meta_charset(input.as_bytes()), expected, "input {input:?}");
    }
    // Bytes that are not ASCII do not stop the prescan.
    assert_eq!(prescan_meta_charset(b"<title>\xD6\xD0\xCE\xC4</title><meta charset=gbk>"), GBK);
}

#[test]
fn prescan_xml_declaration() {
    let table: [(&[u8], Option<EncodingLookup>); 11] = [
        (b"<?xml version=\"1.0\" encoding=\"gbk\"?><html>", GBK),
        (b"<?xml version='1.0' encoding = 'UTF-8' ?>", UTF8),
        (b"<?xml encoding=\"utf-16\"?>", UTF8),
        (b"<?xml encoding=\"bogus\"?>", None),
        (b"<?xml encoding=gbk?>", None),
        (b"<?xml encoding=\"gbk\"", None),
        (b"<?xml version=\"1.0\"?>", None),
        (b" <?xml encoding=\"gbk\"?>", None),
        // A meta element wins over the XML declaration.
        (b"<?xml encoding=\"gbk\"?><meta charset=utf-8>", UTF8),
        (b"<\0?\0x\0m\0l\0", Some(EncodingLookup::Supported(Encoding::Utf16Le))),
        (b"\0<\0?\0x\0m\0l", Some(EncodingLookup::Supported(Encoding::Utf16Be))),
    ];
    for (input, expected) in table {
        assert_eq!(prescan_meta_charset(input), expected, "input {:?}", String::from_utf8_lossy(input));
    }
}
