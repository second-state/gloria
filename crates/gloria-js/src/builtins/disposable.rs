//! Explicit resource management: DisposableStack, AsyncDisposableStack, SuppressedError,
//! `Iterator.prototype[Symbol.dispose]`, and `AsyncIterator.prototype[Symbol.asyncDispose]`.
//!
//! `disposeAsync` awaits between the resources. It is a state machine: `async_run` calls the dispose methods
//! until one result needs an await. A promise reaction then calls `async_run` again.
//!
//! Known debts:
//! - The `using` and `await using` declarations are not implemented. They are the work of the compiler.
//! - A constructor does not get its fallback prototype from the realm of `new.target`.

use super::arg;
use super::promise::{new_capability, perform_then, promise_ctor_value, promise_resolve};
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

/// The state of a DisposableStack or an AsyncDisposableStack.
pub struct DisposableData {
    is_async: bool,
    disposed: bool,
    /// Each resource: the value and its dispose method. The method is `undefined` for `null` in an async stack.
    resources: Vec<(Value, Value)>,
    /// `disposeAsync`: the error that the dispose methods gave until now.
    error: Option<Value>,
    /// `disposeAsync`: a resource without a method needs one await.
    needs_await: bool,
    has_awaited: bool,
    /// `disposeAsync`: the functions that settle the result promise.
    resolve: Value,
    reject: Value,
}

impl DisposableData {
    fn kind(is_async: bool) -> ObjectKind {
        ObjectKind::DisposableStack(Box::new(DisposableData {
            is_async,
            disposed: false,
            resources: Vec::new(),
            error: None,
            needs_await: false,
            has_awaited: false,
            resolve: Value::UNDEFINED,
            reject: Value::UNDEFINED,
        }))
    }

    /// The bytes of the list.
    pub fn bytes(&self) -> usize {
        self.resources.capacity() * 16
    }

    pub fn trace(&self, out: &mut Vec<Value>) {
        for (v, m) in &self.resources {
            out.extend([*v, *m]);
        }
        out.extend(self.error);
        out.extend([self.resolve, self.reject]);
    }
}

fn dd(vm: &mut Vm, o: ObjId) -> &mut DisposableData {
    match &mut vm.heap.obj_mut(o).kind {
        ObjectKind::DisposableStack(d) => d,
        _ => unreachable!("not a disposable stack"),
    }
}

fn brand(vm: &Vm, this: Value, is_async: bool) -> Option<ObjId> {
    let o = this.as_obj()?;
    match &vm.heap.obj(o).kind {
        ObjectKind::DisposableStack(d) if d.is_async == is_async => Some(o),
        _ => None,
    }
}

fn stack_this(vm: &mut Vm, this: Value, is_async: bool) -> JsResult<ObjId> {
    match brand(vm, this, is_async) {
        Some(o) => Ok(o),
        None => vm.type_err(if is_async { "The receiver is not an AsyncDisposableStack" } else { "The receiver is not a DisposableStack" }),
    }
}

/// Check the receiver. Throw a ReferenceError when the stack is disposed.
fn pending_this(vm: &mut Vm, this: Value, is_async: bool) -> JsResult<ObjId> {
    let o = stack_this(vm, this, is_async)?;
    if dd(vm, o).disposed {
        return vm.throw(ErrorType::Reference, "The stack is disposed already");
    }
    Ok(o)
}

/// GetMethod. `undefined` when the property is `undefined` or `null`.
pub(crate) fn get_method(vm: &mut Vm, v: Value, key: PropKey) -> JsResult<Value> {
    let m = vm.get_v(v, key)?;
    if m.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if !vm.is_callable(m) {
        let k = vm.key_display(key);
        return vm.type_err(&format!("The property {k} is not a function"));
    }
    Ok(m)
}

// ---- SuppressedError ----

fn new_suppressed_error(vm: &mut Vm, error: Value, suppressed: Value) -> Value {
    let proto = vm.realm.intrinsics["SuppressedErrorPrototype"];
    let o = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Error(vm.capture_stack()));
    vm.data(o, "error", error, WC);
    vm.data(o, "suppressed", suppressed, WC);
    Value::obj(o)
}

fn suppressed_error_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = if vm.new_target.is_undefined() { Value::obj(vm.realm.intrinsics["SuppressedError"]) } else { vm.new_target };
    let proto = vm.realm.intrinsics["SuppressedErrorPrototype"];
    let o = vm.create_from_ctor(nt, proto, ObjectKind::Error(vm.capture_stack()))?;
    if !arg(args, 2).is_undefined() {
        let m = vm.to_str(arg(args, 2))?;
        vm.heap.add_prop(o, PropKey::Atom(vm.names.message), WC, m, Value::UNDEFINED);
    }
    vm.data(o, "error", arg(args, 0), WC);
    vm.data(o, "suppressed", arg(args, 1), WC);
    Ok(Value::obj(o))
}

