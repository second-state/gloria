//! `Intl.PluralRules`, and the interpreter for plural rule conditions.
//!
//! The host gives the rules of a locale as conditions in the syntax of UTS 35, part 3, section 5.1 (`PluralData`).
//! The engine has no rules of its own, except the root data (`PluralData::root`).
//!
//! For other services:
//! - `Operands::from_digits(int, frac, exponent)` makes the plural operands from the digits that a number format shows.
//! - `select(rules, &operands)` gives the category of the first rule that is true, or `other`.
//! - `Formatter::plural_category(&num, ordinal)` (numberformat) does the two steps for a value.

use std::rc::Rc;

use super::data::{PluralCategory, PluralData};
use super::numberformat::{self, Formatter, Notation, Num, Settings};
use super::*;

const PROTO: &str = "IntlPluralRulesPrototype";

/// The plural operands of a number (UTS 35, part 3, section 5.1.1). A large integer keeps its last 18 digits
/// and stays larger than all numbers in a rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operands {
    /// The integer digits.
    pub i: u64,
    /// The number of visible fraction digits, with and without trailing zeros.
    pub v: u64,
    pub w: u64,
    /// The visible fraction digits as an integer, with and without trailing zeros.
    pub f: u64,
    pub t: u64,
    /// The exponent of the compact notation.
    pub e: u64,
}

fn digits_value(text: &str) -> u64 {
    const LIMIT: usize = 18;
    let trimmed = text.trim_start_matches('0');
    if trimmed.len() > LIMIT {
        let tail: u64 = trimmed[trimmed.len() - LIMIT..].parse().unwrap_or(0);
        return 1_000_000_000_000_000_000 + tail;
    }
    trimmed.parse().unwrap_or(0)
}

impl Operands {
    /// The operands of a number from its ASCII digits before and after the decimal point.
    /// `exponent` is the exponent of the compact notation: the operands are those of `int.frac` times ten to this exponent.
    pub fn from_digits(int: &str, frac: &str, exponent: i32) -> Operands {
        let shift = exponent.max(0) as usize;
        let mut int = int.to_string();
        int.extend(frac.chars().chain(std::iter::repeat('0')).take(shift));
        let frac = frac.get(shift..).unwrap_or("");
        let int = int.as_str();
        let short = frac.trim_end_matches('0');
        Operands { i: digits_value(int), v: frac.len() as u64, w: short.len() as u64, f: digits_value(frac), t: digits_value(short), e: exponent.max(0) as u64 }
    }

    /// The value of an operand. `None` for `n` when the number is not an integer: such a number matches no value.
    fn get(&self, name: &str) -> Option<u64> {
        match name {
            "n" => (self.t == 0).then_some(self.i),
            "i" => Some(self.i),
            "v" => Some(self.v),
            "w" => Some(self.w),
            "f" => Some(self.f),
            "t" => Some(self.t),
            "c" | "e" => Some(self.e),
            _ => None,
        }
    }
}

/// Evaluate one relation: `operand [% number] (= | !=) range[,range]*`. A relation that the engine cannot read is false.
fn relation(text: &str, operands: &Operands) -> bool {
    let (left, right, negate) = match text.split_once("!=") {
        Some((l, r)) => (l, r, true),
        None => match text.split_once('=') {
            Some((l, r)) => (l, r, false),
            None => return false,
        },
    };
    let (name, modulus) = match left.split_once('%') {
        Some((n, m)) => (n.trim(), m.trim().parse::<u64>().ok()),
        None => (left.trim(), None),
    };
    if left.contains('%') && modulus.is_none_or(|m| m == 0) {
        return false;
    }
    let value = operands.get(name).map(|v| modulus.map_or(v, |m| v % m));
    let found = value.is_some_and(|v| {
        right.split(',').any(|range| {
            let (low, high) = range.split_once("..").unwrap_or((range, range));
            matches!((low.trim().parse::<u64>(), high.trim().parse::<u64>()), (Ok(l), Ok(h)) if l <= v && v <= h)
        })
    });
    found != negate
}

/// Evaluate a condition: relations joined with `and`, and these groups joined with `or`.
pub fn condition(text: &str, operands: &Operands) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.split(|w| *w == "or").any(|group| !group.is_empty() && group.split(|w| *w == "and").all(|rel| relation(&rel.concat(), operands)))
}

/// The category of the first rule whose condition is true, or `other`.
pub fn select(rules: &[(PluralCategory, String)], operands: &Operands) -> PluralCategory {
    rules.iter().find(|(_, rule)| condition(rule, operands)).map_or(PluralCategory::Other, |(c, _)| *c)
}

/// The internal slots of an `Intl.PluralRules` object.
pub struct PluralRules {
    pub locale: String,
    pub ordinal: bool,
    /// The number format that gives the digits: its digit options and its notation are the options of the object.
    pub format: Rc<Formatter>,
}

impl Default for PluralRules {
    fn default() -> Self {
        PluralRules { locale: String::new(), ordinal: false, format: Rc::new(numberformat::build_root()) }
    }
}

impl PluralRules {
    fn rules(&self) -> &PluralData {
        &self.format.plural
    }

    fn select(&self, x: f64) -> PluralCategory {
        self.format.plural_category(&Num::from_f64(x), self.ordinal)
    }
}

