//! Built-in library. Each built-in function is a Rust function: `fn(&mut Vm, this, args) -> JsResult<Value>`.

pub(crate) mod agent;
mod array;
pub(crate) mod bigint;
pub(crate) mod arraybuffer;
pub(crate) mod atomics;
pub(crate) mod collections;
mod dataview;
mod date;
mod date_parse;
pub(crate) mod decorators;
pub(crate) mod disposable;
pub mod intl;
pub(crate) mod iterator;
pub(crate) mod json;
mod legacy;
pub(crate) mod module_source;
mod number;
pub mod promise;
pub(crate) mod proxy;
pub(crate) mod regexp;
mod shadowrealm;
pub(crate) mod shared;
mod string;
pub(crate) mod temporal;
pub(crate) mod typedarray;
pub(crate) mod uint8array;
mod uri;
pub(crate) mod webassembly;

use std::rc::Rc;

use crate::heap::*;
use crate::host::CodeMaker;
use crate::interp::{ErrorType, JsResult, Realm, Vm};
use crate::ops::{Prop, PropDesc};
use crate::value::*;

pub use array::array_iter_step;

pub(crate) fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).copied().unwrap_or(Value::UNDEFINED)
}

/// Create the basic objects: the prototypes, the global object, and the common symbols. `install` adds the functions and other items later.
/// A second realm gets the well-known symbols of `shared`: all realms have the same symbols.
pub fn bootstrap(heap: &mut Heap, shared: Option<&Realm>) -> Realm {
    let object_proto = heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    let op = Value::obj(object_proto);
    fn noop(_: &mut Vm, _: Value, _: &[Value]) -> JsResult<Value> {
        Ok(Value::UNDEFINED)
    }
    let function_proto = heap.alloc_object(op, ObjectKind::Native { func: noop, ctor: false });
    let array_proto = heap.alloc_object(op, ObjectKind::Array(ArrayData { elems: Vec::new(), length: 0, length_writable: true }));
    let empty = heap.atom("");
    let empty_str = heap.atom_value(empty).as_str().unwrap();
    let string_proto = heap.alloc_object(op, ObjectKind::String(empty_str));
    let number_proto = heap.alloc_object(op, ObjectKind::Number(0.0));
    let boolean_proto = heap.alloc_object(op, ObjectKind::Boolean(false));
    let symbol_proto = heap.alloc_object(op, ObjectKind::Ordinary);
    let error_proto = heap.alloc_object(op, ObjectKind::Ordinary);
    let mut error_protos = vec![error_proto];
    for _ in 1..7 {
        error_protos.push(heap.alloc_object(Value::obj(error_proto), ObjectKind::Ordinary));
    }
    let iterator_proto = heap.alloc_object(op, ObjectKind::Ordinary);
    let array_iter_proto = heap.alloc_object(Value::obj(iterator_proto), ObjectKind::Ordinary);
    let string_iter_proto = heap.alloc_object(Value::obj(iterator_proto), ObjectKind::Ordinary);
    let generator_proto = heap.alloc_object(Value::obj(iterator_proto), ObjectKind::Ordinary);
    let generator_function_proto = heap.alloc_object(Value::obj(function_proto), ObjectKind::Ordinary);
    let global = heap.alloc_object(op, ObjectKind::Ordinary);
    let mut sym = |name: &str, old: fn(&Realm) -> SymId| match shared {
        Some(r) => old(r),
        None => {
            let d: Rc<[u16]> = format!("Symbol.{name}").encode_utf16().collect();
            heap.new_symbol(Some(d))
        }
    };
    Realm {
        sym_iterator: sym("iterator", |r| r.sym_iterator),
        sym_has_instance: sym("hasInstance", |r| r.sym_has_instance),
        sym_to_primitive: sym("toPrimitive", |r| r.sym_to_primitive),
        sym_to_string_tag: sym("toStringTag", |r| r.sym_to_string_tag),
        sym_species: sym("species", |r| r.sym_species),
        sym_is_concat_spreadable: sym("isConcatSpreadable", |r| r.sym_is_concat_spreadable),
        sym_unscopables: sym("unscopables", |r| r.sym_unscopables),
        sym_async_iterator: sym("asyncIterator", |r| r.sym_async_iterator),
        sym_dispose: sym("dispose", |r| r.sym_dispose),
        sym_async_dispose: sym("asyncDispose", |r| r.sym_async_dispose),
        sym_match: sym("match", |r| r.sym_match),
        sym_match_all: sym("matchAll", |r| r.sym_match_all),
        sym_replace: sym("replace", |r| r.sym_replace),
        sym_search: sym("search", |r| r.sym_search),
        sym_split: sym("split", |r| r.sym_split),
        sym_metadata: sym("metadata", |r| r.sym_metadata),
        global,
        object_proto,
        function_proto,
        array_proto,
        string_proto,
        number_proto,
        boolean_proto,
        symbol_proto,
        error_proto,
        error_protos,
        iterator_proto,
        array_iter_proto,
        string_iter_proto,
        generator_proto,
        generator_function_proto,
        intrinsics: Default::default(),
        later_members: false,
        array_iter_next: Value::UNDEFINED,
        array_values: Value::UNDEFINED,
        thrower: Value::UNDEFINED,
    }
}

// ---- Helpers to install built-in functions ----

