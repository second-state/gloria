//! ShadowRealm (the ShadowRealm proposal): the constructor, `evaluate`, `importValue`, and wrapped functions.
//!
//! A ShadowRealm object holds the id of a realm that `Vm::create_realm` made. Only primitive values and
//! wrapped functions go across the boundary between the two realms. A wrapped function is a native closure
//! in the realm that receives it. It holds the target function.

use super::arg;
use super::promise::{new_capability, perform_then, promise_ctor_value};
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

/// ValidateShadowRealmObject. The result is the id of the realm.
fn this_realm(vm: &mut Vm, this: Value) -> JsResult<u16> {
    match this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(ObjectKind::ShadowRealm(id)) => Ok(*id),
        _ => vm.type_err("The method requires that 'this' be a ShadowRealm object"),
    }
}

fn shadow_realm_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Constructor ShadowRealm requires 'new'");
    }
    let default = vm.realm.intrinsics["ShadowRealmPrototype"];
    let proto = vm.proto_from_ctor(nt, default)?;
    let outer = (vm.heap.realm_id, crate::module::active_referrer(vm));
    let id = vm.create_realm()?;
    if let Some(modules) = vm.realm_modules(id) {
        modules.outer = Some(outer);
    }
    Ok(Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::ShadowRealm(id))))
}

/// An error of the other realm must not go across the boundary. The caller gets a TypeError of the current realm.
/// An error that JavaScript cannot catch stays as it is.
fn boundary_error<T>(vm: &mut Vm, what: &str) -> JsResult<T> {
    if vm.fatal.is_some() {
        return Err(Value::EMPTY);
    }
    vm.type_err(what)
}

/// CopyNameAndLength for a wrapped function `f` with the target `target`.
fn copy_name_and_length(vm: &mut Vm, f: ObjId, target: Value) -> JsResult<()> {
    let t = target.as_obj().unwrap();
    let mut len = 0.0;
    if vm.get_own_property(t, PropKey::Atom(vm.names.length))?.is_some() {
        let l = vm.get(t, PropKey::Atom(vm.names.length), target)?;
        if let Some(n) = l.as_num() {
            len = if n == f64::INFINITY {
                n
            } else if n == f64::NEG_INFINITY {
                0.0
            } else {
                vm.to_integer(l)?.max(0.0)
            };
        }
    }
    vm.heap.change_prop(f, PropKey::Atom(vm.names.length), CONFIGURABLE, Value::num(len), Value::UNDEFINED);
    let name = vm.get(t, PropKey::Atom(vm.names.name), target)?;
    let name = if name.is_string() { name } else { vm.str("") };
    vm.heap.change_prop(f, PropKey::Atom(vm.names.name), CONFIGURABLE, name, Value::UNDEFINED);
    Ok(())
}

/// GetWrappedValue. `realm` is the realm that receives the value. An error comes from the current realm.
fn get_wrapped_value(vm: &mut Vm, realm: u16, v: Value) -> JsResult<Value> {
    if !v.is_object() {
        return Ok(v);
    }
    if !vm.is_callable(v) {
        return vm.type_err("Only a primitive value or a callable object can go across the boundary of a ShadowRealm");
    }
    // WrappedFunctionCreate.
    let f = vm.in_realm(realm, |vm| vm.make_native_closure("", 0, wrapped_call, vec![v]));
    if copy_name_and_length(vm, f.as_obj().unwrap(), v).is_err() {
        return boundary_error(vm, "Cannot read the name and the length of the function for a ShadowRealm");
    }
    Ok(f)
}

/// The `[[Call]]` of a wrapped function. The current realm is the realm of the wrapped function.
fn wrapped_call(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let target = vm.callee_data()[0];
    let caller_realm = vm.heap.realm_id;
    let target_realm = vm.function_realm(target)?;
    let mut wrapped = Vec::with_capacity(args.len());
    for a in args {
        wrapped.push(get_wrapped_value(vm, target_realm, *a)?);
    }
    let wrapped_this = get_wrapped_value(vm, target_realm, this)?;
    match vm.call(target, wrapped_this, &wrapped) {
        Ok(v) => get_wrapped_value(vm, caller_realm, v),
        Err(_) => boundary_error(vm, "The function of the other realm threw an error"),
    }
}

