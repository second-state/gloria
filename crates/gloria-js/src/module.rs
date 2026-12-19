//! Modules: module records, Link, Evaluate, namespace objects, `import()` and `import.meta`.
//!
//! The algorithms follow section 16.2.1 of the specification (cyclic module records).
//! - The host loads module source through the module loader. The engine does not read files.
//! - All top-level bindings of a module are in boxes. A module function gets the boxes as upvalues.
//!   An import of a name is an upvalue that points at the box of the module that declares the name.
//!   Thus an import is a live binding without a new mechanism.
//! - The engine loads the full module graph before it links. A loader that has the data of each module gives a
//!   load step that is synchronous. A loader can also answer `ModuleData::Pending`: then the load of that graph
//!   waits, and the host calls `Vm::continue_module_loads` when it has more data (see `Waiting`).

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{ExportEntry, ImportEntry, ImportPhase, Module, ModuleRequest, Name, SOURCE_BINDING};
use crate::builtins::promise::{new_promise, perform_then, resolve_promise, settle};
use crate::bytecode::FunctionProto;
use crate::compiler::{compile_module, ModuleBinding};
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::parser::{parse_module, ParseError};
use crate::value::*;

/// The host loads a module with this function. The arguments are the module specifier and the name of
/// the script or module that contains the import. The result is the resolved name of the module and its
/// data. Two imports that give the same resolved name give the same module.
pub type ModuleLoader = Box<dyn FnMut(&str, &str) -> Result<(String, ModuleData), String>>;

/// The data that the module loader gives for one module.
pub enum ModuleData {
    /// The bytes of the module file. The engine decodes them as UTF-8 for a JavaScript module,
    /// a JSON module (`type: "json"`), and a text module (`type: "text"`).
    /// A bytes module (`type: "bytes"`) gives them as a Uint8Array on an immutable ArrayBuffer.
    Bytes(Vec<u8>),
    /// A module that the host compiled from a format that is not JavaScript, for example WebAssembly.
    /// The engine gives it a module source object for `import source` and `import.source()`.
    /// `class_name` is the value of `Symbol.toStringTag` of that object. The module has no exports.
    HostSource { class_name: String },
    /// The host does not have the data now, for example because it reads the file from a network. The engine
    /// keeps the load of the module graph and goes on with the other requests of the graph, so the host learns
    /// about each file that it can get at the same time. The host calls `Vm::continue_module_loads` when it has
    /// data that it did not have before. The engine then asks again, with the same arguments.
    /// Only `Vm::start_module` and `import()` can wait. `Engine::eval_module` gives an error for this answer.
    Pending,
}

/// A load that waits for the host (`ModuleData::Pending`).
enum Waiting {
    /// The graph of the module with this index. The promise is fulfilled when the graph is loaded.
    Graph(usize, ObjId),
    /// The first module of an `import()`. The fields are the arguments of `load_module`, the promise of the call,
    /// and the phase.
    Import { specifier: String, attributes: Vec<(Name, Name)>, referrer: String, promise: ObjId, phase: ImportPhase },
}

/// The result of `Vm::start_module`.
#[derive(Clone, Copy)]
pub struct ModuleStart {
    /// The promise of the evaluation. It is rejected if the load, the link, or the evaluation fails.
    pub promise: ObjId,
    /// The index of the module record, for `Vm::module_is_loading`.
    pub record: usize,
}

impl From<String> for ModuleData {
    fn from(text: String) -> ModuleData {
        ModuleData::Bytes(text.into_bytes())
    }
}

/// Decode UTF-8 without a byte order mark. An incorrect sequence becomes U+FFFD.
fn decode_utf8(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Unlinked,
    Linking,
    Linked,
    Evaluating,
    EvaluatingAsync,
    Evaluated,
}

/// [[AsyncEvaluationOrder]] of the specification.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AsyncOrder {
    Unset,
    Order(u64),
    Done,
}

struct Record {
    name: Rc<str>,
    status: Status,
    requests: Vec<ModuleRequest>,
    /// The record of each request. The load step fills it.
    loaded: Vec<Option<usize>>,
    /// The load step visited this record.
    load_done: bool,
    imports: Vec<ImportEntry>,
    exports: Vec<ExportEntry>,
    bindings: Vec<(Name, ModuleBinding)>,
    /// The boxes of the bindings that this module owns: all bindings but the imports of names.
    cells: HashMap<Name, CellId>,
    init: Option<Rc<FunctionProto>>,
    body: Option<Rc<FunctionProto>>,
    /// The closure of `body`. The link step creates it.
    body_fn: Option<ObjId>,
    has_tla: bool,
    namespace: Option<ObjId>,
    /// The deferred namespace object (`import defer`). It is a different object from `namespace`.
    deferred_namespace: Option<ObjId>,
    /// A box that holds the namespace object. `export * as ns from` exports it.
    ns_cell: Option<CellId>,
    meta: Option<ObjId>,
    dfs_index: u32,
    dfs_ancestor: u32,
    cycle_root: Option<usize>,
    async_order: AsyncOrder,
    /// The promise of `Evaluate` for this module.
    top_promise: Option<ObjId>,
    async_parents: Vec<usize>,
    pending_async: u32,
    error: Option<Value>,
}

/// All module records of one engine.
#[derive(Default)]
pub struct Modules {
    pub loader: Option<ModuleLoader>,
    records: Vec<Record>,
    /// The key is the resolved name and the type of the module.
    by_name: HashMap<(Rc<str>, ModuleType), usize>,
    async_count: u64,
    waiting: Vec<Waiting>,
    /// For the realm of a ShadowRealm: the realm that made it, and the referrer of the code that made it. The
    /// ShadowRealm proposal gives the realm itself to the host as the referrer of `importValue`, and the host
    /// integration gives the realm the settings of the realm that made it: the referrer names them for the host.
    /// A full collection keeps the realm that made this realm while this realm lives, so the id names that realm.
    pub(crate) outer: Option<(u16, Rc<str>)>,
}

/// The type of a module. The import attribute `type` selects it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ModuleType {
    /// No `type` attribute: JavaScript, or a module that the host compiled.
    JavaScript,
    /// `type: "json"`. The default export is the parsed value.
    Json,
    /// `type: "text"`. The default export is the text of the file.
    Text,
    /// `type: "bytes"`. The default export is a Uint8Array on an immutable ArrayBuffer.
    Bytes,
}

/// The result of ResolveExport.
#[derive(Clone, PartialEq, Eq)]
enum Resolution {
    NotFound,
    Ambiguous,
    /// A binding of the module with this index. `None` means the namespace object of the module.
    Binding(usize, Option<Name>),
}

