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
    let r = Engine::new().eval_script("with ({}) {}");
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
fn bigint_typed_arrays() {
    assert_eq!(eval("var a = new BigInt64Array([1n, -2n, 2n ** 63n]); a[1] = 2n ** 64n + 5n; a.join() + '|' + typeof a[0]"), "1,5,-9223372036854775808|bigint");
    assert_eq!(eval("var a = new BigUint64Array(2); a[0] = -1n; a.fill(7n, 1); a.join()"), "18446744073709551615,7");
    assert_eq!(eval("try { new BigInt64Array(1)[0] = 1 } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { new BigInt64Array(new Int8Array(1)) } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { new Int8Array(1).set(new BigInt64Array(1)) } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("var a = new BigInt64Array([3n, -1n, 2n]); a.sort().join() + a.includes(2n) + a.indexOf(3n) + a.includes(2)"), "-1,2,3true2false");
    assert_eq!(eval("var v = new DataView(new ArrayBuffer(8)); v.setBigInt64(0, -2n); v.getBigUint64(0) + ',' + v.getBigInt64(0, true) + ',' + v.getUint8(7)"), "18446744073709551614,-72057594037927937,254");
    assert_eq!(eval("var a = new BigInt64Array(1); Atomics.add(a, 0, 2n ** 63n - 1n); Atomics.add(a, 0, 2n) + ',' + Atomics.load(a, 0) + ',' + Atomics.compareExchange(a, 0, -(2n ** 63n) + 1n, 4n) + ',' + a[0]"), "9223372036854775807,-9223372036854775807,-9223372036854775807,4");
}

#[test]
fn array_species() {
    assert_eq!(eval("class A extends Array {} var a = A.of ? new A(1, 2, 3) : 0; [a.map(x => x) instanceof A, a.filter(x => x) instanceof A, a.slice(1) instanceof A, a.splice(0, 1) instanceof A, a.concat([1]) instanceof A, a.flat() instanceof A].join()"), "true,true,true,true,true,true");
    assert_eq!(eval("var a = [1, 2]; a.constructor = { [Symbol.species]: function (n) { return { length: 0, made: n } } }; a.slice(1).made + ',' + Array.isArray(a.map(x => x))"), "1,false");
    assert_eq!(eval("Array[Symbol.species] === Array"), "true");
    assert_eq!(eval("try { Array.prototype.slice.call({ length: 2 ** 32 }, 0) } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn array_element_attributes_and_holes() {
    // A change of one attribute of a dense element keeps the other attributes.
    assert_eq!(eval("var a = [1, 2, 3]; Object.defineProperty(a, '1', { configurable: false }); var d = Object.getOwnPropertyDescriptor(a, 1); [d.value, d.writable, d.enumerable, d.configurable].join()"), "2,true,true,false");
    // After a change to an accessor, a read calls the getter.
    assert_eq!(eval("var a = [1, 2, 3]; Object.defineProperty(a, '1', { get() { return 'g' } }); a[1] + Reflect.get(a, '1') + a.join()"), "gg1,g,3");
    assert_eq!(eval("var a = [1, 2, 3]; Object.defineProperty(a, 1, { get() { return 'g' }, configurable: true }); Object.defineProperty(a, 1, { value: 5 }); a[1] + Object.keys(a).join()"), "50,1,2");
    // A hole reads from the prototype chain.
    assert_eq!(eval("Array.prototype[1] = 'p'; var a = [0, , 2]; var r = a[1] + Reflect.get(a, '1') + a.at(1) + a.indexOf('p'); delete Array.prototype[1]; r"), "ppp1");
}

#[test]
fn array_copy_methods_and_from_async() {
    assert_eq!(eval("var a = [3, 1, 2]; [a.toSorted().join(''), a.toReversed().join(''), a.toSpliced(1, 1, 9, 8).join(''), a.with(-1, 7).join(''), a.join('')].join()"), "123,213,3982,317,312");
    assert_eq!(eval("[[1, 2, 3, 4, 5].copyWithin(0, 3).join(''), [1, [2]].flatMap(x => x).join(''), Object.keys(Array.prototype[Symbol.unscopables]).length].join()"), "45345,12,16");
    assert_eq!(eval("class A extends Array {} [A.of(1, 2) instanceof A, A.from('ab') instanceof A, Array.from.call(Object, { length: 1, 0: 'x' })[0]].join()"), "true,true,x");
    let mut e = Engine::new();
    e.install_test_host();
    e.eval_script("async function* g() { yield 1; yield 2 } Array.fromAsync(g(), x => x * 2).then(a => print(a.join())); Array.fromAsync([Promise.resolve(5), 6]).then(a => print(a.join()))").unwrap();
    e.run_jobs().unwrap();
    let mut out = e.take_output();
    out.sort();
    assert_eq!(out, ["2,4", "5,6"]);
}

#[test]
fn number_formats_and_math_additions() {
    assert_eq!(eval("[(2.5).toFixed(0), (1.005).toFixed(2), (-0.0000001).toFixed(2), (999.5).toFixed(0), (0).toFixed(1)].join()"), "3,1.00,-0.00,1000,0.0");
    assert_eq!(eval("[(123456).toExponential(2), (0).toExponential(), (2.5).toExponential(0), (0.00015).toExponential(), (9.99).toExponential(1)].join()"), "1.23e+5,0e+0,3e+0,1.5e-4,1.0e+1");
    assert_eq!(eval("[(123.456).toPrecision(4), (0.0000001234).toPrecision(2), (123456).toPrecision(2), (0).toPrecision(3), (99.99).toPrecision(3)].join()"), "123.5,1.2e-7,1.2e+5,0.00,100");
    assert_eq!(eval("[Math.sumPrecise([1e20, 0.1, -1e20]), Math.sumPrecise([1e308, 1e308, -1e308]), Object.is(Math.sumPrecise([]), -0), Math.f16round(1.337), Math.round(2 ** 52 + 1) - 2 ** 52].join()"), "0.1,1e+308,true,1.3369140625,1");
}

#[test]
fn uri_functions_and_other_additions() {
    assert_eq!(eval("[encodeURIComponent('a b&\u{434}'), encodeURI('http://x/a b?q=1#h'), decodeURIComponent('%D0%B4%20'), decodeURI('%23%41')].join()"), "a%20b%26%D0%B4,http://x/a%20b?q=1#h,\u{434} ,%23A");
    assert_eq!(eval("try { decodeURIComponent('%E0%80%80') } catch (e) { e instanceof URIError }"), "true");
    assert_eq!(eval("try { encodeURI('\\uD800') } catch (e) { e instanceof URIError }"), "true");
    assert_eq!(eval("var o = {}; o.__defineGetter__('x', function () { return 7 }); o.x + typeof o.__lookupGetter__('x') + typeof o.__lookupSetter__('x')"), "7functionundefined");
    assert_eq!(eval("[Error.isError(new TypeError), Error.isError({}), typeof new Error().stack, JSON.stringify(Object.groupBy([1, 2, 3], x => x % 2 ? 'odd' : 'even'))].join()"), "true,false,string,{\"odd\":[1,3],\"even\":[2]}");
    assert_eq!(eval("['a\\uD800b'.isWellFormed(), 'a\\uD800b'.toWellFormed().charCodeAt(1)].join()"), "false,65533");
    // A function in sloppy mode gives `undefined`. A function in strict mode throws.
    assert_eq!(eval("function f() {} function g() { 'use strict' } var r = String(f.caller); try { g.caller } catch (e) { r += e instanceof TypeError } r"), "undefinedtrue");
}
