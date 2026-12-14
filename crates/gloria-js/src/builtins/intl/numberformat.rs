//! `Intl.NumberFormat`, and the number format that other services use.
//!
//! The parts:
//! - `decimal.rs` (in `intl/`): the exact decimal number and its rounding.
//! - `numberformat/format.rs`: `Formatter`, the number format without JavaScript objects.
//! - `numberformat/digits.rs`: the digits of the numbering systems (a table of the specification).
//! - This file: the constructor, the options, and the methods.
//!
//! For other services (RelativeTimeFormat, DurationFormat, PluralRules):
//! - `nu_key_data` is the `key_data` argument of `resolve_locale` for the key `nu`.
//! - `build(vm, locale, data_locale, numbering_system, Settings { .. })` makes a `Formatter` from Rust options.
//!   `Settings::default()` is the decimal style with the default digits.
//! - `Formatter::format_to_parts(&Num)` gives `Vec<(&'static str, String)>` (type and text).
//!   `Formatter::format(&Num)` gives the text. `Num::from_f64` and `num_from_text` make the value.
//! - `Formatter::plural_category(&Num, ordinal)` gives the plural category of the value as the format shows it.
//! - `read_digit_options` is SetNumberFormatDigitOptions. `to_intl_mathematical_value` is ToIntlMathematicalValue.
//! - `is_well_formed_currency_code`, `is_well_formed_unit_identifier`.
//!
//! Limits:
//! - The currency patterns do not use the special decimal and group symbols that some locales have for currencies.
//! - A number with more than 100000 digits before or after the decimal point reports "not implemented".

mod digits;
pub(crate) mod format;

use std::rc::Rc;

use super::data::*;
use super::decimal::{Decimal, RoundingMode};
use super::*;

pub(crate) use format::{by_plural, CurrencyDisplay, DigitOptions, Formatter, Grouping, Notation, Num, RoundingType, SignDisplay, Style};

const PROTO: &str = "IntlNumberFormatPrototype";
const CTOR: &str = "IntlNumberFormat";

/// The internal slots of an `Intl.NumberFormat` object.
pub type NumberFormat = Rc<Formatter>;

/// The simple unit identifiers that ECMA-402 sanctions (table 2 of the specification).
pub static SANCTIONED_UNITS: [&str; 45] = [
    "acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce", "foot", "gallon", "gigabit", "gigabyte", "gram", "hectare",
    "hour", "inch", "kilobit", "kilobyte", "kilogram", "kilometer", "liter", "megabit", "megabyte", "meter", "microsecond", "mile", "mile-scandinavian",
    "milliliter", "millimeter", "millisecond", "minute", "month", "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone", "terabit",
    "terabyte", "week", "yard", "year",
];

pub(crate) const NOTATIONS: [&str; 4] = ["standard", "scientific", "engineering", "compact"];

/// The numbering systems that the engine can format: the systems with simple digits.
pub fn numbering_systems() -> Vec<&'static str> {
    digits::NUMBERING_SYSTEMS.iter().map(|(name, _)| *name).collect()
}

/// The ten digits of a numbering system.
pub(crate) fn digit_chars(system: &str) -> Option<[char; 10]> {
    let (_, text) = digits::NUMBERING_SYSTEMS.iter().find(|(name, _)| *name == system)?;
    let chars: Vec<char> = text.chars().collect();
    chars.try_into().ok()
}

/// IsWellFormedCurrencyCode: three ASCII letters.
pub(crate) fn is_well_formed_currency_code(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic())
}

/// IsWellFormedUnitIdentifier: a sanctioned unit, or two sanctioned units joined with `-per-`.
pub(crate) fn is_well_formed_unit_identifier(unit: &str) -> bool {
    let simple = |u: &str| SANCTIONED_UNITS.contains(&u);
    simple(unit) || unit.split_once("-per-").is_some_and(|(a, b)| simple(a) && simple(b))
}

