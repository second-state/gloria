//! String and the string iterator.
//! The methods `match`, `matchAll`, `replace`, `replaceAll`, `search`, and `split` call the method of the argument with the well-known symbol.

use std::rc::Rc;

use super::arg;
use super::regexp::{get_method, get_substitution, is_regexp, regexp_create};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::numconv::is_js_whitespace;
use crate::value::*;

/// Convert `this` to a string. `undefined` and `null` throw a TypeError.
fn this_str(vm: &mut Vm, this: Value) -> JsResult<Rc<[u16]>> {
    if this.is_nullish() {
        return vm.type_err("String.prototype method called on null or undefined");
    }
    vm.to_u16(this)
}

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn find_sub(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return if from <= hay.len() { Some(from) } else { None };
    }
    if needle.len() > hay.len() {
        return None;
    }
    // Compare the first code unit before the slices: most positions do not match it.
    let first = needle[0];
    (from..=hay.len() - needle.len()).find(|&i| hay[i] == first && &hay[i..i + needle.len()] == needle)
}

fn string_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let s = if args.is_empty() {
        vm.str("")
    } else if nt.is_undefined() && args[0].is_symbol() {
        let f = vm.get_v(args[0], PropKey::Atom(vm.names.to_string))?;
        return vm.call(f, args[0], &[]);
    } else {
        vm.to_str(args[0])?
    };
    if nt.is_undefined() {
        return Ok(s);
    }
    Ok(Value::obj(vm.create_from_ctor(nt, vm.realm.string_proto, ObjectKind::String(s.as_str().unwrap()))?))
}

fn string_from_char_code(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        out.push(vm.to_uint32(*a)? as u16);
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_from_code_point(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut out = Vec::new();
    for a in args {
        let n = vm.to_number(*a)?;
        if n.fract() != 0.0 || !(0.0..=1114111.0).contains(&n) {
            return vm.range_err("Invalid code point");
        }
        let cp = n as u32;
        if cp >= 0x10000 {
            let c = cp - 0x10000;
            out.push(0xD800 + (c >> 10) as u16);
            out.push(0xDC00 + (c & 0x3FF) as u16);
        } else {
            out.push(cp as u16);
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_raw(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let cooked = vm.to_object(arg(args, 0))?;
    let raw = vm.get(cooked, PropKey::Atom(vm.names.raw), Value::obj(cooked))?;
    let raw = vm.to_object(raw)?;
    let len = vm.get(raw, PropKey::Atom(vm.names.length), Value::obj(raw))?;
    let len = vm.to_length(len)?;
    let mut out = Vec::new();
    let mut i = 0.0;
    while i < len {
        vm.tick(4)?;
        let k = vm.key_from_f64(i);
        let seg = vm.get(raw, k, Value::obj(raw))?;
        out.extend_from_slice(&vm.to_u16(seg)?);
        if i + 1.0 < len && (i as usize + 1) < args.len() {
            out.extend_from_slice(&vm.to_u16(args[i as usize + 1])?);
        }
        i += 1.0;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn this_string_value(vm: &mut Vm, this: Value) -> JsResult<Value> {
    if this.is_string() {
        return Ok(this);
    }
    if let Some(ObjectKind::String(s)) = this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        return Ok(Value::str(*s));
    }
    vm.type_err("String.prototype.valueOf requires that 'this' be a String")
}

fn string_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    this_string_value(vm, this)
}

fn string_char_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let p = vm.to_integer(arg(args, 0))?;
    if p < 0.0 || p >= s.len() as f64 {
        return Ok(vm.str(""));
    }
    Ok(vm.heap.str_from_u16(&s[p as usize..p as usize + 1]))
}

fn string_char_code_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let p = vm.to_integer(arg(args, 0))?;
    if p < 0.0 || p >= s.len() as f64 {
        return Ok(Value::NAN);
    }
    Ok(Value::int(s[p as usize] as i32))
}

fn code_point_at(s: &[u16], i: usize) -> (u32, usize) {
    let c = s[i];
    if (0xD800..0xDC00).contains(&c) && i + 1 < s.len() && (0xDC00..0xE000).contains(&s[i + 1]) {
        (0x10000 + (((c as u32) - 0xD800) << 10) + (s[i + 1] as u32 - 0xDC00), 2)
    } else {
        (c as u32, 1)
    }
}

fn string_code_point_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let p = vm.to_integer(arg(args, 0))?;
    if p < 0.0 || p >= s.len() as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(Value::num(code_point_at(&s, p as usize).0 as f64))
}

fn string_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let r = vm.to_integer(arg(args, 0))?;
    let k = if r >= 0.0 { r } else { s.len() as f64 + r };
    if k < 0.0 || k >= s.len() as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(vm.heap.str_from_u16(&s[k as usize..k as usize + 1]))
}

