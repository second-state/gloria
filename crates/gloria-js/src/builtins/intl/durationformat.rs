//! `Intl.DurationFormat`.
//!
//! The service has no data of its own. It uses:
//! - the unit patterns and the digits through the number format (`numberformat::build`),
//! - the list patterns of the type `unit` through `listformat::format_list`,
//! - `NumberData::time_separator` between the numeric hours, minutes, and seconds.
//!
//! Limits:
//! - The same separator is between hours and minutes and between minutes and seconds.
//! - The numeric hours never get two digits from the locale (the `TwoDigitHours` value of the specification is false).
//!
//! A string argument is a Temporal duration string. `builtins/temporal` parses it.

use super::data::{ListKind, Width};
use super::decimal::{Decimal, RoundingMode};
use super::listformat::{format_list, ListPart};
use super::numberformat::{self, DigitOptions, Grouping, Num, Settings, SignDisplay, Style};
use super::*;

const PROTO: &str = "IntlDurationFormatPrototype";

/// The units in the order of the specification.
const UNITS: [&str; 10] = ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds", "microseconds", "nanoseconds"];
/// The unit identifiers of the number format.
const SINGULAR: [&str; 10] = ["year", "month", "week", "day", "hour", "minute", "second", "millisecond", "microsecond", "nanosecond"];
/// The order in which ToDurationRecord reads the properties: the alphabetical order.
const READ_ORDER: [usize; 10] = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];
const HOURS: usize = 4;
const MINUTES: usize = 5;
const SECONDS: usize = 6;
/// The nanoseconds in one day, hour, minute, second, millisecond, microsecond, and nanosecond.
const NANOS: [i128; 7] = [86_400_000_000_000, 3_600_000_000_000, 60_000_000_000, 1_000_000_000, 1_000_000, 1_000, 1];

/// The style of one unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum UnitStyle {
    Long,
    #[default]
    Short,
    Narrow,
    Numeric,
    TwoDigit,
    /// A sub-second unit that is the fraction of the unit before it. `resolvedOptions` shows it as `numeric`.
    Fractional,
}

impl UnitStyle {
    fn from_name(name: &str) -> UnitStyle {
        match name {
            "long" => UnitStyle::Long,
            "narrow" => UnitStyle::Narrow,
            "numeric" => UnitStyle::Numeric,
            "2-digit" => UnitStyle::TwoDigit,
            "fractional" => UnitStyle::Fractional,
            _ => UnitStyle::Short,
        }
    }

    fn name(self) -> &'static str {
        match self {
            UnitStyle::Long => "long",
            UnitStyle::Short => "short",
            UnitStyle::Narrow => "narrow",
            UnitStyle::Numeric | UnitStyle::Fractional => "numeric",
            UnitStyle::TwoDigit => "2-digit",
        }
    }

    fn is_numeric(self) -> bool {
        matches!(self, UnitStyle::Numeric | UnitStyle::TwoDigit)
    }

    fn width(self) -> Width {
        match self {
            UnitStyle::Long => Width::Long,
            UnitStyle::Narrow => Width::Narrow,
            _ => Width::Short,
        }
    }
}

/// The internal slots of an `Intl.DurationFormat` object.
#[derive(Clone, Default)]
pub struct DurationFormat {
    locale: String,
    data_locale: String,
    numbering_system: String,
    /// `long`, `short`, `narrow`, or `digital`.
    style: String,
    /// The style of each unit, and true when its display is `always`.
    units: [(UnitStyle, bool); 10],
    fractional_digits: Option<u32>,
}

/// One part of the output: the type, the text, and the unit of the number that the part belongs to.
type DurationPart = (&'static str, String, Option<&'static str>);

fn this_format(vm: &mut Vm, this: Value, method: &str) -> JsResult<DurationFormat> {
    match intl_data(vm, this) {
        Some(IntlData::DurationFormat(f)) => Ok((**f).clone()),
        _ => vm.type_err(&format!("Intl.DurationFormat.prototype.{method} called on an object that is not an Intl.DurationFormat")),
    }
}

