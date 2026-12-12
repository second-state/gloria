//! Tests for the GC: collections while a native function runs, with the stress mode.
//! `Engine::set_gc_stress(1)` makes each safepoint that follows an allocation collect.

use gloria_js::heap::{NativeFn, ObjectKind, WEC};
use gloria_js::interp::Vm;
use gloria_js::value::Value;
use gloria_js::Engine;

fn stress(src: &str) -> String {
    let mut e = Engine::new();
    e.install_test_host();
    e.set_gc_stress(1);
    let r = e.eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    e.run_jobs().unwrap();
    assert!(e.gc_count() > 0, "the stress mode did not collect");
    let out = e.take_output();
    if out.is_empty() {
        r
    } else {
        out.join(",")
    }
}

/// Garbage for the callbacks: each call allocates and makes a safepoint (a call and a backward jump).
const JUNK: &str = "function junk() { var a = []; for (var i = 0; i < 8; i++) a.push({ i: i, s: 'x' + i }); return a.length; }\n";

#[test]
fn a_sort_keeps_the_elements_that_the_comparator_removes() {
    // `sort` holds the elements in a Rust vector. The comparator removes them from the array.
    let src = "var a = []; for (var i = 0; i < 40; i++) a.push({ n: (i * 7) % 40 });\n\
               a.sort(function (x, y) { a.length = 0; junk(); return x.n - y.n; });\n\
               a.map(function (x) { return x.n; }).join('') === Array.from({ length: 40 }, function (_, i) { return i; }).join('')";
    assert_eq!(stress(&format!("{JUNK}{src}")), "true");
}

#[test]
fn array_callbacks_keep_their_results() {
    let src = "var a = [1, 2, 3, 4, 5, 6, 7, 8];\n\
               var m = a.map(function (x) { junk(); return { v: x * 2 }; });\n\
               var f = a.filter(function (x) { junk(); return x % 2; });\n\
               var r = a.reduce(function (acc, x) { junk(); return { sum: acc.sum + x }; }, { sum: 0 });\n\
               var g = a.find(function (x) { junk(); return x > 4; });\n\
               var fm = a.flatMap(function (x) { junk(); return [String(x), [x]]; });\n\
               [m.map(function (o) { return o.v; }).join(''), f.join(''), r.sum, g, fm.length].join('|')";
    assert_eq!(stress(&format!("{JUNK}{src}")), "246810121416|1357|36|5|16");
}

#[test]
fn values_from_iterators_getters_and_proxies_stay_alive() {
    let src = "function* gen() { for (var i = 0; i < 6; i++) { junk(); yield { i: i }; } }\n\
               var fromIter = Array.from(gen(), function (o) { junk(); return o.i + 'a'; }).join('');\n\
               var spread = [...gen()].map(function (o) { return o.i; }).join('');\n\
               var o = { get x() { junk(); return { y: 'got' }; }, toJSON: function () { junk(); return { k: [1, { z: 'deep' }] }; } };\n\
               var json = JSON.stringify({ a: o, b: [o.x] }, function (k, v) { junk(); return v; });\n\
               var p = new Proxy({}, { get: function (t, k) { junk(); return { key: String(k) }; }, ownKeys: function () { junk(); return ['p' + 1, 'q' + 2]; },\n\
                 getOwnPropertyDescriptor: function (t, k) { junk(); return { value: k + '!', enumerable: true, configurable: true }; } });\n\
               var keys = Object.keys(p).join('');\n\
               var assigned = Object.assign({}, p);\n\
               var rep = 'a-b-c'.replace(/[a-c]/g, function (m) { junk(); return m + m.toUpperCase(); });\n\
               var m = new Map(); for (var i = 0; i < 5; i++) m.set({ i: i }, 'v' + i);\n\
               var seen = ''; m.forEach(function (v, k) { m.delete(k); junk(); seen += v + k.i; });\n\
               var s = String(Symbol('d' + 1).description) + [1, 2, 3].map(String).concat(['x' + 1]).join('');\n\
               var big = [1n, 2n, 3n].map(function (b) { junk(); return b * 100000000000000000000n; }).join('');\n\
               [fromIter, spread, json, keys, assigned.p1.key, rep, seen, s, big].join('|')";
    assert_eq!(
        stress(&format!("{JUNK}{src}")),
        "0a1a2a3a4a5a|012345|{\"a\":{\"k\":[1,{\"z\":\"deep\"}]},\"b\":[{\"y\":\"got\"}]}|p1q2|p1|aA-bB-cC|v00v11v22v33v44|d1123x1|100000000000000000000200000000000000000000300000000000000000000"
    );
}