/// Add the error `e` to the errors until now. A second error suppresses the first one.
pub(crate) fn add_error(vm: &mut Vm, prev: Option<Value>, e: Value) -> Value {
    match prev {
        Some(p) => new_suppressed_error(vm, e, p),
        None => e,
    }
}

// ---- The methods that DisposableStack and AsyncDisposableStack share ----

fn stack_ctor(vm: &mut Vm, is_async: bool) -> JsResult<Value> {
    let nt = vm.new_target;
    let (name, proto) = if is_async { ("AsyncDisposableStack", "AsyncDisposableStackPrototype") } else { ("DisposableStack", "DisposableStackPrototype") };
    if nt.is_undefined() {
        return vm.type_err(&format!("Constructor {name} requires 'new'"));
    }
    let proto = vm.realm.intrinsics[proto];
    Ok(Value::obj(vm.create_from_ctor(nt, proto, DisposableData::kind(is_async))?))
}

fn stack_disposed(vm: &mut Vm, this: Value, is_async: bool) -> JsResult<Value> {
    let o = stack_this(vm, this, is_async)?;
    Ok(Value::bool(dd(vm, o).disposed))
}

/// Call a sync dispose method and return a promise for the result. The captured value is the method.
fn sync_as_async(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    let c = promise_ctor_value(vm);
    let (p, res, rej) = new_capability(vm, c)?;
    match vm.call(d[0], this, &[]) {
        Ok(_) => vm.call(res, Value::UNDEFINED, &[Value::UNDEFINED])?,
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            vm.call(rej, Value::UNDEFINED, &[e])?
        }
    };
    Ok(p)
}

fn stack_use(vm: &mut Vm, this: Value, args: &[Value], is_async: bool) -> JsResult<Value> {
    let o = pending_this(vm, this, is_async)?;
    let v = arg(args, 0);
    if v.is_nullish() {
        if is_async {
            dd(vm, o).resources.push((Value::UNDEFINED, Value::UNDEFINED));
        }
        return Ok(v);
    }
    if !v.is_object() {
        return vm.type_err("The resource is not an object");
    }
    let dispose = PropKey::Symbol(vm.realm.sym_dispose);
    let mut method = if is_async { get_method(vm, v, PropKey::Symbol(vm.realm.sym_async_dispose))? } else { Value::UNDEFINED };
    if method.is_undefined() {
        method = get_method(vm, v, dispose)?;
        if is_async && !method.is_undefined() {
            method = vm.make_native_closure("", 0, sync_as_async, vec![method]);
        }
    }
    if method.is_undefined() {
        return vm.type_err("The resource has no dispose method");
    }
    dd(vm, o).resources.push((v, method));
    Ok(v)
}

/// The dispose method of an adopted value. The captured values are the callback and the value.
fn adopt_call(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let d = vm.callee_data();
    vm.call(d[0], Value::UNDEFINED, &[d[1]])
}

fn stack_adopt(vm: &mut Vm, this: Value, args: &[Value], is_async: bool) -> JsResult<Value> {
    let o = pending_this(vm, this, is_async)?;
    let (v, f) = (arg(args, 0), arg(args, 1));
    if !vm.is_callable(f) {
        return vm.type_err("The dispose callback is not a function");
    }
    let method = vm.make_native_closure("", 0, adopt_call, vec![f, v]);
    dd(vm, o).resources.push((Value::UNDEFINED, method));
    Ok(v)
}

fn stack_defer(vm: &mut Vm, this: Value, args: &[Value], is_async: bool) -> JsResult<Value> {
    let o = pending_this(vm, this, is_async)?;
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return vm.type_err("The dispose callback is not a function");
    }
    dd(vm, o).resources.push((Value::UNDEFINED, f));
    Ok(Value::UNDEFINED)
}

fn stack_move(vm: &mut Vm, this: Value, is_async: bool) -> JsResult<Value> {
    let o = pending_this(vm, this, is_async)?;
    let proto = vm.realm.intrinsics[if is_async { "AsyncDisposableStackPrototype" } else { "DisposableStackPrototype" }];
    let new = vm.heap.alloc_object(Value::obj(proto), DisposableData::kind(is_async));
    let d = dd(vm, o);
    d.disposed = true;
    let resources = std::mem::take(&mut d.resources);
    dd(vm, new).resources = resources;
    Ok(Value::obj(new))
}

