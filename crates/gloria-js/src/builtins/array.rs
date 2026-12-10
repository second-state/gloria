//! Array and the array iterator. The methods work on any array-like object, as the specification says.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

fn len_of(vm: &mut Vm, o: ObjId) -> JsResult<f64> {
    if let ObjectKind::Array(a) = &vm.heap.obj(o).kind {
        return Ok(a.length as f64);
    }
    let l = vm.get(o, PropKey::Atom(vm.names.length), Value::obj(o))?;
    vm.to_length(l)
}

fn get_i(vm: &mut Vm, o: ObjId, i: f64) -> JsResult<Value> {
    let k = vm.key_from_f64(i);
    vm.get(o, k, Value::obj(o))
}

fn has_i(vm: &mut Vm, o: ObjId, i: f64) -> JsResult<bool> {
    let k = vm.key_from_f64(i);
    vm.has_property(o, k)
}

fn set_i(vm: &mut Vm, o: ObjId, i: f64, v: Value) -> JsResult<()> {
    let k = vm.key_from_f64(i);
    vm.put(Value::obj(o), k, v, true)
}

fn del_i(vm: &mut Vm, o: ObjId, i: f64) -> JsResult<()> {
    let k = vm.key_from_f64(i);
    vm.delete_v(Value::obj(o), k, true)?;
    Ok(())
}

fn set_len(vm: &mut Vm, o: ObjId, n: f64) -> JsResult<()> {
    vm.put(Value::obj(o), PropKey::Atom(vm.names.length), Value::num(n), true)
}

/// Relative index: a negative number counts from the end. The result is then clamped between 0 and `len`.
fn rel_index(vm: &mut Vm, v: Value, len: f64, default: f64) -> JsResult<f64> {
    if v.is_undefined() {
        return Ok(default);
    }
    let r = vm.to_integer(v)?;
    Ok(if r < 0.0 { (len + r).max(0.0) } else { r.min(len) })
}

fn callback(vm: &mut Vm, v: Value) -> JsResult<Value> {
    if !vm.is_callable(v) {
        let what = vm.describe(v);
        return vm.type_err(&format!("{what} is not a function"));
    }
    Ok(v)
}

/// ArrayCreate with the default prototype. A length above 2^32 - 1 throws a RangeError.
fn array_create(vm: &mut Vm, len: f64) -> JsResult<ObjId> {
    if len > 4294967295.0 {
        return vm.range_err("Invalid array length");
    }
    let a = vm.new_array(Vec::new());
    if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(a).kind {
        d.length = len as u32;
    }
    Ok(a)
}

/// ArraySpeciesCreate. The result is a plain array when `original` is not an array or has no species constructor.
fn species_create(vm: &mut Vm, original: ObjId, len: f64) -> JsResult<ObjId> {
    if !is_array(vm, Value::obj(original))? {
        return array_create(vm, len);
    }
    let mut c = vm.get(original, PropKey::Atom(vm.names.constructor), Value::obj(original))?;
    if let Some(co) = c.as_obj() {
        c = vm.get(co, PropKey::Symbol(vm.realm.sym_species), c)?;
        if c.is_null() {
            c = Value::UNDEFINED;
        }
    }
    if c.is_undefined() {
        return array_create(vm, len);
    }
    if !vm.is_constructor(c) {
        return vm.type_err("object.constructor[Symbol.species] is not a constructor");
    }
    let new = vm.construct(c, &[Value::num(len)], c)?;
    match new.as_obj() {
        Some(o) => Ok(o),
        None => vm.type_err("The species constructor did not return an object"),
    }
}

fn species_get(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

fn array_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let a = vm.create_from_ctor(nt, vm.realm.array_proto, ObjectKind::Array(ArrayData { elems: Vec::new(), length: 0, length_writable: true }))?;
    if args.len() == 1 {
        if let Some(n) = args[0].as_num() {
            let len = crate::numconv::to_uint32(n);
            if len as f64 != n {
                return vm.range_err("Invalid array length");
            }
            if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(a).kind {
                d.length = len;
            }
            return Ok(Value::obj(a));
        }
    }
    if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(a).kind {
        d.elems = args.to_vec();
        d.length = args.len() as u32;
    }
    Ok(Value::obj(a))
}

