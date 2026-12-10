//! Promise, the job queue, AggregateError, and the driver of async functions.
//!
//! An async function is a suspended frame, the same as a generator. `await` yields the value.
//! The driver resolves the value to a promise and resumes the frame from a promise job.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

type Cap = (Value, Value, Value);

pub enum Job {
    Reaction { reaction: PromiseReaction, arg: Value },
    Thenable { promise: Value, thenable: Value, then: Value },
}

impl Job {
    pub fn trace(&self, out: &mut Vec<Value>) {
        match self {
            Job::Reaction { reaction, arg } => {
                reaction.trace(out);
                out.push(*arg);
            }
            Job::Thenable { promise, thenable, then } => out.extend([*promise, *thenable, *then]),
        }
    }
}

// ---- Helpers ----

impl Vm {
    pub fn make_native_closure(&mut self, name: &str, length: u32, func: NativeFn, data: Vec<Value>) -> Value {
        let f = self.heap.alloc_object(Value::obj(self.realm.function_proto), ObjectKind::NativeClosure { func, data });
        self.heap.add_prop(f, PropKey::Atom(self.names.length), CONFIGURABLE, Value::int(length as i32), Value::UNDEFINED);
        let n = self.heap.str_from(name);
        self.heap.add_prop(f, PropKey::Atom(self.names.name), CONFIGURABLE, n, Value::UNDEFINED);
        Value::obj(f)
    }

    /// The captured values of the native closure that runs now. Call it before any other call.
    pub fn callee_data(&self) -> Vec<Value> {
        match self.callee.as_obj().map(|o| &self.heap.obj(o).kind) {
            Some(ObjectKind::NativeClosure { data, .. }) => data.clone(),
            _ => Vec::new(),
        }
    }

    pub fn species_constructor(&mut self, o: ObjId, default: Value) -> JsResult<Value> {
        let c = self.get(o, PropKey::Atom(self.names.constructor), Value::obj(o))?;
        if c.is_undefined() {
            return Ok(default);
        }
        let Some(co) = c.as_obj() else { return self.type_err("The constructor property is not an object") };
        let s = self.get(co, PropKey::Symbol(self.realm.sym_species), c)?;
        if s.is_nullish() {
            return Ok(default);
        }
        if self.is_constructor(s) {
            return Ok(s);
        }
        self.type_err("object.constructor[Symbol.species] is not a constructor")
    }

    fn invoke(&mut self, v: Value, name: &str, args: &[Value]) -> JsResult<Value> {
        let k = self.key(name);
        let f = self.get_v(v, k)?;
        self.call(f, v, args)
    }

    fn new_cell(&mut self, v: Value) -> Value {
        Value::cell(self.heap.alloc_cell(v))
    }
    fn cell_get(&self, c: Value) -> Value {
        self.heap.cell(c.as_cell().expect("not a cell"))
    }
    fn cell_set(&mut self, c: Value, v: Value) {
        self.heap.set_cell(c.as_cell().expect("not a cell"), v);
    }
}

fn promise_ctor_value(vm: &Vm) -> Value {
    Value::obj(vm.realm.intrinsics["Promise"])
}

fn is_promise(vm: &Vm, v: Value) -> Option<ObjId> {
    v.as_obj().filter(|o| matches!(vm.heap.obj(*o).kind, ObjectKind::Promise(_)))
}

fn pdata(vm: &mut Vm, p: ObjId) -> &mut PromiseData {
    match &mut vm.heap.obj_mut(p).kind {
        ObjectKind::Promise(d) => d,
        _ => unreachable!("not a promise"),
    }
}

fn new_promise_data() -> ObjectKind {
    ObjectKind::Promise(Box::new(PromiseData { state: 0, result: Value::UNDEFINED, fulfill: Vec::new(), reject: Vec::new(), handled: false }))
}

fn new_promise(vm: &mut Vm) -> ObjId {
    let proto = vm.realm.intrinsics["PromisePrototype"];
    vm.heap.alloc_object(Value::obj(proto), new_promise_data())
}

fn settle(vm: &mut Vm, p: ObjId, state: u8, value: Value) {
    let d = pdata(vm, p);
    if d.state != 0 {
        return;
    }
    d.state = state;
    d.result = value;
    let fulfill = std::mem::take(&mut d.fulfill);
    let reject = std::mem::take(&mut d.reject);
    for reaction in if state == 1 { fulfill } else { reject } {
        vm.jobs.push_back(Job::Reaction { reaction, arg: value });
    }
}

