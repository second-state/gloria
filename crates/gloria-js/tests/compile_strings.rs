//! The hook of the host for strings that become code (`Vm::set_compile_strings_hook`).

use gloria_js::interp::ErrorType;
use gloria_js::{Engine, JsResult, Vm};

/// The state of the host: the texts that the hook got, and true if the host forbids them.
#[derive(Default)]
struct Policy {
    texts: Vec<String>,
    closed: bool,
}

fn hook(vm: &mut Vm, text: &str) -> JsResult<()> {
    let policy = vm.host_state_mut::<Policy>().unwrap();
    policy.texts.push(text.to_string());
    if policy.closed {
        return vm.throw(ErrorType::Eval, "The host does not permit code from a string");
    }
    Ok(())
}

fn engine(closed: bool) -> Engine {
    let mut engine = Engine::new();
    engine.vm().set_host_state(Box::new(Policy { texts: Vec::new(), closed }));
    engine.vm().set_compile_strings_hook(hook);
    engine
}

fn text(engine: &mut Engine, src: &str) -> String {
    let vm = engine.vm();
    let v = vm.eval_source(src, false).unwrap_or_else(|e| {
        let report = vm.error_report(e);
        panic!("{src}: {}", report.message)
    });
    vm.to_rust_string(v).unwrap()
}

/// Each function of ECMAScript that makes code from a string. Each gives 3 if the host permits it.
const SOURCES: &[(&str, &str)] = &[
    ("(function () { let a = 1; return eval('a + 2'); })()", "a + 2"),
    ("(0, eval)('1 + 2')", "1 + 2"),
    ("new Function('a', 'b', 'return a + b')(1, 2)", "function anonymous(a,b\n) {\nreturn a + b\n}"),
    ("Function('return 3')()", "function anonymous(\n) {\nreturn 3\n}"),
    ("new (Object.getPrototypeOf(function* () {}).constructor)('yield 3')().next().value", "function* anonymous(\n) {\nyield 3\n}"),
    ("typeof new (Object.getPrototypeOf(async function () {}).constructor)('') === 'function' ? 3 : 0", "async function anonymous(\n) {\n\n}"),
    ("typeof new (Object.getPrototypeOf(async function* () {}).constructor)('') === 'function' ? 3 : 0", "async function* anonymous(\n) {\n\n}"),
    ("new ShadowRealm().evaluate('1 + 2')", "1 + 2"),
];

#[test]
fn the_host_sees_each_string_that_becomes_code() {
    for (source, code) in SOURCES {
        let mut engine = engine(false);
        assert_eq!(text(&mut engine, source), "3", "{source}");
        assert_eq!(engine.vm().host_state::<Policy>().unwrap().texts, [*code], "{source}");
    }
}

#[test]
fn a_string_that_the_host_forbids_does_not_become_code() {
    for (source, _) in SOURCES {
        let mut engine = engine(true);
        let result = text(&mut engine, &format!("let r; try {{ r = {source}; }} catch (e) {{ r = e instanceof EvalError ? e.message : String(e); }} r"));
        assert_eq!(result, "The host does not permit code from a string", "{source}");
    }
    // The host decides before the parser reads the text.
    let mut engine = engine(true);
    assert_eq!(text(&mut engine, "try { eval('('); } catch (e) { e.name }"), "EvalError");
    // A value that is not a string is not code.
    assert_eq!(text(&mut engine, "eval(3)"), "3");
}

#[test]
fn the_text_of_the_host_does_not_go_through_the_hook() {
    let mut engine = engine(true);
    assert_eq!(text(&mut engine, "1 + 2"), "3");
    let v = engine.vm().eval_script_at("2 + 1", "a.js", 0, 0).unwrap();
    assert_eq!(engine.vm().to_rust_string(v).unwrap(), "3");
    assert!(engine.vm().host_state::<Policy>().unwrap().texts.is_empty());
}