/// The steps of the constructor after the object exists.
fn initialize(vm: &mut Vm, locales: Value, options: Value) -> JsResult<DurationFormat> {
    let requested = canonicalize_locale_list(vm, locales)?;
    let options = options_object(vm, options)?;
    locale_matcher_option(vm, options)?;
    let nu = string_option(vm, options, "numberingSystem", &[])?;
    if nu.as_deref().is_some_and(|v| !tag::is_type(v)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    let r = resolve_locale(vm, &requested, &["nu"], &[("nu", nu)], &numberformat::nu_key_data);
    let style = string_option(vm, options, "style", &["long", "short", "narrow", "digital"])?.unwrap_or_else(|| "short".to_string());
    let mut units = [(UnitStyle::Short, false); 10];
    let mut prev: Option<UnitStyle> = None;
    for (i, unit) in UNITS.iter().enumerate() {
        // GetDurationUnitOptions.
        let allowed: &[&str] = match i {
            0..=3 => &["long", "short", "narrow"],
            4..=6 => &["long", "short", "narrow", "numeric", "2-digit"],
            _ => &["long", "short", "narrow", "numeric"],
        };
        let given = string_option(vm, options, unit, allowed)?;
        let mut always = true;
        let mut unit_style = match given {
            Some(name) => UnitStyle::from_name(&name),
            None if style == "digital" => {
                if !(HOURS..=SECONDS).contains(&i) {
                    always = false;
                }
                if i < HOURS {
                    UnitStyle::Short
                } else {
                    UnitStyle::Numeric
                }
            }
            None if prev.is_some_and(|p| p.is_numeric() || p == UnitStyle::Fractional) => {
                if i != MINUTES && i != SECONDS {
                    always = false;
                }
                UnitStyle::Numeric
            }
            None => {
                always = false;
                UnitStyle::from_name(&style)
            }
        };
        if unit_style == UnitStyle::Numeric && i > SECONDS {
            unit_style = UnitStyle::Fractional;
            always = false;
        }
        let display = string_option(vm, options, &format!("{unit}Display"), &["auto", "always"])?;
        if let Some(d) = display {
            always = d == "always";
        }
        // ValidateDurationUnitStyle.
        if always && unit_style == UnitStyle::Fractional {
            return vm.range_err(&format!("The display of {unit} cannot be \"always\" when the unit is a fraction"));
        }
        if prev == Some(UnitStyle::Fractional) && unit_style != UnitStyle::Fractional {
            return vm.range_err(&format!("The style of {unit} must be \"numeric\" after a numeric sub-second unit"));
        }
        if prev.is_some_and(|p| p.is_numeric()) && !unit_style.is_numeric() && unit_style != UnitStyle::Fractional {
            return vm.range_err(&format!("The style of {unit} must be \"numeric\" or \"2-digit\" after a numeric unit"));
        }
        if (i == MINUTES || i == SECONDS) && prev.is_some_and(|p| p.is_numeric()) {
            unit_style = UnitStyle::TwoDigit;
        }
        units[i] = (unit_style, always);
        if (HOURS..9).contains(&i) {
            prev = Some(unit_style);
        }
    }
    let fractional_digits = number_option(vm, options, "fractionalDigits", 0.0, 9.0, None)?.map(|n| n as u32);
    let numbering_system = r.get("nu").to_string();
    Ok(DurationFormat { locale: r.locale, data_locale: r.data_locale, numbering_system, style, units, fractional_digits })
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.DurationFormat must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::DurationFormat(Box::default()))?;
    let f = initialize(vm, arg(args, 0), arg(args, 1))?;
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::DurationFormat(Box::new(f));
    }
    Ok(obj)
}

