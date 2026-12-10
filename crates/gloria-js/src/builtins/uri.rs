//! The URI functions of the global object: `decodeURI`, `decodeURIComponent`, `encodeURI`, and `encodeURIComponent`.

use super::arg;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

/// The characters that `encodeURI` keeps and `decodeURI` does not decode, in addition to the unreserved characters.
const RESERVED: &[u8] = b";/?:@&=+$,#";

fn is_unreserved(c: u16) -> bool {
    c < 128 && ((c as u8).is_ascii_alphanumeric() || b"-_.!~*'()".contains(&(c as u8)))
}

fn hex_octet(s: &[u16], at: usize) -> Option<u8> {
    let digit = |c: u16| char::from_u32(c as u32).and_then(|c| c.to_digit(16));
    Some((digit(*s.get(at)?)? * 16 + digit(*s.get(at + 1)?)?) as u8)
}

/// The abstract operation Encode. `extra` has the characters that stay as they are.
fn encode(vm: &mut Vm, v: Value, extra: &[u8]) -> JsResult<Value> {
    let s = vm.to_u16(v)?;
    vm.tick((s.len() / 16) as u64)?;
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut k = 0;
    while k < s.len() {
        let c = s[k];
        k += 1;
        if is_unreserved(c) || (c < 128 && extra.contains(&(c as u8))) {
            out.push(c);
            continue;
        }
        let cp = match c {
            0xD800..=0xDBFF => match s.get(k) {
                Some(&low @ 0xDC00..=0xDFFF) => {
                    k += 1;
                    0x10000 + (((c as u32) - 0xD800) << 10) + (low as u32 - 0xDC00)
                }
                _ => return vm.throw(ErrorType::Uri, "URI malformed"),
            },
            0xDC00..=0xDFFF => return vm.throw(ErrorType::Uri, "URI malformed"),
            _ => c as u32,
        };
        // A code point that is not a surrogate is always a `char`.
        let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
        let mut buf = [0u8; 4];
        for b in ch.encode_utf8(&mut buf).bytes() {
            out.extend(format!("%{b:02X}").encode_utf16());
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

/// The abstract operation Decode. An escape sequence for a character in `preserve` stays as it is.
fn decode(vm: &mut Vm, v: Value, preserve: &[u8]) -> JsResult<Value> {
    let s = vm.to_u16(v)?;
    vm.tick((s.len() / 16) as u64)?;
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut k = 0;
    while k < s.len() {
        if s[k] != b'%' as u16 {
            out.push(s[k]);
            k += 1;
            continue;
        }
        let start = k;
        let Some(first) = hex_octet(&s, k + 1) else { return vm.throw(ErrorType::Uri, "URI malformed") };
        k += 3;
        let n = first.leading_ones() as usize;
        if n == 0 {
            if preserve.contains(&first) {
                out.extend_from_slice(&s[start..k]);
            } else {
                out.push(first as u16);
            }
            continue;
        }
        if n == 1 || n > 4 {
            return vm.throw(ErrorType::Uri, "URI malformed");
        }
        let mut octets = vec![first];
        for _ in 1..n {
            match (s.get(k), hex_octet(&s, k + 1)) {
                (Some(&c), Some(b)) if c == b'%' as u16 => octets.push(b),
                _ => return vm.throw(ErrorType::Uri, "URI malformed"),
            }
            k += 3;
        }
        // The standard library rejects an encoding that is too long, a surrogate, and a value above U+10FFFF.
        match std::str::from_utf8(&octets) {
            Ok(text) => out.extend(text.encode_utf16()),
            Err(_) => return vm.throw(ErrorType::Uri, "URI malformed"),
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn decode_uri(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    decode(vm, arg(args, 0), RESERVED)
}

fn decode_uri_component(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    decode(vm, arg(args, 0), b"")
}

fn encode_uri(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    encode(vm, arg(args, 0), RESERVED)
}

fn encode_uri_component(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    encode(vm, arg(args, 0), b"")
}

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    vm.method(g, "decodeURI", 1, decode_uri);
    vm.method(g, "decodeURIComponent", 1, decode_uri_component);
    vm.method(g, "encodeURI", 1, encode_uri);
    vm.method(g, "encodeURIComponent", 1, encode_uri_component);
}
