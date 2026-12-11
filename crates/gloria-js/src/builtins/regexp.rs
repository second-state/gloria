//! RegExp (ES2025 22.2.4 to 22.2.9, Annex B.2.4, and the legacy static properties), and %RegExpStringIteratorPrototype%.
//!
//! The matcher is `crate::regexp`. This file connects it to objects, `lastIndex`, and the well-known symbols.

use std::rc::Rc;

use super::arg;
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::regexp::{Captures, Flags, Regex, RegexError};
use crate::value::*;
use crate::EngineError;  type JsStr = Rc<[u16]>;

/// The internal slots of a RegExp object: [[RegExpMatcher]], [[OriginalSource]], [[OriginalFlags]], [[LegacyFeaturesEnabled]].
#[derive(Debug, Clone)]
pub struct RegExpData {
    pub regex: Rc<Regex>,
    pub source: Rc<[u16]>,
    pub flags: Rc<[u16]>,
    /// False for an instance of a subclass. Such an instance does not update `RegExp.$1` and cannot use `compile`.
    pub legacy: bool,
}

impl RegExpData {
    /// The bytes of the program and of the source text. A RegExp object from a literal shares them with the
    /// function. The count has them for each object.
    pub fn bytes(&self) -> usize {
        self.regex.bytes() + (self.source.len() + self.flags.len()) * 2 + 64
    }
}

/// The values behind `RegExp.input`, `RegExp.lastMatch`, `RegExp.$1`, and the other legacy static properties.
/// `None` is the "empty" state of the proposal: a read throws a TypeError.
pub struct LegacyStatics {
    input: Option<Rc<[u16]>>,
    /// The input and the captures of the last match.
    last: Option<(Rc<[u16]>, Captures)>,
}

impl Default for LegacyStatics {
    fn default() -> Self {
        let empty: Rc<[u16]> = Rc::from(Vec::new());
        LegacyStatics { input: Some(empty.clone()), last: Some((empty, vec![Some((0, 0))])) }
    }
}

fn data(vm: &Vm, v: Value) -> Option<&RegExpData> {
    match v.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::RegExp(d)) => Some(d),
        _ => None,
    }
}

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn has_flag(flags: &[u16], c: char) -> bool {
    flags.contains(&(c as u16))
}

fn this_obj(vm: &mut Vm, this: Value, what: &str) -> JsResult<ObjId> {
    match this.as_obj() {
        Some(o) => Ok(o),
        None => vm.type_err(&format!("{what} requires that 'this' be an Object")),
    }
}

/// IsRegExp (7.2.8).
pub(crate) fn is_regexp(vm: &mut Vm, v: Value) -> JsResult<bool> {
    let Some(o) = v.as_obj() else { return Ok(false) };
    let m = vm.get(o, PropKey::Symbol(vm.realm.sym_match), v)?;
    if !m.is_undefined() {
        return Ok(vm.to_boolean(m));
    }
    Ok(data(vm, v).is_some())
}

/// GetMethod (7.3.11). The result is `undefined` or a function.
pub(crate) fn get_method(vm: &mut Vm, v: Value, key: PropKey) -> JsResult<Value> {
    let f = vm.get_v(v, key)?;
    if f.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if !vm.is_callable(f) {
        let k = vm.key_display(key);
        return vm.type_err(&format!("{k} is not a function"));
    }
    Ok(f)
}

/// AdvanceStringIndex (22.2.7.3).
fn advance_index(s: &[u16], index: f64, unicode: bool) -> f64 {
    if !unicode || index + 1.0 >= s.len() as f64 {
        return index + 1.0;
    }
    let i = index as usize;
    if (0xD800..0xDC00).contains(&s[i]) && (0xDC00..0xE000).contains(&s[i + 1]) {
        index + 2.0
    } else {
        index + 1.0
    }
}

fn last_index_key(vm: &mut Vm) -> PropKey {
    PropKey::Atom(vm.names.last_index)
}

fn set_last_index(vm: &mut Vm, o: ObjId, v: f64) -> JsResult<()> {
    let k = last_index_key(vm);
    vm.put(Value::obj(o), k, Value::num(v), true)
}

fn get_last_index(vm: &mut Vm, o: ObjId) -> JsResult<f64> {
    let k = last_index_key(vm);
    let v = vm.get(o, k, Value::obj(o))?;
    vm.to_length(v)
}

// ---- Creation ----

fn alloc_object(vm: &mut Vm, proto: Value, d: RegExpData, last_index: Value) -> ObjId {
    let o = vm.heap.alloc_object(proto, ObjectKind::RegExp(Box::new(d)));
    let k = last_index_key(vm);
    vm.heap.add_prop(o, k, WRITABLE, last_index, Value::UNDEFINED);
    o
}

