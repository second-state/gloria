//! Atomics. The engine has one thread. Thus each operation is a plain read and write.
//!
//! Known debt:
//! - `Atomics.wait` cannot block. It returns "not-equal" or "timed-out" immediately. A wait without a timeout reports "not implemented".
//! - `Atomics.waitAsync` reports "not implemented".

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

/// The bytes of the element at position `p`, as an integer without a sign.
fn load_bits(vm: &Vm, d: &ViewData, p: usize) -> u64 {
    let mut bytes = [0u8; 8];
    let size = d.ty.size();
    bytes[..size].copy_from_slice(&buf(&vm.heap, d.buffer).data[p..p + size]);
    u64::from_le_bytes(bytes)
}

fn store_bits(vm: &mut Vm, d: &ViewData, p: usize, bits: u64) {
    let size = d.ty.size();
    buf_mut(&mut vm.heap, d.buffer).data[p..p + size].copy_from_slice(&bits.to_le_bytes()[..size]);
}

/// The value of an element from its bytes.
fn value_of(vm: &mut Vm, d: &ViewData, bits: u64) -> Value {
    from_raw(&mut vm.heap, d.ty, &bits.to_le_bytes())
}

/// Convert an operand: ToBigInt for a BigInt array, ToIntegerOrInfinity for the other arrays.
/// The result has the converted value and the bytes that go into the element.
fn operand(vm: &mut Vm, d: &ViewData, v: Value) -> JsResult<(Value, u64)> {
    if d.ty.is_bigint() {
        let b = vm.to_bigint(v)?;
        return Ok((b, vm.big(b).to_u64_wrapping()));
    }
    let n = vm.to_integer(v)?;
    let mask = u64::MAX >> (64 - 8 * d.ty.size());
    Ok((Value::num(n), u64::from_le_bytes(encode(d.ty, n)) & mask))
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

/// AtomicReadModifyWrite. The arithmetic is on the bytes. It wraps, thus the sign of the element type has no effect.
fn modify(vm: &mut Vm, args: &[Value], op: Op) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    check_mutable(vm, d.buffer)?;
    let i = access(vm, len, arg(args, 1))?;
    let (_, b) = operand(vm, &d, arg(args, 2))?;
    let p = revalidate(vm, &d, i)?;
    let a = load_bits(vm, &d, p);
    let new = match op {
        Op::Add => a.wrapping_add(b),
        Op::And => a & b,
        Op::Exchange => b,
        Op::Or => a | b,
        Op::Sub => a.wrapping_sub(b),
        Op::Xor => a ^ b,
    };
    store_bits(vm, &d, p, new);
    Ok(value_of(vm, &d, a))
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
    check_mutable(vm, d.buffer)?;
    let i = access(vm, len, arg(args, 1))?;
    let (_, expected) = operand(vm, &d, arg(args, 2))?;
    let (_, replacement) = operand(vm, &d, arg(args, 3))?;
    let p = revalidate(vm, &d, i)?;
    let old = load_bits(vm, &d, p);
    if old == expected {
        store_bits(vm, &d, p, replacement);
    }
    Ok(value_of(vm, &d, old))
}

fn atomics_load(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let p = revalidate(vm, &d, i)?;
    let bits = load_bits(vm, &d, p);
    Ok(value_of(vm, &d, bits))
}

fn atomics_store(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    check_mutable(vm, d.buffer)?;
    let i = access(vm, len, arg(args, 1))?;
    let (v, bits) = operand(vm, &d, arg(args, 2))?;
    let p = revalidate(vm, &d, i)?;
    store_bits(vm, &d, p, bits);
    Ok(v)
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
    let v = if d.ty.is_bigint() {
        let b = vm.to_bigint(arg(args, 2))?;
        vm.big(b).to_u64_wrapping()
    } else {
        vm.to_int32(arg(args, 2))? as u32 as u64
    };
    let t = vm.to_number(arg(args, 3))?;
    let p = revalidate(vm, &d, i)?;
    if load_bits(vm, &d, p) != v {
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
