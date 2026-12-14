//! `Intl.Collator`.
//!
//! The comparison is a root order that the engine calculates. It has three levels, as the Unicode Collation
//! Algorithm (UCA) has:
//! - Primary: the base characters. White space is before punctuation, punctuation is before symbols, symbols are
//!   before digits, and digits are before letters. Letters compare without case and without accents.
//! - Secondary: the accents (the combining marks after the canonical decomposition).
//! - Tertiary: the case. Lower case is before upper case.
//!
//! Strings that are canonically equivalent are equal: the engine compares the NFD form.
//!
//! What is NOT conformant with UCA and CLDR:
//! - There is no DUCET. Within one group, the primary order is the order of the code points of the lower case
//!   letters. Thus the order of scripts, and the order of letters that have no decomposition, is not the CLDR
//!   root order. A small table gives the letters `ß æ œ ø ł đ ħ ı` their base letters. Katakana compares as hiragana.
//! - A digit of each script has its number value. Other numeric characters are symbols or letters.
//! - There are no contractions, no implicit weights for Han (the order is the code point order), and no
//!   French accent order.
//! - Tailoring: the host can give only expansions (`CollationTailoring`): a string that sorts as a second string.
//!   This is sufficient for the German phonebook order. A locale without a tailoring has the root order.
//! - The collation types `emoji` and `eor` (European ordering rules) are the types of the CLDR root. The engine accepts
//!   them for each locale. They give the root order of the engine: emoji have no special order.
//! - `ignorePunctuation` ignores white space and punctuation completely (UCA "shifted" has a fourth level).
//! - `caseFirst: "lower"` is the same as `"false"`.

use std::cmp::Ordering;

use super::data::LocaleData;
use super::*;
use crate::normalize::{ccc, normalize, Form};
use crate::regexp::has_property;

const PROTO: &str = "IntlCollatorPrototype";

const SENSITIVITIES: [&str; 4] = ["base", "accent", "case", "variant"];
const CASE_FIRST: [&str; 3] = ["false", "upper", "lower"];

/// The internal slots of an `Intl.Collator` object.
#[derive(Clone, Default)]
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
    /// The tailoring: a sequence of code points in NFD, and the sequence that it sorts as.
    expansions: Vec<(Vec<u32>, Vec<u32>)>,
}

// The groups of the primary level. The group is in the top byte of a primary weight.
const SPACE: u32 = 1 << 24;
const PUNCTUATION: u32 = 2 << 24;
const SYMBOL: u32 = 3 << 24;
const DIGIT: u32 = 4 << 24;
const LETTER: u32 = 5 << 24;

// Secondary weights. A mark has a weight that is larger than all of them.
const COMMON: u32 = 0x20;
const EXPANSION: u32 = 0x28;
const VARIANT: u32 = 0x30;
const MARK: u32 = 0x100;

/// Letters without a decomposition that sort as base letters with a secondary difference.
const BASE_LETTERS: [(u32, &str); 8] = [(0xDF, "ss"), (0xE6, "ae"), (0xF8, "o"), (0x111, "d"), (0x127, "h"), (0x131, "i"), (0x142, "l"), (0x153, "oe")];

/// The three levels of the sort key of a string.
#[derive(Default)]
struct Key {
    primary: Vec<u32>,
    secondary: Vec<u32>,
    tertiary: Vec<u8>,
}

/// The number value of a decimal digit of a script. Each range of the category Nd is a list of sets of ten digits.
fn digit_value(c: u32) -> Option<u32> {
    if c < 0x80 {
        return (0x30..0x3A).contains(&c).then(|| c - 0x30);
    }
    if !has_property("Nd", c) {
        return None;
    }
    let mut start = c;
    while start > 0 && has_property("Nd", start - 1) {
        start -= 1;
    }
    Some((c - start) % 10)
}