/// The body of a resolve function, after the "already resolved" check.
fn resolve_promise(vm: &mut Vm, p: ObjId, resolution: Value) -> JsResult<()> {
    if resolution == Value::obj(p) {
        let e = vm.make_error(crate::interp::ErrorType::Type, "A promise cannot be resolved with itself");
        settle(vm, p, 2, e);
        return Ok(());
    }
    let Some(ro) = resolution.as_obj() else {
        settle(vm, p, 1, resolution);
        return Ok(());
    };
    let k = vm.key("then");
    let then = match vm.get(ro, k, resolution) {
        Ok(t) => t,
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            settle(vm, p, 2, e);
            return Ok(());
        }
    };
    if !vm.is_callable(then) {
        settle(vm, p, 1, resolution);
        return Ok(());
    }
    vm.jobs.push_back(Job::Thenable { promise: Value::obj(p), thenable: resolution, then });
    Ok(())
}

fn resolve_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if (vm.cell_get(d[1]) == Value::TRUE) {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[1], Value::TRUE);
    resolve_promise(vm, d[0].as_obj().unwrap(), arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

fn reject_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if (vm.cell_get(d[1]) == Value::TRUE) {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[1], Value::TRUE);
    settle(vm, d[0].as_obj().unwrap(), 2, arg(args, 0));
    Ok(Value::UNDEFINED)
}

fn create_resolving_functions(vm: &mut Vm, p: ObjId) -> (Value, Value) {
    let flag = vm.new_cell(Value::FALSE);
    let res = vm.make_native_closure("", 1, resolve_fn, vec![Value::obj(p), flag]);
    let rej = vm.make_native_closure("", 1, reject_fn, vec![Value::obj(p), flag]);
    (res, rej)
}

fn cap_executor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if !vm.cell_get(d[0]).is_undefined() || !vm.cell_get(d[1]).is_undefined() {
        return vm.type_err("The promise capability executor was called before");
    }
    vm.cell_set(d[0], arg(args, 0));
    vm.cell_set(d[1], arg(args, 1));
    Ok(Value::UNDEFINED)
}

fn new_capability(vm: &mut Vm, c: Value) -> JsResult<Cap> {
    if c == promise_ctor_value(vm) {
        let p = new_promise(vm);
        let (res, rej) = create_resolving_functions(vm, p);
        return Ok((Value::obj(p), res, rej));
    }
    if !vm.is_constructor(c) {
        return vm.type_err("The promise constructor is not a constructor");
    }
    let (r, j) = (vm.new_cell(Value::UNDEFINED), vm.new_cell(Value::UNDEFINED));
    let executor = vm.make_native_closure("", 2, cap_executor, vec![r, j]);
    let p = vm.construct(c, &[executor], c)?;
    let (res, rej) = (vm.cell_get(r), vm.cell_get(j));
    if !vm.is_callable(res) || !vm.is_callable(rej) {
        return vm.type_err("The promise capability functions are not callable");
    }
    Ok((p, res, rej))
}

fn perform_then(vm: &mut Vm, p: ObjId, on_fulfilled: Value, on_rejected: Value, cap: Option<Cap>) {
    let f = if vm.is_callable(on_fulfilled) { on_fulfilled } else { Value::UNDEFINED };
    let r = if vm.is_callable(on_rejected) { on_rejected } else { Value::UNDEFINED };
    let fr = PromiseReaction { cap, is_reject: false, handler: f };
    let rr = PromiseReaction { cap, is_reject: true, handler: r };
    let d = pdata(vm, p);
    d.handled = true;
    match d.state {
        0 => {
            d.fulfill.push(fr);
            d.reject.push(rr);
        }
        1 => {
            let arg = d.result;
            vm.jobs.push_back(Job::Reaction { reaction: fr, arg });
        }
        _ => {
            let arg = d.result;
            vm.jobs.push_back(Job::Reaction { reaction: rr, arg });
        }
    }
}

