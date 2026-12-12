//! The count of the bytes of the heap (docs/js-engine-design.md, section 2b): each kind of memory whose size a
//! script controls makes the count larger, and the count goes back to its old value after the memory is garbage.

use gloria_js::{Engine, HostObject, Tracer, Value};

/// Run `make` (it stores its result in the global `x`), and return how many bytes the heap holds more than
/// before. Then drop `x` and check that the count is the same as before, to the byte.
fn held(make: &str) -> usize {
    let mut e = Engine::new();
    grows(&mut e, make)
}

fn grows(e: &mut Engine, make: &str) -> usize {
    // The first run makes the property names and the shapes: no collection frees them.
    for _ in 0..2 {
        e.eval_script(&format!("var x; x = {make}; 0")).unwrap();
        e.eval_script("x = null; 0").unwrap();
        e.run_jobs().unwrap();
        e.gc();
    }
    let before = e.heap_bytes();
    e.eval_script(&format!("x = {make}; 0")).unwrap();
    e.gc();
    let with = e.heap_bytes();
    e.eval_script("x = null; 0").unwrap();
    e.run_jobs().unwrap();
    e.gc();
    assert_eq!(e.heap_bytes(), before, "the count did not go back for: {make}");
    assert!(with >= before, "the count became smaller for: {make}");
    with - before
}

/// `bytes` is in the range from `low` to `high`.
fn between(bytes: usize, low: usize, high: usize, what: &str) {
    assert!(bytes >= low && bytes <= high, "{what}: {bytes} is not in {low}..={high}");
}

const MIB: usize = 1 << 20;

#[test]
fn an_array_buffer_counts_its_bytes() {
    between(held("new ArrayBuffer(1 << 20)"), MIB, MIB + 512, "ArrayBuffer");
    between(held("new Uint8Array(1 << 20)"), MIB, MIB + 1024, "Uint8Array");
    between(held("new Float64Array(1 << 17)"), MIB, MIB + 1024, "Float64Array");
    between(held("new SharedArrayBuffer(1 << 20)"), MIB, MIB + 512, "SharedArrayBuffer");
    // A resizable buffer counts its length of now, not its largest length.
    between(held("new ArrayBuffer(1 << 16, { maxByteLength: 1 << 28 })"), 1 << 16, (1 << 16) + 512, "resizable");
    between(held("(function () { var b = new ArrayBuffer(16, { maxByteLength: 1 << 28 }); b.resize(1 << 20); return b; })()"), MIB, 2 * MIB, "resized");
    between(held("new ArrayBuffer(1 << 20).transfer(1 << 21)"), 2 * MIB, 2 * MIB + 512, "transfer");
}

#[test]
fn a_string_counts_its_code_units() {
    between(held("'x'.repeat(100000)"), 200_000, 200_300, "flat string");
    // A rope holds only its two parts until a script reads its code units. Then it holds its code units, and
    // it does not hold the parts.
    between(held("(function () { var a = 'x'.repeat(100000); return [a + 'y', a + 'z']; })()"), 200_000, 201_000, "two ropes");
    between(held("(function () { var a = 'x'.repeat(100000); var r = [a + 'y', a + 'z']; r[0].charCodeAt(0); r[1].charCodeAt(0); return r; })()"), 400_000, 401_000, "two flat ropes");
    // Each step of the loop makes one rope. The last string has the highest slot of the string area, and an
    // area does not move its items: the slots below it stay memory of the area until the string is garbage.
    let slots = 100_000 * 64;
    between(held("(function () { var s = ''; for (var i = 0; i < 100000; i++) s += 'ab'; s.indexOf('q'); return s; })()"), 400_000, 400_300 + slots, "string from a loop");
    between(held("Array.from({ length: 1000 }, function (_, i) { return 'item ' + i + ' ' + 'y'.repeat(100); })"), 200_000, 700_000, "many strings");
}

#[test]
fn an_array_counts_its_elements() {
    between(held("new Array(100000).fill(1)"), 800_000, 1_100_000, "fill");
    between(held("(function () { var a = []; for (var i = 0; i < 100000; i++) a.push(i); return a; })()"), 800_000, 1_700_000, "push");
    between(held("(function () { var a = []; for (var i = 0; i < 100000; i++) a[i] = i; return a; })()"), 800_000, 1_700_000, "index");
    // Holes at the end of a long array use no memory. The object can go into a block of slots that the
    // heap has: then the count does not change.
    between(held("(function () { var a = []; a.length = 4000000000; return a; })()"), 0, 400, "length only");
    // An array with one element at a large index is sparse.
    between(held("(function () { var a = []; a[3000000000] = 1; return a; })()"), 16, 2000, "sparse");
}

#[test]
fn an_object_counts_its_properties() {
    between(held("(function () { var o = {}; for (var i = 0; i < 20000; i++) o['p' + i] = i; return o; })()"), 20_000 * 24, 20_000 * 120, "named properties");
    between(held("(function () { var o = {}; for (var i = 0; i < 20000; i++) o[i * 7] = i; return o; })()"), 20_000 * 24, 20_000 * 120, "index properties");
    between(held("Array.from({ length: 5000 }, function (_, i) { return { a: i, b: i, c: i }; })"), 5000 * 100, 5000 * 300, "small objects");
}

