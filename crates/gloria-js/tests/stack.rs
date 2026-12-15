//! The stack guard (`gloria_js::guard`): deep input on a thread with a small stack gives an error, and the
//! thread does not overflow. A stack overflow stops the test process, so a test that ends is a test that passed
//! this part. `scripts/stack-probe.sh` runs more cases, each in its own process.

use gloria_js::{Engine, EngineError};

/// A debug build needs approximately eight times as much stack for the same depth.
const SMALL: usize = if cfg!(debug_assertions) { 2 << 20 } else { 256 << 10 };

/// Run `f` on a thread with a stack of `stack` bytes. The thread states its stack, as a host does.
fn on_stack<T: Send + 'static>(stack: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    let run = move || {
        // The start of the thread used a part of the stack.
        gloria_js::guard::set_stack_budget(stack - 4096);
        f()
    };
    std::thread::Builder::new().stack_size(stack).spawn(run).expect("a thread").join().expect("the thread did not panic")
}

/// Evaluate each script in a new engine on a thread with a small stack.
fn eval_small(sources: Vec<String>) -> Vec<Result<String, EngineError>> {
    on_stack(SMALL, move || sources.iter().map(|s| Engine::new().eval_script(s)).collect())
}

fn nested(open: &str, mid: &str, close: &str, n: usize) -> String {
    format!("{}{}{}", open.repeat(n), mid, close.repeat(n))
}

fn is_syntax_error(r: &Result<String, EngineError>, text: &str) -> bool {
    matches!(r, Err(EngineError::Parse { name, message, .. }) if name == "SyntaxError" && message.contains(text))
}

#[test]
fn deep_source_is_a_syntax_error() {
    let forms = [("(", "1", ")"), ("[", "1", "]"), ("{", "", "}"), ("!", "1", ""), ("x => ", "1", ""), ("(function(){", "", "})"), ("`${", "1", "}`"), ("if (x) ", ";", ""), ("x ? 1 : ", "2", "")];
    let results = eval_small(forms.iter().map(|(open, mid, close)| nested(open, mid, close, 1900)).collect());
    for (r, form) in results.iter().zip(forms) {
        assert!(is_syntax_error(r, "nesting too deep"), "{form:?}: {r:?}");
    }
}

#[test]
fn long_chain_is_a_syntax_error() {
    let units = [" + 1", ".b", "()", "[0]", " || a", "?.b", " = a", " ** 1", " += a"];
    let results = eval_small(units.iter().map(|u| format!("var a = {{}}; a{}", u.repeat(9000))).collect());
    for (r, unit) in results.iter().zip(units) {
        assert!(is_syntax_error(r, "expression too long"), "{unit}: {r:?}");
    }
}

#[test]
fn a_long_operator_chain_runs_on_a_small_stack() {
    // The scope analysis and the compiler read a chain of binary or logical operators with a loop. A recursive
    // compile needed 19.7 KB of stack for each link in a debug build and 0.4 KB in a release build.
    let sources = vec![
        format!("var a = 1; a{}", " + a".repeat(600)),
        format!("var n = 0; function f() {{ return ++n }} f(){}", " - f()".repeat(600)),
        format!("var a = 0; a{} || 'end'", " || a".repeat(600)),
        format!("var a = 1; a{} && 'end'", " && a * 2 + 1".repeat(600)),
        "new Function('return 1' + ' + 1'.repeat(600))()".to_string(),
    ];
    let results = eval_small(sources);
    assert_eq!(results[0], Ok("601".to_string()));
    assert_eq!(results[1], Ok("-180899".to_string()));
    assert_eq!(results[2], Ok("end".to_string()));
    assert_eq!(results[3], Ok("end".to_string()));
    assert_eq!(results[4], Ok("601".to_string()));
}