/// The position of the first surrogate that has no partner.
fn lone_surrogate(s: &[u16], from: usize) -> Option<usize> {
    let mut i = from;
    while i < s.len() {
        match s[i] {
            0xD800..=0xDBFF if matches!(s.get(i + 1), Some(0xDC00..=0xDFFF)) => i += 2,
            0xD800..=0xDFFF => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn string_is_well_formed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    Ok(Value::bool(lone_surrogate(&s, 0).is_none()))
}

fn string_to_well_formed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let mut out = s.to_vec();
    let mut from = 0;
    while let Some(i) = lone_surrogate(&out, from) {
        out[i] = 0xFFFD;
        from = i + 1;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let needle = vm.to_u16(arg(args, 0))?;
    let pos = vm.to_integer(arg(args, 1))?.clamp(0.0, s.len() as f64) as usize;
    Ok(match find_sub(&s, &needle, pos) {
        Some(i) => Value::num(i as f64),
        None => Value::int(-1),
    })
}

fn string_last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let needle = vm.to_u16(arg(args, 0))?;
    let n = vm.to_number(arg(args, 1))?;
    let pos = if n.is_nan() { f64::INFINITY } else { n.trunc() };
    let start = pos.clamp(0.0, s.len() as f64) as usize;
    if needle.len() > s.len() {
        return Ok(Value::int(-1));
    }
    let mut i = start.min(s.len() - needle.len()) as isize;
    while i >= 0 {
        if needle.first().is_none_or(|c| *c == s[i as usize]) && s[i as usize..i as usize + needle.len()] == needle[..] {
            return Ok(Value::num(i as f64));
        }
        i -= 1;
    }
    Ok(Value::int(-1))
}

fn string_includes(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    if is_regexp(vm, arg(args, 0))? {
        return vm.type_err("The first argument of String.prototype.includes must not be a regular expression");
    }
    let needle = vm.to_u16(arg(args, 0))?;
    let pos = vm.to_integer(arg(args, 1))?.clamp(0.0, s.len() as f64) as usize;
    Ok(Value::bool(find_sub(&s, &needle, pos).is_some()))
}

fn string_starts_with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    if is_regexp(vm, arg(args, 0))? {
        return vm.type_err("The first argument of String.prototype.startsWith must not be a regular expression");
    }
    let needle = vm.to_u16(arg(args, 0))?;
    let pos = vm.to_integer(arg(args, 1))?.clamp(0.0, s.len() as f64) as usize;
    Ok(Value::bool(s[pos..].starts_with(&needle)))
}

fn string_ends_with(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    if is_regexp(vm, arg(args, 0))? {
        return vm.type_err("The first argument of String.prototype.endsWith must not be a regular expression");
    }
    let needle = vm.to_u16(arg(args, 0))?;
    let end = if arg(args, 1).is_undefined() { s.len() } else { vm.to_integer(arg(args, 1))?.clamp(0.0, s.len() as f64) as usize };
    Ok(Value::bool(s[..end].ends_with(&needle)))
}

fn string_slice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let len = s.len() as f64;
    let rel = |r: f64| if r < 0.0 { (len + r).max(0.0) } else { r.min(len) };
    let from = rel(vm.to_integer(arg(args, 0))?);
    let to = if arg(args, 1).is_undefined() { len } else { rel(vm.to_integer(arg(args, 1))?) };
    if from >= to {
        return Ok(vm.str(""));
    }
    Ok(vm.heap.str_from_u16(&s[from as usize..to as usize]))
}

