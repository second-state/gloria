//! `WebAssembly`: the JavaScript interface. The decoder and the interpreter are in `crate::wasm`.
//!
//! The algorithms follow the WebAssembly JavaScript Interface. The names of the messages follow V8, because programs
//! show them to people who look for them.
//!
//! The engine makes the object `WebAssembly` at the first read of the global property (`Vm::later_object`): a page that
//! does not use it pays for one property.

use std::sync::Arc;

use super::arraybuffer::{self, buf, buf_mut};
use super::promise::{new_capability, new_promise, perform_then, promise_ctor_value, resolve_promise, settle};
use super::*;
use crate::bigint::BigInt;
use crate::wasm::interp::{self, reference_value, value_reference};
use crate::wasm::module::{ElemItems, ExportKind, ExternType, Mode, Module};
use crate::wasm::reader::WasmResult;
use crate::wasm::types::*;
use crate::wasm::*;

/// The kinds of the errors.
pub(crate) const COMPILE: usize = 0;
pub(crate) const LINK: usize = 1;
pub(crate) const RUNTIME: usize = 2;

const ERRORS: [(&str, &str); 3] = [("CompileError", "WasmCompileErrorPrototype"), ("LinkError", "WasmLinkErrorPrototype"), ("RuntimeError", "WasmRuntimeErrorPrototype")];

/// The interfaces: the name, the length, the constructor, the prototype, and the value of `Symbol.toStringTag`.
const CLASSES: [(&str, u32, NativeFn, &str, &str); 7] = [
    ("Module", 1, module_ctor, "WasmModulePrototype", "WebAssembly.Module"),
    ("Instance", 1, instance_ctor, "WasmInstancePrototype", "WebAssembly.Instance"),
    ("Table", 1, table_ctor, "WasmTablePrototype", "WebAssembly.Table"),
    ("Memory", 1, memory_ctor, "WasmMemoryPrototype", "WebAssembly.Memory"),
    ("Global", 1, global_ctor, "WasmGlobalPrototype", "WebAssembly.Global"),
    ("Tag", 1, tag_ctor, "WasmTagPrototype", "WebAssembly.Tag"),
    ("Exception", 2, exception_ctor, "WasmExceptionPrototype", "WebAssembly.Exception"),
];

// ---- The namespace object ----

pub(crate) fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let k = vm.key("WebAssembly");
    vm.later_object(g, k, namespace_object, WC);
}

/// The object `WebAssembly` of the current realm. The first call makes it.
fn namespace_object(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::obj(namespace(vm)))
}

fn namespace(vm: &mut Vm) -> ObjId {
    if let Some(o) = vm.realm.intrinsics.get("WebAssembly") {
        return *o;
    }
    let ns = vm.new_object();
    let mut made = vec![ns];
    let method = |vm: &mut Vm, o: ObjId, name: &str, length: u32, func: NativeFn| {
        let k = vm.key(name);
        vm.method_key(o, k, length, func, WEC);
    };
    for (name, f) in [("compile", compile as NativeFn), ("validate", validate), ("instantiate", instantiate)] {
        method(vm, ns, name, 1, f);
    }
    let tag_key = PropKey::Symbol(vm.realm.sym_to_string_tag);
    let mut ctors = Vec::new();
    for (name, length, func, intrinsic, tag) in CLASSES {
        let proto = vm.new_object();
        vm.realm.intrinsics.insert(intrinsic, proto);
        let c = class(vm, ns, name, length, func, proto);
        made.extend([proto, c]);
        ctors.push(c);
        match name {
            "Module" => {
                method(vm, c, "imports", 1, module_imports);
                method(vm, c, "exports", 1, module_exports);
                method(vm, c, "customSections", 2, module_custom_sections);
            }
            "Instance" => vm.accessor(proto, "exports", instance_exports, None),
            "Table" => {
                vm.accessor(proto, "length", table_length, None);
                method(vm, proto, "grow", 1, table_grow);
                method(vm, proto, "set", 1, table_set);
                method(vm, proto, "get", 1, table_get);
            }
            "Memory" => {
                method(vm, proto, "grow", 1, memory_grow);
                vm.accessor(proto, "buffer", memory_buffer, None);
                method(vm, proto, "toFixedLengthBuffer", 0, memory_fixed);
                method(vm, proto, "toResizableBuffer", 0, memory_resizable);
            }
            "Global" => {
                method(vm, proto, "valueOf", 0, global_value_of);
                vm.accessor(proto, "value", global_value_of, Some(global_set));
            }
            "Exception" => {
                method(vm, proto, "getArg", 2, exception_get_arg);
                method(vm, proto, "is", 1, exception_is);
                vm.accessor(proto, "stack", exception_stack, None);
            }
            _ => {
                let t = new_object(vm, "WasmTagPrototype", WasmObject::Tag(Tag { params: Box::new([ValType::ExternRef]), js: true }));
                vm.data(ns, "JSTag", Value::obj(t), CONFIGURABLE);
                made.push(t);
            }
        }
        let tag = vm.str(tag);
        vm.heap.add_prop(proto, tag_key, CONFIGURABLE, tag, Value::UNDEFINED);
    }
    let error = vm.realm.intrinsics["Error"];
    for (i, (name, intrinsic)) in ERRORS.into_iter().enumerate() {
        let proto = vm.heap.alloc_object(Value::obj(vm.realm.error_proto), ObjectKind::Ordinary);
        vm.realm.intrinsics.insert(intrinsic, proto);
        let c = class(vm, ns, name, 1, [error_ctor::<COMPILE> as NativeFn, error_ctor::<LINK>, error_ctor::<RUNTIME>][i], proto);
        vm.heap.set_proto(c, Value::obj(error));
        let (name, message) = (vm.str(name), vm.str(""));
        vm.data(proto, "name", name, WC);
        vm.data(proto, "message", message, WC);
        made.extend([proto, c]);
    }
    if vm.wasm_source_hook.is_some() {
        method(vm, ns, "compileStreaming", 1, compile_streaming);
        method(vm, ns, "instantiateStreaming", 1, instantiate_streaming);
    }
    let tag = vm.str("WebAssembly");
    vm.heap.add_prop(ns, tag_key, CONFIGURABLE, tag, Value::UNDEFINED);
    vm.realm.intrinsics.insert("WebAssembly", ns);
    // In a guarded realm, the bindings must not see a change of a script in these objects.
    if vm.heap.obj(vm.realm.global).marks & (MARK_GUARD | MARK_KEPT) != 0 {
        for o in made {
            vm.heap.obj_mut(o).marks |= MARK_GUARD;
        }
    }
    ns
}

/// Make a constructor and link it to its prototype and to the namespace object.
fn class(vm: &mut Vm, ns: ObjId, name: &str, length: u32, func: NativeFn, proto: ObjId) -> ObjId {
    let c = vm.make_native(name, length, func, true);
    vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
    vm.data(ns, name, Value::obj(c), WC);
    c
}

/// An object of an interface with the default prototype of the current realm.
fn new_object(vm: &mut Vm, proto: &'static str, w: WasmObject) -> ObjId {
    let proto = vm.realm.intrinsics[proto];
    vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(w)))
}

// ---- The errors ----

fn error_ctor<const K: usize>(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let default = vm.realm.intrinsics[ERRORS[K].1];
    super::new_error(vm, default, args)
}

