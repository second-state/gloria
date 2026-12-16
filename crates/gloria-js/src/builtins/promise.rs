//! Promise, the job queue, AggregateError, and the driver of async functions.
//!
//! An async function is a suspended frame, the same as a generator. `await` yields the value.
//! The driver resolves the value to a promise and resumes the frame from a promise job.

use super::arg;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

pub(crate) type Cap = (Value, Value, Value);

pub enum Job {
    Reaction { reaction: PromiseReaction, arg: Value },
    Thenable { promise: Value, thenable: Value, then: Value, trusted: bool },
    /// The cleanup job of a FinalizationRegistry.
    Cleanup { registry: ObjId },
}

impl Job {
    pub fn trace(&self, out: &mut Vec<Value>) {
        match self {
            Job::Reaction { reaction, arg } => {
                reaction.trace(out);
                out.push(*arg);
            }
            Job::Thenable { promise, thenable, then, .. } => out.extend([*promise, *thenable, *then]),
            Job::Cleanup { registry } => out.push(Value::obj(*registry)),
        }
    }
}

// ---- Helpers ----

impl Vm {
    pub fn make_native_closure(&mut self, name: &str, length: u32, func: NativeFn, data: Vec<Value>) -> Value {
        let f = self.heap.alloc_function(Value::obj(self.realm.function_proto), ObjectKind::NativeClosure { func, data }, 2);
        self.heap.add_prop(f, PropKey::Atom(self.names.length), CONFIGURABLE, Value::int(length as i32), Value::UNDEFINED);
        let n = self.heap.name_value(name);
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

pub(crate) fn promise_ctor_value(vm: &Vm) -> Value {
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

/// The state of a promise (0 is pending, 1 is fulfilled, 2 is rejected) and its result.
pub(crate) fn promise_state(vm: &mut Vm, p: ObjId) -> (u8, Value) {
    let d = pdata(vm, p);
    (d.state, d.result)
}

fn new_promise_data() -> ObjectKind {
    ObjectKind::Promise(Box::new(PromiseData { state: 0, result: Value::UNDEFINED, fulfill: Vec::new(), reject: Vec::new(), handled: false }))
}

pub(crate) fn new_promise(vm: &mut Vm) -> ObjId {
    let proto = vm.realm.intrinsics["PromisePrototype"];
    vm.heap.alloc_object(Value::obj(proto), new_promise_data())
}

pub(crate) fn settle(vm: &mut Vm, p: ObjId, state: u8, value: Value) {
    let d = pdata(vm, p);
    if d.state != 0 {
        return;
    }
    d.state = state;
    d.result = value;
    let unhandled = state == 2 && !d.handled;
    let fulfill = std::mem::take(&mut d.fulfill);
    let reject = std::mem::take(&mut d.reject);
    if unhandled && vm.track_rejections {
        vm.rejections.push(p);
    }
    for reaction in if state == 1 { fulfill } else { reject } {
        vm.jobs.push_back(Job::Reaction { reaction, arg: value });
    }
}

/// The promises that were rejected since the last call and that have no handler now, with their reasons.
pub(crate) fn take_unhandled(vm: &mut Vm) -> Vec<(Value, Value)> {
    let list = std::mem::take(&mut vm.rejections);
    list.into_iter()
        .filter_map(|p| {
            let d = pdata(vm, p);
            (!d.handled).then(|| (Value::obj(p), d.result))
        })
        .collect()
}

/// The body of a resolve function, after the "already resolved" check.
pub(crate) fn resolve_promise(vm: &mut Vm, p: ObjId, resolution: Value) -> JsResult<()> {
    if resolution == Value::obj(p) {
        let e = vm.make_error(crate::interp::ErrorType::Type, "A promise cannot be resolved with itself");
        settle(vm, p, 2, e);
        return Ok(());
    }
    let Some(ro) = resolution.as_obj() else {
        settle(vm, p, 1, resolution);
        return Ok(());
    };
    let k = PropKey::Atom(vm.names.then);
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
    let trusted = vm.heap.trusted;
    vm.jobs.push_back(Job::Thenable { promise: Value::obj(p), thenable: resolution, then, trusted });
    Ok(())
}

fn resolve_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if vm.cell_get(d[1]) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[1], Value::TRUE);
    // The resolve function of a promise of trusted code reads `then` as trusted code does it, also when a job
    // calls it: a script must not answer the read from a built-in prototype (docs/js-engine-design.md, section 2c).
    let was = vm.heap.trusted;
    vm.heap.trusted = was || d[2] == Value::TRUE;
    let done = resolve_promise(vm, d[0].as_obj().unwrap(), arg(args, 0));
    vm.heap.trusted = was;
    done?;
    Ok(Value::UNDEFINED)
}

fn reject_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if vm.cell_get(d[1]) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[1], Value::TRUE);
    settle(vm, d[0].as_obj().unwrap(), 2, arg(args, 0));
    Ok(Value::UNDEFINED)
}

