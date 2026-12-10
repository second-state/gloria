//! Atomics, and the events of an engine that come from other threads.
//!
//! An engine has one thread. A second engine on a second thread can hold the block of a SharedArrayBuffer
//! (see `shared.rs`). Each operation on an element is one critical section of the block. Thus it is atomic.
//!
//! `Atomics.wait` puts the thread to sleep on the `Signal` of the engine. `Atomics.waitAsync` records an `AsyncWait`.
//! `run_events` settles the promise of an `AsyncWait` after a notification or after its timeout.
//!
//! Known debt:
//! - The engine has no interface that lets a host start a second agent. Only the test host does this (see `agent.rs`).
//!   Without a second agent, a wait without a timeout can never end. It reports "not implemented".

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::agent;
pub use super::agent::install_test_agent;
use super::arg;
use super::arraybuffer::*;
use super::shared::{SharedBlock, Signal, Waiter};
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

/// The bytes of the element of `size` bytes at position `p`, as an integer without a sign.
fn bits_at(data: &[u8], p: usize, size: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes[..size].copy_from_slice(&data[p..p + size]);
    u64::from_le_bytes(bytes)
}

/// Read the element at position `p`. Replace it with the result of `f`, if there is one. The result is the old element.
/// The read and the write are one critical section of the buffer.
fn update_bits(vm: &mut Vm, d: &ViewData, p: usize, f: impl FnOnce(u64) -> Option<u64>) -> u64 {
    let size = d.ty.size();
    buf_mut(&mut vm.heap, d.buffer).with_bytes(|data| {
        let old = bits_at(data, p, size);
        if let Some(new) = f(old) {
            data[p..p + size].copy_from_slice(&new.to_le_bytes()[..size]);
        }
        old
    })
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
    let a = update_bits(vm, &d, p, |a| {
        Some(match op {
            Op::Add => a.wrapping_add(b),
            Op::And => a & b,
            Op::Exchange => b,
            Op::Or => a | b,
            Op::Sub => a.wrapping_sub(b),
            Op::Xor => a ^ b,
        })
    });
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
    let old = update_bits(vm, &d, p, |old| (old == expected).then_some(replacement));
    Ok(value_of(vm, &d, old))
}

fn atomics_load(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    let i = access(vm, len, arg(args, 1))?;
    let p = revalidate(vm, &d, i)?;
    let bits = update_bits(vm, &d, p, |_| None);
    Ok(value_of(vm, &d, bits))
}

fn atomics_store(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), false)?;
    check_mutable(vm, d.buffer)?;
    let i = access(vm, len, arg(args, 1))?;
    let (v, bits) = operand(vm, &d, arg(args, 2))?;
    let p = revalidate(vm, &d, i)?;
    update_bits(vm, &d, p, |_| Some(bits));
    Ok(v)
}

fn atomics_is_lock_free(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let n = vm.to_integer(arg(args, 0))?;
    Ok(Value::bool(n == 1.0 || n == 2.0 || n == 4.0 || n == 8.0))
}

fn atomics_notify(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (d, len) = validate_int(vm, arg(args, 0), true)?;
    let i = access(vm, len, arg(args, 1))?;
    let count = match arg(args, 2) {
        c if c.is_undefined() => u64::MAX,
        // The conversion to `u64` changes a negative number to 0 and infinity to the largest value.
        c => vm.to_integer(c)? as u64,
    };
    // Only an agent that has the block can wait on it. A buffer that is not shared has no block.
    let Some(block) = buf(&vm.heap, d.buffer).block.clone() else { return Ok(Value::ZERO) };
    Ok(Value::num(block.notify(d.offset + i * d.ty.size(), count) as f64))
}

/// A promise of `Atomics.waitAsync` that is not settled.
pub struct AsyncWait {
    promise: ObjId,
    block: Arc<SharedBlock>,
    waiter: Arc<Waiter>,
    /// `None` for a wait without a timeout.
    deadline: Option<Instant>,
}

/// The state of an engine for the events that do not come from its own JavaScript code.
#[derive(Default)]
pub struct Events {
    /// The thread of the engine sleeps on this signal. Other threads wake it.
    pub signal: Arc<Signal>,
    pub async_waits: Vec<AsyncWait>,
    /// The state of the test host. `None` if the test host is not installed.
    pub host: Option<Box<agent::TestHost>>,
}

impl Events {
    /// Add the values that the GC must keep.
    pub fn trace(&self, out: &mut Vec<Value>) {
        out.extend(self.async_waits.iter().map(|w| Value::obj(w.promise)));
        if let Some(h) = &self.host {
            h.trace(out);
        }
    }

    /// The time of the next event that has a time: the timeout of an async wait, or a timer of the test host.
    pub fn next_deadline(&self) -> Option<Instant> {
        let waits = self.async_waits.iter().filter_map(|w| w.deadline);
        waits.chain(self.host.as_ref().and_then(|h| h.next_timer())).min()
    }

    /// Is there an event that `run_events` can handle now?
    pub fn ready(&self) -> bool {
        self.async_waits.iter().any(|w| w.waiter.notified().is_some()) || self.next_deadline().is_some_and(|d| d <= Instant::now())
    }
}

