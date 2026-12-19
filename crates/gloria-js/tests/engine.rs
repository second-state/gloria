//! End-to-end engine tests: source goes in, the value of the last expression comes out.

use gloria_js::{Engine, EngineError, ModuleData};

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
    // All syntax is implemented. The example is a limit of the engine.
    let r = Engine::new().eval_script(&format!("/{}{}/", "(".repeat(251), ")".repeat(251)));
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}

#[test]
fn decorators_are_called_in_order() {
    let pre = "var log = []; function d(n) { log.push('eval ' + n); return (v, c) => { log.push(n + ' ' + c.kind + ' ' + String(c.name) + ' ' + c.static + ' ' + c.private + ' ' + typeof v); } }";
    // The decorators of an element are evaluated before its key. They are called last first: static elements that
    // are not fields, then those of the instance, then static fields, then instance fields, then the class.
    let src = format!(
        "{pre} function k(n) {{ log.push('key ' + n); return n; }} \
         @d(1) @d(2) class C {{ @d(3) [k('f')] = 1; @d(4) m() {{}} @d(5) static s = 2; @d(6) static get #g() {{ return 1; }} @d(7) accessor a = 3; @d(8) set [k('t')](v) {{}} }} \
         log.join('|')"
    );
    assert_eq!(
        eval(&src),
        "eval 1|eval 2|eval 3|key f|eval 4|eval 5|eval 6|eval 7|eval 8|key t|\
         6 getter #g true true function|4 method m false false function|7 accessor a false false object|8 setter t false false function|\
         5 field s true false undefined|3 field f false false undefined|2 class C undefined undefined function|1 class C undefined undefined function"
    );
    // The value is the element. The class is complete, but its name is not initialized.
    assert_eq!(eval("var r = []; class C { @((v, c) => { r.push(v) }) m() {} @((v, c) => { r.push(Object.keys(v) + typeof v.get + typeof v.set) }) static accessor x; } [r[0], r[1] === C.prototype.m]"), "get,setfunctionfunction,true");
    assert_eq!(eval("var r; var D = @(v => { r = v }) class {}; (r === D) + D.name"), "trueD");
    assert_eq!(eval("var r = 0; class C { static m() { return C; } @((v) => { try { C.m(); } catch (e) { r = e.name } }) x; } r"), "ReferenceError");
    assert_eq!(eval("try { @(() => 1) class C {} } catch (e) { e.name }"), "TypeError");
    assert_eq!(eval("try { class C { @(() => 1) accessor x } } catch (e) { e.name }"), "TypeError");
    assert_eq!(eval("try { @(1) class C {} } catch (e) { e.name }"), "TypeError");
    assert_eq!(eval("var o = { d() { return this } }; var t = 1; @(o.d(), function () { 'use strict'; t = this }) class C {} t"), "undefined");
    // Private elements: the name is the description, and the value is the function that the class installs.
    assert_eq!(
        eval("var r = []; class C { @((v, c) => { r.push(c.name + typeof v.get) }) accessor #a = 1; @((v, c) => { r.push(c.name + typeof v) }) #m() {} @((v, c) => { r.push(v) }) static #s() {} static t() { return r[0] === C.#s } } r[0] = C.t(); r.join()"),
        "true,#afunction,#mfunction"
    );
    assert_eq!(eval("function* g() { @(yield) class C { @(yield) m() {} } return C } var it = g(), d = () => {}; it.next(); it.next(d); it.next(d).value.name"), "C");
}