// ---- DisposableStack ----

fn ds_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_ctor(vm, false)
}
fn ds_disposed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_disposed(vm, this, false)
}
fn ds_use(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_use(vm, this, args, false)
}
fn ds_adopt(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_adopt(vm, this, args, false)
}
fn ds_defer(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_defer(vm, this, args, false)
}
fn ds_move(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_move(vm, this, false)
}

fn ds_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = stack_this(vm, this, false)?;
    let d = dd(vm, o);
    if d.disposed {
        return Ok(Value::UNDEFINED);
    }
    d.disposed = true;
    let resources = std::mem::take(&mut d.resources);
    let mut error = None;
    for (value, method) in resources.into_iter().rev() {
        vm.tick(4)?;
        if let Err(e) = vm.call(method, value, &[]) {
            if vm.fatal.is_some() {
                return Err(e);
            }
            error = Some(add_error(vm, error, e));
        }
    }
    match error {
        Some(e) => Err(e),
        None => Ok(Value::UNDEFINED),
    }
}

// ---- AsyncDisposableStack ----

fn ads_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_ctor(vm, true)
}
fn ads_disposed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_disposed(vm, this, true)
}
fn ads_use(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_use(vm, this, args, true)
}
fn ads_adopt(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_adopt(vm, this, args, true)
}
fn ads_defer(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    stack_defer(vm, this, args, true)
}
fn ads_move(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    stack_move(vm, this, true)
}

fn ads_dispose_async(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let c = promise_ctor_value(vm);
    let (p, res, rej) = new_capability(vm, c)?;
    let Some(o) = brand(vm, this, true) else {
        let e = vm.make_error(ErrorType::Type, "The receiver is not an AsyncDisposableStack");
        vm.call(rej, Value::UNDEFINED, &[e])?;
        return Ok(p);
    };
    let d = dd(vm, o);
    if d.disposed {
        vm.call(res, Value::UNDEFINED, &[Value::UNDEFINED])?;
        return Ok(p);
    }
    d.disposed = true;
    d.resolve = res;
    d.reject = rej;
    async_run(vm, o)?;
    Ok(p)
}

/// Await `v`. A promise reaction continues `async_run` later.
fn async_await(vm: &mut Vm, o: ObjId, v: Value) -> JsResult<()> {
    let c = promise_ctor_value(vm);
    let p = promise_resolve(vm, c, v)?;
    let on_f = vm.make_native_closure("", 1, async_fulfilled, vec![Value::obj(o)]);
    let on_r = vm.make_native_closure("", 1, async_rejected, vec![Value::obj(o)]);
    perform_then(vm, p.as_obj().expect("PromiseResolve gives a promise"), on_f, on_r, None);
    Ok(())
}

fn async_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.callee_data()[0].as_obj().unwrap();
    async_run(vm, o)?;
    Ok(Value::UNDEFINED)
}

fn async_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.callee_data()[0].as_obj().unwrap();
    async_error(vm, o, arg(args, 0));
    async_run(vm, o)?;
    Ok(Value::UNDEFINED)
}

fn async_error(vm: &mut Vm, o: ObjId, e: Value) {
    let prev = dd(vm, o).error;
    let e = add_error(vm, prev, e);
    dd(vm, o).error = Some(e);
}

/// DisposeResources for an async stack. Run until the next await or until the end.
fn async_run(vm: &mut Vm, o: ObjId) -> JsResult<()> {
    loop {
        vm.tick(4)?;
        let d = dd(vm, o);
        let Some((value, method)) = d.resources.pop() else { break };
        if method.is_undefined() {
            d.needs_await = true;
            continue;
        }
        let r = match vm.call(method, value, &[]) {
            Ok(v) => {
                dd(vm, o).has_awaited = true;
                async_await(vm, o, v)
            }
            Err(e) => Err(e),
        };
        match r {
            Ok(()) => return Ok(()),
            Err(e) => {
                if vm.fatal.is_some() {
                    return Err(e);
                }
                async_error(vm, o, e);
            }
        }
    }
    let d = dd(vm, o);
    if d.needs_await && !d.has_awaited {
        d.has_awaited = true;
        return async_await(vm, o, Value::UNDEFINED);
    }
    let (error, res, rej) = (d.error, d.resolve, d.reject);
    match error {
        Some(e) => vm.call(rej, Value::UNDEFINED, &[e])?,
        None => vm.call(res, Value::UNDEFINED, &[Value::UNDEFINED])?,
    };
    Ok(())
}

