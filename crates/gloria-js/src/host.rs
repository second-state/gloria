//! The interface for host objects: objects of the host (a DOM node, for example) that are in the heap of the engine.
//! See docs/js-engine-design.md, section 2a.

use std::any::Any;

use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::ops::Prop;
use crate::value::*;

pub type GetOwnHook = fn(&mut Vm, ObjId, PropKey) -> Option<Prop>;
pub type SetHook = fn(&mut Vm, ObjId, PropKey, Value) -> JsResult<Option<bool>>;
pub type DeleteHook = fn(&mut Vm, ObjId, PropKey) -> JsResult<Option<bool>>;
pub type OwnKeysHook = fn(&mut Vm, ObjId) -> Vec<PropKey>;

/// The exotic behavior of a host object: properties that the host calculates (`list[0]`, `element.dataset.x`).
/// Each function is optional. An object without hooks is an ordinary object with host data.
///
/// A hook gets the VM and the object. It reads the host data with `Vm::host_data`.
/// An ordinary own property with the same key comes first: the engine calls a hook only for a key that is not
/// in the shape of the object. `Object.defineProperty` of a calculated property calls `set` with the value of a
/// data descriptor; another descriptor fails.
pub struct HostHooks {
    /// `[[GetOwnProperty]]` for a key that the host calculates. `None` means that the host has no such property.
    /// `[[Get]]`, `[[HasProperty]]`, and `Object.getOwnPropertyDescriptor` use it. It must not run a script.
    pub get_own: Option<GetOwnHook>,
    /// `[[Set]]` when the object is on the prototype chain of the receiver, the receiver included.
    /// `Ok(None)` means that the host does not handle the key: the ordinary steps continue.
    /// `Ok(Some(false))` means that the write failed (a TypeError in strict code).
    pub set: Option<SetHook>,
    /// `[[Delete]]`. `Ok(None)` means that the host does not handle the key.
    pub delete: Option<DeleteHook>,
    /// The keys of the properties that the host calculates. They come before the ordinary keys. The host gives
    /// the index keys first, in increasing order.
    pub own_keys: Option<OwnKeysHook>,
}

impl HostHooks {
    /// No hooks. Use it with the struct update syntax: `HostHooks { get_own: Some(f), ..HostHooks::NONE }`.
    pub const NONE: HostHooks = HostHooks { get_own: None, set: None, delete: None, own_keys: None };
}

pub type WasmCompileHook = fn(&mut Vm) -> Result<(), String>;
pub type WasmSourceHook = fn(&mut Vm, Value) -> JsResult<Value>;

/// A validated module of WebAssembly. All objects that a host makes from it share its bytes and its code.
#[derive(Clone)]
pub struct WasmModule(std::sync::Arc<crate::wasm::module::Module>);

impl WasmModule {
    /// The number of bytes of memory that the module uses now.
    pub fn heap_bytes(&self) -> usize {
        self.0.heap_bytes()
    }

    /// The bytes in the binary format from which the module comes.
    pub fn binary(&self) -> &[u8] {
        &self.0.bytes
    }
}

/// A root that the host holds. While the handle exists, the GC keeps the value.
/// The host gets the value with `Vm::handle_value` and releases the handle with `Vm::unroot`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Handle(u32);

/// The table of the handles.
#[derive(Default)]
pub(crate) struct Handles {
    values: Vec<Value>,
    free: Vec<u32>,
}

impl Handles {
    pub(crate) fn trace(&self, roots: &mut Vec<Value>) {
        roots.extend_from_slice(&self.values);
    }
}

/// The function of a host that fills `import.meta`: the VM, the new object, and the name of the module
/// (`Vm::set_import_meta_hook`).
pub type ImportMetaHook = fn(&mut Vm, ObjId, &str) -> JsResult<()>;

/// A function of the host that adds roots to a collection (`Vm::set_roots_hook`).
pub type RootsHook = fn(&Vm, &mut Vec<Value>);

/// The function that makes code from a string (`CodeString`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodeMaker {
    /// A direct or an indirect `eval`.
    Eval,
    /// `Function` and the constructors of the other kinds of functions.
    Function,
    /// `ShadowRealm.prototype.evaluate`.
    ShadowRealm,
}