/// IsValidDuration. The sum of the time units is exact.
fn is_valid(d: &[f64; 10]) -> bool {
    if d.iter().any(|v| !v.is_finite()) || (d.iter().any(|v| *v < 0.0) && d.iter().any(|v| *v > 0.0)) {
        return false;
    }
    if d[..3].iter().any(|v| v.abs() >= 4294967296.0) {
        return false;
    }
    // The limit is 2^53 seconds. A larger item is not valid, and it must not go into the sum.
    let limit: i128 = (1 << 53) * NANOS[3];
    let mut total: i128 = 0;
    for (v, nanos) in d[3..].iter().zip(NANOS) {
        if v.abs() * nanos as f64 > 1e26 {
            return false;
        }
        total += *v as i128 * nanos;
    }
    total.abs() < limit
}

/// The fields of a `Temporal.Duration` object.
fn temporal_fields(vm: &Vm, v: Value) -> Option<[f64; 10]> {
    use crate::builtins::temporal::TemporalData;
    match &vm.heap.obj(v.as_obj()?).kind {
        ObjectKind::Temporal(t) => match **t {
            TemporalData::Duration(fields) => Some(fields),
            _ => None,
        },
        _ => None,
    }
}

/// ToDurationRecord. A string is a Temporal duration string. A `Temporal.Duration` gives its fields directly.
fn to_duration_record(vm: &mut Vm, input: Value) -> JsResult<[f64; 10]> {
    if input.is_string() || temporal_fields(vm, input).is_some() {
        return crate::builtins::temporal::duration_fields(vm, input);
    }
    if !input.is_object() {
        return vm.type_err("The duration must be an object or a string");
    }
    let mut d = [0.0; 10];
    let mut any = false;
    for i in READ_ORDER {
        let v = getp(vm, input, UNITS[i])?;
        if v.is_undefined() {
            continue;
        }
        any = true;
        // ToIntegerIfIntegral.
        let n = vm.to_number(v)?;
        if !n.is_finite() || n.fract() != 0.0 {
            return vm.range_err(&format!("The value of {} must be an integer", UNITS[i]));
        }
        d[i] = n + 0.0;
    }
    if !any {
        return vm.type_err("The duration has no unit");
    }
    if !is_valid(&d) {
        return vm.range_err("The duration is not valid");
    }
    Ok(d)
}

/// The value of a unit as a number to format, and "the value is zero".
fn plain(v: f64) -> (Num, bool) {
    (Num::from_f64(v + 0.0), v == 0.0)
}

/// DurationToFractional: the unit with the smaller units as its fraction. `exponent` is 9 for seconds,
/// 6 for milliseconds, and 3 for microseconds. The arithmetic is exact.
fn fractional(d: &[f64; 10], exponent: u32) -> (Num, bool) {
    let mut total = d[9] as i128;
    if exponent >= 3 {
        total += d[8] as i128 * 1_000;
    }
    if exponent >= 6 {
        total += d[7] as i128 * 1_000_000;
    }
    if exponent >= 9 {
        total += d[6] as i128 * 1_000_000_000;
    }
    let scale = 10i128.pow(exponent);
    let abs = total.abs();
    let text = format!("{}.{:0width$}", abs / scale, abs % scale, width = exponent as usize);
    let mut value = Decimal::from_decimal_text(&text).unwrap_or_else(|| Decimal::zero(false));
    value.negative = total < 0;
    (Num::Finite(value), total == 0)
}

fn negative_zero() -> Num {
    Num::Finite(Decimal::zero(true))
}

/// The digit options of a value that can have a fraction of a second: the fraction is cut, not rounded.
fn fraction_digits(f: &DurationFormat) -> DigitOptions {
    let (min, max) = match f.fractional_digits {
        Some(n) => (n, n),
        None => (0, 9),
    };
    DigitOptions { mode: RoundingMode::Trunc, ..DigitOptions::fraction(min, max) }
}

