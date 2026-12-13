//! The conversion operations: the conversions of Web IDL for the bindings that are JavaScript
//! (docs/browser-design.md, section 9, "The bindings are trusted code", "The conversions of a value of a script").
//!
//! The bindings are trusted code: they see each guarded object as it was before the first script. A conversion
//! of a value that a script gave must see the objects of the script as the script sees them: ToString calls the
//! `toString` that the script put on `Object.prototype`, and a dictionary member that a script put on
//! `Object.prototype` has a value. Each operation here runs in the view of the scripts (`Vm::in_script_view`).
//!
//! The result of each operation is a primitive value, a value that the object of the script gave (a member, an
//! element of a sequence), or a new array that Rust made. A method of a callback interface never goes back to the
//! bindings: `callOperation` reads it and calls it. Thus the bindings never call a function of a script in the
//! place of a function of the start.

use super::{arg, R};
use gloria_js::heap::{ENUMERABLE, WEC};
use gloria_js::{ObjId, PropKey, Value, Vm};

/// ToString (Web IDL `DOMString`).
fn to_str(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if v.is_string() {
        return Ok(v);
    }
    vm.in_script_view(|vm| vm.to_str(v))
}

/// ToNumber (the first step of the Web IDL number types).
fn to_num(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if v.is_number() {
        return Ok(v);
    }
    vm.in_script_view(|vm| vm.to_number(v)).map(Value::num)
}

/// `member(dictionary, name)`: the value of a member of a dictionary, or of a property of an object of a script
/// that a standard reads (the `Symbol.iterator` method of an iterable). `undefined` and `null` are an empty
/// dictionary. A value that is not an object is a TypeError.
fn member(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if v.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    let Some(o) = v.as_obj() else { return vm.type_err("The value is not a dictionary") };
    // The name is a string or a symbol of the bindings.
    let key = vm.to_key(arg(args, 1))?;
    vm.in_script_view(|vm| vm.get(o, key, v))
}

/// `callOperation(object, name, ...args)`: call a user object's operation (Web IDL). A function is the
/// operation itself, with `undefined` as `this`. For another object, the operation is its member `name`, and the
/// object is `this`.
fn call_operation(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let o = arg(args, 0);
    let rest = args.get(2..).unwrap_or(&[]);
    if vm.is_callable(o) {
        return vm.in_script_view(|vm| vm.call(o, Value::UNDEFINED, rest));
    }
    let Some(obj) = o.as_obj() else { return vm.type_err("The callback is not an object") };
    let name = vm.to_rust_string(arg(args, 1))?;
    let key = vm.key(&name);
    vm.in_script_view(|vm| {
        let f = vm.get(obj, key, o)?;
        if !vm.is_callable(f) {
            return vm.type_err(&format!("The callback has no function {name}"));
        }
        vm.call(f, o, rest)
    })
}

/// The conversion of each element of a sequence or of each value of a record. Web IDL converts each one
/// when it gets it, before the next step of the iterator.
#[derive(Clone, Copy)]
enum Item {
    /// `any`: no conversion.
    Any,
    /// `DOMString`: ToString.
    Str,
    /// `sequence<DOMString>`.
    Strs,
    /// A function of the bindings that converts one value (an interface type, a union). It runs in its own mode,
    /// as each function that an operation calls. The bindings never give a function of a script here.
    Call(Value),
}

fn item_kind(vm: &mut Vm, v: Value) -> Result<Item, Value> {
    if v.is_undefined() {
        return Ok(Item::Any);
    }
    if vm.is_callable(v) {
        return Ok(Item::Call(v));
    }
    match vm.to_rust_string(v)?.as_str() {
        "string" => Ok(Item::Str),
        "strings" => Ok(Item::Strs),
        _ => vm.type_err("not a kind of item"),
    }
}

