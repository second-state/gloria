//! `Intl.Collator`.
//!
//! - `order.rs` has the Unicode Collation Algorithm (UTS 10) with the CLDR root collation and the tailorings of UTS 35,
//!   part 5. The tables come from the host (`LocaleData::collation_root`, `collation_table`), and a script made them:
//!   the engine does not read rules.
//! - `simple.rs` has the order of a host without collation data.
//!
//! The differences from ICU (the order of Chrome):
//! - The numeric order compares two numbers of any length by their value up to 65535 digits. ICU divides a number with more than
//!   254 digits.
//! - The accents of Canadian French compare from the end of the full string. ICU does this for each part between two
//!   U+FFFE characters.
//! - A sequence of more than 1024 combining marks is not in the canonical order. A discontiguous contraction
//!   examines at most 64 marks after its characters.
//! - With `ignorePunctuation`, a mark after punctuation has no weight (UTS 10, section 4). ICU gives some spacing marks their
//!   weight if the texts are the same up to the mark.
//! - With `numeric`, ICU does not find the start of a number with digits of another script if the locale has a tailoring.
//!
//! - `de-u-co-eor` has the rules of CLDR (`draft="provisional"`). Chrome has the `eor` order of the root for it.
//!
//! A collator for `usage: "search"` has the `search` order of its locale, so the `co` key has no effect: its
//! `collation` is `default`. `resolvedOptions().collation` is `default` when no `co` value is in the request (ECMA-402). Chrome gives the name of the
//! default type for `zh` (`pinyin`).

mod order;
mod simple;

use std::cmp::Ordering;

use super::data::LocaleData;
use super::*;
use order::{Order, Scratch, Settings};
use simple::Simple;

const PROTO: &str = "IntlCollatorPrototype";

const SENSITIVITIES: [&str; 4] = ["base", "accent", "case", "variant"];
const CASE_FIRST: [&str; 3] = ["false", "upper", "lower"];

/// The internal slots of an `Intl.Collator` object.
#[derive(Default)]
pub struct Collator {
    locale: String,
    search: bool,
    /// An index into `SENSITIVITIES`.
    sensitivity: u8,
    ignore_punctuation: bool,
    collation: String,
    numeric: bool,
    /// An index into `CASE_FIRST`.
    case_first: u8,
    /// The order of the tables of the host. `None` is the calculated order.
    order: Option<Rc<Order>>,
}

/// The parts of `IntlState` for the comparison.
#[derive(Default)]
pub(crate) struct CollatorCache {
    /// The last orders. An order has a table for its fast path, and the objects with the same settings share it.
    orders: Vec<Rc<Order>>,
    /// The last collators of `localeCompare` without options.
    collators: Vec<Kept>,
    scratch: Scratch,
}

/// The text of a locale and its collator. `None` is the default locale.
type Kept = (Option<Rc<[u16]>>, Rc<Collator>);

/// The number of entries of each list of `CollatorCache`.
const CACHE: usize = 8;

impl Collator {
    /// The bytes that the collator needs. The collators with the same order share its bytes.
    pub(super) fn bytes(&self) -> usize {
        size_of::<Collator>() + self.order.as_ref().map_or(0, |o| o.bytes() / Rc::strong_count(o).max(1))
    }

    /// Compare two strings: -1, 0, or 1.
    pub(crate) fn compare(&self, vm: &mut Vm, a: &[u16], b: &[u16]) -> JsResult<i32> {
        let order = match &self.order {
            Some(order) => {
                let mut scratch = std::mem::take(&mut vm.intl.collation.scratch);
                let order = order.compare(a, b, &mut scratch, &mut |n| vm.tick(n));
                vm.intl.collation.scratch = scratch;
                order?
            }
            None => {
                let units = a.len() + b.len();
                vm.tick(units as u64 / 4)?;
                // The calculated order makes the keys of the two strings.
                vm.heap_room(units.saturating_mul(24), "The strings are too long to compare")?;
                Simple { sensitivity: self.sensitivity, ignore_punctuation: self.ignore_punctuation, numeric: self.numeric, upper_first: self.case_first == 1 }.compare(a, b)
            }
        };
        Ok(order as i32)
    }
}