fn string_substring(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let len = s.len() as f64;
    let a = vm.to_integer(arg(args, 0))?.clamp(0.0, len);
    let b = if arg(args, 1).is_undefined() { len } else { vm.to_integer(arg(args, 1))?.clamp(0.0, len) };
    let (from, to) = (a.min(b) as usize, a.max(b) as usize);
    Ok(vm.heap.str_from_u16(&s[from..to]))
}

fn string_substr(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let len = s.len() as f64;
    let st = vm.to_integer(arg(args, 0))?;
    let from = if st < 0.0 { (len + st).max(0.0) } else { st.min(len) };
    let n = if arg(args, 1).is_undefined() { len - from } else { vm.to_integer(arg(args, 1))?.clamp(0.0, len - from) };
    Ok(vm.heap.str_from_u16(&s[from as usize..(from + n) as usize]))
}

/// The Final_Sigma condition of SpecialCasing.txt for the Σ at `i`: a cased letter is before it, and no cased letter is
/// after it. Code points that are Case_Ignorable do not count.
fn final_sigma(s: &[u16], i: usize) -> bool {
    use crate::regexp::has_property;
    let mut before = false;
    let mut k = i;
    while k > 0 {
        // Step back one code point.
        k -= 1;
        if k > 0 && (0xDC00..0xE000).contains(&s[k]) && (0xD800..0xDC00).contains(&s[k - 1]) {
            k -= 1;
        }
        let (cp, _) = code_point_at(s, k);
        if has_property("Case_Ignorable", cp) {
            continue;
        }
        before = has_property("Cased", cp);
        break;
    }
    if !before {
        return false;
    }
    let mut k = i + 1;
    while k < s.len() {
        let (cp, n) = code_point_at(s, k);
        if !has_property("Case_Ignorable", cp) {
            return !has_property("Cased", cp);
        }
        k += n;
    }
    true
}

pub(crate) fn map_case(vm: &mut Vm, this: Value, upper: bool) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    // Convert one code point at a time. A lone surrogate stays as it is.
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut i = 0;
    let mut buf = [0u16; 2];
    while i < s.len() {
        if s[i] < 0x80 {
            let c = s[i] as u8;
            out.push(if upper { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() } as u16);
            i += 1;
            continue;
        }
        let (cp, n) = code_point_at(&s, i);
        match char::from_u32(cp) {
            Some(c) => {
                if upper {
                    for u in crate::unicode::uppercase(c) {
                        out.extend_from_slice(u.encode_utf16(&mut buf));
                    }
                } else if c == 'Σ' {
                    out.push(if final_sigma(&s, i) { 0x03C2 } else { 0x03C3 });
                } else {
                    for u in crate::unicode::lowercase(c) {
                        out.extend_from_slice(u.encode_utf16(&mut buf));
                    }
                }
            }
            None => out.push(s[i]),
        }
        i += n;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_to_upper_case(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    map_case(vm, this, true)
}
fn string_to_lower_case(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    map_case(vm, this, false)
}

fn trim_impl(vm: &mut Vm, this: Value, start: bool, end: bool) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let mut a = 0;
    let mut b = s.len();
    if start {
        while a < b && is_js_whitespace(s[a]) {
            a += 1;
        }
    }
    if end {
        while b > a && is_js_whitespace(s[b - 1]) {
            b -= 1;
        }
    }
    Ok(vm.heap.str_from_u16(&s[a..b]))
}

fn string_trim(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    trim_impl(vm, this, true, true)
}
fn string_trim_start(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    trim_impl(vm, this, true, false)
}
fn string_trim_end(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    trim_impl(vm, this, false, true)
}

