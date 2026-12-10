//! `Intl.ListFormat`.
//!
//! The patterns come from the host (`LocaleData::list_patterns`). When the host has no patterns for a locale,
//! the engine uses the root patterns: each pattern is `{0}, {1}`. The root patterns have no words.
//!
//! The interface for other services (DurationFormat) is `format_list`: it formats a list of strings from Rust
//! and makes no JavaScript objects.

use super::data::{ListKind, ListPatterns, Width};
use super::*;

const PROTO: &str = "IntlListFormatPrototype";

/// The internal slots of an `Intl.ListFormat` object.
pub struct ListFormat {
    /// The resolved locale.
    pub locale: String,
    /// The available locale that gives the data.
    pub data_locale: String,
    pub kind: ListKind,
    pub width: Width,
}

impl Default for ListFormat {
    fn default() -> ListFormat {
        ListFormat { locale: String::new(), data_locale: String::new(), kind: ListKind::Conjunction, width: Width::Long }
    }
}

/// One part of a formatted list.
#[derive(Clone, Debug, PartialEq)]
pub enum ListPart {
    /// The item with this index in the input list.
    Element(usize),
    /// Text between the items.
    Literal(String),
}

impl ListPatterns {
    /// The patterns of the root locale: a comma and a space between all items.
    pub fn root() -> ListPatterns {
        let p = || "{0}, {1}".to_string();
        ListPatterns { start: p(), middle: p(), end: p(), pair: p() }
    }
}

/// Replace `{0}` and `{1}` of a pattern with two lists of parts.
fn apply(pattern: &str, first: Vec<ListPart>, second: Vec<ListPart>) -> Vec<ListPart> {
    let mut out = Vec::new();
    let (mut first, mut second) = (Some(first), Some(second));
    let mut rest = pattern;
    while !rest.is_empty() {
        let next = [rest.find("{0}"), rest.find("{1}")].into_iter().flatten().min();
        let Some(pos) = next else {
            out.push(ListPart::Literal(rest.to_string()));
            break;
        };
        if pos > 0 {
            out.push(ListPart::Literal(rest[..pos].to_string()));
        }
        let slot = if rest[pos..].starts_with("{0}") { &mut first } else { &mut second };
        out.extend(slot.take().unwrap_or_default());
        rest = &rest[pos + 3..];
    }
    out
}

/// FormatListToParts on indexes: the result refers to the items `0..count`.
pub(crate) fn list_parts(patterns: &ListPatterns, count: usize) -> Vec<ListPart> {
    match count {
        0 => Vec::new(),
        1 => vec![ListPart::Element(0)],
        2 => apply(&patterns.pair, vec![ListPart::Element(0)], vec![ListPart::Element(1)]),
        _ => {
            let mut parts = apply(&patterns.end, vec![ListPart::Element(count - 2)], vec![ListPart::Element(count - 1)]);
            for i in (0..count - 2).rev() {
                let pattern = if i == 0 { &patterns.start } else { &patterns.middle };
                parts = apply(pattern, vec![ListPart::Element(i)], parts);
            }
            parts
        }
    }
}

/// The patterns of an available locale, or the root patterns.
pub(crate) fn patterns(vm: &Vm, locale: &str, kind: ListKind, width: Width) -> ListPatterns {
    host(vm).list_patterns(locale, kind, width).unwrap_or_else(ListPatterns::root)
}

/// Format `count` items for another service. `locale` is an available locale (the data locale of the service).
/// The caller replaces each `ListPart::Element(i)` with its item `i`.
pub(crate) fn format_list(vm: &Vm, locale: &str, kind: ListKind, width: Width, count: usize) -> Vec<ListPart> {
    list_parts(&patterns(vm, locale, kind, width), count)
}

fn this_format(vm: &mut Vm, this: Value, method: &str) -> JsResult<(String, ListKind, Width, String)> {
    match intl_data(vm, this) {
        Some(IntlData::ListFormat(f)) => Ok((f.data_locale.clone(), f.kind, f.width, f.locale.clone())),
        _ => vm.type_err(&format!("Intl.ListFormat.prototype.{method} called on an object that is not an Intl.ListFormat")),
    }
}

