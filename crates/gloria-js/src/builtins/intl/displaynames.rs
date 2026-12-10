//! `Intl.DisplayNames`.
//!
//! The names come from the host (`LocaleData::display_name`). The engine checks and canonicalizes the code, and it
//! composes the name of a language tag from the names of its parts (UTS 35, part 2, "Locale Display Name Algorithm").
//! When the host has no name, the result is the code or `undefined`: the `fallback` option decides.
//!
//! Limits of the composition: a variant subtag and an extension have no name. The variant is given as its code.

use super::data::{DisplayNameKind, DisplayPatterns, Width};
use super::tag::{self, Tag};
use super::*;

const PROTO: &str = "IntlDisplayNamesPrototype";

/// The internal slots of an `Intl.DisplayNames` object.
pub struct DisplayNames {
    /// The resolved locale.
    pub locale: String,
    /// The available locale that gives the data.
    pub data_locale: String,
    pub width: Width,
    pub kind: DisplayNameKind,
    /// True for `fallback: "code"`, false for `fallback: "none"`.
    pub fallback_code: bool,
    /// True for `languageDisplay: "dialect"`, false for `"standard"`.
    pub dialect: bool,
}

impl Default for DisplayNames {
    fn default() -> DisplayNames {
        DisplayNames { locale: String::new(), data_locale: String::new(), width: Width::Long, kind: DisplayNameKind::Language, fallback_code: true, dialect: true }
    }
}

impl DisplayPatterns {
    /// The patterns of the root locale.
    pub fn root() -> DisplayPatterns {
        DisplayPatterns { locale_pattern: "{0} ({1})".to_string(), separator_pattern: "{0}, {1}".to_string() }
    }
}

const KINDS: [(&str, DisplayNameKind); 6] = [
    ("language", DisplayNameKind::Language),
    ("region", DisplayNameKind::Region),
    ("script", DisplayNameKind::Script),
    ("currency", DisplayNameKind::Currency),
    ("calendar", DisplayNameKind::Calendar),
    ("dateTimeField", DisplayNameKind::DateTimeField),
];

const FIELDS: [&str; 12] = ["era", "year", "quarter", "month", "weekOfYear", "weekday", "day", "dayPeriod", "hour", "minute", "second", "timeZoneName"];

fn kind_name(kind: DisplayNameKind) -> &'static str {
    KINDS.iter().find(|(_, k)| *k == kind).map_or("", |(n, _)| n)
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.DisplayNames must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::DisplayNames(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = options_object(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let r = resolve_locale(vm, &requested, &[], &[], &|_, _, _| Vec::new());
    let width = string_option(vm, options, "style", &["narrow", "short", "long"])?.and_then(|s| Width::from_name(&s)).unwrap_or(Width::Long);
    let names: Vec<&str> = KINDS.iter().map(|(n, _)| *n).collect();
    let Some(kind) = string_option(vm, options, "type", &names)? else { return vm.type_err("The type option of Intl.DisplayNames is required") };
    let kind = KINDS.iter().find(|(n, _)| *n == kind).map_or(DisplayNameKind::Language, |(_, k)| *k);
    let fallback_code = string_option(vm, options, "fallback", &["code", "none"])?.as_deref() != Some("none");
    let dialect = string_option(vm, options, "languageDisplay", &["dialect", "standard"])?.as_deref() != Some("standard");
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::DisplayNames(Box::new(DisplayNames { locale: r.locale, data_locale: r.data_locale, width, kind, fallback_code, dialect }));
    }
    Ok(obj)
}

/// CanonicalCodeForDisplayNames. `None` means that the code is not valid for the kind.
fn canonical_code(vm: &Vm, kind: DisplayNameKind, code: &str) -> Option<String> {
    let alpha = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_alphabetic());
    match kind {
        DisplayNameKind::Language => {
            let mut t = Tag::parse(code)?;
            let only_language_id = t.attributes.is_empty() && t.keywords.is_empty() && t.tlang.is_none() && t.tfields.is_empty() && t.other.is_empty() && t.private.is_none();
            if !only_language_id {
                return None;
            }
            t.canonicalize(&likely(vm));
            Some(t.to_text())
        }
        DisplayNameKind::Region => tag::is_region(code).then(|| code.to_ascii_uppercase()),
        DisplayNameKind::Script => alpha(code, 4).then(|| {
            let mut s = code.to_ascii_lowercase();
            s[..1].make_ascii_uppercase();
            s
        }),
        DisplayNameKind::Currency => alpha(code, 3).then(|| code.to_ascii_uppercase()),
        DisplayNameKind::Calendar => tag::is_type(code).then(|| tag::canonical_u_value("ca", code)),
        DisplayNameKind::DateTimeField => FIELDS.contains(&code).then(|| code.to_string()),
    }
}

