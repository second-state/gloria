//! ECMA-402: the `Intl` object and the abstract operations that all services use.
//!
//! The engine has the algorithms. The locale data comes from the host (`data.rs`, `Engine::set_locale_data`).
//! Without a host, the only locale is `en` with the root data of each service.
//!
//! Each service is one file. A service keeps its internal slots in `IntlData`.
//! Limits:
//! - The `best fit` locale matcher is the `lookup` matcher.

mod alias_tables;
pub(crate) mod casing;
mod collator;
pub mod data;
pub(crate) mod datetimeformat;
pub(crate) mod decimal;
mod displaynames;
pub(crate) mod durationformat;
mod listformat;
mod locale;
pub(crate) mod numberformat;
pub(crate) mod pluralrules;
mod relativetimeformat;
mod segment_tables;
mod segmenter;
pub(crate) mod tag;

use std::collections::HashSet;
use std::rc::Rc;

use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

use data::LocaleData;
use tag::Tag;

/// The state of `Intl` in one engine: the data source of the host, and values that the engine keeps.
#[derive(Default)]
pub struct IntlState {
    pub host: Option<Box<dyn LocaleData>>,
    /// The available locales of the host. The engine reads them one time.
    available: Option<Rc<HashSet<String>>>,
    /// %IntlLegacyConstructedSymbol% of each realm, by the id of the realm.
    pub(crate) fallback_symbols: std::collections::HashMap<u16, SymId>,
    pub(crate) collation: collator::CollatorCache,
}

impl IntlState {
    pub fn set_host(&mut self, host: Box<dyn LocaleData>) {
        self.host = Some(host);
        self.available = None;
        self.collation = Default::default();
    }
}

/// The data source when the host gives none: the locale `en`, and no records. Each service then uses its root data.
struct NoHost;

impl LocaleData for NoHost {
    fn available_locales(&self) -> Vec<String> {
        vec!["en".to_string()]
    }

    fn likely_subtags(&self, key: &str) -> Option<String> {
        matches!(key, "en" | "en-Latn" | "en-US" | "en-Latn-US" | "und" | "und-Latn" | "und-US" | "und-Latn-US").then(|| "en-Latn-US".to_string())
    }
}

/// An `Intl` object: the internal slots of its service, and the heap values that it holds (for the GC).
pub struct IntlObject {
    pub data: IntlData,
    pub values: Vec<Value>,
}

/// The internal slots of each kind of `Intl` object.
pub enum IntlData {
    Locale(Box<Tag>),
    Collator(Rc<collator::Collator>),
    NumberFormat(Box<numberformat::NumberFormat>),
    PluralRules(Box<pluralrules::PluralRules>),
    ListFormat(Box<listformat::ListFormat>),
    RelativeTimeFormat(Box<relativetimeformat::RelativeTimeFormat>),
    DisplayNames(Box<displaynames::DisplayNames>),
    Segmenter(Box<segmenter::Segmenter>),
    /// A %Segments% object or a %SegmentIterator% object. The string is in `IntlObject::values`.
    Segments(Box<segmenter::Segments>),
    DurationFormat(Box<durationformat::DurationFormat>),
    DateTimeFormat(Box<Rc<datetimeformat::DateTimeFormat>>),
}

impl IntlData {
    /// An estimate of the bytes of the internal slots. A service object holds short lists and short strings.
    pub fn bytes(&self) -> usize {
        match self {
            IntlData::Locale(_) => 256,
            IntlData::Segments(_) => 64,
            // Many DateTimeFormat objects can share one format.
            IntlData::DateTimeFormat(_) => 512,
            IntlData::Collator(c) => 512 + c.bytes(),
            _ => 512,
        }
    }
}

pub(crate) fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).copied().unwrap_or(Value::UNDEFINED)
}

impl IntlState {
    /// The symbols that the state holds. The GC keeps them.
    pub(crate) fn symbols(&self) -> impl Iterator<Item = SymId> + '_ {
        self.fallback_symbols.values().copied()
    }
}