impl Modules {
    /// Report the values that the records hold to the GC.
    pub fn trace(&self, roots: &mut Vec<Value>) {
        for r in &self.records {
            roots.extend(r.cells.values().map(|c| Value::cell(*c)));
            roots.extend(r.ns_cell.map(Value::cell));
            for o in [r.body_fn, r.namespace, r.deferred_namespace, r.meta, r.top_promise].into_iter().flatten() {
                roots.push(Value::obj(o));
            }
            roots.extend(r.error);
        }
        self.trace_waiting(roots);
    }

    /// Report the promises of the loads that wait for the host.
    pub(crate) fn trace_waiting(&self, roots: &mut Vec<Value>) {
        for w in &self.waiting {
            match w {
                Waiting::Graph(_, p) | Waiting::Import { promise: p, .. } => roots.push(Value::obj(*p)),
            }
        }
    }

    fn target(&self, m: usize, request: u32) -> usize {
        self.records[m].loaded[request as usize].expect("the load step did not load this request")
    }

    /// GetExportedNames.
    fn exported_names(&self, m: usize, star_set: &mut Vec<usize>) -> Vec<Name> {
        // A chain of `export *` that is too long for the stack gives no names.
        if star_set.contains(&m) || crate::guard::stack_low() {
            return Vec::new();
        }
        star_set.push(m);
        let mut names: Vec<Name> = Vec::new();
        for e in &self.records[m].exports {
            match e {
                ExportEntry::Local { export, .. } | ExportEntry::Indirect { export, .. } => names.push(export.clone()),
                ExportEntry::Star { .. } => {}
            }
        }
        for e in &self.records[m].exports {
            if let ExportEntry::Star { request } = e {
                for n in self.exported_names(self.target(m, *request), star_set) {
                    if &*n != "default" && !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
        }
        names
    }

    /// ResolveExport.
    fn resolve_export(&self, m: usize, name: &str, resolve_set: &mut Vec<(usize, Name)>) -> Resolution {
        if resolve_set.iter().any(|(rm, rn)| *rm == m && &**rn == name) {
            // A circular import request.
            return Resolution::NotFound;
        }
        // A chain of exports that is too long for the stack does not resolve.
        if crate::guard::stack_low() {
            return Resolution::NotFound;
        }
        resolve_set.push((m, name.into()));
        let rec = &self.records[m];
        for e in &rec.exports {
            match e {
                ExportEntry::Local { export, local } if &**export == name => return Resolution::Binding(m, Some(local.clone())),
                ExportEntry::Indirect { export, request, name: import } if &**export == name => {
                    let target = self.target(m, *request);
                    return match import {
                        None => Resolution::Binding(target, None),
                        Some(n) if &**n == SOURCE_BINDING => Resolution::Binding(target, import.clone()),
                        Some(n) => self.resolve_export(target, n, resolve_set),
                    };
                }
                _ => {}
            }
        }
        if name == "default" {
            return Resolution::NotFound;
        }
        let mut star = Resolution::NotFound;
        for e in &rec.exports {
            if let ExportEntry::Star { request } = e {
                match self.resolve_export(self.target(m, *request), name, resolve_set) {
                    Resolution::Ambiguous => return Resolution::Ambiguous,
                    Resolution::NotFound => {}
                    found => {
                        if star == Resolution::NotFound {
                            star = found;
                        } else if star != found {
                            return Resolution::Ambiguous;
                        }
                    }
                }
            }
        }
        star
    }
}

fn rec(vm: &mut Vm, m: usize) -> &mut Record {
    &mut vm.modules.records[m]
}

fn new_record(name: Rc<str>) -> Record {
    Record {
        name,
        status: Status::Unlinked,
        requests: Vec::new(),
        loaded: Vec::new(),
        load_done: false,
        imports: Vec::new(),
        exports: Vec::new(),
        bindings: Vec::new(),
        cells: HashMap::new(),
        init: None,
        body: None,
        body_fn: None,
        has_tla: false,
        namespace: None,
        deferred_namespace: None,
        ns_cell: None,
        meta: None,
        dfs_index: 0,
        dfs_ancestor: 0,
        cycle_root: None,
        async_order: AsyncOrder::Unset,
        top_promise: None,
        async_parents: Vec::new(),
        pending_async: 0,
        error: None,
    }
}

// ---- Load ----

/// Compile a parsed module and add its record. An error means "not implemented".
pub fn add_source_record(vm: &mut Vm, name: &str, module: &Module, source: &str, origin: (u32, u32)) -> JsResult<usize> {
    let referrer = vm.heap.script_name(name);
    let old = std::mem::replace(&mut vm.heap.referrer, referrer);
    let old_origin = std::mem::replace(&mut vm.heap.origin, (origin.0, origin.1, false));
    let compiled = compile_module(&mut vm.heap, module, source.into());
    vm.heap.referrer = old;
    vm.heap.origin = old_origin;
    let compiled = match compiled {
        Ok(c) => c,
        Err(what) => return vm.compile_failed(&what),
    };
    let name: Rc<str> = Rc::from(name);
    let mut r = new_record(name.clone());
    for (n, kind) in &compiled.bindings {
        let start = match kind {
            ModuleBinding::Import => continue,
            ModuleBinding::Var => Value::UNDEFINED,
            ModuleBinding::Lexical => Value::EMPTY,
        };
        r.cells.insert(n.clone(), vm.heap.alloc_cell(start));
    }
    r.requests = module.requests.clone();
    r.loaded = vec![None; r.requests.len()];
    r.imports = module.imports.clone();
    r.exports = module.exports.clone();
    r.bindings = compiled.bindings;
    r.init = Some(compiled.init);
    r.body = Some(compiled.body);
    r.has_tla = module.has_tla;
    vm.modules.records.push(r);
    let m = vm.modules.records.len() - 1;
    vm.modules.by_name.insert((name, ModuleType::JavaScript), m);
    Ok(m)
}

/// Add the record of a JSON module, a text module, or a bytes module. Its only export is `default`.
fn add_value_record(vm: &mut Vm, name: &str, ty: ModuleType, bytes: &[u8]) -> JsResult<usize> {
    let value = match ty {
        ModuleType::Json => {
            let text: Vec<u16> = decode_utf8(bytes).encode_utf16().collect();
            crate::builtins::json::parse_text(vm, &text)?
        }
        ModuleType::Bytes => crate::builtins::uint8array::new_immutable_uint8(vm, bytes)?,
        _ => vm.str(&decode_utf8(bytes)),
    };
    let name: Rc<str> = Rc::from(name);
    let mut r = new_record(name.clone());
    let default: Name = "default".into();
    r.cells.insert(default.clone(), vm.heap.alloc_cell(value));
    r.exports.push(ExportEntry::Local { export: default.clone(), local: default });
    r.load_done = true;
    vm.modules.records.push(r);
    let m = vm.modules.records.len() - 1;
    vm.modules.by_name.insert((name, ty), m);
    Ok(m)
}

/// Add the record of a module that the host compiled. It has a module source object and no exports.
fn add_host_source_record(vm: &mut Vm, name: &str, class_name: &str) -> usize {
    let source = crate::builtins::module_source::new_source_object(vm, class_name);
    let name: Rc<str> = Rc::from(name);
    let mut r = new_record(name.clone());
    r.cells.insert(SOURCE_BINDING.into(), vm.heap.alloc_cell(Value::obj(source)));
    r.load_done = true;
    vm.modules.records.push(r);
    let m = vm.modules.records.len() - 1;
    vm.modules.by_name.insert((name, ModuleType::JavaScript), m);
    m
}

/// Ask the host for one module and return its record. The record is new if the host did not give this module before.
/// The result is `None` if the host does not have the data now.
fn load_module(vm: &mut Vm, specifier: &str, attributes: &[(Name, Name)], referrer: &str) -> JsResult<Option<usize>> {
    // The engine knows only the attribute `type`. It ignores other attributes.
    let ty = attributes.iter().find(|(k, _)| &**k == "type").map(|(_, v)| v.clone());
    let ty = match ty.as_deref() {
        None => ModuleType::JavaScript,
        Some("json") => ModuleType::Json,
        Some("text") => ModuleType::Text,
        Some("bytes") => ModuleType::Bytes,
        Some(other) => return vm.type_err(&format!("The module type '{other}' is not supported")),
    };
    let Some(mut loader) = vm.modules.loader.take() else {
        return vm.type_err(&format!("Cannot load the module '{specifier}': the host has no module loader"));
    };
    let result = loader(specifier, referrer);
    vm.modules.loader = Some(loader);
    let (name, data) = match result {
        Ok(r) => r,
        Err(message) => return vm.type_err(&format!("Cannot load the module '{specifier}': {message}")),
    };
    if let Some(m) = vm.modules.by_name.get(&(Rc::from(name.as_str()), ty)) {
        return Ok(Some(*m));
    }
    let bytes = match data {
        ModuleData::Pending => return Ok(None),
        ModuleData::Bytes(bytes) => bytes,
        ModuleData::HostSource { .. } if ty != ModuleType::JavaScript => {
            return vm.type_err(&format!("The module '{name}' does not have the type that the import requests"));
        }
        ModuleData::HostSource { class_name } => return Ok(Some(add_host_source_record(vm, &name, &class_name))),
    };
    if ty != ModuleType::JavaScript {
        return add_value_record(vm, &name, ty, &bytes).map(Some);
    }
    let source = decode_utf8(&bytes);
    let module = match parse_module(&source) {
        Ok(m) => m,
        Err(ParseError::Syntax { message, pos, .. }) => {
            let site = vm.heap.script_name(&name);
            return Err(vm.syntax_error_at(&format!("{name}: {message}"), &source, pos, Some((site, 0, 0))));
        }
        Err(ParseError::Unsupported(what)) => return vm.unsupported(&what),
    };
    add_source_record(vm, &name, &module, &source, (0, 0)).map(Some)
}

/// Load all modules that the module `m` requests, directly or not. The result is false if the host does not have
/// the data of a module now: then the graph is not complete, and a later call goes on.
pub fn load_graph(vm: &mut Vm, m: usize) -> JsResult<bool> {
    let mut visited = Vec::new();
    let result = load_requests(vm, m, &mut visited);
    if !matches!(result, Ok(true)) {
        // The next load of these modules must try again.
        for v in visited {
            rec(vm, v).load_done = false;
        }
    }
    result
}

fn load_requests(vm: &mut Vm, m: usize, visited: &mut Vec<usize>) -> JsResult<bool> {
    vm.check_stack()?;
    if rec(vm, m).load_done {
        return Ok(true);
    }
    rec(vm, m).load_done = true;
    visited.push(m);
    let mut complete = true;
    for i in 0..rec(vm, m).requests.len() {
        let r = rec(vm, m);
        let (request, referrer) = (r.requests[i].clone(), r.name.clone());
        // The engine asks the host one time for each request of a module.
        let target = match r.loaded[i] {
            Some(target) => Some(target),
            None => load_module(vm, &request.specifier, &request.attributes, &referrer)?,
        };
        match target {
            Some(target) => {
                rec(vm, m).loaded[i] = Some(target);
                // A source phase import uses only the module itself.
                if request.phase != ImportPhase::Source {
                    complete &= load_requests(vm, target, visited)?;
                }
            }
            // The host does not have this module now. The other requests still go to the host.
            None => complete = false,
        }
    }
    Ok(complete)
}

impl Vm {
    /// Start the module `source`. `name` is the resolved name of the module, and `line` and `column` say where the
    /// text is in the file `name` (see `Engine::eval_module_at`). The function parses the module and starts the load
    /// of its graph. The link and the evaluation run in a job: at once if the loader has each module, or after
    /// the calls of `continue_module_loads` that complete the graph.
    /// An error of the parse is the error of this function. Each later error rejects the promise.
    pub fn start_module(&mut self, source: &str, name: &str, line: u32, column: u32) -> JsResult<ModuleStart> {
        let module = match parse_module(source) {
            Ok(m) => m,
            Err(ParseError::Syntax { message, pos, .. }) => {
                let site = self.heap.script_name(name);
                return Err(self.syntax_error_at(&message, source, pos, Some((site, line, column))));
            }
            Err(ParseError::Unsupported(what)) => return self.unsupported(&what),
        };
        let m = add_source_record(self, name, &module, source, (line, column))?;
        let p = new_promise(self);
        let start = new_promise(self);
        let data = vec![Value::int(m as i32), Value::obj(p)];
        let on_loaded = self.make_native_closure("", 0, on_static_loaded, data.clone());
        let on_failed = self.make_native_closure("", 1, on_dynamic_rejected, data);
        perform_then(self, start, on_loaded, on_failed, None);
        wait_for_graph(self, m, start)?;
        Ok(ModuleStart { promise: p, record: m })
    }

    /// The host has module data that it did not have at an answer `ModuleData::Pending`. The engine asks again
    /// for each load that waits. The host runs the jobs after this call.
    ///
    /// The loads of the realms of the ShadowRealm objects that the current realm made, also through other
    /// ShadowRealm objects, continue too: they use the module loader of the current realm.
    pub fn continue_module_loads(&mut self) -> JsResult<()> {
        self.continue_realm_loads()?;
        let here = self.heap.realm_id;
        let inner: Vec<u16> = (0..self.realms.len() as u16).filter(|r| *r != here && self.realm_is_inside(*r, here) && self.realm_waits(*r)).collect();
        for r in inner {
            // The loads of an earlier realm can run scripts and collect: examine the realm again.
            if !(self.realm_is_inside(r, here) && self.realm_waits(r)) {
                continue;
            }
            let from = self.enter_realm(r);
            let out = self.continue_realm_loads();
            self.leave_realm(from);
            out?;
        }
        Ok(())
    }

    /// True if the realm `r` is the realm of a ShadowRealm that `outer` made, also through other ShadowRealm objects.
    fn realm_is_inside(&self, mut r: u16, outer: u16) -> bool {
        // Each step goes to an older realm, so the walk ends; the count is a second limit.
        for _ in 0..self.realms.len() {
            match self.realms.get(r as usize).and_then(Option::as_ref).and_then(|p| p.modules().outer.as_ref()) {
                Some((o, _)) if *o == outer => return true,
                Some((o, _)) => r = *o,
                None => return false,
            }
        }
        false
    }

    /// True if a parked realm has a load that waits for the host.
    fn realm_waits(&self, r: u16) -> bool {
        self.realms.get(r as usize).and_then(Option::as_ref).is_some_and(|p| !p.modules().waiting.is_empty())
    }

    /// Continues the waiting loads of the current realm.
    fn continue_realm_loads(&mut self) -> JsResult<()> {
        // A waiting load stays in the list while the engine works on it, so that the GC keeps its promise.
        let mut i = 0;
        while i < self.modules.waiting.len() {
            let done = match &self.modules.waiting[i] {
                Waiting::Graph(m, start) => {
                    let (m, start) = (*m, *start);
                    match load_graph(self, m) {
                        Ok(true) => {
                            settle(self, start, 1, Value::UNDEFINED);
                            true
                        }
                        Ok(false) => false,
                        Err(e) if self.fatal.is_some() => return Err(e),
                        Err(e) => {
                            settle(self, start, 2, e);
                            true
                        }
                    }
                }
                Waiting::Import { specifier, attributes, referrer, promise, phase } => {
                    let (specifier, attributes, referrer, p, phase) = (specifier.clone(), attributes.clone(), referrer.clone(), *promise, *phase);
                    match load_module(self, &specifier, &attributes, &referrer) {
                        Ok(Some(m)) => {
                            import_loaded(self, m, p, phase)?;
                            true
                        }
                        Ok(None) => false,
                        Err(e) if self.fatal.is_some() => return Err(e),
                        Err(e) => {
                            settle(self, p, 2, e);
                            true
                        }
                    }
                }
            };
            if done {
                self.modules.waiting.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(())
    }

    /// True while the graph of a module of `start_module` waits for the host.
    pub fn module_is_loading(&self, record: usize) -> bool {
        self.modules.waiting.iter().any(|w| matches!(w, Waiting::Graph(m, _) if *m == record))
    }

    /// True while a load of a module waits for the host.
    pub fn has_waiting_module_loads(&self) -> bool {
        let here = self.heap.realm_id;
        !self.modules.waiting.is_empty() || (0..self.realms.len() as u16).any(|r| r != here && self.realm_is_inside(r, here) && self.realm_waits(r))
    }

    /// `promise.then(on_fulfilled, on_rejected)` without a result promise. The promise then has a handler, so
    /// the engine does not report a rejection of it as not handled.
    pub fn promise_then(&mut self, promise: ObjId, on_fulfilled: Value, on_rejected: Value) {
        perform_then(self, promise, on_fulfilled, on_rejected, None);
    }
}

/// Load the graph of `m`, then settle `start`. If the host does not have a module now, the load waits.
fn wait_for_graph(vm: &mut Vm, m: usize, start: ObjId) -> JsResult<()> {
    match load_graph(vm, m) {
        Ok(true) => settle(vm, start, 1, Value::UNDEFINED),
        Ok(false) => vm.modules.waiting.push(Waiting::Graph(m, start)),
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            settle(vm, start, 2, e);
        }
    }
    Ok(())
}

/// The graph of a module of `Vm::start_module` is loaded: link it and evaluate it.
fn on_static_loaded(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let m = callee_module(vm);
    let p = data[1].as_obj().expect("no promise");
    if let Err(e) = link(vm, m) {
        if vm.fatal.is_some() {
            return Err(e);
        }
        settle(vm, p, 2, e);
        return Ok(Value::UNDEFINED);
    }
    let done = evaluate(vm, m)?;
    let on_fulfilled = vm.make_native_closure("", 0, on_static_fulfilled, data.clone());
    let on_rejected = vm.make_native_closure("", 1, on_dynamic_rejected, data);
    perform_then(vm, done, on_fulfilled, on_rejected, None);
    Ok(Value::UNDEFINED)
}

fn on_static_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let p = vm.callee_data()[1].as_obj().expect("no promise");
    settle(vm, p, 1, Value::UNDEFINED);
    Ok(Value::UNDEFINED)
}

// ---- Link ----

/// Link the module `m` and the modules that it requests. The graph must be loaded.
pub fn link(vm: &mut Vm, m: usize) -> JsResult<()> {
    let mut stack = Vec::new();
    if let Err(e) = inner_link(vm, m, &mut stack, 0) {
        for s in stack {
            rec(vm, s).status = Status::Unlinked;
        }
        return Err(e);
    }
    Ok(())
}

fn inner_link(vm: &mut Vm, m: usize, stack: &mut Vec<usize>, mut index: u32) -> JsResult<u32> {
    vm.check_stack()?;
    if rec(vm, m).status != Status::Unlinked {
        return Ok(index);
    }
    let r = rec(vm, m);
    r.status = Status::Linking;
    r.dfs_index = index;
    r.dfs_ancestor = index;
    index += 1;
    stack.push(m);
    for i in 0..rec(vm, m).requests.len() {
        if rec(vm, m).requests[i].phase == ImportPhase::Source {
            continue;
        }
        let target = vm.modules.target(m, i as u32);
        index = inner_link(vm, target, stack, index)?;
        if rec(vm, target).status == Status::Linking {
            let a = rec(vm, target).dfs_ancestor;
            let r = rec(vm, m);
            r.dfs_ancestor = r.dfs_ancestor.min(a);
        }
    }
    initialize_environment(vm, m)?;
    if rec(vm, m).dfs_ancestor == rec(vm, m).dfs_index {
        while let Some(s) = stack.pop() {
            rec(vm, s).status = Status::Linked;
            if s == m {
                break;
            }
        }
    }
    Ok(index)
}

fn resolution_error<T>(vm: &mut Vm, res: &Resolution, module: &str, name: &str) -> JsResult<T> {
    let what = if *res == Resolution::Ambiguous { "has more than one export with the name" } else { "does not export" };
    vm.throw(ErrorType::Syntax, &format!("The module '{module}' {what} '{name}'"))
}

/// The box of a resolved binding.
fn binding_cell(vm: &mut Vm, m: usize, name: &Option<Name>) -> CellId {
    match name {
        Some(n) => *rec(vm, m).cells.get(n).expect("an exported binding has no box"),
        None => namespace_cell(vm, m),
    }
}

/// InitializeEnvironment: resolve the imports, create the module functions, create the function declarations.
fn initialize_environment(vm: &mut Vm, m: usize) -> JsResult<()> {
    let name = rec(vm, m).name.clone();
    for e in rec(vm, m).exports.clone() {
        if let ExportEntry::Indirect { export, .. } = e {
            let res = vm.modules.resolve_export(m, &export, &mut Vec::new());
            if !matches!(res, Resolution::Binding(..)) {
                return resolution_error(vm, &res, &name, &export);
            }
        }
    }
    let (Some(init), Some(body)) = (rec(vm, m).init.clone(), rec(vm, m).body.clone()) else {
        // A JSON module has no code.
        return Ok(());
    };
    let imports = rec(vm, m).imports.clone();
    let mut upvalues: Vec<CellId> = Vec::new();
    for (n, kind) in rec(vm, m).bindings.clone() {
        let import = imports.iter().find(|i| i.local == n);
        let cell = match (kind, import) {
            (ModuleBinding::Import, Some(ImportEntry { request, name: Some(import_name), .. })) => {
                let target = vm.modules.target(m, *request);
                let res = if &**import_name == SOURCE_BINDING {
                    Resolution::Binding(target, Some(import_name.clone()))
                } else {
                    vm.modules.resolve_export(target, import_name, &mut Vec::new())
                };
                match res {
                    Resolution::Binding(tm, Some(tn)) if &*tn == SOURCE_BINDING && !rec(vm, tm).cells.contains_key(&tn) => {
                        // GetModuleSource of a JavaScript module or a JSON module.
                        let target_name = rec(vm, tm).name.clone();
                        return vm.throw(ErrorType::Syntax, &format!("The module '{target_name}' has no module source object"));
                    }
                    Resolution::Binding(tm, tn) => binding_cell(vm, tm, &tn),
                    res => {
                        let target_name = rec(vm, target).name.clone();
                        return resolution_error(vm, &res, &target_name, import_name);
                    }
                }
            }
            _ => {
                let cell = *rec(vm, m).cells.get(&n).expect("a module binding has no box");
                if let Some(ImportEntry { request, name: None, .. }) = import {
                    let target = vm.modules.target(m, *request);
                    let deferred = rec(vm, m).requests[*request as usize].phase == ImportPhase::Defer;
                    let ns = namespace(vm, target, deferred);
                    vm.heap.set_cell(cell, Value::obj(ns));
                }
                cell
            }
        };
        upvalues.push(cell);
    }
    let upvalues: Rc<[CellId]> = Rc::from(upvalues);
    let init_fn = vm.make_closure(init, upvalues.clone(), Value::UNDEFINED);
    let body_fn = vm.make_closure(body, upvalues, Value::UNDEFINED);
    rec(vm, m).body_fn = Some(body_fn);
    vm.call(Value::obj(init_fn), Value::UNDEFINED, &[])?;
    Ok(())
}

// ---- Namespace objects ----

/// GetModuleNamespace. The graph of the module must be loaded.
/// With `deferred`, the result is the deferred namespace object: the first read of an export evaluates the module.
pub fn namespace(vm: &mut Vm, m: usize, deferred: bool) -> ObjId {
    let r = rec(vm, m);
    if let Some(ns) = if deferred { r.deferred_namespace } else { r.namespace } {
        return ns;
    }
    // Record the object first: a module can export its own namespace object.
    let marker = deferred.then_some(m as u32);
    let ns = vm.heap.alloc_object(Value::NULL, ObjectKind::Namespace { exports: Vec::new(), deferred: marker });
    let r = rec(vm, m);
    *(if deferred { &mut r.deferred_namespace } else { &mut r.namespace }) = Some(ns);
    let tag = vm.str(if deferred { "Deferred Module" } else { "Module" });
    vm.heap.add_prop(ns, PropKey::Symbol(vm.realm.sym_to_string_tag), 0, tag, Value::UNDEFINED);
    vm.heap.obj_mut(ns).extensible = false;

    let mut names: Vec<(Vec<u16>, Name)> = vm.modules.exported_names(m, &mut Vec::new()).into_iter().map(|n| (n.encode_utf16().collect(), n)).collect();
    names.sort();
    let mut exports = Vec::new();
    for (units, n) in names {
        // `then` is not a property of a deferred namespace object. Thus a promise can resolve with the object
        // and the module stays not evaluated.
        if deferred && &*n == "then" {
            continue;
        }
        if let Resolution::Binding(tm, tn) = vm.modules.resolve_export(m, &n, &mut Vec::new()) {
            // A module that exports a module source object that does not exist fails in its link step.
            if tn.as_deref() == Some(SOURCE_BINDING) && !rec(vm, tm).cells.contains_key(SOURCE_BINDING) {
                continue;
            }
            let cell = binding_cell(vm, tm, &tn);
            exports.push((vm.heap.key_from_u16(&units), cell));
        }
    }
    vm.heap.obj_mut(ns).kind = ObjectKind::Namespace { exports, deferred: marker };
    ns
}

/// The box that holds the namespace object of the module.
fn namespace_cell(vm: &mut Vm, m: usize) -> CellId {
    if let Some(c) = rec(vm, m).ns_cell {
        return c;
    }
    let c = vm.heap.alloc_cell(Value::EMPTY);
    rec(vm, m).ns_cell = Some(c);
    let ns = namespace(vm, m, false);
    vm.heap.set_cell(c, Value::obj(ns));
    c
}

// ---- Evaluate ----

/// Evaluate the module `m`. The module must be linked. Return the promise of the evaluation.
/// An error result means that the engine must stop (step limit, or a feature that is not implemented).
pub fn evaluate(vm: &mut Vm, mut m: usize) -> JsResult<ObjId> {
    if matches!(rec(vm, m).status, Status::EvaluatingAsync | Status::Evaluated) {
        if let Some(root) = rec(vm, m).cycle_root {
            m = root;
        }
    }
    if let Some(p) = rec(vm, m).top_promise {
        return Ok(p);
    }
    let p = new_promise(vm);
    rec(vm, m).top_promise = Some(p);
    let mut stack = Vec::new();
    match inner_evaluate(vm, m, &mut stack, 0) {
        Err(e) => {
            if vm.fatal.is_some() {
                return Err(e);
            }
            stack.push(m);
            for s in stack {
                let r = rec(vm, s);
                r.status = Status::Evaluated;
                r.error = Some(e);
            }
            settle(vm, p, 2, e);
        }
        Ok(_) => {
            // If the status is "evaluating async", the end of the async evaluation settles the promise.
            if rec(vm, m).status == Status::Evaluated {
                settle(vm, p, 1, Value::UNDEFINED);
            }
        }
    }
    Ok(p)
}

fn inner_evaluate(vm: &mut Vm, m: usize, stack: &mut Vec<usize>, mut index: u32) -> JsResult<u32> {
    vm.check_stack()?;
    let r = rec(vm, m);
    match r.status {
        Status::EvaluatingAsync | Status::Evaluated => {
            return match r.error {
                Some(e) => Err(e),
                None => Ok(index),
            };
        }
        Status::Evaluating => return Ok(index),
        _ => {}
    }
    r.status = Status::Evaluating;
    r.dfs_index = index;
    r.dfs_ancestor = index;
    r.pending_async = 0;
    index += 1;
    stack.push(m);
    // A deferred import evaluates now only the modules of its graph that cannot run synchronously.
    let mut list: Vec<usize> = Vec::new();
    for i in 0..rec(vm, m).requests.len() {
        let target = vm.modules.target(m, i as u32);
        let add = match rec(vm, m).requests[i].phase {
            ImportPhase::Evaluation => vec![target],
            ImportPhase::Defer => {
                let mut found = Vec::new();
                gather_async_dependencies(vm, target, &mut Vec::new(), &mut found);
                found
            }
            ImportPhase::Source => Vec::new(),
        };
        for a in add {
            if !list.contains(&a) {
                list.push(a);
            }
        }
    }
    for mut target in list {
        index = inner_evaluate(vm, target, stack, index)?;
        if rec(vm, target).status == Status::Evaluating {
            let a = rec(vm, target).dfs_ancestor;
            let r = rec(vm, m);
            r.dfs_ancestor = r.dfs_ancestor.min(a);
        } else {
            target = rec(vm, target).cycle_root.unwrap_or(target);
            if let Some(e) = rec(vm, target).error {
                return Err(e);
            }
        }
        if matches!(rec(vm, target).async_order, AsyncOrder::Order(_)) {
            rec(vm, m).pending_async += 1;
            rec(vm, target).async_parents.push(m);
        }
    }
    if rec(vm, m).pending_async > 0 || rec(vm, m).has_tla {
        vm.modules.async_count += 1;
        rec(vm, m).async_order = AsyncOrder::Order(vm.modules.async_count);
        if rec(vm, m).pending_async == 0 {
            execute_async(vm, m)?;
        }
    } else {
        execute_sync(vm, m)?;
    }
    if rec(vm, m).dfs_ancestor == rec(vm, m).dfs_index {
        while let Some(s) = stack.pop() {
            let r = rec(vm, s);
            r.status = if r.async_order == AsyncOrder::Unset { Status::Evaluated } else { Status::EvaluatingAsync };
            r.cycle_root = Some(m);
            if s == m {
                break;
            }
        }
    }
    Ok(index)
}

/// IsModuleSCCEvaluated: the module and all modules of its cycle are evaluated.
fn scc_evaluated(vm: &mut Vm, m: usize) -> bool {
    let root = rec(vm, m).cycle_root.unwrap_or(m);
    rec(vm, root).status == Status::Evaluated
}

/// GatherAsynchronousTransitiveDependencies: add to `out` the modules of the graph of `m` that have a
/// top-level `await` and are not evaluated. The search does not go below such a module.
fn gather_async_dependencies(vm: &mut Vm, m: usize, seen: &mut Vec<usize>, out: &mut Vec<usize>) {
    // The modules below a chain that is too long for the stack are not in the result. Their evaluation fails
    // later at the same guard (`inner_evaluate`).
    if seen.contains(&m) || crate::guard::stack_low() {
        return;
    }
    seen.push(m);
    if rec(vm, m).status == Status::Evaluating || scc_evaluated(vm, m) {
        return;
    }
    if rec(vm, m).has_tla {
        if !out.contains(&m) {
            out.push(m);
        }
        return;
    }
    for i in 0..rec(vm, m).requests.len() {
        if rec(vm, m).requests[i].phase != ImportPhase::Source {
            let target = vm.modules.target(m, i as u32);
            gather_async_dependencies(vm, target, seen, out);
        }
    }
}

/// ReadyForSyncExecution: the evaluation of the module can complete without a wait.
fn ready_for_sync(vm: &mut Vm, m: usize, seen: &mut Vec<usize>) -> bool {
    if seen.contains(&m) {
        return true;
    }
    if crate::guard::stack_low() {
        return false;
    }
    seen.push(m);
    if scc_evaluated(vm, m) {
        return true;
    }
    // A module that is evaluated in a cycle that is not complete has the status "evaluated" too.
    if rec(vm, m).status != Status::Linked || rec(vm, m).has_tla {
        return false;
    }
    for i in 0..rec(vm, m).requests.len() {
        if rec(vm, m).requests[i].phase != ImportPhase::Source {
            let target = vm.modules.target(m, i as u32);
            if !ready_for_sync(vm, target, seen) {
                return false;
            }
        }
    }
    true
}

/// GetModuleExportsList of a deferred namespace object: evaluate the module `m` if it is not evaluated.
/// If the module cannot run synchronously now, throw a TypeError. If the evaluation fails, throw its error.
pub fn evaluate_deferred(vm: &mut Vm, m: usize) -> JsResult<()> {
    if !scc_evaluated(vm, m) {
        if !ready_for_sync(vm, m, &mut Vec::new()) {
            let name = rec(vm, m).name.clone();
            return vm.type_err(&format!("The deferred module '{name}' cannot be evaluated synchronously now"));
        }
        // EvaluateSync. The promise is settled because no module of the graph waits.
        let p = evaluate(vm, m)?;
        if let ObjectKind::Promise(d) = &mut vm.heap.obj_mut(p).kind {
            d.handled = true;
        }
    }
    let root = rec(vm, m).cycle_root.unwrap_or(m);
    match rec(vm, root).error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Run the body of a module that has no top-level `await`.
fn execute_sync(vm: &mut Vm, m: usize) -> JsResult<()> {
    match rec(vm, m).body_fn {
        // The GC can run during this call. The module records hold all values that must stay.
        Some(f) => vm.call_top(f).map(|_| ()),
        None => Ok(()),
    }
}

/// ExecuteAsyncModule: start the body. The body is an async function. Its promise settles when the body ends.
fn execute_async(vm: &mut Vm, m: usize) -> JsResult<()> {
    let Some(f) = rec(vm, m).body_fn else { return Ok(()) };
    let p = vm.call(Value::obj(f), Value::UNDEFINED, &[])?;
    let data = vec![Value::int(m as i32)];
    let on_fulfilled = vm.make_native_closure("", 1, on_async_fulfilled, data.clone());
    let on_rejected = vm.make_native_closure("", 1, on_async_rejected, data);
    let p = p.as_obj().expect("an async module body did not return a promise");
    perform_then(vm, p, on_fulfilled, on_rejected, None);
    Ok(())
}

fn callee_module(vm: &Vm) -> usize {
    vm.callee_data()[0].as_int().unwrap_or(0) as usize
}

fn on_async_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let m = callee_module(vm);
    async_fulfilled(vm, m)?;
    Ok(Value::UNDEFINED)
}

fn on_async_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let m = callee_module(vm);
    async_rejected(vm, m, args.first().copied().unwrap_or(Value::UNDEFINED));
    Ok(Value::UNDEFINED)
}

/// GatherAvailableAncestors.
fn gather_ancestors(vm: &mut Vm, m: usize, list: &mut Vec<usize>) {
    // A list of work, not recursion: a chain of modules has no length limit.
    let mut work = vec![rec(vm, m).async_parents.clone().into_iter()];
    while let Some(parents) = work.last_mut() {
        let Some(p) = parents.next() else {
            work.pop();
            continue;
        };
        let root = rec(vm, p).cycle_root.unwrap_or(p);
        if list.contains(&p) || rec(vm, root).error.is_some() {
            continue;
        }
        let r = rec(vm, p);
        r.pending_async -= 1;
        if r.pending_async == 0 {
            list.push(p);
            if !rec(vm, p).has_tla {
                work.push(rec(vm, p).async_parents.clone().into_iter());
            }
        }
    }
}

/// AsyncModuleExecutionFulfilled.
fn async_fulfilled(vm: &mut Vm, m: usize) -> JsResult<()> {
    if rec(vm, m).status == Status::Evaluated {
        return Ok(());
    }
    let r = rec(vm, m);
    r.async_order = AsyncOrder::Done;
    r.status = Status::Evaluated;
    if let Some(p) = r.top_promise {
        settle(vm, p, 1, Value::UNDEFINED);
    }
    let mut list = Vec::new();
    gather_ancestors(vm, m, &mut list);
    list.sort_by_key(|a| match rec(vm, *a).async_order {
        AsyncOrder::Order(n) => n,
        _ => u64::MAX,
    });
    for a in list {
        if rec(vm, a).status == Status::Evaluated {
            continue;
        }
        if rec(vm, a).has_tla {
            execute_async(vm, a)?;
            continue;
        }
        match execute_sync(vm, a) {
            Err(e) => {
                if vm.fatal.is_some() {
                    return Err(e);
                }
                async_rejected(vm, a, e);
            }
            Ok(()) => {
                let r = rec(vm, a);
                r.async_order = AsyncOrder::Done;
                r.status = Status::Evaluated;
                if let Some(p) = r.top_promise {
                    settle(vm, p, 1, Value::UNDEFINED);
                }
            }
        }
    }
    Ok(())
}

/// AsyncModuleExecutionRejected.
fn async_rejected(vm: &mut Vm, m: usize, error: Value) {
    // A list of work, not recursion: a chain of modules has no length limit. The order is the order of the recursion.
    let mut work = vec![m];
    while let Some(m) = work.pop() {
        if rec(vm, m).status == Status::Evaluated {
            continue;
        }
        let r = rec(vm, m);
        r.error = Some(error);
        r.status = Status::Evaluated;
        r.async_order = AsyncOrder::Done;
        if let Some(p) = r.top_promise {
            settle(vm, p, 2, error);
        }
        work.extend(rec(vm, m).async_parents.iter().rev());
    }
}

// ---- import() and import.meta ----

/// Settle the promise with the error, or pass a fatal error on.
macro_rules! reject_on_error {
    ($vm:expr, $p:expr, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                if $vm.fatal.is_some() {
                    return Err(e);
                }
                settle($vm, $p, 2, e);
                return Ok(Value::obj($p));
            }
        }
    };
}