/// Compile the pattern. An invalid pattern or invalid flags throw a SyntaxError.
fn compile(vm: &mut Vm, pattern: &[u16], flags: &[u16]) -> JsResult<Rc<Regex>> {
    vm.tick(pattern.len() as u64 + 1)?;
    let f = match Flags::parse(flags) {
        Ok(f) => f,
        Err(m) => return vm.throw(ErrorType::Syntax, &format!("Invalid flags supplied to RegExp constructor: {m}")),
    };
    match Regex::new(pattern, f) {
        Ok(r) => Ok(Rc::new(r)),
        Err(RegexError::Syntax(m)) => vm.throw(ErrorType::Syntax, &format!("Invalid regular expression: {m}")),
        Err(RegexError::Unsupported(m)) => vm.unsupported(&format!("regular expression: {m}")),
    }
}

/// The string conversions of RegExpInitialize (22.2.3.3): `undefined` becomes the empty string.
fn pattern_strings(vm: &mut Vm, pattern: Value, flags: Value) -> JsResult<(JsStr, JsStr)> {
    let p = if pattern.is_undefined() { Rc::from(Vec::new()) } else { vm.to_u16(pattern)? };
    let f = if flags.is_undefined() { Rc::from(Vec::new()) } else { vm.to_u16(flags)? };
    Ok((p, f))
}

/// RegExpAlloc and RegExpInitialize for a new object.
fn create(vm: &mut Vm, new_target: Value, pattern: Value, flags: Value) -> JsResult<Value> {
    let ctor = Value::obj(vm.realm.intrinsics["RegExp"]);
    let legacy = vm.same_value(new_target, ctor);
    let default = vm.realm.intrinsics["RegExpPrototype"];
    // Read the prototype first, as RegExpAlloc does.
    let proto = Value::obj(vm.proto_from_ctor(new_target, default)?);
    let (source, flags) = pattern_strings(vm, pattern, flags)?;
    let regex = compile(vm, &source, &flags)?;
    let o = alloc_object(vm, proto, RegExpData { regex, source, flags, legacy }, Value::ZERO);
    Ok(Value::obj(o))
}

/// RegExpCreate (22.2.3.2).
pub(crate) fn regexp_create(vm: &mut Vm, pattern: Value, flags: Value) -> JsResult<Value> {
    let ctor = Value::obj(vm.realm.intrinsics["RegExp"]);
    create(vm, ctor, pattern, flags)
}

/// The value of a regular expression literal. The parser compiled the pattern.
pub(crate) fn from_literal(vm: &mut Vm, d: &RegExpData) -> Value {
    let proto = Value::obj(vm.realm.intrinsics["RegExpPrototype"]);
    Value::obj(alloc_object(vm, proto, d.clone(), Value::ZERO))
}

/// RegExp ( pattern, flags ) (22.2.4.1).
fn regexp_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let pattern_is_regexp = is_regexp(vm, pattern)?;
    let new_target = if nt.is_undefined() {
        let ctor = Value::obj(vm.realm.intrinsics["RegExp"]);
        if pattern_is_regexp && flags.is_undefined() {
            let pc = vm.get_v(pattern, PropKey::Atom(vm.names.constructor))?;
            if vm.same_value(ctor, pc) {
                return Ok(pattern);
            }
        }
        ctor
    } else {
        nt
    };
    let (p, f) = if let Some(d) = data(vm, pattern) {
        let (src, fl) = (d.source.clone(), d.flags.clone());
        let p = vm.heap.str_from_u16(&src);
        let f = if flags.is_undefined() { vm.heap.str_from_u16(&fl) } else { flags };
        (p, f)
    } else if pattern_is_regexp {
        let k = vm.key("source");
        let p = vm.get_v(pattern, k)?;
        let f = if flags.is_undefined() {
            let k = PropKey::Atom(vm.names.flags);
            vm.get_v(pattern, k)?
        } else {
            flags
        };
        (p, f)
    } else {
        (pattern, flags)
    };
    create(vm, new_target, p, f)
}

/// RegExp.prototype.compile ( pattern, flags ) (Annex B.2.4.1).
fn regexp_compile(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(d) = data(vm, this) else { return vm.type_err("RegExp.prototype.compile requires that 'this' be a RegExp object") };
    if !d.legacy {
        return vm.type_err("RegExp.prototype.compile cannot be used on an instance of a RegExp subclass");
    }
    let o = this.as_obj().unwrap();
    if vm.heap.obj(o).realm != vm.heap.realm_id {
        return vm.type_err("RegExp.prototype.compile cannot be used on a RegExp object of a different realm");
    }
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let (source, flags) = if let Some(d) = data(vm, pattern) {
        let r = (d.source.clone(), d.flags.clone());
        if !flags.is_undefined() {
            return vm.type_err("RegExp.prototype.compile: flags are not permitted with a RegExp pattern");
        }
        r
    } else {
        pattern_strings(vm, pattern, flags)?
    };
    let regex = compile(vm, &source, &flags)?;
    vm.heap.obj_mut(o).kind = ObjectKind::RegExp(Box::new(RegExpData { regex, source, flags, legacy: true }));
    set_last_index(vm, o, 0.0)?;
    Ok(this)
}

// ---- Exec ----

fn substr(vm: &mut Vm, s: &[u16], r: Option<(usize, usize)>) -> Value {
    match r {
        Some((a, b)) => vm.heap.str_from_u16(&s[a..b]),
        None => Value::UNDEFINED,
    }
}