fn this_rules<'a>(vm: &'a mut Vm, this: Value, method: &str) -> JsResult<&'a PluralRules> {
    if !matches!(intl_data(vm, this), Some(IntlData::PluralRules(_))) {
        return vm.type_err(&format!("Intl.PluralRules.prototype.{method} called on an object that is not an Intl.PluralRules"));
    }
    match intl_data(vm, this) {
        Some(IntlData::PluralRules(p)) => Ok(p),
        _ => unreachable!(),
    }
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.PluralRules must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::PluralRules(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = coerce_options(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let ordinal = string_option(vm, options, "type", &["cardinal", "ordinal"])?.as_deref() == Some("ordinal");
    let notation = string_option(vm, options, "notation", &numberformat::NOTATIONS)?;
    let notation = numberformat::notation_from_name(notation.as_deref().unwrap_or("standard"));
    let compact_long = string_option(vm, options, "compactDisplay", &["short", "long"])?.as_deref() == Some("long");
    let digits = numberformat::read_digit_options(vm, options, 0, 3, notation == Notation::Compact)?;
    let r = resolve_locale(vm, &requested, &[], &[], &|_, _, _| Vec::new());
    let system = numberformat::default_numbering_system(vm, &r.data_locale);
    let settings = Settings { notation, compact_long, digits: Some(digits), ..Settings::default() };
    let format = Rc::new(numberformat::build(vm, &r.locale, &r.data_locale, &system, settings));
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::PluralRules(Box::new(PluralRules { locale: r.locale, ordinal, format }));
    }
    Ok(obj)
}

fn select_method(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    this_rules(vm, this, "select")?;
    let n = vm.to_number(arg(args, 0))?;
    let category = this_rules(vm, this, "select")?.select(n);
    Ok(vm.str(category.name()))
}

fn select_range(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    this_rules(vm, this, "selectRange")?;
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return vm.type_err("selectRange needs a start and an end");
    }
    let x = vm.to_number(start)?;
    let y = vm.to_number(end)?;
    if x.is_nan() || y.is_nan() {
        return vm.range_err("The start or the end of the range is NaN");
    }
    let rules = this_rules(vm, this, "selectRange")?;
    let (a, b) = (rules.select(x), rules.select(y));
    // ResolvePluralRange: two ends with the same text have the category of the start.
    let same = rules.format.format(&Num::from_f64(x)) == rules.format.format(&Num::from_f64(y));
    let category = if same { a } else { rules.rules().ranges.iter().find(|(s, e, _)| *s == a && *e == b).map_or(b, |(_, _, r)| *r) };
    Ok(vm.str(category.name()))
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let rules = this_rules(vm, this, "resolvedOptions")?;
    let (locale, ordinal, format) = (rules.locale.clone(), rules.ordinal, rules.format.clone());
    let o = vm.new_object();
    set_str(vm, o, "locale", &locale);
    set_str(vm, o, "type", if ordinal { "ordinal" } else { "cardinal" });
    set_str(vm, o, "notation", numberformat::notation_name(format.notation));
    if format.notation == Notation::Compact {
        set_str(vm, o, "compactDisplay", if format.compact_long { "long" } else { "short" });
    }
    numberformat::set_digit_properties(vm, o, &format.digits);
    let list = if ordinal { &format.plural.ordinal } else { &format.plural.cardinal };
    let mut categories: Vec<PluralCategory> = list.iter().map(|(c, _)| *c).collect();
    categories.push(PluralCategory::Other);
    categories.sort();
    categories.dedup();
    let names: Vec<String> = categories.iter().map(|c| c.name().to_string()).collect();
    let array = string_array(vm, &names);
    set_prop(vm, o, "pluralCategories", array);
    numberformat::set_rounding_properties(vm, o, &format.digits);
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "PluralRules", 0, ctor, PROTO);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "select", 1, select_method);
    vm.method(proto, "selectRange", 2, select_range);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(text: &str) -> Operands {
        let (int, frac) = text.split_once('.').unwrap_or((text, ""));
        Operands::from_digits(int, frac, 0)
    }

    #[test]
    fn conditions() {
        assert!(condition("i = 1 and v = 0", &ops("1")));
        assert!(!condition("i = 1 and v = 0", &ops("1.0")));
        assert!(condition("n % 100 = 3..10", &ops("103")));
        assert!(!condition("n % 100 = 3..10", &ops("103.5")));
        assert!(condition("n % 10 = 1 and n % 100 != 11", &ops("21")));
        assert!(!condition("n % 10 = 1 and n % 100 != 11", &ops("11")));
        assert!(condition("v = 0 and i % 10 = 0 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 11..14", &ops("12")));
        assert!(condition("n = 0,1 or i = 0 and f = 1", &ops("0.1")));
        assert!(condition("e = 0 and i != 0 and i % 1000000 = 0 and v = 0 or e != 0..5", &ops("1000000")));
        assert!(condition("i % 1000000 = 0", &ops("5000000000000000000000000")));
        assert!(!condition("i = 0", &ops("5000000000000000000000000")));
        let en = PluralData::root();
        assert_eq!(select(&en.cardinal, &ops("1")), PluralCategory::One);
        assert_eq!(select(&en.ordinal, &ops("23")), PluralCategory::Few);
        assert_eq!(select(&en.ordinal, &ops("13")), PluralCategory::Other);
    }
}