fn create_resolving_functions(vm: &mut Vm, p: ObjId) -> (Value, Value) {
    let flag = vm.new_cell(Value::FALSE);
    let trusted = Value::bool(vm.heap.trusted);
    let res = vm.make_native_closure("", 1, resolve_fn, vec![Value::obj(p), flag, trusted]);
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

pub(crate) fn new_capability(vm: &mut Vm, c: Value) -> JsResult<Cap> {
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

pub(crate) fn perform_then(vm: &mut Vm, p: ObjId, on_fulfilled: Value, on_rejected: Value, cap: Option<Cap>) {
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

pub(crate) fn promise_resolve(vm: &mut Vm, c: Value, x: Value) -> JsResult<Value> {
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
            } else if let Some(gen) = awaiting_frame(vm, reaction.handler) {
                vm.async_resume(gen, if reaction.is_reject { 2 } else { 0 }, arg).map(|_| Value::UNDEFINED)
            } else {
                vm.call(reaction.handler, Value::UNDEFINED, &[arg])
            };
            finish_reaction(vm, reaction.cap, r)?;
        }
        Job::Thenable { promise, thenable, then, trusted } => {
            // The resolve function of the job has the mode of the code that resolved the promise.
            let was = std::mem::replace(&mut vm.heap.trusted, trusted);
            let (res, rej) = create_resolving_functions(vm, promise.as_obj().unwrap());
            vm.heap.trusted = was;
            if let Err(e) = vm.call(then, thenable, &[res, rej]) {
                if vm.fatal.is_none() {
                    let _ = vm.call(rej, Value::UNDEFINED, &[e]);
                }
            }
        }
        Job::Cleanup { registry } => super::collections::run_cleanup_job(vm, registry),
    }
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    Ok(())
}

/// The end of a reaction job: the result of the handler settles the derived promise.
pub(crate) fn finish_reaction(vm: &mut Vm, cap: Option<Cap>, r: JsResult<Value>) -> JsResult<()> {
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    if let Some((_, res, rej)) = cap {
        let _ = match r {
            Ok(v) => vm.call(res, Value::UNDEFINED, &[v]),
            Err(e) => vm.call(rej, Value::UNDEFINED, &[e]),
        };
    }
    Ok(())
}

/// Run one job that is not a run that can suspend.
pub(crate) fn run_job_now(vm: &mut Vm, job: Job) -> JsResult<()> {
    // A job holds values in Rust local variables. Thus a full collection must not run during a job.
    vm.native_depth += 1;
    let r = run_job(vm, job);
    vm.native_depth -= 1;
    r
}