#[test]
fn a_map_and_a_set_count_their_tables() {
    between(held("(function () { var m = new Map(); for (var i = 0; i < 50000; i++) m.set(i, i); return m; })()"), 50_000 * 32, 50_000 * 100, "Map");
    between(held("(function () { var m = new Set(); for (var i = 0; i < 50000; i++) m.add(i); return m; })()"), 50_000 * 32, 50_000 * 100, "Set");
    between(held("(function () { var m = new WeakMap(); var keys = []; for (var i = 0; i < 5000; i++) { keys.push({}); m.set(keys[i], i); } return [m, keys]; })()"), 5000 * 150, 5000 * 400, "WeakMap");
}

#[test]
fn a_bigint_counts_its_digits() {
    // The digits, and one block of slots for BigInt values.
    between(held("2n ** 1000000n"), 125_000, 140_000, "BigInt");
}

#[test]
fn a_regexp_counts_its_program() {
    between(held("new RegExp('(a{1,5}[b-z]|\\\\d+x)'.repeat(2000))"), 100_000, 2_000_000, "RegExp");
}

#[test]
fn a_function_counts_its_code() {
    // Each call of `Function` compiles the source text again.
    let source = "var s = 0; for (var i = 0; i < 10; i++) { s += i * 2 + 1; } return s + a.b.c;".repeat(20);
    let one = source.len();
    between(held(&format!("Array.from({{ length: 200 }}, function () {{ return new Function('a', {source:?}); }})")), 200 * one, 200 * one * 40, "Function");
    between(held(&format!("Array.from({{ length: 200 }}, function () {{ return eval({:?}); }})", format!("(function (a) {{ {source} }})"))), 200 * one, 200 * one * 40, "eval");
    // Closures of one function share its code.
    between(held(&format!("(function () {{ function make(v) {{ return function (a) {{ {source}; return v; }}; }} var r = []; for (var i = 0; i < 2000; i++) r.push(make(i)); return r; }})()")), 2000 * 100, 2000 * 400, "closures");
}

#[test]
fn a_generator_counts_its_frame() {
    between(
        held("(function () { function* g() { var a = 1, b = 2, c = 3, d = 4; yield a; yield b + c + d; } var r = []; for (var i = 0; i < 2000; i++) { var it = g(); it.next(); r.push(it); } return r; })()"),
        2000 * 250,
        2000 * 900,
        "generators",
    );
    between(
        held("(function () { async function f(p) { var a = 1; await p; return a; } var never = new Promise(function () {}); var r = []; for (var i = 0; i < 1000; i++) r.push(f(never)); return [r, never]; })()"),
        1000 * 400,
        1000 * 3000,
        "async functions",
    );
}

#[test]
fn the_other_kinds_go_back_to_the_old_count() {
    for make in [
        "Array.from({ length: 500 }, function (_, i) { return new Error('e' + i); })",
        "Array.from({ length: 500 }, function (_, i) { return Symbol('s' + i); })",
        "Array.from({ length: 500 }, function (_, i) { return new Date(i); })",
        "Array.from({ length: 500 }, function (_, i) { return Promise.resolve(i).then(function (v) { return v; }); })",
        "Array.from({ length: 500 }, function (_, i) { return function () { return i; }.bind(null, 1, 2, 3); })",
        "Array.from({ length: 500 }, function (_, i) { return new Proxy({}, {}); })",
        "Array.from({ length: 500 }, function (_, i) { return new DataView(new ArrayBuffer(64)); })",
        "Array.from({ length: 500 }, function (_, i) { return [1, 2, 3].values(); })",
        "Array.from({ length: 500 }, function (_, i) { return new WeakRef({}); })",
        "Array.from({ length: 100 }, function (_, i) { var r = new FinalizationRegistry(function () {}); r.register({}, i); return r; })",
        "Array.from({ length: 500 }, function (_, i) { class C { #p = i; static q = i; } return new C(); })",
        "(function () { return arguments; })(1, 2, 3)",
        "Object.setPrototypeOf({ a: 1 }, { b: 2 })",
        "(function () { var o = {}; for (var i = 0; i < 100; i++) o['k' + i] = i; for (i = 0; i < 100; i++) delete o['k' + i]; return o; })()",
    ] {
        assert!(held(make) > 0, "{make}");
    }
}

#[test]
fn garbage_does_not_stay_in_the_count() {
    let mut e = Engine::new();
    e.eval_script("function work() { var keep = []; for (var i = 0; i < 20000; i++) { keep.push({ i: i, s: 'v' + i, a: [i, i] }); } var m = new Map(keep.map(function (k) { return [k, k.s]; })); return m.size; }").unwrap();
    e.eval_script("work()").unwrap();
    e.gc();
    let before = e.heap_bytes();
    for _ in 0..5 {
        e.eval_script("work()").unwrap();
        e.gc();
        assert_eq!(e.heap_bytes(), before);
    }
    assert!(e.heap_bytes_peak() > before + 20000 * 200);
}

