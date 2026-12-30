//! The functions of a script of a page compile at their first call (docs/js-engine-design.md, section 5, "Functions
//! that compile at the first call").

use gloria_js::{Engine, EngineError};

fn run(e: &mut Engine, script: &str) -> String {
    e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"))
}

/// A script with `n` functions. Each one has a loop, some calls, and some literals.
fn library(n: usize) -> String {
    let one = |i: usize| format!("function part{i}(a, b) {{ var out = []; for (var i = 0; i < a.length; i++) {{ if (a[i] !== b) out.push({{ at: i, text: 'x' + a[i], size: a[i].length * {i} }}); }} return out.concat(b.slice(1)); }}\n");
    (0..n).map(one).collect()
}

#[test]
fn a_function_that_no_code_calls_has_no_code() {
    let mut e = Engine::new();
    run(&mut e, &library(1000));
    let before = e.vm().heap_parts();
    assert!(before.waiting_count >= 1000, "{}", before.waiting_count);
    assert!(before.code < 300_000, "{}", before.code);
    assert_eq!(run(&mut e, "part7(['ab', 'c'], ['c', 'd']).length"), "3");
    let after = e.vm().heap_parts();
    assert_eq!(before.waiting_count - after.waiting_count, 1);
    // The second call and another closure of the same function use the same code.
    run(&mut e, "function make() { return function (a) { return a + a + a + a + a + a + a + a; }; } make()(1);");
    let one = e.vm().heap_parts();
    run(&mut e, "0; make()(2); make()(3);");
    assert!(e.vm().heap_parts().code - one.code < 400);
}

#[test]
fn a_syntax_error_shows_before_the_script_runs() {
    for body in ["return 1 +;", "let a; let a;", "break;", "var super;", "return /(/;", "class A { m() { this.#x; } }"] {
        let mut e = Engine::new();
        let r = e.eval_script(&format!("globalThis.ran = true; function never(a, b) {{ if (a) {{ b(a, 'a long text'); }} {body} }}"));
        assert!(matches!(r, Err(EngineError::Parse { .. })), "{body}: {r:?}");
        assert_eq!(run(&mut e, "typeof ran"), "undefined");
    }
}