/// `import(specifier, options)`. `referrer` is the name of the script or module that contains the call.
pub fn import_call(vm: &mut Vm, referrer: &str, specifier: Value, options: Option<Value>, phase: ImportPhase) -> JsResult<Value> {
    let p = new_promise(vm);
    let spec = reject_on_error!(vm, p, vm.to_rust_string(specifier));
    let mut attributes: Vec<(Name, Name)> = Vec::new();
    if let Some(options) = options.filter(|o| !o.is_undefined()) {
        let Some(o) = options.as_obj() else {
            let e = vm.make_error(ErrorType::Type, "The second argument of import() must be an object");
            settle(vm, p, 2, e);
            return Ok(Value::obj(p));
        };
        let key = vm.key("with");
        let with = reject_on_error!(vm, p, vm.get(o, key, options));
        if !with.is_undefined() {
            let Some(w) = with.as_obj() else {
                let e = vm.make_error(ErrorType::Type, "The 'with' option of import() must be an object");
                settle(vm, p, 2, e);
                return Ok(Value::obj(p));
            };
            let mut entries = Vec::new();
            // EnumerableOwnProperties. The object can be a proxy.
            let keys = reject_on_error!(vm, p, vm.own_property_keys(w));
            for k in keys {
                if matches!(k, PropKey::Symbol(_)) {
                    continue;
                }
                let desc = reject_on_error!(vm, p, vm.get_own_property(w, k));
                if desc.is_some_and(|d| d.flags() & ENUMERABLE != 0) {
                    let v = reject_on_error!(vm, p, vm.get(w, k, with));
                    entries.push((k, v));
                }
            }
            for (k, v) in entries {
                let Some(s) = v.as_str() else {
                    let e = vm.make_error(ErrorType::Type, "The value of an import attribute must be a string");
                    settle(vm, p, 2, e);
                    return Ok(Value::obj(p));
                };
                let key: Name = vm.key_display(k).into();
                attributes.push((key, vm.heap.str_to_rust(s).into()));
            }
            attributes.sort();
        }
    }
    let referrer = referrer.to_string();
    match reject_on_error!(vm, p, load_module(vm, &spec, &attributes, &referrer)) {
        Some(m) => import_loaded(vm, m, p, phase)?,
        None => vm.modules.waiting.push(Waiting::Import { specifier: spec, attributes, referrer, promise: p, phase }),
    }
    Ok(Value::obj(p))
}

