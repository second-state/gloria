//! `Intl.RelativeTimeFormat`.
//!
//! The patterns come from the host (`LocaleData::relative_time`). When the host has no patterns for a locale,
//! the engine uses the root patterns (`RelativeTimeData::root`): English words, and no names for fixed offsets.
//! The number in a pattern is the absolute value, formatted with the default number format of the locale
//! (`numberformat::build`). The plural category of the number selects the pattern.

use std::rc::Rc;

use super::data::{PluralCategory, RelativeTimeData, Width};
use super::numberformat::{self, by_plural, Formatter, Num, Settings};
use super::*;

const PROTO: &str = "IntlRelativeTimeFormatPrototype";

const UNITS: [&str; 8] = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];

/// The internal slots of an `Intl.RelativeTimeFormat` object.
#[derive(Clone)]
pub struct RelativeTimeFormat {
    /// The resolved locale.
    pub locale: String,
    /// The available locale that gives the data.
    pub data_locale: String,
    pub numbering_system: String,
    pub width: Width,
    /// True for `numeric: "auto"`: a fixed offset can have a name.
    pub auto: bool,
    /// The number format. `None` only while the constructor runs.
    pub number_format: Option<Rc<Formatter>>,
}

impl Default for RelativeTimeFormat {
    fn default() -> RelativeTimeFormat {
        RelativeTimeFormat { locale: String::new(), data_locale: String::new(), numbering_system: "latn".into(), width: Width::Long, auto: false, number_format: None }
    }
}

impl RelativeTimeData {
    /// The patterns of the root locale for a unit: English words. There are no names for fixed offsets.
    pub fn root(unit: &str) -> RelativeTimeData {
        RelativeTimeData {
            named: Vec::new(),
            past: vec![(PluralCategory::One, format!("{{0}} {unit} ago")), (PluralCategory::Other, format!("{{0}} {unit}s ago"))],
            future: vec![(PluralCategory::One, format!("in {{0}} {unit}")), (PluralCategory::Other, format!("in {{0}} {unit}s"))],
        }
    }
}

/// SingularRelativeTimeUnit: the unit without a final `s`, if it is a unit of the specification.
fn singular_unit(unit: &str) -> Option<&'static str> {
    let name = unit.strip_suffix('s').unwrap_or(unit);
    UNITS.into_iter().find(|u| *u == name)
}

