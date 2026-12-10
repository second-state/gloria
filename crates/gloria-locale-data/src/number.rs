//! Number symbols and patterns, currencies, and units. Not implemented yet: each lookup gives "no data".

use gloria_js::locale_data::*;

pub fn numbers(_locale: &str, _numbering_system: &str) -> Option<NumberData> {
    None
}

pub fn currency(_locale: &str, _currency: &str) -> Option<CurrencyData> {
    None
}

pub fn unit(_locale: &str, _unit: &str, _width: Width) -> Option<UnitData> {
    None
}
