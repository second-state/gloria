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
fn using_declarations() {
    let d = "function d(n) { return { [Symbol.dispose]() { s += n } } }";
    assert_eq!(eval(&format!("var s = ''; {d} {{ using a = d('a'), b = d('b'); s += 'x' }} s")), "xba");
    assert_eq!(eval(&format!("var s = ''; {d} function f() {{ using a = d('a'); return s + 'r' }} f() + s")), "ra");
    assert_eq!(eval(&format!("var s = ''; {d} for (using a of [d(1), d(2)]) s += 'i'; s")), "i1i2");
    assert_eq!(eval(&format!("var s = ''; {d} try {{ using a = d('a'); throw 1 }} catch (e) {{ s += e }} s")), "a1");
    assert_eq!(
        eval("try { { using a = { [Symbol.dispose]() { throw 2 } }; throw 1 } } catch (e) { e instanceof SuppressedError && e.error + ',' + e.suppressed }"),
        "2,1"
    );
    assert_eq!(eval("try { { using a = 1 } } catch (e) { e instanceof TypeError }"), "true");
}

#[test]
fn tail_calls_in_strict_code() {
    // The depth is more than the frame limit. A call in tail position replaces the frame of the caller.
    assert_eq!(eval("'use strict'; function f(n) { return n === 0 ? 'done' : f(n - 1) } f(100000)"), "done");
    assert_eq!(eval("'use strict'; function f(n, a) { if (n === 0) return a; return f(n - 1, a + n) } f(100000, 0)"), "5000050000");
    assert_eq!(eval("function f(n) { return n === 0 ? 0 : f(n - 1) } try { f(100000) } catch (e) { e instanceof RangeError }"), "true");
    assert_eq!(eval("'use strict'; function f(n) { try { return n === 0 ? 0 : f(n - 1) } finally {} } try { f(100000) } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn generators() {
    assert_eq!(eval("function* g(){ var x = yield 1; yield x * 2 } var it = g(); it.next(); it.next(21).value"), "42");
    assert_eq!(eval("function* g(){ yield* [1, 2]; return 3 } [...g()].join()"), "1,2");
    assert_eq!(eval("var s = ''; function* g(){ try { yield 1 } finally { s += 'f' } } var it = g(); it.next(); it.return(7).value + s"), "7f");
}

#[test]
fn bigint() {
    assert_eq!(eval("typeof 1n"), "bigint");
    assert_eq!(eval("2n ** 100n"), "1267650600228229401496703205376");
    assert_eq!(eval("(-7n / 2n) + ',' + (-7n % 2n) + ',' + (-5n >> 1n) + ',' + (~5n) + ',' + (-2n & 0xffn)"), "-3,-1,-3,-6,254");
    assert_eq!(eval("var x = 0xffffffffffffffffn; x++; x.toString(16)"), "10000000000000000");
    assert_eq!(eval("[1n == 1, 1n === 1, 2n > 1.5, 1n < '2', 0n == '', 1n == true, Object.is(3n, 3n), !!0n].join()"), "true,false,true,true,true,true,true,false");
    assert_eq!(eval("try { 1n + 1 } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { +1n } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { 1n / 0n } catch (e) { e instanceof RangeError }"), "true");
    assert_eq!(eval("try { new BigInt(1) } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { BigInt(1.5) } catch (e) { e instanceof RangeError }"), "true");
    assert_eq!(eval("try { BigInt('1x') } catch (e) { e instanceof SyntaxError }"), "true");
    assert_eq!(eval("BigInt.asIntN(8, 255n) + ',' + BigInt.asUintN(8, -1n) + ',' + Number(2n ** 64n) + ',' + BigInt(1e21)"), "-1,255,18446744073709552000,1000000000000000000000");
    assert_eq!(eval("var o = Object(5n); typeof o + ',' + (o + 1n) + ',' + Object.prototype.toString.call(o)"), "object,6,[object BigInt]");
    assert_eq!(eval("var m = new Map([[10n ** 30n, 'a']]); m.get(10n ** 30n) + new Set([1n, 1n, 1]).size + [1n].includes(1n)"), "a2true");
    assert_eq!(eval("var o = {}; o[1n] = 'x'; o['1'] + `${12n}`"), "x12");
    assert_eq!(eval("try { JSON.stringify(1n) } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { Math.abs(1n) } catch (e) { e instanceof TypeError }"), "true");
    // The values stay correct after many collections.
    assert_eq!(eval("var keep = 10n ** 20n; var a = 0n; for (var i = 0; i < 300000; i++) a = a + 1n; a + keep"), "100000000000000300000");
}

#[test]
fn not_done_is_unsupported_not_syntax_error() {
    let r = Engine::new().eval_script("@dec class C {}");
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
fn proxy_traps_and_invariants() {
    assert_eq!(eval("var p = new Proxy({a: 1}, { get(t, k) { return k in t ? t[k] : 'none' } }); p.a + p.b"), "1none");
    assert_eq!(eval("var t = {}; var p = new Proxy(t, {}); p.x = 2; p[0] = 3; Object.keys(p).join() + t.x"), "0,x2");
    assert_eq!(eval("var p = new Proxy(function(a){ return a + 1 }, { apply(t, th, args) { return t(args[0]) * 2 } }); p(1)"), "4");
    // The trap must not hide a property of the target that is not configurable.
    assert_eq!(eval("var t = {}; Object.defineProperty(t, 'x', {value: 1}); var p = new Proxy(t, { has() { return false } }); try { 'x' in p } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("var r = Proxy.revocable({}, {}); r.revoke(); try { r.proxy.x } catch (e) { e instanceof TypeError }"), "true");
}

#[test]
fn deep_proxy_chain_throws_range_error() {
    assert_eq!(eval("var p = {}; for (var i = 0; i < 100000; i++) p = new Proxy(p, {}); try { p.x } catch (e) { e instanceof RangeError }"), "true");
    assert_eq!(eval("var p = function(){}; for (var i = 0; i < 100000; i++) p = new Proxy(p, {}); try { p() } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn typed_arrays_and_buffers() {
    assert_eq!(eval("var a = new Uint8Array([1, 2, 300]); a[1] = -1; a.join() + '|' + a.length"), "1,255,44|3");
    assert_eq!(eval("var a = new Float32Array(2); a['1.5'] = 7; a[5] = 7; Object.keys(a).join() + ('1.5' in a) + a[5]"), "0,1falseundefined");
    assert_eq!(eval("var b = new ArrayBuffer(8); new DataView(b).setUint16(0, 0x1234); new Uint8Array(b, 0, 2).join()"), "18,52");
    assert_eq!(eval("var a = new Float16Array([1.5, 65520]); a[0] + ',' + a[1]"), "1.5,Infinity");
    assert_eq!(eval("var a = new Int16Array([3, 1, 2]); [...a.toSorted()].join() + a.subarray(1).map(x => x * 2).join()"), "1,2,32,4");
    assert_eq!(eval("new Uint8Array([102, 111, 111]).toBase64() + Uint8Array.fromHex('0aff').join()"), "Zm9v10,255");
}

#[test]
fn resizable_and_detached_buffers() {
    let src = "var b = new ArrayBuffer(4, { maxByteLength: 8 }); var t = new Uint8Array(b); var f = new Uint8Array(b, 0, 4);
        b.resize(8); var s = t.length + ',' + f.length; b.resize(2); s += ',' + t.length + ',' + f.length;
        var c = b.transfer(); s + ',' + b.detached + ',' + t.length + ',' + c.byteLength";
    assert_eq!(eval(src), "8,4,2,0,true,0,2");
}

#[test]
fn bigint_typed_arrays_are_unsupported() {
    let r = Engine::new().eval_script("new BigInt64Array(1)");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}
/// An engine with a module loader that serves these files. The resolved name of a module is its specifier.
fn module_engine(files: &[(&str, &str)]) -> Engine {
    let files: Vec<(String, String)> = files.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(move |specifier, _referrer| match files.iter().find(|(n, _)| n == specifier) {
        Some((n, s)) => Ok((n.clone(), s.clone())),
        None => Err("no such file".into()),
    }));
    e
}

#[test]
fn module_graph_with_a_cycle() {
    let main = "import { read, bump, early, viaA } from 'b'; import * as ns from 'b'; \
                export let count = 1; export function inc() { count++; } export function fromA() { return 'hoisted'; } \
                bump(); bump(); \
                print(read()); print(early); print(viaA); print(Object.keys(ns).join()); print(ns[Symbol.toStringTag]);";
    let mut e = module_engine(&[
        // `b` runs first. It can call `fromA` (a function declaration) but must not read `count` yet.
        ("b", "import { count, inc, fromA } from 'main'; export function read() { return count; } export { inc as bump }; \
               export let early; try { count; } catch (err) { early = err.name; } export const viaA = fromA();"),
        // The engine asks the loader for `main` again when `b` imports it. The same name gives the same module.
        ("main", main),
    ]);
    e.eval_module(main, "main").unwrap();
    assert_eq!(e.take_output(), ["3", "ReferenceError", "hoisted", "bump,early,read,viaA", "Module"]);
}

#[test]
fn module_link_errors() {
    let mut e = module_engine(&[("a", "export var x;"), ("s1", "export var y = 1;"), ("s2", "export var y = 2;"), ("star", "export * from 's1'; export * from 's2';")]);
    let r = e.eval_module("import { nothing } from 'a';", "m1");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "SyntaxError"), "{r:?}");
    let r = e.eval_module("import { y } from 'star';", "m2");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "SyntaxError"), "{r:?}");
    let r = e.eval_module("import 'missing';", "m3");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "TypeError"), "{r:?}");
    let r = e.eval_module("export { a };", "m4");
    assert!(matches!(r, Err(EngineError::Parse { .. })), "{r:?}");
    let r = e.eval_module("import defer * as a from 'a';", "m5");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}

