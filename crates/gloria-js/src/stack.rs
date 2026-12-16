//! The call stack of an error, and the position of an error in the source text.
//!
//! An Error object records the active calls when the engine makes it (`ErrorData`): for each call, the function
//! and the index of an instruction. The record is cheap. The text of the stack, the lines, and the columns are
//! made only when a script reads `error.stack` or when the host asks for a report.

use std::rc::Rc;

use crate::bytecode::{ErrorData, Origin, TraceFrame};
use crate::heap::{Atom, ObjectKind, PropKey};
use crate::interp::Vm;
use crate::value::Value;
use crate::SourcePos;

/// The largest number of calls in the stack of an error.
pub const STACK_LIMIT: usize = 10;

/// What the host shows for a value that no code caught.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ErrorReport {
    /// The name of the constructor of the thrown object. `None` when the value is not an object.
    pub name: Option<String>,
    pub message: String,
    /// The innermost position in a script of the host. `None` when the engine does not know it.
    pub pos: Option<SourcePos>,
    /// The text of `error.stack`: the first line is the name and the message, then one line for each call.
    pub stack: Option<String>,
}

/// Where a value left the script without a handler: the call, the value, and the number of active calls.
pub(crate) type ThrowSite = (TraceFrame, Value, usize);

impl Vm {
    /// The calls that are active now, for a new Error object.
    pub fn capture_stack(&self) -> Option<Box<ErrorData>> {
        if self.frames.is_empty() {
            return None;
        }
        let frames = self.frames.iter().rev().take(STACK_LIMIT).map(|f| TraceFrame { proto: f.proto.clone(), pc: f.pc as u32 }).collect();
        Some(Box::new(ErrorData { frames, site: None }))
    }

    /// Record that the SyntaxError `error` is at a position of the script `file`.
    pub(crate) fn set_error_site(&mut self, error: Value, file: Rc<str>, line: u32, column: u32) {
        let Some(o) = error.as_obj() else { return };
        if let ObjectKind::Error(data) = &mut self.heap.obj_mut(o).kind {
            data.get_or_insert_with(Default::default).site = Some((file, line, column));
        }
    }

    /// Make the SyntaxError of a parse failure at the byte `pos` of `source`. `site` is the name of the script
    /// and where it is in its file. Without it (the text of an `eval`), the error has only the stack of the caller.
    pub(crate) fn syntax_error_at(&mut self, message: &str, source: &str, pos: u32, site: Option<(Rc<str>, u32, u32)>) -> Value {
        let e = self.make_error(crate::interp::ErrorType::Syntax, message);
        if let Some((file, line, column)) = site {
            let (line, column) = Origin::new(source.into(), "".into(), (line, column, false), Default::default()).line_col(pos);
            self.set_error_site(e, file, line, column);
        }
        e
    }

    fn frame_pos(&self, f: &TraceFrame) -> (String, u32, u32) {
        let (line, column) = f.proto.line_col(f.pc.saturating_sub(1));
        (f.proto.origin.referrer.to_string(), line, column)
    }

    /// A call in a script that has a name and that is not the text of an `eval`.
    fn in_script(&self, f: &TraceFrame) -> bool {
        !f.proto.origin.is_eval && !f.proto.origin.referrer.is_empty()
    }

    /// The lines of the calls, each with four spaces and `at` before it, in the format of V8.
    fn stack_lines(&self, data: &ErrorData, out: &mut String) {
        if let Some((file, line, column)) = &data.site {
            out.push_str(&format!("\n    at {file}:{line}:{column}"));
        }
        for f in data.frames.iter() {
            let name = self.heap.atom_to_rust(f.proto.name);
            let (file, line, column) = self.frame_pos(f);
            let place = if f.proto.origin.is_eval {
                format!("eval at {}, <anonymous>:{line}:{column}", if file.is_empty() { "<anonymous>" } else { &file })
            } else if file.is_empty() {
                // Code of the engine or of the host that has no file.
                "<anonymous>".to_string()
            } else {
                format!("{file}:{line}:{column}")
            };
            if name.is_empty() {
                out.push_str(&format!("\n    at {place}"));
            } else {
                out.push_str(&format!("\n    at {name} ({place})"));
            }
        }
    }