/// The steps of `import()` after the host gave the module `m`. `p` is the promise of the call.
fn import_loaded(vm: &mut Vm, m: usize, p: ObjId, phase: ImportPhase) -> JsResult<()> {
    if phase == ImportPhase::Source {
        // GetModuleSource. The engine does not load the modules that the module requests.
        match rec(vm, m).cells.get(SOURCE_BINDING).copied() {
            Some(c) => {
                let source = vm.heap.cell(c);
                resolve_promise(vm, p, source)?;
            }
            None => {
                let name = rec(vm, m).name.clone();
                let e = vm.make_error(ErrorType::Syntax, &format!("The module '{name}' has no module source object"));
                settle(vm, p, 2, e);
            }
        }
        return Ok(());
    }
    // The specification loads the graph, then links and evaluates in a later job.
    let start = new_promise(vm);
    let data = vec![Value::int(m as i32), Value::obj(p), Value::bool(phase == ImportPhase::Defer)];
    let on_loaded = vm.make_native_closure("", 0, on_dynamic_loaded, data.clone());
    let on_failed = vm.make_native_closure("", 1, on_dynamic_rejected, data);
    perform_then(vm, start, on_loaded, on_failed, None);
    wait_for_graph(vm, m, start)
}

/// The graph of a dynamic import is loaded: link it and evaluate it.
fn on_dynamic_loaded(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let m = callee_module(vm);
    let p = data[1].as_obj().expect("no promise");
    if let Err(e) = link(vm, m) {
        if vm.fatal.is_some() {
            return Err(e);
        }
        settle(vm, p, 2, e);
        return Ok(Value::UNDEFINED);
    }
    if data[2] == Value::bool(true) {
        // `import.defer()`: evaluate only the modules that cannot run synchronously. Then give the deferred namespace object.
        let mut list = Vec::new();
        gather_async_dependencies(vm, m, &mut Vec::new(), &mut list);
        if list.is_empty() {
            return on_dynamic_ready(vm, m, p, true);
        }
        // The promise settles when all these evaluations are complete. The first rejection rejects it.
        let mut data = data;
        let left = vm.heap.alloc_cell(Value::int(list.len() as i32));
        data.push(Value::cell(left));
        for dep in list {
            let done = evaluate(vm, dep)?;
            let on_fulfilled = vm.make_native_closure("", 0, on_deferred_dependency, data.clone());
            let on_rejected = vm.make_native_closure("", 1, on_dynamic_rejected, data.clone());
            perform_then(vm, done, on_fulfilled, on_rejected, None);
        }
        return Ok(Value::UNDEFINED);
    }
    let done = evaluate(vm, m)?;
    let on_fulfilled = vm.make_native_closure("", 0, on_dynamic_fulfilled, data.clone());
    let on_rejected = vm.make_native_closure("", 1, on_dynamic_rejected, data);
    perform_then(vm, done, on_fulfilled, on_rejected, None);
    Ok(Value::UNDEFINED)
}