/// The values of the key `nu` that a locale supports: the default of the locale first, then all systems of the engine.
pub(crate) fn nu_key_data(host: &dyn LocaleData, locale: &str, key: &str) -> Vec<String> {
    if key != "nu" {
        return Vec::new();
    }
    let mut out: Vec<String> = host.locale_info(locale).map(|i| i.numbering_systems).unwrap_or_default().into_iter().filter(|s| digit_chars(s).is_some()).collect();
    for s in ["latn"].into_iter().chain(numbering_systems()) {
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    out
}

/// The default numbering system of a locale.
pub(crate) fn default_numbering_system(vm: &Vm, locale: &str) -> String {
    nu_key_data(host(vm), locale, "nu").swap_remove(0)
}

pub(crate) fn notation_from_name(name: &str) -> Notation {
    match name {
        "scientific" => Notation::Scientific,
        "engineering" => Notation::Engineering,
        "compact" => Notation::Compact,
        _ => Notation::Standard,
    }
}

pub(crate) fn notation_name(n: Notation) -> &'static str {
    match n {
        Notation::Standard => "standard",
        Notation::Scientific => "scientific",
        Notation::Engineering => "engineering",
        Notation::Compact => "compact",
    }
}

/// The options of a number format as Rust values. `None` for the digits means the defaults of the style.
#[derive(Clone)]
pub(crate) struct Settings {
    pub style: Style,
    pub currency: Option<String>,
    pub currency_display: CurrencyDisplay,
    pub accounting: bool,
    pub unit: Option<String>,
    pub unit_display: Width,
    pub notation: Notation,
    pub compact_long: bool,
    pub digits: Option<DigitOptions>,
    /// `None` is the default of the notation.
    pub grouping: Option<Grouping>,
    pub sign_display: SignDisplay,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            style: Style::Decimal,
            currency: None,
            currency_display: CurrencyDisplay::Symbol,
            accounting: false,
            unit: None,
            unit_display: Width::Short,
            notation: Notation::Standard,
            compact_long: false,
            digits: None,
            grouping: None,
            sign_display: SignDisplay::Auto,
        }
    }
}

/// The patterns of a unit by plural category. For `x-per-y` without a pattern of its own, join the patterns of the two units.
fn unit_patterns(host: &dyn LocaleData, locale: &str, unit: &str, width: Width) -> Vec<(PluralCategory, String)> {
    if let Some(d) = host.unit(locale, unit, width) {
        return d.patterns;
    }
    let Some((a, b)) = unit.split_once("-per-") else { return UnitData::root(unit).patterns };
    let first = host.unit(locale, a, width).unwrap_or_else(|| UnitData::root(a));
    let second = host.unit(locale, b, width).unwrap_or_else(|| UnitData::root(b));
    let name = by_plural(&second.patterns, PluralCategory::One).unwrap_or("").replace("{0}", "").trim().to_string();
    let join = |p: &str| match &second.per_unit_pattern {
        Some(per) => per.replace("{0}", p),
        None => first.compound_per_pattern.replace("{1}", &name).replace("{0}", p),
    };
    first.patterns.iter().map(|(c, p)| (*c, join(p))).collect()
}

fn currency_digits(vm: &Vm, locale: &str, code: &str) -> u32 {
    host(vm).currency(locale, code).map_or(2, |d| d.digits as u32)
}

/// Make a number format from Rust options. The data comes from the host, or is the root data.
pub(crate) fn build(vm: &Vm, locale: &str, data_locale: &str, numbering_system: &str, s: Settings) -> Formatter {
    let h = host(vm);
    let (digit_chars, system) = match digit_chars(numbering_system) {
        Some(d) => (d, numbering_system),
        None => (['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'], "latn"),
    };
    let currency = s.currency.as_ref().map(|c| c.to_ascii_uppercase());
    let digits = s.digits.unwrap_or_else(|| match (s.style, &currency) {
        (Style::Currency, Some(code)) if s.notation == Notation::Standard => {
            let d = currency_digits(vm, data_locale, code);
            DigitOptions::fraction(d, d)
        }
        (Style::Percent, _) => DigitOptions::fraction(0, 0),
        _ if s.notation == Notation::Compact => DigitOptions { min_frac: 0, max_frac: 0, min_sig: 1, max_sig: 2, rounding_type: RoundingType::MorePrecision, ..DigitOptions::fraction(0, 0) },
        _ => DigitOptions::fraction(0, 3),
    });
    Formatter {
        locale: locale.to_string(),
        data_locale: data_locale.to_string(),
        numbering_system: system.to_string(),
        style: s.style,
        currency_data: currency.as_ref().map(|c| h.currency(data_locale, c).unwrap_or_else(|| CurrencyData::root(c))),
        currency,
        currency_display: s.currency_display,
        accounting: s.accounting,
        unit_patterns: s.unit.as_ref().map(|u| unit_patterns(h, data_locale, u, s.unit_display)).unwrap_or_default(),
        unit: s.unit,
        unit_display: s.unit_display,
        digits,
        notation: s.notation,
        compact_long: s.compact_long,
        grouping: s.grouping.unwrap_or(if s.notation == Notation::Compact { Grouping::Min2 } else { Grouping::Auto }),
        sign_display: s.sign_display,
        numbers: h.numbers(data_locale, system).unwrap_or_else(NumberData::root),
        digit_chars,
        plural: h.plural_rules(data_locale).unwrap_or_else(PluralData::root),
    }
}