/// A string that becomes code, for the hook of the host (`CompileStringsHook`).
#[derive(Clone, Copy, Debug)]
pub struct CodeString<'a> {
    /// The text. For a constructor, the text is the source text of the new function.
    pub text: &'a str,
    pub maker: CodeMaker,
    /// True if each part of the text came from an object that the host accepts as code (`CodeObjectHook`).
    pub trusted: bool,
}

/// The function of a host that permits or forbids the use of a string as code (`Vm::set_compile_strings_hook`).
pub type CompileStringsHook = fn(&mut Vm, &CodeString) -> JsResult<()>;

/// The function of a host that gives the text of an object that the host accepts as code, as a JavaScript string
/// (`Vm::set_code_object_hook`). `None`: the object is an ordinary value. The function must not run a script.
pub type CodeObjectHook = fn(&Vm, Value) -> Option<Value>;

impl Vm {
    // ---- Handles ----

    /// Make `v` a root. The host must call `unroot` when it does not use the handle any more.
    pub fn root(&mut self, v: Value) -> Handle {
        let h = &mut self.handles;
        match h.free.pop() {
            Some(i) => {
                h.values[i as usize] = v;
                Handle(i)
            }
            None => {
                h.values.push(v);
                Handle((h.values.len() - 1) as u32)
            }
        }
    }

    /// Release a handle. The handle must not be used after this call: a later `root` can give the same handle again.
    pub fn unroot(&mut self, handle: Handle) {
        let h = &mut self.handles;
        if let Some(v) = h.values.get_mut(handle.0 as usize) {
            if !v.is_empty() {
                *v = Value::EMPTY;
                h.free.push(handle.0);
            }
        }
    }

    /// The value of a handle. A released handle gives `undefined`.
    pub fn handle_value(&self, handle: Handle) -> Value {
        match self.handles.values.get(handle.0 as usize) {
            Some(v) if !v.is_empty() => *v,
            _ => Value::UNDEFINED,
        }
    }

    // ---- Host objects ----

    /// Make a host object: an object with `proto` as its prototype that owns `data`.
    /// The GC calls `data.trace`. The sweep phase drops `data`.
    pub fn new_host_object(&mut self, proto: ObjId, data: Box<dyn HostObject>) -> ObjId {
        self.heap.alloc_object(Value::obj(proto), ObjectKind::Host(data))
    }

    /// A host object with the `[[IsHTMLDDA]]` slot (`HostObject::html_dda`).
    pub fn new_html_dda(&mut self, proto: ObjId, data: Box<dyn HostObject>) -> ObjId {
        self.heap.has_html_dda = true;
        self.new_host_object(proto, data)
    }

    /// The data of a host object became larger by `bytes` (see `HostObject::heap_size`). The heap counts the
    /// bytes now, and a collection becomes due earlier. Without this call, the heap finds the new size at its
    /// next collection. No call is necessary when the data becomes smaller.
    pub fn note_host_bytes(&mut self, bytes: usize) {
        self.heap.charge(bytes);
    }

    /// The host data of `v`, if `v` is a host object with data of the type `T`.
    pub fn host_data<T: HostObject>(&self, v: Value) -> Option<&T> {
        match &self.heap.obj(v.as_obj()?).kind {
            ObjectKind::Host(h) => (h.as_ref() as &dyn Any).downcast_ref(),
            _ => None,
        }
    }

    /// The same for an identity that the host kept without a root. The result is `None` if a collection freed the
    /// object. The slot can have another object now: the caller must be correct for each object of the type.
    pub fn live_host_data<T: HostObject>(&self, v: Value) -> Option<&T> {
        match &self.heap.live_obj(v.as_obj()?)?.kind {
            ObjectKind::Host(h) => (h.as_ref() as &dyn Any).downcast_ref(),
            _ => None,
        }
    }