fn array_is_array(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(is_array(vm, arg(args, 0))?))
}

pub fn is_array(vm: &mut Vm, v: Value) -> JsResult<bool> {
    if v.as_obj().is_some_and(|o| vm.is_proxy(o)) { return super::proxy::is_array(vm, v.as_obj().unwrap()); }
    Ok(matches!(v.as_obj().map(|o| &vm.heap.obj(o).kind), Some(ObjectKind::Array(_))))
}

fn array_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::obj(vm.new_array(args.to_vec())))
}

fn array_from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (items, mapfn, this_arg) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !mapfn.is_undefined() {
        callback(vm, mapfn)?;
    }
    let out = vm.new_array(Vec::new());
    let push = |vm: &mut Vm, v: Value, i: f64| -> JsResult<()> {
        let v = if mapfn.is_undefined() { v } else { vm.call(mapfn, this_arg, &[v, Value::num(i)])? };
        if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(out).kind {
            d.elems.push(v);
            d.length = d.elems.len() as u32;
        }
        Ok(())
    };
    let method = if items.is_nullish() { Value::UNDEFINED } else { vm.get_v(items, PropKey::Symbol(vm.realm.sym_iterator))? };
    if !method.is_nullish() {
        let mut i = 0.0;
        vm.iterate(items, &mut |vm, v| {
            push(vm, v, i)?;
            i += 1.0;
            Ok(())
        })?;
    } else {
        let o = vm.to_object(items)?;
        let len = len_of(vm, o)?;
        let mut i = 0.0;
        while i < len {
            vm.tick(4)?;
            let v = get_i(vm, o, i)?;
            push(vm, v, i)?;
            i += 1.0;
        }
    }
    Ok(Value::obj(out))
}

fn array_push(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    // Fast path: a contiguous, writable array.
    if let ObjectKind::Array(a) = &mut vm.heap.obj_mut(o).kind {
        if a.length_writable && a.elems.len() == a.length as usize && a.elems.len() + args.len() < u32::MAX as usize {
            a.elems.extend_from_slice(args);
            a.length = a.elems.len() as u32;
            return Ok(Value::num(a.length as f64));
        }
    }
    let len = len_of(vm, o)?;
    if len + args.len() as f64 > 9007199254740991.0 {
        return vm.type_err("Pushing elements past 2^53-1");
    }
    for (i, a) in args.iter().enumerate() {
        set_i(vm, o, len + i as f64, *a)?;
    }
    let n = len + args.len() as f64;
    set_len(vm, o, n)?;
    Ok(Value::num(n))
}

fn array_pop(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    if len == 0.0 {
        set_len(vm, o, 0.0)?;
        return Ok(Value::UNDEFINED);
    }
    let v = get_i(vm, o, len - 1.0)?;
    del_i(vm, o, len - 1.0)?;
    set_len(vm, o, len - 1.0)?;
    Ok(v)
}

fn array_shift(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    if len == 0.0 {
        set_len(vm, o, 0.0)?;
        return Ok(Value::UNDEFINED);
    }
    let first = get_i(vm, o, 0.0)?;
    let mut k = 1.0;
    while k < len {
        vm.tick(4)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            set_i(vm, o, k - 1.0, v)?;
        } else {
            del_i(vm, o, k - 1.0)?;
        }
        k += 1.0;
    }
    del_i(vm, o, len - 1.0)?;
    set_len(vm, o, len - 1.0)?;
    Ok(first)
}