/// The `groups` object: one property for each group name, in source order.
/// When a name occurs in more than one alternative, the value is that of the group that matched.
fn groups_object(vm: &mut Vm, regex: &Regex, values: &[Value]) -> Value {
    if regex.group_names().is_empty() {
        return Value::UNDEFINED;
    }
    let g = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    for (name, idx) in regex.group_names() {
        let k = vm.heap.key_from_str(name);
        let v = values[*idx];
        match vm.heap.lookup(g, k) {
            None => vm.heap.add_prop(g, k, WEC, v, Value::UNDEFINED),
            Some(_) if !v.is_undefined() => vm.heap.change_prop(g, k, WEC, v, Value::UNDEFINED),
            Some(_) => {}
        }
    }
    Value::obj(g)
}

/// Run the matcher with the steps that remain. The matcher steps count as engine steps.
fn run_matcher(vm: &mut Vm, regex: &Regex, s: &[u16], start: usize, sticky: bool) -> JsResult<Option<Captures>> {
    let before = if vm.step_limit == 0 { u64::MAX } else { vm.step_limit.saturating_sub(vm.steps) };
    let mut budget = before;
    let r = if sticky { regex.exec_at(s, start, &mut budget) } else { regex.find_from(s, start, &mut budget) };
    vm.steps += before - budget;
    match r {
        Ok(c) => Ok(c),
        Err(_) => {
            vm.fatal = Some(EngineError::StepLimit);
            Err(Value::EMPTY)
        }
    }
}

/// RegExpBuiltinExec (22.2.7.2). `o` must be a RegExp object. `sv` is a string value.
fn builtin_exec(vm: &mut Vm, o: ObjId, sv: Value) -> JsResult<Value> {
    let last_index = get_last_index(vm, o)?;
    // Read the matcher after `lastIndex`: the conversion of `lastIndex` can call `compile`.
    let (regex, legacy) = match &vm.heap.obj(o).kind {
        ObjectKind::RegExp(d) => (d.regex.clone(), d.legacy),
        _ => return vm.type_err("RegExp.prototype.exec requires that 'this' be a RegExp object"),
    };
    let f = *regex.flags();
    let uses_last_index = f.global || f.sticky;
    let s = vm.heap.str_data(sv.as_str().unwrap()).clone();
    let last_index = if uses_last_index { last_index } else { 0.0 };
    let caps = if last_index > s.len() as f64 { None } else { run_matcher(vm, &regex, &s, last_index as usize, f.sticky)? };
    let Some(caps) = caps else {
        if uses_last_index {
            set_last_index(vm, o, 0.0)?;
        }
        return Ok(Value::NULL);
    };
    let (start, end) = caps[0].unwrap();
    if uses_last_index {
        set_last_index(vm, o, end as f64)?;
    }
    let values: Vec<Value> = caps.iter().map(|c| substr(vm, &s, *c)).collect();
    let groups = groups_object(vm, &regex, &values);
    let a = vm.new_array(values);
    let k = PropKey::Atom(vm.names.index);
    vm.heap.add_prop(a, k, WEC, Value::num(start as f64), Value::UNDEFINED);
    let k = PropKey::Atom(vm.names.input);
    vm.heap.add_prop(a, k, WEC, sv, Value::UNDEFINED);
    let k = PropKey::Atom(vm.names.groups);
    vm.heap.add_prop(a, k, WEC, groups, Value::UNDEFINED);
    if f.has_indices {
        let mut pairs = Vec::with_capacity(caps.len());
        for c in &caps {
            pairs.push(match c {
                Some((a, b)) => Value::obj(vm.new_array(vec![Value::num(*a as f64), Value::num(*b as f64)])),
                None => Value::UNDEFINED,
            });
        }
        let groups = groups_object(vm, &regex, &pairs);
        let ia = vm.new_array(pairs);
        let k = PropKey::Atom(vm.names.groups);
        vm.heap.add_prop(ia, k, WEC, groups, Value::UNDEFINED);
        let k = vm.key("indices");
        vm.heap.add_prop(a, k, WEC, Value::obj(ia), Value::UNDEFINED);
    }
    if vm.heap.obj(o).realm != vm.heap.realm_id {
        // A RegExp object of a different realm does not change the legacy static properties.
    } else if legacy {
        vm.regexp_legacy.input = Some(s.clone());
        vm.regexp_legacy.last = Some((s, caps));
    } else {
        vm.regexp_legacy.input = None;
        vm.regexp_legacy.last = None;
    }
    Ok(Value::obj(a))
}

/// RegExpExec (22.2.7.1). `sv` is a string value. The result is an object or `null`.
fn regexp_exec(vm: &mut Vm, r: ObjId, sv: Value) -> JsResult<Value> {
    let rv = Value::obj(r);
    let k = PropKey::Atom(vm.names.exec);
    let exec = vm.get(r, k, rv)?;
    if vm.is_callable(exec) {
        // The built-in `exec` on a RegExp object: call it directly.
        if exec.as_obj() == Some(vm.realm.intrinsics["RegExpPrototypeExec"]) && data(vm, rv).is_some() {
            return builtin_exec(vm, r, sv);
        }
        let res = vm.call(exec, rv, &[sv])?;
        if !res.is_object() && !res.is_null() {
            return vm.type_err("The result of a RegExp exec method must be an object or null");
        }
        return Ok(res);
    }
    if data(vm, rv).is_none() {
        return vm.type_err("RegExp exec method called on an object that is not a RegExp");
    }
    builtin_exec(vm, r, sv)
}