#[test]
fn promise_jobs_and_async_functions_keep_their_values() {
    let src = "async function f(x) { junk(); var a = await { v: x }; junk(); var b = await Promise.resolve({ v: x + 1 }); junk(); return [a.v, b.v]; }\n\
               async function* ag() { for (var i = 0; i < 4; i++) { junk(); yield { i: i }; } }\n\
               (async function () {\n\
                 var all = await Promise.all([f(1), f(3), new Promise(function (r) { junk(); r({ done: 'yes' }); })]);\n\
                 var s = ''; for await (var o of ag()) { junk(); s += o.i; }\n\
                 var settled = await Promise.allSettled([Promise.reject(new Error('e' + 1)), f(5)]);\n\
                 print([all[0].join(''), all[1].join(''), all[2].done, s, settled[0].reason.message, settled[1].value.join('')].join(' '));\n\
               })();";
    assert_eq!(stress(&format!("{JUNK}{src}")), "12 34 yes 0123 e1 56");
}

#[test]
fn classes_closures_and_eval_keep_their_values() {
    let src = "class A { #p = { v: 'priv' }; static s = junk(); constructor() { junk(); this.q = { v: 'pub' }; } get p() { junk(); return this.#p.v; } }\n\
               class B extends A { constructor() { junk(); super(); junk(); this.r = [this.p, this.q.v]; } }\n\
               var b = Reflect.construct(B, [], B);\n\
               var bound = function (a, c) { junk(); return this.t + a.v + c.v; }.bind({ t: 'T' }, { v: 1 });\n\
               var ev = eval('junk(); var loc = { v: \"ev\" }; (function () { junk(); return loc; })()');\n\
               var tpl = (function (s, o) { junk(); return s.raw.join('|') + o.v; })`a${{ v: 'x' }}b`;\n\
               var de = (function ({ a = { v: junk() }, ...rest }, [h, ...t]) { junk(); return a.v + Object.keys(rest).join('') + h.v + t.length; })({ z: 1 }, [{ v: 'h' }, {}, {}]);\n\
               [b.r.join(''), bound({ v: 2 }), ev.v, tpl, de].join('|')";
    assert_eq!(stress(&format!("{JUNK}{src}")), "privpub|T12|ev|a|bx|8zh2");
}

/// A native function that holds a new object in a Rust local variable during a call into JavaScript.
fn hold(vm: &mut Vm, _this: Value, args: &[Value]) -> Result<Value, Value> {
    let o = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    let key = vm.key("v");
    let s = vm.str("held");
    vm.heap.add_prop(o, key, WEC, s, Value::UNDEFINED);
    vm.call(args[0], Value::UNDEFINED, &[])?;
    vm.get(o, key, Value::obj(o))
}

/// The same, but the function has a safepoint and gives a list of held values that is not complete.
fn hold_wrong(vm: &mut Vm, _this: Value, args: &[Value]) -> Result<Value, Value> {
    let mark = vm.gc_mark();
    let o = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    let key = vm.key("v");
    let s = vm.str("held");
    vm.heap.add_prop(o, key, WEC, s, Value::UNDEFINED);
    vm.call(args[0], Value::UNDEFINED, &[])?;
    vm.str("an allocation makes a collection due");
    vm.safepoint(mark, &[]);
    vm.get(o, key, Value::obj(o))
}

fn run_native(func: NativeFn) -> String {
    let mut vm = Vm::new();
    vm.heap.gc_threshold = 0;
    let g = vm.realm.global;
    vm.method(g, "hold", 1, func);
    let src = format!("{JUNK}var out = []; for (var i = 0; i < 20; i++) out.push(hold(function () {{ junk(); out.length = 0; }})); out.join('')");
    let r = vm.eval_source(&src, false).unwrap_or_else(|_| panic!("the script threw"));
    assert!(vm.heap.gc_count > 0);
    vm.to_rust_string(r).unwrap_or_default()
}

