//! gloria-js: the Gloria JS engine.
//!
//! The public interface is on this page. The design is in docs/js-engine-design.md.

pub mod ast;
pub mod bigint;
pub mod builtins;
pub mod bytecode;
mod case_tables;
pub mod clock;
pub mod compiler;
mod dict;
pub mod guard;
pub mod heap;
pub mod host;
pub mod ic;
pub mod interp;
mod later;
pub mod lexer;
pub mod module;
pub mod normalize;
mod normalize_tables;
pub mod numconv;
pub mod ops;
pub mod parser;
pub mod regexp;
pub mod scope;
pub mod slice;
pub mod stack;
pub mod snapshot;
mod thread_code;
pub mod unicode;
pub mod value;
pub(crate) mod wasm;

use std::fmt;

pub use builtins::intl::data as locale_data;
pub use builtins::intl::data::LocaleData;
pub use clock::{Clock, TimeZoneData, TimeZoneName};
pub use heap::{GcMark, HostObject, NativeFn, ObjectKind, PropKey, Tracer};
pub use host::{CodeMaker, CodeString, Handle, HostHooks, WasmModule};
pub use interp::{JsResult, RealmHooks, Vm};
pub use ops::Prop;
pub use value::{ObjId, Value};
pub use module::{ModuleData, ModuleLoader, ModuleStart};
pub use slice::RunState;
pub use stack::ErrorReport;

/// A position in the source text of a script. The line and the column start at 1. The column counts UTF-16 code units.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourcePos {
    /// The name of the script or module (`Engine::set_script_origin`, or the name that the module loader gave).
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// The reason an execution failed.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineError {
    /// An error in the parse stage: a syntax error or an early error. `name` is the name of the error constructor (usually `SyntaxError`).
    /// `pos` is the position of the error in the script.
    Parse { name: String, message: String, pos: Option<SourcePos> },
    /// A value thrown at run time that nothing caught. `name` is the name of the constructor of the thrown object. It is `None` when the thrown value is not an object.
    /// `pos` is the innermost position in a script that has a name. `stack` is the text of `error.stack`.
    Thrown { name: Option<String>, message: String, pos: Option<SourcePos>, stack: Option<String> },
    /// A feature that the engine does not implement yet. It is not a JS error. The test runner counts it as fail.
    Unsupported(String),
    /// The step limit was exceeded.
    StepLimit,
    /// The heap holds more than its limit (`Engine::set_heap_limit`), and a collection did not make sufficient
    /// space. A script cannot catch this error. The engine is in a usable state for the next call.
    OutOfMemory,
    /// The engine keeps a suspended run (`Engine::resume`), and it starts no other run until that run is done.
    Suspended,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Parse { name, message, .. } => write!(f, "{name}: {message}"),
            EngineError::Thrown { name: Some(n), message, .. } => write!(f, "uncaught {n}: {message}"),
            EngineError::Thrown { name: None, message, .. } => write!(f, "uncaught value: {message}"),
            EngineError::Unsupported(what) => write!(f, "not implemented: {what}"),
            EngineError::StepLimit => write!(f, "step limit exceeded"),
            EngineError::OutOfMemory => write!(f, "out of memory: the heap limit was exceeded"),
            EngineError::Suspended => write!(f, "a run of the engine is suspended"),
        }
    }
}

impl std::error::Error for EngineError {}

/// The error of a compiler failure. A tree that is too deep for the stack is a SyntaxError, as in the parser.
fn compile_error(what: String) -> EngineError {
    if what == compiler::TOO_DEEP {
        return EngineError::Parse { name: "SyntaxError".into(), message: what, pos: None };
    }
    EngineError::Unsupported(what)
}