fn convert_item(vm: &mut Vm, x: Value, kind: Item) -> R {
    match kind {
        Item::Any => Ok(x),
        Item::Str => vm.to_str(x),
        Item::Strs => match x.as_obj() {
            Some(o) => match collect(vm, x, o, Item::Str)? {
                Some(list) => Ok(Value::obj(list)),
                None => vm.type_err("The value is not a sequence"),
            },
            None => vm.type_err("The value is not a sequence"),
        },
        Item::Call(f) => vm.call(f, Value::UNDEFINED, &[x]),
    }
}

/// The values of the iterable object `o`, converted, in a new array. `None` if `o` has no iterator method.
/// The caller runs it in the view of the scripts.
fn collect(vm: &mut Vm, v: Value, o: ObjId, kind: Item) -> Result<Option<ObjId>, Value> {
    vm.check_stack()?;
    let method = vm.get(o, PropKey::Symbol(vm.realm.sym_iterator), v)?;
    if method.is_nullish() {
        return Ok(None);
    }
    if !vm.is_callable(method) {
        return vm.type_err("The Symbol.iterator member is not a function");
    }
    let it = vm.call(method, v, &[])?;
    let Some(ito) = it.as_obj() else { return vm.type_err("Result of the Symbol.iterator method is not an object") };
    let next = vm.get(ito, PropKey::Atom(vm.names.next), it)?;
    let out = vm.new_array(Vec::new());
    let mut k = 0.0;
    loop {
        vm.tick(4)?;
        let Some(x) = vm.iter_step(it, next)? else { break };
        let step = convert_item(vm, x, kind).and_then(|x| {
            let key = vm.key_from_f64(k);
            vm.define_data(out, key, x, WEC)
        });
        if let Err(e) = step {
            if vm.fatal.is_none() {
                let _ = vm.iter_close(it);
            }
            return Err(e);
        }
        k += 1.0;
    }
    Ok(Some(out))
}

/// `sequence(value, kind)`: the values of an iterable object (a Web IDL sequence), in a new array. `kind` is
/// `undefined` (no conversion), `'string'` (ToString of each value), `'strings'` (each value is a sequence of
/// strings), or a function of the bindings that converts each value. The result is `null` if the object has no
/// `Symbol.iterator` method: a union type then tries a record. A value that is not an object is a TypeError.
fn sequence(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let Some(o) = v.as_obj() else { return vm.type_err("The value is not a sequence") };
    let kind = item_kind(vm, arg(args, 1))?;
    vm.in_script_view(|vm| Ok(collect(vm, v, o, kind)?.map_or(Value::NULL, Value::obj)))
}

/// `record(value, kind)`: the entries of a Web IDL record, as a new array of `[key, value]` arrays: each own
/// enumerable property, in the order of the keys. `kind` converts the values, as for `sequence`. A value that is
/// not an object, and an enumerable symbol key, are a TypeError.
fn record(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let Some(o) = v.as_obj() else { return vm.type_err("The value is not a record") };
    let kind = item_kind(vm, arg(args, 1))?;
    vm.in_script_view(|vm| {
        let out = vm.new_array(Vec::new());
        let mut k = 0.0;
        for key in vm.own_property_keys(o)? {
            vm.tick(4)?;
            let Some(p) = vm.get_own_property(o, key)? else { continue };
            if p.flags() & ENUMERABLE == 0 {
                continue;
            }
            // The key converts to a string: ToString of a symbol is a TypeError.
            if matches!(key, PropKey::Symbol(_)) {
                return vm.type_err("A key of a record cannot be a symbol");
            }
            let value = vm.get(o, key, v)?;
            let value = convert_item(vm, value, kind)?;
            let name = vm.heap.key_to_value(key);
            let name = vm.to_str(name)?;
            let entry = vm.new_array(vec![name, value]);
            let at = vm.key_from_f64(k);
            vm.define_data(out, at, Value::obj(entry), WEC)?;
            k += 1.0;
        }
        Ok(Value::obj(out))
    })
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("toStr", 1, to_str), ("toNum", 1, to_num), ("member", 2, member), ("callOperation", 2, call_operation), ("sequence", 1, sequence), ("record", 1, record)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
