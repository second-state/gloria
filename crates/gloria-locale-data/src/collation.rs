//! Collation defaults. Not implemented yet: each lookup gives "no data".

use gloria_js::locale_data::*;

pub fn collation(_locale: &str) -> Option<CollationData> {
    None
}