fn array_unshift(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let n = args.len() as f64;
    if n > 0.0 {
        if len + n > 9007199254740991.0 {
            return vm.type_err("Unshifting elements past 2^53-1");
        }
        let mut k = len;
        while k > 0.0 {
            vm.tick(4)?;
            if has_i(vm, o, k - 1.0)? {
                let v = get_i(vm, o, k - 1.0)?;
                set_i(vm, o, k + n - 1.0, v)?;
            } else {
                del_i(vm, o, k + n - 1.0)?;
            }
            k -= 1.0;
        }
        for (i, a) in args.iter().enumerate() {
            set_i(vm, o, i as f64, *a)?;
        }
    }
    set_len(vm, o, len + n)?;
    Ok(Value::num(len + n))
}

fn array_slice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let start = rel_index(vm, arg(args, 0), len, 0.0)?;
    let end = rel_index(vm, arg(args, 1), len, len)?;
    let out = species_create(vm, o, (end - start).max(0.0))?;
    let mut k = start;
    let mut n = 0.0;
    while k < end {
        vm.tick(4)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            let key = vm.key_from_f64(n);
            vm.define_data(out, key, v, WEC)?;
        }
        k += 1.0;
        n += 1.0;
    }
    set_len(vm, out, n)?;
    Ok(Value::obj(out))
}

fn array_splice(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let start = rel_index(vm, arg(args, 0), len, 0.0)?;
    let items = args.get(2..).unwrap_or(&[]);
    let del = if args.is_empty() {
        0.0
    } else if args.len() == 1 {
        len - start
    } else {
        vm.to_integer(args[1])?.clamp(0.0, len - start)
    };
    let n = items.len() as f64;
    if len + n - del > 9007199254740991.0 {
        return vm.type_err("Splice result too long");
    }
    let removed = species_create(vm, o, del)?;
    let mut k = 0.0;
    while k < del {
        vm.tick(4)?;
        if has_i(vm, o, start + k)? {
            let v = get_i(vm, o, start + k)?;
            let key = vm.key_from_f64(k);
            vm.define_data(removed, key, v, WEC)?;
        }
        k += 1.0;
    }
    set_len(vm, removed, del)?;
    if n < del {
        let mut k = start;
        while k < len - del {
            vm.tick(4)?;
            if has_i(vm, o, k + del)? {
                let v = get_i(vm, o, k + del)?;
                set_i(vm, o, k + n, v)?;
            } else {
                del_i(vm, o, k + n)?;
            }
            k += 1.0;
        }
        let mut k = len;
        while k > len - del + n {
            vm.tick(4)?;
            del_i(vm, o, k - 1.0)?;
            k -= 1.0;
        }
    } else if n > del {
        let mut k = len - del;
        while k > start {
            vm.tick(4)?;
            if has_i(vm, o, k + del - 1.0)? {
                let v = get_i(vm, o, k + del - 1.0)?;
                set_i(vm, o, k + n - 1.0, v)?;
            } else {
                del_i(vm, o, k + n - 1.0)?;
            }
            k -= 1.0;
        }
    }
    for (i, it) in items.iter().enumerate() {
        set_i(vm, o, start + i as f64, *it)?;
    }
    set_len(vm, o, len - del + n)?;
    Ok(Value::obj(removed))
}

fn array_concat(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let out = species_create(vm, o, 0.0)?;
    let mut n = 0.0;
    let mut items = vec![Value::obj(o)];
    items.extend_from_slice(args);
    for item in items {
        let spreadable = match item.as_obj() {
            Some(io) => {
                let s = vm.get(io, PropKey::Symbol(vm.realm.sym_is_concat_spreadable), item)?;
                if s.is_undefined() {
                    is_array(vm, item)?
                } else {
                    vm.to_boolean(s)
                }
            }
            None => false,
        };
        if spreadable {
            let io = item.as_obj().unwrap();
            let len = len_of(vm, io)?;
            if n + len > 9007199254740991.0 {
                return vm.type_err("Concat result too long");
            }
            let mut k = 0.0;
            while k < len {
                vm.tick(4)?;
                if has_i(vm, io, k)? {
                    let v = get_i(vm, io, k)?;
                    let key = vm.key_from_f64(n);
                    vm.define_data(out, key, v, WEC)?;
                }
                k += 1.0;
                n += 1.0;
            }
        } else {
            let key = vm.key_from_f64(n);
            vm.define_data(out, key, item, WEC)?;
            n += 1.0;
        }
    }
    set_len(vm, out, n)?;
    Ok(Value::obj(out))
}