#[test]
fn auto_accessors() {
    assert_eq!(eval("class C { accessor x = 1; accessor y; static accessor z = 3; accessor #p = 4; get p() { return this.#p } set p(v) { this.#p = v } } var c = new C; c.x = c.x + 10; c.p += 1; [c.x, c.y, C.z, c.p, Object.keys(c).length]"), "11,,3,5,0");
    assert_eq!(eval("class C { accessor x = 1 } var d = Object.getOwnPropertyDescriptor(C.prototype, 'x'); [typeof d.get, typeof d.set, d.enumerable, d.configurable, d.get.name, d.set.name, d.set.length]"), "function,function,false,true,get x,set x,1");
    // The key is evaluated one time. The initializers run in the order of the fields.
    assert_eq!(eval("var n = 0, log = []; class C { a = log.push('a'); accessor [(n++, 'k')] = log.push('k'); b = log.push('b'); } new C; n + log.join('')"), "1akb");
    assert_eq!(eval("var k = 'key'; class C { accessor [k] = function () {}; static accessor [k] = class {}; accessor n = () => {}; accessor #p = function () {}; p() { return this.#p.name } } var c = new C; [c.key.name, C.key.name, c.n.name, c.p()]"), "key,key,n,#p");
    assert_eq!(eval("class C { static accessor x = 1 } class D extends C {} try { D.x } catch (e) { e.name }"), "TypeError");
    assert_eq!(eval("class C { accessor x = 1 } try { C.prototype.x } catch (e) { e.name }"), "TypeError");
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
    // A function in sloppy mode that is not active gives `null`. A function in strict mode throws.
    assert_eq!(eval("function f() {} function g() { 'use strict' } var r = String(f.caller); try { g.caller } catch (e) { r += e instanceof TypeError } r"), "nulltrue");
}

#[test]
fn caller_of_a_sloppy_function() {
    // The function that made the call.
    assert_eq!(eval("function f() { return f.caller } function g() { return f() } [g() === g, f(), f.caller].join()"), "true,,");
    assert_eq!(eval("function f() { return arguments.callee.caller } function g() { return f() } g() === g"), "true");
    // A call through `apply` or `call` gives the function that called `apply`.
    assert_eq!(eval("function f() { return f.caller } function g() { return f.apply(this, arguments) === g && f.call(null) === g } g()"), "true");
    // Recursion: the newest call counts.
    assert_eq!(eval("function f(n) { return n ? f(n - 1) : f.caller } function g() { return f(2) } g() === f"), "true");
    // A strict caller is never the value.
    assert_eq!(eval("function f() { return f.caller } function g() { 'use strict'; return f() } String(g())"), "null");
    assert_eq!(eval("function f() { return f.caller } class C { m() { return f() } } String(new C().m())"), "null");
    // A function of another realm is never the value, and a function never gets the function of a realm that
    // called it through a ShadowRealm.
    assert_eq!(eval("var r = new ShadowRealm(); var f = r.evaluate('(function f(){ return typeof f.caller + String(f.caller) })'); function g() { return f() } g()"), "objectnull");
    // The property is an own data property that a script cannot change.
    assert_eq!(eval("function f() {} var d = Object.getOwnPropertyDescriptor(f, 'caller'); [d.value, d.writable, d.enumerable, d.configurable, f.hasOwnProperty('caller')].join()"), ",false,false,false,true");
    // A definition that succeeds makes the value constant (the invariants of [[GetOwnProperty]]).
    assert_eq!(eval("function f() { return f.caller } function g() { return f() } var ok = Reflect.defineProperty(f, 'caller', { writable: false, configurable: false }); [ok, String(g()), Reflect.defineProperty(f, 'caller', { value: 1 })].join()"), "true,null,false");
}

/// An engine with a module loader that serves these files. The resolved name of a module is its specifier.
fn module_engine(files: &[(&str, &str)]) -> Engine {
    let files: Vec<(String, String)> = files.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(move |specifier, _referrer| match files.iter().find(|(n, _)| n == specifier) {
        Some((n, s)) => Ok((n.clone(), s.clone().into())),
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
    // "Not implemented" in a module is not a syntax error.
    let r = e.eval_module(&format!("/{}{}/;", "(".repeat(251), ")".repeat(251)), "m5");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}

#[test]
fn import_in_eval_code_has_the_referrer_of_its_module() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let mut e = Engine::new();
    e.set_module_loader(Box::new(move |specifier, referrer| {
        log.borrow_mut().push(format!("{specifier} from {referrer}"));
        let source = match specifier {
            "dep" => "export function load() { return eval(\"import('x')\"); } \
                      export const made = new Function(\"return import('y')\"); (0, eval)(\"import('z')\");",
            _ => "",
        };
        Ok((specifier.to_string(), source.to_string().into()))
    }));
    e.set_script_name("script");
    e.eval_module("import { load, made } from 'dep'; load(); made();", "main").unwrap();
    assert_eq!(*seen.borrow(), ["dep from main", "z from dep", "x from dep", "y from dep"]);
}

#[test]
fn source_phase_imports() {
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(|specifier, _referrer| match specifier {
        "wasm" => Ok(("wasm".into(), ModuleData::HostSource { class_name: "Wasm".into() })),
        "js" => Ok(("js".into(), String::from("export let a = 1;").into())),
        "again" => Ok(("again".into(), String::from("import source s from 'wasm'; export { s };").into())),
        _ => Err("no such file".into()),
    }));
    // A JavaScript module has no module source object. The link step fails.
    let r = e.eval_module("import source s from 'js';", "m1");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "SyntaxError"), "{r:?}");
    let main = "import source s from 'wasm'; import { s as t } from 'again'; \
                print(Object.prototype.toString.call(s)); print((s === t) + ' ' + (s === await import.source('wasm'))); \
                try { await import.source('js'); } catch (err) { print(err.name); }";
    e.eval_module(main, "m2").unwrap();
    assert_eq!(e.take_output(), ["[object Wasm]", "true true", "SyntaxError"]);
}

