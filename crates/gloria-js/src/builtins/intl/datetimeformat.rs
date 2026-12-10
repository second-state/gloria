//! `Intl.DateTimeFormat`: a shell. The date and time formats are not implemented.
//!
//! The shell exists because the shared code of other services and of the tests makes objects of all constructors.
//! What the shell does:
//! - The constructor (with and without `new`) canonicalizes the locales and resolves the locale with the keys
//!   `ca`, `hc`, and `nu`. It reads the options `localeMatcher`, `calendar`, `numberingSystem`, `hourCycle`, and `timeZone`.
//! - `supportedLocalesOf` works.
//! - `resolvedOptions` gives `locale`, `calendar`, `numberingSystem`, and `timeZone`.
//!
//! What reports "not implemented" (`vm.unsupported`, not a JavaScript error):
//! - Each date or time option that is given (`weekday`, `year`, `dateStyle`, `hour12`, ...).
//! - A time zone other than `UTC`.
//! - `format`, `formatToParts`, `formatRange`, and `formatRangeToParts`.
//! - The legacy behavior of a call with an `Intl.DateTimeFormat` object as `this`.

use super::data::LocaleInfo;
use super::tag;
use super::*;

const PROTO: &str = "IntlDateTimeFormatPrototype";

/// The internal slots that the shell has.
#[derive(Default)]
pub struct DateTimeFormat {
    pub locale: String,
    pub calendar: String,
    pub numbering_system: String,
    pub time_zone: String,
}

/// The options that select a date or time format. The shell does not implement them.
const FORMAT_OPTIONS: [&str; 15] = [
    "hour12", "weekday", "era", "year", "month", "day", "dayPeriod", "hour", "minute", "second", "fractionalSecondDigits", "timeZoneName", "formatMatcher", "dateStyle", "timeStyle",
];

/// The values that a locale supports for an extension key, the default first.
fn key_data(h: &dyn data::LocaleData, locale: &str, key: &str) -> Vec<String> {
    let info = h.locale_info(locale).unwrap_or_else(LocaleInfo::root);
    let mut list = match key {
        "ca" => {
            let mut list = info.calendars;
            list.extend(h.supported_values("calendar").unwrap_or_else(|| vec!["gregory".into(), "iso8601".into()]));
            list
        }
        "hc" => {
            let mut list = info.hour_cycles;
            list.extend(["h11", "h12", "h23", "h24"].map(String::from));
            list
        }
        _ => {
            let mut list = info.numbering_systems;
            list.extend(numberformat::numbering_systems().iter().map(|s| s.to_string()));
            list
        }
    };
    let mut seen = Vec::new();
    list.retain(|v| {
        let new = !seen.contains(v);
        seen.push(v.clone());
        new
    });
    list
}

const CTOR: &str = "IntlDateTimeFormat";

fn ctor(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let obj = create(vm, nt, PROTO, IntlData::DateTimeFormat(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = coerce_options(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let calendar = string_option(vm, options, "calendar", &[])?;
    if calendar.as_deref().is_some_and(|c| !tag::is_type(c)) {
        return vm.range_err("The calendar option is not a valid type");
    }
    let numbering = string_option(vm, options, "numberingSystem", &[])?;
    if numbering.as_deref().is_some_and(|n| !tag::is_type(n)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    let hour_cycle = string_option(vm, options, "hourCycle", &["h11", "h12", "h23", "h24"])?;
    let time_zone = getp(vm, options, "timeZone")?;
    let time_zone = if time_zone.is_undefined() { "UTC".to_string() } else { vm.to_rust_string(time_zone)? };
    if !time_zone.eq_ignore_ascii_case("UTC") {
        return vm.unsupported("Intl.DateTimeFormat with a time zone other than UTC");
    }
    for name in FORMAT_OPTIONS {
        if !getp(vm, options, name)?.is_undefined() {
            return vm.unsupported(&format!("Intl.DateTimeFormat with the option {name}"));
        }
    }
    let r = resolve_locale(vm, &requested, &["ca", "hc", "nu"], &[("ca", calendar), ("hc", hour_cycle), ("nu", numbering)], &key_data);
    let slots = DateTimeFormat { calendar: r.get("ca").to_string(), numbering_system: r.get("nu").to_string(), time_zone: "UTC".to_string(), locale: r.locale };
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::DateTimeFormat(Box::new(slots));
    }
    // The legacy mode (ChainDateTimeFormat): a call without `new` on an object that inherits from the prototype
    // stores the new object in that object, under %IntlLegacyConstructedSymbol%.
    if nt.is_undefined() && this.is_object() {
        let active = Value::obj(vm.realm.intrinsics[CTOR]);
        if vm.ordinary_has_instance(active, this)? {
            if let (sym, Some(target)) = (fallback_symbol(vm), this.as_obj()) {
                let desc = crate::ops::PropDesc { value: Some(obj), writable: Some(false), enumerable: Some(false), configurable: Some(false), ..Default::default() };
                vm.define_or_throw(target, PropKey::Symbol(sym), &desc)?;
                return Ok(this);
            }
        }
    }
    Ok(obj)
}

fn check_this(vm: &mut Vm, this: Value, method: &str) -> JsResult<()> {
    match intl_data(vm, this) {
        Some(IntlData::DateTimeFormat(_)) => Ok(()),
        _ => vm.type_err(&format!("Intl.DateTimeFormat.prototype.{method} called on an object that is not an Intl.DateTimeFormat")),
    }
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    check_this(vm, this, "resolvedOptions")?;
    let Some(IntlData::DateTimeFormat(d)) = intl_data(vm, this) else { unreachable!() };
    let (locale, calendar, numbering, zone) = (d.locale.clone(), d.calendar.clone(), d.numbering_system.clone(), d.time_zone.clone());
    let o = vm.new_object();
    set_str(vm, o, "locale", &locale);
    set_str(vm, o, "calendar", &calendar);
    set_str(vm, o, "numberingSystem", &numbering);
    set_str(vm, o, "timeZone", &zone);
    Ok(Value::obj(o))
}

/// The methods that format. The index selects the name.
fn not_implemented<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let name = ["format", "formatToParts", "formatRange", "formatRangeToParts"][I];
    check_this(vm, this, name)?;
    vm.unsupported(&format!("Intl.DateTimeFormat.prototype.{name}"))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "DateTimeFormat", 0, ctor, PROTO);
    vm.realm.intrinsics.insert(CTOR, c);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
    vm.getter(proto, "format", not_implemented::<0>);
    vm.method(proto, "formatToParts", 1, not_implemented::<1>);
    vm.method(proto, "formatRange", 2, not_implemented::<2>);
    vm.method(proto, "formatRangeToParts", 2, not_implemented::<3>);
}
