//! Run one test and decide whether it passes. The rules are in INTERPRETING.md of Test262.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

use gloria_js::{Engine, EngineError};

use crate::metadata::{Metadata, Negative};

/// The longest time that an async test sleeps for events (timers, and notifications from agents).
const ASYNC_TIME_LIMIT: Duration = Duration::from_secs(60);

/// The engine interface that the test runner uses. Unit tests implement it with a fake host.
pub trait Host {
    fn eval_script(&mut self, source: &str) -> Result<String, EngineError>;
    /// `name` is the path of the module. The module loader resolves the imports against it.
    fn eval_module(&mut self, source: &str, name: &str) -> Result<String, EngineError>;
    /// Set the path of the scripts that follow. The module loader resolves `import()` in a script against it.
    fn set_script_name(&mut self, name: &str);
    fn run_jobs(&mut self) -> Result<(), EngineError>;
    /// Sleep until `run_jobs` has more work, for `max` at most. The result is false if no more work can come.
    fn wait_for_event(&mut self, max: Duration) -> bool;
    fn take_output(&mut self) -> Vec<String>;
}

impl Host for Engine {
    fn eval_script(&mut self, source: &str) -> Result<String, EngineError> {
        Engine::eval_script(self, source)
    }
    fn eval_module(&mut self, source: &str, name: &str) -> Result<String, EngineError> {
        Engine::eval_module(self, source, name)
    }
    fn set_script_name(&mut self, name: &str) {
        Engine::set_script_name(self, name)
    }
    fn run_jobs(&mut self) -> Result<(), EngineError> {
        Engine::run_jobs(self)
    }
    fn wait_for_event(&mut self, max: Duration) -> bool {
        Engine::wait_for_event(self, max)
    }
    fn take_output(&mut self) -> Vec<String> {
        Engine::take_output(self)
    }
}

/// An engine whose scripts and promise jobs run in slices (the option `--slice`). The host continues a suspended
/// run at once. Thus a test gives the same result as without slices, if the engine suspends and continues correctly.
pub struct Sliced(pub Engine);

/// The number of times that a run of a `Sliced` host suspended, in all threads.
pub static SUSPENSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Sliced {
    fn finish(&mut self, mut state: Result<gloria_js::RunState, EngineError>) -> Result<gloria_js::Value, EngineError> {
        loop {
            match state? {
                gloria_js::RunState::Done(v) => return Ok(v),
                gloria_js::RunState::Suspended => {
                    SUSPENSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    state = self.0.resume();
                }
            }
        }
    }
}

impl Host for Sliced {
    fn eval_script(&mut self, source: &str) -> Result<String, EngineError> {
        let state = self.0.eval_script_sliced(source);
        let v = self.finish(state)?;
        Ok(self.0.vm().to_rust_string(v).unwrap_or_else(|_| "<value>".into()))
    }
    fn eval_module(&mut self, source: &str, name: &str) -> Result<String, EngineError> {
        // The evaluation of a module is native code: it does not suspend. Its jobs run in `Engine::eval_module`.
        Engine::eval_module(&mut self.0, source, name)
    }
    fn set_script_name(&mut self, name: &str) {
        Engine::set_script_name(&mut self.0, name)
    }
    fn run_jobs(&mut self) -> Result<(), EngineError> {
        let state = self.0.run_jobs_sliced();
        self.finish(state)?;
        // The events of `Atomics.waitAsync` and the timers of the test host, and the jobs that they queue.
        Engine::run_jobs(&mut self.0)
    }
    fn wait_for_event(&mut self, max: Duration) -> bool {
        Engine::wait_for_event(&mut self.0, max)
    }
    fn take_output(&mut self) -> Vec<String> {
        Engine::take_output(&mut self.0)
    }
}

