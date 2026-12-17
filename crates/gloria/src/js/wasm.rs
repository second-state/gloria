//! WebAssembly in a page: the hooks of the engine for the policies and for the streaming functions, and the structured
//! clone of a module (docs/browser-design.md, section 9, "WebAssembly").

use super::{arg, dom_err, hook, BYTES_PER_STEP, R};
use gloria_js::heap::ObjectKind;
use gloria_js::{ObjId, Value, Vm};

/// The engine asks these functions from the first script on.
pub(super) fn install_hooks(vm: &mut Vm) {
    vm.set_wasm_compile_hook(crate::policy::compile_wasm);
    vm.set_wasm_source_hook(|vm, source| hook(vm, "wasmSource", &[source]));
}

/// `$.fixedBuffer(value)`: true for an ArrayBuffer that no one can detach: the buffer of a memory of WebAssembly, or
/// an immutable buffer. It does not go to another owner.
fn fixed_buffer(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let fixed = arg(args, 0).as_obj().is_some_and(|o| matches!(&vm.heap.obj(o).kind, ObjectKind::ArrayBuffer(b) if b.wasm || b.immutable));
    Ok(Value::bool(fixed))
}

/// `$.wasmClone(value)`: a new module object of this realm with the same module, or null if the value is not an object of
/// WebAssembly. The other objects of WebAssembly give a `DataCloneError`.
fn wasm_clone(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if let Some(m) = vm.wasm_module(v) {
        vm.heap_room(m.heap_bytes(), "Out of memory: the module is too large")?;
        return Ok(vm.new_wasm_module(m));
    }
    if vm.is_wasm_object(v) {
        return dom_err(vm, "DataCloneError", "Of the objects of WebAssembly, only a Module can be cloned");
    }
    Ok(Value::NULL)
}

/// `$.wasmPack(module)`: a buffer with the bytes of the module for a message to another heap.
fn wasm_pack(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(m) = vm.wasm_module(arg(args, 0)) else { return vm.type_err("The value is not a WebAssembly.Module") };
    vm.tick(m.binary().len() as u64 / BYTES_PER_STEP + 1)?;
    vm.new_array_buffer(m.binary()).map(Value::obj)
}

/// `$.wasmUnpack(buffer)`: the module of a buffer of `$.wasmPack`. The bytes were valid in the other heap, and the engine
/// validates them again. The policies of this document do not apply: they apply to the compilation by a script.
fn wasm_unpack(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(bytes) = vm.array_buffer_bytes(arg(args, 0)) else { return vm.type_err("The data of a clone is not valid") };
    vm.compile_wasm_module(bytes)
}

pub(super) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "fixedBuffer", 1, fixed_buffer);
    vm.method(internal, "wasmClone", 1, wasm_clone);
    vm.method(internal, "wasmPack", 1, wasm_pack);
    vm.method(internal, "wasmUnpack", 1, wasm_unpack);
}
