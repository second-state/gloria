//! Interpreter: one loop runs the bytecode. A JS call to JS pushes only one frame. A native function that calls back into JS enters the loop again.
//! See docs/js-engine-design.md, sections 4 and 5.

use std::collections::HashMap;
use std::rc::Rc;

use crate::later::{self, Role};
use crate::ast::BinaryOp;
use crate::builtins::bigint::UnaryKind;
use crate::bytecode::*;
use crate::heap::*;
use crate::ops::PropDesc;
use crate::value::*;
use crate::EngineError;

pub type JsResult<T> = Result<T, Value>;

const MAX_FRAMES: usize = 6000;
pub(crate) const MAX_NATIVE_DEPTH: usize = 180;

pub struct Frame {
    pub proto: Rc<FunctionProto>,
    pub func: Option<ObjId>,
    pub upvalues: Rc<[CellId]>,
    pub base: usize,
    pub pc: usize,
    /// The stack slot where the return value goes.
    pub ret_dst: usize,
    pub this: Value,
    pub new_target: Value,
    pub args: Vec<Value>,
    /// This frame is the start of one `run`. When it returns, `run` also returns.
    pub is_entry: bool,
    pub is_construct: bool,
    /// The generator that this frame belongs to.
    pub gen: Option<ObjId>,
}

struct Handler {
    frame: usize,
    pc: u32,
    dst: Reg,
}

/// The `pc` of the handler that is the end of the frame of an async function. A value that no handler of the
/// function catches stops there: it rejects the promise of the call.
const ASYNC_END: u32 = u32::MAX;

/// What `handle_throw` did with a thrown value.
enum Unwound {
    /// A handler has the value. The interpreter continues in the top frame.
    Caught,
    /// The run ends with this result.
    Exit(JsResult<Value>),
}

/// What the interpreter does at a safepoint after the steps are more than `Vm::step_stop`.
pub(crate) enum Over {
    /// The step limit: the run ends with an error that a script cannot catch.
    Stop,
    /// The slice budget, in the run that can suspend: the run returns to the host and keeps its frames.
    Suspend,
    Go,
}

/// Common property names.
pub struct Names {
    pub length: Atom,
    pub prototype: Atom,
    pub constructor: Atom,
    pub name: Atom,
    pub message: Atom,
    pub to_string: Atom,
    pub value_of: Atom,
    pub value: Atom,
    pub done: Atom,
    pub next: Atom,
    pub return_: Atom,
    pub get: Atom,
    pub set: Atom,
    pub enumerable: Atom,
    pub configurable: Atom,
    pub writable: Atom,
    pub callee: Atom,
    pub caller: Atom,
    pub arguments: Atom,
    pub raw: Atom,
    pub empty: Atom,
    pub cause: Atom,
    pub index: Atom,
    pub last_index: Atom,
    pub input: Atom,
    pub groups: Atom,
    pub exec: Atom,
    pub flags: Atom,
    pub to_json: Atom,
    pub then: Atom,
}

/// Built-in objects and symbols.
pub struct Realm {
    pub global: ObjId,
    pub object_proto: ObjId,
    pub function_proto: ObjId,
    pub array_proto: ObjId,
    pub string_proto: ObjId,
    pub number_proto: ObjId,
    pub boolean_proto: ObjId,
    pub symbol_proto: ObjId,
    pub error_proto: ObjId,
    /// In the order of `ErrorType`.
    pub error_protos: Vec<ObjId>,
    pub iterator_proto: ObjId,
    pub array_iter_proto: ObjId,
    pub string_iter_proto: ObjId,
    pub generator_proto: ObjId,
    pub generator_function_proto: ObjId,
    /// Other built-in objects that the engine needs later, by name (for example "MapPrototype").
    /// The GC treats all of them as roots. A new built-in registers here and does not change this struct.
    pub intrinsics: crate::heap::FastMap<&'static str, ObjId>,
    /// The methods of the classes and of the object literals of the bindings are later functions (`later.rs`).
    /// True from the first shared script of the bindings to `Vm::guard_realm`.
    pub(crate) later_members: bool,
    pub array_iter_next: Value,
    pub array_values: Value,
    pub thrower: Value,
    pub sym_iterator: SymId,
    pub sym_has_instance: SymId,
    pub sym_to_primitive: SymId,
    pub sym_to_string_tag: SymId,
    pub sym_species: SymId,
    pub sym_is_concat_spreadable: SymId,
    pub sym_unscopables: SymId,
    pub sym_async_iterator: SymId,
    pub sym_dispose: SymId,
    pub sym_async_dispose: SymId,
    pub sym_match: SymId,
    pub sym_match_all: SymId,
    pub sym_replace: SymId,
    pub sym_search: SymId,
    pub sym_split: SymId,
    pub sym_metadata: SymId,
}

impl Realm {
    /// The built-in objects that have a field of their own, in a fixed order.
    fn fields(&self) -> [ObjId; 14] {
        [
            self.global,
            self.object_proto,
            self.function_proto,
            self.array_proto,
            self.string_proto,
            self.number_proto,
            self.boolean_proto,
            self.symbol_proto,
            self.error_proto,
            self.iterator_proto,
            self.array_iter_proto,
            self.string_iter_proto,
            self.generator_proto,
            self.generator_function_proto,
        ]
    }

    /// The object in `other` that has the same role as `o` has in this realm.
    fn same_intrinsic(&self, o: ObjId, other: &Realm) -> Option<ObjId> {
        if let Some(i) = self.fields().iter().position(|x| *x == o) {
            return Some(other.fields()[i]);
        }
        if let Some(i) = self.error_protos.iter().position(|x| *x == o) {
            return Some(other.error_protos[i]);
        }
        let name = self.intrinsics.iter().find(|(_, x)| **x == o)?.0;
        other.intrinsics.get(name).copied()
    }

    fn trace(&self, roots: &mut Vec<Value>) {
        roots.extend(self.fields().iter().map(|o| Value::obj(*o)));
        roots.extend(self.error_protos.iter().map(|o| Value::obj(*o)));
        roots.extend(self.intrinsics.values().map(|o| Value::obj(*o)));
        roots.extend([self.array_iter_next, self.array_values, self.thrower]);
        // The well-known symbols. All realms have the same symbols.
        roots.extend(
            [
                self.sym_iterator,
                self.sym_has_instance,
                self.sym_to_primitive,
                self.sym_to_string_tag,
                self.sym_species,
                self.sym_is_concat_spreadable,
                self.sym_unscopables,
                self.sym_async_iterator,
                self.sym_dispose,
                self.sym_async_dispose,
                self.sym_match,
                self.sym_match_all,
                self.sym_replace,
                self.sym_search,
                self.sym_split,
                self.sym_metadata,
            ]
            .map(Value::sym),
        );
    }
}

/// The functions that a host gives the engine with `Vm::set_realm_hooks`.
#[derive(Clone, Copy)]
pub struct RealmHooks {
    /// The current realm changed from the first id to the second id. The call comes after the change.
    pub entered: fn(&mut Vm, u16, u16),
    /// The GC freed the realm with this id. A later `create_realm` can give the id to a new realm.
    /// The function must not allocate in the heap.
    pub freed: fn(&mut Vm, u16),
}

/// The state of a realm that is not the current realm.
pub(crate) struct ParkedRealm {
    realm: Realm,
    global_lex: HashMap<Atom, (Value, bool)>,
    regexp_legacy: crate::builtins::regexp::LegacyStatics,
    /// Each realm has its own module records. The module loader of the host goes with the current realm.
    modules: crate::module::Modules,
}

impl ParkedRealm {
    pub(crate) fn modules(&self) -> &crate::module::Modules {
        &self.modules
    }

    pub(crate) fn modules_mut(&mut self) -> &mut crate::module::Modules {
        &mut self.modules
    }

    fn trace(&self, roots: &mut Vec<Value>) {
        self.realm.trace(roots);
        roots.extend(self.global_lex.values().map(|(v, _)| *v));
        self.modules.trace(roots);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorType {
    Error = 0,
    Type,
    Range,
    Reference,
    Syntax,
    Eval,
    Uri,
}

pub struct Vm {
    pub heap: Heap,
    /// The current realm. Its id is `heap.realm_id`.
    pub realm: Realm,
    /// All realms, by id. The item of the current realm is `None`: its state is in `realm`, `global_lex`, `regexp_legacy`, and `modules`.
    /// The item of a realm that the GC freed is `None` too, and its id is in `free_realms`.
    pub(crate) realms: Vec<Option<ParkedRealm>>,
    /// The ids of the realms that the GC freed. `create_realm` uses them again.
    free_realms: Vec<u16>,
    /// The realms that the engine left with `enter_realm` and goes back to. The GC does not free them.
    realm_stack: Vec<u16>,
    /// The functions of the host for a change of the current realm and for a realm that the GC freed.
    pub(crate) realm_hooks: Option<RealmHooks>,
    /// One item for each active call of a function of another realm: the number of frames at the call and the
    /// realm of the caller.
    cross_calls: Vec<(usize, u16)>,
    pub names: Names,
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    /// The next script that the compiler gets is trusted code (`Vm::eval_trusted_script`).
    pub(crate) next_trusted: bool,
    pub(crate) later_calls: crate::later::LaterCalls,
    /// See `Vm::set_boundary_hook`.
    boundary_hook: Option<fn(&mut Vm)>,
    boundary_due: bool,
    /// The number of frames when the innermost `in_script_view` started. The frames below this number, and the
    /// frame at the top when the call started, run in the view of the scripts until the call returns.
    view_floor: usize,
    handlers: Vec<Handler>,
    /// The number of native function layers that run now. When it is more than 0, a collection frees only
    /// items that are younger than the innermost mark in `gc_marks`.
    pub(crate) native_depth: usize,
    /// One mark for each run of the interpreter that Rust code started (`run_nested`). The mark is the point
    /// in the order of allocation at which the run started. See docs/js-engine-design.md, section 2.
    gc_marks: Vec<GcMark>,
    /// A script or the host asked for a collection (`request_gc`). A safepoint collects if the number of marks
    /// is less than this value. A collection sets it to its number of marks. 0 means no request.
    gc_request: usize,
    /// The number of the next calls of the host that start with a full collection (`host_safepoint`).
    full_calls: u8,
    /// The memory that the host reported with `set_external_bytes`.
    external_bytes: usize,
    /// The stack of the WebAssembly interpreter (`wasm/interp.rs`).
    pub(crate) wasm: crate::wasm::Stack,
    /// The value of `native_depth` in the innermost run of the interpreter.
    run_depth: usize,
    /// The value of `native_depth` in a native function that a call instruction of the interpreter called,
    /// while that function runs and before it called into the engine. `usize::MAX` at all other times.
    /// In such a function, all values of the interpreter are in registers (`make_room`).
    safe_native: usize,
    /// The targets that a WeakRef gave to a script in the current job (KeepDuringJob). They are roots.
    kept_alive: HashMap<u64, Value>,
    /// The `new.target` for native constructors. Read it at the very start.
    pub new_target: Value,
    /// The native closure that runs now. A native closure reads it at its start.
    pub callee: Value,
    /// Promise jobs that wait for `run_jobs`.
    pub jobs: std::collections::VecDeque<crate::builtins::promise::Job>,
    /// The promises that were rejected without a handler, if the host asked for them (`track_rejections`).
    pub(crate) rejections: Vec<ObjId>,
    pub(crate) track_rejections: bool,
    /// The function of the host that fills `import.meta` (`set_import_meta_hook`).
    pub(crate) import_meta_hook: Option<crate::host::ImportMetaHook>,
    /// The function of the host that permits a string as code (`set_compile_strings_hook`).
    pub(crate) compile_strings_hook: Option<crate::host::CompileStringsHook>,
    /// The function of the host that permits the compilation of WebAssembly (`set_wasm_compile_hook`).
    pub(crate) wasm_compile_hook: Option<crate::host::WasmCompileHook>,
    /// The function of the host that reads the bytes of a module (`set_wasm_source_hook`).
    pub(crate) wasm_source_hook: Option<crate::host::WasmSourceHook>,
    /// The function of the host that gives the text of an object that is code (`set_code_object_hook`).
    pub(crate) code_object_hook: Option<crate::host::CodeObjectHook>,
    pub steps: u64,
    /// The step limit. 0 means no limit. Change it only with `set_step_limit`.
    pub(crate) step_limit: u64,
    /// A safepoint of the interpreter looks at the limits when `steps` is more than this value: the step limit,
    /// or the end of the slice of a run that can suspend (`slice.rs`).
    pub(crate) step_stop: u64,
    /// The state of the runs that can suspend (`slice.rs`).
    pub(crate) slice: crate::slice::SliceState,
    /// An error that JS cannot catch: step limit exceeded, or a feature that is not implemented.
    pub fatal: Option<EngineError>,
    /// Where the last value that no handler of a run caught left the script (see `stack.rs`).
    pub(crate) throw_site: Option<crate::stack::ThrowSite>,
    /// The state of the generator of `Math.random`. It is never all zero.
    pub random_state: [u64; 2],
    pub output: Vec<String>,
    /// The global declaration table: top-level `let`, `const`, and classes. The value and "is it const".
    pub global_lex: HashMap<Atom, (Value, bool)>,
    templates: HashMap<(u32, u32, u16), Value>,
    /// The code that all realms share, by the address, the length, and the trust of its static text (`Vm::shared_code`).
    pub(crate) shared_code: HashMap<(usize, usize, bool), Rc<FunctionProto>>,
    /// The code of the static texts of the host, from its build (`Vm::set_code_snapshot`). Empty: none.
    pub(crate) code_snapshot: &'static [u8],
    /// The values of the legacy static properties of RegExp (`RegExp.$1`, `RegExp.lastMatch`, ...).
    pub(crate) regexp_legacy: crate::builtins::regexp::LegacyStatics,
    /// The module records and the module loader of the host.
    pub modules: crate::module::Modules,
    /// The innermost active `[[Construct]]` of a closure of a different realm: the index of its frame and the realm of the caller.
    cross_construct: (usize, u16),
    /// The async waits of `Atomics.waitAsync`, and the state of the test host.
    pub(crate) events: crate::builtins::atomics::Events,
    /// The locale data source of the host, and the state of `Intl`.
    pub intl: crate::builtins::intl::IntlState,
    /// The clock and the time zone data of the host.
    pub zones: crate::clock::Zones,
    /// The roots that the host holds (`Vm::root`).
    pub(crate) handles: crate::host::Handles,
    /// One value of the host for its native functions (`Vm::set_host_state`).
    pub(crate) host_state: Option<Box<dyn std::any::Any>>,
    /// The function of the host that adds roots to a collection (`set_roots_hook`).
    pub(crate) roots_hook: Option<crate::host::RootsHook>,
}

/// The kinds of a resource of a `using` declaration: `using`, `await using` with an async method, and
/// `await using` with only a sync method.
const USING_SYNC: i32 = 0;
const USING_ASYNC: i32 = 1;
const USING_SYNC_AS_ASYNC: i32 = 2;
/// The flags of `DisposeStep`: an await is necessary, and an await occurred.
const DISPOSE_NEEDS_AWAIT: i32 = 1;
const DISPOSE_HAS_AWAITED: i32 = 2;

enum DisposeNext {
    /// Await this value, then continue.
    Await(Value),
    Done,
    Throw(Value),
}

struct DisposeResult {
    err: Value,
    flags: i32,
    next: DisposeNext,
}

impl Vm {
    pub fn new() -> Vm {
        let mut heap = Heap::new();
        let names = Names {
            length: heap.atom("length"),
            prototype: heap.atom("prototype"),
            constructor: heap.atom("constructor"),
            name: heap.atom("name"),
            message: heap.atom("message"),
            to_string: heap.atom("toString"),
            value_of: heap.atom("valueOf"),
            value: heap.atom("value"),
            done: heap.atom("done"),
            next: heap.atom("next"),
            return_: heap.atom("return"),
            get: heap.atom("get"),
            set: heap.atom("set"),
            enumerable: heap.atom("enumerable"),
            configurable: heap.atom("configurable"),
            writable: heap.atom("writable"),
            callee: heap.atom("callee"),
            caller: heap.atom("caller"),
            arguments: heap.atom("arguments"),
            raw: heap.atom("raw"),
            empty: heap.atom(""),
            cause: heap.atom("cause"),
            index: heap.atom("index"),
            last_index: heap.atom("lastIndex"),
            input: heap.atom("input"),
            groups: heap.atom("groups"),
            exec: heap.atom("exec"),
            flags: heap.atom("flags"),
            to_json: heap.atom("toJSON"),
            then: heap.atom("then"),
        };
        let realm = crate::builtins::bootstrap(&mut heap, None);
        let mut vm = Vm {
            heap,
            realm,
            realms: vec![None],
            free_realms: Vec::new(),
            realm_stack: Vec::new(),
            realm_hooks: None,
            cross_calls: Vec::new(),
            names,
            stack: Vec::new(),
            frames: Vec::new(),
            next_trusted: false,
            boundary_hook: None,
            boundary_due: false,
            view_floor: 0,
            handlers: Vec::new(),
            native_depth: 0,
            external_bytes: 0,
            wasm: Default::default(),
            run_depth: 0,
            safe_native: usize::MAX,
            gc_marks: Vec::new(),
            gc_request: 0,
            full_calls: 0,
            kept_alive: HashMap::new(),
            new_target: Value::UNDEFINED,
            callee: Value::UNDEFINED,
            jobs: std::collections::VecDeque::new(),
            rejections: Vec::new(),
            track_rejections: false,
            import_meta_hook: None,
            compile_strings_hook: None,
            wasm_compile_hook: None,
            wasm_source_hook: None,
            code_object_hook: None,
            steps: 0,
            step_limit: 0,
            step_stop: u64::MAX,
            slice: Default::default(),
            fatal: None,
            throw_site: None,
            random_state: [0x9E37_79B9_7F4A_7C15, 0x2545_F491_4F6C_DD1D],
            output: Vec::new(),
            global_lex: HashMap::new(),
            templates: HashMap::new(),
            shared_code: HashMap::new(),
            code_snapshot: &[],
            later_calls: Default::default(),
            regexp_legacy: Default::default(),
            modules: Default::default(),
            cross_construct: (usize::MAX, 0),
            events: Default::default(),
            intl: Default::default(),
            zones: Default::default(),
            handles: Default::default(),
            host_state: None,
            roots_hook: None,
        };
        crate::builtins::install(&mut vm);
        vm
    }

    // ---- Realms ----

    /// Make `to` the current realm. Return the id of the realm that was current. The caller gives that id to
    /// `leave_realm` later. Until then, the GC does not free the realm that was current.
    pub fn enter_realm(&mut self, to: u16) -> u16 {
        let from = self.switch_realm(to);
        self.realm_stack.push(from);
        from
    }

    /// Go back to the realm that `enter_realm` left.
    pub fn leave_realm(&mut self, from: u16) {
        let top = self.realm_stack.pop();
        debug_assert_eq!(top, Some(from));
        self.switch_realm(from);
    }

    fn switch_realm(&mut self, to: u16) -> u16 {
        let from = self.heap.realm_id;
        if from != to {
            let p = self.realms[to as usize].take().expect("the realm is parked");
            let loader = self.modules.loader.take();
            let old = ParkedRealm {
                realm: std::mem::replace(&mut self.realm, p.realm),
                global_lex: std::mem::replace(&mut self.global_lex, p.global_lex),
                regexp_legacy: std::mem::replace(&mut self.regexp_legacy, p.regexp_legacy),
                modules: std::mem::replace(&mut self.modules, p.modules),
            };
            self.modules.loader = loader;
            self.realms[from as usize] = Some(old);
            self.heap.realm_id = to;
            self.heap.enter_realm_account(to);
            if let Some(hooks) = self.realm_hooks {
                (hooks.entered)(self, from, to);
            }
        }
        from
    }

    /// Set the functions that the engine calls when the current realm changes and when the GC frees a realm.
    /// A host that keeps state for each realm uses them.
    pub fn set_realm_hooks(&mut self, hooks: Option<RealmHooks>) {
        self.realm_hooks = hooks;
    }

    /// The id of the current realm.
    pub fn current_realm(&self) -> u16 {
        self.heap.realm_id
    }

    /// The global object of a realm, or `None` if the realm does not exist.
    pub fn realm_global(&self, id: u16) -> Option<ObjId> {
        if id == self.heap.realm_id {
            return Some(self.realm.global);
        }
        self.realms.get(id as usize)?.as_ref().map(|p| p.realm.global)
    }

    /// The number of realms that exist.
    pub fn realm_count(&self) -> usize {
        1 + self.realms.iter().filter(|p| p.is_some()).count()
    }

    /// The realm of an object: the realm that was current when the object was made.
    pub fn object_realm(&self, o: ObjId) -> u16 {
        self.heap.obj(o).realm
    }

    /// If code of another realm called the innermost active bytecode function, the id of that realm.
    /// A function of a host reads it to learn which realm sent a call (the source of a message, for example).
    pub fn cross_realm_caller(&self) -> Option<u16> {
        self.cross_calls.last().filter(|c| c.0 + 1 == self.frames.len()).map(|c| c.1)
    }

    /// Make a new realm with its own global object and built-in objects. The current realm does not change.
    /// The well-known symbols, the symbol registry, the property names, and the shapes are the same in all realms.
    pub fn create_realm(&mut self) -> JsResult<u16> {
        let guest = self.heap.realm_is_guest(self.heap.realm_id);
        self.create_realm_in(guest)
    }

    /// The same, and the new realm is a guest realm if `guest` is true (`set_guest_heap_limit`). The built-in
    /// objects of the realm count for its account.
    pub fn create_realm_in(&mut self, guest: bool) -> JsResult<u16> {
        let id = match self.free_realms.pop() {
            Some(id) => id,
            None if self.realms.len() >= u16::MAX as usize => return self.range_err("Too many realms"),
            None => {
                self.realms.push(None);
                (self.realms.len() - 1) as u16
            }
        };
        let from = self.heap.realm_id;
        self.heap.set_realm_guest(id, guest);
        self.heap.realm_id = id;
        self.heap.enter_realm_account(id);
        let realm = crate::builtins::bootstrap(&mut self.heap, Some(&self.realm));
        self.heap.realm_id = from;
        self.heap.enter_realm_account(from);
        self.realms[id as usize] = Some(ParkedRealm { realm, global_lex: HashMap::new(), regexp_legacy: Default::default(), modules: Default::default() });
        let from = self.enter_realm(id);
        // The install code runs JavaScript. A collection must not occur before the realm is complete.
        self.native_depth += 1;
        crate::builtins::install(self);
        self.native_depth -= 1;
        self.leave_realm(from);
        Ok(id)
    }

    /// Read the state of a realm.
    pub(crate) fn realm_ref(&self, id: u16) -> &Realm {
        match &self.realms[id as usize] {
            Some(p) => &p.realm,
            None => &self.realm,
        }
    }

    /// The module records of a realm, also of a realm that is not current. `None` for a realm that is gone.
    pub(crate) fn realm_modules(&mut self, id: u16) -> Option<&mut crate::module::Modules> {
        if id == self.heap.realm_id {
            return Some(&mut self.modules);
        }
        self.realms.get_mut(id as usize)?.as_mut().map(ParkedRealm::modules_mut)
    }

    /// Run `f` with `id` as the current realm.
    pub(crate) fn in_realm<T>(&mut self, id: u16, f: impl FnOnce(&mut Vm) -> T) -> T {
        let from = self.enter_realm(id);
        let r = f(self);
        self.leave_realm(from);
        r
    }

    /// GetFunctionRealm.
    pub fn function_realm(&mut self, f: Value) -> JsResult<u16> {
        let mut cur = f;
        loop {
            let Some(o) = cur.as_obj() else { return Ok(self.heap.realm_id) };
            let ob = self.heap.obj(o);
            match &ob.kind {
                ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. } => return Ok(ob.realm),
                ObjectKind::Bound { target, .. } => cur = *target,
                ObjectKind::Proxy { target, .. } => {
                    if target.is_null() {
                        return self.type_err("Cannot perform an operation on a revoked proxy");
                    }
                    cur = *target;
                }
                _ => return Ok(self.heap.realm_id),
            }
        }
    }

    /// The fallback prototype of GetPrototypeFromConstructor: the object in the realm of `new_target`
    /// that has the role of `default` in the current realm.
    pub(crate) fn default_proto_for(&mut self, new_target: Value, default: ObjId) -> JsResult<ObjId> {
        // GetFunctionRealm throws for a revoked proxy, also when there is only one realm.
        let r = self.function_realm(new_target)?;
        if r == self.heap.realm_id {
            return Ok(default);
        }
        Ok(self.realm.same_intrinsic(default, self.realm_ref(r)).unwrap_or(default))
    }

    /// A function of another realm: change the current realm for the call.
    #[cold]
    fn call_cross(&mut self, realm: u16, f: Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let from = self.enter_realm(realm);
        self.cross_calls.push((self.frames.len(), from));
        let r = self.call(f, this, args);
        self.cross_calls.pop();
        self.leave_realm(from);
        r
    }

    #[cold]
    fn construct_cross(&mut self, realm: u16, f: Value, args: &[Value], new_target: Value) -> JsResult<Value> {
        let saved = self.cross_construct;
        if matches!(self.heap.obj(f.as_obj().unwrap()).kind, ObjectKind::Closure(_)) {
            self.cross_construct = (self.frames.len(), self.heap.realm_id);
        }
        let from = self.enter_realm(realm);
        let r = self.construct(f, args, new_target);
        self.leave_realm(from);
        self.cross_construct = saved;
        r
    }

    /// An error for the result of a derived constructor. The specification makes this error after it restores
    /// the context of the caller. Thus the error comes from the realm of the caller.
    #[cold]
    fn derived_error(&mut self, fi: usize, ty: ErrorType, msg: &str) -> Value {
        let realm = if self.cross_construct.0 == fi { self.cross_construct.1 } else { self.heap.realm_id };
        let from = self.enter_realm(realm);
        let e = self.make_error(ty, msg);
        self.leave_realm(from);
        e
    }

    // ---- Errors ----

    pub fn make_error(&mut self, ty: ErrorType, msg: &str) -> Value {
        let proto = self.realm.error_protos[ty as usize];
        let o = self.heap.alloc_object(Value::obj(proto), ObjectKind::Error(self.capture_stack()));
        let m = self.heap.str_from(msg);
        self.heap.add_prop(o, PropKey::Atom(self.names.message), WC, m, Value::UNDEFINED);
        Value::obj(o)
    }
    pub fn throw<T>(&mut self, ty: ErrorType, msg: &str) -> JsResult<T> {
        Err(self.make_error(ty, msg))
    }
    pub fn type_err<T>(&mut self, msg: &str) -> JsResult<T> {
        self.throw(ErrorType::Type, msg)
    }
    pub fn range_err<T>(&mut self, msg: &str) -> JsResult<T> {
        self.throw(ErrorType::Range, msg)
    }
    pub fn unsupported<T>(&mut self, what: &str) -> JsResult<T> {
        self.fatal = Some(EngineError::Unsupported(what.into()));
        Err(Value::EMPTY)
    }
    /// The error of a compiler failure. A tree that is too deep for the stack is a SyntaxError, as in the parser.
    #[cold]
    #[inline(never)]
    pub(crate) fn compile_failed<T>(&mut self, what: &str) -> JsResult<T> {
        if what == crate::compiler::TOO_DEEP {
            return self.throw(ErrorType::Syntax, what);
        }
        self.unsupported(what)
    }
    /// A long loop in a native function must call this. Then the step limit and the heap limit can stop it.
    pub fn tick(&mut self, n: u64) -> JsResult<()> {
        self.steps += n;
        if self.step_limit != 0 && self.steps > self.step_limit {
            self.fatal = Some(EngineError::StepLimit);
            return Err(Value::EMPTY);
        }
        if self.heap.over_limit() {
            return self.out_of_memory();
        }
        Ok(())
    }

    /// End the task: the heap holds more than its limit. A script cannot catch this error.
    #[cold]
    #[inline(never)]
    pub fn out_of_memory<T>(&mut self) -> JsResult<T> {
        if self.fatal.is_none() {
            self.fatal = Some(EngineError::OutOfMemory);
            self.full_calls = 2;
            self.heap.start_grace();
        }
        Err(Value::EMPTY)
    }

    /// Set the heap limit in bytes. 0 means no limit. See docs/js-engine-design.md, section 2b.
    pub fn set_heap_limit(&mut self, bytes: usize) {
        self.heap.set_limit(bytes);
    }

    /// Set the limit of the guest realms in bytes: the realms that `create_realm_in(true)` made hold at most
    /// this part of the heap limit together. 0 means no limit. See docs/js-engine-design.md, section 2b,
    /// "The guest part".
    pub fn set_guest_heap_limit(&mut self, bytes: usize) {
        self.heap.set_guest_part(bytes);
    }

    /// The bytes that the guest realms hold now. The number is exact after a full collection.
    pub fn guest_heap_bytes(&self) -> usize {
        self.heap.guest_bytes()
    }

    /// The largest value of `guest_heap_bytes` that a collection or this function saw.
    pub fn guest_heap_bytes_peak(&self) -> usize {
        self.heap.guest_bytes_peak()
    }

    /// The bytes that the guest realms can get before they hold their limit and the largest extra part that
    /// the heap gives after an `OutOfMemory`. Without a limit, the number is very large. A host that puts
    /// memory into the heap outside of a task (`note_host_bytes`) asks before it does that.
    pub fn guest_heap_room(&self) -> usize {
        self.heap.guest_room()
    }

    /// The bytes that the guest realms can get before a new task of a guest realm does not start
    /// (`guest_heap_full`): `guest_heap_room` and a reserve.
    pub fn guest_task_room(&self) -> usize {
        self.heap.guest_task_room()
    }

    /// The guest realms hold their limit, the largest extra part, and the reserve: `guest_task_room` is 0. If
    /// the count can have garbage and no native function runs, the function collects first. A host asks before
    /// it starts a call for a guest realm: a call makes the memory of its first native function before the heap
    /// limit can end it.
    pub fn guest_heap_full(&mut self) -> bool {
        if self.heap.guest_task_room() != 0 {
            return false;
        }
        if self.native_depth == 0 && !self.heap.guest_exact() {
            self.gc_with(&[]);
        }
        self.heap.guest_task_room() == 0
    }

    /// The realm is a guest realm.
    pub fn realm_is_guest(&self, realm: u16) -> bool {
        self.heap.realm_is_guest(realm)
    }

    /// The bytes that the heap holds now. The number is exact after a collection. Between two collections it
    /// also has the garbage, and it can count a block two times.
    pub fn heap_bytes(&self) -> usize {
        self.heap.bytes()
    }

    /// The largest value of `heap_bytes` that a collection or this function saw.
    pub fn heap_bytes_peak(&self) -> usize {
        self.heap.peak_bytes()
    }

    /// A native function calls this before it makes a block of `bytes` bytes whose size a script controls:
    /// the bytes of a buffer, a long string, or memory of the host. If the block does not fit below the heap
    /// limit, the result is a RangeError with the message `msg`. The function does not count the block.
    pub fn heap_room(&mut self, bytes: usize, msg: &str) -> JsResult<()> {
        if self.heap.no_room(bytes) {
            return self.range_err(msg);
        }
        Ok(())
    }

    /// Before a large allocation: if `bytes` do not fit below the heap limit, collect now, if a collection is
    /// permitted at this point. It is permitted in an instruction of the interpreter, and in a native function
    /// that a call instruction of the interpreter called and that did not call into the engine before: there
    /// the collection is the same as one at the safepoint before the call. `held` must have each value that
    /// the caller uses after this call and that is not an argument of the native function.
    /// A native function that other Rust code called gets no collection: that code can hold values.
    /// Without this function, an allocation fails when the heap holds garbage that the next safepoint frees.
    pub fn make_room(&mut self, bytes: usize, held: &[Value]) {
        if !self.heap.no_room(bytes) {
            return;
        }
        let native = if self.native_depth == self.safe_native {
            1
        } else if self.native_depth == self.run_depth {
            0
        } else {
            return;
        };
        self.native_depth -= native;
        self.gc_with(held);
        self.native_depth += native;
        // The collection is work that the script asked for, and its time grows with the heap. It counts as
        // steps: a script that asks for a block that does not fit, again and again, comes to the step limit.
        let h = &self.heap;
        let items = h.objects.live() + h.strings.live() + h.cells.live();
        self.steps = self.steps.saturating_add(items as u64 * 2);
        if self.heap.no_room(bytes) {
            self.heap.release_empty_blocks();
        }
        if self.heap.over_limit() {
            // The heap is full without the block. The next safepoint sees it and ends the task.
            self.heap.make_due();
        }
    }

    /// The same for a string of `units` code units: a RangeError if the string is longer than the largest
    /// string, or if it does not fit below the heap limit.
    #[inline]
    pub fn check_str_len(&mut self, units: usize) -> JsResult<()> {
        if units > self.heap.max_str_len || (units >= 4096 && self.heap.no_room(units * 2)) {
            return self.range_err("Invalid string length");
        }
        Ok(())
    }

    /// The same for a native function that makes the code units in a vector first: the vector and the string
    /// hold the code units at the same time. The function collects first if this is permitted (`make_room`).
    /// The caller must not hold a value of the heap that is not an argument.
    pub fn check_str_build(&mut self, units: usize) -> JsResult<()> {
        if units > self.heap.max_str_len {
            return self.range_err("Invalid string length");
        }
        if units >= 4096 {
            self.make_room(units * 4, &[]);
            if self.heap.no_room(units * 4) {
                return self.range_err("Invalid string length");
            }
        }
        Ok(())
    }

    /// Make the register stack longer. A stack that does not fit below the heap limit is a RangeError.
    #[cold]
    #[inline(never)]
    pub(crate) fn grow_stack(&mut self, len: usize) -> JsResult<()> {
        let more = (len + 64).saturating_sub(self.stack.capacity()) * 8;
        if more != 0 && self.heap.no_room(more) {
            return self.range_err("Maximum call stack size exceeded");
        }
        let before = self.stack.capacity();
        self.stack.resize(len + 64, Value::UNDEFINED);
        self.heap.charge((self.stack.capacity() - before) * 8);
        Ok(())
    }

    // ---- Function objects ----

    pub fn is_callable(&self, v: Value) -> bool {
        match v.as_obj() {
            Some(o) => matches!(self.heap.obj(o).kind, ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. } | ObjectKind::Bound { .. } | ObjectKind::Proxy { callable: true, .. }) || self.is_html_dda(v),
            None => false,
        }
    }
    pub fn is_constructor(&self, mut v: Value) -> bool {
        // A loop, because a chain of bound functions has no length limit.
        loop {
            return match v.as_obj() {
                Some(o) => match &self.heap.obj(o).kind {
                    ObjectKind::Closure(c) => c.proto.is_ctor,
                    ObjectKind::Native { ctor, .. } => *ctor,
                    ObjectKind::Bound { target, .. } => {
                        v = *target;
                        continue;
                    }
                    ObjectKind::Proxy { ctor, .. } => *ctor,
                    _ => false,
                },
                None => false,
            };
        }
    }