/// Run promise jobs until the queue is empty.
pub fn run_jobs(vm: &mut Vm) -> JsResult<()> {
    if vm.slice.suspended {
        return vm.refuse_run();
    }
    // The script that ran before the jobs is complete. Its WeakRef targets are not kept any more.
    vm.clear_kept_objects();
    vm.maybe_gc();
    while let Some(job) = vm.jobs.pop_front() {
        let r = run_job_now(vm, job);
        if r.is_err() {
            vm.jobs.clear();
            return r;
        }
        vm.clear_kept_objects();
        vm.maybe_gc();
    }
    Ok(())
}

// ---- Async functions ----

/// Wait for the promise `awaited` of an `await`: a job continues the frame in `gen` when the promise settles.
/// The handler of the reaction is the generator object itself. No script sees it.
pub(crate) fn await_then(vm: &mut Vm, awaited: ObjId, gen: ObjId) {
    let reaction = |is_reject| PromiseReaction { cap: None, is_reject, handler: Value::obj(gen) };
    let d = pdata(vm, awaited);
    d.handled = true;
    match d.state {
        0 => {
            d.fulfill.push(reaction(false));
            d.reject.push(reaction(true));
        }
        state => {
            let arg = d.result;
            vm.jobs.push_back(Job::Reaction { reaction: reaction(state == 2), arg });
        }
    }
}

/// The generator object of an async function, if the handler of a reaction is one (`await_then`).
pub(crate) fn awaiting_frame(vm: &Vm, handler: Value) -> Option<ObjId> {
    handler.as_obj().filter(|o| matches!(vm.heap.obj(*o).kind, ObjectKind::Generator(_)))
}

// ---- Async generators ----

/// Create the async generator object. `inner` holds the suspended frame.
pub fn new_async_generator(vm: &mut Vm, inner: ObjId, proto: Value) -> Value {
    let proto = if proto.is_object() { proto } else { Value::obj(vm.realm.intrinsics["AsyncGeneratorPrototype"]) };
    let data = AsyncGenData { inner, state: 0, queue: std::collections::VecDeque::new() };
    Value::obj(vm.heap.alloc_object(proto, ObjectKind::AsyncGenerator(Box::new(data))))
}

fn agdata(vm: &mut Vm, ag: ObjId) -> &mut AsyncGenData {
    match &mut vm.heap.obj_mut(ag).kind {
        ObjectKind::AsyncGenerator(d) => d,
        _ => unreachable!("not an async generator"),
    }
}

/// Settle the first request and remove it.
fn agen_settle(vm: &mut Vm, ag: ObjId, state: u8, value: Value, done: Option<bool>) -> JsResult<()> {
    let d = agdata(vm, ag);
    d.state = state;
    let Some((_, _, cap)) = d.queue.pop_front() else { return Ok(()) };
    match done {
        Some(done) => {
            let r = vm.iter_result(value, done);
            vm.call(cap.1, Value::UNDEFINED, &[r])?;
        }
        None => {
            vm.call(cap.2, Value::UNDEFINED, &[value])?;
        }
    }
    Ok(())
}

fn agen_then(vm: &mut Vm, ag: ObjId, awaited: Value, ok: i32, err: i32) {
    let on_f = vm.make_native_closure("", 1, agen_callback, vec![Value::obj(ag), Value::int(ok)]);
    let on_r = vm.make_native_closure("", 1, agen_callback, vec![Value::obj(ag), Value::int(err)]);
    perform_then(vm, awaited.as_obj().unwrap(), on_f, on_r, None);
}

/// Run the frame of the generator. Return `true` if the caller must look at the queue again.
fn agen_run(vm: &mut Vm, ag: ObjId, mut mode: i32, mut val: Value) -> JsResult<bool> {
    let inner = {
        let d = agdata(vm, ag);
        d.state = 2;
        d.inner
    };
    loop {
        match vm.gen_resume_raw(inner, mode, val) {
            Err(e) => {
                if vm.fatal.is_some() {
                    return Err(e);
                }
                agen_settle(vm, ag, 4, e, None)?;
                return Ok(true);
            }
            Ok((v, true, _)) => {
                agen_settle(vm, ag, 4, v, Some(true))?;
                return Ok(true);
            }
            Ok((v, false, 2)) => {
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
                        agen_then(vm, ag, awaited, 0, 1);
                        return Ok(false);
                    }
                }
            }
            Ok((v, false, _)) => {
                agen_settle(vm, ag, 1, v, Some(false))?;
                return Ok(true);
            }
        }
    }
}