impl Vm {
    pub fn make_native(&mut self, name: &str, length: u32, func: NativeFn, ctor: bool) -> ObjId {
        let name = self.heap.name_value(name);
        self.make_function(self.heap.realm_id, ObjectKind::Native { func, ctor }, length, name)
    }
    /// Make a native function of the realm `realm`.
    pub(crate) fn make_function(&mut self, realm: u16, kind: ObjectKind, length: u32, name: Value) -> ObjId {
        let proto = Value::obj(self.realm_ref(realm).function_proto);
        let props = if matches!(kind, ObjectKind::Native { ctor: true, .. }) { 3 } else { 2 };
        let f = self.heap.alloc_function(proto, kind, props);
        self.heap.add_prop(f, PropKey::Atom(self.names.length), CONFIGURABLE, Value::int(length as i32), Value::UNDEFINED);
        self.heap.add_prop(f, PropKey::Atom(self.names.name), CONFIGURABLE, name, Value::UNDEFINED);
        f
    }
    pub fn key(&mut self, name: &str) -> PropKey {
        self.heap.key_from_str(name)
    }
    /// Define a method. The engine makes the function at the first read (`later.rs`).
    pub fn method(&mut self, obj: ObjId, name: &str, length: u32, func: NativeFn) {
        let k = self.key(name);
        self.method_key(obj, k, length, func, WC);
    }
    /// Define a method and return its function.
    pub fn method_now(&mut self, obj: ObjId, name: &str, length: u32, func: NativeFn) -> Value {
        // The function uses the string of the interned name.
        let k = self.key(name);
        let f = Value::obj(self.make_native(name, length, func, false));
        self.heap.add_prop(obj, k, WC, f, Value::UNDEFINED);
        f
    }
    /// Define a method with a symbol as its key. The name of the function is the description in brackets.
    pub fn method_sym(&mut self, obj: ObjId, sym: SymId, length: u32, func: NativeFn, flags: u8) {
        self.method_key(obj, PropKey::Symbol(sym), length, func, flags);
    }
    pub fn getter(&mut self, obj: ObjId, name: &str, func: NativeFn) {
        let k = self.key(name);
        self.accessor_key(obj, k, func, None, CONFIGURABLE);
    }
    pub fn data(&mut self, obj: ObjId, name: &str, v: Value, flags: u8) {
        let k = self.key(name);
        self.heap.add_prop(obj, k, flags, v, Value::UNDEFINED);
    }
    /// Create a constructor, link it to its prototype, and attach it to the global object.
    pub fn make_ctor(&mut self, name: &str, length: u32, func: NativeFn, proto: ObjId) -> ObjId {
        self.heap.atom(name);
        let c = self.make_native(name, length, func, true);
        self.heap.add_prop(c, PropKey::Atom(self.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
        self.heap.add_prop(proto, PropKey::Atom(self.names.constructor), WC, Value::obj(c), Value::UNDEFINED);
        let g = self.realm.global;
        self.data(g, name, Value::obj(c), WC);
        c
    }
    pub fn new_object(&mut self) -> ObjId {
        self.heap.alloc_object(Value::obj(self.realm.object_proto), ObjectKind::Ordinary)
    }
    pub fn str(&mut self, s: &str) -> Value {
        self.heap.str_from(s)
    }
    pub fn iter_result(&mut self, value: Value, done: bool) -> Value {
        let o = self.new_object();
        self.heap.add_prop(o, PropKey::Atom(self.names.value), WEC, value, Value::UNDEFINED);
        self.heap.add_prop(o, PropKey::Atom(self.names.done), WEC, Value::bool(done), Value::UNDEFINED);
        Value::obj(o)
    }

    /// Run the source of a direct `eval`. `site` describes the scope chain at the call. `cells` are the boxes of its variables.
    /// `trusted`: the source came from an object that the host accepts as code.
    /// `func`, `this` and `new_target` come from the frame of the caller.
    pub(crate) fn direct_eval(&mut self, (src, trusted): (&[u16], bool), site: &Rc<crate::compiler::EvalSite>, cells: Vec<CellId>, func: Option<ObjId>, this: Value, new_target: Value) -> JsResult<Value> {
        use crate::compiler::{EVAL_NEW_TARGET, EVAL_NO_ARGUMENTS, EVAL_SUPER_CALL, EVAL_SUPER_PROP};
        use crate::parser::{parse_eval, EvalOuter, ParseError};
        let (src, lone_surrogates) = crate::lexer::source_from_utf16(src);
        let src = src.as_str();
        self.ensure_can_compile(src, CodeMaker::Eval, trusted)?;
        let outer = EvalOuter {
            strict: site.strict,
            new_target: site.flags & EVAL_NEW_TARGET != 0,
            super_prop: site.flags & EVAL_SUPER_PROP != 0,
            super_call: site.flags & EVAL_SUPER_CALL != 0,
            no_arguments: site.flags & EVAL_NO_ARGUMENTS != 0,
            private_names: site.private_names.clone(),
            lone_surrogates,
            skip_bodies: false,
        };
        let program = match parse_eval(src, &outer) {
            Ok(p) => p,
            Err(ParseError::Syntax { message, .. }) => return self.throw(ErrorType::Syntax, &message),
            Err(ParseError::Unsupported(w)) => return self.unsupported(&w),
        };
        let old = crate::module::enter_active_referrer(self);
        let old_origin = std::mem::replace(&mut self.heap.origin, (0, 0, true));
        let proto = crate::compiler::compile_eval(&mut self.heap, &program, src.into(), site);
        self.heap.referrer = old;
        self.heap.origin = old_origin;
        let proto = match proto {
            Ok(p) => p,
            Err(w) => return self.compile_failed(&w),
        };
        self.run_eval(proto, Rc::from(cells), func, this, new_target)
    }

    /// Parse, compile, and run the source as a script. When `is_eval` is set, the outermost `let` and `const` are local.
    pub fn eval_source(&mut self, src: &str, is_eval: bool) -> JsResult<Value> {
        self.eval_source_with(src, Vec::new(), is_eval)
    }

    /// `eval_source` for source text that comes from a JavaScript string. See `lexer::source_from_utf16`.
    pub fn eval_source_with(&mut self, src: &str, lone_surrogates: Vec<(u32, u16)>, is_eval: bool) -> JsResult<Value> {
        self.eval_source_at(src, lone_surrogates, is_eval, None)
    }

    /// Parse, compile, and run a script of the host. `name` is the name of its file. `line` is the number of
    /// lines of the file before the text, and `column` is the number of UTF-16 code units before the text in
    /// its first line. The positions of errors and `error.stack` use these values. A SyntaxError of the text
    /// is a thrown SyntaxError object with the position (`Vm::error_report`).
    pub fn eval_script_at(&mut self, src: &str, name: &str, line: u32, column: u32) -> JsResult<Value> {
        let name = self.heap.script_name(name);
        self.eval_source_at(src, Vec::new(), false, Some((name, line, column)))
    }

    /// `eval_script_at` for a script of the bindings of the host. The script and each function in it are
    /// trusted code (docs/js-engine-design.md, section 2c). Text that trusted code gives to `eval` or to
    /// `Function` is not trusted code.
    pub fn eval_trusted_script(&mut self, src: &str, name: &str) -> JsResult<Value> {
        self.next_trusted = true;
        let r = self.eval_script_at(src, name, 0, 0);
        self.next_trusted = false;
        r
    }

    /// `eval_trusted_script` for a script that the host runs in each realm. The engine compiles `src` one time,
    /// and all realms share the code (docs/js-engine-design.md, section 2c, "One compilation for all realms").
    /// The code stays until the engine goes away, and it counts for the host account. The script has no name.
    pub fn eval_shared_trusted_script(&mut self, src: &'static str) -> JsResult<Value> {
        let proto = self.shared_code(src, true)?;
        self.realm.later_members = true;
        self.run_program(proto)
    }

    /// The code of a text of the program of the host. The address of a static text identifies it.
    pub(crate) fn shared_code(&mut self, src: &'static str, trusted: bool) -> JsResult<Rc<crate::bytecode::FunctionProto>> {
        let key = (src.as_ptr() as usize, src.len(), trusted);
        if let Some(p) = self.shared_code.get(&key) {
            return Ok(p.clone());
        }
        // A guest realm can be the first one that asks. The code is not its memory: it stays after the realm.
        let guest = self.heap.enter_account(false);
        let proto = match crate::thread_code::get(key).or_else(|| self.decode_snapshot(src, trusted)) {
            // Another engine of the thread compiled the text (docs/js-engine-design.md, section 2c, "One compilation
            // for each thread"), or the snapshot of the host has its code ("The code from the build").
            Some(code) => Ok(code.copy_into(&mut self.heap)),
            None => {
                let proto = self.compile_shared(src, trusted);
                if let Ok(p) = &proto {
                    crate::thread_code::keep(key, &self.heap, p);
                }
                proto
            }
        };
        self.heap.enter_account(guest);
        let proto = proto?;
        self.shared_code.insert(key, proto.clone());
        Ok(proto)
    }

    /// Put the code of the trusted static text `src` from the snapshot of the host into the table of the thread, and
    /// give it. `None` if the snapshot does not have the code of the text (docs/js-engine-design.md, section 2c, "The
    /// code from the build").
    fn decode_snapshot(&self, src: &'static str, trusted: bool) -> Option<Rc<crate::thread_code::ThreadCode>> {
        if !trusted || self.code_snapshot.is_empty() {
            return None;
        }
        let code = crate::snapshot::decode(self.code_snapshot, src)?;
        Some(crate::thread_code::insert((src.as_ptr() as usize, src.len(), true), code))
    }

    /// Give the engine the code of the static texts of the host, from bytes that `snapshot::encode` made in the build
    /// of the host. The engine then decodes the code of such a text, and does not parse or compile it. A text that the
    /// bytes do not have, or bytes of another engine, give no error: the engine compiles the text (docs/js-engine-design.md,
    /// section 2c, "The code from the build").
    pub fn set_code_snapshot(&mut self, data: &'static [u8]) {
        self.code_snapshot = data;
    }

    /// The number of trusted static texts that the engines of this thread compiled for the table of the thread. With a
    /// snapshot of the build that has each text of the host, this is 0.
    pub fn thread_code_compiles() -> usize {
        crate::thread_code::compiles()
    }

    /// Compile a static text of the host.
    pub(crate) fn compile_shared(&mut self, src: &'static str, trusted: bool) -> JsResult<Rc<crate::bytecode::FunctionProto>> {
        self.next_trusted = trusted;
        let name = self.heap.script_name("");
        let proto = self.compile_source_at(crate::bytecode::SourceText::Static(src), Vec::new(), false, Some((name, 0, 0)));
        self.next_trusted = false;
        proto
    }

    /// Put the code of the static trusted text `src` into the table of the thread, if it is not there, and do not run
    /// it. A host calls this for each text of its bindings at its first install, so that the start of an engine (a
    /// worker, for example) does not depend on the texts that earlier engines of the thread used
    /// (docs/js-engine-design.md, section 2c, "One compilation for each thread").
    pub fn keep_thread_code(&mut self, src: &'static str) -> JsResult<()> {
        let key = (src.as_ptr() as usize, src.len(), true);
        if crate::thread_code::has(key) || self.decode_snapshot(src, true).is_some() {
            return Ok(());
        }
        let guest = self.heap.enter_account(false);
        let proto = self.compile_shared(src, true);
        self.heap.enter_account(guest);
        let proto = proto?;
        crate::thread_code::keep(key, &self.heap, &proto);
        Ok(())
    }

    /// The table of the thread has the code of the static trusted text `src`.
    pub fn has_thread_code(src: &'static str) -> bool {
        crate::thread_code::has((src.as_ptr() as usize, src.len(), true))
    }

    /// Compare the code of the static text `src` that another engine of the thread compiled, after the copy into
    /// this engine, with a new compile in this engine. Return the number of functions, or the first difference. A test
    /// uses it to find an `Atom` that the copy does not change (docs/js-engine-design.md, section 2c, "One
    /// compilation for each thread").
    pub fn compare_thread_code(&mut self, src: &'static str) -> Result<usize, String> {
        let key = (src.as_ptr() as usize, src.len(), true);
        let code = crate::thread_code::get(key).ok_or("no engine of the thread compiled the text")?;
        self.compare_code(&code, src)
    }

    /// Compare the code of the static text `src` in the snapshot of this engine, after the copy into this engine, with
    /// a new compile in this engine. Return the number of functions, or the first difference. A test uses it to find a
    /// field that the encoding loses (docs/js-engine-design.md, section 2c, "The code from the build").
    pub fn compare_snapshot_code(&mut self, src: &'static str) -> Result<usize, String> {
        let code = crate::snapshot::decode(self.code_snapshot, src).ok_or("the snapshot does not have the text")?;
        self.compare_code(&code, src)
    }

    fn compare_code(&mut self, code: &crate::thread_code::ThreadCode, src: &'static str) -> Result<usize, String> {
        let copy = code.copy_into(&mut self.heap);
        let new = self.compile_shared(src, true).map_err(|_| "the compile failed")?;
        let (a, b) = (crate::thread_code::describe(&self.heap, &copy), crate::thread_code::describe(&self.heap, &new));
        match a.lines().zip(b.lines()).find(|(x, y)| x != y) {
            Some((x, y)) => Err(format!("the copy: {x}\nthe compile: {y}")),
            None if a.lines().count() != b.lines().count() => Err("the copy has another number of lines".into()),
            None => Ok(a.lines().filter(|l| l.starts_with("function ")).count()),
        }
    }

    /// Make each object of the current realm a guarded object (docs/js-engine-design.md, section 2c).
    /// The host calls this after it made its bindings and before the first script of a page.
    pub fn guard_realm(&mut self) {
        self.realm.later_members = false;
        self.later_calls.clear();
        self.heap.guard_realm();
    }

    /// Parse and compile a script of the host as `eval_script_at` does, but do not run it. The host runs the
    /// result with `run_program_sliced`, so that the script can suspend (docs/js-engine-design.md, section 5b).
    /// A SyntaxError of the text is a thrown SyntaxError object with the position.
    pub fn compile_script_at(&mut self, src: &str, name: &str, line: u32, column: u32) -> JsResult<Rc<crate::bytecode::FunctionProto>> {
        let name = self.heap.script_name(name);
        self.compile_source_at(src.into(), Vec::new(), false, Some((name, line, column)))
    }

    fn eval_source_at(&mut self, src: &str, lone_surrogates: Vec<(u32, u16)>, is_eval: bool, at: Option<(Rc<str>, u32, u32)>) -> JsResult<Value> {
        let proto = self.compile_source_at(src.into(), lone_surrogates, is_eval, at)?;
        self.run_program(proto)
    }

    fn compile_source_at(&mut self, src: crate::bytecode::SourceText, lone_surrogates: Vec<(u32, u16)>, is_eval: bool, at: Option<(Rc<str>, u32, u32)>) -> JsResult<Rc<crate::bytecode::FunctionProto>> {
        use crate::bytecode::{Later, SourceText};
        use crate::parser::{parse_eval, EvalOuter, ParseError};
        // Text that a script gives while it runs is the text of an `eval`. Text of the host is a script.
        let site = match at {
            Some(site) => Some(site),
            None if self.frames.is_empty() => Some((self.heap.referrer.clone(), self.heap.origin.0, self.heap.origin.1)),
            None => None,
        };
        // The trusted texts of the host are fixed, and a test of the host parses each one in full.
        let skip_bodies = self.next_trusted && matches!(src, SourceText::Static(_));
        // The second parse of a function does not have the lone surrogates of the text.
        let later = match (&src, self.next_trusted) {
            (SourceText::Static(_), true) => Later::Host,
            (SourceText::Heap(_), false) if lone_surrogates.is_empty() => Later::Script,
            _ => Later::Never,
        };
        let program = match parse_eval(&src, &EvalOuter { lone_surrogates, skip_bodies, ..EvalOuter::default() }) {
            Ok(p) => p,
            Err(ParseError::Syntax { message, pos, .. }) => return Err(self.syntax_error_at(&message, &src, pos, site.clone())),
            Err(ParseError::Unsupported(w)) => return self.unsupported(&w),
        };
        let old = crate::module::enter_active_referrer(self);
        let old_origin = self.heap.origin;
        match site {
            Some((name, line, column)) => {
                self.heap.referrer = name;
                self.heap.origin = (line, column, false);
            }
            None => self.heap.origin = (0, 0, true),
        }
        self.heap.compile_trusted = std::mem::take(&mut self.next_trusted);
        let proto = crate::compiler::compile_program(&mut self.heap, &program, src, is_eval, later);
        self.heap.compile_trusted = false;
        self.heap.referrer = old;
        self.heap.origin = old_origin;
        match proto {
            Ok(p) => Ok(p),
            Err(w) => self.compile_failed(&w),
        }
    }

    /// CreateListFromArrayLike.
    pub fn list_from_array_like(&mut self, v: Value) -> JsResult<Vec<Value>> {
        let Some(o) = v.as_obj() else { return self.type_err("CreateListFromArrayLike called on non-object") };
        if let ObjectKind::Array(a) = &self.heap.obj(o).kind {
            if a.elems.len() == a.length as usize && a.elems.iter().all(|v| !v.is_empty()) {
                return Ok(a.elems.clone());
            }
        }
        let len = self.get(o, PropKey::Atom(self.names.length), v)?;
        let len = self.to_length(len)?;
        let mut out = Vec::new();
        let mut i = 0.0;
        while i < len {
            self.tick(4)?;
            let k = self.key_from_f64(i);
            out.push(self.get(o, k, v)?);
            i += 1.0;
        }
        Ok(out)
    }

    pub fn key_from_f64(&mut self, i: f64) -> PropKey {
        if i >= 0.0 && i < 4294967295.0 && i.fract() == 0.0 {
            PropKey::Index(i as u32)
        } else {
            let s = crate::numconv::number_to_string(i);
            self.heap.key_from_str(&s)
        }
    }

    pub fn from_prop(&mut self, p: Prop) -> Value {
        let o = self.new_object();
        let b = |f: u8, bit: u8| Value::bool(f & bit != 0);
        match p {
            Prop::Data { value, flags } => {
                self.data(o, "value", value, WEC);
                self.data(o, "writable", b(flags, WRITABLE), WEC);
                self.data(o, "enumerable", b(flags, ENUMERABLE), WEC);
                self.data(o, "configurable", b(flags, CONFIGURABLE), WEC);
            }
            Prop::Accessor { get, set, flags } => {
                self.data(o, "get", get, WEC);
                self.data(o, "set", set, WEC);
                self.data(o, "enumerable", b(flags, ENUMERABLE), WEC);
                self.data(o, "configurable", b(flags, CONFIGURABLE), WEC);
            }
        }
        Value::obj(o)
    }

    /// ToPropertyDescriptor.
    pub fn to_prop_desc(&mut self, v: Value) -> JsResult<PropDesc> {
        let Some(o) = v.as_obj() else { return self.type_err("Property description must be an object") };
        let mut d = PropDesc::default();
        let n = &self.names;
        let (en, co, va, wr, ge, se) = (n.enumerable, n.configurable, n.value, n.writable, n.get, n.set);
        let field = |vm: &mut Vm, name: Atom| -> JsResult<Option<Value>> {
            let k = PropKey::Atom(name);
            if vm.has_property(o, k)? {
                Ok(Some(vm.get(o, k, v)?))
            } else {
                Ok(None)
            }
        };
        d.enumerable = field(self, en)?.map(|x| self.to_boolean(x));
        d.configurable = field(self, co)?.map(|x| self.to_boolean(x));
        d.value = field(self, va)?;
        d.writable = field(self, wr)?.map(|x| self.to_boolean(x));
        d.get = field(self, ge)?;
        d.set = field(self, se)?;
        for f in [d.get, d.set].into_iter().flatten() {
            if !f.is_undefined() && !self.is_callable(f) {
                return self.type_err("Getter or setter must be a function");
            }
        }
        if d.is_accessor() && d.is_data() {
            return self.type_err("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute");
        }
        Ok(d)
    }

    pub fn define_or_throw(&mut self, o: ObjId, key: PropKey, d: &PropDesc) -> JsResult<()> {
        if !self.define_own(o, key, d)? {
            let k = self.key_display(key);
            return self.type_err(&format!("Cannot redefine property: {k}"));
        }
        Ok(())
    }

    /// The name and message of an uncaught error, for the host to show.
    pub fn error_info(&mut self, v: Value) -> (Option<String>, String) {
        let saved = self.step_limit;
        self.set_step_limit(0);
        let mut name = None;
        if let Some(o) = v.as_obj() {
            if let Ok(c) = self.get(o, PropKey::Atom(self.names.constructor), v) {
                if let Some(co) = c.as_obj() {
                    if let Ok(n) = self.get(co, PropKey::Atom(self.names.name), c) {
                        if let Some(s) = n.as_str() {
                            name = Some(self.heap.str_to_rust(s));
                        }
                    }
                }
            }
        }
        let msg = match v.as_obj() {
            Some(o) => match self.get(o, PropKey::Atom(self.names.message), v) {
                Ok(m) if !m.is_undefined() => self.to_rust_string(m).unwrap_or_default(),
                _ => String::new(),
            },
            None => self.to_rust_string(v).unwrap_or_else(|_| "<value>".into()),
        };
        self.fatal = None;
        self.set_step_limit(saved);
        (name, msg)
    }
}

// ---- Global functions ----

fn global_eval(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let x = arg(args, 0);
    let object = vm.code_of_object(x);
    let Some(s) = object.or(x.as_str()) else { return Ok(x) };
    let (src, lone) = crate::lexer::source_from_utf16(&vm.heap.str_data(s).clone());
    vm.ensure_can_compile(&src, CodeMaker::Eval, object.is_some())?;
    vm.eval_source_with(&src, lone, true)
}

fn global_parse_int(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    let r = vm.to_int32(arg(args, 1))?;
    Ok(Value::num(crate::numconv::parse_int(&s, r)))
}

fn global_parse_float(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let s = vm.to_u16(arg(args, 0))?;
    Ok(Value::num(crate::numconv::parse_float(&s)))
}

fn global_is_nan(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(vm.to_number(arg(args, 0))?.is_nan()))
}

fn global_is_finite(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(vm.to_number(arg(args, 0))?.is_finite()))
}

