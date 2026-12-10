//! Old built-ins that web pages still use, and newer additions to `Error`:
//! `Object.prototype.__defineGetter__`, `__defineSetter__`, `__lookupGetter__`, `__lookupSetter__` (Annex B),
//! `Error.isError`, and the `stack` accessor of `Error.prototype`.
//! Also from Annex B: the HTML methods of `String.prototype`, `trimLeft`, `trimRight`, `escape`, and `unescape`.
//!
//! Known debt: the engine records no stack trace. The `stack` getter gives an empty string for each error object.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::ops::{Prop, PropDesc};
use crate::value::*;

/// `__defineGetter__` and `__defineSetter__`.
fn define_accessor(vm: &mut Vm, this: Value, args: &[Value], setter: bool) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let f = arg(args, 1);
    if !vm.is_callable(f) {
        return vm.type_err(if setter { "The setter is not a function" } else { "The getter is not a function" });
    }
    let mut desc = PropDesc { enumerable: Some(true), configurable: Some(true), ..Default::default() };
    if setter {
        desc.set = Some(f);
    } else {
        desc.get = Some(f);
    }
    let key = vm.to_key(arg(args, 0))?;
    vm.define_or_throw(o, key, &desc)?;
    Ok(Value::UNDEFINED)
}

fn define_getter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    define_accessor(vm, this, args, false)
}

fn define_setter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    define_accessor(vm, this, args, true)
}

/// `__lookupGetter__` and `__lookupSetter__`: find the property on the prototype chain.
fn lookup_accessor(vm: &mut Vm, this: Value, args: &[Value], setter: bool) -> JsResult<Value> {
    let mut o = vm.to_object(this)?;
    let key = vm.to_key(arg(args, 0))?;
    loop {
        vm.tick(1)?;
        match vm.get_own_property(o, key)? {
            Some(Prop::Accessor { get, set, .. }) => return Ok(if setter { set } else { get }),
            Some(Prop::Data { .. }) => return Ok(Value::UNDEFINED),
            None => match vm.get_prototype_of(o)?.as_obj() {
                Some(p) => o = p,
                None => return Ok(Value::UNDEFINED),
            },
        }
    }
}

fn lookup_getter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    lookup_accessor(vm, this, args, false)
}

fn lookup_setter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    lookup_accessor(vm, this, args, true)
}

fn error_is_error(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_obj().is_some_and(|o| matches!(vm.heap.obj(o).kind, ObjectKind::Error(_)))))
}

/// `Error.captureStackTrace(object)` of V8: give `object` an own property `stack` with the active calls.
/// Libraries call it in the constructor of an error class that does not extend `Error`.
/// The second argument (a function whose callers are the only calls to show) is not used.
fn error_capture_stack_trace(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = arg(args, 0).as_obj() else { return vm.type_err("Error.captureStackTrace requires an object") };
    let text = vm.stack_header(args[0]) + &vm.current_stack();
    let text = vm.str(&text);
    let key = vm.key("stack");
    vm.define_data(o, key, text, WC)?;
    Ok(Value::UNDEFINED)
}

fn error_stack_get(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("The receiver of the stack getter is not an object") };
    // The text is made now, from the calls that the object recorded when the engine made it.
    match vm.error_stack(Value::obj(o)) {
        Some(s) => Ok(vm.str(&s)),
        None => Ok(Value::UNDEFINED),
    }
}

/// The setter makes an own data property on the receiver. It never changes `Error.prototype`.
fn error_stack_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("The receiver of the stack setter is not an object") };
    if !arg(args, 0).is_string() {
        return vm.type_err("The stack of an error must be a string");
    }
    if o == vm.realm.error_protos[0] {
        return vm.type_err("Cannot set the stack of Error.prototype");
    }
    let key = vm.key("stack");
    if vm.get_own_property(o, key)?.is_none() {
        vm.define_data(o, key, args[0], WEC)?;
    } else {
        vm.put(this, key, args[0], true)?;
    }
    Ok(Value::UNDEFINED)
}

/// The HTML methods of `String.prototype` (Annex B.2.2): the name, the tag, and the attribute.
const HTML_METHODS: [(&str, &str, &str); 13] = [
    ("anchor", "a", "name"),
    ("big", "big", ""),
    ("blink", "blink", ""),
    ("bold", "b", ""),
    ("fixed", "tt", ""),
    ("fontcolor", "font", "color"),
    ("fontsize", "font", "size"),
    ("italics", "i", ""),
    ("link", "a", "href"),
    ("small", "small", ""),
    ("strike", "strike", ""),
    ("sub", "sub", ""),
    ("sup", "sup", ""),
];