fn promise_resolve(vm: &mut Vm, c: Value, x: Value) -> JsResult<Value> {
    if let Some(xo) = is_promise(vm, x) {
        let ctor = vm.get(xo, PropKey::Atom(vm.names.constructor), x)?;
        if vm.same_value(ctor, c) {
            return Ok(x);
        }
    }
    let cap = new_capability(vm, c)?;
    vm.call(cap.1, Value::UNDEFINED, &[x])?;
    Ok(cap.0)
}

// ---- Jobs ----

fn run_job(vm: &mut Vm, job: Job) -> JsResult<()> {
    match job {
        Job::Reaction { reaction, arg } => {
            let r = if reaction.handler.is_undefined() {
                if reaction.is_reject {
                    Err(arg)
                } else {
                    Ok(arg)
                }
            } else {
                vm.call(reaction.handler, Value::UNDEFINED, &[arg])
            };
            if vm.fatal.is_some() {
                return Err(Value::EMPTY);
            }
            if let Some((_, res, rej)) = reaction.cap {
                let _ = match r {
                    Ok(v) => vm.call(res, Value::UNDEFINED, &[v]),
                    Err(e) => vm.call(rej, Value::UNDEFINED, &[e]),
                };
            }
        }
        Job::Thenable { promise, thenable, then } => {
            let (res, rej) = create_resolving_functions(vm, promise.as_obj().unwrap());
            if let Err(e) = vm.call(then, thenable, &[res, rej]) {
                if vm.fatal.is_none() {
                    let _ = vm.call(rej, Value::UNDEFINED, &[e]);
                }
            }
        }
    }
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    Ok(())
}

/// Run promise jobs until the queue is empty.
pub fn run_jobs(vm: &mut Vm) -> JsResult<()> {
    while let Some(job) = vm.jobs.pop_front() {
        // A job holds values in Rust local variables. Thus the GC must not run during a job.
        vm.native_depth += 1;
        let r = run_job(vm, job);
        vm.native_depth -= 1;
        if r.is_err() {
            vm.jobs.clear();
            return r;
        }
        vm.maybe_gc();
    }
    Ok(())
}

// ---- Async functions ----

/// Start an async function. `gen` holds its suspended frame. Return the promise of the call.
pub fn async_start(vm: &mut Vm, gen: ObjId) -> JsResult<Value> {
    let p = new_promise(vm);
    async_step(vm, gen, p, 0, Value::UNDEFINED)?;
    Ok(Value::obj(p))
}

fn async_step(vm: &mut Vm, gen: ObjId, p: ObjId, mut mode: i32, mut val: Value) -> JsResult<()> {
    loop {
        match vm.gen_resume_raw(gen, mode, val) {
            Err(e) => {
                if vm.fatal.is_some() {
                    return Err(e);
                }
                settle(vm, p, 2, e);
                return Ok(());
            }
            Ok((v, true, _)) => return resolve_promise(vm, p, v),
            Ok((v, false, _)) => {
                let c = promise_ctor_value(vm);
                match promise_resolve(vm, c, v) {
                    Err(e) => {
                        if vm.fatal.is_some() {
                            return Err(e);
                        }
                        mode = 2;
                        val = e;
                    }
                    Ok(awaited) => {
                        let data = vec![Value::obj(gen), Value::obj(p)];
                        let on_f = vm.make_native_closure("", 1, async_fulfilled, data.clone());
                        let on_r = vm.make_native_closure("", 1, async_rejected, data);
                        perform_then(vm, awaited.as_obj().unwrap(), on_f, on_r, None);
                        return Ok(());
                    }
                }
            }
        }
    }
}