/// A decimal format with the root data, for an object that has no options yet.
pub(crate) fn build_root() -> Formatter {
    Formatter {
        locale: String::new(),
        data_locale: String::new(),
        numbering_system: "latn".into(),
        style: Style::Decimal,
        currency: None,
        currency_display: CurrencyDisplay::Symbol,
        accounting: false,
        unit: None,
        unit_display: Width::Short,
        digits: DigitOptions::fraction(0, 3),
        notation: Notation::Standard,
        compact_long: false,
        grouping: Grouping::Auto,
        sign_display: SignDisplay::Auto,
        numbers: NumberData::root(),
        digit_chars: ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'],
        currency_data: None,
        unit_patterns: Vec::new(),
        plural: PluralData::root(),
    }
}

// ---- Options ----

/// SetNumberFormatDigitOptions. `compact` is true for the compact notation.
pub(crate) fn read_digit_options(vm: &mut Vm, options: Value, mnfd_default: u32, mxfd_default: u32, compact: bool) -> JsResult<DigitOptions> {
    let min_int = number_option(vm, options, "minimumIntegerDigits", 1.0, 21.0, Some(1.0))?.unwrap_or(1.0) as u32;
    let mnfd = getp(vm, options, "minimumFractionDigits")?;
    let mxfd = getp(vm, options, "maximumFractionDigits")?;
    let mnsd = getp(vm, options, "minimumSignificantDigits")?;
    let mxsd = getp(vm, options, "maximumSignificantDigits")?;
    let increment = number_option(vm, options, "roundingIncrement", 1.0, 5000.0, Some(1.0))?.unwrap_or(1.0) as u32;
    if ![1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000].contains(&increment) {
        return vm.range_err("The value of roundingIncrement is not permitted");
    }
    let mode = string_option(vm, options, "roundingMode", &RoundingMode::NAMES)?;
    let mode = mode.as_deref().and_then(RoundingMode::from_name).unwrap_or(RoundingMode::HalfExpand);
    let priority = string_option(vm, options, "roundingPriority", &["auto", "morePrecision", "lessPrecision"])?.unwrap_or_else(|| "auto".into());
    let strip = string_option(vm, options, "trailingZeroDisplay", &["auto", "stripIfInteger"])?.as_deref() == Some("stripIfInteger");
    let mxfd_default = if increment != 1 { mnfd_default } else { mxfd_default };
    let has_sd = !mnsd.is_undefined() || !mxsd.is_undefined();
    let has_fd = !mnfd.is_undefined() || !mxfd.is_undefined();
    let (mut need_sd, mut need_fd) = (true, true);
    if priority == "auto" {
        need_sd = has_sd;
        if need_sd || (!has_fd && compact) {
            need_fd = false;
        }
    }
    let mut d = DigitOptions { min_int, increment, mode, strip_if_integer: strip, ..DigitOptions::fraction(0, 0) };
    if need_sd {
        if has_sd {
            d.min_sig = default_number_option(vm, mnsd, 1.0, 21.0, Some(1.0))?.unwrap_or(1.0) as u32;
            d.max_sig = default_number_option(vm, mxsd, d.min_sig as f64, 21.0, Some(21.0))?.unwrap_or(21.0) as u32;
        } else {
            (d.min_sig, d.max_sig) = (1, 21);
        }
    }
    if need_fd {
        if has_fd {
            let mn = default_number_option(vm, mnfd, 0.0, 100.0, None)?.map(|v| v as u32);
            let mx = default_number_option(vm, mxfd, 0.0, 100.0, None)?.map(|v| v as u32);
            (d.min_frac, d.max_frac) = match (mn, mx) {
                (None, Some(mx)) => (mnfd_default.min(mx), mx),
                (Some(mn), None) => (mn, mxfd_default.max(mn)),
                (Some(mn), Some(mx)) if mn > mx => return vm.range_err("minimumFractionDigits is larger than maximumFractionDigits"),
                (Some(mn), Some(mx)) => (mn, mx),
                (None, None) => (mnfd_default, mxfd_default),
            };
        } else {
            (d.min_frac, d.max_frac) = (mnfd_default, mxfd_default);
        }
    }
    d.rounding_type = if !need_sd && !need_fd {
        (d.min_frac, d.max_frac, d.min_sig, d.max_sig) = (0, 0, 1, 2);
        RoundingType::MorePrecision
    } else if priority == "morePrecision" {
        RoundingType::MorePrecision
    } else if priority == "lessPrecision" {
        RoundingType::LessPrecision
    } else if has_sd {
        RoundingType::SignificantDigits
    } else {
        RoundingType::FractionDigits
    };
    if increment != 1 {
        if d.rounding_type != RoundingType::FractionDigits {
            return vm.type_err("roundingIncrement needs rounding with fraction digits");
        }
        if d.max_frac != d.min_frac {
            return vm.range_err("roundingIncrement needs equal minimumFractionDigits and maximumFractionDigits");
        }
    }
    Ok(d)
}