/// An error of the kind `COMPILE`, `LINK`, or `RUNTIME`.
pub(crate) fn make_error(vm: &mut Vm, kind: usize, message: &str) -> Value {
    namespace(vm);
    let proto = vm.realm.intrinsics[ERRORS[kind].1];
    let o = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Error(vm.capture_stack()));
    let m = vm.str(message);
    vm.heap.add_prop(o, PropKey::Atom(vm.names.message), WC, m, Value::UNDEFINED);
    Value::obj(o)
}

fn throw<T>(vm: &mut Vm, kind: usize, message: &str) -> JsResult<T> {
    Err(make_error(vm, kind, message))
}

// ---- The arguments ----

/// The prototype for the object that a constructor makes.
fn ctor_proto(vm: &mut Vm, name: &str, intrinsic: &'static str) -> JsResult<ObjId> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err(&format!("WebAssembly.{name}(): WebAssembly.{name} must be invoked with 'new'"));
    }
    let default = vm.realm.intrinsics[intrinsic];
    vm.proto_from_ctor(nt, default)
}

/// A copy of the bytes of a buffer source. `None` if the value is not one.
fn source_bytes(vm: &mut Vm, v: Value) -> JsResult<Option<Vec<u8>>> {
    let Some(o) = v.as_obj() else { return Ok(None) };
    let (buffer, offset, len) = match &vm.heap.obj(o).kind {
        ObjectKind::ArrayBuffer(b) => (o, 0, if b.detached { 0 } else { b.len() }),
        ObjectKind::TypedArray(d) | ObjectKind::DataView(d) => (d.buffer, d.offset, arraybuffer::view_length(&vm.heap, d).unwrap_or(0) * d.ty.size()),
        _ => return Ok(None),
    };
    vm.heap_room(len, "Out of memory: the module is too large")?;
    let mut bytes = vec![0; len];
    if len != 0 {
        buf(&vm.heap, buffer).read(offset, &mut bytes);
    }
    vm.tick(len as u64 / 64)?;
    Ok(Some(bytes))
}

/// `[EnforceRange] unsigned long`. `what` is the start of the message.
fn unsigned(vm: &mut Vm, v: Value, what: &str) -> JsResult<u32> {
    let n = vm.to_number(v)?;
    if !n.is_finite() {
        return vm.type_err(&format!("{what} must be convertible to a valid number"));
    }
    let n = n.trunc();
    if n < 0.0 {
        return vm.type_err(&format!("{what} must be non-negative"));
    }
    if n > u32::MAX as f64 {
        return vm.type_err(&format!("{what} must be in the unsigned long range"));
    }
    Ok(n as u32)
}

/// The member `name` of a descriptor: `None` if it is `undefined`.
fn member(vm: &mut Vm, o: ObjId, name: &str) -> JsResult<Option<Value>> {
    let k = vm.key(name);
    let v = vm.get(o, k, Value::obj(o))?;
    Ok((!v.is_undefined()).then_some(v))
}

/// The limits in a descriptor. `most` is the largest initial size, and `most_max` is the largest maximum.
fn limits(vm: &mut Vm, o: ObjId, what: &str, most: u32, most_max: u32) -> JsResult<Limits> {
    let Some(v) = member(vm, o, "initial")? else { return vm.type_err(&format!("{what}: Property 'initial' is required")) };
    let min = unsigned(vm, v, &format!("{what}: Property 'initial'"))?;
    let max = match member(vm, o, "maximum")? {
        Some(v) => Some(unsigned(vm, v, &format!("{what}: Property 'maximum'"))?),
        None => None,
    };
    if min > most {
        return vm.range_err(&format!("{what}: Property 'initial': value {min} is above the upper bound {most}"));
    }
    if let Some(max) = max {
        if max > most_max {
            return vm.range_err(&format!("{what}: Property 'maximum': value {max} is above the upper bound {most_max}"));
        }
        if max < min {
            return vm.range_err(&format!("{what}: Property 'maximum': value {max} is below the lower bound {min}"));
        }
    }
    Ok(Limits { min, max })
}

/// The address type of a descriptor. Only 32-bit addresses are implemented.
fn check_address(vm: &mut Vm, o: ObjId, what: &str) -> JsResult<()> {
    let Some(v) = member(vm, o, "address")? else { return Ok(()) };
    match vm.to_rust_string(v)?.as_str() {
        "i32" => Ok(()),
        "i64" => vm.type_err(&format!("{what}: 64-bit addresses (memory64) are not implemented")),
        _ => vm.type_err(&format!("{what}: Property 'address' must be 'i32' or 'i64'")),
    }
}

/// ToValueType. `None` for a text that is not a type of the interface.
fn value_type(vm: &mut Vm, v: Value) -> JsResult<Option<ValType>> {
    Ok(Some(match vm.to_rust_string(v)?.as_str() {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        "v128" => ValType::V128,
        "externref" => ValType::ExternRef,
        "anyfunc" => ValType::FuncRef,
        "exnref" => ValType::ExnRef,
        _ => return Ok(None),
    }))
}

macro_rules! receivers {
    ($($name:ident, $kind:ident;)*) => {$(
        /// The object of the interface that is the value `v`, or a TypeError.
        fn $name(vm: &mut Vm, v: Value, what: &str) -> JsResult<ObjId> {
            match wasm_object(&vm.heap, v) {
                Some(WasmObject::$kind(_)) => Ok(v.as_obj().expect("an object")),
                _ => vm.type_err(&format!("{what} a WebAssembly.{}", stringify!($kind))),
            }
        }
    )*};
}

receivers! {
    module_of, Module;
    instance_of, Instance;
    memory_of, Memory;
    table_of, Table;
    global_of, Global;
    tag_of, Tag;
    exception_of, Exception;
}

fn module_arc(vm: &Vm, o: ObjId) -> Arc<Module> {
    match wasm_object(&vm.heap, Value::obj(o)) {
        Some(WasmObject::Module(m)) => m.clone(),
        _ => panic!("the kind of a WebAssembly object"),
    }
}

// ---- The conversions of values ----

/// ToJSValue. The caller checked that the type has a JavaScript value.
fn to_js(vm: &mut Vm, bits: u64, ty: ValType) -> Value {
    match ty {
        ValType::I32 => Value::int(bits as i32),
        ValType::I64 => vm.new_bigint(BigInt::from_i64(bits as i64)),
        ValType::F32 => Value::num(f32::from_bits(bits as u32) as f64),
        ValType::F64 => Value::num(f64::from_bits(bits)),
        ValType::FuncRef => function_object(vm, bits),
        ValType::ExternRef => reference_value(bits),
        ValType::V128 | ValType::ExnRef => Value::UNDEFINED,
    }
}

/// ToWebAssemblyValue for a value that needs no call of a script.
#[inline]
fn direct(v: Value, ty: ValType) -> Option<u64> {
    match ty {
        ValType::I32 => v.as_int().map(|i| i as u32 as u64),
        ValType::F64 => v.as_num().map(f64::to_bits),
        ValType::F32 => v.as_num().map(|n| (n as f32).to_bits() as u64),
        ValType::ExternRef => Some(value_reference(v)),
        _ => None,
    }
}

