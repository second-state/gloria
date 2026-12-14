//! The white space of the standards of the web.
//!
//! `str::trim` and `str::split_whitespace` of the standard library remove each Unicode White_Space character
//! (U+00A0, U+3000, U+0085, and others). The standards name smaller sets, and a page can see the difference.
//! `clippy.toml` forbids the Unicode functions. Use these sets:
//!
//! - ASCII white space (Infra; the attributes, tokens, and numbers of HTML): tab, LF, FF, CR, and space. The
//!   white space of CSS is the same set before the preprocessing of CSS Syntax. `str::trim_ascii`,
//!   `str::trim_ascii_start`, `str::trim_ascii_end`, and `str::split_ascii_whitespace` of the standard library
//!   use this set.
//! - HTTP whitespace (Fetch): tab, LF, CR, and space. [`trim_http`].
//! - HTTP tab or space (Fetch): [`trim_http_tab_space`].
//! - C0 control or space (URL): U+0000 to U+0020. [`trim_c0_space`].
//!
//! The Unicode White_Space property is `gloria_js::unicode::is_white_space`.

/// Removes the HTTP whitespace (tab, LF, CR, and space) at the start and at the end.
pub(crate) fn trim_http(s: &str) -> &str {
    s.trim_matches(crate::net::mime::is_http_whitespace)
}

/// Removes the HTTP tab or space at the start and at the end ("get, decode, and split" of Fetch).
pub(crate) fn trim_http_tab_space(s: &str) -> &str {
    s.trim_matches(['\t', ' '])
}

/// Removes the C0 control or space (U+0000 to U+0020) at the start and at the end, as the URL parser does.
pub(crate) fn trim_c0_space(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sets_are_ascii() {
        let text = "\u{A0}\u{3000}\u{85}\t\n\r a \t\n\r\u{85}\u{3000}\u{A0}";
        assert_eq!(text.trim_ascii(), text);
        assert_eq!(trim_http(text), text);
        assert_eq!(trim_c0_space(text), text);
        assert_eq!(trim_http(" \t\r\na\r\n\t "), "a");
        assert_eq!(trim_http_tab_space(" \t\na\n\t "), "\na\n");
        assert_eq!(trim_c0_space("\0\x01\x1f a\x0b\x1f"), "a");
        assert_eq!(" \x0c\ta\x0b".trim_ascii(), "a\x0b");
    }
}