/// The parameters of `Atomics.wait` and `Atomics.waitAsync` after validation and conversion.
struct WaitArgs {
    block: Arc<SharedBlock>,
    /// The position of the element in the block, and its size.
    p: usize,
    size: usize,
    expected: u64,
    /// The timeout in milliseconds. It is not negative. It can be infinity.
    timeout: f64,
}

fn wait_args(vm: &mut Vm, args: &[Value], name: &str) -> JsResult<WaitArgs> {
    let (d, len) = validate_int(vm, arg(args, 0), true)?;
    if !buf(&vm.heap, d.buffer).shared {
        return vm.type_err(&format!("{name} requires a shared typed array"));
    }
    let i = access(vm, len, arg(args, 1))?;
    let expected = if d.ty.is_bigint() {
        let b = vm.to_bigint(arg(args, 2))?;
        vm.big(b).to_u64_wrapping()
    } else {
        vm.to_int32(arg(args, 2))? as u32 as u64
    };
    let t = vm.to_number(arg(args, 3))?;
    let timeout = if t.is_nan() { f64::INFINITY } else { t.max(0.0) };
    let p = revalidate(vm, &d, i)?;
    let block = buf(&vm.heap, d.buffer).block.clone().expect("a SharedArrayBuffer has a block");
    Ok(WaitArgs { block, p, size: d.ty.size(), expected, timeout })
}

/// The time at which a wait of `ms` milliseconds ends. `None` if it never ends.
pub fn deadline_after(ms: f64) -> Option<Instant> {
    Instant::now().checked_add(Duration::try_from_secs_f64(ms / 1000.0).ok()?)
}

fn atomics_wait(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    // [[CanBlock]] is true for each agent of this engine. Thus there is no check.
    let a = wait_args(vm, args, "Atomics.wait")?;
    let signal = vm.events.signal.clone();
    let Some(waiter) = a.block.add_waiter(a.p, &signal, |data| bits_at(data, a.p, a.size) == a.expected) else {
        return Ok(vm.str("not-equal"));
    };
    let woken = agent::sleep_until(vm, deadline_after(a.timeout), "Atomics.wait", || waiter.notified().is_some());
    // A notification can come between the timeout and this call. Then the removal fails, and the result is "ok".
    let timed_out = a.block.remove_waiter(&waiter);
    woken?;
    Ok(vm.str(if timed_out { "timed-out" } else { "ok" }))
}

fn atomics_wait_async(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let a = wait_args(vm, args, "Atomics.waitAsync")?;
    let result = vm.new_object();
    let set = |vm: &mut Vm, is_async: bool, value: Value| {
        vm.data(result, "async", Value::bool(is_async), WEC);
        vm.data(result, "value", value, WEC);
        Ok(Value::obj(result))
    };
    let signal = vm.events.signal.clone();
    let Some(waiter) = a.block.add_waiter(a.p, &signal, |data| bits_at(data, a.p, a.size) == a.expected) else {
        let v = vm.str("not-equal");
        return set(vm, false, v);
    };
    if a.timeout == 0.0 {
        // A second agent can send a notification before the removal. Then the removal fails, and the result is "ok".
        let v = vm.str(if a.block.remove_waiter(&waiter) { "timed-out" } else { "ok" });
        return set(vm, false, v);
    }
    let promise = super::promise::new_promise(vm);
    vm.events.async_waits.push(AsyncWait { promise, block: a.block, waiter, deadline: deadline_after(a.timeout) });
    set(vm, true, Value::obj(promise))
}

/// Settle the promise of one async wait that has a notification or that is past its timeout.
/// The result is false if there is no such wait.
fn settle_async_wait(vm: &mut Vm) -> bool {
    let waits = &mut vm.events.async_waits;
    // The waits with a notification come first, in the sequence of the notifications.
    let by_seq = waits.iter().enumerate().filter_map(|(i, w)| Some((w.waiter.notified()?, i))).min();
    let (i, mut text) = match by_seq {
        Some((_, i)) => (i, "ok"),
        None => {
            let now = Instant::now();
            let due = waits.iter().enumerate().filter_map(|(i, w)| Some((w.deadline.filter(|d| *d <= now)?, i))).min();
            match due {
                Some((_, i)) => (i, "timed-out"),
                None => return false,
            }
        }
    };
    let w = waits.remove(i);
    if text == "timed-out" && !w.block.remove_waiter(&w.waiter) {
        text = "ok";
    }
    let v = vm.str(text);
    super::promise::settle(vm, w.promise, 1, v);
    true
}

/// Run the promise jobs. Then handle each event that is ready, and run the promise jobs after each event.
/// An event is an async wait that ends, or a timer of the test host. This function does not sleep.
pub fn run_events(vm: &mut Vm) -> JsResult<()> {
    loop {
        super::promise::run_jobs(vm)?;
        if !settle_async_wait(vm) && !agent::run_timer(vm)? {
            return Ok(());
        }
    }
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