/// The order for the tables of the host. The objects share the orders.
fn order_for(vm: &mut Vm, locale: &str, collation: &str, settings: Settings) -> Option<Rc<Order>> {
    let host = host(vm);
    let root = host.collation_root()?;
    let table = host.collation_table(locale, collation);
    let orders = &mut vm.intl.collation.orders;
    if let Some(i) = orders.iter().position(|o| o.is(root, table, settings)) {
        return Some(orders[i].clone());
    }
    let order = Rc::new(Order::new(root, table, settings));
    if orders.len() == CACHE {
        orders.remove(0);
    }
    orders.push(order.clone());
    Some(order)
}

/// The collator of `localeCompare`. A call with a locale that is a string and without options has no effect that a script
/// can see, so the engine keeps the result.
pub(crate) fn locale_collator(vm: &mut Vm, locales: Value, options: Value) -> JsResult<Rc<Collator>> {
    let key = match locales.as_str() {
        Some(s) if options.is_undefined() && vm.heap.str_len(s) <= 64 => Some(vm.heap.str_data(s).clone()),
        None if options.is_undefined() && locales.is_undefined() => None,
        _ => return Ok(Rc::new(new_collator(vm, locales, options)?)),
    };
    if let Some((_, c)) = vm.intl.collation.collators.iter().find(|(k, _)| *k == key) {
        return Ok(c.clone());
    }
    let c = Rc::new(new_collator(vm, locales, options)?);
    let collators = &mut vm.intl.collation.collators;
    if collators.len() == CACHE {
        collators.remove(0);
    }
    collators.push((key, c.clone()));
    Ok(c)
}

/// A function that compares two strings with the tables of a data source, without an engine. It is for the tests of a data
/// source: the conformance files of CLDR need the fourth level of `shifted`, and ECMA-402 does not give it to a script.
/// `levels` is the number of levels, from 1 to 4. `None` means that the data source has no root collation.
pub fn comparer(data: &dyn LocaleData, locale: &str, collation: &str, shifted: bool, levels: u8) -> Option<impl FnMut(&[u16], &[u16]) -> Ordering> {
    let settings = Settings { strength: levels, case_level: false, case_first: 0, shifted, numeric: false };
    let order = Order::new(data.collation_root()?, data.collation_table(locale, collation), settings);
    let mut scratch = Scratch::default();
    Some(move |a: &[u16], b: &[u16]| order.compare(a, b, &mut scratch, &mut |_| Ok(())).unwrap_or(Ordering::Equal))
}

/// The collation types that are names of a usage, not of a collation. They are not values of `co`.
fn is_usage_name(v: &str) -> bool {
    matches!(v, "standard" | "search" | "default")
}

/// The values that a locale supports for an extension key of Collator, the default first. A collator for `search` has one
/// order for each locale, so the key `co` has no effect on it.
fn key_data(host: &dyn LocaleData, locale: &str, key: &str, search: bool) -> Vec<String> {
    let list: Vec<&str> = match key {
        "co" if search => vec!["default"],
        "co" => {
            // Without data, `emoji` and `eor` (European ordering rules) are the calculated order.
            let types = host.collation_types(locale).unwrap_or_else(|| vec!["emoji".to_string(), "eor".to_string()]);
            return ["default".to_string()].into_iter().chain(types).collect();
        }
        "kn" => vec!["false", "true"],
        _ => match host.collation_table(locale, if search { "search" } else { "standard" }).and_then(|t| t.case_first) {
            Some("upper") => vec!["upper", "false", "lower"],
            Some("lower") => vec!["lower", "false", "upper"],
            _ => vec!["false", "lower", "upper"],
        },
    };
    list.into_iter().map(str::to_string).collect()
}