/// Handle the requests in the queue until the generator must wait.
fn agen_drain(vm: &mut Vm, ag: ObjId) -> JsResult<()> {
    loop {
        vm.tick(1)?;
        let (state, front) = {
            let d = agdata(vm, ag);
            (d.state, d.queue.front().copied())
        };
        let Some((mode, val, _)) = front else { return Ok(()) };
        match state {
            2 | 3 => return Ok(()),
            0 if mode != 0 => agdata(vm, ag).state = 4,
            4 => match mode {
                0 => agen_settle(vm, ag, 4, Value::UNDEFINED, Some(true))?,
                2 => agen_settle(vm, ag, 4, val, None)?,
                _ => {
                    agdata(vm, ag).state = 3;
                    let c = promise_ctor_value(vm);
                    match promise_resolve(vm, c, val) {
                        Err(e) => {
                            if vm.fatal.is_some() {
                                return Err(e);
                            }
                            agen_settle(vm, ag, 4, e, None)?;
                        }
                        Ok(awaited) => {
                            agen_then(vm, ag, awaited, 3, 4);
                            return Ok(());
                        }
                    }
                }
            },
            1 if mode == 1 => {
                // A return request at a yield: await the value first, then resume the frame.
                agdata(vm, ag).state = 2;
                let c = promise_ctor_value(vm);
                match promise_resolve(vm, c, val) {
                    Err(e) => {
                        if vm.fatal.is_some() {
                            return Err(e);
                        }
                        if !agen_run(vm, ag, 2, e)? {
                            return Ok(());
                        }
                    }
                    Ok(awaited) => {
                        agen_then(vm, ag, awaited, 2, 1);
                        return Ok(());
                    }
                }
            }
            _ => {
                if !agen_run(vm, ag, mode, val)? {
                    return Ok(());
                }
            }
        }
    }
}

/// A promise reaction of an async generator. Data: the generator, the action.
/// Actions: 0 and 1 resume the frame with next and throw. 2 resumes it with return.
/// 3 and 4 finish a return request of a completed generator.
fn agen_callback(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    let ag = d[0].as_obj().unwrap();
    let v = arg(args, 0);
    let again = match d[1].as_int().unwrap() {
        0 => agen_run(vm, ag, 0, v)?,
        1 => agen_run(vm, ag, 2, v)?,
        2 => agen_run(vm, ag, 1, v)?,
        3 => {
            agen_settle(vm, ag, 4, v, Some(true))?;
            true
        }
        _ => {
            agen_settle(vm, ag, 4, v, None)?;
            true
        }
    };
    if again {
        agen_drain(vm, ag)?;
    }
    Ok(Value::UNDEFINED)
}

fn agen_enqueue(vm: &mut Vm, this: Value, mode: i32, val: Value) -> JsResult<Value> {
    let c = promise_ctor_value(vm);
    let cap = new_capability(vm, c)?;
    let ag = match this.as_obj() {
        Some(o) if matches!(vm.heap.obj(o).kind, ObjectKind::AsyncGenerator(_)) => o,
        _ => {
            let e = vm.make_error(crate::interp::ErrorType::Type, "not an async generator object");
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            return Ok(cap.0);
        }
    };
    let d = agdata(vm, ag);
    d.queue.push_back((mode, val, cap));
    if d.state != 2 && d.state != 3 {
        agen_drain(vm, ag)?;
    }
    Ok(cap.0)
}

fn agen_next(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    agen_enqueue(vm, this, 0, arg(args, 0))
}
fn agen_return(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    agen_enqueue(vm, this, 1, arg(args, 0))
}
fn agen_throw(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    agen_enqueue(vm, this, 2, arg(args, 0))
}

