//! The positions of errors: `error.stack`, the report of an error that no code caught, and SyntaxErrors.

use gloria_js::{Engine, EngineError, SourcePos};

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_script_origin("https://a.test/app.js", 0, 0);
    e
}

fn pos(file: &str, line: u32, column: u32) -> Option<SourcePos> {
    Some(SourcePos { file: file.into(), line, column })
}

#[test]
fn an_uncaught_error_has_the_position_and_the_stack() {
    let src = "function f() {\n  return undefinedName;\n}\nfunction g() { return f(); }\n\ng();";
    let Err(EngineError::Thrown { name, message, pos: p, stack }) = engine().eval_script(src) else { panic!() };
    assert_eq!(name.as_deref(), Some("ReferenceError"));
    assert_eq!(p, pos("https://a.test/app.js", 2, 3));
    assert_eq!(
        stack.unwrap(),
        format!("ReferenceError: {message}\n    at f (https://a.test/app.js:2:3)\n    at g (https://a.test/app.js:4:24)\n    at https://a.test/app.js:6:2")
    );
}

#[test]
fn the_stack_is_from_the_construction_of_the_error() {
    let src = "function make() {\n  return new TypeError('m');\n}\nvar e = make();\nvar s = e.stack;\ns";
    let s = engine().eval_script(src).unwrap();
    assert_eq!(s, "TypeError: m\n    at make (https://a.test/app.js:2:14)\n    at https://a.test/app.js:4:13");
    // A later throw does not change the stack.
    let src = "function make() { return new Error('m'); }\nvar e = make();\nfunction t() {\n  throw e;\n}\nt()";
    let Err(EngineError::Thrown { pos: p, .. }) = engine().eval_script(src) else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 1, 30));
}

#[test]
fn an_error_of_the_engine_has_the_position_of_the_instruction() {
    // A read of a property of `undefined`: the position is the property name.
    let src = "var o = {};\nvar x = 1;\nvar y =\n   o.a.b;";
    let Err(EngineError::Thrown { name, pos: p, .. }) = engine().eval_script(src) else { panic!() };
    assert_eq!(name.as_deref(), Some("TypeError"));
    assert_eq!(p, pos("https://a.test/app.js", 4, 8));
    // A call of a value that is not a function: the position is the `(`.
    let Err(EngineError::Thrown { pos: p, .. }) = engine().eval_script("var o = {};\n\no.f\n  (1);") else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 4, 3));
    // An error in a native function: the position is the call.
    let Err(EngineError::Thrown { pos: p, .. }) = engine().eval_script("var a = 1;\nnull.x;") else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 2, 6));
    let Err(EngineError::Thrown { pos: p, .. }) = engine().eval_script("\n\n  JSON.parse('{');") else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 3, 13));
    // A callback that a native function calls.
    let src = "[1].forEach(function each(v) {\n  v.a.b;\n});";
    let Err(EngineError::Thrown { stack, .. }) = engine().eval_script(src) else { panic!() };
    assert_eq!(stack.unwrap().lines().skip(1).collect::<Vec<_>>(), ["    at each (https://a.test/app.js:2:7)", "    at https://a.test/app.js:1:12"]);
}

#[test]
fn a_thrown_value_that_is_not_an_error_has_the_position_of_the_throw() {
    let src = "function f() {\n  throw 'text';\n}\ntry { throw 'text'; } catch (e) {}\nf();";
    let Err(EngineError::Thrown { name, message, pos: p, stack }) = engine().eval_script(src) else { panic!() };
    assert_eq!((name, message.as_str(), stack), (None, "text", None));
    assert_eq!(p, pos("https://a.test/app.js", 2, 3));
    let Err(EngineError::Thrown { pos: p, .. }) = engine().eval_script("var o = { a: 1 };\n\n throw o;") else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 3, 2));
}

#[test]
fn a_syntax_error_has_the_position() {
    let Err(EngineError::Parse { name, pos: p, .. }) = engine().eval_script("var a = 1;\nvar b = ;\n") else { panic!() };
    assert_eq!(name, "SyntaxError");
    assert_eq!(p, pos("https://a.test/app.js", 2, 9));
    let Err(EngineError::Parse { pos: p, .. }) = Engine::new().eval_module("\n\n  let let = 1;", "https://a.test/m.js") else { panic!() };
    assert_eq!(p.unwrap().line, 3);
}