fn array_join(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let sep: Vec<u16> = if arg(args, 0).is_undefined() { vec![b',' as u16] } else { vm.to_u16(arg(args, 0))?.to_vec() };
    let mut out: Vec<u16> = Vec::new();
    let mut k = 0.0;
    while k < len {
        vm.tick(4 + (sep.len() / 16) as u64)?;
        if k > 0.0 {
            out.extend_from_slice(&sep);
        }
        let v = get_i(vm, o, k)?;
        if !v.is_nullish() {
            out.extend_from_slice(&vm.to_u16(v)?);
        }
        if out.len() > (1 << 29) {
            return vm.range_err("Invalid string length");
        }
        k += 1.0;
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn array_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let k = vm.key("join");
    let j = vm.get(o, k, Value::obj(o))?;
    if vm.is_callable(j) {
        return vm.call(j, Value::obj(o), &[]);
    }
    let k = vm.key("toString");
    let f = vm.get(vm.realm.object_proto, k, Value::UNDEFINED)?;
    vm.call(f, Value::obj(o), &[])
}

fn array_reverse(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let mid = (len / 2.0).floor();
    let mut lower = 0.0;
    while lower != mid {
        vm.tick(4)?;
        let upper = len - lower - 1.0;
        let (le, ue) = (has_i(vm, o, lower)?, has_i(vm, o, upper)?);
        let lv = if le { get_i(vm, o, lower)? } else { Value::UNDEFINED };
        let uv = if ue { get_i(vm, o, upper)? } else { Value::UNDEFINED };
        match (le, ue) {
            (true, true) => {
                set_i(vm, o, lower, uv)?;
                set_i(vm, o, upper, lv)?;
            }
            (false, true) => {
                set_i(vm, o, lower, uv)?;
                del_i(vm, o, upper)?;
            }
            (true, false) => {
                del_i(vm, o, lower)?;
                set_i(vm, o, upper, lv)?;
            }
            (false, false) => {}
        }
        lower += 1.0;
    }
    Ok(Value::obj(o))
}

fn array_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    if len == 0.0 {
        return Ok(Value::int(-1));
    }
    let n = vm.to_integer(arg(args, 1))?;
    let mut k = if n >= 0.0 { n } else { (len + n).max(0.0) };
    while k < len {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            if vm.strict_equals(v, arg(args, 0)) {
                return Ok(Value::num(k));
            }
        }
        k += 1.0;
    }
    Ok(Value::int(-1))
}

fn array_last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    if len == 0.0 {
        return Ok(Value::int(-1));
    }
    let n = if args.len() > 1 { vm.to_integer(args[1])? } else { len - 1.0 };
    let mut k = if n >= 0.0 { n.min(len - 1.0) } else { len + n };
    while k >= 0.0 {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            if vm.strict_equals(v, arg(args, 0)) {
                return Ok(Value::num(k));
            }
        }
        k -= 1.0;
    }
    Ok(Value::int(-1))
}

fn array_includes(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    if len == 0.0 {
        return Ok(Value::FALSE);
    }
    let n = vm.to_integer(arg(args, 1))?;
    let mut k = if n >= 0.0 { n } else { (len + n).max(0.0) };
    while k < len {
        vm.tick(2)?;
        let v = get_i(vm, o, k)?;
        if vm.same_value_zero(v, arg(args, 0)) {
            return Ok(Value::TRUE);
        }
        k += 1.0;
    }
    Ok(Value::FALSE)
}

/// Shared by `forEach`, `map`, `filter`, `some`, and `every`.
#[derive(Clone, Copy, PartialEq)]
enum Each {
    ForEach,
    Map,
    Filter,
    Some,
    Every,
}