// A host names each script with the URL of its document. Before, the name was an interned property name, and
// no collection frees one: these 20 000 names of about 220 bytes stayed as 11.0 MB in the count.
#[test]
fn the_name_of_a_script_does_not_stay() {
    let mut e = Engine::new();
    let long = "x".repeat(200);
    e.set_script_origin(&format!("http://a.test/{long}"), 0, 0);
    e.eval_script("1").unwrap();
    e.gc();
    let before = e.heap_bytes();
    for i in 0..10_000 {
        e.set_script_origin(&format!("http://a.test/{i}{long}"), 0, 0);
        e.eval_script("1").unwrap();
        e.vm().eval_script_at("2", &format!("http://b.test/{i}{long}"), 0, 0).unwrap();
    }
    e.gc();
    assert!(e.heap_bytes() < before + 16 * 1024, "{} bytes stayed", e.heap_bytes() - before);
}

// The scripts with one name share one copy of the name, and the count has each name that code keeps. Before,
// each call of `eval_script_at` made a copy that the count did not have: 100 scripts that a page named with a
// URL of 2 MiB kept 205 MB, and the count grew by 427 KB (`shape_review_page.rs`, `r13`).
#[test]
fn the_names_that_code_keeps_are_in_the_count() {
    let mut e = Engine::new();
    e.eval_script("var keep = []; 0").unwrap();
    e.gc();
    let before = e.heap_bytes();
    let long = "x".repeat(1 << 20);
    for i in 0..10 {
        e.vm().eval_script_at("keep.push(function () {}); 0", &format!("http://a.test/{long}"), 0, 0).unwrap();
        e.vm().eval_script_at("keep.push(function () {}); 0", &format!("http://b.test/{i}{long}"), 0, 0).unwrap();
    }
    e.gc();
    let with = e.heap_bytes() - before;
    // One copy of the first name and 10 names of the second kind.
    assert!((11 << 20..12 << 20).contains(&with), "{with} bytes");
    e.eval_script("keep = null; 0").unwrap();
    e.gc();
    assert!(e.heap_bytes() < before + 16 * 1024, "{} bytes stayed", e.heap_bytes() - before);
}

// The shapes of the built-in objects of a realm go away with the realm. Before, no collection freed a shape:
// these 20 realms left 11.5 MB of their 16.6 MB in the count.
#[test]
fn the_shapes_of_a_realm_go_away_with_it() {
    let mut e = Engine::new();
    e.eval_script("var keep = [new ShadowRealm()]; keep[0].evaluate('var o = { a: 1 }; 1'); keep = null; 0").unwrap();
    e.gc();
    let before = e.heap_bytes();
    e.eval_script("keep = []; for (var i = 0; i < 20; i++) { keep.push(new ShadowRealm()); keep[i].evaluate('var o = { a: 1 }; 1'); } 0").unwrap();
    e.gc();
    let with = e.heap_bytes();
    e.eval_script("keep = null; 0").unwrap();
    e.gc();
    assert!(e.heap_bytes() < before + 16 * 1024, "{} bytes stayed of {}", e.heap_bytes() - before, with - before);
}

struct Blob(Vec<u8>);

impl HostObject for Blob {
    fn trace(&self, _tracer: &mut Tracer) {}
    fn heap_size(&self) -> usize {
        std::mem::size_of::<Blob>() + self.0.capacity()
    }
}

#[test]
fn a_host_object_reports_its_size() {
    let mut e = Engine::new();
    let vm = e.vm();
    let global = vm.realm.global;
    vm.method(global, "blob", 1, |vm, _this, args| {
        let n = args.first().and_then(|v| v.as_num()).unwrap_or(0.0) as usize;
        let proto = vm.realm.object_proto;
        Ok(Value::obj(vm.new_host_object(proto, Box::new(Blob(vec![0; n])))))
    });
    between(grows(&mut e, "blob(1 << 20)"), MIB, MIB + 512, "host object");
}

#[test]
fn a_collection_is_due_after_an_amount_of_bytes() {
    // Each buffer is garbage after its statement. Before, a collection was due only after a number of objects.
    let mut e = Engine::new();
    e.set_gc_stress(0);
    e.eval_script("for (var i = 0; i < 200; i++) new ArrayBuffer(8 << 20); 0").unwrap();
    assert!(e.gc_count() >= 20, "collections: {}", e.gc_count());
    assert!(e.heap_bytes_peak() < 64 * MIB, "peak: {}", e.heap_bytes_peak());
    // The same for long strings and for arrays.
    let mut e = Engine::new();
    e.set_gc_stress(0);
    e.eval_script("for (var i = 0; i < 300; i++) { 'x'.repeat(1 << 21); new Array(1 << 19).fill(0); } 0").unwrap();
    assert!(e.heap_bytes_peak() < 96 * MIB, "peak: {}", e.heap_bytes_peak());
}
