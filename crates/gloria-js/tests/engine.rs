//! End-to-end engine tests: source goes in, the value of the last expression comes out.

use gloria_js::{Engine, EngineError};

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn arithmetic_and_strings() {
    assert_eq!(eval("1 + 2 * 3"), "7");
    assert_eq!(eval("'a' + 1 + 2"), "a12");
    assert_eq!(eval("0.1 + 0.2"), "0.30000000000000004");
    assert_eq!(eval("typeof null + typeof undefined"), "objectundefined");
}

#[test]
fn functions_and_closures() {
    assert_eq!(eval("function fib(n){ return n < 2 ? n : fib(n-1) + fib(n-2) } fib(20)"), "6765");
    assert_eq!(eval("function mk(){ var n = 0; return function(){ return ++n } } var f = mk(); f(); f()"), "2");
    assert_eq!(eval("var fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()"), "0,1,2");
}

#[test]
fn objects_and_classes() {
    assert_eq!(eval("var o = { a: 1, get b(){ return this.a + 1 } }; o.b"), "2");
    assert_eq!(eval("class A { constructor(x){ this.x = x } get y(){ return this.x * 2 } } class B extends A { get y(){ return super.y + 1 } } new B(4).y"), "9");
    assert_eq!(eval("var {a, b: [c, d = 5]} = {a: 1, b: [2]}; a + c + d"), "8");
}

#[test]
fn exceptions() {
    assert_eq!(eval("var s = ''; try { try { throw 1 } finally { s += 'f' } } catch (e) { s += e } s"), "f1");
    assert_eq!(eval("try { null.x } catch (e) { e instanceof TypeError }"), "true");
    assert!(matches!(Engine::new().eval_script("throw new RangeError('x')"), Err(EngineError::Thrown { .. })));
}

#[test]
fn generators() {
    assert_eq!(eval("function* g(){ var x = yield 1; yield x * 2 } var it = g(); it.next(); it.next(21).value"), "42");
    assert_eq!(eval("function* g(){ yield* [1, 2]; return 3 } [...g()].join()"), "1,2");
    assert_eq!(eval("var s = ''; function* g(){ try { yield 1 } finally { s += 'f' } } var it = g(); it.next(); it.return(7).value + s"), "7f");
}

#[test]
fn not_done_is_unsupported_not_syntax_error() {
    let r = Engine::new().eval_script("/a/");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}

#[test]
fn step_limit_stops_a_loop() {
    let mut e = Engine::new();
    e.set_step_limit(10_000);
    assert!(matches!(e.eval_script("for(;;){}"), Err(EngineError::StepLimit)));
}

#[test]
fn async_functions_and_promises() {
    let mut e = Engine::new();
    e.install_test_host();
    e.eval_script("async function f(x){ var y = await x; return y * 2 } f(21).then(v => print('r' + v)); print('sync')").unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["sync", "r42"]);
}