/// ToWebAssemblyValue.
fn to_wasm(vm: &mut Vm, v: Value, ty: ValType) -> JsResult<u64> {
    if let Some(bits) = direct(v, ty) {
        return Ok(bits);
    }
    Ok(match ty {
        ValType::I32 => vm.to_int32(v)? as u32 as u64,
        ValType::I64 => {
            let b = vm.to_bigint(v)?;
            vm.heap.bigint(b.as_big().expect("a BigInt")).to_u64_wrapping()
        }
        ValType::F32 => (vm.to_number(v)? as f32).to_bits() as u64,
        ValType::F64 => vm.to_number(v)?.to_bits(),
        ValType::FuncRef if v.is_null() => NULL,
        ValType::FuncRef => match exported(&vm.heap, v) {
            Some((o, i)) => func_ref(o, i),
            None => return vm.type_err("function-typed object must be null (if nullable) or a Wasm function object"),
        },
        _ => return vm.type_err("type incompatibility when transforming from/to JS"),
    })
}

/// DefaultValue.
fn default_bits(ty: ValType) -> u64 {
    match ty {
        ValType::ExternRef => value_reference(Value::UNDEFINED),
        _ => 0,
    }
}

/// A script cannot get or give a value of this type.
fn hidden(ty: &ValType) -> bool {
    matches!(ty, ValType::V128 | ValType::ExnRef)
}

// ---- The functions ----

/// The instance and the index in the data of a function object.
fn function_data(heap: &Heap, v: Value) -> Option<(ObjId, u32)> {
    match &heap.obj(v.as_obj()?).kind {
        ObjectKind::NativeClosure { data, .. } => Some((data.first()?.as_obj()?, data.get(1)?.as_int()? as u32)),
        _ => None,
    }
}

/// The instance and the index of an exported function. `None` for another value. The list of the instance decides: other
/// native functions can have data that look the same.
fn exported(heap: &Heap, v: Value) -> Option<(ObjId, u32)> {
    let (o, i) = function_data(heap, v)?;
    match wasm_object(heap, Value::obj(o))? {
        WasmObject::Instance(Some(inst)) if inst.funcs.get(&i).copied() == v.as_obj() => Some((o, i)),
        _ => None,
    }
}

/// The function object for a reference. A function has one object.
fn function_object(vm: &mut Vm, bits: u64) -> Value {
    let Some((o, index)) = func_parts(bits) else { return Value::NULL };
    if let Some(f) = instance(&vm.heap, o).funcs.get(&index) {
        return Value::obj(*f);
    }
    let arity = instance(&vm.heap, o).module.func_type(index).params.len() as u32;
    let realm = vm.heap.obj(o).realm;
    let f = vm.in_realm(realm, |vm| {
        let name = vm.str(&index.to_string());
        vm.make_function(realm, ObjectKind::NativeClosure { func: call_exported, data: vec![Value::obj(o), Value::int(index as i32)] }, arity, name)
    });
    let funcs = &mut instance_mut(&mut vm.heap, o).funcs;
    let before = funcs.capacity();
    funcs.insert(index, f);
    let grown = funcs.capacity() - before;
    vm.heap.charge(grown * 12);
    Value::obj(f)
}

/// The code of each exported function ("call an Exported Function").
fn call_exported(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some((o, index)) = function_data(&vm.heap, vm.callee) else { return vm.type_err("Illegal invocation") };
    let module = instance(&vm.heap, o).module.clone();
    let ty = module.func_type(index);
    if ty.params.iter().chain(&ty.results).any(hidden) {
        return vm.type_err("type incompatibility when transforming from/to JS");
    }
    vm.wasm_stack(&[])?;
    let base = vm.wasm.top;
    let n = ty.params.len();
    if base + n.max(ty.results.len()) > vm.wasm.slots.len() {
        return vm.wasm_overflow();
    }
    // The conversion of an argument can call a script, and that script can call a function of WebAssembly. Thus the
    // arguments go to the stack after the last conversion.
    let simple = ty.params.iter().enumerate().all(|(i, t)| match direct(arg(args, i), *t) {
        Some(bits) => {
            vm.wasm.slots[base + i] = bits;
            true
        }
        None => false,
    });
    if !simple {
        let mut bits = Vec::with_capacity(n);
        for (i, t) in ty.params.iter().enumerate() {
            bits.push(to_wasm(vm, arg(args, i), *t)?);
        }
        // A script can have freed the stack: a collection does this when no function runs.
        vm.wasm_stack(&[])?;
        vm.wasm.slots[base..base + n].copy_from_slice(&bits);
    }
    if index < module.imported_funcs {
        interp::call_outside(vm, o, index, base)?;
    } else {
        interp::call(vm, o, index, base)?;
    }
    match *ty.results {
        [] => Ok(Value::UNDEFINED),
        [t] => Ok(to_js(vm, vm.wasm.slots[base], t)),
        _ => {
            let bits = vm.wasm.slots[base..base + ty.results.len()].to_vec();
            let values = bits.iter().zip(&ty.results).map(|(b, t)| to_js(vm, *b, *t)).collect();
            Ok(Value::obj(vm.new_array(values)))
        }
    }
}

/// Run a host function: call the import `func` of an instance. The arguments are in the slots from `at`, and the results
/// go there.
pub(crate) fn call_host(vm: &mut Vm, f: Value, o: ObjId, func: u32, at: usize) -> JsResult<()> {
    let module = instance(&vm.heap, o).module.clone();
    let ty = module.func_type(func);
    if ty.params.iter().chain(&ty.results).any(hidden) {
        return vm.type_err("type incompatibility when transforming from/to JS");
    }
    let args: Vec<Value> = ty.params.iter().enumerate().map(|(i, t)| to_js(vm, vm.wasm.slots[at + i], *t)).collect();
    let r = vm.call(f, Value::UNDEFINED, &args)?;
    match *ty.results {
        [] => {}
        [t] => {
            let bits = to_wasm(vm, r, t)?;
            vm.wasm.slots[at] = bits;
        }
        _ => {
            let mut values = Vec::new();
            if !r.is_object() {
                return vm.type_err("multi-return value must be iterable");
            }
            vm.iterate(r, &mut |_, v| {
                values.push(v);
                Ok(())
            })?;
            if values.len() != ty.results.len() {
                return vm.type_err("multi-return length mismatch");
            }
            let mut bits = Vec::with_capacity(values.len());
            for (v, t) in values.iter().zip(&ty.results) {
                bits.push(to_wasm(vm, *v, *t)?);
            }
            vm.wasm.slots[at..at + bits.len()].copy_from_slice(&bits);
        }
    }
    Ok(())
}

// ---- Modules ----

/// Make a module object for a validated module.
pub(crate) fn new_module(vm: &mut Vm, m: Arc<Module>) -> Value {
    namespace(vm);
    Value::obj(new_object(vm, "WasmModulePrototype", WasmObject::Module(m)))
}

pub(crate) fn module_of_bytes(vm: &mut Vm, bytes: Vec<u8>) -> JsResult<Value> {
    match parse(vm, bytes)? {
        Ok(m) => Ok(new_module(vm, Arc::new(m))),
        Err(e) => {
            namespace(vm);
            throw(vm, COMPILE, &e.to_string())
        }
    }
}