/// One of the evaluations that an `import.defer()` waits for is complete.
fn on_deferred_dependency(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let cell = data[3].as_cell().expect("no counter");
    let left = vm.heap.cell(cell).as_int().unwrap_or(1) - 1;
    vm.heap.set_cell(cell, Value::int(left));
    if left > 0 {
        return Ok(Value::UNDEFINED);
    }
    let p = data[1].as_obj().expect("no promise");
    on_dynamic_ready(vm, callee_module(vm), p, true)
}

/// Resolve the promise of an `import()` with the namespace object of the module.
fn on_dynamic_ready(vm: &mut Vm, m: usize, p: ObjId, deferred: bool) -> JsResult<Value> {
    let ns = namespace(vm, m, deferred);
    // The resolve function reads `then` of the namespace object.
    resolve_promise(vm, p, Value::obj(ns))?;
    Ok(Value::UNDEFINED)
}

fn on_dynamic_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let p = vm.callee_data()[1].as_obj().expect("no promise");
    on_dynamic_ready(vm, callee_module(vm), p, false)
}

fn on_dynamic_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let p = vm.callee_data()[1].as_obj().expect("no promise");
    settle(vm, p, 2, args.first().copied().unwrap_or(Value::UNDEFINED));
    Ok(Value::UNDEFINED)
}