// ---- Object ----

fn object_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let v = arg(args, 0);
    if !nt.is_undefined() {
        let k = vm.key("Object");
        let ctor = vm.get(vm.realm.global, k, Value::UNDEFINED).unwrap_or(Value::UNDEFINED);
        if nt != ctor {
            return Ok(Value::obj(vm.create_from_ctor(nt, vm.realm.object_proto, ObjectKind::Ordinary)?));
        }
    }
    if v.is_nullish() {
        return Ok(Value::obj(vm.new_object()));
    }
    Ok(Value::obj(vm.to_object(v)?))
}

fn object_get_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    vm.get_prototype_of(o)
}

/// OrdinarySetPrototypeOf. Returns whether it succeeded.
pub(crate) fn set_prototype(vm: &mut Vm, o: ObjId, proto: Value) -> bool {
    if vm.heap.proto_of(o) == proto {
        return true;
    }
    if !vm.heap.obj(o).extensible || o == vm.realm.object_proto {
        return false;
    }
    let mut p = proto.as_obj();
    while let Some(x) = p {
        if x == o {
            return false;
        }
        p = vm.heap.proto_of(x).as_obj();
    }
    vm.heap.set_proto(o, proto);
    true
}

fn object_set_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (v, proto) = (arg(args, 0), arg(args, 1));
    if v.is_nullish() {
        return vm.type_err("Object.setPrototypeOf called on null or undefined");
    }
    if !proto.is_object() && !proto.is_null() {
        return vm.type_err("Object prototype may only be an Object or null");
    }
    if let Some(o) = v.as_obj() {
        if !vm.set_prototype_of(o, proto)? {
            return vm.type_err("Cannot set prototype");
        }
    }
    Ok(v)
}