/// Each line is a script with its result. The functions have more than 40 bytes of text.
const SAME: &[(&str, &str)] = &[
    // Code that is not strict.
    ("function f() { var text = 'a text to make the function long'; return this === globalThis; } f()", "true"),
    ("function f(a, a) { var text = 'a text to make the function long'; return a; } f(1, 2)", "2"),
    ("function f(a) { arguments[0] = 'mapped'; return a + ' and some more text for the function'.slice(0, 0); } f(1)", "mapped"),
    ("function f(o) { with (o) { return (function () { return inner + 'some more text here'.length; })(); } } f({ inner: 1 })", "20"),
    ("function f() { implicit = 'a text to make the function long'.length; } f(); implicit", "32"),
    ("var f = function me() { me = 1; return typeof me + 'a text to make the function long'.slice(32); }; f()", "function"),
    ("function f() { { function g() { return 'from the block'; } } return g() + ' and some more text here'.slice(24); } f()", "from the block"),
    ("function f() { return 010 + 0 * 'a text to make the function long'.length; } f()", "8"),
    ("function f(yield_, await, let) { var yield = await + let; return yield + 0 * 'a long text here'.length; } f(0, 1, 2)", "3"),
    ("function f(a) { 'use strict'; arguments[0] = 'mapped'; return [a, this].join() + 'some text'.slice(9); } f(1)", "1,"),
    // A direct `eval`.
    ("function f(a) { var b = 2; return (function () { return eval('a + b') + 0 * 'a long text here'.length; })(); } f(1)", "3"),
    ("function f(a) { eval('var b = 5'); return (function () { return a + b + 0 * 'a long text here'.length; })(); } f(1)", "6"),
    // The variables of the functions around the function.
    ("function f(a) { let n = 0; return { up() { n += a; return 'a long text here' && n; }, get() { return n + 0 * 'a long text'.length; } }; } var o = f(3); o.up(); o.up(); o.get()", "6"),
    ("function f() { const c = 1; return function () { try { c = 2; } catch (e) { return e.name + c + 'a long text here'.slice(16); } }; } f()()", "TypeError1"),
    ("function f() { const g = () => { return late + 0 * 'a long text here'.length; }; try { g(); } catch (e) { var r = e.name; } let late = 4; return r + g(); } f()", "ReferenceError4"),
    ("var fs = []; for (let i = 0; i < 3; i++) fs.push(function () { return i++ + 0 * 'a long text here for it'.length; }); fs[1](); [fs[0](), fs[1](), fs[2]()].join()", "0,2,2"),
    ("function f() { return (() => { return [this.x, arguments.length, new.target === undefined, 'a text'.length].join(); })(); } f.call({ x: 9 }, 1, 2)", "9,2,true,6"),
    ("function f(a, b = () => { return a + 0 * 'a long text here for the default'.length; }) { var c = 2; return b() + c; } f(1)", "3"),
    // Classes.
    ("class A { #p = 1; #m() { return this.#p + 0 * 'a long text here for it'.length; } static t(a) { return #p in a && a.#m() + 0 * 'a long text'.length; } } A.t(new A())", "1"),
    ("class A { constructor(a) { this.a = a; this.text = 'a long text here for it'; } m() { return this.a; } } class B extends A { constructor() { const go = () => { super('from the super class'); return 1; }; go(); } m() { return (() => { return super.m() + '!' + 'a long text'.slice(11); })(); } } new B().m()", "from the super class!"),
    ("class A { constructor() { this.text = 'a long text here for the class'; } } A.toString()", "class A { constructor() { this.text = 'a long text here for the class'; } }"),
    ("class A { static x = () => { return this.name + 'a long text here for the class'.slice(30); }; static { this.y = function () { return 'a long text here for the class'.length; }; } } A.x() + A.y()", "A30"),
    ("var o = { get a() { return this.b + 'a long text here for it'.slice(23); }, set a(v) { this.b = v + 'a long text here for it'.slice(23); }, ['k' + 1]() { return super.toString === Object.prototype.toString; } }; o.a = 5; o.a + o.k1()", "5true"),
    // Generators and async functions.
    ("function* f(n) { while (n) { yield n--; } return 'a long text here for the generator'; } [...f(3)].join()", "3,2,1"),
    ("var log = []; async function f(a) { log.push(a); await null; log.push('a long text here'.length); } f(1); log.join()", "1"),
    // An arrow function without braces ends where the first parse ended it.
    ("for (var f = a => a.first.second.third.fourth.fifth.sixth, r = 1; r < 1;); f({ first: { second: { third: { fourth: { fifth: { sixth: 6 } } } } } })", "6"),
    ("var a = 'k', list = []; for (var x in { k: 1 }) list.push(b => { return x in b && 'a long text here'.length; }); list[0]({ k: 2 })", "16"),
    ("var f = (a, b) => a.length > 3 ? a.slice(0, 3) + b : a\n+ b + 'a long text'.slice(11), g = 2; f('abcd', 'e') + g", "abce2"),
    // The properties of the function.
    ("function f(a, b, c = 1) { return 'a long text here for the function'; } [f.name, f.length, f.toString().length, 'prototype' in f].join()", "f,2,71,true"),
    // A call where the function is.
    ("(function (a) { return a + 0 * 'a long text here for the function'.length; })(4)", "4"),
    ("(function () { return this.x + 0 * 'a long text here for the function'.length; }).call({ x: 4 })", "4"),
    ("new (function (a) { this.x = a + 0 * 'a long text here for the function'.length; })(4).x", "4"),
    ("new Function('a', 'b', 'return a + b + 0 * \"a long text here for it\".length')(1, 2)", "3"),
    ("(0, eval)('(function (a) { return a + \"\\ud800 a long text here for the function\"; })')('x').charCodeAt(1)", "55296"),
    ("(0, eval)('(function (a) { return 0 * a; })\\n<!-- a comment of a script')(1)", "0"),
];

#[test]
fn the_result_is_the_result_of_a_compile_at_once() {
    for (script, result) in SAME {
        assert_eq!(run(&mut Engine::new(), script), *result, "{script}");
    }
}

#[test]
fn the_functions_of_a_module_wait_too() {
    let mut e = Engine::new();
    // In a module, `<!--` is not a comment: `a < !(--b)`.
    let text = "let n = 1; export function next(a, b) { n += 1; return [n, a<!--b, typeof next, 'a long text'.length].join(); } export default function me(a) { return next(a, 1) + import.meta.nothing; } globalThis.result = [next(0, 1), me(5)].join('|');";
    e.eval_module(text, "main").unwrap();
    assert_eq!(run(&mut e, "result"), "2,true,function,11|3,false,function,11undefined");
}