fn regexp_proto_exec(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if data(vm, this).is_none() {
        return vm.type_err("RegExp.prototype.exec requires that 'this' be a RegExp object");
    }
    let s = vm.to_str(arg(args, 0))?;
    builtin_exec(vm, this.as_obj().unwrap(), s)
}

fn regexp_proto_test(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let r = this_obj(vm, this, "RegExp.prototype.test")?;
    let s = vm.to_str(arg(args, 0))?;
    Ok(Value::bool(!regexp_exec(vm, r, s)?.is_null()))
}

fn regexp_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let r = this_obj(vm, this, "RegExp.prototype.toString")?;
    let k = vm.key("source");
    let src = vm.get(r, k, this)?;
    let src = vm.to_u16(src)?;
    let k = PropKey::Atom(vm.names.flags);
    let flags = vm.get(r, k, this)?;
    let flags = vm.to_u16(flags)?;
    let mut out = vec![b'/' as u16];
    out.extend_from_slice(&src);
    out.push(b'/' as u16);
    out.extend_from_slice(&flags);
    Ok(vm.heap.str_from_u16(&out))
}

// ---- Getters ----

/// The getters `global`, `ignoreCase`, ... (RegExpHasFlag, 22.2.6.4.1). `C` is the flag character.
fn flag_getter<const C: char>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    if let Some(d) = data(vm, this) {
        return Ok(Value::bool(has_flag(&d.flags, C)));
    }
    if this.as_obj() == Some(vm.realm.intrinsics["RegExpPrototype"]) {
        return Ok(Value::UNDEFINED);
    }
    vm.type_err("RegExp flag getter requires that 'this' be a RegExp object")
}

/// get RegExp.prototype.flags (22.2.6.4).
fn regexp_proto_flags(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let r = this_obj(vm, this, "RegExp.prototype.flags getter")?;
    let mut out = String::new();
    for (name, c) in [("hasIndices", 'd'), ("global", 'g'), ("ignoreCase", 'i'), ("multiline", 'm'), ("dotAll", 's'), ("unicode", 'u'), ("unicodeSets", 'v'), ("sticky", 'y')] {
        let k = vm.key(name);
        let v = vm.get(r, k, this)?;
        if vm.to_boolean(v) {
            out.push(c);
        }
    }
    Ok(vm.str(&out))
}

/// EscapeRegExpPattern (22.2.6.13.1): a pattern text that gives the same RegExp between two `/`.
fn escape_pattern(src: &[u16]) -> Vec<u16> {
    if src.is_empty() {
        return u16s("(?:)");
    }
    fn terminator(c: u16) -> Option<&'static str> {
        match c {
            0x0A => Some("\\n"),
            0x0D => Some("\\r"),
            0x2028 => Some("\\u2028"),
            0x2029 => Some("\\u2029"),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(src.len());
    let mut in_class = false;
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if c == b'\\' as u16 && i + 1 < src.len() {
            // A backslash before a line terminator: the escape of the line terminator replaces the two.
            match terminator(src[i + 1]) {
                Some(t) => out.extend(t.encode_utf16()),
                None => out.extend_from_slice(&src[i..i + 2]),
            }
            i += 2;
            continue;
        }
        if let Some(t) = terminator(c) {
            out.extend(t.encode_utf16());
        } else if c == b'/' as u16 && !in_class {
            out.extend_from_slice(&[b'\\' as u16, c]);
        } else {
            if c == b'[' as u16 {
                in_class = true;
            } else if c == b']' as u16 {
                in_class = false;
            }
            out.push(c);
        }
        i += 1;
    }
    out
}

/// get RegExp.prototype.source (22.2.6.13).
fn regexp_proto_source(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    if let Some(d) = data(vm, this) {
        let s = escape_pattern(&d.source);
        return Ok(vm.heap.str_from_u16(&s));
    }
    if this.as_obj() == Some(vm.realm.intrinsics["RegExpPrototype"]) {
        return Ok(vm.str("(?:)"));
    }
    vm.type_err("RegExp.prototype.source getter requires that 'this' be a RegExp object")
}