#[test]
fn a_long_chain_of_assignments_or_exponents_runs_on_a_small_stack() {
    // The parser, the scope analysis, and the compiler read a chain of assignments or of `**` with a loop. Before,
    // each link was one more level of recursion: 646 links of `=` and 661 links of `**` parsed on a thread of 512 KB
    // of a release build, and 926 and 525 links on the 2 MB thread of a debug build.
    let n = if cfg!(debug_assertions) { 3000 } else { 600 };
    let sources = vec![
        format!("var a; {}7", "a = ".repeat(n)),
        format!("var a, b = {{}}; {}7; a + b.c", "a = b.c ||= ".repeat(n / 2)),
        format!("var a = 0; {}1", "a += ".repeat(n)),
        format!("var a, b; {}[b] = [7]; a", "[a] = ".repeat(n)),
        format!("var a = null, b = {{c: 2}}; {}3; a + b.c", "a ??= b.c = a = ".repeat(n / 3)),
        format!("2 ** {}0", "1 ** ".repeat(n)),
        format!("var x = 1; function f() {{ var y = 2; return y ** {}y }} f()", "x ** ".repeat(n)),
        format!("var s = ''; function v(x) {{ s += x; return 1 }} {}v(9); s", (0..n).map(|i| format!("v({}) ** ", i % 9)).collect::<String>()),
    ];
    let results = eval_small(sources);
    let order: String = (0..n).map(|i| (i % 9).to_string()).collect::<String>() + "9";
    let expected = ["7", "14", "1", "7", "6", "2", "2", &order];
    for (i, (r, e)) in results.iter().zip(expected).enumerate() {
        assert_eq!(r.as_deref(), Ok(e), "source {i}");
    }
}

#[test]
fn a_long_access_chain_runs_on_a_small_stack() {
    // The scope analysis and the compiler read a chain of member accesses and calls, a chain of conditional
    // operators, and a comma sequence with a loop. A recursive compile needed 18 to 22 KB of stack for each link
    // in a debug build (96 links of `.b` on the 2 MB thread), and 0.4 to 0.6 KB in a release build.
    let sources = vec![
        format!("var a = {{}}; a.b = a; a{} === a", ".b".repeat(400)),
        format!("var a = []; a[0] = a; a{} === a", "[0]".repeat(400)),
        format!("var f = () => f; f{} === f", "()".repeat(400)),
        format!("var o = {{n: 0, b(x) {{ this.n += x; return this }}}}; o{}.n", ".b(2)".repeat(300)),
        format!("var a = {{}}; a.b = a; [a{} === a, null{}]", "?.b".repeat(400), "?.b.c(1)[2]".repeat(100)),
        format!("var o = {{m() {{ return o }}}}; o.c = o; o[0] = o; o{} === o", ".m(1).c[0]".repeat(150)),
        format!("var x = ({}600); x", (0..600).map(|i| format!("{i}, ")).collect::<String>()),
        format!("var x = 5; {}'none'", (0..150).map(|i| format!("x == {i} ? {i} : ")).collect::<String>()),
        // The order of the evaluation: each getter and each call adds a letter.
        format!("var s = ''; var o = {{get p() {{ s += 'p'; return o }}, m(x) {{ s += x; return o }}}}; o{}; s", ".p.m('a')['m']('b')".repeat(100)),
    ];
    let results = eval_small(sources);
    assert_eq!(results[0], Ok("true".to_string()));
    assert_eq!(results[1], Ok("true".to_string()));
    assert_eq!(results[2], Ok("true".to_string()));
    assert_eq!(results[3], Ok("600".to_string()));
    assert_eq!(results[4], Ok("true,".to_string()));
    assert_eq!(results[5], Ok("true".to_string()));
    assert_eq!(results[6], Ok("600".to_string()));
    assert_eq!(results[7], Ok("5".to_string()));
    assert_eq!(results[8], Ok("pab".repeat(100)));
}