/// The name of a language tag. `None` means that the host has no name for the language.
fn language_name(vm: &Vm, locale: &str, width: Width, t: &Tag, dialect: bool) -> Option<String> {
    let h = host(vm);
    let name = |kind: DisplayNameKind, code: &str| h.display_name(locale, kind, width, code);
    let lang = t.language.as_str();
    // The longest part of the tag that has a name of its own: (the name, the script is in it, the region is in it).
    let mut base = None;
    if dialect {
        if let (Some(s), Some(r)) = (&t.script, &t.region) {
            base = name(DisplayNameKind::Language, &format!("{lang}-{s}-{r}")).map(|n| (n, true, true));
        }
        if let (None, Some(s)) = (&base, &t.script) {
            base = name(DisplayNameKind::Language, &format!("{lang}-{s}")).map(|n| (n, true, false));
        }
        if let (None, Some(r)) = (&base, &t.region) {
            base = name(DisplayNameKind::Language, &format!("{lang}-{r}")).map(|n| (n, false, true));
        }
    }
    let (base, has_script, has_region) = match base {
        Some(b) => b,
        None => (name(DisplayNameKind::Language, lang)?, false, false),
    };
    // The other parts. A part without a name is given as its code.
    let mut rest = Vec::new();
    if let Some(s) = t.script.as_ref().filter(|_| !has_script) {
        rest.push(name(DisplayNameKind::Script, s).unwrap_or_else(|| s.clone()));
    }
    if let Some(r) = t.region.as_ref().filter(|_| !has_region) {
        rest.push(name(DisplayNameKind::Region, r).unwrap_or_else(|| r.clone()));
    }
    rest.extend(t.variants.iter().cloned());
    if rest.is_empty() {
        return Some(base);
    }
    let patterns = h.display_patterns(locale).unwrap_or_else(DisplayPatterns::root);
    let fill = |pattern: &str, a: &str, b: &str| {
        let mut out = String::new();
        let mut text = pattern;
        while let Some(pos) = text.find('{') {
            out.push_str(&text[..pos]);
            match text[pos..].get(..3) {
                Some("{0}") => out.push_str(a),
                Some("{1}") => out.push_str(b),
                _ => {
                    out.push('{');
                    text = &text[pos + 1..];
                    continue;
                }
            }
            text = &text[pos + 3..];
        }
        out.push_str(text);
        out
    };
    let mut joined = rest[0].clone();
    for part in &rest[1..] {
        joined = fill(&patterns.separator_pattern, &joined, part);
    }
    Some(fill(&patterns.locale_pattern, &base, &joined))
}

fn of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (locale, width, kind, fallback_code, dialect) = match intl_data(vm, this) {
        Some(IntlData::DisplayNames(d)) => (d.data_locale.clone(), d.width, d.kind, d.fallback_code, d.dialect),
        _ => return vm.type_err("Intl.DisplayNames.prototype.of called on an object that is not an Intl.DisplayNames"),
    };
    let code = vm.to_rust_string(arg(args, 0))?;
    let Some(code) = canonical_code(vm, kind, &code) else { return vm.range_err(&format!("Invalid code for the type {}: {code}", kind_name(kind))) };
    let name = match kind {
        DisplayNameKind::Language => Tag::parse(&code).and_then(|t| language_name(vm, &locale, width, &t, dialect)),
        _ => host(vm).display_name(&locale, kind, width, &code),
    };
    Ok(match name {
        Some(n) => vm.str(&n),
        None if fallback_code => vm.str(&code),
        None => Value::UNDEFINED,
    })
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (locale, width, kind, fallback_code, dialect) = match intl_data(vm, this) {
        Some(IntlData::DisplayNames(d)) => (d.locale.clone(), d.width, d.kind, d.fallback_code, d.dialect),
        _ => return vm.type_err("Intl.DisplayNames.prototype.resolvedOptions called on an object that is not an Intl.DisplayNames"),
    };
    let o = vm.new_object();
    set_str(vm, o, "locale", &locale);
    set_str(vm, o, "style", width.name());
    set_str(vm, o, "type", kind_name(kind));
    set_str(vm, o, "fallback", if fallback_code { "code" } else { "none" });
    if kind == DisplayNameKind::Language {
        set_str(vm, o, "languageDisplay", if dialect { "dialect" } else { "standard" });
    }
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "DisplayNames", 2, ctor, PROTO);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "of", 1, of);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}