fn string_concat(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let mut out = this_str(vm, this)?.to_vec();
    for a in args {
        out.extend_from_slice(&vm.to_u16(*a)?);
        vm.check_str_len(out.len())?;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_repeat(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let n = vm.to_integer(arg(args, 0))?;
    if n < 0.0 || n.is_infinite() {
        return vm.range_err("Invalid count value");
    }
    if s.is_empty() || n == 0.0 {
        return Ok(vm.str(""));
    }
    if s.len() as f64 * n > (1 << 29) as f64 {
        return vm.range_err("Invalid string length");
    }
    vm.check_str_build(s.len() * n as usize)?;
    vm.tick((s.len() as f64 * n / 16.0) as u64)?;
    Ok(vm.heap.str_from_u16(&s.repeat(n as usize)))
}

fn pad(vm: &mut Vm, this: Value, args: &[Value], at_start: bool) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let max = vm.to_length(arg(args, 0))?;
    if max <= s.len() as f64 {
        return Ok(vm.heap.str_from_u16(&s));
    }
    let filler: Vec<u16> = if arg(args, 1).is_undefined() { vec![b' ' as u16] } else { vm.to_u16(arg(args, 1))?.to_vec() };
    if filler.is_empty() {
        return Ok(vm.heap.str_from_u16(&s));
    }
    if max > (1 << 29) as f64 {
        return vm.range_err("Invalid string length");
    }
    vm.check_str_build(max as usize)?;
    let need = max as usize - s.len();
    let fill = filler.iter().cycle().take(need).copied();
    let mut out = Vec::with_capacity(max as usize);
    if at_start {
        out.extend(fill);
        out.extend_from_slice(&s);
    } else {
        out.extend_from_slice(&s);
        out.extend(fill);
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn string_pad_start(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    pad(vm, this, args, true)
}
fn string_pad_end(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    pad(vm, this, args, false)
}

fn string_split(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.split called on null or undefined");
    }
    if let Some(r) = symbol_method(vm, arg(args, 0), vm.realm.sym_split, &[this, arg(args, 1)])? {
        return Ok(r);
    }
    let s = this_str(vm, this)?;
    let limit = if arg(args, 1).is_undefined() { u32::MAX } else { vm.to_uint32(arg(args, 1))? };
    let sep_v = arg(args, 0);
    let sep = vm.to_u16(sep_v)?;
    if limit == 0 {
        return Ok(Value::obj(vm.new_array(Vec::new())));
    }
    if sep_v.is_undefined() {
        let v = vm.heap.str_from_u16(&s);
        return Ok(Value::obj(vm.new_array(vec![v])));
    }
    let mut parts = Vec::new();
    if sep.is_empty() {
        for c in s.iter().take(limit as usize) {
            vm.tick(1)?;
            parts.push(vm.heap.str_from_u16(&[*c]));
        }
        return Ok(Value::obj(vm.new_array(parts)));
    }
    let mut start = 0;
    while let Some(i) = find_sub(&s, &sep, start) {
        vm.tick(1)?;
        parts.push(vm.heap.str_from_u16(&s[start..i]));
        if parts.len() as u32 >= limit {
            return Ok(Value::obj(vm.new_array(parts)));
        }
        start = i + sep.len();
    }
    parts.push(vm.heap.str_from_u16(&s[start..]));
    Ok(Value::obj(vm.new_array(parts)))
}

/// If `v` is an object and it has a method with the key `sym`, call the method with `v` as `this`.
/// Step 2 of `match`, `replace`, `search`, and `split`.
fn symbol_method(vm: &mut Vm, v: Value, sym: SymId, args: &[Value]) -> JsResult<Option<Value>> {
    if !v.is_object() {
        return Ok(None);
    }
    let f = get_method(vm, v, PropKey::Symbol(sym))?;
    if f.is_undefined() {
        return Ok(None);
    }
    Ok(Some(vm.call(f, v, args)?))
}

/// `matchAll` and `replaceAll` throw a TypeError for a regular expression without the g flag.
fn require_global(vm: &mut Vm, v: Value, what: &str) -> JsResult<()> {
    if v.is_object() && is_regexp(vm, v)? {
        let k = PropKey::Atom(vm.names.flags);
        let flags = vm.get_v(v, k)?;
        if flags.is_nullish() {
            return vm.type_err(&format!("{what}: the flags of the regular expression are null or undefined"));
        }
        if !vm.to_u16(flags)?.contains(&(b'g' as u16)) {
            return vm.type_err(&format!("{what} must be called with a global RegExp"));
        }
    }
    Ok(())
}

/// The last steps of `match`, `matchAll`, and `search`: create a RegExp and call its method with the key `sym`.
fn invoke_regexp(vm: &mut Vm, this: Value, pattern: Value, flags: Value, sym: SymId) -> JsResult<Value> {
    let s = vm.to_str(this)?;
    let rx = regexp_create(vm, pattern, flags)?;
    let f = vm.get_v(rx, PropKey::Symbol(sym))?;
    vm.call(f, rx, &[s])
}

fn string_match(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.match called on null or undefined");
    }
    if let Some(r) = symbol_method(vm, arg(args, 0), vm.realm.sym_match, &[this])? {
        return Ok(r);
    }
    invoke_regexp(vm, this, arg(args, 0), Value::UNDEFINED, vm.realm.sym_match)
}

fn string_match_all(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.matchAll called on null or undefined");
    }
    require_global(vm, arg(args, 0), "String.prototype.matchAll")?;
    if let Some(r) = symbol_method(vm, arg(args, 0), vm.realm.sym_match_all, &[this])? {
        return Ok(r);
    }
    let g = vm.str("g");
    invoke_regexp(vm, this, arg(args, 0), g, vm.realm.sym_match_all)
}