    /// The same as `host_data`, for a change of the host data.
    pub fn host_data_mut<T: HostObject>(&mut self, v: Value) -> Option<&mut T> {
        match &mut self.heap.obj_mut(v.as_obj()?).kind {
            ObjectKind::Host(h) => (h.as_mut() as &mut dyn Any).downcast_mut(),
            _ => None,
        }
    }

    /// The check at the start of a native method of a host class: `this` must be a host object with data of
    /// the type `T`. If not, throw a TypeError.
    pub fn check_host_this<T: HostObject>(&mut self, this: Value) -> JsResult<ObjId> {
        match self.host_data::<T>(this) {
            Some(_) => Ok(this.as_obj().unwrap()),
            None => self.type_err("Illegal invocation"),
        }
    }

    /// Define an accessor property with native functions. Without `set`, the property is read-only.
    pub fn accessor(&mut self, obj: ObjId, name: &str, get: NativeFn, set: Option<NativeFn>) {
        let k = self.key(name);
        self.accessor_key(obj, k, get, set, ENUMERABLE | CONFIGURABLE);
    }

    /// Makes a weak reference to an object. The GC does not keep the object for it. The host must keep the
    /// reference itself: in the trace of a host object, or with a root.
    pub fn new_weak(&mut self, target: Value) -> Value {
        Value::obj(self.heap.alloc_object(Value::NULL, ObjectKind::WeakRef(target)))
    }

    /// The object of a weak reference. `None` if the GC freed it.
    pub fn weak_target(&self, weak: Value) -> Option<Value> {
        match &self.heap.obj(weak.as_obj()?).kind {
            ObjectKind::WeakRef(target) if !target.is_undefined() => Some(*target),
            _ => None,
        }
    }

    // ---- Host state ----

    /// Give the engine one value of the host. The native functions of the host get it with `host_state`.
    /// The GC does not look into it: a JavaScript value in it must be a `Handle`.
    pub fn set_host_state(&mut self, state: Box<dyn Any>) {
        self.host_state = Some(state);
    }

    /// Sets a function that adds roots to each collection. The host state is not in the heap, and the GC does not look
    /// into it. A host that keeps many values there, in lists that change often, gives them to the GC with this
    /// function: a handle for each value costs more. The engine calls the function at the start of each collection. The
    /// function must not need a value that the collection can free.
    pub fn set_roots_hook(&mut self, hook: RootsHook) {
        self.roots_hook = Some(hook);
    }

    pub fn host_state<T: Any>(&self) -> Option<&T> {
        self.host_state.as_ref()?.downcast_ref()
    }

    pub fn host_state_mut<T: Any>(&mut self) -> Option<&mut T> {
        self.host_state.as_mut()?.downcast_mut()
    }

    // ---- Modules ----

    /// Sets the function that fills `import.meta` (`HostGetImportMetaProperties` of ECMAScript). The engine calls
    /// it one time for each module, at the first use of `import.meta` in that module. `meta` is the new object
    /// without properties, and `module` is the name that the module loader gave. The current realm is the realm
    /// of the code that reads `import.meta`. Without a hook, the object stays empty.
    pub fn set_import_meta_hook(&mut self, hook: ImportMetaHook) {
        self.import_meta_hook = Some(hook);
    }

    // ---- Strings that become code ----

    /// Sets the function that permits or forbids the use of a string as code (`HostEnsureCanCompileStrings` of
    /// ECMAScript). The engine calls it before it parses the text of a direct or indirect `eval`, of the
    /// constructor `Function` and the constructors of the other kinds of functions, and of
    /// `ShadowRealm.prototype.evaluate`. The text of a constructor is the source text of the new function. The
    /// current realm is the realm of the function that gets the string. If the hook throws, the string does not
    /// become code, and the caller gets the exception. Text that the host gives to the engine does not go
    /// through the hook. Without a hook, each string can become code.
    pub fn set_compile_strings_hook(&mut self, hook: CompileStringsHook) {
        self.compile_strings_hook = Some(hook);
    }

    /// Asks the hook of the host before a string becomes code.
    pub(crate) fn ensure_can_compile(&mut self, text: &str, maker: CodeMaker, trusted: bool) -> JsResult<()> {
        match self.compile_strings_hook {
            Some(hook) => hook(self, &CodeString { text, maker, trusted }),
            None => Ok(()),
        }
    }