/// The steps of the constructor after the object is made (InitializeCollator).
pub(crate) fn new_collator(vm: &mut Vm, locales: Value, options: Value) -> JsResult<Collator> {
    let mut requested = canonicalize_locale_list(vm, locales)?;
    let options = coerce_options(vm, options)?;
    let usage = string_option(vm, options, "usage", &["sort", "search"])?;
    locale_matcher_option(vm, options)?;
    let collation = string_option(vm, options, "collation", &[])?;
    if collation.as_deref().is_some_and(|c| !tag::is_type(c)) {
        return vm.range_err("The collation option is not a valid type");
    }
    let numeric = bool_option(vm, options, "numeric")?.map(|b| b.to_string());
    let case_first = string_option(vm, options, "caseFirst", &["upper", "lower", "false"])?;
    // `standard` and `search` are not values of the `co` key: remove them from the request.
    for locale in requested.iter_mut() {
        if let Some(mut t) = tag::Tag::parse(locale) {
            if t.keyword("co").is_some_and(is_usage_name) {
                t.keywords.retain(|(k, _)| k != "co");
                *locale = t.to_text();
            }
        }
    }
    let collation = collation.filter(|c| !is_usage_name(&c.to_ascii_lowercase()));
    let search = usage.as_deref() == Some("search");
    let values = |host: &dyn LocaleData, locale: &str, key: &str| key_data(host, locale, key, search);
    let r = resolve_locale(vm, &requested, &["co", "kn", "kf"], &[("co", collation), ("kn", numeric), ("kf", case_first)], &values);
    let sensitivity = string_option(vm, options, "sensitivity", &SENSITIVITIES)?;
    let sensitivity = sensitivity.and_then(|s| SENSITIVITIES.iter().position(|x| *x == s)).unwrap_or(3) as u8;
    let ignore_punctuation = bool_option(vm, options, "ignorePunctuation")?;
    let collation = r.get("co").to_string();
    let tailoring = if search {
        "search"
    } else if collation == "default" {
        "standard"
    } else {
        collation.as_str()
    };
    let ignore_punctuation = ignore_punctuation.unwrap_or_else(|| host(vm).collation_table(&r.data_locale, tailoring).is_some_and(|t| t.shifted));
    let numeric = r.get("kn") == "true";
    let case_first = CASE_FIRST.iter().position(|x| *x == r.get("kf")).unwrap_or(0) as u8;
    let settings = Settings { strength: [1, 2, 1, 3][sensitivity as usize], case_level: sensitivity == 2, case_first, shifted: ignore_punctuation, numeric };
    let order = order_for(vm, &r.data_locale, tailoring, settings);
    Ok(Collator { locale: r.locale.clone(), search, sensitivity, ignore_punctuation, numeric, case_first, collation, order })
}

fn collator_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    // A call without `new` makes a new object too.
    let nt = vm.new_target;
    let obj = create(vm, nt, PROTO, IntlData::Collator(Rc::default()))?;
    let c = new_collator(vm, arg(args, 0), arg(args, 1))?;
    vm.heap.charge(c.bytes());
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::Collator(Rc::new(c));
    }
    Ok(obj)
}

fn this_collator(vm: &mut Vm, this: Value, method: &str) -> JsResult<Rc<Collator>> {
    match intl_data(vm, this) {
        Some(IntlData::Collator(c)) => Ok(c.clone()),
        _ => vm.type_err(&format!("Intl.Collator.prototype.{method} called on an object that is not an Intl.Collator")),
    }
}

/// The function that the `compare` getter gives. The collator is the captured value.
fn bound_compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let target = vm.callee_data().first().copied().unwrap_or(Value::UNDEFINED);
    let c = this_collator(vm, target, "compare")?;
    let x = vm.to_u16(arg(args, 0))?;
    let y = vm.to_u16(arg(args, 1))?;
    Ok(Value::int(c.compare(vm, &x, &y)?))
}

fn get_compare(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    this_collator(vm, this, "compare")?;
    if let Some(f) = intl_object_mut(vm, this).and_then(|o| o.values.first().copied()) {
        return Ok(f);
    }
    let f = vm.make_native_closure("", 2, bound_compare, vec![this]);
    if let Some(o) = intl_object_mut(vm, this) {
        o.values.push(f);
    }
    Ok(f)
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let c = this_collator(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &c.locale);
    set_str(vm, o, "usage", if c.search { "search" } else { "sort" });
    set_str(vm, o, "sensitivity", SENSITIVITIES[c.sensitivity as usize]);
    set_prop(vm, o, "ignorePunctuation", Value::bool(c.ignore_punctuation));
    set_str(vm, o, "collation", &c.collation);
    set_prop(vm, o, "numeric", Value::bool(c.numeric));
    set_str(vm, o, "caseFirst", CASE_FIRST[c.case_first as usize]);
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (ctor, proto) = class(vm, intl, "Collator", 0, collator_ctor, PROTO);
    vm.method(ctor, "supportedLocalesOf", 1, supported_locales_of);
    vm.getter(proto, "compare", get_compare);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
}