fn each(vm: &mut Vm, this: Value, args: &[Value], mode: Each) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    let out = match mode {
        Each::Map => {
            Some(species_create(vm, o, len)?)
        }
        Each::Filter => Some(species_create(vm, o, 0.0)?),
        _ => None,
    };
    let mut k = 0.0;
    let mut to = 0.0;
    while k < len {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            let r = vm.call(f, t, &[v, Value::num(k), Value::obj(o)])?;
            match mode {
                Each::ForEach => {}
                Each::Map => {
                    let key = vm.key_from_f64(k);
                    vm.define_data(out.unwrap(), key, r, WEC)?;
                }
                Each::Filter => {
                    if vm.to_boolean(r) {
                        let key = vm.key_from_f64(to);
                        vm.define_data(out.unwrap(), key, v, WEC)?;
                        to += 1.0;
                    }
                }
                Each::Some => {
                    if vm.to_boolean(r) {
                        return Ok(Value::TRUE);
                    }
                }
                Each::Every => {
                    if !vm.to_boolean(r) {
                        return Ok(Value::FALSE);
                    }
                }
            }
        }
        k += 1.0;
    }
    Ok(match mode {
        Each::ForEach => Value::UNDEFINED,
        Each::Map | Each::Filter => Value::obj(out.unwrap()),
        Each::Some => Value::FALSE,
        Each::Every => Value::TRUE,
    })
}

fn array_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::ForEach)
}
fn array_map(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Map)
}
fn array_filter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Filter)
}
fn array_some(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Some)
}
fn array_every(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    each(vm, this, args, Each::Every)
}

fn reduce(vm: &mut Vm, this: Value, args: &[Value], right: bool) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let step = if right { -1.0 } else { 1.0 };
    let mut k = if right { len - 1.0 } else { 0.0 };
    let in_range = |k: f64| k >= 0.0 && k < len;
    let mut acc = None;
    if args.len() > 1 {
        acc = Some(args[1]);
    } else {
        while in_range(k) {
            vm.tick(2)?;
            let present = has_i(vm, o, k)?;
            if present {
                acc = Some(get_i(vm, o, k)?);
            }
            k += step;
            if present {
                break;
            }
        }
    }
    let Some(mut acc) = acc else { return vm.type_err("Reduce of empty array with no initial value") };
    while in_range(k) {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            acc = vm.call(f, Value::UNDEFINED, &[acc, v, Value::num(k), Value::obj(o)])?;
        }
        k += step;
    }
    Ok(acc)
}

fn array_reduce(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    reduce(vm, this, args, false)
}
fn array_reduce_right(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    reduce(vm, this, args, true)
}

/// The four `find` methods: search from the front or from the back, and return the value or the index.
fn find(vm: &mut Vm, this: Value, args: &[Value], from_end: bool, want_index: bool) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let mut k = if from_end { len - 1.0 } else { 0.0 };
    while k >= 0.0 && k < len {
        vm.tick(2)?;
        let v = get_i(vm, o, k)?;
        let r = vm.call(f, arg(args, 1), &[v, Value::num(k), Value::obj(o)])?;
        if vm.to_boolean(r) {
            return Ok(if want_index { Value::num(k) } else { v });
        }
        k += if from_end { -1.0 } else { 1.0 };
    }
    Ok(if want_index { Value::int(-1) } else { Value::UNDEFINED })
}

fn array_find(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, false, false)
}
fn array_find_index(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, false, true)
}
fn array_find_last(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, true, false)
}
fn array_find_last_index(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    find(vm, this, args, true, true)
}

fn array_fill(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let mut k = rel_index(vm, arg(args, 1), len, 0.0)?;
    let end = rel_index(vm, arg(args, 2), len, len)?;
    while k < end {
        vm.tick(2)?;
        set_i(vm, o, k, arg(args, 0))?;
        k += 1.0;
    }
    Ok(Value::obj(o))
}

fn array_at(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let r = vm.to_integer(arg(args, 0))?;
    let k = if r >= 0.0 { r } else { len + r };
    if k < 0.0 || k >= len {
        return Ok(Value::UNDEFINED);
    }
    get_i(vm, o, k)
}