    fn error_data(&self, v: Value) -> Option<&ErrorData> {
        match &self.heap.obj(v.as_obj()?).kind {
            ObjectKind::Error(data) => data.as_deref(),
            _ => None,
        }
    }

    /// The text of the stack of an Error object: `Name: message`, then one line for each call.
    /// The result is `None` if `v` is not an Error object.
    pub fn error_stack(&mut self, v: Value) -> Option<String> {
        let o = v.as_obj()?;
        if !matches!(self.heap.obj(o).kind, ObjectKind::Error(_)) {
            return None;
        }
        let mut out = self.stack_header(v);
        if let Some(data) = self.error_data(v) {
            let mut lines = String::new();
            self.stack_lines(data, &mut lines);
            out.push_str(&lines);
        }
        Some(out)
    }

    /// The first line of a stack: the name and the message of the object `v`, as `Error.prototype.toString` gives them.
    pub(crate) fn stack_header(&mut self, v: Value) -> String {
        let Some(o) = v.as_obj() else { return String::new() };
        let saved = self.step_limit;
        self.set_step_limit(0);
        let part = |vm: &mut Vm, key: Atom, default: &str| match vm.get(o, PropKey::Atom(key), v) {
            Ok(x) if !x.is_undefined() => vm.to_rust_string(x).unwrap_or_default(),
            _ => default.to_string(),
        };
        let name = part(self, self.names.name, "Error");
        let message = part(self, self.names.message, "");
        self.set_step_limit(saved);
        match (name.is_empty(), message.is_empty()) {
            (true, _) => message,
            (_, true) => name,
            _ => format!("{name}: {message}"),
        }
    }

    /// The position of the code that made or threw `v`: the innermost call in a script that has a name
    /// and that is not the text of an `eval`.
    pub fn error_pos(&self, v: Value) -> Option<SourcePos> {
        let from = |f: &TraceFrame| {
            let (file, line, column) = self.frame_pos(f);
            SourcePos { file, line, column }
        };
        if let Some(data) = self.error_data(v) {
            if let Some((file, line, column)) = &data.site {
                return Some(SourcePos { file: file.to_string(), line: *line, column: *column });
            }
            return data.frames.iter().find(|f| self.in_script(f)).map(from);
        }
        match &self.throw_site {
            Some((f, value, _)) if *value == v && self.in_script(f) => Some(from(f)),
            _ => None,
        }
    }

    /// What the host shows for the thrown value `v`.
    pub fn error_report(&mut self, v: Value) -> ErrorReport {
        let pos = self.error_pos(v);
        let stack = self.error_stack(v);
        let (name, message) = self.error_info(v);
        ErrorReport { name, message, pos, stack }
    }

    /// The `EngineError` for the thrown value `v`: the error that a script cannot catch, if there is one,
    /// or the report of the value.
    pub fn engine_error(&mut self, v: Value) -> crate::EngineError {
        if let Some(f) = self.fatal.take() {
            return f;
        }
        let ErrorReport { name, message, pos, stack } = self.error_report(v);
        crate::EngineError::Thrown { name, message, pos, stack }
    }

    /// The position of the innermost active call in a script that has a name.
    pub fn current_pos(&self) -> Option<SourcePos> {
        let data = self.capture_stack()?;
        let f = data.frames.iter().find(|f| self.in_script(f))?;
        let (file, line, column) = self.frame_pos(f);
        Some(SourcePos { file, line, column })
    }

    /// The lines of the active calls, in the format of `error.stack` without the first line.
    pub fn current_stack(&self) -> String {
        let mut out = String::new();
        if let Some(data) = self.capture_stack() {
            self.stack_lines(&data, &mut out);
        }
        out
    }
}