/// One part of a formatted relative time: the type, the text, and true when the part is a part of the number.
type RelativePart = (&'static str, String, bool);

/// The text of a number as ToString gives it, for the lookup of a fixed offset. Only small integers have names.
fn offset_of(value: f64) -> Option<i8> {
    (value.fract() == 0.0 && value.abs() <= 100.0).then_some(value as i8)
}

/// PartitionRelativeTimePattern. `value` is finite. `unit` is a singular unit.
fn partition(vm: &Vm, f: &RelativeTimeFormat, value: f64, unit: &str) -> Vec<RelativePart> {
    let data = host(vm).relative_time(&f.data_locale, unit, f.width).unwrap_or_else(|| RelativeTimeData::root(unit));
    if f.auto {
        if let Some(name) = offset_of(value).and_then(|n| data.named.iter().find(|(offset, _)| *offset == n)) {
            return vec![("literal", name.1.clone(), false)];
        }
    }
    let past = value < 0.0 || (value == 0.0 && value.is_sign_negative());
    let patterns = if past { &data.past } else { &data.future };
    let number = Num::from_f64(value.abs());
    let Some(nf) = &f.number_format else { return Vec::new() };
    let category = nf.plural_category(&number, false);
    let pattern = by_plural(patterns, category).unwrap_or("{0}");
    let mut out = Vec::new();
    let (before, after) = pattern.split_once("{0}").map_or((pattern, None), |(b, a)| (b, Some(a)));
    if !before.is_empty() {
        out.push(("literal", before.to_string(), false));
    }
    if let Some(after) = after {
        out.extend(nf.format_to_parts(&number).into_iter().map(|(ty, text)| (ty, text, true)));
        if !after.is_empty() {
            out.push(("literal", after.to_string(), false));
        }
    }
    out
}

fn this_format(vm: &mut Vm, this: Value, method: &str) -> JsResult<RelativeTimeFormat> {
    match intl_data(vm, this) {
        Some(IntlData::RelativeTimeFormat(f)) => Ok((**f).clone()),
        _ => vm.type_err(&format!("Intl.RelativeTimeFormat.prototype.{method} called on an object that is not an Intl.RelativeTimeFormat")),
    }
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.RelativeTimeFormat must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::RelativeTimeFormat(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = coerce_options(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let nu = string_option(vm, options, "numberingSystem", &[])?;
    if nu.as_deref().is_some_and(|v| !tag::is_type(v)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    let r = resolve_locale(vm, &requested, &["nu"], &[("nu", nu)], &numberformat::nu_key_data);
    let width = string_option(vm, options, "style", &["long", "short", "narrow"])?.and_then(|s| Width::from_name(&s)).unwrap_or(Width::Long);
    let auto = string_option(vm, options, "numeric", &["always", "auto"])?.as_deref() == Some("auto");
    let numbering_system = r.get("nu").to_string();
    // The number format has the locale and the numbering system, and the default options.
    let nf = numberformat::build(vm, &r.locale, &r.data_locale, &numbering_system, Settings::default());
    let slots = RelativeTimeFormat { locale: r.locale, data_locale: r.data_locale, numbering_system, width, auto, number_format: Some(Rc::new(nf)) };
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::RelativeTimeFormat(Box::new(slots));
    }
    Ok(obj)
}

/// The shared start of `format` and `formatToParts`: the arguments, their checks, and the parts.
fn parts_of(vm: &mut Vm, this: Value, args: &[Value], method: &str) -> JsResult<(Vec<RelativePart>, &'static str)> {
    let f = this_format(vm, this, method)?;
    let value = vm.to_number(arg(args, 0))?;
    let unit = vm.to_rust_string(arg(args, 1))?;
    if !value.is_finite() {
        return vm.range_err("The value of a relative time must be a finite number");
    }
    let Some(unit) = singular_unit(&unit) else { return vm.range_err(&format!("Invalid unit: {unit}")) };
    Ok((partition(vm, &f, value, unit), unit))
}

fn format(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (parts, _) = parts_of(vm, this, args, "format")?;
    let text: String = parts.iter().map(|(_, text, _)| text.as_str()).collect();
    Ok(vm.str(&text))
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (parts, unit) = parts_of(vm, this, args, "formatToParts")?;
    let mut out = Vec::new();
    for (ty, text, of_number) in parts {
        let o = vm.new_object();
        set_str(vm, o, "type", ty);
        set_str(vm, o, "value", &text);
        if of_number {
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
    set_str(vm, o, "style", f.width.name());
    set_str(vm, o, "numeric", if f.auto { "auto" } else { "always" });
    set_str(vm, o, "numberingSystem", &f.numbering_system);
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "RelativeTimeFormat", 0, ctor, PROTO);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "format", 2, format);
    vm.method(proto, "formatToParts", 2, format_to_parts);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(singular_unit("days"), Some("day"));
        assert_eq!(singular_unit("quarter"), Some("quarter"));
        assert_eq!(singular_unit("dayss"), None);
        assert_eq!(singular_unit("millisecond"), None);
    }

    #[test]
    fn offsets() {
        assert_eq!(offset_of(-1.0), Some(-1));
        assert_eq!(offset_of(-0.0), Some(0));
        assert_eq!(offset_of(1.5), None);
        assert_eq!(offset_of(1e9), None);
    }

    #[test]
    fn root_patterns() {
        let d = RelativeTimeData::root("day");
        assert_eq!(by_plural(&d.past, PluralCategory::Other), Some("{0} days ago"));
        assert_eq!(by_plural(&d.future, PluralCategory::One), Some("in {0} day"));
    }
}