/// CreateHTML for the method with the index `N` in `HTML_METHODS`.
fn create_html<const N: usize>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (name, tag, attr) = HTML_METHODS[N];
    if this.is_nullish() {
        return vm.type_err(&format!("String.prototype.{name} called on null or undefined"));
    }
    let s = vm.to_u16(this)?;
    let mut out: Vec<u16> = format!("<{tag}").encode_utf16().collect();
    if !attr.is_empty() {
        let v = vm.to_u16(arg(args, 0))?;
        out.extend(format!(" {attr}=\"").encode_utf16());
        for c in v.iter() {
            if *c == b'"' as u16 {
                out.extend("&quot;".encode_utf16());
            } else {
                out.push(*c);
            }
        }
        out.push(b'"' as u16);
    }
    out.push(b'>' as u16);
    out.extend_from_slice(&s);
    out.extend(format!("</{tag}>").encode_utf16());
    Ok(vm.heap.str_from_u16(&out))
}

/// `escape` (Annex B.2.1.1).
fn global_escape(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    let mut out = String::new();
    for &c in s.iter() {
        match c {
            c if c < 128 && ((c as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(c as u8))) => out.push(c as u8 as char),
            c if c < 256 => out.push_str(&format!("%{c:02X}")),
            c => out.push_str(&format!("%u{c:04X}")),
        }
    }
    Ok(vm.str(&out))
}

/// `unescape` (Annex B.2.1.2).
fn global_unescape(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    let hex = |digits: &[u16]| -> Option<u16> {
        let mut n = 0u32;
        for d in digits {
            n = n * 16 + char::from_u32(*d as u32)?.to_digit(16)?;
        }
        Some(n as u16)
    };
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' as u16 {
            if i + 6 <= s.len() && s[i + 1] == b'u' as u16 {
                if let Some(c) = hex(&s[i + 2..i + 6]) {
                    out.push(c);
                    i += 6;
                    continue;
                }
            }
            if i + 3 <= s.len() {
                if let Some(c) = hex(&s[i + 1..i + 3]) {
                    out.push(c);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    Ok(vm.heap.str_from_u16(&out))
}

/// The Annex B additions to `String.prototype` and the global object. Call it after `String` is installed.
pub fn install_strings(vm: &mut Vm) {
    let proto = vm.realm.string_proto;
    let funcs: [NativeFn; 13] = [
        create_html::<0>,
        create_html::<1>,
        create_html::<2>,
        create_html::<3>,
        create_html::<4>,
        create_html::<5>,
        create_html::<6>,
        create_html::<7>,
        create_html::<8>,
        create_html::<9>,
        create_html::<10>,
        create_html::<11>,
        create_html::<12>,
    ];
    for (i, f) in funcs.into_iter().enumerate() {
        let (name, _, attr) = HTML_METHODS[i];
        vm.method(proto, name, if attr.is_empty() { 0 } else { 1 }, f);
    }
    // `trimLeft` and `trimRight` are the same function objects as `trimStart` and `trimEnd`.
    for (old, new) in [("trimLeft", "trimStart"), ("trimRight", "trimEnd")] {
        let k = vm.key(new);
        if let Some(Prop::Data { value, .. }) = vm.get_own_prop(proto, k) {
            vm.data(proto, old, value, WC);
        }
    }
    let g = vm.realm.global;
    vm.method(g, "escape", 1, global_escape);
    vm.method(g, "unescape", 1, global_unescape);
}

/// `error` is the `Error` constructor.
pub fn install(vm: &mut Vm, error: ObjId) {
    let object_proto = vm.realm.object_proto;
    vm.method(object_proto, "__defineGetter__", 2, define_getter);
    vm.method(object_proto, "__defineSetter__", 2, define_setter);
    vm.method(object_proto, "__lookupGetter__", 1, lookup_getter);
    vm.method(object_proto, "__lookupSetter__", 1, lookup_setter);

    vm.method(error, "isError", 1, error_is_error);
    vm.method(error, "captureStackTrace", 2, error_capture_stack_trace);
    let get = Value::obj(vm.make_native("get stack", 0, error_stack_get, false));
    let set = Value::obj(vm.make_native("set stack", 1, error_stack_set, false));
    let key = vm.key("stack");
    vm.heap.add_prop(vm.realm.error_protos[0], key, CONFIGURABLE | ACCESSOR, get, set);
}