/// Decode and validate the bytes in `source`. `api` is the start of the messages.
fn compile_source(vm: &mut Vm, source: Value, api: &str) -> JsResult<Arc<Module>> {
    let Some(bytes) = source_bytes(vm, source)? else { return vm.type_err(&format!("{api}: Argument 0 must be a buffer source")) };
    if let Some(hook) = vm.wasm_compile_hook {
        if let Err(message) = hook(vm) {
            return throw(vm, COMPILE, &format!("{api}: {message}"));
        }
    }
    if bytes.is_empty() {
        return throw(vm, COMPILE, &format!("{api}: BufferSource argument is empty"));
    }
    match parse(vm, bytes)? {
        Ok(m) => Ok(Arc::new(m)),
        Err(e) => throw(vm, COMPILE, &format!("{api}: {e}")),
    }
}

/// Decode and validate a module. The work counts as steps.
fn parse(vm: &mut Vm, bytes: Vec<u8>) -> JsResult<WasmResult<Module>> {
    vm.tick(bytes.len() as u64)?;
    let mut work = 0;
    let m = Module::parse(bytes.into(), vm.heap.room(), &mut work);
    vm.tick(work / 4)?;
    Ok(m)
}

fn module_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let proto = ctor_proto(vm, "Module", "WasmModulePrototype")?;
    if let Some(ObjectKind::ArrayBuffer(b)) = arg(args, 0).as_obj().map(|o| &vm.heap.obj(o).kind) {
        let n = b.len();
        vm.make_room(n * 2, &[Value::obj(proto)]);
    }
    let m = compile_source(vm, arg(args, 0), "WebAssembly.Module()")?;
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Module(m))))))
}

fn validate(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(bytes) = source_bytes(vm, arg(args, 0))? else { return vm.type_err("WebAssembly.validate(): Argument 0 must be a buffer source") };
    let ok = parse(vm, bytes)?.is_ok();
    Ok(Value::bool(ok))
}

fn kind_name(k: ExportKind) -> &'static str {
    match k {
        ExportKind::Func => "function",
        ExportKind::Table => "table",
        ExportKind::Memory => "memory",
        ExportKind::Global => "global",
        ExportKind::Tag => "tag",
    }
}

/// An array of objects with string properties.
fn descriptors<'a>(vm: &mut Vm, items: impl Iterator<Item = Vec<(&'static str, &'a str)>>) -> JsResult<Value> {
    let mut list = Vec::new();
    for item in items {
        vm.tick(8)?;
        let o = vm.new_object();
        for (name, text) in item {
            let v = vm.str(text);
            vm.data(o, name, v, WEC);
        }
        list.push(Value::obj(o));
    }
    Ok(Value::obj(vm.new_array(list)))
}

fn module_exports(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = module_of(vm, arg(args, 0), "WebAssembly.Module.exports(): Argument 0 must be")?;
    let m = module_arc(vm, o);
    descriptors(vm, m.exports.iter().map(|e| vec![("name", &*e.name), ("kind", kind_name(e.kind))]))
}

fn module_imports(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = module_of(vm, arg(args, 0), "WebAssembly.Module.imports(): Argument 0 must be")?;
    let m = module_arc(vm, o);
    descriptors(vm, m.imports.iter().map(|i| vec![("module", &*i.module), ("name", &*i.name), ("kind", i.ty.kind())]))
}

fn module_custom_sections(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = module_of(vm, arg(args, 0), "WebAssembly.Module.customSections(): Argument 0 must be")?;
    let m = module_arc(vm, o);
    if arg(args, 1).is_undefined() {
        return vm.type_err("WebAssembly.Module.customSections(): Argument 1 is required");
    }
    let name = vm.to_str(args[1])?.as_str().expect("a string");
    let name = vm.heap.str_data(name).clone();
    let mut list = Vec::new();
    for (n, range) in &m.customs {
        vm.tick(1)?;
        if n.encode_utf16().eq(name.iter().copied()) {
            list.push(Value::obj(vm.new_array_buffer(&m.bytes[range.clone()])?));
        }
    }
    Ok(Value::obj(vm.new_array(list)))
}

// ---- Instances ----

/// Read the imports of a module from an object. The result has one value for each import, and each value has the right
/// kind. `instantiate_module` compares the types.
fn read_imports(vm: &mut Vm, m: &Module, imports: Value, api: &str) -> JsResult<Vec<Value>> {
    if m.imports.is_empty() {
        return Ok(Vec::new());
    }
    let Some(object) = imports.as_obj() else { return vm.type_err(&format!("{api}: Imports argument must be present and must be an object")) };
    let mut values = Vec::new();
    for (i, import) in m.imports.iter().enumerate() {
        vm.tick(4)?;
        let place = || {
            let _ = vm;
            format!("{api}: Import #{i} \"{}\"", import.module)
        };
        let k = vm.key(&import.module);
        let from = vm.get(object, k, imports)?;
        let Some(o) = from.as_obj() else {
            let text = place();
            return vm.type_err(&format!("{text}: module is not an object or function"));
        };
        let k = vm.key(&import.name);
        let v = vm.get(o, k, from)?;
        let w = wasm_object(&vm.heap, v);
        let problem = match import.ty {
            ExternType::Func(_) if !vm.is_callable(v) => "function import requires a callable",
            ExternType::Table(_) if !matches!(w, Some(WasmObject::Table(_))) => "table import requires a WebAssembly.Table",
            ExternType::Memory(_) if !matches!(w, Some(WasmObject::Memory(_))) => "memory import must be a WebAssembly.Memory object",
            ExternType::Tag(_) if !matches!(w, Some(WasmObject::Tag(_))) => "tag import requires a WebAssembly.Tag",
            ExternType::Global(g) if !matches!(w, Some(WasmObject::Global(_))) => match g.ty {
                _ if g.mutable => "imported mutable global must be a WebAssembly.Global object",
                ValType::I64 if !v.is_bigint() => "global import must be a BigInt",
                ValType::I32 | ValType::F32 | ValType::F64 if !v.is_number() => "global import must be a number, valid Wasm reference, or WebAssembly.Global object",
                ValType::FuncRef if !v.is_null() && exported(&vm.heap, v).is_none() => {
                    "imported funcref global must be null or WebAssembly function object"
                }
                ValType::V128 | ValType::ExnRef => "global import must be a WebAssembly.Global object",
                _ => "",
            },
            _ => "",
        };
        if !problem.is_empty() {
            let text = place();
            return throw(vm, LINK, &format!("{text} \"{}\": {problem}", import.name));
        }
        values.push(v);
    }
    Ok(values)
}

fn new_memory(vm: &mut Vm, l: Limits, proto: ObjId, api: &str) -> JsResult<ObjId> {
    let len = l.min as usize * PAGE;
    let message = format!("{api}: Out of memory: Cannot allocate Wasm memory for new instance");
    if len as f64 > arraybuffer::MAX_BYTES {
        return vm.range_err(&message);
    }
    vm.heap_room(len, &message)?;
    let mut data = Vec::new();
    if data.try_reserve_exact(len).is_err() {
        return vm.range_err(&message);
    }
    data.resize(len, 0);
    vm.heap.charge(data.capacity());
    vm.tick(len as u64 / 64)?;
    let buffer = arraybuffer::new_wasm_buffer(vm, data, None);
    Ok(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Memory(Memory { buffer, max: l.max })))))
}

fn new_table(vm: &mut Vm, ty: ValType, l: Limits, init: u64, proto: ObjId, api: &str) -> JsResult<ObjId> {
    let message = format!("{api}: Out of memory: Cannot allocate the table");
    if l.min > MAX_TABLE_SIZE {
        return vm.range_err(&message);
    }
    vm.heap_room(l.min as usize * 8, &message)?;
    vm.tick(l.min as u64 / 8)?;
    let elems = vec![init; l.min as usize];
    Ok(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Table(Table { ty, elems, max: l.max })))))
}