/// %IntlLegacyConstructedSymbol% of the current realm. The engine makes it at the first use.
pub(crate) fn fallback_symbol(vm: &mut Vm) -> SymId {
    let realm = vm.heap.realm_id;
    if let Some(sym) = vm.intl.fallback_symbols.get(&realm) {
        return *sym;
    }
    let d: Rc<[u16]> = "IntlLegacyConstructedSymbol".encode_utf16().collect();
    let sym = vm.heap.new_symbol(Some(d));
    vm.intl.fallback_symbols.insert(realm, sym);
    sym
}

/// The data source: the host, or the source with only `en`.
pub(crate) fn host(vm: &Vm) -> &dyn LocaleData {
    match &vm.intl.host {
        Some(h) => h.as_ref(),
        None => &NoHost,
    }
}

/// The likely subtags of a key, from the host.
pub(crate) fn likely(vm: &Vm) -> impl Fn(&str) -> Option<String> + '_ {
    let h = host(vm);
    move |key: &str| h.likely_subtags(key)
}

pub(crate) fn intl_data(vm: &Vm, v: Value) -> Option<&IntlData> {
    match &vm.heap.obj(v.as_obj()?).kind {
        ObjectKind::Intl(o) => Some(&o.data),
        _ => None,
    }
}

pub(crate) fn intl_object_mut(vm: &mut Vm, v: Value) -> Option<&mut IntlObject> {
    match &mut vm.heap.obj_mut(v.as_obj()?).kind {
        ObjectKind::Intl(o) => Some(o),
        _ => None,
    }
}

/// Create an `Intl` object with the prototype from `new_target`. `proto` is the name of the default prototype
/// in `vm.realm.intrinsics`. Call it before the constructor reads its arguments: the specification gets the prototype first.
pub(crate) fn create(vm: &mut Vm, new_target: Value, proto: &'static str, data: IntlData) -> JsResult<Value> {
    let p = vm.realm.intrinsics[proto];
    let kind = ObjectKind::Intl(Box::new(IntlObject { data, values: Vec::new() }));
    Ok(Value::obj(vm.create_from_ctor(new_target, p, kind)?))
}

/// Create a constructor and its prototype, and attach the constructor to the `Intl` object.
/// The prototype gets `Symbol.toStringTag` with the value `Intl.<name>`.
pub(crate) fn class(vm: &mut Vm, intl: ObjId, name: &str, length: u32, ctor: NativeFn, proto_key: &'static str) -> (ObjId, ObjId) {
    let proto = vm.new_object();
    vm.realm.intrinsics.insert(proto_key, proto);
    let c = vm.make_native(name, length, ctor, true);
    vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
    string_tag(vm, proto, &format!("Intl.{name}"));
    vm.data(intl, name, Value::obj(c), WC);
    (c, proto)
}

pub(crate) fn string_tag(vm: &mut Vm, o: ObjId, text: &str) {
    let t = vm.str(text);
    let sym = vm.realm.sym_to_string_tag;
    vm.heap.add_prop(o, PropKey::Symbol(sym), CONFIGURABLE, t, Value::UNDEFINED);
}

/// Get a property by name.
pub(crate) fn getp(vm: &mut Vm, o: Value, name: &str) -> JsResult<Value> {
    let k = vm.key(name);
    vm.get_v(o, k)
}

/// CreateDataPropertyOrThrow on a new ordinary object, for `resolvedOptions` and the parts of `formatToParts`.
pub(crate) fn set_prop(vm: &mut Vm, o: ObjId, name: &str, v: Value) {
    let k = vm.key(name);
    vm.heap.add_prop(o, k, WEC, v, Value::UNDEFINED);
}

pub(crate) fn set_str(vm: &mut Vm, o: ObjId, name: &str, text: &str) {
    let v = vm.str(text);
    set_prop(vm, o, name, v);
}

/// An array of strings.
pub(crate) fn string_array(vm: &mut Vm, items: &[String]) -> Value {
    let values: Vec<Value> = items.iter().map(|s| vm.str(s)).collect();
    Value::obj(vm.new_array(values))
}