fn async_fulfilled(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    async_step(vm, d[0].as_obj().unwrap(), d[1].as_obj().unwrap(), 0, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

fn async_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    async_step(vm, d[0].as_obj().unwrap(), d[1].as_obj().unwrap(), 2, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

// ---- Promise: constructor and prototype ----

fn promise_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Promise constructor cannot be invoked without 'new'");
    }
    let executor = arg(args, 0);
    if !vm.is_callable(executor) {
        return vm.type_err("Promise resolver is not a function");
    }
    let proto = vm.realm.intrinsics["PromisePrototype"];
    let p = vm.create_from_ctor(nt, proto, new_promise_data())?;
    let (res, rej) = create_resolving_functions(vm, p);
    if let Err(e) = vm.call(executor, Value::UNDEFINED, &[res, rej]) {
        if vm.fatal.is_some() {
            return Err(e);
        }
        vm.call(rej, Value::UNDEFINED, &[e])?;
    }
    Ok(Value::obj(p))
}

fn promise_then(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(p) = is_promise(vm, this) else { return vm.type_err("Promise.prototype.then called on a value that is not a promise") };
    let default = promise_ctor_value(vm);
    let c = vm.species_constructor(p, default)?;
    let cap = new_capability(vm, c)?;
    perform_then(vm, p, arg(args, 0), arg(args, 1), Some(cap));
    Ok(cap.0)
}

fn promise_catch(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.invoke(this, "then", &[Value::UNDEFINED, arg(args, 0)])
}

fn value_thunk(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(vm.callee_data()[0])
}

fn thrower(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Err(vm.callee_data()[0])
}

fn then_finally(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    let result = vm.call(d[0], Value::UNDEFINED, &[])?;
    let p = promise_resolve(vm, d[1], result)?;
    let thunk = vm.make_native_closure("", 0, value_thunk, vec![arg(args, 0)]);
    vm.invoke(p, "then", &[thunk])
}

fn catch_finally(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    let result = vm.call(d[0], Value::UNDEFINED, &[])?;
    let p = promise_resolve(vm, d[1], result)?;
    let thunk = vm.make_native_closure("", 0, thrower, vec![arg(args, 0)]);
    vm.invoke(p, "then", &[thunk])
}

fn promise_finally(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("Promise.prototype.finally called on a value that is not an object") };
    let default = promise_ctor_value(vm);
    let c = vm.species_constructor(o, default)?;
    let on_finally = arg(args, 0);
    let (a, b) = if vm.is_callable(on_finally) {
        (vm.make_native_closure("", 1, then_finally, vec![on_finally, c]), vm.make_native_closure("", 1, catch_finally, vec![on_finally, c]))
    } else {
        (on_finally, on_finally)
    };
    vm.invoke(this, "then", &[a, b])
}

// ---- Promise: static functions ----

fn promise_static_resolve(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err("Promise.resolve called on a value that is not an object");
    }
    promise_resolve(vm, this, arg(args, 0))
}

fn promise_static_reject(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let cap = new_capability(vm, this)?;
    vm.call(cap.2, Value::UNDEFINED, &[arg(args, 0)])?;
    Ok(cap.0)
}

fn promise_with_resolvers(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let cap = new_capability(vm, this)?;
    let o = vm.new_object();
    let wec = WRITABLE | ENUMERABLE | CONFIGURABLE;
    vm.data(o, "promise", cap.0, wec);
    vm.data(o, "resolve", cap.1, wec);
    vm.data(o, "reject", cap.2, wec);
    Ok(Value::obj(o))
}

fn promise_try(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err("Promise.try called on a value that is not an object");
    }
    let cap = new_capability(vm, this)?;
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    match vm.call(arg(args, 0), Value::UNDEFINED, rest) {
        Ok(v) => vm.call(cap.1, Value::UNDEFINED, &[v])?,
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            vm.call(cap.2, Value::UNDEFINED, &[e])?
        }
    };
    Ok(cap.0)
}

fn species_getter(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

// ---- all, allSettled, any, race ----

#[derive(Clone, Copy, PartialEq)]
enum Comb {
    All,
    AllSettled,
    Any,
    Race,
}

fn arr_set(vm: &mut Vm, arr: Value, i: usize, v: Value) {
    if let ObjectKind::Array(a) = &mut vm.heap.obj_mut(arr.as_obj().unwrap()).kind {
        if a.elems.len() <= i {
            a.elems.resize(i + 1, Value::UNDEFINED);
            a.length = a.elems.len() as u32;
        }
        a.elems[i] = v;
    }
}

fn make_aggregate(vm: &mut Vm, errors: Value) -> Value {
    let proto = vm.realm.intrinsics["AggregateErrorPrototype"];
    let e = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Error);
    let m = vm.str("All promises were rejected");
    vm.heap.add_prop(e, PropKey::Atom(vm.names.message), WC, m, Value::UNDEFINED);
    vm.data(e, "errors", errors, WC);
    Value::obj(e)
}