/// Instantiate a module with the values of `read_imports`, and make the instance object with the prototype `proto`.
fn instantiate_module(vm: &mut Vm, module_object: ObjId, imports: &[Value], proto: ObjId, api: &str) -> JsResult<Value> {
    namespace(vm);
    let m = module_arc(vm, module_object);
    let m = &*m;
    let need = m.memories.iter().map(|l| l.min as usize * PAGE).sum::<usize>() + m.tables.iter().map(|t| t.ty.limits.min as usize * 8).sum::<usize>();
    let held: Vec<Value> = imports.iter().copied().chain([Value::obj(module_object), Value::obj(proto)]).collect();
    vm.make_room(need, &held);
    vm.tick((m.imports.len() + m.globals.len() + m.tables.len() + m.exports.len()) as u64)?;
    vm.heap_room((m.global_slots as usize + m.imports.len() * 4) * 8 + m.exports.len() * 64, "Out of memory: the module is too large")?;

    // The imports. The objects of the imported globals go into `global_objects`.
    let mut funcs = Vec::new();
    let (mut tables, mut memories, mut cells, mut tags) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut globals = vec![0u64; m.global_slots as usize];
    let mut global_objects: Vec<Option<ObjId>> = vec![None; m.globals.len()];
    let mut next_global = 0;
    for (import, v) in m.imports.iter().zip(imports) {
        let o = v.as_obj();
        let ok = match import.ty {
            ExternType::Func(t) => match exported(&vm.heap, *v) {
                Some((o, i)) => {
                    let same = instance(&vm.heap, o).module.func_type(i) == &m.types[t as usize];
                    funcs.push(FuncImport::Wasm(o, i));
                    same
                }
                None => {
                    funcs.push(FuncImport::Host(*v));
                    true
                }
            },
            ExternType::Table(t) => {
                let o = o.expect("a table");
                let have = table(&vm.heap, o);
                tables.push(o);
                have.ty == t.elem && t.limits.accept(have.elems.len() as u32, have.max)
            }
            ExternType::Memory(l) => {
                let o = o.expect("a memory");
                let have = memory(&vm.heap, o);
                memories.push(o);
                l.accept((buf(&vm.heap, have.buffer).data.len() / PAGE) as u32, have.max)
            }
            ExternType::Tag(t) => {
                let o = o.expect("a tag");
                tags.push(o);
                tag(&vm.heap, o).params == m.types[t as usize].params
            }
            ExternType::Global(t) => {
                let g = &m.globals[next_global];
                next_global += 1;
                if let Some(WasmObject::Global(have)) = wasm_object(&vm.heap, *v) {
                    let (ty, bits) = (have.ty, have.bits);
                    global_objects[next_global - 1] = o;
                    if g.cell.is_some() {
                        cells.extend(o);
                    } else {
                        globals[g.slot as usize] = bits[0];
                        if t.ty == ValType::V128 && ty.ty == ValType::V128 {
                            globals[g.slot as usize + 1] = bits[1];
                        }
                    }
                    ty == t
                } else {
                    // The value is a number, a BigInt, or a reference: the conversion calls no script.
                    globals[g.slot as usize] = to_wasm(vm, *v, t.ty)?;
                    true
                }
            }
        };
        if !ok {
            let text = format!("{api}: Import \"{}\" \"{}\": the {} has an incompatible type", import.module, import.name, import.ty.kind());
            return throw(vm, LINK, &text);
        }
    }

    // The items of the module. The tables and the globals get their values when the instance is there.
    let (table_proto, memory_proto) = (vm.realm.intrinsics["WasmTablePrototype"], vm.realm.intrinsics["WasmMemoryPrototype"]);
    for t in &m.tables[m.imported_tables as usize..] {
        tables.push(new_table(vm, t.ty.elem, t.ty.limits, NULL, table_proto, api)?);
    }
    for l in &m.memories[m.imported_memories as usize..] {
        memories.push(new_memory(vm, *l, memory_proto, api)?);
    }
    for g in &m.globals[m.imported_globals as usize..] {
        if g.cell.is_some() {
            cells.push(new_object(vm, "WasmGlobalPrototype", WasmObject::Global(Global { ty: g.ty, bits: [0; 2] })));
        }
    }
    for t in &m.tags[m.imported_tags as usize..] {
        let params = m.types[*t as usize].params.clone();
        tags.push(new_object(vm, "WasmTagPrototype", WasmObject::Tag(Tag { params, js: false })));
    }
    let inst = Instance {
        module: module_arc(vm, module_object),
        module_object,
        exports: Value::UNDEFINED,
        imports: funcs.into(),
        tables: tables.into(),
        memories: memories.into(),
        cells: cells.into(),
        tags: tags.into(),
        globals: globals.into(),
        funcs: Default::default(),
        dropped_data: vec![false; m.data.len()].into(),
        dropped_elems: vec![false; m.elems.len()].into(),
    };
    let id = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Instance(Some(Box::new(inst))))));

    for g in &m.globals[m.imported_globals as usize..] {
        let Some(init) = &g.init else { continue };
        let [a, b] = interp::constant(&vm.heap, instance(&vm.heap, id), id, init);
        match g.cell {
            Some(c) => {
                let o = instance(&vm.heap, id).cells[c as usize];
                global_mut(&mut vm.heap, o).bits = [a, b];
            }
            None => {
                let globals = &mut instance_mut(&mut vm.heap, id).globals;
                globals[g.slot as usize] = a;
                if g.ty.ty == ValType::V128 {
                    globals[g.slot as usize + 1] = b;
                }
            }
        }
    }
    for (i, t) in m.tables.iter().enumerate() {
        let Some(init) = &t.init else { continue };
        let [v, _] = interp::constant(&vm.heap, instance(&vm.heap, id), id, init);
        let o = instance(&vm.heap, id).tables[i];
        vm.tick(t.ty.limits.min as u64 / 8)?;
        table_mut(&mut vm.heap, o).elems.fill(v);
    }
    make_exports(vm, m, id, global_objects)?;

    for (i, e) in m.elems.iter().enumerate() {
        vm.tick(e.items.len() as u64 + 1)?;
        if let Mode::Active(t, offset) = &e.mode {
            let inst = instance(&vm.heap, id);
            let at = interp::constant(&vm.heap, inst, id, offset)[0] as u32 as usize;
            let o = inst.tables[*t as usize];
            let size = table(&vm.heap, o).elems.len();
            if at + e.items.len() > size {
                return throw(vm, RUNTIME, &format!("{api}: table initializer {i}: table index is out of bounds (offset {at} + size {} > {size})", e.items.len()));
            }
            for k in 0..e.items.len() {
                let inst = instance(&vm.heap, id);
                let v = match &e.items {
                    ElemItems::Funcs(f) => interp::function(inst, id, f[k]),
                    ElemItems::Exprs(x) => interp::constant(&vm.heap, inst, id, &x[k])[0],
                };
                table_mut(&mut vm.heap, o).elems[at + k] = v;
            }
        }
        if !matches!(e.mode, Mode::Passive) {
            instance_mut(&mut vm.heap, id).dropped_elems[i] = true;
        }
    }
    for (i, d) in m.data.iter().enumerate() {
        let Mode::Active(memory_index, offset) = &d.mode else { continue };
        vm.tick(d.bytes.len() as u64 / 64 + 1)?;
        let inst = instance(&vm.heap, id);
        let at = interp::constant(&vm.heap, inst, id, offset)[0] as u32 as usize;
        let buffer = memory(&vm.heap, inst.memories[*memory_index as usize]).buffer;
        let data = &mut buf_mut(&mut vm.heap, buffer).data;
        let size = data.len();
        match data.get_mut(at..at + d.bytes.len()) {
            Some(to) => to.copy_from_slice(&m.bytes[d.bytes.clone()]),
            None => return throw(vm, RUNTIME, &format!("{api}: data segment {i} is out of bounds (offset {at} + size {} > memory size {size})", d.bytes.len())),
        }
        instance_mut(&mut vm.heap, id).dropped_data[i] = true;
    }
    if let Some(start) = m.start {
        vm.wasm_stack(&[Value::obj(id)])?;
        let (o, i) = func_parts(interp::function(instance(&vm.heap, id), id, start)).expect("a function");
        let base = vm.wasm.top;
        interp::call_outside(vm, o, i, base)?;
    }
    Ok(Value::obj(id))
}