// ---- The dispose methods of the iterator prototypes ----

fn iterator_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let ret = get_method(vm, this, PropKey::Atom(vm.names.return_))?;
    if !ret.is_undefined() {
        vm.call(ret, this, &[])?;
    }
    Ok(Value::UNDEFINED)
}

fn return_undefined(_vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::UNDEFINED)
}

fn async_iterator_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let c = promise_ctor_value(vm);
    let cap = new_capability(vm, c)?;
    let (p, res, rej) = cap;
    let r: JsResult<Option<Value>> = (|| {
        let ret = get_method(vm, this, PropKey::Atom(vm.names.return_))?;
        if ret.is_undefined() {
            return Ok(None);
        }
        let result = vm.call(ret, this, &[])?;
        Ok(Some(promise_resolve(vm, c, result)?))
    })();
    match r {
        Ok(None) => {
            vm.call(res, Value::UNDEFINED, &[Value::UNDEFINED])?;
        }
        Ok(Some(wrapper)) => {
            let on_f = Value::obj(vm.make_native("", 1, return_undefined, false));
            perform_then(vm, wrapper.as_obj().expect("PromiseResolve gives a promise"), on_f, Value::UNDEFINED, Some(cap));
        }
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            vm.call(rej, Value::UNDEFINED, &[e])?;
        }
    }
    Ok(p)
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let op = Value::obj(vm.realm.object_proto);
    let tag_sym = vm.realm.sym_to_string_tag;
    let (sym_dispose, sym_async_dispose) = (vm.realm.sym_dispose, vm.realm.sym_async_dispose);

    // SuppressedError.
    let error_proto = vm.realm.error_proto;
    let sp = vm.heap.alloc_object(Value::obj(error_proto), ObjectKind::Ordinary);
    let sc = vm.make_ctor("SuppressedError", 3, suppressed_error_ctor, sp);
    vm.realm.intrinsics.insert("SuppressedErrorPrototype", sp);
    vm.realm.intrinsics.insert("SuppressedError", sc);
    let n = vm.str("SuppressedError");
    vm.data(sp, "name", n, WC);
    let m = vm.str("");
    vm.data(sp, "message", m, WC);
    let g = vm.realm.global;
    let k = vm.key("Error");
    if let Ok(error_ctor) = vm.get(g, k, Value::obj(g)) {
        vm.heap.set_proto(sc, error_ctor);
    }

    // DisposableStack.
    let proto = vm.heap.alloc_object(op, ObjectKind::Ordinary);
    vm.realm.intrinsics.insert("DisposableStackPrototype", proto);
    vm.make_ctor("DisposableStack", 0, ds_ctor, proto);
    vm.method(proto, "adopt", 2, ds_adopt);
    vm.method(proto, "defer", 1, ds_defer);
    let dispose = vm.method(proto, "dispose", 0, ds_dispose);
    vm.getter(proto, "disposed", ds_disposed);
    vm.method(proto, "move", 0, ds_move);
    vm.method(proto, "use", 1, ds_use);
    vm.heap.add_prop(proto, PropKey::Symbol(sym_dispose), WC, dispose, Value::UNDEFINED);
    let tag = vm.str("DisposableStack");
    vm.heap.add_prop(proto, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);

    // AsyncDisposableStack.
    let proto = vm.heap.alloc_object(op, ObjectKind::Ordinary);
    vm.realm.intrinsics.insert("AsyncDisposableStackPrototype", proto);
    vm.make_ctor("AsyncDisposableStack", 0, ads_ctor, proto);
    vm.method(proto, "adopt", 2, ads_adopt);
    vm.method(proto, "defer", 1, ads_defer);
    let dispose = vm.method(proto, "disposeAsync", 0, ads_dispose_async);
    vm.getter(proto, "disposed", ads_disposed);
    vm.method(proto, "move", 0, ads_move);
    vm.method(proto, "use", 1, ads_use);
    vm.heap.add_prop(proto, PropKey::Symbol(sym_async_dispose), WC, dispose, Value::UNDEFINED);
    let tag = vm.str("AsyncDisposableStack");
    vm.heap.add_prop(proto, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);

    // The iterator prototypes.
    let ip = vm.realm.iterator_proto;
    vm.method_sym(ip, sym_dispose, "[Symbol.dispose]", 0, iterator_dispose, WC);
    let aip = vm.realm.intrinsics["AsyncIteratorPrototype"];
    vm.method_sym(aip, sym_async_dispose, "[Symbol.asyncDispose]", 0, async_iterator_dispose, WC);
}