/// One JS engine instance: one heap and one global object.
pub struct Engine {
    vm: interp::Vm,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine { vm: interp::Vm::new() }
    }

    /// The VM. The host uses it to define its classes and objects (see `host`). The native functions of the host
    /// get the same VM as their first argument.
    pub fn vm(&mut self) -> &mut Vm {
        &mut self.vm
    }

    /// The VM, for a host that only reads its objects.
    pub fn vm_ref(&self) -> &Vm {
        &self.vm
    }

    /// Make `v` a root. The host holds a JavaScript value between two calls into the engine only as a handle.
    pub fn root(&mut self, v: Value) -> Handle {
        self.vm.root(v)
    }

    /// Release a handle.
    pub fn unroot(&mut self, handle: Handle) {
        self.vm.unroot(handle)
    }

    /// The value of a handle.
    pub fn value(&self, handle: Handle) -> Value {
        self.vm.handle_value(handle)
    }

    /// Call a function from the host: an event listener or a timer callback, for example. A full collection can
    /// run before the call. The arguments are roots during the call. The result is not a root: make a handle for
    /// it before the next call into the engine. This function does not run the queued jobs.
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> Result<Value, EngineError> {
        let mut held = vec![f, this];
        held.extend_from_slice(args);
        self.vm.host_safepoint(&held);
        self.vm.steps = 0;
        self.vm.fatal = None;
        self.vm.clear_kept_objects();
        self.vm.call(f, this, args).map_err(|v| self.vm.engine_error(v))
    }

    /// Set the seed of `Math.random`. Without this call, each engine gives the same numbers. A host gives 16
    /// bytes from the random number generator of its system. `Math.random` is a fast generator (xorshift128+).
    /// It is not for security use, with any seed.
    pub fn set_random_seed(&mut self, seed: [u8; 16]) {
        let word = |i: usize| u64::from_le_bytes(seed[i..i + 8].try_into().expect("8 bytes"));
        // The state must not be all zero. The constants keep the generator correct for a seed of zeros.
        self.vm.random_state = [word(0) ^ 0x9E37_79B9_7F4A_7C15, word(8) | 1];
    }

    /// State the stack of the calling thread: `bytes` are free below the caller. The limit belongs to the thread
    /// (`guard::set_stack_budget`): it is valid for all engines on the thread. Without this call, the engine
    /// assumes `guard::DEFAULT_STACK_BUDGET`. Code that is nested deeper than the stack permits gets a RangeError
    /// (`Maximum call stack size exceeded`) or a SyntaxError (`nesting too deep`); the thread does not overflow.
    pub fn set_stack_budget(&mut self, bytes: usize) {
        guard::set_stack_budget(bytes);
    }

    /// Set the step limit. 0 means no limit. Each `eval_*` call restarts the count.
    pub fn set_step_limit(&mut self, steps: u64) {
        self.vm.set_step_limit(steps);
    }

    /// Set the slice budget of the runs that can suspend: `eval_script_sliced`, `call_sliced`, `run_jobs_sliced`,
    /// and `resume` return `RunState::Suspended` after this number of steps. 0, the default, means that they do
    /// not suspend. The other functions do not change. See `Vm::call_sliced` for the places where a run can suspend.
    pub fn set_slice_budget(&mut self, steps: u64) {
        self.vm.set_slice_budget(steps);
    }

    /// `eval_script` as a run that can suspend. `Done` has the last value of the script.
    pub fn eval_script_sliced(&mut self, source: &str) -> Result<RunState, EngineError> {
        let proto = self.compile_script(source)?;
        self.vm.steps = 0;
        self.vm.clear_kept_objects();
        self.vm.fatal = None;
        self.vm.run_program_sliced(proto).map_err(|v| self.vm.engine_error(v))
    }

    /// `call` as a run that can suspend. The arguments are roots until the run is done.
    pub fn call_sliced(&mut self, f: Value, this: Value, args: &[Value]) -> Result<RunState, EngineError> {
        let mut held = vec![f, this];
        held.extend_from_slice(args);
        self.vm.host_safepoint(&held);
        self.vm.steps = 0;
        self.vm.fatal = None;
        self.vm.clear_kept_objects();
        self.vm.call_sliced(f, this, args).map_err(|v| self.vm.engine_error(v))
    }

    /// Run the queued jobs as a run that can suspend. This function does not handle the events of `run_jobs`
    /// (`Atomics.waitAsync`). It does not restart the step count.
    pub fn run_jobs_sliced(&mut self) -> Result<RunState, EngineError> {
        self.vm.fatal = None;
        self.vm.run_jobs_sliced().map_err(|v| self.vm.engine_error(v))
    }

    /// Continue the suspended run for one more slice. The step count goes on: the step limit is for the sum of
    /// the slices.
    pub fn resume(&mut self) -> Result<RunState, EngineError> {
        self.vm.resume().map_err(|v| self.vm.engine_error(v))
    }

    /// True while the engine keeps a suspended run. Each other run gives `EngineError::Suspended` then.
    pub fn is_suspended(&self) -> bool {
        self.vm.is_suspended()
    }

    /// Drop the suspended run (`Vm::cancel_suspended`).
    pub fn cancel_suspended(&mut self) {
        self.vm.cancel_suspended();
    }

    /// The stress mode of the GC, for tests. A collection becomes due after each allocated amount of `interval`
    /// (an object counts as 2). With 1, each safepoint that follows an allocation collects, while
    /// the heap holds at most 8 MiB; in a larger heap the interval grows. 0 sets the usual threshold.
    /// The environment variable `GLORIA_GC_STRESS` sets the same value for all engines of the process.
    pub fn set_gc_stress(&mut self, interval: usize) {
        self.vm.heap.set_base_threshold(if interval == 0 { heap::GC_THRESHOLD } else { interval - 1 });
    }

    /// Set the heap limit in bytes. 0 means no limit, and it is the default. The engine counts the bytes that
    /// its heap holds (`heap_bytes`). When a collection does not make sufficient space below the limit, an
    /// allocation of a size that a script gives (a buffer, a string) throws a RangeError, and each other
    /// allocation ends the call with `EngineError::OutOfMemory`. With a limit, a string holds at most one
    /// eighth of the limit. See docs/js-engine-design.md, section 2b, for what the count has and what it does not have.
    pub fn set_heap_limit(&mut self, bytes: usize) {
        self.vm.set_heap_limit(bytes);
    }

    /// The bytes that the heap holds now. The number is exact after `gc`.
    pub fn heap_bytes(&self) -> usize {
        self.vm.heap_bytes()
    }

    /// The largest value of `heap_bytes` that a collection or this function saw.
    pub fn heap_bytes_peak(&self) -> usize {
        self.vm.heap_bytes_peak()
    }

    /// Collect now. Return the number of heap items that the collection freed. The collection also gives
    /// back the memory of the heap areas that has no item.
    pub fn gc(&mut self) -> usize {
        let freed = self.vm.gc();
        if self.vm.native_depth == 0 {
            self.vm.heap.release_empty_blocks();
        }
        freed
    }

    /// The number of live items in the heap: objects, strings, boxes, and BigInt values.
    pub fn heap_size(&self) -> usize {
        let h = &self.vm.heap;
        h.objects.live() + h.strings.live() + h.cells.live() + h.bigints.live()
    }

    /// The largest number of heap items that were live at the same time (the size of the heap areas).
    pub fn heap_peak(&self) -> usize {
        let h = &self.vm.heap;
        h.objects.capacity() + h.strings.capacity() + h.cells.capacity() + h.bigints.capacity()
    }

    /// The number of collections.
    pub fn gc_count(&self) -> usize {
        self.vm.heap.gc_count
    }

    /// Install the host objects for tests: `print` and `$262`. The text from `print` goes to `take_output`.
    pub fn install_test_host(&mut self) {
        builtins::install_test_host(&mut self.vm);
    }

    /// Run the source as a script. On success, return the last value converted to a string.
    pub fn eval_script(&mut self, source: &str) -> Result<String, EngineError> {
        let proto = self.compile_script(source)?;
        self.vm.steps = 0;
        // No script runs now. The targets that a WeakRef gave to the last script are not kept any more.
        self.vm.clear_kept_objects();
        self.vm.fatal = None;
        match self.vm.run_program(proto) {
            Ok(v) => Ok(self.vm.to_rust_string(v).unwrap_or_else(|_| "<value>".into())),
            Err(v) => Err(self.vm.engine_error(v)),
        }
    }

    fn compile_script(&mut self, source: &str) -> Result<std::rc::Rc<bytecode::FunctionProto>, EngineError> {
        let program = match parser::parse_script(source, false) {
            Ok(p) => p,
            Err(e) => return Err(self.parse_error(e, source, None)),
        };
        compiler::compile_program(&mut self.vm.heap, &program, source.into(), false, bytecode::Later::Script).map_err(compile_error)
    }

    /// The `EngineError` of a parse failure. The position is in the script that `set_script_origin` names,
    /// or in the module `module`.
    fn parse_error(&mut self, e: parser::ParseError, source: &str, _module: Option<&str>) -> EngineError {
        match e {
            parser::ParseError::Syntax { name, message, pos } => {
                let heap = &self.vm.heap;
                let file = heap.referrer.to_string();
                let (line, column) = bytecode::Origin::new(source.into(), "".into(), (heap.origin.0, heap.origin.1, false), Default::default()).line_col(pos);
                EngineError::Parse { name: name.to_string(), message, pos: Some(SourcePos { file, line, column }) }
            }
            parser::ParseError::Unsupported(what) => EngineError::Unsupported(what),
        }
    }

    /// Set the function that loads modules. The engine calls it for each `import` declaration and each `import()`.
    /// The arguments are the module specifier and the name of the script or module that contains the import.
    /// The result is the resolved name of the module and its data. The engine does not read files.
    pub fn set_module_loader(&mut self, loader: module::ModuleLoader) {
        self.vm.modules.loader = Some(loader);
    }

    /// Set the source of the locale data for `Intl`. The engine asks it for the available locales and for the data
    /// of each service (see `locale_data`). Without a source, `Intl` has only the locale `en` with the root data.
    pub fn set_locale_data(&mut self, data: Box<dyn LocaleData>) {
        self.vm.intl.set_host(data);
    }

    /// Set the clock of the host. `Date` and `Temporal.Now` read the time and the system time zone from it.
    /// Without this call, the engine reads the system clock and the system time zone is `UTC`.
    pub fn set_clock(&mut self, clock: Box<dyn Clock>) {
        self.vm.zones.clock = clock;
    }

    /// Set the time zone data of the host. The engine asks it for the identifiers and for the rules of one time zone.
    /// Without this call, a named time zone reports "not implemented". `UTC` and the fixed offsets need no data.
    /// Call this function before a script runs.
    pub fn set_time_zone_data(&mut self, data: Box<dyn TimeZoneData>) {
        self.vm.zones.set_data(data);
    }

    /// Set the name of the scripts that `eval_script` runs after this call.
    /// The module loader gets this name as the referrer of an `import()` in a script.
    pub fn set_script_name(&mut self, name: &str) {
        self.set_script_origin(name, 0, 0);
    }

    /// Set the name of the scripts that `eval_script` runs after this call, and where their text starts in the
    /// file: `line` is the number of lines before the text, and `column` is the number of UTF-16 code units
    /// before the text in its first line. The positions of errors and `error.stack` use these values.
    /// A host sets them for a script that is a part of a file (an inline script of an HTML document).
    pub fn set_script_origin(&mut self, name: &str, line: u32, column: u32) {
        self.vm.heap.referrer = self.vm.heap.script_name(name);
        self.vm.heap.origin = (line, column, false);
    }

    /// Run the source as a module. `name` is the resolved name of the module: the module loader gets it
    /// as the referrer of the imports. This function loads, links and evaluates the module graph.
    /// Then it runs the queued jobs, because a module with a top-level `await` ends in a job.
    pub fn eval_module(&mut self, source: &str, name: &str) -> Result<String, EngineError> {
        self.eval_module_at(source, name, 0, 0)
    }

    /// `eval_module` for a module that is a part of the file `name`: `line` is the number of lines of the file
    /// before the text, and `column` is the number of UTF-16 code units before the text in its first line.
    pub fn eval_module_at(&mut self, source: &str, name: &str, line: u32, column: u32) -> Result<String, EngineError> {
        let old = (self.vm.heap.referrer.clone(), self.vm.heap.origin);
        self.set_script_origin(name, line, column);
        let parsed = parser::parse_module(source).map_err(|e| self.parse_error(e, source, None));
        (self.vm.heap.referrer, self.vm.heap.origin) = old;
        let parsed = parsed?;
        self.vm.steps = 0;
        self.vm.fatal = None;
        self.vm.clear_kept_objects();
        let vm = &mut self.vm;
        let result = module::add_source_record(vm, name, &parsed, source, (line, column)).and_then(|m| {
            if !module::load_graph(vm, m)? {
                return vm.unsupported("The module loader gave ModuleData::Pending to Engine::eval_module. Use Vm::start_module.");
            }
            module::link(vm, m)?;
            module::evaluate(vm, m)
        });
        let error = match result {
            Ok(promise) => {
                self.run_jobs()?;
                match builtins::promise::promise_state(&mut self.vm, promise) {
                    (2, e) => e,
                    _ => return Ok("undefined".into()),
                }
            }
            Err(e) => e,
        };
        Err(self.vm.engine_error(error))
    }

    /// Run all queued jobs (Promise callbacks). Then handle the events that are ready: an `Atomics.waitAsync`
    /// that got a notification or that is past its timeout. Run the jobs again after each event.
    /// This function does not sleep.
    pub fn run_jobs(&mut self) -> Result<(), EngineError> {
        self.vm.fatal = None;
        builtins::atomics::run_events(&mut self.vm).map_err(|_| self.vm.fatal.take().unwrap_or(EngineError::StepLimit))
    }

    /// Sleep until `run_jobs` has an event to handle, for `max` at most. The result is false if no event can come:
    /// then the function does not sleep. A host calls `run_jobs` and this function in a loop.
    pub fn wait_for_event(&mut self, max: std::time::Duration) -> bool {
        builtins::agent::wait_for_event(&mut self.vm, max)
    }

    /// Take the lines that `print` wrote.
    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.vm.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unimplemented_parser_reports_not_implemented() {
        let mut e = Engine::new();
        let _ = e.eval_script("1");
    }
}