/// Make the frozen object with the exports.
fn make_exports(vm: &mut Vm, m: &Module, id: ObjId, mut global_objects: Vec<Option<ObjId>>) -> JsResult<()> {
    let exports = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    instance_mut(&mut vm.heap, id).exports = Value::obj(exports);
    for e in &m.exports {
        vm.tick(4)?;
        let i = e.index as usize;
        let inst = instance(&vm.heap, id);
        let v = match e.kind {
            ExportKind::Func => {
                let bits = interp::function(inst, id, e.index);
                function_object(vm, bits)
            }
            ExportKind::Table => Value::obj(inst.tables[i]),
            ExportKind::Memory => Value::obj(inst.memories[i]),
            ExportKind::Tag => Value::obj(inst.tags[i]),
            ExportKind::Global => {
                let g = &m.globals[i];
                let o = match (g.cell, global_objects[i]) {
                    (Some(c), _) => inst.cells[c as usize],
                    (None, Some(o)) => o,
                    (None, None) => {
                        let bits = interp::global_value(&vm.heap, inst, e.index);
                        new_object(vm, "WasmGlobalPrototype", WasmObject::Global(Global { ty: g.ty, bits }))
                    }
                };
                global_objects[i] = Some(o);
                Value::obj(o)
            }
        };
        let k = vm.key(&e.name);
        vm.heap.add_prop(exports, k, ENUMERABLE, v, Value::UNDEFINED);
    }
    vm.heap.obj_mut(exports).extensible = false;
    Ok(())
}

/// The argument with the imports: `undefined` or an object.
fn check_imports(vm: &mut Vm, v: Value, api: &str) -> JsResult<()> {
    if v.is_undefined() || v.is_object() {
        return Ok(());
    }
    vm.type_err(&format!("{api}: Argument 1 must be an object"))
}

fn instance_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Instance()";
    let proto = ctor_proto(vm, "Instance", "WasmInstancePrototype")?;
    let module = module_of(vm, arg(args, 0), "WebAssembly.Instance(): Argument 0 must be")?;
    check_imports(vm, arg(args, 1), API)?;
    let m = module_arc(vm, module);
    let values = read_imports(vm, &m, arg(args, 1), API)?;
    instantiate_module(vm, module, &values, proto, API)
}

fn instance_exports(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = instance_of(vm, this, "WebAssembly.Instance.exports: Receiver is not")?;
    Ok(instance(&vm.heap, o).exports)
}

// ---- The functions that give a promise ----

const COMPILE_API: &str = "WebAssembly.compile()";
const INSTANTIATE_API: &str = "WebAssembly.instantiate()";
const COMPILE_STREAMING: &str = "WebAssembly.compileStreaming()";
const INSTANTIATE_STREAMING: &str = "WebAssembly.instantiateStreaming()";

/// A promise that has the result `r`. An error that a script cannot catch ends the call.
fn settled(vm: &mut Vm, r: JsResult<Value>) -> JsResult<ObjId> {
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    let p = new_promise(vm);
    match r {
        Ok(v) => resolve_promise(vm, p, v)?,
        Err(e) => settle(vm, p, 2, e),
    }
    Ok(p)
}

/// The promise for the result of `f` with the result of `p`. The engine calls `f` in a job.
fn then(vm: &mut Vm, p: ObjId, f: NativeFn, data: Vec<Value>) -> JsResult<Value> {
    let f = vm.make_native_closure("", 1, f, data);
    let c = promise_ctor_value(vm);
    let cap = new_capability(vm, c)?;
    perform_then(vm, p, f, Value::UNDEFINED, Some(cap));
    Ok(cap.0)
}

fn compile(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    // The bytes are read now: a script can change the buffer after the call.
    let r = compile_source(vm, arg(args, 0), COMPILE_API).map(|m| new_module(vm, m));
    Ok(Value::obj(settled(vm, r)?))
}

fn instantiate(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (source, imports) = (arg(args, 0), arg(args, 1));
    if let Err(e) = check_imports(vm, imports, INSTANTIATE_API) {
        return Ok(Value::obj(settled(vm, Err(e))?));
    }
    if let Some(WasmObject::Module(m)) = wasm_object(&vm.heap, source) {
        let m = m.clone();
        return match read_imports(vm, &m, imports, INSTANTIATE_API) {
            Ok(values) => {
                let p = settled(vm, Ok(Value::UNDEFINED))?;
                then(vm, p, instantiate_later, [source].into_iter().chain(values).collect())
            }
            Err(e) => Ok(Value::obj(settled(vm, Err(e))?)),
        };
    }
    let r = compile_source(vm, source, INSTANTIATE_API).map(|m| new_module(vm, m));
    let p = settled(vm, r)?;
    then(vm, p, instantiate_compiled, vec![imports, Value::FALSE])
}

/// The job of `instantiate` for a module object. The data are the module object and the imports.
fn instantiate_later(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let proto = vm.realm.intrinsics["WasmInstancePrototype"];
    instantiate_module(vm, data[0].as_obj().expect("a module"), &data[1..], proto, INSTANTIATE_API)
}

/// The job of `instantiate` and `instantiateStreaming` after the compilation. The data are the import object and whether
/// the bytes came from a stream.
fn instantiate_compiled(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let api = if data[1] == Value::TRUE { INSTANTIATE_STREAMING } else { INSTANTIATE_API };
    let module = module_of(vm, arg(args, 0), api)?;
    let m = module_arc(vm, module);
    let values = read_imports(vm, &m, data[0], api)?;
    let proto = vm.realm.intrinsics["WasmInstancePrototype"];
    let i = instantiate_module(vm, module, &values, proto, api)?;
    let o = vm.new_object();
    vm.data(o, "module", Value::obj(module), WEC);
    vm.data(o, "instance", i, WEC);
    Ok(Value::obj(o))
}

/// The promise for the module whose bytes the host reads from `source` (`Vm::set_wasm_source_hook`).
fn compile_stream(vm: &mut Vm, source: Value, instantiates: bool) -> JsResult<Value> {
    let hook = vm.wasm_source_hook.expect("the hook of the host");
    let r = hook(vm, source);
    let p = settled(vm, r)?;
    then(vm, p, compile_received, vec![Value::bool(instantiates)])
}