/// An array of `{ type, value }` objects, for `formatToParts`. A part can have more properties:
/// `extra` gives the name and the value of each.
pub(crate) fn parts_array(vm: &mut Vm, parts: &[(&str, String)], extra: &[(&str, &str)]) -> Value {
    let mut out = Vec::new();
    for (ty, value) in parts {
        let o = vm.new_object();
        set_str(vm, o, "type", ty);
        set_str(vm, o, "value", value);
        for (name, v) in extra {
            set_str(vm, o, name, v);
        }
        out.push(Value::obj(o));
    }
    Value::obj(vm.new_array(out))
}

// ---- Options ----

/// CoerceOptionsToObject: `undefined` gives an object without a prototype. Other values go through ToObject.
pub(crate) fn coerce_options(vm: &mut Vm, options: Value) -> JsResult<Value> {
    if options.is_undefined() {
        return Ok(Value::obj(vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary)));
    }
    Ok(Value::obj(vm.to_object(options)?))
}

/// GetOptionsObject: `undefined` gives an object without a prototype. A value that is not an object is a TypeError.
pub(crate) fn options_object(vm: &mut Vm, options: Value) -> JsResult<Value> {
    if options.is_undefined() {
        return Ok(Value::obj(vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary)));
    }
    if options.is_object() {
        return Ok(options);
    }
    vm.type_err("The options must be an object or undefined")
}

/// GetOption for a string. `allowed` is empty when all strings are permitted.
pub(crate) fn string_option(vm: &mut Vm, options: Value, name: &str, allowed: &[&str]) -> JsResult<Option<String>> {
    let v = getp(vm, options, name)?;
    if v.is_undefined() {
        return Ok(None);
    }
    let s = vm.to_rust_string(v)?;
    if !allowed.is_empty() && !allowed.contains(&s.as_str()) {
        return vm.range_err(&format!("The value {s} is not permitted for the option {name}"));
    }
    Ok(Some(s))
}

/// GetOption for a boolean.
pub(crate) fn bool_option(vm: &mut Vm, options: Value, name: &str) -> JsResult<Option<bool>> {
    let v = getp(vm, options, name)?;
    if v.is_undefined() {
        return Ok(None);
    }
    Ok(Some(vm.to_boolean(v)))
}

/// DefaultNumberOption.
pub(crate) fn default_number_option(vm: &mut Vm, v: Value, min: f64, max: f64, fallback: Option<f64>) -> JsResult<Option<f64>> {
    if v.is_undefined() {
        return Ok(fallback);
    }
    let n = vm.to_number(v)?;
    if n.is_nan() || n < min || n > max {
        return vm.range_err("The value of a number option is out of range");
    }
    Ok(Some(n.floor()))
}

/// GetNumberOption.
pub(crate) fn number_option(vm: &mut Vm, options: Value, name: &str, min: f64, max: f64, fallback: Option<f64>) -> JsResult<Option<f64>> {
    let v = getp(vm, options, name)?;
    default_number_option(vm, v, min, max, fallback)
}

/// Read the `localeMatcher` option. The two matchers are the same in this engine.
pub(crate) fn locale_matcher_option(vm: &mut Vm, options: Value) -> JsResult<()> {
    string_option(vm, options, "localeMatcher", &["lookup", "best fit"]).map(|_| ())
}

// ---- Locales ----

/// The locale of an `Intl.Locale` object.
pub(crate) fn locale_of(vm: &Vm, v: Value) -> Option<String> {
    match intl_data(vm, v) {
        Some(IntlData::Locale(t)) => Some(t.to_text()),
        _ => None,
    }
}