fn lower(c: u32) -> u32 {
    match char::from_u32(c) {
        Some(ch) => {
            let mut it = crate::unicode::lowercase(ch);
            match (it.next(), it.next()) {
                (Some(l), None) => l as u32,
                _ => c,
            }
        }
        None => c,
    }
}

impl Collator {
    /// Add the weights of one code point of NFD text. A digit goes to `digits` when the numeric order is on.
    fn push(&self, key: &mut Key, c: u32) {
        if c < 0x80 {
            // The fast path for ASCII.
            let b = c as u8;
            if b.is_ascii_alphabetic() {
                key.primary.push(LETTER | b.to_ascii_lowercase() as u32);
                key.secondary.push(COMMON);
                key.tertiary.push(b.is_ascii_uppercase() as u8);
            } else if b.is_ascii_digit() {
                self.plain(key, DIGIT | (c - 0x30));
            } else if b == b' ' || (9..=13).contains(&b) {
                self.variable(key, SPACE | c);
            } else if b.is_ascii_punctuation() && !matches!(b, b'$' | b'+' | b'<' | b'=' | b'>' | b'^' | b'`' | b'|' | b'~') {
                self.variable(key, PUNCTUATION | c);
            } else if b.is_ascii_punctuation() {
                self.plain(key, SYMBOL | c);
            }
            // Other control characters have no weight.
            return;
        }
        if ccc(c) != 0 || has_property("M", c) {
            key.secondary.push(MARK + c);
            return;
        }
        if has_property("Cc", c) || has_property("Cf", c) || (0xD800..0xE000).contains(&c) {
            if c == 0x85 {
                self.variable(key, SPACE | c);
            }
            return;
        }
        if let Some(v) = digit_value(c) {
            return self.plain(key, DIGIT | v);
        }
        if char::from_u32(c).is_some_and(crate::unicode::is_white_space) {
            return self.variable(key, SPACE | c);
        }
        if has_property("P", c) {
            return self.variable(key, PUNCTUATION | c);
        }
        if has_property("S", c) {
            return self.plain(key, SYMBOL | c);
        }
        let folded = lower(c);
        let upper = folded != c || has_property("Lu", c);
        if let Some((_, base)) = BASE_LETTERS.iter().find(|(l, _)| *l == folded) {
            for b in base.bytes() {
                key.primary.push(LETTER | b as u32);
                key.secondary.push(COMMON);
                key.tertiary.push(upper as u8);
            }
            key.secondary.push(VARIANT);
            return;
        }
        // Katakana sorts as hiragana, with a tertiary difference.
        if (0x30A1..=0x30F6).contains(&folded) {
            key.primary.push(LETTER | (folded - 0x60));
            key.secondary.push(COMMON);
            key.tertiary.push(1);
            return;
        }
        key.primary.push(LETTER | folded);
        key.secondary.push(COMMON);
        key.tertiary.push(upper as u8);
    }

    fn plain(&self, key: &mut Key, primary: u32) {
        key.primary.push(primary);
        key.secondary.push(COMMON);
        key.tertiary.push(0);
    }

    /// White space and punctuation: no weight when `ignorePunctuation` is on.
    fn variable(&self, key: &mut Key, primary: u32) {
        if !self.ignore_punctuation {
            self.plain(key, primary);
        }
    }

    fn key(&self, text: &[u16]) -> Key {
        let nfd = normalize(text, Form::Nfd);
        let cps = super::casing::code_points(&nfd);
        let mut key = Key::default();
        let mut i = 0;
        while i < cps.len() {
            // A sequence of digits is one number when the numeric order is on: the count of the digits, then the digits.
            if self.numeric && digit_value(cps[i]).is_some() {
                let mut digits = Vec::new();
                while let Some(v) = cps.get(i).and_then(|c| digit_value(*c)) {
                    digits.push(v);
                    i += 1;
                }
                let zeros = digits.iter().take_while(|d| **d == 0).count().min(digits.len() - 1);
                let digits = &digits[zeros..];
                self.plain(&mut key, DIGIT | (0x100 + digits.len().min(0xFF_FF00) as u32));
                for d in digits {
                    self.plain(&mut key, DIGIT | d);
                }
                continue;
            }
            // The tailoring: the longest sequence that matches.
            let found = self.expansions.iter().filter(|(from, _)| cps[i..].starts_with(from)).max_by_key(|(from, _)| from.len());
            if let Some((from, to)) = found {
                for c in to {
                    self.push(&mut key, *c);
                }
                key.secondary.push(EXPANSION);
                i += from.len();
                continue;
            }
            self.push(&mut key, cps[i]);
            i += 1;
        }
        key
    }