/// The job that compiles the bytes of a stream.
fn compile_received(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let api = if data[0] == Value::TRUE { INSTANTIATE_STREAMING } else { COMPILE_STREAMING };
    let m = compile_source(vm, arg(args, 0), api)?;
    Ok(new_module(vm, m))
}

fn compile_streaming(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    compile_stream(vm, arg(args, 0), false)
}

fn instantiate_streaming(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if let Err(e) = check_imports(vm, arg(args, 1), INSTANTIATE_STREAMING) {
        return Ok(Value::obj(settled(vm, Err(e))?));
    }
    let p = compile_stream(vm, arg(args, 0), true)?;
    then(vm, p.as_obj().expect("a promise"), instantiate_compiled, vec![arg(args, 1), Value::TRUE])
}

// ---- Memories ----

fn memory_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Memory()";
    let proto = ctor_proto(vm, "Memory", "WasmMemoryPrototype")?;
    let Some(d) = arg(args, 0).as_obj() else { return vm.type_err("WebAssembly.Memory(): Argument 0 must be a memory descriptor") };
    check_address(vm, d, API)?;
    let l = limits(vm, d, API, MAX_PAGES, MAX_PAGES)?;
    if let Some(v) = member(vm, d, "shared")? {
        if vm.to_boolean(v) {
            return vm.type_err("WebAssembly.Memory(): shared memories (threads) are not implemented");
        }
    }
    vm.make_room(l.min as usize * PAGE, &[Value::obj(proto)]);
    Ok(Value::obj(new_memory(vm, l, proto, API)?))
}

fn memory_grow(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = memory_of(vm, this, "WebAssembly.Memory.grow(): Receiver is not")?;
    let n = unsigned(vm, arg(args, 0), "WebAssembly.Memory.grow(): Argument 0")?;
    vm.make_room((n as usize).min(MAX_PAGES as usize) * PAGE, &[]);
    let r = interp::grow_memory(vm, o, n);
    vm.tick(0)?;
    match r {
        Some(old) => Ok(Value::num(old as f64)),
        None => vm.range_err("WebAssembly.Memory.grow(): Maximum memory size exceeded"),
    }
}

fn memory_buffer(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = memory_of(vm, this, "WebAssembly.Memory.buffer: Receiver is not")?;
    Ok(Value::obj(memory(&vm.heap, o).buffer))
}

/// Give the bytes of the memory to a new buffer and detach the old one.
fn change_buffer(vm: &mut Vm, o: ObjId, max_len: Option<usize>) -> Value {
    let old = memory(&vm.heap, o).buffer;
    let data = std::mem::take(&mut buf_mut(&mut vm.heap, old).data);
    arraybuffer::detach(vm, old);
    let new = arraybuffer::new_wasm_buffer(vm, data, max_len);
    memory_mut(&mut vm.heap, o).buffer = new;
    Value::obj(new)
}

fn memory_fixed(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = memory_of(vm, this, "WebAssembly.Memory.toFixedLengthBuffer(): Receiver is not")?;
    let buffer = memory(&vm.heap, o).buffer;
    if buf(&vm.heap, buffer).max_len.is_none() {
        return Ok(Value::obj(buffer));
    }
    Ok(change_buffer(vm, o, None))
}

fn memory_resizable(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = memory_of(vm, this, "WebAssembly.Memory.toResizableBuffer(): Receiver is not")?;
    let m = memory(&vm.heap, o);
    let Some(max) = m.max else { return vm.type_err("WebAssembly.Memory.toResizableBuffer(): Memory must have a maximum") };
    let buffer = m.buffer;
    if buf(&vm.heap, buffer).max_len.is_some() {
        return Ok(Value::obj(buffer));
    }
    Ok(change_buffer(vm, o, Some(max as usize * PAGE)))
}

// ---- Tables ----

fn table_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Table()";
    let proto = ctor_proto(vm, "Table", "WasmTablePrototype")?;
    let Some(d) = arg(args, 0).as_obj() else { return vm.type_err("WebAssembly.Table(): Argument 0 must be a table descriptor") };
    let element = member(vm, d, "element")?.unwrap_or(Value::UNDEFINED);
    let ty = match value_type(vm, element)? {
        Some(t @ (ValType::FuncRef | ValType::ExternRef)) => t,
        _ => return vm.type_err("WebAssembly.Table(): Descriptor property 'element' must be a WebAssembly reference type"),
    };
    check_address(vm, d, API)?;
    let l = limits(vm, d, API, MAX_TABLE_SIZE, u32::MAX)?;
    let init = if arg(args, 1).is_undefined() { default_bits(ty) } else { element_value(vm, args[1], ty, "WebAssembly.Table(): Argument 2 is invalid for table")? };
    vm.make_room(l.min as usize * 8, &[Value::obj(proto), arg(args, 1)]);
    Ok(Value::obj(new_table(vm, ty, l, init, proto, API)?))
}

/// ToWebAssemblyValue for an element of a table.
fn element_value(vm: &mut Vm, v: Value, ty: ValType, what: &str) -> JsResult<u64> {
    if ty == ValType::FuncRef && !v.is_null() && exported(&vm.heap, v).is_none() {
        return vm.type_err(&format!("{what}: function-typed object must be null (if nullable) or a Wasm function object"));
    }
    to_wasm(vm, v, ty)
}

fn table_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = table_of(vm, this, "WebAssembly.Table.length: Receiver is not")?;
    Ok(Value::num(table(&vm.heap, o).elems.len() as f64))
}

fn table_grow(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = table_of(vm, this, "WebAssembly.Table.grow(): Receiver is not")?;
    let n = unsigned(vm, arg(args, 0), "WebAssembly.Table.grow(): Argument 0")?;
    let ty = table(&vm.heap, o).ty;
    let v = if args.len() < 2 { default_bits(ty) } else { element_value(vm, args[1], ty, "WebAssembly.Table.grow(): Argument 1 is invalid")? };
    let r = interp::grow_table(vm, o, n, v);
    vm.tick(0)?;
    match r {
        Some(old) => Ok(Value::num(old as f64)),
        None => vm.range_err(&format!("WebAssembly.Table.grow(): failed to grow table by {n}")),
    }
}

/// The element that a call of `get` or `set` names.
fn element_index(vm: &mut Vm, o: ObjId, v: Value, api: &str) -> JsResult<usize> {
    let i = unsigned(vm, v, &format!("{api}: Argument 0"))?;
    let t = table(&vm.heap, o);
    if i as usize >= t.elems.len() {
        let text = format!("{api}: invalid address {i} in {} table of size {}", t.ty.name(), t.elems.len());
        return vm.range_err(&text);
    }
    Ok(i as usize)
}

fn table_get(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Table.get()";
    let o = table_of(vm, this, "WebAssembly.Table.get(): Receiver is not")?;
    let ty = table(&vm.heap, o).ty;
    if hidden(&ty) {
        return vm.type_err("WebAssembly.Table.get(): a script cannot read an element of this type");
    }
    let i = element_index(vm, o, arg(args, 0), API)?;
    let bits = table(&vm.heap, o).elems[i];
    Ok(to_js(vm, bits, ty))
}

