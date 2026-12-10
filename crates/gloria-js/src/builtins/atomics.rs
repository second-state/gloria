//! Atomics. The engine has one thread. Thus each operation is a plain read and write.
//!
//! Known debt:
//! - `Atomics.wait` cannot block. It returns "not-equal" or "timed-out" immediately. A wait without a timeout reports "not implemented".
//! - `Atomics.waitAsync` reports "not implemented".
//! - The engine has no BigInt. The constructors of the 64-bit integer arrays report "not implemented".

use super::arg;
use super::arraybuffer::*;
use super::typedarray::validate;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// ValidateIntegerTypedArray.
fn validate_int(vm: &mut Vm, v: Value, waitable: bool) -> JsResult<(ViewData, usize)> {
    let (_, d, len) = validate(vm, v)?;
    let ok = if waitable {
        matches!(d.ty, ElemType::Int32 | ElemType::BigInt64)
    } else {
        !matches!(d.ty, ElemType::Uint8C | ElemType::Float16 | ElemType::Float32 | ElemType::Float64)
    };
    if !ok {
        return vm.type_err("Atomics does not operate on this type of typed array");
    }
    Ok((d, len))
}

/// ValidateAtomicAccess. The result is the index of the element.
fn access(vm: &mut Vm, len: usize, index: Value) -> JsResult<usize> {
    let i = vm.to_index(index)?;
    if i >= len as f64 {
        return vm.range_err("Invalid atomic access index");
    }
    Ok(i as usize)
}

/// RevalidateAtomicAccess. The result is the position of the element in the buffer.
fn revalidate(vm: &mut Vm, d: &ViewData, i: usize) -> JsResult<usize> {
    match view_length(&vm.heap, d) {
        None => vm.type_err("The typed array is detached or out of bounds"),
        Some(len) if i >= len => vm.range_err("Invalid atomic access index"),
        Some(_) => Ok(d.offset + i * d.ty.size()),
    }
}

fn load_at(vm: &Vm, d: &ViewData, p: usize) -> f64 {
    decode(d.ty, &buf(&vm.heap, d.buffer).data[p..p + d.ty.size()])
}

fn store_at(vm: &mut Vm, d: &ViewData, p: usize, n: f64) {
    let size = d.ty.size();
    buf_mut(&mut vm.heap, d.buffer).data[p..p + size].copy_from_slice(&encode(d.ty, n)[..size]);
}

#[derive(Clone, Copy)]
enum Op {
    Add,
    And,
    Exchange,
    Or,
    Sub,
    Xor,
}

/// AtomicReadModifyWrite.
fn modify(vm: &mut Vm, args: &[Value], op: Op) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let v = vm.to_integer(arg(args, 2))?;
    let p = revalidate(vm, &d, i)?;
    let old = load_at(vm, &d, p);
    // The value after the conversion to the element type. Both operands are then small integers.
    let v = decode(d.ty, &encode(d.ty, v));
    let (a, b) = (old as i64, v as i64);
    let new = match op {
        Op::Add => a + b,
        Op::And => a & b,
        Op::Exchange => b,
        Op::Or => a | b,
        Op::Sub => a - b,
        Op::Xor => a ^ b,
    };
    store_at(vm, &d, p, new as f64);
    Ok(Value::num(old))
}

fn atomics_add(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::Add)
}
fn atomics_and(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::And)
}
fn atomics_exchange(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::Exchange)
}
fn atomics_or(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::Or)
}
fn atomics_sub(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::Sub)
}
fn atomics_xor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    modify(vm, args, Op::Xor)
}

fn atomics_compare_exchange(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let expected = vm.to_integer(arg(args, 2))?;
    let replacement = vm.to_integer(arg(args, 3))?;
    let p = revalidate(vm, &d, i)?;
    let old = load_at(vm, &d, p);
    if old == decode(d.ty, &encode(d.ty, expected)) {
        store_at(vm, &d, p, replacement);
    }
    Ok(Value::num(old))
}

fn atomics_load(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let p = revalidate(vm, &d, i)?;
    Ok(Value::num(load_at(vm, &d, p)))
}

fn atomics_store(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let v = vm.to_integer(arg(args, 2))?;
    let p = revalidate(vm, &d, i)?;
    store_at(vm, &d, p, v);
    Ok(Value::num(v))
}

fn atomics_is_lock_free(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let n = vm.to_integer(arg(args, 0))?;
    Ok(Value::bool(n == 1.0 || n == 2.0 || n == 4.0 || n == 8.0))
}

fn atomics_notify(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (_, len) = validate_int(vm, arg(args, 0), true)?;
    access(vm, len, arg(args, 1))?;
    if !arg(args, 2).is_undefined() {
        vm.to_integer(arg(args, 2))?;
    }
    // No agent waits, because the engine has one thread.
    Ok(Value::ZERO)
}

fn atomics_wait(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), true)?;
    if !buf(&vm.heap, d.buffer).shared {
        return vm.type_err("Atomics.wait requires a shared typed array");
    }
    let i = access(vm, len, arg(args, 1))?;
    let v = vm.to_int32(arg(args, 2))?;
    let t = vm.to_number(arg(args, 3))?;
    let p = revalidate(vm, &d, i)?;
    if load_at(vm, &d, p) != v as f64 {
        return Ok(vm.str("not-equal"));
    }
    if t.is_nan() || t == f64::INFINITY {
        return vm.unsupported("Atomics.wait without a timeout");
    }
    // No agent can send a notification. Thus the wait always ends with a timeout.
    Ok(vm.str("timed-out"))
}

fn atomics_wait_async(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.unsupported("Atomics.waitAsync")
}

fn atomics_pause(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let n = arg(args, 0);
    if !n.is_undefined() && !n.as_num().is_some_and(|n| n.is_finite() && n.trunc() == n) {
        return vm.type_err("The argument of Atomics.pause must be an integral number");
    }
    Ok(Value::UNDEFINED)
}

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let a = vm.new_object();
    for (name, len, f) in [
        ("add", 3, atomics_add as NativeFn),
        ("and", 3, atomics_and),
        ("compareExchange", 4, atomics_compare_exchange),
        ("exchange", 3, atomics_exchange),
        ("isLockFree", 1, atomics_is_lock_free),
        ("load", 2, atomics_load),
        ("notify", 3, atomics_notify),
        ("or", 3, atomics_or),
        ("pause", 0, atomics_pause),
        ("store", 3, atomics_store),
        ("sub", 3, atomics_sub),
        ("wait", 4, atomics_wait),
        ("waitAsync", 4, atomics_wait_async),
        ("xor", 3, atomics_xor),
    ] {
        vm.method(a, name, len, f);
    }
    let tag = vm.str("Atomics");
    vm.heap.add_prop(a, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.data(g, "Atomics", Value::obj(a), WC);
}

fn agent_stub(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.unsupported("$262.agent")
}

/// The functions of `$262.agent` for the test host. The engine has no agents. Each function reports "not implemented".
/// The harness file `atomicsHelper.js` reads these functions when it loads. Thus they must exist.
pub fn install_test_agent(vm: &mut Vm, agent: ObjId) {
    for (name, len) in [("start", 1), ("broadcast", 1), ("getReport", 0), ("sleep", 1), ("monotonicNow", 0)] {
        vm.method(agent, name, len, agent_stub);
    }
}