    /// Compare two strings: -1, 0, or 1.
    pub(crate) fn compare(&self, a: &[u16], b: &[u16]) -> i32 {
        if a == b {
            return 0;
        }
        let (ka, kb) = (self.key(a), self.key(b));
        let mut order = ka.primary.cmp(&kb.primary);
        if order == Ordering::Equal && matches!(self.sensitivity, 1 | 3) {
            order = ka.secondary.cmp(&kb.secondary);
        }
        if order == Ordering::Equal && matches!(self.sensitivity, 2 | 3) {
            order = ka.tertiary.cmp(&kb.tertiary);
            if self.case_first == 1 {
                order = order.reverse();
            }
        }
        match order {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }
}

/// The collation types that are names of a usage, not of a collation. They are not values of `co`.
fn is_usage_name(v: &str) -> bool {
    matches!(v, "standard" | "search" | "default")
}

/// The values that a locale supports for an extension key of Collator, the default first.
fn key_data(host: &dyn LocaleData, locale: &str, key: &str) -> Vec<String> {
    let data = host.collation(locale).unwrap_or_default();
    let list: Vec<&str> = match key {
        // `emoji` and `eor` (European ordering rules) have no tailoring in the engine: they are the root order of the engine.
        "co" => return ["default", "emoji", "eor"].into_iter().map(str::to_string).chain(data.types.into_iter().filter(|t| t != "eor" && t != "emoji")).collect(),
        "kn" if data.numeric => vec!["true", "false"],
        "kn" => vec!["false", "true"],
        _ => match data.case_first.as_deref() {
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
    let r = resolve_locale(vm, &requested, &["co", "kn", "kf"], &[("co", collation), ("kn", numeric), ("kf", case_first)], &key_data);
    let data = host(vm).collation(&r.data_locale).unwrap_or_default();
    let sensitivity = string_option(vm, options, "sensitivity", &SENSITIVITIES)?;
    let ignore_punctuation = bool_option(vm, options, "ignorePunctuation")?;
    let search = usage.as_deref() == Some("search");
    let collation = r.get("co").to_string();
    let tailoring = if search { "search" } else if collation == "default" { "standard" } else { collation.as_str() };
    let units = |s: &str| super::casing::code_points(&normalize(&s.encode_utf16().collect::<Vec<u16>>(), Form::Nfd));
    let expansions = data
        .tailorings
        .iter()
        .filter(|t| t.collation == tailoring)
        .flat_map(|t| t.expansions.iter())
        .map(|(from, to)| (units(from), units(to)))
        .filter(|(from, _)| !from.is_empty())
        .collect();
    Ok(Collator {
        locale: r.locale.clone(),
        search,
        sensitivity: sensitivity.and_then(|s| SENSITIVITIES.iter().position(|x| *x == s)).unwrap_or(3) as u8,
        ignore_punctuation: ignore_punctuation.unwrap_or(data.ignore_punctuation),
        numeric: r.get("kn") == "true",
        case_first: CASE_FIRST.iter().position(|x| *x == r.get("kf")).unwrap_or(0) as u8,
        collation,
        expansions,
    })
}

fn collator_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    // A call without `new` makes a new object too.
    let nt = vm.new_target;
    let obj = create(vm, nt, PROTO, IntlData::Collator(Box::default()))?;
    let c = new_collator(vm, arg(args, 0), arg(args, 1))?;
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::Collator(Box::new(c));
    }
    Ok(obj)
}

fn this_collator(vm: &mut Vm, this: Value, method: &str) -> JsResult<Collator> {
    match intl_data(vm, this) {
        Some(IntlData::Collator(c)) => Ok((**c).clone()),
        _ => vm.type_err(&format!("Intl.Collator.prototype.{method} called on an object that is not an Intl.Collator")),
    }
}

/// The function that the `compare` getter gives. The collator is the captured value.
fn bound_compare(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let target = vm.callee_data().first().copied().unwrap_or(Value::UNDEFINED);
    let c = this_collator(vm, target, "compare")?;
    let x = vm.to_u16(arg(args, 0))?;
    let y = vm.to_u16(arg(args, 1))?;
    Ok(Value::int(c.compare(&x, &y)))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cmp(c: &Collator, a: &str, b: &str) -> i32 {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        c.compare(&u(a), &u(b))
    }

    #[test]
    fn levels() {
        let variant = Collator { sensitivity: 3, ..Collator::default() };
        assert_eq!(cmp(&variant, "a", "B"), -1);
        assert_eq!(cmp(&variant, "a", "A"), -1);
        assert_eq!(cmp(&variant, "A", "b"), -1);
        assert_eq!(cmp(&variant, "a", "\u{e1}"), -1);
        assert_eq!(cmp(&variant, "\u{e1}", "b"), -1);
        assert_eq!(cmp(&variant, "o\u{308}", "\u{f6}"), 0);
        assert_eq!(cmp(&variant, "", " "), -1);
        assert_eq!(cmp(&variant, " ", "*"), -1);
        assert_eq!(cmp(&variant, "*", "1"), -1);
        assert_eq!(cmp(&variant, "9", "a"), -1);
        let base = Collator { sensitivity: 0, ..Collator::default() };
        assert_eq!(cmp(&base, "Aa", "\u{e1}\u{c1}"), 0);
        let case = Collator { sensitivity: 2, ..Collator::default() };
        assert_eq!(cmp(&case, "Aa", "A\u{e3}"), 0);
        assert_eq!(cmp(&case, "Aa", "aA"), 1);
        let upper = Collator { sensitivity: 3, case_first: 1, ..Collator::default() };
        assert_eq!(cmp(&upper, "a", "A"), 1);
    }

    #[test]
    fn numeric_and_punctuation() {
        let numeric = Collator { sensitivity: 3, numeric: true, ..Collator::default() };
        assert_eq!(cmp(&numeric, "a2", "a10"), -1);
        assert_eq!(cmp(&numeric, "a02", "a2"), 0);
        assert_eq!(cmp(&numeric, "a10", "a9b"), 1);
        let plain = Collator { sensitivity: 3, ..Collator::default() };
        assert_eq!(cmp(&plain, "a2", "a10"), 1);
        let ignore = Collator { sensitivity: 3, ignore_punctuation: true, ..Collator::default() };
        assert_eq!(cmp(&ignore, "a-b", "ab"), 0);
        assert_eq!(cmp(&ignore, "", " *"), 0);
    }

    #[test]
    fn expansions() {
        let u = |s: &str| s.chars().map(|c| c as u32).collect::<Vec<u32>>();
        let phonebook = Collator { sensitivity: 3, expansions: vec![(u("a\u{308}"), u("ae")), (u("A\u{308}"), u("AE"))], ..Collator::default() };
        assert_eq!(cmp(&phonebook, "Ab", "\u{c4}"), -1);
        assert_eq!(cmp(&phonebook, "\u{c4}", "Af"), -1);
        assert_eq!(cmp(&phonebook, "AE", "\u{c4}"), -1);
        let root = Collator { sensitivity: 3, ..Collator::default() };
        assert_eq!(cmp(&root, "\u{c4}", "AE"), -1);
    }
}