fn object_create(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let proto = arg(args, 0);
    if !proto.is_object() && !proto.is_null() {
        return vm.type_err("Object prototype may only be an Object or null");
    }
    let o = vm.heap.alloc_object(proto, ObjectKind::Ordinary);
    if !arg(args, 1).is_undefined() {
        define_properties(vm, o, arg(args, 1))?;
    }
    Ok(Value::obj(o))
}

fn define_properties(vm: &mut Vm, o: ObjId, props: Value) -> JsResult<()> {
    let p = vm.to_object(props)?;
    let mut descs = Vec::new();
    for k in vm.own_property_keys(p)? {
        if let Some(pr) = vm.get_own_property(p, k)? {
            if pr.flags() & ENUMERABLE != 0 {
                let d = vm.get(p, k, Value::obj(p))?;
                descs.push((k, vm.to_prop_desc(d)?));
            }
        }
    }
    for (k, d) in descs {
        vm.define_or_throw(o, k, &d)?;
    }
    Ok(())
}

fn object_define_property(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = arg(args, 0).as_obj() else { return vm.type_err("Object.defineProperty called on non-object") };
    let k = vm.to_key(arg(args, 1))?;
    let d = vm.to_prop_desc(arg(args, 2))?;
    vm.define_or_throw(o, k, &d)?;
    Ok(arg(args, 0))
}

fn object_define_properties(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = arg(args, 0).as_obj() else { return vm.type_err("Object.defineProperties called on non-object") };
    define_properties(vm, o, arg(args, 1))?;
    Ok(arg(args, 0))
}

fn object_get_own_property_descriptor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    vm.check_own(o, k)?;
    Ok(match vm.get_own_property(o, k)? {
        Some(p) => vm.from_prop(p),
        None => Value::UNDEFINED,
    })
}

fn object_get_own_property_descriptors(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let out = vm.new_object();
    for k in vm.own_property_keys(o)? {
        vm.check_own(o, k)?;
        vm.tick(1)?;
        if let Some(p) = vm.get_own_property(o, k)? {
            let d = vm.from_prop(p);
            vm.define_data(out, k, d, WEC)?;
        }
    }
    Ok(Value::obj(out))
}

fn keys_array(vm: &mut Vm, o: ObjId, strings: bool) -> JsResult<Value> {
    let mut out = Vec::new();
    for k in vm.own_property_keys(o)? {
        if matches!(k, PropKey::Symbol(_)) != strings {
            vm.tick(1)?;
            out.push(vm.heap.key_to_value(k));
        }
    }
    Ok(Value::obj(vm.new_array(out)))
}

fn object_get_own_property_names(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    keys_array(vm, o, true)
}

fn object_get_own_property_symbols(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    keys_array(vm, o, false)
}

/// Shared by `Object.keys`, `values`, and `entries`: 0 is keys, 1 is values, 2 is key-value pairs.
fn enumerable_own(vm: &mut Vm, v: Value, kind: u8) -> JsResult<Value> {
    let o = vm.to_object(v)?;
    let mut out = Vec::new();
    for k in vm.own_property_keys(o)? {
        if matches!(k, PropKey::Symbol(_)) {
            continue;
        }
        vm.check_own(o, k)?;
        let Some(p) = vm.get_own_property(o, k)? else { continue };
        if p.flags() & ENUMERABLE == 0 {
            continue;
        }
        vm.tick(1)?;
        let kv = vm.heap.key_to_value(k);
        match kind {
            0 => out.push(kv),
            1 => out.push(vm.get(o, k, Value::obj(o))?),
            _ => {
                let val = vm.get(o, k, Value::obj(o))?;
                out.push(Value::obj(vm.new_array(vec![kv, val])));
            }
        }
    }
    Ok(Value::obj(vm.new_array(out)))
}

fn object_keys(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    enumerable_own(vm, arg(args, 0), 0)
}
fn object_values(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    enumerable_own(vm, arg(args, 0), 1)
}
fn object_entries(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    enumerable_own(vm, arg(args, 0), 2)
}

fn object_assign(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let to = vm.to_object(arg(args, 0))?;
    for src in args.iter().skip(1) {
        if src.is_nullish() {
            continue;
        }
        let from = vm.to_object(*src)?;
        for k in vm.own_property_keys(from)? {
            vm.tick(1)?;
            if let Some(p) = vm.get_own_property(from, k)? {
                if p.flags() & ENUMERABLE != 0 {
                    let v = vm.get(from, k, Value::obj(from))?;
                    vm.put(Value::obj(to), k, v, true)?;
                }
            }
        }
    }
    Ok(Value::obj(to))
}