#[test]
fn deep_statements_and_classes_run_on_a_small_stack() {
    // Compiler::stmt_inner and Compiler::class_inner only dispatch: each form is a function with #[inline(never)].
    // Before, the compile of one level of a block needed 10.9 KB of stack in a debug build (2.4 KB now), and 175
    // nested blocks on the 2 MB thread gave "nesting too deep". The parser of a debug build reaches more than 230
    // levels of each statement here; the parser of a release build reaches more than 130 levels on its 256 KB thread.
    let n = if cfg!(debug_assertions) { 200 } else { 100 };
    let labels: String = (0..n).map(|i| format!("L{i}: ")).collect();
    let sources = vec![
        format!("var s = 0; {}{}; s", "{ let a = 1; s += a; ".repeat(n), "}".repeat(n)),
        format!("var c = 0; {}c += 1000; c", "if (c++ >= 0) ".repeat(n)),
        format!("var a = 1, c = 0; {}a = 0; c", "while (a && ++c) ".repeat(n)),
        format!("var c = 0; {}c++;{} c", "do ".repeat(n), " while (false);".repeat(n)),
        format!("var c = 0; {}{}", "switch (1) { case 1: c++; ".repeat(n), "}".repeat(n)) + "; c",
        format!("var r; try {{ {}throw 0; {} }} catch (e) {{ r = e }} r", "try { ".repeat(n), "} catch (e) { throw e + 1 } ".repeat(n)),
        format!("var s = ''; try {{ {}throw 'x'; {} }} catch (e) {{ s += e }} s", "try { ".repeat(n), "} finally { s += 1 } ".repeat(n)),
        format!("var c = 0; {labels}{{ c++; break L0; c++ }} c"),
        format!("var o = {{v: 7}}; {}v", "with (o) ".repeat(n)),
        format!("var c = 0; {}c++; c", "for (var i = 0; i < 1; i++) ".repeat(n / 2)),
        format!("var c = 0; {}c++; c", "for (let k of [1]) ".repeat(n / 2)),
        format!("var c = 0; {}c++; c", "for (var k in {a: 1}) ".repeat(n / 2)),
        format!("var c = 0; {}c++; {}; c", "(class { static { c++; ".repeat(15), "} })".repeat(15)),
        format!("var C = {}Object{}; new C() instanceof Object", "(class extends ".repeat(15), " {})".repeat(15)),
        format!("{}1{}", "new (class { f = ".repeat(15), " })().f".repeat(15)),
        format!("var c = 0; {}c++{}; c", "(class { m() { ".repeat(15), " } }).prototype.m.call(); ".repeat(15)),
    ];
    let results = eval_small(sources);
    let expected = [
        n.to_string(),
        (n + 1000).to_string(),
        n.to_string(),
        "1".to_string(),
        n.to_string(),
        n.to_string(),
        "1".repeat(n) + "x",
        "1".to_string(),
        "7".to_string(),
        "1".to_string(),
        "1".to_string(),
        "1".to_string(),
        "16".to_string(),
        "true".to_string(),
        "1".to_string(),
        "1".to_string(),
    ];
    for (i, (r, e)) in results.iter().zip(&expected).enumerate() {
        assert_eq!(r.as_deref(), Ok(e.as_str()), "source {i}");
    }
}

#[test]
fn deep_functions_classes_and_loops_run_on_a_small_stack() {
    // The functions of the parser on the path of a nested function, class, or `for` statement only dispatch, and
    // Compiler::function is a sequence of steps (docs/js-engine-design.md, section 5a). Before, one level of a
    // nested function expression needed 68 KB of stack to parse in a debug build and 10 KB in a release build, and
    // one level of `for` 16 KB and 1.7 KB: 27 levels of functions and 113 levels of `for` gave "nesting too deep" on
    // the 2 MB thread of a debug test.
    let n = if cfg!(debug_assertions) { 80 } else { 25 };
    let loops = if cfg!(debug_assertions) { 300 } else { 200 };
    let sources = vec![
        format!("{}7{}", "(function(){ return ".repeat(n), " })()".repeat(n)),
        format!("{}return 7 }}{} f()", "function f() { ".repeat(n), " return f() }".repeat(n - 1)),
        format!("{}7{}", "(() => { return ".repeat(n), " })()".repeat(n)),
        format!("var f = {}7; f{}", "x => ".repeat(n), "(1)".repeat(n)),
        format!("{}7{}", "({ m() { return ".repeat(n), " } }).m()".repeat(n)),
        format!("{}7{}", "new (class { m() { return ".repeat(n), " } })().m()".repeat(n)),
        format!("var c = 0; {}c++; {}; c", "(class { static { c++; ".repeat(n), "} })".repeat(n)),
        // Not run: each construction runs the initializer of the next class in a native call.
        format!("typeof {}7{}", "(class { f = ".repeat(n), " })".repeat(n)),
        format!("var c = 0; {}c++; c", "for (let i = 0; i < 1; i++) ".repeat(loops)),
        format!("var c = 0; {}c++; c", "for (var k of [1]) ".repeat(loops)),
    ];
    let results = eval_small(sources);
    let expected = ["7", "7", "7", "7", "7", "7", &(n + 1).to_string(), "function", "1", "1"];
    for (i, (r, e)) in results.iter().zip(expected).enumerate() {
        assert_eq!(r.as_deref(), Ok(e), "source {i}");
    }
}

