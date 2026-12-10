//! Annex B built-ins that web pages still use: `escape`, `unescape`, the HTML methods of `String.prototype`,
//! `trimLeft`, and `trimRight`.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// The characters that `escape` keeps, in addition to the ASCII letters and digits.
const ESCAPE_KEEP: &[u8] = b"@*_+-./";

fn hex(c: u16) -> Option<u16> {
    char::from_u32(c as u32).and_then(|c| c.to_digit(16)).map(|d| d as u16)
}

fn escape(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    vm.tick((s.len() / 16) as u64)?;
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    for &c in s.iter() {
        if c < 128 && ((c as u8).is_ascii_alphanumeric() || ESCAPE_KEEP.contains(&(c as u8))) {
            out.push(c);
        } else if c < 256 {
            out.extend(format!("%{c:02X}").encode_utf16());
        } else {
            out.extend(format!("%u{c:04X}").encode_utf16());
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn unescape(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    vm.tick((s.len() / 16) as u64)?;
    let digits = |at: usize, n: usize| -> Option<u16> {
        let mut v = 0;
        for i in 0..n {
            v = v * 16 + hex(*s.get(at + i)?)?;
        }
        Some(v)
    };
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut k = 0;
    while k < s.len() {
        let c = s[k];
        if c == b'%' as u16 {
            if s.get(k + 1) == Some(&(b'u' as u16)) {
                if let Some(v) = digits(k + 2, 4) {
                    out.push(v);
                    k += 6;
                    continue;
                }
            } else if let Some(v) = digits(k + 1, 2) {
                out.push(v);
                k += 3;
                continue;
            }
        }
        out.push(c);
        k += 1;
    }
    Ok(vm.heap.str_from_u16(&out))
}

/// The HTML methods: the name of the method, the tag, and the attribute.
const HTML: [(&str, &str, &str); 13] = [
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

/// CreateHTML. `I` is the index of the method in `HTML`.
fn create_html<const I: usize>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let (name, tag, attr) = HTML[I];
    if this.is_nullish() {
        return vm.type_err(&format!("String.prototype.{name} called on null or undefined"));
    }
    let s = vm.to_u16(this)?;
    let mut out: Vec<u16> = format!("<{tag}").encode_utf16().collect();
    if !attr.is_empty() {
        let v = vm.to_u16(arg(args, 0))?;
        out.extend(format!(" {attr}=\"").encode_utf16());
        for &c in v.iter() {
            if c == b'"' as u16 {
                out.extend("&quot;".encode_utf16());
            } else {
                out.push(c);
            }
        }
        out.push(b'"' as u16);
    }
    out.push(b'>' as u16);
    out.extend_from_slice(&s);
    out.extend(format!("</{tag}>").encode_utf16());
    Ok(vm.heap.str_from_u16(&out))
}

/// Add `IsHTMLDDA` to the `$262` object of the test host.
pub fn install_test_host(vm: &mut Vm, host: ObjId) {
    let dda = vm.heap.alloc_object(Value::obj(vm.realm.function_proto), ObjectKind::HtmlDda);
    vm.data(host, "IsHTMLDDA", Value::obj(dda), WC);
}

/// Call this after `String.prototype` has `trimStart` and `trimEnd`.
pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    vm.method(g, "escape", 1, escape);
    vm.method(g, "unescape", 1, unescape);

    let proto = vm.realm.string_proto;
    let fns: [NativeFn; 13] = [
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
    for (i, f) in fns.into_iter().enumerate() {
        let (name, _, attr) = HTML[i];
        vm.method(proto, name, if attr.is_empty() { 0 } else { 1 }, f);
    }
    // `trimLeft` and `trimRight` are the same function objects as `trimStart` and `trimEnd`.
    for (alias, name) in [("trimLeft", "trimStart"), ("trimRight", "trimEnd")] {
        let k = vm.key(name);
        if let Some(crate::ops::Prop::Data { value, .. }) = vm.get_own_prop(proto, k) {
            vm.data(proto, alias, value, WC);
        }
    }
}