#[test]
fn a_script_in_a_file_has_the_lines_of_the_file() {
    // An inline script: 7 lines are before it, and 8 code units are before its text in the first line.
    let mut e = Engine::new();
    e.set_script_origin("https://a.test/page.html", 7, 8);
    let Err(EngineError::Thrown { pos: p, .. }) = e.eval_script("null.a;\nvar x;") else { panic!() };
    assert_eq!(p, pos("https://a.test/page.html", 8, 14));
    let Err(EngineError::Thrown { pos: p, .. }) = e.eval_script("\n  null.a;") else { panic!() };
    assert_eq!(p, pos("https://a.test/page.html", 9, 8));
    let Err(EngineError::Parse { pos: p, .. }) = e.eval_script("var = 1") else { panic!() };
    assert_eq!(p, pos("https://a.test/page.html", 8, 13));
    // The host runs a script through the VM.
    let vm = e.vm();
    let thrown = vm.eval_script_at("\nfunction f() { null.a; }\nf()", "https://a.test/b.js", 10, 0).unwrap_err();
    let report = vm.error_report(thrown);
    assert_eq!(report.pos, pos("https://a.test/b.js", 12, 21));
    assert_eq!(report.stack.unwrap().lines().nth(2), Some("    at https://a.test/b.js:13:2"));
    let thrown = vm.eval_script_at("var a;\n a b", "https://a.test/c.js", 0, 0).unwrap_err();
    let report = vm.error_report(thrown);
    assert_eq!((report.name.as_deref(), report.pos), (Some("SyntaxError"), pos("https://a.test/c.js", 2, 4)));
}

#[test]
fn the_text_of_an_eval_is_not_a_script_of_the_host() {
    let src = "function f(s) {\n  return eval(s);\n}\nf('\\n\\n null.a')";
    let Err(EngineError::Thrown { pos: p, stack, .. }) = engine().eval_script(src) else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 2, 14));
    assert_eq!(stack.unwrap().lines().nth(1), Some("    at eval at https://a.test/app.js, <anonymous>:3:7"));
    let src = "var g = new Function('a', 'return a.b.c');\ng({})";
    let Err(EngineError::Thrown { pos: p, stack, .. }) = engine().eval_script(src) else { panic!() };
    assert_eq!(p, pos("https://a.test/app.js", 2, 2));
    assert!(stack.unwrap().contains("at anonymous (eval at https://a.test/app.js, <anonymous>:"));
}

#[test]
fn the_stack_has_a_limit_and_a_subclass_has_a_stack() {
    let src = "function r(n) { if (n == 0) throw new Error('deep'); r(n - 1); }\ntry { r(50); } catch (e) { e.stack.split('\\n').length }";
    assert_eq!(engine().eval_script(src).unwrap(), "11");
    let src = "class MyError extends Error {\n  constructor(m) {\n    super(m);\n    this.name = 'MyError';\n  }\n}\nfunction f() { return new MyError('x'); }\nf().stack";
    let s = engine().eval_script(src).unwrap();
    assert_eq!(s, "MyError: x\n    at MyError (https://a.test/app.js:3:5)\n    at f (https://a.test/app.js:7:27)\n    at https://a.test/app.js:8:2");
    // The stack is an accessor of `Error.prototype`: an object that is not an error has none, and a script can set it.
    assert_eq!(engine().eval_script("var o = Object.create(Error.prototype); typeof o.stack").unwrap(), "undefined");
    assert_eq!(engine().eval_script("var e = new Error('a'); e.stack = 'mine'; e.stack").unwrap(), "mine");
    assert_eq!(engine().eval_script("var o = {}; Error.captureStackTrace(o); typeof o.stack").unwrap(), "string");
}

#[test]
fn a_rejection_of_an_async_function_has_the_position() {
    let src = "async function load() {\n  await null;\n  null.x;\n}\nvar s;\nload().catch(function (e) { s = e.stack; });";
    let mut e = engine();
    e.eval_script(src).unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("s").unwrap().lines().nth(1), Some("    at load (https://a.test/app.js:3:8)"));
}

#[test]
fn a_module_has_the_name_of_the_module() {
    let mut e = Engine::new();
    let r = e.eval_module("export const a = 1;\nfunction f() {\n  null.x;\n}\nf();", "https://a.test/m.js");
    let Err(EngineError::Thrown { pos: p, .. }) = r else { panic!("{r:?}") };
    assert_eq!(p, pos("https://a.test/m.js", 3, 8));
}
