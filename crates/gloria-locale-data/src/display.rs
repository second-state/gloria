//! Display names. Not implemented yet: each lookup gives "no data".

use gloria_js::locale_data::*;

pub fn display_name(_locale: &str, _kind: DisplayNameKind, _width: Width, _code: &str) -> Option<String> {
    None
}

pub fn display_patterns(_locale: &str) -> Option<DisplayPatterns> {
    None
}