/// Decrease the counter. When it is zero, settle the result promise.
fn comb_finish(vm: &mut Vm, kind: Comb, remaining: Value, values: Value, settle_fn: Value) -> JsResult<()> {
    let n = vm.cell_get(remaining).as_int().unwrap_or(0) - 1;
    vm.cell_set(remaining, Value::int(n));
    if n == 0 {
        let v = if kind == Comb::Any { make_aggregate(vm, values) } else { values };
        vm.call(settle_fn, Value::UNDEFINED, &[v])?;
    }
    Ok(())
}

/// The element function. Data: called, index, values, settle function, remaining, kind, is_reject.
fn comb_element(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if (vm.cell_get(d[0]) == Value::TRUE) {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[0], Value::TRUE);
    let x = arg(args, 0);
    let (kind, is_reject) = (d[5].as_int().unwrap(), (d[6] == Value::TRUE));
    let stored = if kind == 1 {
        let o = vm.new_object();
        let wec = WRITABLE | ENUMERABLE | CONFIGURABLE;
        let s = vm.str(if is_reject { "rejected" } else { "fulfilled" });
        vm.data(o, "status", s, wec);
        vm.data(o, if is_reject { "reason" } else { "value" }, x, wec);
        Value::obj(o)
    } else {
        x
    };
    arr_set(vm, d[2], d[1].as_int().unwrap() as usize, stored);
    let kind = [Comb::All, Comb::AllSettled, Comb::Any][kind as usize];
    comb_finish(vm, kind, d[4], d[2], d[3])?;
    Ok(Value::UNDEFINED)
}

fn comb_body(vm: &mut Vm, c: Value, cap: Cap, iterable: Value, kind: Comb) -> JsResult<Value> {
    let k = vm.key("resolve");
    let promise_resolve_fn = vm.get_v(c, k)?;
    if !vm.is_callable(promise_resolve_fn) {
        return vm.type_err("Promise resolve is not a function");
    }
    let (it, next) = vm.get_iterator(iterable)?;
    let values = Value::obj(vm.new_array(Vec::new()));
    let remaining = vm.new_cell(Value::int(1));
    let mut index = 0usize;
    while let Some(next_value) = vm.iter_step(it, next)? {
        let r = (|| -> JsResult<()> {
            vm.tick(1)?;
            if kind != Comb::Race {
                arr_set(vm, values, index, Value::UNDEFINED);
            }
            let next_promise = vm.call(promise_resolve_fn, c, &[next_value])?;
            let (a, b) = match kind {
                Comb::Race => (cap.1, cap.2),
                _ => {
                    let called = vm.new_cell(Value::FALSE);
                    let n = vm.cell_get(remaining).as_int().unwrap_or(0) + 1;
                    vm.cell_set(remaining, Value::int(n));
                    let code = Value::int(match kind {
                        Comb::All => 0,
                        Comb::AllSettled => 1,
                        _ => 2,
                    });
                    let settle_fn = if kind == Comb::Any { cap.2 } else { cap.1 };
                    let mut data = vec![called, Value::int(index as i32), values, settle_fn, remaining, code, Value::FALSE];
                    match kind {
                        Comb::All => (vm.make_native_closure("", 1, comb_element, data), cap.2),
                        Comb::AllSettled => {
                            let f = vm.make_native_closure("", 1, comb_element, data.clone());
                            data[6] = Value::TRUE;
                            (f, vm.make_native_closure("", 1, comb_element, data))
                        }
                        _ => (cap.1, vm.make_native_closure("", 1, comb_element, data)),
                    }
                }
            };
            vm.invoke(next_promise, "then", &[a, b])?;
            Ok(())
        })();
        if let Err(e) = r {
            if vm.fatal.is_none() {
                let _ = vm.iter_close(it);
            }
            return Err(e);
        }
        index += 1;
    }
    if kind != Comb::Race {
        let settle_fn = if kind == Comb::Any { cap.2 } else { cap.1 };
        comb_finish(vm, kind, remaining, values, settle_fn)?;
    }
    Ok(cap.0)
}

fn combinator(vm: &mut Vm, this: Value, args: &[Value], kind: Comb) -> JsResult<Value> {
    let cap = new_capability(vm, this)?;
    match comb_body(vm, this, cap, arg(args, 0), kind) {
        Ok(v) => Ok(v),
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            Ok(cap.0)
        }
    }
}

