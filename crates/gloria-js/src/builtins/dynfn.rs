//! The constructors `GeneratorFunction`, `AsyncFunction`, and `AsyncGeneratorFunction`.
//! They are not properties of the global object. A program gets one from the `constructor` property of a function.
//!
//! Known debt: as for `Function`, the engine parses the parameters and the body as one text.
//! Thus a body that closes the function early does not throw a SyntaxError.

use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;

/// The constructors: the name, the start of the source text, and the key of the prototype in `Realm::intrinsics`.
/// `GeneratorFunction.prototype` is not in `intrinsics`. It is a field of the realm.
const KINDS: [(&str, &str, &str); 3] = [
    ("GeneratorFunction", "function*", ""),
    ("AsyncFunction", "async function", "AsyncFunctionPrototype"),
    ("AsyncGeneratorFunction", "async function*", "AsyncGeneratorFunctionPrototype"),
];

fn kind_proto(vm: &Vm, k: usize) -> ObjId {
    match KINDS[k].2 {
        "" => vm.realm.generator_function_proto,
        name => vm.realm.intrinsics[name],
    }
}

/// CreateDynamicFunction. `K` is an index into `KINDS`.
fn ctor<const K: usize>(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let callee = vm.callee;
    let mut params = Vec::new();
    for a in args.iter().take(args.len().saturating_sub(1)) {
        params.push(vm.to_rust_string(*a)?);
    }
    let body = match args.last() {
        Some(b) => vm.to_rust_string(*b)?,
        None => String::new(),
    };
    let src = format!("({} anonymous({}\n) {{\n{}\n}})", KINDS[K].1, params.join(","), body);
    let f = vm.eval_source(&src, false)?;
    // A subclass gives its own prototype to the new function.
    if !nt.is_undefined() && nt != callee {
        let default = kind_proto(vm, K);
        let proto = vm.proto_from_ctor(nt, default)?;
        if let Some(o) = f.as_obj() {
            vm.heap.set_proto(o, Value::obj(proto));
        }
    }
    Ok(f)
}

/// `function` is the `Function` constructor.
pub fn install(vm: &mut Vm, function: Value) {
    let ctors: [NativeFn; 3] = [ctor::<0>, ctor::<1>, ctor::<2>];
    for (k, func) in ctors.into_iter().enumerate() {
        let proto = kind_proto(vm, k);
        let c = vm.make_native(KINDS[k].0, 1, func, true);
        vm.heap.set_proto(c, function);
        vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
        vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), CONFIGURABLE, Value::obj(c), Value::UNDEFINED);
        vm.realm.intrinsics.insert(KINDS[k].0, c);
    }
}