/// Freeze an object (when `freeze` is true) or seal it.
fn set_integrity(vm: &mut Vm, o: ObjId, freeze: bool) -> JsResult<()> {
    if !vm.prevent_extensions(o)? {
        return vm.type_err("Cannot prevent extensions");
    }
    for k in vm.own_property_keys(o)? {
        let mut d = PropDesc { configurable: Some(false), ..Default::default() };
        if freeze {
            match vm.get_own_property(o, k)? {
                None => continue,
                Some(Prop::Data { .. }) => d.writable = Some(false),
                Some(Prop::Accessor { .. }) => {}
            }
        }
        vm.define_or_throw(o, k, &d)?;
    }
    Ok(())
}

fn test_integrity(vm: &mut Vm, o: ObjId, frozen: bool) -> JsResult<bool> {
    if vm.is_extensible(o)? {
        return Ok(false);
    }
    for k in vm.own_property_keys(o)? {
        if let Some(p) = vm.get_own_property(o, k)? {
            let f = p.flags();
            if f & CONFIGURABLE != 0 || (frozen && f & ACCESSOR == 0 && f & WRITABLE != 0) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn object_freeze(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if let Some(o) = arg(args, 0).as_obj() {
        set_integrity(vm, o, true)?;
    }
    Ok(arg(args, 0))
}
fn object_seal(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if let Some(o) = arg(args, 0).as_obj() {
        set_integrity(vm, o, false)?;
    }
    Ok(arg(args, 0))
}
fn object_prevent_extensions(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if let Some(o) = arg(args, 0).as_obj() {
        if !vm.prevent_extensions(o)? {
            return vm.type_err("Cannot prevent extensions");
        }
    }
    Ok(arg(args, 0))
}
fn object_is_frozen(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(match arg(args, 0).as_obj() {
        Some(o) => test_integrity(vm, o, true)?,
        None => true,
    }))
}
fn object_is_sealed(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(match arg(args, 0).as_obj() {
        Some(o) => test_integrity(vm, o, false)?,
        None => true,
    }))
}
fn object_is_extensible(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(match arg(args, 0).as_obj() {
        Some(o) => vm.is_extensible(o)?,
        None => false,
    }))
}
fn object_is(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(vm.same_value(arg(args, 0), arg(args, 1))))
}

fn object_from_entries(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.new_object();
    vm.iterate(arg(args, 0), &mut |vm, entry| {
        let Some(e) = entry.as_obj() else { return vm.type_err("Iterator value is not an entry object") };
        let k = vm.get(e, PropKey::Index(0), entry)?;
        let v = vm.get(e, PropKey::Index(1), entry)?;
        let k = vm.to_key(k)?;
        vm.define_data(o, k, v, WEC)
    })?;
    Ok(Value::obj(o))
}

fn object_group_by(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (items, f) = (arg(args, 0), arg(args, 1));
    if items.is_nullish() {
        return vm.type_err("Object.groupBy called on null or undefined");
    }
    if !vm.is_callable(f) {
        return vm.type_err("The callback of Object.groupBy is not a function");
    }
    // The groups are in the order of their first element.
    let mut groups: Vec<(PropKey, Vec<Value>)> = Vec::new();
    let mut index: std::collections::HashMap<PropKey, usize> = std::collections::HashMap::new();
    let mut i = 0.0;
    vm.iterate(items, &mut |vm, v| {
        let k = vm.call(f, Value::UNDEFINED, &[v, Value::num(i)])?;
        let key = vm.to_key(k)?;
        i += 1.0;
        let at = *index.entry(key).or_insert(groups.len());
        if at == groups.len() {
            groups.push((key, Vec::new()));
        }
        groups[at].1.push(v);
        Ok(())
    })?;
    let o = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    for (key, values) in groups {
        let a = vm.new_array(values);
        vm.define_data(o, key, Value::obj(a), WEC)?;
    }
    Ok(Value::obj(o))
}

fn object_has_own(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    vm.check_own(o, k)?;
    Ok(Value::bool(vm.get_own_property(o, k)?.is_some()))
}

fn object_proto_has_own_property(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let k = vm.to_key(arg(args, 0))?;
    let o = vm.to_object(this)?;
    vm.check_own(o, k)?;
    Ok(Value::bool(vm.get_own_property(o, k)?.is_some()))
}

fn object_proto_is_prototype_of(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(mut v) = arg(args, 0).as_obj() else { return Ok(Value::FALSE) };
    let o = vm.to_object(this)?;
    loop {
        vm.tick(1)?;
        match vm.get_prototype_of(v)?.as_obj() {
            None => return Ok(Value::FALSE),
            Some(p) if p == o => return Ok(Value::TRUE),
            Some(p) => v = p,
        }
    }
}

fn object_proto_property_is_enumerable(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let k = vm.to_key(arg(args, 0))?;
    let o = vm.to_object(this)?;
    vm.check_own(o, k)?;
    Ok(Value::bool(vm.get_own_property(o, k)?.is_some_and(|p| p.flags() & ENUMERABLE != 0)))
}

fn object_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    if this.is_undefined() {
        return Ok(vm.str("[object Undefined]"));
    }
    if this.is_null() {
        return Ok(vm.str("[object Null]"));
    }
    let o = vm.to_object(this)?;
    let builtin = match &vm.heap.obj(o).kind {
        ObjectKind::Array(_) => "Array",
        ObjectKind::Arguments | ObjectKind::MappedArguments(_) => "Arguments",
        ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. } | ObjectKind::Bound { .. } => "Function",
        ObjectKind::Error(_) => "Error",
        ObjectKind::Boolean(_) => "Boolean",
        ObjectKind::Number(_) => "Number",
        ObjectKind::String(_) => "String",
        ObjectKind::Date(_) => "Date",
        ObjectKind::RegExp(_) => "RegExp",
        ObjectKind::Proxy { .. } => "",
        _ => "Object",
    };
    let builtin = if builtin.is_empty() { proxy::builtin_tag(vm, o)? } else { builtin };
    let tag = vm.get(o, PropKey::Symbol(vm.realm.sym_to_string_tag), this)?;
    let tag = match tag.as_str() {
        Some(s) => vm.heap.str_to_rust(s),
        None => builtin.to_string(),
    };
    Ok(vm.str(&format!("[object {tag}]")))
}

fn object_proto_to_locale_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let f = vm.get_v(this, PropKey::Atom(vm.names.to_string))?;
    vm.call(f, this, &[])
}

fn object_proto_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::obj(vm.to_object(this)?))
}

fn object_proto_get_proto(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(this)?;
    vm.get_prototype_of(o)
}

fn object_proto_set_proto(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if this.is_nullish() {
        return vm.type_err("Object.prototype.__proto__ called on null or undefined");
    }
    let proto = arg(args, 0);
    if let (Some(o), true) = (this.as_obj(), proto.is_object() || proto.is_null()) {
        if !vm.set_prototype_of(o, proto)? {
            return vm.type_err("Cannot set prototype");
        }
    }
    Ok(Value::UNDEFINED)
}

// ---- Function ----

/// CreateDynamicFunction. `K`: 0 is a function, 1 is a generator, 2 is an async function, 3 is an async generator.
fn function_ctor<const K: usize>(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    // The source stays in code units until the end. Thus a lone surrogate in a string literal is not lost.
    let prefix = ["function", "function*", "async function", "async function*"][K];
    let mut src: Vec<u16> = format!("({prefix} anonymous(").encode_utf16().collect();
    let (params, body) = args.split_at(args.len().saturating_sub(1));
    // The text of each object that the host accepts as code. A `toString` of a script has no effect on it.
    let mut trusted = !args.is_empty();
    let mut text = |vm: &mut Vm, v: Value| match vm.code_of_object(v) {
        Some(s) => Ok(vm.heap.str_data(s).clone()),
        None => {
            trusted = false;
            vm.to_u16(v)
        }
    };
    for (i, a) in params.iter().enumerate() {
        if i > 0 {
            src.push(b',' as u16);
        }
        src.extend_from_slice(&text(vm, *a)?);
    }
    src.extend("\n) {\n".encode_utf16());
    if let Some(b) = body.first() {
        src.extend_from_slice(&text(vm, *b)?);
    }
    src.extend("\n})".encode_utf16());
    let (src, lone) = crate::lexer::source_from_utf16(&src);
    if vm.compile_strings_hook.is_some() {
        // The host gets the source text of the function, without the parentheses that make it an expression.
        vm.ensure_can_compile(&src[1..src.len() - 1], CodeMaker::Function, trusted)?;
    }
    let f = vm.eval_source_with(&src, lone, false)?;
    // The prototype comes from `new.target`. The function itself is in the current realm.
    if let (Some(fo), true) = (f.as_obj(), nt.is_object()) {
        let default = vm.heap.proto_of(fo);
        if let Some(d) = default.as_obj() {
            let p = vm.proto_from_ctor(nt, d)?;
            if p != d {
                vm.heap.set_proto(fo, Value::obj(p));
            }
        }
    }
    Ok(f)
}

