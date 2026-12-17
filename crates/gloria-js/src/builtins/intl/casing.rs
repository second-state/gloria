//! The locale-sensitive methods of `String` (ECMA-402, section 20.1): `localeCompare`, `toLocaleLowerCase`,
//! and `toLocaleUpperCase`.
//!
//! The case mapping has the rules of the Unicode file SpecialCasing.txt for Turkish (`tr`), Azerbaijani (`az`),
//! and Lithuanian (`lt`). These rules are a small table of the engine, not locale data.
//! Limit: the Greek rule for upper case (no accents) is not implemented. Greek uses the default mapping.

use super::tag::Tag;
use super::*;
use crate::normalize::ccc;

/// Code points with the property Soft_Dotted (PropList.txt).
const SOFT_DOTTED: [u32; 50] = [
    0x69, 0x6A, 0x12F, 0x249, 0x268, 0x29D, 0x2B2, 0x3F3, 0x456, 0x458, 0x1D62, 0x1D96, 0x1DA4, 0x1DA8, 0x1E2D, 0x1ECB, 0x2071, 0x2148, 0x2149, 0x2C7C,
    0x1D422, 0x1D423, 0x1D456, 0x1D457, 0x1D48A, 0x1D48B, 0x1D4BE, 0x1D4BF, 0x1D4F2, 0x1D4F3, 0x1D526, 0x1D527, 0x1D55A, 0x1D55B, 0x1D58E, 0x1D58F,
    0x1D5C2, 0x1D5C3, 0x1D5F6, 0x1D5F7, 0x1D62A, 0x1D62B, 0x1D65E, 0x1D65F, 0x1D692, 0x1D693, 0x1DF1A, 0x1E04C, 0x1E04D, 0x1E068,
];

/// The code points of UTF-16 text. A surrogate without a partner is one code point.
pub(crate) fn code_points(s: &[u16]) -> Vec<u32> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = s[i] as u32;
        i += 1;
        if (0xD800..0xDC00).contains(&c) && i < s.len() && (0xDC00..0xE000).contains(&(s[i] as u32)) {
            out.push(0x10000 + ((c - 0xD800) << 10) + (s[i] as u32 - 0xDC00));
            i += 1;
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn push_utf16(out: &mut Vec<u16>, c: u32) {
    if c >= 0x10000 {
        let c = c - 0x10000;
        out.push(0xD800 + (c >> 10) as u16);
        out.push(0xDC00 + (c & 0x3FF) as u16);
    } else {
        out.push(c as u16);
    }
}

/// The condition More_Above: a combining mark of class 230 follows, with no character of class 0 before it.
fn more_above(cps: &[u32], i: usize) -> bool {
    for &c in &cps[i + 1..] {
        match ccc(c) {
            230 => return true,
            0 => return false,
            _ => {}
        }
    }
    false
}

/// The condition Before_Dot: U+0307 follows, with no character of class 0 or 230 before it.
fn before_dot(cps: &[u32], i: usize) -> bool {
    for &c in &cps[i + 1..] {
        if c == 0x307 {
            return true;
        }
        if matches!(ccc(c), 0 | 230) {
            return false;
        }
    }
    false
}

/// The conditions After_Soft_Dotted and After_I: the nearest character before `i` with class 0 is in `set`,
/// and no character of class 230 is between.
fn after(cps: &[u32], i: usize, set: &[u32]) -> bool {
    for &c in cps[..i].iter().rev() {
        match ccc(c) {
            0 => return set.contains(&c),
            230 => return false,
            _ => {}
        }
    }
    false
}

/// Apply the rules of one language. The result is the text for the default case mapping:
/// the default mapping does not change the characters that the rules made.
fn special_casing(cps: &[u32], language: &str, upper: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(cps.len());
    for (i, &c) in cps.iter().enumerate() {
        match (language, upper, c) {
            // Lithuanian keeps the dot of a lower case i when an accent follows.
            ("lt", false, 0x49 | 0x4A | 0x12E) if more_above(cps, i) => out.extend([if c == 0x12E { 0x12F } else { c + 0x20 }, 0x307]),
            ("lt", false, 0xCC) => out.extend([0x69, 0x307, 0x300]),
            ("lt", false, 0xCD) => out.extend([0x69, 0x307, 0x301]),
            ("lt", false, 0x128) => out.extend([0x69, 0x307, 0x303]),
            // Lithuanian removes the dot above a soft-dotted letter in upper case.
            ("lt", true, 0x307) if after(cps, i, &SOFT_DOTTED) => {}
            // Turkish and Azerbaijani have a dotted and a dotless i.
            ("tr" | "az", false, 0x130) => out.push(0x69),
            ("tr" | "az", false, 0x307) if after(cps, i, &[0x49]) => {}
            ("tr" | "az", false, 0x49) if !before_dot(cps, i) => out.push(0x131),
            ("tr" | "az", true, 0x69) => out.push(0x130),
            _ => out.push(c),
        }
    }
    out
}

fn to_locale_case(vm: &mut Vm, this: Value, args: &[Value], upper: bool) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.toLocaleUpperCase called on null or undefined");
    }
    let s = vm.to_u16(this)?;
    let requested = canonicalize_locale_list(vm, arg(args, 0))?;
    let locale = match requested.first() {
        Some(l) => l.clone(),
        None => default_locale(vm),
    };
    let language = Tag::parse(&locale).map(|t| t.language).unwrap_or_default();
    let mut text = Value::UNDEFINED;
    if matches!(language.as_str(), "tr" | "az" | "lt") {
        let mut units = Vec::with_capacity(s.len());
        for c in special_casing(&code_points(&s), &language, upper) {
            push_utf16(&mut units, c);
        }
        text = vm.heap.str_from_u16(&units);
    }
    if text.is_undefined() {
        text = vm.heap.str_from_u16(&s);
    }
    crate::builtins::string::map_case(vm, text, upper)
}

pub(crate) fn to_locale_upper_case(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    to_locale_case(vm, this, args, true)
}

pub(crate) fn to_locale_lower_case(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    to_locale_case(vm, this, args, false)
}

/// `String.prototype.localeCompare`: compare with a new %Intl.Collator% for the locales and the options.
pub(crate) fn locale_compare(vm: &mut Vm, s: &[u16], that: &[u16], locales: Value, options: Value) -> JsResult<Value> {
    let c = super::collator::locale_collator(vm, locales, options)?;
    Ok(Value::int(c.compare(vm, s, that)?))
}