#[test]
fn with_statement() {
    assert_eq!(eval("var o = {x: 1}; var x = 5; with (o) { x = 2; var y = x + 1 } o.x + ',' + x + ',' + y"), "2,5,3");
    assert_eq!(eval("var o = {f(){ return this === o }}; with (o) { f() }"), "true");
    assert_eq!(eval("var o = {x: 1}; with (o) { typeof x + typeof nope + delete x + ('x' in o) }"), "numberundefinedtruefalse");
    assert_eq!(eval("var o = {x: 1, [Symbol.unscopables]: {x: true}}; var x = 9; with (o) { x }"), "9");
    assert_eq!(eval("var o = {x: 1}; var f; with (o) { f = function(){ return x } } o.x = 7; f()"), "7");
    assert_eq!(eval("function g(a){ with ({a: 2}) { a += 1; return a } } g(10)"), "3");
    assert_eq!(eval("var o = {x: 1}; var x = 0; with (o) { x = (delete o.x, 4) } o.x + ',' + x"), "4,0");
    assert_eq!(eval("try { with (null) {} } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("function f(){ var y = 'outer', s; try { with ({y: 'with'}) { return s } } finally { s = y; g = s } } var g; f(); g"), "outer");
    assert_eq!(eval("var keys = 'outer'; with ([]) { keys }"), "outer");
}

#[test]
fn direct_eval_sees_the_scope_of_the_caller() {
    assert_eq!(eval("function f(a){ var b = 2; let c = 3; return eval('a + b + c') } f(1)"), "6");
    assert_eq!(eval("function f(){ var x = 1; eval('x = 5'); return x } f()"), "5");
    assert_eq!(eval("function f(){ eval('var x = 3'); return x + ',' + delete x + ',' + typeof x } f()"), "3,true,undefined");
    assert_eq!(eval("function f(){ 'use strict'; eval('var x = 3'); return typeof x } f()"), "undefined");
    assert_eq!(eval("function f(){ return eval('this') } var o = {f}; o.f() === o"), "true");
    assert_eq!(eval("function f(){ return (() => eval('arguments[0] + typeof new.target'))() } f(4)"), "4undefined");
    assert_eq!(eval("function f(){ return eval('(function(){ return x })') } var x = 1; f()()"), "1");
    assert_eq!(eval("function f(){ var g = eval('var q = 8; (function(){ return q })'); return g() } f()"), "8");
    assert_eq!(eval("function f(){ let x; try { eval('var x') } catch (e) { return e instanceof SyntaxError } } f()"), "true");
    assert_eq!(eval("function f(){ try { throw 1 } catch (e) { eval('var e = 2'); return e } } f()"), "2");
    assert_eq!(eval("class A { #p = 4; m(){ return eval('this.#p') } } new A().m()"), "4");
    assert_eq!(eval("class A { m(){ return 1 } } class B extends A { m(){ return eval('super.m() + 1') } } new B().m()"), "2");
    assert_eq!(eval("class A { constructor(){ this.a = 1 } } class B extends A { constructor(){ eval('super()'); } } new B().a"), "1");
    assert_eq!(eval("class A { constructor(){ this.a = 1 } } class B extends A { constructor(){ (() => super())(); } } new B().a"), "1");
    assert_eq!(eval("eval('var gv = 1'); delete gv"), "true");
    assert_eq!(eval("var e = eval; function f(){ var x = 1; return e('typeof x') } f()"), "undefined");
    assert_eq!(eval("function f(){ eval('{ function g(){ return 1 } }'); return g() } f()"), "1");
    assert_eq!(eval("function f(){ eval('eval(\"var z = 4\")'); return z } f()"), "4");
    assert_eq!(eval("function f(){ try { eval('super.x') } catch (e) { return e instanceof SyntaxError } } f()"), "true");
    assert_eq!(eval("try { eval('new.target') } catch (e) { e instanceof SyntaxError }"), "true");
    assert_eq!(eval("function f(){ var x = 'local'; return eval(...['x']) } var x = 'global'; f()"), "local");
    assert_eq!(eval("function f(){ var eval = function(s){ return 'mine:' + s }; return eval('x') } f()"), "mine:x");
    assert_eq!(eval("function f(a = eval('var a')){} try { f() } catch (e) { e instanceof SyntaxError }"), "true");
    assert_eq!(eval("function f(){ eval('if (true) function g(){ return 2 }'); return g() } f()"), "2");
    assert_eq!(eval("function f(){ eval('{ let g = 1; { function g(){} } }'); return typeof g } f()"), "undefined");
    assert_eq!(eval("let gl = 1; try { eval('var gl') } catch (e) { e instanceof SyntaxError }"), "true");
}

#[test]
fn mapped_arguments() {
    assert_eq!(eval("function f(a){ arguments[0] = 2; return a } f(1)"), "2");
    assert_eq!(eval("function f(a){ a = 3; return arguments[0] } f(1)"), "3");
    assert_eq!(eval("function f(a){ 'use strict'; a = 3; return arguments[0] } f(1)"), "1");
    assert_eq!(eval("function f(a, b){ b = 3; return arguments[1] } f(1)"), "undefined");
    assert_eq!(eval("function f(a){ delete arguments[0]; arguments[0] = 5; return a } f(1)"), "1");
    assert_eq!(eval("function f(a){ Object.defineProperty(arguments, '0', {writable: false}); a = 9; return arguments[0] } f(1)"), "1");
}