// ---- Async iterators ----

/// GetIterator with the async hint. Return the iterator and its next method.
pub fn get_async_iterator(vm: &mut Vm, src: Value) -> JsResult<(Value, Value)> {
    let m = vm.get_v(src, PropKey::Symbol(vm.realm.sym_async_iterator))?;
    if m.is_nullish() {
        let (it, next) = vm.get_iterator(src)?;
        let proto = vm.realm.intrinsics["AsyncFromSyncIteratorPrototype"];
        let o = vm.heap.alloc_object(Value::obj(proto), ObjectKind::AsyncFromSyncIter { iter: it, next });
        let next = vm.get(o, PropKey::Atom(vm.names.next), Value::obj(o))?;
        return Ok((Value::obj(o), next));
    }
    let it = vm.call(m, src, &[])?;
    if !it.is_object() {
        return vm.type_err("Result of the Symbol.asyncIterator method is not an object");
    }
    let next = vm.get_v(it, PropKey::Atom(vm.names.next))?;
    Ok((it, next))
}

fn afs_unwrap(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let done = vm.callee_data()[0] == Value::TRUE;
    Ok(vm.iter_result(arg(args, 0), done))
}

fn afs_close_and_throw(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let it = vm.callee_data()[0];
    let _ = vm.iter_close(it);
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    Err(arg(args, 0))
}

/// The methods of %AsyncFromSyncIteratorPrototype%. `mode`: 0 next, 1 return, 2 throw.
fn afs_step(vm: &mut Vm, this: Value, args: &[Value], mode: i32) -> JsResult<Value> {
    let c = promise_ctor_value(vm);
    let cap = new_capability(vm, c)?;
    let (it, next) = match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::AsyncFromSyncIter { iter, next }) => (*iter, *next),
        _ => {
            let e = vm.make_error(crate::interp::ErrorType::Type, "not an async-from-sync iterator");
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            return Ok(cap.0);
        }
    };
    let r = (|| -> JsResult<Option<(Value, bool)>> {
        let res = match mode {
            0 => vm.call(next, it, args)?,
            1 => {
                let m = vm.get_v(it, PropKey::Atom(vm.names.return_))?;
                if m.is_nullish() {
                    return Ok(None);
                }
                vm.call(m, it, args)?
            }
            _ => {
                let k = vm.key("throw");
                let m = vm.get_v(it, k)?;
                if m.is_nullish() {
                    vm.iter_close(it)?;
                    return vm.type_err("The iterator does not provide a 'throw' method");
                }
                vm.call(m, it, args)?
            }
        };
        let Some(ro) = res.as_obj() else { return vm.type_err("Iterator result is not an object") };
        let d = vm.get(ro, PropKey::Atom(vm.names.done), res)?;
        let done = vm.to_boolean(d);
        let v = vm.get(ro, PropKey::Atom(vm.names.value), res)?;
        Ok(Some((v, done)))
    })();
    let (value, done) = match r {
        Ok(Some(x)) => x,
        Ok(None) => {
            let r = vm.iter_result(arg(args, 0), true);
            vm.call(cap.1, Value::UNDEFINED, &[r])?;
            return Ok(cap.0);
        }
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            return Ok(cap.0);
        }
    };
    let close_on_rejection = mode != 1 && !done;
    let wrapper = match promise_resolve(vm, c, value) {
        Ok(w) => w,
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            if close_on_rejection {
                let _ = vm.iter_close(it);
            }
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            return Ok(cap.0);
        }
    };
    let on_f = vm.make_native_closure("", 1, afs_unwrap, vec![Value::bool(done)]);
    let on_r = if close_on_rejection { vm.make_native_closure("", 1, afs_close_and_throw, vec![it]) } else { Value::UNDEFINED };
    perform_then(vm, wrapper.as_obj().unwrap(), on_f, on_r, Some(cap));
    Ok(cap.0)
}