/// Make the constructor of a kind of function that is not a global: %GeneratorFunction%, %AsyncFunction%, %AsyncGeneratorFunction%.
pub(crate) fn install_function_ctor(vm: &mut Vm, name: &str, kind: usize, proto: ObjId) {
    let funcs: [NativeFn; 4] = [function_ctor::<0>, function_ctor::<1>, function_ctor::<2>, function_ctor::<3>];
    let c = vm.make_native(name, 1, funcs[kind], true);
    vm.heap.add_prop(c, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), CONFIGURABLE, Value::obj(c), Value::UNDEFINED);
    let g = vm.realm.global;
    let k = vm.key("Function");
    if let Ok(function) = vm.get(g, k, Value::obj(g)) {
        vm.heap.set_proto(c, function);
    }
}

fn function_proto_call(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.is_callable(this) {
        return vm.type_err("Function.prototype.call called on non-function");
    }
    vm.call(this, arg(args, 0), args.get(1..).unwrap_or(&[]))
}

fn function_proto_apply(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.is_callable(this) {
        return vm.type_err("Function.prototype.apply called on non-function");
    }
    let list = if arg(args, 1).is_nullish() { Vec::new() } else { vm.list_from_array_like(arg(args, 1))? };
    vm.call(this, arg(args, 0), &list)
}

fn function_proto_bind(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.is_callable(this) {
        return vm.type_err("Bind must be called on a function");
    }
    let target = this.as_obj().unwrap();
    let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
    let nbound = bound_args.len() as f64;
    let proto = vm.get_prototype_of(target)?;
    let f = vm.heap.alloc_object(proto, ObjectKind::Bound { target: this, this: arg(args, 0), args: bound_args });
    let mut len = 0.0;
    if vm.get_own_property(target, PropKey::Atom(vm.names.length))?.is_some() {
        let l = vm.get(target, PropKey::Atom(vm.names.length), this)?;
        if let Some(n) = l.as_num() {
            len = if n == f64::INFINITY {
                n
            } else if n == f64::NEG_INFINITY {
                0.0
            } else {
                (n.trunc() - nbound).max(0.0)
            };
        }
    }
    vm.heap.add_prop(f, PropKey::Atom(vm.names.length), CONFIGURABLE, Value::num(len), Value::UNDEFINED);
    let name = vm.get(target, PropKey::Atom(vm.names.name), this)?;
    let name = if name.is_string() { vm.to_rust_string(name)? } else { String::new() };
    let n = vm.str(&format!("bound {name}"));
    vm.heap.add_prop(f, PropKey::Atom(vm.names.name), CONFIGURABLE, n, Value::UNDEFINED);
    Ok(Value::obj(f))
}

fn function_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("Function.prototype.toString requires that 'this' be a Function") };
    match &vm.heap.obj(o).kind {
        // A built-in function that is written in JavaScript must look like a native function.
        ObjectKind::Closure(c) if *c.proto.origin.source == *array::FROM_ASYNC => Ok(vm.str("function fromAsync() { [native code] }")),
        ObjectKind::Closure(c) if !c.proto.trusted => {
            let (a, b) = c.proto.span;
            let s = c.proto.origin.source.get(a as usize..b as usize).unwrap_or("function () { [native code] }").to_string();
            Ok(vm.str(&s))
        }
        // A function of trusted code is a function of the host: it has no source text for a script.
        ObjectKind::Closure(_) | ObjectKind::Native { .. } | ObjectKind::NativeClosure { .. } | ObjectKind::Bound { .. } => {
            let n = vm.get(o, PropKey::Atom(vm.names.name), this)?;
            let n = if n.is_string() { vm.to_rust_string(n)? } else { String::new() };
            // A name such as `get $&` is not a PropertyName. The NativeFunction syntax does not permit it.
            let last = n.rsplit(' ').next().unwrap_or("");
            let n = if last.starts_with('[') || last.chars().all(|c| crate::unicode::is_alphanumeric(c) || c == '_' || c == '$') { n } else { String::new() };
            Ok(vm.str(&format!("function {n}() {{ [native code] }}")))
        }
        ObjectKind::Proxy { callable: true, .. } => Ok(vm.str("function () { [native code] }")),
        _ => vm.type_err("Function.prototype.toString requires that 'this' be a Function"),
    }
}

fn function_proto_has_instance(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(vm.ordinary_has_instance(this, arg(args, 0))?))
}

fn thrower(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.type_err("'caller', 'callee', and 'arguments' properties may not be accessed")
}

// ---- Error ----

fn error_ctor<const T: usize>(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let default = vm.realm.error_protos[T];
    new_error(vm, default, args)
}

/// The constructor of an error. `default` is the prototype for a call without `new`.
fn new_error(vm: &mut Vm, default: ObjId, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let o = vm.create_from_ctor(nt, default, ObjectKind::Error(vm.capture_stack()))?;
    if !arg(args, 0).is_undefined() {
        let m = vm.to_str(arg(args, 0))?;
        vm.heap.add_prop(o, PropKey::Atom(vm.names.message), WC, m, Value::UNDEFINED);
    }
    if let Some(opts) = arg(args, 1).as_obj() {
        let k = PropKey::Atom(vm.names.cause);
        if vm.has_property(opts, k)? {
            let c = vm.get(opts, k, arg(args, 1))?;
            vm.heap.add_prop(o, k, WC, c, Value::UNDEFINED);
        }
    }
    Ok(Value::obj(o))
}

fn error_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("Error.prototype.toString requires that 'this' be an Object") };
    let name = vm.get(o, PropKey::Atom(vm.names.name), this)?;
    let name = if name.is_undefined() { "Error".to_string() } else { vm.to_rust_string(name)? };
    let msg = vm.get(o, PropKey::Atom(vm.names.message), this)?;
    let msg = if msg.is_undefined() { String::new() } else { vm.to_rust_string(msg)? };
    let s = if name.is_empty() {
        msg
    } else if msg.is_empty() {
        name
    } else {
        format!("{name}: {msg}")
    };
    Ok(vm.str(&s))
}

// ---- Boolean ----

fn boolean_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let b = vm.to_boolean(arg(args, 0));
    if nt.is_undefined() {
        return Ok(Value::bool(b));
    }
    Ok(Value::obj(vm.create_from_ctor(nt, vm.realm.boolean_proto, ObjectKind::Boolean(b))?))
}

fn this_boolean(vm: &mut Vm, this: Value) -> JsResult<bool> {
    if let Some(b) = this.as_bool() {
        return Ok(b);
    }
    if let Some(ObjectKind::Boolean(b)) = this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        return Ok(*b);
    }
    vm.type_err("Boolean.prototype method called on incompatible receiver")
}

fn boolean_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let b = this_boolean(vm, this)?;
    Ok(vm.str(if b { "true" } else { "false" }))
}

fn boolean_proto_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(this_boolean(vm, this)?))
}

// ---- Symbol ----

fn symbol_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.new_target.is_undefined() {
        return vm.type_err("Symbol is not a constructor");
    }
    let d = if arg(args, 0).is_undefined() { None } else { Some(vm.to_u16(arg(args, 0))?) };
    Ok(Value::sym(vm.heap.new_symbol(d)))
}

fn symbol_for(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let k = vm.to_u16(arg(args, 0))?;
    if let Some(s) = vm.heap.symbol_registry.get(&k) {
        return Ok(Value::sym(*s));
    }
    let s = vm.heap.new_symbol(Some(k.clone()));
    // A registered symbol stays until the heap goes away.
    vm.heap.note_guest_fixed(32 + k.len() * 2);
    vm.heap.symbol_registry.insert(k, s);
    Ok(Value::sym(s))
}