/// Format one value with a number format, and give each part the unit.
fn number_parts(vm: &Vm, f: &DurationFormat, settings: Settings, value: &Num, unit: usize) -> Vec<DurationPart> {
    let nf = numberformat::build(vm, &f.locale, &f.data_locale, &f.numbering_system, settings);
    nf.format_to_parts(value).into_iter().map(|(ty, text)| (ty, text, Some(SINGULAR[unit]))).collect()
}

/// FormatNumericUnits: the hours, minutes, and seconds with the time separator between them.
fn numeric_units(vm: &Vm, f: &DurationFormat, d: &[f64; 10], first: usize, mut sign_displayed: bool, negative: bool) -> Vec<DurationPart> {
    let mut out: Vec<DurationPart> = Vec::new();
    let (seconds, seconds_zero) = if d[7..].iter().any(|v| *v != 0.0) { fractional(d, 9) } else { plain(d[SECONDS]) };
    let hours = first == HOURS && (d[HOURS] != 0.0 || f.units[HOURS].1);
    let show_seconds = !seconds_zero || f.units[SECONDS].1;
    let minutes = first <= MINUTES && ((hours && show_seconds) || d[MINUTES] != 0.0 || f.units[MINUTES].1);
    let separator = numberformat::build(vm, &f.locale, &f.data_locale, &f.numbering_system, Settings::default()).numbers.time_separator;
    let mut add = |out: &mut Vec<DurationPart>, unit: usize, (mut value, zero): (Num, bool), digits: DigitOptions| {
        if !out.is_empty() {
            out.push(("literal", separator.clone(), None));
        }
        let mut settings = Settings { grouping: Some(Grouping::Never), ..Settings::default() };
        if sign_displayed {
            sign_displayed = false;
            if zero && negative {
                value = negative_zero();
            }
        } else {
            settings.sign_display = SignDisplay::Never;
        }
        let min_int = if f.units[unit].0 == UnitStyle::TwoDigit { 2 } else { 1 };
        settings.digits = Some(DigitOptions { min_int, ..digits });
        out.extend(number_parts(vm, f, settings, &value, unit));
    };
    if hours {
        add(&mut out, HOURS, plain(d[HOURS]), DigitOptions::fraction(0, 3));
    }
    if minutes {
        add(&mut out, MINUTES, plain(d[MINUTES]), DigitOptions::fraction(0, 3));
    }
    if show_seconds {
        add(&mut out, SECONDS, (seconds, seconds_zero), fraction_digits(f));
    }
    out
}

/// PartitionDurationFormatPattern.
fn partition(vm: &Vm, f: &DurationFormat, d: &[f64; 10]) -> Vec<DurationPart> {
    let negative = d.iter().any(|v| *v < 0.0);
    let mut groups: Vec<Vec<DurationPart>> = Vec::new();
    let mut sign_displayed = true;
    for i in 0..10 {
        let (style, always) = f.units[i];
        if style.is_numeric() {
            let list = numeric_units(vm, f, d, i, sign_displayed, negative);
            if !list.is_empty() {
                groups.push(list);
            }
            break;
        }
        let (mut value, mut zero) = plain(d[i]);
        let mut settings = Settings { style: Style::Unit, unit: Some(SINGULAR[i].to_string()), unit_display: style.width(), ..Settings::default() };
        // The next unit is a fraction of this unit: this unit takes all smaller units, and the loop ends.
        let done = (SECONDS..9).contains(&i) && f.units[i + 1].0 == UnitStyle::Fractional;
        if done {
            (value, zero) = fractional(d, [9, 6, 3][i - SECONDS]);
            settings.digits = Some(fraction_digits(f));
        }
        if !zero || always {
            if sign_displayed {
                sign_displayed = false;
                if zero && negative {
                    value = negative_zero();
                }
            } else {
                settings.sign_display = SignDisplay::Never;
            }
            groups.push(number_parts(vm, f, settings, &value, i));
        }
        if done {
            break;
        }
    }
    // ListFormatParts.
    let width = match f.style.as_str() {
        "long" => Width::Long,
        "narrow" => Width::Narrow,
        _ => Width::Short,
    };
    let mut groups: Vec<Option<Vec<DurationPart>>> = groups.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for part in format_list(vm, &f.data_locale, ListKind::Unit, width, groups.len()) {
        match part {
            ListPart::Element(i) => out.extend(groups[i].take().unwrap_or_default()),
            ListPart::Literal(text) => out.push(("literal", text, None)),
        }
    }
    out
}