#[test]
fn import_defer_evaluates_at_first_read() {
    let mut e = module_engine(&[
        ("dep", "print('dep runs'); export let x = 1; export function then() {}"),
        ("tla", "print('tla 1'); await null; print('tla 2');"),
        ("uses_tla", "import 'tla'; print('uses_tla runs'); export let z = 3;"),
    ]);
    let main = "import defer * as ns from 'dep'; import defer * as u from 'uses_tla'; import * as eager from 'dep'; \
                print('main'); print(ns[Symbol.toStringTag]); print(typeof ns.then + ('then' in ns) + (ns === eager)); \
                try { ns.other = 1; } catch (e) {} print(ns.x); print(Object.keys(ns).join()); print(u.z);";
    // The module with a top-level `await` runs before `main`. The other deferred modules run at the first read.
    // But `dep` has an ordinary import too, thus it runs before `main`, at the position of that import.
    e.eval_module(main, "main").unwrap();
    assert_eq!(e.take_output(), ["tla 1", "dep runs", "tla 2", "main", "Deferred Module", "undefinedfalsefalse", "1", "x", "uses_tla runs", "3"]);
}

#[test]
fn import_defer_errors_and_dynamic_form() {
    let mut e = module_engine(&[
        ("throws", "throw new RangeError('bad');"),
        ("self", "import defer * as me from 'self'; export let err; try { me.err; } catch (e) { err = e.name; }"),
        ("dep", "print('dep runs'); export let v = 5;"),
    ]);
    // A module cannot evaluate itself through its deferred namespace object. An evaluation error is thrown at each read.
    let main = "import defer * as t from 'throws'; import { err } from 'self'; print(err); \
                let a, b; try { t.x; } catch (e) { a = e; } try { t.x; } catch (e) { b = e; } \
                print((a instanceof RangeError) + ' ' + (a === b));";
    e.eval_module(main, "main").unwrap();
    assert_eq!(e.take_output(), ["TypeError", "true true"]);
    e.eval_module("const ns = await import.defer('dep'); print('loaded'); print(ns.v);", "main2").unwrap();
    assert_eq!(e.take_output(), ["loaded", "dep runs", "5"]);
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
    // The same file as a text module is a different module. It does not run.
    e.eval_module("import text from 'fast' with { type: 'text' }; import * as ns from 'json' with { type: 'text' }; print(text); print(ns.default.length);", "text").unwrap();
    assert_eq!(e.take_output(), ["print('fast');", "13"]);
    // A bytes module gives the bytes of the file on an immutable buffer.
    e.eval_module("import b from 'fast' with { type: 'bytes' }; print(b.length + ' ' + b[0] + ' ' + b.buffer.immutable);", "bytes").unwrap();
    assert_eq!(e.take_output(), ["14 112 true"]);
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

#[test]
fn annex_b_strings() {
    assert_eq!(eval("'x'.bold() + 'y'.anchor('a\"b') + 'z'.fontsize(3)"), "<b>x</b><a name=\"a&quot;b\">y</a><font size=\"3\">z</font>");
    assert_eq!(eval("String.prototype.trimLeft === String.prototype.trimStart && ' a '.trimRight() === ' a'"), "true");
    assert_eq!(eval("escape('a b\\u00e9\\u4e2d@') + unescape('%41%u4E2D%zz%u12')"), "a%20b%E9%u4E2D@A\u{4e2d}%zz%u12");
    assert_eq!(eval("var G = Object.getPrototypeOf(async function(){}).constructor; typeof new G('await 1') + G.name"), "functionAsyncFunction");
}

#[test]
fn binding_resolution_order() {
    // A closure from the initializer of a `for` loop keeps the variables of the initializer.
    assert_eq!(eval("var a, b; for (let x = 1, _ = a = () => x; !b; ) { x = 2; b = () => x; } '' + a() + b()"), "12");
    // A `var` with the name of the function expression hides the name.
    assert_eq!(eval("(function n() { var n; return typeof n })()"), "undefined");
    // A name in parentheses does not give its name to a function.
    assert_eq!(eval("var f, g; (f) = function () {}; g = function () {}; f.name + '|' + g.name"), "|g");
    // Strict code finds the binding before it evaluates the value.
    assert_eq!(eval("'use strict'; var r; try { nope = (this.nope = 5); } catch (e) { r = e.name } r + this.nope"), "ReferenceError5");
    // A `var` in a `with` statement finds the binding before it evaluates the initializer.
    assert_eq!(eval("var o = { v: 1 }; with (o) { var v = delete o.v; } o.v + ' ' + v"), "true undefined");
    assert_eq!(eval("var log = []; var p = new Proxy({ q: 0 }, { has(t, k) { log.push(k); return k in t } }); with (p) { q = 1; } log.join()"), "q,q");
}

#[test]
fn lone_surrogate_in_evaluated_source() {
    // The source text of `eval` and of the Function constructor is a JavaScript string. It can contain a lone surrogate.
    let s = "var hi = String.fromCharCode(0xD800), fffd = String.fromCharCode(0xFFFD);";
    assert_eq!(eval(&format!("{s} eval('\"a' + hi + fffd + '\"').charCodeAt(1).toString(16)")), "d800");
    assert_eq!(eval(&format!("{s} (0, eval)('`' + hi + '\\\\' + hi + '`').length + eval('/' + fffd + hi + '/').source.charCodeAt(1).toString(16)")), "2d800");
    assert_eq!(eval(&format!("{s} new Function('return \"' + fffd + hi + '\"')().charCodeAt(0).toString(16)")), "fffd");
    assert_eq!(eval(&format!("{s} try {{ eval('var a' + hi) }} catch (e) {{ e.name }}")), "SyntaxError");
}

#[test]
fn a_string_that_grows_in_a_loop_is_a_rope() {
    // A deep rope: the code units are made without recursion.
    assert_eq!(eval("var s = ''; for (var i = 0; i < 300000; i++) s += 'abcdefghij'[i % 10]; s.length + s.slice(299990) + s.charAt(12345)"), "300000abcdefghijf");
    // The GC runs while the string is a rope: the parts must stay alive.
    assert_eq!(
        eval("var s = 'start-0123456789-0123456789'; for (var i = 0; i < 2000; i++) { s += 'part' + i + ';'; var junk = []; for (var j = 0; j < 200; j++) junk.push({j: j}); }
              s.length + ',' + s.indexOf('part1999;') + ',' + s.slice(0, 8) + ',' + (s === s.slice(0))"),
        "16917,16908,start-01,true"
    );
    // A rope on the left and on the right, and a rope as a property key.
    assert_eq!(eval("var a = 'x'.repeat(20) + 'y'.repeat(20), b = a + a, o = {}; o[b] = 1; (b + b).length + ',' + Object.keys(o)[0].length + ',' + (b in o)"), "160,80,true");
}

/// The compiler writes `x++` and `x += v` directly to the register of a local variable.
#[test]
fn update_and_compound_assignment_of_a_local_variable() {
    let eval = |src: &str| Engine::new().eval_script(src).unwrap();
    assert_eq!(eval("function f() { var x = 1; x += (x = 5); return x } f()"), "6");
    assert_eq!(eval("function f() { var x = '3'; var y = x++; return typeof y + y + x } f()"), "number34");
    assert_eq!(eval("function f() { var x = 2n; x++; ++x; x--; return String(x) } f()"), "3");
    assert_eq!(eval("function f() { var x = 1; var y = (x++, x++) + ++x; return y * 10 + x } f()"), "64");
    assert_eq!(eval("function f() { var x = {valueOf() { return 4 }}; x -= 1; return x } f()"), "3");
    assert_eq!(eval("function f() { const x = 1; try { x++ } catch (e) { return e.name + x } } f()"), "TypeError1");
    assert_eq!(eval("function f() { try { x += 1 } catch (e) { return e.name } let x = 1 } f()"), "ReferenceError");
    assert_eq!(eval("function f(a) { arguments[0] = 10; a += 1; return a } f(1)"), "11");
    assert_eq!(eval("function f(c) { var x = 0; c && x++; c || x--; return x } '' + f(true) + f(false)"), "1-1");
    assert_eq!(eval("var n = 0; for (;;) { if (++n > 3) break } n"), "4");
}

/// `a[i] = v` adds an element directly only if no other object can take part in the write.
#[test]
fn a_new_array_element_obeys_the_prototype_chain() {
    let eval = |src: &str| Engine::new().eval_script(src).unwrap();
    assert_eq!(eval("var a = []; for (var i = 0; i < 5; i++) a[i] = i; a.length + ':' + a.join()"), "5:0,1,2,3,4");
    // A setter and a read-only property on the prototypes.
    assert_eq!(eval("var hit = 0; Object.defineProperty(Array.prototype, 2, {set(v) { hit = v }, configurable: true});
                     var a = [0, 1]; a[2] = 7; var r = hit + ':' + a.length; delete Array.prototype[2]; r"), "7:2");
    assert_eq!(eval("Object.defineProperty(Object.prototype, 1, {value: 'ro', configurable: true});
                     var a = [0]; a[1] = 7; var r = a.length + ':' + a[1]; delete Object.prototype[1]; r"), "1:ro");
    assert_eq!(eval("var hit = 0; var p = []; Object.defineProperty(p, 0, {set(v) { hit = v }});
                     var a = []; Object.setPrototypeOf(a, p); a[0] = 3; hit + ':' + a.length"), "3:0");
    assert_eq!(eval("var hit = 0; var a = []; Object.setPrototypeOf(a, new Proxy([], {set(t, k, v) { hit = k + v; return true }})); a[0] = 3; hit + ':' + a.length"), "03:0");
    // A hole, with and without a property of the same index on the prototype.
    assert_eq!(eval("var a = [0, , 2]; a[1] = 1; a.join()"), "0,1,2");
    assert_eq!(eval("var hit = 0; var a = [0, , 2]; Object.defineProperty(Array.prototype, 1, {set(v) { hit = v }, configurable: true});
                     a[1] = 5; var r = hit + ':' + (1 in a ? 'own' : 'hole') + Object.hasOwn(a, 1); delete Array.prototype[1]; r"), "5:ownfalse");
    // Arrays that cannot get the element.
    assert_eq!(eval("var a = Object.freeze([0]); a[1] = 1; a.length"), "1");
    assert_eq!(eval("'use strict'; var a = Object.preventExtensions([0]); try { a[1] = 1 } catch (e) { e.name + a.length }"), "TypeError1");
    assert_eq!(eval("'use strict'; var a = [0]; Object.defineProperty(a, 'length', {writable: false}); try { a[1] = 1 } catch (e) { e.name + a.length }"), "TypeError1");
    assert_eq!(eval("var a = [0]; Object.defineProperty(a, 1, {value: 9, writable: false, configurable: true}); a[1] = 1; a[2] = 2; a.join()"), "0,9,2");
    // A sparse array and an array subclass.
    assert_eq!(eval("var a = []; a[100000] = 1; a[0] = 2; a[1] = 3; a.length + ':' + a[0] + a[1]"), "100001:23");
    assert_eq!(eval("class A extends Array {} var a = new A(); a[0] = 1; a[1] = 2; a.length + ':' + (a instanceof A)"), "2:true");
}

use std::cell::RefCell;
use std::rc::Rc;

/// An engine with a loader that has a file only after the test puts its name into the list. The log has each
/// question of the engine.
#[allow(clippy::type_complexity)]
fn waiting_engine(files: &'static [(&'static str, &'static str)]) -> (Engine, Rc<RefCell<Vec<String>>>, Rc<RefCell<Vec<String>>>) {
    let ready = Rc::new(RefCell::new(Vec::new()));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (have, log) = (ready.clone(), asked.clone());
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(move |specifier, _referrer| {
        log.borrow_mut().push(specifier.to_string());
        if !have.borrow().iter().any(|n: &String| n == specifier) {
            return Ok((specifier.to_string(), ModuleData::Pending));
        }
        match files.iter().find(|(n, _)| *n == specifier) {
            Some((n, s)) => Ok((n.to_string(), s.to_string().into())),
            None => Err("no such file".into()),
        }
    }));
    (e, ready, asked)
}

#[test]
fn a_module_graph_waits_for_the_host() {
    let files = &[("a", "import 'c'; print('a'); export const a = 1;"), ("b", "import 'c'; print('b');"), ("c", "print('c');")];
    let (mut e, ready, asked) = waiting_engine(files);
    let start = e.vm().start_module("import { a } from 'a'; import 'b'; print('main ' + a);", "main", 0, 0).ok().unwrap();
    e.run_jobs().unwrap();
    // The engine asks for the two files at the same time, and no module runs.
    assert_eq!(*asked.borrow(), ["a", "b"]);
    assert!(e.vm().module_is_loading(start.record));
    assert!(e.take_output().is_empty());
    ready.borrow_mut().push("a".into());
    e.vm().continue_module_loads().ok().unwrap();
    e.run_jobs().unwrap();
    // `a` is loaded now, so the engine learns about `c`.
    assert_eq!(asked.borrow()[2..], ["a", "c", "b"]);
    assert!(e.take_output().is_empty());
    ready.borrow_mut().extend(["b".to_string(), "c".to_string()]);
    e.vm().continue_module_loads().ok().unwrap();
    // The engine does not ask again for the request of `main` that it has. Each of `a` and `b` asks for `c`.
    assert_eq!(asked.borrow()[5..], ["c", "b", "c"]);
    assert!(!e.vm().module_is_loading(start.record));
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["c", "a", "b", "main 1"]);
    assert!(!e.vm().has_waiting_module_loads());
}

#[test]
fn a_dynamic_import_waits_for_the_host() {
    let files = &[("x", "import 'y'; export const x = 'X';"), ("y", "print('y');")];
    let (mut e, ready, _asked) = waiting_engine(files);
    e.eval_script("import('x').then((ns) => print('got ' + ns.x), (e) => print('failed ' + e.name)); import('none').catch((e) => print('none: ' + e.name));").unwrap();
    e.run_jobs().unwrap();
    assert!(e.take_output().is_empty());
    ready.borrow_mut().extend(["x".to_string(), "none".to_string()]);
    e.vm().continue_module_loads().ok().unwrap();
    e.run_jobs().unwrap();
    // `x` waits for `y`. The file `none` does not exist: its promise is rejected.
    assert_eq!(e.take_output(), ["none: TypeError"]);
    ready.borrow_mut().push("y".into());
    e.vm().continue_module_loads().ok().unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["y", "got X"]);
    // `eval_module` does not wait.
    let r = e.eval_module("import 'later';", "m");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
}

/// The imports of a ShadowRealm wait for the host too: `continue_module_loads` of the realm that made the ShadowRealm
/// continues them. The referrer is the script that made the ShadowRealm, also for `importValue` in a later call and
/// for `import()` in the code of `evaluate`.
#[test]
fn the_imports_of_a_shadow_realm_wait_for_the_host() {
    let ready = Rc::new(RefCell::new(false));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (have, log) = (ready.clone(), asked.clone());
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(move |specifier, referrer| {
        log.borrow_mut().push(format!("{specifier} from {referrer}"));
        if !*have.borrow() {
            return Ok((specifier.to_string(), ModuleData::Pending));
        }
        Ok((specifier.to_string(), format!("export const v = '{specifier}';").into()))
    }));
    e.set_script_origin("maker.js", 0, 0);
    e.eval_script("var r = new ShadowRealm(); var inner; r.evaluate(\"globalThis.inner = new ShadowRealm(); import('y').then((ns) => { globalThis.y = ns.v; }); 0\");").unwrap();
    e.set_script_origin("caller.js", 0, 0);
    e.eval_script("r.importValue('x', 'v').then((v) => print('got ' + v), (e) => print('failed ' + e.name)); r.evaluate(\"inner.importValue('z', 'v').then((v) => { globalThis.z = v; }); 0\");").unwrap();
    e.run_jobs().unwrap();
    assert!(e.take_output().is_empty());
    assert!(e.vm().has_waiting_module_loads());
    *ready.borrow_mut() = true;
    e.vm().continue_module_loads().ok().unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["got x"]);
    assert_eq!(e.eval_script("r.evaluate('y + z')").unwrap(), "yz");
    assert!(!e.vm().has_waiting_module_loads());
    // The code of the inner ShadowRealm came from `evaluate`, which has the referrer of the outer realm.
    let asked = asked.borrow();
    assert!(asked.iter().all(|a| a.ends_with("from maker.js")), "{asked:?}");
}

/// A load of a ShadowRealm that waits for the host keeps its realm, also when no script refers to the ShadowRealm
/// object. The realm of a ShadowRealm keeps the realm that made it: the load of a nested ShadowRealm continues
/// after a collection, also when the middle realm has no other live object.
#[test]
fn a_waiting_load_keeps_the_realm_of_its_shadow_realm() {
    let ready = Rc::new(RefCell::new(false));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (have, log) = (ready.clone(), asked.clone());
    let mut e = Engine::new();
    e.install_test_host();
    e.set_module_loader(Box::new(move |specifier, _referrer| {
        log.borrow_mut().push(format!("{specifier} {}", *have.borrow()));
        if !*have.borrow() {
            return Ok((specifier.to_string(), ModuleData::Pending));
        }
        Ok((specifier.to_string(), format!("export const v = '{specifier}';").into()))
    }));
    e.eval_script("new ShadowRealm().importValue('x', 'v').then((v) => print('got ' + v), (e) => print('failed ' + e.name));").unwrap();
    e.eval_script("new ShadowRealm().evaluate(\"new ShadowRealm().evaluate('import(`y`).then(() => 0); 0'); 0\");").unwrap();
    e.run_jobs().unwrap();
    for _ in 0..3 {
        e.vm().gc();
    }
    assert!(e.vm().has_waiting_module_loads());
    *ready.borrow_mut() = true;
    e.vm().continue_module_loads().ok().unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["got x"]);
    assert!(!e.vm().has_waiting_module_loads());
    let mut asked = asked.borrow().clone();
    asked.sort();
    assert_eq!(asked, ["x false", "x true", "y false", "y true"]);
}

#[test]
fn a_module_of_start_module_reports_its_errors_through_the_promise() {
    let files = &[("bad", "export const a = 1;")];
    let (mut e, ready, _asked) = waiting_engine(files);
    ready.borrow_mut().push("bad".into());
    // An error of the parse is the error of the call.
    assert!(e.vm().start_module("let let = 1;", "main", 0, 0).is_err());
    // An error of the link rejects the promise.
    let start = e.vm().start_module("import { missing } from 'bad';", "main2", 0, 0).ok().unwrap();
    let on_rejected = e.vm().make_native_closure("", 1, |vm, _, args| {
        let name = vm.error_info(args[0]).0.unwrap_or_default();
        vm.output.push(name);
        Ok(gloria_js::Value::UNDEFINED)
    }, Vec::new());
    e.vm().promise_then(start.promise, gloria_js::Value::UNDEFINED, on_rejected);
    e.run_jobs().unwrap();
    assert_eq!(e.take_output(), ["SyntaxError"]);
}

#[test]
fn a_for_in_loop_does_not_call_the_has_trap() {
    // As in V8: the check of a key after a deletion uses `getOwnPropertyDescriptor`, and then the prototype.
    let source = "
        const log = [];
        const trap = (name) => (t, k) => { log.push(name + ' ' + String(k)); return Reflect[name](t, k); };
        const p = new Proxy({ a: 1, b: 2, c: 3 }, { has: trap('has') });
        const seen = [];
        for (const k in p) { seen.push(k); if (k === 'a') delete p.b; }
        const child = Object.create(p, { d: { value: 4, enumerable: true } });
        const below = new Proxy(child, { has: trap('has') });
        for (const k in below) seen.push(k);
        seen.join() + ' ' + log.join()";
    assert_eq!(eval(source), "a,c,d,a,c ");
}