fn sort_compare(vm: &mut Vm, cmp: Value, a: Value, b: Value) -> JsResult<std::cmp::Ordering> {
    use std::cmp::Ordering::*;
    if a.is_undefined() || b.is_undefined() {
        return Ok(if a.is_undefined() && b.is_undefined() {
            Equal
        } else if a.is_undefined() {
            Greater
        } else {
            Less
        });
    }
    if !cmp.is_undefined() {
        let r = vm.call(cmp, Value::UNDEFINED, &[a, b])?;
        let n = vm.to_number(r)?;
        return Ok(if n < 0.0 {
            Less
        } else if n > 0.0 {
            Greater
        } else {
            Equal
        });
    }
    let (x, y) = (vm.to_u16(a)?, vm.to_u16(b)?);
    Ok(x[..].cmp(&y[..]))
}

/// Stable merge sort. The compare function can throw, so this code does not use the standard library sort.
fn merge_sort(vm: &mut Vm, cmp: Value, v: Vec<Value>) -> JsResult<Vec<Value>> {
    if v.len() <= 1 {
        return Ok(v);
    }
    vm.tick(v.len() as u64)?;
    let mid = v.len() / 2;
    let right = merge_sort(vm, cmp, v[mid..].to_vec())?;
    let left = merge_sort(vm, cmp, v[..mid].to_vec())?;
    let mut out = Vec::with_capacity(v.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if sort_compare(vm, cmp, right[j], left[i])? == std::cmp::Ordering::Less {
            out.push(right[j]);
            j += 1;
        } else {
            out.push(left[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&left[i..]);
    out.extend_from_slice(&right[j..]);
    Ok(out)
}

fn array_sort(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let cmp = arg(args, 0);
    if !cmp.is_undefined() && !vm.is_callable(cmp) {
        return vm.type_err("The comparison function must be either a function or undefined");
    }
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let mut items = Vec::new();
    let mut k = 0.0;
    while k < len {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            items.push(get_i(vm, o, k)?);
        }
        k += 1.0;
    }
    let sorted = merge_sort(vm, cmp, items)?;
    let n = sorted.len() as f64;
    for (i, v) in sorted.into_iter().enumerate() {
        set_i(vm, o, i as f64, v)?;
    }
    let mut k = n;
    while k < len {
        vm.tick(2)?;
        if has_i(vm, o, k)? {
            del_i(vm, o, k)?;
        }
        k += 1.0;
    }
    Ok(Value::obj(o))
}

fn flatten(vm: &mut Vm, out: ObjId, src: ObjId, len: f64, depth: f64, n: &mut f64) -> JsResult<()> {
    let mut k = 0.0;
    while k < len {
        vm.tick(2)?;
        if has_i(vm, src, k)? {
            let v = get_i(vm, src, k)?;
            if depth > 0.0 && is_array(vm, v)? {
                let inner = v.as_obj().unwrap();
                let inner_len = len_of(vm, inner)?;
                flatten(vm, out, inner, inner_len, depth - 1.0, n)?;
            } else {
                let key = vm.key_from_f64(*n);
                vm.define_data(out, key, v, WEC)?;
                *n += 1.0;
            }
        }
        k += 1.0;
    }
    Ok(())
}

fn array_flat(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let len = len_of(vm, o)?;
    let depth = if arg(args, 0).is_undefined() { 1.0 } else { vm.to_integer(arg(args, 0))? };
    let out = species_create(vm, o, 0.0)?;
    let mut n = 0.0;
    flatten(vm, out, o, len, depth, &mut n)?;
    Ok(Value::obj(out))
}

// ---- Iterators ----

fn make_array_iter(vm: &mut Vm, this: Value, kind: u8) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    let it = vm.heap.alloc_object(Value::obj(vm.realm.array_iter_proto), ObjectKind::ArrayIter { target: Value::obj(o), index: 0, kind });
    Ok(Value::obj(it))
}

fn array_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_array_iter(vm, this, 0)
}
fn array_values(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_array_iter(vm, this, 1)
}
fn array_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    make_array_iter(vm, this, 2)
}