/// ShadowRealm.prototype.evaluate ( sourceText ).
fn shadow_realm_evaluate(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    use crate::parser::{parse_script, ParseError};
    let eval_realm = this_realm(vm, this)?;
    let Some(s) = arg(args, 0).as_str() else { return vm.type_err("ShadowRealm.prototype.evaluate requires a string") };
    let src = vm.heap.str_to_rust(s);
    vm.ensure_can_compile(&src, crate::host::CodeMaker::ShadowRealm, false)?;
    let caller_realm = vm.heap.realm_id;
    // PerformShadowRealmEval. A parse error is a SyntaxError of the caller realm.
    let program = match parse_script(&src, false) {
        Ok(p) => p,
        Err(ParseError::Syntax { message, .. }) => return vm.throw(ErrorType::Syntax, &message),
        Err(ParseError::Unsupported(w)) => return vm.unsupported(&w),
    };
    // The code runs as an indirect eval: `var` makes a property of the global object, `let` and `const` are local.
    // An `import()` in the code has the referrer of the realm.
    let referrer = realm_referrer(vm, eval_realm);
    let old_referrer = std::mem::replace(&mut vm.heap.referrer, referrer);
    let old_origin = std::mem::replace(&mut vm.heap.origin, (0, 0, true));
    let proto = crate::compiler::compile_program(&mut vm.heap, &program, src.as_str().into(), true, crate::bytecode::Later::Script);
    vm.heap.origin = old_origin;
    vm.heap.referrer = old_referrer;
    let proto = match proto {
        Ok(p) => p,
        Err(w) => return vm.compile_failed(&w),
    };
    match vm.in_realm(eval_realm, |vm| vm.run_program(proto)) {
        Ok(v) => get_wrapped_value(vm, caller_realm, v),
        Err(_) => boundary_error(vm, "The code of the ShadowRealm threw an error"),
    }
}

/// The ExportGetter function of ShadowRealmImportValue. Its data is the export name.
fn export_getter(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let name = vm.callee_data()[0];
    let exports = arg(args, 0);
    let Some(ns) = exports.as_obj() else { return vm.type_err("The result of the import is not a module namespace object") };
    let key = vm.to_key(name)?;
    if vm.get_own_property(ns, key)?.is_none() {
        return vm.type_err("The module does not have the requested export");
    }
    let value = vm.get(ns, key, exports)?;
    let realm = vm.heap.realm_id;
    get_wrapped_value(vm, realm, value)
}

/// The referrer of the code of the realm of a ShadowRealm (`Modules::outer`).
fn realm_referrer(vm: &mut Vm, realm: u16) -> std::rc::Rc<str> {
    vm.realm_modules(realm).and_then(|m| m.outer.as_ref()).map(|(_, referrer)| referrer.clone()).unwrap_or_else(|| vm.heap.referrer.clone())
}

/// ShadowRealm.prototype.importValue ( specifier, exportName ).
fn shadow_realm_import_value(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let eval_realm = this_realm(vm, this)?;
    let specifier = vm.to_str(arg(args, 0))?;
    let export_name = arg(args, 1);
    if !export_name.is_string() {
        return vm.type_err("ShadowRealm.prototype.importValue requires a string as the export name");
    }
    // The import runs in the realm of the ShadowRealm. That realm has its own module records. The referrer is the
    // realm (ShadowRealmImportValue): the host gets the referrer of the code that made the ShadowRealm.
    let referrer = realm_referrer(vm, eval_realm);
    let inner = vm.in_realm(eval_realm, |vm| crate::module::import_call(vm, &referrer, specifier, None, crate::ast::ImportPhase::Evaluation))?;
    let on_fulfilled = vm.make_native_closure("", 1, export_getter, vec![export_name]);
    let on_rejected = vm.realm.thrower;
    let cap = new_capability(vm, promise_ctor_value(vm))?;
    perform_then(vm, inner.as_obj().unwrap(), on_fulfilled, on_rejected, Some(cap));
    Ok(cap.0)
}

pub fn install(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.realm.intrinsics.insert("ShadowRealmPrototype", proto);
    vm.make_ctor("ShadowRealm", 0, shadow_realm_ctor, proto);
    vm.method(proto, "evaluate", 1, shadow_realm_evaluate);
    vm.method(proto, "importValue", 2, shadow_realm_import_value);
    let tag = vm.str("ShadowRealm");
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
}