/// The digit properties of `resolvedOptions`: `minimumIntegerDigits` and the fraction or significant digits that apply.
pub(crate) fn set_digit_properties(vm: &mut Vm, o: ObjId, d: &DigitOptions) {
    let int = |v: u32| Value::int(v as i32);
    set_prop(vm, o, "minimumIntegerDigits", int(d.min_int));
    if d.rounding_type != RoundingType::SignificantDigits {
        set_prop(vm, o, "minimumFractionDigits", int(d.min_frac));
        set_prop(vm, o, "maximumFractionDigits", int(d.max_frac));
    }
    if d.rounding_type != RoundingType::FractionDigits {
        set_prop(vm, o, "minimumSignificantDigits", int(d.min_sig));
        set_prop(vm, o, "maximumSignificantDigits", int(d.max_sig));
    }
}

/// The rounding properties of `resolvedOptions`.
pub(crate) fn set_rounding_properties(vm: &mut Vm, o: ObjId, d: &DigitOptions) {
    set_prop(vm, o, "roundingIncrement", Value::int(d.increment as i32));
    set_str(vm, o, "roundingMode", d.mode.name());
    let priority = match d.rounding_type {
        RoundingType::MorePrecision => "morePrecision",
        RoundingType::LessPrecision => "lessPrecision",
        _ => "auto",
    };
    set_str(vm, o, "roundingPriority", priority);
    set_str(vm, o, "trailingZeroDisplay", if d.strip_if_integer { "stripIfInteger" } else { "auto" });
}