fn string_search(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.search called on null or undefined");
    }
    if let Some(r) = symbol_method(vm, arg(args, 0), vm.realm.sym_search, &[this])? {
        return Ok(r);
    }
    invoke_regexp(vm, this, arg(args, 0), Value::UNDEFINED, vm.realm.sym_search)
}

fn replace_impl(vm: &mut Vm, this: Value, args: &[Value], all: bool) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("String.prototype.replace called on null or undefined");
    }
    if all {
        require_global(vm, arg(args, 0), "String.prototype.replaceAll")?;
    }
    if let Some(r) = symbol_method(vm, arg(args, 0), vm.realm.sym_replace, &[this, arg(args, 1)])? {
        return Ok(r);
    }
    let s = vm.to_u16(this)?;
    let pat = vm.to_u16(arg(args, 0))?;
    let rep = arg(args, 1);
    let rep_fn = vm.is_callable(rep);
    let rep_str = if rep_fn { Rc::from(Vec::new()) } else { vm.to_u16(rep)? };
    let mut out = Vec::new();
    let mut start = 0;
    let mut search_from = 0;
    // One string for all calls of the function: a copy for each match is memory that no collection frees
    // before this function returns.
    let whole = if rep_fn { vm.heap.str_from_u16(&s) } else { Value::UNDEFINED };
    while let Some(pos) = find_sub(&s, &pat, search_from) {
        vm.tick(8)?;
        out.extend_from_slice(&s[start..pos]);
        vm.check_str_len(out.len())?;
        if rep_fn {
            let m = vm.heap.str_from_u16(&pat);
            let r = vm.call(rep, Value::UNDEFINED, &[m, Value::num(pos as f64), whole])?;
            out.extend_from_slice(&vm.to_u16(r)?);
        } else {
            get_substitution(vm, &pat, &s, pos, &[], Value::UNDEFINED, &rep_str, &mut out)?;
        }
        start = pos + pat.len();
        search_from = if pat.is_empty() { pos + 1 } else { start };
        if !all || search_from > s.len() {
            break;
        }
    }
    out.extend_from_slice(&s[start.min(s.len())..]);
    Ok(vm.heap.str_from_u16(&out))
}

fn string_replace(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    replace_impl(vm, this, args, false)
}
fn string_replace_all(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    replace_impl(vm, this, args, true)
}

fn string_locale_compare(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let t = vm.to_u16(arg(args, 0))?;
    super::intl::casing::locale_compare(vm, &s, &t, arg(args, 1), arg(args, 2))
}