#[test]
fn a_script_can_catch_the_error_of_deep_source() {
    let src = format!("try {{ eval('{}') }} catch (e) {{ e.name + ': ' + e.message }}", nested("(", "1", ")", 1900));
    let function = format!("try {{ new Function('{}') }} catch (e) {{ e.name }}", nested("[", "1", "]", 1900));
    let results = eval_small(vec![src, function]);
    assert_eq!(results[0], Ok("SyntaxError: nesting too deep".to_string()));
    assert_eq!(results[1], Ok("SyntaxError".to_string()));
}

#[test]
fn source_of_usual_depth_runs_on_a_small_stack() {
    let sources = vec![
        nested("(", "1", ")", 40),
        format!("var a = {{b: 1}}; a.b{}", " + a.b".repeat(20)),
        nested("(function(){ return ", "7", " })()", 8),
        format!("var x = 5; {} 'last'", "if (x == 1) {} else ".repeat(40)),
    ];
    let results = eval_small(sources);
    assert_eq!(results[0], Ok("1".to_string()));
    assert_eq!(results[1], Ok("21".to_string()));
    assert_eq!(results[2], Ok("7".to_string()));
    assert_eq!(results[3], Ok("last".to_string()));
}

#[test]
fn deep_recursion_is_a_range_error() {
    let message = "RangeError: Maximum call stack size exceeded";
    let wrap = |body: &str| format!("{body}; try {{ run() }} catch (e) {{ e.name + ': ' + e.message }}");
    let sources = vec![
        ("a function", wrap("function run() { return run() }")),
        ("a callback of a native function", wrap("function run(n) { return [n].map(run) }")),
        ("a getter", wrap("var o = { get x() { return this.x } }; function run() { return o.x }")),
        ("toString", wrap("var o = { toString() { return '' + this } }; function run() { return '' + o }")),
        ("a constructor", wrap("class A { constructor() { new A() } } function run() { new A() }")),
        ("eval", wrap("function run() { return eval('run()') }")),
        ("a reviver", wrap("function run() { return JSON.parse('[1]', run) }")),
        ("a comparison function", wrap("function run() { return [2, 1].sort(run) }")),
        ("a chain of bound functions", wrap("var f = function() {}; for (var i = 0; i < 20000; i++) f = f.bind(null); function run() { return f() }")),
        ("`new` of a chain of bound functions", wrap("var f = function() {}; for (var i = 0; i < 20000; i++) f = f.bind(null); function run() { return new f() }")),
        ("a chain of proxies", wrap("var p = {}; for (var i = 0; i < 100000; i++) p = new Proxy(p, {}); function run() { return p.x }")),
        ("flat", wrap("var a = []; for (var i = 0; i < 100000; i++) a = [a]; function run() { return a.flat(Infinity) }")),
        ("join", wrap("var a = []; for (var i = 0; i < 100000; i++) a = [a]; function run() { return String(a) }")),
        ("a chain of iterator helpers", wrap("var it = [1].values(); for (var i = 0; i < 100000; i++) it = it.map(x => x); function run() { return [...it] }")),
    ];
    let results = eval_small(sources.iter().map(|(_, s)| s.clone()).collect());
    for (r, (what, _)) in results.iter().zip(&sources) {
        // The parser of `eval` can find the end of the stack before the call does. Then the error is a SyntaxError.
        if *what == "eval" && matches!(r.as_deref(), Ok(m) if m.starts_with("SyntaxError")) {
            continue;
        }
        assert_eq!(r.as_deref(), Ok(message), "{what}");
    }
}

