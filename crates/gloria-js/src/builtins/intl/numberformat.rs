//! `Intl.NumberFormat`. Not implemented yet.

use super::*;

/// The internal slots of an `Intl.NumberFormat` object.
pub struct NumberFormat {}

pub fn install(_vm: &mut Vm, _intl: ObjId) {}

/// The simple unit identifiers that ECMA-402 sanctions (table 2 of the specification).
pub static SANCTIONED_UNITS: [&str; 45] = [
    "acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce", "foot", "gallon", "gigabit", "gigabyte", "gram", "hectare",
    "hour", "inch", "kilobit", "kilobyte", "kilogram", "kilometer", "liter", "megabit", "megabyte", "meter", "microsecond", "mile", "mile-scandinavian",
    "milliliter", "millimeter", "millisecond", "minute", "month", "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone", "terabit",
    "terabyte", "week", "yard", "year",
];

/// The numbering systems that the engine can format: the systems with simple digits.
pub fn numbering_systems() -> Vec<&'static str> {
    vec!["latn"]
}