/// The categories of failure reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Parse,
    Thrown,
    Unsupported,
    StepLimit,
    OutOfMemory,
    Panic,
    NegativeNoError,
    NegativeWrongError,
    Harness,
    AsyncNotComplete,
    AsyncFailure,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Parse => "parse error",
            Kind::Thrown => "runtime error",
            Kind::Unsupported => "not implemented",
            Kind::StepLimit => "step limit exceeded",
            Kind::OutOfMemory => "heap limit exceeded",
            Kind::Panic => "panic",
            Kind::NegativeNoError => "negative test did not throw",
            Kind::NegativeWrongError => "negative test threw the wrong error",
            Kind::Harness => "harness error",
            Kind::AsyncNotComplete => "async test did not report completion",
            Kind::AsyncFailure => "async test reported failure",
        }
    }
}

/// The reason that a test fails.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub kind: Kind,
    pub detail: String,
}

impl Fail {
    fn new(kind: Kind, detail: impl Into<String>) -> Fail {
        Fail { kind, detail: detail.into() }
    }

    /// A one-line reason for the report. It has no tabs and no line breaks.
    pub fn brief(&self) -> String {
        let text = format!("{}: {}", self.kind.label(), self.detail);
        let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
        text.trim_end_matches([':', ' ']).to_string()
    }
}

/// The category that matches an engine error.
fn from_error(error: &EngineError) -> Fail {
    let kind = match error {
        EngineError::Parse { .. } => Kind::Parse,
        EngineError::Thrown { .. } => Kind::Thrown,
        EngineError::Unsupported(_) => Kind::Unsupported,
        EngineError::StepLimit => Kind::StepLimit,
        EngineError::OutOfMemory => Kind::OutOfMemory,
        EngineError::Suspended => Kind::Harness,
    };
    Fail::new(kind, error.to_string())
}

/// Judge a negative test: both the phase and the name of the error must match.
fn judge_negative(negative: &Negative, result: Result<String, EngineError>) -> Result<(), Fail> {
    let want = format!("expected {} in the {} phase", negative.type_name, negative.phase);
    let error = match result {
        Ok(_) => return Err(Fail::new(Kind::NegativeNoError, want)),
        Err(error) => error,
    };
    let matched = match &error {
        EngineError::Parse { name, .. } => negative.phase == "parse" && *name == negative.type_name,
        EngineError::Thrown { name, .. } => {
            matches!(negative.phase.as_str(), "runtime" | "resolution")
                && name.as_deref() == Some(negative.type_name.as_str())
        }
        // "Not implemented" and the step limit are not JS errors. Keep the original category.
        EngineError::Unsupported(_) | EngineError::StepLimit | EngineError::OutOfMemory | EngineError::Suspended => return Err(from_error(&error)),
    };
    if matched {
        Ok(())
    } else {
        Err(Fail::new(Kind::NegativeWrongError, format!("{want}, got {error}")))
    }
}