fn table_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Table.set()";
    let o = table_of(vm, this, "WebAssembly.Table.set(): Receiver is not")?;
    let ty = table(&vm.heap, o).ty;
    if hidden(&ty) {
        return vm.type_err("WebAssembly.Table.set(): a script cannot write an element of this type");
    }
    let i = element_index(vm, o, arg(args, 0), API)?;
    let v = if args.len() < 2 { default_bits(ty) } else { element_value(vm, args[1], ty, "WebAssembly.Table.set(): Argument 1 is invalid for table")? };
    // No conversion to a reference calls a script: the table has the same length.
    if let Some(e) = table_mut(&mut vm.heap, o).elems.get_mut(i) {
        *e = v;
    }
    Ok(Value::UNDEFINED)
}

// ---- Globals ----

fn global_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let proto = ctor_proto(vm, "Global", "WasmGlobalPrototype")?;
    let Some(d) = arg(args, 0).as_obj() else { return vm.type_err("WebAssembly.Global(): Argument 0 must be a global descriptor") };
    let mutable = member(vm, d, "mutable")?.is_some_and(|v| vm.to_boolean(v));
    let value = member(vm, d, "value")?.unwrap_or(Value::UNDEFINED);
    let Some(ty) = value_type(vm, value)? else { return vm.type_err("WebAssembly.Global(): Descriptor property 'value' must be a WebAssembly type") };
    if hidden(&ty) {
        return vm.type_err(&format!("WebAssembly.Global(): A global of type '{}' cannot be created in JavaScript", ty.name()));
    }
    let bits = if arg(args, 1).is_undefined() { default_bits(ty) } else { element_value(vm, args[1], ty, "WebAssembly.Global()")? };
    let g = Global { ty: GlobalType { ty, mutable }, bits: [bits, 0] };
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Global(g))))))
}

fn global_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = global_of(vm, this, "get WebAssembly.Global.value: Receiver is not")?;
    let g = global(&vm.heap, o);
    let (ty, bits) = (g.ty.ty, g.bits[0]);
    if hidden(&ty) {
        return vm.type_err("get WebAssembly.Global.value: a script cannot read a value of this type");
    }
    Ok(to_js(vm, bits, ty))
}

fn global_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = global_of(vm, this, "set WebAssembly.Global.value: Receiver is not")?;
    let GlobalType { ty, mutable } = global(&vm.heap, o).ty;
    if !mutable {
        return vm.type_err("set WebAssembly.Global.value: Can't set the value of an immutable global.");
    }
    if hidden(&ty) {
        return vm.type_err("set WebAssembly.Global.value: a script cannot write a value of this type");
    }
    let bits = to_wasm(vm, arg(args, 0), ty)?;
    global_mut(&mut vm.heap, o).bits[0] = bits;
    Ok(Value::UNDEFINED)
}

// ---- Tags and exceptions ----

fn tag_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let proto = ctor_proto(vm, "Tag", "WasmTagPrototype")?;
    let Some(d) = arg(args, 0).as_obj() else { return vm.type_err("WebAssembly.Tag(): Argument 0 must be a tag type") };
    let Some(list) = member(vm, d, "parameters")?.filter(|v| v.is_object()) else {
        return vm.type_err("WebAssembly.Tag(): Argument 0 must be a tag type with 'parameters'");
    };
    let mut params = Vec::new();
    vm.iterate(list, &mut |vm, v| {
        let i = params.len();
        match value_type(vm, v)? {
            _ if i as u32 >= MAX_PARAMS => vm.type_err("WebAssembly.Tag(): Argument 0 contains too many parameters"),
            Some(t) => {
                params.push(t);
                Ok(())
            }
            None => vm.type_err(&format!("WebAssembly.Tag(): Argument 0 parameter type at index #{i} must be a value type")),
        }
    })?;
    let t = Tag { params: params.into(), js: false };
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Tag(t))))))
}

/// The object for an exception that an instruction throws.
pub(crate) fn new_exception(vm: &mut Vm, tag: ObjId, types: Box<[ValType]>, values: Box<[u64]>) -> Value {
    namespace(vm);
    Value::obj(new_object(vm, "WasmExceptionPrototype", WasmObject::Exception(Exception { tag, types, values, stack: Value::UNDEFINED })))
}

fn exception_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Exception()";
    let proto = ctor_proto(vm, "Exception", "WasmExceptionPrototype")?;
    let t = tag_of(vm, arg(args, 0), "WebAssembly.Exception(): Argument 0 must be")?;
    if tag(&vm.heap, t).js {
        return vm.type_err("WebAssembly.Exception(): Argument 0 cannot be WebAssembly.JSTag");
    }
    if !arg(args, 1).is_object() {
        return vm.type_err("WebAssembly.Exception(): Exception values must be an iterable object");
    }
    let mut payload = Vec::new();
    vm.iterate(args[1], &mut |vm, v| {
        payload.push(v);
        if payload.len() > MAX_PARAMS as usize {
            return vm.type_err(&format!("{API}: Number of exception values does not match signature length"));
        }
        Ok(())
    })?;
    let options = arg(args, 2);
    let trace = match options.as_obj() {
        Some(o) => member(vm, o, "traceStack")?.is_some_and(|v| vm.to_boolean(v)),
        None if options.is_nullish() => false,
        None => return vm.type_err("WebAssembly.Exception(): Argument 2 is not an object"),
    };
    let types = tag(&vm.heap, t).params.clone();
    if types.len() != payload.len() {
        return vm.type_err(&format!("{API}: Number of exception values does not match signature length"));
    }
    if types.iter().any(hidden) {
        return vm.type_err(&format!("{API}: a script cannot give a value of this type"));
    }
    let mut values = Vec::with_capacity(types.len());
    for (v, ty) in payload.iter().zip(&types) {
        values.push(to_wasm(vm, *v, *ty)?);
    }
    let stack = if trace {
        let text = format!("Error{}", vm.current_stack());
        vm.str(&text)
    } else {
        Value::UNDEFINED
    };
    let e = Exception { tag: t, types, values: values.into(), stack };
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Wasm(Box::new(WasmObject::Exception(e))))))
}

fn exception_get_arg(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    const API: &str = "WebAssembly.Exception.getArg()";
    let o = exception_of(vm, this, "WebAssembly.Exception.getArg(): Receiver is not")?;
    let t = tag_of(vm, arg(args, 0), "WebAssembly.Exception.getArg(): Argument 0 must be")?;
    let i = unsigned(vm, arg(args, 1), "WebAssembly.Exception.getArg(): Index")? as usize;
    let e = exception(&vm.heap, o);
    if e.tag != t {
        return vm.type_err(&format!("{API}: First argument does not match the exception tag"));
    }
    let Some(ty) = e.types.get(i).copied() else { return vm.range_err(&format!("{API}: Index out of range")) };
    if hidden(&ty) {
        return vm.type_err(&format!("{API}: a script cannot read a value of this type"));
    }
    let bits = e.values[slots(&e.types[..i]) as usize];
    Ok(to_js(vm, bits, ty))
}

fn exception_is(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let o = exception_of(vm, this, "WebAssembly.Exception.is(): Receiver is not")?;
    let t = tag_of(vm, arg(args, 0), "WebAssembly.Exception.is(): Argument 0 must be")?;
    Ok(Value::bool(exception(&vm.heap, o).tag == t))
}

fn exception_stack(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = exception_of(vm, this, "WebAssembly.Exception.stack: Receiver is not")?;
    Ok(exception(&vm.heap, o).stack)
}