#[test]
fn a_native_function_keeps_a_value_during_a_call() {
    assert_eq!(run_native(hold), "held");
}

/// This test shows that the stress mode finds a native function that loses a value: the heap stops at the
/// first use of a collected slot.
#[test]
#[should_panic(expected = "collected slot")]
fn the_stress_mode_finds_a_lost_value() {
    run_native(hold_wrong);
}

#[test]
fn a_collection_runs_while_a_native_function_runs() {
    // All the work is in a callback of `forEach`. Before, no collection occurred there.
    let mut e = Engine::new();
    // The usual threshold, also when the environment sets the stress mode.
    e.set_gc_stress(0);
    let before = e.heap_size();
    let src = "[0].forEach(function () { for (var i = 0; i < 200000; i++) [1, 2, 3].forEach(function (x) { return { x: x }; }); })";
    e.eval_script(src).unwrap();
    assert!(e.gc_count() > 0);
    assert!(e.heap_peak() < before + 400_000, "peak {}", e.heap_peak());
}

#[test]
fn a_long_loop_in_a_native_function_does_not_keep_garbage() {
    // The loop is in `forEach`. Each callback run is short. The safepoint of `forEach` frees the garbage of all runs.
    let mut e = Engine::new();
    e.set_gc_stress(0);
    let src = "var a = []; a.length = 300000; a.fill(0); 0";
    e.eval_script(src).unwrap();
    let before = e.heap_size();
    e.eval_script("[0].forEach(function () { a.forEach(function (x) { return [{ x: x }, { y: x }]; }); })").unwrap();
    assert!(e.gc_count() > 0);
    assert!(e.heap_peak() < before + 400_000, "peak {}", e.heap_peak());
}

#[test]
fn a_full_collection_frees_all_garbage_after_the_native_function_returns() {
    let mut e = Engine::new();
    e.eval_script("var keep = { k: 1 };").unwrap();
    e.gc();
    let before = e.heap_size();
    e.eval_script("[0].forEach(function () { var a = []; for (var i = 0; i < 1000; i++) a.push({ i: i }); }); 0").unwrap();
    e.gc();
    assert!(e.heap_size() <= before + 2, "{} > {}", e.heap_size(), before);
}

// ---- Weak references ----

fn engine() -> Engine {
    let mut e = Engine::new();
    e.install_test_host();
    e
}