fn text_of(parts: &[DurationPart]) -> String {
    parts.iter().map(|(_, text, _)| text.as_str()).collect()
}

fn format(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let f = this_format(vm, this, "format")?;
    let d = to_duration_record(vm, arg(args, 0))?;
    let parts = partition(vm, &f, &d);
    Ok(vm.str(&text_of(&parts)))
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let f = this_format(vm, this, "formatToParts")?;
    let d = to_duration_record(vm, arg(args, 0))?;
    let mut out = Vec::new();
    for (ty, text, unit) in partition(vm, &f, &d) {
        let o = vm.new_object();
        set_str(vm, o, "type", ty);
        set_str(vm, o, "value", &text);
        if let Some(unit) = unit {
            set_str(vm, o, "unit", unit);
        }
        out.push(Value::obj(o));
    }
    Ok(Value::obj(vm.new_array(out)))
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let f = this_format(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &f.locale);
    set_str(vm, o, "numberingSystem", &f.numbering_system);
    set_str(vm, o, "style", &f.style);
    for (unit, (style, always)) in UNITS.iter().zip(f.units) {
        set_str(vm, o, unit, style.name());
        set_str(vm, o, &format!("{unit}Display"), if always { "always" } else { "auto" });
    }
    if let Some(n) = f.fractional_digits {
        set_prop(vm, o, "fractionalDigits", Value::int(n as i32));
    }
    Ok(Value::obj(o))
}

/// `Temporal.Duration.prototype.toLocaleString`: format the duration with a new duration format.
pub(crate) fn temporal_duration_to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(d) = temporal_fields(vm, this) else { return vm.type_err("Temporal.Duration.prototype.toLocaleString called on an object that is not a Temporal.Duration") };
    let f = initialize(vm, arg(args, 0), arg(args, 1))?;
    let parts = partition(vm, &f, &d);
    Ok(vm.str(&text_of(&parts)))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "DurationFormat", 0, ctor, PROTO);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "format", 1, format);
    vm.method(proto, "formatToParts", 1, format_to_parts);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_durations() {
        let mut d = [0.0; 10];
        assert!(is_valid(&d));
        d[6] = 9007199254740991.0;
        assert!(is_valid(&d));
        d[9] = 999_999_999.0;
        assert!(is_valid(&d));
        d[9] = 1_000_000_000.0;
        assert!(!is_valid(&d));
        d = [0.0; 10];
        d[0] = 4294967296.0;
        assert!(!is_valid(&d));
        d = [0.0; 10];
        (d[3], d[4]) = (1.0, -1.0);
        assert!(!is_valid(&d));
        d = [0.0; 10];
        d[3] = 1e300;
        assert!(!is_valid(&d));
    }

    #[test]
    fn fractions_are_exact() {
        let mut d = [0.0; 10];
        (d[6], d[7], d[9]) = (9007199254740990.0, 1.0, 1.0);
        let (value, zero) = fractional(&d, 9);
        assert!(!zero);
        let Num::Finite(v) = value else { panic!("not finite") };
        assert_eq!(v.to_digit_strings(0), ("9007199254740990".to_string(), "001000001".to_string()));
        (d[6], d[7], d[9]) = (-1.0, -500.0, 0.0);
        let (Num::Finite(v), _) = fractional(&d, 9) else { panic!("not finite") };
        assert!(v.negative);
        assert_eq!(v.to_digit_strings(0), ("1".to_string(), "5".to_string()));
    }
}