    // ---- WebAssembly ----

    /// Sets the function that permits or forbids the compilation of WebAssembly (`HostEnsureCanCompileWasmBytes` of
    /// the WebAssembly JavaScript Interface). The engine calls it before it decodes the bytes for
    /// `WebAssembly.Module`, `compile`, `instantiate`, and their streaming forms. The current realm is the realm of the
    /// function that gets the bytes. An error is the message of the `WebAssembly.CompileError` that the script gets.
    /// `WebAssembly.validate` does not call the function. Without a hook, each module can compile.
    pub fn set_wasm_compile_hook(&mut self, hook: WasmCompileHook) {
        self.wasm_compile_hook = Some(hook);
    }

    /// Sets the function that reads the bytes of a module from an object of the host, for example from the response of
    /// a request. The argument is the argument of the script. The result is a promise for a buffer with the bytes, or
    /// an exception. With this function, the object `WebAssembly` has `compileStreaming` and `instantiateStreaming`.
    /// Call it before the first script runs.
    pub fn set_wasm_source_hook(&mut self, hook: WasmSourceHook) {
        self.wasm_source_hook = Some(hook);
    }

    /// True for an object of WebAssembly that belongs to its realm: an instance, a memory, a table, a global, a tag, or
    /// an exception. A host cannot give such an object to another realm or engine.
    pub fn is_wasm_object(&self, v: Value) -> bool {
        self.wasm_module(v).is_none() && crate::wasm::wasm_object(&self.heap, v).is_some()
    }

    /// The module of a `WebAssembly.Module` object. Another engine can have an object for the same module
    /// (`new_wasm_module`), so a host can give a module to a worker without a second compilation.
    pub fn wasm_module(&self, v: Value) -> Option<WasmModule> {
        match crate::wasm::wasm_object(&self.heap, v)? {
            crate::wasm::WasmObject::Module(m) => Some(WasmModule(m.clone())),
            _ => None,
        }
    }

    /// Decodes and validates bytes in the binary format, and makes a `WebAssembly.Module` object of the current realm.
    /// The work counts as steps. This function does not call the function of `set_wasm_compile_hook`: use it for a
    /// module that a script compiled before, for example in a message. Bytes that are not valid give a
    /// `WebAssembly.CompileError`.
    pub fn compile_wasm_module(&mut self, bytes: Vec<u8>) -> JsResult<Value> {
        crate::builtins::webassembly::module_of_bytes(self, bytes)
    }

    /// Makes a `WebAssembly.Module` object of the current realm.
    pub fn new_wasm_module(&mut self, module: WasmModule) -> Value {
        crate::builtins::webassembly::new_module(self, module.0)
    }

    /// Sets the function that gives the text of an object of the host that is code (`HostGetCodeForEval` of the
    /// proposal "Dynamic Code Brand Checks"; the `TrustedScript` of a browser). `eval` runs the text of such an
    /// object, and the constructor `Function` reads it. Without a hook, `eval` gives each object back.
    pub fn set_code_object_hook(&mut self, hook: CodeObjectHook) {
        self.code_object_hook = Some(hook);
    }

    /// The text of an object that the host accepts as code.
    pub(crate) fn code_of_object(&self, v: Value) -> Option<StrId> {
        let hook = self.code_object_hook.filter(|_| v.is_object())?;
        hook(self, v)?.as_str()
    }

    // ---- Promises ----

    /// Makes the engine keep each promise that is rejected while it has no handler. The host reads them with
    /// `take_unhandled_rejections`. This is the `HostPromiseRejectionTracker` of ECMAScript.
    pub fn track_rejections(&mut self, on: bool) {
        self.track_rejections = on;
        if !on {
            self.rejections.clear();
        }
    }

    /// The promises that were rejected since the last call and that still have no handler: the promise and its
    /// reason. A host calls this after the promise jobs of a task. A handler that a script adds later is not seen.
    pub fn take_unhandled_rejections(&mut self) -> Vec<(Value, Value)> {
        crate::builtins::promise::take_unhandled(self)
    }