fn symbol_key_for(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(s) = arg(args, 0).as_sym() else { return vm.type_err("Symbol.keyFor requires a symbol") };
    let found = vm.heap.symbol_registry.iter().find(|(_, v)| **v == s).map(|(k, _)| k.clone());
    Ok(match found {
        Some(k) => vm.heap.str_from_u16(&k),
        None => Value::UNDEFINED,
    })
}

fn this_symbol(vm: &mut Vm, this: Value) -> JsResult<SymId> {
    if let Some(s) = this.as_sym() {
        return Ok(s);
    }
    if let Some(ObjectKind::Symbol(s)) = this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        return Ok(*s);
    }
    vm.type_err("Symbol.prototype method called on incompatible receiver")
}

fn symbol_proto_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_symbol(vm, this)?;
    let d = vm.heap.symbol(s).description.clone();
    let d = d.map(|d| String::from_utf16_lossy(&d)).unwrap_or_default();
    Ok(vm.str(&format!("Symbol({d})")))
}

fn symbol_proto_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::sym(this_symbol(vm, this)?))
}

fn symbol_proto_description(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let s = this_symbol(vm, this)?;
    Ok(match vm.heap.symbol(s).description.clone() {
        Some(d) => vm.heap.str_from_u16(&d),
        None => Value::UNDEFINED,
    })
}

// ---- Reflect ----

fn reflect_target(vm: &mut Vm, v: Value) -> JsResult<ObjId> {
    match v.as_obj() {
        Some(o) => Ok(o),
        None => vm.type_err("Reflect method called on non-object"),
    }
}

fn reflect_apply(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.is_callable(arg(args, 0)) {
        return vm.type_err("Reflect.apply target is not callable");
    }
    let list = vm.list_from_array_like(arg(args, 2))?;
    vm.call(arg(args, 0), arg(args, 1), &list)
}

fn reflect_construct(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let target = arg(args, 0);
    let nt = if args.len() > 2 { args[2] } else { target };
    if !vm.is_constructor(target) || !vm.is_constructor(nt) {
        return vm.type_err("Reflect.construct target is not a constructor");
    }
    let list = vm.list_from_array_like(arg(args, 1))?;
    vm.construct(target, &list, nt)
}

fn reflect_define_property(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    let d = vm.to_prop_desc(arg(args, 2))?;
    Ok(Value::bool(vm.define_own(o, k, &d)?))
}

fn reflect_delete_property(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    Ok(Value::bool(vm.delete(o, k)?))
}

fn reflect_get(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    let recv = if args.len() > 2 { args[2] } else { args[0] };
    vm.get(o, k, recv)
}

fn reflect_set(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    let recv = if args.len() > 3 { args[3] } else { args[0] };
    Ok(Value::bool(vm.set(o, k, arg(args, 2), recv)?))
}

fn reflect_get_own_property_descriptor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    vm.check_own(o, k)?;
    Ok(match vm.get_own_property(o, k)? {
        Some(p) => vm.from_prop(p),
        None => Value::UNDEFINED,
    })
}

fn reflect_get_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    vm.get_prototype_of(o)
}

fn reflect_set_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let p = arg(args, 1);
    if !p.is_object() && !p.is_null() {
        return vm.type_err("Object prototype may only be an Object or null");
    }
    Ok(Value::bool(vm.set_prototype_of(o, p)?))
}

fn reflect_has(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let k = vm.to_key(arg(args, 1))?;
    Ok(Value::bool(vm.has_property(o, k)?))
}

fn reflect_is_extensible(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    Ok(Value::bool(vm.is_extensible(o)?))
}

fn reflect_prevent_extensions(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    Ok(Value::bool(vm.prevent_extensions(o)?))
}

fn reflect_own_keys(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let o = reflect_target(vm, arg(args, 0))?;
    let mut keys = Vec::new();
    for k in vm.own_property_keys(o)? {
        vm.tick(1)?;
        keys.push(vm.heap.key_to_value(k));
    }
    Ok(Value::obj(vm.new_array(keys)))
}

// ---- Iterator prototypes ----

fn generator_next(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.gen_resume(this, 0, args.first().copied().unwrap_or(Value::UNDEFINED))
}
fn generator_return(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.gen_resume(this, 1, args.first().copied().unwrap_or(Value::UNDEFINED))
}
fn generator_throw(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.gen_resume(this, 2, args.first().copied().unwrap_or(Value::UNDEFINED))
}

fn iterator_proto_iterator(_vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(this)
}

// ---- Host for tests ----

fn host_print(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut parts = Vec::new();
    for a in args {
        parts.push(vm.to_rust_string(*a)?);
    }
    vm.output.push(parts.join(" "));
    Ok(Value::UNDEFINED)
}

fn host_gc(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    // A native function cannot collect directly (see design section 2). The next safepoints collect.
    vm.request_gc();
    Ok(Value::UNDEFINED)
}

fn host_eval_script(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let src = vm.to_rust_string(arg(args, 0))?;
    vm.eval_source(&src, false)
}

/// `$262.createRealm()`: make a realm and return its `$262` object.
fn host_create_realm(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let id = vm.create_realm()?;
    Ok(vm.in_realm(id, install_test_host))
}

fn host_detach(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    arraybuffer::host_detach(vm, arg(args, 0))
}

