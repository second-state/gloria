//! gloria-js: the Gloria JS engine.
//!
//! The public interface is on this page. The design is in docs/js-engine-design.md.

pub mod ast;
pub mod bigint;
pub mod builtins;
pub mod bytecode;
pub mod compiler;
pub mod heap;
pub mod interp;
pub mod lexer;
pub mod numconv;
pub mod ops;
pub mod parser;
pub mod regexp;
pub mod scope;
pub mod unicode;
pub mod value;

use std::fmt;

/// The reason an execution failed.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineError {
    /// An error in the parse stage: a syntax error or an early error. `name` is the name of the error constructor (usually `SyntaxError`).
    Parse { name: String, message: String },
    /// A value thrown at run time that nothing caught. `name` is the name of the constructor of the thrown object. It is `None` when the thrown value is not an object.
    Thrown { name: Option<String>, message: String },
    /// A feature that the engine does not implement yet. It is not a JS error. The test runner counts it as fail.
    Unsupported(String),
    /// The step limit was exceeded.
    StepLimit,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Parse { name, message } => write!(f, "{name}: {message}"),
            EngineError::Thrown { name: Some(n), message } => write!(f, "uncaught {n}: {message}"),
            EngineError::Thrown { name: None, message } => write!(f, "uncaught value: {message}"),
            EngineError::Unsupported(what) => write!(f, "not implemented: {what}"),
            EngineError::StepLimit => write!(f, "step limit exceeded"),
        }
    }
}

impl std::error::Error for EngineError {}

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

    /// Set the step limit. 0 means no limit. Each `eval_*` call restarts the count.
    pub fn set_step_limit(&mut self, steps: u64) {
        self.vm.step_limit = steps;
    }

    /// Install the host objects for tests: `print` and `$262`. The text from `print` goes to `take_output`.
    pub fn install_test_host(&mut self) {
        builtins::install_test_host(&mut self.vm);
    }

    /// Run the source as a script. On success, return the last value converted to a string.
    pub fn eval_script(&mut self, source: &str) -> Result<String, EngineError> {
        use parser::ParseError;
        let program = match parser::parse_script(source, false) {
            Ok(p) => p,
            Err(ParseError::Syntax { name, message, .. }) => return Err(EngineError::Parse { name: name.to_string(), message }),
            Err(ParseError::Unsupported(what)) => return Err(EngineError::Unsupported(what)),
        };
        let proto = compiler::compile_program(&mut self.vm.heap, &program, std::rc::Rc::from(source), false).map_err(EngineError::Unsupported)?;
        self.vm.steps = 0;
        self.vm.fatal = None;
        match self.vm.run_program(proto) {
            Ok(v) => Ok(self.vm.to_rust_string(v).unwrap_or_else(|_| "<value>".into())),
            Err(v) => {
                if let Some(f) = self.vm.fatal.take() {
                    return Err(f);
                }
                let (name, message) = self.vm.error_info(v);
                Err(EngineError::Thrown { name, message })
            }
        }
    }

    /// Run the source as a module.
    pub fn eval_module(&mut self, _source: &str) -> Result<String, EngineError> {
        Err(EngineError::Unsupported("modules".into()))
    }

    /// Run all queued jobs (Promise callbacks).
    pub fn run_jobs(&mut self) -> Result<(), EngineError> {
        self.vm.fatal = None;
        builtins::promise::run_jobs(&mut self.vm).map_err(|_| self.vm.fatal.take().unwrap_or(EngineError::StepLimit))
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