/// Set `heap.referrer` to the name of the script or module of the function that runs now, and return the old value.
/// The caller compiles the code of an `eval` or a `Function` call, then puts the old value back.
/// Thus an `import()` in that code has the same referrer as the code that made it.
pub fn enter_active_referrer(vm: &mut Vm) -> Rc<str> {
    let active = active_referrer(vm);
    std::mem::replace(&mut vm.heap.referrer, active)
}

/// The name of the script or module of the function that runs now.
pub fn active_referrer(vm: &Vm) -> Rc<str> {
    vm.frames.last().map_or_else(|| vm.heap.referrer.clone(), |f| f.proto.origin.referrer.clone())
}

/// `import.meta` of the module with this name. The object has no prototype. The engine adds no properties:
/// the host adds them in its hook (`Vm::set_import_meta_hook`), which runs one time for each module.
pub fn import_meta(vm: &mut Vm, module: &str) -> JsResult<Value> {
    let name: Rc<str> = module.into();
    let Some(&m) = vm.modules.by_name.get(&(name.clone(), ModuleType::JavaScript)) else {
        return vm.unsupported("import.meta outside a module record");
    };
    if let Some(o) = rec(vm, m).meta {
        return Ok(Value::obj(o));
    }
    let o = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    // The record keeps the object alive while the hook runs.
    rec(vm, m).meta = Some(o);
    if let Some(hook) = vm.import_meta_hook {
        hook(vm, o, &name)?;
    }
    Ok(Value::obj(o))
}