/// CanonicalizeLocaleList.
pub(crate) fn canonicalize_locale_list(vm: &mut Vm, locales: Value) -> JsResult<Vec<String>> {
    let mut seen: Vec<String> = Vec::new();
    if locales.is_undefined() {
        return Ok(seen);
    }
    let mut add = |vm: &mut Vm, v: Value| -> JsResult<()> {
        if !v.is_string() && !v.is_object() {
            return vm.type_err("A locale must be a string or an object");
        }
        let text = match locale_of(vm, v) {
            Some(t) => t,
            None => vm.to_rust_string(v)?,
        };
        let canonical = tag::canonicalize(&text, &likely(vm));
        let Some(canonical) = canonical else { return vm.range_err(&format!("Incorrect locale information provided: {text}")) };
        if !seen.contains(&canonical) {
            seen.push(canonical);
        }
        Ok(())
    };
    if locales.is_string() || locale_of(vm, locales).is_some() {
        add(vm, locales)?;
        return Ok(seen);
    }
    let o = vm.to_object(locales)?;
    let ov = Value::obj(o);
    let len = vm.get(o, PropKey::Atom(vm.names.length), ov)?;
    let len = vm.to_length(len)?;
    let mut k = 0.0;
    while k < len {
        vm.tick(4)?;
        let key = vm.key_from_f64(k);
        if vm.has_property(o, key)? {
            let v = vm.get(o, key, ov)?;
            add(vm, v)?;
        }
        k += 1.0;
    }
    Ok(seen)
}

/// The available locales of the host.
pub(crate) fn available_locales(vm: &mut Vm) -> Rc<HashSet<String>> {
    if let Some(a) = &vm.intl.available {
        return a.clone();
    }
    let mut set: HashSet<String> = host(vm).available_locales().into_iter().collect();
    if set.is_empty() {
        set.insert("en".to_string());
    }
    let set = Rc::new(set);
    vm.intl.available = Some(set.clone());
    set
}

/// BestAvailableLocale: remove subtags from the end until the locale is available.
pub(crate) fn best_available(available: &HashSet<String>, locale: &str) -> Option<String> {
    let mut candidate = locale;
    loop {
        if available.contains(candidate) {
            return Some(candidate.to_string());
        }
        let mut pos = candidate.rfind('-')?;
        if pos >= 2 && candidate.as_bytes()[pos - 2] == b'-' {
            pos -= 2;
        }
        candidate = &candidate[..pos];
    }
}

/// DefaultLocale: the locale of the host, as an available locale.
pub(crate) fn default_locale(vm: &mut Vm) -> String {
    let available = available_locales(vm);
    let wanted = tag::canonicalize(&host(vm).default_locale(), &likely(vm)).unwrap_or_default();
    if let Some(found) = best_available(&available, &wanted) {
        return found;
    }
    if available.contains("en") {
        return "en".to_string();
    }
    available.iter().min().cloned().unwrap_or_else(|| "en".to_string())
}

/// The result of ResolveLocale.
pub(crate) struct Resolved {
    /// The locale with the `-u-` keywords that the service supports.
    pub locale: String,
    /// The available locale that gives the data.
    pub data_locale: String,
    /// The value of each relevant extension key.
    pub values: Vec<(&'static str, String)>,
}

impl Resolved {
    pub fn get(&self, key: &str) -> &str {
        self.values.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v.as_str())
    }
}