/// Run the test once in one mode.
fn run_mode<H: Host>(
    new_host: &impl Fn() -> H,
    harness: &HashMap<String, String>,
    meta: &Metadata,
    source: &str,
    name: &str,
    strict: bool,
) -> Result<(), Fail> {
    let mut host = new_host();
    let is_async = meta.has_flag("async");

    let mut files: Vec<&str> = Vec::new();
    if !meta.has_flag("raw") {
        files.extend(["assert.js", "sta.js"]);
    }
    if is_async {
        files.push("doneprintHandle.js");
    }
    files.extend(meta.includes.iter().map(String::as_str));
    for name in files {
        let Some(text) = harness.get(name) else {
            return Err(Fail::new(Kind::Harness, format!("cannot find {name}")));
        };
        if let Err(error) = host.eval_script(text) {
            // Keep the original category for "not implemented" and the step limit. This shows what the engine lacks.
            let mut fail = from_error(&error);
            if matches!(fail.kind, Kind::Parse | Kind::Thrown) {
                fail.kind = Kind::Harness;
            }
            fail.detail = format!("{name}: {}", fail.detail);
            return Err(fail);
        }
    }

    let strict_source;
    let text = if strict {
        strict_source = format!("\"use strict\";\n{source}");
        &strict_source
    } else {
        source
    };
    host.set_script_name(name);
    let result = if meta.has_flag("module") { host.eval_module(text, name) } else { host.eval_script(text) };

    if let Some(negative) = &meta.negative {
        return judge_negative(negative, result);
    }
    result.map_err(|e| from_error(&e))?;
    if is_async {
        // A test with agents or timers ends later than its promise jobs. Thus sleep until the test reports its result.
        let start = Instant::now();
        let mut output = Vec::new();
        loop {
            host.run_jobs().map_err(|e| from_error(&e))?;
            output.extend(host.take_output());
            let left = ASYNC_TIME_LIMIT.saturating_sub(start.elapsed());
            if output.iter().any(|l| l.starts_with("Test262:Async")) || left.is_zero() || !host.wait_for_event(left) {
                break;
            }
        }
        if let Some(line) = output.iter().find(|l| l.starts_with("Test262:AsyncTestFailure")) {
            return Err(Fail::new(Kind::AsyncFailure, line.clone()));
        }
        if !output.iter().any(|l| l == "Test262:AsyncTestComplete") {
            return Err(Fail::new(Kind::AsyncNotComplete, ""));
        }
    }
    Ok(())
}

/// The text that a panic carries.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        String::new()
    }
}