#[test]
fn deep_json_is_a_range_error() {
    let sources = vec![
        "var a = []; for (var i = 0; i < 100000; i++) a = [a]; try { JSON.stringify(a) } catch (e) { e.name }".to_string(),
        "var a = {}; for (var i = 0; i < 100000; i++) a = {a}; try { JSON.stringify(a) } catch (e) { e.name }".to_string(),
        format!("try {{ JSON.parse('{}') }} catch (e) {{ e.name }}", nested("[", "", "]", 100000)),
        format!("try {{ JSON.parse('{}') }} catch (e) {{ e.name }}", nested("{\"a\":", "1", "}", 100000)),
        format!("try {{ JSON.parse('{}', (k, v) => v) }} catch (e) {{ e.name }}", nested("[", "", "]", 600)),
        // A value of usual depth converts on a small stack.
        "var a = 1; for (var i = 0; i < 30; i++) a = [1, {b: a}]; JSON.stringify(JSON.parse(JSON.stringify([a]))).length > 0".to_string(),
    ];
    let results = eval_small(sources);
    for r in &results[..5] {
        assert_eq!(r.as_deref(), Ok("RangeError"));
    }
    assert_eq!(results[5].as_deref(), Ok("true"));
}

#[test]
fn deep_regexp_is_not_a_crash() {
    let sources = vec![
        format!("new RegExp('{}').test('a')", nested("(", "a", ")", 240)),
        format!("new RegExp('{}').test('a')", nested("(?:", "a", ")*", 240)),
        format!("new RegExp('{}', 'v').test('a')", nested("[", "a", "]", 240)),
        format!("/{}/.test('a')", nested("(?=", "a", ")", 240)),
        format!("new RegExp('{}').test('aaaa')", nested("(", "a", ")", 20)),
    ];
    let results = eval_small(sources);
    for r in &results[..4] {
        // A pattern that is nested too deep for the stack is "not implemented", as it is above 250 levels.
        assert!(matches!(r, Ok(_) | Err(EngineError::Unsupported(_))), "{r:?}");
    }
    assert_eq!(results[4].as_deref(), Ok("true"));
}

#[test]
fn the_engine_works_after_the_error() {
    let r = on_stack(SMALL, || {
        let mut engine = Engine::new();
        let deep = engine.eval_script(&nested("(", "1", ")", 5000));
        let depth = engine.eval_script("var n = 0; function f() { n++; return [1].map(f) } try { f() } catch (e) {} n");
        let after = engine.eval_script("[1, 2, 3].map(x => x * 2).join()");
        (deep, depth, after)
    });
    assert!(is_syntax_error(&r.0, "nesting too deep"));
    // The stack of 256 KB has room for more than a few levels of native calls.
    let depth: u32 = r.1.expect("a number").parse().expect("a number");
    assert!(depth >= 20, "depth {depth}");
    assert_eq!(r.2.as_deref(), Ok("2,4,6"));
}

#[test]
fn a_large_stack_permits_the_count_limits() {
    // The count limits apply when the stack has room: 180 native levels, 512 levels of JSON.
    let r = on_stack(64 << 20, || {
        let mut engine = Engine::new();
        let native = engine.eval_script("var n = 0; function f() { n++; return [1].map(f) } try { f() } catch (e) {} n");
        let json = engine.eval_script("var a = []; for (var i = 0; i < 500; i++) a = [a]; JSON.parse(JSON.stringify(a)).length");
        let parse = engine.eval_script(&nested("(", "1", ")", 1900));
        (native, json, parse)
    });
    let native: u32 = r.0.expect("a number").parse().expect("a number");
    assert!((80..=180).contains(&native), "native depth {native}");
    assert_eq!(r.1.as_deref(), Ok("1"));
    assert_eq!(r.2.as_deref(), Ok("1"));
}

#[test]
fn a_thread_without_a_statement_has_the_default_budget() {
    // The thread of a test has a stack of 2 MB. The default budget is smaller, so deep input does not overflow it.
    let run = || {
        let mut engine = Engine::new();
        let deep = engine.eval_script(&nested("[", "1", "]", 100_000));
        let recursion = engine.eval_script("function f(n) { return [n].map(f) } try { f(0) } catch (e) { e.name }");
        (deep, recursion)
    };
    let r = std::thread::Builder::new().stack_size(2 << 20).spawn(run).expect("a thread").join().expect("the thread did not panic");
    assert!(is_syntax_error(&r.0, "nesting too deep"));
    assert_eq!(r.1.as_deref(), Ok("RangeError"));
}