#[test]
fn top_level_await_and_evaluation_order() {
    let mut e = module_engine(&[
        ("slow", "print('slow 1'); await null; print('slow 2'); export const v = 1;"),
        ("fast", "print('fast');"),
        ("json", "{\"a\": [1, 2]}"),
    ]);
    e.eval_module("import { v } from 'slow'; import 'fast'; import data from 'json' with { type: 'json' }; print('main ' + v + data.a[1]); print(typeof import.meta);", "main").unwrap();
    assert_eq!(e.take_output(), ["slow 1", "fast", "slow 2", "main 12", "object"]);
    let r = e.eval_module("await null; throw new RangeError('late');", "throws");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "RangeError"), "{r:?}");
}

#[test]
fn dynamic_import() {
    let mut e = module_engine(&[("dep", "print('dep runs'); export default 42; export let n = 1; export function inc() { n++; }"), ("bad", "export {")]);
    e.set_script_name("script");
    e.eval_script(
        "import('dep').then(ns => { ns.inc(); print(ns.default + ns.n); return import('dep'); }).then(ns => print(ns.n)); \
         import('bad').catch(err => print(err.name)); import('missing').catch(err => print(err.name)); print('sync');",
    )
    .unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["sync", "dep runs", "SyntaxError", "TypeError", "44", "2"]);
    // In a module, with a top-level await.
    e.eval_module("const ns = await import('dep'); print(ns.n);", "main").unwrap();
    assert_eq!(e.take_output(), ["2"]);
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