fn string_normalize(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    use crate::normalize::{normalize, Form};
    let s = this_str(vm, this)?;
    let form = if arg(args, 0).is_undefined() {
        Form::Nfc
    } else {
        match vm.to_rust_string(arg(args, 0))?.as_str() {
            "NFC" => Form::Nfc,
            "NFD" => Form::Nfd,
            "NFKC" => Form::Nfkc,
            "NFKD" => Form::Nfkd,
            _ => return vm.range_err("The normalization form must be \"NFC\", \"NFD\", \"NFKC\", or \"NFKD\""),
        }
    };
    vm.tick((s.len() / 4) as u64)?;
    Ok(vm.heap.str_from_u16(&normalize(&s, form)))
}

fn string_iterator(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, this)?;
    let target = vm.heap.str_from_u16(&s);
    let it = vm.heap.alloc_object(Value::obj(vm.realm.string_iter_proto), ObjectKind::StringIter { target, index: 0 });
    Ok(Value::obj(it))
}

fn string_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (target, index) = match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::StringIter { target, index }) => (*target, *index as usize),
        _ => return vm.type_err("next method called on incompatible receiver"),
    };
    let s = vm.heap.str_data(target.as_str().unwrap()).clone();
    if index >= s.len() {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    let (_, n) = code_point_at(&s, index);
    if let ObjectKind::StringIter { index: i, .. } = &mut vm.heap.obj_mut(this.as_obj().unwrap()).kind {
        *i = (index + n) as u32;
    }
    let v = vm.heap.str_from_u16(&s[index..index + n]);
    Ok(vm.iter_result(v, false))
}

pub fn install(vm: &mut Vm) {
    let proto = vm.realm.string_proto;
    let c = vm.make_ctor("String", 1, string_ctor, proto);
    vm.method(c, "fromCharCode", 1, string_from_char_code);
    vm.method(c, "fromCodePoint", 1, string_from_code_point);
    vm.method(c, "raw", 1, string_raw);
    vm.method(proto, "isWellFormed", 0, string_is_well_formed);
    vm.method(proto, "toWellFormed", 0, string_to_well_formed);
    for (name, len, f) in [
        ("toString", 0, string_to_string as NativeFn),
        ("valueOf", 0, string_to_string),
        ("charAt", 1, string_char_at),
        ("charCodeAt", 1, string_char_code_at),
        ("codePointAt", 1, string_code_point_at),
        ("at", 1, string_at),
        ("indexOf", 1, string_index_of),
        ("lastIndexOf", 1, string_last_index_of),
        ("includes", 1, string_includes),
        ("startsWith", 1, string_starts_with),
        ("endsWith", 1, string_ends_with),
        ("slice", 2, string_slice),
        ("substring", 2, string_substring),
        ("substr", 2, string_substr),
        ("toUpperCase", 0, string_to_upper_case),
        ("toLowerCase", 0, string_to_lower_case),
        ("toLocaleUpperCase", 0, super::intl::casing::to_locale_upper_case),
        ("toLocaleLowerCase", 0, super::intl::casing::to_locale_lower_case),
        ("trim", 0, string_trim),
        ("trimStart", 0, string_trim_start),
        ("trimEnd", 0, string_trim_end),
        ("concat", 1, string_concat),
        ("repeat", 1, string_repeat),
        ("padStart", 1, string_pad_start),
        ("padEnd", 1, string_pad_end),
        ("split", 2, string_split),
        ("match", 1, string_match),
        ("matchAll", 1, string_match_all),
        ("search", 1, string_search),
        ("replace", 2, string_replace),
        ("replaceAll", 2, string_replace_all),
        ("localeCompare", 1, string_locale_compare),
        ("normalize", 0, string_normalize),
    ] {
        vm.method(proto, name, len, f);
    }
    vm.method_sym(proto, vm.realm.sym_iterator, "[Symbol.iterator]", 0, string_iterator, WC);
    let ip = vm.realm.string_iter_proto;
    vm.method(ip, "next", 0, string_iter_next);
    let tag = vm.str("String Iterator");
    vm.heap.add_prop(ip, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    let _ = u16s;
}