/// Install `print` and `$262` in the current realm. Return the `$262` object.
pub fn install_test_host(vm: &mut Vm) -> Value {
    let g = vm.realm.global;
    vm.method(g, "print", 1, host_print);
    let h = vm.new_object();
    vm.data(h, "global", Value::obj(g), WC);
    vm.method(h, "gc", 0, host_gc);
    vm.method(h, "evalScript", 1, host_eval_script);
    vm.method(h, "createRealm", 0, host_create_realm);
    vm.method(h, "detachArrayBuffer", 1, host_detach);
    let dda = vm.heap.alloc_object(Value::obj(vm.realm.function_proto), ObjectKind::HtmlDda);
    vm.heap.has_html_dda = true;
    vm.data(h, "IsHTMLDDA", Value::obj(dda), WC);
    let agent = vm.new_object();
    atomics::install_test_agent(vm, agent);
    vm.data(h, "agent", Value::obj(agent), WC);
    let source = module_source::constructor(vm);
    vm.data(h, "AbstractModuleSource", Value::obj(source), WC);
    vm.data(g, "$262", Value::obj(h), WC);
    Value::obj(h)
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let r = &vm.realm;
    let (object_proto, function_proto, error_protos) = (r.object_proto, r.function_proto, r.error_protos.clone());
    let (boolean_proto, symbol_proto, iterator_proto) = (r.boolean_proto, r.symbol_proto, r.iterator_proto);
    let (sym_iterator, sym_has_instance, sym_to_primitive, sym_to_string_tag) = (r.sym_iterator, r.sym_has_instance, r.sym_to_primitive, r.sym_to_string_tag);
    let well_known = [
        ("iterator", r.sym_iterator),
        ("hasInstance", r.sym_has_instance),
        ("toPrimitive", r.sym_to_primitive),
        ("toStringTag", r.sym_to_string_tag),
        ("species", r.sym_species),
        ("isConcatSpreadable", r.sym_is_concat_spreadable),
        ("unscopables", r.sym_unscopables),
        ("asyncIterator", r.sym_async_iterator),
        ("dispose", r.sym_dispose),
        ("asyncDispose", r.sym_async_dispose),
        ("match", r.sym_match),
        ("matchAll", r.sym_match_all),
        ("replace", r.sym_replace),
        ("search", r.sym_search),
        ("split", r.sym_split),
        ("metadata", r.sym_metadata),
    ];

    // Global values and functions.
    vm.data(g, "globalThis", Value::obj(g), WC);
    vm.data(g, "undefined", Value::UNDEFINED, 0);
    vm.data(g, "NaN", Value::NAN, 0);
    vm.data(g, "Infinity", Value::num(f64::INFINITY), 0);
    vm.method(g, "eval", 1, global_eval);
    // `DirectEval` compares the called value with this object.
    let k = vm.heap.atom("eval");
    if let Some(crate::ops::Prop::Data { value, .. }) = vm.get_own_prop(g, PropKey::Atom(k)) {
        if let Some(f) = value.as_obj() {
            vm.realm.intrinsics.insert("eval", f);
        }
    }
    vm.method(g, "parseInt", 2, global_parse_int);
    vm.method(g, "parseFloat", 1, global_parse_float);
    vm.method(g, "isNaN", 1, global_is_nan);
    vm.method(g, "isFinite", 1, global_is_finite);
    uri::install(vm);

    // Function.prototype must have name and length first.
    vm.heap.add_prop(function_proto, PropKey::Atom(vm.names.length), CONFIGURABLE, Value::ZERO, Value::UNDEFINED);
    let empty = vm.str("");
    vm.heap.add_prop(function_proto, PropKey::Atom(vm.names.name), CONFIGURABLE, empty, Value::UNDEFINED);
    let t = Value::obj(vm.make_native("", 0, thrower, false));
    if let Some(o) = t.as_obj() {
        // %ThrowTypeError% is frozen.
        vm.heap.change_prop(o, PropKey::Atom(vm.names.length), 0, Value::ZERO, Value::UNDEFINED);
        vm.heap.change_prop(o, PropKey::Atom(vm.names.name), 0, empty, Value::UNDEFINED);
        vm.heap.obj_mut(o).extensible = false;
    }
    vm.realm.thrower = t;
    // A read or a write of `caller` or `arguments` on a function throws, unless the function has its own property.
    for name in ["caller", "arguments"] {
        let k = vm.key(name);
        vm.heap.add_prop(function_proto, k, CONFIGURABLE | ACCESSOR, t, t);
    }

    // Object
    let c = vm.make_ctor("Object", 1, object_ctor, object_proto);
    for (name, len, f) in [
        ("getPrototypeOf", 1, object_get_prototype_of as NativeFn),
        ("setPrototypeOf", 2, object_set_prototype_of),
        ("create", 2, object_create),
        ("defineProperty", 3, object_define_property),
        ("defineProperties", 2, object_define_properties),
        ("getOwnPropertyDescriptor", 2, object_get_own_property_descriptor),
        ("getOwnPropertyDescriptors", 1, object_get_own_property_descriptors),
        ("getOwnPropertyNames", 1, object_get_own_property_names),
        ("getOwnPropertySymbols", 1, object_get_own_property_symbols),
        ("keys", 1, object_keys),
        ("values", 1, object_values),
        ("entries", 1, object_entries),
        ("assign", 2, object_assign),
        ("freeze", 1, object_freeze),
        ("seal", 1, object_seal),
        ("preventExtensions", 1, object_prevent_extensions),
        ("isFrozen", 1, object_is_frozen),
        ("isSealed", 1, object_is_sealed),
        ("isExtensible", 1, object_is_extensible),
        ("is", 2, object_is),
        ("fromEntries", 1, object_from_entries),
        ("hasOwn", 2, object_has_own),
        ("groupBy", 2, object_group_by),
    ] {
        vm.method(c, name, len, f);
    }
    for (name, len, f) in [
        ("hasOwnProperty", 1, object_proto_has_own_property as NativeFn),
        ("isPrototypeOf", 1, object_proto_is_prototype_of),
        ("propertyIsEnumerable", 1, object_proto_property_is_enumerable),
        ("toString", 0, object_proto_to_string),
        ("toLocaleString", 0, object_proto_to_locale_string),
        ("valueOf", 0, object_proto_value_of),
    ] {
        vm.method(object_proto, name, len, f);
    }
    let getp = Value::obj(vm.make_native("get __proto__", 0, object_proto_get_proto, false));
    let setp = Value::obj(vm.make_native("set __proto__", 1, object_proto_set_proto, false));
    let k = vm.key("__proto__");
    vm.heap.add_prop(object_proto, k, CONFIGURABLE | ACCESSOR, getp, setp);

    // Function
    vm.make_ctor("Function", 1, function_ctor::<0>, function_proto);
    vm.method(function_proto, "call", 1, function_proto_call);
    vm.method(function_proto, "apply", 2, function_proto_apply);
    vm.method(function_proto, "bind", 1, function_proto_bind);
    vm.method(function_proto, "toString", 0, function_proto_to_string);
    vm.method_sym(function_proto, sym_has_instance, 1, function_proto_has_instance, 0);

    // Error and its subclasses.
    let names = ["Error", "TypeError", "RangeError", "ReferenceError", "SyntaxError", "EvalError", "URIError"];
    let ctors: [NativeFn; 7] = [error_ctor::<0>, error_ctor::<1>, error_ctor::<2>, error_ctor::<3>, error_ctor::<4>, error_ctor::<5>, error_ctor::<6>];
    let mut base = None;
    for i in 0..7 {
        let p = error_protos[i];
        let c = vm.make_ctor(names[i], 1, ctors[i], p);
        let n = vm.str(names[i]);
        vm.data(p, "name", n, WC);
        let m = vm.str("");
        vm.data(p, "message", m, WC);
        match base {
            None => {
                vm.method(p, "toString", 0, error_proto_to_string);
                base = Some(c);
            }
            Some(b) => vm.heap.set_proto(c, Value::obj(b)),
        }
    }
    if let Some(error) = base {
        vm.realm.intrinsics.insert("Error", error);
        legacy::install(vm, error);
    }

    // Boolean
    vm.make_ctor("Boolean", 1, boolean_ctor, boolean_proto);
    vm.method(boolean_proto, "toString", 0, boolean_proto_to_string);
    vm.method(boolean_proto, "valueOf", 0, boolean_proto_value_of);

    // Symbol
    let c = vm.make_ctor("Symbol", 0, symbol_ctor, symbol_proto);
    vm.method(c, "for", 1, symbol_for);
    vm.method(c, "keyFor", 1, symbol_key_for);
    for (name, s) in well_known {
        vm.data(c, name, Value::sym(s), 0);
    }
    vm.method(symbol_proto, "toString", 0, symbol_proto_to_string);
    vm.method(symbol_proto, "valueOf", 0, symbol_proto_value_of);
    vm.getter(symbol_proto, "description", symbol_proto_description);
    vm.method_sym(symbol_proto, sym_to_primitive, 1, symbol_proto_value_of, CONFIGURABLE);
    let tag = vm.str("Symbol");
    vm.heap.add_prop(symbol_proto, PropKey::Symbol(sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);

    // Reflect
    let refl = vm.new_object();
    for (name, len, f) in [
        ("apply", 3, reflect_apply as NativeFn),
        ("construct", 2, reflect_construct),
        ("defineProperty", 3, reflect_define_property),
        ("deleteProperty", 2, reflect_delete_property),
        ("get", 2, reflect_get),
        ("set", 3, reflect_set),
        ("getOwnPropertyDescriptor", 2, reflect_get_own_property_descriptor),
        ("getPrototypeOf", 1, reflect_get_prototype_of),
        ("setPrototypeOf", 2, reflect_set_prototype_of),
        ("has", 2, reflect_has),
        ("isExtensible", 1, reflect_is_extensible),
        ("preventExtensions", 1, reflect_prevent_extensions),
        ("ownKeys", 1, reflect_own_keys),
    ] {
        vm.method(refl, name, len, f);
    }
    let tag = vm.str("Reflect");
    vm.heap.add_prop(refl, PropKey::Symbol(sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.data(g, "Reflect", Value::obj(refl), WC);

    // %IteratorPrototype%
    vm.method_sym(iterator_proto, sym_iterator, 0, iterator_proto_iterator, WC);

    // Generators.
    let (gp, gfp) = (vm.realm.generator_proto, vm.realm.generator_function_proto);
    vm.method(gp, "next", 1, generator_next);
    vm.method(gp, "return", 1, generator_return);
    vm.method(gp, "throw", 1, generator_throw);
    let tag = vm.str("Generator");
    vm.heap.add_prop(gp, PropKey::Symbol(sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.heap.add_prop(gp, PropKey::Atom(vm.names.constructor), CONFIGURABLE, Value::obj(gfp), Value::UNDEFINED);
    let tag = vm.str("GeneratorFunction");
    vm.heap.add_prop(gfp, PropKey::Symbol(sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.heap.add_prop(gfp, PropKey::Atom(vm.names.prototype), CONFIGURABLE, Value::obj(gp), Value::UNDEFINED);
    install_function_ctor(vm, "GeneratorFunction", 1, gfp);

    array::install(vm);
    promise::install(vm);
    string::install(vm);
    legacy::install_strings(vm);
    number::install(vm);
    bigint::install(vm);
    collections::install(vm);
    json::install(vm);
    date::install(vm);
    proxy::install(vm);
    iterator::install(vm);
    disposable::install(vm);
    arraybuffer::install(vm);
    typedarray::install(vm);
    uint8array::install(vm);
    dataview::install(vm);
    atomics::install(vm);
    regexp::install(vm);
    temporal::install(vm);
    shadowrealm::install(vm);
    intl::install(vm);
    webassembly::install(vm);
    array::install_from_async(vm);
}