/// ResolveLocale. `relevant` are the extension keys of the service. `options` gives the value of an option for a key.
/// `key_data` gives the values that a locale supports for a key, with the default first.
pub(crate) fn resolve_locale(
    vm: &mut Vm,
    requested: &[String],
    relevant: &[&'static str],
    options: &[(&'static str, Option<String>)],
    key_data: &dyn Fn(&dyn LocaleData, &str, &str) -> Vec<String>,
) -> Resolved {
    let available = available_locales(vm);
    // LookupMatcher.
    let mut found = None;
    for locale in requested {
        let Some(parsed) = Tag::parse(locale) else { continue };
        if let Some(a) = best_available(&available, &parsed.without_unicode().to_text()) {
            found = Some((a, parsed.keywords.clone()));
            break;
        }
    }
    let (found_locale, keywords) = match found {
        Some(f) => f,
        None => (default_locale(vm), Vec::new()),
    };
    let mut values = Vec::new();
    let mut supported: Vec<(String, String)> = Vec::new();
    for key in relevant {
        let list = key_data(host(vm), &found_locale, key);
        let mut value = list.first().cloned().unwrap_or_default();
        let mut keyword = None;
        if let Some((_, requested_value)) = keywords.iter().find(|(k, _)| k == key) {
            if !requested_value.is_empty() {
                if list.contains(requested_value) {
                    value = requested_value.clone();
                    keyword = Some(requested_value.clone());
                }
            } else if list.iter().any(|v| v == "true") {
                value = "true".to_string();
                keyword = Some(String::new());
            }
        }
        if let Some((_, Some(option))) = options.iter().find(|(k, _)| k == key) {
            let mut option = tag::canonical_u_value(key, option);
            if option.is_empty() {
                option = "true".to_string();
            }
            if option != value && list.contains(&option) {
                value = option;
                keyword = None;
            }
        }
        if let Some(k) = keyword {
            supported.push((key.to_string(), k));
        }
        values.push((*key, value));
    }
    let mut locale = found_locale.clone();
    if !supported.is_empty() {
        let mut t = Tag::parse(&found_locale).unwrap_or_default();
        t.keywords = supported;
        t.canonicalize(&likely(vm));
        locale = t.to_text();
    }
    Resolved { locale, data_locale: found_locale, values }
}

/// The requested locales that the host has data for (LookupSupportedLocales).
pub(crate) fn supported_locales_list(vm: &mut Vm, requested: &[String]) -> Vec<String> {
    let available = available_locales(vm);
    requested
        .iter()
        .filter(|locale| Tag::parse(locale).is_some_and(|t| best_available(&available, &t.without_unicode().to_text()).is_some()))
        .cloned()
        .collect()
}

/// The body of each `supportedLocalesOf` function.
pub(crate) fn supported_locales_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = coerce_options(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let list = supported_locales_list(vm, &requested);
    Ok(string_array(vm, &list))
}

// ---- The Intl object ----

fn get_canonical_locales(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let list = canonicalize_locale_list(vm, arg(args, 0))?;
    Ok(string_array(vm, &list))
}

fn supported_values_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let key = vm.to_rust_string(arg(args, 0))?;
    let mut list: Vec<String> = match key.as_str() {
        // The calendars are the calendars of the engine: the host gives only their names.
        "calendar" => crate::builtins::temporal::calendar_ids().map(String::from).collect(),
        "collation" => host(vm).supported_values("collation").unwrap_or_default(),
        "currency" => host(vm).supported_values("currency").unwrap_or_default(),
        "numberingSystem" => numberformat::numbering_systems().iter().map(|s| s.to_string()).collect(),
        // A time zone of the host is supported when the time zone data of the host has it as a primary identifier.
        "timeZone" => {
            let mut list = host(vm).supported_values("timeZone").unwrap_or_default();
            list.retain(|name| matches!(vm.zones.lookup(name), crate::clock::Lookup::Found(i) if vm.zones.primary(i) == name));
            list.push("UTC".into());
            list
        }
        "unit" => numberformat::SANCTIONED_UNITS.iter().map(|s| s.to_string()).collect(),
        _ => return vm.range_err(&format!("Invalid key: {key}")),
    };
    list.sort();
    list.dedup();
    Ok(string_array(vm, &list))
}

pub fn install(vm: &mut Vm) {
    let intl = vm.new_object();
    string_tag(vm, intl, "Intl");
    vm.method(intl, "getCanonicalLocales", 1, get_canonical_locales);
    vm.method(intl, "supportedValuesOf", 1, supported_values_of);
    locale::install(vm, intl);
    collator::install(vm, intl);
    numberformat::install(vm, intl);
    pluralrules::install(vm, intl);
    listformat::install(vm, intl);
    relativetimeformat::install(vm, intl);
    displaynames::install(vm, intl);
    segmenter::install(vm, intl);
    durationformat::install(vm, intl);
    datetimeformat::install(vm, intl);
    let g = vm.realm.global;
    vm.data(g, "Intl", Value::obj(intl), WC);
}