/// InitializeNumberFormat: read the locales and the options, and make the format.
pub(crate) fn initialize(vm: &mut Vm, locales: Value, options: Value) -> JsResult<Formatter> {
    let requested = canonicalize_locale_list(vm, locales)?;
    let options = coerce_options(vm, options)?;
    locale_matcher_option(vm, options)?;
    let nu = string_option(vm, options, "numberingSystem", &[])?;
    if nu.as_deref().is_some_and(|v| !tag::is_type(v)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    let r = resolve_locale(vm, &requested, &["nu"], &[("nu", nu)], &nu_key_data);

    // SetNumberFormatUnitOptions.
    let style = match string_option(vm, options, "style", &["decimal", "percent", "currency", "unit"])?.as_deref() {
        Some("percent") => Style::Percent,
        Some("currency") => Style::Currency,
        Some("unit") => Style::Unit,
        _ => Style::Decimal,
    };
    let currency = string_option(vm, options, "currency", &[])?;
    match &currency {
        None if style == Style::Currency => return vm.type_err("The currency style needs the currency option"),
        Some(c) if !is_well_formed_currency_code(c) => return vm.range_err(&format!("Invalid currency code: {c}")),
        _ => {}
    }
    let currency_display = match string_option(vm, options, "currencyDisplay", &["code", "symbol", "narrowSymbol", "name"])?.as_deref() {
        Some("code") => CurrencyDisplay::Code,
        Some("narrowSymbol") => CurrencyDisplay::NarrowSymbol,
        Some("name") => CurrencyDisplay::Name,
        _ => CurrencyDisplay::Symbol,
    };
    let accounting = string_option(vm, options, "currencySign", &["standard", "accounting"])?.as_deref() == Some("accounting");
    let unit = string_option(vm, options, "unit", &[])?;
    match &unit {
        None if style == Style::Unit => return vm.type_err("The unit style needs the unit option"),
        Some(u) if !is_well_formed_unit_identifier(u) => return vm.range_err(&format!("Invalid unit: {u}")),
        _ => {}
    }
    let unit_display = string_option(vm, options, "unitDisplay", &["short", "narrow", "long"])?.as_deref().and_then(Width::from_name).unwrap_or(Width::Short);

    let notation = notation_from_name(string_option(vm, options, "notation", &NOTATIONS)?.as_deref().unwrap_or("standard"));
    let currency = currency.filter(|_| style == Style::Currency).map(|c| c.to_ascii_uppercase());
    let (mnfd_default, mxfd_default) = match (&currency, style) {
        (Some(code), _) if notation == Notation::Standard => {
            let d = currency_digits(vm, &r.data_locale, code);
            (d, d)
        }
        (_, Style::Percent) => (0, 0),
        _ => (0, 3),
    };
    let digits = read_digit_options(vm, options, mnfd_default, mxfd_default, notation == Notation::Compact)?;
    let compact_long = string_option(vm, options, "compactDisplay", &["short", "long"])?.as_deref() == Some("long");
    let default_grouping = if notation == Notation::Compact { Grouping::Min2 } else { Grouping::Auto };
    // GetBooleanOrStringNumberFormatOption.
    let v = getp(vm, options, "useGrouping")?;
    let grouping = if v.is_undefined() {
        default_grouping
    } else if v == Value::bool(true) {
        Grouping::Always
    } else if !vm.to_boolean(v) {
        Grouping::Never
    } else {
        let text = vm.to_rust_string(v)?;
        match text.as_str() {
            "min2" => Grouping::Min2,
            "auto" => Grouping::Auto,
            "always" => Grouping::Always,
            "true" | "false" => default_grouping,
            _ => return vm.range_err(&format!("The value {text} is not permitted for the option useGrouping")),
        }
    };
    let sign_display = match string_option(vm, options, "signDisplay", &["auto", "never", "always", "exceptZero", "negative"])?.as_deref() {
        Some("never") => SignDisplay::Never,
        Some("always") => SignDisplay::Always,
        Some("exceptZero") => SignDisplay::ExceptZero,
        Some("negative") => SignDisplay::Negative,
        _ => SignDisplay::Auto,
    };
    let settings = Settings {
        style,
        currency,
        currency_display,
        accounting,
        unit: unit.filter(|_| style == Style::Unit),
        unit_display,
        notation,
        compact_long,
        digits: Some(digits),
        grouping: Some(grouping),
        sign_display,
    };
    Ok(build(vm, &r.locale, &r.data_locale, r.get("nu"), settings))
}

// ---- Values ----

/// The value of a string as a number (StringToNumber, with the exact decimal value).
pub(crate) fn num_from_text(text: &str) -> Num {
    // StrWhiteSpaceChar: the white space and the line terminators of JS.
    let t = text.trim_matches(|c: char| crate::unicode::is_whitespace(c) || crate::unicode::is_line_terminator(c));
    if t.is_empty() {
        return Num::Finite(Decimal::zero(false));
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(body) = t.strip_prefix(prefix) {
            return Decimal::from_radix_text(body, radix).map_or(Num::NaN, Num::Finite);
        }
    }
    let (negative, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if body == "Infinity" {
        return Num::Infinity(negative);
    }
    match Decimal::from_decimal_text(body) {
        Some(mut d) => {
            d.negative = negative;
            Num::Finite(d)
        }
        None => Num::NaN,
    }
}

/// ToIntlMathematicalValue.
pub(crate) fn to_intl_mathematical_value(vm: &mut Vm, v: Value) -> JsResult<Num> {
    let prim = vm.to_primitive(v, "number")?;
    let num = if prim.is_bigint() {
        num_from_text(&vm.big(prim).to_string_radix(10))
    } else if prim.is_string() {
        num_from_text(&vm.to_rust_string(prim)?)
    } else {
        Num::from_f64(vm.to_number(prim)?)
    };
    if let Num::Finite(d) = &num {
        if !d.is_zero() && (d.magnitude() > 100_000 || d.exp < -100_000) {
            return vm.unsupported("Intl.NumberFormat: a number with more than 100000 digits");
        }
    }
    Ok(num)
}

// ---- The object ----

fn slot(vm: &Vm, v: Value) -> Option<NumberFormat> {
    match intl_data(vm, v) {
        Some(IntlData::NumberFormat(nf)) => Some((**nf).clone()),
        _ => None,
    }
}

fn this_format(vm: &mut Vm, this: Value, method: &str) -> JsResult<NumberFormat> {
    match slot(vm, this) {
        Some(nf) => Ok(nf),
        None => vm.type_err(&format!("Intl.NumberFormat.prototype.{method} called on an object that is not an Intl.NumberFormat")),
    }
}

/// UnwrapNumberFormat: an object that the constructor made without `new` holds the format in a symbol property.
fn unwrap(vm: &mut Vm, this: Value, method: &str) -> JsResult<(Value, NumberFormat)> {
    if let Some(nf) = slot(vm, this) {
        return Ok((this, nf));
    }
    if this.is_object() {
        let ctor = Value::obj(vm.realm.intrinsics[CTOR]);
        if vm.ordinary_has_instance(ctor, this)? {
            if let Some(sym) = Some(fallback_symbol(vm)) {
                let inner = vm.get_v(this, PropKey::Symbol(sym))?;
                if let Some(nf) = slot(vm, inner) {
                    return Ok((inner, nf));
                }
            }
        }
    }
    this_format(vm, this, method).map(|nf| (this, nf))
}

fn ctor(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let active = Value::obj(vm.realm.intrinsics[CTOR]);
    let obj = create(vm, if nt.is_undefined() { active } else { nt }, PROTO, IntlData::NumberFormat(Box::new(Rc::new(build_root()))))?;
    let format = initialize(vm, arg(args, 0), arg(args, 1))?;
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::NumberFormat(Box::new(Rc::new(format)));
    }
    // The legacy mode: a call without `new` on an object that inherits from the prototype stores the format in the object.
    if nt.is_undefined() && this.is_object() && vm.ordinary_has_instance(active, this)? {
        if let (sym, Some(target)) = (fallback_symbol(vm), this.as_obj()) {
            let desc = crate::ops::PropDesc { value: Some(obj), writable: Some(false), enumerable: Some(false), configurable: Some(false), ..Default::default() };
            vm.define_or_throw(target, PropKey::Symbol(sym), &desc)?;
            return Ok(this);
        }
    }
    Ok(obj)
}

/// The function that the `format` getter returns. It holds the format object.
fn bound_format(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let nf = this_format(vm, data.first().copied().unwrap_or(Value::UNDEFINED), "format")?;
    let x = to_intl_mathematical_value(vm, arg(args, 0))?;
    Ok(vm.str(&nf.format(&x)))
}

fn format_getter(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (obj, _) = unwrap(vm, this, "format")?;
    if let Some(f) = intl_object_mut(vm, obj).and_then(|o| o.values.first().copied()) {
        return Ok(f);
    }
    let f = vm.make_native_closure("", 1, bound_format, vec![obj]);
    if let Some(o) = intl_object_mut(vm, obj) {
        o.values.push(f);
    }
    Ok(f)
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nf = this_format(vm, this, "formatToParts")?;
    let x = to_intl_mathematical_value(vm, arg(args, 0))?;
    let parts = nf.format_to_parts(&x);
    Ok(parts_array(vm, &parts, &[]))
}

/// The two ends of a range: both arguments are necessary, and no end can be NaN.
fn range_args(vm: &mut Vm, args: &[Value]) -> JsResult<(Num, Num)> {
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return vm.type_err("A range needs a start and an end");
    }
    let x = to_intl_mathematical_value(vm, start)?;
    let y = to_intl_mathematical_value(vm, end)?;
    if x == Num::NaN || y == Num::NaN {
        return vm.range_err("The start or the end of the range is NaN");
    }
    Ok((x, y))
}