fn kind_name(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Conjunction => "conjunction",
        ListKind::Disjunction => "disjunction",
        ListKind::Unit => "unit",
    }
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.ListFormat must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::ListFormat(Box::default()))?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let options = options_object(vm, arg(args, 1))?;
    locale_matcher_option(vm, options)?;
    let r = resolve_locale(vm, &requested, &[], &[], &|_, _, _| Vec::new());
    let kind = match string_option(vm, options, "type", &["conjunction", "disjunction", "unit"])?.as_deref() {
        Some("disjunction") => ListKind::Disjunction,
        Some("unit") => ListKind::Unit,
        _ => ListKind::Conjunction,
    };
    let width = string_option(vm, options, "style", &["long", "short", "narrow"])?.and_then(|s| Width::from_name(&s)).unwrap_or(Width::Long);
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::ListFormat(Box::new(ListFormat { locale: r.locale, data_locale: r.data_locale, kind, width }));
    }
    Ok(obj)
}

/// StringListFromIterable.
fn string_list(vm: &mut Vm, iterable: Value) -> JsResult<Vec<String>> {
    let mut list = Vec::new();
    if iterable.is_undefined() {
        return Ok(list);
    }
    let (it, next) = vm.get_iterator(iterable)?;
    while let Some(v) = vm.iter_step(it, next)? {
        vm.tick(4)?;
        if !v.is_string() {
            let error = vm.make_error(crate::interp::ErrorType::Type, "Each item of the list must be a string");
            // The error of the close is not used: the TypeError wins.
            let _ = vm.iter_close(it);
            return Err(error);
        }
        list.push(vm.to_rust_string(v)?);
    }
    Ok(list)
}

fn format(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (locale, kind, width, _) = this_format(vm, this, "format")?;
    let list = string_list(vm, arg(args, 0))?;
    let mut out = String::new();
    for part in format_list(vm, &locale, kind, width, list.len()) {
        match part {
            ListPart::Element(i) => out.push_str(&list[i]),
            ListPart::Literal(text) => out.push_str(&text),
        }
    }
    Ok(vm.str(&out))
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (locale, kind, width, _) = this_format(vm, this, "formatToParts")?;
    let list = string_list(vm, arg(args, 0))?;
    let parts: Vec<(&str, String)> = format_list(vm, &locale, kind, width, list.len())
        .into_iter()
        .map(|part| match part {
            ListPart::Element(i) => ("element", list[i].clone()),
            ListPart::Literal(text) => ("literal", text),
        })
        .collect();
    Ok(parts_array(vm, &parts, &[]))
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, kind, width, locale) = this_format(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &locale);
    set_str(vm, o, "type", kind_name(kind));
    set_str(vm, o, "style", width.name());
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "ListFormat", 0, ctor, PROTO);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "format", 1, format);
    vm.method(proto, "formatToParts", 1, format_to_parts);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(patterns: &ListPatterns, items: &[&str]) -> String {
        list_parts(patterns, items.len())
            .into_iter()
            .map(|p| match p {
                ListPart::Element(i) => items[i].to_string(),
                ListPart::Literal(t) => t,
            })
            .collect()
    }

    #[test]
    fn lists() {
        let en = ListPatterns { start: "{0}, {1}".into(), middle: "{0}, {1}".into(), end: "{0}, and {1}".into(), pair: "{0} and {1}".into() };
        assert_eq!(text(&en, &[]), "");
        assert_eq!(text(&en, &["a"]), "a");
        assert_eq!(text(&en, &["a", "b"]), "a and b");
        assert_eq!(text(&en, &["a", "b", "c", "d"]), "a, b, c, and d");
        // A pattern can have the second item first.
        let odd = ListPatterns { start: "{1}<{0}".into(), middle: "{0}|{1}".into(), end: "{0}&{1}!".into(), pair: "{0}+{1}".into() };
        assert_eq!(text(&odd, &["a", "b", "c", "d"]), "b|c&d!<a");
        assert_eq!(text(&ListPatterns::root(), &["a", "b", "c"]), "a, b, c");
    }
}