fn afs_next(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    afs_step(vm, this, args, 0)
}
fn afs_return(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    afs_step(vm, this, args, 1)
}
fn afs_throw(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    afs_step(vm, this, args, 2)
}

fn return_this(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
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
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    // A promise that the callback returns is the result when its constructor is the receiver. It gets no wrapper.
    match vm.call(arg(args, 0), Value::UNDEFINED, rest) {
        Ok(v) => promise_resolve(vm, this, v),
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            let cap = new_capability(vm, this)?;
            vm.call(cap.2, Value::UNDEFINED, &[e])?;
            Ok(cap.0)
        }
    }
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
        let before = a.elems.capacity();
        if a.elems.len() <= i {
            a.elems.resize(i + 1, Value::UNDEFINED);
            a.length = a.elems.len() as u32;
        }
        a.elems[i] = v;
        let grown = (a.elems.capacity() - before) * 8;
        vm.heap.charge(grown);
    }
}

fn make_aggregate(vm: &mut Vm, errors: Value) -> Value {
    let proto = vm.realm.intrinsics["AggregateErrorPrototype"];
    let e = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Error(vm.capture_stack()));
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
    if vm.cell_get(d[0]) == Value::TRUE {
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

// ---- allKeyed, allSettledKeyed ----

/// Decrease the counter. When it is zero, make the result object and resolve the result promise.
/// `keys` and `values` are arrays with the same length.
fn keyed_finish(vm: &mut Vm, remaining: Value, keys: Value, values: Value, resolve: Value) -> JsResult<()> {
    let n = vm.cell_get(remaining).as_int().unwrap_or(0) - 1;
    vm.cell_set(remaining, Value::int(n));
    if n != 0 {
        return Ok(());
    }
    let elems = |vm: &Vm, a: Value| match &vm.heap.obj(a.as_obj().unwrap()).kind {
        ObjectKind::Array(a) => a.elems.clone(),
        _ => Vec::new(),
    };
    let (ks, vs) = (elems(vm, keys), elems(vm, values));
    let out = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    for (k, v) in ks.into_iter().zip(vs) {
        let k = vm.to_key(k)?;
        vm.define_data(out, k, v, WRITABLE | ENUMERABLE | CONFIGURABLE)?;
    }
    vm.call(resolve, Value::UNDEFINED, &[Value::obj(out)])?;
    Ok(())
}

/// The element function. Data: called, index, values, keys, resolve function, remaining, settled, is_reject.
fn keyed_element(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    if vm.cell_get(d[0]) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.cell_set(d[0], Value::TRUE);
    let x = arg(args, 0);
    let stored = if d[6] == Value::TRUE {
        let is_reject = d[7] == Value::TRUE;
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
    keyed_finish(vm, d[5], d[3], d[2], d[4])?;
    Ok(Value::UNDEFINED)
}

fn keyed_body(vm: &mut Vm, c: Value, cap: Cap, promises: Value, settled: bool) -> JsResult<Value> {
    let k = vm.key("resolve");
    let promise_resolve_fn = vm.get_v(c, k)?;
    if !vm.is_callable(promise_resolve_fn) {
        return vm.type_err("Promise resolve is not a function");
    }
    let Some(o) = promises.as_obj() else { return vm.type_err("The argument is not an object") };
    let keys = Value::obj(vm.new_array(Vec::new()));
    let values = Value::obj(vm.new_array(Vec::new()));
    let remaining = vm.new_cell(Value::int(1));
    let mut index = 0usize;
    for key in vm.own_property_keys(o)? {
        vm.tick(4)?;
        let Some(p) = vm.get_own_property(o, key)? else { continue };
        if p.flags() & ENUMERABLE == 0 {
            continue;
        }
        let value = vm.get(o, key, promises)?;
        let kv = vm.heap.key_to_value(key);
        arr_set(vm, keys, index, kv);
        arr_set(vm, values, index, Value::UNDEFINED);
        let next_promise = vm.call(promise_resolve_fn, c, &[value])?;
        let called = vm.new_cell(Value::FALSE);
        let mut data = vec![called, Value::int(index as i32), values, keys, cap.1, remaining, Value::bool(settled), Value::FALSE];
        let on_fulfilled = vm.make_native_closure("", 1, keyed_element, data.clone());
        let on_rejected = if settled {
            data[7] = Value::TRUE;
            vm.make_native_closure("", 1, keyed_element, data)
        } else {
            cap.2
        };
        let n = vm.cell_get(remaining).as_int().unwrap_or(0) + 1;
        vm.cell_set(remaining, Value::int(n));
        vm.invoke(next_promise, "then", &[on_fulfilled, on_rejected])?;
        index += 1;
    }
    keyed_finish(vm, remaining, keys, values, cap.1)?;
    Ok(cap.0)
}

fn keyed(vm: &mut Vm, this: Value, args: &[Value], settled: bool) -> JsResult<Value> {
    let cap = new_capability(vm, this)?;
    match keyed_body(vm, this, cap, arg(args, 0), settled) {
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

fn promise_all_keyed(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    keyed(vm, this, args, false)
}
fn promise_all_settled_keyed(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    keyed(vm, this, args, true)
}

// ---- AggregateError ----

fn aggregate_error_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = if vm.new_target.is_undefined() { Value::obj(vm.realm.intrinsics["AggregateError"]) } else { vm.new_target };
    let proto = vm.realm.intrinsics["AggregateErrorPrototype"];
    let o = vm.create_from_ctor(nt, proto, ObjectKind::Error(vm.capture_stack()))?;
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
    vm.method(ctor, "allKeyed", 1, promise_all_keyed);
    vm.method(ctor, "allSettledKeyed", 1, promise_all_settled_keyed);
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
    super::install_function_ctor(vm, "AsyncFunction", 2, afp);

    // %AsyncIteratorPrototype%, async generators, and the wrapper for sync iterators.
    let aip = vm.heap.alloc_object(Value::obj(object_proto), ObjectKind::Ordinary);
    let async_iterator = vm.realm.sym_async_iterator;
    vm.method_sym(aip, async_iterator, "[Symbol.asyncIterator]", 0, return_this, WC);
    vm.realm.intrinsics.insert("AsyncIteratorPrototype", aip);

    let agp = vm.heap.alloc_object(Value::obj(aip), ObjectKind::Ordinary);
    vm.method(agp, "next", 1, agen_next);
    vm.method(agp, "return", 1, agen_return);
    vm.method(agp, "throw", 1, agen_throw);
    let tag = vm.str("AsyncGenerator");
    vm.heap.add_prop(agp, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.realm.intrinsics.insert("AsyncGeneratorPrototype", agp);

    let agfp = vm.heap.alloc_object(Value::obj(function_proto), ObjectKind::Ordinary);
    let tag = vm.str("AsyncGeneratorFunction");
    vm.heap.add_prop(agfp, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.heap.add_prop(agfp, PropKey::Atom(vm.names.prototype), CONFIGURABLE, Value::obj(agp), Value::UNDEFINED);
    vm.heap.add_prop(agp, PropKey::Atom(vm.names.constructor), CONFIGURABLE, Value::obj(agfp), Value::UNDEFINED);
    vm.realm.intrinsics.insert("AsyncGeneratorFunctionPrototype", agfp);
    super::install_function_ctor(vm, "AsyncGeneratorFunction", 3, agfp);

    let afsp = vm.heap.alloc_object(Value::obj(aip), ObjectKind::Ordinary);
    vm.method(afsp, "next", 1, afs_next);
    vm.method(afsp, "return", 1, afs_return);
    vm.method(afsp, "throw", 1, afs_throw);
    vm.realm.intrinsics.insert("AsyncFromSyncIteratorPrototype", afsp);
}