fn format_range(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nf = this_format(vm, this, "formatRange")?;
    let (x, y) = range_args(vm, args)?;
    let text: String = nf.format_range_to_parts(&x, &y).iter().map(|((_, s), _)| s.as_str()).collect();
    Ok(vm.str(&text))
}

fn format_range_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nf = this_format(vm, this, "formatRangeToParts")?;
    let (x, y) = range_args(vm, args)?;
    let mut out = Vec::new();
    for ((ty, value), source) in nf.format_range_to_parts(&x, &y) {
        let o = vm.new_object();
        set_str(vm, o, "type", ty);
        set_str(vm, o, "value", &value);
        set_str(vm, o, "source", source);
        out.push(Value::obj(o));
    }
    Ok(Value::obj(vm.new_array(out)))
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, nf) = unwrap(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &nf.locale);
    set_str(vm, o, "numberingSystem", &nf.numbering_system);
    let style = match nf.style {
        Style::Decimal => "decimal",
        Style::Percent => "percent",
        Style::Currency => "currency",
        Style::Unit => "unit",
    };
    set_str(vm, o, "style", style);
    if let (Style::Currency, Some(code)) = (nf.style, &nf.currency) {
        set_str(vm, o, "currency", code);
        let display = match nf.currency_display {
            CurrencyDisplay::Code => "code",
            CurrencyDisplay::Symbol => "symbol",
            CurrencyDisplay::NarrowSymbol => "narrowSymbol",
            CurrencyDisplay::Name => "name",
        };
        set_str(vm, o, "currencyDisplay", display);
        set_str(vm, o, "currencySign", if nf.accounting { "accounting" } else { "standard" });
    }
    if let (Style::Unit, Some(unit)) = (nf.style, &nf.unit) {
        set_str(vm, o, "unit", unit);
        set_str(vm, o, "unitDisplay", nf.unit_display.name());
    }
    set_digit_properties(vm, o, &nf.digits);
    match nf.grouping {
        Grouping::Never => set_prop(vm, o, "useGrouping", Value::bool(false)),
        Grouping::Min2 => set_str(vm, o, "useGrouping", "min2"),
        Grouping::Auto => set_str(vm, o, "useGrouping", "auto"),
        Grouping::Always => set_str(vm, o, "useGrouping", "always"),
    }
    set_str(vm, o, "notation", notation_name(nf.notation));
    if nf.notation == Notation::Compact {
        set_str(vm, o, "compactDisplay", if nf.compact_long { "long" } else { "short" });
    }
    let sign = match nf.sign_display {
        SignDisplay::Auto => "auto",
        SignDisplay::Never => "never",
        SignDisplay::Always => "always",
        SignDisplay::ExceptZero => "exceptZero",
        SignDisplay::Negative => "negative",
    };
    set_str(vm, o, "signDisplay", sign);
    set_rounding_properties(vm, o, &nf.digits);
    Ok(Value::obj(o))
}

/// `Number.prototype.toLocaleString` and `BigInt.prototype.toLocaleString`: format `x` with a new number format
/// for the locales and the options in `args`.
pub(crate) fn to_locale_string(vm: &mut Vm, x: Value, args: &[Value]) -> JsResult<Value> {
    let format = initialize(vm, arg(args, 0), arg(args, 1))?;
    let x = to_intl_mathematical_value(vm, x)?;
    Ok(vm.str(&format.format(&x)))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "NumberFormat", 0, ctor, PROTO);
    vm.realm.intrinsics.insert(CTOR, c);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.getter(proto, "format", format_getter);
    vm.method(proto, "formatToParts", 1, format_to_parts);
    vm.method(proto, "formatRange", 2, format_range);
    vm.method(proto, "formatRangeToParts", 2, format_range_to_parts);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}