/// Advance the array iterator by one step. `Ok(None)` means the iterator is finished.
pub fn array_iter_step(vm: &mut Vm, it: ObjId) -> JsResult<Option<Value>> {
    let (target, index, kind) = match &vm.heap.obj(it).kind {
        ObjectKind::ArrayIter { target, index, kind } => (*target, *index, *kind),
        _ => return vm.type_err("next method called on incompatible receiver"),
    };
    let Some(t) = target.as_obj() else { return Ok(None) };
    let len = match super::typedarray::iter_len(vm, t) {
        Some(r) => r?,
        None => len_of(vm, t)?,
    };
    if index as f64 >= len {
        if let ObjectKind::ArrayIter { target, .. } = &mut vm.heap.obj_mut(it).kind {
            *target = Value::UNDEFINED;
        }
        return Ok(None);
    }
    if let ObjectKind::ArrayIter { index, .. } = &mut vm.heap.obj_mut(it).kind {
        *index += 1;
    }
    let i = Value::num(index as f64);
    Ok(Some(match kind {
        0 => i,
        1 => vm.get(t, PropKey::Index(index), target)?,
        _ => {
            let v = vm.get(t, PropKey::Index(index), target)?;
            Value::obj(vm.new_array(vec![i, v]))
        }
    }))
}

fn array_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(it) = this.as_obj() else { return vm.type_err("next method called on incompatible receiver") };
    Ok(match array_iter_step(vm, it)? {
        Some(v) => vm.iter_result(v, false),
        None => vm.iter_result(Value::UNDEFINED, true),
    })
}

pub fn install(vm: &mut Vm) {
    let proto = vm.realm.array_proto;
    let c = vm.make_ctor("Array", 1, array_ctor, proto);
    vm.method(c, "isArray", 1, array_is_array);
    vm.method(c, "of", 0, array_of);
    vm.method(c, "from", 1, array_from);
    let f = Value::obj(vm.make_native("get [Symbol.species]", 0, species_get, false));
    vm.heap.add_prop(c, PropKey::Symbol(vm.realm.sym_species), CONFIGURABLE | ACCESSOR, f, Value::UNDEFINED);
    for (name, len, f) in [
        ("push", 1, array_push as NativeFn),
        ("pop", 0, array_pop),
        ("shift", 0, array_shift),
        ("unshift", 1, array_unshift),
        ("slice", 2, array_slice),
        ("splice", 2, array_splice),
        ("concat", 1, array_concat),
        ("join", 1, array_join),
        ("toString", 0, array_to_string),
        ("reverse", 0, array_reverse),
        ("indexOf", 1, array_index_of),
        ("lastIndexOf", 1, array_last_index_of),
        ("includes", 1, array_includes),
        ("forEach", 1, array_for_each),
        ("map", 1, array_map),
        ("filter", 1, array_filter),
        ("some", 1, array_some),
        ("every", 1, array_every),
        ("reduce", 1, array_reduce),
        ("reduceRight", 1, array_reduce_right),
        ("find", 1, array_find),
        ("findIndex", 1, array_find_index),
        ("findLast", 1, array_find_last),
        ("findLastIndex", 1, array_find_last_index),
        ("fill", 1, array_fill),
        ("at", 1, array_at),
        ("sort", 1, array_sort),
        ("flat", 0, array_flat),
        ("keys", 0, array_keys),
        ("entries", 0, array_entries),
    ] {
        vm.method(proto, name, len, f);
    }
    let values = vm.method(proto, "values", 0, array_values);
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_iterator), WC, values, Value::UNDEFINED);
    vm.realm.array_values = values;

    let ip = vm.realm.array_iter_proto;
    let next = vm.method(ip, "next", 0, array_iter_next);
    vm.realm.array_iter_next = next;
    let tag = vm.str("Array Iterator");
    vm.heap.add_prop(ip, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
}