#[test]
fn an_error_has_the_position_of_the_text() {
    let mut e = Engine::new();
    e.set_script_origin("https://a.test/app.js", 0, 0);
    run(&mut e, "\n\nfunction bad(a) {\n  var text = 'a long text here for the function';\n  return a.b.c;\n}");
    let stack = run(&mut e, "try { bad({}); } catch (e) { e.stack; }");
    assert!(stack.contains("at bad (https://a.test/app.js:5:14)"), "{stack}");
}

#[test]
fn a_first_call_with_little_stack_gives_a_range_error() {
    let mut e = Engine::new();
    let script = "function deep(n) { try { return deep(n + 1); } catch (e) { return late(n) + '|' + e.name; } }
        function late(n) { var text = 'a long text here for the function'; return typeof n; }
        var first; try { first = deep(0); } catch (e) { first = e.name; } first + ' ' + late(1)";
    let r = run(&mut e, script);
    assert!(r.ends_with(" number") && r.contains("RangeError"), "{r}");
}

/// The second parse of a function reads only the tokens of the functions in it. These texts are the ones where the
/// token before a `/` does not tell if a regular expression starts.
#[test]
fn the_second_parse_finds_the_same_functions() {
    let texts = [
        "function f(a, b) { return function g(x) { if (x) /}/.test(a); var c = {} / 2 / b; { } /[/}]'/g.exec(b); return x++ / 2 / a; }; }",
        "function f(a, b) { return function g(x) { while (x) /[}]/.test(a) && x--; return a ? `${b / 2}}${/}`/.source}` : x / /}/.length / b; }; }",
        "function f(a) { return function g(yield, await, async) { var let = yield / await / async; return let + a + of; }; }",
        "function f(a) { return function g(x) { return (eval)(x) + a.eval(x) + 'some more text'; }; }",
        "function f(a) { return function g(x) { 'use strict'; return this + a + 'some more text here'; }; }",
        "function f(a) { return [function () { return 'a text that is long enough' + a; }(), (() => { return 'a text that is long enough' + a; })()]; }",
        "function f(a) { return class { static #p = /}/; get [a / 2 / 1]() { return this.#p + a + 'some more text here'; } accessor q = 1; }; }",
        "function f(a) { return async function* (x) { for await (const y of x) yield /}/ / a; await /}/; return new.target / a / 1; }; }",
        "function f(a) { return function g() { return \\u0061 + a\\u0062 + 'some more text here'; }; }",
    ];
    let mut skipped = 0;
    for text in texts.into_iter().chain(SAME.iter().map(|s| s.0)) {
        // The texts are correct scripts.
        gloria_js::parser::parse_script(text, false).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        skipped += gloria_js::parser::check_second_parse(text, false).unwrap_or_else(|e| panic!("{text}: {e}"));
    }
    assert!(skipped >= 12, "{skipped}");
}

/// Functions in functions: each first call reads the text of the functions in the function again. The steps count it.
#[test]
fn the_second_parses_count_steps() {
    let depth = 60;
    let script = format!("{}'{}'{}", "(0, () => { return ".repeat(depth), "x".repeat(20_000), "; })()".repeat(depth));
    let mut e = Engine::new();
    assert_eq!(run(&mut e, &format!("{script}.length")), "20000");
    assert!(e.vm().steps > 20_000 * depth as u64, "{}", e.vm().steps);
    e.set_step_limit(20_000 * depth as u64 / 2);
    assert!(matches!(e.eval_script(&script), Err(EngineError::StepLimit)));
}

/// A function that cannot wait compiles with the functions in it, and the parser reads their text one time.
#[test]
fn functions_that_cannot_wait_do_not_read_the_text_for_each_level() {
    let depth = 40;
    let text = "name += 1; ".repeat(100_000);
    // Not a direct `eval`, but the second parse does not know this. And functions in a default value.
    let names = format!("var f = {}eval; {text}{};", "() => { return () => { ".repeat(depth), "} }".repeat(depth));
    let defaults = format!("var f = () => {{ return (a = {}a; {text}{}) => a; }};", "() => { return () => { ".repeat(depth), "} }".repeat(depth));
    for script in [names, defaults] {
        let mut e = Engine::new();
        let start = std::time::Instant::now();
        run(&mut e, &script);
        let load = start.elapsed();
        let start = std::time::Instant::now();
        assert_eq!(run(&mut e, "typeof f()"), "function");
        assert!(start.elapsed() < load * 10, "{:?} {load:?}", start.elapsed());
    }
}