    // ---- Bytes ----

    /// Make an ArrayBuffer that has a copy of the bytes. A host gives the bytes of a file or of a network response
    /// to a script with this function.
    pub fn new_array_buffer(&mut self, bytes: &[u8]) -> JsResult<ObjId> {
        let o = crate::builtins::arraybuffer::new_plain_buffer(self, bytes.len() as f64)?;
        crate::builtins::arraybuffer::buf_mut(&mut self.heap, o).write(0, bytes);
        Ok(o)
    }

    /// Make an ArrayBuffer that owns the bytes: the function makes no copy. The bytes count for the heap limit.
    pub fn new_array_buffer_from(&mut self, bytes: Vec<u8>) -> JsResult<ObjId> {
        crate::builtins::arraybuffer::buffer_from(self, bytes)
    }

    /// The bytes of an ArrayBuffer, without a copy. The result is `None` for another value, also for a
    /// SharedArrayBuffer. A detached buffer has no bytes.
    pub fn array_buffer_slice(&self, v: Value) -> Option<&[u8]> {
        let o = crate::builtins::arraybuffer::buffer_of(&self.heap, v)?;
        let b = crate::builtins::arraybuffer::buf(&self.heap, o);
        (!b.shared).then_some(b.data.as_slice())
    }

    /// A copy of the bytes of an ArrayBuffer or of a SharedArrayBuffer. The result is `None` if the value is not
    /// such an object. A detached buffer has no bytes.
    pub fn array_buffer_bytes(&self, v: Value) -> Option<Vec<u8>> {
        let o = crate::builtins::arraybuffer::buffer_of(&self.heap, v)?;
        let b = crate::builtins::arraybuffer::buf(&self.heap, o);
        if b.detached {
            return Some(Vec::new());
        }
        let mut out = vec![0; b.len()];
        b.read(0, &mut out);
        Some(out)
    }

    /// The number of bytes of an ArrayBuffer or of a SharedArrayBuffer. The function makes no copy: a host reads
    /// the size of a list of buffers before it copies them. The result is `None` if the value is not such an
    /// object. A detached buffer has no bytes.
    pub fn array_buffer_len(&self, v: Value) -> Option<usize> {
        let o = crate::builtins::arraybuffer::buffer_of(&self.heap, v)?;
        let b = crate::builtins::arraybuffer::buf(&self.heap, o);
        Some(if b.detached { 0 } else { b.len() })
    }

    // ---- The hooks. `ops.rs` calls them. ----

    fn host_hooks(&self, o: ObjId) -> Option<&'static HostHooks> {
        match &self.heap.obj(o).kind {
            ObjectKind::Host(h) => h.hooks(),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn is_host(&self, o: ObjId) -> bool {
        matches!(self.heap.obj(o).kind, ObjectKind::Host(_))
    }

    pub(crate) fn host_get_own(&mut self, o: ObjId, key: PropKey) -> Option<Prop> {
        (self.host_hooks(o)?.get_own?)(self, o, key)
    }

    pub(crate) fn host_set(&mut self, o: ObjId, key: PropKey, value: Value) -> JsResult<Option<bool>> {
        // An ordinary own property comes first.
        if self.heap.lookup(o, key).is_some() {
            return Ok(None);
        }
        match self.host_hooks(o).and_then(|h| h.set) {
            Some(f) => f(self, o, key, value),
            None => Ok(None),
        }
    }

    pub(crate) fn host_delete(&mut self, o: ObjId, key: PropKey) -> JsResult<Option<bool>> {
        if self.heap.lookup(o, key).is_some() {
            return Ok(None);
        }
        match self.host_hooks(o).and_then(|h| h.delete) {
            Some(f) => f(self, o, key),
            None => Ok(None),
        }
    }

    pub(crate) fn host_own_keys(&mut self, o: ObjId) -> Vec<PropKey> {
        match self.host_hooks(o).and_then(|h| h.own_keys) {
            Some(f) => f(self, o),
            None => Vec::new(),
        }
    }
}