fn promise_all(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    combinator(vm, this, args, Comb::All)
}
fn promise_all_settled(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    combinator(vm, this, args, Comb::AllSettled)
}
fn promise_any(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    combinator(vm, this, args, Comb::Any)
}
fn promise_race(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    combinator(vm, this, args, Comb::Race)
}

// ---- AggregateError ----

fn aggregate_error_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = if vm.new_target.is_undefined() { Value::obj(vm.realm.intrinsics["AggregateError"]) } else { vm.new_target };
    let proto = vm.realm.intrinsics["AggregateErrorPrototype"];
    let o = vm.create_from_ctor(nt, proto, ObjectKind::Error)?;
    if !arg(args, 1).is_undefined() {
        let m = vm.to_str(arg(args, 1))?;
        vm.heap.add_prop(o, PropKey::Atom(vm.names.message), WC, m, Value::UNDEFINED);
    }
    if let Some(opts) = arg(args, 2).as_obj() {
        let k = PropKey::Atom(vm.names.cause);
        if vm.has_property(opts, k)? {
            let c = vm.get(opts, k, arg(args, 2))?;
            vm.heap.add_prop(o, k, WC, c, Value::UNDEFINED);
        }
    }
    let (it, next) = vm.get_iterator(arg(args, 0))?;
    let mut list = Vec::new();
    while let Some(v) = vm.iter_step(it, next)? {
        vm.tick(1)?;
        list.push(v);
    }
    let errors = Value::obj(vm.new_array(list));
    vm.data(o, "errors", errors, WC);
    Ok(Value::obj(o))
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let object_proto = vm.realm.object_proto;
    let function_proto = vm.realm.function_proto;
    let tag_sym = vm.realm.sym_to_string_tag;

    let proto = vm.heap.alloc_object(Value::obj(object_proto), ObjectKind::Ordinary);
    let ctor = vm.make_ctor("Promise", 1, promise_ctor, proto);
    vm.realm.intrinsics.insert("PromisePrototype", proto);
    vm.realm.intrinsics.insert("Promise", ctor);
    vm.method(proto, "then", 2, promise_then);
    vm.method(proto, "catch", 1, promise_catch);
    vm.method(proto, "finally", 1, promise_finally);
    let tag = vm.str("Promise");
    vm.heap.add_prop(proto, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.method(ctor, "resolve", 1, promise_static_resolve);
    vm.method(ctor, "reject", 1, promise_static_reject);
    vm.method(ctor, "withResolvers", 0, promise_with_resolvers);
    vm.method(ctor, "try", 1, promise_try);
    vm.method(ctor, "all", 1, promise_all);
    vm.method(ctor, "allSettled", 1, promise_all_settled);
    vm.method(ctor, "any", 1, promise_any);
    vm.method(ctor, "race", 1, promise_race);
    let getter = Value::obj(vm.make_native("get [Symbol.species]", 0, species_getter, false));
    let species = vm.realm.sym_species;
    vm.heap.add_prop(ctor, PropKey::Symbol(species), CONFIGURABLE | ACCESSOR, getter, Value::UNDEFINED);

    // AggregateError
    let error_proto = vm.realm.error_proto;
    let ap = vm.heap.alloc_object(Value::obj(error_proto), ObjectKind::Ordinary);
    let ac = vm.make_ctor("AggregateError", 2, aggregate_error_ctor, ap);
    vm.realm.intrinsics.insert("AggregateErrorPrototype", ap);
    vm.realm.intrinsics.insert("AggregateError", ac);
    let n = vm.str("AggregateError");
    vm.data(ap, "name", n, WC);
    let m = vm.str("");
    vm.data(ap, "message", m, WC);
    let g = vm.realm.global;
    let k = vm.key("Error");
    if let Ok(error_ctor) = vm.get(g, k, Value::obj(g)) {
        vm.heap.set_proto(ac, error_ctor);
    }

    // %AsyncFunction.prototype%
    let afp = vm.heap.alloc_object(Value::obj(function_proto), ObjectKind::Ordinary);
    let tag = vm.str("AsyncFunction");
    vm.heap.add_prop(afp, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.realm.intrinsics.insert("AsyncFunctionPrototype", afp);
}