    /// `Instr::DefineMethod`, `Instr::DefineGetter`, and `Instr::DefineSetter`. `trusted`: the code is trusted.
    #[inline(never)]
    fn define_member(&mut self, o: Value, key: Value, f: Value, role: Role, flags: u8, trusted: bool) -> JsResult<()> {
        let o = o.as_obj().unwrap();
        let k = self.to_key(key)?;
        let flags = later::class_flags(flags, k, trusted);
        if f.is_later() {
            self.define_later(o, k, f, role, flags);
            return Ok(());
        }
        self.set_home(f, Value::obj(o));
        self.set_function_name(f, k, role.prefix())?;
        let (get, set) = match role {
            Role::Method => return self.define_data(o, k, f, flags),
            Role::Getter => (Some(f), None),
            Role::Setter => (None, Some(f)),
        };
        let d = PropDesc { get, set, enumerable: Some(flags & ENUMERABLE != 0), configurable: Some(true), ..Default::default() };
        // A static accessor of a class with the name `prototype` cannot replace the property.
        match self.define_own(o, k, &d)? {
            true => Ok(()),
            false => Err(self.make_error(ErrorType::Type, "Cannot define property")),
        }
    }

    /// `Instr::Closure`: the function `idx` of `proto` with the variables of the frame `fi`, whose registers start at `base`.
    /// It is not in the run loop, so that the loop stays small.
    #[inline(never)]
    fn closure(&mut self, fi: usize, proto: &FunctionProto, idx: usize, base: usize) -> Value {
        let p = proto.protos[idx].clone();
        let frame = &self.frames[fi];
        let ups: Vec<CellId> = p
            .upvals
            .iter()
            .map(|d| match d.from_local {
                true => self.stack[base + d.index as usize].as_cell().expect("variable needed by the closure is not in a box"),
                false => frame.upvalues[d.index as usize],
            })
            .collect();
        let home = match frame.func.filter(|_| p.is_arrow).map(|f| &self.heap.obj(f).kind) {
            Some(ObjectKind::Closure(c)) => c.home,
            _ => Value::UNDEFINED,
        };
        Value::obj(self.make_closure(p, Rc::from(ups), home))
    }

    /// `Instr::LaterClosure`.
    #[cold]
    #[inline(never)]
    fn later_or_closure(&mut self, fi: usize, proto: &Rc<FunctionProto>, idx: usize, base: usize) -> Value {
        let upvalues = self.frames[fi].upvalues.clone();
        self.later_closure(proto, &upvalues, idx, base).unwrap_or_else(|| self.closure(fi, proto, idx, base))
    }

    pub(crate) fn make_closure(&mut self, p: Rc<FunctionProto>, upvalues: Rc<[CellId]>, home: Value) -> ObjId {
        let name = self.heap.atom_value(p.name);
        self.make_closure_in(self.heap.realm_id, p, upvalues, home, name)
    }

    /// `make_closure` for a function of the realm `realm` with the value `name` for its property `name`.
    pub(crate) fn make_closure_in(&mut self, realm: u16, p: Rc<FunctionProto>, upvalues: Rc<[CellId]>, home: Value, name: Value) -> ObjId {
        let (length, is_ctor, class, is_gen) = (p.length, p.is_ctor, p.is_class_ctor, p.is_generator);
        let is_agen = is_gen && p.is_async;
        let r = self.realm_ref(realm);
        let fp = if is_agen {
            r.intrinsics.get("AsyncGeneratorFunctionPrototype").copied().unwrap_or(r.function_proto)
        } else if is_gen {
            r.generator_function_proto
        } else if p.is_async {
            r.intrinsics.get("AsyncFunctionPrototype").copied().unwrap_or(r.function_proto)
        } else {
            r.function_proto
        };
        let gp = if is_agen { r.intrinsics.get("AsyncGeneratorPrototype").copied().unwrap_or(r.generator_proto) } else { r.generator_proto };
        let op = r.object_proto;
        let props = if is_gen || is_ctor { 3 } else { 2 };
        let f = self.heap.alloc_function(Value::obj(fp), ObjectKind::Closure(Closure { proto: p, upvalues, home, fields: Value::UNDEFINED }), props);
        self.heap.add_prop(f, PropKey::Atom(self.names.length), CONFIGURABLE, Value::int(length as i32), Value::UNDEFINED);
        self.heap.add_prop(f, PropKey::Atom(self.names.name), CONFIGURABLE, name, Value::UNDEFINED);
        if is_gen {
            let proto = self.heap.alloc_object(Value::obj(gp), ObjectKind::Ordinary);
            self.heap.add_prop(f, PropKey::Atom(self.names.prototype), WRITABLE, Value::obj(proto), Value::UNDEFINED);
        }
        if is_ctor && !class {
            let proto = self.heap.alloc_object(Value::obj(op), ObjectKind::Ordinary);
            self.heap.add_prop(proto, PropKey::Atom(self.names.constructor), WC, Value::obj(f), Value::UNDEFINED);
            self.heap.add_prop(f, PropKey::Atom(self.names.prototype), WRITABLE, Value::obj(proto), Value::UNDEFINED);
        }
        f
    }

    pub(crate) fn stack_top(&self) -> usize {
        self.frames.last().map(|f| f.base + f.proto.nregs as usize).unwrap_or(0)
    }

    /// The compiled code of the closure `func`, whose function compiles at its first call. The closure gets the
    /// code, so its next call does not come here.
    #[cold]
    #[inline(never)]
    fn code_of(&mut self, func: ObjId, proto: &FunctionProto) -> JsResult<Rc<FunctionProto>> {
        // The code counts for the account of its text. All realms share the code of the host, so that code is not
        // memory of a guest (docs/js-engine-design.md, section 2b).
        let guest = self.heap.enter_account(proto.origin.of_guest());
        // The parse and the compile are work: a script cannot hide them from the step limit.
        self.steps += crate::compiler::later_steps(proto);
        let r = crate::compiler::compile_later(&mut self.heap, proto);
        self.heap.enter_account(guest);
        let code = match r {
            Ok(p) => p,
            // The parser and the compiler need more stack than the call has.
            Err(w) if w == crate::compiler::TOO_DEEP => return self.range_err("Maximum call stack size exceeded"),
            Err(w) => return self.unsupported(&w),
        };
        if let ObjectKind::Closure(c) = &mut self.heap.obj_mut(func).kind {
            c.proto = code.clone();
        }
        Ok(code)
    }

    /// Compile each function of the shared code that waits for its first call, and return the number of all its
    /// functions. A test uses it to find an error of the compiler in a function that no test calls.
    pub fn compile_shared_code(&mut self) -> Result<usize, String> {
        let mut work: Vec<Rc<FunctionProto>> = self.shared_code.values().cloned().collect();
        let mut n = 0;
        while let Some(p) = work.pop() {
            n += 1;
            work.extend(p.protos.iter().cloned());
            if p.later.is_some() {
                let guest = self.heap.enter_account(false);
                let r = crate::compiler::compile_later(&mut self.heap, &p);
                self.heap.enter_account(guest);
                work.extend(r?.protos.iter().cloned());
            }
        }
        Ok(n)
    }