fn eval(e: &mut Engine, src: &str) -> String {
    e.eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn a_weak_ref_loses_its_target_after_the_job() {
    let mut e = engine();
    eval(&mut e, "var keep = { k: 1 }; var w1 = new WeakRef(keep); var w2 = (function () { return new WeakRef({ gone: 1 }); })();");
    // The script is complete: the targets are not kept any more.
    e.run_jobs().unwrap();
    e.gc();
    assert_eq!(eval(&mut e, "[w1.deref() === keep, w2.deref()].join()"), "true,");
}

#[test]
fn a_weak_ref_keeps_its_target_during_the_job() {
    let mut e = engine();
    e.set_gc_stress(1);
    // `$262.gc()` asks for a collection. The target was given to the script in this job, thus it stays.
    let src = "function junk() { var a = []; for (var i = 0; i < 8; i++) a.push({}); }\n\
               var w = (function () { return new WeakRef({ v: 'here' }); })(); $262.gc(); junk();\n\
               var first = w.deref().v; $262.gc(); junk(); first + w.deref().v";
    assert_eq!(eval(&mut e, src), "herehere");
    e.run_jobs().unwrap();
    e.gc();
    assert_eq!(eval(&mut e, "String(w.deref())"), "undefined");
}

#[test]
fn a_finalization_registry_calls_the_callback_in_a_job() {
    let mut e = engine();
    let src = "var log = []; var token = {};\n\
               var fr = new FinalizationRegistry(function (held) { log.push(held); });\n\
               var live = {}; var b = {};\n\
               (function () { fr.register({}, 'a'); fr.register(b, 'b', token); fr.register(live, 'live'); fr.register({}, 'c', live); })();\n\
               var removed = fr.unregister(token); b = null; removed";
    assert_eq!(eval(&mut e, src), "true");
    e.gc();
    // The callback does not run in the collection. It runs in a job.
    assert_eq!(eval(&mut e, "log.join()"), "");
    e.run_jobs().unwrap();
    assert_eq!(eval(&mut e, "log.sort().join()"), "a,c");
    // A target that is live stays registered.
    eval(&mut e, "live = null;");
    e.gc();
    e.run_jobs().unwrap();
    assert_eq!(eval(&mut e, "log.sort().join()"), "a,c,live");
}

#[test]
fn a_weak_map_is_an_ephemeron_table() {
    let mut e = engine();
    // The value of `k1` refers to `k2`, and the value of `k2` refers to `k1`. Only the map refers to them.
    let src = "var wm = new WeakMap(); var ws = new WeakSet(); var probe;\n\
               (function () { var k1 = {}, k2 = {}; wm.set(k1, { other: k2 }); wm.set(k2, { other: k1 }); probe = new WeakRef(k1); ws.add(k2); })();\n\
               var key = {}; var seen; (function () { var v = { deep: {} }; wm.set(key, v); seen = new WeakRef(v.deep); })(); 0";
    eval(&mut e, src);
    e.run_jobs().unwrap();
    e.gc();
    assert_eq!(eval(&mut e, "[probe.deref(), typeof seen.deref(), wm.has(key)].join()"), ",object,true");
}

#[test]
fn a_symbol_is_collected() {
    let mut e = engine();
    eval(&mut e, "var s = Symbol('keep'); var o = {}; o[Symbol('key')] = 1; var reg = Symbol.for('reg'); 0");
    e.gc();
    let before = e.heap_size();
    // Each class evaluation makes one symbol for each private name.
    eval(&mut e, "for (var i = 0; i < 1000; i++) { class C { #a = 1; #b = 2; static has(o) { return #a in o; } } Symbol('tmp' + i); } 0");
    e.gc();
    assert!(e.heap_size() <= before + 8, "{} > {}", e.heap_size(), before);
    assert_eq!(eval(&mut e, "[s.description, Object.getOwnPropertySymbols(o)[0].description, Symbol.for('reg') === reg, Symbol.iterator.description].join()"), "keep,key,true,Symbol.iterator");
}

#[test]
fn a_private_name_stays_while_an_object_has_the_element() {
    let mut e = engine();
    e.set_gc_stress(1);
    // The class of `o` is not reachable. A new class must not get the symbol of `#x` again while `o` is live.
    let src = "var o = (function () { class A { #x = 1; } return new A(); })();\n\
               var hits = 0; for (var i = 0; i < 50; i++) { class B { #x = 2; static has(v) { return #x in v; } } if (B.has(o)) hits++; }\n\
               hits";
    assert_eq!(eval(&mut e, src), "0");
}

#[test]
fn a_weak_ref_to_a_symbol_and_a_weak_map_with_a_symbol_key() {
    let mut e = engine();
    eval(&mut e, "var keep = Symbol('k'); var wm = new WeakMap(); wm.set(keep, 1); var w = (function () { var s = Symbol('gone'); wm.set(s, 2); return new WeakRef(s); })(); 0");
    e.run_jobs().unwrap();
    e.gc();
    assert_eq!(eval(&mut e, "[String(w.deref()), wm.get(keep)].join()"), "undefined,1");
}

#[test]
fn the_number_of_collections_does_not_grow_with_the_heap() {
    // A collection marks all live items. With an amount between two collections that does not grow with the
    // heap, a script with a large heap gives most of its time to the collector.
    let garbage = "for (var i = 0; i < 3000000; i++) ({ i: i }); 0";
    let mut small = Engine::new();
    small.set_gc_stress(0);
    small.eval_script(garbage).unwrap();
    let mut large = Engine::new();
    large.set_gc_stress(0);
    large.eval_script("var keep = []; for (var i = 0; i < 2000000; i++) keep.push({ i: i, s: 'x' + i }); 0").unwrap();
    let (before, live) = (large.gc_count(), large.heap_bytes());
    large.eval_script(garbage).unwrap();
    let count = large.gc_count() - before;
    assert!(count > 0, "no collection with a large heap");
    assert!(count * 3 <= small.gc_count(), "collections: {count} with a large heap, {} with a small heap", small.gc_count());
    // The garbage between two collections is at most one half of the heap.
    assert!(large.heap_bytes_peak() < live + live / 2 + (16 << 20), "live: {live}, peak: {}", large.heap_bytes_peak());
}