/// Run one test. The test passes only if all modes pass.
///
/// `new_host` gives a new host each time: each mode uses a new engine.
/// `harness` holds the files of the harness directory. The key is the file name.
/// `name` is the path of the test file. The module loader of the host resolves imports against it.
pub fn run_test<H: Host>(
    new_host: &impl Fn() -> H,
    harness: &HashMap<String, String>,
    meta: &Metadata,
    source: &str,
    name: &str,
) -> Result<(), Fail> {
    let only_sloppy = meta.has_flag("noStrict") || meta.has_flag("raw") || meta.has_flag("module");
    let modes: &[bool] = if only_sloppy {
        &[false]
    } else if meta.has_flag("onlyStrict") {
        &[true]
    } else {
        &[false, true]
    };
    for &strict in modes {
        let result = catch_unwind(AssertUnwindSafe(|| run_mode(new_host, harness, meta, source, name, strict)))
            .unwrap_or_else(|payload| Err(Fail::new(Kind::Panic, panic_message(payload.as_ref()))));
        if let Err(mut fail) = result {
            if modes.len() == 2 {
                let mode = if strict { "strict" } else { "sloppy" };
                fail.detail = format!("[{mode}] {}", fail.detail);
            }
            return Err(fail);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::parse;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A fake host. It records the source it receives and returns results by rule.
    struct Fake {
        log: Rc<RefCell<Vec<String>>>,
        /// Return this error when the source contains this text.
        errors: Vec<(&'static str, EngineError)>,
        output: Vec<String>,
        /// The lines that `run_jobs` writes.
        jobs_output: Vec<String>,
    }

    impl Fake {
        fn eval(&mut self, source: &str) -> Result<String, EngineError> {
            self.log.borrow_mut().push(source.to_string());
            if source.contains("PANIC") {
                panic!("engine broke");
            }
            for (needle, error) in &self.errors {
                if source.contains(needle) {
                    return Err(error.clone());
                }
            }
            Ok(String::new())
        }
    }

    impl Host for Fake {
        fn eval_script(&mut self, source: &str) -> Result<String, EngineError> {
            self.eval(source)
        }
        fn eval_module(&mut self, source: &str, _name: &str) -> Result<String, EngineError> {
            self.eval(&format!("MODULE:{source}"))
        }
        fn set_script_name(&mut self, _name: &str) {}
        fn run_jobs(&mut self) -> Result<(), EngineError> {
            self.output.append(&mut self.jobs_output);
            Ok(())
        }
        fn wait_for_event(&mut self, _max: Duration) -> bool {
            false
        }
        fn take_output(&mut self) -> Vec<String> {
            std::mem::take(&mut self.output)
        }
    }

    fn harness() -> HashMap<String, String> {
        ["assert.js", "sta.js", "doneprintHandle.js", "inc.js"]
            .iter()
            .map(|n| (n.to_string(), format!("H:{n}")))
            .collect()
    }

    /// Run one test. Return the result and the sources that the host received.
    fn run(source: &str, errors: Vec<(&'static str, EngineError)>, jobs: &[&str]) -> (Result<(), Fail>, Vec<String>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let new_host = || Fake {
            log: log.clone(),
            errors: errors.clone(),
            output: Vec::new(),
            jobs_output: jobs.iter().map(|s| s.to_string()).collect(),
        };
        let result = run_test(&new_host, &harness(), &parse(source), source, "test.js");
        let log = log.borrow().clone();
        (result, log)
    }

    fn thrown(name: &str) -> EngineError {
        EngineError::Thrown { name: Some(name.into()), message: "m".into(), pos: None, stack: None }
    }

    fn parse_error(name: &str) -> EngineError {
        EngineError::Parse { name: name.into(), message: "m".into(), pos: None }
    }

    fn kind(result: Result<(), Fail>) -> Kind {
        result.unwrap_err().kind
    }

    #[test]
    fn runs_twice_by_default() {
        let (result, log) = run("/*---\nincludes: [inc.js]\n---*/\nT", vec![], &[]);
        assert_eq!(result, Ok(()));
        assert_eq!(log.len(), 8);
        assert_eq!(&log[..3], ["H:assert.js", "H:sta.js", "H:inc.js"]);
        assert!(log[3].starts_with("/*---"));
        assert_eq!(&log[4..7], ["H:assert.js", "H:sta.js", "H:inc.js"]);
        assert!(log[7].starts_with("\"use strict\";\n/*---"));
    }

    #[test]
    fn strict_mode_flags() {
        let (_, log) = run("/*---\nflags: [onlyStrict]\n---*/", vec![], &[]);
        assert_eq!(log.len(), 3);
        assert!(log[2].starts_with("\"use strict\";\n"));
        let (_, log) = run("/*---\nflags: [noStrict]\n---*/", vec![], &[]);
        assert_eq!(log.len(), 3);
        assert!(log[2].starts_with("/*---"));
    }

    #[test]
    fn raw_adds_no_harness() {
        let (result, log) = run("/*---\nflags: [raw]\n---*/", vec![], &[]);
        assert_eq!(result, Ok(()));
        assert_eq!(log, ["/*---\nflags: [raw]\n---*/"]);
    }

    #[test]
    fn module_runs_once() {
        let (_, log) = run("/*---\nflags: [module]\n---*/", vec![], &[]);
        assert_eq!(log.len(), 3);
        assert!(log[2].starts_with("MODULE:/*---"));
    }

    #[test]
    fn one_failing_mode_fails_the_test() {
        let (result, _) = run("T", vec![("use strict", thrown("TypeError"))], &[]);
        let fail = result.unwrap_err();
        assert_eq!(fail.kind, Kind::Thrown);
        assert!(fail.detail.starts_with("[strict]"));
    }

    #[test]
    fn error_categories() {
        assert_eq!(kind(run("T", vec![("T", parse_error("SyntaxError"))], &[]).0), Kind::Parse);
        assert_eq!(kind(run("T", vec![("T", EngineError::Unsupported("x".into()))], &[]).0), Kind::Unsupported);
        assert_eq!(kind(run("T", vec![("T", EngineError::StepLimit)], &[]).0), Kind::StepLimit);
        assert_eq!(kind(run("PANIC", vec![], &[]).0), Kind::Panic);
    }

    #[test]
    fn harness_error_fails() {
        let (result, log) = run("T", vec![("H:sta.js", thrown("Error"))], &[]);
        assert_eq!(kind(result), Kind::Harness);
        assert_eq!(log.len(), 2);
        let (result, _) = run("T", vec![("H:assert.js", EngineError::Unsupported("x".into()))], &[]);
        assert_eq!(kind(result), Kind::Unsupported);
        let (result, _) = run("/*---\nincludes: [none.js]\n---*/", vec![], &[]);
        assert_eq!(kind(result), Kind::Harness);
    }

    const NEG_PARSE: &str = "/*---\nnegative:\n  phase: parse\n  type: SyntaxError\n---*/\nNEG";
    const NEG_RUNTIME: &str = "/*---\nnegative:\n  phase: runtime\n  type: TypeError\n---*/\nNEG";

    #[test]
    fn negative_test_needs_matching_error() {
        assert_eq!(run(NEG_PARSE, vec![("NEG", parse_error("SyntaxError"))], &[]).0, Ok(()));
        assert_eq!(run(NEG_RUNTIME, vec![("NEG", thrown("TypeError"))], &[]).0, Ok(()));
        let resolution = "/*---\nnegative:\n  phase: resolution\n  type: ReferenceError\nflags: [module]\n---*/\nNEG";
        assert_eq!(run(resolution, vec![("NEG", thrown("ReferenceError"))], &[]).0, Ok(()));
    }

    #[test]
    fn negative_test_failures() {
        assert_eq!(kind(run(NEG_PARSE, vec![], &[]).0), Kind::NegativeNoError);
        // Wrong name.
        assert_eq!(kind(run(NEG_PARSE, vec![("NEG", parse_error("ReferenceError"))], &[]).0), Kind::NegativeWrongError);
        // Wrong phase.
        assert_eq!(kind(run(NEG_PARSE, vec![("NEG", thrown("SyntaxError"))], &[]).0), Kind::NegativeWrongError);
        assert_eq!(kind(run(NEG_RUNTIME, vec![("NEG", parse_error("TypeError"))], &[]).0), Kind::NegativeWrongError);
        // The thrown value is not an object.
        let no_name = EngineError::Thrown { name: None, message: "1".into(), pos: None, stack: None };
        assert_eq!(kind(run(NEG_RUNTIME, vec![("NEG", no_name)], &[]).0), Kind::NegativeWrongError);
        // "Not implemented" must not make a negative test pass by accident.
        assert_eq!(kind(run(NEG_PARSE, vec![("NEG", EngineError::Unsupported("x".into()))], &[]).0), Kind::Unsupported);
        assert_eq!(kind(run(NEG_RUNTIME, vec![("NEG", EngineError::StepLimit)], &[]).0), Kind::StepLimit);
    }

    const ASYNC: &str = "/*---\nflags: [async]\n---*/";

    #[test]
    fn async_tests() {
        let (result, log) = run(ASYNC, vec![], &["Test262:AsyncTestComplete"]);
        assert_eq!(result, Ok(()));
        assert_eq!(&log[..3], ["H:assert.js", "H:sta.js", "H:doneprintHandle.js"]);
        assert_eq!(kind(run(ASYNC, vec![], &[]).0), Kind::AsyncNotComplete);
        assert_eq!(kind(run(ASYNC, vec![], &["Test262:AsyncTestFailure:Error: x"]).0), Kind::AsyncFailure);
        let both = ["Test262:AsyncTestComplete", "Test262:AsyncTestFailure:x"];
        assert_eq!(kind(run(ASYNC, vec![], &both).0), Kind::AsyncFailure);
    }

    #[test]
    fn reason_is_one_line() {
        let fail = Fail::new(Kind::Thrown, "a\tb\nc");
        assert_eq!(fail.brief(), "runtime error: a b c");
        assert_eq!(Fail::new(Kind::AsyncNotComplete, "").brief(), "async test did not report completion");
    }
}