    /// Push the frame of a bytecode function. The arguments are already on the stack: `argc` slots that start at `base`.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub(crate) fn push_frame(&mut self, func: ObjId, this: Value, new_target: Value, base: usize, argc: usize, ret_dst: usize, is_entry: bool, is_construct: bool) -> JsResult<()> {
        let (proto, upvalues) = match &self.heap.obj(func).kind {
            ObjectKind::Closure(c) => (c.proto.clone(), c.upvalues.clone()),
            _ => unreachable!(),
        };
        let proto = if proto.later.is_some() { self.code_of(func, &proto)? } else { proto };
        if proto.is_class_ctor && !is_construct {
            return self.type_err("Class constructor cannot be invoked without 'new'");
        }
        if self.frames.len() >= MAX_FRAMES {
            return self.range_err("Maximum call stack size exceeded");
        }
        let this = if proto.strict || proto.is_arrow || is_construct {
            this
        } else if this.is_nullish() {
            Value::obj(self.realm.global)
        } else if !this.is_object() {
            Value::obj(self.to_object(this)?)
        } else {
            this
        };
        let nregs = proto.nregs as usize;
        if self.stack.len() < base + nregs.max(argc) {
            self.grow_stack(base + nregs.max(argc))?;
        }
        let args = if proto.needs_args { self.stack[base..base + argc].to_vec() } else { Vec::new() };
        if args.len() >= 256 {
            // The copy of a long argument list is memory of the frame.
            self.heap.charge(args.len() * 8);
        }
        let filled = argc.min(proto.nparams as usize);
        self.stack[base + filled..base + nregs].fill(Value::UNDEFINED);
        if let Some(r) = proto.argc_reg {
            self.stack[base + r as usize] = Value::int(argc as i32);
        }
        self.frames.push(Frame { proto, func: Some(func), upvalues, base, pc: 0, ret_dst, this, new_target, args, is_entry, is_construct, gen: None });
        Ok(())
    }

    /// A call of the closure `callee` in strict code, at the instruction before `pc`. If the call is in tail position,
    /// replace the frame `fi` (the top frame) with the frame of the callee, and return `Some`. If not, change nothing.
    ///
    /// The call is in tail position if the next instruction returns its result `dst`, and the frame has nothing to do
    /// at the return: no handler, no generator, no result of `new`. On `Some(Err)`, the frame `fi` does not exist.
    #[allow(clippy::too_many_arguments)]
    fn tail_call(&mut self, fi: usize, pc: usize, dst: Reg, callee: ObjId, this: Value, abs: usize, argc: usize) -> Option<JsResult<()>> {
        let f = &self.frames[fi];
        // Trusted code keeps its frame: `error.stack` shows each call of trusted code, and the host finds a call
        // of a function that a script can change by the line of its caller (docs/js-engine-design.md, section 2c).
        if f.proto.trusted {
            return None;
        }
        // The result can go through forward jumps (the end of `a ? f() : g()`).
        let mut at = pc;
        for _ in 0..4 {
            match f.proto.code[at] {
                Instr::Return { src } if src == dst => break,
                Instr::Jmp { target } if target as usize > at => at = target as usize,
                _ => return None,
            }
        }
        if !matches!(f.proto.code[at], Instr::Return { .. }) || f.is_construct || f.gen.is_some() || f.proto.is_generator || f.proto.is_async {
            return None;
        }
        if self.handlers.last().is_some_and(|h| h.frame >= fi) {
            return None;
        }
        // A class constructor throws. The error belongs to the frame of the caller.
        if matches!(&self.heap.obj(callee).kind, ObjectKind::Closure(c) if c.proto.is_class_ctor) {
            return None;
        }
        let f = self.frames.pop().unwrap();
        self.stack.copy_within(abs..abs + argc, f.base);
        Some(self.push_frame(callee, this, Value::UNDEFINED, f.base, argc, f.ret_dst, f.is_entry, false))
    }

    /// The native code must not go deeper: the count of native levels or the stack of the thread is at its limit.
    #[inline(always)]
    pub(crate) fn too_deep(&self) -> bool {
        self.native_depth >= MAX_NATIVE_DEPTH || crate::guard::stack_low()
    }

    /// Throw a RangeError when the stack of the thread is at its limit (`guard`). A native function that
    /// recurses in Rust calls this at its entry.
    #[inline(never)]
    pub fn check_stack(&mut self) -> JsResult<()> {
        if crate::guard::stack_low() {
            return self.range_err("Maximum call stack size exceeded");
        }
        Ok(())
    }

    fn call_native(&mut self, func: NativeFn, this: Value, args: &[Value], new_target: Value) -> JsResult<Value> {
        if self.too_deep() {
            return self.range_err("Maximum call stack size exceeded");
        }
        self.native_depth += 1;
        self.new_target = new_target;
        // A change that a native function makes does not go to a kept copy (`Heap::through`).
        let through = std::mem::replace(&mut self.heap.through, false);
        let r = func(self, this, args);
        self.heap.through = through;
        self.native_depth -= 1;
        // The native function returns to code that is not trusted.
        if self.boundary_due && !self.heap.trusted {
            self.at_boundary();
        }
        r
    }

    /// Set the function that the engine calls at a boundary: the point where code that is not trusted
    /// continues after trusted code or a native function asked for the call (`request_boundary`). A host uses
    /// it for the work that must wait until its own algorithm is at its end, because the work runs scripts.
    pub fn set_boundary_hook(&mut self, hook: Option<fn(&mut Vm)>) {
        self.boundary_hook = hook;
    }

    /// Ask for one call of the boundary hook before the next instruction of code that is not trusted.
    /// Without a function of a script on the stack, no boundary comes: the host does the work itself.
    pub fn request_boundary(&mut self) {
        self.boundary_due = true;
    }

    /// Take the request for the boundary hook: the host does the work now.
    pub fn take_boundary(&mut self) -> bool {
        std::mem::take(&mut self.boundary_due)
    }

    #[cold]
    #[inline(never)]
    fn at_boundary(&mut self) {
        self.boundary_due = false;
        if let Some(hook) = self.boundary_hook {
            // The hook runs scripts as a native function does.
            let (trusted, through) = (self.heap.trusted, std::mem::replace(&mut self.heap.through, false));
            self.native_depth += 1;
            hook(self);
            self.native_depth -= 1;
            self.heap.trusted = trusted;
            self.heap.through = through;
        }
    }

    /// Call a JS function from Rust.
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let Some(o) = f.as_obj() else { return self.type_err("not a function") };
        let ob = self.heap.obj(o);
        if ob.realm != self.heap.realm_id && matches!(ob.kind, ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. }) {
            return self.call_cross(ob.realm, f, this, args);
        }
        match &ob.kind {
            ObjectKind::Closure(_) => {
                let base = self.stack_top();
                if self.stack.len() < base + args.len() {
                    self.grow_stack(base + args.len())?;
                }
                self.stack[base..base + args.len()].copy_from_slice(args);
                self.push_frame(o, this, Value::UNDEFINED, base, args.len(), 0, true, false)?;
                self.run_nested()
            }
            ObjectKind::Native { func, .. } => {
                let func = *func;
                self.call_native(func, this, args, Value::UNDEFINED)
            }
            ObjectKind::NativeClosure { func, .. } => {
                let func = *func;
                self.callee = f;
                self.call_native(func, this, args, Value::UNDEFINED)
            }
            ObjectKind::Bound { target, this: bthis, args: bargs } => {
                let (target, bthis) = (*target, *bthis);
                let mut all = bargs.clone();
                // A chain of bound functions recurses here without a native level.
                self.check_stack()?;
                all.extend_from_slice(args);
                self.call(target, bthis, &all)
            }
            ObjectKind::Proxy { .. } => crate::builtins::proxy::call(self, o, this, args),
            ObjectKind::HtmlDda => Ok(Value::NULL),
            ObjectKind::Host(h) if h.html_dda().is_some() => {
                let func = h.html_dda().expect("a function");
                self.call_native(func, f, args, Value::UNDEFINED)
            }
            _ => self.type_err("not a function"),
        }
    }

    /// Call a bytecode function without arguments. If no native function runs, the GC can run during the call.
    /// Thus the caller must not hold a value that is not a root.
    pub(crate) fn call_top(&mut self, f: ObjId) -> JsResult<Value> {
        if self.slice.suspended {
            return self.refuse_run();
        }
        let from = self.enter_realm(self.heap.obj(f).realm);
        let base = self.stack_top();
        let r = match self.push_frame(f, Value::UNDEFINED, Value::UNDEFINED, base, 0, 0, true, false) {
            Ok(()) if self.native_depth > 0 => self.run_nested(),
            Ok(()) => self.run(),
            Err(e) => Err(e),
        };
        self.leave_realm(from);
        r
    }

    /// Rust code runs after a change of the frames: say if the innermost function is trusted code
    /// (docs/js-engine-design.md, section 2c). A suspended run has frames, but none of its code runs.
    pub(crate) fn sync_trust(&mut self) {
        self.heap.trusted = !self.slice.suspended && self.frames.len() > self.view_floor && self.frames.last().is_some_and(|f| f.proto.trusted);
        self.heap.through = false;
    }

    /// Run `f` in the view of the scripts (docs/js-engine-design.md, section 2c, "The view of the scripts"): the
    /// reads and the calls that `f` makes see each guarded object as code that is not trusted sees it, also when
    /// trusted code called the native function that calls this. A function that `f` calls runs in its own mode.
    /// A host converts a value of a script with it: the conversions of Web IDL see the objects of the script as
    /// the script sees them. A host must not give `f` a value of its own bindings.
    pub fn in_script_view<T>(&mut self, f: impl FnOnce(&mut Vm) -> T) -> T {
        let floor = std::mem::replace(&mut self.view_floor, self.frames.len());
        let (trusted, through) = (self.heap.trusted, self.heap.through);
        self.heap.trusted = false;
        self.heap.through = false;
        let r = f(self);
        self.view_floor = floor;
        self.heap.trusted = trusted;
        self.heap.through = through;
        r
    }

    pub(crate) fn run_nested(&mut self) -> JsResult<Value> {
        // The Rust code that called is an instruction of a function (a getter that it calls) or a native function.
        let through = self.heap.through;
        if self.too_deep() {
            self.frames.pop();
            self.sync_trust();
            self.heap.through = through && self.heap.trusted;
            return self.range_err("Maximum call stack size exceeded");
        }
        if self.slice.suspended {
            self.frames.pop();
            self.sync_trust();
            self.heap.through = through && self.heap.trusted;
            return self.refuse_run();
        }
        self.native_depth += 1;
        let run_depth = std::mem::replace(&mut self.run_depth, self.native_depth);
        let mark = self.heap.gc_mark();
        self.gc_marks.push(mark);
        self.heap.set_gc_base(Some(mark));
        let r = self.run();
        self.heap.through = through && self.heap.trusted;
        self.run_depth = run_depth;
        self.safe_native = usize::MAX;
        // The Rust code that gets the result can hold all values that are live after this point.
        // Thus this is the last point at which a collection can free the garbage of this run alone.
        if self.heap.gc_due() {
            let v = match r {
                Ok(v) | Err(v) => v,
            };
            self.gc_with(&[v]);
        }
        self.gc_marks.pop();
        self.heap.set_gc_base(self.gc_marks.last().copied());
        self.native_depth -= 1;
        // A getter or a setter of trusted code returns to an instruction of code that is not trusted, and no
        // native function is between them: the boundary comes now, before the next instruction.
        if self.boundary_due && !self.heap.trusted && self.native_depth == self.run_depth {
            self.at_boundary();
        }
        r
    }

    /// `new f(...args)`. `new_target` is usually equal to `f`.
    pub fn construct(&mut self, f: Value, args: &[Value], new_target: Value) -> JsResult<Value> {
        if !self.is_constructor(f) {
            return self.type_err("not a constructor");
        }
        let o = f.as_obj().unwrap();
        let ob = self.heap.obj(o);
        if ob.realm != self.heap.realm_id && matches!(ob.kind, ObjectKind::Closure(_) | ObjectKind::Native { .. }) {
            return self.construct_cross(ob.realm, f, args, new_target);
        }
        match &ob.kind {
            ObjectKind::Closure(c) => {
                let derived = c.proto.is_derived;
                let this = if derived { Value::EMPTY } else { Value::obj(self.create_from_ctor(new_target, self.realm.object_proto, ObjectKind::Ordinary)?) };
                let base = self.stack_top();
                if self.stack.len() < base + args.len() {
                    self.grow_stack(base + args.len())?;
                }
                self.stack[base..base + args.len()].copy_from_slice(args);
                self.push_frame(o, this, new_target, base, args.len(), 0, true, true)?;
                self.run_nested()
            }
            ObjectKind::Native { func, .. } => {
                let func = *func;
                self.call_native(func, Value::UNDEFINED, args, new_target)
            }
            ObjectKind::Bound { target, args: bargs, .. } => {
                let target = *target;
                let mut all = bargs.clone();
                self.check_stack()?;
                all.extend_from_slice(args);
                let nt = if new_target == f { target } else { new_target };
                self.construct(target, &all, nt)
            }
            ObjectKind::Proxy { .. } => crate::builtins::proxy::construct(self, o, args, new_target),
            _ => unreachable!(),
        }
    }

    /// Create a new object. Its prototype comes from `new_target.prototype`. When that is not an object, use `default`.
    pub fn create_from_ctor(&mut self, new_target: Value, default: ObjId, kind: ObjectKind) -> JsResult<ObjId> {
        let mut proto = default;
        if let Some(nt) = new_target.as_obj() {
            let p = self.get(nt, PropKey::Atom(self.names.prototype), new_target)?;
            match p.as_obj() {
                Some(p) => proto = p,
                // GetFunctionRealm throws for a revoked proxy.
                None if matches!(self.heap.obj(nt).kind, ObjectKind::Proxy { handler, .. } if handler.is_null()) => {
                    return self.type_err("The proxy is revoked");
                }
                None => proto = self.default_proto_for(new_target, default)?,
            }
        }
        Ok(self.heap.alloc_object(Value::obj(proto), kind))
    }

    /// The checks of GlobalDeclarationInstantiation. They run before the script makes its first binding.
    /// Thus a script that fails here makes no binding.
    fn check_global_declarations(&mut self, proto: &FunctionProto) -> JsResult<()> {
        let g = self.realm.global;
        let mut vars = Vec::new();
        let mut funcs = Vec::new();
        for i in proto.code.iter() {
            let (name, lex) = match *i {
                Instr::DeclGlobalLex { name, .. } => (name, true),
                Instr::DeclGlobalVar { name } => {
                    vars.push(name);
                    (name, false)
                }
                Instr::DeclGlobalFunc { name, .. } => {
                    funcs.push(name);
                    (name, false)
                }
                _ => continue,
            };
            let restricted = lex && matches!(self.get_own_prop(g, PropKey::Atom(name)), Some(p) if p.flags() & CONFIGURABLE == 0);
            if restricted || self.global_lex.contains_key(&name) {
                let n = self.heap.atom_to_rust(name);
                return self.throw(ErrorType::Syntax, &format!("Identifier '{n}' has already been declared"));
            }
        }
        let extensible = self.heap.obj(g).extensible;
        for name in funcs {
            let ok = match self.get_own_prop(g, PropKey::Atom(name)) {
                None => extensible,
                Some(p) => {
                    let flags = p.flags();
                    flags & CONFIGURABLE != 0 || (flags & ACCESSOR == 0 && flags & WRITABLE != 0 && flags & ENUMERABLE != 0)
                }
            };
            if !ok {
                return self.type_err("Cannot declare global function");
            }
        }
        for name in vars {
            if !extensible && self.get_own_prop(g, PropKey::Atom(name)).is_none() {
                return self.type_err("Cannot declare global variable: global object is not extensible");
            }
        }
        Ok(())
    }

    /// Run a compiled program (a script or eval).
    pub fn run_program(&mut self, proto: Rc<FunctionProto>) -> JsResult<Value> {
        if self.slice.suspended {
            return self.refuse_run();
        }
        self.push_program(proto)?;
        if self.native_depth > 0 {
            self.run_nested()
        } else {
            self.run()
        }
    }

    /// Push the frame of a compiled program.
    pub(crate) fn push_program(&mut self, proto: Rc<FunctionProto>) -> JsResult<()> {
        self.check_global_declarations(&proto)?;
        let base = self.stack_top();
        let nregs = proto.nregs as usize;
        if self.stack.len() < base + nregs {
            self.grow_stack(base + nregs)?;
        }
        self.stack[base..base + nregs].fill(Value::UNDEFINED);
        if self.frames.len() >= MAX_FRAMES {
            return self.range_err("Maximum call stack size exceeded");
        }
        self.frames.push(Frame {
            proto,
            func: None,
            upvalues: Rc::from(Vec::new()),
            base,
            pc: 0,
            ret_dst: 0,
            this: Value::obj(self.realm.global),
            new_target: Value::UNDEFINED,
            args: Vec::new(),
            is_entry: true,
            is_construct: false,
            gen: None,
        });
        Ok(())
    }

    /// A call of the form `eval(...)` in frame `fi`. If the called value is the built-in `eval`, this is a direct eval:
    /// the code sees the variables of the caller. If not, this is a normal call.
    fn direct_eval_call(&mut self, fi: usize, idx: u32, callee: Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let is_eval = callee.as_obj().is_some_and(|o| self.realm.intrinsics.get("eval") == Some(&o));
        if !is_eval {
            if !self.is_callable(callee) {
                let what = self.describe(callee);
                return self.type_err(&format!("{what} is not a function"));
            }
            return self.call(callee, this, args);
        }
        let x = args.first().copied().unwrap_or(Value::UNDEFINED);
        let object = self.code_of_object(x);
        let Some(s) = object.or(x.as_str()) else { return Ok(x) };
        let src = self.heap.str_data(s).clone();
        let f = &self.frames[fi];
        let site = f.proto.rare.as_ref().expect("the function has the call site").eval_sites[idx as usize].clone();
        let mut cells = Vec::with_capacity(site.captures.len());
        for d in &site.captures {
            let c = if d.from_local { self.stack[f.base + d.index as usize].as_cell() } else { Some(f.upvalues[d.index as usize]) };
            match c {
                Some(c) => cells.push(c),
                None => return self.unsupported("direct eval: a variable is not in a box"),
            }
        }
        let (func, fthis, nt) = (f.func, f.this, f.new_target);
        self.direct_eval((&src, object.is_some()), &site, cells, func, fthis, nt)
    }

    /// Run the compiled code of a direct `eval`. The frame has the function, `this` and `new.target` of the caller.
    pub(crate) fn run_eval(&mut self, proto: Rc<FunctionProto>, upvalues: Rc<[CellId]>, func: Option<ObjId>, this: Value, new_target: Value) -> JsResult<Value> {
        let base = self.stack_top();
        let nregs = proto.nregs as usize;
        if self.stack.len() < base + nregs {
            self.grow_stack(base + nregs)?;
        }
        self.stack[base..base + nregs].fill(Value::UNDEFINED);
        if self.frames.len() >= MAX_FRAMES {
            return self.range_err("Maximum call stack size exceeded");
        }
        self.frames.push(Frame { proto, func, upvalues, base, pc: 0, ret_dst: 0, this, new_target, args: Vec::new(), is_entry: true, is_construct: false, gen: None });
        self.run_nested()
    }

    // ---- GC ----

    /// A safepoint of the interpreter: collect if the allocated amount is more than the threshold.
    /// The result is true if the heap is full after the collection: the caller ends the task (`fatal` is set).
    #[inline]
    pub(crate) fn maybe_gc(&mut self) -> bool {
        if self.heap.gc_due() || self.gc_request > self.gc_marks.len() {
            return self.gc_at_safepoint();
        }
        false
    }

    #[cold]
    #[inline(never)]
    fn gc_at_safepoint(&mut self) -> bool {
        self.gc_with(&[]);
        if self.heap.limit == usize::MAX {
            return false;
        }
        // The heap holds more than the limit after the collection. If a native function runs, the collection
        // freed only the young items: older garbage can stay until that function returns
        // (docs/js-engine-design.md, section 2).
        if self.heap.over_limit() {
            self.heap.release_empty_blocks();
        }
        let full = self.heap.over_limit();
        if full && self.fatal.is_none() {
            self.fatal = Some(EngineError::OutOfMemory);
            self.full_calls = 2;
            self.heap.start_grace();
        }
        full
    }

    /// Ask for a collection. A native function cannot collect directly. The next safepoint of the interpreter
    /// collects the young items. Then each outer run does the same at its next safepoint, and a full collection
    /// runs when no native function is active.
    pub fn request_gc(&mut self) {
        self.gc_request = usize::MAX;
    }

    /// AddToKeptObjects: keep `v` alive until the current job ends.
    pub(crate) fn keep_during_job(&mut self, v: Value) {
        if v.is_object() || v.as_sym().is_some() {
            self.kept_alive.insert(v.bits(), v);
        }
    }

    /// ClearKeptObjects. The host calls this when no script runs.
    pub fn clear_kept_objects(&mut self) {
        self.kept_alive.clear();
    }

    /// After a collection: queue the cleanup job of each FinalizationRegistry that has a collected target.
    fn queue_cleanup_jobs(&mut self) {
        for registry in std::mem::take(&mut self.heap.finalize_ready) {
            self.jobs.push_back(crate::builtins::promise::Job::Cleanup { registry });
        }
    }

    /// A full collection. Return the number of freed items. If a native function runs, this function does nothing:
    /// Rust code holds values that the GC cannot see. A native function uses `safepoint`.
    pub fn gc(&mut self) -> usize {
        if self.native_depth == 0 {
            self.gc_with(&[])
        } else {
            0
        }
    }

    /// A safepoint for the host, between two calls into the engine: a full collection if one is due.
    /// A collection in a call that a native function makes frees only the young items. Thus this function also
    /// collects when the count of the guest account can have much garbage, and before the two calls after an
    /// `OutOfMemory`: the first of them can drop the memory, and the second one must not end because of it.
    /// `held` has the values that the host holds and that are not in a handle. Inside a native function this
    /// function does nothing.
    pub fn host_safepoint(&mut self, held: &[Value]) {
        if self.native_depth == 0 && (self.heap.gc_due() || self.gc_request > 0 || self.full_calls > 0 || self.heap.guest_stale()) {
            self.full_calls = self.full_calls.saturating_sub(1);
            self.gc_with(held);
        }
    }

    /// Collect at a safepoint of the interpreter. If no native function runs, this is a full collection. If not,
    /// the collection frees only items that were allocated after the innermost run of the interpreter started.
    fn gc_with(&mut self, extra: &[Value]) -> usize {
        self.count_extra_bytes();
        let freed = if self.native_depth == 0 {
            // A full collection frees a realm that has no live object. Thus the roots have only the realms that
            // are in use, and the mark phase asks for the roots of each other realm that it finds.
            // The roots of the realms that are in use (the current realm, and the realms that `enter_realm`
            // left) also come from that question: then the mark phase knows the realm of each of them.
            let roots = self.roots(extra, false);
            let mut in_use = self.realm_stack.clone();
            in_use.push(self.heap.realm_id);
            // A template object lives as long as its realm.
            let templates: Vec<((u32, u32, u16), Value)> = self.templates.iter().map(|(k, v)| (*k, *v)).collect();
            let kept = self.shadow_realm_roots();
            let (realms, current) = (&self.realms, (&self.realm, &self.global_lex, &self.modules));
            let current_id = self.heap.realm_id;
            let (freed, seen) = self.heap.collect_realms(roots, &in_use, &mut |id, work| {
                if id == current_id {
                    current.0.trace(work);
                    work.extend(current.1.values().map(|(v, _)| *v));
                    current.2.trace(work);
                } else if let Some(Some(p)) = realms.get(id as usize) {
                    p.trace(work);
                }
                work.extend(templates.iter().filter(|t| t.0 .2 == id).map(|t| t.1));
                work.extend(kept.iter().filter(|k| k.0 == id).map(|k| k.1));
            });
            let seen = |id: u16| seen.get(id as usize).copied().unwrap_or(false);
            for (key, _) in templates {
                if !seen(key.2) {
                    self.templates.remove(&key);
                }
            }
            for id in 0..self.realms.len() {
                if self.realms[id].is_some() && !seen(id as u16) {
                    self.realms[id] = None;
                    self.heap.set_realm_guest(id as u16, false);
                    self.free_realms.push(id as u16);
                    self.intl.fallback_symbols.remove(&(id as u16));
                    if let Some(hooks) = self.realm_hooks {
                        (hooks.freed)(self, id as u16);
                    }
                }
            }
            freed
        } else if let Some(mark) = self.gc_marks.last().copied() {
            let roots = self.roots(extra, true);
            self.heap.collect_young(roots, mark)
        } else {
            return 0;
        };
        self.gc_request = self.gc_request.min(self.gc_marks.len());
        self.queue_cleanup_jobs();
        freed
    }

    /// For a full collection: the values that live while a realm lives, as (realm, value).
    /// - The realm of a ShadowRealm keeps the realm that made it (`Modules::outer`), so the id of that realm
    ///   does not go to a new realm. The value is the global object of the realm that made it.
    /// - A load of a ShadowRealm realm that waits for the host keeps that realm while a realm that continues
    ///   the load lives (`continue_module_loads`): the realm that made it, and the realms that made that one.
    ///   No script must refer to the ShadowRealm object: the promise of the load settles later.
    fn shadow_realm_roots(&self) -> Vec<(u16, Value)> {
        let here = self.heap.realm_id;
        let modules = |r: u16| if r == here { Some(&self.modules) } else { self.realms.get(r as usize).and_then(Option::as_ref).map(ParkedRealm::modules) };
        let global = |r: u16| if r == here { Some(self.realm.global) } else { self.realms.get(r as usize).and_then(Option::as_ref).map(|p| p.realm.global) };
        let mut kept = Vec::new();
        for r in 0..self.realms.len() as u16 {
            let Some(m) = modules(r) else { continue };
            let Some((maker, _)) = m.outer.as_ref() else { continue };
            if let Some(g) = global(*maker) {
                kept.push((r, Value::obj(g)));
            }
            let mut waiting = Vec::new();
            m.trace_waiting(&mut waiting);
            if waiting.is_empty() {
                continue;
            }
            // Each step goes to an older realm, so the walk ends; the count is a second limit.
            let mut at = *maker;
            for _ in 0..self.realms.len() {
                kept.extend(waiting.iter().map(|v| (at, *v)));
                match modules(at).and_then(|m| m.outer.as_ref()) {
                    Some((o, _)) => at = *o,
                    None => break,
                }
            }
        }
        kept
    }

    /// Before a collection: count the memory of the VM that is not in the heap areas. A full collection
    /// also makes a register stack small again that a deep recursion made large.
    fn count_extra_bytes(&mut self) {
        let top = self.stack_top();
        if self.native_depth == 0 && self.stack.len() > 4096 && self.stack.len() > (top + 64) * 4 {
            self.stack.truncate(top + 64);
            self.stack.shrink_to_fit();
        }
        if self.native_depth == 0 && self.jobs.is_empty() && self.jobs.capacity() > 16 {
            self.jobs = Default::default();
        }
        if self.native_depth == 0 && self.wasm.frames.is_empty() {
            self.wasm = Default::default();
        }
        let args: usize = self.frames.iter().map(|f| f.args.capacity()).sum();
        self.heap.extra_bytes = (self.stack.capacity() + args) * 8 + self.wasm.bytes() + self.jobs.capacity() * std::mem::size_of::<crate::builtins::promise::Job>() + self.external_bytes;
    }

    /// The bytes of the heap by part. It is for measurements: it reads each item. Code that only a suspended
    /// run holds is in `HeapParts::rest`.
    pub fn heap_parts(&self) -> crate::heap::HeapParts {
        let shared: Vec<Rc<FunctionProto>> = self.shared_code.values().cloned().collect();
        self.heap.parts(&shared)
    }

    /// The host holds `bytes` bytes of memory for the page that are not in the heap: the heap limit counts
    /// them. The next collection uses the new number.
    pub fn set_external_bytes(&mut self, bytes: usize) {
        self.external_bytes = bytes;
    }

    /// The current point in the order of allocation. A native function that has a long loop takes a mark before
    /// the loop and gives it to `safepoint` in the loop.
    pub fn gc_mark(&self) -> GcMark {
        self.heap.gc_mark()
    }

    /// A safepoint for a native function. The collection frees only items that were allocated after `mark`.
    /// `held` must contain each value that the caller got after it took the mark and that it uses after this call.
    /// The values that the caller got before the mark need no entry.
    /// Only the function that took the mark can call this, and not while a call into the engine is active.
    pub fn safepoint(&mut self, mark: GcMark, held: &[Value]) {
        if self.heap.gc_due_after(mark) {
            self.count_extra_bytes();
            let roots = self.roots(held, true);
            self.heap.collect_young(roots, mark);
            self.queue_cleanup_jobs();
        }
    }

    /// The same, also if no collection is due: the next items then use the slots of the garbage, and the heap does not
    /// grow. The embedder calls it between the steps of a long start.
    pub fn collect_after(&mut self, mark: GcMark, held: &[Value]) {
        self.count_extra_bytes();
        let roots = self.roots(held, true);
        self.heap.collect_young(roots, mark);
        self.queue_cleanup_jobs();
    }

    /// `all_realms`: the roots have the state of each realm. If not, they have only the realms that are in use.
    fn roots(&mut self, extra: &[Value], all_realms: bool) -> Vec<Value> {
        let top = self.stack_top();
        let mut roots: Vec<Value> = self.stack[..top.min(self.stack.len())].to_vec();
        roots.extend_from_slice(extra);
        for f in &self.frames {
            roots.push(f.this);
            roots.push(f.new_target);
            roots.extend_from_slice(&f.args);
            if let Some(o) = f.func {
                roots.push(Value::obj(o));
            }
            if let Some(o) = f.gen {
                roots.push(Value::obj(o));
            }
            for c in f.upvalues.iter() {
                roots.push(Value::cell(*c));
            }
        }
        if all_realms {
            self.realm.trace(&mut roots);
            roots.extend(self.global_lex.values().map(|(v, _)| *v));
            self.modules.trace(&mut roots);
        }
        roots.extend(self.kept_alive.values().copied());
        self.handles.trace(&mut roots);
        if let Some(hook) = self.roots_hook {
            hook(self, &mut roots);
        }
        roots.extend(self.intl.symbols().map(Value::sym));
        if all_realms {
            for p in self.realms.iter().flatten() {
                p.trace(&mut roots);
            }
            roots.extend(self.templates.values().copied());
        }
        self.events.trace(&mut roots);
        for j in &self.jobs {
            j.trace(&mut roots);
        }
        roots.extend(self.rejections.iter().map(|p| Value::obj(*p)));
        self.slice.trace(&mut roots);
        self.later_calls.trace(&mut roots);
        self.wasm.trace(&self.heap, &mut roots);
        // Clear the old values above the frame on the stack, so that garbage is not kept alive.
        let len = self.stack.len();
        self.stack[top.min(len)..].fill(Value::UNDEFINED);
        roots
    }

    // ---- Generators ----

    /// Take the top frame off and store it as a `SavedFrame`.
    fn save_frame(&mut self, pc: usize, resume_dst: Option<u16>) -> Box<SavedFrame> {
        let fi = self.frames.len() - 1;
        let mut handlers = Vec::new();
        while self.handlers.last().is_some_and(|h| h.frame == fi) {
            let h = self.handlers.pop().unwrap();
            handlers.push((h.pc, h.dst));
        }
        handlers.reverse();
        // The end of the frame of an async function is not a handler of the function.
        if handlers.first().is_some_and(|h| h.0 == ASYNC_END) {
            handlers.remove(0);
        }
        let f = self.frames.pop().unwrap();
        let regs = self.stack[f.base..f.base + f.proto.nregs as usize].to_vec();
        Box::new(SavedFrame { proto: f.proto, func: f.func, upvalues: f.upvalues, pc, this: f.this, new_target: f.new_target, args: f.args, regs, handlers, resume_dst })
    }

    /// `next`, `return`, and `throw` all go through here. `mode`: 0 is next, 1 is return, 2 is throw.
    pub fn gen_resume(&mut self, this: Value, mode: i32, val: Value) -> JsResult<Value> {
        let gen = match this.as_obj() {
            Some(o) if matches!(self.heap.obj(o).kind, ObjectKind::Generator(_)) => o,
            _ => return self.type_err("not a generator object"),
        };
        let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
        match g.status {
            GenStatus::Running => return self.type_err("Generator is already running"),
            GenStatus::Start if mode != 0 => {
                g.status = GenStatus::Done;
                g.frame = None;
            }
            _ => {}
        }
        let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
        if g.status == GenStatus::Done {
            return match mode {
                0 => Ok(self.iter_result(Value::UNDEFINED, true)),
                1 => Ok(self.iter_result(val, true)),
                _ => Err(val),
            };
        }
        let (v, done, kind) = self.gen_resume_raw(gen, mode, val)?;
        Ok(if kind == 1 && !done { v } else { self.iter_result(v, done) })
    }

    /// Resume a suspended frame. The caller checked the status. Return (value, done, kind of yield).
    pub(crate) fn gen_resume_raw(&mut self, gen: ObjId, mode: i32, val: Value) -> JsResult<(Value, bool, u8)> {
        self.gen_push(gen, mode, val, false)?;
        // The generator object has the realm of its function.
        let from = self.enter_realm(self.heap.obj(gen).realm);
        let r = self.run_nested();
        self.leave_realm(from);
        let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
        if g.status == GenStatus::Running {
            g.status = GenStatus::Done;
            return Ok((r?, true, 0));
        }
        let kind = g.yield_kind;
        Ok((r?, false, kind))
    }

    /// Push the saved frame of a generator as the entry frame of a run. `val` and `mode` are the values that the
    /// `yield` gets. With `async_end`, the frame is the frame of an async function.
    pub(crate) fn gen_push(&mut self, gen: ObjId, mode: i32, val: Value, async_end: bool) -> JsResult<()> {
        let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
        if self.frames.len() >= MAX_FRAMES {
            return self.range_err("Maximum call stack size exceeded");
        }
        g.status = GenStatus::Running;
        let f = *g.frame.take().unwrap();
        let base = self.stack_top();
        let n = f.regs.len();
        if self.stack.len() < base + n {
            self.grow_stack(base + n)?;
        }
        self.stack[base..base + n].copy_from_slice(&f.regs);
        if let Some(d) = f.resume_dst {
            self.stack[base + d as usize] = val;
            self.stack[base + d as usize + 1] = Value::int(mode);
        }
        let fi = self.frames.len();
        if async_end {
            self.handlers.push(Handler { frame: fi, pc: ASYNC_END, dst: 0 });
        }
        for (pc, dst) in f.handlers {
            self.handlers.push(Handler { frame: fi, pc, dst });
        }
        self.frames.push(Frame {
            proto: f.proto,
            func: f.func,
            upvalues: f.upvalues,
            base,
            pc: f.pc,
            ret_dst: 0,
            this: f.this,
            new_target: f.new_target,
            args: f.args,
            is_entry: true,
            is_construct: false,
            gen: Some(gen),
        });
        Ok(())
    }

    /// Continue an async function after an `await`: `mode` 0 gives `val` to the `await`, and `mode` 2 throws it.
    /// The run ends at the next `await` or at the end of the function. An error is an error that a script cannot catch.
    pub(crate) fn async_resume(&mut self, gen: ObjId, mode: i32, val: Value) -> JsResult<()> {
        let pushed = if self.too_deep() { self.range_err("Maximum call stack size exceeded") } else { self.gen_push(gen, mode, val, true) };
        if let Err(e) = pushed {
            // The function cannot continue: its promise gets the error.
            let p = self.async_done(gen);
            crate::builtins::promise::settle(self, p, 2, e);
            return Ok(());
        }
        let from = self.enter_realm(self.heap.obj(gen).realm);
        let r = self.run_nested();
        self.leave_realm(from);
        r.map(|_| ())
    }

    /// The frame `fi` of the generator object `gen` returned `v`, and it is not on the frame stack any more.
    /// The result is the value for the caller. For an async function, `v` resolves the promise of the call,
    /// and the caller gets the promise.
    #[cold]
    #[inline(never)]
    fn gen_frame_return(&mut self, gen: ObjId, fi: usize, v: Value) -> JsResult<Value> {
        let ObjectKind::Generator(g) = &self.heap.obj(gen).kind else { unreachable!() };
        if g.promise.is_none() {
            return Ok(v);
        }
        while self.handlers.last().is_some_and(|h| h.frame >= fi) {
            self.handlers.pop();
        }
        let p = self.async_done(gen);
        crate::builtins::promise::resolve_promise(self, p, v)?;
        Ok(Value::obj(p))
    }

    /// The frame of an async function ended. Return the promise of the call.
    fn async_done(&mut self, gen: ObjId) -> ObjId {
        let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
        g.status = GenStatus::Done;
        g.frame = None;
        g.promise.expect("the frame of an async function has a promise")
    }

    /// The call half of `yield*` in an async generator. Return (value, 0) after a call, or (received, 2) if
    /// the mode is return and the iterator has no return method.
    fn yield_star_call(&mut self, it: Value, next: Value, received: Value, mode: i32) -> JsResult<(Value, i32)> {
        let res = match mode {
            0 => self.call(next, it, &[received])?,
            2 => {
                let k = self.heap.atom("throw");
                let m = self.get_v(it, PropKey::Atom(k))?;
                if m.is_nullish() {
                    // Debt: the specification awaits the result of the return method here.
                    self.iter_close(it)?;
                    return self.type_err("The iterator does not provide a 'throw' method");
                }
                self.call(m, it, &[received])?
            }
            _ => {
                let m = self.get_v(it, PropKey::Atom(self.names.return_))?;
                if m.is_nullish() {
                    return Ok((received, 2));
                }
                self.call(m, it, &[received])?
            }
        };
        Ok((res, 0))
    }

    /// One step of `yield*`. Return (value, result): 0 means yield this result object, 1 means the inner iterator finished, 2 means return.
    fn yield_star_step(&mut self, it: Value, next: Value, received: Value, mode: i32) -> JsResult<(Value, i32)> {
        let res = match mode {
            0 => self.call(next, it, &[received])?,
            2 => {
                let k = self.heap.atom("throw");
                let m = self.get_v(it, PropKey::Atom(k))?;
                if m.is_nullish() {
                    self.iter_close(it)?;
                    return self.type_err("The iterator does not provide a 'throw' method");
                }
                self.call(m, it, &[received])?
            }
            _ => {
                let m = self.get_v(it, PropKey::Atom(self.names.return_))?;
                if m.is_nullish() {
                    return Ok((received, 2));
                }
                self.call(m, it, &[received])?
            }
        };
        let Some(r) = res.as_obj() else { return self.type_err("Iterator result is not an object") };
        let done = self.get(r, PropKey::Atom(self.names.done), res)?;
        if !self.to_boolean(done) {
            return Ok((res, 0));
        }
        let v = self.get(r, PropKey::Atom(self.names.value), res)?;
        Ok((v, if mode == 1 { 2 } else { 1 }))
    }

    // ---- Exceptions ----

    /// A value is thrown. Find a handler. If found, unwind the frame to it and return `Ok`. If not found, exit this `run`.
    /// Drop the frames of a run from its entry frame on, as an error that no script can catch does.
    pub(crate) fn drop_frames(&mut self, entry: usize) {
        let fatal = self.fatal.replace(EngineError::Suspended);
        let _ = self.handle_throw(Value::EMPTY, entry);
        self.fatal = fatal;
    }

    fn handle_throw(&mut self, v: Value, entry: usize) -> Unwound {
        if self.fatal.is_none() {
            if let Some(h) = self.handlers.last() {
                if h.frame >= entry {
                    let h = self.handlers.pop().unwrap();
                    if h.pc == ASYNC_END {
                        // No handler of the async function caught the value: the promise of the call is rejected.
                        // The caller of the function gets the promise.
                        self.frames.truncate(h.frame + 1);
                        let f = self.frames.pop().unwrap();
                        let p = self.async_done(f.gen.expect("an async frame has its generator object"));
                        crate::builtins::promise::settle(self, p, 2, v);
                        if f.is_entry {
                            return Unwound::Exit(Ok(Value::obj(p)));
                        }
                        self.stack[f.ret_dst] = Value::obj(p);
                        return Unwound::Caught;
                    }
                    self.frames.truncate(h.frame + 1);
                    let f = &mut self.frames[h.frame];
                    f.pc = h.pc as usize;
                    let at = f.base + h.dst as usize;
                    self.stack[at] = v;
                    return Unwound::Caught;
                }
            }
        }
        while self.handlers.last().is_some_and(|h| h.frame >= entry) {
            let h = self.handlers.pop().unwrap();
            if h.pc == ASYNC_END {
                if let Some(gen) = self.frames.get(h.frame).and_then(|f| f.gen) {
                    self.async_done(gen);
                }
            }
        }
        // Record where the value left the script, for the report of a value that is not an Error object.
        // The same value at a smaller depth is the same throw on its way out: keep the first record.
        if !v.is_empty() && !self.throw_site.as_ref().is_some_and(|(_, old, depth)| *old == v && self.frames.len() < *depth) {
            if let Some(f) = self.frames.last() {
                self.throw_site = Some((crate::bytecode::TraceFrame { proto: f.proto.clone(), pc: f.pc as u32 }, v, self.frames.len()));
            }
        }
        self.frames.truncate(entry);
        Unwound::Exit(Err(v))
    }

    // ---- Execution loop ----

    fn run(&mut self) -> JsResult<Value> {
        // The loop counts its steps in a local variable. It adds them to `steps` at a backward jump, at a call,
        // and here. Thus the loop does not write to memory for each instruction.
        self.run_from(self.frames.len() - 1)
    }

    /// Run the interpreter. The frame `entry` is the entry frame of the run: the top frame, or a frame below the
    /// top frame when a suspended run continues.
    pub(crate) fn run_from(&mut self, entry: usize) -> JsResult<Value> {
        let mut pending = 0u64;
        let r = self.run_loop(entry, &mut pending);
        self.steps += pending;
        self.sync_trust();
        r
    }

    /// The steps are more than `step_stop` at a safepoint of the run with the entry frame `entry`.
    #[cold]
    #[inline(never)]
    fn over_steps(&mut self, entry: usize) -> Over {
        if self.step_limit != 0 && self.steps > self.step_limit {
            self.fatal = Some(EngineError::StepLimit);
            return Over::Stop;
        }
        self.slice_over(entry)
    }

    #[inline(always)]
    fn run_loop(&mut self, entry: usize, pending: &mut u64) -> JsResult<Value> {
        'outer: loop {
            // Each change of the top frame comes here before the next instruction runs. The mode comes first:
            // the boundary hook can change the list of the frames, but not the top frame.
            let trusted = self.frames.last().is_some_and(|f| f.proto.trusted);
            self.heap.trusted = trusted;
            self.heap.through = trusted;
            if self.boundary_due && !trusted {
                self.at_boundary();
                self.heap.trusted = false;
                self.heap.through = false;
            }
            let fi = self.frames.len() - 1;
            let proto = self.frames[fi].proto.clone();
            let base = self.frames[fi].base;
            let mut pc = self.frames[fi].pc;
            let code = &proto.code[..];

            macro_rules! throw {
                ($e:expr) => {{
                    let e = $e;
                    self.frames[fi].pc = pc;
                    match self.handle_throw(e, entry) {
                        Unwound::Caught => continue 'outer,
                        Unwound::Exit(r) => return r,
                    }
                }};
            }
            macro_rules! tri {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(e) => throw!(e),
                    }
                };
            }
            // Add the steps of the loop to the step count. Stop the script at the step limit. At the end of a
            // slice, return to the host: the frame continues at `$resume`, and the steps of the instruction that
            // runs again (`$again`) are not counted.
            macro_rules! count_steps {
                ($resume:expr, $again:expr) => {{
                    self.steps += *pending;
                    *pending = 0;
                    if self.steps > self.step_stop {
                        match self.over_steps(entry) {
                            Over::Stop => throw!(Value::EMPTY),
                            Over::Suspend => {
                                self.frames[fi].pc = $resume;
                                self.steps -= $again;
                                return Err(Value::EMPTY);
                            }
                            Over::Go => {}
                        }
                    }
                }};
            }
            macro_rules! reg {
                ($r:expr) => {
                    self.stack[base + $r as usize]
                };
            }

            loop {
                // The fast loop. It runs the instructions that are most frequent, and only their usual case:
                // numbers, booleans, a hit of an inline cache, an element of a dense array. It calls nothing
                // that needs the full engine, thus it can hold the registers and the heap as two borrows.
                // An arm that cannot finish its instruction changes nothing and leaves the loop: then the
                // general code below runs the same instruction. Each arm must do exactly what the general code does.
                {
                    let heap = &mut self.heap;
                    let regs = &mut self.stack[base..];
                    let frame = &self.frames[fi];
                    macro_rules! r {
                        ($r:expr) => {
                            regs[$r as usize]
                        };
                    }
                    loop {
                        match code[pc] {
                            Instr::Move { dst, src } => r!(dst) = r!(src),
                            Instr::LoadInt { dst, v } => r!(dst) = Value::int(v),
                            Instr::LoadNum { dst, idx } => r!(dst) = Value::num(proto.nums[idx as usize]),
                            Instr::LoadStr { dst, atom } => r!(dst) = heap.atom_value(atom),
                            Instr::LoadUndef { dst } => r!(dst) = Value::UNDEFINED,
                            Instr::LoadNull { dst } => r!(dst) = Value::NULL,
                            Instr::LoadBool { dst, v } => r!(dst) = Value::bool(v),
                            Instr::LoadThis { dst } => r!(dst) = frame.this,
                            Instr::GetBox { dst, boxr } => match r!(boxr).as_cell() {
                                Some(c) => r!(dst) = heap.cell(c),
                                None => break,
                            },
                            Instr::SetBox { boxr, src } => match r!(boxr).as_cell() {
                                Some(c) => heap.set_cell(c, r!(src)),
                                None => break,
                            },
                            Instr::GetUpval { dst, idx } => r!(dst) = heap.cell(frame.upvalues[idx as usize]),
                            Instr::SetUpval { idx, src } => heap.set_cell(frame.upvalues[idx as usize], r!(src)),
                            Instr::CheckTdz { src, .. } => {
                                if r!(src).is_empty() {
                                    break;
                                }
                            }
                            Instr::Bin { op, dst, a, b } => match crate::ops::simple_binary(op, r!(a), r!(b)) {
                                Some(v) => r!(dst) = v,
                                None => break,
                            },
                            Instr::Inc { dst, src } => match r!(src).as_num() {
                                Some(n) => {
                                    r!(dst) = match r!(src).as_int().and_then(|i| i.checked_add(1)) {
                                        Some(i) => Value::int(i),
                                        None => Value::num(n + 1.0),
                                    }
                                }
                                None => break,
                            },
                            Instr::Dec { dst, src } => match r!(src).as_num() {
                                Some(n) => {
                                    r!(dst) = match r!(src).as_int().and_then(|i| i.checked_sub(1)) {
                                        Some(i) => Value::int(i),
                                        None => Value::num(n - 1.0),
                                    }
                                }
                                None => break,
                            },
                            Instr::ToNumeric { dst, src } | Instr::ToNumber { dst, src } => {
                                let v = r!(src);
                                if !v.is_number() {
                                    break;
                                }
                                r!(dst) = v;
                            }
                            Instr::Neg { dst, src } => match r!(src).as_num() {
                                Some(n) => r!(dst) = Value::num(-n),
                                None => break,
                            },
                            Instr::Not { dst, src } => match r!(src).as_bool() {
                                Some(c) => r!(dst) = Value::bool(!c),
                                None => break,
                            },
                            Instr::Jmp { target } => {
                                if (target as usize) <= pc {
                                    // A backward jump is a safepoint: count the steps. The general code stops the
                                    // script at the step limit and runs the GC.
                                    self.steps += *pending;
                                    *pending = 0;
                                    if self.steps > self.step_stop || heap.allocated.get() > heap.gc_threshold {
                                        break;
                                    }
                                }
                                *pending += 1;
                                pc = target as usize;
                                continue;
                            }
                            Instr::JmpTrue { cond, target } => match r!(cond).as_bool() {
                                Some(true) if (target as usize) > pc => {
                                    *pending += 1;
                                    pc = target as usize;
                                    continue;
                                }
                                Some(false) => {}
                                _ => break,
                            },
                            Instr::JmpFalse { cond, target } => match r!(cond).as_bool() {
                                Some(false) if (target as usize) > pc => {
                                    *pending += 1;
                                    pc = target as usize;
                                    continue;
                                }
                                Some(true) => {}
                                _ => break,
                            },
                            Instr::BinI { op, dst, a, imm } => match crate::ops::simple_binary(op, r!(a), Value::int(imm)) {
                                Some(v) => r!(dst) = v,
                                None => break,
                            },
                            Instr::CmpJmpFalseI { op, a, imm, target } => match crate::ops::simple_binary(op, r!(a), Value::int(imm as i32)) {
                                Some(v) => {
                                    if v.as_bool() == Some(false) {
                                        *pending += 1;
                                        pc = target as usize;
                                        continue;
                                    }
                                }
                                None => break,
                            },
                            Instr::CmpJmpFalse { op, a, b, target } => match crate::ops::simple_binary(op, r!(a), r!(b)) {
                                Some(v) => {
                                    if v.as_bool() == Some(false) {
                                        *pending += 1;
                                        pc = target as usize;
                                        continue;
                                    }
                                }
                                None => break,
                            },
                            Instr::JmpNullish { src, target } => {
                                if r!(src).is_nullish() {
                                    *pending += 1;
                                    pc = target as usize;
                                    continue;
                                }
                            }
                            Instr::JmpNotUndef { src, target } => {
                                if !r!(src).is_undefined() {
                                    *pending += 1;
                                    pc = target as usize;
                                    continue;
                                }
                            }
                            Instr::GetNamed { dst, obj, ic, .. } => match r!(obj).as_obj().and_then(|id| heap.ic_get(&proto.caches, ic, id)) {
                                Some(v) => r!(dst) = v,
                                None => break,
                            },
                            Instr::SetNamed { obj, src, ic, .. } => match r!(obj).as_obj() {
                                Some(id) if heap.ic_set(&proto.caches, ic, id, r!(src)) => {}
                                _ => break,
                            },
                            Instr::GetGlobal { dst, ic, .. } => match heap.ic_get_global(&proto.caches, ic, self.realm.global) {
                                Some(v) => r!(dst) = v,
                                None => break,
                            },
                            Instr::SetGlobal { src, ic, .. } => {
                                if !heap.ic_set_global(&proto.caches, ic, self.realm.global, r!(src)) {
                                    break;
                                }
                            }
                            Instr::GetLength { dst, obj } => {
                                let o = r!(obj);
                                if let Some(s) = o.as_str() {
                                    r!(dst) = Value::int(heap.str_len(s) as i32);
                                } else if let Some(ObjectKind::Array(a)) = o.as_obj().map(|id| &heap.obj(id).kind) {
                                    r!(dst) = Value::num(a.length as f64);
                                } else {
                                    break;
                                }
                            }
                            Instr::GetIndexed { dst, obj, key } => {
                                let (o, Some(i)) = (r!(obj), r!(key).as_int()) else { break };
                                if i < 0 {
                                    break;
                                }
                                if let Some(id) = o.as_obj() {
                                    let ObjectKind::Array(a) = &heap.obj(id).kind else { break };
                                    match a.elems.get(i as usize) {
                                        Some(v) if !v.is_empty() => r!(dst) = *v,
                                        _ => break,
                                    }
                                } else {
                                    match o.as_str().and_then(|s| heap.str_index(s, i as usize)) {
                                        Some(v) => r!(dst) = v,
                                        None => break,
                                    }
                                }
                            }
                            Instr::SetIndexed { obj, key, src } => {
                                let (Some(id), Some(i)) = (r!(obj).as_obj(), r!(key).as_int()) else { break };
                                let v = r!(src);
                                if i < 0 {
                                    break;
                                }
                                let ObjectKind::Array(a) = &mut heap.obj_mut(id).kind else { break };
                                match a.elems.get_mut(i as usize) {
                                    Some(e) if !e.is_empty() => *e = v,
                                    _ => {
                                        if !heap.array_add_elem(id, i as u32, v) {
                                            break;
                                        }
                                    }
                                }
                            }
                            _ => break,
                        }
                        pc += 1;
                        *pending += 1;
                    }
                }
                let instr = code[pc];
                pc += 1;
                *pending += 1;
                // An error that this instruction makes reads the position of the instruction from the frame.
                // The fast loop above makes no error, thus it does not write the frame.
                self.frames[fi].pc = pc;
                match instr {
                    Instr::Nop => {}
                    Instr::Move { dst, src } => reg!(dst) = reg!(src),
                    Instr::LoadInt { dst, v } => reg!(dst) = Value::int(v),
                    Instr::LoadNum { dst, idx } => reg!(dst) = Value::num(proto.nums[idx as usize]),
                    Instr::LoadStr { dst, atom } => reg!(dst) = self.heap.atom_value(atom),
                    Instr::LoadBigInt { dst, idx } => reg!(dst) = self.heap.alloc_bigint(proto.rare.as_ref().unwrap().bigints[idx as usize].clone()),
                    Instr::NewRegExp { dst, idx } => reg!(dst) = crate::builtins::regexp::from_literal(self, &proto.rare.as_ref().unwrap().regexps[idx as usize]),
                    Instr::LoadUndef { dst } => reg!(dst) = Value::UNDEFINED,
                    Instr::LoadNull { dst } => reg!(dst) = Value::NULL,
                    Instr::LoadBool { dst, v } => reg!(dst) = Value::bool(v),
                    Instr::LoadEmpty { dst } => reg!(dst) = Value::EMPTY,
                    Instr::LoadThis { dst } => reg!(dst) = self.frames[fi].this,
                    Instr::LoadNewTarget { dst } => reg!(dst) = self.frames[fi].new_target,
                    Instr::LoadCallee { dst } => reg!(dst) = self.frames[fi].func.map(Value::obj).unwrap_or(Value::UNDEFINED),

                    Instr::MakeBox { reg } => {
                        let c = self.heap.alloc_cell(reg!(reg));
                        reg!(reg) = Value::cell(c);
                    }
                    Instr::CopyBox { reg } => {
                        let old = reg!(reg).as_cell().expect("not a box");
                        let c = self.heap.alloc_cell(self.heap.cell(old));
                        reg!(reg) = Value::cell(c);
                    }
                    Instr::GetBox { dst, boxr } => {
                        let c = reg!(boxr).as_cell().expect("not a box");
                        reg!(dst) = self.heap.cell(c);
                    }
                    Instr::SetBox { boxr, src } => {
                        let c = reg!(boxr).as_cell().expect("not a box");
                        let v = reg!(src);
                        self.heap.set_cell(c, v);
                    }
                    Instr::GetUpval { dst, idx } => {
                        let c = self.frames[fi].upvalues[idx as usize];
                        reg!(dst) = self.heap.cell(c);
                    }
                    Instr::SetUpval { idx, src } => {
                        let c = self.frames[fi].upvalues[idx as usize];
                        let v = reg!(src);
                        self.heap.set_cell(c, v);
                    }
                    Instr::CheckTdz { src, name } => {
                        if reg!(src).is_empty() {
                            let n = self.heap.atom_to_rust(name);
                            let n = if n == crate::scope::THIS { "this".to_string() } else { n };
                            throw!(self.make_error(ErrorType::Reference, &format!("Cannot access '{n}' before initialization")));
                        }
                    }
                    Instr::ThrowIfNotEmpty { src } => {
                        if !reg!(src).is_empty() {
                            throw!(self.make_error(ErrorType::Reference, "Super constructor may only be called once"));
                        }
                    }
                    Instr::Throw { src } => throw!(reg!(src)),
                    Instr::ThrowError { kind, msg } => {
                        let m = self.heap.atom_to_rust(msg);
                        let ty = match kind {
                            ErrKind::Type => ErrorType::Type,
                            ErrKind::Reference => ErrorType::Reference,
                            ErrKind::Syntax => ErrorType::Syntax,
                            ErrKind::Range => ErrorType::Range,
                        };
                        throw!(self.make_error(ty, &m));
                    }

                    Instr::ToObject { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = Value::obj(tri!(self.to_object(v)));
                    }
                    Instr::NewScopeObject { dst } => {
                        let o = self.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
                        reg!(dst) = Value::obj(o);
                    }
                    Instr::WithHas { env, name, found } => {
                        let ov = reg!(env + 2);
                        let o = ov.as_obj().expect("a scope is not an object");
                        if tri!(self.with_has(o, PropKey::Atom(name))) {
                            reg!(env) = ov;
                            reg!(env + 1) = ov;
                            pc = found as usize;
                        }
                    }
                    Instr::DynHas { env, name, found } => {
                        let ov = reg!(env + 2);
                        let o = ov.as_obj().expect("a scope is not an object");
                        if self.heap.lookup(o, PropKey::Atom(name)).is_some() {
                            reg!(env) = ov;
                            pc = found as usize;
                        }
                    }
                    Instr::DynGet { dst, env, name } => {
                        let o = reg!(env).as_obj().expect("a scope is not an object");
                        let key = PropKey::Atom(name);
                        reg!(dst) = if tri!(self.has_property(o, key)) {
                            tri!(self.get(o, key, Value::obj(o)))
                        } else if proto.strict {
                            let n = self.heap.atom_to_rust(name);
                            throw!(self.make_error(ErrorType::Reference, &format!("{n} is not defined")))
                        } else {
                            Value::UNDEFINED
                        };
                    }
                    Instr::DynSet { env, name, src } => {
                        let (e, v) = (reg!(env), reg!(src));
                        let key = PropKey::Atom(name);
                        // SetMutableBinding of an object environment: HasProperty runs in sloppy code also. A proxy can see it.
                        let still_exists = tri!(self.has_property(e.as_obj().expect("a scope is not an object"), key));
                        if proto.strict && !still_exists {
                            let n = self.heap.atom_to_rust(name);
                            throw!(self.make_error(ErrorType::Reference, &format!("{n} is not defined")));
                        }
                        tri!(self.put(e, key, v, proto.strict));
                    }
                    Instr::DeclEvalVar { obj, name } => {
                        let o = reg!(obj).as_obj().expect("a scope is not an object");
                        if self.heap.lookup(o, PropKey::Atom(name)).is_none() {
                            self.heap.add_prop(o, PropKey::Atom(name), WEC, Value::UNDEFINED, Value::UNDEFINED);
                        }
                    }
                    Instr::SetEvalVar { obj, name, src } => {
                        let (o, v) = (reg!(obj), reg!(src));
                        tri!(self.put(o, PropKey::Atom(name), v, false));
                    }
                    Instr::EvalGlobalCheck { name, kind } => tri!(self.eval_global_check(name, kind)),
                    Instr::DeclEvalGlobalVar { name } => {
                        let g = self.realm.global;
                        if self.get_own_prop(g, PropKey::Atom(name)).is_none() {
                            self.heap.add_prop(g, PropKey::Atom(name), WEC, Value::UNDEFINED, Value::UNDEFINED);
                        }
                    }
                    Instr::DeclEvalGlobalFunc { name, src } => {
                        let v = reg!(src);
                        tri!(self.decl_eval_global_func(name, v));
                    }
                    Instr::EvalGlobalAnnexB { name, flag } => {
                        let g = self.realm.global;
                        let key = PropKey::Atom(name);
                        let exists = self.get_own_prop(g, key).is_some();
                        let ok = !self.global_lex.contains_key(&name) && (exists || self.heap.obj(g).extensible);
                        if ok && !exists {
                            self.heap.add_prop(g, key, WEC, Value::UNDEFINED, Value::UNDEFINED);
                        }
                        reg!(flag) = Value::bool(ok);
                    }
                    Instr::MapArgument { args, index, boxr } => {
                        let a = reg!(args).as_obj().expect("no arguments object");
                        let c = reg!(boxr).as_cell().expect("a parameter is not in a box");
                        let i = index as usize;
                        if i < self.frames[fi].args.len() {
                            let kind = &mut self.heap.obj_mut(a).kind;
                            if !matches!(kind, ObjectKind::MappedArguments(_)) {
                                *kind = ObjectKind::MappedArguments(Vec::new());
                            }
                            if let ObjectKind::MappedArguments(map) = kind {
                                if map.len() <= i {
                                    map.resize(i + 1, None);
                                }
                                map[i] = Some(c);
                            }
                        }
                    }

                    Instr::GetGlobal { dst, name, ic } => {
                        reg!(dst) = match self.heap.ic_get_global(&proto.caches, ic, self.realm.global) {
                            Some(v) => v,
                            None => {
                                let v = tri!(self.get_global(name));
                                self.ic_fill_global(&proto.caches, ic, name, false);
                                v
                            }
                        };
                    }
                    Instr::SetGlobal { name, src, ic } => {
                        let v = reg!(src);
                        if !self.heap.ic_set_global(&proto.caches, ic, self.realm.global, v) {
                            tri!(self.set_global(name, v, proto.strict));
                            self.ic_fill_global(&proto.caches, ic, name, true);
                        }
                    }
                    Instr::HasGlobal { dst, name } => {
                        let has = self.lex_has(name) || tri!(self.has_property(self.realm.global, PropKey::Atom(name)));
                        reg!(dst) = Value::bool(has);
                    }
                    Instr::SetGlobalChecked { name, src, had } => {
                        if reg!(had) != Value::TRUE {
                            let n = self.heap.atom_to_rust(name);
                            throw!(self.make_error(ErrorType::Reference, &format!("{n} is not defined")));
                        }
                        let v = reg!(src);
                        tri!(self.set_global(name, v, true));
                    }
                    Instr::TypeofGlobal { dst, name } => {
                        let exists = self.lex_has(name) || tri!(self.has_property(self.realm.global, PropKey::Atom(name)));
                        reg!(dst) = if exists {
                            let v = tri!(self.get_global(name));
                            self.typeof_value(v)
                        } else {
                            self.heap.str_from("undefined")
                        };
                    }
                    Instr::DeleteGlobal { dst, name } => {
                        reg!(dst) = if self.lex_has(name) {
                            Value::FALSE
                        } else {
                            Value::bool(tri!(self.delete(self.realm.global, PropKey::Atom(name))))
                        };
                    }
                    Instr::DeclGlobalVar { name } => tri!(self.decl_global_var(name)),
                    Instr::DeclGlobalFunc { name, src } => {
                        let v = reg!(src);
                        tri!(self.decl_global_func(name, v));
                    }
                    Instr::DeclGlobalLex { name, is_const } => tri!(self.decl_global_lex(name, is_const)),
                    Instr::InitGlobalLex { name, src } => {
                        let v = reg!(src);
                        if let Some(e) = self.global_lex.get_mut(&name) {
                            e.0 = v;
                        }
                    }

                    Instr::Bin { op, dst, a, b } => {
                        let (x, y) = (reg!(a), reg!(b));
                        // Fast path: both sides are 32-bit integers.
                        if let (Some(i), Some(j)) = (x.as_int(), y.as_int()) {
                            let fast = match op {
                                BinaryOp::Add => i.checked_add(j).map(Value::int),
                                BinaryOp::Sub => i.checked_sub(j).map(Value::int),
                                BinaryOp::Mul => match i.checked_mul(j) {
                                    Some(0) if i < 0 || j < 0 => None,
                                    r => r.map(Value::int),
                                },
                                BinaryOp::Lt => Some(Value::bool(i < j)),
                                BinaryOp::Le => Some(Value::bool(i <= j)),
                                BinaryOp::Gt => Some(Value::bool(i > j)),
                                BinaryOp::Ge => Some(Value::bool(i >= j)),
                                BinaryOp::StrictEq | BinaryOp::Eq => Some(Value::bool(i == j)),
                                BinaryOp::StrictNe | BinaryOp::Ne => Some(Value::bool(i != j)),
                                BinaryOp::BitAnd => Some(Value::int(i & j)),
                                BinaryOp::BitOr => Some(Value::int(i | j)),
                                BinaryOp::BitXor => Some(Value::int(i ^ j)),
                                _ => None,
                            };
                            if let Some(v) = fast {
                                reg!(dst) = v;
                                continue;
                            }
                        }
                        reg!(dst) = tri!(self.binary(op, x, y));
                    }
                    Instr::Neg { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = match v.as_num() {
                            Some(n) => Value::num(-n),
                            None => tri!(self.unary_slow(UnaryKind::Neg, v)),
                        };
                    }
                    Instr::ToNumber { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = if v.is_number() { v } else { Value::num(tri!(self.to_number(v))) };
                    }
                    Instr::ToNumeric { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = if v.is_number() { v } else { tri!(self.to_numeric(v)) };
                    }
                    Instr::Not { dst, src } => reg!(dst) = Value::bool(!self.to_boolean(reg!(src))),
                    Instr::BitNot { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = match v.as_num() {
                            Some(n) => Value::int(!crate::numconv::to_int32(n)),
                            None => tri!(self.unary_slow(UnaryKind::BitNot, v)),
                        };
                    }
                    Instr::Typeof { dst, src } => reg!(dst) = self.typeof_value(reg!(src)),
                    Instr::Inc { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = match v.as_int().and_then(|i| i.checked_add(1)) {
                            Some(i) => Value::int(i),
                            None => match v.as_num() {
                                Some(n) => Value::num(n + 1.0),
                                None => tri!(self.unary_slow(UnaryKind::Inc, v)),
                            },
                        };
                    }
                    Instr::Dec { dst, src } => {
                        let v = reg!(src);
                        reg!(dst) = match v.as_int().and_then(|i| i.checked_sub(1)) {
                            Some(i) => Value::int(i),
                            None => match v.as_num() {
                                Some(n) => Value::num(n - 1.0),
                                None => tri!(self.unary_slow(UnaryKind::Dec, v)),
                            },
                        };
                    }
                    Instr::ToString { dst, src } => reg!(dst) = tri!(self.to_str(reg!(src))),
                    Instr::ToPropertyKey { dst, src } => {
                        let k = tri!(self.to_key(reg!(src)));
                        reg!(dst) = self.heap.key_to_value(k);
                    }
                    Instr::KeyOnce { obj, key } => {
                        if reg!(key).is_object() {
                            if reg!(obj).is_nullish() {
                                throw!(self.make_error(ErrorType::Type, "Cannot read properties of undefined or null"));
                            }
                            let k = tri!(self.to_key(reg!(key)));
                            reg!(key) = self.heap.key_to_value(k);
                        }
                    }
                    Instr::RequireCoercible { src } => {
                        if reg!(src).is_nullish() {
                            throw!(self.make_error(ErrorType::Type, "Cannot destructure 'undefined' or 'null'"));
                        }
                    }

                    Instr::Jmp { target } => {
                        if (target as usize) < pc {
                            count_steps!(target as usize, 0);
                            if self.maybe_gc() {
                                throw!(Value::EMPTY);
                            }
                        }
                        pc = target as usize;
                    }
                    Instr::JmpTrue { cond, target } => {
                        if self.to_boolean(reg!(cond)) {
                            if (target as usize) < pc {
                                count_steps!(target as usize, 0);
                            }
                            pc = target as usize;
                        }
                    }
                    Instr::JmpFalse { cond, target } => {
                        if !self.to_boolean(reg!(cond)) {
                            if (target as usize) < pc {
                                count_steps!(target as usize, 0);
                            }
                            pc = target as usize;
                        }
                    }
                    Instr::BinI { op, dst, a, imm } => {
                        let (x, y) = (reg!(a), Value::int(imm));
                        reg!(dst) = match crate::ops::num_binary(op, x, y) {
                            Some(r) => r,
                            None => tri!(self.binary(op, x, y)),
                        };
                    }
                    Instr::CmpJmpFalseI { op, a, imm, target } => {
                        let (x, y) = (reg!(a), Value::int(imm as i32));
                        let r = match crate::ops::num_binary(op, x, y) {
                            Some(r) => r,
                            None => tri!(self.binary(op, x, y)),
                        };
                        if r.as_bool() == Some(false) {
                            pc = target as usize;
                        }
                    }
                    Instr::CmpJmpFalse { op, a, b, target } => {
                        // The jump is always forward. A comparison gives a boolean.
                        let (x, y) = (reg!(a), reg!(b));
                        let r = match crate::ops::num_binary(op, x, y) {
                            Some(r) => r,
                            None => tri!(self.binary(op, x, y)),
                        };
                        if r.as_bool() == Some(false) {
                            pc = target as usize;
                        }
                    }
                    Instr::JmpNullish { src, target } => {
                        if reg!(src).is_nullish() {
                            pc = target as usize;
                        }
                    }
                    Instr::JmpNotUndef { src, target } => {
                        if !reg!(src).is_undefined() {
                            pc = target as usize;
                        }
                    }

                    Instr::NewObject { dst } => {
                        let o = self.heap.alloc_object(Value::obj(self.realm.object_proto), ObjectKind::Ordinary);
                        reg!(dst) = Value::obj(o);
                    }
                    Instr::NewArray { dst } => reg!(dst) = Value::obj(self.new_array(Vec::new())),
                    Instr::ArrayPush { arr, src } => {
                        let v = reg!(src);
                        let a = reg!(arr).as_obj().unwrap();
                        let room = self.heap.room();
                        if let ObjectKind::Array(d) = &mut self.heap.obj_mut(a).kind {
                            let grown = d.push(v, room);
                            d.length = d.elems.len() as u32;
                            if grown != 0 {
                                self.heap.charge(grown);
                            }
                        }
                    }
                    Instr::ArrayPushHole { arr } => {
                        let a = reg!(arr).as_obj().unwrap();
                        let room = self.heap.room();
                        if let ObjectKind::Array(d) = &mut self.heap.obj_mut(a).kind {
                            let grown = d.push(Value::EMPTY, room);
                            d.length = d.elems.len() as u32;
                            if grown != 0 {
                                self.heap.charge(grown);
                            }
                        }
                    }
                    Instr::ArraySpread { arr, src } => {
                        let a = reg!(arr).as_obj().unwrap();
                        let s = reg!(src);
                        tri!(self.iterate(s, &mut |vm, v| {
                            let room = vm.heap.room();
                            if let ObjectKind::Array(d) = &mut vm.heap.obj_mut(a).kind {
                                let grown = d.push(v, room);
                                d.length = d.elems.len() as u32;
                                vm.heap.charge(grown);
                            }
                            Ok(())
                        }));
                    }
                    Instr::GetNamed { dst, obj, name, ic } => {
                        let o = reg!(obj);
                        if let Some(id) = o.as_obj() {
                            if let Some(v) = self.heap.ic_get(&proto.caches, ic, id) {
                                reg!(dst) = v;
                                continue;
                            }
                        }
                        reg!(dst) = tri!(self.get_named_miss(&proto.caches, ic, o, name));
                    }
                    Instr::GetLength { dst, obj } => {
                        let o = reg!(obj);
                        if let Some(id) = o.as_obj() {
                            if let ObjectKind::Array(a) = &self.heap.obj(id).kind {
                                reg!(dst) = Value::num(a.length as f64);
                                continue;
                            }
                        } else if let Some(s) = o.as_str() {
                            reg!(dst) = Value::int(self.heap.str_len(s) as i32);
                            continue;
                        }
                        reg!(dst) = tri!(self.get_v(o, PropKey::Atom(self.names.length)));
                    }
                    Instr::SetNamed { obj, name, src, ic } => {
                        let (o, v) = (reg!(obj), reg!(src));
                        if let Some(id) = o.as_obj() {
                            if self.heap.ic_set(&proto.caches, ic, id, v) {
                                continue;
                            }
                        }
                        tri!(self.set_named_miss(&proto.caches, ic, o, name, v, proto.strict));
                    }
                    Instr::GetIndexed { dst, obj, key } => {
                        let (o, k) = (reg!(obj), reg!(key));
                        if let (Some(id), Some(i)) = (o.as_obj(), k.as_int()) {
                            if let ObjectKind::Array(a) = &self.heap.obj(id).kind {
                                if let Some(v) = a.elems.get(i as usize) {
                                    if i >= 0 && !v.is_empty() {
                                        reg!(dst) = *v;
                                        continue;
                                    }
                                }
                            }
                        }
                        if let (Some(s), Some(i)) = (o.as_str(), k.as_int()) {
                            if let Some(v) = usize::try_from(i).ok().and_then(|i| self.heap.str_index(s, i)) {
                                reg!(dst) = v;
                                continue;
                            }
                        }
                        if o.is_nullish() {
                            throw!(self.make_error(ErrorType::Type, "Cannot read properties of undefined or null"));
                        }
                        let k = tri!(self.to_key(k));
                        reg!(dst) = tri!(self.get_v(o, k));
                    }
                    Instr::SetIndexed { obj, key, src } => {
                        let (o, k, v) = (reg!(obj), reg!(key), reg!(src));
                        if let (Some(id), Some(i)) = (o.as_obj(), k.as_int()) {
                            if let ObjectKind::Array(a) = &mut self.heap.obj_mut(id).kind {
                                if i >= 0 && (i as usize) < a.elems.len() && !a.elems[i as usize].is_empty() {
                                    a.elems[i as usize] = v;
                                    continue;
                                }
                            }
                            if i >= 0 && self.heap.array_add_elem(id, i as u32, v) {
                                continue;
                            }
                        }
                        if o.is_nullish() {
                            throw!(self.make_error(ErrorType::Type, "Cannot set properties of undefined or null"));
                        }
                        let k = tri!(self.to_key(k));
                        tri!(self.put(o, k, v, proto.strict));
                    }
                    Instr::DefineNamed { obj, name, src } => {
                        let (o, v) = (reg!(obj).as_obj().unwrap(), reg!(src));
                        tri!(self.define_data(o, PropKey::Atom(name), v, WEC));
                    }
                    Instr::DefineIndexed { obj, key, src } => {
                        let (o, k, v) = (reg!(obj).as_obj().unwrap(), reg!(key), reg!(src));
                        let k = tri!(self.to_key(k));
                        tri!(self.define_data(o, k, v, WEC));
                    }
                    Instr::DefineMethod { obj, key, func, flags } => tri!(self.define_member(reg!(obj), reg!(key), reg!(func), Role::Method, flags, proto.trusted)),
                    Instr::DefineGetter { obj, key, func, flags } => tri!(self.define_member(reg!(obj), reg!(key), reg!(func), Role::Getter, flags, proto.trusted)),
                    Instr::DefineSetter { obj, key, func, flags } => tri!(self.define_member(reg!(obj), reg!(key), reg!(func), Role::Setter, flags, proto.trusted)),
                    Instr::SetFuncName { func, key } => {
                        let (f, k) = (reg!(func), reg!(key));
                        let k = tri!(self.to_key(k));
                        tri!(self.set_function_name(f, k, ""));
                    }
                    Instr::SetHome { func, home } => {
                        let (f, h) = (reg!(func), reg!(home));
                        self.set_home(f, h);
                    }
                    Instr::SetProto { obj, src } => {
                        let (o, p) = (reg!(obj).as_obj().unwrap(), reg!(src));
                        if p.is_object() || p.is_null() {
                            self.heap.set_literal_proto(o, p);
                        }
                    }
                    Instr::CopyProps { obj, src } => {
                        let (o, s) = (reg!(obj).as_obj().unwrap(), reg!(src));
                        tri!(self.copy_data_props(o, s, &[]));
                    }
                    Instr::CopyRest { dst, src, excluded } => {
                        let (s, ex) = (reg!(src), reg!(excluded));
                        let ex_vals = self.array_elems(ex);
                        let mut keys = Vec::new();
                        for v in ex_vals {
                            keys.push(tri!(self.to_key(v)));
                        }
                        let o = self.heap.alloc_object(Value::obj(self.realm.object_proto), ObjectKind::Ordinary);
                        tri!(self.copy_data_props(o, s, &keys));
                        reg!(dst) = Value::obj(o);
                    }
                    Instr::DeleteNamed { dst, obj, name } => {
                        let o = reg!(obj);
                        reg!(dst) = Value::bool(tri!(self.delete_v(o, PropKey::Atom(name), proto.strict)));
                    }
                    Instr::DeleteIndexed { dst, obj, key } => {
                        let (o, k) = (reg!(obj), reg!(key));
                        if o.is_nullish() {
                            throw!(self.make_error(ErrorType::Type, "Cannot convert undefined or null to object"));
                        }
                        let k = tri!(self.to_key(k));
                        reg!(dst) = Value::bool(tri!(self.delete_v(o, k, proto.strict)));
                    }
                    Instr::SuperBase { dst } => {
                        reg!(dst) = tri!(self.super_base(fi));
                    }
                    Instr::GetSuper { dst, base: b, key, this } => {
                        let (home, k, t) = (reg!(b), reg!(key), reg!(this));
                        let Some(h) = home.as_obj() else { throw!(self.make_error(ErrorType::Type, "Cannot read properties of null")) };
                        let k = tri!(self.to_key(k));
                        reg!(dst) = tri!(self.get(h, k, t));
                    }
                    Instr::SetSuper { base: b, key, this, src } => {
                        let (home, k, t, v) = (reg!(b), reg!(key), reg!(this), reg!(src));
                        let Some(h) = home.as_obj() else { throw!(self.make_error(ErrorType::Type, "Cannot set properties of null")) };
                        let k = tri!(self.to_key(k));
                        let ok = tri!(self.set(h, k, v, t));
                        if !ok && proto.strict {
                            throw!(self.make_error(ErrorType::Type, "Cannot assign to read only property"));
                        }
                    }

                    Instr::Call { dst, base: b, argc } => {
                        let callee = reg!(b);
                        let this = reg!(b + 1);
                        let abs = base + b as usize + 2;
                        let argc = argc as usize;
                        count_steps!(pc - 1, 1);
                        if self.maybe_gc() {
                            throw!(Value::EMPTY);
                        }
                        // The fast paths are only for a function of the current realm. `call` changes the realm.
                        let realm_id = self.heap.realm_id;
                        match callee.as_obj().map(|o| {
                            let ob = self.heap.obj(o);
                            (o, &ob.kind, ob.realm == realm_id)
                        }) {
                            Some((o, ObjectKind::Closure(_), true)) => {
                                if proto.strict {
                                    if let Some(r) = self.tail_call(fi, pc, dst, o, this, abs, argc) {
                                        match r {
                                            Ok(()) => continue 'outer,
                                            Err(e) => match self.handle_throw(e, entry) {
                                                Unwound::Caught => continue 'outer,
                                                Unwound::Exit(r) => return r,
                                            },
                                        }
                                    }
                                }
                                self.frames[fi].pc = pc;
                                tri!(self.push_frame(o, this, Value::UNDEFINED, abs, argc, base + dst as usize, false, false));
                                continue 'outer;
                            }
                            Some((_, ObjectKind::Native { func, .. }, true)) => {
                                let func = *func;
                                // A copy of a small number of arguments needs no allocation.
                                let mut few = [Value::UNDEFINED; 4];
                                self.safe_native = self.native_depth + 1;
                                let r = if argc <= few.len() {
                                    few[..argc].copy_from_slice(&self.stack[abs..abs + argc]);
                                    self.call_native(func, this, &few[..argc], Value::UNDEFINED)
                                } else {
                                    let args = self.stack[abs..abs + argc].to_vec();
                                    self.call_native(func, this, &args, Value::UNDEFINED)
                                };
                                self.safe_native = usize::MAX;
                                reg!(dst) = tri!(r);
                            }
                            Some((_, ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::Bound { .. } | ObjectKind::NativeClosure { .. } | ObjectKind::Proxy { .. }, _)) => {
                                let args = self.stack[abs..abs + argc].to_vec();
                                reg!(dst) = tri!(self.call(callee, this, &args));
                            }
                            _ if self.is_html_dda(callee) => {
                                let args = self.stack[abs..abs + argc].to_vec();
                                reg!(dst) = tri!(self.call(callee, this, &args));
                            }
                            _ => {
                                let what = self.describe(callee);
                                throw!(self.make_error(ErrorType::Type, &format!("{what} is not a function")));
                            }
                        }
                    }
                    Instr::New { dst, base: b, argc } => {
                        let callee = reg!(b);
                        let abs = base + b as usize + 2;
                        let argc = argc as usize;
                        count_steps!(pc - 1, 1);
                        if self.maybe_gc() {
                            throw!(Value::EMPTY);
                        }
                        if !self.is_constructor(callee) {
                            let what = self.describe(callee);
                            throw!(self.make_error(ErrorType::Type, &format!("{what} is not a constructor")));
                        }
                        let o = callee.as_obj().unwrap();
                        let ob = self.heap.obj(o);
                        if let (ObjectKind::Closure(c), true) = (&ob.kind, ob.realm == self.heap.realm_id) {
                            let derived = c.proto.is_derived;
                            let this = if derived {
                                Value::EMPTY
                            } else {
                                Value::obj(tri!(self.create_from_ctor(callee, self.realm.object_proto, ObjectKind::Ordinary)))
                            };
                            self.frames[fi].pc = pc;
                            tri!(self.push_frame(o, this, callee, abs, argc, base + dst as usize, false, true));
                            continue 'outer;
                        }
                        let args = self.stack[abs..abs + argc].to_vec();
                        self.safe_native = self.native_depth + 1;
                        let r = self.construct(callee, &args, callee);
                        self.safe_native = usize::MAX;
                        reg!(dst) = tri!(r);
                    }
                    Instr::CallSpread { dst, callee, this, args } => {
                        let (f, t, a) = (reg!(callee), reg!(this), reg!(args));
                        let args = self.array_elems(a);
                        if !self.is_callable(f) {
                            let what = self.describe(f);
                            throw!(self.make_error(ErrorType::Type, &format!("{what} is not a function")));
                        }
                        reg!(dst) = tri!(self.call(f, t, &args));
                    }
                    Instr::NewSpread { dst, callee, args } => {
                        let (f, a) = (reg!(callee), reg!(args));
                        let args = self.array_elems(a);
                        reg!(dst) = tri!(self.construct(f, &args, f));
                    }
                    Instr::SuperCall { dst, args } => {
                        let a = reg!(args);
                        let args = self.array_elems(a);
                        let func = self.frames[fi].func.unwrap();
                        let parent = self.heap.proto_of(func);
                        if !self.is_constructor(parent) {
                            throw!(self.make_error(ErrorType::Type, "Super constructor is not a constructor"));
                        }
                        let nt = self.frames[fi].new_target;
                        reg!(dst) = tri!(self.construct(parent, &args, nt));
                    }
                    Instr::DirectEval { dst, base: b, argc, idx } => {
                        let (callee, this) = (reg!(b), reg!(b + 1));
                        let abs = base + b as usize + 2;
                        // A closure is not the built-in `eval`: this is an ordinary call.
                        if let (true, Some((o, ObjectKind::Closure(_)))) = (proto.strict, callee.as_obj().map(|o| (o, &self.heap.obj(o).kind))) {
                            if let Some(r) = self.tail_call(fi, pc, dst, o, this, abs, argc as usize) {
                                match r {
                                    Ok(()) => continue 'outer,
                                    Err(e) => match self.handle_throw(e, entry) {
                                        Unwound::Caught => continue 'outer,
                                        Unwound::Exit(r) => return r,
                                    },
                                }
                            }
                        }
                        let args = self.stack[abs..abs + argc as usize].to_vec();
                        reg!(dst) = tri!(self.direct_eval_call(fi, idx, callee, this, &args));
                    }
                    Instr::DirectEvalSpread { dst, base: b, args, idx } => {
                        let (callee, this, a) = (reg!(b), reg!(b + 1), reg!(args));
                        let args = self.array_elems(a);
                        reg!(dst) = tri!(self.direct_eval_call(fi, idx, callee, this, &args));
                    }
                    Instr::SuperCallIn { dst, args, func } => {
                        let (a, f, nt) = (reg!(args), reg!(func), reg!(func + 1));
                        let args = self.array_elems(a);
                        let parent = match f.as_obj() {
                            Some(f) => self.heap.proto_of(f),
                            None => Value::UNDEFINED,
                        };
                        if !self.is_constructor(parent) {
                            throw!(self.make_error(ErrorType::Type, "Super constructor is not a constructor"));
                        }
                        reg!(dst) = tri!(self.construct(parent, &args, nt));
                    }
                    Instr::InitFieldsOf { this_reg, func } => {
                        let this = reg!(this_reg);
                        let fields = match reg!(func).as_obj().map(|f| &self.heap.obj(f).kind) {
                            Some(ObjectKind::Closure(c)) => c.fields,
                            _ => Value::UNDEFINED,
                        };
                        if !fields.is_undefined() {
                            tri!(self.init_fields(this, fields));
                        }
                    }
                    Instr::Return { src } => {
                        let mut v = reg!(src);
                        let f = self.frames.pop().unwrap();
                        if f.is_construct && !v.is_object() {
                            v = f.this;
                        }
                        if let Some(gen) = f.gen {
                            match self.gen_frame_return(gen, fi, v) {
                                Ok(x) => v = x,
                                Err(e) => match self.handle_throw(e, entry) {
                                    Unwound::Caught => continue 'outer,
                                    Unwound::Exit(r) => return r,
                                },
                            }
                        }
                        if f.is_entry {
                            return Ok(v);
                        }
                        self.stack[f.ret_dst] = v;
                        continue 'outer;
                    }
                    Instr::ReturnDerived { src, this_reg } => {
                        let mut v = reg!(src);
                        if !v.is_object() {
                            if !v.is_undefined() {
                                throw!(self.derived_error(fi, ErrorType::Type, "Derived constructors may only return object or undefined"));
                            }
                            v = reg!(this_reg);
                            if v.is_empty() {
                                throw!(self.derived_error(fi, ErrorType::Reference, "Must call super constructor before returning from derived constructor"));
                            }
                        }
                        let f = self.frames.pop().unwrap();
                        if f.is_entry {
                            return Ok(v);
                        }
                        self.stack[f.ret_dst] = v;
                        continue 'outer;
                    }

                    Instr::GenStart if proto.is_async && !proto.is_generator => {
                        // An async function runs in this frame to its first `await`. The frame has a generator
                        // object from the start: it holds the promise of the call, and later the saved frame.
                        let p = crate::builtins::promise::new_promise(self);
                        let state = GenState { status: GenStatus::Running, frame: None, yield_kind: 2, promise: Some(p) };
                        let g = self.heap.alloc_object(Value::obj(self.realm.generator_proto), ObjectKind::Generator(Box::new(state)));
                        self.frames[fi].gen = Some(g);
                        self.handlers.push(Handler { frame: fi, pc: ASYNC_END, dst: 0 });
                    }
                    Instr::GenStart => {
                        let func = self.frames[fi].func.unwrap();
                        let p = if proto.is_generator { tri!(self.get(func, PropKey::Atom(self.names.prototype), Value::obj(func))) } else { Value::UNDEFINED };
                        let user_proto = p;
                        let p = if p.is_object() && !proto.is_async { p } else { Value::obj(self.realm.generator_proto) };
                        let is_entry = self.frames[fi].is_entry;
                        let ret_dst = self.frames[fi].ret_dst;
                        let saved = self.save_frame(pc, None);
                        let g = self.heap.alloc_object(p, ObjectKind::Generator(Box::new(GenState { status: GenStatus::Start, frame: Some(saved), yield_kind: 0, promise: None })));
                        let mut result = Value::obj(g);
                        if proto.is_async {
                            result = crate::builtins::promise::new_async_generator(self, g, user_proto);
                        }
                        if is_entry {
                            return Ok(result);
                        }
                        self.stack[ret_dst] = result;
                        continue 'outer;
                    }
                    Instr::Yield { dst, src, .. } if proto.is_async && !proto.is_generator => {
                        // An `await` of an async function. The frame goes into its generator object, a job
                        // continues it (`async_resume`), and the caller of this run gets the promise of the call.
                        let v = reg!(src);
                        let c = crate::builtins::promise::promise_ctor_value(self);
                        match crate::builtins::promise::promise_resolve(self, c, v) {
                            Err(e) if self.fatal.is_some() => throw!(e),
                            // The `await` continues at once with a throw of the error.
                            Err(e) => {
                                reg!(dst) = e;
                                reg!(dst + 1) = Value::int(2);
                            }
                            Ok(awaited) => {
                                let gen = self.frames[fi].gen.expect("an async frame has its generator object");
                                let (is_entry, ret_dst) = (self.frames[fi].is_entry, self.frames[fi].ret_dst);
                                let saved = self.save_frame(pc, Some(dst));
                                let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind else { unreachable!() };
                                g.status = GenStatus::Yielded;
                                g.frame = Some(saved);
                                let p = Value::obj(g.promise.expect("the frame of an async function has a promise"));
                                crate::builtins::promise::await_then(self, awaited.as_obj().unwrap(), gen);
                                if is_entry {
                                    return Ok(p);
                                }
                                self.stack[ret_dst] = p;
                                continue 'outer;
                            }
                        }
                    }
                    Instr::Yield { dst, src, kind } => {
                        let v = reg!(src);
                        let gen = self.frames[fi].gen.expect("yield is not in a generator frame");
                        let saved = self.save_frame(pc, Some(dst));
                        if let ObjectKind::Generator(g) = &mut self.heap.obj_mut(gen).kind {
                            g.status = GenStatus::Yielded;
                            g.frame = Some(saved);
                            g.yield_kind = kind;
                        }
                        return Ok(v);
                    }
                    Instr::JmpResumeNext { val, target } => match reg!(val + 1).as_int() {
                        Some(0) => pc = target as usize,
                        Some(2) => throw!(reg!(val)),
                        _ => {}
                    },
                    Instr::YieldStarStep { iter, val } => {
                        let (it, next, recv) = (reg!(iter), reg!(iter + 1), reg!(val));
                        let mode = reg!(val + 1).as_int().unwrap_or(0);
                        let (v, r) = tri!(self.yield_star_step(it, next, recv, mode));
                        reg!(val) = v;
                        reg!(val + 1) = Value::int(r);
                    }

                    Instr::ImportCall { dst, spec, has_options, phase } => {
                        let s = reg!(spec);
                        let o = if has_options { Some(reg!(spec + 1)) } else { None };
                        reg!(dst) = tri!(crate::module::import_call(self, &proto.origin.referrer, s, o, phase));
                    }
                    Instr::ImportMeta { dst } => reg!(dst) = tri!(crate::module::import_meta(self, &proto.origin.referrer)),

                    Instr::PushHandler { target, dst } => self.handlers.push(Handler { frame: fi, pc: target, dst }),
                    Instr::PopHandler => {
                        self.handlers.pop();
                    }

                    Instr::Closure { dst, idx } => reg!(dst) = self.closure(fi, &proto, idx as usize, base),
                    Instr::LaterClosure { dst, idx } => reg!(dst) = self.later_or_closure(fi, &proto, idx as usize, base),
                    Instr::ClassSetup { ctor, parent, proto: pr } => {
                        let (c, p) = (reg!(ctor).as_obj().unwrap(), reg!(parent));
                        reg!(pr) = Value::obj(tri!(self.class_setup(c, p)));
                    }
                    Instr::SetFields { ctor, func } => {
                        let (c, f) = (reg!(ctor).as_obj().unwrap(), reg!(func));
                        if let ObjectKind::Closure(cl) = &mut self.heap.obj_mut(c).kind {
                            cl.fields = f;
                        }
                    }
                    Instr::ApplyDecorators { elements, class, class_decorators, derived } => {
                        let (e, c, d) = (reg!(elements), reg!(class), reg!(class_decorators));
                        let (statics, inits, c) = tri!(crate::builtins::decorators::apply(self, e, c, d, derived));
                        reg!(elements) = statics;
                        reg!(class_decorators) = inits;
                        reg!(class) = c;
                    }
                    Instr::RunInitializers { list, this } => {
                        let (l, t) = (reg!(list), reg!(this));
                        tri!(crate::builtins::decorators::run_initializers(self, l, t));
                    }
                    Instr::FieldInitializers { slot, this, value, done } => {
                        let (s, t) = (reg!(slot), reg!(this));
                        if done {
                            tri!(crate::builtins::decorators::field_done(self, s, t));
                        } else {
                            let v = reg!(value);
                            reg!(value) = tri!(crate::builtins::decorators::field_value(self, s, t, v));
                        }
                    }
                    Instr::InitFields { this_reg } => {
                        let this = reg!(this_reg);
                        let fields = match self.frames[fi].func.map(|f| &self.heap.obj(f).kind) {
                            Some(ObjectKind::Closure(c)) => c.fields,
                            _ => Value::UNDEFINED,
                        };
                        if !fields.is_undefined() {
                            tri!(self.init_fields(this, fields));
                        }
                    }
                    Instr::CreateArguments { dst, unmapped } => {
                        let args = self.frames[fi].args.clone();
                        let func = self.frames[fi].func;
                        reg!(dst) = Value::obj(self.create_arguments(&args, func, unmapped));
                    }
                    Instr::CreateRest { dst, start } => {
                        let args = &self.frames[fi].args;
                        let rest = if args.len() > start as usize { args[start as usize..].to_vec() } else { Vec::new() };
                        reg!(dst) = Value::obj(self.new_array(rest));
                    }

                    Instr::ForInPrep { dst, src } => {
                        let s = reg!(src);
                        reg!(dst) = tri!(self.for_in_prep(s));
                    }
                    Instr::ForInNext { dst, iter, done } => {
                        let it = reg!(iter).as_obj().unwrap();
                        match tri!(self.for_in_next(it)) {
                            Some(v) => reg!(dst) = v,
                            None => pc = done as usize,
                        }
                    }
                    Instr::GetIterator { iter, src } => {
                        let s = reg!(src);
                        let (it, next) = tri!(self.get_iterator(s));
                        reg!(iter) = it;
                        reg!(iter + 1) = next;
                        reg!(iter + 2) = Value::FALSE;
                    }
                    Instr::IterNext { dst, iter, done } => {
                        let (it, next) = (reg!(iter), reg!(iter + 1));
                        match self.iter_step(it, next) {
                            Ok(Some(v)) => reg!(dst) = v,
                            Ok(None) => {
                                reg!(iter + 2) = Value::TRUE;
                                reg!(dst) = Value::UNDEFINED;
                                pc = done as usize;
                            }
                            Err(e) => {
                                reg!(iter + 2) = Value::TRUE;
                                throw!(e);
                            }
                        }
                    }
                    Instr::GetAsyncIterator { iter, src } => {
                        let s = reg!(src);
                        let (it, next) = tri!(crate::builtins::promise::get_async_iterator(self, s));
                        reg!(iter) = it;
                        reg!(iter + 1) = next;
                        reg!(iter + 2) = Value::FALSE;
                    }
                    Instr::IterCallNext { dst, iter } => {
                        let (it, next) = (reg!(iter), reg!(iter + 1));
                        reg!(dst) = tri!(self.call(next, it, &[]));
                    }
                    Instr::IterUnpack { dst, src, done } => {
                        let res = reg!(src);
                        let Some(r) = res.as_obj() else { throw!(self.make_error(ErrorType::Type, "Iterator result is not an object")) };
                        let d = tri!(self.get(r, PropKey::Atom(self.names.done), res));
                        if self.to_boolean(d) {
                            reg!(dst) = Value::UNDEFINED;
                            pc = done as usize;
                        } else {
                            reg!(dst) = tri!(self.get(r, PropKey::Atom(self.names.value), res));
                        }
                    }
                    Instr::IterCloseAsyncStart { dst, iter, skip, suppress } => {
                        let it = reg!(iter);
                        let r = match self.get_v(it, PropKey::Atom(self.names.return_)) {
                            Ok(m) if m.is_nullish() => Ok(None),
                            Ok(m) => self.call(m, it, &[]).map(Some),
                            Err(e) => Err(e),
                        };
                        match r {
                            Ok(Some(v)) => reg!(dst) = v,
                            Ok(None) => pc = skip as usize,
                            Err(e) => {
                                if self.fatal.is_some() || !suppress {
                                    throw!(e);
                                }
                                pc = skip as usize;
                            }
                        }
                    }
                    Instr::NewPrivateName { dst, atom } => {
                        let d: Rc<[u16]> = self.heap.atom_to_rust(atom).encode_utf16().collect();
                        reg!(dst) = Value::sym(self.heap.new_symbol(Some(d)));
                    }
                    Instr::GetPrivate { dst, obj, key } => {
                        let (o, k) = (reg!(obj), reg!(key));
                        reg!(dst) = tri!(self.get_private(o, k));
                    }
                    Instr::SetPrivate { obj, key, src } => {
                        let (o, k, v) = (reg!(obj), reg!(key), reg!(src));
                        tri!(self.set_private(o, k, v));
                    }
                    Instr::DefinePrivate { obj, key, src, kind } => {
                        let (o, k, v) = (reg!(obj), reg!(key), reg!(src));
                        tri!(self.define_private(o, k, v, kind));
                    }
                    Instr::HasPrivate { dst, obj, key } => {
                        let (o, k) = (reg!(obj), reg!(key));
                        if !o.is_object() {
                            throw!(self.make_error(ErrorType::Type, "Cannot use 'in' operator to search for a private member in a value that is not an object"));
                        }
                        reg!(dst) = Value::bool(self.private_find(o, k).is_some());
                    }
                    Instr::ThrowIfNotObject { src } => {
                        if !reg!(src).is_object() {
                            throw!(self.make_error(ErrorType::Type, "Iterator result is not an object"));
                        }
                    }
                    Instr::YieldStarCall { iter, val } => {
                        let (it, next, recv) = (reg!(iter), reg!(iter + 1), reg!(val));
                        let mode = reg!(val + 1).as_int().unwrap_or(0);
                        let (v, r) = tri!(self.yield_star_call(it, next, recv, mode));
                        reg!(val) = v;
                        reg!(val + 1) = Value::int(r);
                    }
                    Instr::YieldStarCheck { val, smode } => {
                        let res = reg!(val);
                        let Some(r) = res.as_obj() else { throw!(self.make_error(ErrorType::Type, "Iterator result is not an object")) };
                        let d = tri!(self.get(r, PropKey::Atom(self.names.done), res));
                        let v = tri!(self.get(r, PropKey::Atom(self.names.value), res));
                        reg!(val) = v;
                        reg!(val + 1) = Value::int(if !self.to_boolean(d) {
                            0
                        } else if reg!(smode).as_int() == Some(1) {
                            2
                        } else {
                            1
                        });
                    }
                    Instr::IterClose { iter, suppress } => {
                        let it = reg!(iter);
                        let r = self.iter_close(it);
                        if self.fatal.is_some() || !suppress {
                            tri!(r);
                        }
                    }
                    Instr::UsingAdd { stack, src, is_await } => {
                        let (st, v) = (reg!(stack), reg!(src));
                        tri!(self.using_add(st, v, is_await));
                    }
                    Instr::DisposeStep { base: b, val, done } => {
                        let (st, err, flags, rej) = (reg!(b), reg!(b + 1), reg!(b + 2), reg!(b + 3));
                        let r = self.dispose_step(st, err, flags.as_int().unwrap_or(0), rej);
                        reg!(b + 1) = r.err;
                        reg!(b + 2) = Value::int(r.flags);
                        reg!(b + 3) = Value::EMPTY;
                        match r.next {
                            DisposeNext::Await(v) => reg!(val) = v,
                            DisposeNext::Done => pc = done as usize,
                            DisposeNext::Throw(e) => throw!(e),
                        }
                    }
                    Instr::GetTemplate { dst, cooked, raw, idx } => {
                        // The realms share the code of the bindings: each realm has its own template objects.
                        let key = (proto.id, idx, self.heap.realm_id);
                        reg!(dst) = match self.templates.get(&key) {
                            Some(v) => *v,
                            None => {
                                let (c, r) = (reg!(cooked).as_obj().unwrap(), reg!(raw).as_obj().unwrap());
                                self.freeze_array(r);
                                self.heap.add_prop(c, PropKey::Atom(self.names.raw), 0, Value::obj(r), Value::UNDEFINED);
                                self.freeze_array(c);
                                self.templates.insert(key, Value::obj(c));
                                Value::obj(c)
                            }
                        };
                    }
                }
            }
        }
    }

    // ---- Helpers for instructions ----

    /// AddDisposableResource for a `using` declaration. `stack` is the array of resources.
    /// One resource is three elements: the value, the dispose method, and the kind (a `USING_*` constant).
    fn using_add(&mut self, stack: Value, v: Value, is_await: bool) -> JsResult<()> {
        use crate::builtins::disposable::get_method;
        let (method, kind) = if v.is_nullish() {
            if !is_await {
                return Ok(());
            }
            (Value::UNDEFINED, USING_ASYNC)
        } else if !v.is_object() {
            return self.type_err("The value of a using declaration must be an object, null, or undefined");
        } else {
            let dispose = PropKey::Symbol(self.realm.sym_dispose);
            let mut found = (Value::UNDEFINED, USING_SYNC);
            if is_await {
                found = (get_method(self, v, PropKey::Symbol(self.realm.sym_async_dispose))?, USING_ASYNC);
                if found.0.is_undefined() {
                    found = (get_method(self, v, dispose)?, USING_SYNC_AS_ASYNC);
                }
            } else {
                found.0 = get_method(self, v, dispose)?;
            }
            if found.0.is_undefined() {
                return self.type_err("The value of a using declaration has no dispose method");
            }
            found
        };
        if let Some(ObjectKind::Array(d)) = stack.as_obj().map(|o| &mut self.heap.obj_mut(o).kind) {
            d.elems.extend([v, method, Value::int(kind)]);
            d.length = d.elems.len() as u32;
        }
        Ok(())
    }

    /// DisposeResources for the `using` declarations of a scope. Dispose resources, last first, until one needs an await.
    /// `err` is the error in flight, or a hole. `rej` is the error of the last await, or a hole.
    fn dispose_step(&mut self, stack: Value, err: Value, mut flags: i32, rej: Value) -> DisposeResult {
        use crate::builtins::disposable::add_error;
        let mut err = (!err.is_empty()).then_some(err);
        if !rej.is_empty() {
            err = Some(add_error(self, err, rej));
        }
        let hole = |e: Option<Value>| e.unwrap_or(Value::EMPTY);
        loop {
            let pending = flags & DISPOSE_NEEDS_AWAIT != 0 && flags & DISPOSE_HAS_AWAITED == 0;
            let top = match stack.as_obj().map(|o| &self.heap.obj(o).kind) {
                Some(ObjectKind::Array(d)) if d.elems.len() >= 3 => {
                    let n = d.elems.len();
                    Some((d.elems[n - 3], d.elems[n - 2], d.elems[n - 1].as_int().unwrap_or(USING_SYNC)))
                }
                _ => None,
            };
            // An `await using` of `null` or `undefined` needs one await, before the next sync resource or at the end.
            if pending && top.is_none_or(|t| t.2 == USING_SYNC) {
                flags &= !DISPOSE_NEEDS_AWAIT;
                return DisposeResult { err: hole(err), flags, next: DisposeNext::Await(Value::UNDEFINED) };
            }
            let Some((value, method, kind)) = top else {
                return match err {
                    Some(e) => DisposeResult { err: e, flags, next: DisposeNext::Throw(e) },
                    None => DisposeResult { err: Value::EMPTY, flags, next: DisposeNext::Done },
                };
            };
            if let Some(ObjectKind::Array(d)) = stack.as_obj().map(|o| &mut self.heap.obj_mut(o).kind) {
                d.elems.truncate(d.elems.len() - 3);
                d.length = d.elems.len() as u32;
            }
            if method.is_undefined() {
                flags |= DISPOSE_NEEDS_AWAIT;
                continue;
            }
            match self.call(method, value, &[]) {
                Ok(v) if kind == USING_SYNC => {
                    let _ = v;
                }
                Ok(v) => {
                    flags |= DISPOSE_HAS_AWAITED;
                    // The result of a sync method is not awaited. Only the await occurs.
                    let v = if kind == USING_ASYNC { v } else { Value::UNDEFINED };
                    return DisposeResult { err: hole(err), flags, next: DisposeNext::Await(v) };
                }
                Err(e) if self.fatal.is_some() => return DisposeResult { err: hole(err), flags, next: DisposeNext::Throw(e) },
                Err(e) => {
                    err = Some(add_error(self, err, e));
                    if kind == USING_SYNC_AS_ASYNC {
                        // The error of a sync method becomes a rejected promise. Thus the await occurs.
                        flags |= DISPOSE_HAS_AWAITED;
                        return DisposeResult { err: hole(err), flags, next: DisposeNext::Await(Value::UNDEFINED) };
                    }
                }
            }
        }
    }

    pub fn new_array(&mut self, elems: Vec<Value>) -> ObjId {
        let length = elems.len() as u32;
        self.heap.alloc_object(Value::obj(self.realm.array_proto), ObjectKind::Array(ArrayData { elems, length, length_writable: true }))
    }

    /// The elements of an array (a hole becomes `undefined`). When it is not an array, the result is empty.
    pub fn array_elems(&self, v: Value) -> Vec<Value> {
        match v.as_obj().map(|o| &self.heap.obj(o).kind) {
            Some(ObjectKind::Array(a)) => a.elems.iter().map(|v| if v.is_empty() { Value::UNDEFINED } else { *v }).collect(),
            _ => Vec::new(),
        }
    }

    fn freeze_array(&mut self, a: ObjId) {
        // Template object: the elements are not writable and not configurable. Move the elements into the shape.
        let elems = match &mut self.heap.obj_mut(a).kind {
            ObjectKind::Array(d) => {
                d.length_writable = false;
                std::mem::take(&mut d.elems)
            }
            _ => return,
        };
        for (i, v) in elems.into_iter().enumerate() {
            self.heap.add_prop(a, PropKey::Index(i as u32), ENUMERABLE, v, Value::UNDEFINED);
        }
        self.heap.obj_mut(a).extensible = false;
    }

    fn set_home(&mut self, f: Value, home: Value) {
        if let Some(o) = f.as_obj() {
            if let ObjectKind::Closure(c) = &mut self.heap.obj_mut(o).kind {
                c.home = home;
            }
        }
    }

    /// Where `super.x` starts to look: the prototype of the `[[HomeObject]]` of the current function.
    fn super_base(&mut self, fi: usize) -> JsResult<Value> {
        let home = match self.frames[fi].func.map(|f| &self.heap.obj(f).kind) {
            Some(ObjectKind::Closure(c)) => c.home,
            _ => Value::UNDEFINED,
        };
        match home.as_obj() {
            Some(h) => Ok(self.heap.proto_of(h)),
            None => self.throw(ErrorType::Syntax, "'super' keyword unexpected here"),
        }
    }

    pub fn set_function_name(&mut self, f: Value, key: PropKey, prefix: &str) -> JsResult<()> {
        let Some(o) = f.as_obj() else { return Ok(()) };
        let v = self.function_name(key, prefix);
        let d = PropDesc { value: Some(v), writable: Some(false), enumerable: Some(false), configurable: Some(true), ..Default::default() };
        self.define_own(o, PropKey::Atom(self.names.name), &d)?;
        Ok(())
    }

    /// The name of a function for the property `key` (SetFunctionName).
    pub(crate) fn function_name(&mut self, key: PropKey, prefix: &str) -> Value {
        if let (PropKey::Atom(a), "") = (key, prefix) {
            return self.heap.atom_value(a);
        }
        let mut name: Vec<u16> = prefix.encode_utf16().collect();
        match key {
            PropKey::Symbol(s) => {
                if let Some(d) = self.heap.symbol(s).description.clone() {
                    name.push(b'[' as u16);
                    name.extend_from_slice(&d);
                    name.push(b']' as u16);
                }
            }
            k => {
                let v = self.heap.key_to_value(k);
                name.extend_from_slice(&self.heap.str_data(v.as_str().unwrap()).clone());
            }
        }
        self.heap.str_from_u16(&name)
    }

    fn class_setup(&mut self, ctor: ObjId, parent: Value) -> JsResult<ObjId> {
        let (proto_parent, ctor_parent) = if parent.is_empty() {
            (Value::obj(self.realm.object_proto), Value::obj(self.realm.function_proto))
        } else if parent.is_null() {
            (Value::NULL, Value::obj(self.realm.function_proto))
        } else {
            if !self.is_constructor(parent) {
                return self.type_err("Class extends value is not a constructor or null");
            }
            let pp = self.get(parent.as_obj().unwrap(), PropKey::Atom(self.names.prototype), parent)?;
            if !pp.is_object() && !pp.is_null() {
                return self.type_err("Class extends value does not have valid prototype property");
            }
            (pp, parent)
        };
        let proto = self.heap.alloc_object(proto_parent, ObjectKind::Ordinary);
        self.heap.set_proto(ctor, ctor_parent);
        self.heap.add_prop(ctor, PropKey::Atom(self.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
        self.heap.add_prop(proto, PropKey::Atom(self.names.constructor), WC, Value::obj(ctor), Value::UNDEFINED);
        self.set_home(Value::obj(ctor), Value::obj(proto));
        Ok(proto)
    }

    fn init_fields(&mut self, this: Value, fields: Value) -> JsResult<()> {
        use crate::builtins::decorators;
        let list = self.array_elems(fields);
        let Some(o) = this.as_obj() else { return Ok(()) };
        let mut name_key = None;
        // The slot of the decorators of the next field (`builtins::decorators`).
        let mut slot = None;
        for pair in list.chunks(3) {
            let kind = pair[0].as_int().unwrap_or(0);
            // The flag 8: the value is an anonymous function that gets the name of the key.
            let (kind, late_name) = (kind & 7, kind & 8 != 0);
            if kind == 5 {
                // The value of the next field is an anonymous function that gets the name of this key (an accessor).
                name_key = Some(pair[1]);
                continue;
            }
            if kind == decorators::FIELD_SLOT {
                slot = Some(pair[1]);
                continue;
            }
            if kind == decorators::METHOD_INITIALIZERS {
                decorators::run_initializers(self, pair[1], this)?;
                continue;
            }
            if kind >= 2 {
                self.define_private(this, pair[1], pair[2], (kind - 1) as u8)?;
                continue;
            }
            let mut v = if pair[2].is_undefined() { Value::UNDEFINED } else { self.call(pair[2], this, &[])? };
            if kind == 1 {
                if let Some(k) = name_key.take() {
                    let k = self.to_key(k)?;
                    self.set_function_name(v, k, "")?;
                }
                if let Some(s) = slot {
                    v = decorators::field_value(self, s, this, v)?;
                }
                self.define_private(this, pair[1], v, 0)?;
            } else {
                let key = self.to_key(pair[1])?;
                if late_name {
                    self.set_function_name(v, key, "")?;
                }
                if let Some(s) = slot {
                    v = decorators::field_value(self, s, this, v)?;
                }
                let d = PropDesc { value: Some(v), writable: Some(true), enumerable: Some(true), configurable: Some(true), ..Default::default() };
                if !self.define_own(o, key, &d)? {
                    return self.type_err("Cannot define class field");
                }
            }
            if let Some(s) = slot.take() {
                decorators::field_done(self, s, this)?;
            }
        }
        Ok(())
    }

    // ---- Private names ----

    pub(crate) fn private_find(&self, obj: Value, key: Value) -> Option<(ObjId, usize)> {
        let (o, k) = (obj.as_obj()?, key.as_sym()?);
        let i = self.heap.obj(o).private.iter().position(|(s, _)| *s == k)?;
        Some((o, i))
    }

    pub(crate) fn private_name(&self, key: Value) -> String {
        key.as_sym().and_then(|s| self.heap.symbol(s).description.clone()).map(|d| String::from_utf16_lossy(&d)).unwrap_or_default()
    }

    pub(crate) fn get_private(&mut self, obj: Value, key: Value) -> JsResult<Value> {
        let Some((o, i)) = self.private_find(obj, key) else {
            let n = self.private_name(key);
            return self.type_err(&format!("Cannot read private member {n} from an object whose class did not declare it"));
        };
        match self.heap.obj(o).private[i].1 {
            PrivateElement::Field(v) | PrivateElement::Method(v) => Ok(v),
            PrivateElement::Accessor(g, _) => {
                if g.is_undefined() {
                    let n = self.private_name(key);
                    return self.type_err(&format!("'{n}' was defined without a getter"));
                }
                self.call(g, obj, &[])
            }
        }
    }

    pub(crate) fn set_private(&mut self, obj: Value, key: Value, v: Value) -> JsResult<()> {
        let Some((o, i)) = self.private_find(obj, key) else {
            let n = self.private_name(key);
            return self.type_err(&format!("Cannot write private member {n} to an object whose class did not declare it"));
        };
        match self.heap.obj(o).private[i].1 {
            PrivateElement::Field(_) => {
                self.heap.obj_mut(o).private[i].1 = PrivateElement::Field(v);
                Ok(())
            }
            PrivateElement::Method(_) => {
                let n = self.private_name(key);
                self.type_err(&format!("Private method '{n}' is not writable"))
            }
            PrivateElement::Accessor(_, s) => {
                if s.is_undefined() {
                    let n = self.private_name(key);
                    return self.type_err(&format!("'{n}' was defined without a setter"));
                }
                self.call(s, obj, &[v]).map(|_| ())
            }
        }
    }

    /// `kind`: 0 is a field, 1 is a method, 2 is a getter, 3 is a setter.
    fn define_private(&mut self, obj: Value, key: Value, v: Value, kind: u8) -> JsResult<()> {
        let (Some(o), Some(k)) = (obj.as_obj(), key.as_sym()) else { return self.type_err("Cannot define a private member on a value that is not an object") };
        let found = self.private_find(obj, key);
        if found.is_none() && !self.heap.obj(o).extensible {
            return self.type_err("Cannot define a private member on an object that is not extensible");
        }
        let list = &mut self.heap.obj_mut(o).private;
        match (kind, found) {
            (2, Some((_, i))) => {
                if let PrivateElement::Accessor(g, _) = &mut list[i].1 {
                    if g.is_undefined() {
                        *g = v;
                        return Ok(());
                    }
                }
            }
            (3, Some((_, i))) => {
                if let PrivateElement::Accessor(_, s) = &mut list[i].1 {
                    if s.is_undefined() {
                        *s = v;
                        return Ok(());
                    }
                }
            }
            (_, None) => {
                list.push((
                    k,
                    match kind {
                        0 => PrivateElement::Field(v),
                        1 => PrivateElement::Method(v),
                        2 => PrivateElement::Accessor(v, Value::UNDEFINED),
                        _ => PrivateElement::Accessor(Value::UNDEFINED, v),
                    },
                ));
                return Ok(());
            }
            _ => {}
        }
        self.type_err("Cannot initialize a private member twice on the same object")
    }

    fn create_arguments(&mut self, args: &[Value], func: Option<ObjId>, strict: bool) -> ObjId {
        let o = self.heap.alloc_object(Value::obj(self.realm.object_proto), ObjectKind::Arguments);
        self.heap.add_prop(o, PropKey::Atom(self.names.length), WC, Value::int(args.len() as i32), Value::UNDEFINED);
        for (i, a) in args.iter().enumerate() {
            self.heap.add_prop(o, PropKey::Index(i as u32), WEC, *a, Value::UNDEFINED);
        }
        let iter = self.realm.array_values;
        self.heap.add_prop(o, PropKey::Symbol(self.realm.sym_iterator), WC, iter, Value::UNDEFINED);
        if strict {
            let t = self.realm.thrower;
            self.heap.add_prop(o, PropKey::Atom(self.names.callee), ACCESSOR, t, t);
        } else {
            let f = func.map(Value::obj).unwrap_or(Value::UNDEFINED);
            self.heap.add_prop(o, PropKey::Atom(self.names.callee), WC, f, Value::UNDEFINED);
        }
        o
    }

    /// A short description for error messages.
    pub fn describe(&mut self, v: Value) -> String {
        if let Some(s) = v.as_str() {
            return format!("\"{}\"", self.heap.str_to_rust(s));
        }
        if v.is_object() {
            return if self.is_callable(v) { "function".into() } else { "object".into() };
        }
        if v.is_symbol() {
            return "Symbol()".into();
        }
        match self.to_str(v) {
            Ok(s) => self.heap.str_to_rust(s.as_str().unwrap()),
            Err(_) => "value".into(),
        }
    }

    // ---- Globals ----

    /// A global declaration (`let`, `const`, `class`) has this name, and the code that runs now sees it.
    /// Trusted code does not see the global declarations: a script of a page can hide a built-in name with one.
    #[inline]
    fn lex_has(&self, name: Atom) -> bool {
        !self.heap.trusted && self.global_lex.contains_key(&name)
    }

    fn get_global(&mut self, name: Atom) -> JsResult<Value> {
        if self.heap.trusted {
            let g = self.realm.global;
            let key = PropKey::Atom(name);
            if !self.has_property(g, key)? {
                let n = self.heap.atom_to_rust(name);
                return self.throw(ErrorType::Reference, &format!("{n} is not defined"));
            }
            return self.get(g, key, Value::obj(g));
        }
        if let Some((v, _)) = self.global_lex.get(&name) {
            if v.is_empty() {
                let n = self.heap.atom_to_rust(name);
                return self.throw(ErrorType::Reference, &format!("Cannot access '{n}' before initialization"));
            }
            return Ok(*v);
        }
        let g = self.realm.global;
        let key = PropKey::Atom(name);
        if let Some((slot, flags)) = self.heap.lookup(g, key) {
            if flags & ACCESSOR == 0 {
                return Ok(self.own_slots(g, g, key, slot, flags).0);
            }
        }
        if !self.has_property(g, key)? {
            let n = self.heap.atom_to_rust(name);
            return self.throw(ErrorType::Reference, &format!("{n} is not defined"));
        }
        self.get(g, key, Value::obj(g))
    }

    fn set_global(&mut self, name: Atom, v: Value, strict: bool) -> JsResult<()> {
        if let Some((cur, is_const)) = self.global_lex.get(&name).copied().filter(|_| !self.heap.trusted) {
            if cur.is_empty() {
                let n = self.heap.atom_to_rust(name);
                return self.throw(ErrorType::Reference, &format!("Cannot access '{n}' before initialization"));
            }
            if is_const {
                return self.type_err("Assignment to constant variable.");
            }
            self.global_lex.get_mut(&name).unwrap().0 = v;
            return Ok(());
        }
        let g = self.realm.global;
        let key = PropKey::Atom(name);
        if strict && !self.has_property(g, key)? {
            let n = self.heap.atom_to_rust(name);
            return self.throw(ErrorType::Reference, &format!("{n} is not defined"));
        }
        self.put(Value::obj(g), key, v, strict)
    }

    fn decl_global_var(&mut self, name: Atom) -> JsResult<()> {
        if self.global_lex.contains_key(&name) {
            let n = self.heap.atom_to_rust(name);
            return self.throw(ErrorType::Syntax, &format!("Identifier '{n}' has already been declared"));
        }
        let g = self.realm.global;
        let key = PropKey::Atom(name);
        if self.get_own_prop(g, key).is_none() {
            if !self.heap.obj(g).extensible {
                return self.type_err("Cannot declare global variable: global object is not extensible");
            }
            self.heap.add_prop(g, key, WRITABLE | ENUMERABLE, Value::UNDEFINED, Value::UNDEFINED);
        }
        Ok(())
    }

    fn decl_global_func(&mut self, name: Atom, v: Value) -> JsResult<()> {
        if self.global_lex.contains_key(&name) {
            let n = self.heap.atom_to_rust(name);
            return self.throw(ErrorType::Syntax, &format!("Identifier '{n}' has already been declared"));
        }
        let g = self.realm.global;
        let key = PropKey::Atom(name);
        match self.get_own_prop(g, key) {
            None => {
                if !self.heap.obj(g).extensible {
                    return self.type_err("Cannot declare global function: global object is not extensible");
                }
                self.heap.add_prop(g, key, WRITABLE | ENUMERABLE, v, Value::UNDEFINED);
            }
            Some(p) => {
                let flags = p.flags();
                if flags & CONFIGURABLE != 0 {
                    self.heap.change_prop(g, key, WRITABLE | ENUMERABLE, v, Value::UNDEFINED);
                } else if flags & ACCESSOR == 0 && flags & WRITABLE != 0 && flags & ENUMERABLE != 0 {
                    self.heap.change_prop(g, key, flags, v, Value::UNDEFINED);
                } else {
                    return self.type_err("Cannot redefine global function");
                }
            }
        }
        Ok(())
    }

    /// Does the object of a `with` statement have the binding `key`? `Symbol.unscopables` can hide a property.
    fn with_has(&mut self, o: ObjId, key: PropKey) -> JsResult<bool> {
        if !self.has_property(o, key)? {
            return Ok(false);
        }
        let u = self.get(o, PropKey::Symbol(self.realm.sym_unscopables), Value::obj(o))?;
        if let Some(uo) = u.as_obj() {
            let blocked = self.get(uo, key, u)?;
            if self.to_boolean(blocked) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The checks of EvalDeclarationInstantiation for the global scope. See `Instr::EvalGlobalCheck`.
    fn eval_global_check(&mut self, name: Atom, kind: u8) -> JsResult<()> {
        let g = self.realm.global;
        if kind == 0 || kind == 3 {
            let restricted = kind == 3 && matches!(self.get_own_prop(g, PropKey::Atom(name)), Some(p) if p.flags() & CONFIGURABLE == 0);
            if self.global_lex.contains_key(&name) || restricted {
                let n = self.heap.atom_to_rust(name);
                return self.throw(ErrorType::Syntax, &format!("Identifier '{n}' has already been declared"));
            }
            return Ok(());
        }
        let extensible = self.heap.obj(g).extensible;
        let ok = match self.get_own_prop(g, PropKey::Atom(name)) {
            None => extensible,
            Some(_) if kind == 2 => true,
            Some(p) => {
                let flags = p.flags();
                flags & CONFIGURABLE != 0 || (flags & ACCESSOR == 0 && flags & WRITABLE != 0 && flags & ENUMERABLE != 0)
            }
        };
        if !ok {
            let n = self.heap.atom_to_rust(name);
            return self.type_err(&format!("Cannot declare global '{n}'"));
        }
        Ok(())
    }

    /// CreateGlobalFunctionBinding with a configurable property.
    fn decl_eval_global_func(&mut self, name: Atom, v: Value) -> JsResult<()> {
        let g = self.realm.global;
        let key = PropKey::Atom(name);
        let configurable = match self.get_own_prop(g, key) {
            None => true,
            Some(p) => p.flags() & CONFIGURABLE != 0,
        };
        let d = if configurable { PropDesc::data(v, WEC) } else { PropDesc { value: Some(v), ..Default::default() } };
        if !self.define_own(g, key, &d)? {
            return self.type_err("Cannot declare global function");
        }
        Ok(())
    }

    fn decl_global_lex(&mut self, name: Atom, is_const: bool) -> JsResult<()> {
        let g = self.realm.global;
        let restricted = matches!(self.get_own_prop(g, PropKey::Atom(name)), Some(p) if p.flags() & CONFIGURABLE == 0);
        if self.global_lex.contains_key(&name) || restricted {
            let n = self.heap.atom_to_rust(name);
            return self.throw(ErrorType::Syntax, &format!("Identifier '{n}' has already been declared"));
        }
        self.global_lex.insert(name, (Value::EMPTY, is_const));
        // The new declaration can hide a property of the global object that an inline cache holds.
        self.heap.new_epoch();
        Ok(())
    }

    // ---- Iteration ----

    fn for_in_prep(&mut self, src: Value) -> JsResult<Value> {
        let mut keys = Vec::new();
        if !src.is_nullish() {
            let mut cur = Some(self.to_object(src)?);
            let mut seen = std::collections::HashSet::new();
            while let Some(o) = cur {
                self.tick(8)?;
                for k in self.own_property_keys(o)? {
                    if matches!(k, PropKey::Symbol(_)) || !seen.insert(k) {
                        continue;
                    }
                    self.check_own(o, k)?;
                    if let Some(p) = self.get_own_property(o, k)? {
                        if p.flags() & ENUMERABLE != 0 {
                            keys.push(k);
                        }
                    }
                }
                cur = self.get_prototype_of(o)?.as_obj();
            }
        }
        let st = ForInState { object: src, keys, pos: 0 };
        Ok(Value::obj(self.heap.alloc_object(Value::NULL, ObjectKind::ForIn(Box::new(st)))))
    }

    fn for_in_next(&mut self, it: ObjId) -> JsResult<Option<Value>> {
        loop {
            let (key, object) = match &mut self.heap.obj_mut(it).kind {
                ObjectKind::ForIn(st) => {
                    if st.pos >= st.keys.len() {
                        return Ok(None);
                    }
                    st.pos += 1;
                    (st.keys[st.pos - 1], st.object)
                }
                _ => return Ok(None),
            };
            // Do not return a key that was deleted during the iteration.
            let o = self.to_object(object)?;
            if self.for_in_has(o, key)? {
                return Ok(Some(self.heap.key_to_value(key)));
            }
        }
    }

    /// Does the object of a `for-in` loop still have the key? As in V8, a proxy gets `getOwnPropertyDescriptor`, not `has`:
    /// the `has` trap of a library can have an effect.
    fn for_in_has(&mut self, mut o: ObjId, key: PropKey) -> JsResult<bool> {
        while matches!(self.heap.obj(o).kind, ObjectKind::Proxy { .. }) {
            self.tick(8)?;
            if self.get_own_property(o, key)?.is_some() {
                return Ok(true);
            }
            let Some(proto) = self.get_prototype_of(o)?.as_obj() else { return Ok(false) };
            o = proto;
        }
        self.has_property(o, key)
    }

    pub fn get_iterator(&mut self, src: Value) -> JsResult<(Value, Value)> {
        let method = if src.is_nullish() { Value::UNDEFINED } else { self.get_v(src, PropKey::Symbol(self.realm.sym_iterator))? };
        if !self.is_callable(method) {
            let what = self.describe(src);
            return self.type_err(&format!("{what} is not iterable"));
        }
        let it = self.call(method, src, &[])?;
        let Some(o) = it.as_obj() else { return self.type_err("Result of the Symbol.iterator method is not an object") };
        let next = self.get(o, PropKey::Atom(self.names.next), it)?;
        Ok((it, next))
    }

    /// Take one step. `Ok(None)` means it finished.
    pub fn iter_step(&mut self, it: Value, next: Value) -> JsResult<Option<Value>> {
        // Fast path: an array iterator that was not changed.
        if next == self.realm.array_iter_next {
            if let Some(o) = it.as_obj() {
                if matches!(self.heap.obj(o).kind, ObjectKind::ArrayIter { .. }) {
                    return crate::builtins::array_iter_step(self, o);
                }
            }
        }
        let res = self.call(next, it, &[])?;
        let Some(r) = res.as_obj() else { return self.type_err("Iterator result is not an object") };
        let done = self.get(r, PropKey::Atom(self.names.done), res)?;
        if self.to_boolean(done) {
            return Ok(None);
        }
        Ok(Some(self.get(r, PropKey::Atom(self.names.value), res)?))
    }

    pub fn iter_close(&mut self, it: Value) -> JsResult<()> {
        let Some(o) = it.as_obj() else { return Ok(()) };
        let ret = self.get(o, PropKey::Atom(self.names.return_), it)?;
        if ret.is_nullish() {
            return Ok(());
        }
        let r = self.call(ret, it, &[])?;
        if !r.is_object() {
            return self.type_err("Iterator result is not an object");
        }
        Ok(())
    }

    /// Iterate `src` to the end and call `f` once for each value. When `f` fails, close the iterator.
    pub fn iterate(&mut self, src: Value, f: &mut dyn FnMut(&mut Vm, Value) -> JsResult<()>) -> JsResult<()> {
        let (it, next) = self.get_iterator(src)?;
        loop {
            self.tick(4)?;
            let Some(v) = self.iter_step(it, next)? else { return Ok(()) };
            if let Err(e) = f(self, v) {
                if self.fatal.is_none() {
                    let _ = self.iter_close(it);
                }
                return Err(e);
            }
        }
    }

    fn copy_data_props(&mut self, target: ObjId, src: Value, excluded: &[PropKey]) -> JsResult<()> {
        if src.is_nullish() {
            return Ok(());
        }
        let from = self.to_object(src)?;
        for k in self.own_property_keys(from)? {
            if excluded.contains(&k) {
                continue;
            }
            if let Some(p) = self.get_own_property(from, k)? {
                if p.flags() & ENUMERABLE != 0 {
                    let v = self.get(from, k, Value::obj(from))?;
                    self.define_data(target, k, v, WEC)?;
                }
            }
        }
        Ok(())
    }
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}