fn species_get(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

// ---- The methods with well-known symbols ----

/// Read `flags` and convert it to a string.
fn flags_of(vm: &mut Vm, r: ObjId) -> JsResult<Rc<[u16]>> {
    let k = PropKey::Atom(vm.names.flags);
    let f = vm.get(r, k, Value::obj(r))?;
    vm.to_u16(f)
}

/// The string value of element 0 of a match result.
fn match_str(vm: &mut Vm, result: Value) -> JsResult<Value> {
    let m = vm.get_v(result, PropKey::Index(0))?;
    vm.to_str(m)
}

fn is_empty_str(vm: &Vm, s: Value) -> bool {
    vm.heap.str_data(s.as_str().unwrap()).is_empty()
}

/// After an empty match, move `lastIndex` forward by one character.
fn advance_last_index(vm: &mut Vm, r: ObjId, s: &[u16], unicode: bool) -> JsResult<()> {
    let this_index = get_last_index(vm, r)?;
    set_last_index(vm, r, advance_index(s, this_index, unicode))
}

/// RegExp.prototype [ %Symbol.match% ] ( string ) (22.2.6.8).
fn regexp_match(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let rx = this_obj(vm, this, "RegExp.prototype[Symbol.match]")?;
    let sv = vm.to_str(arg(args, 0))?;
    let flags = flags_of(vm, rx)?;
    if !has_flag(&flags, 'g') {
        return regexp_exec(vm, rx, sv);
    }
    let unicode = has_flag(&flags, 'u') || has_flag(&flags, 'v');
    let s = vm.heap.str_data(sv.as_str().unwrap()).clone();
    set_last_index(vm, rx, 0.0)?;
    let mut out = Vec::new();
    loop {
        vm.tick(4)?;
        let result = regexp_exec(vm, rx, sv)?;
        if result.is_null() {
            break;
        }
        let m = match_str(vm, result)?;
        out.push(m);
        if is_empty_str(vm, m) {
            advance_last_index(vm, rx, &s, unicode)?;
        }
    }
    if out.is_empty() {
        return Ok(Value::NULL);
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// RegExp.prototype [ %Symbol.matchAll% ] ( string ) (22.2.6.9).
fn regexp_match_all(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let r = this_obj(vm, this, "RegExp.prototype[Symbol.matchAll]")?;
    let sv = vm.to_str(arg(args, 0))?;
    let default = Value::obj(vm.realm.intrinsics["RegExp"]);
    let c = vm.species_constructor(r, default)?;
    let flags = flags_of(vm, r)?;
    let fv = vm.heap.str_from_u16(&flags);
    let matcher = vm.construct(c, &[this, fv], c)?;
    let last_index = get_last_index(vm, r)?;
    let k = last_index_key(vm);
    vm.put(matcher, k, Value::num(last_index), true)?;
    let global = has_flag(&flags, 'g');
    let unicode = has_flag(&flags, 'u') || has_flag(&flags, 'v');
    let proto = Value::obj(vm.realm.intrinsics["RegExpStringIteratorPrototype"]);
    let it = vm.heap.alloc_object(proto, ObjectKind::RegExpStringIter { regexp: matcher, string: sv, global, unicode, done: false });
    Ok(Value::obj(it))
}

/// %RegExpStringIteratorPrototype%.next ( ) (22.2.9.2.1).
fn string_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (regexp, sv, global, unicode, done) = match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::RegExpStringIter { regexp, string, global, unicode, done }) => (*regexp, *string, *global, *unicode, *done),
        _ => return vm.type_err("next method called on incompatible receiver"),
    };
    if done {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    let it = this.as_obj().unwrap();
    let set_done = |vm: &mut Vm, v: bool| {
        if let ObjectKind::RegExpStringIter { done, .. } = &mut vm.heap.obj_mut(it).kind {
            *done = v;
        }
    };
    // An error ends the iteration. Thus set `done` now, and clear it when the step succeeds.
    set_done(vm, true);
    let Some(r) = regexp.as_obj() else { return vm.type_err("The matcher of a RegExp String Iterator is not an object") };
    let m = regexp_exec(vm, r, sv)?;
    if m.is_null() {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    if !global {
        return Ok(vm.iter_result(m, false));
    }
    let ms = match_str(vm, m)?;
    if is_empty_str(vm, ms) {
        let s = vm.heap.str_data(sv.as_str().unwrap()).clone();
        advance_last_index(vm, r, &s, unicode)?;
    }
    set_done(vm, false);
    Ok(vm.iter_result(m, false))
}

/// GetSubstitution (22.1.3.19.1). `captures` holds strings and `undefined`. `named` is an object or `undefined`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_substitution(vm: &mut Vm, matched: &[u16], s: &[u16], position: usize, captures: &[Value], named: Value, template: &[u16], out: &mut Vec<u16>) -> JsResult<()> {
    let is_digit = |c: Option<&u16>| c.is_some_and(|c| (b'0' as u16..=b'9' as u16).contains(c));
    let mut i = 0;
    while i < template.len() {
        let c = template[i];
        if c != b'$' as u16 || i + 1 >= template.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let n = template[i + 1];
        if n == b'$' as u16 {
            out.push(n);
            i += 2;
        } else if n == b'&' as u16 {
            out.extend_from_slice(matched);
            i += 2;
        } else if n == b'`' as u16 {
            out.extend_from_slice(&s[..position]);
            i += 2;
        } else if n == b'\'' as u16 {
            let tail = (position + matched.len()).min(s.len());
            out.extend_from_slice(&s[tail..]);
            i += 2;
        } else if is_digit(Some(&n)) {
            let d1 = (n - b'0' as u16) as usize;
            let mut count = 1;
            let mut index = d1;
            if is_digit(template.get(i + 2)) {
                let two = d1 * 10 + (template[i + 2] - b'0' as u16) as usize;
                if two <= captures.len() {
                    count = 2;
                    index = two;
                }
            }
            if index >= 1 && index <= captures.len() {
                let cap = captures[index - 1];
                if let Some(id) = cap.as_str() {
                    let d = vm.heap.str_data(id).clone();
                    out.extend_from_slice(&d);
                }
            } else {
                out.extend_from_slice(&template[i..i + 1 + count]);
            }
            i += 1 + count;
        } else if n == b'<' as u16 {
            let close = template[i + 2..].iter().position(|c| *c == b'>' as u16);
            match (named.as_obj(), close) {
                (Some(no), Some(len)) => {
                    let k = vm.heap.key_from_u16(&template[i + 2..i + 2 + len]);
                    let cap = vm.get(no, k, named)?;
                    if !cap.is_undefined() {
                        let d = vm.to_u16(cap)?;
                        out.extend_from_slice(&d);
                    }
                    i += len + 3;
                }
                _ => {
                    out.extend_from_slice(&template[i..i + 2]);
                    i += 2;
                }
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    Ok(())
}

/// LengthOfArrayLike.
fn length_of(vm: &mut Vm, v: Value) -> JsResult<f64> {
    let l = vm.get_v(v, PropKey::Atom(vm.names.length))?;
    vm.to_length(l)
}

/// RegExp.prototype [ %Symbol.replace% ] ( string, replaceValue ) (22.2.6.11).
fn regexp_replace(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let rx = this_obj(vm, this, "RegExp.prototype[Symbol.replace]")?;
    let sv = vm.to_str(arg(args, 0))?;
    let s = vm.heap.str_data(sv.as_str().unwrap()).clone();
    let replace_value = arg(args, 1);
    let functional = vm.is_callable(replace_value);
    let template = if functional { Rc::from(Vec::new()) } else { vm.to_u16(replace_value)? };
    let flags = flags_of(vm, rx)?;
    let global = has_flag(&flags, 'g');
    let unicode = has_flag(&flags, 'u') || has_flag(&flags, 'v');
    if global {
        set_last_index(vm, rx, 0.0)?;
    }
    let mut results = Vec::new();
    loop {
        vm.tick(4)?;
        let result = regexp_exec(vm, rx, sv)?;
        if result.is_null() {
            break;
        }
        results.push(result);
        if !global {
            break;
        }
        let m = match_str(vm, result)?;
        if is_empty_str(vm, m) {
            advance_last_index(vm, rx, &s, unicode)?;
        }
    }
    let mut out: Vec<u16> = Vec::new();
    let mut next_pos = 0usize;
    for result in results {
        vm.tick(4)?;
        let n_caps = (length_of(vm, result)? - 1.0).max(0.0);
        let matched = match_str(vm, result)?;
        let matched = vm.heap.str_data(matched.as_str().unwrap()).clone();
        let k = PropKey::Atom(vm.names.index);
        let pos = vm.get_v(result, k)?;
        let position = vm.to_integer(pos)?.clamp(0.0, s.len() as f64) as usize;
        let mut captures = Vec::new();
        let mut n = 1.0;
        while n <= n_caps {
            vm.tick(1)?;
            let k = vm.key_from_f64(n);
            let mut cap = vm.get_v(result, k)?;
            if !cap.is_undefined() {
                cap = vm.to_str(cap)?;
            }
            captures.push(cap);
            n += 1.0;
        }
        let k = PropKey::Atom(vm.names.groups);
        let mut named = vm.get_v(result, k)?;
        let mut replacement = Vec::new();
        if functional {
            let mut call_args = vec![vm.heap.str_from_u16(&matched)];
            call_args.extend_from_slice(&captures);
            call_args.push(Value::num(position as f64));
            call_args.push(sv);
            if !named.is_undefined() {
                call_args.push(named);
            }
            let r = vm.call(replace_value, Value::UNDEFINED, &call_args)?;
            replacement.extend_from_slice(&vm.to_u16(r)?);
        } else {
            if !named.is_undefined() {
                named = Value::obj(vm.to_object(named)?);
            }
            get_substitution(vm, &matched, &s, position, &captures, named, &template, &mut replacement)?;
        }
        if position >= next_pos {
            out.extend_from_slice(&s[next_pos..position]);
            out.extend_from_slice(&replacement);
            next_pos = position + matched.len();
            vm.check_str_len(out.len())?;
        }
    }
    if next_pos < s.len() {
        out.extend_from_slice(&s[next_pos..]);
    }
    Ok(vm.heap.str_from_u16(&out))
}

/// RegExp.prototype [ %Symbol.search% ] ( string ) (22.2.6.12).
fn regexp_search(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let rx = this_obj(vm, this, "RegExp.prototype[Symbol.search]")?;
    let sv = vm.to_str(arg(args, 0))?;
    let k = last_index_key(vm);
    let previous = vm.get(rx, k, this)?;
    if !vm.same_value(previous, Value::ZERO) {
        vm.put(this, k, Value::ZERO, true)?;
    }
    let result = regexp_exec(vm, rx, sv)?;
    let current = vm.get(rx, k, this)?;
    if !vm.same_value(current, previous) {
        vm.put(this, k, previous, true)?;
    }
    if result.is_null() {
        return Ok(Value::int(-1));
    }
    let k = PropKey::Atom(vm.names.index);
    vm.get_v(result, k)
}

/// RegExp.prototype [ %Symbol.split% ] ( string, limit ) (22.2.6.14).
fn regexp_split(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let rx = this_obj(vm, this, "RegExp.prototype[Symbol.split]")?;
    let sv = vm.to_str(arg(args, 0))?;
    let s = vm.heap.str_data(sv.as_str().unwrap()).clone();
    let default = Value::obj(vm.realm.intrinsics["RegExp"]);
    let c = vm.species_constructor(rx, default)?;
    let flags = flags_of(vm, rx)?;
    let unicode = has_flag(&flags, 'u') || has_flag(&flags, 'v');
    let mut new_flags = flags.to_vec();
    if !has_flag(&flags, 'y') {
        new_flags.push(b'y' as u16);
    }
    let fv = vm.heap.str_from_u16(&new_flags);
    let splitter = vm.construct(c, &[this, fv], c)?;
    let Some(sp) = splitter.as_obj() else { return vm.type_err("The splitter is not an object") };
    let limit = arg(args, 1);
    let lim = if limit.is_undefined() { u32::MAX } else { vm.to_uint32(limit)? };
    let mut out = Vec::new();
    if lim == 0 {
        return Ok(Value::obj(vm.new_array(out)));
    }
    if s.is_empty() {
        if regexp_exec(vm, sp, sv)?.is_null() {
            out.push(sv);
        }
        return Ok(Value::obj(vm.new_array(out)));
    }
    let size = s.len();
    let mut p = 0usize;
    let mut q = 0usize;
    while q < size {
        vm.tick(4)?;
        set_last_index(vm, sp, q as f64)?;
        let z = regexp_exec(vm, sp, sv)?;
        if z.is_null() {
            q = advance_index(&s, q as f64, unicode) as usize;
            continue;
        }
        let e = get_last_index(vm, sp)?.min(size as f64) as usize;
        if e == p {
            q = advance_index(&s, q as f64, unicode) as usize;
            continue;
        }
        out.push(vm.heap.str_from_u16(&s[p..q]));
        if out.len() as u32 == lim {
            return Ok(Value::obj(vm.new_array(out)));
        }
        p = e;
        let n_caps = (length_of(vm, z)? - 1.0).max(0.0);
        let mut i = 1.0;
        while i <= n_caps {
            vm.tick(1)?;
            let k = vm.key_from_f64(i);
            out.push(vm.get_v(z, k)?);
            if out.len() as u32 == lim {
                return Ok(Value::obj(vm.new_array(out)));
            }
            i += 1.0;
        }
        q = p;
    }
    out.push(vm.heap.str_from_u16(&s[p..]));
    Ok(Value::obj(vm.new_array(out)))
}

// ---- RegExp.escape ----

/// RegExp.escape ( S ) (22.2.5.1).
fn regexp_escape(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(id) = arg(args, 0).as_str() else { return vm.type_err("RegExp.escape requires a string") };
    let s = vm.heap.str_data(id).clone();
    let mut units: Vec<u16> = Vec::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if (0xD800..0xDC00).contains(&c) && s.get(i + 1).is_some_and(|d| (0xDC00..0xE000).contains(d)) {
            units.extend_from_slice(&s[i..i + 2]);
            i += 2;
            continue;
        }
        let ch = char::from_u32(c as u32);
        let control = match c {
            0x09 => Some("\\t"),
            0x0A => Some("\\n"),
            0x0B => Some("\\v"),
            0x0C => Some("\\f"),
            0x0D => Some("\\r"),
            _ => None,
        };
        if i == 0 && ch.is_some_and(|ch| ch.is_ascii_alphanumeric()) {
            units.extend(format!("\\x{c:02x}").encode_utf16());
        } else if ch.is_some_and(|ch| "^$\\.*+?()[]{}|/".contains(ch)) {
            units.extend_from_slice(&[b'\\' as u16, c]);
        } else if let Some(e) = control {
            units.extend(e.encode_utf16());
        } else if ch.is_none() || ch.is_some_and(|ch| ",-=<>#&!%:;@~'`\"".contains(ch)) || crate::numconv::is_js_whitespace(c) {
            // Other punctuators, white space, line terminators, and lone surrogates.
            let e = if c <= 0xFF { format!("\\x{c:02x}") } else { format!("\\u{c:04x}") };
            units.extend(e.encode_utf16());
        } else {
            units.push(c);
        }
        i += 1;
    }
    Ok(vm.heap.str_from_u16(&units))
}

// ---- Legacy static properties ----

/// The getters of the legacy static properties. `N` is 1 to 9 for `$1` to `$9`, 10 for `input`, 11 for `lastMatch`,
/// 12 for `lastParen`, 13 for `leftContext`, 14 for `rightContext`.
fn legacy_get<const N: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    if this.as_obj() != Some(vm.realm.intrinsics["RegExp"]) {
        return vm.type_err("A legacy static property of RegExp requires that 'this' be the RegExp constructor");
    }
    let l = &vm.regexp_legacy;
    let value: Option<Vec<u16>> = if N == 10 {
        l.input.as_ref().map(|s| s.to_vec())
    } else {
        l.last.as_ref().map(|(s, caps)| {
            let (start, end) = caps[0].unwrap();
            let range = match N {
                1..=9 => caps.get(N).copied().flatten().unwrap_or((0, 0)),
                11 => (start, end),
                12 if caps.len() > 1 => caps[caps.len() - 1].unwrap_or((0, 0)),
                13 => (0, start),
                14 => (end, s.len()),
                _ => (0, 0),
            };
            s[range.0..range.1].to_vec()
        })
    };
    match value {
        Some(v) => Ok(vm.heap.str_from_u16(&v)),
        None => vm.type_err("The legacy static properties of RegExp have no value after a match by a RegExp subclass"),
    }
}

fn legacy_set_input(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.as_obj() != Some(vm.realm.intrinsics["RegExp"]) {
        return vm.type_err("A legacy static property of RegExp requires that 'this' be the RegExp constructor");
    }
    let s = vm.to_u16(arg(args, 0))?;
    vm.regexp_legacy.input = Some(s);
    Ok(Value::UNDEFINED)
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let proto = vm.new_object();
    let ctor = vm.make_ctor("RegExp", 2, regexp_ctor, proto);
    vm.realm.intrinsics.insert("RegExp", ctor);
    vm.realm.intrinsics.insert("RegExpPrototype", proto);
    let r = &vm.realm;
    let (sym_species, sym_tag) = (r.sym_species, r.sym_to_string_tag);
    let (sym_match, sym_match_all, sym_replace, sym_search, sym_split) = (r.sym_match, r.sym_match_all, r.sym_replace, r.sym_search, r.sym_split);

    vm.method(ctor, "escape", 1, regexp_escape);
    let f = Value::obj(vm.make_native("get [Symbol.species]", 0, species_get, false));
    vm.heap.add_prop(ctor, PropKey::Symbol(sym_species), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);

    let getters: [(&[&str], NativeFn, bool); 14] = [
        (&["$1"], legacy_get::<1>, false),
        (&["$2"], legacy_get::<2>, false),
        (&["$3"], legacy_get::<3>, false),
        (&["$4"], legacy_get::<4>, false),
        (&["$5"], legacy_get::<5>, false),
        (&["$6"], legacy_get::<6>, false),
        (&["$7"], legacy_get::<7>, false),
        (&["$8"], legacy_get::<8>, false),
        (&["$9"], legacy_get::<9>, false),
        (&["input", "$_"], legacy_get::<10>, true),
        (&["lastMatch", "$&"], legacy_get::<11>, false),
        (&["lastParen", "$+"], legacy_get::<12>, false),
        (&["leftContext", "$`"], legacy_get::<13>, false),
        (&["rightContext", "$'"], legacy_get::<14>, false),
    ];
    for (names, get, has_setter) in getters {
        for name in names {
            let g = Value::obj(vm.make_native(&format!("get {name}"), 0, get, false));
            let s = if has_setter { Value::obj(vm.make_native(&format!("set {name}"), 1, legacy_set_input, false)) } else { Value::UNDEFINED };
            let k = vm.key(name);
            vm.heap.add_prop(ctor, k, CONFIGURABLE | ACCESSOR, g, s);
        }
    }

    let exec = vm.method(proto, "exec", 1, regexp_proto_exec);
    vm.realm.intrinsics.insert("RegExpPrototypeExec", exec.as_obj().unwrap());
    vm.method(proto, "test", 1, regexp_proto_test);
    vm.method(proto, "toString", 0, regexp_proto_to_string);
    vm.method(proto, "compile", 2, regexp_compile);
    for (name, f) in [
        ("dotAll", flag_getter::<'s'> as NativeFn),
        ("flags", regexp_proto_flags),
        ("global", flag_getter::<'g'>),
        ("hasIndices", flag_getter::<'d'>),
        ("ignoreCase", flag_getter::<'i'>),
        ("multiline", flag_getter::<'m'>),
        ("source", regexp_proto_source),
        ("sticky", flag_getter::<'y'>),
        ("unicode", flag_getter::<'u'>),
        ("unicodeSets", flag_getter::<'v'>),
    ] {
        vm.getter(proto, name, f);
    }
    vm.method_sym(proto, sym_match, "[Symbol.match]", 1, regexp_match, WC);
    vm.method_sym(proto, sym_match_all, "[Symbol.matchAll]", 1, regexp_match_all, WC);
    vm.method_sym(proto, sym_replace, "[Symbol.replace]", 2, regexp_replace, WC);
    vm.method_sym(proto, sym_search, "[Symbol.search]", 1, regexp_search, WC);
    vm.method_sym(proto, sym_split, "[Symbol.split]", 2, regexp_split, WC);

    let ip = vm.heap.alloc_object(Value::obj(vm.realm.iterator_proto), ObjectKind::Ordinary);
    vm.method(ip, "next", 0, string_iter_next);
    let tag = vm.str("RegExp String Iterator");
    vm.heap.add_prop(ip, PropKey::Symbol(sym_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.realm.intrinsics.insert("RegExpStringIteratorPrototype", ip);
}
